# Sandboxing Stage 1 (macOS files) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** On macOS, an opt-in switch confines the agent's commands to the project, with no network, and asks before one leaves.

**Architecture:** The bundled guard extension gains `sandbox.js` (rules → Seatbelt profile) and registers a replacement `bash` tool that runs each command through `/usr/bin/sandbox-exec -p`. The guard's `tool_call` hook asks for exits and outside edits. Rust owns the setting (`~/.orbit-pi/sandbox.json`), the switch and the labels.

**Tech Stack:** pi extension API (plain ESM), Seatbelt, `node --test`, Rust, GPUI 0.3.0.

**Spec:** `docs/superpowers/specs/2026-12-25-sandboxing-design.md`

## Global Constraints

- No new dependency. Off by default. macOS only; other platforms and SSH sessions behave exactly as today.
- With the setting off, pi's own `bash` tool is untouched.
- Import pi with `await import("@earendil-works/pi-coding-agent")` inside a handler. A static import breaks `node --test`, and the dynamic one fails if the local `guard-extension` folder has a `package.json`, so do not add one there.
- Every refusal starts with `Blocked:` or `Denied in Orbit` (`isDenial` in `contrib/orbit-subagents-extension/run.js`).
- Seatbelt: the last matching rule wins; patterns have no `{n}`; paths are real paths (`/private/var`, not `/var`).
- Tests that call `sandbox-exec` skip off macOS and when it cannot nest (exit 71). Run them outside any sandbox, and report skips.
- UI work follows `.agents/skills/orbit-design/SKILL.md`. Stay on the current branch; commit by path.

## Review Focus

- A branch called `feat/hooks` or `config`: commits normally, though the names match protected files (Task 1).
- The project path contains a space, quote, `(` or `.`: rules match exactly that folder (Task 1).
- The session's folder is a subfolder of the repository: commits work, sibling folders stay read-only (Task 1).
- A subagent started in another folder: gains no write access there (Task 2).
- Another extension changes a command after the person approved it: it does not run (Task 2).

---

### Task 1: The rules

**Files:** Create `contrib/orbit-guard-extension/sandbox.js`, `sandbox.test.mjs`

**Produces:**

```js
export function readSandboxEnabled(file = sandboxFilePath()) // → boolean; missing file: false; unreadable or malformed: true
export function resolveScope(cwd, { home, parentRoot }) // → { root: string|null, gitDirs: [{ path, kind: "main"|"linked"|"common" }] }
export function buildProfile(scope, { tmp, userTemp, home }) // → Seatbelt profile text
export function wrapCommand(profile, command) // → one shell command line
export function canWrite(scope, file, { tmp, home }) // → boolean
```

`parentRoot` is `ORBIT_SANDBOX_ROOT`: `""`/unset for a main session, a path for a child, or `"none"` when the parent had no writable folder.

- [ ] **Step 1: Failing tests for the pure parts**
  - `readSandboxEnabled`: missing → `false`; `{"enabled":true}` → `true`; `{"enabled":false}` → `false`; `{broken` → `true`.
  - `resolveScope` returns real paths. `root` is `null` when `cwd` is home, `/`, or any ancestor of home; when `parentRoot` is `"none"`; and when `cwd` is outside `parentRoot`.
  - Git folders: `<root>/.git` → none listed (it is inside the root); a repository above `cwd` → its `.git` as `main`; a linked worktree → its private folder as `linked` and the shared one as `common`.
  - A `.git` file whose target's `gitdir` file does not name it back → no git folders.
  - `canWrite`: `true` for a new file in the root. `false` for `../x`, a symlink inside the root to an outside folder, `.git/hooks/x`, `.GIT/config`, `.pi/x.js`, `~/.orbit-pi/x`. A path that does not exist resolves through its nearest existing parent.
- [ ] **Step 2:** `node --test contrib/orbit-guard-extension/sandbox.test.mjs` → FAIL (module missing).
- [ ] **Step 3: Implement.** `buildProfile` emits, in this order:

```scheme
(version 1)
(deny default)
(allow process-exec) (allow process-fork)
(allow process-info* (target same-sandbox)) (allow signal (target same-sandbox))
(allow file-read*) (allow file-test-existence) (allow file-ioctl)
(allow sysctl-read) (allow user-preference-read) (allow pseudo-tty)
(allow ipc-posix-sem) (allow ipc-posix-shm*)
(allow mach-lookup
  (global-name "com.apple.system.opendirectoryd.libinfo")
  (global-name "com.apple.system.logger") (global-name "com.apple.logd")
  (global-name "com.apple.system.notification_center")
  (global-name "com.apple.trustd.agent")
  (global-name "com.apple.SystemConfiguration.configd")
  (global-name "com.apple.bsd.dirhelper")
  (global-name "com.apple.PowerManagement.control")
  (global-name "com.apple.cfprefsd.daemon") (global-name "com.apple.cfprefsd.agent"))
(allow file-write* (literal "/dev/null") (literal "/dev/zero") (literal "/dev/tty")
  (literal "/dev/dtracehelper") (subpath "/dev/fd") (regex #"^/dev/ttys[0-9]+$"))
; then, generated:
; 1. allow: tmp, root, and names mktemp and clang generate directly in userTemp:
;    tmp.<10 alphanumerics>, TemporaryDirectory.<6>, <name>-<6 or 8 hex>[.ext]
; 2. allow: "main" git folder whole; "linked" folder whole;
;    "common" only objects, refs, logs, packed-refs, packed-refs.lock, packed-refs.new
; 3. deny, any letter case: under the root, any `.git` itself, and inside any .git
;    (and every listed git folder) hooks/**, config, config.worktree, commondir, gitdir
; 4. allow again: objects, refs and logs of the session's own repository
; 5. deny, any letter case: any `.pi` under the root; then home/.pi, home/.orbit-pi
```

  Escape `\` and `"` in string literals, and every pattern character in regex paths. Rule 4 exists because a branch `feat/hooks` is a file `refs/heads/feat/hooks`. `wrapCommand` returns `exec /usr/bin/sandbox-exec -p '<profile>' "${BASH:-/bin/bash}" -c '<command>'` with single quotes escaped; `exec` keeps the process id pi kills on Stop.
- [ ] **Step 4:** Run again → PASS.
- [ ] **Step 5: Tests against the real sandbox**, in a temporary repository whose path contains a space, `'`, `(` and `.`:
  - Succeed: write a file; `mktemp`; `git add` + commit; commit on `feat/hooks`; a commit in a linked worktree; a commit from a subfolder session.
  - Fail, leaving the target unchanged: write `../out`; write `.git/hooks/pre-commit`; `git config a.b c`; `mv .git g2`; `git init sub`; write `.pi/x.js`; hard-link then append to an outside file; from a subfolder, write a sibling folder; connect to a listener the test opened on 127.0.0.1.
- [ ] **Step 6:** Run outside any sandbox → PASS, 0 skipped. Commit: `feat(sandbox): macOS sandbox rules for agent commands`.

### Task 2: The command tool and the questions

**Files:** Modify `contrib/orbit-guard-extension/index.js`, `policy.js`, `index.test.mjs`, `policy.test.mjs`

**Consumes:** Task 1.

**Produces:** titles `[orbit-guard] <kind>\t<detail>` with three new kinds: `sandbox-exit`, `sandbox-unavailable`, `outside-edit`; env `ORBIT_SANDBOX_ROOT`.

- [ ] **Step 1: Failing tests** with the fake pi, a fake runner and injected platform:
  - Setting off, or platform not `darwin`: nothing is registered; every existing test still passes.
  - Setting on: `bash` is registered at `session_start`, or at the next `before_agent_start` if turned on later. Not registered when `pi.getActiveTools()` lacks `bash`.
  - The registered tool keeps pi's `shellPath` and `shellCommandPrefix` from `pi.getSettings()`.
  - Full access, plain command: no question, and the runner receives the wrapped command.
  - Full access, `unsandboxed: true`: one question, options exactly `Allow once` and `Deny`. Allowed → unwrapped. Denied → blocked.
  - The same with a matching Allow rule still asks; with a Deny rule, in Full access too, it is refused without asking; with no UI it is blocked.
  - `unsandboxed: true` without a reason → blocked: `Blocked: say in "reason" why this has to run outside the sandbox.`
  - The command changes between approval and execution, or `execute` gets a call id nobody approved → throws, runs nothing.
  - `edit` / `write` outside `canWrite`: asks in Auto-accept edits and Full access, even when the tool is on the allowlist; inside, behaves as today.
  - Preflight fails: every `bash` call asks as `sandbox-unavailable`; with no UI, blocked.
  - Turned on mid-run before `bash` is registered: `bash` is blocked with `Blocked: the sandbox was just turned on. It starts with the next message.` Turned off: commands run unwrapped.
  - `ORBIT_SANDBOX_ROOT` is set after `resolveScope` (`"none"` for a null root), and a child whose folder is outside it gets no writable root.
- [ ] **Step 2:** `node --test contrib/orbit-guard-extension/*.test.mjs` → FAIL.
- [ ] **Step 3: Implement.**
  - `session_start`: resolve and pin the scope once, before any command can change the folder. Make the private temp folder with `mkdtemp` in `getconf DARWIN_USER_TEMP_DIR`. Preflight by running `/usr/bin/true` with the profile. Remove the temp folder on `session_shutdown`.
  - Tool: spread `createBashToolDefinition(cwd, options)`, add `unsandboxed` (boolean) and `reason` (string), and pass `operations` that wrap `createLocalBashOperations({ shellPath })`. Set `TMPDIR`, `TMP` and `TEMP`.
  - Record `toolCallId → command` on approval; `execute` consumes it and compares.
  - Detail: the full command up to 2,000 characters, then ` — ` and the reason. A longer command is blocked, never cut, so nobody approves what they cannot read. Newlines show as `⏎`.
  - Added prompt guideline: `Commands run in a sandbox: they can write only to the project and $TMPDIR, and have no network. Git hooks, git config and .pi are read-only. If a command fails because of this, run it again with unsandboxed: true and a short reason; the user is asked. Do not work around it.` When the root is `null`, say only `$TMPDIR` is writable.
- [ ] **Step 4:** Run again → PASS. Also `node --test contrib/orbit-subagents-extension/*.test.mjs contrib/orbit-workflow-extension/*.test.mjs` → PASS. Commit: `feat(sandbox): run agent commands in the sandbox and ask before leaving it`.

### Task 3: Ship it and store the setting

**Files:** Create `crates/orbit-pi/src/sandbox.rs`. Modify `main.rs` (module), `bundled_extensions.rs`.

**Produces:**

```rust
pub(crate) fn supported() -> bool;                          // macOS with /usr/bin/sandbox-exec
pub(crate) fn enabled() -> bool;                            // false when missing, true when unreadable
pub(crate) fn set_enabled(enabled: bool) -> Result<(), String>; // atomic, 0600, like AccessMode::persist
```

- [ ] **Step 1: Failing tests:** the setting round-trips; malformed reads as on; `install_guard` and `REMOTE_GUARD_FILES` include `sandbox.js` (both, because `index.js` imports it); the launch script still fits one shell argument (existing test); a main session's environment sets `ORBIT_SANDBOX_ROOT` to `""`, so a value inherited by Orbit never reaches pi.
- [ ] **Step 2:** `cargo test -p orbit-pi --bin orbit-pi sandbox` and `… bundled_extensions` → FAIL.
- [ ] **Step 3:** Implement → PASS. Commit: `feat(sandbox): ship the sandbox and store its setting`.

### Task 4: The switch and what people see

**Files:** Modify `app.rs` (`sandbox_enabled: bool`), `app/permissions_ui.rs`, `app/permissions_ui_tests.rs`, `app/view.rs` (`approval_bar`, `access_chip`), `app/session_pull_ui.rs` (`access_row`), `access.rs`, `locales/*.yml`

**Consumes:** Task 2's kinds, Task 3's functions.

- [ ] **Step 1: Failing tests:**
  - The page shows a **Sandbox** section above Baseline when `supported()`, and none otherwise. The switch saves; a failed save shows an error and leaves the switch as it was.
  - Each new kind has its own heading; an ordinary `bash` request keeps `Allow bash?`.
  - The chip tooltip and Session details say the sandbox is on only for a local session with it on.
  - `AccessMode::FullAccess` says it may ask while the sandbox is on.
- [ ] **Step 2:** `cargo test -p orbit-pi --bin orbit-pi permissions_ui` → FAIL.
- [ ] **Step 3: Implement** with `crate::ui::switch::switch` and `setting_row`. Copy for `en.yml`:

| Key | Text |
|---|---|
| `sandbox.title` | Sandbox |
| `sandbox.switch` | Run agent commands in a sandbox |
| `sandbox.description` | Commands can change only this project and temporary files, and can't use the network. The agent asks you before running one outside it. |
| `sandbox.limits` | MCP servers, other extensions' tools and commands you type with ! are not sandboxed. Commands can still read your files. |
| `sandbox.exit_heading` | Run outside the sandbox? |
| `sandbox.unavailable_heading` | The sandbox isn't working. Run without it? |
| `sandbox.edit_heading` | Edit a protected file or one outside the project? |
| `sandbox.mode_on` | %{mode}, sandbox on |
| `access.full_access_sandbox_hint` | Work in the project without prompts, ask before leaving the sandbox |

  Also adjust `permissions.full_access_row_description` while the sandbox is on; it says nothing is blocked. The bar truncates the command, so confirm its tooltip shows all of it.
- [ ] **Step 4:** `python3 scripts/check_i18n.py --sync`, translate the new lines, then `python3 scripts/check_i18n.py`, `cargo test -p orbit-pi --bin orbit-pi i18n` and the Step 2 tests → PASS. Commit: `feat(sandbox): sandbox switch, labels and approval headings`.

### Task 5: Docs and a live check

**Files:** `INTENT.md` (D36, amend D19, *Implementation status*), `SECURITY.md`, `README.md`, `CHANGELOG.md`, `docs/agent-reference.md`, `crates/orbit-pi/docs/permissions.md`

- [ ] **Step 1:** Update them. `SECURITY.md` and `README.md` say Orbit adds no sandbox: replace that with what is confined, what is not, and the spec's known limits. Invite reports of escapes.
- [ ] **Step 2:** `bacon run`, a real model, a throwaway repository, Full access, sandbox on. Confirm:
  - It edits, builds and commits with no question.
  - "Push this branch" fails, then asks to leave with a reason. Deny stops it; Allow once runs it.
  - "Add a pre-commit hook" asks. A subagent told to write to the Desktop is refused.
  - Stop ends a sandboxed `sleep 60`, and `!git push --dry-run` runs unconfined.
  - With the switch off, all of it behaves as before.
- [ ] **Step 3:** `node --test contrib/orbit-guard-extension/*.test.mjs` (outside any sandbox), `cargo clippy -p orbit-pi --all-targets -- -D warnings`, `git diff --check`. Commit: `docs(sandbox): describe the macOS sandbox`.
