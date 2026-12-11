# Autonomous Computer Use — Milestone 3 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** You can watch the agent work. A **Computer** right dock streams a live picture of the window the agent last acted on, shows what it just did and where, and has **Stop**. The transcript shows each app action as a short readable row, and a session that controls an app says so on its sidebar row, with Stop in that row's menu.

**Architecture:** Builds on milestones 1–2 (branch `feat/autonomous-computer-use`). The Swift helper gains `preview_start`/`preview_stop`, which run one `SCStream` and write `{"preview":…}` lines on stdout. The Rust host keeps only the latest frame in a slot (never a queue, never to pi), decides which window to stream (the last one acted on, or the one the user pinned), starts the stream only while Orbit says it is wanted, and reports each successful action as a `HostEvent::Acted`. The UI owns a per-session `ComputerDock` model (pure, in `computer_dock.rs`), paints it in the shared right-dock frame (`app/computer_dock_ui.rs`), decodes frames off the UI thread, and wires Stop to the host's existing `revoke_all`.

**Tech Stack:** Rust (crates/orbit-pi, GPUI 0.2.2, `image` 0.25, `base64` 0.22), Swift 6 (ScreenCaptureKit `SCStream`, ImageIO), Node untouched except docs.

**Spec:** `docs/superpowers/specs/2026-12-08-autonomous-computer-use-design.md` — sections *Live preview: the Computer dock (A)*, *Chat record (C)*, *Grant lifetime* (Stop, the parked row mark), *Decided by the user after review* (parked rows). This plan is milestone (3) "Computer dock preview". Not in scope: full-screen control, its badge, Esc Esc, clipboard (milestone 4); Settings → Active grants, D27 rewrite (milestone 5).

## Global Constraints

- Everything in the M1 and M2 plans' Global Constraints still holds: GPUI 0.2.2, no new crates or npm deps, `orbit-rpc` untouched, `Responsibility.ensureOwn()` first, the fixed error-code set, `tr!` + `en.yml` first + `check_i18n.py --sync` + hand translations of all nine locales, orbit-design skill (`.agents/skills/orbit-design/SKILL.md`) before any UI, theme tokens only (no px literals or palette values without `// Bespoke:`), macOS-only code behind `#[cfg(target_os = "macos")]`.
- **Preview frames:** ~5 fps (`SCStreamConfiguration.minimumFrameInterval = 1/5 s`), longest edge ≤ 960 px, JPEG quality 0.6, ≤ 192 KiB per frame (drop the frame if larger after one retry at 0.4). A frame line is `{"preview":{"window":N,"jpeg":"<base64>","size":[w,h],"title":"…"}}`; `title` passes `Policy.plain(…, 512)` or is `""`.
- **One stream per helper.** `preview_start` for another window replaces the running stream. The helper stops the stream itself (and writes `{"preview_stopped":{"window":N,"reason":"window_gone|blocked|console"}}`) when the window closes, the policy no longer allows `app`, or the console is locked.
- **Frames never reach pi or the model.** The host never writes a preview to the relay socket; only the UI reads them.
- **Latest frame wins.** The host holds one `Option<PreviewFrame>` per session, replaced on every frame. The UI takes it on the heartbeat only when its serial changed, decodes it with `cx.background_spawn`, and drops the previous GPUI image (`window.drop_image`).
- **Streaming only while wanted:** the host streams only while the UI has called `set_preview_wanted(true)` — i.e. while this session is the one on screen and its Computer dock is visible. Parked sessions and a hidden dock stream nothing.
- **The dock opens by itself once per session**, the first time a grant is approved in that session (`HostEvent::Granted`). After that only the user opens or hides it. Showing it is the app-wide `computer_dock_open` flag (D25 split: per-session state rides with the session, visibility is app-wide). It shares the right-dock slot with Review, the Explorer, session details and the Subagents dock: opening one closes the others.
- **Stop** = `ComputerUseHost::revoke_all()`: every grant of that session ends, in-flight helper commands get `not_granted`, the stream stops. Stop never asks for confirmation.
- **Action summaries are local UI text only.** Typed text is shown truncated to 40 characters with "…"; nothing is logged or sent anywhere.
- **Motion:** the action ring fades over 600 ms through the motion module (`crate::motion`), and is drawn without animation (shown 600 ms, then gone) when reduce motion is on.

## Review Focus

1. **The window being streamed closes or the app quits.** Expected: the dock shows "The window closed" (not a frozen last frame), no error banner, and the next action's window streams again. → Task 1 helper `preview_stopped`; Task 2 test `stream_stops_when_the_helper_reports_the_window_gone`; Task 3 test `a_stopped_stream_shows_its_reason`.
2. **Stop pressed while a batch is running.** Expected: the batch stops before its next step with `not_granted`, the dock shows "Stopped", the stream ends, and the sidebar mark disappears. → Task 2 test `stop_ends_grants_and_the_stream`; Task 4 test `the_row_mark_follows_grants`.
3. **Switching to another session and back.** Expected: the other session's dock (or none) shows; the first session's stream stops while it is parked and resumes when it returns; a dock the user hid stays hidden. → Task 3 tests `parking_stops_the_stream_and_resume_restarts_it`, `a_hidden_dock_stays_hidden_when_the_session_returns`.
4. **A flood of frames while the UI is busy.** Expected: memory stays flat; only the newest frame is ever decoded. → Task 2 test `only_the_latest_frame_is_kept`.
5. **A corrupt or oversized frame line.** Expected: ignored, the previous picture stays, no panic on the UI thread. → Task 2 test `a_bad_frame_is_dropped`; Task 3 decode path returns `None` on error.

---

### Task 1: Helper preview stream

**Files:**
- Create: `contrib/orbit-computer-use-helper/Preview.swift`
- Modify: `contrib/orbit-computer-use-helper/Serve.swift` (dispatch, shared stdout writer), `Policy.swift`, `tests/PolicyTests.swift`

**Interfaces:**
- Consumes: M1/M2 `LiveWindow`, `ResolvedApp.verify`, `requireAutonomous`, `Policy.plain`, the console-lock check, the serve loop's stdout writer.
- Produces (wire):
  - `preview_start {"pid","bundle","window"}` → `{}` once the stream started (checks as `screenshot`: console, `allowsAutonomous("app")`, verify, Screen Recording, window belongs to pid). Then frame lines as in Global Constraints.
  - `preview_stop {}` → `{}` (no error when nothing runs).
  - Unsolicited `{"preview_stopped":{"window","reason"}}` as in Global Constraints.
- Produces (Swift, pure): `Policy.previewSize(_ window: CGSize) -> CGSize?` — scales so the longest edge is min(960, longest edge × 2) keeping aspect; `nil` for zero, negative, NaN or infinite sizes.

- [ ] **Step 1: Write failing test** `preview_size_bounds`: 1440×900 → 960×600; 300×200 → 600×400; 0×10 → nil; NaN → nil; 5000×100 → 960×19 (round down, at least 1).
- [ ] **Step 2: Run** the PolicyTests swiftc command (sandbox off) → FAIL.
- [ ] **Step 3: Implement** `previewSize`, then `Preview.swift`: a `@MainActor final class PreviewStream` holding one `SCStream` with an `SCStreamOutput` that encodes each `CMSampleBuffer` to JPEG (ImageIO), base64s it and hands the line to the serve loop's writer (the same serialized writer command replies use, so lines never interleave). Re-check policy and console every 25 frames and stop with the matching reason; stop with `window_gone` on the stream's `didStopWithError`.
- [ ] **Step 4: Run** PolicyTests → PASS; full helper compile with `-warnings-as-errors` for `arm64-apple-macos13.0` and `x86_64-apple-macos13.0`.
- [ ] **Step 5: Commit** `feat(computer-use): helper streams a window preview`

### Task 2: Host preview slot, wanted switch, action events, Stop

**Files:**
- Modify: `crates/orbit-pi/src/computer_use/host.rs`, `relay.rs` (`act_then` reports the action), `tools.rs`, `wire.rs`
- Test: in-file, fake helper (`#!/bin/sh`, as in M1/M2)

**Interfaces:**
- Consumes: Task 1 wire; M2 `act_then`, `State.shots`, `State.last_window`, `revoke_all`, `granted`.
- Produces (Rust):
  - `pub(crate) struct PreviewFrame { pub serial: u64, pub bundle: String, pub window: u64, pub jpeg: Vec<u8>, pub size: [u32; 2], pub title: String }` (`jpeg` already base64-decoded).
  - `pub(crate) enum PreviewState { Idle, Live(PreviewFrame), Stopped { window: u64, reason: PreviewStop } }`, `pub(crate) enum PreviewStop { WindowGone, Blocked, Console, Revoked }`.
  - `ComputerUseHost::set_preview_wanted(&self, wanted: bool)`, `::pin_preview(&self, target: Option<(String, u64)>)` (`None` = follow the last acted-on window), `::preview(&self) -> PreviewState` (cheap clone of the slot; the UI compares `serial`), `::preview_windows(&self) -> Vec<PreviewWindow>` with `pub(crate) struct PreviewWindow { pub bundle: String, pub app: String, pub window: u64, pub title: String }` — the windows of live grants that have a screenshot (`State.shots`), titles from the last frame seen for that window (else `""`).
  - `HostEvent::Acted(Acted)` with `pub(crate) struct Acted { pub app: String, pub action: ActedKind, pub point: Option<[f32; 2]> }` (point as a fraction 0..1 of the window, from the shot frame) and `pub(crate) enum ActedKind { Screenshot, Zoom, Find, Click, RightClick, DoubleClick, Type(String), Key(String), Scroll, Drag, Menu(Vec<String>), Focus, Open }`. Emitted once per successful app tool (from `act_then`'s finish and `open_application`), never for a failed one; batch steps emit their own.
  - Remove `#[allow(dead_code)]` from `revoke_all` and `granted`; `revoke_all` also sends `preview_stop` and sets `PreviewState::Stopped { reason: Revoked, .. }`.
- Stream policy (host): while wanted, the target is the pinned window if its grant is live, else the bundle/window of the last `Acted`; when the target changes send `preview_start`, when it becomes none or wanted turns false send `preview_stop`. Preview commands go through `helper_call` with no grant re-check of their own beyond the live grant, and their failures never raise `HostEvent::Failed`.
- Helper reader: a `preview` line replaces the slot (bump `serial`); a `preview_stopped` line sets `Stopped`; neither touches `calls` or the watchdog count. Base64 or shape errors drop the line.

- [ ] **Step 1: Write failing tests**
  - `only_the_latest_frame_is_kept`: fake helper writes 50 frames after `preview_start`; after it ends, `preview()` is `Live` with the 50th frame's bytes and `serial` ≥ 50.
  - `nothing_streams_until_wanted`: a screenshot (an `Acted`) with wanted false → helper log has no `preview_start`; `set_preview_wanted(true)` → exactly one `preview_start` for that window; `set_preview_wanted(false)` → one `preview_stop`.
  - `the_stream_follows_the_last_action_unless_pinned`: actions on windows 7 then 9 → starts for 7 then 9; `pin_preview(Some((bundle, 7)))` → start for 7; a later action on 9 does not move it; `pin_preview(None)` → back to 9.
  - `stream_stops_when_the_helper_reports_the_window_gone`: a `preview_stopped` line → `Stopped { reason: WindowGone }`, no `HostEvent::Failed`.
  - `stop_ends_grants_and_the_stream`: `revoke_all()` → helper log has `preview_stop`, `preview()` is `Stopped { reason: Revoked }`, `granted()` empty, a slow in-flight `app_key` returns `not_granted`.
  - `acted_events_carry_the_action_and_point`: `app_click` at image (800,600) of an 1600×1200 shot → `Acted { action: Click, point: Some([0.5, 0.5]) }`; `app_type "Hello"` → `Type("Hello")`; a failed call emits nothing.
  - `a_bad_frame_is_dropped`: a frame with invalid base64 and one with no `window` leave the slot unchanged.
  - `frames_never_reach_the_relay`: with a relay client connected, 5 frames arrive; the client reads nothing.
- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi computer_use` (sandbox off) → FAIL.
- [ ] **Step 3: Implement.** Keep the M1 lock rules: the slot lives in `State` (or its own `Mutex`, never nested with `State`'s); no blocking I/O under a lock; UI-thread entry points (`preview`, `set_preview_wanted`, `pin_preview`, `preview_windows`) only lock and queue.
- [ ] **Step 4: Run** → PASS, and `cargo clippy -p orbit-pi --all-targets -- -D warnings`.
- [ ] **Step 5: Commit** `feat(computer-use): host keeps the latest preview and reports actions`

### Task 3: The Computer dock

**Files:**
- Create: `crates/orbit-pi/src/computer_dock.rs` (pure model, no GPUI), `crates/orbit-pi/src/app/computer_dock_ui.rs` (paint, controller, tests)
- Modify: `crates/orbit-pi/src/app.rs` (fields on `OrbitApp` and `ParkedSession`), `app/view.rs` (slot visibility and width, top-bar chip), `app/computer_use_ui.rs` (feed events, auto-open), `app/session.rs` (park/resume, and the places that set `subagent_dock_open = false` also clear `computer_dock_open`), `locales/*.yml`

**Interfaces:**
- Consumes: Task 2 `PreviewState`, `PreviewWindow`, `HostEvent::Acted`, `set_preview_wanted`, `pin_preview`, `revoke_all`; `sidepane::dock_shell`; M1 `HostEvent::Granted/Revoked`.
- Produces (pure, `computer_dock.rs`):
  - `#[derive(Default)] pub(crate) struct ComputerDock { steps: u32, last: Option<Acted>, ring: Option<(Instant, [f32; 2])>, auto_opened: bool, stopped: bool }` with `fn on_acted(&mut self, a: Acted, now: Instant)` (steps += 1, last = a, ring = point), `fn on_granted(&mut self) -> bool` (returns true exactly once per session: the caller opens the dock), `fn on_stopped(&mut self)`, `fn ring_alpha(&self, now: Instant, reduce_motion: bool) -> Option<f32>` (1→0 over 600 ms through the motion easing; with reduce motion 1.0 until 600 ms then `None`), `fn summary(&self) -> Option<String>` (localized via `tr!`, keys below).
- Produces (UI): `OrbitApp.computer_dock_open: bool` (app-wide), `ComputerDock` per session (moves into `ParkedSession` and back), `fn computer_dock_visible(&self, cx) -> bool` (open, this session has a host with a grant or a stopped preview, Settings closed, no other right dock open), `fn computer_dock_width` = Review's docked width (like the Subagents dock).
- Paint (in `dock_shell("right-dock-computer", …)`): header — app name and window title (no app icon this milestone: the host has no icon source, and a generic glyph would pretend otherwise), a window switcher (`preview_windows()`, "Follow the agent" first, which is `pin_preview(None)`), **Stop** button (`revoke_all`); body — the frame scaled to fit (aspect kept) with the fading ring at the action point, or a centered state line for `Idle` ("Waiting for the agent's first action"), `Stopped` (reasons below); footer — "Step N" and the last action summary.
- Frame decode: when `preview().serial` changed, `cx.background_spawn` decodes the JPEG with `image` to BGRA (`RenderImage::new(vec![Frame::new(..)])`, as `backdrop.rs` does), replaces the held image and `window.drop_image`s the old one. Decode errors keep the old image.
- `set_preview_wanted(computer_dock_visible)` is called on the heartbeat when the value changes, and `false` for a session being parked.
- i18n keys (en.yml, append): `computer_dock.title` "Computer", `computer_dock.stop` "Stop", `computer_dock.follow` "Follow the agent", `computer_dock.waiting` "Waiting for the agent's first action", `computer_dock.window_gone` "The window closed", `computer_dock.blocked` "App control was turned off", `computer_dock.console` "The screen is locked", `computer_dock.stopped` "Stopped", `computer_dock.step` "Step %{count}", and summaries `computer_dock.did_screenshot` "Looked at %{app}", `did_zoom` "Zoomed in on %{app}", `did_find` "Searched %{app}", `did_click` "Clicked in %{app}", `did_right_click` "Right-clicked in %{app}", `did_double_click` "Double-clicked in %{app}", `did_type` "Typed “%{text}” in %{app}", `did_key` "Pressed %{keys} in %{app}", `did_scroll` "Scrolled %{app}", `did_drag` "Dragged in %{app}", `did_menu` "Chose %{path} in %{app}", `did_focus` "Brought %{app} to front", `did_open` "Opened %{app}" (all under `computer_dock.`). Menu paths join with " › ".

- [ ] **Step 1: Write failing tests**
  - Pure: `the_dock_opens_itself_once` (`on_granted` true, then false); `steps_count_and_summarize` (two `on_acted`, steps 2, summary of the second; `Type` of 60 chars shows 40 + "…"); `the_ring_fades_and_respects_reduce_motion` (alpha at 0 ms = 1, at 300 ms between 0 and 1, at 700 ms `None`; reduce motion: 1.0 at 300 ms, `None` at 700 ms).
  - GPUI (`TestAppContext`, scripted fake pi + `adopt_client` as in `computer_use_tests.rs`, host on a fake helper): `a_first_grant_opens_the_dock_and_closes_review`; `a_hidden_dock_stays_hidden_when_the_session_returns`; `parking_stops_the_stream_and_resume_restarts_it` (helper log: `preview_stop` on park, `preview_start` on resume while visible); `stop_revokes_the_sessions_grants`; `a_stopped_stream_shows_its_reason` (the painted text for `WindowGone`).
- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi computer_dock` (sandbox off) → FAIL.
- [ ] **Step 3: Implement**; add the en.yml keys, `python3 scripts/check_i18n.py --sync`, translate the new lines in all nine locales.
- [ ] **Step 4: Run** the tests → PASS; `python3 scripts/check_i18n.py`, `cargo test -p orbit-pi --bin orbit-pi i18n`, `python3 scripts/check_states.py`, `python3 scripts/check_motion.py`, `python3 scripts/check_ui_layers.py`, `python3 scripts/check_ui_owners.py`, clippy `-D warnings`.
- [ ] **Step 5: Commit** `feat(computer-use): the Computer dock shows the agent's window live`

### Task 4: Transcript rows and the sidebar mark

**Files:**
- Modify: `crates/orbit-pi/src/transcript_view.rs` (`activity_icon`, `activity_action_label`, and the one-line summary for computer tools), `crates/orbit-pi/src/app/sidebar.rs` (row mark + row-menu Stop), `app/computer_use_ui.rs` (which sessions hold grants, live and parked), `assets/icons/tools/` (one `computer.svg` from HugeIcons if no fitting icon exists), `locales/*.yml`

**Interfaces:**
- Consumes: Task 2 `granted()`, `revoke_all()`; Task 3 summary keys (reuse `computer_dock.did_*` for the transcript one-liner where the tool's args carry the same facts).
- Produces:
  - Every computer tool (`request_access`, `list_granted_applications`, `app_release`, `list_apps`, `open_application`, every `app_*`) gets the computer icon and a localized label: `transcript.computer_tool` "Computer"; the row's one-line detail comes from the tool's arguments (`app`, `text`, `keys`, `path`) using the `computer_dock.did_*` strings, falling back to the generic card for unknown shapes. Screenshot and zoom results keep the existing image path and lightbox.
  - `fn controlling(&self, session: &Path) -> Option<String>` on the app, keyed by the session file path (the key of `OrbitApp.lives`; the live session's own path for the one on screen): the granted app names of that session's host, joined with ", ". The sidebar row shows `sidebar.controlling` "Controlling %{apps}" under the title while non-empty, and its row menu gains `sidebar.stop_computer` "Stop controlling apps" which calls that host's `revoke_all`.
  - A parked session whose approval card is waiting shows `sidebar.computer_waiting` "Waiting for your approval" on its row instead (the M1 toast stays).
- [ ] **Step 1: Write failing tests:** `computer_tools_get_their_own_label_and_icon` (`app_type` args `{app:"TextEdit", text:"Hello"}` → label "Computer", detail "Typed “Hello” in TextEdit", icon the computer svg; unknown `app_foo` → generic); `the_row_mark_follows_grants` (grant → row text "Controlling TextEdit"; `revoke_all` → gone); `the_row_menu_stop_revokes_a_parked_session` (park a session with a grant, invoke the menu item, its host's `granted()` empty, the live session untouched).
- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi computer_` (sandbox off) → FAIL.
- [ ] **Step 3: Implement**; i18n as in Task 3.
- [ ] **Step 4: Run** → PASS; the i18n, states, ui_layers, ui_owners checks; clippy `-D warnings`.
- [ ] **Step 5: Commit** `feat(computer-use): readable app actions in the chat and a controlling mark in the sidebar`

### Task 5: Docs and the manual checklist

**Files:**
- Modify: `docs/computer-use.md` (a "Watching the agent" section + extend the maintainer checklist), `INTENT.md` (Implementation status; D27 gains one sentence on the dock and Stop), `README.md` (features), `CHANGELOG.md` (`[Unreleased]`), `AGENTS.md` (file map: `computer_dock.rs`, `app/computer_dock_ui.rs`, `Preview.swift`), `docs/plans/computer-use-parity.md` (dock item status).

- [ ] **Step 1:** Describe only what Tasks 1–4 shipped (check each claim against the code). The checklist gains: the dock opens on the first grant; the picture follows TextEdit while you type elsewhere; hiding the dock stops the stream (Activity Monitor: helper CPU drops); closing the window shows "The window closed"; Stop mid-batch; switch sessions and back; the sidebar mark and its Stop; reduce motion; light and dark.
- [ ] **Step 2: Run** `git diff --check`.
- [ ] **Step 3: Commit** `docs(computer-use): the Computer dock and Stop`
