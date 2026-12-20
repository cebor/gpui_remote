//! Headless remote control for GPUI applications.
//!
//! Run the application through [`Remote`]:
//!
//! ```no_run
//! gpui_remote::Remote::new().run(gpui::Application::with_platform, |cx| {
//!     // open windows as usual
//!     let _ = cx;
//! });
//! ```
//!
//! The binary then understands three command lines:
//!
//! - `<bin> --headless --control <socket> [--size WxH] [--scale F]
//!   [--appearance dark|light] [--clipboard TEXT]` runs the app offscreen
//!   with gpui's wgpu renderer, controlled through a Unix socket;
//! - `<bin> ctl [--wait MS] [--keep-going] [--window N] <socket> <command...>`
//!   sends one command (or, with `-`, a batch from stdin) and prints the
//!   reply;
//! - anything else runs the app in its window as usual.
//!
//! [`Remote::windowed`] and [`Remote::headless`] run setup for only one of
//! the two app modes, such as a tray icon or stub devices.
//!
//! The widget inventory is gpui's accessibility tree: an element is
//! addressable when it has an id and a role (`text!(..)`,
//! `div().id(..).role(Role::Button)`), and `#ID` targets name the
//! `.accessibility_id(..)`.
//!
//! An app with more windows has several pretend windows: `ctl` addresses
//! window N with a leading `@N` on the command line or with `--window N`,
//! and `windows` lists them.
//!
//! `<bin> ctl <socket> help` lists the protocol. The standalone
//! `gpui-remote` binary offers the same client plus contact sheets.

#[cfg(not(target_os = "linux"))]
compile_error!("gpui_remote supports Linux only");

use std::ffi::OsString;
use std::sync::atomic::{AtomicBool, Ordering};

/// `println!` for client output; a closed stdout pipe (`ctl … | head`) ends the process with 141, as SIGPIPE would.
macro_rules! say { ($($arg:tt)*) => { $crate::say_line(format_args!($($arg)*)) }; }

pub(crate) fn say_line(args: std::fmt::Arguments<'_>) {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    if let Err(e) = out.write_fmt(args).and_then(|()| out.write_all(b"\n")) {
        if e.kind() == std::io::ErrorKind::BrokenPipe {
            std::process::exit(141)
        }
        panic!("failed printing to stdout: {e}");
    }
}

mod args;
mod channel;
mod client;
mod dispatcher;
mod geometry;
mod host;
mod image;
#[cfg(feature = "cli")]
mod install;
mod interact;
mod keys;
mod platform;
mod protocol;
mod record;
mod remote;
mod reply;
mod target;
mod waits;
mod window;

pub mod cli;

pub use remote::Remote;

static HEADLESS: AtomicBool = AtomicBool::new(false);

/// Whether this process runs headless: true from before the app boots.
/// Apps check it before opening OS dialogs or touching the desktop.
pub fn is_headless() -> bool {
    HEADLESS.load(Ordering::SeqCst)
}

/// The process arguments without the host flags (`--headless`, `--control`,
/// `--size`, `--scale`, `--appearance`, `--clipboard` and their values), for
/// apps that parse their own.
pub fn app_args() -> Vec<OsString> {
    args::strip(std::env::args_os())
}
