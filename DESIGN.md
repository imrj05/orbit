---
name: Orbit Pi
description: Native GPUI workbench for the pi coding agent — quiet chrome, dense data, GPU-drawn.
colors:
  # Reference palette: Orbit Azure (dark). Every role below exists on `Theme`;
  # the values are this palette's, not every palette's. The default palettes are
  # Orbit and Orbit Light, listed under *The default pair*.
  canvas: "#161719"
  sidebar: "#1B1C1F"
  surface-secondary: "#1F2023"
  raised: "#242528"
  hover: "#2A2B2F"
  active: "#323438"
  selection: "#303C4F"
  surface-selected: "#2E3034"
  selection-foreground: "#E6E7EA"
  ink: "#E6E7EA"
  ink-secondary: "#B4B6BB"
  ink-tertiary: "#9A9DA5"
  ink-disabled: "#5D6067"
  hairline: "#2C2E32"
  hairline-subtle: "#2B2C30"
  border-strong: "rgba(230,231,234,0.14)"
  overlay: "rgba(230,231,234,0.05)"
  overlay-strong: "rgba(230,231,234,0.09)"
  accent: "#2F64CF"
  accent-hover: "#3A6ED8"
  accent-pressed: "#2858B8"
  accent-foreground: "#FFFFFF"
  accent-text: "#7EA6F2"
  action: "#2F64CF"
  action-hover: "#3A6ED8"
  action-pressed: "#2858B8"
  action-foreground: "#FFFFFF"
  focus-ring: "#7EA6F2"
  success: "#5DB08C"
  danger: "#E0787C"
  caution: "#D9AE66"
  info: "#8AA8C9"
  code-bg: "#131416"
  code-text: "#E6E7EA"
  inline-code-bg: "rgba(47,100,207,0.10)"
  toggle-knob: "#E6E7EA"
  shadow-contact: "rgba(0,0,0,0.32)"
  syntax-string: "#5DB08C"
  syntax-number: "#D9AE66"
  syntax-function: "#E6E7EA"
  syntax-type: "#E6E7EA"
  syntax-comment: "#9A9DA5"
  syntax-literal: "#7EA6F2"
  syntax-meta: "#E0787C"
  syntax-operator: "#8F929A"
  canvas-light: "#F5F5F5"
  sidebar-light: "#FFFFFF"
  surface-secondary-light: "#F8F8F8"
  raised-light: "#F0F0F0"
  hover-light: "#EBEBEB"
  active-light: "#E2E2E2"
  selection-light: "#DBE4F7"
  surface-selected-light: "#E6E6E6"
  selection-foreground-light: "#171717"
  ink-light: "#171717"
  ink-secondary-light: "#525252"
  ink-tertiary-light: "#646464"
  ink-disabled-light: "#A3A3A3"
  hairline-light: "#E5E5E5"
  hairline-subtle-light: "#E8E8E8"
  accent-light: "#286CF0"
  accent-text-light: "#1F5DD8"
  action-light: "#286CF0"
  action-hover-light: "#1F5DD8"
  action-pressed-light: "#194BB5"
  focus-ring-light: "#286CF0"
  code-bg-light: "#EEEEEE"
  code-text-light: "#171717"
typography:
  title:
    fontFamily: "Inter, system-ui, sans-serif"
    fontSize: "15px"
    fontWeight: 500
    lineHeight: "20px"
  body:
    fontFamily: "Inter, system-ui, sans-serif"
    fontSize: "13px"
    lineHeight: "20px"
  label:
    fontFamily: "Inter, system-ui, sans-serif"
    fontSize: "11px"
    fontWeight: 500
    letterSpacing: "0.02em"
  number:
    fontFamily: "Inter, system-ui, sans-serif"
    fontSize: "20px"
    fontWeight: 500
    lineHeight: "24px"
  mono:
    fontFamily: ".ZedMono, Lilex, ui-monospace, monospace"
    fontSize: "13px"
    lineHeight: "20px"
# Radius values are fixed; no user preference changes them.
rounded:
  sm: "4px"
  compact: "6px"
  md: "8px"
  lg: "10px"
  card: "14px"
  xl: "16px"
  full: "9999px"
spacing:
  hair: "1px"
  xxs: "2px"
  xs: "4px"
  sm: "8px"
  md: "12px"
  lg: "16px"
  xl: "20px"
  xxl: "24px"
  xxxl: "32px"
motion:
  instant: "50ms"
  interaction: "150ms"
  layout: "200ms"
  easing: "ease-out-quint"
interaction:
  hover-fill: "{colors.hover}"
  pressed-fill: "{colors.active}"
  selected-fill: "{colors.selection}"
  focus-ring: "{colors.focus-ring}"
  disabled-fill: "{colors.overlay}"
  disabled-ink: "{colors.ink-disabled}"
components:
  nav-row:
    backgroundColor: "{colors.canvas}"
    textColor: "{colors.ink-secondary}"
    rounded: "{rounded.md}"
    height: "28px"
    padding: "0 10px"
  nav-row-hover:
    backgroundColor: "{colors.hover}"
    textColor: "{colors.ink}"
  nav-row-active:
    backgroundColor: "{colors.surface-selected}"
    textColor: "{colors.ink}"
  primary-button:
    backgroundColor: "{colors.action}"
    textColor: "{colors.action-foreground}"
    rounded: "{rounded.lg}"
    height: "32px"
    padding: "0 10px"
  accent-button:
    backgroundColor: "{colors.accent}"
    textColor: "{colors.accent-foreground}"
    rounded: "{rounded.lg}"
    height: "32px"
    padding: "0 10px"
  chip:
    backgroundColor: "{colors.raised}"
    textColor: "{colors.ink}"
    rounded: "{rounded.lg}"
    height: "28px"
    padding: "0 8px"
  metric-board:
    backgroundColor: "{colors.raised}"
    textColor: "{colors.ink}"
    rounded: "{rounded.xl}"
    padding: "0"
  composer:
    backgroundColor: "{colors.sidebar}"
    textColor: "{colors.ink}"
    rounded: "{rounded.lg}"
    padding: "8px 12px"
---

# Design System: Orbit Pi

## Source of truth

The Orbit design skill (`.agents/skills/orbit-design/SKILL.md`) defines the
shared non-color component grammar and scales for new app work. This document
records the theme families, palette and background behavior, and their application
in the workbench. The Rust theme implementation and tests determine what ships;
when a design rule changes, update the skill, this document, and the applicable
implementation together. The frontmatter colors above are an Orbit Azure reference,
not universal colors for every theme.

## Overview

**Creative North Star: "The Instrument Panel"**

Orbit is a workbench, not a website. Every surface is drawn by the GPU through GPUI,
so the chrome stays flat, honest, and quiet while the data — transcripts, diffs,
graphs, usage — carries the density. There is one accent per palette — neutral in Orbit,
blue in Orbit Azure, lime in Operational — and it is rationed: selection, focus, the
caret, the active series. It is not automatically a button fill: a palette may key its
primary action to the neutral `action` step instead. Everything else is ink on canvas
at four weights of emphasis.

The system is monochrome-by-default with semantic color reserved for state, so a
screenshot in any of the fourteen palettes still reads as Orbit. Depth is delivered by
hairlines and tonal steps rather than shadows; floating surfaces use restrained
shadows, with the existing composer contact-shadow treatment as an exception.

**Key Characteristics:**
- One accent per palette, rationed: neutral (Orbit), blue (Orbit Azure), lime
  (Operational) mark the selected, focused or active thing — and nothing else.
- Hairlines over boxes: `border_1` at `theme.border` separates; cards are the exception.
- Four ink weights: `text_primary` (primary), `text_secondary` (secondary),
  `text_muted` (tertiary/labels), and `text_disabled` (inactive controls).
- Density with air: 22–32px control heights, 4–8px padding, 48px top bar. The
  Appearance panel exposes this as UI, Terminal/Editor font sizes (px), and
  Spacing Density (a global multiplier applied through `DynamicSpacing::px`).
- One design system, many colorways: the ember/blue/graphite/paper Orbit family,
  Flexoki, Onyx and the near-black, lime-accented Operational pair share one grammar.
  Shapes, control heights, caption size and elevation are the same everywhere — a
  palette changes color, not geometry. Every value is read from `theme::get(cx)`,
  never hardcoded.
- Fourteen palettes, chosen by sight: Appearance shows a Dark and a Light gallery of
  thumbnails painted from each palette, so a choice is made by looking, not by reading
  a catalog-sized list.

## Linear Alignment

The epic's north star is Linear's design *philosophy*, not its brand. What Orbit
takes from it is a set of rules. Each rule below records what the code actually
does today, so this section never describes a surface that has not shipped.

| Linear rule | Orbit's expression | Status |
| -- | -- | -- |
| Surfaces are neutral, not tinted | `background` → `surface` → `surface_elevated` differ by a few lightness points only | Shipped |
| Separation is a hairline, not a shadow | 1px `hairline()` between regions; `hairline_subtle()` inside one. Both use foreground overlays except on opaque Orbit Contrast surfaces | Shipped |
| Shadows are restrained and primarily for floating overlays | `elevation_2` / `elevation_3` for floating surfaces; existing contact-shadow exceptions are documented below | Shipped |
| Rounded controls and cards | `Radius::Large` 10px, `panel::RADIUS` 14px, floating layers 16px, for every palette | Shipped |
| Density over air: 28px rows, 13–14px body | `ButtonSize::Medium` 28px, `list_item` rows, `TextSize::Default` | Shipped |
| Accent and action are separate roles | `accent` marks identity; primary fills read `action`, which a palette may key to the accent | Shipped |
| Restrained UI type, 400–600 | `TextSize` 11–16 at default settings; a separate monospace family serves code | Shipped |
| Motion is fast and decelerating | `Motion` roles (`Interaction` / `Layout` / `Travel`) plus `.lift(…)` · `motion::hover` · `fade` · `control` · `state` · `enter` · `slide` · `disclosure_chevron` · `switch` | Shipped in §Motion System; the hover fade covers the whole sidebar (rows, workspace headers, group rows, menu entries, every control), the Settings back/search/action controls, the transcript copy button and its three block toggles, the changelog link and the caption buttons; the sessions sidebar and the right dock (Review, Subagents, the Explorer, session details) ease their own width, and the bottom terminal strip its own height, through one slide (`motion/panel.rs`); a feature page and a Settings section fade their content in on `Layout` (`motion::arrive`) |
| Interactive surfaces share state treatments | `interaction::InteractionState` resolves colours; `.lift(…)` and `motion::hover` fade them | Shipped: every hover and press outside Reduce Motion fades, and `scripts/check_hovers.py` fails on a new one that does not (see §The interaction layer) |
| Keyboard is a first-class path | Command registry + palette; every chip has a `command()` route | Shipped |

Four things Orbit deliberately does **not** take from Linear:

- **The brand hue.** Orbit keeps its own palette family. The grammar travels;
  the color does not.
- **Accent-filled primary buttons by default.** A palette may key `action` to its
  accent (Orbit Azure does) or to a neutral step (Orbit's light primary buttons).
  The accent keeps its meaning either way.
- **Translucency and glass.** Chrome is opaque. The wallpaper surface treatment is
  opt-in and never the default; with a full-window wallpaper the pages and docks
  become glass cards (see *Wallpaper*), and nothing frosts without one except
  floating layers in dark palettes.
- **Marketing motion.** No parallax, no spring overshoot, no scroll-triggered
  reveals. Motion confirms a state change and stops.

## Colors

The Orbit family is a graphite to near-black canvas whose accent is the palette's own — neutral in Orbit,
blue in Orbit Azure, and so on; light mode is a near-white canvas with white panels lifting off it
(Orbit Light: `#FAFAFA` canvas, `#FFFFFF` panels, near-black primary buttons). Operational
is a near-black neutral canvas with a lime interaction accent. Every palette keeps its own
signature hue inside the same grammar.

### The default pair
**Orbit** and **Orbit Light** are the defaults (D33). They have no undertone, and
blue appears only in `accent_text`: links, running work and the current mark.

| Role | Orbit | Orbit Light |
| -- | -- | -- |
| `background` / `surface` | #111111 / #161616 | #FAFAFA / #FFFFFF |
| `surface_secondary` / `surface_elevated` | #1B1B1B / #1E1E1E | #FFFFFF / #FFFFFF |
| hover / selected / pressed | white 4 / 7 / 9% | black 4 / 6 / 8% |
| `border_subtle` / `border` / `border_strong` | white 5 / 6 / 8% | black 6 / 8 / 10% |
| ink: primary / secondary / muted / disabled | #F5F5F5 / #C8C8C8 / #9A9A9A / #636363 | #262626 / #515151 / #666666 / #A3A3A3 |
| `accent`, `action` | #F5F5F5 | #262626 |
| `accent_text` | #50A2FF | #1447E6 |
| success / warning / error | #00D492 / #FFB900 / #FF6C6F | #00734F / #A84500 / #C10007 |

Their states and borders are translucent ink (`Theme::with_ink_states`), so one value
works on any surface; the other twelve palettes keep solid steps. Contrast is
measured on what is painted (`theme::appearance::text_planes`), never on the raw
ink. Because light cards are white on white, an opaque transcript card in this pair
carries a `border` outline.

### Primary
- **Accent** (`#2F64CF` dark / `#286CF0` light in the reference Orbit Azure palette): selection
  accents, links, non-model highlighted data series, the caret, and the inline-code wash. `accent`
  is the fill role; `accent_text` (`#7EA6F2` dark / `#1F5DD8` light) is the readable
  foreground role for links, icons, keywords, and mentions. `accent_fg` is the foreground
  on the fill. Never decoration, and never an automatic primary-button fill — the
  `action` role exists so the identity hue can stay the selection/text hue. Focus is
  `focus_ring`, not the accent.
- **Action** (`action` / `action_hover` / `action_pressed` / `action_fg`): the primary
  button's fill. Orbit Azure keys it to the accent (blue on blue); Orbit keys it to a
  neutral step.
- **Selection** (#303C4F dark / #DBE4F7 light): the text-selection and find-match wash
  (transcript, editor, terminal). It is a restrained blue-tinted wash, not a bright
  accent fill, and pairs with `selection_fg`. It must also be seen: every dark
  palette's wash holds 1.55:1 against its canvas and every light one 1.15:1 (issue
  #204), as far as `selection_fg` at 7:1 and secondary and accent ink at 4.5:1 on
  the wash allow. A custom accent's wash is raised to at least its palette's own.
- **Selected row** (`surface_selected`): a neutral, theme-matched surface for
  active navigation and list rows, distinct from the text-selection wash. It
  sits between hover and pressed on each palette's surface ramp.

### Neutral
Orbit Azure's dark neutrals carry a faint cool tint (hue ~220°, about 2% chroma) so the
ramp reads as graphite beside the blue accent rather than as flat grey.

- **Canvas** (#161719 / #F5F5F5): the main content plane and window background.
- **Surface** (#1B1C1F / #FFFFFF): sidebars, panels, and the composer plane.
- **Surface Secondary** (#1F2023 / #F8F8F8): nested containers and quiet wells.
- **Elevated** (#242528 / #F0F0F0): chips, menus, popovers, modals, grouped rows.
- **Hover** (#2A2B2F / #EBEBEB): pointer feedback only.
- **Active** (#323438 / #E2E2E2): pressed/open controls; distinct from
  `surface_selected`.
- **Hairline** (#2C2E32 / #E5E5E5) and **Hairline Subtle** (#2B2C30 / #E8E8E8):
  1px separators, table rules, section boundaries.
- **Ink** (#E6E7EA / #171717), **Ink Secondary** (#B4B6BB / #525252),
  **Ink Muted** (#9A9DA5 / #646464), **Ink Disabled** (#5D6067 / #A3A3A3).
  Muted clears 4.5:1 against every row wash it can land on — hover, active and
  selected — not just against the canvas. That is what sets it, and it is why a
  palette's muted ink sits closer to its secondary ink than its disabled ink.

### Categorical data
`Theme::data_color(slot)` supplies twelve distinct model-identity colors for
Usage bars, swatches and model readouts, then repeats. Adjacent slots step around a
curated categorical wheel, with brighter swatches in dark themes and darker,
saturated counterparts in light themes for readable ink. These are content colors, not
action or status roles. Labels stay neutral and provider brand marks
retain their own colors. Resolve on paint, never cache an `Hsla` in page state.
Full-strength colors clear 4.5:1 on canvas/raised surfaces and 3:1 on row washes
in every palette; labels and numeric values also identify each series.

### Named Rules
**The One Accent Rule.** The accent appears on ≤10% of any screen. If two things are
accent-colored, one of them is wrong.

**The Ink Weight Rule.** Emphasis comes from ink weight and size, never from hue.
A number that must shout gets `text` + a larger size, not a color.

**The Surface Ramp Rule.** On dark palettes `surface_elevated` clears both the
background and the panel plane, and each state steps up from there — `background ≤
surface_elevated`, `surface ≤ surface_elevated`, `surface_elevated ≤ surface_hover ≤
surface_active` — so a card, a hovered row and a selected row never invert into holes.
Light palettes mirror the ramp downward. `surface_elevated` is where a menu sits; a
popover floats, it never recesses. Every palette is asserted against this monotonicity,
not just Orbit.

**The Visible Step Rule.** Monotonic is not enough: an interaction step the eye cannot
see is not feedback. Every palette holds each consecutive step of the ramp —
`surface_elevated` → `surface_hover` → `surface_active` — at 1.045:1 or better
against the step below, and never gives `surface_hover` and `surface_selected` the
same fill. Deepening a step also moves the muted ink floor, because a pressed row is
one of the washes metadata is read on.
`every_interaction_step_is_visible_on_its_surface` is the guard. The same holds for
hairlines: in every palette `border_subtle` sits at 1.06:1 or better off
`surface_elevated` (lighter on dark, darker on light), so a rule inside a card or menu
still shows, and stays quieter than `border` (`every_subtle_hairline_shows_on_raised_surfaces`).

The card plane has its own floor. Settings boards, Usage and Git cards, transcript
tool cards and the composer paint `surface_secondary` on the `background` canvas, and in
a dark palette that fill frosts at `floating_glass_alpha`, so the step is measured on
the composite as drawn, not on the palette value: at least 1.05:1 off the page in every
dark palette, with `surface_secondary` kept below `surface_elevated` so a chip or menu
laid on a card never recesses (`every_dark_card_reads_off_its_page`). Orbit Darker,
Carbon and Cobalt keep their raised planes close to the canvas, so their cards sit one
level under `surface_elevated` and land at about 1.06:1; reaching more would mean
lifting their whole ramp and muted ink. Light palettes paint the card opaque and part
it from the page with its hairline, and are not held to this floor.

**The Accent-Is-Not-Status Rule.** The accent may never equal `success`, `warning`,
`error`, or `info`. If the theme's signature hue is also its success or error color,
the accent moves to the palette's second hue; a green selection over a green checkmark
reads as one state, not two.

### Composer tokens
The composer paints two inline token roles. They are read as content — siblings of the
`syn_*` editor colors — not as chrome accents, so they sit outside the accent economy:
- **`/command`** takes `accent_text` (`mention_command`): commands are actions, the same
  role terminal command words and syntax keywords already carry.
- **`@file`** takes the accent's complement (`mention_file`), so a reference never reads as
  a command.

Both are derived in `Theme`, so all fourteen palettes stay legible without per-palette tuning.

## Typography

**Display Font:** Inter (bundled)
**Body Font:** Inter
**Label/Mono Font:** Lilex (bundled as `.ZedMono`) for code, paths, and raw values.

**Character:** One workhorse face for the whole interface — a developer tool does not
need a display pairing. Mono appears only where content is machine text: code blocks,
diffs, paths, token counts in tables.

**The Catalog.** Appearance exposes a curated Interface and Code catalog
(`theme::UI_FONTS` / `CODE_FONTS`) of bundled OFL faces — Inter, Fixel Text,
Geist Sans, Atkinson Hyperlegible, Source Sans 3, Roboto, Noto Sans, DM Sans,
Manrope, Onest, and JetBrains Mono, Fira Code, Geist Mono, Commit Mono, Source Code
Pro, Cascadia Code, Roboto Mono, Iosevka, DM Mono, IBM Plex Mono, Inconsolata,
Noto Sans Mono, Space Mono, Anonymous Pro, Martian Mono. Every family ships as
statically instanced, subset TTFs at the 400–700 weights it offers, under
`assets/fonts/bundled/` (glyph set
is Latin + punctuation + box-drawing + powerline), so a picked face never
depends on the OS. Inter also ships Italic and SemiBold Italic, frozen from
its variable italic, because answers use emphasis. The bundled IBM Plex Sans and Lilex faces stay in the list
under their own names (their gpui aliases are `.ZedSans` / `.ZedMono`).

**The Palette Catalog.** `ThemeId::ALL` ships fourteen palettes: Orbit's own family plus
Flexoki, Orbit Onyx, and the two Operational palettes — eight dark (Orbit, Orbit Darker,
Orbit Carbon, Orbit Cobalt, Orbit Azure, Flexoki, Orbit Onyx, Operational) and six light (Orbit Light,
Orbit Azure Light, Orbit Paper, Orbit Contrast, Flexoki Light, Operational Light), all in
one design system. The blue design is **Orbit Azure** (dark) and **Orbit Azure Light**; the
default pair is **Orbit** / **Orbit Light**, neutral since D33 (see *The default pair*); the
ember hue they used to carry lives on as the **Coral** accent. **Orbit Carbon** is the
neutral one: untinted carbon greys with the sidebar a step below the canvas, bright
two-level ink, and a cyan accent. **Orbit Light** keeps the ember on a cool near-white
canvas with white panels, two clearly separate ink levels and a blue `info`. Settings → Appearance →
**Theme** shows the appearance as three picture cards (Light, Dark, and a split System
card), then a **Dark themes** and a **Light themes** gallery: four-column grids of
thumbnails, each a miniature workbench painted from that palette with the chosen accent.
The chosen tile takes an accent frame and a check; the gallery whose appearance is on
screen carries an **In use** badge. Each gallery remembers its own palette, and picking
from the other gallery under an explicit Light or Dark appearance switches to it, so a
click always shows its result. `themes_for(mode)` is the single ordering the tiles paint
and the keyboard handler resolves, so an index always maps to the palette it painted.
Accent is a row of swatches, each painted with the accent it would give the current
palette, the palette's own default first and set apart. Retired editor themes still load from a saved preference:
dark keys fall back to Orbit, light keys to Orbit Light.

Orbit Onyx uses a near-black `#010102` canvas, neutral charcoal surfaces, `#f7f8f8`
primary ink and a `#5e6ad2` action fill. Its muted ink and button states are
adjusted for Orbit's contrast requirements; error and warning retain distinct
semantic colours. The surface steps are Orbit adaptations, not sourced Linear tokens.

**One Design System.** Classic and Operational were once separate palette families
behind a Settings switch. They share every corner, control height, caption and
elevation, so the switch was retired: Operational and Operational Light are ordinary
palettes in the Dark and Light galleries. A saved `"design_system": "operational"`
preference migrates to the Operational pair. `AppearancePrefs::resolve` honors
Light/Dark/System and paints the palette remembered for that appearance.

### Restrained Operational Minimalism

| Token | Operational dark | Operational light |
|---|---|---|
| `background` | `#080A0B` | `#F4F4F1` |
| `surface` | `#101112` | `#FFFFFF` |
| `surface_secondary` | `#141618` | `#FAFAF8` |
| `surface_elevated` | `#181A1D` | `#F7F7F2` |
| `surface_hover` | `#1D1F22` | `#EEEEEA` |
| `surface_active` | `#232629` | `#E4E5DF` |
| `surface_selected` (rows) | `#1B2115` | `#EEF3DF` |
| `selection` (text) | `#303A4B` | `#E1E9D1` |
| `border` | `#25272A` | `#E1E2DC` |
| `border_subtle` | `#1F2124` | `#ECEDE7` |
| `text_primary` | `#E6E7E8` | `#171916` |
| `text_secondary` | `#A2A4A7` | `#50544D` |
| `text_muted` | `#8A8C90` | `#6A6E66` |
| `text_disabled` | `#5C5F63` | `#989B93` |
| `accent` | `#C5F34A` | `#5C791C` |
| `accent_hover` | `#D4FA6A` | `#4D6716` |
| `accent_pressed` | `#ACD936` | `#405611` |
| `accent_fg` | `#171A11` | `#FFFFFF` |
| `accent_text` | `#C5F34A` | `#4D6716` |
| `focus_ring` | `#C5F34A` | `#5C791C` |
| `success` | `#3FC07D` | `#187847` |
| `warning` | `#E8A63A` | `#94600D` |
| `error` | `#E5555E` | `#C4313D` |
| `info` | `#7FA3CC` | `#2864A8` |

A few values are deliberately corrected from the first draft for contrast: dark
`text_muted` is lightened to clear 4.5:1 on elevated panels and selected rows, dark
`text_secondary` is lifted slightly to clear 4.5:1 on the text-selection wash, and light
`text_muted` is darkened to clear 4.5:1 on the canvas and selected rows. The dark status
colours are a step less saturated than the draft (error, warning, success) and info is a
slate blue, so they reinforce a label without out-shouting the lime accent. Operational light's `surface_elevated` is a hair
off white so the shared light toggle knob stays visible on its off track. The row wash
is its own `surface_selected` role: the Orbit family sets it equal to `selection`, so existing
palettes are pixel-identical, while Operational gets the olive-tinted selected row.

Operational's colorway is the near-black canvas, the lime interaction accent, and the
olive-tinted selected row. Geometry is not part of that list: every palette resolves the
same ramp — 10px controls, 14px cards, 16px floating layers, 11px captions (`TextSize::XSmall`), flat
buttons, and a soft shadow layer for popovers/modals. The `DesignSystem` enum
names a palette family, not a shape language.

**Shape roles.** Corner values are chosen by component role, not by call site:
`button::RADIUS` / `button::radius(size)` for buttons, segmented controls, tabs, and
header chips; `input::RADIUS` for text fields; `panel::RADIUS` for cards and panels; `Radius::XLarge`
(through `ElevationIndex`) for popovers, menus and dialogs; `list_item::RADIUS` for navigation/list rows; and
`Radius::Small` for badges and checkboxes. The chat composer uses its own fixed
16px `input::composer_radius`. Fully round
`Radius::Full` is reserved for genuinely circular or pill-shaped controls (send/stop
actions, toggles, avatars, status dots, meters) and is not mixed into the rectangular
card/field/button family.

**The Primary-Action Role.** `accent` is a palette's *identity* hue — selection washes,
focus, tints, and accent-colored text derive from it. A primary button's fill is
`action` / `action_hover` / `action_pressed` with `action_fg` ink, a separate role so a
palette can key its buttons to its accent (Orbit Azure: blue on blue) or to a neutral step
(Orbit: light primary buttons with dark ink) without losing
the identity hue everywhere else. Both roles are covered by the AA floors in the theme
tests.

**Orbit Cobalt.** The graphite-and-blue dark palette shipped as "Orbit Minimal" and is
renamed for what it is: a hue. Minimal is a property of the interface, never of a
palette. The persisted key `orbit-cobalt` still accepts `orbit-minimal`, `codex`, and
`codex-dark`, so a saved preference survives the rename.

### Hierarchy
- **Title** (`TextSize::Large`, 500): page titles in a 44px header row.
- **Body** (`TextSize::Default`, 400): default UI text, list rows, table cells. 13px at
the default UI size.
- **Reading** (`TextSize::Reading`, 400): messages, answers and the composer. 14px.
- **Body small** (`TextSize::Small`, 400): secondary row text, chips, buttons.
- **Label** (`TextSize::XSmall`, 500, uppercase, `text_muted`): the eyebrow that names a
group — the sidebar list ("PROJECTS 256"), the Settings nav heading and every Settings
section ("THIS MACHINE"), provider, skill and subagent groups, Git's Stashes and commit
sections, the queue. Built only by `ui::style::text::section_label`, with its count from
`section_count` (same size and ink, tabular figures); the recipe applies the uppercase, so
translations are written in their natural case. A section's one-line description sits
under its label in `TextSize::Small` muted ink, never louder than the name it explains.
No tracking: GPUI 0.2.2 has no letter-spacing, and the role does not fake one.
`group_labels_use_the_shared_recipe` guards the adopted surfaces. A collapsible group
header with a disclosure and actions (a sidebar project, a diff tree section) is a row,
not a Label, and a floating menu's sub-header keeps the menu register (`menu_header`).
- **Number** (500, 20px): one per metric cell, no accent color.
- **Mono** (`theme.code_px`, 400): tokens, hashes, durations, exact figures.

### Named Rules
**The Size-Not-Weight Rule.** `TextSize` steps 11 → 12 → 14 → 16 at default
settings; 10px uses are separate, not an `XSmall` token step. Weights generally use
400, 500 and 600. Define each role by family, size, weight, line height and truncation;
avoid a global tracking adjustment.

**The Numeric Alignment Rule.** Keep numeric columns stably aligned, preferably
right-aligned with tabular figures where the selected font and renderer support them.
Verify support rather than assuming it. Use compact forms in the main UI (`18.4M`),
exact forms in tooltips and detail tables (`18,421,842`).

## Layout

A three-part shell: a fixed sidebar column (272px minimum, default 284px), the content
plane, and an optional right dock, with an optional bottom panel under the
content plane (see §Zones). The content plane is full-bleed with a centered
inner column (the whole panel for a conversation, 720px for Settings, 1180px for data surfaces) and 20px gutters.

Vertical rhythm: 44px header rows with a bottom hairline, 20px between sections, 12px
inside a section's header-to-content gap, and 6–8px between dense rows. Long lists are
virtualized (`uniform_list`) and scroll inside the plane — the page itself never scrolls
as a whole when a table is present.

Responsive behavior is structural, never fluid type: grids drop columns (4 → 2), paired
columns stack into one, and the sidebar hides before the content squashes. Test at the
720×640 minimum window with maximum UI size and applicable density settings; scroll or
collapse content instead of clipping essential controls.

## Elevation & Depth

Flat by default. Depth comes from tonal steps (canvas → raised) and 1px hairlines.
Floating surfaces read a restrained shadow stack from `ElevationIndex`; the
existing contact-shadow exception is listed separately below:

### Elevation Vocabulary
- **`ElevationIndex::ElevatedSurface`** (`elevation_2`: a 10px drop, 15px blur): anchored
  menus, dropdowns, tooltips, popovers.
- **`ElevationIndex::ModalSurface`** (`elevation_3`: a 20px drop, 40px blur): modals,
  dialogs, the command palette.
- Both, and `card_shadow`, add `Theme::inner_edge`: a 1px inset line, light along the
  top in dark palettes and dark along the bottom in light ones.
- Structural chrome (panels, panes, title bar) is not an elevation and casts nothing.
  A panel is a tonal step and a hairline, not a shadow.
- The chat composer and the Git commit box that mirrors it cast **no shadow**
  (2026-12-18): they sit on the workspace card as part of its flat surface, set
  apart by their fill and the card's own hairline. Usage-board cards stay flat
  with their hairline, and a notice floating over a pane takes `elevation_2`.

### Named Rules
**The Separation Rule.** Structural surfaces use hairlines and spacing, not
shadows. Floating surfaces may combine a 1px hairline with a restrained elevation
shadow; the shared elevation helper does both.

**The Quiet Chrome Rule (D32).** Space separates first; a line or a fill is
earned. One cue per boundary: a search head, a section label, the composer's
context row and its input carry no rule, because space already divides them.
Region seams are a whisper (`hairline`, the strong wash at 0.78 of its alpha
on opaque palettes: 7% dark, 8% light; 6% in Orbit dark), still a step above `hairline_subtle`.
Navigation and creation controls are ghosts with no resting fill or frame
(the sidebar's New session and New project; New session's glyph sits on a
tinted tile, a mark rather than a face); key caps take the lighter
`overlay` wash, and a list's "Experimental" tag is plain muted text. Inside a
group, the board's outline and the rules between rows are `hairline_subtle`
(the Settings boards): the tonal step alone is too faint to part a board
from the card, so the outline stays, quietly. A picker opened from a labelled
chip has no title of its own; its rows sit at Normal weight, Medium only for
the place in force and the highlight. A filled control at rest needs a
reason: a primary action or a selected state.

**The Rectangle-Clip Rule.** gpui 0.2.2 clips `overflow_hidden` to a rectangle,
not the border radius (`Style::overflow_mask` builds a `ContentMask` from
`bounds` alone), so a child background that reaches a rounded container's edge
paints square corners over it. Such a child must carry the matching radius
itself — `rounded_t` on the first, `rounded_b` on the last — or the container
must be a popover whose content is `deferred` (deferred draws bypass ancestor
masks). Applies to the transcript cards, the code-block title strip, and
list-board rows (`settings_group`, the MCP server rows).

## Shapes

Corners are soft but restrained and fixed. List
items use 8px and compact button frames 6px, standard buttons and inputs use 10px,
rows inset in a menu take the menu's corner less the gap around them (11px at the default
density, `popover::entry_radius`) so the two curves run concentric,
cards use 14px, and menus, popovers, dialogs and the chat composer use 16px. `full` is
reserved for circular or pill-shaped elements such as status dots, avatar
monograms, the send button, and the toggle-switch track.

Region seams, pane edges and dividers are 1px at `theme.border` or the `hairline`
in overlay. A frame — a card, button, input or the composer — paints at
`FRAME_WIDTH` (1px), and its faint ink keeps it quiet. The colour
still comes from `hairline` / `border_strong`, which is reserved for focus and
hover emphasis. Cards carry the
[`card_shadow`](crate::theme::Theme::card_shadow) contact shadow and inner edge. Charts and
graphs draw with 1.5px strokes; grid lines are 1px
at low-opacity hairline. No drop-shadowed text or decorative gradients; raised-button
fills are flat (see Buttons).

### New-task backdrop

The new-task page is the one surface that can carry a background treatment.

- **No image configured:** the page is **plain** — the workspace card's own `surface`
  fill, no field and no monogram, and nothing animates (2026-12-18). The dither field
  below survives only as a picture's artwork effect.
- **The field (artwork effect only):** a painted halftone field (`backdrop`) — an 8×8 Bayer screen of
  four dot sizes over a soft density field, densest in a band behind the composer and
  calmer toward the window's edges, so the screen runs edge to edge. The field is static
  by default and drifts while the window is in the foreground with **Full** motion.
  **The plane is the card's `surface`, never a wash:** the accent appears
  only as the dots' ink, at 32/42/52% of its own alpha across
  the ladder, so a full page still reads as the theme's canvas carrying a texture rather
  than an accent-tinted slab. That keeps it a paper texture, never a second content layer,
  and works in all fourteen palettes without a per-palette asset.
- **The monogram is screened into that field.** Where the app mark sits — in the band of
  open grain under the centered composer column, at `MARK_CY` — the same screen takes over its
  shape: a coverage
  mask sampled from the shipped `app-icon.png` (never redrawn by hand, so the backdrop
  cannot drift from the icon), glyphs holding a density above the page grain at rest while
  a soft band of light crosses them every twenty seconds while animated, filling each
  letter with the largest dot in turn. The mark is denser, not a different colour, and a
  layer too small to hold it drops it rather than stretching a wordmark into mush.
- **A wallpaper configured:** the processed image (`wallpaper`), with an optional artwork
  effect (`None`, `Dither`, `ASCII`, `Halftone`, or `Scanlines`), an effect intensity, an
  effect pixel size, and a **black** overlay — never a palette tint, which washed a bright
  picture out while claiming to dim it. Hero mode paints it only in the main column;
  full-window mode paints it behind the sidebar too, with translucent surfaces above.
  The reader's own message bubble is inspector glass like the cards beside it (tinted
  from `surface_elevated`, `user_bubble_fill`): it frosts wherever they do and is opaque
  otherwise. The transcript's cards and the dock cards are **inspector glass** (below): they frost
  over a wallpaper, and in dark palettes over the bare workbench too; a tool card's
  terminal plane is a recessed well at its own contrast floor, not a second layer of
  glass. The chat composer uses contrast-adjusted floating glass in dark palettes,
  or the wallpaper glass treatment where the picture sits behind it; unsupported
  renderers and accessibility preferences retain an opaque surface. Hero mode
  has no wallpaper behind the composer in active chat. The page itself never goes below
  88% of the palette canvas, so an artwork effect's dots tint the page instead of drawing
  behind the transcript; panels and cards keep the card-opacity treatment and its frost,
  and in full-window mode every page (Git, Usage, Files, Worktrees, the expanded
  terminal) and every dock card (Review, Explorer, session details) is one glass card:
  `SurfaceExt::page_card` paints the contrast-floored card tint over a frosted
  backdrop with the hairline drawn above the page, the page's own root paints
  `Theme::page_canvas` (clear over glass, `background` otherwise), raised surfaces inside
  it use `Theme::page_fill`, and a sticky header frosts the rows scrolling under it
  (`page_sticky_frost`). Hero mode has no wallpaper behind a page, so pages stay opaque,
  and the black overlay is resolved against the image's own dot extremes (not its cell
  averages) wherever text reads on the sharp picture. Edge fades — the transcript's
  bottom settle above the composer, the navigation rail's ends — **frost** what they
  cover instead of painting the page's colour over it: a colour stop cannot match a
  translucent page over a picture (every extra layer pulls the strip toward the palette
  canvas and prints a band that looks separate from the page), while a blur keeps the
  picture's own brightness, so the strip reads as the page it sits on and the text under
  it stops being text. The transcript's 3rem bottom settle blends the sharp and
  frosted backdrop with a smoothstep from clear at the top to full frost at the
  bottom, measured over the original strip bounds even when clipped. It adds no
  palette wash or black dimming; only the blur coverage changes, using one Gaussian
  pass rather than stacked strips. The jump button supplies its own contrast. Without a backdrop pass the strip falls back to the
  page's composited appearance.

Both are the page's floor, not an illustration: nothing on the page depends on them, and
the chat page has neither.

**Inspector glass.** The surfaces a developer reads a run through — open or failed
tool calls, delegation, question and summary cards and the reader's message bubble in the
transcript, and the session-details,
Review and Explorer docks — share one material. It frosts under the floating rule:
over a wallpaper at `GLASS_BLUR` with the user's card tint; with no wallpaper, in dark
palettes on a renderer with a backdrop pass, at `FLOATING_GLASS_BLUR` with the tint at
`Theme::floating_glass_alpha` (the lowest alpha that keeps primary, secondary and muted text
on target over black and white). Light palettes, Reduce Transparency and Increase
Contrast keep the opaque card. A transcript card has no outline: the tint and the frost
(or, opaque, the `overlay` plate) carry its shape, so a turn's cards read as one material
rather than a stack of boxes; rules inside a card and the dock frames keep their
hairlines. No highlight line marks the top edge (a sheen there read as a stray
border). While it frosts, an open tool or delegation card
lifts with the elevated surface's contact shadow; children that reach a card's edge
round to its radius less the 1px border, so inner and outer corners run concentric; a tool call's command and output sit in a
well at the code background's own contrast floor (never below the user's card
opacity over a wallpaper). An opaque card gets no shadow.

Settings groups, empty-resource cards and shared Usage boards use the
contrast-controlled floating frost on a bare dark page. Over full-window
wallpaper they follow its glass setting; hero-only wallpaper is excluded from
these pages. Without wallpaper, light palettes and reduced-transparency or
unsupported renderers keep an opaque board. The page beneath stays opaque
without full-window glass.

The composer and its notices share both edges and the same corner radius.
Each active notice has a rounded top, a hairline and the floating material.
The next card overlaps one composer radius of empty padding, leaving the
previous card's controls exposed. Queue rows share a card. Questions and
permissions sit closer to the input than queued work. Errors and widgets
above the editor join the stack. Widgets below it retain their own frame.
A card or chip inside the frosted composer
(a quote card, an attachment chip) adds no blur of its own: its face is a wash from the composer's
floating-scoped theme, so the composer's frost shows through it. The composer's
toolbar controls take that theme too, so their hover and open washes are ink on the
glass rather than opaque ramp steps.

## Components

Every component below has **one owner** in `crates/orbit-pi/src/ui/`
(INTENT.md D22); a surface uses it or extends it, and never re-derives it.
`scripts/check_ui_owners.py` fails a second definition.

| Element | Owner |
|---|---|
| Button, icon button, segmented control, link | `ui/button.rs` — `Button`, `IconButton`, `ButtonGroup`, `LinkButton` |
| Picker and select trigger, badge | `ui/chip.rs` — `ChipButton`, `Badge` |
| Banner, empty / error state, spinner, progress, skeleton | `ui/banner.rs`, `ui/feedback.rs` |
| Text field, search field, form row | `ui/field.rs` — `TextField`, `search_field`, `FormRow` |
| Menu cursor, menu surface and rows | `ui/menu.rs` — `MenuState`, `MenuCursor`, `context_menu_*` |
| Dropdown, popover placement, dismissal | `ui/popover.rs` — `dropdown_below/above`, `column_menu` |
| Modal card, header, footer, focus | `ui/dialog.rs` — `ModalHeader`, `modal_button`, `ModalFocus` |
| Rows, list rows, table, tree, tabs, virtual list | `ui/row.rs`, `ui/table.rs`, `ui/tree.rs`, `ui/tab.rs`, `ui/list.rs` |
| Diff row, status bar, navigation rail | `ui/diff.rs`, `ui/status_bar.rs`, `ui/rail.rs` |
| Card treatment | `SurfaceExt::card_surface` (`ui/style/surface.rs`), `ui/card.rs` |
| Toast card, avatar, lightbox, keycaps, switch, tooltip | `ui/toast.rs`, `ui/avatar.rs`, `ui/lightbox.rs`, `ui/kbd.rs`, `ui/switch.rs`, `ui/tooltip.rs` |

### Buttons
- **Shape:** `button::radius(size)` — 6px on compact frames, 10px on the standard scale;
  32px (`Large`), 28px (`Medium`), 24px (`Default`), 18px (`Compact`), 16px (`None`).
- **Six meanings** (`ButtonVariant`), chosen by what a press does:
  - **Primary** (`action`): the one main action of a region.
  - **Secondary**: an alternative beside it. The `Theme::control()` face, a
    `border_strong` edge and a one-pixel contact shadow.
  - **Tertiary**: a quiet filled action, on the hover wash with no edge.
  - **Ghost**: no face until hover, for toolbars and contextual actions.
  - **Destructive** (`Theme::danger()`): the confirming press of something irreversible.
  - **Quiet destructive**: the Secondary face with error ink, for the button that opens
    that question.
- **One height per row.** Buttons, selects, segments and tabs that share a row share a `ButtonSize`:
  `Medium` in toolbars and panels, `Large` in Settings, forms and dialogs (footers included), where
  fields are 32px. Option chips that wrap and icon buttons inside list rows stay compact.
- **Label:** 13px medium, 14px icon, 10px side padding (8px at 24px, 4px at 18px).
- **Pointer target:** at least 24px. A dense button (18px or 16px) grows its own box to
  24px and takes the difference back in negative margins, so its row keeps its height and
  its glyph keeps its place. Do not set a margin or a size on one afterwards.
- **Icon buttons** rest in `text_secondary` and take the selected wash while open.
- **Segments** (`ButtonGroup`): a track as tall as its `size` (28px, or 32px in a form) with its choices 2px in, the chosen one on
  `Theme::segment()`.
- **On glass:** a faced control (Secondary and Quiet destructive buttons, selects, file
  chips, segmented groups, raised tiles, text fields) resolves its face through
  `Theme::control_face` / `control_inset`: the palette step on an opaque surface, and on
  glass an `overlay` ink face (a recessed one: the face at `overlay_strong` alpha) under
  its hairline, so the frost shows through. Hover, open and selected are then
  `hover_wash` / `pressed_wash` / `selected_wash`. Primary, accent and error fills stay
  solid: they carry an action and their contrast floor.
- **Disabled:** the same button at 64% (`DISABLED_DIM`), inert. See The Disabled Rule.

### Pickers and badges
- **Picker** (`ChipStyle::Picker`): 28px, 10px radius, no face until hover, a downward
  caret. For a control that opens a menu inside a toolbar or the composer.
- **Select** (`ChipStyle::Select`): the same size on the control face with an up-and-down
  caret (`chevrons-up-down.svg`, 14px). For a value among settings, filters and forms.
  With nothing chosen, `ChipButton::placeholder` puts its prompt or the default it follows in
  `text_muted`, like an empty field. Settings selects are at least 144px wide, label first and
  caret last. Their menu has a filter only when it lists more than eight options.
- **Open** = `selected_wash`; **hover** = `hover_wash`. A row of peers uses one size.
- **Badge** (`Badge::new(label, Tone)`): one shape, 4px radius, for a status, a count or a
  tag. `Tone` is Neutral, Accent, Success, Warning or Error, and gives the ink and its wash.
  The word carries the status; the tone only reinforces it.

### Metric cells
- **Style:** a single bordered board (`surface_elevated` + hairline + 14px radius) whose cells
  are divided by 1px hairlines — never a grid of separate floating cards.
- **Content order:** 11px uppercase label → 20px number → 11.5px secondary line
  (comparison or average). Missing data reads "Unavailable", never a fabricated `0`.
- **Small named figures** (the menu-bar panel's spend tiles, the Usage Summary strip's
  tiles) are one owner, `ui::card::stat_tile`: a small muted sentence-case label, the value in
  tabular digits at `TextSize::Large`/500, then an optional `XSmall` muted detail, each
  line ending in "…". It carries no frame; the menu-bar panel boxes it, Usage lays it in
  its two-column grid. The KPI board's cells (sparkline, bucket scope, active metric)
  stay their own composition.

### Cards / Containers
- **Corner Style:** 14px (`panel::RADIUS`).
- **Background:** `surface`/`surface_elevated`; nested cards are forbidden.
- **Border:** 1px `border`.
- **Internal Padding:** 12–14px; lists use full-bleed rows with 8px inner padding and a
  hover fill instead.
- The provider usage cards (the top-bar usage dropdown and the menu-bar panel's
  Providers tab) take one `DynamicSpacing::Base12` inset on every side, and their inner
  gaps come from the same spacing scale, so padding and gaps scale together with
  Spacing density.

### Terminal tabs
- The same 28px pills as every other strip: the active tab holds the selected wash, resting tabs are
  muted ink. New tab follows the last one; expand, restart and close end the row.
- The terminal is the workspace card's last row. It runs under the chat and any open dock, so opening
  Review never narrows it, and it rounds both of the card's bottom corners.

### Inputs / Fields
- **Text field:** 32px tall, 10px radius (`input::RADIUS`), 12px sides, the control face
  with a `border_strong` edge. A visible 13px medium label sits 8px above, and the help line
  8px below. A field without a visible label needs a leading glyph that names it.
- **Composer:** fixed 16px radius (`input::composer_radius`) on `surface_secondary`, with
  contrast-adjusted glass when available.
- **Focus:** a text field takes a `focus_ring` edge and a soft 3px ring (`focus_edge`),
  painted over the box so nothing moves. The composer keeps its resting hairline; its caret
  shows text focus.
- **Error:** `TextField::invalid` turns the edge red, and the line below says what to fix.
  Never the edge alone.
- **Placeholder:** `text_muted` — always a real prompt ("Search sessions…"), never a label.
- **Suggestion:** in the chat composer a suggested next message takes the placeholder's
  place and ink, wrapping like typed text, with a `kbd` **Tab** cap centred on its first
  line. Tab or a click inserts it, typing hides it, Esc declines it. One suggestion, never
  a row of chips.
- **Tokens:** a leading `/command` and any `@file` mention paint inline in their token
  colors while typing; the caret, selection, and wrapping are unaffected (paint only).
- **Caret & selection:** a 2px accent caret that holds solid while the field is being
  edited and blinks at the platform cadence (~1s) once idle. The selection wash is the
  accent at 25%; double-click selects the character run, triple-click the line, and
  shift-click extends — matching native text fields.

### Modals and dialogs

A modal is the only live layer while it is open, and every one of them is built from
the same two pieces (`modal_card`, `modal_scrim` in `ui/dialog.rs`):

- **Scrim:** `scrim_modal` over the whole window, `Base24` padding, card centred. A
  click on the scrim cancels a dismissible dialog; a click on the card never reaches
  it. Mandatory or in-progress dialogs may prevent dismissal when interruption would
  be unsafe; explain the state and any available action. There is one scrim value for
  every modal — a dialog that wants a darker backdrop changes `scrim_modal`, not itself.
- **Card:** `elevation_3` (elevated surface, `border_strong`, one soft shadow),
  the panel corner, a clipped column, and the UI font. Width and height bounds belong
  to the caller; everything else belongs to the shell.
- **Anatomy:** header (16px semibold title, 13px muted description) → body → footer, all
  on one 20px edge. The footer (`modal_footer`) is a band in `hover_wash` with a hairline
  above and its actions at the trailing edge: Cancel, then the primary. The shared
  confirmation card uses the same frame, with its optional mark beside the question and a
  solid Destructive answer.
- **Keyboard:** Escape cancels dismissible dialogs; the same mandatory or unsafe
  interruption exception applies as for the scrim. The primary action takes Return
  where appropriate, and focus is trapped inside the card until it closes, then
  returned to the control that opened it.

A dialog that paints its own surface, corner, or backdrop is wrong even if it looks
plausible — that is how the worktree dialogs drifted to `surface_secondary` while every
other modal floated on `surface_elevated`.

### Navigation
- Sidebar rows: 32px tall (`ButtonSize::Large`, project headers included), 8px radius, a 16px icon column, label in
  `text_secondary`/`text_muted`; hover fills `surface_hover`; the active destination is
  marked by `surface_selected` fill with `selection_fg`, never by accent color alone.
- A running session says **Running** where its age was, beside a small accent arc turning in
  place. This is the only per-row motion in the sidebar; a settled row is still.
- Page headers: 44px, back affordance first, title in 15px/500, actions right-aligned
  as 28px ghost controls.

### File viewer
- One toolbar line: folder (muted) and name (primary, Medium), then save state, facts and actions. The folder
  truncates first. Facts are `lines · size`, or `width × height · size` for an image.
- A settled state is plain muted text. Only a problem to act on (changed on disk, save failed) takes a badge.
- Code is 12.5px on 20px, 8px below the toolbar. Line numbers are `text_muted`; the caret's own is
  `text_primary`, and its line takes `overlay` while the editor has focus and nothing is selected.
- A file with no preview offers Reveal and Open in Default App. Opening is always an explicit press.

### Dialogs and drawers
- **Dialog:** a decision that blocks everything else (`modal_scrim`, `ConfirmPrompt`). Centred, stronger scrim.
- **Drawer** (`ui/drawer.rs`): a form about something on the page. 400px on the right edge inside the card's
  margin, full height, with a 52px title bar and close button, a scrolling body and the dialog's action band.
  The lighter scrim keeps the page readable, and a 48px strip of it stays in sight at the smallest window.
- A click on the page closes a drawer only while its form is unedited. Escape, Cancel and the close button
  always close it.
- Every backdrop dims through `ui::dialog::scrim_tint`: the tint fades in over `Interaction`, the layer takes
  input at once, and closing is immediate. Never set a scrim with a plain `bg`.

### Settings pages
- A 248px nav of 32px rows, one weight, the chosen one marked by its fill. Then one 720px column.
- The page title is 20px semibold over one muted sentence. What the page describes (its machine) or its one
  main action sits at the title's right. No rule under it.
- A group is a sentence-case 13px semibold title, an optional muted sentence, and one card. Groups are 32px
  apart; a title sits 8px over its card. The uppercase `section_label` heads lists, never a settings card.
- A row is a medium title over a muted sentence, 12px above and below, its control at the end. State reads
  before actions, and the on/off switch comes last.
- A page of things to pick from (Skills, Subagents) is two cards: the list, then the chosen item
  (`settings_columns`). Below 960px only one shows, and the item has a button back to the list.

### Tables
- Header row: 11px uppercase `text_muted` labels, hairline underneath, sticky, no fill.
- Lines part the rows; there are no stripes.
- Rows: 26px, hairline separators, hover fills `surface_hover`, selected fills
  `surface_selected`,
  numeric columns stably aligned, preferably right-aligned with tabular figures where
  the selected font and renderer support them; first column left-aligned.
- Clipped cell text always ends in `…`: the character budget is computed from the
  column's width rather than left to the renderer, so no cell is ever cut mid-glyph.
- Row-level actions are revealed on row hover, never as a permanent icon rail.
- Sort indicators are small chevrons in `text_muted`; the sorted column's label steps to
  `text_secondary`.
- **Data tables and plots are drawn with GPUI's own elements.** The grid is
  `ui/table.rs` (`data_table`, `table_row`, cells) and the timeline is `canvas`
  in `usage::chart`, each reading colors only from `theme::get(cx)` — the same
  surface as the rest of the page. There is no second palette to synchronise.

**The Bridge Rule.** A table or chart reads every color from `theme::get(cx)`. If
it renders in a color this file does not list, the element is wrong — fix the
element, not the palette.

## Interaction System

Orbit is a native workbench. Visual hierarchy and interaction hierarchy must reinforce
the same model: navigation is quiet, the workspace is primary, and contextual tools
appear only when relevant.

### Interaction Hierarchy

Every interactive element belongs to one of five levels:

1. **Primary** — the main action for the current surface.
2. **Secondary** — supporting actions that remain visible when useful.
3. **Tertiary** — low-emphasis actions exposed through ghost controls or menus.
4. **Contextual** — actions revealed by selection, hover, right-click, or focused content.
5. **Destructive** — actions that can remove or irreversibly change user data.

Do not give two competing actions the same visual weight.

### Focus

**Orbit paints a focus ring on keyboard focus** (`focus_visible`, the
`:focus-visible` rule). Keyboard focus has always moved — Tab, arrows, Enter and
Space work everywhere they did — and it is now visible: a control that holds
keyboard focus is ringed in `focus_ring`, and a pointer press never paints it.

- **Where the ring goes.** A full-size button, picker or switch takes it outside
  (`focus_ring_outside`): 3px, past a 1px gap in the surface colour. A dense icon button, a
  tab, a row, and any control on glass takes 2px inside its own edge
  (`focus_ring_reserved`): there is no room, or no opaque colour for the gap.

- Pointer hover fills `surface_hover`.
- Neither one moves the layout. The inside ring is a 1px edge reserved at rest plus an
  inset shadow; the outside ring is only shadow. Never widen a border for it. A child that
  paints its own face edge to edge covers the inner pixel and must stand off by it.
- `focus_ring` is near-white in every dark palette (18:1 on the canvas), so the
  indicator clears 1.4.11's 3:1. A palette that keys it to an accent ink must
  keep it ≥3:1 on the canvas and on raised surfaces — `theme.rs` asserts this.
- The ring reaches the controls that attach a `FocusHandle` — buttons, icon
  buttons, the switch and Git History's filters. A surface that adds keyboard focus to a new control
  must give it one of the two, or focus will move there invisibly.
- Selection still shows through its own fill (`surface_selected` / `selected_wash`).
- After dismissing a popover or modal, restore focus to the control that opened it.
- Opening a contextual panel must not unexpectedly steal focus from the active editor
  or composer.

### Selection

Selection means "the object currently being operated on"; focus means "the object currently
receiving keyboard input." They must remain visually distinct.

- Selected rows fill `surface_selected`. Orbit-family palettes resolve it equal to
  `selection`, so their paint is unchanged; Operational gives rows their own
  olive-tinted step.
- Text selection (transcript, editor, terminal, find matches) fills `selection` and
  writes `selection_fg`.
- Hover fills `surface_hover`; pressed fills `surface_active`. Neither may equal the
  selected fill in any palette — `interaction_states_never_collide` holds this over all
  fourteen.
- A focused selected row adds the ring without changing its fill.

### The State Contract

Interactive surfaces should answer the same five states using
`theme::tokens::interaction::InteractionState` rather than re-deciding them at
the call site. Disabled is not one of them: it dims the whole control (below).

| State | Fill | Frame | Row ink | Control ink |
| -- | -- | -- | -- | -- |
| `Rest` | none | role's own | `text_secondary` | `text_primary` |
| `Hover` | `surface_hover` | role's own | `text_primary` | `text_primary` |
| `Pressed` | `surface_active` | role's own | `text_primary` | `text_primary` |
| `Selected` | `surface_selected` | role's own | `selection_fg` | `selection_fg` |

The Hover, Pressed and Selected fills are read through `Theme::hover_wash()`,
`pressed_wash()` and `selected_wash()`. On an opaque surface they are exactly the
palette steps above. On glass — over a wallpaper, or inside a floating layer that
frosts the workbench (a builder scoped with `Theme::for_floating()`) — they are
ink at alpha instead: `overlay_strong` for hover, then deeper for selected and
deeper again for pressed/open, so no state paints an opaque slab on the glass.
`pressed_wash()` is also the open/active fill (an open chip or icon button, the
terminal tab); an open icon button, a picker and an ordinary tab take `selected_wash()`. A
control with its own face (a Secondary button, a select) hovers through
`Theme::control_hover()` and presses through `control_pressed()`. The washes are for
faceless rows and controls.

Filled controls step their own role instead of the wash, because `surface_active`
over a primary, accent or danger fill changes what the button means while it is being
clicked:

| Ramp | Pressed fill | Used by |
| -- | -- | -- |
| `Wash` | `surface_active` | Ghost controls, neutral filled buttons, rows |
| `Selected` | `surface_hover` | A control already open/selected on `surface_active` — the ramp has no deeper step, so the press steps back and the movement is the feedback |
| `Action` | `action_pressed` | The primary action |
| `Accent` | `accent_pressed` | An accent-filled control |
| `Danger` | `danger_pressed()` | A destructive control |

The states are inherited from **named treatments**, never re-decided at the call
site. A component picks one `Lift` (`ui/style/control.rs`); it cannot name a state
colour, and `scripts/check_states.py` fails if it tries. Each one fades from whatever
the control already wears:

| Group | Treatments | Paints |
| -- | -- | -- |
| Wash | `Lift::state`, `Lift::wash` | the hover wash; with primary ink, or the control's own ink kept |
| Filled role | `Lift::action`, `danger`, `danger_soft`, `filled` | the role's own hover step |
| Accent wash | `Lift::accent(Soft \| Strong)` | the accent at a named strength |
| Translucent | `Lift::overlay`, `overlay_strong`, `glass` | ink at low alpha, for surfaces over the wallpaper |
| Ink only | `Lift::ink`, `ink_accent` | a text colour, no fill |
| Frame only | `Lift::edge`, `divider` | `border_strong` with no wash |
| Neutral | `Lift::inverse`, `dimmed` | an inverse swatch, a dim |

`.only_if(false)` holds a control still (disabled, or already selected), and
`Lift::default()` has no hover of its own for a control that only presses.

A filled face may also press by dimming (`.pressed()`, `PRESS_DIM`) where it has no
semantic pressed step to move to. That is one shared constant, never a per-call-site
colour, and it is the only press treatment outside the table.

**The Disabled Rule.** A disabled control is the same control at 64% (`DISABLED_DIM`), and
it is **non-interactive**: no pointer activation, no keyboard activation, no hover. It keeps
its face, edge and meaning, so a disabled Delete still reads as Delete. Never dim a control
that still works, and never leave a dimmed one clickable.

### Command System

The command palette is a first-class navigation surface.

640px wide, hung an eighth of the window from the top: a 52px search row over a line, 36px results, and
key hints in plain muted text. A result reads icon, name, muted project, then its age or shortcut at the
trailing edge as plain text, not a keycap.

Where a key does get a cap (`ui/kbd.rs`), the cap is 20px high with a 16px icon for a mark (`⌘`, `↵`, `↑`) or
12px text for a word or letter. Keys in one group sit 4px apart, their label 6px after, the next group 12px on.

- Default shortcut: `Cmd+K` on macOS, `Ctrl+K` elsewhere.
- Search commands, pages, sessions, files, and supported actions from one surface.
- Results are keyboard navigable.
- Commands expose shortcuts when one exists.
- Escape closes the palette and restores the previous focus target.
- Destructive commands require explicit confirmation.
- Commands must operate on the same underlying action handlers as buttons and menus;
  keyboard and pointer interactions must not create separate behavior paths.
- A chordless `command(…)` provides a palette route without a keymap row. That
  route does not by itself prove that the visible control or its workflow is
  keyboard accessible; verify the complete path.
- Every command draws an icon, and GPUI resolves it through the embedded asset source, so
  a path the source cannot find fails when the row is drawn. `every_command_icon_is_embedded`
  holds the whole registry against the assets that ship — add the missing icon rather than
  softening the reference.

### Context Menus

Context menus expose actions that are useful for the currently focused object.

- Prefer contextual actions over permanent icon rails.
- Menu order follows action importance, not implementation order.
- Destructive actions are visually separated.
- Menus use `surface_elevated` and the `elevation_2` shadow.
- Right-click and keyboard context-menu invocation must expose the same actions.

## Workbench Layout

### Shell

The canonical Orbit shell is:

**Navigation → Workspace → Context**

- **Navigation**: sidebar, project/session navigation, global destinations.
- **Workspace**: the primary editor, transcript, table, diff, or task surface.
- **Context**: optional right or bottom pane for details, review, activity, metadata, or
  secondary controls.

The workspace owns the visual hierarchy. Navigation and context should not compete with it.

**The workspace is one card on the canvas** (D31, 2026-12-16). The top bar is
the card's header; the chat or page, the docked terminal and the right dock are
panes inside it, split by the same 1px hairlines as before. The card is
`panel::RADIUS` (14px) and inset 8px from the window's top, right and bottom
edges and 8px to the right of the sidebar. The sidebar is not a box: it sits on
the window background with no corner, no hairline against the card and no
surface of its own. Over a full-window wallpaper one scrim dims the whole
window, gutter included, and the sidebar only frosts it. Its 6px resize handle rides the gap.

The window canvas is `background`; the card stands on `surface` with a 1px
`hairline` outline, so the card reads as one object even where the two fills
are a single step apart. The sidebar's resize handle rides the gutter and its
seam lies on the card's left outline, between the corners: invisible at rest,
it lights the card's own edge under the pointer instead of drawing a second
line beside the rail.

The header row has one centre line, `view::header_center`: the card's inset plus
half the 48px top bar, 33px at the default density. Whatever shares the row from
outside the card (the macOS window buttons, the sidebar toggle and history
arrows, the wordmark) is centred on it, as is the full-window Git bar, which has
no card. Never centre header chrome in a 48px box that starts at the window's
edge.

The shared top bar spans the card's top edge and paints nothing, so the card's
own fill rounds its two top corners. Each bottom corner belongs to whichever
pane touches it, so the outline never changes shape when a pane opens or
closes:

| Corner | Pane that rounds it |
| -- | -- |
| top-left, top-right | the card itself, behind the top bar |
| bottom-right | the right dock when open, otherwise the docked terminal, otherwise the chat or page |
| bottom-left | the docked terminal when open, otherwise the chat or page |

GPUI clips to a rectangle, not to a corner, so a pane that owns a corner rounds
every full-bleed background it paints there (`SurfaceExt::round_card_corners`,
to `inspector_inner_radius`) and keeps its content clear of the curve. Sidebar hidden, the card keeps its gap on the left
too; Git, Usage, Worktrees and a full-width Review fill the card.

Settings repeats the shell's shape with its own nav in place of the session
sidebar: the nav column is bare on the canvas (no fill, no edge; the wallpaper
is dimmed by the root's scrim and frosted here; its footer rule inset to the text
margin), and the section sits in a card of the same radius, outline, `surface`
fill and 8px gutter. That card clips to a rectangle, so a section never paints
a full-bleed fill at its corners.

### Zones

Each edge of the window answers one question. A new surface goes in the zone
whose question it answers; if it answers none, it is a page, a popover or a
dialog, not a panel.

| Zone | Answers | Holds today | Never holds |
| -- | -- | -- | -- |
| **Left** — sidebar | *Where is my work, and what needs me?* | Sessions grouped by project, flat or recent, with the status lane; the Search row (command palette); the Needs you queues, docked under the list | Details of one session, process output, anything that changes with the transcript's selection |
| **Centre** — workspace | *What am I doing now?* | The transcript and composer, or a full page (Files, Git, Usage, Worktrees, Settings) | Dashboards around the conversation: KPI strips and charts live on Usage |
| **Right** — context dock | *Tell me more about what I am looking at.* | One occupant of a shared slot: Explorer, Review, Subagents or session details | Navigation between sessions; a second, simultaneous dock |
| **Bottom** — process panel | *What is running underneath?* | The terminal (⌘J), tabbed, one PTY per tab | Conversation, review, or anything the agent says to the reader |

**The right dock is one slot.** Its occupants are mutually exclusive and share
one slide, one edge and one width family: Subagents borrows Review's docked
width, so trading the two never moves the chat's edge. When more than one is
open in state, the slot shows the first of **Explorer → Review → Subagents →
Details** (`right_dock_slide`). Contract, not yet built: the slot names its
occupant and lists the others that have content, so opening one never hides
another without a visible way back.

**The bottom panel spans the chat column, not the window.** The docks keep
their place beside it. Expanded, the terminal becomes a page of the column, like
Git or Usage. Full-window pages (Settings, Git, Usage, Worktrees) and a
full-page Review hide it.

**Context follows selection.** A right-dock occupant describes what the reader
selected — a file, a diff, a delegated child, the session — and carries at most
one primary action. It does not repeat what the workspace already shows.

**Attention belongs to the left.** Cross-session state (blocked, needs review,
failed, running) is read from the status lane, never from a separate store. A
view that gathers it groups rows the sidebar already has; it does not invent
counts. The shipped view is the sidebar's **Needs you** section (`attention.rs`):
four queues in the urgency order a collapsed header uses — Waiting on you,
Failed (unread), Needs review, Running — each a navigation row with its lane
glyph, name and `section_count`. Running's glyph is the rows' own spinner and
turns while the count is above zero, because the rows it counts may be folded or
scrolled away; the other glyphs are still. A queue with
nothing in it is not drawn, and the section is absent when all are empty; the
active queue keeps its row at zero so the way back never vanishes. A queue is
a filter, not a mode: it flattens the list like search, keeps the open session
in it, and clears on a second click or Escape. It is local-only.

It docks **below** the session list, above the footer, never above the list.

The footer under it is two quiet pieces of text and icons, no divider: on the
left, **Today** and the day's spend from pi's own per-request records
(`$7.71 · 26.4M` — cost, then tokens; `≥` when some requests carried no price,
tokens alone when none did), which opens Usage; on the right, Git (with its
activity dot) and Settings. Until today's sessions have been read, and whenever pi is
offline or reconnecting, the left side is the runtime status instead, so a
stopped pi is never hidden behind a spend figure.
A section that appears and disappears with live state must not move content the
reader is about to click: above a top-anchored list it shifted every session
row by its own height, so a row could slide under the pointer between a look
and a click and open the wrong session. Below the list, only the list's bottom
edge moves. The rule generalises: **live-state chrome goes where its arrival
moves nothing consequential**, and misclicking what does move (a queue row is a
reversible filter) must be harmless.

### Yield Order

As the window shrinks, zones give way in a fixed order so the conversation keeps its reading
width. The rule is one pure module, `app/window_fit.rs`; every caller asks it. The 720×640 minimum
window (`MIN_W`, `MIN_H`) at maximum UI size is the test.

| Window width | Layout |
|---|---|
| 1280px and up | Sidebar, conversation and right dock side by side. A dock leaves the conversation at least 400px |
| 960–1279px | The right dock floats over the conversation, under the same top bar |
| 720–959px | The sidebar hides too, and ⌘B opens it over the page |

1. **Terminal** shortens to keep the conversation's 320px, down to its 96px minimum, then closes.
2. **Right dock** floats. The composer moves clear of it while that leaves it 360px; otherwise the dock
   covers it, and typing closes the dock so the caret is never out of sight.
3. **Sidebar** opens over the page. Choosing a session, clicking the page or Escape closes it.
4. **Picker labels** in the composer shorten to icons.

- **A step is never a choice.** What the window did is not saved and does not change the reader's own
  setting (`sidebar_over` is not `sidebar_visible`; a pane keeps the width it was dragged to), so
  widening the window brings everything back.
- **Escape closes what floats** before it stops a run, and focus returns to the composer.

A full-page Review pane is the one deliberate exception to "the sidebar yields":
expanding Review opens the sidebar (settled, not slid), so switching sessions
stays one click away while the review owns the page.

### Sidebar

The sidebar is quiet infrastructure.

- Columns: icons and flat titles start at `sidebar_row_inset`; the text beside an icon starts one
  `sidebar_tile_gap` after it, and New session, search and project headers share both columns.
  Ages, shortcuts, counts and the section row's last glyph end on `sidebar_trailing_edge`. Align
  the glyph, not its button's frame.
- Rhythm: New session and search sit together, 34px apart like the session rows; a wider step
  parts them from the section label. Group headers carry their own space above, so
  `sidebar_list_gap` takes it off the gap.
- Default width: 284px; minimum 272px (the wordmark and titlebar controls must
  clear each other). A width the user dragged is kept.
- Icons are bare: 16px, no tile and no wash. A grouped session steps in 28px, past the tree
  guide that runs down the icon's centre. A header's disclosure chevron shows on hover, and
  stays while the group is folded.
- Order, top to bottom: wordmark, **New session**, search (each with its shortcut in plain muted
  text), the section row ("PROJECTS" and its count, then New project and the view options at the
  trailing edge, no rule), the list, "Needs you" on one flat `surface` plate (a quiet hairline
  instead in light palettes), footer. New session holds the selected wash on the new-task page.
- A state the reader may act on takes the place of the age: beside the title on a one-line row,
  at the end of the meta line on a flat card. It is ink and a glyph, with no fill behind it.
- Collapse/hide the sidebar before forcing the workspace to become cramped.
- Sidebar sections use whitespace and labels rather than excessive containers.
- An untinted project mark is neutral; only a tint the user picked adds a hue, to the mark and the
  name. Session titles under a project are regular `text_secondary`, and the open one is
  `text_primary`; a flat card's title is medium `text_primary` over a muted preview. Each kind of
  row keeps one weight, so a title never changes shape when the selection moves. Selection
  is the selected fill alone, at rest and under the pointer: no outline, no
  "current" badge and no heavier title repeat it. Keyboard focus
  has its own full-strength outline, including on the selected row. Resting rows
  stay unboxed, and provider marks keep their individual hover targets.
- A project group header carries a session count only when it is non-zero. A project
  with nothing in it already says so by having no rows under it.
- A session row's title line is its anchor and is always there. The sidebar view
  menu's **Show first message** toggle controls the preview below it (off by default,
  remembered across restarts in both grouped and flat lists). When enabled, it carries
  the whole first message: pi titles a session from that message, so the two often start the
  same way, but the title is capped at 80 characters and the row shows far fewer — the
  message line is the only place the ask reads to its end. The last line is the location strip —
  workspace and branch with `↑n`/`↓n` against its upstream. It appears only where it says
  something the list does not already say: in a flat list or search (no header names the
  workspace), and under a project header only for a session whose folder is not the
  header's. A branch is read per workspace folder, so repeating it on every row of one
  group told the reader the same thing down the list; the hover card still carries it.
  A grouped row with previews hidden is therefore one 28px line — title, status and age —
  and grows by one line for the preview and one for the location. The branch truncates
  last, and a divergence count appears only when it is non-zero.
- Every line of a session row is a truncating text run inside a flex row, with
  `flex_1 min_w_0 truncate` on the text itself. `truncate()` on a bare block collapses to
  its own ellipsis instead of filling the column.
- The list has three groupings: **Projects** (one group per workspace), **All
  sessions** (one flat list), and **Recent** (every pinned, open or running
  session, then the six most recent of the rest). Recent answers "what was I
  working on"; the other two answer "where is it".
- A session row's actions live on its right-click context menu, the same gesture every
  other row in the app uses. There is no hover-revealed `…` on a session row: the title
  owns the full line width. The project group header keeps its own `…` (and `+`) because
  a header is a section control, not a row.
- Active navigation uses `selection`, not accent color alone.
- Execution state lives in one **status lane**: a 16px slot at the leading edge of
  the row's state line (the title line under a project header, the project line in
  the flat list), so the list's activity is one vertical scan away instead of a
  word competing with every title. The lane paints one glyph — a spinner while
  running, a lock for an approval gate, a chat glyph for a question, a check when a
  result has been read, an eye when it has not, a cross for a failure or a dead
  process, a stop for an aborted run — and nothing at all for `Idle` / `Unknown`;
  the slot keeps its width either way so every row's text stays on the same x. Only
  the spinner moves. Attention states (blocked, needs review, failed) add words in
  place of the age, so colour is never the only distinction.
- A session whose turn settled while the user was not reading it keeps an **unread
  mark** on its row — a green eye plus "Needs review" until the session is actually
  shown in a foreground window, then a green check for the read result; a failed
  background turn keeps a red cross with a small amber corner dot. The mark is
  separate from the running, pin, and archive glyphs (it never replaces one). A
  collapsed project group is its header alone; the header's status lane shows the
  most urgent state among the rows it hides (blocked, unread failure, running,
  unread result), so collapsing never silences one. Selecting a row in a background window is not "shown": the mark survives
  until Orbit is frontmost with that session on screen. Shape and label both carry
  the state, so the marks remain distinguishable without colour.
- Session state may use semantic indicators, but decorative animation is forbidden except
  for the currently running session treatment already defined above.
- Sidebar width and collapsed state should persist per workspace/window when practical.

### Context Row

The foot of the composer's frame, under the input card (`ui/status_bar.rs`): where the work runs on
the left, what it is using on the right. One 44px row, on the new-task page and in a session.

- Left: project (new-task page only, since a session's is fixed and the top bar names it), branch,
  Work in. Remote work shows the host. All are 28px pickers. Menus open upward, and downward on the
  new-task page when the window is tall enough for its text size.
- Right: the context meter, once a session has context to measure. The quota is in the top bar only.
- It carries live state only. Anything that restates a control a few pixels above it belongs to
  that control, not here.
- **Ahead/behind counts appear only when they are non-zero.** `↑0 ↓0` is a row of arrows
  that says nothing; a clean branch shows its name alone.
- **Send hints appear only while a run is in flight.** Idle they restate the send button —
  a hint the user already acted on is instruction, not information. Running they carry the
  one thing the button cannot say: which chord steers the live turn and which queues a
  follow-up.
- **The quota lives in the top bar**, and nowhere else in the window. Its pill opens the usage popover,
  which holds a pane each for quota and MCP. With nothing metered the pill shows MCP state instead, as
  `MCP 5/5` with a dot; its label names the counts, so colour is never the only signal.
- **The "Work in" chip is always present in a session inside a repository.** It is not a readout of the default:
  it is the control that decides where the next task runs, and its rows include the places — a
  linked worktree, a new one, an existing folder, a remote branch, or a clone — that have no other
  affordance in the composer. At the main checkout it names the project; inside a worktree it names
  that worktree; on a broken worktree it says so instead of naming a branch. Outside a repository the
  chip is absent, and the plain folder chip takes its place; the new-task picker still offers
  cloning and folder selection outside a repository. Choosing a different location starts a task
  there; a running session is parked, and an idle session's transcript remains on disk. Creating a worktree opens a dialog. See
  `the_work_in_chip_is_absent_outside_a_repository` and
  `the_chip_names_the_project_at_the_main_checkout`.
- Workspace and branch chips yield before the row can crowd; the context indicator holds
  the right edge.

### Context Panes

Context panes are contextual, not permanent dashboard columns.

- Open when the current task benefits from additional information.
- Preserve the workspace's primary reading/editing width.
- Allow resizing.
- Remember size during the current workspace lifecycle.
- Close with Escape where appropriate.
- Do not duplicate information already visible in the workspace.

### Resizable Splits

Resizable panels use a small, low-contrast hit target around a 1px divider.

- Divider is visually quiet at rest.
- Hover increases contrast.
- Active drag uses the focus/interaction treatment.
- Do not animate layout during manual resizing.
- Persist useful split positions where doing so does not create surprising layouts.

### Workspace Presets

Three named shapes ship, reachable from the sidebar's view menu. A preset is a
**starting point, not a mode**: it sets all four panel sizes and opens the panels
it names, then gets out of the way. Dragging any panel afterwards is the user's
layout, and nothing re-applies the preset.

| Preset | Sidebar | Project tree | Review pane | Terminal |
| -- | --: | -- | -- | -- |
| **Focus** | 240px | closed | closed | closed |
| **Developer** | 248px | open, 300px | closed | open, 260px |
| **Review** | 220px | closed | open, 560px | closed |

**A preset is reversible.** Applying one saves the arrangement you built first;
the view menu then offers **Back to custom layout**, which restores it exactly.
Touching any panel after a preset ends the preset — the arrangement is yours
again, and there is nothing stale left to go back to.

**Named layouts** sit beside the presets. Saving captures the current arrangement
under a name; applying one restores that snapshot, and later edits never rewrite
it. A named layout is the user's own, so applying one leaves the custom slot
alone. Eight at most — past that the menu stops being a menu.

**The window has a floor.** It is 720×640. A preset opens panels; the window's width decides how they
are shown. See §Yield Order.

Sizes, open panels, sidebar visibility and collapsed workspace groups all land in
the same store a drag writes to, so a preset — and a hand-built layout — survive a
restart. Every field is read independently on load: a missing key keeps its
default, an unknown key is ignored, and a value with the wrong type or outside the
accepted range is dropped, so one corrupt field can never wipe a workspace. Every
preset value is inside that range, because a preset must never persist a size the
loader would silently drop.

## Desktop Interaction Model

Orbit should behave like a native desktop application rather than a responsive website.

### Keyboard-first Behavior

Every primary workflow must be possible without a mouse.

Minimum expectations:

- Command palette.
- Session navigation.
- Project/file navigation.
- Search.
- Focus movement between major panes.
- Open/close contextual panels.
- Submit/abort/steer agent runs.
- File operations.
- Diff navigation.
- Menu dismissal with Escape.
- Standard text editing shortcuts.

Composer controls currently have command or shortcut routes; the
`composer_controls_are_reachable_without_a_pointer` test covers agent controls
(model, thinking, workflow mode, access mode). A palette-only command can expose
an action, but it does not prove the visible control or complete flow is usable
without a pointer. Verify traversal, focus and operation separately and record
remaining gaps.

Do not invent custom shortcuts where standard macOS or Windows behavior already exists.

### Pointer Behavior

Pointer interaction should reveal information progressively.

- Hover reveals secondary actions.
- Selected objects retain their state after the pointer leaves.
- Tooltips explain unfamiliar icon-only actions.
- Never require hover to discover a destructive action.
- Avoid permanent action rails when row-level actions can remain contextual.

### Native Text Behavior

Text fields and editors should follow platform expectations:

- Standard selection behavior.
- Standard copy/paste/cut.
- Shift-based range extension.
- Double-click word selection.
- Triple-click line selection where supported.
- Platform-standard modifier keys.
- Correct focus and caret behavior.

## Motion System

Motion communicates state; it does not decorate the interface.

Motion is layered. A surface never picks a duration — it picks a **role** — and every
interaction the pointer or keyboard can produce answers through the **interaction
layer** rather than with a colour swapped on a single frame. States defined without
transitions read as reduced motion even when the setting is off, which is why the layer
is a contract and not a polish pass.

The roles, the primitives (`crates/orbit-pi/src/motion/`), the three-way preference and
the interaction layer that composes them all ship. Every hover and press in the app goes
through the layer.

### Roles

These are the durations for one-shot UI transitions, in `theme::tokens::Motion`.
Chart reveals and morphs use the separate data-visualisation cadence below:

| Role | Duration | Band | Used for | Status |
| -- | --: | -- | -- | -- |
| `Instant` | 50ms | 0–80ms | Press acknowledgement, focus, simple visual feedback | Shipped for shared animated button presses; focus remains immediate |
| `HoverIn` | 100ms | 80–120ms | A hover arriving: quick, so the control answers the pointer | Shipped |
| `Interaction` | 150ms | 120–160ms | Selection, menu appearance, tooltips | Shipped |
| `HoverOut` | 200ms | 160–220ms | The same hover leaving: slower, so a pointer crossing a list leaves a soft trail | Shipped |
| `Layout` | 200ms | 160–220ms | Panel open/close, disclosure, dialog entrance, contextual transitions | Shipped |
| `Travel` | 260ms | 220–320ms | A surface moving as a whole, composer dock, send morph | Shipped |

`Interaction` is Zed's own value (`AnimationDuration::Fast`; `Instant` is
`AnimationDuration::Instant`), so a surface ported from Zed keeps its cadence. `Layout` is Orbit's: Zed's
`Slow` is 300ms, which reads as hesitation on a workbench panel. `Travel` is Orbit's
too: a card crossing 200px in 150ms reads as a teleport, and in 260ms it reads as
travel.

- **Easing is part of the role.** `Interaction`, `Layout`, and `Travel` decelerate
  (ease-out quint); the two hover roles decelerate more gently (ease-out cubic), because
  a quint curve is most of the way there in two frames and a 100ms fade would read as a
  snap; `Instant` is linear (it is feedback, not travel). Nothing bounces, nothing
  overshoots.
- **Streaming is not a role.** Content updates are driven by incoming state and must
  not introduce layout animation; nothing animates text position.
- **`Travel` moves a card, never a row.** Press, focus, and selection are
  bounded by `Interaction` and a hover by `HoverOut`; only a floating surface, or a control that changes both
  size and meaning, may travel.

### The interaction layer

Interactive surfaces share their state treatments and transitions rather than deciding
them per component. A control that already carries its resting look takes
`.lift(&theme, Lift::…)`; one whose two ends the caller names takes `motion::hover`.

| Interaction | Where it applies | Role | What moves | Reduce Motion |
| -- | -- | -- | -- | -- |
| Hover in | row, button, icon button, menu entry, header chip | `HoverIn` | fill and ink crossfade out of the painted value | both swap at once |
| Hover out | the same | `HoverOut` | the same fade in reverse, from what is on screen | both swap |
| Menu highlight | picker, palette and dialog rows | `HoverIn` / `HoverOut` for the pointer | the highlight's fill and edge fade with the pointer; an arrow key's highlight lands at once, so holding the key never lags | swap |
| Tooltip appearance | shared tooltip | `Interaction` | opacity only, after the platform's tooltip delay | the card appears at once |
| Press | button, icon button, chip, segment | `Instant` | the pressed ramp; the toolkit offers no transform for a box, so a press cannot scale | the ramp still applies |
| Release | the same | settle | back to rest, no overshoot | snap to rest |
| Focus | field, row, card, dialog | `Instant` (not built) | the ring appears at once; the control reserves that 1px border at rest so no layout moves | ring appears at once |
| Selection | row, tab, segment | `Interaction` | selected wash and ink crossfade, on top of the hover's own fade (`motion::control` owns both) | swap |
| Disclosure | chevron, expandable section | `Interaction` | the chevron turns a quarter turn (`helpers::disclosure_chevron`); the section's height snaps. In the transcript the opened content fades in on the chevron's own clock (`fold_arrival`), and a "show more" fold fades only the lines it adds; closing is immediate | rotation completes instantly, content and height land at once |
| Copy confirmation | transcript copy controls | `Interaction` | the copy glyph and the check cross-fade in one fixed slot (`copy_confirm_icon`) | the glyph swaps at once |
| Picker caret | chip, dropdown trigger | `Interaction` | the trailing caret points down at rest and turns a half turn to point up while the menu is open (`helpers::dropdown_chevron`); the menu opens below the trigger | rotation completes instantly |
| Switch | settings toggle (`ui::switch`) | `Travel` | the knob slides 12px and the track crossfades from `border_control` to `accent` | the knob jumps |
| Menu / popover open | anchored card, context menu | `Interaction` + travel | fade plus a 6px travel out of the anchor edge, as one card; `anchored_popover_at` (a context menu at the pointer) fades only, because it has no edge. A menu beside its row travels sideways out of it (`popover_enter_from` with `LeftCenter`); a hover card (`anchored_hover_card`) has no entrance, because the pointer opens one after another down a list | the card appears at once |
| Dialog open | modal card | `Layout` | the card fades in over the scrim; it cannot scale for the reason below | the card appears at once |
| Page open | Files, Git, Usage, Worktrees, the expanded terminal, a Settings section | `Layout` | only the page's content fades, in place, over the card's own canvas (`motion::arrive`); the card, its gutter and the nav beside it never move | the page is painted opaque at once |
| Notification dismissed | toast card | `toast::FADE` (180ms) | the card fades where it stands, then leaves; the pointer still over the stack does not hold it | the card leaves at once |
| Panel open / close | sidebar, side pane, explorer, terminal, Git | `Layout` | the panel's own width; chips on its edge ride the same curve | panels snap |

Shipped for the sessions sidebar, the side pane, the Explorer, session details and the
bottom terminal strip through `motion::panel::slide`, which keeps a closing panel mounted and
eases the extent that clips it, so the content is uncovered rather than squeezed. A panel
that is closed and at rest leaves the tree entirely. `Anchor` picks the axis and the edge
together — `Left`/`Right` animate a width on a row, `Bottom` a height on a column.

A **page** is not a panel: opening Git, Usage, Files, Worktrees or an expanded terminal
replaces the whole column, so there is no neighbour to take a width back from. `motion::arrive`
fades the page's content only, in place, over the card's own canvas — the card, its gutter and
the Settings nav never move. It does not travel, because the surface it replaced is gone on the
same frame and gpui cannot cross-fade an element that no longer exists: what arrives is a fade
in, not a dissolve between two pages. `an_arrival_fades_without_moving_the_surface` holds that
down.

A **dock tab switch** is deliberately still instant. It swaps between transcripts (Review's
diff and a delegated child's), and the transcript is exempt from every entry animation.
| Send morph | composer submit | `Travel` (state) + `Interaction` (hover) | while idle, the disabled square grows into a labelled Send button when a draft becomes sendable and folds back when cleared; width and label share a retargetable transition. While a turn runs, Stop occupies the empty slot and a draft exposes the named send lanes | the end state is drawn immediately |
| Composer dock | first send from the new-task page | `Travel` | the composer leaves the page's centered column for the session's: the space below it closes, the column widens from 800px to the panel, the project picker folds away, and the transcript's ink fades in, all on one clock (`new_task::settle`) | the session frame is painted on the frame of the send |

Four rules hold across the table:

- **One answer per interaction.** Every surface uses the shared treatment. gpui's own
  `.hover(…)` and `.active(…)` styles swap on one frame and stay inside `src/motion/`,
  where they serve Reduce Motion.
- **Interruptible.** A reversal restarts from the last painted value, never from the
  role's start. That is why a retargetable primitive carries a generation key: a fresh
  element id snaps the value back to `from`.
- **Motion never gates the action.** The new state is committed before the frame is
  requested, so a suppressed or interrupted transition cannot swallow a click.
- **Press, focus, and selection never exceed `Interaction`, and a hover never exceeds
  `HoverOut`.** Only a surface
  that moves across the window, or a control that changes size and meaning, may use
  `Travel`.

`anchored_popover` supplies its entrance motion. `modal_card` supplies the
modal frame, not an animation: callers compose it with entrance motion, as in
`dialog.rs`. Neither helper alone establishes the complete focus and dismissal
contract.

Two cells above are shaped by the toolkit rather than by taste, and both are recorded
because a future upgrade can reopen them:

- **A press cannot scale.** gpui 0.2.2 has no transform for a box: `with_transformation`
  is an `Svg` method and `Style` carries no transform field. A press therefore reports
  through its ramp — a real but quiet state change — instead of shrinking by 1.5 %.
- **A fade owns its control's background.** `motion::hover` and `motion::fade` paint
  over a `.bg(…)` set on the same element. A chosen row passes its fill with
  `Hover::chosen`, or it loses its selection.
- **A focus ring cannot fade unless it is reserved.** A ring that is absent at rest
  costs a 1px border the moment it appears, which moves every sibling. A control that
  wants the fade reserves the border at rest and fades its colour.

### Primitives

Every treatment above resolves to one of these primitives, kept together in
`src/motion/` so a call site composes them rather than inventing a curve:

- **`Transition`** — `from` / `to` / `started` / `generation`. `retarget()` samples the
  value currently on screen and fades from there, so a reversal resumes instead of
  snapping. `SectionHover` in `transcript_view.rs` is the shape it generalises.
- **`Lift`** (`motion/lift.rs`) — a hover, press and menu highlight for a control that is
  already styled. It reads the resting fill, ink and edge off the control and keeps its
  fade in the element's own state, so two controls that share an id under different
  parents never share a fade.
- **`follow_group`** (`motion/group.rs`) — an icon in a button, or an action hidden in a
  row, that answers the hover of the control it sits in. The control publishes its fade
  while it paints its children, so both run on one clock.
- **`Travel`** — fade plus an offset out of an anchor side, for popovers and dialogs.
- **`bezier(t, x1, y1, x2, y2)`** / **`ease_out_quint`** — the easing curves;
  `chart::ease` resolves through `bezier`, every `Motion` role through `ease_out_quint`.

A frame-driven primitive owns its own start instant and is sampled at paint; it does
not start a timer that competes with the display. Each exposes its curve as a pure
function, so the shape is asserted without a window: monotonic, bounded, settle exact,
and identical at 60, 90, 120, and 144 Hz.

### Data visualisation

Charts do not use the transition roles. `theme::tokens::chart` owns their
cadence — `DRAW` 900 ms, `MORPH` 500 ms, `REVEAL` 1100 ms — and their symmetric
cubic easing. A chart reveal is the data arriving, not a control changing state,
so the durations sit deliberately outside the `Motion` bands and must never be
used for chrome. A test asserts they stay longer than every transition.

### Reduce Motion

Reduce Motion is a property of the role, not of each call site: `Motion::duration`
returns zero when motion is suppressed, so a transition collapses to the new state
instead of disappearing. A looping affordance keeps its glyph and drops the motion.

The preference is three-way — `System`, `Reduced`, or `Full` — and **the in-app
choice is authoritative**:

| Setting | macOS Reduce Motion | Result |
| -- | -- | -- |
| `System` (default) | off | motion |
| `System` (default) | on | suppressed |
| `Reduced` | either | suppressed |
| `Full` | either | motion |

`System` is the default, so a user who turns Reduce Motion on system-wide does not have
to find Orbit's switch. `Full` exists because the OS value can arrive without a
deliberate choice — a migrated profile or a preset — and an app-level setting the user
changed on purpose must not be silently overruled in the other direction either.

The OS read is `NSWorkspace.accessibilityDisplayShouldReduceMotion` on macOS, cached
and re-read at launch and whenever a window becomes active: the preference can only
have changed while the user was elsewhere. Linux and Windows expose no equivalent read,
so `System` and `Full` both resolve to motion there and `Reduced` is the only way to
suppress it.

Surfaces read `theme.reduce_motion()` and never the raw preference, so the three-way
resolution happens in exactly one place — `MotionPreference::suppresses_motion` in
`theme.rs`. Settings → Accessibility names the source in force ("Following the system",
"Motion suppressed", or "Animating anyway — the system asks for reduced motion"), so the
resolved state is never a guess. A legacy `reduce_motion: bool` in `ui.json` migrates to
`Reduced`, and both keys are written for one release so a downgrade keeps the choice.

### Loops

Loops report live state, with one documented decorative exception for the
new-task backdrop below.

- **State loops (allowed):** the running-session shimmer (a session is running), the
  spinner and refresh glyph (work is in flight), the streaming pulse (output is
  arriving). Each freezes or stops when the state it reports ends, and each honours
  Reduce Motion.
- **One wait, one indicator:** a visible button that carries the refresh arrow turns
  that arrow (`refresh_glyph`, or `Button::loading` with `REFRESH_ICON`) for as long as
  its work runs. No second spinner appears beside it or in its place. A spinner is for
  work with no visible refresh button, such as a refresh chosen from a menu. A read that
  can finish within a frame keeps the arrow turning for about 650ms so the click shows.
- **The one non-state loop:** a wallpaper's artwork effect (the dither field over a
  picture) animates in the foreground with **Full** motion; the plain page never does. The screen drifts so dots cross their Bayer thresholds
  a few at a time (~2% of the cells a second), and light crosses the monogram on a
  twenty-second pass. In **System** and **Reduced**, the field holds a static frame.
- No other decorative looping animation. No parallax, no overshoot, no bounce; a
  critically damped spring is allowed only where the interaction layer names one.
- Loading animation must communicate actual work, not elapsed time.

### Motion Rules

- **A surface picks a role, never a number.** A one-shot UI transition uses
  `Motion::<role>.duration(&theme)`; charts use their separate cadence.
- **Never call `.nominal()` outside `theme/tokens.rs`.** It skips the Reduce Motion
  guard, and the guard belongs to the role rather than to the call site.
- **Never hand-roll a state transition at a call site.** A hover, press, focus, or
  selection treatment that is not in the interaction layer is a second answer to a
  question the layer already answers; add it to the layer instead.
- **Interruptible, always.** Reversing mid-flight resumes from the painted value; a
  transition that restarts from `from` is a snap with extra steps.
- **Motion never gates an action.** The new state is applied even if the frame never
  paints.
- **Do not animate large areas when a small state transition is sufficient.** A hover
  fades a wash; it does not move the row.
- **Nothing animates on first paint of existing content.** No stagger-in, no list
  entrance, no scroll-triggered reveal.
- **The transcript is exempt from every entry animation.** Its motion is the stream;
  a word-level fade on arriving text is part of the stream, not an entrance. Content the
  reader opens there is a disclosure, not an entry: it fades in place at its final height,
  and only after their own toggle (`MessageScrollerState::just_toggled`). A row scrolled
  back into view, a session switch and a streaming answer never replay it.

## Agent Interaction States

Agent activity is a core product state and must be visually legible without relying on color.

### State Model

`SessionStatus` (`app/session_status.rs`) is the shipped model. Every state resolves
into one **status lane** — a 16px slot at the leading edge of the row's state line —
and each lane carries a glyph, and where it matters a word, so colour is never the
only signal:

| `SessionStatus` | Lane | Glyph | Words |
| -- | -- | -- | -- |
| `Idle` | Idle | — | — |
| `Running` | Progress | turning spinner | — |
| `Retrying` | Progress | turning spinner | — |
| `Compacting` | Progress | turning spinner | — |
| `WaitingApproval` | Blocked(Approval) | lock | "Needs approval" |
| `WaitingInput` | Blocked(Input) | chat | "Needs input" |
| `Completed` (read) | Done | check | — |
| `Completed` (unread) | UnreadDone | eye | "Needs review" |
| `Failed` | Failed | cross | "Failed" |
| `Failed` (unread) | UnreadFailed | cross + amber corner | "Failed" |
| `Stopped` | Stopped | stop | — |
| `Disconnected` | Failed | cross | "Failed" |

The lane keeps its width whether or not it paints, so every row's text starts at the
same x and a state change never reflows the list. "Read" and "unread" are separate
from execution on purpose: reading a result does not undo its completion.

Streaming is not a state in this table — it is what `Running` looks like while
content arrives, and it is bounded by the rules below.

### Streaming

Streaming should feel continuous without causing the interface to jump.

- Coalesce frequent updates.
- Preserve scroll position unless the user is already following the bottom.
- Never steal scroll position from a user who has manually scrolled upward.
- Keep the composer stable while output streams.
- Tool activity should update in place rather than repeatedly creating new cards.

### Tool Activity

Tool calls are operational information, not decorative chat bubbles.

- Group related activity when appropriate.
- Show tool name, meaningful status, and relevant output.
- Collapse verbose output by default.
- Make failure states immediately discoverable.
- Allow expansion without leaving the current session.
- Preserve a compact representation in long transcripts.
- An expanded command's input and output share **one recessed code plane**
  (`code_bg`, the same treatment a markdown code block takes), divided by a
  hairline. Sections read top-to-bottom — command, then output — the way a
  shell transcript does; they are not stacked cards, and each carries its
  label and copy control on one shared axis.

### Approval

Approval requests are high-priority contextual states.

- Clearly state what requires approval.
- Provide the available actions explicitly.
- Do not hide the approval action inside a generic menu.
- Keep the underlying session context visible.
- Restore focus to the session after the decision.

## Transcript and Conversation UX

The transcript is one workspace surface, not the definition of the application.

### Message Hierarchy

Separate:

- User intent.
- Agent response.
- Tool activity.
- System/session state.
- Approval/input requests.

Avoid making every item look like a chat card.

### Long Sessions

Long transcripts must remain scanable.

- Virtualize long lists.
- Preserve stable message anchors.
- Use compact metadata.
- Collapse verbose tool output.
- Provide in-transcript find.
- Do not repeatedly repaint unaffected content.
- Keep timestamps and secondary metadata visually subordinate.
- A message footer reads time, then the `↑in ↓out` metric, then its actions (copy,
  regenerate, export, rewind or fork), each from the message's own edge. The
  latest row keeps its actions in view; every earlier row shows only the time and
  metric at rest, and its actions fade in with the row under the pointer
  (`motion::follow` on the row's no-fill fade, `footer_actions_on_hover`). Each of
  those actions also has a keyboard path (⌘⇧C, the palette's rewind, fork and
  export commands), so none is hover-only.

### Composer

The composer is a primary work surface.

- Use `input::composer_radius` (fixed 16px) and the composer surface; frost it
  under the floating-glass rule, falling back to opaque when unavailable.
- Keep the input visually distinct from the transcript without making it look like a
  floating SaaS widget.
- **The new-task page is the same composer in the middle of the page.** There is no second
  composer and no second page template: the chat column with an empty transcript centers the
  column it already owns, at `new_task::COMPOSER_MAX_W` (800px, still narrowing with the
  window) instead of the session's, which fills the panel. It is centered by *weight*, not measurement — the
  transcript's slot above takes 44 % of the free space and a spacer below takes the rest —
  because the composer's height moves with its content and the UI scale. Nothing is drawn
  above it: no headline, mark, or card. The field and its context explain the task.
- **An input card on a frame.** The frame is the canvas with a quiet edge; the input card on it is
  `composer_fill` with a `border_strong` edge and the card shadow, and covers the frame's outline so the
  two draw one silhouette. The context row is the frame's foot. The cards stacked above the
  composer take the frame's fill, so together they read as one panel.
- **A conversation fills its panel.** Messages, cards and the composer share one width,
  `transcript_view::conversation_width`: the panel less 20px a side, or less the navigation rail's gutter
  on both sides once there is room for it. Never give the composer a width of its own.
- **One toolbar line.** Add, access, workflow, then model, thinking and a 32px round Send. On a narrow
  column access and workflow show their icons alone; only when that still cannot fit does the
  send half wrap.
- The project picker is a keyboard button: Tab reaches it, Enter/Space opens the picker, and Escape
  returns focus. The edges stay steady while the input is focused; the caret indicates text focus.
- **The first send docks it.** One `Motion::Travel` (260ms) carries the composer from the page's
  centered column into the session's: the gap below it eases to nothing, the column widens from
  800px to the panel, the project picker folds away, and the transcript's ink fades in. All four read the same
  role and easing, from `new_task::settle`, so the page cannot arrive in pieces. The slide uses a
  gentle cubic ease-out and starts on the first visible frame, rather than expiring before paint.
  Reduce Motion paints the session frame on the frame of the send. A session resumed from the sidebar
  never animates: it was never on this page. See `the_send_transition_is_continuous_at_both_ends`
  and `reduce_motion_docks_the_composer_on_the_frame_it_sends`.
- Commands and file mentions remain content tokens.
- Access and workflow stay visible at every composer width. When space is tight,
  the mode controls wrap above the model, thinking and send controls rather than disappearing.
- Primary submit/stop controls remain discoverable.
- Model, thinking effort, access mode, and workflow mode should be available without
  turning the composer into a control dashboard. Four chips is the ceiling at rest, and
  each one carries a rule for when it is not on the row at all:
  - **Access mode** shows its name only when it is *not* `AccessMode::default()` (Full
    access). At the default the chip keeps the glyph alone and names the mode on hover:
    the label is the warning, and the default is not a warning. The rule reads the mode
    and never the open picker, so opening a picker cannot resize the row.
  - **Thinking effort** is absent unless the active model reports a ladder with a choice
    in it. `can_choose_thinking` (`available_thinking_levels.len() > 1`) is the single
    predicate behind the chip, the ⌘T shortcut, and the palette entry, so the three can
    never disagree about whether the picker has options.
  - **Workflow mode** and **model** stay on the row in every state; both are the live
    state of the run.
  - **Fast** is absent unless the active model has a fast rate Orbit can ask for
    (`fast_rate`, also behind the palette row). It is the one chip past the ceiling, because
    it changes what the run costs, and only OpenAI models have it. Its label carries the cost
    (`Fast 2×`), never the tip alone, except in a narrow column, where the bolt stands alone.
    It sits before the model. Off, the bolt is an outline; on, it is filled and gold
    (`flash-filled`, `warning`), as a favorite's star, with no check or button fill, so the
    row does not move.
  - **Steer** appears only while a run is in flight with something to send.
- **The model picker is one searchable list, not a dashboard.** Search, then a quiet
  horizontally scrolling scope rail (All, Recents/Favorites, then provider chips); the
  selected provider scrolls to the rail's centre, and the rail's left/right edge shadows
  grow over the first 28px of travel instead of switching on. Every chip carries its mark —
  the provider's brand icon, or the shared grid/clock/star glyph for All/Recents/Favorites.
  Provider-grouped one-line
  rows carry the model name and its context window, with the provider mark and name stated
  once in the group header. The current model keeps the row fill and an accent check;
  favorites keep a filled gold star (`star-filled`, `warning`, as a starred repository in
  the Git panel); an outline star only appears on hover for the rest. A row that is in Recents also reveals an
  **×** before the star, which takes it off that list (`shift-delete` from the keyboard). A **Recommended**
  (accent) or **Default** (neutral) badge sits before the star; Recommended has no star glyph
  of its own, because here a star means a favorite. In the thinking picker the same badges follow
  the level's name on its own line, so the hint below keeps the full width. The footer is a
  single quiet count, not a repeated key legend. Arrow keys, Enter, and Escape still work
  without the legend. Long names truncate; the full provider/id is the row's tooltip.
- Advanced controls belong behind contextual disclosure when they are not needed. A
  control that disappears keeps a usable keyboard path; a palette route alone
  does not establish that the complete workflow is accessible.
- Attachments sit in one tray above the input, one chip per item (image, file, or
  collapsed paste) with its own always-visible remove button — a chip large enough to
  read a file name is large enough to delete by accident. The tray names its count and
  offers one **Clear** action only once it holds more than one chip; a single chip is its
  own explanation. Every chip leads with the same 20px slot — the image thumbnail, or the
  file type's devicons mark — so the three kinds line up and a file never reads as a bare or
  undersized mark. The mark is drawn bare: no tinted square is painted behind it. The chip
  is already the highlighted surface, and a second rounded square behind a glyph whose art
  is itself a box reads as an avatar monogram rather than a file icon. Glyph artwork also
  sits off-centre inside its font cell, so the mark is nudged by its *ink* (the text
  system's typographic bounds) rather than centred by its line box. When no Nerd Font or no
  glyph is available the slot carries the type's short label (`MD`, `PDF`, `ZIP`, …) on a
  tinted square instead, stepped down for longer labels. Chip text sits in one line box at
  `line_height(1.)`, the same box every button uses, and the chip's insets are symmetric, so
  the mark and the path share one centreline with balanced edges. Chips are buttons by role (button radius, hairline, elevated surface),
  never pills, and a chip's hover describes the item while its remove button names the
  removal.

## Explorer and File UX

### Explorer

The file tree is a navigation instrument.

- Prefer indentation and whitespace over nested cards.
- A file open in the viewer uses `surface_selected`; during inline rename the
  row uses `surface_active` for editing. An unselected keyboard-cursor row uses
  `overlay`, and an unselected, non-cursor row gets hover treatment. The tree's
  rows track focus but do not reserve a ring edge yet.
- Git status uses semantic indicators plus text/icon where necessary.
- Hidden files remain controlled by an explicit setting.
- Directory expansion should be keyboard accessible.
- Quick-open should complement, not replace, the tree.

### File Editor

The editor is a primary workspace.

- Code uses the mono token family or user-selected code font.
- Tabs remain compact.
- Dirty state is visible without overpowering the filename.
- Save/conflict states are explicit.
- Binary, oversized, and non-UTF-8 states must be honest and actionable.
- Editor chrome should remain quieter than the code itself.

### Diff

Diffs prioritize comprehension.

- Added/removed content is differentiated by semantic treatment and non-color cues.
- In Orbit and Orbit Light one wash runs the whole line, gutter included. Other palettes keep
  a lighter gutter.
- File-level metadata remains compact.
- Actions are contextual.
- Line numbers and code remain the strongest visual anchors.
- Do not wrap every hunk in a card.

## Git and Review UX

Git surfaces should feel like workbench tools rather than dashboards.

- Branch, status, changed-file count, and review state use compact metadata.
- Changed files form a navigable list.

## Data Visualization

Charts are information surfaces, not decoration.

- Use one accent ramp for a single series.
- Multiple series use neutral differentiation or semantic colors only when the data
  requires categorical distinction.
- Never introduce arbitrary colors merely to make a chart visually richer.
- Grid lines remain subordinate.
- Tooltips provide exact values.
- Axes and units must be explicit.
- Missing data is represented as missing, never zero-filled without a documented reason.
- Hovering a point may reveal detail but must not permanently alter layout.

## Empty, Loading, and Error States

### Empty

An empty state explains:

1. What is empty.
2. Why it may be empty.
3. What the user can do next.

Avoid decorative illustrations in core workbench surfaces.

### Loading

Loading states represent actual asynchronous work.

- Prefer skeletons only where the final structure is known.
- Prefer progress/status text for agent and process work.
- Do not show indefinite spinners for operations whose state can be described.

### Error

Errors must be actionable. Use `helpers::error_state` when no resolving control
is adjacent; its card answers three questions in order:

| Slot | Carries |
| -- | -- |
| `title` | What failed, in the user's terms ("Could not update providers") |
| `detail` | The underlying message, wrapped — never truncated, never a raw code |
| `hint` or `action` | What to do next: a button when there is something to press, otherwise one sentence that names the step |

- State what failed.
- Preserve relevant context.
- Explain the next available action.
- Avoid generic "Something went wrong" as the only message.
- Never fabricate recovery state.
- Distinguish connection/process errors from user-action errors.
- An error a user cannot read is not an error message: `runtime_error` wraps
  rather than truncating, and no error surface carries a bare string.
- An **inline** error is legitimate where the control that resolves it is on the
  same row or in the same footer — a validation line under a field, a provider
  row's error beside its Remove button, a dialog's error above its actions.
  Anywhere else it is the card, because a string with no adjacent action is a
  dead end.

## Accessibility

Accessibility is part of the component contract.

- Every interactive element must have an accessible name, role and relevant state.
  The shared components set the role and state; `.tip(…)` names an icon-only
  control, and a switch or dialog takes its name as an argument. `INTENT.md`
  (*Screen readers (#151)*) lists the known limits, which are not exemptions
  from the requirement.
- Focus must remain visible.
- Do not encode meaning with color alone.
- Maintain sufficient contrast for text and controls.
- Hit targets must remain usable at compact density.
- Keyboard navigation must reach all primary functionality.
- Tooltips cannot be the only way to access essential information.
- Respect reduced motion.
- Dynamic agent state changes should be announced appropriately without flooding the
  accessibility tree.

## Component Contracts

Every reusable GPUI component must define its applicable contract; the presence
of a contract does not mean the current implementation has already satisfied it:

```text
Component
├── anatomy
├── variants
├── states
├── keyboard behavior
├── pointer behavior
├── focus behavior
├── accessibility semantics
├── motion and reduced motion
├── loading, error and empty states where applicable
├── bounds, clipping and long-content behavior
└── data contract
```

A component is not considered complete when it only has a visual default.

### State Matrix

Every interactive component resolves its states through
`interaction::InteractionState` (see §Interaction System). At minimum a component
accounts for:

- default (`Rest`)
- hover (`Hover`)
- focus — a `focus_ring` ring on keyboard focus only
- active/pressed (`Pressed`)
- selected (`Selected`)
- disabled (the same control at 64%, non-interactive)
- loading (the spinner/shimmer roles; must not shift layout when it resolves)
- error (semantic role **and** a word or icon)
- destructive (separated from the primary action; never the default focus)
- keyboard navigation (the same states, reached without a pointer)

A component that defines its own colours or radii for these states is incomplete,
even if it looks right: it has forked the contract.

## Card Budget

Cards are reserved for conceptually singular or elevated objects.

Use cards for:

- composer
- metric board
- important grouped information
- floating/contextual surfaces

Prefer hairlines, whitespace, indentation, and hover states for:

- navigation
- transcripts
- tool activity
- file trees
- dense tables
- lists
- settings rows

Never build:

```text
card → card → row → card → button
```

If hierarchy can be communicated through spacing and typography, do not add another container.

## Design Tokens and Theme Architecture

All visual values must flow through the theme system.

- Never hardcode colors in components.
- Never hardcode semantic state colors where a theme role exists.
- Add a semantic role when a new visual meaning is required.
- Keep palette-specific values inside `Palette` / `Theme`.
- Components consume semantic roles rather than palette implementation details.
- User-selected fonts remain part of the supported theme/configuration system.
- New components must work across dark and light palettes before being considered complete.

### Token Naming

Prefer semantic names:

```text
background
surface
surface_secondary
surface_elevated
surface_hover
surface_active
border
border_subtle
text_primary
text_secondary
text_muted
text_disabled
accent
accent_hover
accent_pressed
accent_fg
accent_text
selection
selection_fg
focus_ring
success
warning
error
error_hover
info
```

Specialized roles (`code_bg`, `syn_*`, `overlay`, `border_strong`, `toggle_knob`)
exist alongside the vocabulary; they are read through the same `Theme`.

Avoid component-specific color names such as:

```text
blue_button
dark_card
orange_row
```

Semantic tokens allow the same component grammar to survive palette changes.

### Anatomy

Four tiers, one direction. A surface reads tier three or four, never tier one.

```text
Palette      per theme id, raw hex             theme.rs
   ↓
Theme        the 40 semantic roles            theme.rs
   ↓
tokens       geometry · state · motion        theme/tokens.rs
   ↓
frames       shared component shells          app/helpers.rs
```

- **`Palette`** holds raw values only and is never read by a surface.
- **`Theme`** is the only thing a surface paints from: `theme.surface_hover`,
  `theme.text_secondary`, `theme.focus_ring`.
- **`tokens`** maps those roles onto geometry, state and motion:
  `DynamicSpacing::Base08.px(&theme)`, `panel::RADIUS.px(&theme)`,
  `InteractionState::Hover.fill(&theme)`, `Motion::Interaction.duration(&theme)`.
- **`frames`** are the shared shells: `button_frame`, `icon_button_frame`,
  `input_field_frame`, `context_menu_surface`, `modal_footer`, `empty_state`.
  A new surface composes these; it does not re-derive their geometry.

### Palettes

Fourteen palettes, two modes, one design system. Geometry is shared across all of
them; `themes_for(mode)` is the single ordering both the gallery tiles and the keyboard
handler resolve through.

| Appearance | Palettes |
| -- | -- |
| Dark | Orbit, Orbit Darker, Orbit Carbon, Orbit Cobalt, Orbit Azure, Flexoki, Orbit Onyx, Operational |
| Light | Orbit Light, Orbit Azure Light, Orbit Paper, Orbit Contrast, Flexoki Light, Operational Light |

`AppearanceMode::System` follows the OS appearance live; an explicit Light or Dark
choice ignores it. The choice and the remembered palette per appearance both persist.

These families share the non-color component grammar in the Orbit design skill.
Components must resolve semantic roles from the active `Theme`, not reuse the Azure
reference colors in this document. Appearance also provides a Default accent plus
Blue, Coral, Orange, Lime, Shu, Kaki, Sakura, Matcha, Asagi, Ruri, Fuji, Kogane,
Ume and Gin. Accent overrides change interaction roles independently of the selected
palette; the named custom accents also derive the text-selection and inline-code washes.
They never recolour `surface_selected`: a selected row stays the palette's neutral step
under any accent, so the open session or file is not an accent-tinted slab.
Wallpaper and its optional extracted accent are separate appearance choices. Validate
actual text, state and focus contrast against the resolved theme, including overrides;
selection of a family does not guarantee every possible combination is verified.

### Geometry reference

Spacing scales with UI font size and the Spacing Density setting; other values
follow their own tokens. Radii are fixed pixel values; no preference changes
them.

| Role | Value | Token |
| -- | -- | -- |
| Control radius | 6px compact / 10px standard | `button::radius(size)` |
| Input radius | 10px | `input::RADIUS` |
| Chat composer radius | fixed 16px | `input::composer_radius` |
| Card and panel radius | 14px | `panel::RADIUS` |
| Menu / popover radius | 16px | `ElevationIndex::ElevatedSurface` |
| Modal radius | 16px | `modal::radius` |
| Row / menu-entry radius | 8px | `list_item::RADIUS` |
| Badge radius | 4px | `Badge` |
| Menu entry | 28px | `context_menu::entry_height` |
| Pointer target | 24px or more | `ButtonSize::target_spill` |
| Control heights | 16 / 18 / 24 / 28 / 32px | `ButtonSize` |
| Icons | Hugeicons Stroke Rounded (1.5px stroke) for standard controls; 16px; 14px for chevrons and compact buttons, 12px for status marks | `IconSize`, or `ButtonSize::icon_size` inside a button |
| Type | 11 / 12 / 13 / 14 / 16px | `TextSize` |
| Spacing | 1, 2, 3, 4, 6, 8, 12, 16, 20, 24, 32, 40, 48px | `DynamicSpacing` |
| Separators | 1px | `BORDER_WIDTH` |
| Focus ring | 3px outside, or 2px inside | `focus_ring_outside`, `focus_ring_reserved` |
| Motion | 150 / 200 / 260ms | `Motion` |

### Verification

The token layer is asserted, not assumed. A palette or role that breaks a rule fails
these tests, which run over every shipped palette:

- Colour — `every_theme_has_readable_foregrounds`,
  `interactive_and_muted_foregrounds_clear_aa`,
  `selection_rows_keep_their_metadata_readable`,
  `every_theme_holds_its_surface_grammar`.
- Interaction states — `interaction_states_never_collide` (hover, pressed and selected are
  three different colours in all fourteen palettes).
- Motion — `motion_roles_fill_the_spec_bands`,
  `motion_collapses_to_nothing_under_reduce_motion`,
  `the_motion_preference_resolves_in_one_place`.
- Micro-interactions — the layer's adoption gate, landing with it:
  `every_control_state_resolves_to_a_role`, `a_reversal_resumes_from_the_painted_value`,
  `a_spring_settles_without_overshoot_at_any_refresh_rate`,
  `a_disclosure_measures_at_the_current_width`, `travel_moves_a_card_never_a_row`,
  `popovers_enter_through_the_chokepoint`.
- Geometry — `default_settings_resolve_to_zeds_default_pixels`,
  `elevation_shadows_separate_floating_surfaces`.

`scripts/check_motion.py` enforces the negative rules mechanically: no animation
types its own duration, no file outside `theme/tokens.rs` calls `.nominal()`, no two
glyphs swap where one should turn or cross-fade, and no menu opens through the hover
card's helper, which has no entrance.
`scripts/check_states.py` enforces that a call site does not name a state colour, which
is the same contract one layer down. `scripts/check_hovers.py` fails on any
`.hover(|s| …)`, `.active(|s| …)` or `.group_hover(…)` style outside `src/motion/`, since those swap on one
frame.

A change to this file that is not also a change to those tests is a wish, not a rule.
The micro-interaction set is the one deliberate exception: it is the gate the
layer must pass before it is called shipped, not a description of today.

## Quality Bar

A new Orbit surface is ready when:

- Its hierarchy is understandable within a few seconds.
- The primary action is obvious without being visually loud.
- Hover, focus, selection, disabled, loading, and error states are defined.
- Keyboard interaction is supported.
- The surface works in both dark and light themes.
- No unnecessary cards, borders, gradients, or shadows were introduced.
- Content remains readable at Orbit's compact density.
- Long-running or streaming states do not cause layout instability.
- Color is not the sole carrier of meaning.
- All colors and dimensions come from the design system.
- The surface feels native to the existing workbench rather than like a separate mini-product.

## Design Non-Goals

Orbit should not become:

- a web dashboard translated into GPUI;
- a ChatGPT clone;
- a glassmorphism interface;
- a neon AI interface;
- a card-heavy SaaS admin panel;
- a permanently animated interface;
- an IDE clone with unnecessary chrome;
- a collection of disconnected page-specific design systems.

The goal is not maximum visual novelty.

The goal is a coherent native workbench whose interaction quality, information density,
performance, and visual restraint make long agent sessions feel natural.

## Do's and Don'ts

### Do:
- **Do** read every color, size, and radius from `theme::get(cx)`; add a role to
  `Palette` when a new semantic need appears so all fourteen palettes stay legible.
- **Do** use hairlines and whitespace to separate sections; reserve rounded bordered
  surfaces for objects that are conceptually singular (composer, metric board, popover).
- **Do** keep control heights on the `ButtonSize` scale (22 / 28 / 32px) so a
  900px-tall window shows 15+ table rows.
- **Do** mark unavailable data in words ("Cost unavailable"): zero and unknown are
  different facts.
- **Do** pair color with a non-color signal (↑/↓, icon, label) for any state.

### Don't:
- **Don't** introduce a second accent hue; categorical series use one accent ramp
  (100% → 62% → 40% → 22% wash) plus neutral inks.
- **Don't** wrap every row in a card, nest a card inside a card, or use a card where a
  hairline-separated section reads better.
- **Don't** use display fonts, decorative gradients, glass, glow, or emoji in the
  chrome.
- **Don't** animate decoration except for the documented new-task backdrop loop.
  One-shot UI transitions use a `Motion` role and confirm state changes; chart
  reveals and re-scales use the separate chart cadence.
- **Don't** write a transition inline at a call site, and don't leave an interactive
  state with no transition: an instant swap next to a faded one is two answers to the
  same question.
- **Don't** show a metric the underlying data cannot support — no invented latency,
  cost, or retry counts.
- **Don't** ship a chip that appears in every state "just in case". Give it a rule for
  when it is absent, and make that rule read the state the chip describes rather than a
  neighbouring control's open state.
- **Don't** give a control a permanent row merely to announce its own default. The access
  chip drops its label at Full access, and the MCP chip is absent while every server is
  connected. The "Work in" chip is an exception: at the main checkout it provides access
  to other working locations.
