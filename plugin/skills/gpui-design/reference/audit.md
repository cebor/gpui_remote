Run systematic **technical** quality checks on a GPUI desktop app and generate a comprehensive report. Don't fix issues; document them for other commands to address.

This is a code-level audit plus a headless check, not a design critique. Audit from the Rust source (views, components, theme module, spawned tasks) and confirm behaviour on a headless instance per [verify.md](verify.md). No browser tooling applies. Score against [gpui.md](gpui.md), including its slop test; read it first if you have not yet. The report format is under Report below; under impeccable use [impeccable.md](impeccable.md) "Audit report" instead.

## Diagnostic Scan

Run comprehensive checks across 5 dimensions. Score each dimension 0-4 using the criteria below.

### 1. Accessibility

gpui exposes an AccessKit tree and the host reads it, so `tree` is the evidence for what assistive technology sees. Assistive-technology behaviour on a real desktop is not tested headless; say so once in the report and score what the tree and the app control.

**Check for**:
- **Addressability**: every visible string, button, input, checkbox and scroll container is a node in `tree` ([verify.md](verify.md), "Make the UI addressable"). Missing `text!`, id or role, icon-only controls without `aria_label`, inputs without `aria_value`, checkboxes without `aria_toggled`, and unstable ids that change per frame are findings. Compare what a screenshot shows with `tree --all`.
- **Keyboard reachability**: start headless, then loop `key tab` + `focused` through the window (`focused` replies `ok X Y W H` or `err none`). Every focusable element must be visited; count what was reached against `tree` nodes of kind `input` / `focusable`. A clickable `div` without a `FocusHandle` and `tab_stop(true)` takes no focus, and gpui binds no Tab key by default, so check that Tab, Shift+Tab and every action have a keyboard path (shortcut, Enter on the form's input, a focusable component). Unreachable actions, focus traps and focus lost after navigation are findings.
- **Visible focus**: `screenshot --crop X Y W H --zoom 3` on the focused element in both appearances; a focused control that looks like an unfocused one fails.
- **Contrast**: text below 4.5:1 (large text 3:1), UI boundaries below 3:1, in dark and light (`appearance light`); disabled states included.
- **Scale**: layouts that clip or overlap at `scale 1.5` and `scale 2`; text under 12 logical px.
- **Pointer targets**: clickable controls under 24x24 logical (32x32 for primary actions); read the `box` sizes from `tree`.
- **Colour-only meaning** and missing text alternatives for icon-only buttons (no tooltip, no `aria_label`, no id).

**Score 0-4**: 0=Keyboard unusable or tree empty, 1=Major gaps (controls unreachable or absent from the tree, no focus indication), 2=Partial (reachable, but focus, contrast or labels break), 3=Good (minor gaps), 4=Excellent (fully keyboard-operable, complete tree, visible focus, contrast and scaling clean)

### 2. Performance

**Check for**:
- **Perpetual redraw at rest**: `wait-idle` on an idle screen replying `ok animating` means something requests frames forever (a `.repeat()` `with_animation` that never leaves the tree, a spawned loop with a short `timer(..)` period that calls `cx.notify()`). `err timeout` means the UI keeps changing. Periodic work marked with `Remote::heartbeat` is excluded from `wait-idle`, so read the app's heartbeat closure and judge whether each marked task is justified.
- **Heavy work in `render`**: allocation-heavy list building, sorting, formatting or parsing on every call; `render` runs after every `cx.notify()`. Cache derived data in the view and recompute on change.
- **Over-notifying**: `cx.notify()` in loops, on every mouse move or on state that did not change; observers that notify parents of entities that did not change.
- **Image and font resources rebuilt per frame**: `img(..)` sources that are re-created or re-decoded, SVG paths built dynamically, fonts registered outside `init`.
- **Blocking work on the main thread**: file, network or CPU-heavy work run synchronously in a listener instead of `cx.background_spawn(..)` awaited from a `cx.spawn(..)` task; the UI freezes (visible as `wait-idle` and `tap` replies stalling).
- **Unvirtualized long lists**: thousands of rows built with `children(..)` inside an `overflow_y_scroll()` container; use `uniform_list` or `list`. Check the `Row 1..N` style hidden rows in `tree`: node count grows with content.
- **Entity churn**: `cx.new(..)` inside `render` (state lost and rebuilt every frame); entities and `FocusHandle`s belong in the view's constructor.
- **Startup**: heavy work before the first window opens (in `init`) instead of a spawned task after it.

**Score 0-4**: 0=Janky or frozen, 1=Major problems (perpetual redraw, blocking main thread), 2=Partial, 3=Good (minor improvements possible), 4=Excellent (idle at rest, virtualised, async I/O, lean)

### 3. Appearance & Theming

**Check for**:
- **Raw colours outside the theme module**: `rgb(..)`, `hsla(..)`, hex literals in views and components instead of `cx.global::<Theme>()`.
- **Single appearance**: a pinned dark (or light) palette with no counterpart and no `cx.window_appearance()` handling when the product does not pin one; compare `desktop-standard-dark.png` and `desktop-standard-light.png`, and check that `appearance light` actually changes the app.
- **Stock look**: unmodified example palettes copied from gpui examples with no brand decision.
- **Inconsistent components**: several near-identical button or card constructions; hover/active/focus styling missing or per-call-site; radii, borders and shadows set inline instead of from tokens.
- **Token drift**: spacing, size and radius literals instead of the scale and consts; fonts not bundled (`add_fonts`, `font_family`), so headless and other OSes differ.
- **Off-toolkit effects**: faked glass or blur, hard offset shadows, gradient text, side-stripe accents.

**Score 0-4**: 0=Hard-coded everything, 1=Minimal tokens, 2=Partial (theme exists, inconsistently used), 3=Good (minor raw values), 4=Excellent (theme-driven throughout, both appearances first-class)

### 4. Desktop Conformance (CRITICAL)

Score against [gpui.md](gpui.md), including its slop test. **Check for**:
- **Resize**: the window is resizable and `window_min_size` is set; `resize 960 600` and `resize 1920 1080` leave nothing clipped, overlapped or floating in empty space.
- **Shortcuts**: frequent actions are `actions!` with `KeyBinding`s in a `key_context`, shown in tooltips; `cmd-` on macOS, `ctrl-` elsewhere.
- **Tab order**: Tab / Shift+Tab bound to `window.focus_next(cx)` / `focus_prev(cx)`; `tab_index` order matches reading order.
- **Enter and Escape**: forms submit on Enter (a `Submit` action in the input's key context); Escape closes overlays and modals, never quits.
- **Right click**: context actions on rows and text via `on_mouse_down(MouseButton::Right, ..)`.
- **Clipboard**: copy/paste work (`clip`, `clip-set` round-trip); selection-friendly text.
- **HiDPI**: crisp and unclipped at scale 2 (`desktop-hidpi-dark.png`); no pixel-snapped assumptions.
- **Close request with unsaved state**: the app handles `window.on_window_should_close(..)` and guards data loss; `quit` replying `ok forced` after 5 s shows the app ignores or stalls on close.
- **Native file dialogs**: file open/save use `cx.prompt_for_paths(..)` / `prompt_for_new_path(..)` and handle a `None` (cancelled) answer; the headless host cancels them, so a flow that needs the dialog must have a headless fallback behind `is_headless()`.
- **Web-shaped patterns**: hamburger menus, bottom tab bars, hover-only affordances, emoji icons, mixed icon sets.

**Score 0-4**: 0=Web port (nothing desktop), 1=Heavy violations (3-4 kinds), 2=Some (1-2 noticeable), 3=Mostly conformant (subtle issues), 4=Fully desktop-native in behaviour (a keyboard-fluent user trusts every screen)

### 5. Adaptivity

**Check for**:
- **Size classes**: compact 960x600, standard 1280x800, wide 1920x1080 each have a deliberate layout (switched on `viewport_size()`); the wide class is not a stretched standard layout, the compact class does not hide core functions.
- **Scale factors** 1 / 1.5 / 2 render without clipping or overlap.
- **Long and translated strings**: text 40% longer than English still wraps and keeps controls reachable; no truncation that hides meaning.
- **Fixed-pixel layouts** (`w(px(..))` for content regions) that break on resize.
- **Splitter behaviour**: resizable regions with sane minimum widths; sidebars collapse on compact.
- **Content extremes**: empty lists, one item, thousands of items, very long names.

**Score 0-4**: 0=One window size only, 1=Major breakage (compact or wide broken), 2=Partial, 3=Good (minor edge cases), 4=Excellent (adapts across size classes, scale factors and string lengths)

## Report

The report lives in the chat; write it to a file only when the user asks. Sections in this order:

### Desktop Conformance verdict

First in the report. Pass or fail: does the app read as a desktop app, or as a ported website or a bare gpui example? Name the captures and `ctl` commands that are the evidence.

### Health score

| # | Dimension | Score | Key finding |
|---|---|---|---|
| 1 | Accessibility | 0-4 | |
| 2 | Performance | 0-4 | |
| 3 | Appearance & Theming | 0-4 | |
| 4 | Desktop Conformance | 0-4 | |
| 5 | Adaptivity | 0-4 | |
| | **Total** | **??/20** | band |

Bands: 18-20 Excellent, 14-17 Good, 10-13 Acceptable, 6-9 Poor, 0-5 Critical.

### Summary

The score and band, issue counts per severity, the top 3-5 issues, next steps.

### Findings

Severity:
- **P0 blocking**: a task cannot be completed.
- **P1 major**: serious difficulty or a broken [gpui.md](gpui.md) rule; fix before release.
- **P2 minor**: an annoyance with a workaround.
- **P3 polish**: keep these few.

Each finding, P0 first:

```
[P1] Short name
Location: view, file, line
Category: one of the five dimensions
Impact: who is affected and how
Rule: the gpui.md section it breaks
Fix: the concrete change
```

### Patterns

Systemic issues, for example: "Raw `rgb(..)` appears in 15+ views, should come from `cx.global::<Theme>()`"; "Icon-only buttons are below 24x24 and carry no tooltip, `aria_label` or id throughout the toolbar".

### Positives

What works and should stay.

### Next steps

Ordered from P0 down, each naming a skill argument (`adapt`, `variants`, `verify`) or the concrete code change.

Real screen-reader behaviour is not exercised headless: say so once and score what the accessibility tree and the app control.

**Avoid**:
- Driving the user's desktop or a browser to gather evidence
- Scoring screen-reader behaviour that was never observed
- Findings without their impact
- Unverified findings
