# Headless verification

Every visual check of a GPUI app runs against a headless instance driven through a control socket by `gpui-remote ctl`. The full command list is `gpui-remote help`. The host renders with gpui's real wgpu renderer offscreen (a GPU or lavapipe; Linux only), so screenshots show what a user sees.

## Rules

- **Never drive the user's desktop.** No `xdotool`, `ydotool`, `Xvfb`, no desktop or window screenshots, no synthetic input to a real display.
- **Never run, signal or replace the user's installed binary** (for example `~/.cargo/bin/<app>`). Build your own into a separate target dir and run that.
- **Build**: `CARGO_TARGET_DIR=target/agent cargo build --features remote`; in a workspace `cargo build -p <crate> --features <feature>`. Prefer a project's documented headless script (README, AGENTS.md or CLAUDE.md, e.g. `scripts/headless.sh`) over assembling the commands yourself. Release builds never enable `remote`.
- **One state dir per instance.** Point the app's data/config home at its own directory under `/tmp` (the app's environment variable or flag), so an instance never touches the user's data.
- **Signals by PID** taken from `info` (`ok pid <pid> ...`), never by process name. End every instance with `quit`.
- A UI change is checked the way a user meets it: the flow clicked through and screenshotted, not only compiled.

## Make the UI addressable

The inventory (`tree`, `find`, `tap`, `--annotate`) is gpui's AccessKit tree. An element appears in it only when it has an `ElementId` **and** a role, so a UI built without these rules is invisible to every target. Mandatory for every UI the agent touches:

- **Every visible string goes through `text!("..")`.** A plain `div().child("text")` produces no node. In loops give each one its own id: `text!(id = ("row", i), format!("Row {i}"))`. One `text!` call site shared by many strings (a helper `fn label(s) { text!(s) }`) yields identical ids; wrap it in an element with its own id or pass an id.
- **Clickables are `div().id("x").role(Role::Button)`**, with the label as a `text!` child. Both the id and the role are needed for a node.
- **`.accessibility_id("x")` makes `#x` targets work.** Without it the node has no id and can only be found by its text. Use the same string as the element id.
- **Icon-only controls get `.aria_label("Settings")`** (and an `accessibility_id`), since they have no text to find them by. A tooltip alone is not in the tree.
- **Text inputs**: `.role(Role::TextInput)` and `.aria_value(content)` so the current content shows as the node's text; add `.accessibility_id("name")`.
- **Scroll containers**: `.id(..).role(Role::ScrollView)` with `overflow_y_scroll()`, so `tree` shows `offset` / `content` and marks rows scrolled out of view as `hidden`.
- **Checkboxes and toggles**: `.role(Role::CheckBox).aria_toggled(Toggled::True | Toggled::False)`, with a `text!` label.
- **Periodic tasks** (clocks, polling loops) are marked in the app with `Remote::heartbeat(|at| ..)`, matching the `cx.spawn` call site by `at.file()` / `at.line()`, so `wait-idle` is not kept busy by them.
- **`wait-idle` does not wait for a pending `timer(..)`.** It waits for background tasks (`background_spawn`) and for foreground work that keeps waking. For an outcome that arrives after a timer, use `wait-for TARGET`.

```rust
div().id("save").role(Role::Button).accessibility_id("save").child(text!("Save"))
div().id("settings").role(Role::Button).accessibility_id("settings").aria_label("Settings").size_6()
div().id("name").role(Role::TextInput).accessibility_id("name").aria_value(self.name.clone())
div().id("rows").role(Role::ScrollView).accessibility_id("rows").overflow_y_scroll()
    .children(rows.iter().enumerate().map(|(i, row)| text!(id = ("row", i), row.clone())))
```

Check the result once with `tree`: every button, input and heading the user sees must be a node. A missing node means a missing id, role or `text!`: fix the app, do not work around it with pixel coordinates.

## Start

```sh
target/agent/debug/<app> --headless --control /tmp/<app>-agent-1.sock --size 1280x800 2>/tmp/<app>-agent-1.log &
```

A host started with a plain `&` dies when the shell that started it exits, and agent harnesses run each command in a fresh shell: the socket then never appears. Either start the host as a background job of the harness (a long-running/async command), detach it with `setsid <app> --headless ... </dev/null >/dev/null 2>/tmp/<app>-agent-1.log &`, or start it and run the first `ctl` batch in the same command. When `ctl` reports `No such file or directory` after 5 s, read the host's log before retrying (`[remote] no wgpu adapter available` means no GPU and no lavapipe/`mesa-vulkan-drivers`).

Flags: `--size WxH` (size of the first window; default: the size the app opens it with), `--scale F` (OS scale, default 1), `--appearance dark|light` (default dark), `--clipboard TEXT` (initial clipboard). The renderer is always wgpu (`info` reports `backend wgpu`). Other argv entries stay the app's own.

No readiness polling and no `sleep`: `ctl` retries the connection for up to 5 s (`ctl --wait MS <socket> ...` to change it).

## Drive

Use batches: one process, one command per line, replies printed in order; the batch stops at the first `err` and names the line on stderr (`--keep-going` runs everything).

```sh
gpui-remote ctl /tmp/<app>-agent-1.sock - <<'EOF'
info
tree
tap #name
type Ada
tap --nth 2 Save
wait-for --timeout 3000 Saved
wait-idle
screenshot /tmp/<app>-shots/after-save.png
EOF
```

Lines starting with `#` and blank lines are skipped, so a batch can be commented.

### Locate, then act

- Find elements with `tree` (node lines: `idx kind at cx,cy box x y w h[ id=..][ focused][ hidden][ offset ..][ text=".."]`) or `screenshot --annotate PATH`, which draws the numbered boxes and prints the node lines of what it drew. Kinds are `text` (Label, Heading, Paragraph), `input` (TextInput and the other input roles), `focusable` (supports click or focus: buttons, checkboxes), `scrollable` (ScrollView, with `offset X,Y content WxH`), `container` and `custom`. `hidden` means scrolled or clipped out of view; `tree --all` adds hidden and anonymous nodes. Coordinates come from `tree` / the legend, never guessed from pixels.
- Targets: `#ID` (`accessibility_id`), `~SUBSTRING` (text contains), `=TEXT` (exact text, also when it starts with `#`, `~` or `=`), otherwise exact text; `--nth N` picks the Nth match (1-based, tree order) when a target is ambiguous. Icon-only buttons report no text: give them an `accessibility_id` and `aria_label` in the app and `tap #id`. An input reports its `aria_value` as its text; address inputs by `#id`.
- `tap [--nth N] TARGET` clicks the centre of the visible bounds and replies `ok X Y`. `hover [--nth N] TARGET` moves the pointer to the centre instead, for tooltips and hover states (`ok X Y`). `find` / `find-all` report bounds without clicking. `focused` reports the focused element (`err none` when nothing has focus).
- Errors guide the next step: `err not found: Sav; similar: "Save", ...` (typo), `err ambiguous: 2 matches (use --nth): ...` (add `--nth` or use `#id`), `err not visible: ... (scroll it into view)` (use `scroll X Y DY` first).
- Scrolling: `scroll X Y DY [DX]` in wheel lines; `DY > 0` scrolls up, `DY < 0` scrolls down.
- Keyboard: `key SPEC` (`key tab`, `key shift+tab`, `key ctrl+s`, `key left`, `key esc`, `key enter`), `keydown` / `keyup` for held keys, `type TEXT` for text. `type -e` and `clip-set -e` take escapes: `\n` Enter, `\t` Tab, `\\` backslash. Keys follow gpui's Linux keystrokes (`enter`, `escape`, `up`, `pageup`, `f1`..`f12`, an uppercase letter is `shift` plus the letter), so bindings such as `ctrl-k` fire. There are no `code:<Name>` physical keys in gpui. Unknown key names answer with the full list.
- Mouse: `move`, `down`, `up`, `click X Y [BUTTON] [MODS]`, `dblclick`, `drag X1 Y1 X2 Y2 [STEPS] [MS]`. After a key press gpui ignores hover until the pointer moves; `tap`, `click`, `hover` and `drop` move the pointer first, a bare `key` followed by a screenshot does not.
- Clipboard: `clip` reads, `clip-set TEXT` writes.
- Files: `drop PATH` drags a file onto the window and drops it.
- Video: `record PATH` starts recording, `record-stop` ends it (`ok PATH N frames Ts`; `err window resized during recording: ...` if the app resized the window). The host runs its own `ffmpeg` (`err ffmpeg ...` when it is not installed); the ban on ffmpeg covers the agent's post-processing. Contact sheets stay in the `gpui-remote` binary.
- App-specific commands registered by the app (`Remote::command`) are listed under `custom:` in `help`.
- OS dialogs and desktop actions never happen: file pickers answer "cancelled", `open_url` and notifications are ignored, each logged as `[remote] ignored ... (headless)` in the host log.

### Several windows

- `windows` lists the open windows: `ok N`, then `INDEX WxH scale S title="TITLE"`, numbered from 1 in the order they opened.
- Commands act on window 1, the oldest open window. Prefix a line with `@N ` for another: `@2 tree`, `@2 tap Close`, `@2 screenshot /tmp/<app>-shots/popup.png`. `ctl --window N` prefixes every line that has no `@N` of its own.
- A closed or unknown window answers `err no window N (open: 1..M, see windows)`; `wait-gone` on a window that closes answers `ok`, `wait-for` `err window closed`.
- `help`, `windows`, `clip`, `clip-set`, `appearance`, `wait-idle`, `record-stop`, `quit` and custom commands ignore `@N`.

### Waiting

- After navigation or any asynchronous change: `wait-for [--timeout MS] TARGET` (default 5000; `err timeout` on failure) or `wait-gone`. Use it for outcomes behind a timer.
- Before every screenshot: `wait-idle [--timeout MS] [MS]` (quiet period default 200 ms, timeout default 10 000 ms).
  - `ok idle`: nothing changed for the quiet period, no frame is pending and no background task runs.
  - `ok animating`: only redraws keep it busy. This is a valid capture of a continuously redrawing UI (a repeating `with_animation` spinner, a clock). At rest it is a finding: an unnecessary perpetual redraw.
  - `err timeout`: the UI kept changing until `--timeout` ran out; investigate.

### Screenshots

- `screenshot PATH` writes the full window PNG (`ok PATH WxH scale S`; pixels = logical x scale).
- `screenshot --annotate PATH` overlays numbered outlines for locating elements; not for review captures.
- `screenshot --no-pointer PATH` renders as if the pointer were outside the window: no hover state.
- Small details: `screenshot --crop X Y W H --zoom 3 PATH` (crop in UI-logical coordinates, zoom 1-8). Never `magick`, `convert` or other external image tools.
- Appearance and scale on a running instance: `appearance dark|light`, `scale F`, `resize W H` (clamped to the window's `window_min_size`; reply `ok W H`). `size` replies `ok W H SCALE`. The app follows `appearance` only if it reads `cx.window_appearance()` and observes changes (see gpui.md, Color & theme).

## Capture set

Write to `target/ui-review/` (inside cargo's target dir, never committed); under impeccable see [impeccable.md](impeccable.md).

| File | Window | Scale | Appearance |
|---|---|---|---|
| `desktop-standard-dark.png` | 1280x800 | 1 | dark |
| `desktop-standard-light.png` | 1280x800 | 1 | light |
| `desktop-compact-dark.png` | 960x600 | 1 | dark |
| `desktop-wide-dark.png` | 1920x1080 | 1 | dark |
| `desktop-hidpi-dark.png` | 1280x800 | 2 | dark |

One instance can produce all of them; reach the same app state first, then:

```sh
mkdir -p target/ui-review
gpui-remote ctl /tmp/<app>-agent-1.sock - <<'EOF'
# ... drive to the screen under review ...
wait-idle
screenshot target/ui-review/desktop-standard-dark.png
appearance light
wait-idle
screenshot target/ui-review/desktop-standard-light.png
appearance dark
resize 960 600
wait-idle
screenshot target/ui-review/desktop-compact-dark.png
resize 1920 1080
wait-idle
screenshot target/ui-review/desktop-wide-dark.png
resize 1280 800
scale 2
wait-idle
screenshot target/ui-review/desktop-hidpi-dark.png
scale 1
quit
EOF
gpui-remote sheet target/ui-review/sheet.png target/ui-review/desktop-*.png
```

`ctl` makes relative `screenshot` paths absolute against its own cwd, so run the batch from the project root.

1. Look at `sheet.png` first for the overall picture (labels are the file stems).
2. Then open each file once; do not loop on screenshots.
3. Name the capture that produced each finding.

Instances that must differ (for example a state that needs a restart) use `-agent-2.sock` with their own state dir. Variants use [variants.md](variants.md).

## End

Every instance ends with `quit` (`ok`, or `ok forced` when the app ignored the close request for 5 s). The socket file disappears; confirm the process is gone by PID if in doubt.
