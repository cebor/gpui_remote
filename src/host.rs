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
    App, Application, AsyncApp, BackgroundExecutor, ExternalPaths, FileDropEvent,
    ForegroundExecutor, Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent,
    MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels, Platform, PlatformDispatcher,
    PlatformInput, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, px,
};
use gpui_renderer_wgpu::WgpuHeadlessRenderer;
use smallvec::smallvec;

use crate::args::HostArgs;
use crate::channel::{self, Inflight};
use crate::dispatcher::{Activity, CountingDispatcher, Heartbeat};
use crate::geometry::{Point, Rect, Size};
use crate::image::{self, Frame};
use crate::keys::{key_down_events, key_events, key_up_events};
use crate::platform::{HostShared, HostState, RemotePlatform};
use crate::protocol::{self, Command, Interaction, ProcessCommand, Request, Shot, WindowCommand};
use crate::reply::Reply;
use crate::target::{self, Node, Target};
use crate::window::WindowShared;

pub(crate) const FILE: &str = file!();

/// How long an input command waits for the app to go quiet before it
/// replies, so the next command cannot overtake what the input started.
const SETTLE: Duration = Duration::from_millis(10);
/// The most an input command waits for that quiet.
const SETTLE_MAX: Duration = Duration::from_millis(250);
/// How often `settle` looks.
const SETTLE_POLL: Duration = Duration::from_millis(5);
/// How long only frames may keep `wait-idle` busy before it answers
/// `ok animating`.
const ANIMATING_AFTER: Duration = Duration::from_secs(1);
/// How often `wait-idle` looks.
const IDLE_POLL: Duration = Duration::from_millis(10);
/// How often `wait-for` and `wait-gone` look at the interface.
const TARGET_POLL: Duration = Duration::from_millis(50);
/// How long `quit` lets an app that handles close requests itself take.
const QUIT_GRACE: Duration = Duration::from_secs(5);
/// How long the exit waits for connections to write their last reply.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);
/// How long the exit may take before a watchdog ends the process anyway.
const EXIT_WATCHDOG: Duration = Duration::from_secs(5);
/// The longest side, in physical pixels, of a window and so of a screenshot.
pub(crate) const MAX_PHYSICAL: u32 = 8192;
/// The most pixels a zoomed screenshot may have.
const MAX_ZOOMED_PIXELS: u64 = 64_000_000;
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

/// The frame size of a window of OS-logical `size` at `scale`.
fn physical(size: Size, scale: f32) -> Size<u32> {
    Size::new(
        (size.width * scale).round().max(1.0) as u32,
        (size.height * scale).round().max(1.0) as u32,
    )
}

/// The error for a window whose frame would pass `MAX_PHYSICAL` on a side.
fn too_large(size: Size, scale: f32) -> Option<String> {
    let p = physical(size, scale);
    (p.width > MAX_PHYSICAL || p.height > MAX_PHYSICAL).then(|| {
        format!(
            "too large: physical {}x{} exceeds {MAX_PHYSICAL}",
            p.width, p.height
        )
    })
}

/// The error for a screenshot whose zoomed frame would pass `MAX_ZOOMED_PIXELS`.
fn zoom_too_large(size: Size<u32>, zoom: u32) -> Option<String> {
    let w = u64::from(size.width) * u64::from(zoom);
    let h = u64::from(size.height) * u64::from(zoom);
    (zoom > 1 && w * h > MAX_ZOOMED_PIXELS).then(|| format!("zoom too large: {w}x{h}"))
}

fn gpui_point(p: Point) -> gpui::Point<Pixels> {
    gpui::point(px(p.x), px(p.y))
}

fn our_point(p: gpui::Point<Pixels>) -> Point {
    Point::new(f32::from(p.x), f32::from(p.y))
}

fn gpui_size(s: Size) -> gpui::Size<Pixels> {
    gpui::size(px(s.width), px(s.height))
}

/// `steps` evenly spaced points from `from` (exclusive) to `to` (inclusive).
fn path(from: Point, to: Point, steps: u32) -> impl Iterator<Item = Point> {
    (1..=steps).map(move |i| {
        let t = i as f32 / steps as f32;
        Point::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t)
    })
}

/// `held` without the modifiers in `released`.
fn without(held: Modifiers, released: Modifiers) -> Modifiers {
    Modifiers {
        control: held.control && !released.control,
        alt: held.alt && !released.alt,
        shift: held.shift && !released.shift,
        platform: held.platform && !released.platform,
        function: held.function && !released.function,
    }
}

fn modifiers_changed(modifiers: Modifiers) -> PlatformInput {
    PlatformInput::ModifiersChanged(ModifiersChangedEvent {
        modifiers,
        ..Default::default()
    })
}

/// What a target waiter answers when its window closes: whatever it waited
/// to vanish is gone, whatever it waited for never comes.
fn window_closed(appear: bool) -> Reply {
    if appear {
        Reply::err("window closed")
    } else {
        Reply::ok()
    }
}

/// The reply a target waiter gives now, or `None` while it keeps waiting.
fn target_state(nodes: &[Node], target: &Target, appear: bool) -> Option<Reply> {
    let first: Option<Rect> = nodes
        .iter()
        .filter(|n| target.matches(n))
        .find_map(|n| n.visible);
    match (appear, first) {
        (true, Some(visible)) => Some(Reply::ok_with(target::rect_words(visible))),
        (false, None) => Some(Reply::ok()),
        _ => None,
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
        self.windows()
            .iter()
            .any(|w| w.state.borrow().frame_pending)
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

    /// Waits until the app has been quiet for `SETTLE` and no frame is
    /// pending, at most `SETTLE_MAX`.
    async fn settle(&self) {
        let start = Instant::now();
        loop {
            let now = Instant::now();
            if now >= start + SETTLE_MAX {
                return;
            }
            let quiet =
                now.saturating_duration_since(self.shared.activity.last().max(start)) >= SETTLE;
            if quiet && !self.frame_pending_any() {
                return;
            }
            self.sleep(SETTLE_POLL).await;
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
                let state = window.state.borrow();
                format!(
                    "{} {}x{} scale {} title=\"{}\"",
                    i + 1,
                    size.width,
                    size.height,
                    state.scale,
                    target::escape_full(&state.title)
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
                window.state.borrow().scale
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

    /// `ok idle` once nothing but heartbeats happened for the quiet time, no
    /// frame is pending and no background task runs; `ok animating` when
    /// only frames kept it busy for another second; `err timeout` once the
    /// timeout has passed on top of the quiet time.
    async fn wait_idle(&self, quiet: Duration, timeout: Duration) -> Reply {
        let since = Instant::now();
        loop {
            let now = Instant::now();
            let quiet_at = self.shared.activity.last().max(since) + quiet;
            let busy = self.shared.activity.busy(now);
            if now >= quiet_at && !self.frame_pending_any() && !busy {
                return Reply::ok_with("idle");
            }
            if now >= quiet_at + ANIMATING_AFTER && !busy {
                return Reply::ok_with("animating");
            }
            if now >= since + quiet + timeout {
                return Reply::err("timeout");
            }
            self.sleep(IDLE_POLL).await;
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

    /// Delivers events one at a time, letting the app settle after each, the
    /// way a hand moves a mouse.
    async fn input(&self, window: &WindowShared, events: Vec<PlatformInput>) -> Reply {
        for event in events {
            if window.state.borrow().closed {
                break;
            }
            window.dispatch(event);
            self.settle().await;
        }
        Reply::ok()
    }

    fn mouse(&self, window: &WindowShared) -> gpui::Point<Pixels> {
        window.state.borrow().mouse.unwrap_or_default()
    }

    fn moved(&self, window: &WindowShared, to: Point) -> PlatformInput {
        PlatformInput::MouseMove(MouseMoveEvent {
            position: gpui_point(to),
            pressed_button: window.state.borrow().pressed,
            modifiers: self.held(),
        })
    }

    fn pressed(
        &self,
        at: gpui::Point<Pixels>,
        button: MouseButton,
        modifiers: Modifiers,
        click_count: usize,
    ) -> PlatformInput {
        PlatformInput::MouseDown(MouseDownEvent {
            button,
            position: at,
            modifiers,
            click_count,
            first_mouse: false,
        })
    }

    fn released(
        &self,
        at: gpui::Point<Pixels>,
        button: MouseButton,
        modifiers: Modifiers,
        click_count: usize,
    ) -> PlatformInput {
        PlatformInput::MouseUp(MouseUpEvent {
            button,
            position: at,
            modifiers,
            click_count,
        })
    }

    async fn click(
        &self,
        window: &WindowShared,
        at: Point,
        button: MouseButton,
        modifiers: Modifiers,
    ) -> Reply {
        let held = self.held();
        let with = held | modifiers;
        let at = gpui_point(at);
        let mut events = Vec::new();
        if modifiers.modified() {
            events.push(modifiers_changed(with));
        }
        events.push(PlatformInput::MouseMove(MouseMoveEvent {
            position: at,
            pressed_button: None,
            modifiers: with,
        }));
        events.push(self.pressed(at, button, with, 1));
        events.push(self.released(at, button, with, 1));
        if modifiers.modified() {
            events.push(modifiers_changed(held));
        }
        self.input(window, events).await
    }

    /// Moves along `points`, one every `interval`, or settling after each
    /// when `interval` is zero.
    async fn glide(
        &self,
        window: &WindowShared,
        points: Vec<Point>,
        pressed: Option<MouseButton>,
        interval: Duration,
    ) {
        let start = Instant::now();
        for (i, at) in (1u32..).zip(points) {
            if window.state.borrow().closed {
                return;
            }
            window.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
                position: gpui_point(at),
                pressed_button: pressed,
                modifiers: self.held(),
            }));
            if interval.is_zero() {
                self.settle().await;
            } else {
                let due = start + interval * i;
                let wait = due.saturating_duration_since(Instant::now());
                if !wait.is_zero() {
                    self.sleep(wait).await;
                }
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
                Reply::ok_with(format!(
                    "{} {} {}",
                    size.width,
                    size.height,
                    window.state.borrow().scale
                ))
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
            W::Resize(size) => {
                let (min_size, scale) = {
                    let state = window.state.borrow();
                    (state.min_size, state.scale)
                };
                let size = crate::window::clamp(gpui_size(size), min_size);
                let size = Size::new(f32::from(size.width), f32::from(size.height));
                if let Some(e) = too_large(size, scale) {
                    return Reply::err(e);
                }
                window.state.borrow_mut().size = gpui_size(size);
                window.fire_resize();
                self.settle().await;
                Reply::ok_with(format!("{} {}", size.width, size.height))
            }
            W::Scale(scale) => {
                if let Some(e) = too_large(window.logical_size(), scale) {
                    return Reply::err(e);
                }
                window.state.borrow_mut().scale = scale;
                window.fire_resize();
                self.settle().await;
                Reply::ok()
            }
        }
    }

    /// An action on or a lookup in one window's widgets.
    async fn interaction(
        &self,
        window: &Rc<WindowShared>,
        interaction: Interaction,
        cx: &mut AsyncApp,
    ) -> Reply {
        use Interaction as I;
        match interaction {
            I::Move { to, over } if over.is_zero() => {
                let event = self.moved(window, to);
                self.input(window, vec![event]).await
            }
            I::Move { to, over } => {
                let from = window.state.borrow().mouse.map_or(to, our_point);
                let steps = u32::try_from(over.as_millis() / 16)
                    .unwrap_or(u32::MAX)
                    .max(1);
                let pressed = window.state.borrow().pressed;
                self.glide(
                    window,
                    path(from, to, steps).collect(),
                    pressed,
                    over / steps,
                )
                .await;
                self.settle().await;
                Reply::ok()
            }
            I::Down(button) => {
                let event = self.pressed(self.mouse(window), button, self.held(), 1);
                self.input(window, vec![event]).await
            }
            I::Up(button) => {
                let event = self.released(self.mouse(window), button, self.held(), 1);
                self.input(window, vec![event]).await
            }
            I::Click(at, button, modifiers) => self.click(window, at, button, modifiers).await,
            I::DoubleClick(at) => {
                let held = self.held();
                let p = gpui_point(at);
                let events = vec![
                    self.moved(window, at),
                    self.pressed(p, MouseButton::Left, held, 1),
                    self.released(p, MouseButton::Left, held, 1),
                    self.pressed(p, MouseButton::Left, held, 2),
                    self.released(p, MouseButton::Left, held, 2),
                ];
                self.input(window, events).await
            }
            I::Drag {
                from,
                to,
                steps,
                over,
            } => {
                let held = self.held();
                let start = vec![
                    self.moved(window, from),
                    self.pressed(gpui_point(from), MouseButton::Left, held, 1),
                ];
                let _ = self.input(window, start).await;
                self.glide(
                    window,
                    path(from, to, steps).collect(),
                    Some(MouseButton::Left),
                    over / steps,
                )
                .await;
                let release = self.released(gpui_point(to), MouseButton::Left, held, 1);
                self.input(window, vec![release]).await
            }
            I::Scroll { at, dx, dy } => {
                let events = vec![
                    self.moved(window, at),
                    PlatformInput::Scroll(ScrollEvent {
                        position: gpui_point(at),
                        delta: ScrollDelta::Lines(gpui::point(dx, dy)),
                        modifiers: self.held(),
                        touch_phase: TouchPhase::Moved,
                        source: ScrollSource::Pointer,
                    }),
                ];
                self.input(window, events).await
            }
            I::Key(keystroke) => {
                let events = key_events(&keystroke, self.held());
                self.input(window, events).await
            }
            I::KeyDown(keystroke) => {
                let held = self.held() | keystroke.modifiers;
                self.shared.state.borrow_mut().held = held;
                self.input(window, key_down_events(&keystroke, held)).await
            }
            I::KeyUp(keystroke) => {
                let held = without(self.held(), keystroke.modifiers);
                self.shared.state.borrow_mut().held = held;
                self.input(window, key_up_events(&keystroke, held)).await
            }
            I::Type(keystrokes) => {
                let held = self.held();
                let events = keystrokes
                    .iter()
                    .flat_map(|k| key_events(k, held))
                    .collect();
                self.input(window, events).await
            }
            I::Tap { target, nth } => {
                let Some(nodes) = window.inventory(cx) else {
                    return Reply::err("window closed");
                };
                match target::pick(&nodes, &target, nth) {
                    Ok(node) => {
                        let (x, y) = target::centre(node.rect());
                        let _ = self
                            .click(
                                window,
                                Point::new(x, y),
                                MouseButton::Left,
                                Modifiers::none(),
                            )
                            .await;
                        Reply::ok_with(format!("{x} {y}"))
                    }
                    Err(e) => Reply::err(e),
                }
            }
            I::Hover { target, nth } => {
                let Some(nodes) = window.inventory(cx) else {
                    return Reply::err("window closed");
                };
                match target::pick(&nodes, &target, nth) {
                    Ok(node) => {
                        let (x, y) = target::centre(node.rect());
                        let event = self.moved(window, Point::new(x, y));
                        let _ = self.input(window, vec![event]).await;
                        Reply::ok_with(format!("{x} {y}"))
                    }
                    Err(e) => Reply::err(e),
                }
            }
            I::Find { target, nth } => {
                let Some(nodes) = window.inventory(cx) else {
                    return Reply::err("window closed");
                };
                match target::pick(&nodes, &target, nth) {
                    Ok(node) => Reply::ok_with(target::rect_words(node.rect())),
                    Err(e) => Reply::err(e),
                }
            }
            I::FindAll(target) => {
                let Some(nodes) = window.inventory(cx) else {
                    return Reply::err("window closed");
                };
                let lines: Vec<String> = nodes
                    .iter()
                    .filter(|n| target.matches(n))
                    .map(|n| {
                        let words = target::rect_words(n.rect());
                        if n.visible.is_some() {
                            words
                        } else {
                            format!("{words} hidden")
                        }
                    })
                    .collect();
                if lines.is_empty() {
                    Reply::err(target::not_found(&nodes, &target))
                } else {
                    Reply::list(lines)
                }
            }
            I::Focused => {
                let Some(nodes) = window.inventory(cx) else {
                    return Reply::err("window closed");
                };
                match nodes.iter().find(|n| n.focused) {
                    Some(node) => match node.visible {
                        Some(visible) => Reply::ok_with(target::rect_words(visible)),
                        None => {
                            Reply::err(format!("not visible: {}", target::rect_words(node.bounds)))
                        }
                    },
                    None => Reply::err("none"),
                }
            }
            I::Tree { all } => {
                let Some(nodes) = window.inventory(cx) else {
                    return Reply::err("window closed");
                };
                let lines = target::filtered(&nodes, all)
                    .iter()
                    .enumerate()
                    .map(|(i, node)| target::node_line(i + 1, node))
                    .collect();
                Reply::list(lines)
            }
            I::Drop(path) => {
                let position = window.state.borrow().mouse.unwrap_or_else(|| {
                    let size = window.logical_size();
                    gpui_point(Point::new(size.width / 2.0, size.height / 2.0))
                });
                // The pointer comes into the window with the file, so the
                // window is back in pointer mode after any typing (gpui
                // ignores hover, and so drop targets, after a key press).
                let events = vec![
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: None,
                        modifiers: self.held(),
                    }),
                    PlatformInput::FileDrop(FileDropEvent::Entered {
                        position,
                        paths: ExternalPaths(smallvec![path]),
                    }),
                    PlatformInput::FileDrop(FileDropEvent::Submit { position }),
                ];
                self.input(window, events).await
            }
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
                return window_closed(appear);
            };
            if let Some(answer) = target_state(&nodes, &target, appear) {
                return answer;
            }
            if Instant::now() >= deadline {
                return Reply::err("timeout");
            }
            self.sleep(TARGET_POLL).await;
        }
    }

    /// Render, annotate, crop, zoom, write.
    async fn screenshot(&self, window: &WindowShared, shot: Shot, cx: &mut AsyncApp) -> Reply {
        let scale = window.state.borrow().scale;
        let mouse = window.state.borrow().mouse;
        if shot.no_pointer
            && let Some(position) = mouse
        {
            window.dispatch(PlatformInput::MouseExited(MouseExitEvent {
                position,
                pressed_button: None,
                modifiers: self.held(),
            }));
        }
        let frame = window.capture(cx);
        let nodes = if shot.annotate {
            window.inventory(cx)
        } else {
            None
        };
        if shot.no_pointer
            && let Some(position) = mouse
        {
            window.dispatch(PlatformInput::MouseMove(MouseMoveEvent {
                position,
                pressed_button: None,
                modifiers: self.held(),
            }));
        }
        let Some(mut frame) = frame else {
            return Reply::err("window closed");
        };
        let mut lines = Vec::new();
        if let Some(nodes) = &nodes {
            let shown = target::filtered(nodes, false);
            let mut boxes = Vec::new();
            for (i, node) in shown.iter().enumerate() {
                if let Some(visible) = node.visible {
                    boxes.push((i + 1, visible, node.kind.color()));
                    lines.push(target::node_line(i + 1, node));
                }
            }
            image::annotate(&mut frame, &boxes, scale);
        }
        if let Some(rect) = shot.crop {
            frame = match image::crop(&frame, rect, scale) {
                Ok(frame) => frame,
                Err(e) => return Reply::err(e),
            };
        }
        if let Some(e) = zoom_too_large(frame.size, shot.zoom) {
            return Reply::err(e);
        }
        let frame = image::zoom(&frame, shot.zoom);
        if let Err(e) = image::write_png(&shot.path, &frame) {
            return Reply::err(format!("{}: {e}", shot.path.display()));
        }
        Reply::ok_lines(
            format!(
                "{} {}x{} scale {scale}",
                shot.path.display(),
                frame.size.width,
                frame.size.height
            ),
            lines,
        )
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
            let window = window.filter(|w| !w.state.borrow().closed);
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
            let (mouse, pressed, scale) = {
                let state = window.state.borrow();
                (state.mouse, state.pressed.is_some(), state.scale)
            };
            if let Some(at) = mouse {
                image::draw_pointer(&mut frame, our_point(at), scale, pressed);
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
    fn too_large_checks_the_physical_size() {
        assert_eq!(too_large(Size::new(8192.0, 1.0), 1.0), None);
        assert_eq!(
            too_large(Size::new(8193.0, 1.0), 1.0).as_deref(),
            Some("too large: physical 8193x1 exceeds 8192")
        );
        assert_eq!(too_large(Size::new(4096.0, 4096.0), 2.0), None);
        assert!(too_large(Size::new(4097.0, 10.0), 2.0).is_some());
    }

    #[test]
    fn zoom_too_large_checks_the_zoomed_pixels() {
        assert_eq!(zoom_too_large(Size::new(1100, 720), 8), None);
        assert_eq!(
            zoom_too_large(Size::new(2200, 1440), 8).as_deref(),
            Some("zoom too large: 17600x11520")
        );
        assert_eq!(zoom_too_large(Size::new(8192, 8192), 1), None);
    }

    #[test]
    fn releasing_keeps_the_other_modifiers() {
        let held = Modifiers::control_shift();
        assert_eq!(without(held, Modifiers::shift()), Modifiers::control());
        assert_eq!(without(held, held), Modifiers::none());
    }

    #[test]
    fn stderr_keeps_the_first_64_kib_and_ends() {
        let pipe = std::io::Cursor::new(vec![b'e'; 100 * 1024]);
        let kept = drain_stderr(pipe).join().unwrap();
        assert_eq!(kept.len(), 65536);
    }
}
