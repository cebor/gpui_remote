# gpui_remote

[![CI](https://github.com/cebor/gpui_remote/actions/workflows/ci.yml/badge.svg)](https://github.com/cebor/gpui_remote/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)

Headless remote control for [GPUI](https://www.gpui.rs) (Zed's UI framework)
applications, built for coding agents that need to see and operate the UI
they change, plus the gpui-design skill, which works alone or under the
[impeccable](https://impeccable.style) design workflow. A port of
[iced_remote](https://github.com/griasdi/iced_remote).

The app runs offscreen with gpui's real wgpu renderer behind a local Unix
control socket. A client sends one command per connection: input, element
lookups by id or text, waits, screenshots. The app's own tasks run
unchanged; no window, display server or desktop input is involved.

**Linux only** (gpui's Linux platform; a GPU or Mesa's lavapipe). The crate
does not compile elsewhere.

![A headless GPUI app with every element outlined and numbered, next to the terminal batch that drove it: tap, type, key, wait-idle, screenshot --annotate, and the replies, whose node lines carry the same numbers](https://raw.githubusercontent.com/cebor/gpui_remote/main/assets/hero.png)

*One `ctl` batch against `examples/hero.rs`: it adds a task, ticks another
and writes the annotated screenshot on the left. The numbers in the image
match the node lines in the reply, so an agent acts with `tap #new` or
`tap Check contrast in light mode` instead of guessing coordinates.*

## Install

gpui is not on crates.io, so neither is this crate; it is distributed
through git only.

```sh
cargo install --git https://github.com/cebor/gpui_remote gpui_remote --bin gpui-remote --locked
```

The `gpui-remote` binary:

- `ctl`: the client, the same as `<app> ctl` ([Run](#run));
- `sheet`: contact sheets from screenshots ([Contact sheets](#contact-sheets));
- `install`: the skill into a repository ([Skill](#skill));
- `help`: the protocol, offline.

## Integrate

```toml
[dependencies]
# The same zed revision gpui_remote uses.
gpui = { git = "https://github.com/zed-industries/zed", rev = "11e4141daab052916566e2f617f128b15b5b7d1c" }
gpui_remote = { git = "https://github.com/cebor/gpui_remote", optional = true }

[features]
remote = ["dep:gpui_remote"]
```

gpui's own `[patch.crates-io]` does not apply to downstream crates. Copy it
into the workspace root `Cargo.toml`:

```toml
[patch.crates-io]
async-task = { git = "https://github.com/smol-rs/async-task", rev = "41fd3359c75e221bd8b187a8ee361aa309c1714c" }
calloop = { git = "https://github.com/zed-industries/calloop", rev = "3759371fee14c40066d64777e2a36b6ffcc22590" }
khronos-egl = { git = "https://github.com/zed-industries/khronos-egl", rev = "42214b36347b108fd9630ca6254b96dde59e04fe" }
```

```rust
fn main() {
    let init = |cx: &mut gpui::App| {
        // bind keys, open windows, as before
    };

    #[cfg(feature = "remote")]
    gpui_remote::Remote::new()
        // periodic work that means "time passed", not activity: by the
        // source location of its spawn
        .heartbeat(|at| at.file().ends_with("clock.rs"))
        // app-specific commands, e.g. `ctl <socket> reset`
        .command("reset", "clear the form", |_args, cx| reset(cx))
        .run(gpui::Application::with_platform, init);

    #[cfg(not(feature = "remote"))]
    gpui_platform::application().run(init);
}
```

The inventory is gpui's accessibility (AccessKit) tree, so the UI must be
addressable:

- Every visible string is `text!("..")`; in loops `text!(id = ("row", i), ..)`.
  A plain `div().child("text")` produces no node.
- Clickables get an id and a role: `div().id("save").role(Role::Button)`.
- `.accessibility_id("x")` makes `#x` targets work.
- Icon-only controls get `.aria_label("Settings")`.
- Text inputs: `.role(Role::TextInput)` and `.aria_value(content)`.
- Scroll containers: `.role(Role::ScrollView)`, so `tree` shows their offset
  and the rows scrolled away.
- Periodic tasks (clocks, polling) are marked with `.heartbeat(|at| ..)`.

Further:

- Code that parses argv uses `gpui_remote::app_args()` (argv without the host flags).
- Code that must not open OS dialogs checks `gpui_remote::is_headless()`.
- Desktop integration that must not run headless (tray icons) goes into
  `.windowed(|| ...)`, headless-only setup into `.headless(|| ...)`.
- Release builds never enable `remote`.

The `cli` feature (default) adds `cli::install` and the `gpui-remote`
binary; `default-features = false` drops them.

## Run

```sh
cargo build --features remote
target/debug/myapp --headless --control /tmp/myapp-1.sock [--size 1280x800] [--scale 2] \
    [--appearance dark|light] [--clipboard TEXT] 2>/tmp/myapp-1.log &
target/debug/myapp ctl /tmp/myapp-1.sock info          # or: gpui-remote ctl ...
gpui-remote ctl /tmp/myapp-1.sock - <<'EOF'             # batch: one command per line
tree
tap #name
type Ada
tap --nth 2 Save
wait-for Saved Ada
wait-idle
screenshot --annotate shots/form.png
quit
EOF
```

`ctl [--wait MS] [--keep-going] [--window N] <socket> <command...>` retries
the connection for up to 5 s (no sleep after starting the host), prints the
reply and exits 0 on `ok`, 1 on `err`, 2 on bad usage. With `-` it reads a
batch from stdin (blank lines and `#` comments skipped) and stops at the
first `err` unless `--keep-going`.

A host started with a plain `&` belongs to the shell that started it. Tools
that run each command in a fresh shell (agent harnesses) kill it when that
command returns: start it as a background job of the harness, with
`setsid ... &`, or drive it in the same command line.

The host needs a wgpu adapter; without a GPU, Mesa's lavapipe
(`mesa-vulkan-drivers`) works. `ZED_DEVICE_ID` picks an adapter.

## Protocol

One request line per connection; the reply is everything the host writes
until it closes the connection. The first line starts with `ok` or `err`,
further lines are payload. Coordinates are UI-logical pixels; a PNG pixel is
a logical pixel times the scale.

| Command | Reply |
|---|---|
| `help` | `ok` + one line per command, targets, keys, coordinates, custom commands |
| `info` | `ok pid P app NAME size WxH scale S appearance dark\|light backend wgpu windows N` |
| `windows` | `ok N` + one `INDEX WxH scale S title="TITLE"` line per open window |
| `size` | `ok W H SCALE` |
| `move X Y [MS]`, `down [BUTTON]`, `up [BUTTON]`, `click X Y [BUTTON] [MODS]`, `dblclick X Y`, `drag X1 Y1 X2 Y2 [STEPS] [MS]` | `ok` |
| `scroll X Y DY [DX]` | `ok`; wheel lines, DY>0 scrolls up, DY<0 scrolls down |
| `key SPEC`, `keydown SPEC`, `keyup SPEC`, `type [-e] TEXT` | `ok`; `-e`: `\n` Enter, `\t` Tab, `\\` backslash |
| `tap [--nth N] TARGET` | `ok X Y` (clicked point) |
| `hover [--nth N] TARGET` | `ok X Y` (the pointer moved to the element's centre) |
| `find [--nth N] TARGET` | `ok X Y W H` (visible bounds) |
| `find-all TARGET` | `ok N` + one `X Y W H` line per match (` hidden` when scrolled away) |
| `focused` | `ok X Y W H` or `err none` |
| `tree [--all]` | `ok N` + node lines |
| `wait-for [--timeout MS] TARGET` | `ok X Y W H` or `err timeout` (default 5000) |
| `wait-gone [--timeout MS] TARGET` | `ok` or `err timeout` (default 5000) |
| `wait-idle [--timeout MS] [MS]` | `ok idle`, `ok animating` or `err timeout` (quiet MS default 200, timeout default 10000) |
| `screenshot [--annotate] [--no-pointer] [--crop X Y W H] [--zoom N] PATH` | `ok PATH WxH scale S` (+ node lines with `--annotate`; `--no-pointer`: no hover state) |
| `record PATH`, `record-stop` | `ok recording PATH WxH`, `ok PATH N frames Ts` (needs ffmpeg) |
| `resize W H` | `ok W H` (grown to the window's minimum size) |
| `scale F` | `ok` |
| `appearance dark\|light` | `ok` |
| `clip`, `clip-set [-e] TEXT` | `ok TEXT`, `ok` |
| `drop PATH` | `ok`; the pointer enters with the file, then drops it |
| `quit` | `ok`, or `ok forced` when the app did not quit within 5 s |
| `<custom> [ARGS]` | `ok`, `err NAME: ...`, or `err unknown command "NAME" (see help)` |

**Several windows**: windows are numbered from 1 in opening order
(`windows` lists them). A command addresses the oldest open window unless its
line starts with `@N `: `@2 tap Close`, `@2 screenshot second.png`.
`ctl --window N` prefixes `@N ` to every line without one. A missing window
answers `err no window N (open: 1..M, see windows)` or `err no window open`.
`help`, `windows`, `clip`, `clip-set`, `appearance`, `wait-idle`,
`record-stop`, `quit` and custom commands ignore the selector. The newest
window is the active one; closing it activates the newest remaining one. When
a window closes, `wait-gone` on it answers `ok`, `wait-for`
`err window closed`, and its recording ends. `quit` closes every window the
way its close button would (`on_window_should_close` may veto); the app quits
with its last window or by itself.

**Targets**: `#ID` (`.accessibility_id`), `~SUBSTRING` (text contains),
`=TEXT` (exact text, even when it starts with `#`, `~` or `=`), otherwise
exact text. `--nth N` picks the Nth match (1-based, tree order). Errors say
what to do next: `err not found: Sav; similar: "Save", "Saved Ada"`,
`err ambiguous: 2 matches (use --nth): ...`,
`err not visible: X Y W H (scroll it into view)`.

**Node lines**: `{idx} {kind} at {cx},{cy} box {x} {y} {w} {h}`, then
optionally ` id=ID`, ` focused`, ` hidden`, ` offset X,Y content WxH`
(scroll view), ` text="..."`. Kinds by accessibility role: `input` (text
inputs), `text` (labels, headings, paragraphs), `scrollable` (scroll views),
`focusable` (clickable or focusable: buttons, checkboxes), `container`,
`custom`. Anonymous containers with content are left out unless `--all`.

**Keys**: one character or a name (`enter`, `esc`, `tab`, `left`, `pgdn`,
`f5`, ...); modifiers `ctrl+`, `shift+`, `alt+`, `super+` in any order.
Keystrokes are what gpui's Linux backends report on a US layout: `A` is
`shift-a`, `!` is the key `!` without Shift. Typed text reaches the focused
input when no binding handles the key.

**`wait-idle`**: `ok idle` after MS without activity, with no frame pending
and no background task (`background_spawn`) running; `ok animating` when
only frames kept it busy for another second (a valid capture of a
continuously animating UI, a finding at rest); `err timeout` after 10 s of
real activity. Activity is input, custom commands, background tasks and
foreground tasks that wake, except those spawned where `heartbeat` says. A
pending `timer(..)` is not activity: `wait-idle` does not wait for it, so use
`wait-for` for timed outcomes.

## Contact sheets

```sh
gpui-remote sheet [--cols N] [--labels a,b,c] [--max-width PX] OUT.png IN.png...
```

Lays screenshots out in a labelled grid; images wider than a cell are shrunk
to it until the sheet fits `--max-width` (default 2560).

## Skill

The `gpui-design` skill (in `plugin/`) brings GPUI platform guidance and
headless verification to coding agents. It works alone (`verify`, `audit`,
`adapt`, `variants`, `integrate`); with the
[impeccable](https://impeccable.style) skill installed it follows
impeccable's commands via `reference/impeccable.md`.

Recommended, per repository:

```sh
gpui-remote install [--agent claude,omp] [--yes] [DIR]
```

- Finds the git repository containing `DIR` (default `.`).
- Checks whether the marketplace plugin `gpui-design@gpui-remote` is
  installed for Claude Code or omp, or the omp package linked with
  `omp plugin link`; it would load next to the repo copy, so `install` offers
  to remove it (`--yes` removes without asking) and aborts otherwise.
- Asks for the agents, with the detected ones preselected; `--agent` skips
  the question and is required without a terminal.
- Writes `.claude/skills/gpui-design/` and `.omp/skills/gpui-design/`.
- Run again after upgrading the binary, it updates the copy; a symlinked
  skill directory is left alone.

Whether to commit the copies is the repository's choice.

Alternative, global through the marketplace. The two ways exclude each other.

Claude Code:

```text
/plugin marketplace add cebor/gpui_remote
/plugin install gpui-design@gpui-remote
```

[omp](https://github.com/can1357/oh-my-pi), from a clone:

```sh
omp plugin marketplace add /path/to/gpui_remote
omp plugin install gpui-design@gpui-remote
```

Or without a marketplace, from a clone:

```sh
omp plugin link /path/to/gpui_remote/plugin
```

## Demo

```sh
cargo run --example demo                                    # windowed
cargo run --example demo -- --headless --control /tmp/demo.sock &
cargo run --example demo -- ctl /tmp/demo.sock tree
```

## Development

```sh
git config core.hooksPath .githooks     # rustfmt check before each commit
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
scripts/smoke.sh                        # demo headless, every protocol path
cargo deny --log-level error check
```

Building needs the development packages of gpui's Linux platform, e.g. on
Debian/Ubuntu `libxkbcommon-x11-dev libwayland-dev libfontconfig-dev
libx11-xcb-dev libxcb1-dev`, and for the smoke test `mesa-vulkan-drivers`
and `fonts-dejavu-core`.

Changes are listed in [CHANGELOG.md](CHANGELOG.md), the release checklist is
[RELEASING.md](RELEASING.md), agent-facing conventions are in
[AGENTS.md](AGENTS.md).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in this crate by you, as defined in the Apache-2.0 license, shall
be dual licensed as above, without any additional terms or conditions.
