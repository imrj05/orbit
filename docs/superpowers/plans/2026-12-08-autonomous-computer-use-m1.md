# Autonomous Computer Use — Milestone 1 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** In a local macOS Orbit session the agent can call `request_access` for an app, get a native Orbit approval card, and after **Allow for this session** call `app_screenshot` and `app_click` on that app in the background. `list_granted_applications` and `app_release` work, and a grant ends when pi exits or the session closes.

**Architecture:** Orbit spawns one long-lived helper (`orbit-computer-use serve`) per local session, on first use, and owns that session's grant table. The pi extension keeps one Unix-socket connection to Orbit and relays tool calls. Orbit checks the grant and level, then forwards the command to the helper over stdio JSONL. Approval cards are GPUI, raised by Orbit; pi never answers them.

**Tech Stack:** Rust (GPUI 0.2.2, std `UnixListener`, `libc` `LOCAL_PEERPID`, serde_json), Swift 6 (AppKit, ScreenCaptureKit, ApplicationServices), Node ESM (`node:net`, `node --test`).

**Spec:** `docs/superpowers/specs/2026-12-08-autonomous-computer-use-design.md`. Read it first. This plan covers its milestone (1) only. The live Computer dock, the remaining app tools, full control, clipboard and the full Settings page are later plans.

## Global Constraints

- GPUI stays `0.2.2`. No new crates. Unix sockets come from `std::os::unix::net`, peer pid from `libc` (already `[target.'cfg(unix)'.dependencies] libc = "0.2"`).
- `crates/orbit-rpc` is not touched.
- The extension stays zero-dependency ESM and fails closed. It registers the new tools only when `process.platform === "darwin"`, `ORBIT_COMPUTER_USE_SOCKET` is an absolute path, and neither `ORBIT_SUBAGENT_DEPTH` nor `SSH_CONNECTION`/`SSH_CLIENT` is set.
- The helper keeps `Responsibility.ensureOwn()` as the first call in every mode, `serve` included. Orbit and pi never gain Screen Recording or Accessibility.
- Access levels (bundle id, lower-cased, exact match or listed prefix):
  - view: `com.apple.safari`, `com.google.chrome`, `org.mozilla.firefox`, `com.microsoft.edgemac`, `company.thebrowser.browser`, `com.brave.browser`, `com.kagi.kagimacos`
  - click: `com.apple.terminal`, `com.googlecode.iterm2`, `dev.warp.warp-stable`, `com.mitchellh.ghostty`, `net.kovidgoyal.kitty`, `com.github.wez.wezterm`, `com.microsoft.vscode`, `com.todesktop.230313mzl4w4u92` (Cursor), `dev.zed.zed`, `com.apple.dt.xcode`, prefix `com.jetbrains.`
  - never: anything where today's `Policy.eligible(..., operation: .press)` is false. This covers System Settings and the auth/consent UI. Also never: Orbit (`dev.orbit.pi*`), the helper, `com.apple.keychainaccess`, `com.apple.passwords`.
  - full: everything else.
- Helper error codes (fixed set, snake_case on the wire): `not_granted`, `window_gone`, `permission_screen`, `permission_ax`, `permission_events`, `blocked`, `unsupported_by_app`, `timeout`, `cancelled`, `internal`.
- Screenshot limits: longest edge ≤ 1280 px, JPEG ≤ 256 KiB (reuse `Policy.dimensions` and `Policy.jpegLimit`).
- All user-visible strings go through `tr!`, with keys appended to `locales/en.yml` and then `python3 scripts/check_i18n.py --sync`.
- UI follows `.agents/skills/orbit-design/SKILL.md`, reuses `ui/` components, and uses theme tokens only.
- Policy file `~/.orbit-pi/computer-use-permissions.json` v2: `{"version":2,"enabled":bool,"blocked":[legacy ops],"autonomous":[caps]}`. `caps ⊆ {"app","screen","clipboard"}` lists **enabled** capabilities. A file without `version` reads as `autonomous: []`.

## Review Focus

1. **A `bash` command connects to the socket.** It must be refused and must not take over the extension's connection. → Task 4 `socket_refuses_a_peer_that_is_not_pi`.
2. **The app quits or relaunches after approval.** The pid changes, and an old grant must not apply to the new process. → Task 3 `grant_is_void_when_pid_changes`.
3. **The model's tool call is aborted (Esc) while the approval card is open.** The card closes and nothing is granted. → Task 6 `aborted_request_closes_the_card_without_granting`.
4. **A pre-v2 policy file is present (the user enabled the legacy tool).** Legacy ops keep working; app control starts blocked. → Task 1 tests in all three languages.
5. **Click coordinates are given after the window moved or resized since the last screenshot.** The click is refused with `window_gone`. → Task 2 `click_refuses_stale_frame` (helper logic, in pure Swift).

---

### Task 1: Policy file v2 in Rust, Swift and Node

**Files:**
- Modify: `crates/orbit-pi/src/computer_permissions.rs`
- Modify: `contrib/orbit-computer-use-helper/Policy.swift`, `contrib/orbit-computer-use-helper/tests/PolicyTests.swift`
- Modify: `contrib/orbit-computer-use-extension/index.js` (`checkPermissions`), `contrib/orbit-computer-use-extension/index.test.mjs`

**Interfaces:**
- Produces (Rust): `ComputerPermissions::autonomous_enabled(&self, cap: &str) -> bool`, `ComputerPermissions::set_autonomous(&mut self, cap: &str, on: bool) -> Result<(), String>`, and `pub(crate) const CAPS: [&str; 3] = ["app", "screen", "clipboard"]`. The struct gains `#[serde(default)] version: u8` and `#[serde(default)] autonomous: BTreeSet<String>`. It keeps `deny_unknown_fields`. Every save writes `version: 2`.
- Produces (Swift): `Policy.Rules.autonomous: [String]?` and `Policy.Rules.allowsAutonomous(_ cap: String) -> Bool` (true only when `enabled == true` and `cap` is in `autonomous`).
- Produces (Node): `checkPermissions(home, op)` accepts the v2 keys. Legacy op behaviour is unchanged.

- [ ] **Step 1: Write failing tests**
  - Rust `v2_round_trips_and_legacy_reads_as_no_autonomous`: loading `{"enabled":true,"blocked":[]}` gives `enabled()` true and `autonomous_enabled("app")` false. `set_autonomous("app", true)` writes a file whose JSON has `"version":2` and `"autonomous":["app"]`. `set_autonomous("bogus", true)` is `Err`. A file with `"autonomous":["bogus"]` fails to load and is not overwritten (same shape as `invalid_policy_is_neither_accepted_nor_overwritten`).
  - Swift (in `PolicyTests.permissions`): a v2 file `{"version":2,"enabled":true,"blocked":["press"],"autonomous":["app"]}` gives `allowsAutonomous("app")` true, `allowsAutonomous("screen")` false, and still blocks `.press`. The legacy file gives `allowsAutonomous("app")` false. `"autonomous":["x"]` throws `Refusal.blocked`.
  - Node `v2 policy keeps legacy ops working`: with the v2 file above, `snapshot` passes `checkPermissions` and `press` throws "blocked". With `"autonomous":["x"]` it throws "Cannot verify".
- [ ] **Step 2: Run, expect FAIL**
  - `cargo test -p orbit-pi --bin orbit-pi computer_permissions`
  - `xcrun swiftc -parse-as-library -swift-version 6 contrib/orbit-computer-use-helper/Policy.swift contrib/orbit-computer-use-helper/tests/PolicyTests.swift -o "$TMPDIR/policy-tests" && "$TMPDIR/policy-tests"`
  - `node --test contrib/orbit-computer-use-extension/index.test.mjs`
- [ ] **Step 3: Implement.** Swift `load`: replace the fixed colon/comma counting with a count derived from the decoded fields. Colons = number of present keys. Commas = (keys − 1) + max(0, blocked.count − 1) + max(0, autonomous.count − 1). `version` must be 2 when present; reject any other value. Node: the same rule. Allowed keys are `enabled`, `blocked`, `version`, `autonomous`, and each `autonomous` value must be in the cap list.
- [ ] **Step 4: Run the three commands, expect PASS.**
- [ ] **Step 5: Commit** `feat(computer-use): policy file v2 with autonomous capabilities`

### Task 2: Helper level table and `serve` mode

**Files:**
- Modify: `contrib/orbit-computer-use-helper/Policy.swift` (level table; Foundation only)
- Create: `contrib/orbit-computer-use-helper/Serve.swift` (JSONL loop and commands)
- Modify: `contrib/orbit-computer-use-helper/main.swift` (dispatch `serve` before `Operation(arguments:)`)
- Test: `contrib/orbit-computer-use-helper/tests/PolicyTests.swift`

**Interfaces:**
- Produces (Swift, pure, testable): `enum Level: String { case view, click, full }`, `Policy.level(bundle: String, name: String, executable: String) -> Level?` (`nil` = never), and `Policy.mapPoint(x: Double, y: Double, shot: CGRect, now: CGRect) throws -> CGPoint`. `mapPoint` throws `Refusal.changed` unless `shot == now` (rounded to whole points), and returns screen coordinates `now.origin + (x, y)`. `x` and `y` are points within the window and must lie inside it.
- Produces (wire, helper stdin → one JSON object per line):
  - `{"id":N,"cmd":"resolve","app":"<name or bundle id>"}` → `{"id":N,"result":{"name":…,"bundle":…,"pid":…,"level":"view|click|full"}}`. Matches a running regular app by exact bundle id (case-insensitive), else by exact localized name. Not running → `unsupported_by_app`. Never-level → `blocked`.
  - `{"id":N,"cmd":"screenshot","pid":P,"bundle":"…","window":W?}` → `{"id":N,"result":{"window":W,"frame":[x,y,w,h],"jpeg":"<base64>"}}`. `W` defaults to the app's frontmost on-screen layer-0 window. Uses `SCScreenshotManager` (macOS 14+, else `unsupported_by_app`) with `captureConfig`. No consent dialog.
  - `{"id":N,"cmd":"click","pid":P,"bundle":"…","window":W,"frame":[x,y,w,h],"x":X,"y":Y}` → `{"id":N,"result":{"method":"ax|event"}}`. First `mapPoint`. Then `AXUIElementCopyElementAtPosition` on `AXUIElementCreateApplication(P)`; if that element (or its nearest ancestor within 3 levels) offers `AXPress` and belongs to `P`, perform it (`"ax"`). Otherwise post a left mouse down/up pair at the point with `CGEvent.postToPid(P)` (`"event"`). Refuse when the element's role is `AXSecureTextField`.
  - `{"id":N,"cmd":"cancel","target":M}`: best-effort; answers M with `cancelled` if still running.
  - Errors → `{"id":N,"error":"<code>"}` using the Global Constraints code set only.
- Before every command the helper re-checks: policy `allowsAutonomous("app")`, `Policy.level(...)` non-nil, the pid's bundle id equal to `bundle`, and the TCC preflights (`permission_screen` / `permission_ax`). It exits when stdin closes or its parent dies (reuse the watchdog in `main`).

- [ ] **Step 1: Write failing tests** (in `PolicyTests`):
  - `levels`: `com.apple.Safari`→view, `com.googlecode.iterm2`→click, `com.jetbrains.intellij`→click, `com.apple.TextEdit`→full, `com.example.notes`→full, `com.apple.systempreferences`→nil, `dev.orbit.pi`→nil, `com.apple.keychainaccess`→nil.
  - `click_refuses_stale_frame`: `mapPoint(x:10,y:20, shot:(100,100,800,600), now:(100,100,800,600))` == (110,120). Moving `now` to (101,100,…) throws `Refusal.changed`. `x:900` throws.
- [ ] **Step 2: Run** the Task 1 swiftc command → FAIL.
- [ ] **Step 3: Implement** `Policy.level` and `mapPoint`, then `Serve.swift` and the `serve` dispatch. JSON comes from `JSONSerialization`. Writes go to stdout behind a single serial queue so lines never interleave.
- [ ] **Step 4: Run** the swiftc tests → PASS. Then `scripts/build-computer-use.sh` builds the bundle with `-warnings-as-errors` (run through `cargo build -p orbit-pi`, which invokes it from `build.rs`).
- [ ] **Step 5: Manual check:** `printf '{"id":1,"cmd":"resolve","app":"TextEdit"}\n' | "<OUT_DIR>/Orbit Computer Use.app/Contents/MacOS/orbit-computer-use" serve`, with v2 policy `autonomous:["app"]` and TextEdit open, prints a `result` with `"level":"full"`.
- [ ] **Step 6: Commit** `feat(computer-use): helper serve mode with resolve, screenshot, click`

### Task 3: Grant table and wire types (pure Rust)

**Files:**
- Create: `crates/orbit-pi/src/computer_use/mod.rs`, `crates/orbit-pi/src/computer_use/grants.rs`, `crates/orbit-pi/src/computer_use/wire.rs`
- Modify: `crates/orbit-pi/src/main.rs` (`#[cfg(target_os = "macos")] mod computer_use;`)

**Interfaces:**
- Produces:
  - `pub(crate) enum Level { View, Click, Full }` (serde lowercase), `pub(crate) enum Action { Observe, Click }`, `impl Level { fn permits(self, a: Action) -> bool }`. View permits Observe only; Click and Full permit both in M1.
  - `pub(crate) struct AppIdentity { name: String, bundle: String, pid: i32, level: Level }`.
  - `pub(crate) struct Grants` with `grant(&mut self, AppIdentity)`, `release(&mut self, bundle: &str) -> bool`, `revoke_all(&mut self) -> Vec<AppIdentity>`, `list(&self) -> Vec<AppIdentity>`, `prune_pid(&mut self, bundle: &str, live_pid: i32) -> Option<AppIdentity>` (drops and returns a grant whose pid no longer matches), and `check(&self, bundle: &str, live_pid: i32, a: Action) -> Result<&AppIdentity, ErrorCode>`.
  - `pub(crate) enum ErrorCode` (serde snake_case, exactly the Global Constraints set) with `fn message(self) -> &'static str`: the fixed English sent to the model (not localized; it is model-facing).
  - Wire: `RelayRequest { id: String, tool: String, params: serde_json::Value }`, `RelayCancel { cancel: String }` (an untagged `RelayIn` enum over both), and `RelayReply { id: String, #[serde(skip_serializing_if…)] result: Option<Value>, error: Option<ErrorCode> }`.

- [ ] **Step 1: Write failing tests** in `grants.rs`:
  - `view_level_cannot_click`: grant Safari at View → `check(.., Action::Click)` is `Err(ErrorCode::NotGranted)`; Observe is Ok.
  - `grant_is_void_when_pid_changes`: grant pid 10 → `check` with `live_pid` 11 is `Err(NotGranted)`, and that entry is gone afterwards (`check` takes `&self`, so `prune_pid(bundle, live_pid)` is a separate `&mut` call the host makes first; test both).
  - `release_and_revoke_all`: release returns true once, then false; `revoke_all` empties `list()` and returns the revoked apps.
  - `wire_round_trip`: `{"id":"a","tool":"app_click","params":{"x":1}}` parses to a request, `{"cancel":"a"}` to a cancel, and an error reply serializes as `{"id":"a","error":"window_gone"}`.
- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi computer_use::` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(computer-use): session grant table and relay wire types`

### Task 4: `ComputerUseHost`: socket, peer check, helper process

**Files:**
- Create: `crates/orbit-pi/src/computer_use/host.rs`, `crates/orbit-pi/src/computer_use/peer.rs`
- Test: in-file `#[cfg(test)]` with a fake helper shell script (pattern: `computer_permissions.rs` `device_report_uses_distinct_verbs_and_rejects_old_helpers`)

**Interfaces:**
- Consumes: Task 3 types.
- Produces:
  - `peer::peer_pid(stream: &UnixStream) -> std::io::Result<i32>` via `getsockopt(SOL_LOCAL, LOCAL_PEERPID)`, with a `// SAFETY:` comment.
  - `pub(crate) struct ComputerUseHost` with:
    - `start(helper: PathBuf) -> anyhow::Result<Self>` creates `~/.orbit-pi/run/` (0700). It binds `cu-<16 hex random>.sock` (0600) and spawns the accept thread. The helper is **not** spawned yet.
    - `socket_path(&self) -> &Path` (for the pi env).
    - `bind_peer(&self, pid: u32)`: until called, every connection is refused.
    - `drain(&self) -> Vec<HostEvent>`, non-blocking (`try_recv` loop).
    - `answer_access(&self, request: &str, allow: bool)`.
    - `revoke_all(&self)`.
    - `granted(&self) -> Vec<AppIdentity>`.
    - `Drop` kills the helper (SIGTERM), closes the listener and unlinks the socket.
  - `pub(crate) enum HostEvent { AccessRequested { request: String, apps: Vec<AppIdentity> }, AccessWithdrawn { request: String }, Granted(Vec<AppIdentity>), Revoked(Vec<AppIdentity>), Failed(String) }`.
- Behaviour:
  - Accept only a connection whose `peer_pid == bound pid`. Keep at most **one** live relay connection. A second connection is refused while one is open. A refused connection is closed with no reply.
  - The helper is spawned lazily (`<helper> serve`, stdin/stdout piped, stderr discarded) on the first request that needs it. One reader thread parses its stdout lines and routes them by `id`.
  - Tool routing for M1: `request_access {apps:[String]}` → `resolve` each → emit `AccessRequested` → wait for `answer_access` (5 min timeout → reply `{"result":{"granted":[]}}`). `list_granted_applications`, `app_release {app}` → local. `app_screenshot {app, window?}` → `prune_pid` + `check(Observe)` → helper `screenshot`. The last `frame` per (bundle, window) is remembered for `app_click`. `app_click {app, x, y, window?}` → `check(Click)` → helper `click` with that remembered frame. If there's no prior screenshot of that window → `window_gone`. Unknown tool → `internal`.
  - Live pid: `kill(pid, 0) == 0` plus the helper's own bundle check.
  - A cancel from the relay → `AccessWithdrawn` for a pending access request; otherwise forward `cancel` to the helper.
  - When the relay connection closes or the helper exits: `revoke_all` → `Revoked`.
- [ ] **Step 1: Write failing tests:**
  - `socket_refuses_a_peer_that_is_not_pi`: `start`, `bind_peer(999_999)`, connect from the test process, write a request, and expect EOF with no reply.
  - `socket_accepts_bound_peer_and_one_connection_only`: `bind_peer(std::process::id())`. The first connection gets a reply to `list_granted_applications` (`{"result":{"apps":[]}}`). A second concurrent connection gets EOF.
  - `request_access_waits_for_answer`: a fake helper script answers `resolve` with TextEdit/full. The request yields `AccessRequested` from `drain()`; `answer_access(id, true)` → reply `granted` contains TextEdit and `granted()` lists it.
  - `closing_relay_revokes`: after a grant, drop the client stream → `drain()` eventually contains `Revoked` and `granted()` is empty (poll `drain` up to 2 s).
- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi computer_use::host` → FAIL.
- [ ] **Step 3: Implement** with std threads and `std::sync::mpsc` (already used for watchers). No async runtime.
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(computer-use): Orbit host with peer-checked socket and lazy helper`

### Task 5: Extension relay, guard exemption, workflow modes

**Files:**
- Create: `contrib/orbit-computer-use-extension/relay.js` (pure: connection, framing, pending map, error mapping)
- Modify: `contrib/orbit-computer-use-extension/index.js` (register new tools), `index.test.mjs`
- Modify: `contrib/orbit-guard-extension/policy.js` (`isSelfGated`), `policy.test.mjs`
- Modify: `contrib/orbit-workflow-extension/policy.js`, its test file
- Modify: `contrib/orbit-computer-use-extension/SKILL.md` (add the autonomous workflow per spec *Skill*)
- Modify: `scripts/build-computer-use.sh` line `cp "$ext/index.js" …` to also copy `relay.js`

**Interfaces:**
- Produces: `export const RELAY_TOOLS = ["request_access","list_granted_applications","app_release","app_screenshot","app_click"]`, `export function createRelay(socketPath, { connect = net.createConnection } = {})` → `{ call(tool, params, signal) -> Promise<result>, close() }`.
- Relay behaviour: connect once on `session_start`. Calls are newline-delimited JSON with `id = crypto.randomUUID()`. On abort, send `{"cancel":id}` and reject with "Computer use was cancelled.". If the socket closes, reject all pending calls with "Computer use stopped." and reconnect on the next call. Error codes map to `ErrorCode::message` text; keep one table, in the same order as the Rust enum.
- Tool results: `app_screenshot` → `{content:[{type:"image",mimeType:"image/jpeg",data}], details:{window,frame}}`. Others → one text block (`request_access`: "Granted: TextEdit (full). Denied: …"; `app_click`: "Clicked at (x, y) in <App>.").
- Parameter schemas (`additionalProperties:false`): `request_access {apps: string[1..8]}`, `app_release {app}`, `app_screenshot {app, window?: integer}`, `app_click {app, x: number, y: number, window?: integer}`. Descriptions say coordinates are points within the latest screenshot of that window.
- Guard: `isSelfGated(name, tools, expectedPath)` returns true for `computer_use` **or** any `RELAY_TOOLS` name, under the same single-registration-from-`expectedPath` check.
- Workflow: in plan/ask, allow `request_access`, `list_granted_applications`, `app_release`, `app_screenshot`; deny `app_click` with the reason "Switch to Build to act on apps." (`request_access` in plan/ask: Orbit grants at most View. Task 6 passes the mode through. M1 simplification: the extension adds `"maxLevel":"view"` to the request params when the mode is plan/ask, read with the existing workflow file reader.)

- [ ] **Step 1: Write failing tests:**
  - `relay round-trips over a real unix socket`: a `net.createServer` in the temp dir answers `{"id":…,"result":{"apps":[]}}` → `call` resolves `{apps:[]}`.
  - `abort sends cancel and rejects`.
  - `socket close rejects pending with "Computer use stopped."`.
  - `no socket env → RELAY_TOOLS not registered; computer_use still registered`.
  - Guard: `app_click` registered once from the expected path → self-gated; registered from elsewhere → not.
  - Workflow: plan mode denies `app_click` with the reason above and allows `app_screenshot`.
- [ ] **Step 2: Run** `node --test contrib/orbit-computer-use-extension/*.test.mjs contrib/orbit-guard-extension/*.test.mjs contrib/orbit-workflow-extension/*.test.mjs` → FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** `feat(computer-use): pi relay for app tools; guard and workflow aware`

### Task 6: App wiring: session lifecycle, approval card, Settings switch

**Files:**
- Modify: `crates/orbit-pi/src/bundled_extensions.rs` (push `ORBIT_COMPUTER_USE_SOCKET` into `env_refs` beside `ORBIT_COMPUTER_USE_EXTENSION`; `spawn_with_accounts` gains `computer_socket: Option<&Path>`)
- Modify: `crates/orbit-pi/src/app/remote_ui.rs` (`spawn_pi`, local branch: create the host when `extensions.computer_use_helper()` is `Some` and the policy loads; then `bind_peer(client.child_pid())`)
- Modify: `crates/orbit-pi/src/app.rs` (`computer: Option<ComputerUseHost>` next to `client` on `OrbitApp` and on `ParkedSession`; move them together wherever `client` moves)
- Create: `crates/orbit-pi/src/app/computer_use_ui.rs` (tick drain, approval card element, controller)
- Modify: `crates/orbit-pi/src/app/events.rs` (`tick_once` calls `tick_computer_use`, for the active session and each parked session)
- Modify: `crates/orbit-pi/src/app/view.rs` (render the card in the approval slot next to `approval_bar`, ~line 5651)
- Modify: `crates/orbit-pi/src/main.rs` (`ComputerApproval` key context bindings `enter`/`escape`/`up`/`down`, registered after Composer and Picker)
- Modify: `crates/orbit-pi/src/app/permissions_ui.rs` (one switch row "App control" under the master switch → `set_autonomous("app", on)`)
- Modify: `crates/orbit-pi/locales/*.yml` (via `--sync`)

**Interfaces:**
- Consumes: `ComputerUseHost` (Task 4), `ComputerPermissions::set_autonomous` (Task 1).
- Produces: `OrbitApp::tick_computer_use(&mut self, cx) -> bool` (drains each host and passes the events on), `OrbitApp::apply_computer_events(&mut self, events: Vec<HostEvent>, cx)` (the test seam), `OrbitApp::answer_computer_access(&mut self, allow: bool, cx)`, and state `computer_access: Option<PendingComputerAccess { request: String, apps: Vec<AppIdentity>, highlight: usize }>`.
- Card content (keys under `computer_use.*`): title "Allow <App> for this chat?", one row per app with its icon (`NSWorkspace` icon is out of scope for M1; use the app name and bundle id), level line ("Can see and click" / "Can only see" / "Can see, click and type"), the provider line "Screenshots and on-screen text go to %{provider}", and buttons **Allow for this session** / **Deny**. M1 grants all apps of one request together.
- Lifecycle: dropping the `ComputerUseHost` (session closed, client replaced, `ProcessExited`) revokes everything through Drop. Parked sessions keep their host. A parked `AccessRequested` shows a toast "%{chat} wants to control %{app}" and waits; the card opens when that session becomes active.
- Plan/Ask: when the request carries `maxLevel: "view"`, the host clamps the granted level to View (add this clamp in Task 4's `request_access` path and a test `max_level_view_clamps_grant`).

- [ ] **Step 1: Write failing tests** (`app/computer_use_tests.rs`, registered like the other `*_tests.rs`):
  - `aborted_request_closes_the_card_without_granting`: feed `AccessRequested` then `AccessWithdrawn` through `apply_computer_events` → `computer_access` is `None` and no grant call was made.
  - `allow_answers_the_host_and_clears_the_card`.
  - `max_level_view_clamps_grant` (in `host.rs`).
- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi computer_use` → FAIL.
- [ ] **Step 3: Implement.** Add strings to `locales/en.yml`, then run `python3 scripts/check_i18n.py --sync` and translate the new lines in the nine locales.
- [ ] **Step 4: Run** `cargo test -p orbit-pi --bin orbit-pi computer_use`, `cargo test -p orbit-pi --bin orbit-pi i18n`, `python3 scripts/check_i18n.py`, `python3 scripts/check_keyboard.py`, `python3 scripts/check_ui_owners.py`, `python3 scripts/check_states.py` → all PASS. Then `cargo clippy -p orbit-pi --all-targets -- -D warnings` → clean.
- [ ] **Step 5: Commit** `feat(computer-use): Orbit approval card and session-owned grants`

### Task 7: Docs, D27 revision, end-to-end smoke

**Files:**
- Modify: `INTENT.md` (rewrite D27 per spec *Revising D27*; add an implementation-status entry for milestone 1), `README.md`, `CHANGELOG.md` `[Unreleased]`, `docs/computer-use.md` (an "Let the agent use an app" section: enable App control, approve, what goes to the provider, limits of M1), `docs/plans/computer-use-parity.md` (mark step 1 and the M1 part of step 2/3 done), `AGENTS.md` file map (`src/computer_use/`, `app/computer_use_ui.rs`, `Serve.swift`, `relay.js`)

- [ ] **Step 1:** Write the docs. `git diff --check` → clean.
- [ ] **Step 2: Manual smoke** via `scripts/run-bundled.sh` (needs a bundle for the helper and the TCC split). Use a blank TextEdit window:
  - With App control off, the agent's `request_access` returns the "off" message.
  - Turn App control on. Ask "take a screenshot of TextEdit and click into the document". The card appears; Deny → the agent is told "Denied".
  - Repeat and Allow. The screenshot appears in the transcript; the click lands while you type in another app (record: `ax` or `event` method).
  - Ask for Terminal: it's granted at click level, and the screenshot works.
  - Ask for System Settings: refused, no card.
  - Run `nc -U <socket path>` from Orbit's terminal panel: the connection is refused.
  - Quit pi (`kill` its pid): the grants are gone (`list_granted_applications` after reconnect is empty).
  - Record which steps passed in the PR description.
- [ ] **Step 3: Commit** `docs(computer-use): autonomous app control, milestone 1`
