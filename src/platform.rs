//! The platform the headless app runs on: gpui's own Linux headless platform
//! for the event loop, text and keyboard, with windows, displays, clipboard,
//! appearance and everything that would reach the desktop replaced.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use futures::channel::oneshot;
use gpui::{
    Action, ActivationPolicy, ActivityGuard, AnyWindowHandle, AppLifecyclePhase,
    BackgroundExecutor, Bounds, ClipboardItem, CursorStyle, DisplayId, ForegroundExecutor, Keymap,
    Menu, MenuItem, Modifiers, OwnedMenu, PathPromptOptions, Pixels, Platform, PlatformDisplay,
    PlatformInfo, PlatformKeyboardLayout, PlatformKeyboardMapper, PlatformTextSystem,
    PlatformWindow, Point, PowerMode, Size, SystemNotification, Task, ThermalState,
    WindowAppearance, WindowParams, WindowingRequest, px,
};
use uuid::Uuid;

use crate::dispatcher::Activity;
use crate::protocol::Appearance;
use crate::window::{RemoteWindow, WindowShared, set_active};

pub(crate) const FILE: &str = file!();

/// What the platform, the windows and the host share.
pub(crate) struct HostShared {
    pub(crate) state: RefCell<HostState>,
    pub(crate) foreground: ForegroundExecutor,
    pub(crate) background: BackgroundExecutor,
    pub(crate) activity: Arc<Activity>,
}

pub(crate) struct HostState {
    /// The open windows, oldest first.
    pub(crate) windows: Vec<Rc<WindowShared>>,
    /// `--size`, until the first window takes it.
    pub(crate) first_size: Option<crate::geometry::Size>,
    /// The scale factor a new window gets.
    pub(crate) scale: f32,
    pub(crate) appearance: Appearance,
    pub(crate) clipboard: Option<ClipboardItem>,
    pub(crate) primary: Option<ClipboardItem>,
    pub(crate) credentials: HashMap<String, (String, Vec<u8>)>,
    pub(crate) quitting: bool,
    /// The modifiers `keydown` holds until `keyup` releases them.
    pub(crate) held: Modifiers,
}

impl HostState {
    pub(crate) fn new(
        first_size: Option<crate::geometry::Size>,
        scale: f32,
        appearance: Appearance,
        clipboard: Option<String>,
    ) -> Self {
        Self {
            windows: Vec::new(),
            first_size,
            scale,
            appearance,
            clipboard: clipboard.map(ClipboardItem::new_string),
            primary: None,
            credentials: HashMap::new(),
            quitting: false,
            held: Modifiers::none(),
        }
    }
}

pub(crate) fn window_appearance(appearance: Appearance) -> WindowAppearance {
    match appearance {
        Appearance::Dark => WindowAppearance::Dark,
        Appearance::Light => WindowAppearance::Light,
    }
}

/// The one pretend monitor, as large as the oldest window.
pub(crate) struct RemoteDisplay {
    pub(crate) host: Weak<HostShared>,
}

impl fmt::Debug for RemoteDisplay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RemoteDisplay")
    }
}

impl PlatformDisplay for RemoteDisplay {
    fn id(&self) -> DisplayId {
        DisplayId::new(1)
    }

    fn uuid(&self) -> Result<Uuid> {
        Err(anyhow!("no display uuid"))
    }

    fn bounds(&self) -> Bounds<Pixels> {
        let size = self
            .host
            .upgrade()
            .and_then(|host| {
                let state = host.state.borrow();
                state.windows.first().map(|w| w.geometry().0)
            })
            .unwrap_or_else(|| Size {
                width: px(1920.0),
                height: px(1080.0),
            });
        Bounds::new(Point::default(), size)
    }

    fn refresh_interval(&self) -> Option<Duration> {
        Some(crate::window::FRAME)
    }
}

fn ignored(what: &str) {
    eprintln!("[remote] ignored {what} (headless)");
}

pub(crate) struct RemotePlatform {
    pub(crate) inner: Rc<dyn Platform>,
    pub(crate) shared: Rc<HostShared>,
}

impl RemotePlatform {
    fn display(&self) -> Rc<dyn PlatformDisplay> {
        Rc::new(RemoteDisplay {
            host: Rc::downgrade(&self.shared),
        })
    }
}

impl Platform for RemotePlatform {
    fn platform_info(&self) -> PlatformInfo {
        self.inner.platform_info()
    }

    fn background_executor(&self) -> BackgroundExecutor {
        self.shared.background.clone()
    }

    fn foreground_executor(&self) -> ForegroundExecutor {
        self.shared.foreground.clone()
    }

    fn text_system(&self) -> Arc<dyn PlatformTextSystem> {
        self.inner.text_system()
    }

    fn run(&self, on_finish_launching: Box<dyn 'static + FnOnce()>) {
        self.inner.run(on_finish_launching);
    }

    fn quit(&self) {
        self.shared.state.borrow_mut().quitting = true;
        self.inner.quit();
    }

    fn set_initial_windowing(&self, _request: WindowingRequest) {}

    fn request_windowing(&self, _request: WindowingRequest) -> Task<Result<()>> {
        Task::ready(Err(anyhow!("the remote host cannot switch windowing")))
    }

    fn restart(&self, binary_path: Option<PathBuf>, arguments: Vec<OsString>) {
        self.inner.restart(binary_path, arguments);
    }

    fn activate(&self, ignoring_other_apps: bool) {
        self.inner.activate(ignoring_other_apps);
    }

    fn set_activation_policy(&self, policy: ActivationPolicy) {
        self.inner.set_activation_policy(policy);
    }

    fn hide(&self) {
        self.inner.hide();
    }

    fn hide_other_apps(&self) {
        self.inner.hide_other_apps();
    }

    fn unhide_other_apps(&self) {
        self.inner.unhide_other_apps();
    }

    fn displays(&self) -> Vec<Rc<dyn PlatformDisplay>> {
        vec![self.display()]
    }

    fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>> {
        Some(self.display())
    }

    fn on_displays_changed(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_displays_changed(callback);
    }

    fn active_window(&self) -> Option<AnyWindowHandle> {
        let state = self.shared.state.borrow();
        state
            .windows
            .iter()
            .find(|w| w.state.borrow().active)
            .map(|w| w.handle)
    }

    fn window_stack(&self) -> Option<Vec<AnyWindowHandle>> {
        let state = self.shared.state.borrow();
        Some(state.windows.iter().rev().map(|w| w.handle).collect())
    }

    fn open_window(
        &self,
        handle: AnyWindowHandle,
        params: WindowParams,
    ) -> Result<Box<dyn PlatformWindow>> {
        let (size, scale) = {
            let mut state = self.shared.state.borrow_mut();
            let size = state
                .first_size
                .take()
                .map_or(params.bounds.size, |s| Size {
                    width: px(s.width),
                    height: px(s.height),
                });
            (size, state.scale)
        };
        let title = params
            .titlebar
            .as_ref()
            .and_then(|t| t.title.as_ref())
            .map_or_else(String::new, |t| t.to_string());
        let window = WindowShared::new(
            handle,
            size,
            params.window_min_size,
            title,
            scale,
            Rc::downgrade(&self.shared),
        )?;
        self.shared.state.borrow_mut().windows.push(window.clone());
        set_active(&self.shared, &window);
        Ok(Box::new(RemoteWindow(window)))
    }

    fn window_appearance(&self) -> WindowAppearance {
        window_appearance(self.shared.state.borrow().appearance)
    }

    fn open_url(&self, url: &str) {
        ignored(&format!("open_url {url}"));
    }

    fn on_open_urls(&self, callback: Box<dyn FnMut(Vec<String>)>) {
        self.inner.on_open_urls(callback);
    }

    fn register_url_scheme(&self, _url: &str) -> Task<Result<()>> {
        ignored("register_url_scheme");
        Task::ready(Ok(()))
    }

    fn prompt_for_paths(
        &self,
        _options: PathPromptOptions,
    ) -> oneshot::Receiver<Result<Option<Vec<PathBuf>>>> {
        ignored("prompt_for_paths");
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(Ok(None));
        rx
    }

    fn prompt_for_new_path(
        &self,
        _directory: &Path,
        _suggested_name: Option<&str>,
    ) -> oneshot::Receiver<Result<Option<PathBuf>>> {
        ignored("prompt_for_new_path");
        let (tx, rx) = oneshot::channel();
        let _ = tx.send(Ok(None));
        rx
    }

    fn can_select_mixed_files_and_dirs(&self) -> bool {
        self.inner.can_select_mixed_files_and_dirs()
    }

    fn reveal_path(&self, path: &Path) {
        ignored(&format!("reveal_path {}", path.display()));
    }

    fn open_with_system(&self, path: &Path) {
        ignored(&format!("open_with_system {}", path.display()));
    }

    fn on_quit(&self, callback: Box<dyn FnMut() -> bool>) {
        self.inner.on_quit(callback);
    }

    fn on_reopen(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_reopen(callback);
    }

    fn on_system_sleep(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_system_sleep(callback);
    }

    fn on_system_wake(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_system_wake(callback);
    }

    fn on_app_lifecycle(&self, callback: Box<dyn FnMut(AppLifecyclePhase)>) {
        self.inner.on_app_lifecycle(callback);
    }

    fn set_menus(&self, menus: Vec<Menu>, keymap: &Keymap) {
        self.inner.set_menus(menus, keymap);
    }

    fn get_menus(&self) -> Option<Vec<OwnedMenu>> {
        self.inner.get_menus()
    }

    fn set_dock_menu(&self, menu: Vec<MenuItem>, keymap: &Keymap) {
        self.inner.set_dock_menu(menu, keymap);
    }

    fn on_app_menu_action(&self, callback: Box<dyn FnMut(&dyn Action)>) {
        self.inner.on_app_menu_action(callback);
    }

    fn on_will_open_app_menu(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_will_open_app_menu(callback);
    }

    fn on_validate_app_menu_command(&self, callback: Box<dyn FnMut(&dyn Action) -> bool>) {
        self.inner.on_validate_app_menu_command(callback);
    }

    fn thermal_state(&self) -> ThermalState {
        self.inner.thermal_state()
    }

    fn on_thermal_state_change(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_thermal_state_change(callback);
    }

    fn prevent_idle_sleep(&self, reason: &str) -> Task<Result<ActivityGuard>> {
        self.inner.prevent_idle_sleep(reason)
    }

    fn power_mode(&self) -> PowerMode {
        self.inner.power_mode()
    }

    fn on_power_mode_change(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_power_mode_change(callback);
    }

    fn set_app_identity(&self, identifier: &str, name: &str) {
        self.inner.set_app_identity(identifier, name);
    }

    fn show_system_notification(&self, _notification: SystemNotification) {
        ignored("show_system_notification");
    }

    fn compositor_name(&self) -> &'static str {
        "headless"
    }

    fn app_path(&self) -> Result<PathBuf> {
        self.inner.app_path()
    }

    fn path_for_auxiliary_executable(&self, name: &str) -> Result<PathBuf> {
        self.inner.path_for_auxiliary_executable(name)
    }

    fn set_cursor_style(&self, _style: CursorStyle) {}

    fn hide_cursor_until_mouse_moves(&self) {}

    fn is_cursor_visible(&self) -> bool {
        true
    }

    fn should_auto_hide_scrollbars(&self) -> bool {
        self.inner.should_auto_hide_scrollbars()
    }

    fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        self.shared.state.borrow().clipboard.clone()
    }

    fn write_to_clipboard(&self, item: ClipboardItem) {
        self.shared.state.borrow_mut().clipboard = Some(item);
    }

    fn read_from_primary(&self) -> Option<ClipboardItem> {
        self.shared.state.borrow().primary.clone()
    }

    fn write_to_primary(&self, item: ClipboardItem) {
        self.shared.state.borrow_mut().primary = Some(item);
    }

    fn write_credentials(&self, url: &str, username: &str, password: &[u8]) -> Task<Result<()>> {
        self.shared
            .state
            .borrow_mut()
            .credentials
            .insert(url.to_owned(), (username.to_owned(), password.to_owned()));
        Task::ready(Ok(()))
    }

    fn read_credentials(&self, url: &str) -> Task<Result<Option<(String, Vec<u8>)>>> {
        Task::ready(Ok(self.shared.state.borrow().credentials.get(url).cloned()))
    }

    fn delete_credentials(&self, url: &str) -> Task<Result<()>> {
        self.shared.state.borrow_mut().credentials.remove(url);
        Task::ready(Ok(()))
    }

    fn keyboard_layout(&self) -> Box<dyn PlatformKeyboardLayout> {
        self.inner.keyboard_layout()
    }

    fn keyboard_mapper(&self) -> Rc<dyn PlatformKeyboardMapper> {
        self.inner.keyboard_mapper()
    }

    fn on_keyboard_layout_change(&self, callback: Box<dyn FnMut()>) {
        self.inner.on_keyboard_layout_change(callback);
    }
}
