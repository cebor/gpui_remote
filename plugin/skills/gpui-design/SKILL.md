---
name: gpui-design
description: Use only when the project is a GPUI (Rust, Zed's UI framework) desktop app and the task is designing, redesigning, critiquing, auditing, polishing or otherwise improving its UI, or visually verifying it headless (start it offscreen, inject keyboard and mouse input, take screenshots). Works alone or under another design skill such as impeccable: that skill keeps its doctrine and commands, this one supplies GPUI-native guidance and headless verification. Not for web, iOS or Android UI.
version: 0.1.0
user-invocable: true
argument-hint: "verify | audit | adapt | variants [n] [element] | integrate | [design-skill command] [target]"
license: MIT OR Apache-2.0
---

Guidance for GPUI (Rust) desktop UI (elements, layout, input, theming) plus headless verification of the running app through `gpui-remote`. Headless verification is Linux only (X11/Wayland builds; a GPU or lavapipe for the wgpu renderer).

## Other design skills

If the impeccable skill is available (loaded in this session, or `.claude/skills/impeccable/` or `.omp/skills/impeccable/` exists in the project), read [reference/impeccable.md](reference/impeccable.md) first and follow it. It decides how impeccable's commands run on GPUI.

When any other design skill is active:

- Its design doctrine leads.
- Translate its web examples (CSS, HTML, media queries) with [reference/gpui.md](reference/gpui.md).
- Replace every browser, dev-server, Playwright or screenshot step with [reference/verify.md](reference/verify.md).
- Never run its web tooling (linters, detectors, live pickers) on a GPUI app.
- Where it builds variants in a browser, use [reference/variants.md](reference/variants.md).

One skill leads a turn: the one whose command the user invoked. The others contribute rules only.

## Working alone

Read [reference/gpui.md](reference/gpui.md) before any UI edit. Work in bounded passes: build fully, inspect once with the capture set of [reference/verify.md](reference/verify.md), fix everything in one batch, confirm at most once, stop.

|Argument|Use|
|---|---|
|`verify`|the [reference/verify.md](reference/verify.md) flow on the current app, report what it saw|
|`audit`|[reference/audit.md](reference/audit.md)|
|`adapt`|[reference/adapt.md](reference/adapt.md)|
|`variants [n] [element]`|[reference/variants.md](reference/variants.md)|
|`integrate`|Integrate below|
|none|ask what to do and offer verify, audit and variants; never auto-run|

## Verification

Every visual check goes through [reference/verify.md](reference/verify.md): a headless instance of the app, driven through its control socket, screenshotted with `gpui-remote ctl`. Never the user's desktop, never a browser, never external image tools. The widget inventory is gpui's accessibility tree, so the UI must be addressable (verify.md, "Make the UI addressable").

`verify` as the argument runs that flow on the current app and reports what it saw.

## Integrate

Run when the user passes `integrate`, and whenever the target app does not yet support `--headless --control`. Check by searching the whole workspace, member crates included, for `gpui_remote` in every `Cargo.toml` and in source (`Remote::new`); then read README and AGENTS/CLAUDE.md for a documented headless script and use it. To put this skill into the repository, run `gpui-remote install [--agent claude,omp]` (add `--yes` to skip prompts); it copies the skill into the repo's agent skill dirs, removing a marketplace or linked install of the plugin.

1. `Cargo.toml` of the app, and the workspace root:
   ```toml
   [dependencies]
   gpui_remote = { git = "https://github.com/cebor/gpui_remote", optional = true }

   [features]
   remote = ["dep:gpui_remote"]
   ```
   Zed's `[patch.crates-io]` does not reach downstream crates: copy these lines from gpui_remote's `Cargo.toml` into the **workspace root** `Cargo.toml` (the app's own, when it is not a workspace member):
   ```toml
   [patch.crates-io]
   async-task = { git = "https://github.com/smol-rs/async-task", rev = "41fd3359c75e221bd8b187a8ee361aa309c1714c" }
   calloop = { git = "https://github.com/zed-industries/calloop", rev = "3759371fee14c40066d64777e2a36b6ffcc22590" }
   khronos-egl = { git = "https://github.com/zed-industries/khronos-egl", rev = "42214b36347b108fd9630ca6254b96dde59e04fe" }
   ```
   Keep the app's `gpui` on the zed revision gpui_remote pins; `cargo tree -i gpui` must show one copy. When a local checkout of gpui_remote exists next to the app's repository, a `path` dependency on it works the same and picks up unreleased changes. The `gpui-remote` binary comes from `cargo install --git https://github.com/cebor/gpui_remote gpui_remote --bin gpui-remote --locked`.
2. Wrap `main`: move the body of `Application::new().run(|cx| ..)` (or `gpui_platform::application().run(..)`) into `fn init(cx: &mut gpui::App)`, then
   ```rust
   fn main() {
       #[cfg(feature = "remote")]
       gpui_remote::Remote::new()
           .heartbeat(|at| at.file().ends_with("clock.rs"))
           .run(gpui::Application::with_platform, init);
       #[cfg(not(feature = "remote"))]
       gpui_platform::application().run(init);
   }
   ```
3. Mark periodic work (a clock, polling, a `cx.spawn` loop on `timer(..)`) as a heartbeat in the closure above: it receives the `&'static std::panic::Location` of the `cx.spawn` call, so match on its `file()` / `line()`. Without it `wait-idle` is kept busy by that work.
4. Make the UI addressable exactly as verify.md "Make the UI addressable" says: `text!` for every visible string, `.id(..).role(..)` on clickables, `.accessibility_id(..)` for `#id` targets, `.aria_label(..)` on icon-only controls, roles and `aria_value` on inputs and scroll containers. Without it the inventory is empty and `tap` finds nothing.
5. App code that parses argv uses `gpui_remote::app_args()` (argv without the host flags). App code that must not open OS dialogs (file pickers, message boxes) checks `gpui_remote::is_headless()` and falls back. Tray icons and other desktop integration go into `.windowed(|| ..)`; headless-only setup into `.headless(|| ..)`.
6. App-specific actions the agent needs (reset state, restart, seed data) are registered with `.command("name", "summary", |args: &str, cx: &mut gpui::App| -> Result<(), String> { .. })`.
7. Release builds never enable `remote`.

After integrating, verify with [reference/verify.md](reference/verify.md).
