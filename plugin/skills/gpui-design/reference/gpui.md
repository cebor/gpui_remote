# GPUI platform

For desktop apps built with GPUI (Rust, Zed's UI framework): views implementing `Render`, `Entity<T>` state, `div()` trees, `Application::run(..)`.

On desktop, operability governs structure, navigation and interaction; brand expresses through the layer the toolkit leaves open (palette, type, spacing, motion, content). GPUI draws every pixel itself, so nothing is native "for free": platform conformance is something the code does, not something the toolkit supplies. GPUI ships no widget set: buttons, checkboxes, inputs and menus are small components the project builds once (or takes from a library it already depends on) and reuses.

## The GPUI slop test

Would a power user trust this app after an hour of keyboard use, or does it look like a `div()` demo with a new title? The tells:

- Colours picked inline (`rgb(0x1e1e2e)` scattered through views) with no theme and no brand decision behind them.
- Every button the same filled box; no secondary, text or danger hierarchy.
- Missing hover, active, focus or disabled states: a button that is just a `bg(..)`.
- Fixed-pixel layouts (`w(px(412.))` everywhere) that break on resize or at scale 2.
- Mouse-only operation: no Tab order, no Enter-to-submit, no Escape to close.
- A centred narrow column floating in a wide window.
- Cards in cards; a bordered `div` around every group.
- Emoji or Unicode glyphs as icons.
- Web hamburger menus and bottom tab bars on a 1920x1080 window.
- Elements without an id and role, so nothing is addressable or announced (see [verify.md](verify.md)).

Default to a few plain components styled consistently; depart only for a reason the user would thank you for.

## Layout & structure

- **Window size classes.** Design for three: compact 960x600, standard 1280x800, wide 1920x1080. Set a floor in the window options: `WindowOptions { window_min_size: Some(size(px(960.), px(600.))), window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1280.), px(800.)), cx))), .. }`.
- **Fill, don't fix.** Prefer `size_full()`, `w_full()`, `flex_1()` and content-sized boxes over `w(px(..))`. Fixed sizes are for icons, gutters and sidebar widths with a stated reason. Cap reading width with `max_w(px(..))`, not a fixed width.
- **`flex_1()` children need `min_w_0()` / `min_h_0()`** or long content pushes the parent past the window instead of shrinking or scrolling.
- **Spacing tokens.** The Tailwind-like steps are the scale: `gap_1`/`p_1` = 4, `_2` = 8, `_3` = 12, `_4` = 16, `_6` = 24, `_8` = 32 logical px. Use those methods; for custom values use consts (`const SP_5: Pixels = px(20.)`), no stray literals like `px(13.)`.
- **Switch structure by size.** Read `window.viewport_size()` in `render` (or the region's own size) and pick `compact(..)` or `standard(..)`; keep state in the view, not in the branch. Re-render on resize with `cx.observe_window_bounds(window, |_, _, cx| cx.notify())`.
- **Resizable regions** (sidebars, inspectors, split editors) are a splitter the project builds: a drag handle with `on_drag` / `on_drag_move` that updates a ratio held in the view, clamped to a `min_w`. Persist the ratio.
- **Scrolling.** One scroll container per axis per region. `overflow_y_scroll()` needs an `.id(..)` and a bounded height (`flex_1().min_h_0()` in a flex column); without a bound it simply grows. Give scroll containers `Role::ScrollView` ([verify.md](verify.md)).
- **Long lists are virtual.** `uniform_list("id", count, |range, window, cx| ..)` for equal-height rows (keep a `UniformListScrollHandle` with `track_scroll`), `list(ListState, ..)` when row heights vary. Never `children(..)` over thousands of rows.
- **Alignment.** Use `items_center()`, `justify_between()` and a `div().flex_1()` spacer to pin toolbars, not computed pixel offsets.
- **Large titles do not exist.** Top-level views get a heading in the content area, not a title bar; the OS draws the window title (`TitlebarOptions { title, .. }`, `window.set_window_title(..)`).

## Pointer & keyboard targets

- **24x24 logical minimum** for every clickable control (`size_6()` = 24), **32x32** for primary actions (`size_8()`). A 16 px icon sits inside a box with padding that reaches the minimum.
- **Every state is styled.** Interactive elements style `.hover(|s| ..)`, `.active(|s| ..)` and `.focus_visible(|s| ..)`; disabled is a view state: drop `on_click` and `cursor_pointer()`, lower contrast but keep it readable. An element whose background never changes under the pointer or the keyboard is a defect.
- **Focus is explicit.** An element takes keyboard focus only with a `FocusHandle` (`cx.focus_handle()` in the view's constructor, `.track_focus(&handle)` in `render`). Add `.tab_stop(true)` (and `.tab_index(n)` to reorder) for Tab navigation. Move focus with `window.focus(&handle, cx)`, e.g. on open and after closing a dialog. Clickable `div`s without a handle are outside the Tab order, so give every action a keyboard path.
- **Tab order.** gpui binds no Tab key by default: declare `actions!(app, [FocusNext, FocusPrev])`, bind `KeyBinding::new("tab", FocusNext, None)` and `"shift-tab"`, and call `window.focus_next(cx)` / `window.focus_prev(cx)` from the handlers. Order follows tab index, then the element tree; reorder the render code, not the style.
- **Actions and key contexts.** Shortcuts are `actions!(editor, [Save, Find])` plus `cx.bind_keys([KeyBinding::new("ctrl-s", Save, Some("Editor"))])`; the element declares `.key_context("Editor")` and handles `.on_action(cx.listener(|this, _: &Save, window, cx| ..))`. Bind in `init`, once. Prefer actions over `on_key_down`: bindings stay discoverable and testable (`key ctrl+s`).
- **Enter submits.** Bind `enter` to a `Submit` action in the input's key context (as the demo input does); the form's default button fires the same action.
- **Escape closes** overlays, popups and modals; it never quits the app.
- **Shortcuts** for frequent actions (`ctrl-s`, `ctrl-f`, `f2`, `delete`), shown in tooltip text. Use `cmd-` on macOS and `ctrl-` elsewhere (`cfg!(target_os = "macos")`).
- **Right click** is `.on_mouse_down(MouseButton::Right, cx.listener(..))`; a context menu is a `deferred(anchored().child(menu))` overlay built on the same pattern.
- **Cursor.** `.cursor_pointer()` on custom clickable areas; text inputs set the I-beam (`.cursor_text()`).
- **Tooltips.** `.tooltip(|window, cx| cx.new(|_| Tip::new("Save (Ctrl+S)")).into())` on icon-only controls, which also carry `aria_label` and an `accessibility_id`.

## Typography

- **Bundle the UI font.** The system font differs per OS and may be absent headless; verification then shows a different face than the user sees. Register it once in `init`: `cx.text_system().add_fonts(vec![include_bytes!("../assets/Inter.ttf").as_slice().into()]).unwrap()`, and set `.font_family("Inter")` on the root element so it inherits down. Bundle a bold or variable weight if the UI uses `font_weight(FontWeight::BOLD)`. Emoji and scripts outside the bundled font fall back to system fonts; check them in a capture.
- **Size tokens** as consts: 12 / 14 / 16 / 20 / 24 / 32 (`text_size(px(14.))`). **12 is the floor**; body is 14 or 16. The `text_xs` .. `text_3xl` methods are acceptable only when the project sets `rem_size` deliberately (`window.set_rem_size(..)`).
- **Aligned numbers.** Tables and counters use a monospace family (bundled), or a font with tabular figures. Monospace is for code, data and measurement, not for a "technical" look.
- **Hierarchy by size and weight**, not by colour alone. Body line height `.line_height(relative(1.4))`.
- **Measure.** Body paragraphs 65-75 characters: `.max_w(..)` on the containing element.
- **Truncation is deliberate.** `.truncate()` / `.text_ellipsis()` with `whitespace_nowrap()` on names that may be long; `.line_clamp(n)` for previews; otherwise text wraps.

## Color & theme

- **Build a theme**, don't scatter colours. One `Theme` struct (`background`, `surface`, `surface_hover`, `border`, `text`, `text_muted`, `primary`, `primary_hover`, `success`, `warning`, `danger`, all `Hsla`) registered as a global: `impl Global for Theme {}`, `cx.set_global(Theme::dark())` in `init`, read with `let theme = cx.global::<Theme>();` in `render`.
- **Colours only through the theme.** No `rgb(..)` / `hsla(..)` / hex literals outside the one `theme` module. Derive hover and pressed steps in the theme (`Hsla::blend`, `opacity`), not at call sites.
- **Light and dark are both first-class.** Pick the theme from `cx.window_appearance()` (`WindowAppearance::Dark | Light`) at startup and re-pick in `window.observe_window_appearance(|window, cx| ..).detach()` (then `cx.set_global(..)` and refresh the windows); this is what `appearance dark|light` in verification toggles. Follow the system unless the product pins one (record the pin in the project's design notes).
- **Contrast.** Body and placeholder text >= 4.5:1, large text >= 3:1, UI boundaries (input borders, focus) >= 3:1. Check disabled states too; "disabled" is not "invisible".
- **Tinted neutrals.** Derive surfaces from a small ladder of background steps in the theme rather than hand-picked greys.
- **One accent.** `primary` drives interactive emphasis; decoration is not its job.

## Components & controls

- **One component per need**, built once as `#[derive(IntoElement)]` structs implementing `RenderOnce`, or stateful views (`Entity<T>` with `Render`) when they hold state: button, checkbox, radio, toggle, slider, select, text input, tooltip, progress bar, divider. gpui's `examples/input.rs` is the base for a text input (`EntityInputHandler`, a custom element, actions); the demo example in this repo shows one wired for addressability. Reinventing a control per screen for flavour is the most common slop.
- **Every component carries its accessibility contract**: `id`, `role`, `accessibility_id`, `aria_label` / `aria_value` / `aria_toggled` as in [verify.md](verify.md), so callers get a findable, announced control by default.
- **Modals** are an overlay child of the root: `div().absolute().inset_0().occlude().on_mouse_down_out(..)` holding the dialog, or `deferred(..)`. `occlude()` keeps pointer events from reaching the base; the dialog closes on a press outside it and on the `Cancel` action bound to `escape` in the dialog's key context. Move focus into the dialog on open and back on close. Dialogs have one default action and a visible Cancel. Use a modal only for a task that needs interruption or protected focus.
- **One icon set on one size grid** (for example 16 px glyphs from a single SVG set via `svg().path(..)`), one stroke weight. Icon-only buttons get a `tooltip`, an `aria_label` and an id so they are findable in verification.
- **Lists and settings** use plain rows with 1 px separators (`border_b_1()`) and a consistent label/control grid, not stacks of bordered cards.
- **Empty, loading and error states** are designed: an empty list says what to do next; an error names the problem and the recovery.
- **Selection and focus survive updates.** Re-rendering a list must not drop the focused input: keep element ids stable (an id derived from the data, never the row index of a list that reorders) and keep `FocusHandle`s in the view, not recreated in `render`.
- **State changes call `cx.notify()`.** A forgotten `notify` is the usual cause of "the UI did not update" in a capture.

## Motion

- **`with_animation`**: `el.with_animation("fade", Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()), |el, t| el.opacity(t))`. The element needs a stable id; the closure maps progress `t` (0..1) to style. Start an animation by changing the id (for example one derived from a counter) or by rendering the element only while it plays.
- **`.repeat()` only for deliberate loops** (spinner, indeterminate progress). A non-repeating animation stops requesting frames when it ends.
- **Duration 120-250 ms**, exponential ease-out from an already-visible default. One authored moment, not scattered effects.
- **Perpetual redraw at rest is a defect.** A spinner or clock that never stops costs battery and shows up in verification as `wait-idle` -> `ok animating`. That reply is fine for a deliberate loading indicator and a finding for anything else. A `cx.spawn` loop on `timer(..)` that updates a clock is periodic work: mark it with `Remote::heartbeat` in the verification build.
- Honor reduced motion where the OS exposes it; otherwise offer a setting that sets durations to zero.

## Accessibility

gpui exposes an AccessKit tree, and `gpui-remote` reads it: what `tree` shows is what assistive technology sees. Roles, labels and values are therefore design work, and an element missing from `tree` is a finding.

- **Every visible string is `text!(..)`; every control has an id and a role** (button, checkbox, text input, scroll view); icon-only controls carry `aria_label`. Rules and snippets: [verify.md](verify.md), "Make the UI addressable".
- **Stable ids across frames.** Assistive technology treats a changed id as a removed and added node: derive ids from data, not from position.
- **Full keyboard operation**: every action reachable via Tab / Shift+Tab, Enter, Space, arrows, Escape; clickable elements that matter take a `FocusHandle` and `tab_stop(true)`.
- **Visible focus** in both appearances (`focus_visible`).
- **Contrast** per the Color section, in both appearances.
- **Scale factors 1, 1.5 and 2**: offer a user setting that scales the UI (`window.set_rem_size(..)` with rem-based sizes, or a scale applied to your tokens) and check that nothing clips or overlaps (`scale 1.5` and `scale 2` in verification).
- **No colour-only meaning**: pair status colours with an icon or word.
- **Long and translated strings** wrap (text wraps by default; `whitespace_nowrap()` must be deliberate) and do not push controls out of view.

## Craft floor

The floor every UI change meets:

- Web units become tokens: `rem`/`px`/`ch` -> `px(..)` consts and `max_w`; `clamp()` -> size-class switches on `viewport_size()`.
- Contrast as in Color & theme, in both appearances.
- Depth: `BoxShadow { color, offset: point(px(0.), px(2.)), blur_radius: px(8.), spread_radius: px(0.) }` (or `shadow_md()`) carries an offset and a soft blur; a zero-offset coloured halo is decoration. Prefer tonal layering through the theme's background steps.
- No gradient text and no side-stripe accents: a coloured border on one side (a thin strip `div` or `border_l_4()` accent) and gradients on text are out. Hard offset shadows only in a deliberately neobrutalist world.
- Glass, `backdrop-filter` and blur are not available in gpui; do not fake them with translucent stacks as decoration.
- No nested cards; a bordered, rounded `div` is a card.
- No emoji or Unicode glyphs as icons; use a real icon set.
- Theme the text and scroll surfaces: input selection and caret colours, placeholder, scrollbars, and monospace numerals. Theme them from the palette; they are the cheapest signal that the app was built rather than assembled.
- States to verify: hover, active, focused, disabled, loading, error, empty, plus real content and keyboard focus.

## Verifying the build

Screenshots come from a headless instance of the app, never a browser and never the user's desktop. See [verify.md](verify.md). Capture every window class the app ships to, in both appearances, plus scale 2; say which capture produced the evidence.
