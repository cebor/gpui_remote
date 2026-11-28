# DESIGN.md and sidecar on GPUI (impeccable)

Used together with impeccable's `document.md` (and `extract.md`) for `document` and `extract` on a GPUI app. Impeccable's structure is unchanged: the eight canonical sections, the YAML frontmatter, and `.impeccable/design.json` (schemaVersion 2). This file only maps what the web-flavoured instructions look for onto GPUI code.

## Where the design lives (replaces document.md Step 1)

Search, in priority order:

1. The `theme` module: the `Theme` struct registered as a `Global` (`impl Global for Theme {}`, `cx.set_global(..)`), its dark and light constructors, and where it is read (`cx.global::<Theme>()`).
2. Components: `RenderOnce` structs and view `Render` impls for button, input, checkbox, select, dialog, tooltip, with their `.hover(..)`, `.active(..)` and `.focus_visible(..)` refinements.
3. Constants: font bytes and family names (`add_fonts`, `font_family`), size tokens (12 / 14 / 16 / 20 / 24 / 32), spacing consts or the `gap_N` / `p_N` steps (4 / 8 / 12 / 16 / 24 / 32), radius and border consts, animation durations.
4. Window options: `WindowOptions { window_bounds, window_min_size, .. }` and any `set_rem_size` call.
5. Views of the main components (button rows, forms, navigation, dialogs).
6. Rendered output: a headless capture set from [verify.md](verify.md) in place of "load the live site and sample computed styles". Read pixel values only from captures taken at scale 1.

## Token mapping

| DESIGN.md frontmatter | GPUI code |
|---|---|
| `colors` | `Theme` fields (`background`, `surface`, `border`, `text`, `primary`, `success`, `warning`, `danger`, ...) as `Hsla` or `rgb(..)` values in the `theme` module. Keep the key slugs descriptive; record in `colorMeta` which field each one is, and the dark and light values. |
| `typography` | font family consts (bundled bytes, `font_family`), size tokens as `Pixels` consts (`fontSize` in px), `line_height(relative(..))` for `lineHeight`, `FontWeight` for `fontWeight`. `letterSpacing` does not exist in gpui: omit it (document.md includes only the props that are real for the project). |
| `rounded` | radius consts (`RADIUS_SM`, `RADIUS_MD`) passed to `.rounded(..)`, or the `rounded_sm()` / `rounded_md()` steps |
| `spacing` | spacing consts or the `gap_N` / `p_N` steps used in layout |
| `components` | component structs (`Button`, `Card`, ...): `backgroundColor` / `textColor` from the default style, `rounded` from `.rounded_*()`, `padding` from `.px_*()` / `.py_*()` |

State variants follow the web convention as sibling keys: `button-primary` / `button-primary-hovered` / `button-primary-active` / `button-primary-disabled` map to the base style, `.hover(..)`, `.active(..)` and the disabled branch of the component. The focus ring (`.focus_visible(..)`) and shadows do not fit the 8 component props; carry them in the sidecar.

## Sidecar mapping (`.impeccable/design.json`)

- `components[].html` holds the **Rust element snippet** for the component, for example `div().id("save").role(Role::Button).accessibility_id("save").px_3().py_1().child(text!("Save"))` or `Button::new("save", "Save").primary()`. The live panel of the web flavour does not render it; it exists so agents reuse the exact construction.
- `components[].css` holds the **style refinements**, for example `.bg(theme.primary).text_color(theme.on_primary).rounded_md().hover(|s| s.bg(theme.primary_hover)).focus_visible(|s| s.border_color(theme.focus))`. Keep it copy-pasteable.
- `components[].kind`: `button | input | nav | chip | card | custom` as usual.
- `extensions.shadows`: `BoxShadow { color, offset, blur_radius, spread_radius }` values with their role. `extensions.motion`: `Animation` durations and easings (for example `{ name: "standard", value: "180ms ease-out-quint" }`).
- `extensions.breakpoints` = the three size classes as `{name, value: "WxH"}`: `compact` `960x600`, `standard` `1280x800`, `wide` `1920x1080` (adjust only if the app defines other classes).
- `extensions.colorMeta` / `typographyMeta`: as in document.md, `canonical` in the format the theme module uses (hex or `rgb`).
- `narrative`: as in document.md. State explicitly that depth is tonal layering or `BoxShadow`-based, whichever the code does; there is no glass or blur in gpui.

## Running `document` on GPUI

- The scan is a **code scan** of the `theme` module and components (above), confirmed with captures; if no theme module exists, colours scattered as raw `rgb(..)` literals are themselves a finding to report, and the extraction names the repeated values.
- Never invent tokens the code does not use. Empty scales stay omitted.
- Existing `DESIGN.md`: follow document.md (show it first, ask refresh / overwrite / merge).
- `extract` pulls repeated raw values into the `theme` module and repeated element construction into components (`RenderOnce` structs) or small view functions, then migrates every caller; no shims.
