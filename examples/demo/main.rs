//! A small app that exercises every path of the control protocol.
//!
//! ```sh
//! cargo run --example demo                      # windowed
//! cargo run --example demo -- --headless --control /tmp/demo.sock &
//! cargo run --example demo -- ctl /tmp/demo.sock tree
//! ```

mod clock;
mod input;

use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, App, Bounds, ClipboardItem, Context, Div, Entity, ExternalPaths,
    FocusHandle, KeyBinding, Modifiers, ModifiersChangedEvent, Role, Stateful, Window,
    WindowBounds, WindowOptions, actions, div, prelude::*, px, rgb, size, text,
};

use input::{Submit, TextInput};

actions!(demo, [Hotkey]);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Density {
    Compact,
    Comfortable,
    Spacious,
}

pub struct Demo {
    focus: FocusHandle,
    clock: String,
    name: Entity<TextInput>,
    status: Option<String>,
    settings: bool,
    density: Density,
    spinning: bool,
    /// The modifiers held down, as the keyboard last reported them.
    mods: Modifiers,
}

impl Drop for Demo {
    fn drop(&mut self) {
        eprintln!("demo: state dropped");
    }
}

/// A clickable box with a text label, addressable by its label and `#id`.
fn button(id: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .accessibility_id(id)
        .px_3()
        .py_1()
        .rounded_md()
        .bg(rgb(0x45475a))
        .hover(|style| style.bg(rgb(0x585b70)))
        .cursor_pointer()
        .child(text!(label))
}

impl Demo {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        clock::spawn(cx);
        Self {
            focus,
            clock: clock::now(),
            name: cx.new(|cx| TextInput::new("name", "Your name", cx)),
            status: None,
            settings: false,
            density: Density::Comfortable,
            spinning: false,
            mods: Modifiers::none(),
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.status = Some(format!("Saved {}", self.name.read(cx).content()));
        cx.notify();
    }

    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.name.update(cx, |input, cx| input.reset(window, cx));
        self.status = None;
        cx.notify();
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // Icon-only: no text to find it by, so it carries an id.
        let settings = div()
            .id("settings")
            .role(Role::Button)
            .accessibility_id("settings")
            .size_4()
            .rounded_sm()
            .bg(rgb(0x89b4fa))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.settings = !this.settings;
                cx.notify();
            }));
        div()
            .flex()
            .items_center()
            .gap_4()
            .child(div().text_2xl().child(text!("gpui_remote demo")))
            .child(div().flex_1())
            .child(text!(self.clock.clone()))
            .child(settings)
    }

    fn form(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let buttons = div()
            .flex()
            .gap_2()
            .child(button("save", "Save").on_click(cx.listener(|this, _, _, cx| this.save(cx))))
            .child(
                button("copy", "Copy").on_click(cx.listener(|this, _, _, cx| {
                    let name = this.name.read(cx).content().to_string();
                    cx.write_to_clipboard(ClipboardItem::new_string(name));
                })),
            )
            .child(
                button("spinner", "Spinner").on_click(cx.listener(|this, _, _, cx| {
                    this.spinning = !this.spinning;
                    cx.notify();
                })),
            )
            .child(
                button("sleep", "Sleep").on_click(cx.listener(|_, _, _, cx| {
                    cx.spawn(async move |this, cx| {
                        cx.background_spawn(async {
                            std::thread::sleep(Duration::from_millis(1500));
                        })
                        .await;
                        this.update(cx, |demo, cx| {
                            demo.status = Some("Slept".into());
                            cx.notify();
                        })
                    })
                    .detach();
                })),
            )
            .child(
                button("monitor", "Monitor").on_click(cx.listener(|this, _, _, cx| {
                    this.status = Some(match cx.primary_display() {
                        Some(display) => {
                            let size = display.bounds().size;
                            format!(
                                "Monitor {}x{}",
                                f32::from(size.width) as u32,
                                f32::from(size.height) as u32
                            )
                        }
                        None => "Monitor unknown".to_owned(),
                    });
                    cx.notify();
                })),
            );
        div()
            .w(px(400.))
            .flex()
            .flex_col()
            .gap_3()
            .child(div().text_xl().child(text!("Save")))
            .child(self.name.clone())
            .child(buttons)
            .child(text!(format!("Mods {}", modifier_names(self.mods))))
            .children(self.status.clone().map(|status| text!(status)))
            .when(self.spinning, |form| {
                form.child(
                    div()
                        .w(px(200.))
                        .h_2()
                        .rounded_sm()
                        .bg(rgb(0x313244))
                        .child(
                            div()
                                .h_full()
                                .rounded_sm()
                                .bg(rgb(0xa6e3a1))
                                .with_animation(
                                    "spinner",
                                    Animation::new(Duration::from_secs(1)).repeat(),
                                    |bar, t| bar.w(px(200.0 * t)),
                                ),
                        ),
                )
            })
    }

    fn rows(&self) -> impl IntoElement {
        // The text "#rows" next to the id "rows": `=#rows` finds the text.
        div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .gap_1()
            .child(text!("#rows"))
            .child(
                div()
                    .id("rows")
                    .role(Role::ScrollView)
                    .accessibility_id("rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .children((1..=60usize).map(|i| text!(id = ("row", i), format!("Row {i}")))),
            )
    }

    fn settings_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let density = |id, label, density: Density| {
            button(id, label)
                .when(self.density == density, |b| {
                    b.bg(rgb(0x89b4fa)).text_color(rgb(0x1e1e2e))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.density = density;
                    cx.notify();
                }))
        };
        div()
            .w(px(200.))
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_xl().child(text!("Settings")))
            .child(density("compact", "Compact", Density::Compact))
            .child(density("comfortable", "Comfortable", Density::Comfortable))
            .child(density("spacious", "Spacious", Density::Spacious))
    }
}

impl Render for Demo {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("root")
            .font_family("DejaVu Sans")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Hotkey, _, cx| {
                this.status = Some("Hotkey".into());
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &Submit, _, cx| this.save(cx)))
            .on_modifiers_changed(cx.listener(|this, e: &ModifiersChangedEvent, _, cx| {
                this.mods = e.modifiers;
                cx.notify();
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                let name = paths.paths().first().map_or_else(String::new, |path| {
                    path.file_name().map_or_else(
                        || path.display().to_string(),
                        |n| n.to_string_lossy().into_owned(),
                    )
                });
                this.status = Some(format!("Dropped {name}"));
                cx.notify();
            }))
            .size_full()
            .flex()
            .flex_col()
            .gap_6()
            .p_6()
            .bg(rgb(0x1e1e2e))
            .text_color(rgb(0xcdd6f4))
            .child(self.header(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap_6()
                    .child(self.form(cx))
                    .child(self.rows())
                    .when(self.settings, |body| body.child(self.settings_panel(cx))),
            )
    }
}

/// The held modifiers as words, or `none`.
fn modifier_names(modifiers: Modifiers) -> String {
    let names: Vec<&str> = [
        (modifiers.control, "ctrl"),
        (modifiers.shift, "shift"),
        (modifiers.alt, "alt"),
        (modifiers.platform, "super"),
    ]
    .into_iter()
    .filter_map(|(held, name)| held.then_some(name))
    .collect();
    if names.is_empty() {
        "none".to_owned()
    } else {
        names.join(" ")
    }
}

fn main() {
    gpui_remote::Remote::new()
        .heartbeat(|at| at.file().ends_with("clock.rs"))
        .command("reset", "clear the form", |_, cx| {
            let window = cx
                .windows()
                .iter()
                .find_map(|w| w.downcast::<Demo>())
                .ok_or("no demo window")?;
            window
                .update(cx, |demo, window, cx| demo.reset(window, cx))
                .map_err(|e| e.to_string())
        })
        .run(gpui::Application::with_platform, |cx: &mut App| {
            cx.bind_keys(input::bindings());
            cx.bind_keys([KeyBinding::new("ctrl-k", Hotkey, None)]);
            let bounds = Bounds::centered(None, size(px(1100.0), px(720.0)), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(gpui::TitlebarOptions {
                        title: Some("gpui_remote demo".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                |window, cx| cx.new(|cx| Demo::new(window, cx)),
            )
            .expect("open the demo window");
            cx.activate(true);
        });
}
