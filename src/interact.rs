//! What an interaction does to its window: the input events, how the host
//! paces them, the modifiers held afterwards, and the reply. Needs no
//! renderer: the widget inventory comes in through `nodes`, read only by the
//! interactions that look at widgets.

use std::time::Duration;

use gpui::{
    ExternalPaths, FileDropEvent, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PlatformInput, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase,
};
use smallvec::smallvec;

use crate::geometry::{Point, Size};
use crate::keys::{key_down_events, key_events, key_up_events, modifiers_changed};
use crate::protocol::Interaction;
use crate::reply::Reply;
use crate::target::{self, Node};

/// The events an interaction delivers and what it answers.
#[derive(Debug)]
pub(crate) struct Plan {
    pub(crate) events: Vec<PlatformInput>,
    /// `ZERO`: settle after each event. Otherwise event `i` (from 0) is due
    /// `interval * i` after the start, and the host settles once after the last.
    pub(crate) interval: Duration,
    /// The modifiers `keydown` holds afterwards.
    pub(crate) held: Modifiers,
    pub(crate) reply: Reply,
}

/// What `interaction` does with `held` modifiers, the pointer at `pointer`
/// with `pressed` held, in a window of logical size `window`; `nodes` is the
/// window's inventory, built only by target interactions, `None` once closed.
pub(crate) fn plan(
    interaction: Interaction,
    held: Modifiers,
    pointer: Option<Point>,
    pressed: Option<MouseButton>,
    window: Size,
    nodes: impl FnOnce() -> Option<Vec<Node>>,
) -> Plan {
    let done = |events: Vec<PlatformInput>| Plan {
        events,
        interval: Duration::ZERO,
        held,
        reply: Reply::ok(),
    };
    let paced = |events: Vec<PlatformInput>, interval: Duration| Plan {
        interval,
        ..done(events)
    };
    let answer = |events: Vec<PlatformInput>, reply: Reply| Plan {
        reply,
        ..done(events)
    };
    let holding = |events: Vec<PlatformInput>, held: Modifiers| Plan {
        held,
        ..done(events)
    };
    use Interaction as I;
    match interaction {
        I::Move { to, over } if over.is_zero() => done(vec![moved(to, pressed, held)]),
        I::Move { to, over } => {
            let from = pointer.unwrap_or(to);
            let steps = u32::try_from(over.as_millis() / 16)
                .unwrap_or(u32::MAX)
                .max(1);
            paced(
                path(from, to, steps)
                    .map(|p| moved(p, pressed, held))
                    .collect(),
                over / steps,
            )
        }
        I::Down(button) => done(vec![down(
            pointer.unwrap_or(Point::ORIGIN),
            button,
            held,
            1,
        )]),
        I::Up(button) => done(vec![up(pointer.unwrap_or(Point::ORIGIN), button, held, 1)]),
        I::Click(at, button, modifiers) => done(click(at, button, modifiers, held)),
        I::DoubleClick(at) => done(vec![
            moved(at, pressed, held),
            down(at, MouseButton::Left, held, 1),
            up(at, MouseButton::Left, held, 1),
            down(at, MouseButton::Left, held, 2),
            up(at, MouseButton::Left, held, 2),
        ]),
        I::Drag {
            from,
            to,
            steps,
            over,
        } => {
            let mut events = vec![
                moved(from, pressed, held),
                down(from, MouseButton::Left, held, 1),
            ];
            events.extend(path(from, to, steps).map(|p| moved(p, Some(MouseButton::Left), held)));
            events.push(up(to, MouseButton::Left, held, 1));
            paced(events, over / steps)
        }
        I::Scroll { at, dx, dy } => done(vec![
            moved(at, pressed, held),
            PlatformInput::Scroll(ScrollEvent {
                position: at.into(),
                delta: ScrollDelta::Lines(gpui::point(dx, dy)),
                modifiers: held,
                touch_phase: TouchPhase::Moved,
                source: ScrollSource::Pointer,
            }),
        ]),
        I::Key(keystroke) => done(key_events(&keystroke, held)),
        I::KeyDown(keystroke) => {
            let held = held | keystroke.modifiers;
            holding(key_down_events(&keystroke, held), held)
        }
        I::KeyUp(keystroke) => {
            let held = without(held, keystroke.modifiers);
            holding(key_up_events(&keystroke, held), held)
        }
        I::Type(keystrokes) => done(
            keystrokes
                .iter()
                .flat_map(|k| key_events(k, held))
                .collect(),
        ),
        I::Drop(path) => {
            let at = pointer.unwrap_or(Point::new(window.width / 2.0, window.height / 2.0));
            let position = at.into();
            // The pointer comes into the window with the file, so the
            // window is back in pointer mode after any typing (gpui
            // ignores hover, and so drop targets, after a key press).
            done(vec![
                moved(at, None, held),
                PlatformInput::FileDrop(FileDropEvent::Entered {
                    position,
                    paths: ExternalPaths(smallvec![path]),
                }),
                PlatformInput::FileDrop(FileDropEvent::Submit { position }),
            ])
        }
        looks => {
            let Some(nodes) = nodes() else {
                return answer(Vec::new(), Reply::err("window closed"));
            };
            match looks {
                I::Tap { target, nth } => match target::pick(&nodes, &target, nth) {
                    Ok(node) => {
                        let (x, y) = target::centre(node.rect());
                        answer(
                            click(Point::new(x, y), MouseButton::Left, Modifiers::none(), held),
                            Reply::ok_with(format!("{x} {y}")),
                        )
                    }
                    Err(e) => answer(Vec::new(), Reply::err(e)),
                },
                I::Hover { target, nth } => match target::pick(&nodes, &target, nth) {
                    Ok(node) => {
                        let (x, y) = target::centre(node.rect());
                        answer(
                            vec![moved(Point::new(x, y), pressed, held)],
                            Reply::ok_with(format!("{x} {y}")),
                        )
                    }
                    Err(e) => answer(Vec::new(), Reply::err(e)),
                },
                I::Find { target, nth } => answer(
                    Vec::new(),
                    match target::pick(&nodes, &target, nth) {
                        Ok(node) => Reply::ok_with(target::rect_words(node.rect())),
                        Err(e) => Reply::err(e),
                    },
                ),
                I::FindAll(target) => {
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
                    answer(
                        Vec::new(),
                        if lines.is_empty() {
                            Reply::err(target::not_found(&nodes, &target))
                        } else {
                            Reply::list(lines)
                        },
                    )
                }
                I::Focused => answer(
                    Vec::new(),
                    match nodes.iter().find(|n| n.focused) {
                        Some(node) => match node.visible {
                            Some(visible) => Reply::ok_with(target::rect_words(visible)),
                            None => Reply::err(format!(
                                "not visible: {}",
                                target::rect_words(node.bounds)
                            )),
                        },
                        None => Reply::err("none"),
                    },
                ),
                I::Tree { all } => answer(
                    Vec::new(),
                    Reply::list(
                        target::filtered(&nodes, all)
                            .iter()
                            .enumerate()
                            .map(|(i, n)| target::node_line(i + 1, n))
                            .collect(),
                    ),
                ),
                other => unreachable!("{other:?} does not read the inventory"),
            }
        }
    }
}

fn moved(at: Point, pressed: Option<MouseButton>, modifiers: Modifiers) -> PlatformInput {
    PlatformInput::MouseMove(MouseMoveEvent {
        position: at.into(),
        pressed_button: pressed,
        modifiers,
    })
}

fn down(at: Point, button: MouseButton, modifiers: Modifiers, click_count: usize) -> PlatformInput {
    PlatformInput::MouseDown(MouseDownEvent {
        button,
        position: at.into(),
        modifiers,
        click_count,
        first_mouse: false,
    })
}

fn up(at: Point, button: MouseButton, modifiers: Modifiers, click_count: usize) -> PlatformInput {
    PlatformInput::MouseUp(MouseUpEvent {
        button,
        position: at.into(),
        modifiers,
        click_count,
    })
}

/// A click at `at` with `modifiers` pressed for it on top of the `held` ones.
fn click(
    at: Point,
    button: MouseButton,
    modifiers: Modifiers,
    held: Modifiers,
) -> Vec<PlatformInput> {
    let with = held | modifiers;
    let mut events = Vec::with_capacity(5);
    if modifiers.modified() {
        events.push(modifiers_changed(with));
    }
    events.push(moved(at, None, with));
    events.push(down(at, button, with, 1));
    events.push(up(at, button, with, 1));
    if modifiers.modified() {
        events.push(modifiers_changed(held));
    }
    events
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::keys;
    use crate::target::{Kind, Target, test_node};

    const WINDOW: Size = Size::new(800.0, 600.0);

    fn plan_of(interaction: Interaction, held: Modifiers, pointer: Option<Point>) -> Plan {
        plan(
            interaction,
            held,
            pointer,
            None,
            WINDOW,
            || Some(Vec::new()),
        )
    }

    fn at(event: &PlatformInput) -> Option<(f32, f32)> {
        let p = match event {
            PlatformInput::MouseMove(e) => e.position,
            PlatformInput::MouseDown(e) => e.position,
            PlatformInput::MouseUp(e) => e.position,
            PlatformInput::FileDrop(FileDropEvent::Entered { position, .. })
            | PlatformInput::FileDrop(FileDropEvent::Submit { position }) => *position,
            _ => return None,
        };
        Some((f32::from(p.x), f32::from(p.y)))
    }

    #[test]
    fn releasing_keeps_the_other_modifiers() {
        let held = Modifiers::control_shift();
        assert_eq!(without(held, Modifiers::shift()), Modifiers::control());
        assert_eq!(without(held, held), Modifiers::none());
    }

    #[test]
    fn a_modified_click_brackets_the_click_with_modifier_changes() {
        let p = plan_of(
            Interaction::Click(
                Point::new(5.0, 5.0),
                MouseButton::Left,
                Modifiers::control(),
            ),
            Modifiers::none(),
            None,
        );
        let e = &p.events;
        assert_eq!(e.len(), 5);
        assert!(matches!(&e[0], PlatformInput::ModifiersChanged(m) if m.modifiers.control));
        assert!(matches!(&e[1], PlatformInput::MouseMove(_)));
        assert!(matches!(&e[2], PlatformInput::MouseDown(d) if d.modifiers.control));
        assert!(matches!(&e[3], PlatformInput::MouseUp(_)));
        assert!(matches!(&e[4], PlatformInput::ModifiersChanged(m) if !m.modifiers.modified()));
        assert_eq!(p.reply, Reply::ok());
    }

    #[test]
    fn a_drag_presses_moves_with_the_button_held_and_releases() {
        let p = plan_of(
            Interaction::Drag {
                from: Point::ORIGIN,
                to: Point::new(100.0, 0.0),
                steps: 4,
                over: Duration::from_millis(400),
            },
            Modifiers::none(),
            None,
        );
        let e = &p.events;
        assert_eq!(e.len(), 7);
        assert!(matches!(&e[1], PlatformInput::MouseDown(_)));
        for event in &e[2..6] {
            assert!(matches!(
                event,
                PlatformInput::MouseMove(m) if m.pressed_button == Some(MouseButton::Left)
            ));
        }
        assert!(matches!(&e[6], PlatformInput::MouseUp(_)));
        assert_eq!(at(&e[6]), Some((100.0, 0.0)));
        assert_eq!(p.interval, Duration::from_millis(100));
    }

    #[test]
    fn a_spread_move_steps_every_16_ms() {
        let p = plan_of(
            Interaction::Move {
                to: Point::new(100.0, 50.0),
                over: Duration::from_millis(160),
            },
            Modifiers::none(),
            Some(Point::ORIGIN),
        );
        assert_eq!(p.events.len(), 10);
        assert!(
            p.events
                .iter()
                .all(|e| matches!(e, PlatformInput::MouseMove(_)))
        );
        assert_eq!(p.interval, Duration::from_millis(16));
        assert_eq!(at(&p.events[9]), Some((100.0, 50.0)));
    }

    #[test]
    fn keyup_releases_only_its_modifiers() {
        let shift = keys::keystroke("shift+a").unwrap();
        let p = plan_of(Interaction::KeyUp(shift), Modifiers::control_shift(), None);
        assert_eq!(p.held, Modifiers::control());
    }

    #[test]
    fn tap_without_a_match_sends_nothing() {
        let p = plan(
            Interaction::Tap {
                target: Target::parse("Nothing"),
                nth: None,
            },
            Modifiers::none(),
            None,
            None,
            WINDOW,
            || {
                Some(vec![test_node(
                    Kind::Text,
                    None,
                    (0.0, 0.0, 10.0, 10.0),
                    Some("Save"),
                )])
            },
        );
        assert!(p.events.is_empty());
        assert!(matches!(&p.reply, Reply::Err(e) if e.starts_with("not found:")));
    }

    #[test]
    fn tap_clicks_the_centre() {
        let p = plan(
            Interaction::Tap {
                target: Target::parse("Save"),
                nth: None,
            },
            Modifiers::none(),
            None,
            None,
            WINDOW,
            || {
                Some(vec![test_node(
                    Kind::Text,
                    None,
                    (10.0, 20.0, 40.0, 20.0),
                    Some("Save"),
                )])
            },
        );
        assert_eq!(p.reply, Reply::ok_with("30 30"));
        assert_eq!(p.events.len(), 3);
        assert!(p.events.iter().all(|e| at(e) == Some((30.0, 30.0))));
    }

    #[test]
    fn a_drop_without_a_pointer_lands_in_the_middle() {
        let p = plan_of(
            Interaction::Drop(PathBuf::from("/tmp/a.txt")),
            Modifiers::none(),
            None,
        );
        assert_eq!(p.events.len(), 3);
        assert!(p.events.iter().all(|e| at(e) == Some((400.0, 300.0))));
    }

    #[test]
    fn target_interactions_on_a_closed_window_answer_window_closed() {
        let looks = [
            Interaction::Tap {
                target: Target::parse("x"),
                nth: None,
            },
            Interaction::Hover {
                target: Target::parse("x"),
                nth: None,
            },
            Interaction::Find {
                target: Target::parse("x"),
                nth: None,
            },
            Interaction::FindAll(Target::parse("x")),
            Interaction::Focused,
            Interaction::Tree { all: false },
        ];
        for interaction in looks {
            let p = plan(interaction, Modifiers::none(), None, None, WINDOW, || None);
            assert!(p.events.is_empty());
            assert_eq!(p.reply, Reply::err("window closed"));
        }
    }
}
