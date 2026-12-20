//! Key specifications of the control protocol (`key ctrl+s`, `key shift+tab`)
//! and the keyboard events a Linux platform reports for them.
//!
//! The keystrokes follow what gpui's X11 and Wayland backends report on a US
//! layout: letters are lower case with Shift for capitals, a shifted digit or
//! punctuation key is its symbol without Shift (`!`, `?`), and only printable
//! input carries a `key_char` (Enter and Tab do not).

use gpui::{KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ModifiersChangedEvent, PlatformInput};

/// Named keys and the gpui key each stands for, canonical names first, then
/// aliases.
const KEYS: &[(&str, &str)] = &[
    ("enter", "enter"),
    ("escape", "escape"),
    ("tab", "tab"),
    ("backspace", "backspace"),
    ("delete", "delete"),
    ("insert", "insert"),
    ("space", "space"),
    ("arrowup", "up"),
    ("arrowdown", "down"),
    ("arrowleft", "left"),
    ("arrowright", "right"),
    ("home", "home"),
    ("end", "end"),
    ("pageup", "pageup"),
    ("pagedown", "pagedown"),
    ("f1", "f1"),
    ("f2", "f2"),
    ("f3", "f3"),
    ("f4", "f4"),
    ("f5", "f5"),
    ("f6", "f6"),
    ("f7", "f7"),
    ("f8", "f8"),
    ("f9", "f9"),
    ("f10", "f10"),
    ("f11", "f11"),
    ("f12", "f12"),
    ("up", "up"),
    ("down", "down"),
    ("left", "left"),
    ("right", "right"),
    ("esc", "escape"),
    ("return", "enter"),
    ("del", "delete"),
    ("pgup", "pageup"),
    ("pgdown", "pagedown"),
    ("pgdn", "pagedown"),
];

/// What Shift types on each digit key, `0` to `9`.
const SHIFTED_DIGITS: &str = ")!@#$%^&*(";

/// Unshifted and shifted character of a US layout's punctuation keys.
const PUNCTUATION: &[(char, char)] = &[
    ('`', '~'),
    ('-', '_'),
    ('=', '+'),
    ('[', '{'),
    (']', '}'),
    ('\\', '|'),
    (';', ':'),
    ('\'', '"'),
    (',', '<'),
    ('.', '>'),
    ('/', '?'),
];

/// What a US layout types for `c` with Shift held.
fn us_shifted(c: char) -> char {
    if c.is_ascii_lowercase() {
        return c.to_ascii_uppercase();
    }
    if let Some(digit) = c.to_digit(10) {
        return SHIFTED_DIGITS.chars().nth(digit as usize).unwrap_or(c);
    }
    PUNCTUATION
        .iter()
        .find(|(plain, _)| *plain == c)
        .map_or(c, |(_, shifted)| *shifted)
}

/// Every key name `key` accepts, comma separated, for help and errors.
pub(crate) fn key_names() -> String {
    let names: Vec<&str> = KEYS.iter().map(|(name, _)| *name).collect();
    names.join(", ")
}

/// Ctrl, Alt and Super turn a key into a shortcut rather than text.
fn types_text(modifiers: Modifiers) -> bool {
    !(modifiers.control || modifiers.alt || modifiers.platform)
}

/// `[ctrl+][shift+][alt+][super+]KEY`, modifiers in any order. `KEY` is one
/// character or a key name.
pub(crate) fn keystroke(spec: &str) -> Result<Keystroke, String> {
    let mut modifiers = Modifiers::none();
    let mut rest = spec;
    'prefixes: loop {
        for prefix in ["ctrl+", "shift+", "alt+", "super+"] {
            if rest.len() > prefix.len()
                && rest.is_char_boundary(prefix.len())
                && rest[..prefix.len()].eq_ignore_ascii_case(prefix)
            {
                match prefix {
                    "ctrl+" => modifiers.control = true,
                    "shift+" => modifiers.shift = true,
                    "alt+" => modifiers.alt = true,
                    _ => modifiers.platform = true,
                }
                rest = &rest[prefix.len()..];
                continue 'prefixes;
            }
        }
        break;
    }
    if rest.starts_with("code:") {
        return Err(format!(
            "physical key codes do not exist in gpui; keys: {}",
            key_names()
        ));
    }
    let mut chars = rest.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Ok(character(c, modifiers)),
        _ => {
            let key = KEYS
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(rest))
                .map(|(_, key)| *key)
                .ok_or_else(|| format!("unknown key {rest:?}; keys: {}", key_names()))?;
            Ok(named(key, modifiers))
        }
    }
}

/// A character key as a US layout reports it: a capital is its letter with
/// Shift, Shift on a digit or punctuation key gives its symbol without Shift.
pub(crate) fn character(c: char, modifiers: Modifiers) -> Keystroke {
    if c == ' ' {
        return named("space", modifiers);
    }
    let mut modifiers = modifiers;
    let typed = if c.is_ascii_uppercase() {
        modifiers.shift = true;
        c
    } else if modifiers.shift {
        us_shifted(c)
    } else {
        c
    };
    let key: String = typed.to_lowercase().collect();
    // Shift stays only on keys that have case, as on X11 and Wayland.
    if key.to_lowercase() == key.to_uppercase() {
        modifiers.shift = false;
    }
    Keystroke {
        modifiers,
        key,
        key_char: types_text(modifiers).then(|| typed.to_string()),
    }
}

/// A named key; space is the one that types something.
pub(crate) fn named(key: &str, modifiers: Modifiers) -> Keystroke {
    Keystroke {
        modifiers,
        key: key.to_owned(),
        key_char: (key == "space" && types_text(modifiers)).then(|| " ".to_owned()),
    }
}

pub(crate) fn modifiers_changed(modifiers: Modifiers) -> PlatformInput {
    PlatformInput::ModifiersChanged(ModifiersChangedEvent {
        modifiers,
        ..Default::default()
    })
}

/// The modifier change and press a keyboard reports when a key goes down
/// while the modifiers `held` are already down.
pub(crate) fn key_down_events(keystroke: &Keystroke, held: Modifiers) -> Vec<PlatformInput> {
    let modifiers = keystroke.modifiers | held;
    let mut events = Vec::with_capacity(2);
    if keystroke.modifiers.modified() {
        events.push(modifiers_changed(modifiers));
    }
    events.push(PlatformInput::KeyDown(KeyDownEvent {
        keystroke: Keystroke {
            modifiers,
            key: keystroke.key.clone(),
            key_char: keystroke.key_char.clone().filter(|_| types_text(modifiers)),
        },
        is_held: false,
        prefer_character_input: false,
    }));
    events
}

/// The release and modifier change a keyboard reports when a key goes up,
/// leaving the modifiers `remaining` down.
pub(crate) fn key_up_events(keystroke: &Keystroke, remaining: Modifiers) -> Vec<PlatformInput> {
    vec![
        PlatformInput::KeyUp(KeyUpEvent {
            keystroke: keystroke.clone(),
        }),
        modifiers_changed(remaining),
    ]
}

/// A key press and release, bracketed by the modifier changes a keyboard
/// reports around them, while the modifiers `held` are down.
pub(crate) fn key_events(keystroke: &Keystroke, held: Modifiers) -> Vec<PlatformInput> {
    let mut events = key_down_events(keystroke, held);
    events.push(PlatformInput::KeyUp(KeyUpEvent {
        keystroke: keystroke.clone(),
    }));
    if keystroke.modifiers.modified() {
        events.push(modifiers_changed(held));
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(spec: &str) -> Keystroke {
        keystroke(spec).unwrap()
    }

    #[test]
    fn keystroke_modifiers_in_any_order() {
        let a = parse("ctrl+shift+k");
        let b = parse("Shift+CTRL+k");
        assert_eq!(a, b);
        assert!(a.modifiers.control && a.modifiers.shift);
        assert_eq!(a.key, "k");
        assert_eq!(a.key_char, None, "a shortcut types nothing");
    }

    #[test]
    fn characters_follow_the_linux_backends() {
        let k = parse("a");
        assert_eq!((k.key.as_str(), k.key_char.as_deref()), ("a", Some("a")));
        for spec in ["A", "shift+a"] {
            let k = parse(spec);
            assert_eq!(k.key, "a", "{spec}");
            assert!(k.modifiers.shift, "{spec}");
            assert_eq!(k.key_char.as_deref(), Some("A"), "{spec}");
        }
        for spec in ["!", "shift+1"] {
            let k = parse(spec);
            assert_eq!(k.key, "!", "{spec}");
            assert!(!k.modifiers.shift, "{spec}");
            assert_eq!(k.key_char.as_deref(), Some("!"), "{spec}");
        }
        assert_eq!(parse("shift+/").key, "?");
        assert_eq!(parse("é").key_char.as_deref(), Some("é"));
    }

    #[test]
    fn named_keys_and_space() {
        let k = parse("shift+enter");
        assert_eq!(k.key, "enter");
        assert!(k.modifiers.shift);
        assert_eq!(k.key_char, None);
        assert_eq!(parse("tab").key_char, None);
        assert_eq!(parse("ctrl+space").key_char, None);
        assert_eq!(parse("space").key_char.as_deref(), Some(" "));
        assert_eq!(parse(" ").key, "space");
    }

    #[test]
    fn aliases_resolve_to_their_gpui_key() {
        for (alias, key) in [
            ("left", "left"),
            ("arrowleft", "left"),
            ("right", "right"),
            ("up", "up"),
            ("down", "down"),
            ("esc", "escape"),
            ("return", "enter"),
            ("del", "delete"),
            ("pgup", "pageup"),
            ("pgdown", "pagedown"),
            ("pgdn", "pagedown"),
            ("insert", "insert"),
            ("F12", "f12"),
        ] {
            let k = parse(&format!("shift+{alias}"));
            assert_eq!(k.key, key, "{alias}");
            assert!(k.modifiers.shift, "{alias}");
        }
    }

    #[test]
    fn unknown_keys_and_codes_list_the_known_names() {
        let e = keystroke("nokey").unwrap_err();
        assert!(
            e.starts_with("unknown key \"nokey\"; keys: enter, escape"),
            "{e}"
        );
        let e = keystroke("code:Backquote").unwrap_err();
        assert!(
            e.starts_with("physical key codes do not exist in gpui; keys: enter"),
            "{e}"
        );
    }

    #[test]
    fn held_modifiers_join_presses_and_stay_after_releases() {
        let ctrl = Modifiers::control();
        let events = key_down_events(&parse("b"), ctrl);
        let [PlatformInput::KeyDown(press)] = events.as_slice() else {
            panic!("not a lone press: {events:?}");
        };
        assert_eq!(press.keystroke.modifiers, ctrl);
        assert_eq!(press.keystroke.key_char, None);

        let events = key_up_events(&parse("ctrl+a"), Modifiers::shift());
        let [
            PlatformInput::KeyUp(release),
            PlatformInput::ModifiersChanged(remaining),
        ] = events.as_slice()
        else {
            panic!("not a release: {events:?}");
        };
        assert_eq!(release.keystroke.modifiers, ctrl);
        assert_eq!(remaining.modifiers, Modifiers::shift());
    }

    #[test]
    fn a_modified_key_is_bracketed_by_modifier_changes() {
        let events = key_events(&parse("ctrl+k"), Modifiers::none());
        assert_eq!(events.len(), 4);
        assert!(matches!(&events[0], PlatformInput::ModifiersChanged(e) if e.modifiers.control));
        assert!(
            matches!(&events[3], PlatformInput::ModifiersChanged(e) if !e.modifiers.modified())
        );
        assert_eq!(key_events(&parse("a"), Modifiers::none()).len(), 2);
    }
}
