//! The headless host: gpui runs on the remote platform, a foreground task
//! takes the control requests, and each request runs as its own task, so a
//! `wait-idle` does not hold up another client. Input reaches the app through
//! the window's input callback exactly as a platform window delivers it.
//! Screenshots render the current frame with the real wgpu renderer; a
//! recording additionally paints the pointer.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use gpui::{
    App, Application, AsyncApp, BackgroundExecutor, ForegroundExecutor, Modifiers, MouseExitEvent,
    MouseMoveEvent, Platform, PlatformDispatcher, PlatformInput,
};
use gpui_renderer_wgpu::WgpuHeadlessRenderer;

use crate::args::HostArgs;
use crate::channel::{self, Inflight};
use crate::dispatcher::{Activity, CountingDispatcher, Heartbeat};
use crate::geometry::Size;
use crate::image::{self, Frame};
use crate::interact;
use crate::platform::{HostShared, HostState, RemotePlatform};
use crate::protocol::{self, Command, Interaction, ProcessCommand, Request, Shot, WindowCommand};
use crate::reply::Reply;
use crate::target::{self, Target};
use crate::waits::{self, Seen};
use crate::window::WindowShared;

/// How long `quit` lets an app that handles close requests itself take.
const QUIT_GRACE: Duration = Duration::from_secs(5);
/// How long the exit waits for connections to write their last reply.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);
/// How long the exit may take before a watchdog ends the process anyway.
const EXIT_WATCHDOG: Duration = Duration::from_secs(5);
/// Frame rate of `record`.
const RECORD_FPS: u32 = 30;

/// Runs a custom command against the app.
pub(crate) type Run = Box<dyn Fn(&str, &mut App) -> Result<(), String>>;

/// A command an app registered with `Remote::command`.
pub(crate) struct Custom {
    pub(crate) name: &'static str,
    pub(crate) summary: &'static str,
    pub(crate) run: Run,
}

/// What the app adds to the host.
pub(crate) struct Hooks {
    pub(crate) heartbeat: Heartbeat,
    pub(crate) commands: Vec<Custom>,
}

type ReplyTx = mpsc::Sender<Reply>;

/// The replies not sent yet; `quit`'s wait for the exit.
#[derive(Default)]
struct Pending {
    next_id: u64,
    map: HashMap<u64, ReplyTx>,
    quit: Vec<u64>,
}

struct Host {
    shared: Rc<HostShared>,
    commands: Vec<Custom>,
    pending: RefCell<Pending>,
    recording: RefCell<Option<Recording>>,
    /// Numbers the recordings, so a capture loop knows its own.
    recordings: Cell<u64>,
    quit_deadline: Cell<Option<Instant>>,
    forced: Cell<bool>,
    requests: async_channel::Receiver<(Request, ReplyTx)>,
}

/// Runs the app headless until it quits, then ends the process.
pub(crate) fn run(
    application: impl FnOnce(Rc<dyn Platform>) -> Application,
    init: impl FnOnce(&mut App) + 'static,
    hooks: Hooks,
    args: HostArgs,
) -> ! {
    let inner = gpui_platform::current_platform(true);
    let activity = Arc::new(Activity::new(hooks.heartbeat));
    let dispatcher: Arc<dyn PlatformDispatcher> = Arc::new(CountingDispatcher::new(
        inner.background_executor().dispatcher().clone(),
        activity.clone(),
    ));
    let foreground = ForegroundExecutor::new(dispatcher.clone());
    let background = BackgroundExecutor::new(dispatcher);
    // No fallback: a renderer that is not gpui's would hide exactly what a
    // screenshot is taken to check.
    if let Err(e) = WgpuHeadlessRenderer::new() {
        eprintln!("[remote] no wgpu adapter available: {e:#}");
        std::process::exit(1);
    }
    let listener = match channel::bind(&args.control) {
        Ok(listener) => listener,
        Err(e) => {
            eprintln!("[remote] cannot listen on {}: {e}", args.control.display());
            std::process::exit(1);
        }
    };
    let (requests_tx, requests) = async_channel::unbounded::<(Request, ReplyTx)>();
    let inflight = Arc::new(Inflight::default());
    let answer: channel::Answer = Arc::new(move |line: &str| answer(line, &requests_tx));
    listener.spawn(answer, inflight.clone());
    eprintln!("[remote] listening on {}", args.control.display());

    let shared = Rc::new(HostShared {
        state: RefCell::new(HostState::new(
            args.size,
            args.scale,
            args.appearance,
            args.clipboard.clone(),
        )),
        foreground,
        background,
        activity,
    });
    let host = Rc::new(Host {
        shared: shared.clone(),
        commands: hooks.commands,
        pending: RefCell::default(),
        recording: RefCell::new(None),
        recordings: Cell::new(0),
        quit_deadline: Cell::new(None),
        forced: Cell::new(false),
        requests,
    });
    let platform = Rc::new(RemotePlatform { inner, shared });
    let serving = host.clone();
    application(platform).run(move |cx| {
        cx.spawn(async move |cx| {
            while let Ok((request, reply)) = serving.requests.recv().await {
                let id = serving.register(reply);
                let host = serving.clone();
                cx.spawn(async move |cx| {
                    if let Some(answer) = host.handle(request, id, cx).await {
                        host.reply(id, answer);
                    }
                })
                .detach();
            }
        })
        .detach();
        init(cx);
    });
    host.close();
    inflight.drain(DRAIN_TIMEOUT);
    channel::cleanup(&args.control);
    std::thread::spawn(|| {
        std::thread::sleep(EXIT_WATCHDOG);
        std::process::exit(0)
    });
    drop(host);
    std::process::exit(0)
}

/// Has the host answer one command line; blocks until it has.
fn answer(line: &str, requests: &async_channel::Sender<(Request, ReplyTx)>) -> Reply {
    match Request::parse(line) {
        Err(e) => Reply::err(e),
        Ok(request) => {
            let (reply_tx, reply_rx) = mpsc::channel();
            if requests.send_blocking((request, reply_tx)).is_err() {
                Reply::err("exiting")
            } else {
                reply_rx.recv().unwrap_or_else(|_| Reply::err("exiting"))
            }
        }
    }
}

fn app_name() -> String {
    std::env::args_os()
        .next()
        .and_then(|a| {
            Path::new(&a)
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "app".to_owned())
}

impl Host {
    fn register(&self, reply: ReplyTx) -> u64 {
        let mut pending = self.pending.borrow_mut();
        let id = pending.next_id;
        pending.next_id += 1;
        pending.map.insert(id, reply);
        id
    }

    fn reply(&self, id: u64, answer: Reply) {
        if let Some(reply) = self.pending.borrow_mut().map.remove(&id) {
            let _ = reply.send(answer);
        }
    }

    /// Answers everything still waiting once the app has quit.
    fn close(&self) {
        self.requests.close();
        let bye = if self.forced.get() {
            Reply::ok_with("forced")
        } else {
            Reply::ok()
        };
        let mut pending = std::mem::take(&mut *self.pending.borrow_mut());
        for id in pending.quit.drain(..) {
            if let Some(reply) = pending.map.remove(&id) {
                let _ = reply.send(bye.clone());
            }
        }
        for (_, reply) in pending.map.drain() {
            let _ = reply.send(Reply::err("exiting"));
        }
        while let Ok((_, reply)) = self.requests.try_recv() {
            let _ = reply.send(Reply::err("exiting"));
        }
        if let Some(recording) = self.recording.borrow_mut().take() {
            let path = recording.path.clone();
            eprintln!(
                "[remote] recording {}: {}",
                path.display(),
                recording.finish().text()
            );
        }
    }

    async fn sleep(&self, duration: Duration) {
        self.shared.background.timer(duration).await;
    }

    fn windows(&self) -> Vec<Rc<WindowShared>> {
        self.shared.state.borrow().windows.clone()
    }

    fn frame_pending_any(&self) -> bool {
        self.windows().iter().any(|w| w.frame_pending())
    }

    fn held(&self) -> Modifiers {
        self.shared.state.borrow().held
    }

    /// The window a command addresses: its 1-based number, the oldest
    /// without one.
    fn resolve(&self, number: Option<usize>) -> Result<Rc<WindowShared>, String> {
        let windows = self.windows();
        if windows.is_empty() {
            return Err("no window open".to_owned());
        }
        let n = number.unwrap_or(1);
        n.checked_sub(1)
            .and_then(|i| windows.get(i).cloned())
            .ok_or_else(|| format!("no window {n} (open: 1..{}, see windows)", windows.len()))
    }

    /// What the idle waits read now.
    fn seen(&self) -> Seen {
        let now = Instant::now();
        Seen {
            now,
            last: self.shared.activity.last(),
            busy: self.shared.activity.busy(now),
            frame_pending: self.frame_pending_any(),
        }
    }

    /// Waits until the app has settled after an input (`waits::settled`).
    async fn settle(&self) {
        let start = Instant::now();
        while !waits::settled(start, self.seen()) {
            self.sleep(waits::SETTLE_POLL).await;
        }
    }

    /// Answers one request; `None` when the answer comes later (`quit`).
    async fn handle(
        self: &Rc<Self>,
        request: Request,
        id: u64,
        cx: &mut AsyncApp,
    ) -> Option<Reply> {
        let Request { window, command } = request;
        let answer = match command {
            Command::Process(command) => return self.process(command, window, id, cx).await,
            Command::Window(command) => match self.resolve(window) {
                Ok(window) => self.window_command(&window, command, cx).await,
                Err(e) => Reply::err(e),
            },
            Command::Interaction(interaction) => match self.resolve(window) {
                Ok(window) => self.interaction(&window, interaction, cx).await,
                Err(e) => Reply::err(e),
            },
        };
        Some(answer)
    }

    /// A command about the process, not a window: it ignores the selector
    /// (`info` reads it). `None` when the answer comes later (`quit`).
    async fn process(
        self: &Rc<Self>,
        command: ProcessCommand,
        window: Option<usize>,
        id: u64,
        cx: &mut AsyncApp,
    ) -> Option<Reply> {
        use ProcessCommand as P;
        let answer = match command {
            P::Help => self.help(),
            P::Windows => self.list_windows(),
            P::Info => self.info(window),
            P::WaitIdle { quiet, timeout } => self.wait_idle(quiet, timeout).await,
            P::RecordStop => match self.recording.borrow_mut().take() {
                Some(recording) => recording.finish(),
                None => Reply::err("not recording"),
            },
            P::Appearance(appearance) => {
                self.shared.state.borrow_mut().appearance = appearance;
                for window in self.windows() {
                    window.fire_appearance_changed();
                }
                self.settle().await;
                Reply::ok()
            }
            P::Clip => {
                let text = self
                    .shared
                    .state
                    .borrow()
                    .clipboard
                    .as_ref()
                    .and_then(|item| item.text());
                match text {
                    Some(text) if !text.is_empty() => Reply::ok_with(text),
                    _ => Reply::ok(),
                }
            }
            P::ClipSet(text) => {
                self.shared.state.borrow_mut().clipboard =
                    Some(gpui::ClipboardItem::new_string(text));
                Reply::ok()
            }
            P::Quit => {
                self.pending.borrow_mut().quit.push(id);
                self.quit(cx);
                return None;
            }
            P::Custom { name, args } => self.custom(&name, &args, cx).await,
        };
        Some(answer)
    }

    fn help(&self) -> Reply {
        let mut lines: Vec<String> = protocol::help_lines().collect();
        lines.extend(protocol::help_footer());
        lines.extend(
            self.commands
                .iter()
                .map(|c| format!("custom: {} - {}", c.name, c.summary)),
        );
        Reply::ok_lines("", lines)
    }

    /// `ok N`, then `INDEX WxH scale S title="TITLE"` for each open window.
    fn list_windows(&self) -> Reply {
        let lines = self
            .windows()
            .iter()
            .enumerate()
            .map(|(i, window)| {
                let size = window.logical_size();
                format!(
                    "{} {}x{} scale {} title=\"{}\"",
                    i + 1,
                    size.width,
                    size.height,
                    window.scale(),
                    target::escape_full(&window.title())
                )
            })
            .collect();
        Reply::list(lines)
    }

    fn info(&self, window: Option<usize>) -> Reply {
        let window = match self.resolve(window) {
            Ok(window) => Some(window),
            // An app may have no window yet.
            Err(_) if window.is_none() => None,
            Err(e) => return Reply::err(e),
        };
        let size = window.map_or_else(String::new, |window| {
            let size = window.logical_size();
            format!(
                " size {}x{} scale {}",
                size.width,
                size.height,
                window.scale()
            )
        });
        let state = self.shared.state.borrow();
        Reply::ok_with(format!(
            "pid {} app {}{size} appearance {} backend wgpu windows {}",
            std::process::id(),
            app_name(),
            state.appearance.name(),
            state.windows.len()
        ))
    }

    /// Looks until `waits::idle` answers.
    async fn wait_idle(&self, quiet: Duration, timeout: Duration) -> Reply {
        let since = Instant::now();
        loop {
            if let Some(reply) = waits::idle(since, quiet, timeout, self.seen()) {
                return reply;
            }
            self.sleep(waits::IDLE_POLL).await;
        }
    }

    /// Closes every window the way its close button would; the app quits
    /// with its last window or by itself. Ends the process at the deadline
    /// if the app holds on.
    fn quit(self: &Rc<Self>, cx: &mut AsyncApp) {
        let windows = self.windows();
        if windows.is_empty() {
            cx.update(|cx| cx.quit());
        } else {
            for window in windows {
                window.request_close();
            }
        }
        if self.quit_deadline.get().is_none() {
            self.quit_deadline.set(Some(Instant::now() + QUIT_GRACE));
            let host = self.clone();
            cx.spawn(async move |cx| {
                host.sleep(QUIT_GRACE).await;
                host.forced.set(true);
                cx.update(|cx| cx.quit());
            })
            .detach();
        }
    }

    /// Runs a registered command against the app.
    async fn custom(&self, name: &str, args: &str, cx: &mut AsyncApp) -> Reply {
        let Some(command) = self.commands.iter().find(|c| c.name == name) else {
            return Reply::err(format!("unknown command \"{name}\" (see help)"));
        };
        match cx.update(|cx| (command.run)(args, cx)) {
            Err(e) => Reply::err(format!("{name}: {e}")),
            Ok(()) => {
                self.shared.activity.touch();
                self.settle().await;
                Reply::ok()
            }
        }
    }
    /// A command that needs one window's state or renderer.
    async fn window_command(
        self: &Rc<Self>,
        window: &Rc<WindowShared>,
        command: WindowCommand,
        cx: &mut AsyncApp,
    ) -> Reply {
        use WindowCommand as W;
        match command {
            W::Size => {
                let size = window.logical_size();
                Reply::ok_with(format!("{} {} {}", size.width, size.height, window.scale()))
            }
            W::WaitFor { target, timeout } => {
                self.wait_target(window, target, true, timeout, cx).await
            }
            W::WaitGone { target, timeout } => {
                self.wait_target(window, target, false, timeout, cx).await
            }
            W::Screenshot(shot) => self.screenshot(window, shot, cx).await,
            W::Record(path) => self.record(window, path, cx),
            // A video has one frame size.
            W::Resize(_) | W::Scale(_) if self.recording_of(window) => {
                Reply::err("stop the recording first")
            }
            W::Resize(size) => match window.resize_to(size) {
                Ok(size) => {
                    self.settle().await;
                    Reply::ok_with(format!("{} {}", size.width, size.height))
                }
                Err(e) => Reply::err(e),
            },
            W::Scale(scale) => match window.set_scale(scale) {
                Ok(()) => {
                    self.settle().await;
                    Reply::ok()
                }
                Err(e) => Reply::err(e),
            },
        }
    }

    /// An action on or a lookup in one window's widgets, as `interact::plan`
    /// lays it out.
    async fn interaction(
        &self,
        window: &Rc<WindowShared>,
        interaction: Interaction,
        cx: &mut AsyncApp,
    ) -> Reply {
        let (pointer, pressed) = window.pointer();
        let plan = interact::plan(
            interaction,
            self.held(),
            pointer,
            pressed,
            window.logical_size(),
            || window.inventory(cx),
        );
        self.shared.state.borrow_mut().held = plan.held;
        self.deliver(window, plan.events, plan.interval).await;
        plan.reply
    }

    /// Delivers `events` as a hand would: settling after each when
    /// `interval` is zero, otherwise one every `interval` and settling after
    /// the last. Stops when the window closes.
    async fn deliver(&self, window: &WindowShared, events: Vec<PlatformInput>, interval: Duration) {
        let start = Instant::now();
        let mut sent = false;
        for (i, event) in (0u32..).zip(events) {
            if window.is_closed() {
                break;
            }
            if interval.is_zero() {
                window.dispatch(event);
                self.settle().await;
            } else {
                let wait = (start + interval * i).saturating_duration_since(Instant::now());
                if !wait.is_zero() {
                    self.sleep(wait).await;
                }
                window.dispatch(event);
            }
            sent = true;
        }
        if sent && !interval.is_zero() {
            self.settle().await;
        }
    }

    async fn wait_target(
        &self,
        window: &WindowShared,
        target: Target,
        appear: bool,
        timeout: Duration,
        cx: &mut AsyncApp,
    ) -> Reply {
        let deadline = Instant::now() + timeout;
        loop {
            let Some(nodes) = window.inventory(cx) else {
                return waits::window_closed(appear);
            };
            if let Some(answer) = waits::target_state(&nodes, &target, appear) {
                return answer;
            }
            if Instant::now() >= deadline {
                return Reply::err("timeout");
            }
            self.sleep(waits::TARGET_POLL).await;
        }
    }

    /// Render, annotate, crop, zoom, write.
    async fn screenshot(&self, window: &WindowShared, shot: Shot, cx: &mut AsyncApp) -> Reply {
        let scale = window.scale();
        let mouse = window.pointer().0;
        if shot.no_pointer
            && let Some(position) = mouse
        {
            window.dispatch(PlatformInput::MouseExited(MouseExitEvent {
                position: position.into(),
                pressed_button: None,
                modifiers: self.held(),
            }));
        }
        let frame = window.capture(cx);
        let nodes = if shot.annotate {
            window.inventory(cx).unwrap_or_default()
        } else {
            Vec::new()
        };
        if shot.no_pointer
            && let Some(position) = mouse
        {
            window.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
                position: position.into(),
                pressed_button: None,
                modifiers: self.held(),
            }));
        }
        let Some(frame) = frame else {
            return Reply::err("window closed");
        };
        image::screenshot(frame, scale, &shot, &nodes)
    }

    fn recording_of(&self, window: &Rc<WindowShared>) -> bool {
        self.recording
            .borrow()
            .as_ref()
            .and_then(|r| r.window.upgrade())
            .is_some_and(|w| Rc::ptr_eq(&w, window))
    }

    /// Starts ffmpeg on a raw RGBA stream of the frames the capture task renders.
    fn record(
        self: &Rc<Self>,
        window: &Rc<WindowShared>,
        path: PathBuf,
        cx: &mut AsyncApp,
    ) -> Reply {
        if let Some(recording) = &*self.recording.borrow() {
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
        let number = self.recordings.get() + 1;
        self.recordings.set(number);
        *self.recording.borrow_mut() = Some(Recording {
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
        let host = self.clone();
        cx.spawn(async move |cx| host.capture_loop(number, cx).await)
            .detach();
        reply
    }

    /// Captures the frames of recording `number` until it ends, its window
    /// closes or changes size.
    async fn capture_loop(&self, number: u64, cx: &mut AsyncApp) {
        loop {
            let (window, next, size) = {
                let recording = self.recording.borrow();
                match &*recording {
                    Some(r) if r.number == number && !r.resized => {
                        (r.window.upgrade(), r.next_frame(), r.size)
                    }
                    _ => return,
                }
            };
            let window = window.filter(|w| !w.is_closed());
            let Some(window) = window else {
                if let Some(recording) = self.recording.borrow_mut().take() {
                    let path = recording.path.clone();
                    eprintln!(
                        "[remote] recording {}: {}",
                        path.display(),
                        recording.finish().text()
                    );
                }
                return;
            };
            let wait = next.saturating_duration_since(Instant::now());
            if !wait.is_zero() {
                self.sleep(wait).await;
            }
            // A video has one frame size: once the window changes size the
            // recording keeps the frames it has.
            if window.physical_size() != size {
                if let Some(r) = &mut *self.recording.borrow_mut() {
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
            let mut recording = self.recording.borrow_mut();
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
    window: std::rc::Weak<WindowShared>,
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

impl Recording {
    /// When the next frame is due.
    fn next_frame(&self) -> Instant {
        self.started + Duration::from_secs_f64(self.written as f64 / f64::from(RECORD_FPS))
    }

    /// Sends a frame, repeated for every slot a late capture missed, so the
    /// video keeps wall-clock time.
    fn push(&mut self, frame: Frame) {
        let frame = Arc::new(frame.rgba);
        let slots = ((Instant::now() - self.started).as_secs_f64() * f64::from(RECORD_FPS)).floor()
            as u64
            + 1;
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
}
