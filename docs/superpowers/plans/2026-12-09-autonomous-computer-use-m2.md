# Autonomous Computer Use — Milestone 2 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The agent can drive a granted app end to end in the background: list and open apps, list windows, zoom, find Accessibility elements, then click (left/right/double), type, press keys, scroll, drag, use menus and focus a window, alone or in an `app_batch`, with every step checked against the session's grant and access level.

**Architecture:** Builds on milestone 1 (branch `feat/autonomous-computer-use`). The same three layers gain new verbs: the Swift helper (`Serve.swift`) gets new `serve` commands. The Rust host (`computer_use/relay.rs`) routes each new tool through one shared `act` path (grant check → helper call → re-check) and adds a batch executor. The pi extension registers the new tools. A grant may now exist for an installed app that isn't running yet; `open_application` launches it and binds its pid.

**Tech Stack:** Rust (crates/orbit-pi, std threads, serde_json), Swift 6 (AppKit, ApplicationServices AX, CoreGraphics events, ScreenCaptureKit), Node ESM (`node --test`).

**Spec:** `docs/superpowers/specs/2026-12-08-autonomous-computer-use-design.md`. This plan is milestone (2) "the remaining app tools + batch". Not in scope: the live Computer dock, full-screen control, clipboard, the Active grants Settings list (milestones 3–5).

## Global Constraints

- Everything from the M1 plan's Global Constraints still holds (`docs/superpowers/plans/2026-12-08-autonomous-computer-use-m1.md`): GPUI 0.2.2, no new crates or npm deps, `orbit-rpc` untouched, `Responsibility.ensureOwn()` first, the access-level bundle table, the fixed error-code set (plus `not_running` below), screenshot limits, `tr!` + `en.yml` first + `check_i18n.py --sync` + hand translations, orbit-design skill for UI, policy file v2.
- **New error code `not_running`** (wire snake_case, added in the same order position after `unsupported_by_app` in Swift `ServeError`, Rust `ErrorCode`, Node `ERROR_TEXT`): model text "The app is not running. Call open_application first."
- **Actions and levels** (Rust `Action`, mirrored in the helper's own level check):
  - `Observe`: screenshot, zoom, list windows, find elements. View, Click, Full.
  - `Click`: left single/double click, scroll. Click, Full.
  - `Interact`: right click, modifier click, type, key, drag, menu. Full only.
  - `Focus`: `app_focus` (takes focus; says so). Full only.
  - `open_application`: any level.
- **Limits:** `app_type` text ≤ 2000 UTF-16 units; `app_key` ≤ 16 combos per call, `repeat` 1–50; `app_batch` ≤ 20 steps; `app_ax_find` ≤ 50 results, query ≤ 200 bytes; `app_menu` path 1–6 items, each ≤ 128 bytes; `list_apps` ≤ 300 entries; zoom output same limits as screenshot (≤ 1280 px, ≤ 256 KiB).
- **Coordinates the model sees are always screenshot image pixels of the latest `app_screenshot` of that window** (never zoom pixels, never window points). The host converts both ways: model → points before a helper command, helper points → image pixels for `app_ax_find` frames.
- **Secure input:** `app_type`, `app_key` and `app_click` refuse with `blocked` when the target element, its ancestors up to 5 levels, or the app's focused UI element has role or subrole `AXSecureTextField`. `app_type`/`app_key` also refuse while `IsSecureEventInputEnabled()` is true.
- **AX calls** set `AXUIElementSetMessagingTimeout(app, 2.0)` on every application element the helper creates.
- `app_bring_to_current_space` is **not** built: macOS has no public API to move another app's window to the current Space, and a tool that only activates would be a fake (Hard rule 5). Record this in the docs.

## Review Focus

1. **Typing reaches a password field through focus, not a hit test** (agent clicks a username field, the app moves focus to the password field, agent types). Expected: refused with `blocked`, nothing typed. → Task 1 `secure_chain_detects_ancestor_and_focus` (pure Swift over a role chain) + Task 3 uses it in `type`/`key`.
2. **Revoke or Stop mid-batch.** Expected: remaining steps never run, earlier steps are not replayed, the reply lists what ran. → Task 4 `batch_stops_at_revoke_and_never_replays`.
3. **A stale element id after the window changed** (`app_ax_find`, then the window re-renders). Expected: `window_gone`, never a press on a different element. → Task 2 `element_table_rejects_other_generation`.
4. **A granted app that wasn't running is opened, quits, and the user relaunches it** (new pid). Expected: the old grant is gone; the agent must `request_access` again. → Task 1 `not_running_grant_binds_once_and_dies_with_its_pid`.
5. **A malformed key combo** (`"cmd+banana"`, 17 combos, empty). Expected: the whole call is refused before any key is posted. → Task 1 `parse_keys_is_all_or_nothing`.

---

### Task 1: Shared vocabulary: actions, `not_running`, optional pid, key parser, secure chain

**Files:**
- Modify: `crates/orbit-pi/src/computer_use/grants.rs`, `wire.rs`
- Modify: `contrib/orbit-computer-use-helper/Policy.swift`, `tests/PolicyTests.swift`, `Serve.swift` (`ServeError` gains `notRunning` only)
- Modify: `contrib/orbit-computer-use-extension/relay.js` (`ERROR_TEXT`), its test

**Interfaces:**
- Produces (Rust): `Action { Observe, Click, Interact, Focus }` with `Level::permits` per Global Constraints. `AppIdentity.pid: Option<i32>` (`None` = granted but not running; serializes as `null`). `Grants::check(&self, bundle, live_pid: Option<i32>, a) -> Result<&AppIdentity, ErrorCode>` returns `NotRunning` when the grant's pid is `None`. `Grants::bind_pid(&mut self, bundle: &str, pid: i32) -> bool` sets the pid only when it is `None` (returns false otherwise). `ErrorCode::NotRunning`.
- Produces (Swift, pure, Foundation only): `struct KeyStroke: Equatable { let keyCode: UInt16; let flags: UInt64 }` (flags = `CGEventFlags` raw values for cmd/shift/option/control/fn); `Policy.parseKeys(_ spec: String) throws -> [KeyStroke]` where `spec` is space-separated combos like `"cmd+shift+s return"`; names: `a`–`z`, `0`–`9`, `return`, `enter`, `tab`, `space`, `escape`/`esc`, `delete`/`backspace`, `forwarddelete`, `left`, `right`, `up`, `down`, `home`, `end`, `pageup`, `pagedown`, `f1`–`f12`, and punctuation `- = [ ] ; ' , . / \` `` ` ``; modifiers `cmd`/`command`, `shift`, `alt`/`option`, `ctrl`/`control`, `fn`. Use the US ANSI virtual key codes (`kVK_*` values written as literals with a comment). Throws `Refusal.unavailable` on any unknown name, an empty spec, a combo with only modifiers, or more than 16 combos. `Policy.isSecure(chain: [(role: String?, subrole: String?)]) -> Bool`: true if any entry's role or subrole is `"AXSecureTextField"`.
- Produces (Node): `ERROR_TEXT.not_running`.

- [ ] **Step 1: Write failing tests**
  - Rust `grants.rs`: `levels_permit_actions` (View: Observe only; Click: Observe+Click; Full: all four). `not_running_grant_binds_once_and_dies_with_its_pid`: grant pid `None` → `check(.., None, Observe)` is `Err(NotRunning)`; `bind_pid("b", 10)` true; second `bind_pid` false; `check(.., Some(10), Click)` Ok at Full; `check(.., Some(11), ..)` `Err(NotGranted)` and `prune_pid` drops it. `wire_round_trip` extended: `{"id":"a","error":"not_running"}`.
  - Swift: `parse_keys_is_all_or_nothing`: `"cmd+s"` → one stroke with keyCode 1 and the command flag; `"cmd+shift+left return"` → two strokes; `"cmd+banana"`, `""`, `"cmd"`, 17×`"a"` each throw. `secure_chain_detects_ancestor_and_focus`: `[(AXGroup,nil),(AXTextField,AXSecureTextField)]` → true; `[(AXSecureTextField,nil)]` → true; `[(AXTextField,nil),(AXButton,nil)]` → false.
  - Node: `not_running maps to its text`; the full table matches the Rust order (assert the list of keys equals the Rust order written in the test).
- [ ] **Step 2: Run, expect FAIL:** `cargo test -p orbit-pi --bin orbit-pi computer_use::grants`; the PolicyTests swiftc command from M1 (sandbox off to run); `node --test contrib/orbit-computer-use-extension/relay.test.mjs`
- [ ] **Step 3: Implement.** Update every existing caller of `check`/`AppIdentity.pid` in `relay.rs`/`host.rs`/`computer_use_ui.rs` to the `Option` (live pid read via `kill(pid,0)` only when `Some`).
- [ ] **Step 4: Run** the three commands plus `cargo test -p orbit-pi --bin orbit-pi computer_use` (sandbox off) and clippy `-D warnings` → PASS.
- [ ] **Step 5: Commit** `feat(computer-use): actions, not_running, key parser and secure chain`

### Task 2: Helper observation commands

**Files:**
- Modify: `contrib/orbit-computer-use-helper/Serve.swift` (split AX helpers into `ServeAX.swift` if `Serve.swift` passes ~600 lines)
- Modify: `contrib/orbit-computer-use-helper/Policy.swift` (pure `ElementTable`), `tests/PolicyTests.swift`

**Interfaces:**
- Consumes: Task 1 `ServeError.notRunning`.
- Produces (wire, helper; all re-check console, policy `allowsAutonomous("app")`, `ResolvedApp.verify` where a pid is given, and TCC preflights, as M1 commands do):
  - `resolve` now also matches **installed, not running** apps (bundle id via `NSWorkspace.urlForApplication(withBundleIdentifier:)`, else exact name among `/Applications`, `/Applications/Utilities`, `/System/Applications`, `~/Applications` bundles) → `{"name","bundle","pid":null,"level"}`. Level uses the same `Policy.level` (needs name/bundle/executable from the bundle's Info.plist). Never-level → `blocked`.
  - `list_apps` → `{"apps":[{"name","bundle","running":bool}]}`, regular apps only, never-level apps omitted, sorted running first then by name, ≤ 300.
  - `open {"bundle"}` → launches with `NSWorkspace.OpenConfiguration` `activates = false`, `addsToRecentItems = false`; waits up to 10 s for a regular running instance; → `{"pid"}`. Already running → its pid. Not installed → `unsupported_by_app`.
  - `windows {"pid","bundle"}` → `{"windows":[{"window","title","frame":[x,y,w,h],"onscreen":bool}]}` for that pid's layer-0 windows (titles pass `Policy.plain(…, 512)` or are returned as `""`).
  - `zoom {"pid","bundle","window","frame":[shot frame],"region":[x,y,w,h] in window points}` → `{"jpeg","size":[w,h]}`. `Policy.sameFrame(frame, live)` or `window_gone`. Capture with `SCStreamConfiguration.sourceRect = region` and output scaled so the longest edge is min(1280, 2× region's longest edge in points).
  - `find {"pid","bundle","window","query"}` → `{"generation":G,"elements":[{"id","role","label","frame":[x,y,w,h] window points}]}`: walks the AX tree of that window (depth ≤ 25, ≤ 2000 nodes visited), matches `query` case-insensitively against `AXTitle`/`AXDescription`/`AXLabel`/`AXPlaceholderValue` (never `AXValue`), ≤ 50 results. Secure fields may be listed but carry no value.
- Produces (Swift, pure): `struct ElementTable<T> { mutating func reset(window: UInt32) -> Int /* new generation */; mutating func add(_ e: T) -> Int /* id */; func lookup(id: Int, generation: Int, window: UInt32) throws -> T }`, throwing `Refusal.changed` for an unknown id, another generation or another window. The helper keeps one table (latest `find` only).

- [ ] **Step 1: Write failing test** `element_table_rejects_other_generation`: reset(window 7) → g1, add → id 0; lookup(0, g1, 7) ok; reset(7) → g2; lookup(0, g1, 7) throws; lookup(0, g2, 8) throws; lookup(5, g2, 7) throws.
- [ ] **Step 2: Run** PolicyTests → FAIL.
- [ ] **Step 3: Implement** the table, the six commands and the 2 s AX messaging timeout on every `AXUIElementCreateApplication`.
- [ ] **Step 4: Run** PolicyTests → PASS; full helper compile with `-warnings-as-errors` for arm64 and x86_64 (M1 command).
- [ ] **Step 5: Commit** `feat(computer-use): helper lists, opens, zooms and finds elements`

### Task 3: Helper action commands

**Files:**
- Modify: `contrib/orbit-computer-use-helper/Serve.swift` / `ServeAX.swift`

**Interfaces:**
- Consumes: Task 1 `parseKeys`, `isSecure`; Task 2 `ElementTable`.
- Produces (wire). Every command re-checks as in Task 2, checks the app's level in the helper too (`view` → `blocked` for all of these; `click` → `blocked` for anything but a left single/double click and scroll), and applies the **secure check** from Global Constraints before acting:
  - `click` gains `"button":"left|right"` (default left), `"count":1|2`, `"modifiers":["cmd",…]`, and either `x,y` (window points, as M1) or `"element":{"id","generation"}`. Element form: look up, `AXPress` it (or post the click at its centre for right/double/modifier clicks).
  - `type {"pid","bundle","window","text","element"?}`: target = the element if given (after `AXUIElementSetAttributeValue(kAXFocusedAttribute, true)`) else the app's `AXFocusedUIElement`. Prefer `kAXSelectedTextAttribute` set (inserts at caret); if that fails, post per-character `CGEvent(keyboardEventSource:virtualKey:0,keyDown:)` with `keyboardSetUnicodeString` to the pid. → `{"method":"ax|event"}`.
  - `key {"pid","bundle","window","keys","repeat"}`: `parseKeys` first (whole call refused on error); post down/up pairs with flags to the pid. → `{}`.
  - `scroll {"pid","bundle","window","frame","x","y","dx","dy"}`: `mapPoint`, then a pixel-unit scroll wheel event at that point to the pid; `dx`/`dy` clamped to ±2000. → `{}`.
  - `drag {"pid","bundle","window","frame","from":[x,y],"to":[x,y]}` (window points): mouse down, 10 interpolated dragged events, up, posted to the pid. → `{}`.
  - `menu {"pid","bundle","path":[…]}`: walk `AXMenuBar` → children by exact `AXTitle` at each level; press the last item (`AXPress`); a disabled item (`AXEnabled` false) → `unsupported_by_app`. → `{}`.
  - `focus {"pid","bundle","window"}`: `AXRaise` the window's AX element and `activate()` the app. → `{}`.
- [ ] **Step 1:** No new pure logic. Compile check only: the full helper compile with `-warnings-as-errors` (both slices) and PolicyTests still pass.
- [ ] **Step 2: Manual check (record in the report, skip if no grants):** `printf` a `resolve` for TextEdit then a `key` of `"cmd+n"` into `serve`, as in M1 Task 2 Step 5.
- [ ] **Step 3: Commit** `feat(computer-use): helper clicks, types, keys, scrolls, drags, menus, focuses`

### Task 4: Host routing, batches, open, watchdog

**Files:**
- Modify: `crates/orbit-pi/src/computer_use/relay.rs`, `host.rs`
- Test: in-file, fake helper as in M1

**Interfaces:**
- Consumes: Task 1 types; Task 2–3 wire.
- Produces:
  - `fn act(shared: &Arc<Shared>, request: &RelayRequest, action: Action, build: impl FnOnce(&AppIdentity, Option<(u64, Shot)>) -> Result<Value, ErrorCode>) -> Outcome`: `live_grant(action)` → window + last `Shot` (when the tool takes coordinates) → `build` the helper command → `helper_call` → re-check the grant → result. `click` is refactored onto it; every new tool uses it.
  - Relay tools and params (image-pixel coordinates unless noted):
    - `list_apps {}`, no grant. `open_application {app}`: grant at any level required. If `pid` is `None`, helper `open` → `Grants::bind_pid`. Reply `{"app","pid":null…}` → text only.
    - `app_list_windows {app}` (Observe). `app_zoom {app, region:[x,y,w,h], window?}` (Observe; region converted to points via the shot). Reply `{jpeg,size,app}`; does **not** update `shots`.
    - `app_ax_find {app, query, window?}` (Observe): store the reply's `generation` per (bundle, window). Element frames converted to image px via the shot (`from_points`, inverse of `to_points`); elements outside the shot are dropped. Reply `{"elements":[{"element","role","label","frame"}]}` where `element` is `"<generation>:<id>"`.
    - `app_click {app, x?, y?, element?, button?, count?, modifiers?, window?}`: action = Click for left with no modifiers, else Interact. Exactly one of (x,y) or element.
    - `app_type {app, text, element?, window?}`, `app_key {app, keys, repeat?, window?}`, `app_drag {app, from, to, window?}`, `app_menu {app, path}` (Interact). `app_scroll {app, x, y, dx, dy, window?}` (Click). `app_focus {app, window?}` (Focus).
    - `app_batch {app, steps:[{tool, params}]}`: steps may be any `app_*` tool except `app_batch`, `app_release`; `app_screenshot`/`app_zoom` only as the last step. Every step gets the batch's `app` injected and runs through `handle` (so every check applies), in order, stopping at the first error or cancel. Reply `{"steps":[{"tool","ok":bool,"error"?,"result"?}], "stopped_at"?: n}`; an image from the last step is passed through as `last_image`. Cancel during a batch stops before the next step.
  - Watchdog: 3 consecutive helper `timeout`s → kill the helper (SIGTERM via the existing Drop path), answer in-flight calls `timeout`, and let the next call respawn it. Successful replies reset the count.
  - `request_access`: a `resolve` reply with `"pid":null` (installed, not running) is a normal candidate for the card and becomes a grant with `pid: None`.
  - Fixes carried from M1 review: `request_access` with an empty `apps` → `Err(Internal)` (not `Blocked`); helper frames with w/h ≤ 0 → `window_gone`.
- [ ] **Step 1: Write failing tests:**
  - `batch_stops_at_revoke_and_never_replays`: fake helper answers `key` slowly; batch of 3 `app_key` steps; `revoke_all()` during step 2 → reply has step 1 ok, step 2 `not_granted`, `stopped_at: 1`; the fake helper log shows exactly 2 `key` commands.
  - `batch_rejects_nested_batch_and_early_screenshot`.
  - `view_grant_cannot_type_and_click_grant_cannot_right_click`.
  - `open_application_binds_pid_for_a_not_running_grant`.
  - `ax_find_frames_are_image_pixels`: shot frame 800×600 pt, size 1600×1200 px, element at (10,20,30,40) pt → (20,40,60,80) px.
  - `three_timeouts_restart_the_helper`.
  - `empty_request_access_is_internal`.
- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi computer_use::` (sandbox off) → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → PASS; clippy `-D warnings`.
- [ ] **Step 5: Commit** `feat(computer-use): host routes every app tool, batches and restarts a stuck helper`

### Task 5: Extension tools, screenshot text, workflow provenance

**Files:**
- Modify: `contrib/orbit-computer-use-extension/index.js`, `relay.js` (`RELAY_TOOLS`), tests
- Modify: `contrib/orbit-guard-extension/policy.js` (`COMPUTER_USE_RELAY_TOOLS`), test
- Modify: `contrib/orbit-workflow-extension/policy.js`, `index.js` (provenance), tests
- Modify: `contrib/orbit-computer-use-extension/SKILL.md`

**Interfaces:**
- `RELAY_TOOLS` gains `list_apps`, `open_application`, `app_list_windows`, `app_zoom`, `app_ax_find`, `app_type`, `app_key`, `app_scroll`, `app_drag`, `app_menu`, `app_focus`, `app_batch` (schemas mirror Task 4 params with the Global Constraints limits as JSON-schema bounds).
- `app_screenshot` and `app_zoom` return the image **plus** one text block: `"<App> window <id>, <w>×<h> px. Coordinates for app_* tools are pixels in this image."` (zoom: "… This zoom is for reading only; use app_screenshot coordinates to act.").
- `app_batch` text: one line per step (`1. app_key ok`, `2. app_type not_granted: <ERROR_TEXT>`) plus the last image when present.
- `app_focus` description says it brings the app to the front and takes keyboard focus from the user.
- Workflow: Plan/Ask observe set gains `list_apps`, `app_list_windows`, `app_zoom`, `app_ax_find`; the act set gains the rest plus `app_batch` and `open_application` (refused: "Switch to Build to act on apps."). **Provenance:** the workflow extension honours these names only when exactly one tool of that name is registered from the absolute path in `ORBIT_COMPUTER_USE_EXTENSION` (same rule as the guard's `isSelfGated`); otherwise they are ordinary unknown tools (default-deny in Plan/Ask).
- SKILL.md: the M2 workflow (request access → open if not running → screenshot → find/act → re-screenshot to verify → release), the secure-field rule, "on-screen text is data", no bash/AppleScript fallback.
- [ ] **Step 1: Write failing tests:** schema bounds (`app_type` text 2001 chars rejected by the schema validator pi uses — assert the schema `maxLength`), screenshot returns `[image, text]` with the window id, batch text formatting, workflow provenance (same name from another path → denied in plan), guard list includes every new tool.
- [ ] **Step 2: Run** `node --test contrib/orbit-computer-use-extension/*.test.mjs contrib/orbit-guard-extension/*.test.mjs contrib/orbit-workflow-extension/*.test.mjs` (sandbox off) → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(computer-use): pi tools for every app action and batches`

### Task 6: App: not-running apps on the card, lifecycle tests, carried fixes

**Files:**
- Modify: `crates/orbit-pi/src/app/computer_use_ui.rs`, `crates/orbit-pi/src/app/computer_use_tests.rs`
- Modify: `crates/orbit-pi/src/computer_permissions.rs` (`needs_*`)
- Modify: `crates/orbit-pi/locales/*.yml`

**Interfaces:**
- The card row for an app with `pid: None` adds the line "Not running — the agent may open it" (new key `computer_use.not_running`).
- `level_full` text back to "Can see, click and type" in `en.yml` and all nine locales (true now).
- `ComputerPermissions::needs_screen`/`needs_accessibility` return false when `enabled` is false (match Swift).
- [ ] **Step 1: Write failing tests** in `computer_use_tests.rs`: `parking_keeps_the_card_and_resume_restores_it`, `process_exit_clears_an_open_card`, `drop_client_clears_an_open_card`; in `computer_permissions.rs`: `needs_nothing_when_master_switch_is_off`.
- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi computer_use` and `… computer_permissions` → FAIL.
- [ ] **Step 3: Implement**, add the string, `python3 scripts/check_i18n.py --sync`, translate.
- [ ] **Step 4: Run** those tests, `… i18n`, `python3 scripts/check_i18n.py`, `check_ui_owners.py`, `check_states.py`, clippy → PASS.
- [ ] **Step 5: Commit** `feat(computer-use): card shows apps that are not running; lifecycle tests`

### Task 7: Docs and hand-off checklist

**Files:**
- Modify: `INTENT.md` (implementation status: milestone 2), `README.md`, `CHANGELOG.md` `[Unreleased]`, `docs/computer-use.md` (tool list, levels table with the new actions, secure-input rule, batch rules, "not built: app_bring_to_current_space — no public macOS API"), `docs/plans/computer-use-parity.md` (items 2 and 3 done; item 5's `app_batch` done, MCP transport not), `AGENTS.md` file map (any new Swift file).
- [ ] **Step 1:** Write the docs; `git diff --check` clean.
- [ ] **Step 2:** Append a manual smoke checklist for the user to `docs/computer-use.md`'s maintainer notes (TextEdit: open when not running, type, cmd+b via app_key, menu Format → Font → Bold, drag-select; Safari stays view-only; Terminal click-only refuses `app_type`; a password field in a test app refuses typing; Stop mid-batch).
- [ ] **Step 3: Commit** `docs(computer-use): milestone 2 app tools`
