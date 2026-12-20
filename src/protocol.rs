//! The control protocol: one request line per connection; the reply is
//! everything the host writes until it closes the connection, its first line
//! `ok ...` or `err <reason>`, further lines payload. Coordinates are
//! UI-logical pixels; a PNG pixel is a logical pixel times the scale.

use std::path::PathBuf;
use std::time::Duration;

use gpui::{Keystroke, Modifiers, MouseButton};

use crate::geometry::{Point, Rect, Size};
use crate::keys;
use crate::target::Target;

/// One built-in command as `help`, the parser and `ctl` know it.
pub(crate) struct Spec {
    pub(crate) name: &'static str,
    pub(crate) synopsis: &'static str,
    pub(crate) summary: &'static str,
    /// The `--` options taken from the front of the arguments.
    pub(crate) options: OptionSpec,
    /// The argument after the options is a file path; `ctl` makes it absolute.
    pub(crate) path: bool,
}

/// A command without `--` options or a path.
const fn plain(name: &'static str, synopsis: &'static str, summary: &'static str) -> Spec {
    Spec {
        name,
        synopsis,
        summary,
        options: &[],
        path: false,
    }
}

/// Every built-in command, in `help` order.
pub(crate) const COMMANDS: &[Spec] = &[
    plain("help", "help", "commands, target grammar, key names"),
    plain(
        "info",
        "info",
        "pid, app name, window size, scale, appearance, backend, window count",
    ),
    plain(
        "windows",
        "windows",
        "open windows: ok N, then one line each",
    ),
    plain("size", "size", "UI size and total scale: ok W H SCALE"),
    plain(
        "move",
        "move X Y [MS]",
        "move the pointer, spread over MS milliseconds",
    ),
    plain("down", "down [BUTTON]", "press left|right|middle"),
    plain("up", "up [BUTTON]", "release left|right|middle"),
    plain(
        "click",
        "click X Y [BUTTON] [MODS]",
        "click at a point; MODS like ctrl+shift",
    ),
    plain("dblclick", "dblclick X Y", "double-click at a point"),
    plain(
        "drag",
        "drag X1 Y1 X2 Y2 [STEPS] [MS]",
        "drag with the left button",
    ),
    plain(
        "scroll",
        "scroll X Y DY [DX]",
        "wheel lines; DY>0 scrolls up, DY<0 scrolls down",
    ),
    plain(
        "key",
        "key SPEC",
        "press and release a key: a, ctrl+s, shift+tab",
    ),
    plain("keydown", "keydown SPEC", "press a key and hold it"),
    plain("keyup", "keyup SPEC", "release a held key"),
    plain(
        "type",
        "type [-e] TEXT",
        "type text, spaces kept; -e: \\n Enter, \\t Tab, \\\\ backslash",
    ),
    Spec {
        options: NTH_OPTIONS,
        ..plain(
            "tap",
            "tap [--nth N] TARGET",
            "left-click the centre of a widget: ok X Y",
        )
    },
    Spec {
        options: NTH_OPTIONS,
        ..plain(
            "hover",
            "hover [--nth N] TARGET",
            "move the pointer to the centre of a widget: ok X Y",
        )
    },
    Spec {
        options: NTH_OPTIONS,
        ..plain(
            "find",
            "find [--nth N] TARGET",
            "visible bounds of a widget: ok X Y W H",
        )
    },
    plain(
        "find-all",
        "find-all TARGET",
        "every match: ok N, then X Y W H per line",
    ),
    plain(
        "focused",
        "focused",
        "bounds of the focused widget: ok X Y W H or err none",
    ),
    Spec {
        options: TREE_OPTIONS,
        ..plain(
            "tree",
            "tree [--all]",
            "widget inventory: ok N, then one node per line",
        )
    },
    Spec {
        options: TIMEOUT_OPTIONS,
        ..plain(
            "wait-for",
            "wait-for [--timeout MS] TARGET",
            "wait until a target is visible: ok X Y W H",
        )
    },
    Spec {
        options: TIMEOUT_OPTIONS,
        ..plain(
            "wait-gone",
            "wait-gone [--timeout MS] TARGET",
            "wait until no match is visible",
        )
    },
    Spec {
        options: TIMEOUT_OPTIONS,
        ..plain(
            "wait-idle",
            "wait-idle [--timeout MS] [MS]",
            "wait for MS quiet (default 200): ok idle, ok animating, or err timeout after --timeout (default 10000)",
        )
    },
    Spec {
        options: SCREENSHOT_OPTIONS,
        path: true,
        ..plain(
            "screenshot",
            "screenshot [--annotate] [--no-pointer] [--crop X Y W H] [--zoom N] PATH",
            "write a PNG: ok PATH WxH scale S (--no-pointer: no hover state)",
        )
    },
    Spec {
        path: true,
        ..plain("record", "record PATH", "record an H.264 video with ffmpeg")
    },
    plain("record-stop", "record-stop", "finish the recording"),
    plain(
        "resize",
        "resize W H",
        "resize the window in OS-logical px: ok W H",
    ),
    plain("scale", "scale F", "set the OS scale factor"),
    plain(
        "appearance",
        "appearance dark|light",
        "switch the system appearance",
    ),
    plain("clip", "clip", "read the clipboard"),
    plain(
        "clip-set",
        "clip-set [-e] TEXT",
        "write the clipboard; -e as in type",
    ),
    Spec {
        path: true,
        ..plain(
            "drop",
            "drop PATH",
            "drag a file onto the window and drop it",
        )
    },
    plain("quit", "quit", "close the window and exit: ok or ok forced"),
];

/// The built-in command called `name`.
pub(crate) fn spec(name: &str) -> Option<&'static Spec> {
    COMMANDS.iter().find(|spec| spec.name == name)
}

/// The lines after the command list in `help`.
pub(crate) fn help_footer() -> Vec<String> {
    vec![
        "targets: #ID, ~SUBSTRING, =TEXT, TEXT, --nth N".to_owned(),
        format!("keys: {}", crate::keys::key_names()),
        "coordinates: UI-logical; PNG px = logical x scale".to_owned(),
    ]
}

/// The command lines of `help`: `synopsis - summary`.
pub(crate) fn help_lines() -> impl Iterator<Item = String> {
    COMMANDS
        .iter()
        .map(|spec| format!("{} - {}", spec.synopsis, spec.summary))
}

/// What `screenshot` was asked for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shot {
    pub(crate) path: PathBuf,
    pub(crate) annotate: bool,
    /// Logical rectangle to cut out.
    pub(crate) crop: Option<Rect>,
    pub(crate) zoom: u32,
    /// Render without the pointer, so no widget shows hover state.
    pub(crate) no_pointer: bool,
}

/// One request line, by what it needs to run.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Command {
    Process(ProcessCommand),
    Window(WindowCommand),
    Interaction(Interaction),
}

/// About the process; a window selector is ignored (`info` reads it).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ProcessCommand {
    Help,
    Info,
    Windows,
    WaitIdle {
        quiet: Duration,
        timeout: Duration,
    },
    RecordStop,
    Appearance(Appearance),
    Clip,
    ClipSet(String),
    Quit,
    /// A command the app registered with `Remote::command`; `args` is the
    /// raw remainder of the line.
    Custom {
        name: String,
        args: String,
    },
}

/// Needs the host's window state or renderer.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum WindowCommand {
    Size,
    WaitFor {
        target: Target,
        timeout: Duration,
    },
    WaitGone {
        target: Target,
        timeout: Duration,
    },
    Screenshot(Shot),
    Record(PathBuf),
    /// OS-logical window size.
    Resize(Size),
    Scale(f32),
}

/// Acts on or reads the window's widgets: pointer, keys, typing, drop,
/// target lookups.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Interaction {
    /// `over` spreads the move from the current cursor across that time.
    Move {
        to: Point,
        over: Duration,
    },
    Down(MouseButton),
    Up(MouseButton),
    Click(Point, MouseButton, Modifiers),
    DoubleClick(Point),
    Drag {
        from: Point,
        to: Point,
        steps: u32,
        over: Duration,
    },
    Scroll {
        at: Point,
        dx: f32,
        dy: f32,
    },
    Key(Keystroke),
    KeyDown(Keystroke),
    KeyUp(Keystroke),
    /// Key presses, one per character; `type -e` turns `\n` and `\t` into
    /// Enter and Tab.
    Type(Vec<Keystroke>),
    Tap {
        target: Target,
        nth: Option<usize>,
    },
    Hover {
        target: Target,
        nth: Option<usize>,
    },
    Find {
        target: Target,
        nth: Option<usize>,
    },
    FindAll(Target),
    Focused,
    Tree {
        all: bool,
    },
    Drop(PathBuf),
}

/// The options a command accepts: name and number of values.
pub(crate) type OptionSpec = &'static [(&'static str, usize)];

const SCREENSHOT_OPTIONS: OptionSpec = &[
    ("--annotate", 0),
    ("--no-pointer", 0),
    ("--crop", 4),
    ("--zoom", 1),
];
const NTH_OPTIONS: OptionSpec = &[("--nth", 1)];
const TIMEOUT_OPTIONS: OptionSpec = &[("--timeout", 1)];
const TREE_OPTIONS: OptionSpec = &[("--all", 0)];

/// Options in the order given, each with its values.
pub(crate) type Options<'a> = Vec<(&'static str, Vec<&'a str>)>;

/// Options taken from the front of `rest` while the next word starts with
/// `--`; the remainder is returned verbatim, inner spaces kept.
pub(crate) fn split_options(rest: &str, spec: OptionSpec) -> Result<(Options<'_>, &str), String> {
    let mut options = Vec::new();
    let mut rest = rest.trim_start();
    while rest.starts_with("--") {
        let (word, after) = next_word(rest);
        let Some(&(name, count)) = spec.iter().find(|(name, _)| *name == word) else {
            return Err(format!("unknown option {word}"));
        };
        rest = after;
        let mut values = Vec::with_capacity(count);
        for _ in 0..count {
            let (value, after) = next_word(rest);
            if value.is_empty() {
                return Err(format!("{name} needs {count} value(s)"));
            }
            values.push(value);
            rest = after;
        }
        options.push((name, values));
    }
    Ok((options, rest))
}

/// One request line: a command and the window it addresses.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Request {
    /// The 1-based window number of a leading `@N`; `None` addresses the
    /// oldest open window.
    pub(crate) window: Option<usize>,
    pub(crate) command: Command,
}

impl Request {
    pub(crate) fn parse(line: &str) -> Result<Self, String> {
        let line = line.trim_end_matches(['\r', '\n']);
        let Some(selector) = line.strip_prefix('@') else {
            return Ok(Request {
                window: None,
                command: Command::parse(line)?,
            });
        };
        let (number, rest) = next_word(selector);
        let window = match number.parse::<usize>() {
            Ok(n) if n >= 1 => n,
            _ => {
                return Err(format!(
                    "window selector \"@{number}\" is not a window number"
                ));
            }
        };
        Ok(Request {
            window: Some(window),
            command: Command::parse(rest)?,
        })
    }
}

/// The first whitespace-separated word and what follows it, leading
/// whitespace of the remainder removed.
fn next_word(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    (&text[..end], text[end..].trim_start())
}

impl Command {
    pub(crate) fn parse(line: &str) -> Result<Self, String> {
        let line = line.trim_end_matches(['\r', '\n']);
        let (name, rest) = line.split_once(' ').unwrap_or((line, ""));
        if name.is_empty() {
            return Err("empty command".to_owned());
        }
        let Some(spec) = spec(name) else {
            return Ok(Command::Process(ProcessCommand::Custom {
                name: name.to_owned(),
                args: rest.to_owned(),
            }));
        };
        let usage = spec.synopsis;
        let words: Vec<&str> = rest.split_whitespace().collect();
        let arity = |min: usize, max: usize| {
            if (min..=max).contains(&words.len()) {
                Ok(())
            } else if words.len() < min {
                Err(format!("{name}: missing argument; usage: {usage}"))
            } else {
                Err(format!("{name}: wrong number of arguments; usage: {usage}"))
            }
        };
        let required = |text: &str| {
            if text.trim().is_empty() {
                Err(format!("{name}: missing argument; usage: {usage}"))
            } else {
                Ok(())
            }
        };
        let options = || {
            split_options(rest, spec.options).map_err(|e| format!("{name}: {e}; usage: {usage}"))
        };
        // A macro, not a closure: the wrapped results have different types.
        macro_rules! value {
            ($result:expr) => {
                $result.map_err(|e: String| format!("{name}: {e}"))
            };
        }
        use {Interaction as I, ProcessCommand as P, WindowCommand as W};
        let command = match name {
            "help" => {
                arity(0, 0)?;
                Command::Process(P::Help)
            }
            "info" => {
                arity(0, 0)?;
                Command::Process(P::Info)
            }
            "windows" => {
                arity(0, 0)?;
                Command::Process(P::Windows)
            }
            "size" => {
                arity(0, 0)?;
                Command::Window(W::Size)
            }
            "move" => {
                arity(2, 3)?;
                Command::Interaction(I::Move {
                    to: value!(point(words[0], words[1]))?,
                    over: value!(spread(words.get(2).copied()))?,
                })
            }
            "down" | "up" => {
                arity(0, 1)?;
                let button = value!(button(words.first().copied()))?;
                Command::Interaction(if name == "down" {
                    I::Down(button)
                } else {
                    I::Up(button)
                })
            }
            "click" => {
                arity(2, 4)?;
                Command::Interaction(I::Click(
                    value!(point(words[0], words[1]))?,
                    value!(button(words.get(2).copied()))?,
                    value!(held(words.get(3).copied()))?,
                ))
            }
            "dblclick" => {
                arity(2, 2)?;
                Command::Interaction(I::DoubleClick(value!(point(words[0], words[1]))?))
            }
            "drag" => {
                arity(4, 6)?;
                let steps = match words.get(4) {
                    Some(s) => value!(
                        s.parse::<u32>()
                            .ok()
                            .filter(|s| (1..=1000).contains(s))
                            .ok_or_else(|| format!("steps {s:?} is not an integer from 1 to 1000"))
                    )?,
                    None => 10,
                };
                Command::Interaction(I::Drag {
                    from: value!(point(words[0], words[1]))?,
                    to: value!(point(words[2], words[3]))?,
                    steps,
                    over: value!(spread(words.get(5).copied()))?,
                })
            }
            "scroll" => {
                arity(3, 4)?;
                Command::Interaction(I::Scroll {
                    at: value!(point(words[0], words[1]))?,
                    dy: value!(number(words[2]))?,
                    dx: value!(words.get(3).map_or(Ok(0.0), |w| number(w)))?,
                })
            }
            "key" | "keydown" | "keyup" => {
                arity(1, 1)?;
                let keystroke = keys::keystroke(words[0])?;
                Command::Interaction(match name {
                    "key" => I::Key(keystroke),
                    "keydown" => I::KeyDown(keystroke),
                    _ => I::KeyUp(keystroke),
                })
            }
            "type" => {
                let keystrokes = match escaped(rest) {
                    Some(text) => {
                        required(text)?;
                        value!(unescape(text))?
                            .chars()
                            .map(|c| match c {
                                '\n' => keys::named("enter", Modifiers::none()),
                                '\t' => keys::named("tab", Modifiers::none()),
                                c => keys::character(c, Modifiers::none()),
                            })
                            .collect()
                    }
                    None => {
                        required(rest)?;
                        rest.chars()
                            .map(|c| keys::character(c, Modifiers::none()))
                            .collect()
                    }
                };
                Command::Interaction(I::Type(keystrokes))
            }
            "tap" | "hover" | "find" => {
                let (opts, target) = options()?;
                required(target)?;
                let mut nth = None;
                for (_, values) in opts {
                    nth = Some(value!(positive(values[0], "--nth"))?);
                }
                let target = Target::parse(target);
                Command::Interaction(match name {
                    "tap" => I::Tap { target, nth },
                    "hover" => I::Hover { target, nth },
                    _ => I::Find { target, nth },
                })
            }
            "find-all" => {
                required(rest)?;
                Command::Interaction(I::FindAll(Target::parse(rest.trim_start())))
            }
            "focused" => {
                arity(0, 0)?;
                Command::Interaction(I::Focused)
            }
            "tree" => {
                let (opts, rest) = options()?;
                if !rest.is_empty() {
                    return Err(format!("{name}: wrong number of arguments; usage: {usage}"));
                }
                Command::Interaction(I::Tree {
                    all: !opts.is_empty(),
                })
            }
            "wait-for" | "wait-gone" => {
                let (opts, target) = options()?;
                required(target)?;
                let timeout = value!(timeout_from(&opts, 5000))?;
                let target = Target::parse(target);
                Command::Window(if name == "wait-for" {
                    W::WaitFor { target, timeout }
                } else {
                    W::WaitGone { target, timeout }
                })
            }
            "wait-idle" => {
                let (opts, rest) = options()?;
                let words: Vec<&str> = rest.split_whitespace().collect();
                if words.len() > 1 {
                    return Err(format!("{name}: wrong number of arguments; usage: {usage}"));
                }
                Command::Process(P::WaitIdle {
                    quiet: match words.first() {
                        Some(&ms) => value!(millis(Some(ms)))?,
                        None => Duration::from_millis(200),
                    },
                    timeout: value!(timeout_from(&opts, 10_000))?,
                })
            }
            "screenshot" => {
                let (opts, path) = options()?;
                required(path)?;
                let mut shot = Shot {
                    path: PathBuf::from(path),
                    annotate: false,
                    crop: None,
                    zoom: 1,
                    no_pointer: false,
                };
                for (option, values) in opts {
                    match option {
                        "--annotate" => shot.annotate = true,
                        "--no-pointer" => shot.no_pointer = true,
                        "--crop" => {
                            let [x, y, w, h] = [values[0], values[1], values[2], values[3]];
                            let origin = value!(point(x, y))?;
                            let size = Size::new(value!(number(w))?, value!(number(h))?);
                            if size.width <= 0.0 || size.height <= 0.0 {
                                return Err(format!("{name}: crop size must be positive"));
                            }
                            shot.crop = Some(Rect::new(origin, size));
                        }
                        _ => {
                            shot.zoom = values[0]
                                .parse::<u32>()
                                .ok()
                                .filter(|z| (1..=8).contains(z))
                                .ok_or_else(|| format!("{name}: zoom must be 1-8"))?;
                        }
                    }
                }
                Command::Window(W::Screenshot(shot))
            }
            "record" => {
                required(rest)?;
                Command::Window(W::Record(PathBuf::from(rest)))
            }
            "record-stop" => {
                arity(0, 0)?;
                Command::Process(P::RecordStop)
            }
            "resize" => {
                arity(2, 2)?;
                Command::Window(W::Resize(Size::new(
                    value!(parse_extent(words[0]))?,
                    value!(parse_extent(words[1]))?,
                )))
            }
            "scale" => {
                arity(1, 1)?;
                Command::Window(W::Scale(value!(parse_scale(words[0]))?))
            }
            "appearance" => {
                arity(1, 1)?;
                Command::Process(P::Appearance(value!(parse_appearance(words[0]))?))
            }
            "clip" => {
                arity(0, 0)?;
                Command::Process(P::Clip)
            }
            "clip-set" => Command::Process(P::ClipSet(match escaped(rest) {
                Some(text) => value!(unescape(text))?,
                None => rest.to_owned(),
            })),
            "drop" => {
                required(rest)?;
                Command::Interaction(I::Drop(PathBuf::from(rest)))
            }
            "quit" => {
                arity(0, 0)?;
                Command::Process(P::Quit)
            }
            other => unreachable!("built-in command {other} without a parser"),
        };
        Ok(command)
    }
}

/// One side of the window: finite and from 1 to 16384, or the layout has
/// nothing to divide or the surface cannot be built.
pub(crate) fn parse_extent(text: &str) -> Result<f32, String> {
    match text.parse::<f32>() {
        Ok(v) if v.is_finite() && (1.0..=16384.0).contains(&v) => Ok(v),
        _ => Err(format!("{text:?} is not a size from 1 to 16384")),
    }
}

pub(crate) fn parse_scale(text: &str) -> Result<f32, String> {
    match text.parse::<f32>() {
        Ok(v) if v.is_finite() && (0.25..=8.0).contains(&v) => Ok(v),
        _ => Err(format!("scale {text:?} is not a number from 0.25 to 8")),
    }
}

/// The system appearance the pretend desktop reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Appearance {
    Dark,
    Light,
}

impl Appearance {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }
}

pub(crate) fn parse_appearance(text: &str) -> Result<Appearance, String> {
    match text {
        "dark" => Ok(Appearance::Dark),
        "light" => Ok(Appearance::Light),
        other => Err(format!("appearance {other:?} is not dark or light")),
    }
}

fn number(text: &str) -> Result<f32, String> {
    text.parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
        .ok_or_else(|| format!("{text:?} is not a number"))
}

fn positive(text: &str, what: &str) -> Result<usize, String> {
    text.parse::<usize>()
        .ok()
        .filter(|&n| n > 0)
        .ok_or_else(|| format!("{what} {text:?} is not a positive integer"))
}

/// An optional duration in milliseconds, at most `max_ms` (`limit` names the
/// cap in the error); missing is zero.
fn millis_up_to(text: Option<&str>, max_ms: u64, limit: &str) -> Result<Duration, String> {
    let Some(ms) = text else {
        return Ok(Duration::ZERO);
    };
    match ms.parse::<u64>() {
        Ok(n) if n <= max_ms => Ok(Duration::from_millis(n)),
        Ok(_) => Err(format!("{ms:?} ms is more than {limit}")),
        Err(_) => Err(format!("{ms:?} is not a number of milliseconds")),
    }
}

/// A wait or timeout: at most an hour.
pub(crate) fn millis(text: Option<&str>) -> Result<Duration, String> {
    millis_up_to(text, 3_600_000, "an hour")
}

/// The time a pointer move or drag is spread over: at most a minute.
fn spread(text: Option<&str>) -> Result<Duration, String> {
    millis_up_to(text, 60_000, "a minute")
}

/// The value of the last `--timeout` among `opts`, or `default_ms`.
fn timeout_from(opts: &Options<'_>, default_ms: u64) -> Result<Duration, String> {
    let mut timeout = Duration::from_millis(default_ms);
    for (_, values) in opts {
        timeout = millis(Some(values[0]))?;
    }
    Ok(timeout)
}

/// The text after a leading `-e` flag of `type` and `clip-set`.
fn escaped(rest: &str) -> Option<&str> {
    if rest == "-e" {
        Some("")
    } else {
        rest.strip_prefix("-e ")
    }
}

/// `\n` newline, `\t` tab, `\\` backslash.
fn unescape(text: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some(other) => return Err(format!("unknown escape \\{other} (use \\n, \\t, \\\\)")),
            None => return Err("unknown escape \\ at end of text (use \\n, \\t, \\\\)".to_owned()),
        }
    }
    Ok(out)
}

fn point(x: &str, y: &str) -> Result<Point, String> {
    Ok(Point::new(number(x)?, number(y)?))
}

fn button(name: Option<&str>) -> Result<MouseButton, String> {
    match name {
        None | Some("left") => Ok(MouseButton::Left),
        Some("right") => Ok(MouseButton::Right),
        Some("middle") => Ok(MouseButton::Middle),
        Some(other) => Err(format!("unknown button {other:?}")),
    }
}

/// `ctrl`, `shift+alt`, ...: the modifiers a click is made with.
fn held(spec: Option<&str>) -> Result<Modifiers, String> {
    let mut modifiers = Modifiers::none();
    for name in spec.into_iter().flat_map(|spec| spec.split('+')) {
        match name.to_ascii_lowercase().as_str() {
            "ctrl" => modifiers.control = true,
            "shift" => modifiers.shift = true,
            "alt" => modifiers.alt = true,
            "super" => modifiers.platform = true,
            other => return Err(format!("unknown modifier {other:?}")),
        }
    }
    Ok(modifiers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arity_errors_carry_the_usage() {
        assert_eq!(
            Command::parse("size extra").unwrap_err(),
            "size: wrong number of arguments; usage: size"
        );
        assert_eq!(
            Command::parse("click 1").unwrap_err(),
            "click: missing argument; usage: click X Y [BUTTON] [MODS]"
        );
        assert_eq!(
            Command::parse("type").unwrap_err(),
            "type: missing argument; usage: type [-e] TEXT"
        );
        assert_eq!(
            Command::parse("tap --nth 2").unwrap_err(),
            "tap: missing argument; usage: tap [--nth N] TARGET"
        );
        assert!(Command::parse("click 1 2 left ctrl extra").is_err());
        assert!(Command::parse("keydown a b").is_err());
        assert!(Command::parse("resize 0 10").is_err());
        assert_eq!(Command::parse("").unwrap_err(), "empty command");
    }

    #[test]
    fn a_leading_at_selects_the_window() {
        assert_eq!(
            Request::parse("@2 tap Save").unwrap(),
            Request {
                window: Some(2),
                command: Command::Interaction(Interaction::Tap {
                    target: Target::Text("Save".into()),
                    nth: None
                })
            }
        );
        assert_eq!(
            Request::parse("tree").unwrap(),
            Request {
                window: None,
                command: Command::Interaction(Interaction::Tree { all: false })
            }
        );
        assert_eq!(
            Request::parse("@0 tree").unwrap_err(),
            "window selector \"@0\" is not a window number"
        );
        assert_eq!(
            Request::parse("@x tree").unwrap_err(),
            "window selector \"@x\" is not a window number"
        );
        assert_eq!(
            Request::parse("windows extra").unwrap_err(),
            "windows: wrong number of arguments; usage: windows"
        );
    }

    #[test]
    fn unknown_names_fall_through_to_custom() {
        assert_eq!(
            Command::parse("palette").unwrap(),
            Command::Process(ProcessCommand::Custom {
                name: "palette".into(),
                args: String::new()
            })
        );
        assert_eq!(
            Command::parse("restart now  please").unwrap(),
            Command::Process(ProcessCommand::Custom {
                name: "restart".into(),
                args: "now  please".into()
            })
        );
    }

    #[test]
    fn every_catalogue_command_has_a_parser() {
        for spec in COMMANDS {
            let _ = Command::parse(spec.name);
        }
    }

    #[test]
    fn targets_and_nth() {
        assert_eq!(
            Command::parse("tap --nth 2 Save").unwrap(),
            Command::Interaction(Interaction::Tap {
                target: Target::Text("Save".into()),
                nth: Some(2)
            })
        );
        assert_eq!(
            Command::parse("find Row 60").unwrap(),
            Command::Interaction(Interaction::Find {
                target: Target::Text("Row 60".into()),
                nth: None
            })
        );
        assert_eq!(
            Command::parse("find-all ~Row").unwrap(),
            Command::Interaction(Interaction::FindAll(Target::Contains("Row".into())))
        );
        assert!(Command::parse("find --nth 0 Save").is_err());
        assert_eq!(
            Command::parse("find --first Save").unwrap_err(),
            "find: unknown option --first; usage: find [--nth N] TARGET"
        );
    }

    #[test]
    fn hover_takes_a_target_like_tap() {
        assert_eq!(
            Command::parse("hover --nth 2 =#rows").unwrap(),
            Command::Interaction(Interaction::Hover {
                target: Target::Text("#rows".into()),
                nth: Some(2)
            })
        );
        assert_eq!(
            Command::parse("hover").unwrap_err(),
            "hover: missing argument; usage: hover [--nth N] TARGET"
        );
    }

    #[test]
    fn wait_and_tree_options() {
        assert_eq!(
            Command::parse("wait-for --timeout 300 Saved Ada").unwrap(),
            Command::Window(WindowCommand::WaitFor {
                target: Target::Text("Saved Ada".into()),
                timeout: Duration::from_millis(300)
            })
        );
        assert_eq!(
            Command::parse("wait-gone #name").unwrap(),
            Command::Window(WindowCommand::WaitGone {
                target: Target::Id("name".into()),
                timeout: Duration::from_millis(5000)
            })
        );
        assert_eq!(
            Command::parse("tree --all").unwrap(),
            Command::Interaction(Interaction::Tree { all: true })
        );
        assert!(Command::parse("tree extra").is_err());
    }

    #[test]
    fn wait_idle_takes_quiet_time_and_timeout() {
        let idle = |quiet, timeout| {
            Command::Process(ProcessCommand::WaitIdle {
                quiet: Duration::from_millis(quiet),
                timeout: Duration::from_millis(timeout),
            })
        };
        assert_eq!(Command::parse("wait-idle").unwrap(), idle(200, 10_000));
        assert_eq!(Command::parse("wait-idle 50").unwrap(), idle(50, 10_000));
        assert_eq!(
            Command::parse("wait-idle --timeout 300").unwrap(),
            idle(200, 300)
        );
        assert_eq!(
            Command::parse("wait-idle --timeout 300 50").unwrap(),
            idle(50, 300)
        );
        assert_eq!(
            Command::parse("wait-idle 1 2").unwrap_err(),
            "wait-idle: wrong number of arguments; usage: wait-idle [--timeout MS] [MS]"
        );
        assert!(Command::parse("wait-idle --timeout").is_err());
        assert!(Command::parse("wait-idle --timeout 3600001").is_err());
    }

    #[test]
    fn client_numbers_are_bounded() {
        let wait = |ms: u64| Command::parse(&format!("wait-for --timeout {ms} x"));
        assert!(wait(3_600_000).is_ok());
        assert_eq!(
            Command::parse("wait-for --timeout 3600001 x").unwrap_err(),
            "wait-for: \"3600001\" ms is more than an hour"
        );
        assert!(wait(u64::MAX).is_err());
        assert!(Command::parse("move 1 1 60000").is_ok());
        assert_eq!(
            Command::parse("move 1 1 60001").unwrap_err(),
            "move: \"60001\" ms is more than a minute"
        );
        assert!(Command::parse("drag 1 1 2 2 0").is_err());
        assert!(Command::parse("drag 1 1 2 2 1001").is_err());
        assert!(Command::parse("drag 1 1 2 2 1000").is_ok());
        assert!(Command::parse("drag 1 1 2 2 5 60001").is_err());
        assert!(Command::parse("resize 16385 10").is_err());
        assert!(Command::parse("resize 16384 10").is_ok());
        for bad in ["0.2", "9", "NaN"] {
            assert!(Command::parse(&format!("scale {bad}")).is_err(), "{bad}");
        }
        for good in ["0.25", "8"] {
            assert!(Command::parse(&format!("scale {good}")).is_ok(), "{good}");
        }
    }

    #[test]
    fn screenshot_options_and_path_with_spaces() {
        let Command::Window(WindowCommand::Screenshot(shot)) =
            Command::parse("screenshot --annotate --crop 0 0 200 80 --zoom 4 /tmp/a b.png")
                .unwrap()
        else {
            panic!("not a screenshot");
        };
        assert!(shot.annotate);
        assert!(!shot.no_pointer);
        assert_eq!(shot.zoom, 4);
        assert_eq!(
            shot.crop,
            Some(Rect::new(Point::ORIGIN, Size::new(200.0, 80.0)))
        );
        assert_eq!(shot.path, PathBuf::from("/tmp/a b.png"));
        let Command::Window(WindowCommand::Screenshot(shot)) =
            Command::parse("screenshot --no-pointer x.png").unwrap()
        else {
            panic!("not a screenshot");
        };
        assert!(shot.no_pointer && shot.zoom == 1);
        assert_eq!(
            Command::parse("screenshot --zoom 9 x.png").unwrap_err(),
            "screenshot: zoom must be 1-8"
        );
        assert!(Command::parse("screenshot --crop 0 0 x.png").is_err());
    }

    #[test]
    fn click_with_modifiers_and_type_keeps_spaces() {
        assert_eq!(
            Command::parse("click 10 20 right ctrl+shift").unwrap(),
            Command::Interaction(Interaction::Click(
                Point::new(10.0, 20.0),
                MouseButton::Right,
                Modifiers::control_shift()
            ))
        );
        let typed = |text: &str| {
            Command::Interaction(Interaction::Type(
                text.chars()
                    .map(|c| keys::character(c, Modifiers::none()))
                    .collect(),
            ))
        };
        assert_eq!(
            Command::parse("type hello  world").unwrap(),
            typed("hello  world")
        );
        // Without -e a backslash is just a character, and so is a leading "-e" word.
        assert_eq!(Command::parse("type a\\nb").unwrap(), typed("a\\nb"));
        assert_eq!(Command::parse("type -ex").unwrap(), typed("-ex"));
        assert!(Command::parse("click 1 2 left hyper").is_err());
    }

    #[test]
    fn escapes_in_type_and_clip_set() {
        let enter = keys::named("enter", Modifiers::none());
        let tab = keys::named("tab", Modifiers::none());
        let ch = |c| keys::character(c, Modifiers::none());
        let typed = |keys| Command::Interaction(Interaction::Type(keys));
        let clip_set = |text: &str| Command::Process(ProcessCommand::ClipSet(text.into()));
        assert_eq!(
            Command::parse("type -e a\\nb\\t\\\\").unwrap(),
            typed(vec![ch('a'), enter.clone(), ch('b'), tab, ch('\\')])
        );
        assert_eq!(
            Command::parse("type -e Ada\\n").unwrap(),
            typed(vec![ch('A'), ch('d'), ch('a'), enter.clone()])
        );
        assert_eq!(
            Command::parse("type -e a  b").unwrap(),
            typed(vec![ch('a'), ch(' '), ch(' '), ch('b')])
        );
        assert_eq!(
            Command::parse("type -e a\\xb").unwrap_err(),
            "type: unknown escape \\x (use \\n, \\t, \\\\)"
        );
        assert_eq!(
            Command::parse("type -e a\\").unwrap_err(),
            "type: unknown escape \\ at end of text (use \\n, \\t, \\\\)"
        );
        assert_eq!(
            Command::parse("type -e").unwrap_err(),
            "type: missing argument; usage: type [-e] TEXT"
        );
        assert_eq!(
            Command::parse("clip-set -e a\\nb\\\\").unwrap(),
            clip_set("a\nb\\")
        );
        assert_eq!(Command::parse("clip-set a\\nb").unwrap(), clip_set("a\\nb"));
        assert_eq!(
            Command::parse("clip-set -e \\q").unwrap_err(),
            "clip-set: unknown escape \\q (use \\n, \\t, \\\\)"
        );
    }

    #[test]
    fn key_errors_keep_the_key_message() {
        assert!(
            Command::parse("key nokey")
                .unwrap_err()
                .starts_with("unknown key \"nokey\"; keys: ")
        );
        assert!(matches!(
            Command::parse("key left").unwrap(),
            Command::Interaction(Interaction::Key(_))
        ));
    }
}
