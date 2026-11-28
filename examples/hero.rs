//! A small task list, staged for the README hero image.
//!
//! ```sh
//! cargo run --example hero -- --headless --control /tmp/hero.sock &
//! cargo run --example hero -- ctl /tmp/hero.sock tree
//! ```

#[path = "demo/input.rs"]
mod input;

use gpui::{
    App, Bounds, Context, Div, Entity, FocusHandle, Role, Stateful, Toggled, Window, WindowBounds,
    WindowOptions, div, prelude::*, px, rgb, size, text,
};

use input::{Submit, TextInput};

const BG: u32 = 0x1a1b26;
const SURFACE: u32 = 0x24283b;
const FG: u32 = 0xc0caf5;
const MUTED: u32 = 0x737aa2;
const ACCENT: u32 = 0x7aa2f7;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter {
    All,
    Active,
    Done,
}

struct Task {
    title: String,
    done: bool,
}

struct Tasks {
    focus: FocusHandle,
    draft: Entity<TextInput>,
    tasks: Vec<Task>,
    filter: Filter,
}

fn button(id: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .accessibility_id(id)
        .px_3()
        .py_1()
        .rounded_md()
        .cursor_pointer()
        .child(text!(label))
}

impl Tasks {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let task = |title: &str, done| Task {
            title: title.to_owned(),
            done,
        };
        Self {
            focus,
            draft: cx.new(|cx| TextInput::new("new", "What needs doing?", cx)),
            tasks: vec![
                task("Sketch the settings screen", true),
                task("Wire up the save button", true),
                task("Check contrast in light mode", false),
                task("Record the demo video", false),
            ],
            filter: Filter::All,
        }
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.draft.read(cx).content().trim().to_owned();
        if !title.is_empty() {
            self.tasks.push(Task { title, done: false });
        }
        self.draft.update(cx, |draft, cx| draft.reset(window, cx));
        cx.notify();
    }

    fn checkbox(&self, i: usize, task: &Task, cx: &mut Context<Self>) -> Stateful<Div> {
        let mark = div()
            .size(px(18.))
            .rounded_sm()
            .border_2()
            .border_color(rgb(ACCENT))
            .when(task.done, |mark| mark.bg(rgb(ACCENT)));
        div()
            .id(("task", i))
            .role(Role::CheckBox)
            .aria_toggled(if task.done {
                Toggled::True
            } else {
                Toggled::False
            })
            .flex()
            .items_center()
            .gap_3()
            .cursor_pointer()
            .child(mark)
            .child(
                div()
                    .when(task.done, |label| {
                        label.text_color(rgb(MUTED)).line_through()
                    })
                    .child(text!(id = ("title", i), task.title.clone())),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.tasks[i].done = !this.tasks[i].done;
                cx.notify();
            }))
    }

    fn tab(
        &self,
        id: &'static str,
        label: &'static str,
        filter: Filter,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        button(id, label)
            .when(self.filter == filter, |tab| {
                tab.bg(rgb(ACCENT)).text_color(rgb(BG))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.filter = filter;
                cx.notify();
            }))
    }
}

impl Render for Tasks {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let done = self.tasks.iter().filter(|t| t.done).count();
        let header = div()
            .flex()
            .items_center()
            .child(div().text_3xl().child(text!("Tasks")))
            .child(div().flex_1())
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(MUTED))
                    .child(text!(format!("{done} of {} done", self.tasks.len()))),
            );
        let add = div()
            .flex()
            .gap_2()
            .child(div().flex_1().child(self.draft.clone()))
            .child(
                button("add", "Add")
                    .bg(rgb(ACCENT))
                    .text_color(rgb(BG))
                    .py_1p5()
                    .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
            );
        let list = div().flex().flex_col().gap_3().children(
            self.tasks
                .iter()
                .enumerate()
                .filter(|(_, t)| match self.filter {
                    Filter::All => true,
                    Filter::Active => !t.done,
                    Filter::Done => t.done,
                })
                .map(|(i, t)| self.checkbox(i, t, cx))
                .collect::<Vec<_>>(),
        );
        let footer = div()
            .flex()
            .items_center()
            .gap_1()
            .child(self.tab("all", "All", Filter::All, cx))
            .child(self.tab("active", "Active", Filter::Active, cx))
            .child(self.tab("done", "Done", Filter::Done, cx))
            .child(div().flex_1())
            .child(
                button("clear", "Clear done")
                    .bg(rgb(SURFACE))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.tasks.retain(|t| !t.done);
                        cx.notify();
                    })),
            );
        div()
            .id("root")
            .font_family("DejaVu Sans")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Submit, window, cx| this.add(window, cx)))
            .size_full()
            .flex()
            .flex_col()
            .gap_6()
            .p_8()
            .bg(rgb(BG))
            .text_color(rgb(FG))
            .child(header)
            .child(add)
            .child(list)
            .child(div().flex_1())
            .child(footer)
    }
}

fn main() {
    gpui_remote::Remote::new().run(gpui::Application::with_platform, |cx: &mut App| {
        cx.bind_keys(input::bindings());
        let bounds = Bounds::centered(None, size(px(560.0), px(480.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("Tasks".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Tasks::new(window, cx)),
        )
        .expect("open the tasks window");
        cx.activate(true);
    });
}
