# Sandboxing Stage 2 (sites and folders) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A sandboxed command can reach a site, or write one more folder, once the person allows it: for that command, the chat, or always.

**Architecture:** Each command gets its own proxy inside the guard (`network.js`), and its Seatbelt profile opens only that port. `approvals.js` holds what is allowed and asks for the rest through the guard's one queue. Rust draws the questions, closes withdrawn ones, and lists and removes what is saved.

**Tech Stack:** Node `http`/`net`/`dns` (plain ESM), Seatbelt, `node --test`, Rust, GPUI 0.3.0.

**Spec:** `docs/superpowers/specs/2026-12-25-sandboxing-stage-2-design.md`, on top of `2026-12-25-sandboxing-design.md`

## Global Constraints

- No new dependency. macOS only, and only while the sandbox is on. With it off, on other platforms and on SSH hosts, nothing changes: hosts keep the stand-in `REMOTE_SANDBOX_JS`.
- Leaving the sandbox still asks every time and is never saved.
- Any failure (proxy, file, lookup, no one to ask) leaves the command with less access, never more.
- Refusals start with `Blocked:` or `Denied in Orbit` (`isDenial` in `contrib/orbit-subagents-extension/run.js`).
- Never import pi statically, and never add a `package.json` to the local guard folder.
- Tests use local servers and an injected `lookup`; none uses the internet.
- `sandbox-exec` tests skip inside another sandbox. Run them outside one and report skips.
- One Cargo job at a time. UI follows `.agents/skills/orbit-design/SKILL.md`. Stay on the current branch; commit by path; do not push.

## Review Focus

- An allowed name that resolves to this Mac or a private address, or changes its answer between check and connection: refused (Task 1).
- A name made to carry data (`<secret>.evil.com`): not looked up before the person agrees (Task 1).
- The person is typing when a question appears and presses Enter: nothing is allowed (Task 6).
- The command ends, or is stopped, while its question is open, also in a chat in the background: the question closes, and the next one works (Tasks 4 and 6).
- A narrow window: all four buttons and the site's whole name can be seen (Task 6).

---

### Task 1: The proxy

**Files:** Create `contrib/orbit-guard-extension/network.js`, `network.test.mjs`

**Produces:**

```js
export function siteOf(host, port)      // → "name" for 80/443, "name:port" otherwise, null if not a valid host
export function isPublic(address)       // → boolean, IPv4 and IPv6
export async function startProxy({ allow, lookup, connect }) // → { port, close() }
// allow(site) → Promise<boolean>; lookup(host) → Promise<string[]>; connect(port, address) → net.Socket
// close() ends the server and every connection
```

- [ ] **Step 1: Failing tests:**
  - `siteOf`: lowercases, drops one trailing dot, turns `bücher.de` into `xn--bcher-kva.de`; `("a.com", 22)` → `a.com:22`; `null` for an empty name, over 253 characters, spaces, control characters, `@`, `/`, and ports outside 1–65535.
  - `isPublic` is false for `127.0.0.1`, `0.0.0.0`, `10.0.0.1`, `100.64.0.1`, `169.254.169.254`, `172.16.0.1`, `192.168.1.1`, `198.18.0.1`, `224.0.0.1`, `255.255.255.255`, `::`, `::1`, `fe80::1`, `fc00::1`, `ff02::1`, `::ffff:127.0.0.1`, `64:ff9b::7f00:1`, and anything that is not an address; true for `1.1.1.1` and `2606:4700:4700::1111`.
  - CONNECT and a plain `http://` request both arrive when allowed, and both get 403 when not. Bytes sent straight after CONNECT are not lost.
  - A second plain request to another site on the same connection is asked about again. The site comes from the request's URL, and the `Host` header is rewritten to match it.
  - `lookup` is not called until `allow` has answered true, and `connect` gets the very address that was checked. If any address found is not public, the site is refused.
  - An address in place of a name is refused without calling `allow` when it is not public. So are `localhost`, `*.localhost`, `*.local`, and addresses in disguise: `0x7f.1`, `2130706433` and `127.1` all become `127.0.0.1`.
  - The client hanging up while `allow` waits, and `close()` during a transfer, leave no open socket and throw nothing.
- [ ] **Step 2:** `node --test contrib/orbit-guard-extension/network.test.mjs` → FAIL, module missing.
- [ ] **Step 3: Implement.** Listen on `127.0.0.1`, port 0. Use `net.BlockList` for the ranges, and `url.domainToASCII` for names. Reply `HTTP/1.1 200 Connection Established` to CONNECT. A refusal's body is `Blocked by Orbit's sandbox: <site>`. `lookup` defaults to `dns.promises.lookup(host, { all: true })`. Drop `Proxy-*` and hop-by-hop headers from plain requests.
- [ ] **Step 4:** Run again → PASS. Commit: `feat(sandbox): a proxy that asks before each site`.

### Task 2: The rules for a port and for folders

**Files:** Modify `sandbox.js`, `sandbox.test.mjs`

**Produces:**

```js
buildProfile(scope, { tmp, userTemp, home, port = null, folders = [] })
canWrite(scope, file, { tmp, home, folders = [] })
export function folderRequest(text, scope, { cwd, home, tmp })
// → { path } the real path to ask about | { inside: true } already writable | { block: "Blocked: …" }
```

- [ ] **Step 1: Failing tests** (`works` / `refused` with the real `sandbox-exec`):
  - With `port`, a command reaches a local server on that port and no other; without it, none.
  - With a folder: files in it can be written; its siblings cannot; `.git` and `.pi` anywhere in it, in any letter case, cannot be written, made or moved into place; the folder itself cannot be renamed, removed or swapped for a link.
  - A folder named `it's a (test) v1.0 "é"` works, and only that one.
  - `folderRequest`: expands `~`, follows links to the real path; `inside` for a folder in the project. Blocks a missing folder, a file, home, `/`, a folder containing the project or any of `scope.gitDirs`, `~/.pi`, `~/.orbit-pi`, and anything in a `.git` or `.pi`.
  - `canWrite` agrees with the profile for each of the cases above.
- [ ] **Step 2:** `node --test contrib/orbit-guard-extension/sandbox.test.mjs` outside a sandbox → the new tests FAIL.
- [ ] **Step 3: Implement.** Folders join `allow` and `places`; deny `/.git(/.*)?$` within them whole, after `allowAgain`; pin each folder with a `literal`. The port adds `(allow network-outbound (remote ip "localhost:<port>"))`.
- [ ] **Step 4:** Run again → all PASS, the stage 1 tests included. Commit: `feat(sandbox): rules for one port and for allowed folders`.

### Task 3: What is allowed, and for how long

**Files:** Create `approvals.js`, `approvals.test.mjs`. Modify `policy.js` (options).

**Produces:**

```js
// policy.js, in this order on the bar
export const OPTION_ALLOW_CHAT = "Allow for this chat";
export const OPTION_ALWAYS = "Always allow";
export const LASTING_OPTIONS = [OPTION_ALLOW_ONCE, OPTION_ALLOW_CHAT, OPTION_ALWAYS, OPTION_DENY];

// approvals.js
export function readSaved(file)            // → { sites: string[], folders: string[], damaged: boolean }
export function save(kind, value, file)    // kind "sites" | "folders" → boolean
export function createApprovals({ inherited = "" })
// → { folders(), allowed(kind, value), remember(kind, value, choice), forCommand(askSite) , export() }
// forCommand(askSite) → { allow(site) → Promise<boolean>, refused: Set<string>, end() }
// askSite(site, signal) → Promise<option | undefined>
```

- [ ] **Step 1: Failing tests:**
  - `~/.orbit-pi/sandbox-allow.json` holds `{"sites":[…],"folders":[…]}`. Missing reads as empty. Invalid JSON, a wrong shape or a non-string entry reads as empty and `damaged`; `save` then returns false and leaves the file's bytes as they were. Saving is atomic, `0600`, and keeps entries another chat added meanwhile.
  - "Allow once" lasts for that `forCommand` only; "for this chat" for later ones; "Always" for a new `createApprovals` too. When "Always" cannot be saved, it counts for the chat.
  - Deny, and no answer, hold until `end()`: a second try does not ask. The next command asks again.
  - Ten calls to `allow` for one site at once ask once.
  - A site removed from the file is asked about again at the next connection, and a removed folder is gone from `folders()`.
  - `end()` aborts the open question's signal and resolves its waiters to false.
  - `export()` gives the chat's sites and folders as JSON, and `createApprovals({ inherited })` starts from it. Damaged `inherited` gives nothing.
- [ ] **Step 2:** `node --test contrib/orbit-guard-extension/approvals.test.mjs` → FAIL.
- [ ] **Step 3:** Implement → PASS. Commit: `feat(sandbox): remember allowed sites and folders`.

### Task 4: Commands that ask as they connect

**Files:** Modify `sandbox-tool.js`, `index.js`, `sandbox-tool.test.mjs`, `crates/orbit-pi/src/bundled_extensions.rs` (`GUARD_FILES`)

**Consumes:** Tasks 1–3. **Produces:**

```js
createSandbox(pi, { …, ask, proxy = startProxy })  // ask(ctx, title, options, signal) is index.js's, with its queue
export const ASK_SITE = "sandbox-site";            // detail: `${site} — ${oneLine(command)}`
export const WITHDRAWN = "orbit-guard-withdrawn";  // setStatus key; the text is the question's whole title
```

- [ ] **Step 1: Failing tests** (fake pi, fake `proxy` that exposes its `allow`):
  - Each confined command starts a proxy, its profile names that port, and the proxy closes when the command ends, fails or is stopped.
  - It gets `HTTP_PROXY`, `HTTPS_PROXY`, `http_proxy` and `https_proxy` as `http://127.0.0.1:<port>`, `NODE_USE_ENV_PROXY=1`, and `npm_config_cache`, `PIP_CACHE_DIR`, `BUN_INSTALL_CACHE_DIR` and `BUN_TMPDIR` inside `tmp`. `NO_PROXY`, `no_proxy`, `ALL_PROXY` and `all_proxy` are removed. Unsandboxed commands get none of this.
  - A new site asks with `LASTING_OPTIONS`; a refused one adds `[Orbit's sandbox blocked: evil.com]` as the output's last line, once per site.
  - With no one to ask, nothing is asked and the line ends `Ask the main agent to allow it.`
  - A proxy that cannot start: the command runs with no port in its profile.
  - `timeout: 1` with a question open for 2 s and 0.2 s of work does not time out; one with 1.2 s of work does, with pi's own `timeout:1` message. An invalid timeout still gives pi's error.
  - A command that ends during its question sends `setStatus(WITHDRAWN, title)`, and the next question is asked. One still queued is never shown.
  - `ORBIT_SANDBOX_ALLOW` carries `export()` to subagents, and is kept from the first load like `inheritedRoot`. A new session in the same process starts from the inherited value, not the last chat's.
- [ ] **Step 2:** `node --test contrib/orbit-guard-extension/sandbox-tool.test.mjs` → FAIL.
- [ ] **Step 3: Implement.** Pass pi's runner no timeout: a timer of our own, stopped while a question is open, aborts through `AbortSignal.any` and then throws `timeout:<seconds>`. Build the profile per command. Give `ctx` to the runner per call, not from session start. New guideline: `Commands run in a sandbox: they can write only to <where>. The user is asked when a command connects to a new site. Local servers and private addresses cannot be reached. Git hooks, git config and .pi are read-only. If a command fails because of this, run it again with unsandboxed: true and a short reason; the user is asked. Do not work around it.`
- [ ] **Step 4:** Add `network.js` and `approvals.js` to `GUARD_FILES`. Run Step 2 → PASS, then `cargo test -p orbit-pi --bin orbit-pi bundled_extensions` → PASS. Commit: `feat(sandbox): ask when a command connects to a new site`.

### Task 5: Asking for a folder

**Files:** Modify `sandbox-tool.js`, `index.js`, `sandbox-tool.test.mjs`

**Consumes:** `folderRequest`, `createApprovals`. **Produces:** the `bash` parameter `write: string[]`; kind `ASK_FOLDER = "sandbox-folder"`; a verdict may carry `options`, and `sandbox.approve(id, allows, choice)` receives the answer.

- [ ] **Step 1: Failing tests:**
  - `write: ["~/.cargo/registry"]` with a reason asks once, with `LASTING_OPTIONS` and the detail `<real paths, comma separated> — <command> — <reason>`. The command then runs with those folders in its profile.
  - Already allowed, or inside the project: no question. Without a reason, more than five folders, or one that `folderRequest` blocks: refused without asking, with its message.
  - "Once" reaches only that command. "Chat" and "Always" also cover later commands that do not name the folder, and pi's edit and write tools.
  - The command changed after approval: refused. A Deny rule wins. A subagent is refused unless the folder is already allowed.
  - `write` together with `unsandboxed`: only the question about leaving, with Allow once and Deny.
- [ ] **Step 2:** Run → FAIL. **Step 3:** Implement, adding to the guideline: `To write another folder, name it in write with a reason. Cargo needs ~/.cargo/registry to download, Go needs ~/go/pkg.` Run → PASS, then `cargo test -p orbit-pi --bin orbit-pi bundled_extensions` (the stand-in still answers every call). Commit: `feat(sandbox): ask before a command writes another folder`.

### Task 6: What people see

**Files:** Modify `crates/orbit-pi/src/sandbox.rs`, `dialog.rs`, `app/view.rs` (`approval_bar`), `app/dialogs.rs`, `app/session_status.rs`, `app/events.rs`, `app/permissions_ui.rs`, `app/permissions_ui_tests.rs`, `app/settings.rs`, `access.rs`, `locales/*.yml`

**Consumes:** the kinds, `WITHDRAWN`, and the file of Task 3. **Produces:**

```rust
pub(crate) struct Saved { pub sites: Vec<String>, pub folders: Vec<String>, pub damaged: bool }
pub(crate) enum SavedKind { Site, Folder }
pub(crate) fn saved() -> Saved;
pub(crate) fn forget(kind: SavedKind, value: &str) -> Result<(), String>;
pub(crate) fn forget_all() -> Result<usize, String>;
```

- [ ] **Step 1: Failing tests:**
  - `Saved` reads the file as `readSaved` does, `damaged` included; `forget` removes one entry and keeps the rest; it refuses to rewrite a damaged file, while `forget_all` deletes it.
  - A `sandbox-site` question's heading names the site and its row says what the site could receive; `sandbox-folder` has its own heading. Rust's two status keys and the kinds match the text of `sandbox-tool.js`.
  - Both questions start with **Deny** highlighted, so a stray Enter allows nothing, also when a parked chat is opened again. Only "Allow once" is drawn as the main button. The older kinds are unchanged.
  - A withdrawn question closes the bar and returns focus without an answer being sent; in a parked session it clears both the bar and `pending_request`; a different title changes nothing. Its text never reaches the status line.
  - At the smallest window width the four buttons and the whole of a 60-character site name are laid out inside the bar. Put the buttons on their own row for these kinds.
  - Settings → Permissions lists saved sites and folders under the switch, each with a labelled Remove; empty shows one quiet line; damaged says so. A failed removal shows an error and keeps the row.
  - Settings → Privacy counts and clears these too.
- [ ] **Step 2:** `cargo test -p orbit-pi --bin orbit-pi -- sandbox dialog permissions_ui session_status session_park` → FAIL.
- [ ] **Step 3: Implement** with the existing section, row and button helpers. Read the file when the page opens and after a change, not on every frame. Copy for `en.yml`:

| Key | Text |
|---|---|
| `sandbox.site_heading` | Connect to %{site}? |
| `sandbox.site_warning` | It could also send that site any file it can read. |
| `sandbox.folder_heading` | Let commands change this folder? |
| `sandbox.folder_warning` | Other programs may use these files later. |
| `sandbox.saved_sites` | Allowed sites |
| `sandbox.saved_folders` | Allowed folders |
| `sandbox.saved_none` | Sites and folders you always allow appear here. |
| `sandbox.saved_damaged` | The saved list can't be read, so nothing in it is allowed. |
| `sandbox.saved_reset` | Clear list |
| `sandbox.forget` | Remove |
| `sandbox.forget_name` | Remove %{name} |
| `sandbox.forget_failed` | Could not remove it: %{error} |
| `sandbox.description` (changed) | Commands can change only this project and temporary files. Orbit asks before one connects to a new site, changes another folder, or runs outside the sandbox. |

- [ ] **Step 4:** `python3 scripts/check_i18n.py --sync`, translate, then `python3 scripts/check_i18n.py`, `cargo test -p orbit-pi --bin orbit-pi i18n`, and Step 2 → PASS. Commit: `feat(sandbox): site and folder questions, and the saved list`.

### Task 7: Docs and a live check

**Files:** `INTENT.md` (D36, *Implementation status*), `README.md`, `CHANGELOG.md`, `SECURITY.md`, `PRIVACY.md`, `docs/agent-reference.md`, `crates/orbit-pi/docs/permissions.md`

- [ ] **Step 1:** Update them with what now asks, how long answers last, and the spec's known limits. `PRIVACY.md`: the proxy runs on this Mac and sends nothing to Orbit.
- [ ] **Step 2:** `bacon run`, a real model, a throwaway repository, Full access, sandbox on. Confirm:
  - `npm install is-odd` asks about `registry.npmjs.org`; Allow once installs it, and doing it again asks again. "For this chat" stops asking, also for a subagent started later. "Always" survives a restart, and Remove brings the question back.
  - `cargo fetch` asks for the site and `~/.cargo/registry`; an HTTPS `git clone` still has to leave.
  - Deny shows the blocked line, and the agent explains it instead of retrying.
  - `curl http://127.0.0.1:<a local server>` and `curl http://169.254.169.254` are refused without a question.
  - Stop during a question closes it. A question in a background chat waits there.
  - Restore what was in `~/.orbit-pi/sandbox-allow.json` and `sandbox.json` before the check.
- [ ] **Step 3:** `node --test contrib/orbit-guard-extension/*.test.mjs` (outside any sandbox), the subagents and workflow suites, `cargo clippy -p orbit-pi --all-targets -- -D warnings`, `git diff --check`. Commit: `docs(sandbox): describe allowed sites and folders`.
