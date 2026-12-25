---
name: orbit-design
description: >-
  Design, build, review, or refine Orbit's native GPUI desktop interface and
  design system. Use for app UI, components, typography, spacing, color,
  accessibility, interaction states, motion, materials, and developer UX.
  Preserves Orbit's existing design language while identifying proposed changes.
---

# Orbit app design

## Scope and source of truth

Orbit is a native, keyboard-first GPUI workbench for the pi coding agent, not a
web app or a marketing site. Optimize for long coding sessions, information
density, stable spatial memory, responsiveness, and honest agent state. Apply
this skill to `crates/orbit-pi`; do not transfer web CSS or ARIA APIs literally.

This skill is the normative, self-contained **design specification** for new
and revised Orbit components: geometry, typography, interaction, icons, motion,
accessibility, quality, and the semantic colour-role vocabulary with the
theme-compatibility contract those roles have to satisfy. No other design
document or external skill is required to understand those rules. Palette
*values* stay out of scope: they live in `crates/orbit-pi/src/theme.rs` and are
described in `DESIGN.md` §Colors. Resolve every colour through a semantic role;
a hex value printed in a document describes a palette's identity, it is never an
instruction for a component.

When implementing, reuse the existing GPUI primitives and inspect the target
code. Executable behavior and tests establish what currently ships; if it differs
from this specification, report the discrepancy and reconcile the relevant code,
tests and documentation deliberately, rather than claiming an unshipped rule
already exists. Update this skill and `DESIGN.md` together when their shared
contract changes. Preserve Orbit's identity unless a redesign is requested.

## Design principles

- **Frosted workbench:** use soft, rounded surfaces and quiet translucent ink
  washes inspired by Monocode. Useful data carries the visual weight; preserve
  legibility and a clear hierarchy between structural and floating surfaces.
- **Premium means precise:** clear hierarchy, aligned edges, coherent rhythm,
  careful typography, immediate feedback, predictable behavior and polished
  empty/error states. Frost and soft shadows express depth without obscuring data.
- **Native and keyboard-first:** keyboard focus moves everywhere and paints a
  `focus_ring` ring on the focused control (`focus_visible`); preserve platform
  conventions, text editing, shortcuts and focus restoration.
  A command-palette route complements rather than automatically replaces a
  usable keyboard path through a flow.
- **Context before clutter:** reveal secondary actions where relevant without
  making essential operations hover-only. Preserve spatial continuity.
- **Truth and agency:** reflect real runtime state; make side effects, errors and
  recovery clear. Prefer undo when practical; confirm irreversible actions in
  proportion to risk, identifying the affected object and consequences.
- **Accessible by design:** every interactive element requires a meaningful
  accessible name, role and state. Where GPUI/platform support is missing,
  record an implementation gap, not an exemption or a claim of accessibility.
  A tooltip is not proof of an accessible name or keyboard access.

## Existing design system: use what ships

Values below are baseline/default reference points, not a new set of constants.
Resolve tokens through the current theme and verify scaling at the call site.

| Dimension | Current implementation / intent |
| --- | --- |
| Color | Semantic `Theme` roles for canvas, surfaces, text, border, focus, action, selection, status, code and syntax across fourteen dark and light palettes. Accent and action are separate roles. See §Colour roles and theme compatibility. |
| Text | `TextSize`: 11, 12, 13, 14, 16px default reference, plus UI/editor preferences. `HeadlineSize` and `BufferLineHeight` provide additional scales. UI and monospace families serve different roles. |
| Spacing | `DynamicSpacing`: 0, 1, 2, 3, 4, 6, 8, 12, 16, 20, 24, 32, 40, 48 at default settings; density and UI scaling apply. |
| Radius | `Radius::px`: 4, 6, 8, 10, 14, 16px, and full, fixed (no user preference). Use component role tokens rather than assuming a radius from an enum name. |
| Controls | `ButtonSize` reference heights: 16, 18, 24, 28, 32px; `IconSize` is 16px (`Medium`) for every icon, with 14px (`XSmall`) for chevrons and compact buttons, 12px (`Indicator`) for status marks, 48px and custom. |
| Border and focus | `BORDER_WIDTH` is 1px for seams; frames are 1px too (`FRAME_WIDTH`). Keyboard focus is drawn: `focus_ring_outside` rings a full-size control 3px past a 1px gap, and `focus_ring_reserved` rings a row, tab, dense button or glass control with 2px inside its edge. Neither changes geometry, and a pointer press paints nothing. |
| Depth | Quiet structural surfaces; `ElevationIndex` gives floating surfaces and modals soft shadows. |
| Motion | `Motion`: hover 100ms in and 200ms out, 150ms interaction, 200ms layout, 260ms travel, 50ms instant for a press; reduced motion resolves centrally. Loops and chart cadences have separate contracts. |

The values above are resolved by their respective tokens; they do not all scale
in the same way. `TextSize::XSmall` resolves to 11px despite its stale 10px
comment. A palette never changes geometry, but user font size and spacing
density preferences can. Do not hardcode reference dimensions in
new components where a semantic token already exists.

### Normative scale and role mapping

All pixel values here are base values before user preferences, unless noted.

| Role | Contract |
| --- | --- |
| UI typography | Default 13px, reading 14px (messages, answers, composer), large 16px, small 12px, extra-small 11px; use `TextSize` and user-adjustable UI/editor sizes. Use the UI family for interface text and the monospace family for code; preserve platform fallback. |
| Transcript footer | Time and token metric always in view, on the message's own edge; actions after them. Older turns reveal actions with the row under the pointer (`footer_actions_on_hover` + `motion::follow`), the latest turn keeps them. A new footer action needs a keyboard or palette path before it can be hover-revealed. |
| Small figures | `ui::card::stat_tile`: label (Small, muted, sentence case) → value (tabular, Large/500) → optional muted detail. Used by the menu-bar spend tiles and Usage's Summary strip; the caller owns any frame or grid. The Usage KPI board keeps its own richer cells. |
| Group labels | One role: `ui::style::text::section_label` (`XSmall`, medium, `text_muted`, uppercase applied by the recipe) with `section_count` for its count. Never rebuild it from tokens; a description under it is `Small` muted. Collapsible group rows and menu sub-headers are not labels. Session details is the exception: all its text, headings included, is `Reading`, to match the messages beside it. |
| Headings and leading | Use `TextSize::Large` for page titles and `HeadlineSize` for modal headlines. Buffer line-height roles are 1.3 (`Standard`) and 1.618 (`Comfortable`); select per context and respect custom settings. Do not apply global tracking. |
| Density | `DynamicSpacing` resolves the listed 14-step scale at compact 80%, default 100%, and comfortable 120%, interpolating between anchors before UI font scaling. Use semantic gaps and insets consistently. |
| Corners | `Small` 4, `Compact` 6, `Medium` 8, `Large` 10, `Card` 14, `XLarge` 16, `Full` 9999px. Fixed: no preference, density or font size scales them. |
| Component corners | Compact/none buttons use `Compact` 6px; list entries use `Medium` 8px; a row inset in a menu, picker or dialog list uses `popover::entry_radius` (the menu's 16px less its border and the row's inset, 11px at default density), so its corners run concentric with the menu; default/medium/large buttons and inputs use `Large` 10px; cards and panels use `Card` 14px; menus, popovers, dialogs and the chat composer use `XLarge` 16px; badges are fully rounded. Resolve through component tokens. |
| Controls | Button heights are `None` 16, `Compact` 18, `Default` 24, `Medium` 28 and `Large` 32px before UI scaling. Controls sharing a row share one size: `Medium` in toolbars and panels, `Large` in Settings, forms and dialogs (`ButtonGroup::size` too). Match the icon to the button's `icon_size`; every full-size button draws the standard 16px icon. Visual size is not proof of usable hit area. |
| Edges and depth | Seams and frames are 1px, and `focus_ring` shows on keyboard focus only. Keep structural regions calm; floating surfaces combine frosted or opaque fills with a fine edge and a soft shadow, plus the 1px `inner_edge` highlight. |
| Ink states | In Orbit and Orbit Light, `surface_hover`, `surface_selected`, `surface_active` and the borders are translucent. Paint them over a surface, never alone, and flatten them (`surface.blend(state)`) before measuring contrast. |
| Motion | Hover 100ms in and 200ms out on a gentle curve; interaction 150ms, layout 200ms and travel 260ms, all decelerating; instant (50ms, linear) for a press. Hover, press, focus and selection do not use travel; a control changing size and meaning may. No bounce by default. Reduced motion resolves to the end state. |

### Colour roles and theme compatibility

A palette decides *what* a role resolves to; this section decides *which* role a
component may use. The roles exist on `Theme`; the fourteen palettes, their families
and their reference values are `DESIGN.md` §Colors.

| Need | Role | Contract |
| --- | --- | --- |
| Window canvas | `background` | The plane the work sits on; panels stand on `surface`, not on this. |
| Panel and chrome | `surface` | Sidebars, panes, title bar, composer. This is Orbit's secondary background. |
| Nested container | `surface_secondary` | A well inside a panel, not a substitute for one. |
| Card, chip, menu, popover, dialog | `surface_elevated` | The one raised plane. Reach it through `ElevationIndex` / `StyledExt`, which also supply the hairline and the layer's shadow. |
| Row and control states | `surface_hover`, `surface_active`, `surface_selected` | Pointer, pressed/open, open row. Choose a treatment, not a role: see §The State Contract in `DESIGN.md`. A faceless row or control reads them through `hover_wash()` / `pressed_wash()` / `selected_wash()`, which turn into ink washes on glass; a control with its own face (buttons, chips, segmented groups, fields) resolves it through `control_face()` / `control_inset()`, which turn into glass faces there too; a floating layer's builder scopes its theme with `Theme::for_floating()`. |
| Edges | `border`, `border_subtle`, `border_strong` | Region seam, quiet internal rule, floating-surface edge. |
| Ink | `text_primary`, `text_secondary`, `text_muted`, `text_disabled` | Emphasis comes from ink weight and size, never from hue. |
| Accent | `accent`, `accent_hover`, `accent_pressed`, `accent_fg`, `accent_text` | `accent_text` is the readable role for links, icons, keywords and mentions; `accent` is a fill, and never an automatic primary-button fill. |
| Primary action | `action`, `action_hover`, `action_pressed`, `action_fg` | A palette may key this to its accent or to a neutral step; the separation is what lets an identity keep its buttons. |
| Categorical data | `Theme::data_color(slot)` | Twelve vivid, saturated model-identity slots, then repeats; adjacent slots step around a curated wheel, with brighter dark-theme and darker light-theme variants, independent of the UI accent. Content color, not action/status. Usage bars, swatches and model readouts share the slot, labels stay neutral and brand marks faithful. Resolve at paint time. Full-strength colors hold ≥4.5:1 on canvas/raised surfaces and ≥3:1 on row washes in every palette. |
| Status | `success`, `warning`, `error`, `error_hover`, `error_fg`, `info` | `error` is the danger role. Status reinforces a label that already reads; it is never the only signal. |
| Focus | `focus_ring` | Painted by `focus_ring_outside` or `focus_ring_reserved` on keyboard focus only, at 2px or more (WCAG 2.4.11) and ≥3:1 on canvas and raised surfaces (1.4.11). A new focusable control that skips both makes focus move invisibly. |
| Text selection | `selection`, `selection_fg` | A text wash (transcript, editor, terminal), not a surface. |
| Translucency | `overlay`, `overlay_strong` | Ink at low alpha for controls floating over the wallpaper; never a slab over a panel. |

Names from other design systems are not new tokens: `background_secondary` is
`surface`, `border_focused` is `focus_ring`, `danger` is `error`, and
`accent_muted` is `accent_text` or a named accent wash strength. Adding a second
field for an existing meaning splits the palette and is not done.

**The Palette Rule.** A component names a role or picks a shared treatment; it
never paints a literal colour and never re-derives one with an ad-hoc opacity.
`scripts/check_states.py` fails the build when a call site names a state colour.

**The Identity Rule.** Every role must hold in all fourteen palettes, dark and
light, with each palette's own accent and its own surface ramp. Do not introduce
a universal dark palette and do not normalise a palette toward the reference one.
Content that owns its colours is the exception: terminal ANSI, syntax roles,
categorical data, file-type brand marks and diff washes.

**The Instant-Switch Rule.** A palette change replaces the `Theme` global and
every surface repaints from it; no widget caches a colour at construction, and a
child entity must be notified rather than rebuilt. `app/theme_switch_tests.rs`
is the guard.

**The Contrast Rule.** The floors are asserted per palette in `theme.rs`, not
assumed from the reference one: body ink ≥7:1 on the canvas, secondary ink ≥4:1,
muted ink ≥4.5:1 on the canvas and on every row wash it lands on, accent-as-text
≥4.5:1, every primary and error fill ≥4.5:1 against its foreground, focus ring
≥3:1 on canvas and raised surfaces, hairlines ≥1.15:1, status ≥3:1 as
reinforcement, and each palette's surface ramp monotonic. A new role, a new
palette or an adjusted hue extends these tests; it does not ship past them.

**The Visible Step Rule.** A step the eye cannot see is not a state. Each
consecutive ramp step — `surface_elevated` → `surface_hover` →
`surface_active` — holds 1.045:1 against the one below in every palette, and
`surface_hover` never equals `surface_selected`. When you deepen a step, re-check
the muted ink that is read on top of it. In every palette `border_subtle` holds
1.06:1 off `surface_elevated` (lighter on dark, darker on light) and stays quieter
than `border`, so internal rules on raised planes never vanish. A card
(`surface_secondary` on `background`: settings boards, Usage/Git cards, tool
cards, the composer) holds 1.05:1 off the page *as drawn* — the frosted
composite in dark palettes — and stays below `surface_elevated`; light palettes
part cards with their hairline instead.

**The Geometry Rule.** A palette never changes geometry. A role change may not
move a border, a radius, a size or a line height; only the user's font size
and spacing density preferences do.

## Component and interaction contract

For each interactive component, account for rest, hover, press, selected, focus,
disabled, loading and error when relevant. Use shared interaction/state helpers;
do not invent per-surface colors or duplicate controls when an existing primitive
fits. Keep text and icons legible against each actual state and palette.

- Keep selection and hover distinguishable; restore focus on dismissal. Focus
  paints `focus_ring` through `focus_ring_outside` (full-size controls) or
  `focus_ring_reserved` (rows, tabs, dense buttons, glass). Disabled is the same control at
  64% (`DISABLED_DIM`) and inert.
- Make icon-only controls identifiable to keyboard and assistive technology;
  expose shortcut hints when useful, but never rely on hover-only tooltips.
- Keep long paths, branch names, errors and localized text inspectable through a
  bounded, keyboard-accessible surface; test small windows and large UI scaling.
- Show loading where work happens without unnecessary layout shifts. Give errors
  context and an actionable next step; show the real state rather than a fake
  progress value. Empty states should offer an action when one is meaningful.
- For streaming, tool calls and approvals, communicate activity and permission
  scope without blocking input unnecessarily. Keep destructive actions explicit.
- Design pointer targets for desktop precision while avoiding tiny or overlapping
  hit regions. Test at the 720×640 minimum window, maximum UI size and applicable
  density settings; scroll or collapse content rather than clipping essential UI.
- Every component contract specifies anatomy, variants, states, keyboard and
  pointer behavior, focus, accessibility semantics, motion and data; include
  loading, empty, error, clipping and long-content behavior where applicable.
- Use stable numeric alignment, preferably right-aligned with tabular figures
  when supported by the actual font and renderer. Verify support; record gaps.
- Do not claim a control is accessible without testing the path.

**Status:** the tokens and shared helpers exist. The shared switch is a tab
stop and flips with Space or Enter (its track paints the focus ring). Shared
components expose a role, name and state to screen readers: name an icon-only
control with `.tip(…)`, pass a switch or dialog its name, and announce a change
the reader cannot see with `ui::a11y::announcer`. Run
`python3 scripts/check_a11y.py`, and check a new surface with
`broken_controls()` in `app/a11y_tests.rs`. Treat complete keyboard flows as a
requirement to implement and test, not as a shipped feature. In Explorer, an open file row uses
`surface_selected`, an unselected keyboard-cursor row uses `overlay`, and a
rename row uses `surface_active`. The tree's rows track focus without
  `focus_ring_reserved`; add it when the tree gains row-level keyboard focus.

## Component index

The following contracts apply to new work. Helper references are implementation
entry points, not claims that every current surface already uses them. Search
existing components before creating a new primitive.

| Component | Guidance and implementation starting point |
| --- | --- |
| Buttons and icon buttons | `ButtonVariant` names six meanings: Primary for the main action, Secondary for an alternative, Tertiary for a quiet filled one, Ghost for toolbars, Destructive for the confirming press, QuietDestructive for the button that opens the question. Use `ButtonSize` and `button::radius`; dense sizes already carry a 24px pointer target, so never add a margin or size after them. |
| Cards and boards | Use a flat section or list when a card adds no meaningful grouping. Use `panel::RADIUS` for grouped surfaces; reserve elevated roles and shadows for genuine floating surfaces. The `composer_shadow` contact treatment belongs to the chat composer and the Git commit box that mirrors it; it is not a general card treatment, so usage-board cards stay flat and a notice floating over a pane takes `elevation_2`. Avoid nested cards and repeated decorative boxes. |
| Pickers, selects and badges | `ChipStyle::Picker` opens a menu in a toolbar, `ChipStyle::Select` holds a value in settings and filters; call `placeholder(true)` while nothing is chosen. `Badge` is informational: give it a `Tone` and a word, never colour alone. Handle long labels and provide a tooltip for truncated ones. |
| Sidebar and side panels | Preserve stable navigation, selected versus focused states, resizable bounds and focus on open/close. Support direct manipulation and a keyboard route for important pane actions; do not assume a pane steals focus. |
| Shell zones | Place a new surface by the question it answers (`DESIGN.md` §Zones): left = where work is and what needs the reader; centre = the current task; right = one context-dock slot describing the selection, shared by Explorer, Review, Subagents and details; bottom = process output, under the chat and any dock. A surface that answers none is a page, popover or dialog. Never add a second simultaneous right dock. Widths come from `app/window_fit.rs` (§Yield Order): never test the window's width yourself, and never save what a step did. |
| Dropdowns, pickers and context menus | Anchor dropdowns and pickers to their trigger; pointer-invoked context menus may anchor to the pointer and need a keyboard equivalent. Stay within the viewport, support keyboard navigation and dismissal, and restore focus. Positioning and row helpers do not provide the full interaction contract: callers must implement and test bounds, keyboard behavior, dismissal and focus restoration. Window-space popovers do not snap automatically. Test long labels and large UI scaling. |
| Tabs | `ui/tab.rs`. `Tab` is the one pill, used by the viewer, Git, the docks and the terminal, in a `tab_strip`. |
| Inputs and composer | Build a form field with `FormRow` and `TextField` (label above, help or error below, `.invalid(…)` when a value is turned down); a hand-laid `input_field_frame` also needs `focus_edge`. Use `input::RADIUS` / fixed `input::composer_radius` and existing input behavior. The chat composer uses contrast-adjusted floating glass where supported and an opaque fallback otherwise. Hero wallpaper is behind the composer only on the new-task page. Preserve native text editing, paste, selection, accessible labels, visible focus and nearby validation. A suggested next message is ghost text in the empty composer with a Tab keycap (`composer_field`), never chips around it. The composer is an input card (`composer_card`) on a frame (`composer_frame`) whose foot is the context row (`status_bar`). Keep access and workflow controls visible; when space is tight they show icons alone. Keep the composer distinct from the transcript without making it a decorative card. |
| Transcript edge | Above the composer, the existing 3rem bottom settle appears only while scrolled away from the live edge. With wallpaper glass, smoothly blend sharp into frosted backdrop from top to bottom over the original unclipped bounds; add no palette wash or black dimming. Use one Gaussian pass, not stacked strips or blur animation. Without glass or renderer support, retain the composited-page fade. Let the jump button supply its own contrast; the composer follows its glass contract. |
| File names in chat | A project file has no underline and keeps its own ink; underlines are for web links. In running text it is a code chip with the hand cursor. Elsewhere `file_link` gives its row, or its name when the row does something else, the hover wash. Link only a file `TextSelection::file_link` finds. A click opens Orbit's viewer, never the system's app. |
| Drawers | `Drawer` in `drawer_layer` with `drawer_enter` (`ui/drawer.rs`), for a form about something on the page; a decision is a dialog. Keep typed work when the page is clicked. Used by the MCP editor. |
| Settings pages | `DESIGN.md` §Settings pages. Build with `settings_section_desc` and `ui::row::setting_row`; title a group with `group_title`, a list pane with `pane_title`, and draw a second card with `settings_pane`. A page's own search field is `page_search_field`; `search_field` heads menus and rails. |
| Data colors | `Theme::data_color(slot)`, always beside a name. Unnamed series and single-series charts are neutral ink. |
| New-task page | The same composer in the middle of the page, not a second template: the chat column with an empty transcript, centered by flex weights (`new_task::settle`) at `new_task::COMPOSER_MAX_W` and narrowing with the window. Its context row adds a project picker ahead of branch and Work in; the quota is in the top bar only. The location control names the project at its main checkout and the worktree inside a linked worktree; its picker retains the Local row. Menus open downward there while the window is tall enough, and upward otherwise. No headline, mark or card above it. The composer's edges stay steady while its input is focused. The empty page leaves out the context meter until real usage exists. The first send docks the composer into the session layout on one `Travel` clock; Reduce Motion paints the session frame at once. |
| Dialogs | Identify the task and affected object; keep actions in a predictable footer. Trap focus while modal and restore it on close. Escape and scrim clicks cancel dismissible dialogs; a mandatory or in-progress dialog may prevent dismissal when interruption would be unsafe, while explaining the state and any available action. Make destructive consequences explicit. Verify the actual focus and keyboard implementation. | `ConfirmPrompt` (`ui/confirm.rs`) is the one confirmation card — an optional mark beside the question and its consequence, the affected object in an optional target block, and the shared footer band with Cancel and a solid `ButtonVariant::Destructive` button; Cancel is focused on open; a surface builds one instead of swapping a row or menu into a confirm state.
| Rows, tables and lists | Use shared list metrics and interaction states; keep hover, selection and focus distinct, metadata readable, and dense content inspectable. Use stable alignment and keyboard-accessible disclosure for truncated values. Picker rows sit `picker::row_gap` apart and only the highlight fills one — the row in force is said by its check, Medium weight and brighter ink, never by a second filled slab. A two-line row stacks its title and caption on `picker::STACK_LEADING` (`Standard`, 1.3×) through `picker::stack_line_height`, never the `Comfortable` leading a one-line row is centred in, and adds no margin between them; its trailing note, badge, count or check goes in `picker_title_slot`, on the title's line. Leading marks in one list are one icon family (stroke glyphs); a logo stays on its chip. In a dense list, status words take the quiet `experimental_tag`, not the warning badge. |
| Toggles, tooltips and feedback | Inspect `ui/switch.rs`, `empty_state` and `error_state` in `app/helpers.rs`, and `ui/tooltip.rs`. `switch` provides the visual, pointer and keyboard behavior (Tab focus, Space/Enter, `focus_ring_outside`), not an accessible name; supply or record that separately. Give switches clear state, avoid hover-only essential information, and place actionable errors near their cause. Use loading feedback without unnecessary layout shifts. |

## Icon policy

- Orbit's UI icons are primarily embedded **Hugeicons Stroke Rounded SVGs
  (1.5px stroke)** in `crates/orbit-pi/assets/icons/`, alongside Tabler outlines
  (both MIT). Preserve the custom New Session and Send/Stop glyphs.
  The directory's `LICENSE.md` also
  identifies `zsh.svg`, `bash.svg` and `fish.svg` as Simple Icons (CC0).
  Check each asset's provenance, license and attribution requirements rather than
  assuming one license covers the directory. `crates/orbit-pi/src/assets.rs`
  embeds assets and `app/helpers.rs::icon` renders tinted SVGs. Search the
  existing set first.
- File glyphs use a bundled Nerd Fonts symbols face; provider and tool assets
  live in icon subdirectories. Keep brand marks faithful instead of forcing them
  into the generic UI icon style.
- Prefer a consistent 1.5px round-cap stroke weight, optical alignment and
  semantic theme colors. Use `IconSize` or `ButtonSize::icon_size` rather than
  choosing an unrelated size; validate legibility at actual rendered sizes.
- One meaning, one icon: an action or state wears the same glyph in its button,
  menu, page and palette row. Failed is `circle-x`; stopped is `stop`.
- Icon-only actions require an accessible name and keyboard behavior; record
  unsupported semantics as a gap. A tooltip alone is insufficient. Do not use
  color alone to convey state.
- If an existing asset cannot communicate the action, search the same icon family
  first, check its license and attribution, and follow the embedded asset workflow.
  Do not introduce a new pack or install a tool solely for one icon without a
  clear reason and approval. If another family is needed, assess visual and
  licensing consistency before proposing it.

## Component motion guide

Use these motion contracts for new work. Implementation entry points are
`crates/orbit-pi/src/motion/` and `app/helpers.rs`; not every existing control
has adopted each treatment.

| Interaction | Starting point |
| --- | --- |
| Hover, press and focus | A control that already carries its resting look takes `.lift(&theme, Lift::…)`, then `.pressed_state(&theme, PressedRamp::…)` or `.pressed()`; one whose two ends you name takes `motion::hover` / `motion::fade` with a stable, unique name. Menu rows add `.cursor(highlighted, fill)`, which fades for the pointer and lands at once for an arrow key. A child that answers its row's hover takes `motion::follow_group`. Never gpui's own `.hover(…)`, `.active(…)` or `.group_hover(…)`, which swap on one frame (`scripts/check_hovers.py`). Retarget from the painted value and never delay the action. |
| Selection | `motion::control` or `NavigationItem` on `Motion::Interaction`. |
| Disclosure and switch | Existing disclosure and switch helpers; keep layout and indicator state consistent. Content opened in the transcript takes its final height at once and fades through `fold_arrival`, which plays only for the reader's own toggle; never animate its height. |
| Menu, popover and dialog | `anchored_popover` and `row_menu` apply entrance motion; a menu that sets its own `top`/`left` puts them on a wrapper, since the entrance owns those of the element it moves. `anchored_hover_card` is for hover cards only. `modal_card` supplies the frame, not animation. See `dialog.rs` for composing the card with `motion::enter`. Preserve the spatial relationship to the trigger. |
| New-task composer dock | One `Motion::Travel`: the gap under the composer closes, the column widens to the session's, the project picker folds away and the transcript's ink fades in, all from `new_task::settle`. Its cubic ease-out softens the long slide; the clock starts on the first visible chat frame. A resumed session never replays it. |
| Send control | The idle send button grows from a disabled square into a labelled action when the draft becomes sendable, and reverses from its current width if cleared. Width and label share `Motion::Travel`; the action responds immediately and Reduce Motion resolves the final shape. During a run, Stop and the explicit queue/steer lanes retain their existing behavior. |
| Tooltips and notice actions | A tooltip fades in on `Motion::Interaction` without travel; persistent notice buttons use the shared retargetable hover fade. Actions remain immediate, and Reduce Motion shows the final appearance. |
| Side-panel resize/open/close | Existing layout motion or retargetable spring where appropriate; track direct manipulation promptly and avoid overshoot. |
| Spinner and live progress | Existing loop helpers and cadence; retain a static state indicator under reduced motion. |
| Charts | Use the separate `theme::tokens::chart` cadence, not chart durations for control feedback. |

Apply reduced-motion behavior, maintain interruptibility, and test state changes
and focus even when animation is disabled. Check actual helper adoption rather
than assuming that a documented transition is present on every surface.

## Type, geometry and scale: proposals to evaluate

Orbit already has scales; missing work is primarily **semantic coverage and
verification**, not automatically more sizes. The following are proposals, not
shipped tokens or instructions to add abstractions prematurely:

1. **Typography roles:** inventory title, body, metadata, transcript, code,
   numeric and error styles as size + weight + line-height + font + truncation.
   Define shared role recipes only where real usage differs or repeats; verify
   line height, long translations, large text, fallback fonts and tabular numbers
   where GPUI/font support is confirmed. Avoid a global tracking adjustment.
2. **Radius roles:** map actual control, input, menu, panel, dialog and composer
   uses to resolved tokens. Keep documentation
   aligned with `Radius::px`. No new radius is justified solely to match Apple
   or Linear.
3. **Spacing and hit targets:** document semantic inset/gap roles and practical
   minimum hit areas from actual interactions. Test compact and comfortable
   density, large fonts, small windows and nested controls before adopting values.
4. **Icons and elevation:** inventory the large 16→48px icon gap and whether
   intermediate sizes recur; catalog overlay stacking, borders and shadows. Add
   a named step only if multiple real surfaces need it.
5. **States and a11y:** verify focus visibility, native accessibility names,
   contrast across actual surface/state pairs, and complete keyboard flows.
   Existing palette tests are useful but are not proof of full accessibility.
6. **Developer experience:** document discoverable component examples and state
   contracts alongside the code; use existing theme/test helpers and automated
   checks. Add screenshot or interaction coverage where tooling supports it;
   don't claim a visual or platform check that was not run.

## Frosted materials

Opaque chrome is the default. Floating and inspector surfaces use a common
frosted material, and wallpaper can extend the treatment to pages. The `floating`
material: in dark palettes, layers built on `elevation_2` / `elevation_3` frost
the workbench behind them even with no wallpaper (`Theme::floating_glass_sigma`,
`FLOATING_GLASS_BLUR`, and a per-palette tint from `floating_glass_alpha`: the
lowest alpha above `FLOATING_GLASS_MIN_ALPHA` that keeps primary, secondary,
and muted text at 4.5:1 or better over
black and white backdrops). Light palettes, unsupported renderers and the OS Reduce
Transparency / Increase Contrast preferences keep the opaque card. Do not give a
floating surface its own blur value or override its fill after the elevation
helper; structural panes (sidebar, top bar) stay wallpaper-only. The composer
uses the same contrast-controlled floating frost in dark palettes, with the
wallpaper setting and accessibility fallbacks respected.

Above the composer, each active surface gets a **full-width overlapping card**
(`SurfaceExt::composer_layer`). Align both sides with the input and use
`input::composer_radius` for the top corners and the overlap. Reserve that
depth as empty bottom padding with a matching negative margin. Keep all
controls above the overlap. The queue groups its messages on one card.
Place questions and approval requests closer to the editor than the queue.
Runtime errors and above-editor widgets share the stack. Below-editor
widgets and non-inline dialogs remain independent floating cards.
Cards and chips *inside* the frosted composer
(the quote cards and the attachment tray's file chips) never add a blur of their own: they paint their face from the composer's
floating-scoped theme (`for_composer(..).for_floating()`), so `control_face`
resolves to an ink wash on the glass instead of an opaque slab. The toolbar
row (`composer_row`: add, access, workflow, model, thinking and send controls)
takes the same theme, so its hover and open washes are ink on the glass; the
pickers those controls open keep the app theme, being layers of their own.

**Inspector glass** (approved 2026-11-20) is the material of the surfaces a
developer reads a run through: the transcript's cards (open or failed tool
calls, delegations, questions, summaries), the reader's sent-message bubble
(tinted from `surface_elevated`, no outline), and the right-dock cards (session
details, Review, Explorer). Inside an expanded activity group, a thought and a
settled tool call are **flat rows** on the group's rail (approved 2026-11-21):
no fill, a bare `IconSize::Medium` glyph in muted ink (no tinted tile), a Medium
`text_secondary` label, one `ButtonSize::Medium` row height, and no per-row
success check — only the running spinner and the failure mark. Every tool call,
command cards and delegation rows included, ends with optional controls, then its
state, then its caret (`activity_end_mark`), on one column at the row's end: the
text takes the free space, never the marks. A tool row
becomes an inspector card when its detail opens or it fails; the flat row keeps
a transparent 1px edge so that change moves nothing. The group's folded summary
is a `ChipStyle::Picker` text control in muted ink with a trailing `›`
disclosure chevron (no frame, no open fill); its only leading glyph is a state —
the spinner while live, the failure mark once a call failed — never one icon
per work kind. A command row's one-line preview drops a `cd <workspace> &&`
prelude and leading `export NAME=…` clauses (`command_preview`); a `cd`
elsewhere stays, and the open detail always shows the full command — once: an
open command card drops the header's preview, and its command block has no
label (the `$` names it) and floats its copy control in the corner. Command
output does not wrap: each line is one row that scrolls sideways (a plain
wheel still scrolls the transcript), and a leading `path:line:` location takes
the comment ink (`location_prefix_len`). The folded
preview is one `text_secondary` ink in the code face: syntax color belongs to
the open detail only. A file path inside the workspace reads from its root
(`workspace_relative_path`). An open text `read` is bare code (`read_listing`): no
Arguments or Output label, the file's syntax from its extension, a muted
line-number gutter from the read's offset, the indentation its lines share
trimmed (Copy keeps it), and one copy control floated in the code's corner.
pi's model-facing continuation note is not code: a partial read's header
says `lines 900–1029 of 1412` instead. The group summary says a failure in words too
("· 1 failed"), not only with its mark. A thought row is open while it streams
and folds once settled, its header then carrying the first sentence in muted
ink; only a live thought shows its elapsed time, and its caret follows the
shared `disclosure_chevron` reading (`›` folded, `⌄` open); the reader's own toggle wins either way. All
three disclosures — the summary line, a tool row with detail, a thought row —
are keyboard stops through `ActivityToggleKeys`: Tab reaches them, Enter or
Space folds them (the disclosure button paints the focus ring), and a pointer click leaves
keyboard focus where it was. A tool row with
no detail is not a stop. Native accessible names remain a GPUI gap. It frosts under the *floating* rule — over a wallpaper the
wallpaper contract decides; with none, dark palettes on a renderer with a
backdrop pass frost, and light palettes, Reduce Transparency and Increase
Contrast keep the opaque card. Build it only through the shared helpers:
`SurfaceExt::inspector_card` for a transcript card (a Markdown code block or
Mermaid diagram takes it through `code_block_surface`, on the transcript
card tint (`frosted_transcript_fill`, the same glass as the cards around it),
and keeps its opaque `code_bg` hairline card where glass is off; a Markdown table takes it through `table_surface`, on the
transcript card tint, and keeps its clear hairline card where glass is off,
its header wash rounded to `inspector_inner_radius`; fill otherwise from
`frosted_transcript_fill` → `Theme::inspector_fill`), `SurfaceExt::dock_card`
for a dock frame with its root on `Theme::dock_canvas`, and
`Theme::inspector_well` for a text well inside a card (a tool call's command
and output) — a well sits at its own contrast floor, never a second faint layer
of glass. A transcript inspector card draws **no outline** (approved
2026-11-20): its tint and frost carry the shape, and an opaque card keeps the
`overlay` plate; its 1px border stays, transparent, because that channel
carries the blur request and keeps both cases the same size. Dividers *inside*
a card (header / detail) and the dock frames keep their hairlines. The
material's polish is fixed: no edge highlight (the top-edge sheen was removed
2026-11-20 — it read as a stray, differently coloured border); an open card (a tool
call or a delegation showing its detail) takes `SurfaceExt::inspector_lift` —
`ElevationIndex::ElevatedSurface`'s contact shadow — only while it frosts; and
a child that reaches the card's edge (header wash, error strip, detail plane)
rounds to `inspector_inner_radius`, the card's radius less its 1px border, so
the corners run concentric. No per-component blur value, no edge highlight, no shadow on an opaque card, and
no glass on inputs or structural chrome. The renderer cost is one
backdrop pass per visible card (the transcript is virtualized); measure frame
time on device before widening it further.

Pages and docks are glass over a **full-window** wallpaper (approved
2026-11-18). They sit in **one card** (D31, 2026-12-16): the workspace — top
bar, chat or page, docked terminal, right dock — is a single rounded card
(`panel::RADIUS`, 14px) inset 8px from the window's top, right and bottom
edges and 8px to the right of the sidebar. The sidebar is not a box: no
corner, no hairline against the card, no surface of its own (over a wallpaper
the window root dims the picture once, gutter included, and the sidebar only
frosts it), and its resize handle rides the gap with
its seam on the card's left outline, invisible until hovered. The rail sits on `background`; the card
stands on `surface` with a 1px `hairline` outline.

**Quiet chrome (D32, 2026-12-18).** Space separates first; a line or a fill is
earned. Draw one cue per boundary — no rule under a search head, a section
label or the composer's context row. Seams use `hairline` (the strong wash at
`SEAM_SHARE` 0.78 on opaque palettes) and internal dividers `hairline_subtle`;
never add a third strength. A board's outline and the rules between its rows
are internal: `hairline_subtle`. Navigation and creation rows are ghost
controls with no resting fill or frame, and their glyphs are bare. Key caps take
`overlay`; a row that names its own shortcut uses plain `shortcut_text`. A picker
opened from a labelled chip gets no title; its rows are Normal weight, Medium
only for the place in force and the highlight. Reach for a filled
control at rest only for a primary action or a selected state.
Inside the card the panes stay separated by one hairline on the side where a
pane meets its neighbour (`PaneEdge::Top` for a page or the terminal strip,
`PaneEdge::Leading` for a right dock), so opening or closing a pane moves a
hairline, never the outline. The top bar spans the card's top edge and paints nothing, so the card rounds
its own top corners. Each bottom corner belongs to whichever pane touches it —
the right dock owns the bottom-right while it is open, the docked terminal the
bottom-left (and the bottom-right with no dock beside it), the chat or page
whatever is left — and that pane rounds every full-bleed background it paints
there with `SurfaceExt::round_card_corners` and keeps content clear of the
curve (`inspector_inner_radius`: a rectangle clip does not follow a corner). Frame a
page or dock with `SurfaceExt::page_card`, paint the page
root with `Theme::page_canvas`, raised surfaces inside it with
`Theme::page_fill`, and give a sticky band over scrolling rows
`page_sticky_frost`. The frame sits on the main column, which has already
tinted the picture, so under page glass it tops up to its contrast floor
through `Theme::on_page_glass_fill` (the composer's rule) instead of painting a
second full tint (2026-11-30). The docked terminal is a strip across the
chat column, framed with `dock_card` and `PaneEdge::Top`, its shell plane clear
under glass (`dock_glass` docked, `page_glass` expanded) and `code_bg`
otherwise. Do not nest another blur inside a page beyond the shared
`card_surface` boards. Settings groups and shared Usage boards use floating
glass on a bare dark page, with `Theme::for_page` excluding hero-only wallpaper.
They retain the wallpaper setting and opaque accessibility fallback. Keep the
underlying page opaque without full-window wallpaper, and avoid introducing
extra nested blur layers inside a board.

A possible **experimental** material system could have semantic roles such as
`opaque`, `floating` and `overlay`, not arbitrary per-component blur values.
Start with one small floating surface such as a popover; keep transcript, code,
inputs and structural workbench chrome reliably readable. A translucent fill,
pre-blurred wallpaper, transparent titlebar and true live backdrop blur are
**different techniques**: do not call one another or claim GPUI 0.2.2 or a
platform supports live blur without checking the actual API and implementation.

Before proposing implementation, establish:

- Platform and renderer capability, clipping, layering and hit testing; a solid
  semantic surface fallback on unsupported platforms or when transparency is
  reduced. Detect OS preferences only where the platform integration supports it.
- Measured text, icon, border and focus contrast over light, dark, busy and
  moving backgrounds; if contrast cannot be guaranteed, use opaque fill.
- No stacked translucent text surfaces; restrained separation and shadows;
  reduced motion and increased-contrast behavior; no blur animation by default.
- Real-device before/after frame-time, GPU and memory measurements during scroll,
  resize and overlays. No visual material justifies degrading long-session work.

Apple-inspired interaction is useful independently of glass: immediate feedback,
reversible interactions, spatially anchored overlays and direct manipulation.
Use Orbit's existing motion language; do not introduce bouncy springs by default.

## Verification and handoff

For changes, run focused tests and applicable repository checks; exercise the
feature with keyboard and pointer, relevant palettes, density, text sizes, window
sizes and reduced motion. Check OS accessibility settings and assistive technology
on available platforms; document what could not be tested. For visual/material
changes, inspect the actual app where possible and record performance evidence
when rendering cost may change. GPUI 0.2.2 has no `gpui::bench` harness and
headless test-window draws do not measure rendering; use in-app frame sampling or
a same-machine release A/B for rendering, and compare against recorded baselines.
The `gpui-bench` skill is optional further guidance.

Colour and theme work has its own commands: `cargo test -p orbit-pi --bin
orbit-pi theme` covers the palette, contrast, surface-ramp and interaction-state
contracts; `scripts/check_states.py`, `check_motion.py`, `check_hovers.py` and
`check_keyboard.py` enforce the call-site rules that a palette cannot express. Re-run them after any
role, palette or component-treatment change. A palette is not "tested" by
opening it once: check a light palette, a dark palette, one with a non-blue
accent, and Operational against the same screen.

In reviews and handoffs distinguish **shipped**, **verified**, **unverified** and
**proposed**. Cite the relevant files, describe user impact and recommend the
smallest change that solves it. Never imply a skill document implements features.

## Inspiration

Linear's restraint and information hierarchy are useful inspiration, not a token
specification: its web-specific rules and sampled values are not Orbit defaults.
Apple's principles of clarity, agency, responsiveness and adaptable materials
inform native craft; neither Apple's appearance nor its web/CSS examples should
be copied without adapting them to Orbit and GPUI.
