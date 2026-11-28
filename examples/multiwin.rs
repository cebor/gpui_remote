//! Two windows: the main one opens a second, which closes itself. Shows
//! `windows`, `@N` addressing and window focus.
//!
//! ```sh
//! cargo run --example multiwin -- --headless --control /tmp/multiwin.sock &
//! cargo run --example multiwin -- ctl /tmp/multiwin.sock windows
//! ```

use gpui::{
    App, Bounds, Context, Div, Role, Stateful, Subscription, Window, WindowBounds, WindowOptions,
    div, prelude::*, px, rgb, size, text,
};

fn button(id: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .accessibility_id(id)
        .px_3()
        .py_1()
        .rounded_md()
        .bg(rgb(0x45475a))
        .child(text!(label))
}

fn options(title: &'static str, width: f32, height: f32, cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(width), px(height)),
            cx,
        ))),
        titlebar: Some(gpui::TitlebarOptions {
            title: Some(title.into()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn frame() -> Div {
    div()
        .font_family("DejaVu Sans")
        .size_full()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .bg(rgb(0x1e1e2e))
        .text_color(rgb(0xcdd6f4))
}

struct Main {
    _activation: Subscription,
}

impl Main {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Closing the main window ends the app, as a desktop app's would.
        window.on_window_should_close(cx, |_, cx| {
            cx.quit();
            true
        });
        Self {
            _activation: cx.observe_window_activation(window, |_, _, cx| cx.notify()),
        }
    }
}

impl Render for Main {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        frame()
            .child(text!("main"))
            .child(text!(format!(
                "main focused: {}",
                window.is_window_active()
            )))
            .child(
                button("open", "Open second").on_click(cx.listener(|_, _, _, cx| {
                    let options = options("multiwin second", 320.0, 240.0, cx);
                    cx.open_window(options, |_, cx| cx.new(|_| Second))
                        .expect("open the second window");
                })),
            )
    }
}

struct Second;

impl Render for Second {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        frame()
            .child(text!("second"))
            .child(button("close", "Close").on_click(|_, window, _| window.remove_window()))
    }
}

fn main() {
    gpui_remote::Remote::new().run(gpui::Application::with_platform, |cx: &mut App| {
        cx.open_window(options("multiwin main", 400.0, 300.0, cx), |window, cx| {
            cx.new(|cx| Main::new(window, cx))
        })
        .expect("open the main window");
        cx.activate(true);
    });
}
