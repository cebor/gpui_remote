//! The pretend window: it keeps gpui's callbacks, renders a frame only when
//! the host asks for one, and keeps the accessibility tree of the last drawn
//! frame for the inventory.
//!
//! Every callback into gpui runs from a foreground task of the host or of
//! this file, never while gpui is updating: gpui's callbacks update the app
//! themselves and would find it borrowed.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use gpui::{
    A11yCallbacks, AnyWindowHandle, AppContext as _, AsyncApp, Bounds, Capslock, DevicePixels,
    DispatchEventResult, GpuSpecs, Modifiers, MouseButton, Pixels, PlatformAtlas, PlatformDisplay,
    PlatformHeadlessRenderer as _, PlatformInput, PlatformInputHandler, PlatformWindow, Point,
    PromptButton, PromptLevel, RequestFrameOptions, Scene, Size, WindowAppearance,
    WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowVisibility, accesskit,
};
use gpui_renderer_wgpu::WgpuHeadlessRenderer;
use raw_window_handle::{HandleError, HasDisplayHandle, HasWindowHandle};

use crate::geometry;
use crate::image::{Frame, too_large};
use crate::platform::{HostShared, RemoteDisplay};
use crate::target::{self, Node};

/// The shortest time between two frames, as a 60 Hz display paces them.
pub(crate) const FRAME: Duration = Duration::from_millis(16);

struct WindowState {
    size: Size<Pixels>,
    scale: f32,
    min_size: Option<Size<Pixels>>,
    title: String,
    active: bool,
    fullscreen: bool,
    closed: bool,
    /// Where the pointer is, `None` before it first moves.
    mouse: Option<Point<Pixels>>,
    pressed: Option<MouseButton>,
    input_handler: Option<PlatformInputHandler>,
    tree: Option<accesskit::TreeUpdate>,
    /// gpui asked for a frame that has not run yet.
    frame_pending: bool,
    /// A task that runs the frame is spawned.
    frame_queued: bool,
    last_frame: Instant,
}

type ResizeCallback = Box<dyn FnMut(Size<Pixels>, f32)>;

#[derive(Default)]
struct Callbacks {
    request_frame: Option<Box<dyn FnMut(RequestFrameOptions)>>,
    input: Option<Box<dyn FnMut(PlatformInput) -> DispatchEventResult>>,
    active_status: Option<Box<dyn FnMut(bool)>>,
    resize: Option<ResizeCallback>,
    should_close: Option<Box<dyn FnMut() -> bool>>,
    close: Option<Box<dyn FnOnce()>>,
    appearance_changed: Option<Box<dyn FnMut()>>,
    a11y: Option<A11yCallbacks>,
}

type Slot<T> = fn(&mut Callbacks) -> &mut Option<T>;

pub(crate) struct WindowShared {
    pub(crate) handle: AnyWindowHandle,
    state: RefCell<WindowState>,
    callbacks: RefCell<Callbacks>,
    renderer: RefCell<WgpuHeadlessRenderer>,
    atlas: Arc<dyn PlatformAtlas>,
    host: Weak<HostShared>,
}

impl WindowShared {
    pub(crate) fn new(
        handle: AnyWindowHandle,
        size: Size<Pixels>,
        min_size: Option<Size<Pixels>>,
        title: String,
        scale: f32,
        host: Weak<HostShared>,
    ) -> anyhow::Result<Rc<Self>> {
        let renderer = WgpuHeadlessRenderer::new()?;
        let atlas = renderer.sprite_atlas();
        Ok(Rc::new(Self {
            handle,
            state: RefCell::new(WindowState {
                size: clamp(size, min_size),
                scale,
                min_size,
                title,
                active: false,
                fullscreen: false,
                closed: false,
                mouse: None,
                pressed: None,
                input_handler: None,
                tree: None,
                frame_pending: false,
                frame_queued: false,
                last_frame: Instant::now(),
            }),
            callbacks: RefCell::new(Callbacks::default()),
            renderer: RefCell::new(renderer),
            atlas,
            host,
        }))
    }

    /// Runs the callback in `slot` without holding a borrow while it runs; a
    /// callback replaced meanwhile wins.
    fn call<T, R>(&self, slot: Slot<T>, f: impl FnOnce(&mut T) -> R) -> Option<R> {
        let mut callback = slot(&mut self.callbacks.borrow_mut()).take()?;
        let result = f(&mut callback);
        let mut callbacks = self.callbacks.borrow_mut();
        let slot = slot(&mut callbacks);
        if slot.is_none() {
            *slot = Some(callback);
        }
        Some(result)
    }

    fn set<T>(&self, slot: Slot<T>, value: T) {
        *slot(&mut self.callbacks.borrow_mut()) = Some(value);
    }

    /// OS-logical size and scale factor.
    pub(crate) fn geometry(&self) -> (Size<Pixels>, f32) {
        let state = self.state.borrow();
        (state.size, state.scale)
    }

    pub(crate) fn logical_size(&self) -> geometry::Size {
        self.geometry().0.into()
    }

    /// Where the pointer is (`None` before it first moves) and which button
    /// is held.
    pub(crate) fn pointer(&self) -> (Option<geometry::Point>, Option<MouseButton>) {
        let state = self.state.borrow();
        (state.mouse.map(Into::into), state.pressed)
    }

    pub(crate) fn scale(&self) -> f32 {
        self.state.borrow().scale
    }

    pub(crate) fn title(&self) -> String {
        self.state.borrow().title.clone()
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.state.borrow().closed
    }

    pub(crate) fn is_active(&self) -> bool {
        self.state.borrow().active
    }

    /// gpui asked for a frame that has not run yet.
    pub(crate) fn frame_pending(&self) -> bool {
        self.state.borrow().frame_pending
    }

    /// Resizes to OS-logical `size`, at least the minimum size: the size it
    /// got, or why the frame would be too large.
    pub(crate) fn resize_to(&self, size: geometry::Size) -> Result<geometry::Size, String> {
        let (clamped, scale) = {
            let state = self.state.borrow();
            (clamp(size.into(), state.min_size), state.scale)
        };
        let clamped = geometry::Size::from(clamped);
        if let Some(e) = too_large(clamped, scale) {
            return Err(e);
        }
        self.state.borrow_mut().size = clamped.into();
        self.fire_resize();
        Ok(clamped)
    }

    /// Sets the OS scale factor, unless the frame would be too large.
    pub(crate) fn set_scale(&self, scale: f32) -> Result<(), String> {
        if let Some(e) = too_large(self.logical_size(), scale) {
            return Err(e);
        }
        self.state.borrow_mut().scale = scale;
        self.fire_resize();
        Ok(())
    }

    /// The pixel size of a frame.
    pub(crate) fn physical_size(&self) -> geometry::Size<u32> {
        let (size, scale) = self.geometry();
        let device = size.to_device_pixels(scale);
        geometry::Size::new(
            u32::try_from(device.width.0).unwrap_or(0).max(1),
            u32::try_from(device.height.0).unwrap_or(0).max(1),
        )
    }

    /// Delivers one input event the way a platform window does, then types
    /// the text of a key press nobody handled into the focused input.
    pub(crate) fn dispatch(&self, event: PlatformInput) -> DispatchEventResult {
        {
            let mut state = self.state.borrow_mut();
            match &event {
                PlatformInput::MouseMove(e) => {
                    state.mouse = Some(e.position);
                    state.pressed = e.pressed_button;
                }
                PlatformInput::MouseDown(e) => {
                    state.mouse = Some(e.position);
                    state.pressed = Some(e.button);
                }
                PlatformInput::MouseUp(e) => {
                    state.mouse = Some(e.position);
                    state.pressed = None;
                }
                PlatformInput::MouseExited(_) => state.mouse = None,
                _ => {}
            }
        }
        if let Some(host) = self.host.upgrade() {
            host.activity.touch();
        }
        let text = match &event {
            PlatformInput::KeyDown(e)
                if e.keystroke.modifiers.is_subset_of(&Modifiers::shift()) =>
            {
                e.keystroke.key_char.clone()
            }
            _ => None,
        };
        let result = self
            .call(|c| &mut c.input, |input| input(event))
            .unwrap_or_default();
        if result.propagate
            && let Some(text) = text
        {
            let handler = self.state.borrow_mut().input_handler.take();
            if let Some(mut handler) = handler {
                handler.replace_text_in_range(None, &text);
                let mut state = self.state.borrow_mut();
                if state.input_handler.is_none() {
                    state.input_handler = Some(handler);
                }
            }
        }
        result
    }

    /// Tells gpui the window has its current size and scale.
    fn fire_resize(&self) {
        let (size, scale) = self.geometry();
        self.call(|c| &mut c.resize, |resize| resize(size, scale));
    }

    pub(crate) fn fire_appearance_changed(&self) {
        self.call(|c| &mut c.appearance_changed, |changed| changed());
    }

    /// Asks the app whether the window may close, as its close button would,
    /// and closes it if so. Without a handler the answer is yes.
    pub(crate) fn request_close(&self) -> bool {
        let close = self
            .call(|c| &mut c.should_close, |should| should())
            .unwrap_or(true);
        if close && let Some(on_close) = self.callbacks.borrow_mut().close.take() {
            on_close();
        }
        close
    }

    /// Draws a fresh frame of the current state; `None` once the window is gone.
    fn draw_now<R>(
        &self,
        cx: &mut AsyncApp,
        then: impl FnOnce(&mut gpui::Window) -> R,
    ) -> Option<R> {
        if self.state.borrow().closed {
            return None;
        }
        cx.update_window(self.handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            then(window)
        })
        .ok()
    }

    /// Renders the window as it is now.
    pub(crate) fn capture(&self, cx: &mut AsyncApp) -> Option<Frame> {
        let image = self.draw_now(cx, |window| window.render_to_image())?;
        match image {
            Ok(image) => {
                let size = geometry::Size::new(image.width(), image.height());
                Some(Frame {
                    rgba: image.into_raw(),
                    size,
                })
            }
            Err(e) => {
                eprintln!("[remote] render failed: {e:#}");
                None
            }
        }
    }

    /// Every element the accessibility tree of a fresh frame reports.
    pub(crate) fn inventory(&self, cx: &mut AsyncApp) -> Option<Vec<Node>> {
        self.draw_now(cx, |_| ())?;
        // The tree arrives from the second frame after activation on.
        if self.state.borrow().tree.is_none() {
            self.draw_now(cx, |_| ())?;
        }
        let state = self.state.borrow();
        let scale = state.scale;
        let viewport =
            geometry::Size::new(f32::from(state.size.width), f32::from(state.size.height));
        Some(
            state
                .tree
                .as_ref()
                .map(|tree| target::collect(tree, scale, viewport))
                .unwrap_or_default(),
        )
    }
}

/// `size` grown to `min_size`.
fn clamp(size: Size<Pixels>, min_size: Option<Size<Pixels>>) -> Size<Pixels> {
    match min_size {
        Some(min) => Size {
            width: size.width.max(min.width),
            height: size.height.max(min.height),
        },
        None => size,
    }
}

/// Makes `window` the active one: the window that was active hears it lost
/// the focus, `window` that it gained it. The flags change at once, the
/// callbacks run from a task, since this runs inside gpui's updates.
pub(crate) fn set_active(host: &Rc<HostShared>, window: &Rc<WindowShared>) {
    let mut changed: Vec<(Weak<WindowShared>, bool)> = Vec::new();
    for other in host.state.borrow().windows.iter() {
        if Rc::ptr_eq(other, window) {
            continue;
        }
        let mut state = other.state.borrow_mut();
        if state.active {
            state.active = false;
            changed.push((Rc::downgrade(other), false));
        }
    }
    {
        let mut state = window.state.borrow_mut();
        if !state.active {
            state.active = true;
            changed.push((Rc::downgrade(window), true));
        }
    }
    if changed.is_empty() {
        return;
    }
    host.foreground
        .spawn(async move {
            for (window, active) in changed {
                if let Some(window) = window.upgrade()
                    && !window.state.borrow().closed
                {
                    window.call(|c| &mut c.active_status, |status| status(active));
                }
            }
        })
        .detach();
}

/// Notes that gpui wants a frame and runs it once a frame interval has
/// passed since the last one.
fn request_frame(this: &Rc<WindowShared>) {
    let due = {
        let mut state = this.state.borrow_mut();
        if state.closed {
            return;
        }
        state.frame_pending = true;
        if state.frame_queued {
            return;
        }
        state.frame_queued = true;
        state.last_frame + FRAME
    };
    let Some(host) = this.host.upgrade() else {
        return;
    };
    let weak = Rc::downgrade(this);
    let background = host.background.clone();
    host.foreground
        .spawn(async move {
            let wait = due.saturating_duration_since(Instant::now());
            if !wait.is_zero() {
                background.timer(wait).await;
            }
            let Some(this) = weak.upgrade() else {
                return;
            };
            {
                let mut state = this.state.borrow_mut();
                state.frame_queued = false;
                if state.closed {
                    state.frame_pending = false;
                    return;
                }
                // A request during the frame sets it again.
                state.frame_pending = false;
            }
            this.call(
                |c| &mut c.request_frame,
                |frame| {
                    frame(RequestFrameOptions {
                        require_presentation: true,
                        ..Default::default()
                    })
                },
            );
        })
        .detach();
}

pub(crate) struct RemoteWindow(pub(crate) Rc<WindowShared>);

impl RemoteWindow {
    fn host(&self) -> Option<Rc<HostShared>> {
        self.0.host.upgrade()
    }
}

impl HasWindowHandle for RemoteWindow {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, HandleError> {
        Err(HandleError::NotSupported)
    }
}

impl HasDisplayHandle for RemoteWindow {
    fn display_handle(&self) -> Result<raw_window_handle::DisplayHandle<'_>, HandleError> {
        Err(HandleError::NotSupported)
    }
}

impl PlatformWindow for RemoteWindow {
    fn bounds(&self) -> Bounds<Pixels> {
        Bounds::new(Point::default(), self.0.state.borrow().size)
    }

    fn is_maximized(&self) -> bool {
        false
    }

    fn window_bounds(&self) -> WindowBounds {
        WindowBounds::Windowed(self.bounds())
    }

    fn content_size(&self) -> Size<Pixels> {
        self.0.state.borrow().size
    }

    fn resize(&mut self, size: Size<Pixels>) {
        {
            let mut state = self.0.state.borrow_mut();
            state.size = clamp(size, state.min_size);
        }
        let Some(host) = self.host() else {
            return;
        };
        let weak = Rc::downgrade(&self.0);
        host.foreground
            .spawn(async move {
                if let Some(window) = weak.upgrade() {
                    window.fire_resize();
                }
            })
            .detach();
    }

    fn scale_factor(&self) -> f32 {
        self.0.state.borrow().scale
    }

    fn appearance(&self) -> WindowAppearance {
        self.host().map_or(WindowAppearance::Dark, |host| {
            crate::platform::window_appearance(host.state.borrow().appearance)
        })
    }

    fn display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        Some(Rc::new(RemoteDisplay {
            host: self.0.host.clone(),
        }))
    }

    fn mouse_position(&self) -> Point<Pixels> {
        self.0.state.borrow().mouse.unwrap_or_default()
    }

    fn modifiers(&self) -> Modifiers {
        self.host()
            .map_or_else(Modifiers::none, |host| host.state.borrow().held)
    }

    fn capslock(&self) -> Capslock {
        Capslock::default()
    }

    fn set_input_handler(&mut self, input_handler: PlatformInputHandler) {
        self.0.state.borrow_mut().input_handler = Some(input_handler);
    }

    fn take_input_handler(&mut self) -> Option<PlatformInputHandler> {
        self.0.state.borrow_mut().input_handler.take()
    }

    /// gpui draws prompts in the window, where screenshots and the tree see them.
    fn prompt(
        &self,
        _level: PromptLevel,
        _msg: &str,
        _detail: Option<&str>,
        _answers: &[PromptButton],
    ) -> Option<oneshot::Receiver<usize>> {
        None
    }

    fn activate(&self) {
        if let Some(host) = self.host() {
            set_active(&host, &self.0);
        }
    }

    fn is_active(&self) -> bool {
        self.0.state.borrow().active
    }

    fn visibility(&self) -> WindowVisibility {
        WindowVisibility::Visible
    }

    fn is_hovered(&self) -> bool {
        self.0.state.borrow().mouse.is_some()
    }

    fn background_appearance(&self) -> WindowBackgroundAppearance {
        WindowBackgroundAppearance::Opaque
    }

    fn set_title(&mut self, title: &str) {
        title.clone_into(&mut self.0.state.borrow_mut().title);
    }

    fn get_title(&self) -> String {
        self.0.state.borrow().title.clone()
    }

    fn set_background_appearance(&self, _background_appearance: WindowBackgroundAppearance) {}

    fn minimize(&self) {}

    fn zoom(&self) {}

    fn toggle_fullscreen(&self) {
        let mut state = self.0.state.borrow_mut();
        state.fullscreen = !state.fullscreen;
    }

    fn is_fullscreen(&self) -> bool {
        self.0.state.borrow().fullscreen
    }

    fn frame_waker(&self) -> Option<Rc<dyn Fn()>> {
        let weak = Rc::downgrade(&self.0);
        Some(Rc::new(move || {
            if let Some(window) = weak.upgrade() {
                request_frame(&window);
            }
        }))
    }

    fn schedule_frame(&self) {
        request_frame(&self.0);
    }

    fn on_request_frame(&self, callback: Box<dyn FnMut(RequestFrameOptions)>) {
        self.0.set(|c| &mut c.request_frame, callback);
    }

    fn on_input(&self, callback: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
        self.0.set(|c| &mut c.input, callback);
    }

    fn on_active_status_change(&self, callback: Box<dyn FnMut(bool)>) {
        self.0.set(|c| &mut c.active_status, callback);
    }

    fn on_visibility_change(&self, _callback: Box<dyn FnMut(WindowVisibility)>) {}

    fn on_hover_status_change(&self, _callback: Box<dyn FnMut(bool)>) {}

    fn on_resize(&self, callback: Box<dyn FnMut(Size<Pixels>, f32)>) {
        self.0.set(|c| &mut c.resize, callback);
    }

    fn on_moved(&self, _callback: Box<dyn FnMut()>) {}

    fn on_display_changed(&self, _callback: Box<dyn FnMut()>) {}

    fn on_should_close(&self, callback: Box<dyn FnMut() -> bool>) {
        self.0.set(|c| &mut c.should_close, callback);
    }

    fn on_hit_test_window_control(&self, _callback: Box<dyn FnMut() -> Option<WindowControlArea>>) {
    }

    fn on_close(&self, callback: Box<dyn FnOnce()>) {
        self.0.set(|c| &mut c.close, callback);
    }

    fn on_appearance_changed(&self, callback: Box<dyn FnMut()>) {
        self.0.set(|c| &mut c.appearance_changed, callback);
    }

    /// Presenting only marks the time; frames are rendered on demand.
    fn draw(&self, _scene: &Scene) {
        self.0.state.borrow_mut().last_frame = Instant::now();
    }

    fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.0.atlas.clone()
    }

    fn is_subpixel_rendering_supported(&self) -> bool {
        false
    }

    fn gpu_specs(&self) -> Option<GpuSpecs> {
        None
    }

    fn update_ime_position(&self, _bounds: Bounds<Pixels>) {}

    /// Activates the tree at once, as if a screen reader were connected.
    fn a11y_init(&self, callbacks: A11yCallbacks) {
        let _ = (callbacks.activation)();
        self.0.callbacks.borrow_mut().a11y = Some(callbacks);
    }

    fn a11y_tree_update(&self, tree_update: accesskit::TreeUpdate) {
        self.0.state.borrow_mut().tree = Some(tree_update);
    }

    fn render_to_image(&self, scene: &Scene) -> anyhow::Result<image::RgbaImage> {
        let (size, scale): (Size<Pixels>, f32) = self.0.geometry();
        let device: Size<DevicePixels> = size.to_device_pixels(scale);
        self.0
            .renderer
            .borrow_mut()
            .render_scene_to_image(scene, device)
    }
}

impl Drop for RemoteWindow {
    fn drop(&mut self) {
        let was_active = {
            let mut state = self.0.state.borrow_mut();
            state.closed = true;
            state.active
        };
        let Some(host) = self.host() else {
            return;
        };
        let newest = {
            let mut host_state = host.state.borrow_mut();
            host_state.windows.retain(|w| !Rc::ptr_eq(w, &self.0));
            host_state.windows.last().cloned()
        };
        if was_active && let Some(newest) = newest {
            set_active(&host, &newest);
        }
    }
}
