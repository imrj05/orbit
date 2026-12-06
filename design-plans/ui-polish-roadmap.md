# Orbit UI polish: from "functional" to "clean, detailed, consistent"

Written against: `192b3fb3` (feat/menubar-usage-panel), app v0.2.23
Rendered evidence: the running `Orbit Pi.app` v0.2.23 (default dark palette, 15px UI
font, 100% density), captured 2026-12-05 on the new-task page, a session transcript,
Settings → General, Usage, and Git → Changes.
Reference set: six dark dashboard shots (a CRM settings/storage page, an analytics
dashboard, an AI-analysis modal, reports and segments lists).

This is a plan for an executor with no other context. Read
`.agents/skills/orbit-design/SKILL.md` and `DESIGN.md` before any phase. Every change
must hold in **all fourteen palettes** (Identity Rule) and pass
`cargo test -p orbit-pi --bin orbit-pi theme` plus `scripts/check_states.py`,
`check_motion.py`, `check_ui_layers.py`, `check_ui_owners.py`.

---

## 1. What the references do that Orbit doesn't

The references aren't more decorated than Orbit. They're *more systematic*. Six
habits make them feel "clean and detailed":

| # | Reference habit | What Orbit shows today |
|---|---|---|
| H1 | **Three visible planes.** Canvas → panel → card, each one clear step lighter, with a hairline on the card. You can always tell what's grouped. | Settings page canvas is near-black, nav is `surface`, cards are a faint step above the canvas. On Usage and Git the planes almost merge. The structure is there but the steps are too small to read. |
| H2 | **One type ladder used everywhere.** Muted uppercase small section labels ("ANALYTICS", "PERSONAL SETTINGS") → 14px row text → 16–18px card titles → large KPI numerals. | Several ladders: sidebar uses "All sessions 255 ───" (sentence case + count + rule), Settings nav uses "SETTINGS" uppercase, Settings content uses sentence-case "This machine", Usage uses a bold "Summary" with an inline sub-caption. Same job, four looks. |
| H3 | **One accent with one job.** Purple marks *the* selected nav row (fill + edge bar), *the* primary button, and *the* chart series. | The accent barely appears. Green does most of the visual work: toggles, the "Connected" dot, check pills, deltas. The primary send button is a grey disc. Nothing says "you are here" or "this is the main action". |
| H4 | **Same-height controls in one row.** Tabs, filters, and buttons in a toolbar all share one height and radius. | Top bar mixes a coloured VS Code logo, a chevron, stroke icons, a "5h 3%" meter, and a ring. Usage toolbar mixes filter chips, a time label, and text buttons. Git tabs and the branch button differ in height. |
| H5 | **Secondary detail is quiet until needed.** Row actions are one `⋯`, metadata is a single muted line, and badges are small tinted pills. | Every assistant turn shows six always-visible footer icons plus token counts. Each session row has three lines (title, preview, location), a status pill, and an age. It's dense, and each piece has about equal weight. |
| H6 | **Nothing clips mid-glyph.** Every overflow ends in an ellipsis. | Sidebar titles and previews cut off mid-letter with no ellipsis ("…sample data for|", "…user http://l"). The Settings nav shows "Remote ho:" because the Experimental badge squeezes the label. |

**Why it feels inconsistent:** Orbit already has the tokens (`DynamicSpacing`,
`TextSize`, `Radius`, `ElevationIndex`, semantic roles, `src/ui/` owners). What it
lacks is **role-level recipes**: "a section label", "a KPI tile", "a toolbar row",
"a selected nav row". Each surface assembles those from raw tokens itself, so each
one lands slightly differently. That's the same diagnosis as
`docs/design-system-audit.md` §2: the gap is adoption, not construction.

**Don't copy:** the floating rounded app frame in the shots (a marketing-mockup
convention, wrong for a native window), the CRM's purple as a universal colour
(Orbit has 14 palettes with their own accents), or decorative gradients.

---

## 2. Proven findings (contract + rendered + one correction)

| # | Problem | Evidence | Proposed change | Scope | Confidence |
|---|---|---|---|---|---|
| 1 | Sidebar session-row lines clip mid-glyph with no ellipsis. | Contract: `DESIGN.md:981-983` says every line of a session row is a truncating run with `flex_1 min_w_0 truncate`, so it must end in an ellipsis. Code: `app/sidebar.rs:2455-2470` applies it. Rendered: v0.2.23 sidebar, titles "Service details sample data for", "PostgreSQL roadmap feature ir" and every preview line hard-cut at the same x (≈271) with no ellipsis. The ellipsis is laid out past the visible clip, so some ancestor of the row's text column is wider than the sidebar's visible width. | Bound the session row's content column to the sidebar's visible width (find the ancestor between the sidebar list and the row that lacks `min_w_0`/a definite width, or the right gutter it overruns), so `truncate()` ellipsizes inside the clip. | Sidebar session rows (all three lines, all groupings). | Medium. The contract and the symptom are certain; the exact ancestor still has to be found. |
| 2 | The Settings nav label "Remote hosts" is unreadable ("Remote ho:") because the Experimental badge takes the row's width. | Contract: SKILL.md §Rows: "In a dense list, status words take the quiet `experimental_tag`, not the warning badge." Also: keep localized text inspectable. Code: `app/settings.rs:836-838` adds `experimental_badge` to the nav row. The page header already shows it (`settings.rs:1227`) and explains it (`settings.rs:1254`, `remote_hosts.experimental_note`). Rendered: Settings nav shows "Remote ho:" next to an amber outline pill. | Remove the badge from the nav row (`settings.rs:836-838`). The section header already carries the badge and the note, so the meaning is still said where it is explained. | Settings nav only. The header badge stays. | High |

Rejected candidates (no binding contract, or more than one valid fix): the top-bar
VS Code brand mark (brand marks stay faithful by rule), "+8396.2%" deltas
(data/behaviour, not design), Usage token bars in neutral ink (`data_color` is
model-identity, not token kind), and the always-visible transcript footer (needs a
product decision, see Phase 4).

---

## 3. Phased plan

Each phase is one coherent PR. Phases 0–1 are fixes; phases 2–5 are **design
decisions the user must approve first**, because they change the look across every
palette (the SKILL says to preserve the identity unless a redesign is requested).
Record each approved decision in `DESIGN.md` and the orbit-design SKILL in the same PR.

### Phase 0 — Remove visible breakage (findings 1 and 2)

1. `crates/orbit-pi/src/app/sidebar.rs` (session row builder, ~L2380–2560)
   - Change: make the row's text column's width resolve to the visible sidebar width.
     Walk up from the `session-preview` div to the list item and the sidebar `list()`
     container; add `min_w_0()` / `w_full()` where a flex child is missing it, or
     remove the horizontal overflow that pushes the column past the clip.
   - Preserve: one-line runs, status/age slot on the title line, tooltips with the full text.
   - Verify: at the default 248px sidebar width and at its minimum, every title,
     preview, workspace and branch line ends in "…" inside the panel. Nothing is cut mid-glyph.
2. `crates/orbit-pi/src/app/settings.rs:836-838`
   - Change: drop `.when(section == SettingsSection::RemoteHosts, …experimental_badge…)`.
   - Preserve: the header badge (`:1227`) and the note (`:1254`).
   - Verify: the nav reads "Remote hosts" in full in English and in the longest
     locale (`de`, `ru`). Update any test that asserts the nav badge
     (`rg "experimental-badge" crates/orbit-pi/src`).
- Checks: `cargo check -p orbit-pi`, `cargo test -p orbit-pi --bin orbit-pi sidebar settings`.
  Then open the app (`bacon run`) and look at both lists.

### Phase 1 — Make the three planes readable (H1) — needs approval

- Decision: in **dark** palettes, widen the `background → surface → surface_elevated`
  steps so a card reads as a card on a page without needing its hairline. Target is
  the Visible Step Rule's floor *plus* headroom (for example ≥1.08:1 per step instead of 1.045).
  Light palettes are already legible; check them, don't change them.
- Owner: palette values in `crates/orbit-pi/src/theme.rs`; the rules in
  `DESIGN.md` §Colors and SKILL §Colour roles. No component changes. Cards
  already resolve through `card_surface` / `ElevationIndex`.
- Preserve: muted ink ≥4.5:1 on every new step (Contrast Rule), the hover ≠ selected
  rule, and glass behaviour (the floating alpha is re-derived from contrast).
- Verify: Settings General, Usage, and Git in Default dark, one non-blue dark palette,
  and Operational. Cards visibly separate from the page at arm's length.
- Checks: `cargo test -p orbit-pi --bin orbit-pi theme` (extend the step assertion to the new floor).

### Phase 2 — One type ladder (H2) — needs approval

- Decision: add **role recipes** (not new sizes) in `crates/orbit-pi/src/ui/style/text.rs`.
  This is proposal 1 in SKILL §Type, geometry and scale:
  - `page_title` — `TextSize::Large`, Semibold, `text_primary`
  - `section_label` — `TextSize::XSmall`, Medium, `text_muted`, one casing everywhere
    (pick uppercase *or* sentence case, not both)
  - `row_title` / `row_meta` — Default/Medium and XSmall/`text_muted`
  - `kpi_value` — `HeadlineSize`, `num_font()` tabular
- Adopt in this order: the sidebar group header ("All sessions 255"), the Settings nav
  "SETTINGS" label and the content section titles ("This machine", "Updates"), Usage
  card titles ("Summary", "Tokens", "Activity"), and Git tab bar labels.
- Preserve: the user's UI font size and density scaling (recipes call the tokens, never px).
- Verify: screenshot all four surfaces. Any group label looks the same wherever it appears.
- Checks: `cargo check -p orbit-pi`, `python3 scripts/check_ui_owners.py` (the recipes get one owner).

### Phase 3 — Give the accent one clear job (H3) — needs approval

- Decision: a selected navigation row (sidebar session, Settings nav, Git/Usage tabs)
  = `selected_wash()` **plus** a 2px leading indicator in `accent`. That's the
  reference's "you are here" mark, expressed through Orbit's own role, so each palette
  keeps its own accent. The sendable composer button uses `action` (it already grows
  into a labelled action. Check that its idle disabled state doesn't read as the resting look).
- Owner: `crates/orbit-pi/src/ui/row.rs` (`RowState` / nav row) for the indicator, so
  every nav list inherits it. Don't paint it per surface.
- Preserve: hover ≠ selected, no focus ring (product decision), status colours stay
  status-only (green keeps "connected/success", never selection).
- Verify: all fourteen palettes. The indicator holds ≥3:1 on `surface` (add it to the contrast tests).
- Checks: `cargo test -p orbit-pi --bin orbit-pi theme`, `python3 scripts/check_states.py`.

### Phase 4 — Quiet the secondary detail (H4, H5) — needs approval

1. **Toolbar rows:** every top bar, Usage toolbar and Git tab row uses one control
   height (`ButtonSize::Medium`) and one radius. Icon buttons are `IconButton`;
   the right-hand top-bar cluster goes in one `ButtonGroup`. Owner: `src/ui/button.rs`.
2. **Transcript footer:** keep the time + token line visible. Show the action icons
   (copy, retry, jump, fork, …) on hover of the turn *and* always on the latest
   turn. That satisfies SKILL "never make essential operations hover-only", because
   ⌘⇧C, the palette and the context menu remain. Owner: `src/transcript_view.rs` footer.
3. **Session rows:** status pill and age share one right-aligned slot (already true).
   Keep the location line only where `DESIGN.md:960-980` says it adds information.
   Verify that's what renders in the "All sessions" flat list (today every row shows it,
   which the rule allows for a flat list; consider the grouped view the default).
- Verify: the transcript is readable without footer noise between turns, and the
  keyboard paths still reach every action.
- Checks: `python3 scripts/check_keyboard.py`, `check_motion.py` (the hover reveal uses `motion::hover`).

### Phase 5 — Data surfaces with detail (Usage, menu-bar panel)

- Decision: one `kpi_tile` composition in `src/ui/card.rs`. It has a 28px icon tile
  (`surface_secondary` face, `IconSize::Small`, `text_secondary`), a `section_label`,
  a `kpi_value`, and a delta pill (`Badge` with success/error ink). Tile height fits
  its content, so the empty band under "$3.34" goes away.
- Use it for Usage's four summary tiles and the menu-bar panel's spend tiles (one owner, two consumers).
- Preserve: honest numbers. A delta over a meaningless baseline is the data layer's
  call, so flag it to that owner rather than restyling it.
- Checks: `cargo test -p orbit-pi --bin orbit-pi usage menubar`, `check_ui_owners.py`.

---

## Stop conditions

- Stop if a Phase 1 ramp change fails a contrast floor in any palette. Adjust that palette, don't relax the test.
- Stop if Phase 3's indicator needs a new `Theme` field. Use `accent`. A second field for the same meaning is forbidden (SKILL §Colour roles).
- Stop if any phase needs a new crate or a web technique (AGENTS.md hard rule 1).

## Design documentation

After each approved phase: record the decision in `DESIGN.md` (the relevant section)
and in `.agents/skills/orbit-design/SKILL.md`, in the same PR. Phases 0–1 change no
documented rule except the step floor (Phase 1 → `DESIGN.md` §Colors and SKILL §Visible Step Rule).
