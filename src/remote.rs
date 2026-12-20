//! The builder an app runs its gpui application through, and the argv
//! dispatch between the windowed app, the headless host and `ctl`.

use std::ffi::OsString;
use std::panic::Location;
use std::path::Path;
use std::rc::Rc;

use crate::args::{self, HostArgs};
use crate::host::{self, Custom, Hooks};
use crate::protocol;

/// An app that can also run headless under remote control.
///
/// [`Remote::run`] looks at the command line: `<bin> ctl ...` runs the
/// control client, `--headless --control <socket>` runs the app offscreen
/// behind a control socket, anything else runs the app in its window.
pub struct Remote {
    heartbeat: Box<dyn Fn(&'static Location<'static>) -> bool + Send + Sync>,
    commands: Vec<Custom>,
    windowed: Option<Box<dyn FnOnce()>>,
    headless: Option<Box<dyn FnOnce()>>,
}

impl Default for Remote {
    fn default() -> Self {
        Self::new()
    }
}

impl Remote {
    pub fn new() -> Self {
        Self {
            heartbeat: Box::new(|_| false),
            commands: Vec::new(),
            windowed: None,
            headless: None,
        }
    }

    /// Marks periodic work (a clock's timer loop) that means "time passed",
    /// so `wait-idle` does not count it as activity. The function gets the
    /// source location a task was spawned at, e.g.
    /// `|at| at.file().ends_with("clock.rs")`.
    pub fn heartbeat(
        self,
        is_heartbeat: impl Fn(&'static Location<'static>) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self {
            heartbeat: Box::new(is_heartbeat),
            ..self
        }
    }

    /// Runs `setup` right before the windowed app starts; never for `ctl` or
    /// `--headless`. Use it for desktop integration such as tray icons. A
    /// second call replaces the first.
    pub fn windowed(self, setup: impl FnOnce() + 'static) -> Self {
        Self {
            windowed: Some(Box::new(setup)),
            ..self
        }
    }

    /// Runs `setup` in a `--headless` process after the host flags parsed
    /// and [`is_headless`](crate::is_headless) turned true, before the app
    /// boots. Use it for headless-only setup (stub devices, argument checks
    /// via [`app_args`](crate::app_args)). A second call replaces the first.
    pub fn headless(self, setup: impl FnOnce() + 'static) -> Self {
        Self {
            headless: Some(Box::new(setup)),
            ..self
        }
    }

    /// Adds an app-specific command: `run` gets the rest of the line and the
    /// app, or returns an error that `ctl` prints as `err <name>: <error>`.
    ///
    /// # Panics
    ///
    /// When `name` is a built-in command.
    pub fn command(
        mut self,
        name: &'static str,
        summary: &'static str,
        run: impl Fn(&str, &mut gpui::App) -> Result<(), String> + 'static,
    ) -> Self {
        assert!(
            protocol::spec(name).is_none(),
            "gpui_remote: custom command \"{name}\" collides with a built-in command"
        );
        self.commands.push(Custom {
            name,
            summary,
            run: Box::new(run),
        });
        self
    }

    /// Runs the control client, the headless host, or the windowed app,
    /// depending on the command line. The first two end the process.
    ///
    /// `application` builds the app on a platform, normally
    /// `gpui::Application::with_platform`; `init` is what the app passes to
    /// `Application::run`.
    pub fn run(
        self,
        application: impl FnOnce(Rc<dyn gpui::Platform>) -> gpui::Application,
        init: impl FnOnce(&mut gpui::App) + 'static,
    ) {
        let args: Vec<OsString> = std::env::args_os().collect();
        if args.get(1).is_some_and(|a| a == "ctl") {
            let rest: Vec<String> = args[2..]
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            std::process::exit(crate::client::run(&rest));
        }
        if args.iter().skip(1).any(|a| a == "--headless") {
            crate::HEADLESS.store(true, std::sync::atomic::Ordering::SeqCst);
            let host_args = match HostArgs::parse(&args[1..]) {
                Ok(host_args) => host_args,
                Err(e) => {
                    let bin = args
                        .first()
                        .and_then(|a| Path::new(a).file_name())
                        .map_or_else(|| "app".into(), |n| n.to_string_lossy());
                    eprintln!("[remote] {e}");
                    eprintln!("{}", args::usage(&bin));
                    std::process::exit(2);
                }
            };
            if let Some(setup) = self.headless {
                setup();
            }
            let hooks = Hooks {
                heartbeat: self.heartbeat,
                commands: self.commands,
            };
            host::run(application, init, hooks, host_args);
        }
        if let Some(setup) = self.windowed {
            setup();
        }
        application(gpui_platform::current_platform(false)).run(init);
    }
}
