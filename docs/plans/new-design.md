# Plan: Orbit new design

**Status (2026-12-22):** all six phases built, not released. Branch `feat/orbit-new-design`, cut from `main` at `0b97b91e`.

**Source:** OpenPencil, `orbit-app-design.fig` (kept outside the repo). Seven
pages: Screens, Components, Design system, Settings screens, Git screens, Cards
and popups, Motion. Almost every board has a dark and a light version. Node ids
below refer to that file.

## 1. What this is

A restyle of the whole app onto one neutral, quieter design system. It is mostly
not a feature change: the queue, approvals, quota, MCP, Git, Usage and Settings
screens it draws were checked against the code, and their features already ship.

Three things behave differently:

1. The window adapts in four fixed steps, down to 720px wide (§7).
2. Eight button styles become six, and nothing clickable is under 24px (§5).
3. Editing an item beside its page uses a drawer, which Orbit does not have (§9).

**Goals:** match the boards in dark and light; keep one owner per component
(`crates/orbit-pi/src/ui/`); keep every current feature reachable.

**Non-goals:** new Git, Usage or agent features; new icons; removing palettes;
changing wallpaper or glass behaviour; any web UI.

**It fails if** a feature disappears because a board did not draw it, if text
drops under 4.5:1, or if streaming and scrolling get slower.

## 2. Approaches

| | How | Trade-off |
|---|---|---|
| **A. Tokens, then components, then screens (chosen)** | Change values in `theme.rs` and `theme/tokens.rs`, then the `ui/` owners, then each screen | The app looks half-converted between phases, but it runs after each one and most of the change lands in few files |
| B. Screen by screen | Finish one screen at a time | Each screen looks finished sooner, but shared components need two styles at once |
| C. New UI behind a setting | Build beside the old UI | Safe rollback, but doubles about 60k lines of view code |

A fits because `ui-component-layer.md` already gave every element one owner.

## 3. Decided: the new colours replace Orbit and Orbit Light

Decided 2026-12-21. Orbit has 14 palettes, and the design draws one pair under
the names **Orbit** and **Orbit Light**, which belong to the coral pair today.

- Orbit and Orbit Light take the new colours and become the default for new
  installs, which start on Orbit Azure today.
- Saved choices keep working, so anyone already on Orbit gets the new look.
- Coral stays available as an accent colour.
- The other 12 palettes keep their colours and get the new shapes.

Rejected: adding the new pair under new names. The picker would grow to 16 and
its names would not match the design.

## 4. Phase 1: foundations

Boards: Foundations `5478` dark, `7997` light. Edges and shadows `33323`.
(All ids carry the prefix `1754343298:`.)

Files: `theme.rs`, `theme/appearance.rs`, `theme/tokens.rs`, `assets.rs`.

### Colour roles

| Design | `Theme` role | Dark | Light |
|---|---|---|---|
| canvas | `background` | `#111111` | `#FAFAFA` |
| surface | `surface` | `#161616` | `#FFFFFF` |
| raised | `surface_secondary` | `#1B1B1B` | `#FFFFFF` |
| overlay | `surface_elevated` | `#1D1D1D` | `#FFFFFF` |
| hover / selected / pressed | the three washes | white 4 / 7 / 9% | black 4 / 6 / 8% |
| control, hover, pressed | new `control` roles | white 3 / 5 / 7% | `#FFFFFF`, `#FAFAFA`, `#F5F5F5` |
| border_subtle / border / border_strong | same | white 5 / 6 / 8% | black 6 / 8 / 10% |
| border_control | new | `#6F6F6F` | `#8F8F8F` |
| text / secondary / muted / disabled | same | `#F5F5F5` `#C8C8C8` `#9A9A9A` `#636363` | `#262626` `#515151` `#686868` `#A3A3A3` |
| accent, action | same | `#F5F5F5` on `#262626` ink | `#262626` on `#FAFAFA` ink |
| accent_text (links, running) | same | `#50A2FF` | `#1447E6` |
| focus | `focus_ring` | `#737373` | `#8A8A8A` |
| danger | new | `#E2202B` | `#E2202B` |
| success / warning / error | same | `#00D492` `#FFB900` `#FF6467` | `#007A55` `#A84500` `#C10007` |
| code keyword / string / number | syntax roles | `#C3A6F0` `#8CC8A8` `#E0B072` | `#6B3FB8` `#1F6A45` `#7F5206` |
| series 1 to 4 | `data_color` 0 to 3 | `#338CED` `#E76624` `#00A888` `#D28E05` | `#257DE0` `#F47230` `#00B894` `#F2A600` |

Status wash, border and faint alphas, diff washes and shadows are design
variables. Read them from the file when implementing; do not eyeball them.

### Geometry

| | Today | New |
|---|---|---|
| Corners | 4, 6, 8, 12, 16 | mark 4, small 6, item 8, control 10, card 14, panel and composer 16 |
| Button heights | 16, 18, 22, 28, 32 | 24, 28 (default), 32 |
| Interface text | 14 | 13/20; reading text stays 14/22; small 12/16; label 11/16 |
| Titles | 16, 18, 20 | section 16/24, page 20/28, semibold |
| Interface font | IBM Plex Sans | Inter; code stays Lilex |
| Spacing | 1 to 48, 13 steps | 2, 4, 6, 8, 12, 16, 20, 24, 32, 48 |
| Card and control edge | 0.2px frame | 1px line plus a 1px inner highlight |

### Steps

- [x] Move Coral's colours into `AccentColor`, which currently borrows them from
      `ThemeId::Orbit`. Test that Coral looks the same before and after.
- [x] Give `ORBIT` and `ORBIT_LIGHT` the values above and make them the defaults
      in `AppearancePrefs`, `Theme::default`, `Theme::dark` and `Theme::light`.
      A saved palette must still win over the new default.
- [x] Make `hover_wash`, `selected_wash` and `pressed_wash` transparent ink on
      every surface, not only on glass. Move the direct reads of
      `surface_hover`, `surface_active` and `surface_selected` onto them. Orbit
      Contrast keeps its solid steps.
- [x] Update `Radius`, `TextSize`, `HeadlineSize`, `ButtonSize` and the elevation
      shadows. Keep the user's font size and density settings working.
- [x] Draw the edge highlight as an inset `BoxShadow`; GPUI already supports it.
- [x] Make Inter the default font without overriding a saved font. **Add Inter
      italic files first:** the bundled Inter has none, and transcripts use italics.
- [x] Update the tests that pin the old rules: `default_palettes_ship_the_agreed_tokens`,
      `accent_carries_chroma` (the new accent is neutral on purpose) and
      `every_theme_holds_its_surface_grammar`. Do not weaken a contrast test.

**As built:** ink states apply to the Orbit pair only, so the other palettes keep
their colours. Dark overlay and error, and light muted and success, moved a shade for
contrast. The new roles with no user yet (`control`, `border_control`, `danger`, the
status washes, the series colours) arrive with their components in phase 2.

**Check:** `cargo test -p orbit-pi --bin orbit-pi theme`, `cargo check -p orbit-pi`,
then open the app on both new palettes, one untouched palette and a wallpaper.

## 5. Phase 2: shared components

Boards: Controls `5888`, Navigation and containers `6472`, Data and feedback
`6871`. Component page `4396`.

| Component | Owner | Change |
|---|---|---|
| Button | `ui/button.rs` | Six meanings: Primary, Secondary (absorbs Outline), Tertiary (absorbs Glass and Tinted), Ghost, Destructive (solid red), Quiet destructive (was Danger). 13px medium, 14px icon, 10px side padding |
| Icon button | `ui/button.rs` | 28px, 24px in dense toolbars |
| Picker | `ui/chip.rs` | Quiet, outlined and header chips become one |
| Badge | `ui/chip.rs` | Badge and Pill become one, five tones |
| Field, text area, select | `ui/field.rs` | 32px, radius 10, visible label, error text below |
| Checkbox, radio | `ui/choice.rs` | Neutral fill, `border_control` edge |
| Switch | `ui/switch.rs` | On is neutral, not green |
| Segmented control | `ui/button.rs` | `segment` fill, choices fade in place |
| Nav, session, menu, list rows | `ui/row.rs`, `ui/menu.rs` | Radius 8 or 10, one set of washes |
| Tabs, table, tree, diff | `ui/tab.rs`, `table.rs`, `tree.rs`, `diff.rs` | Lines between rows, no stripes; full-width diff washes |
| Popover, menu, dialog | `ui/popover.rs`, `ui/dialog.rs` | Radius 16, floating shadow, dialog footer band |
| Toast, alert, empty, progress | `ui/toast.rs`, `banner.rs`, `feedback.rs` | Every status has its own icon |

- [x] Change one family at a time and move its call sites in the same commit.
      About 160 call sites use a button size under 24px, and each needs its
      container checked for fit.
- [x] Focus: a 3px neutral ring outside the control with a gap, for keyboard only.
      It must not move the layout.
- [x] Keep `Banner` as the owner of alerts; do not add a second component.

**Check:** `python3 scripts/check_ui_owners.py`, `check_ui_layers.py`,
`check_states.py`, `check_hovers.py`, `check_keyboard.py`; the `screenshot_tests`
and `switch_tests` modules; then each control by mouse and keyboard.

**Built (2026-12-21).** Differences from the table:

- A select is 28px outside forms, so toolbars and filters keep their height. Settings
  selects are decided in phase 5. (Later: one height per row, 28px in toolbars and 32px
  in Settings, forms and dialogs. See `DESIGN.md`, Buttons.)
- Dense buttons keep their size and grow only their pointer target to 24px, so no
  container had to be laid out again.
- The composer header kept 24px controls until phase 3.
- Chart series colours are not changed; they belong with Usage in phase 5.
- Not checked: a live window, a wallpaper, and each control by hand.

## 6. Phase 3: window, sidebar and conversation

Boards: New task `7746`, Conversation `10933`, Running `11940`, Review and
terminal `11452`, Command palette `14537`, light versions beside them.

- [x] **Shell** (`app/view.rs`): the card sits 8px inside the window, radius 16,
      with a 48px top bar.
- [x] **Sidebar** (`app/sidebar.rs`): 284px by default, a dragged width is kept.
      32px rows. New session and Search are plain rows without tinted tiles.
      A session needing attention shows its state where the time was.
- [x] **Top bar:** place and title on the left, tools on the right.
- [x] **Composer** (`composer.rs`, `app/view.rs`, `app/new_task.rs`): input card
      raised on a context row holding project, branch, work-in and context or
      quota. Narrow version `11407` shows icons only for access and workflow.
- [x] **Transcript** (`transcript_view.rs`): quieter user bubble, plain tool
      lines, output card only for commands, changed-files card, footer icons.
- [x] **Queue:** restyle the list above the composer and the queued lines in the
      transcript.
- [x] **Review and terminal** (`sidepane.rs`, `terminal.rs`): panes split by one
      line inside the same card.
- [x] **Command palette** (`command_palette.rs`).

**Check:** existing composer, sidebar, titlebar and new-task layout tests; then
in the app: new task, stream a reply, queue two follow-ups, stop, open Review and
terminal together. Compare streaming and scroll with `docs/performance-baseline.md`.

**Built (2026-12-22).** Differences from the boards:

- The conversation and its composer fill the panel, by request; the boards draw a 760px column.
- Search stays a working filter for the session list, not a button; ⌘P still opens the palette.
- The quota shows in the top bar only, by request; the boards put it on the context row and MCP in the
  bar. MCP state takes the pill only when no provider reports usage.
- Send hints stay on the context row while a run is live, and the queue count stays beside Stop.
- Inline code keeps its chip ([#168](https://github.com/imrj05/orbit-pi/issues/168)), the message footer
  keeps `↑35.8K ↓8.2K`, and changed files show their file icon: Orbit does not record there whether a
  file was added or modified.
- The project disclosure arrow shows on hover, and stays while a project is folded.
- Palette sessions keep the chat icon; the palette does not load project logos.
- Not checked: a live window, a wallpaper, streaming and scroll against
  `docs/performance-baseline.md`, and the light boards, which were not read exactly.

## 7. Phase 4: how the window gives way

Board: Layouts and migration `7193`. `DESIGN.md` already promises this order;
only the sidebar step exists, and it hides below 880px, which the 960px minimum
window never reaches.

| Window | Behaviour |
|---|---|
| 1280 and up | Sidebar, conversation and right panel side by side |
| 960 to 1279 | Right panel floats over the conversation |
| 720 to 959 | Sidebar hides and opens on top with ⌘B |

- [x] Put the rule in one pure function that takes the window size and open panels
      and returns the layout. Test 719, 720, 959, 960, 1279 and 1280.
- [x] Use it everywhere `main_area_width` and `sidebar_shows` are used today.
- [x] Order: terminal shrinks then closes, right panel floats, sidebar hides,
      picker labels shorten. Widening restores what the user had open, and an
      automatic change is never saved as their choice.
- [x] Floating panels close with Escape, return focus and never cover the caret.
- [x] Lower the minimum window from 960 to 720 in `main_window.rs` last.

**Check:** drag the window through every step, at the largest text size and with a
wallpaper on.

**Built (2026-12-22).** Details the board leaves open:

- The composer moves clear of a floating panel while it keeps 360px. Otherwise the panel covers it, and
  typing closes the panel.
- Side by side, a right panel leaves the conversation at least 400px.
- Escape closes a floating panel before it stops a run.
- Git's title bar drops the folder name and the Pull and Push words below 860px.
- The terminal cannot reach its closing step at the 640px minimum height, even at the largest text size.
- Not checked: dragging a real window through the steps, and a wallpaper.

## 8. Phase 5: Settings, Git, Usage, cards

- [x] **Settings** (`app/settings.rs` and the `*_ui.rs` pages): 248px sidebar,
      720px column, 66px rows, one card per group. All 17 sections are drawn on
      page `20584`; General, Appearance and MCP are also on `6`.
- [x] **Git** (`git_panel/`): two cards on the canvas, tabs under the title.
      Changes `12289`, the other six tabs on page `20589`.
- [x] **Usage** (`usage/`): `12755`. Series colours always sit beside a name.
- [x] **Approvals and questions** (`approval_bar`, `render_ask_card`): `26709`.
- [x] **Usage limits, MCP and Context popups:** `26925`.
- [x] Changed wording goes through `locales/en.yml` and
      `scripts/check_i18n.py --sync`. Settings descriptions were shortened, so
      expect many strings and retranslation.

**Check:** the settings, Git, usage and ask tests, `check_i18n.py`, and every page
once in dark and light.

**Built (2026-12-22).** Differences from the boards:

- Settings keeps every row and option Orbit has. Only the wording the boards shorten changed, so some
  pages carry longer descriptions than drawn. Selects keep the width of their value.
- Skills and Subagents are two cards, as drawn. A subagent's own form keeps its grouped cards.
- Plugins keeps its install row in the toolbar, and Permissions its section order.
- Git keeps tinted initials for authors without a photo: they tell people apart in a list. The stash
  form keeps its switch.
- Usage keeps the sections below the drawn page (Summary, Spotlight, Breakdown, the year). Charts are
  neutral in the Orbit pair and keep the accent in the other palettes.
- The context card names tokens, not the percentage, which is on the meter that opens it.
- Not checked: a running window, a wallpaper, and GitHub's tabs with a signed-in account.

## 9. Phase 6: motion, drawer, finish

- [x] **Motion:** the six timings already match the app. Only check the menu,
      message and dialog entrances against `40075`.
- [x] **Drawer** (`ui/drawer.rs`, new): the design uses it to edit an MCP server.
      This is the only new component. Build it for MCP first; reuse it only if it
      works well there.
- [x] Rewrite the matching parts of `DESIGN.md` and
      `.agents/skills/orbit-design/SKILL.md`; add a decision after D32 in
      `INTENT.md`; update `README.md` and the changelog.
- [x] Final `cargo clippy -p orbit-pi --all-targets -- -D warnings`.

Docs for a rule change in the same commit as the rule, not only here.

**Built (2026-12-22).**

- Timings, menus, messages, tooltips and cards already matched the board. Nine backdrops dimmed at
  once instead of over 150 ms; every backdrop now goes through `ui::dialog::scrim_tint`.
- The drawer is 400px, not 360px: the MCP form has longer help text than the one drawn. On Windows and
  Linux it starts below the window's buttons.
- A click on the page closes the drawer only while the form is unedited. The board does not say.
- The scope stays two radio rows, which name both choices, instead of the board's one checkbox.
- The drawer is used for MCP only. The remote host and provider forms are still dialogs.
- Not checked: motion by eye in a running window, and the drawer on Windows or Linux.

## 10. Where the design and the app disagree

Calls made for the plan. Each can be overruled.

| Found | Call |
|---|---|
| Light `success` is 4.46:1 on a selected canvas row and 4.30:1 when pressed; light `text_muted` is 4.46:1 when pressed. The design asks for 4.5:1 | Darken both slightly until the contrast tests pass |
| Menus move 4px in Foundations, 6px in Motion | 6px; Motion is the more detailed board |
| Limits read "left" on one board and "used" on another | Keep "used", as in the real popup |
| The Orbit swatch has a blue dot but the accent is neutral | The swatch shows the real accent |
| Two General settings buttons say "Action" | Placeholder text; keep today's labels |
| Not drawn: onboarding, Explorer viewer, remote host dialogs, menu-bar panel, subagent panel, sidebar attention queues, saved layouts | Keep them and restyle them from the shared components |
| Windows and Linux window buttons are not drawn | Keep today's, in the new 48px bar |

## 11. Order and risk

Phases run in order, one commit or more each, and the app must run after every
phase. Phases 1 and 2 go together before any release, because the new corners look
wrong on old components. Phase 4 can ship later on its own.

| Risk | Guard |
|---|---|
| 12 untouched palettes inherit new shapes and washes | Theme tests run over all 14 |
| Smaller default text upsets people | The text size setting still scales everything |
| Larger buttons overflow dense toolbars | Check at largest text size and compact density |
| Layered shadows slow long lists | Shadows on cards and controls only, never on list rows |
| `main` changes the same large files | Rebase at the end of each phase |
