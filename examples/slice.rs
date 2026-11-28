use gpui::{
    App, Bounds, Context, Role, SharedString, Window, WindowBounds, WindowOptions, div, prelude::*,
    px, rgb, size, text,
};

struct Slice {
    state: SharedString,
}

impl Render for Slice {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .font_family("DejaVu Sans")
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .bg(rgb(0x1e1e2e))
            .text_color(rgb(0xcdd6f4))
            .child(text!(self.state.clone()))
            .child(
                div()
                    .id("b")
                    .role(Role::Button)
                    .accessibility_id("b")
                    .p_2()
                    .bg(rgb(0x45475a))
                    .child(text!("Press"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state = "Clicked".into();
                        cx.notify();
                    })),
            )
    }
}

fn main() {
    gpui_remote::Remote::new().run(gpui::Application::with_platform, |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(400.0), px(300.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |_, cx| {
                cx.new(|_| Slice {
                    state: "Hello".into(),
                })
            },
        )
        .expect("open window");
        cx.activate(true);
    });
}
