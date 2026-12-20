//! `record` and `record-stop`: a task captures the window's frames with the
//! pointer painted in, threads feed them to ffmpeg.

use std::cell::{Cell, RefCell};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::rc::{Rc, Weak};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use gpui::{AsyncApp, BackgroundExecutor};

use crate::geometry::Size;
use crate::image::{self, Frame};
use crate::reply::Reply;
use crate::window::WindowShared;

/// Frame rate of `record`.
const RECORD_FPS: u32 = 30;

/// The window recording: at most one at a time, frames captured by a task,
/// encoded by ffmpeg on threads.
pub(crate) struct Recorder {
    current: RefCell<Option<Recording>>,
    /// Numbers the recordings, so a capture loop knows its own.
    count: Cell<u64>,
    background: BackgroundExecutor,
}

impl Recorder {
    pub(crate) fn new(background: BackgroundExecutor) -> Rc<Self> {
        Rc::new(Self {
            current: RefCell::new(None),
            count: Cell::new(0),
            background,
        })
    }

    /// `record PATH`: `ok recording PATH WxH`, or why not. Starts ffmpeg on
    /// a raw RGBA stream of the frames the capture task renders.
    pub(crate) fn start(
        self: &Rc<Self>,
        window: &Rc<WindowShared>,
        path: PathBuf,
        cx: &mut AsyncApp,
    ) -> Reply {
        if let Some(recording) = &*self.current.borrow() {
            return Reply::err(format!("already recording {}", recording.path.display()));
        }
        // ffmpeg opens the output only once it has read the first frame, so
        // a missing directory would otherwise surface at `record-stop`.
        if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty())
            && !dir.is_dir()
        {
            return Reply::err(format!("no directory {}", dir.display()));
        }
        let size = window.physical_size();
        let spawned = std::process::Command::new("ffmpeg")
            .args(["-loglevel", "error", "-y", "-f", "rawvideo"])
            .args(["-pixel_format", "rgba", "-video_size"])
            .arg(format!("{}x{}", size.width, size.height))
            .arg("-framerate")
            .arg(RECORD_FPS.to_string())
            .args(["-i", "-", "-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2"])
            .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "20"])
            .args(["-pix_fmt", "yuv420p", "-movflags", "+faststart"])
            .arg(&path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(e) => return Reply::err(format!("ffmpeg: {e}")),
        };
        let (Some(mut stdin), Some(pipe)) = (child.stdin.take(), child.stderr.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Reply::err("ffmpeg: no stdin or stderr");
        };
        let stderr = drain_stderr(pipe);
        let (frames, received) = mpsc::sync_channel::<Arc<Vec<u8>>>(60);
        let writer = std::thread::spawn(move || {
            for frame in received {
                stdin.write_all(&frame).map_err(|e| e.to_string())?;
            }
            Ok(())
        });
        let reply = Reply::ok_with(format!(
            "recording {} {}x{}",
            path.display(),
            size.width,
            size.height
        ));
        let number = self.count.get() + 1;
        self.count.set(number);
        *self.current.borrow_mut() = Some(Recording {
            number,
            window: Rc::downgrade(window),
            path,
            size,
            started: Instant::now(),
            written: 0,
            resized: false,
            frames,
            writer,
            stderr,
            child,
        });
        let recorder = self.clone();
        cx.spawn(async move |cx| recorder.capture_loop(number, cx).await)
            .detach();
        reply
    }

    /// `record-stop`.
    pub(crate) fn stop(&self) -> Reply {
        let taken = self.current.borrow_mut().take();
        match taken {
            Some(recording) => recording.finish(),
            None => Reply::err("not recording"),
        }
    }

    /// Whether `window` is being recorded.
    pub(crate) fn records(&self, window: &Rc<WindowShared>) -> bool {
        self.current
            .borrow()
            .as_ref()
            .and_then(|r| r.window.upgrade())
            .is_some_and(|w| Rc::ptr_eq(&w, window))
    }

    /// At exit: finishes a running recording and logs its reply.
    pub(crate) fn close(&self) {
        self.end();
    }

    /// Finishes a running recording nobody will stop, and logs its reply.
    fn end(&self) {
        let taken = self.current.borrow_mut().take();
        if let Some(recording) = taken {
            let path = recording.path.clone();
            eprintln!(
                "[remote] recording {}: {}",
                path.display(),
                recording.finish().text()
            );
        }
    }

    /// Captures the frames of recording `number` until it ends, its window
    /// closes or changes size.
    async fn capture_loop(&self, number: u64, cx: &mut AsyncApp) {
        loop {
            let (window, next, size) = {
                let recording = self.current.borrow();
                match &*recording {
                    Some(r) if r.number == number && !r.resized => {
                        (r.window.upgrade(), r.next_frame(), r.size)
                    }
                    _ => return,
                }
            };
            let Some(window) = window.filter(|w| !w.is_closed()) else {
                self.end();
                return;
            };
            let wait = next.saturating_duration_since(Instant::now());
            if !wait.is_zero() {
                self.background.timer(wait).await;
            }
            // A video has one frame size: once the window changes size the
            // recording keeps the frames it has.
            if window.physical_size() != size {
                if let Some(r) = &mut *self.current.borrow_mut() {
                    r.resized = true;
                }
                return;
            }
            let Some(mut frame) = window.capture(cx) else {
                continue;
            };
            let (mouse, pressed) = window.pointer();
            if let Some(at) = mouse {
                image::draw_pointer(&mut frame, at, window.scale(), pressed.is_some());
            }
            let mut recording = self.current.borrow_mut();
            let Some(recording) = recording.as_mut().filter(|r| r.number == number) else {
                return;
            };
            recording.push(frame);
        }
    }
}

/// A running `record`: frames go through a bounded channel to a thread that
/// writes them to ffmpeg's stdin, so a slow encoder holds the capture back
/// instead of growing memory.
struct Recording {
    number: u64,
    window: Weak<WindowShared>,
    path: PathBuf,
    /// The frame size ffmpeg was told.
    size: Size<u32>,
    started: Instant,
    /// Frames sent so far; frame `n` shows the time `started + n / fps`.
    written: u64,
    /// The window changed size, so no more frames are captured.
    resized: bool,
    frames: mpsc::SyncSender<Arc<Vec<u8>>>,
    writer: std::thread::JoinHandle<Result<(), String>>,
    /// What ffmpeg wrote to stderr, read while it runs so a full pipe cannot
    /// block it.
    stderr: std::thread::JoinHandle<String>,
    child: Child,
}

/// The most of ffmpeg's stderr kept for an error reply.
const STDERR_KEEP: u64 = 64 * 1024;

/// Reads `pipe` to its end on a thread; the first `STDERR_KEEP` bytes are the
/// result, the rest is discarded.
fn drain_stderr(mut pipe: impl Read + Send + 'static) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let _ = pipe.by_ref().take(STDERR_KEEP).read_to_end(&mut kept);
        let _ = std::io::copy(&mut pipe, &mut std::io::sink());
        String::from_utf8_lossy(&kept).into_owned()
    })
}

/// How many frames a video `elapsed` long has: one per started frame time.
fn slots(elapsed: Duration) -> u64 {
    (elapsed.as_secs_f64() * f64::from(RECORD_FPS)).floor() as u64 + 1
}

impl Recording {
    /// When the next frame is due.
    fn next_frame(&self) -> Instant {
        self.started + Duration::from_secs_f64(self.written as f64 / f64::from(RECORD_FPS))
    }

    /// Sends a frame, repeated for every slot a late capture missed, so the
    /// video keeps wall-clock time.
    fn push(&mut self, frame: Frame) {
        let frame = Arc::new(frame.rgba);
        let slots = slots(self.started.elapsed());
        for _ in self.written..slots {
            // A failed writer is reported by `finish`.
            let _ = self.frames.send(frame.clone());
        }
        self.written = self.written.max(slots);
    }

    /// Closes the stream and waits for ffmpeg to write the file.
    fn finish(self) -> Reply {
        let Recording {
            path,
            written,
            resized,
            frames,
            writer,
            stderr,
            mut child,
            ..
        } = self;
        // Closing the channel ends the writer, which drops ffmpeg's stdin.
        drop(frames);
        let wrote = writer
            .join()
            .unwrap_or_else(|_| Err("writer panicked".to_owned()));
        let status = child.wait();
        let stderr = stderr.join().unwrap_or_default();
        let failure = match (wrote, status) {
            (Err(e), _) => Some(e),
            (Ok(()), Err(e)) => Some(e.to_string()),
            (Ok(()), Ok(status)) if !status.success() => Some(status.to_string()),
            (Ok(()), Ok(_)) => None,
        };
        match failure {
            Some(e) => Reply::err(format!("ffmpeg: {e}: {}", stderr.trim())),
            None if resized => Reply::err(format!(
                "window resized during recording: {} has the {written} frames before it",
                path.display()
            )),
            None => Reply::ok_with(format!(
                "{} {written} frames {:.1}s",
                path.display(),
                written as f64 / f64::from(RECORD_FPS)
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stderr_keeps_the_first_64_kib_and_ends() {
        let pipe = std::io::Cursor::new(vec![b'e'; 100 * 1024]);
        let kept = drain_stderr(pipe).join().unwrap();
        assert_eq!(kept.len(), 65536);
    }

    #[test]
    fn slots_count_the_started_frame_times() {
        let ms = Duration::from_millis;
        assert_eq!(slots(ms(0)), 1);
        assert_eq!(slots(ms(33)), 1);
        assert_eq!(slots(ms(34)), 2);
        assert_eq!(slots(Duration::from_secs(1)), 31);
    }
}
