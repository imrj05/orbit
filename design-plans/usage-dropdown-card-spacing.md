# Provider usage cards: even padding and spacing from tokens

Written against: `3765962c` (branch `fix/ui-polish-phase0`)

## Evidence chain

- Surface: the top-bar usage dropdown, Providers tab. The quota chip opens
  `OrbitApp::render_quota_popup` (`crates/orbit-pi/src/app/session.rs:3020`), which
  renders one card per provider through `super::menubar_ui::usage_card`
  (`session.rs:3128` for visible providers, `session.rs:3333` for the "Hidden" group).
  `usage_card` (`crates/orbit-pi/src/app/menubar_ui.rs`) picks one of three cards:
  `limit_card` (dial + window bars), `balance_card` (dial + balance bars), or the
  fallback `quota_provider_card` (`session.rs:4354`) for an errored or unsupported
  provider.
- Problem: every card has 12px of side padding but only 7px top and bottom
  (`limit_card`, `balance_card`); the fallback card uses 10px top and bottom. In the
  running app (Alpha build, six providers) the name row sits 7px under each card's top
  edge while the left inset is 12px, so the cards read cramped vertically and the
  fallback card is spaced differently from its neighbours. The inner gaps are typed in
  pixels, so they stay fixed when Settings → Appearance → Spacing density changes while
  the 12px side padding (a token) scales.
- Design evidence:
  - `DESIGN.md:732-736`, *Cards / Containers*: "**Internal Padding:** 12–14px".
  - `AGENTS.md:576-578`: "Sizes come from `theme::tokens` … new chrome uses
    `DynamicSpacing` / `TextSize` / `IconSize` / `ButtonSize` / `Radius` … instead of px
    literals." These cards are new chrome (`CHANGELOG.md` [Unreleased]: "The in-app usage
    popover uses the new cards").
- Owner: the three card builders, `crates/orbit-pi/src/app/menubar_ui.rs`
  (`limit_card`, `balance_card`) and `crates/orbit-pi/src/app/session.rs`
  (`quota_provider_card`).
- Scope and affected surfaces: the top-bar usage dropdown (Providers tab, including the
  Hidden group) and the macOS menu-bar panel's Providers tab, which calls the same
  `usage_card` (`menubar_ui.rs:490`).
- Uncertainty: each card grows by about 10px in height (5px top and bottom; 4px for the
  fallback). The dropdown's body already scrolls under its height cap
  (`QUOTA_POPOVER_MAX_H`), so nothing clips, but fewer cards fit before scrolling.

## Design decision

Every provider card gets one even inset of `DynamicSpacing::Base12` on all four sides,
the documented card padding, and the gaps inside the dial cards come from the same
spacing scale (`Base06`, `Base02`) instead of typed pixels. This fixes the root cause:
each card builder chose its own vertical padding by hand, so the three card kinds
drifted (7px, 7px, 10px) and none of them follows the spacing-density preference. At the
default density the inner gaps are unchanged (`Base06` = 6px, `Base02` = 2px); only the
top and bottom padding grows.

## Reuse

- `DynamicSpacing::Base12` (10 / 12 / 14 px by density), `Base06` (3 / 6 / 8),
  `Base02` (1 / 2 / 4), from `crates/orbit-pi/src/theme/tokens.rs:118-132`.
- Exemplar: the same files already apply `.px(DynamicSpacing::Base12.px(&theme))` on
  these frames; `crates/orbit-pi/src/ui/card.rs` (`section`) pads its content with
  `Base12` on every side.

No new primitive. The three frames keep their own builders. Do not add a shared card
helper as part of this change.

## Changes

1. `crates/orbit-pi/src/app/menubar_ui.rs`, `limit_card`, the `let card = div()` frame
   (currently lines ~1348-1360)
   - Change: replace `.px(DynamicSpacing::Base12.px(&theme))` + `.py(px(7.))` with
     `.p(DynamicSpacing::Base12.px(&theme))`.
   - Preserve: `panel::RADIUS`, the `hairline()` border, the `overlay` fill (deliberate:
     a raised fill would vanish on the popover, see the comment near `session.rs:4395`),
     `items_center`, the `Base08` gap between dial and column, and the reveal animation.
   - Verify: the name row's top inset equals the left inset.
2. Same function, the inner gaps
   - Change: the name row's `.gap(px(6.))` (line ~1213) becomes
     `.gap(DynamicSpacing::Base06.px(&theme))`; the text column's `.gap(px(2.))`
     (line ~1255) becomes `.gap(DynamicSpacing::Base02.px(&theme))`.
   - Preserve: the 20px logo tile, the `w(px(60.))` label column and `w(px(34.))` value
     column (no matching token; out of scope).
   - Verify: no visible change at 100% Spacing density.
3. `crates/orbit-pi/src/app/menubar_ui.rs`, `balance_card`, the same three spots
   - Change: the frame's `.px(Base12)` + `.py(px(7.))` (lines ~1561-1562) becomes
     `.p(DynamicSpacing::Base12.px(&theme))`; the name row's `.gap(px(6.))` (line ~1464)
     becomes `Base06`; the text column's `.gap(px(2.))` (line ~1499) becomes `Base02`.
   - Preserve: the dial's inner figure stack (`.gap(px(2.))` at line ~1425 with its fixed
     `line_height`s and `ui_px(10.)` currency label sits inside the 60px dial and is
     tuned to fit; leave it as it is).
   - Verify: as in 1 and 2.
4. `crates/orbit-pi/src/app/session.rs`, `quota_provider_card`, the `let mut block`
   frame (line ~4411)
   - Change: replace `.px(DynamicSpacing::Base12.px(&theme))` + `.py(px(10.))` with
     `.p(DynamicSpacing::Base12.px(&theme))`.
   - Preserve: the header (`gap(px(7.))`, `IconSize::Small` mark, `TextSize::Small` name)
     and the per-window rows' `gap(px(5.))`; aligning the fallback header with the dial
     cards is a separate finding, not this plan.
   - Verify: a fallback card's padding matches a dial card's.

## Scope

- Inherit: every provider card in the top-bar usage dropdown (visible and Hidden group)
  and in the menu-bar panel's Providers tab.
- Verify: `render_quota_popup`'s scrolling body (cards must still scroll rather than clip
  at the cap) and the menu-bar panel's height under the same reports.
- Exclude: the dropdown header (`py(px(10.))` at `session.rs:3078`), the MCP tab, the
  menu-bar panel's Overview tab and spend tiles, the norm line's wrap and separator, the
  repeated 5-hour figures, and the fallback card's header typography.

## Validation

- Product: open the top-bar usage chip. Every provider card shows the same inset on all
  four sides; Anthropic, ChatGPT (Codex), Ollama Cloud, DeepSeek and Moonshot AI still
  show their dial, bars, norm line and balances.
- Interface:
  - Dropdown with 6+ providers (scrolls), with one provider hidden (open the Hidden
    group), and the macOS menu-bar panel's Providers tab.
  - Settings → Appearance → Spacing density at compact, 100% and comfortable: padding and
    inner gaps scale together.
  - A long account name that wraps ("ChatGPT (Codex) · Work").
  - A fallback card (a provider whose quota report errors or is unsupported), if one can
    be produced; otherwise confirm the frame change by reading the code.
- System: the three frames now share `Base12` padding, and no new card helper or
  parallel spacing constant has been introduced.
- Repository:
  - `cargo check -p orbit-pi` → finishes with 0 warnings.
  - `cargo test -p orbit-pi --bin orbit-pi quota_popup` → all pass, including
    `quota_popup_scrolls_instead_of_clipping_its_last_card`.
  - `cargo test -p orbit-pi --bin orbit-pi menubar` → all pass.
  - `python3 scripts/check_ui_owners.py` → ok.
  - Do not run `cargo fmt` on the package: the repository is not format-clean and it
    rewrites about 100 unrelated files.

## Stop conditions

- Stop if `quota_popup_scrolls_instead_of_clipping_its_last_card` or another
  popup-layout test fails because of the taller cards; report the test rather than
  shrinking the padding below `Base12`.
- Stop if the menu-bar panel's window height is fixed and the taller cards would clip
  there instead of scrolling.
- Stop if any of these card builders has moved into a shared owner since `3765962c`;
  apply the change at that owner instead and re-trace its consumers.

## Design documentation

- After acceptance and validation: in `DESIGN.md` › *Cards / Containers*, add that the
  provider usage cards (the top-bar dropdown and the menu-bar panel) follow the 12px
  `DynamicSpacing::Base12` inset on all sides, with their inner gaps on the same spacing
  scale. Add a `CHANGELOG.md` [Unreleased] *Fixed* entry: "Provider usage cards have the
  same padding on every side, in the dropdown and the menu-bar panel."
