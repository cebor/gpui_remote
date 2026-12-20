//! The host flags. Every other argument is left to the app, which reads its
//! own through [`crate::app_args`].

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use crate::geometry::Size;
use crate::image::MAX_PHYSICAL;
use crate::protocol::{Appearance, parse_appearance, parse_extent, parse_scale};

/// Flags that take a value.
const VALUE_FLAGS: [&str; 5] = [
    "--control",
    "--size",
    "--scale",
    "--appearance",
    "--clipboard",
];

pub(crate) fn usage(bin: &str) -> String {
    format!(
        "usage: {bin} --headless --control <socket> [--size WxH] [--scale F] \
         [--appearance dark|light] [--clipboard TEXT]"
    )
}

/// What `--headless` was started with.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HostArgs {
    pub(crate) control: PathBuf,
    /// OS-logical size of the first window; `None` takes the app's window options.
    pub(crate) size: Option<Size>,
    pub(crate) scale: f32,
    pub(crate) appearance: Appearance,
    /// Text the clipboard holds when the app boots (`--clipboard`).
    pub(crate) clipboard: Option<String>,
}

impl HostArgs {
    pub(crate) fn parse(args: &[OsString]) -> Result<Self, String> {
        let mut control = None;
        let mut size = None;
        let mut scale = 1.0;
        let mut appearance = Appearance::Dark;
        let mut clipboard = None;
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let Some(flag) = arg.to_str().filter(|a| VALUE_FLAGS.contains(a)) else {
                continue;
            };
            let raw = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
            if flag == "--control" {
                control = Some(PathBuf::from(raw));
                continue;
            }
            let value = raw
                .to_str()
                .ok_or_else(|| format!("{flag} value is not UTF-8"))?;
            match flag {
                "--size" => size = Some(parse_size(value)?),
                "--scale" => scale = parse_scale(value)?,
                "--appearance" => appearance = parse_appearance(value)?,
                _ => clipboard = Some(value.to_owned()),
            }
        }
        if let Some(size) = size {
            let longest = (size.width * scale)
                .round()
                .max((size.height * scale).round());
            if longest > MAX_PHYSICAL as f32 {
                return Err(format!(
                    "size {}x{} at scale {scale} exceeds {MAX_PHYSICAL} px on a side",
                    size.width, size.height
                ));
            }
        }
        Ok(Self {
            control: control.ok_or("--control <socket> is required")?,
            size,
            scale,
            appearance,
            clipboard,
        })
    }
}

fn parse_size(text: &str) -> Result<Size, String> {
    let (w, h) = text
        .split_once('x')
        .ok_or_else(|| format!("size {text:?} is not <W>x<H>"))?;
    Ok(Size::new(parse_extent(w)?, parse_extent(h)?))
}

/// `args` without the host flags and their values.
pub(crate) fn strip(args: impl IntoIterator<Item = OsString>) -> Vec<OsString> {
    let mut out = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == OsStr::new("--headless") {
            continue;
        }
        if arg.to_str().is_some_and(|a| VALUE_FLAGS.contains(&a)) {
            let _ = args.next();
            continue;
        }
        out.push(arg);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn parses_flags_and_ignores_app_arguments() {
        let args = HostArgs::parse(&os(&[
            "--profile",
            "x",
            "--headless",
            "--control",
            "/tmp/a.sock",
            "--size",
            "960x600",
            "--scale",
            "2",
            "--appearance",
            "light",
            "--clipboard",
            "griasdi:invite:x",
        ]))
        .unwrap();
        assert_eq!(args.control, PathBuf::from("/tmp/a.sock"));
        assert_eq!(args.size, Some(Size::new(960.0, 600.0)));
        assert_eq!(args.scale, 2.0);
        assert_eq!(args.appearance, Appearance::Light);
        assert_eq!(args.clipboard.as_deref(), Some("griasdi:invite:x"));
    }

    #[test]
    fn rejects_missing_control_and_bad_values() {
        assert!(HostArgs::parse(&os(&["--headless"])).is_err());
        assert!(HostArgs::parse(&os(&["--control", "a", "--size", "10"])).is_err());
        assert!(HostArgs::parse(&os(&["--control", "a", "--scale", "0"])).is_err());
        assert!(HostArgs::parse(&os(&["--control", "a", "--appearance", "dim"])).is_err());
        assert!(HostArgs::parse(&os(&["--control", "a", "--clipboard"])).is_err());
        assert!(HostArgs::parse(&os(&["--control"])).is_err());
    }

    #[test]
    fn rejects_sizes_and_scales_out_of_bounds() {
        let parse = |size: &str, scale: &str| {
            HostArgs::parse(&os(&["--control", "a", "--size", size, "--scale", scale]))
        };
        assert!(parse("16385x10", "1").is_err());
        assert!(parse("10x10", "9").is_err());
        assert!(parse("5000x5000", "2").is_err());
        assert!(parse("4096x4096", "2").is_ok());
        assert!(parse("16384x10", "0.25").is_ok());
    }

    #[test]
    fn strip_removes_exactly_the_host_flags() {
        assert_eq!(
            strip(os(&[
                "app",
                "--headless",
                "--control",
                "s",
                "--verbose",
                "--size",
                "1x1",
                "--clipboard",
                "hello",
                "file"
            ])),
            os(&["app", "--verbose", "file"])
        );
    }
}
