> **Additional context needed**: target window sizes, OS targets (Linux / Windows / macOS) and usage contexts (docked, tiled, full screen, HiDPI).

Adapt an existing GPUI design to a different context: another window class, scale factor, OS, or origin (a website, a mobile app). Principles: restructure, never stretch; drive structure from size classes, never from OS or device checks; carry the brand's expressive layer over and rebuild navigation and controls in desktop vocabulary. Work inside the conventions of [gpui.md](gpui.md); read it before planning if you have not yet.

## Assess Adaptation Challenge

1. **Source context**: what was it designed for, and what assumptions did it make? (One window size? Touch-first? A browser with hover and URLs? A phone with a tab bar?)
2. **Target context**: which window class (compact 960x600, standard 1280x800, wide 1920x1080), scale factor (1 / 1.5 / 2), and posture (keyboard and mouse at a desk, tiled beside other windows)?
3. **What breaks**: navigation that doesn't fit, layouts that stretch instead of restructure, gestures or controls that don't exist on a desktop?

## Adaptation Strategies

### Window size classes

- **Switch structure on the available size**: `window.viewport_size()` in `render` for the window, the region's own measured size for panes, re-rendered on resize with `cx.observe_window_bounds(window, |_, _, cx| cx.notify())`. The GPUI failure mode is a centred narrow column in a sea of background, or a 1500 px form field.
- **Compact (960x600)**: one primary region plus a collapsible secondary one. Sidebars collapse to an icon rail or a toggled panel; toolbars drop labels before dropping actions; inspectors move into the main flow.
- **Standard (1280x800)**: the reference layout. Sidebar + content, or content + inspector.
- **Wide (1920x1080)**: use the width for a third region (detail beside list, inspector beside canvas), more columns in grids, or a larger working surface. Cap text and form width with `max_w(..)`; wide is not an excuse for longer lines.
- **Splitters**: where the user arranges regions, build a draggable splitter (`on_drag` / `on_drag_move`) with sensible minimum widths; persist the split ratios.
- **Set `window_min_size`** in the window options to the compact class so nothing below it has to be designed.

### Scale factor

- Never hard-code pixel sizes that assume scale 1. Design in logical pixels with tokens; gpui multiplies by the scale. Offer a UI-scale setting (`window.set_rem_size(..)` with rem-based sizes, or a factor applied to your tokens), and test 1 / 1.5 / 2.
- Raster assets ship at 2x (or are SVG); a blurry icon at scale 2 is a finding. Custom drawing (`canvas`, `paint_quad`) uses logical `Pixels`.
- Text sizes stay on the 12-32 token scale; scaling is the user's lever, not a reason to shrink below 12.

### Platform to platform (Linux / Windows / macOS)

| Concern | Handling in GPUI |
|---|---|
| Command key | `cmd-` on macOS, `ctrl-` on Linux and Windows (`cfg!(target_os = "macos")` when building `KeyBinding`s) |
| Window controls and title | OS-drawn by default (`TitlebarOptions`); custom decorations only for a reason, with working drag, resize, minimise/maximise |
| File dialogs | `cx.prompt_for_paths(..)` / `prompt_for_new_path(..)`; never an in-app imitation; handle a cancelled answer; headless the host cancels them (`is_headless()` for a fallback) |
| Fonts | bundle the UI font via `cx.text_system().add_fonts(..)` and `font_family` so all OSes render the same |
| Menus | macOS expects a global menu (`cx.set_menus(..)`); elsewhere a toolbar or in-window menu |
| Paths and config dirs | per-OS data/config directories, not `~/.app` assumptions |

The headless host itself is Linux only; verifying the macOS or Windows posture of an app needs a human on that OS.

### Web or mobile to desktop

Replace the hamburger menu and bottom tab bar with a sidebar or top toolbar, hover-only affordances with visible controls plus tooltips, scroll-everything pages with fixed regions and splitters, tap targets with 24x24 / 32x32 pointer targets plus full keyboard operation, URL navigation with an in-app history. Then treat the result to the full [gpui.md](gpui.md); its slop test is the acceptance bar.

## Implement & Verify

- Set `window_min_size` to the compact class; keep every control reachable there.
- Verify with the capture set in [verify.md](verify.md): standard dark and light, compact, wide, and hidpi (scale 2). Reach the same app state in each, `wait-idle`, `screenshot`, then `gpui-remote sheet` to compare at a glance. Fix everything the round shows in one batch, confirm once.
- Keyboard and pointer behaviour are checked on the headless instance (`key tab`, `focused`, `tap`); real-OS behaviour (native dialogs, IME, window-manager integration) needs a human on that OS. Say which one produced the evidence.

**NEVER**:
- Stretch a layout made for another size class
- Hide core functionality on the compact class
- Port another platform's controls or navigation unchanged
- Hard-code pixel layouts that assume scale 1
- Trust headless captures alone for OS integration (dialogs, IME, window management)
