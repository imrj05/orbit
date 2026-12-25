# Automations Stage 1 (scheduled reports) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A saved prompt runs on a schedule in a new chat that cannot change files, and leaves a report where finished work already appears.

**Architecture:** An environment variable locks one pi process to report-only; the workflow and guard extensions enforce it and confirm that they have. Pure Rust rules decide what is due and what a run's end means. `app/automations_run.rs` starts one background chat at a time through the existing `lives` map, and `app/automations_ui.rs` draws the page.

**Tech Stack:** pi extensions (plain ESM, `node --test`), Rust, GPUI 0.3.0, `chrono` 0.4.

**Spec:** `docs/superpowers/specs/2026-12-25-automations-design.md`

## Global Constraints

- No new dependency. Local projects only.
- The lock is `ORBIT_REPORT_ONLY=1`. Every other local spawn sets it to `""`.
- Any doubt (missing extension, no confirmation, unreadable file) means the run does not start.
- A run stops after 30 minutes. Three failures in a row pause the automation. 50 runs are kept per automation.
- `NOTHING_TO_REPORT` is the exact quiet reply. It and the run's note are never translated.
- Data lives in `~/.orbit-pi/automations.json`, through `small_store::update_strict`. No file work on the UI thread. Tests never touch the real file.
- Refusals start with `Blocked:` (`isDenial` in `contrib/orbit-subagents-extension/run.js`).
- UI follows `.agents/skills/orbit-design/SKILL.md`. Strings go in `locales/en.yml` first, then every locale.
- One Cargo job at a time. Stay on the current branch, commit by path, do not push. Commit messages end with `Co-Authored-By: imrj05 <work.rjkashyap05@gmail.com>`.

## Review Focus

- An extension file exists but pi fails to load it: no prompt is sent (Task 4).
- The person opens the chat mid-run, or leaves it again: the run still finishes, is still locked, and is recorded once (Task 5).
- The clock is set back, or the time zone changes while travelling: nothing runs twice for one due time, and nothing runs in a burst (Task 2).
- The project folder was deleted or its disk is not mounted: the run fails with that reason and no chat (Task 5).
- The page is open with unsaved edits when a run finishes or another Orbit changes the file: the typed text stays (Task 6).

## Files

| File | Responsibility |
| --- | --- |
| `contrib/orbit-workflow-extension/index.js` | Lock to Ask, confirm it |
| `contrib/orbit-guard-extension/index.js` | Never ask, never widen, confirm it |
| `contrib/orbit-subagents-extension/{mode,index}.js` | Children stay locked |
| `src/automations.rs` (new) | Types, schedule rules, outcomes, store edits. No UI, no pi |
| `src/bundled_extensions.rs` | `spawn_report` |
| `src/app/automations_run.rs` (new) | Start, watch and finish runs |
| `src/app/automations_ui.rs` (new) | Page and form |
| `src/app/automations_tests.rs` (new) | App tests with a scripted pi |

Rust paths are under `crates/orbit-pi/`.

---

### Task 1: The lock in the extensions

**Files:**
- Modify: `contrib/orbit-workflow-extension/index.js`, `contrib/orbit-guard-extension/index.js`, `contrib/orbit-subagents-extension/mode.js`, `contrib/orbit-subagents-extension/index.js`
- Test: `index.test.mjs` beside each, and `mode.test.mjs`

**Interfaces:**
- Produces: with `ORBIT_REPORT_ONLY=1`, on `session_start` each extension calls `ctx.ui.setStatus("orbit-report-only", "workflow")` or `("orbit-report-only", "guard")`. Orbit receives these as `extension_ui_request` events with `statusKey` and `statusText` (Task 4 waits for both).

- [ ] **Step 1: Failing workflow tests.** Set the variable in the test and delete it in `afterEach`:

```js
test("the report-only lock beats the store, the env mode and the session entry", () => {
  process.env.ORBIT_REPORT_ONLY = "1";
  process.env.ORBIT_WORKFLOW_MODE = "build";
  writeStore({ s1: "build" });
  assert.equal(resolveMode(fakeCtx("s1"), [entry("build")]), "ask");
});
test("an empty lock changes nothing", () => { /* "" with store build → "build" */ });
test("a locked session refuses the question tool", async () => {
  // registered from ORBIT_ASK_EXTENSION, so Ask alone would allow it
  assert.equal((await fireToolCall("ask_user_question", {})).block, true);
});
test("a locked session refuses app tools", async () => { /* proven app_screenshot → blocked */ });
test("the lock is confirmed on session start, and only when on", async () => {
  assert.deepEqual(statuses, [["orbit-report-only", "workflow"]]);
});
```

- [ ] **Step 2: Failing guard tests:**

```js
for (const mode of ["supervised", "auto-accept-edits", "full-access"]) {
  test(`locked, ${mode}: a command passes without a question`, …);    // git log → undefined, selectCalls 0
  test(`locked, ${mode}: edit, write and mcp__x are refused`, …);     // reason /^Blocked:/, selectCalls 0
}
test("locked: a deny rule holds in full access", …);
test("locked: an ask rule refuses instead of asking", …);
test("locked: an allow rule does not let an edit through", …);
test("locked: leaving the sandbox, a new folder and a new site are refused without a question", …);
test("locked: the workflow policy still refuses what the guard let pass", …); // blockReason("ask", "bash", { command: "rm x" })
```

- [ ] **Step 3: Failing subagent tests.** `resolveWorkflowMode({ store: { s1: "build" }, sessionId: "s1", env: { ORBIT_REPORT_ONLY: "1" } })` is `"ask"`. An agent pinned to `build` starts with `ORBIT_WORKFLOW_MODE` `"ask"` and `ORBIT_REPORT_ONLY` `"1"` in its environment.
- [ ] **Step 4:** `node --test contrib/orbit-workflow-extension/*.test.mjs contrib/orbit-guard-extension/*.test.mjs contrib/orbit-subagents-extension/*.test.mjs` → the new tests FAIL.
- [ ] **Step 5: Implement.** Read `process.env.ORBIT_REPORT_ONLY === "1"` on each call, inline in each extension: they are installed separately and cannot share a file.
  - Workflow: `resolveMode` returns `"ask"` first. `provenOrbitTools` returns only the review tools.
  - Guard: use mode `"supervised"` and an empty allowlist. `ask()` returns `undefined`, which also covers the sandbox's site questions. Block `edit` kinds and the question tool before the rules. Where the decision is `"ask"`: allow it only if the kind is `exec` and `ruleDecision(...)` is `null`; otherwise return `Blocked: this is a scheduled, report-only run, and there is no one to ask.` Use the same reason for a sandbox crossing.
  - Subagents: `resolveWorkflowMode` and `agentMode` return `"ask"`. `buildEnv` already copies the parent's variables.
- [ ] **Step 6:** Run Step 4 again → PASS, old tests included. Commit: `feat(automations): a report-only lock for one pi process`.

### Task 2: Schedule rules

**Files:** Create `src/automations.rs` (with `#[cfg(test)] mod tests`); modify `src/main.rs` (`mod automations;`)

**Interfaces:**
- Produces:

```rust
#[serde(rename_all = "snake_case", tag = "every")]
pub enum Schedule {
    Hour { minute: u8 },
    Day { hour: u8, minute: u8 },
    Weekdays { hour: u8, minute: u8 },
    Week { day: chrono::Weekday, hour: u8, minute: u8 }, // stored as 0 = Monday
}
pub trait Zone {
    fn local(&self, at: DateTime<Utc>) -> NaiveDateTime;
    /// A skipped time gives the next valid minute, a repeated one the earlier.
    fn utc(&self, at: NaiveDateTime) -> DateTime<Utc>;
}
pub struct MachineZone; // chrono::Local
impl Schedule {
    pub fn latest(&self, now: DateTime<Utc>, zone: &impl Zone) -> DateTime<Utc>; // ≤ now
    pub fn next(&self, now: DateTime<Utc>, zone: &impl Zone) -> DateTime<Utc>;   // > now
}
```

- [ ] **Step 1: Failing tests.** A test `Zone` holds one offset change, since `chrono` has no zone data here:
  - Each kind: `latest` and `next` just before, exactly at and just after its time. `Weekdays` on Saturday gives Friday and Monday. `Week` crosses a month end.
  - Spring: daily 02:30, clocks go 02:00 → 03:00: runs at 03:00 that day, 02:30 the next.
  - Autumn: daily 01:30 and hourly, clocks go 02:00 → 01:00: the repeated hour gives one time, not two.
  - `latest(now) <= now < next(now)` for every minute of a week holding each change.
- [ ] **Step 2:** `cargo test -p orbit-pi --bin orbit-pi automations::` → FAIL to compile.
- [ ] **Step 3: Implement.** Step over local dates (or hours) around `now`, convert each with `zone.utc`, and keep the nearest. Clamp hours and minutes read from the file to valid values.
- [ ] **Step 4:** Run again → PASS. Commit: `feat(automations): when a schedule is due`.

### Task 3: Automations, runs and the file

**Files:** Modify `src/automations.rs`

**Interfaces:**
- Consumes: `Schedule`, `Zone`; `small_store::{update_strict, ask}`
- Produces (all `Serialize + Deserialize + Clone + PartialEq + Debug`):

```rust
pub struct Automation {
    pub id: String, pub name: String, pub prompt: String, pub workspace: PathBuf,
    pub provider: Option<String>, pub model_id: Option<String>, pub thinking: Option<String>,
    pub schedule: Schedule,
    pub paused: Option<Paused>,   // Person | Failures
    pub handled: i64,             // unix seconds: the newest due time that is dealt with
    pub failures: u32,
}
pub struct Run {
    pub id: String, pub automation: String, pub started: i64, pub due: Option<i64>, // None: Run now
    pub session: Option<PathBuf>, pub state: RunState, pub read: bool,
}
pub enum RunState { Running, Report, Quiet, Failed { why: Failure, detail: String }, Stopped, Interrupted }
pub enum Failure { Folder, Extensions, Start, Model, Timeout, Agent }
pub struct Store { pub automations: Vec<Automation>, pub runs: Vec<Run> } // Default

pub const MAX_FAILURES: u32 = 3;
pub const MAX_RUNS: usize = 50;
pub const RUN_LIMIT: Duration = Duration::from_secs(30 * 60);
pub const NOTHING: &str = "NOTHING_TO_REPORT";

pub fn store_path() -> PathBuf;
pub fn load(path: &Path) -> Result<Store, String>;          // missing file → default
pub fn prompt(automation: &Automation) -> String;
pub fn outcome(status: SessionStatus, summary: Option<&TurnSummary>) -> RunState;

impl Store {
    pub fn due(&self, now: DateTime<Utc>, zone: &impl Zone) -> Option<(String, i64)>; // oldest first
    pub fn save(&mut self, automation: Automation, now: i64);  // new, or edited
    pub fn pause(&mut self, id: &str);
    pub fn resume(&mut self, id: &str, now: i64);
    pub fn delete(&mut self, id: &str);                        // and its runs; never chats
    pub fn begin(&mut self, id: &str, due: Option<i64>, run_id: &str, now: i64) -> bool;
    pub fn finish(&mut self, run_id: &str, state: RunState, latest: i64) -> Finished;
    pub fn interrupt_running(&mut self) -> bool;
}
pub struct Finished { pub paused: bool, pub archive: Vec<PathBuf> } // read, older chats of this automation

/// Held while this Orbit runs an automation; the OS frees it on a crash.
pub struct Runner(std::fs::File);
impl Runner { pub fn take(dir: &Path) -> Option<Self>; }     // automation-runner.lock, try_lock
```

- [ ] **Step 1: Failing tests:**
  - `due`: nothing right after `save`, `resume` or a schedule edit, even if today's time has passed; a changed name or prompt does not move `handled`. Paused gives nothing. Five missed days give one due time, the latest. With `now` earlier than `handled`, nothing. After the zone moves six hours either way, at most one run is due, and none once it is handled.
  - `begin`: false if the automation is gone, paused (unless `due` is `None`), the time is already handled, or any run is `Running`. True sets `handled = due` and adds the run. Run now leaves `handled` alone.
  - `finish`: sets `handled = max(handled, latest)`, so a time that passed during the run is skipped. The third `Failed` in a row pauses with `Failures`. `Report` and `Quiet` reset the count; `Stopped` and `Interrupted` do not touch it. Keeps the newest 50 runs. `archive` holds only older runs' chats with `read`. A second `finish` for the same run changes nothing.
  - `outcome`: a body of `NOTHING_TO_REPORT`, trimmed, → `Quiet`; the marker inside a longer text → `Report`; an empty body, no summary, `failed`, or status `Failed`/`Disconnected` → `Failed { why: Agent, .. }`; status `Stopped` → `Stopped`.
  - Two threads calling `begin` for one due time through `update_strict` on one file: exactly one gets true.
  - Two `Runner::take` in one folder: the second is `None` until the first is dropped.
  - An unreadable file: `load` is an error, and the file's bytes are unchanged after a failed `update_strict`.
- [ ] **Step 2:** `cargo test -p orbit-pi --bin orbit-pi automations::` → FAIL.
- [ ] **Step 3: Implement.** Ids are the current time in nanoseconds, in hex. `prompt` is this text, a blank line, then the saved prompt:

```text
[Scheduled report: <name>]
This is an automatic run. It is read-only: you cannot change files, and nobody is here to answer questions. Commands are limited to simple read-only ones, without pipes. Finish with a short report. If there is nothing worth reporting, reply with exactly NOTHING_TO_REPORT and nothing else.
```

- [ ] **Step 4:** Run again → PASS. Commit: `feat(automations): saved automations and their runs`.

### Task 4: Start a locked pi

**Files:** Modify `src/bundled_extensions.rs`; create `src/app/automations_run.rs`; modify `src/app.rs` (`mod automations_run;`)

**Interfaces:**
- Consumes: `Automation`, `Failure`, `RunState`; `PiClient::{send_blocking, drain_events, cancel_dialog}`; `SessionDefault::cli_args`
- Produces:

```rust
// bundled_extensions.rs
pub(crate) fn spawn_report(&self, workspace: &Path, model: &SessionDefault, approve_project: bool)
    -> anyhow::Result<PiClient>;
// app/automations_run.rs
pub(super) struct Started { pub client: PiClient, pub session: PathBuf, pub session_id: String }
pub(super) fn start(launch: impl FnOnce() -> anyhow::Result<PiClient>, automation: &Automation, title: &str)
    -> Result<Started, (Failure, String)>; // blocking; background executor only
```

- [ ] **Step 1: Failing tests:**
  - `spawn_report` with `guard` or `workflow` set to `None` is an error. Its environment has `ORBIT_REPORT_ONLY=1`, `ORBIT_MCP_SECRET_NAMES=[]` and no app-control extension, skill or socket. An ordinary `spawn` has `ORBIT_REPORT_ONLY=""`. (Split building the arguments and environment from spawning if needed to test it, and share it with `spawn`.)
  - `start` with a scripted pi, modelled on `FakePi` in `auto_fix_tests.rs`: both confirmations → `Started` with the path and id from `get_state`, and `set_session_name` was sent. Only one confirmation → `(Extensions, _)`. pi exits at once → `(Start, _)`. `get_state` names another model than the one chosen → `(Model, _)`; with no model chosen, any is fine.
- [ ] **Step 2:** `cargo test -p orbit-pi --bin orbit-pi automations` → FAIL.
- [ ] **Step 3: Implement.** `start` launches, then collects events until both `orbit-report-only` confirmations arrive, for at most 30 seconds, cancelling any other question. Then `GetState`, compare the model, `SetSessionName`. With no model chosen, the caller passes `SessionDefault::load()`.
- [ ] **Step 4:** Run again → PASS. By hand, with the installed pi: a temporary test or script that starts one run and prints the confirmations; remove it afterwards. This is the first proof that pi forwards `setStatus` during `session_start`. If it does not, stop and report it: Task 1 needs another signal. Commit: `feat(automations): start a pi that is proven locked`.

### Task 5: Run, watch and finish

**Files:** Modify `src/app/automations_run.rs`, `src/app.rs`, `src/app/events.rs`, `src/app/session.rs`, `src/app/sidebar.rs`, `src/app/composer_ops.rs`, `src/app/view.rs`; create `src/app/automations_tests.rs`

**Interfaces:**
- Consumes: Tasks 3 and 4; `LocalPi::into_parked`, `ParkedSession::prompt`, `OrbitApp::{park, drop_client, respawn_into_session, post_notification, local_project_trust_for}`; `archive::add`, `pins::contains`, `workflow::persist_for`
- Produces:

```rust
pub(super) struct Automations {
    pub store: Store,
    pub error: Option<String>,      // unreadable file; nothing runs while set
    pub waiting: Vec<String>,       // Run now, in order, no repeats
    current: Option<Current>,       // run id, automation id, session, deadline, Runner
    /* pending reads and edits */
}
impl OrbitApp {
    pub(super) fn tick_automations(&mut self, cx: &mut Context<Self>); // beside tick_auto_fix
    pub(super) fn edit_automations(&mut self, edit: impl Fn(&mut Store) + Send + 'static);
    pub(super) fn run_automation_now(&mut self, id: &str, cx: &mut Context<Self>);
    pub(super) fn automation_run_of(&self, session: &Path) -> Option<&Run>;
}
// ParkedSession and OrbitApp both gain `report_only: bool`, moved when a chat is parked or opened.
```

- [ ] **Step 1: Failing app tests** (`cfg(test)` uses the store in memory, as auto-fix does; time is passed in):
  - Run now with a report: the chat is in `lives`, the prompt arrived once, the run is `Report`, `awaiting_review` has the chat, one toast, and the process is gone.
  - `NOTHING_TO_REPORT`: `Quiet`, chat archived, no toast, no mark.
  - An agent error: `Failed`, mark and toast. The third in a row: paused, and the toast says so.
  - Past the limit: process gone, `Failed { why: Timeout }`.
  - A missing folder: `Failed { why: Folder }`, no process started.
  - Two Run now requests: the second starts only after the first ends. The same one twice is queued once.
  - A question from another extension mid-run is cancelled, both in the background and with the chat on screen.
  - Opened mid-run and finished on screen: recorded once, no toast, `read` is true, and the new process is an ordinary one on the same chat. Opened and left again mid-run: still `report_only`, still recorded once.
  - With the chat on screen during a run, `set_workflow_mode` does nothing and the mode control is disabled.
  - Stop: `Stopped`, no mark, failure count unchanged.
  - When a run finishes, the automation's older chat is archived if read; not if unread, pinned, or holding more than one user message.
  - The page's store from another Orbit has a `Running` run and `Runner::take` succeeds: it becomes `Interrupted`.
- [ ] **Step 2:** `cargo test -p orbit-pi --bin orbit-pi automations` → FAIL.
- [ ] **Step 3: Implement.**
  - `tick_automations` returns at once unless a second has passed. It re-reads the file every 30 seconds through `small_store::ask`, and at launch.
  - Start when idle: the first of `waiting`, else `store.due`. If Run now picks an automation that is also due, pass its due time. Take the `Runner`, then `interrupt_running`, then `begin`, all in the store thread; then `start` on the background executor.
  - Untrusted or undecided folders start with `approve_project = false`; never open the trust prompt.
  - Register the run as `current` before sending the prompt. Then `into_parked`, `park`, and `prompt`. Save the chat's mode as Ask.
  - `notify_turn_finished` returns early for the current run's chat. `tick_automations` reads the status the way `settle_auto_fix` does, takes the summary from whichever transcript holds the chat, and does the marking and notifying itself.
  - At the end: `finish`, remove the chat from `lives` (or `drop_client` and `respawn_into_session` if it is on screen), drop the `Runner`, then archive.
  - Opening a run's chat, or finishing it in front of the person, sets `read`. At launch, unread `Report` and `Failed` runs go back into `awaiting_review`.
- [ ] **Step 4:** Run again → PASS. Also run `auto_fix_tests`, `session_park_tests` and `notification_tests`. Commit: `feat(automations): run a report in the background`.

### Task 6: The page

**Files:** Create `src/app/automations_ui.rs`; modify `src/app.rs`, `src/app/view.rs`, `src/app/events.rs`, `src/app/session.rs`, `src/app/worktrees.rs`, `src/commands.rs`, `src/main.rs`, `src/app/pickers.rs`, `locales/en.yml`; test in `src/app/automations_tests.rs`

**Interfaces:**
- Consumes: Task 5's `OrbitApp` methods
- Produces: action `ToggleAutomations`, `CommandId::ToggleAutomations` (no default shortcut, icon `icons/clock.svg`), `OrbitApp::{automations_open, open_automations, close_automations}`

- [ ] **Step 1: Read** `.agents/skills/orbit-design/SKILL.md`, `src/app/worktrees.rs` (a page the app owns) and the Skills page in `src/app/settings.rs` (`settings_pane`, list beside detail).
- [ ] **Step 2: Failing tests**, clicking through `debug_selector`s `sidebar-automations`, `automations-new`, `automation-row-<id>`, `automation-save`, `automation-run-now`:
  - The sidebar row, under Search, opens and closes the page. Opening Git, Usage, Worktrees, Files, Review or a chat closes it, and the reverse. Add `automations_open` to `chat_column_covered`, the test beside it, and `feature_open` in `view.rs`.
  - New automation saves name, prompt, project, model, thinking and schedule. Save is disabled while the name, prompt or project is empty.
  - Changing only the prompt does not move the schedule (`handled` is unchanged).
  - Typed, unsaved text survives a finished run and a re-read of the file. If the automation was deleted elsewhere, saving creates it again.
  - Delete asks first, says the chats are kept, and is refused while it runs.
  - A run row opens its chat; a deleted chat's row says so and does nothing.
  - An unreadable file shows its error and path, and no New automation button.
- [ ] **Step 3:** `cargo test -p orbit-pi --bin orbit-pi automations` → FAIL.
- [ ] **Step 4: Implement** as sketched in the spec. Reuse the existing model, thinking and project pickers. Times go through `clock::time`. The form carries this text: "Reports can read this project's files and local git history. They can't change files or read GitHub, the web or MCP servers. Automations run only while Orbit is open."
- [ ] **Step 5:** Run again → PASS. Then `bacon run`: check the page in a light and a dark palette, at the narrowest window, and by keyboard alone. Commit: `feat(automations): a page to create and follow them`.

### Task 7: On schedule, end to end

**Files:** Modify `src/app/automations_run.rs`, `src/app/automations_tests.rs`

**Interfaces:**
- Consumes: everything above. Task 5 already starts what is due; this task proves it and turns it on outside tests.

- [ ] **Step 1: Failing or first-time tests** with a fake clock: a due time starts one run whose row shows the due time; a jump of three days starts one; two automations due together run one after the other; a time that passes during the automation's own run is skipped; nothing starts while `error` is set.
- [ ] **Step 2:** `cargo test -p orbit-pi --bin orbit-pi automations` → fix until PASS.
- [ ] **Step 3: By hand**, in the bundled app (`scripts/run-bundled.sh`), and record each result:
  - An hourly automation a few minutes ahead, window closed to the tray: banner arrives, and a click opens the report.
  - One due while the Mac sleeps: one run after waking, marked with its due time.
  - Access mode on Full access, and a prompt that says to create a file: no file, and `git status` is clean.
  - The same with the sandbox on.
  - Quit during a run, then reopen: the run says it was interrupted.
- [ ] **Step 4:** Commit: `feat(automations): run on schedule`.

### Task 8: Translations and docs

**Files:** Modify `locales/*.yml`, `INTENT.md`, `README.md`, `CHANGELOG.md`, `docs/agent-reference.md`, `crates/orbit-pi/docs/permissions.md`

- [ ] **Step 1:** `python3 scripts/check_i18n.py --sync`, translate the new lines in every locale, then `python3 scripts/check_i18n.py` and `cargo test -p orbit-pi --bin orbit-pi i18n` → PASS.
- [ ] **Step 2:** `INTENT.md`: decision **D37 — Automations are locked chats, scheduled inside Orbit** (choice, the lock and its confirmation, the runner lock, consequences: only while Orbit is open; no GitHub, web or MCP) and an *Implementation status* entry. `README.md` feature. `CHANGELOG.md` under `[Unreleased]` → Added. The new files in the reference's file map. The lock in `permissions.md`.
- [ ] **Step 3: Final checks:** `cargo clippy -p orbit-pi --all-targets -- -D warnings`; `python3 scripts/check_states.py`; the three extensions' tests; `cargo test -p orbit-pi --bin orbit-pi automations`; `git diff --check`. All clean.
- [ ] **Step 4:** Commit: `docs(automations): describe scheduled reports`.
