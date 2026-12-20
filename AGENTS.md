# gpui_remote

Two things live here:

1. A Rust library that runs a GPUI application headless behind a Unix
   control socket: offscreen rendering with gpui's wgpu renderer, injected
   keyboard and mouse input, an inventory from gpui's accessibility tree with
   addressable targets, waits, screenshots with crop/zoom/annotation, and
   video recording. Plus the `gpui-remote` binary (`ctl` client, `sheet`
   contact sheets, `install`, `help`) and example apps. Linux only; a port
   of iced_remote.
2. The `gpui-design` skill plugin (`plugin/`, `.claude-plugin/`): GPUI desktop
   design guidance and headless verification; works alone or under the
   `impeccable` design skill (`reference/impeccable.md`).

## Module map

| File | Contents |
|---|---|
| `src/lib.rs` | public API: `Remote`, `is_headless`, `app_args`, `cli` |
| `src/remote.rs` | `Remote` builder, argv dispatch (`ctl` / `--headless` / windowed) |
| `src/args.rs` | host flags, `app_args` stripping |
| `src/protocol.rs` | command catalogue (`COMMANDS`), `Command` by scope, request parser, option splitting |
| `src/reply.rs` | `Reply`: the only writer and reader of `ok`/`err` |
| `src/keys.rs` | key specs, key names and aliases, gpui keystrokes and key events |
| `src/target.rs` | target grammar, inventory nodes from the AccessKit tree, filtering, node lines, match errors |
| `src/geometry.rs` | point, size, rectangle in logical pixels |
| `src/dispatcher.rs` | `CountingDispatcher`: background pool and activity tracking for `wait-idle` |
| `src/platform.rs` | `RemotePlatform`: wraps gpui's Linux headless platform; displays, clipboard, appearance, desktop stubs |
| `src/window.rs` | `RemoteWindow`: callbacks, frame pacing, input delivery, on-demand rendering, a11y tree |
| `src/host.rs` | startup, request tasks, dispatch and execution of commands, shutdown |
| `src/interact.rs` | `Plan`: an interaction's events, pacing, held modifiers and reply, without a renderer |
| `src/waits.rs` | when settle, `wait-idle`, `wait-for` and `wait-gone` answer |
| `src/record.rs` | `Recorder`: `record`/`record-stop`, capture task, ffmpeg |
| `src/channel.rs` | Unix socket transport, multi-line replies |
| `src/client.rs` | `ctl` client: connect retry, batch mode, path resolution |
| `src/image.rs` | pixel limits, screenshot pipeline, PNG I/O, crop, zoom, annotation, pointer sprite, contact sheet |
| `src/install.rs` | skill installer (embedded skill, agent CLI detection) |
| `src/cli.rs`, `src/bin/gpui-remote.rs` | standalone binary |
| `examples/demo/` | demo app exercising every protocol path (`input.rs`: text field, `clock.rs`: heartbeat) |
| `examples/multiwin.rs` | two windows, for window selection and focus |
| `examples/hero.rs` | task list staged for the README hero |
| `plugin/skills/gpui-design/` | `SKILL.md` and `reference/*.md` |
| `scripts/smoke.sh` | end-to-end smoke: demo headless, every protocol path checked |
| `scripts/release-notes.sh` | CHANGELOG section of a version (release notes, checked) |
| `scripts/hero.sh`, `scripts/hero-compose.py` | regenerate `assets/hero.png` (needs Pillow) |
| `.github/workflows/ci.yml` | CI: fmt, clippy, test, smoke on lavapipe; cargo-deny |

## How the host works

- `gpui_platform::current_platform(true)` (Linux headless) is wrapped by
  `RemotePlatform`, which forwards the event loop, text system and keyboard
  and replaces windows, displays, clipboard, credentials and appearance.
- Executors run on `CountingDispatcher`: background runnables go to our own
  pool so their completion is visible; foreground runnables are forwarded and
  counted by spawn location. Spawns in gpui_remote's top-level sources
  (`src/*.rs`) never count, so every gpui_remote spawn or timer lives there.
- Callbacks into gpui (frame, input, resize, activation, close) run from
  foreground tasks, never inside an update.
- Frames: gpui requests them through `frame_waker`/`schedule_frame`; the
  window runs the request-frame callback at most every 16 ms. Screenshots and
  the inventory force a fresh `Window::draw` and render it with
  `WgpuHeadlessRenderer`.
- Typed text: as gpui's X11 backend, a key press nobody handled with a
  `key_char` goes to the input handler.

## Gate

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
scripts/smoke.sh
cargo deny --log-level error check
```

Hooks: `git config core.hooksPath .githooks` (rustfmt check before commit).

## Headless rules

- Never drive the user's desktop: no xdotool, ydotool, Xvfb, desktop screenshots.
- Never run, signal or replace the user's installed binaries.
- Each instance gets its own socket (`/tmp/<app>-agent-N.sock`) and state dir.
- Start with `--headless --control <socket> &`, no sleep; `ctl` retries the
  connection for up to 5 s. A plain `&` host dies with the shell that started
  it: in a harness, start it as a background job or with `setsid`, or drive it
  in the same command. Drive with batches (`ctl <socket> - <<'EOF'`).
- Locate with `tree` or `screenshot --annotate`, act with `tap`; never guess
  coordinates from pixels. Small details via `screenshot --crop .. --zoom N`.
- End every instance with `quit`.

The skill's `reference/verify.md` is the full version for app work.

## Smoke test

`scripts/smoke.sh` builds the demo, starts it headless and checks the first
reply line of every command; extend it when a command or reply changes.

## Changes and releases

User-visible changes go into `CHANGELOG.md` under `[Unreleased]`. The release
checklist is `RELEASING.md`; a pushed `vX.Y.Z` tag publishes the crate to
crates.io (`.github/workflows/release.yml`). gpui comes from crates.io
(`gpui`, `gpui_platform`, `gpui_renderer_wgpu`, one minor version).
`CONTRIBUTING.md` is the guide for outside contributors. `origin` is
github.com/cebor/gpui_remote.

## Commits

`type(scope): summary`, one line, max 60 chars, imperative. Types: feat, fix,
docs, chore, refactor, test, style, perf.
