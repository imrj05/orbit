# Autonomous Computer Use — Milestone 4 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** When an app tool can't do the job, the agent can ask for **full-screen control**: on your approval it sees the whole display and moves the real mouse and keyboard, while a floating badge says so, **Esc Esc** or **Stop** ends it, and moving the mouse yourself pauses it. The agent can also read and write the clipboard after a separate approval. One app, and full control, belong to one chat at a time.

**Architecture:** Builds on milestones 1–3 (branch `feat/autonomous-computer-use`). The Swift helper gains display commands (capture, HID-level click/type/key/scroll/move, displays), a listen-only event tap that reports Esc Esc and a real mouse movement, clipboard commands, and Input Monitoring status/request. The Rust host gains a full-control state per session, an app-wide lock map shared by every session's host, the clipboard grant, and the new relay tools. The UI adds two approval-card kinds, the badge (a GPUI `PopUp` window made non-activating, on every Space and excluded from capture), and Settings switches for Full screen control and Clipboard with Input Monitoring status.

**Tech Stack:** Swift 6 (ScreenCaptureKit, CoreGraphics `CGEvent` HID posting and `CGEvent.tapCreate(.listenOnly)`, AppKit `NSPasteboard`), Rust (crates/orbit-pi, GPUI 0.2.2, objc2-app-kit 0.3 for the badge window), Node ESM.

**Spec:** `docs/superpowers/specs/2026-12-08-autonomous-computer-use-design.md` — *Tools* (full-control and clipboard rows), *Access levels*, *Full-screen control*, *Approval cards*, *Grant lifetime*, *Calls settled after review* (Workflow modes, Upgrade defaults, Several sessions), *Decided by the user after review* (Input Monitoring). Milestone (4) "full control + badge + clipboard". Not in scope: Settings → Active grants list, the D27 rewrite (milestone 5).

## Global Constraints

- Everything in the M1–M3 plans' Global Constraints holds: GPUI 0.2.2, no new crates or npm deps (objc2-app-kit features may be enabled with a stated reason), `orbit-rpc` untouched, `Responsibility.ensureOwn()` first, the access-level table by bundle id, strict fail-closed policy file v2 in Swift/Rust/Node, `tr!` + `en.yml` first + `check_i18n.py --sync` + hand translations of all nine locales, orbit-design skill before UI, theme tokens, macOS-only code behind `#[cfg(target_os = "macos")]` with no dead-code warnings on other platforms.
- **Capabilities** (policy `autonomous`): full control needs `"screen"`, clipboard needs `"clipboard"`; both start blocked (Upgrade defaults). A call while blocked returns `blocked` with model text "Full-screen control is off. The person can enable it in Settings → Permissions." / "Clipboard access is off. …" (exact texts in Task 4).
- **New error codes** `paused` and `in_use`, inserted after `not_running` in Swift `ServeError`, Rust `ErrorCode`, Node `ERROR_TEXT` (same order everywhere). Model text: `paused` "The person moved the mouse, so control is paused. Wait until they press Resume." `in_use` "Another chat is controlling this. Ask the person to stop it there first."
- **Full-control tools** (names match Claude's): `request_full_control {}`, `release_full_control {}`, `screenshot {display?}`, `left_click {x, y, button?, count?, modifiers?}`, `type {text}`, `key {keys, repeat?}`, `scroll {x, y, dx, dy}`, `mouse_move {x, y}`, `computer_batch {steps}`, `switch_display {display}`. Coordinates are image pixels of the latest `screenshot` of the current display (same conversion rules as app tools). Limits reuse M2's: text ≤ 2000 UTF-16 units, ≤ 16 combos, repeat 1–50, batch ≤ 20 steps with `screenshot` only last, scroll ±2000. Screenshot ≤ 1600 px longest edge, ≤ 384 KiB JPEG.
- **Full control never lifts levels.** Before every posted event the helper resolves the frontmost app and the app owning the window under the target point; with `Policy.level` of each: any `never` → `blocked`; any `view` → `blocked`; any `click` → only a left single/double click without modifiers, and scroll; Orbit and the helper themselves count as `never`. Typing/keys also refuse while `IsSecureEventInputEnabled()` or the frontmost focused element is secure (M2 chain).
- **Screenshots exclude Orbit's own windows** (the host passes Orbit's pid; `SCContentFilter(display:excludingApplications:…)`), and the badge window is `sharingType = .none` so it never appears in any capture.
- **Esc Esc** = two Escape key-downs within 500 ms seen by the listen-only tap → full control ends. **Real mouse movement** = a mouse-moved/dragged event whose `eventSourceUserData` is not the helper's marker (every helper-posted event sets field `.eventSourceUserData` to `0x4F524249` "ORBI") and that moves ≥ 8 points within 250 ms → paused. The tap needs Input Monitoring; without it full control still works, Stop is on the badge and the dock, and Settings says the shortcut and auto-pause are unavailable.
- **Exclusive:** an app (bundle id) is granted to one session at a time; full control is held by one session at a time across the whole Orbit process. A refusal names the other chat by its title ("TextEdit is being controlled by another chat: “Fix the README”").
- **Clipboard:** text only (`public.utf8-plain-text`), ≤ 100 000 UTF-16 units each way; one approval per session (card), ends with the session's other grants.
- **Workflow modes:** in Plan and Ask, `request_full_control` and every full-control action and `write_clipboard` are refused ("Switch to Build to act on apps"); `screenshot` and `read_clipboard` count as observation but still need the full-control / clipboard grant.

## Review Focus

1. **The person grabs the mouse mid-batch.** Expected: the current step finishes or fails, the rest of the batch never runs, later calls get `paused` until Resume, and nothing is replayed. → Task 3 test `a_pause_stops_the_batch_and_later_calls_until_resume`.
2. **Two chats ask for the same app or for full control.** Expected: the second is refused at once with `in_use` naming the first chat; when the first releases, the second can ask again. → Task 2 test `a_second_session_is_refused_until_the_first_releases`.
3. **The pointer lands over a browser, Terminal, System Settings or Orbit during full control.** Expected: a click on a browser/System Settings/Orbit is `blocked`; on Terminal a left click works but typing is `blocked`. → Task 1 test `screen_input_respects_levels_under_pointer_and_front`.
4. **Input Monitoring denied.** Expected: full control still starts; the badge has Stop; Settings shows the shortcut and auto-pause as unavailable; no crash or silent hang when the tap can't be created. → Task 1 (tap creation returns a status, never throws the command); Task 5 test `input_monitoring_denied_is_reported_not_fatal`.
5. **Stop from the badge while a parked chat holds full control.** Expected: that chat's full control ends at once, the badge closes, its app grants stay. → Task 5 test `the_badge_stops_a_parked_sessions_full_control`.

---

### Task 1: Helper — display control, the watch tap, clipboard, Input Monitoring

**Files:**
- Create: `contrib/orbit-computer-use-helper/Screen.swift` (display capture, HID input, watch tap), `contrib/orbit-computer-use-helper/Clipboard.swift`
- Modify: `Serve.swift` (dispatch, `ServeError` gains `paused`, `inUse`), `Policy.swift`, `main.swift` (`permission-status` / `request-permissions` add `"input_monitoring"`), `tests/PolicyTests.swift`

**Interfaces:**
- Produces (pure, `Policy.swift`): `Policy.screenAllows(front: Level?, underPointer: Level?, action: ScreenAction) -> Bool` with `enum ScreenAction { case leftClick, otherClick, type, key, scroll, move }` (`move` is allowed unless a level is `never`); `struct EscapeDetector { mutating func keyDown(isEscape: Bool, at: TimeInterval) -> Bool }` (true on the second Escape within 0.5 s; any other key resets); `struct MotionDetector { mutating func moved(to: CGPoint, at: TimeInterval, ours: Bool) -> Bool }` (true once ≥ 8 points of non-ours motion accumulate within 0.25 s); `Policy.needsInputMonitoring` (rules have `"screen"` in `autonomous`).
- Produces (wire; every command checks console, `allowsAutonomous("screen")` (or `"clipboard"`), TCC):
  - `displays {}` → `{"displays":[{"display":id,"frame":[x,y,w,h],"main":bool}]}`.
  - `screen_shot {"display","exclude_pid"}` → `{"jpeg","size":[w,h],"frame":[x,y,w,h]}` (limits in Global Constraints).
  - `screen_click {"display","frame","x","y","button","count","modifiers"}`, `screen_type {"text"}`, `screen_key {"keys","repeat"}`, `screen_scroll {"display","frame","x","y","dx","dy"}`, `screen_move {"display","frame","x","y"}` → `{}`; points are display points; each event posted with `CGEvent.post(tap: .cghidEventTap)` and the marker; levels checked per event (`screenAllows`); `screen_type`/`screen_key` reuse M2's parser, pacing and secure checks against the frontmost app.
  - `watch_start {}` → `{"tap":true|false}` (false when Input Monitoring is missing; never an error); `watch_stop {}` → `{}`. While watching, unsolicited lines `{"screen_event":"stop"}` and `{"screen_event":"pause"}` through the shared writer.
  - `preview_start` gains a display form `{"display","exclude_pid"}` (instead of `pid`/`bundle`/`window`): streams that display with Orbit's windows excluded, under `allowsAutonomous("screen")`, with M3's frame limits and stop rules (`preview_stopped` window field carries the display id).
  - `clipboard_read {}` → `{"text"}` (or `""`); `clipboard_write {"text"}` → `{}`; limits as in Global Constraints; non-text content reads as `""`.
  - `permission-status` adds `"input_monitoring": CGPreflightListenEventAccess()`; `request-permissions` calls `CGRequestListenEventAccess()` once when `needsInputMonitoring` and not granted (same console/live-rules pattern as the other two).
- [ ] **Step 1: Write failing tests** in PolicyTests: `screen_input_respects_levels_under_pointer_and_front` (front full + pointer view → leftClick false; front full + pointer click → leftClick true, type false; pointer never → move false; both full → all true; nil level → treated as `never`); `escape_twice_within_half_a_second_stops` (0.0, 0.4 → true; 0.0, 0.6 → false; Esc, other key, Esc → false); `real_motion_pauses_but_ours_does_not` (ours 50 pt → false; 3+3+3 pt within 0.2 s → true on the third; 10 pt spread over 1 s → false).
- [ ] **Step 2: Run** the PolicyTests swiftc command (sandbox off) → FAIL.
- [ ] **Step 3: Implement.** The tap runs on its own `CFRunLoop` thread and hands detections to the main actor; posted events carry the marker; `watch_stop` and session end invalidate the tap.
- [ ] **Step 4: Run** PolicyTests → PASS; full helper compile `-warnings-as-errors` for `arm64-apple-macos13.0` and `x86_64-apple-macos13.0`.
- [ ] **Step 5: Commit** `feat(computer-use): helper controls the display, watches for Esc Esc and reads the clipboard`

### Task 2: App-wide locks and new error codes

**Files:**
- Create: `crates/orbit-pi/src/computer_use/locks.rs`
- Modify: `computer_use/{wire.rs,host.rs,relay.rs,mod.rs}`, `contrib/orbit-computer-use-extension/relay.js` (`ERROR_TEXT`), its test, `app/computer_use_ui.rs` (create hosts with the shared lock map and a session label)

**Interfaces:**
- Produces: `ErrorCode::{Paused, InUse}`. `#[derive(Clone)] pub(crate) struct Locks(Arc<Mutex<LockTable>>)` with `fn claim_app(&self, owner: SessionId, bundle: &str) -> Result<(), String /* holder label */>`, `fn release_apps(&self, owner: SessionId, bundles: &[String])`, `fn claim_screen(&self, owner: SessionId) -> Result<(), String>`, `fn release_screen(&self, owner: SessionId)`, `fn release_all(&self, owner: SessionId)`, `fn set_label(&self, owner: SessionId, label: String)`; `pub(crate) struct SessionId(u64)` (allocated per host). `ComputerUseHost::start_in(run_dir, helper, locks: Locks)` / `start(helper, locks)` and `ComputerUseHost::set_label(&self, label: &str)` (the UI passes the chat title, updated on rename).
- Lock order: `Locks` is only taken without the host's `State` lock held, or strictly after it — pick one order, state it in a comment, never both.
- `request_access`: an app held by another session goes to `unavailable` as `{"name","code":"in_use","chat":"<label>"}`; granting claims it; every revocation path releases it; host `Drop` calls `release_all`.
- [ ] **Step 1: Write failing tests:** `a_second_session_is_refused_until_the_first_releases` (two hosts sharing one `Locks`; host A granted TextEdit; host B's `request_access` → `unavailable` with `in_use` and A's label; A `app_release` → B's next request reaches the card); `screen_lock_is_exclusive` (pure `Locks`); `dropping_a_host_releases_its_locks`; wire round trip for `paused`/`in_use`; Node `ERROR_TEXT` order test updated.
- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi computer_use` (sandbox off) and `node --test contrib/orbit-computer-use-extension/*.test.mjs` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → PASS; clippy `-D warnings`.
- [ ] **Step 5: Commit** `feat(computer-use): one chat per app and one chat in full control`

### Task 3: Host — full control and clipboard tools

**Files:**
- Create: `crates/orbit-pi/src/computer_use/screen.rs` (full-control state and tool routing)
- Modify: `host.rs`, `relay.rs`, `tools.rs` (dispatch), `preview.rs` (display target)

**Interfaces:**
- Consumes: Task 1 wire; Task 2 `Locks`, error codes; M2 `act_then`, conversion helpers, batch runner; M3 preview target and `HostEvent::Acted`.
- Produces:
  - `HostEvent::FullControl(FullControlEvent)` with `pub(crate) enum FullControlEvent { Requested { request: String }, Started { tap: bool }, Paused, Resumed, Ended { reason: EndReason } }`, `pub(crate) enum EndReason { Released, Stopped, EscEsc, Revoked, HelperExited }`; `HostEvent::ClipboardRequested { request: String }`.
  - `ComputerUseHost::answer_full_control(&self, request: &str, allow: bool)`, `::answer_clipboard(&self, request: &str, allow: bool)`, `::stop_full_control(&self)` (badge/dock Stop: ends full control only), `::resume_full_control(&self)`, `::full_control(&self) -> Option<FullControlState>` with `pub(crate) struct FullControlState { pub paused: bool, pub tap: bool, pub display: u64 }`. `revoke_all` also ends full control and the clipboard grant.
  - Tools: `request_full_control` (needs `"screen"`; claims the screen lock or `in_use`; raises the card, 5 min timeout; on allow: `watch_start`, `displays`, current display = main) → `{"granted":true,"display":id,"shortcut":bool}`; `release_full_control` → `{}` (never asks); `screenshot` (Observe; `exclude_pid` = `std::process::id()`; records the display shot) → image; `left_click`, `type`, `key`, `scroll`, `mouse_move` (each needs full control, not paused, converts image px → display points via the shot); `computer_batch` (M2 batch rules over these tools; pause or Esc Esc stops before the next step); `switch_display {display}` (must be in `displays`); `read_clipboard` / `write_clipboard` (need the clipboard grant; first call raises the clipboard card).
  - Helper `screen_event` lines: `stop` → end with `EscEsc` (`watch_stop`, release screen lock); `pause` → paused (calls in flight finish; new ones return `paused`).
  - While full control is active and the dock is wanted, the preview target is the current display (Task 1's display form of `preview_start`, `exclude_pid` = Orbit's pid); when full control ends the target falls back to M3's rules.
- [ ] **Step 1: Write failing tests** (fake helper): `full_control_needs_the_card_and_the_screen_capability`; `a_pause_stops_the_batch_and_later_calls_until_resume`; `esc_esc_ends_full_control_but_keeps_app_grants`; `screen_coordinates_convert_through_the_display_shot` (display 1440×900 pt, image 1600×1000 → click at image (800,500) → points (720,450)); `screenshot_excludes_orbit` (helper log shows `exclude_pid` = own pid); `clipboard_asks_once_per_session`; `stop_full_control_keeps_app_grants_and_revoke_all_ends_everything`.
- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi computer_use` (sandbox off) → FAIL.
- [ ] **Step 3: Implement.** M1–M3 lock rules hold: no blocking under `State`, helper commands queued, UI entry points never block.
- [ ] **Step 4: Run** 3× → PASS; clippy `-D warnings`.
- [ ] **Step 5: Commit** `feat(computer-use): full-screen control and clipboard in the host`

### Task 4: Extension tools, workflow and guard lists, skill

**Files:**
- Modify: `contrib/orbit-computer-use-extension/{index.js,relay.js,SKILL.md}`, tests; `contrib/orbit-guard-extension/policy.js` (`COMPUTER_USE_RELAY_TOOLS`), test; `contrib/orbit-workflow-extension/policy.js` (`SCREEN_OBSERVE_TOOLS = ["screenshot","read_clipboard","release_full_control"]`, `SCREEN_ACT_TOOLS` = the rest), test; `crates/orbit-pi/src/transcript_view.rs` (`is_computer_tool` gains the new names)

**Interfaces:**
- Consumes: Task 3 tool params/replies (read Task 3's report and `screen.rs`).
- Produces: every tool in Global Constraints registered (same provenance rule as M2), schemas matching the host, short descriptions that say: full control moves the person's real mouse and keyboard; prefer `app_*` tools; take a `screenshot` before acting; `paused` means wait; never type secrets. Blocked-capability texts: "Full-screen control is off. The person can enable it in Settings → Permissions." and "Clipboard access is off. The person can enable it in Settings → Permissions."
- [ ] **Step 1: Write failing tests:** schemas/limits (`left_click` needs x,y; `computer_batch` ≤ 20 with `screenshot` only last); Plan/Ask refuse `request_full_control`, `left_click`, `write_clipboard` and allow `screenshot`, `read_clipboard` (exact-name provenance, M2 rule); guard list equals `RELAY_TOOLS`; `paused`/`in_use` texts; Rust `computer_tools_get_their_own_label_and_icon` extended to `left_click` and `read_clipboard`.
- [ ] **Step 2: Run** `node --test contrib/orbit-computer-use-extension/*.test.mjs contrib/orbit-guard-extension/*.test.mjs contrib/orbit-workflow-extension/*.test.mjs` and the Rust test → FAIL.
- [ ] **Step 3: Implement**; rewrite the SKILL.md section for full control and clipboard.
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(computer-use): pi tools for full-screen control and the clipboard`

### Task 5: Cards, the badge, Settings

**Files:**
- Create: `crates/orbit-pi/src/app/computer_badge_ui.rs` (the badge window)
- Modify: `app/computer_use_ui.rs` (card kinds, events, parked handling), `app/computer_dock_ui.rs` (Stop also ends full control; "Full-screen control" header state), `app/permissions_ui.rs` (switches + Input Monitoring row), `computer_permissions.rs` (`DevicePermissions.input_monitoring: Option<bool>`, `needs_input_monitoring`), `crates/orbit-pi/Cargo.toml` (objc2-app-kit `NSWindow` features if missing, with a comment), `locales/*.yml`

**Interfaces:**
- Consumes: Task 3 `HostEvent::FullControl`, `ClipboardRequested`, `answer_full_control`, `answer_clipboard`, `stop_full_control`, `resume_full_control`, `full_control()`; Task 2 `set_label`.
- Produces:
  - Card kinds: the M1 card gains `PendingComputerAccess::FullControl` and `::Clipboard` variants with the same keyboard, default-Deny, 400 ms guard and composer-draft rules. Copy: `computer_use.full_control_title` "Allow full-screen control?", `computer_use.full_control_body` "Orbit will control your mouse and keyboard and can see your whole screen, including other apps.", `computer_use.clipboard_title` "Allow clipboard access?", `computer_use.clipboard_body` "The agent can read and replace the text on your clipboard for this chat.", plus "Screenshots and on-screen text go to %{provider}" reused from M1.
  - The badge: one window app-wide while any session holds full control, opened with `WindowKind::PopUp`, `focus: false`, top-center of the main display; after opening, on its `NSWindow`: `setSharingType(NSWindowSharingType::None)`, `setCollectionBehavior(CanJoinAllSpaces | Stationary | FullScreenAuxiliary)`, `setLevel(NSStatusWindowLevel)`; it never takes focus. Text `computer_use.badge` "Orbit is controlling your screen", buttons `computer_use.badge_stop` "Stop" and, while paused, `computer_use.badge_paused` "Paused — you moved the mouse" with `computer_use.badge_resume` "Resume". Closes when full control ends.
  - Settings → Permissions → Computer use: rows `permissions.full_screen` "Full-screen control" and `permissions.clipboard` "Clipboard" (switches → `set_autonomous("screen"|"clipboard")`), the device row gains Input Monitoring status when `"screen"` is on, and when it is denied the note `permissions.input_monitoring_off` "Esc Esc and pausing when you move the mouse are unavailable without Input Monitoring."
  - A parked session's full-control or clipboard card uses the M1 toast + sidebar waiting mark.
- [ ] **Step 1: Write failing tests:** `the_full_control_card_answers_and_opens_the_badge`; `the_badge_stops_a_parked_sessions_full_control`; `pausing_shows_resume_and_resume_resumes`; `input_monitoring_denied_is_reported_not_fatal` (a fake helper reporting `"input_monitoring":false` → the note row is painted, full control still starts with `tap:false`); `old_helpers_without_input_monitoring_parse` (`{"screen":true,"accessibility":true}` → `input_monitoring: None`); `the_screen_and_clipboard_switches_write_the_policy`.
- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi computer_` (sandbox off) → FAIL.
- [ ] **Step 3: Implement**; en.yml keys, `--sync`, translate all nine locales.
- [ ] **Step 4: Run** the tests → PASS; `check_i18n.py`, `cargo test … i18n`, `check_states.py`, `check_motion.py`, `check_ui_layers.py`, `check_ui_owners.py`, `check_keyboard.py`, clippy `-D warnings`.
- [ ] **Step 5: Commit** `feat(computer-use): full-control and clipboard cards, the badge, and their settings`

### Task 6: Docs and the manual checklist

**Files:**
- Modify: `docs/computer-use.md` (Full-screen control, Clipboard, one chat per app; checklist), `INTENT.md` (Implementation status; one D27 sentence), `README.md`, `CHANGELOG.md`, `AGENTS.md` (file map: `locks.rs`, `screen.rs`, `computer_badge_ui.rs`, `Screen.swift`, `Clipboard.swift`), `docs/plans/computer-use-parity.md`.
- [ ] **Step 1:** Describe only what Tasks 1–5 shipped, each claim checked against the code. Checklist: turn on Full screen control (Input Monitoring prompt); grant; badge on every Space and absent from a screenshot; click in TextEdit; pointer over Safari → blocked; over Terminal → click ok, typing blocked; move the mouse → paused, Resume; Esc Esc ends it; Stop from the badge and the dock; a second chat asking for the same app or for full control is refused naming the first; clipboard card then read/write; Input Monitoring denied → note in Settings, Stop still works.
- [ ] **Step 2: Run** `git diff --check`.
- [ ] **Step 3: Commit** `docs(computer-use): full-screen control, the clipboard and one chat per app`
