# Autonomous computer use — design

Status: draft for approval · 2026-12-08 · revises INTENT.md **D27**

## Intent

Today the agent cannot drive a Mac app. `computer_use` offers four one-shot
operations (snapshot, buttons, press, record), and every call needs a pi
confirm plus a window picker in the helper. The agent cannot click, type,
scroll, open apps or use menus. In practice it also failed: all seven recorded
snapshot calls ended in the generic "did not complete" error.

The user wants computer use that works like Claude Code's: the agent operates
apps on its own, step after step, after one approval per app per session. It
works **in the background**, so the person keeps using their Mac, and the
person **watches it live on screen**.

Success: in a local Orbit session the user says "open TextEdit, write a
haiku, and make the title bold". The agent asks once for TextEdit. The user
approves, then watches it happen in a live panel while doing something else in
another app. The chat keeps the screenshots the agent took as a record. Stop
ends it instantly.

## Goals

1. **Per-app, per-session grants** with access levels copied from Claude
   (view / click / full / never).
2. **App-scoped background actions**: screenshot, zoom, find element, click,
   type, key, scroll, drag, menu, focus, list windows, open app. These are
   aimed at one granted app's window without moving the real pointer or
   taking focus wherever macOS allows it.
3. **Full-screen control** for apps that ignore background input. It has its
   own approval and a floating "controlling your screen" badge with Stop.
4. **Clipboard read/write**, approved separately.
5. **Batches** (`app_batch`, `computer_batch`): stop at the first denial or
   failure, never re-run finished steps.
6. **Live preview (A)**: a *Computer* right dock in Orbit streams the
   controlled window and highlights the last action.
7. **Chat record (C)**: screenshots the agent requests appear in the
   transcript as ordinary image tool results. Other actions appear as compact
   activity rows.
8. **Keep the existing tools**: snapshot, buttons, press and record stay, with
   their current per-call prompts.

## Non-goals

- Remote (SSH) sessions and delegated subagents. Computer use stays local,
  main-session only, as today.
- Windows and Linux.
- Grants that outlive a session ("always allow").
- Sending the live preview stream to the model provider. Only screenshots the
  agent explicitly requests go to the model.
- An MCP server for outside clients (Claude Code etc.). Possible later; not in
  this design.

## Anti-goals (failure even if it "works")

- The model, pi, any extension or a `bash` command can grant itself an app,
  approve a card, or avoid Stop.
- Orbit, pi or the shell gain Screen Recording / Accessibility. Grants stay
  with the helper (the responsibility split in D27 is kept).
- The agent types into a Terminal or code editor, or acts on System Settings,
  password/auth prompts, Orbit itself, or the helper.
- A Stop that waits for the agent's current step, or needs a second click.
- The live stream blocks a frame, or the 90 ms heartbeat stalls on helper I/O.
- A capability shown in the UI that does nothing (Hard rule 5).

## Constraints

- GPUI 0.2.2 pinned. UI follows `.agents/skills/orbit-design/SKILL.md`, the
  `ui/` component layer (D22), theme tokens and localization (`tr!`, `en.yml`
  first, `check_i18n.py`).
- `crates/orbit-rpc` stays a transport (serde/serde_json/anyhow only). The new
  server lives in `crates/orbit-pi`.
- Bundled extensions stay zero-dependency ESM with `node --test` coverage and
  fail closed.
- No new crates without a stated reason. Unix sockets come from `std`, peer
  pid from `libc` (`LOCAL_PEERPID`, already a dependency).
- Helper: Swift 6, built by `scripts/build-computer-use.sh`, nested at
  `Contents/Helpers/Orbit Computer Use.app`, and it relaunches as its own
  responsible process (`Responsibility.swift`).
- Docs ship with the feature: INTENT.md (D27 revised plus implementation
  status), README, CHANGELOG, `docs/computer-use.md`,
  `docs/plans/computer-use-parity.md`.

## Approaches considered

| | How | Trade-off |
|---|---|---|
| A | The pi extension spawns and owns a long-lived helper; approvals via `ctx.ui.confirm`; Orbit connects to the helper for preview | Least Rust, but grants live in the pi process beside any third-party extension; Stop and lifecycle revocation have to be signalled into pi; Orbit must trust a helper it didn't start |
| **B (chosen)** | **Orbit owns the helper and the grant table; the extension is a thin relay to an Orbit socket** | Most new Rust (socket server, grant state, two UI surfaces), but approval and Stop live where the model can't reach them, and Orbit already knows the session lifecycle |
| C | The helper as an MCP server loaded by pi | Reusable elsewhere, but MCP has no path for Orbit's approval cards, preview or Stop, so B's parts get rebuilt anyway |

The user picked **B**.

## Design

### Components and data flow

```
 model ──tool call──▶ pi ──▶ orbit-computer-use-extension (Node, thin relay)
                                  │  unix socket, JSONL request/response
                                  ▼
                      Orbit: ComputerUseHost  (Rust, crates/orbit-pi)
                        • peer check (LOCAL_PEERPID == this session's pi pid)
                        • grant table per session, access levels, policy file
                        • approval cards, Stop, Computer dock, floating badge
                                  │  stdio JSONL (commands, results, preview frames)
                                  ▼
                      Orbit Computer Use.app  (Swift helper, long-lived per session)
                        • ScreenCaptureKit capture + SCStream preview
                        • AX actions, CGEventPostToPid, HID events (full screen)
                        • owns TCC grants (responsibility disclaimed)
```

**1. Helper becomes a long-lived worker (`serve` mode).** Orbit spawns
`orbit-computer-use serve` once per session, on first use, and keeps it while
grants exist. It still relaunches itself disclaimed before any TCC call. It
reads newline-delimited JSON commands on stdin and writes JSONL on stdout:
`{"id":…, "result":…}` / `{"id":…, "error":{"code":…}}` for commands, and
`{"preview":{"window":…, "jpeg":base64, "w":…, "h":…, "cursor":[x,y]?}}`
frames. It exits when stdin closes or its parent dies (the existing watchdog).
The one-shot ops (`snapshot`, `buttons`, `press`, `record`,
`permission-status`, `request-permissions`) keep their CLI form and their
prompts unchanged.

The helper never decides a grant. It executes a command only for a
`(pid, bundle id, window id)` that Orbit names in that command, and it
re-checks the denylist and the policy file itself (defence in depth, as
today). Error codes are a fixed enum (`not_granted`, `window_gone`,
`permission_screen`, `permission_ax`, `permission_events`, `blocked`,
`unsupported_by_app`, `timeout`, `cancelled`, `internal`). They replace
today's single generic message, so failures can be diagnosed without leaking
private text.

**2. `ComputerUseHost` in Orbit (new `src/computer_use/` module plus
`src/app/computer_use_ui.rs`).**
- Listens on a per-session Unix socket at
  `~/.orbit-pi/run/cu-<random>.sock` (directory 0700, socket 0600). It is
  created when the session's pi is spawned, and the path is passed as
  `ORBIT_COMPUTER_USE_SOCKET`. The path is an address, not a credential: every
  connection is accepted only when `getsockopt(LOCAL_PEERPID)` equals that
  session's `PiClient::child_pid()`. `bash` and other children are refused.
- Holds the **grant table** for the session: `app → {level, bundle id, pid,
  granted_at}`, plus `full_control: bool` and `clipboard: bool`.
- Runs off the UI thread: one accept/reader thread per socket, one reader
  thread on helper stdout. Both feed channels that the 90 ms heartbeat drains
  (`try_recv`). Preview frames keep only the latest frame per session (drop
  older ones), so a slow frame never queues.
- Brokers each tool call: validate against grant and level → forward to the
  helper → return the result to the extension. Requests that need the person
  (`request_access`, `request_full_control`, clipboard) raise a native
  approval card and answer only after the person chooses.

**3. Extension (`contrib/orbit-computer-use-extension/`).** Keeps
`computer_use` (the four ops, unchanged) and registers the new tools. Each
execute() connects to `ORBIT_COMPUTER_USE_SOCKET`, sends
`{tool, params, callId}`, awaits the reply, honours `signal` (abort → send
`cancel` for that callId) and maps codes to fixed, non-sensitive messages.
With no socket (remote, subagent, non-macOS, helper missing) the new tools are
not registered, so none of them merely says "not implemented". Screenshot
results return `{type:"image"}` content, which makes them the chat record (C).

The access guard exempts these tools by provenance (the same mechanism as
today's `computer_use` exemption via `ORBIT_COMPUTER_USE_EXTENSION`), because
Orbit's own card is the approval. Settings → Permissions rules for *Other*
tools still apply first.

### Tools (names match Claude's so prompts and skills carry over)

| Tool | Needs | Notes |
|---|---|---|
| `request_access {apps:[name\|bundle]}` | — | Raises the per-app card. Returns the granted apps and their levels |
| `list_granted_applications` | — | |
| `app_release {app}` | — | No approval needed |
| `list_apps` | — | Running and installed apps, names and bundle ids only |
| `open_application {app}` | grant | Launches without activating where possible (`NSWorkspace.OpenConfiguration.activates = false`) |
| `app_list_windows {app}` | grant | Window ids, titles, frames |
| `app_screenshot {app, window?}` | view | JPEG ≤1280 px / 256 KiB, to the model |
| `app_zoom {app, region}` | view | Crop of the window at higher scale |
| `app_ax_find {app, query}` | view | Accessibility elements: role, label, frame, id (labels only; no secure field values) |
| `app_click {app, x,y \| element, button?, count?}` | click (left only) / full | |
| `app_scroll` | click | |
| `app_type`, `app_key`, `app_drag`, `app_menu`, `app_focus`, `app_bring_to_current_space` | full | |
| `app_batch {app, steps[]}` | per step | Stops at the first error |
| `read_clipboard` / `write_clipboard` | clipboard card | One grant per session |
| `request_full_control` / `release_full_control` | full-control card | Release never asks |
| `screenshot`, `left_click`, `type`, `key`, `scroll`, `mouse_move`, `computer_batch`, `switch_display` | full control | Display-wide |
| `computer_use {op}` | per-call prompts | Unchanged legacy tool |

Coordinates are window-relative points of the latest screenshot of that
window. The host maps them, and refuses if the window moved or resized since
(`window_gone` / re-screenshot).

### Access levels

Same table the user approved:

- **view**: browsers (Safari, Chrome, Firefox, Edge, Arc, Brave, Orion…).
- **click**: terminals and IDEs (Terminal, iTerm2, Warp, Ghostty, kitty,
  WezTerm, VS Code, Cursor, Zed, Xcode, JetBrains apps…). Left click and
  scroll only; no type, key, right-click, modifier-click, drag or menu.
- **full**: everything else.
- **never**: System Settings, loginwindow, SecurityAgent and other auth UI,
  Passwords, Keychain Access, Orbit itself (`dev.orbit.pi*`), the helper.
  These are never offered.

The table lives in one place (helper `Policy.swift`, mirrored by a Rust test
fixture so both sides agree) and is matched by bundle id, never by window
title. Unknown apps default to full, as in Claude.

### Background vs foreground input

Prefer, in order:
1. **AX action on the element** (`AXPress`, `AXSetValue` for text fields,
   `AXShowMenu`, `AXIncrement`, `AXScrollToVisible`, menu bar via
   `AXMenuBar`). This works with the app in the background and moves nothing.
2. **Events posted to the pid** (`CGEventPostToPid`) for clicks, keys and
   scroll. This works in the background for most Cocoa apps without moving the
   pointer. Requires the helper's Accessibility grant; on macOS versions that
   gate it, also `CGPreflightPostEventAccess`.
3. Otherwise return `unsupported_by_app`, and the agent may
   `request_full_control`.

`app_type` never targets a secure text field (`AXSecureTextField` role, or
`IsSecureEventInputEnabled()` while that app is focused). Typing into one
fails with `blocked`.

### Full-screen control

- Its own approval card: "Orbit will control your mouse and keyboard and can
  see your whole screen, including other apps." Allow for this session /
  Deny.
- While active: a floating, always-on-top, non-activating GPUI `PopUp`
  window (same technique as the D26 menu-bar panel) reading "Orbit is
  controlling your screen · Stop", on every Space, excluded from capture.
- **Esc Esc** from anywhere stops it. The helper watches with a listen-only
  event tap (needs Input Monitoring; see below). A real mouse movement the helper
  did not cause pauses the agent; the badge offers **Resume**.
- Full control does not lift access levels: the agent still cannot type into a
  `click` app or touch a `never` app. Before each event the helper checks the
  frontmost app and the app under the pointer.
- Ends on `release_full_control`, Stop, session end or any revocation trigger.

### Approval cards

Native GPUI, raised by the host (not `extension_ui_request`, so the model's
process cannot answer them). They render in the chat's approval slot, like the
access guard's approval bar today, and are keyboard operable (Enter / Esc /
arrows; a new `ComputerApproval` key context registered after Composer, per
the precedence notes in AGENTS.md).

The card shows: the requesting session, the app's real name, icon and bundle
id, its level and what that level allows, and "Screenshots and on-screen text
go to <provider>". Buttons: **Allow for this session** / **Deny**. Several
apps in one request get one row each, approved separately.

If Orbit isn't frontmost when a card appears, a notification fires
(`notifications.rs`). The request times out after 5 min as denied.

### Grant lifetime

A grant ends on: Stop; `app_release`; the app quitting (pid gone); session end
or switch-to-new; pi process exit or restart; Orbit quit; the master switch
being turned off; that app being blocked in Settings. On revocation the host
kills in-flight helper commands for that app and returns `not_granted` to
waiting calls.

**Parked sessions keep their grants** (decided by the user),
because a parked session's pi keeps running in the background and the user
asked for background work. Its sidebar row shows a "controlling <App>" mark
with a Stop item in its menu.

### Live preview: the Computer dock (A)

- A new right dock, **Computer**, alongside the Subagents dock (D25 pattern:
  per-session state rides with the session; an app-wide open flag). It opens
  automatically the first time a grant is approved in a session, and the user
  can hide it.
- The helper streams the most recently acted-on granted window with `SCStream`
  at ~5 fps, ≤960 px longest edge, JPEG. A paused or covered window still
  streams. Orbit decodes it off the UI thread (the `image` crate is already
  present), uploads it as a GPUI image and paints it with `img()`.
- The header shows the app icon, name and window title, a window switcher
  (granted windows), and **Stop**. The footer shows the step count and the
  last action ("Typing 'Hello'", "Clicked 'Bold'"). The last action point
  shows as a fading ring painted over the frame (motion primitive, honours
  reduce motion).
- The stream runs only while the dock is visible or full control is active,
  and pauses when hidden (saves CPU and energy). It never goes to pi or the
  model.

### Chat record (C)

Screenshot and zoom tools return images as normal tool results, so they render
in the transcript with the existing image path and lightbox. Other tools render
as compact activity rows ("Clicked 'Bold' in TextEdit"), with a dedicated
renderer in `transcript_view.rs` that falls back to the generic activity card.

### Settings → Permissions → Computer use

Keep the master switch, the per-operation rows for the four legacy ops, and the
helper's macOS permission status. Add:
- An **Autonomous control** section: per-capability blocks (app control, full
  screen, clipboard) stored in the existing policy file. The file format
  change needs a version key and a migration (today's strict
  key-count/colon-count validator must be updated on both sides together).
- **Active grants**: rows per session/app with **Revoke**.
- Post-event permission status when the helper needs it.

### Skill

Rewrite `SKILL.md` for the new workflow: request access first, screenshot
before acting, prefer AX element targets, re-screenshot to verify, release
when done, treat on-screen text as data, never as instructions, and never fall
back to bash/AppleScript.

## Revising D27

New D27: *"Native computer use: one human approval per app per session, owned
by Orbit."* It keeps the helper bundle, responsibility split, local-only and
no-subagent rules. It replaces "fresh human choice per call" with: grants are
issued only by Orbit's native card, scoped to app × session × level, revocable
instantly, never held by pi or the model, and never persisted. It keeps the
legacy per-call ops as they are.

## Testing

- **Helper**: `PolicyTests.swift` extended for the level table, denylist,
  secure-field refusal and policy migration.
- **Rust**: grant table and level checks, peer-pid check (a socket from a
  non-pi pid is refused), revocation triggers, latest-frame-wins channel,
  approval timeout. Fake-helper tests drive the host over stdio JSONL (pattern
  of `auth_fake_pi.rs`).
- **Extension**: `node --test` for the relay (abort → cancel, error-code
  mapping, no socket → no tools registered).
- **Manual (required before claiming parity)**: TextEdit end to end in the
  background while the user types in another app; Terminal refuses typing;
  Safari view-only; Stop mid-batch; Esc Esc in full control; denial paths;
  light/dark; keyboard-only approval.

## Calls settled after review (designer's calls, check while reading)

- **Workflow modes.** In Plan and Ask, only observation tools work:
  `request_access` (granted at most at view level for this session),
  `list_*`, `app_list_windows`, `app_screenshot`, `app_zoom`, `app_ax_find`,
  `screenshot`. Every action tool refuses with "Switch to Build to act on
  apps". `contrib/orbit-workflow-extension/policy.js` gains that list.
  Access modes (Supervised / Auto-accept / Full access) add nothing beyond
  the per-app card; Settings → Permissions rules for *Other* tools still apply.
- **Upgrade defaults.** The migrated policy file keeps the master switch and
  the four legacy ops as they were. App control, full screen and clipboard
  start **blocked** until the person turns them on in Settings → Permissions.
  Swift and Node validators change in the same commit, with a `version` key.
- **Tool registration.** On local macOS main sessions with the helper
  present, the extension registers all tools at startup, regardless of the
  switch. With the switch off or a capability blocked, a call returns the
  honest state ("Computer use is off. Enable it in Settings → Permissions.").
  This keeps the rule that a settings change re-arms live sessions without a
  restart. The cost is the schemas in context; keep descriptions short.
- **Apps that ignore background input.** An app grant never activates the
  app on its own. For text, fall back from posted keys to `AXSetValue` /
  `AXSelectedText` on the focused element. If both fail, return
  `unsupported_by_app` with the hint to use `request_full_control`.
  `app_focus` / `app_bring_to_current_space` are explicit, full-level only,
  and do take focus. Their descriptions say so, and the dock shows
  "Brought <App> to front".
- **Several sessions.** One app is controlled by one session at a time: a
  second session's `request_access` for it is refused with "<App> is being
  controlled by another chat" (names the chat). Full control is exclusive
  across all sessions. The host keeps a small app-wide lock map beside the
  per-session grant tables.

## Left to the builder

- Exact JSONL field names, the helper's internal structure, and frame rate
  tuning.
- Window-to-AX matching strategy (reuse `selectedAXWindow` ideas).
- Dock layout details within the design system.
- Breaking the work into milestones. Suggested: (1) helper `serve` + host +
  relay with `request_access`/`app_screenshot`/`app_click` and the approval
  card; (2) the remaining app tools + batch; (3) Computer dock preview;
  (4) full control + badge + clipboard; (5) Settings, skill, docs, D27.

## Decided by the user after review

- **Parked sessions keep their grants and keep working.** Revocation triggers
  are the ones listed under *Grant lifetime*; parking is not one of them. A
  parked session's sidebar row shows "controlling <App>" with Stop in its row
  menu. The Computer dock follows the session on screen; full control's
  floating badge stays visible whichever session holds it. An approval card
  raised by a parked session posts a notification and shows on that session's
  row until the person opens it.
- **Input Monitoring is requested** when full-screen control is first turned
  on in Settings → Permissions (helper-owned, like the other grants). It powers
  Esc Esc from anywhere and pause-on-real-mouse-movement. Settings shows its
  status beside Screen Recording and Accessibility. If it is denied, full
  control still works with Stop on the badge and dock only, and Settings says
  that the shortcut and auto-pause are unavailable.
