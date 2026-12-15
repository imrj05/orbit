# Remote sessions over SSH (agent only)

Status: **shipped, agent only** (D20 in `INTENT.md`). Covered by the fake-ssh
transport test and `app/remote_ui_tests.rs`. On an ARM64 Linux VPS, the live
SSH Git probe passed with key authentication and Git 2.43.0. Separately,
pi 1.5.2 answered `get_state` and `get_messages` in an isolated, ephemeral
RPC session with extensions disabled. This did not exercise Orbit's guarded
launch, a model turn, disconnect recovery or the GUI by hand.

## What it is

A session whose `pi --mode rpc` process runs on another machine (a VPS) while
Orbit stays local. pi's RPC is JSONL over stdio and ssh forwards stdio
unchanged, so the existing `PiClient` transport drives it with no remote
server, port forward or pairing step.

Git status, Review, Explorer, `@` file suggestions and explicit SSH terminal
tabs work on the host. File previews are read-only.

## Pieces

| Piece | Where |
|---|---|
| Target validation, ssh argv, launch script | `crates/orbit-rpc/src/remote.rs` |
| Spawn over ssh | `PiClient::spawn_remote_with_bin` (`crates/orbit-rpc/src/client.rs`) |
| Host config (`~/.orbit-pi/remote-hosts.json`) | `crates/orbit-pi/src/remote_hosts.rs` |
| Guarded spawn | `BundledExtensions::spawn_remote` (`crates/orbit-pi/src/bundled_extensions.rs`) |
| App: picker rows, spawn seam, unavailable state | `crates/orbit-pi/src/app/remote_ui.rs` |
| App: the host's Git page (read-only) | `crates/orbit-pi/src/app/remote_git_ui.rs` |
| Settings → Remote hosts: list, form, test, remove | `crates/orbit-pi/src/app/remote_hosts_ui.rs` |
| App tests | `crates/orbit-pi/src/app/remote_ui_tests.rs` |
| Transport test with a fake ssh | `crates/orbit-rpc/tests/remote_fake_ssh.rs` |

## Host config

Settings → Remote hosts writes it; hand edits keep working.

```jsonc
// ~/.orbit-pi/remote-hosts.json
{ "hosts": [ { "name": "prod-vps", "ssh": "prod-vps", "user": "deploy", "port": 22, "dir": "/srv/app" } ] }
```

`ssh` is an `~/.ssh/config` alias or a hostname (`user@host` still works);
`user` and `port` are optional and override the alias; `dir` must be absolute.
Names are unique. Bad entries are skipped with a reason; the rest still load.
Saves change only `name`, `ssh`, `user`, `port` and `dir` on an entry, so other
keys (on an entry or at the top level) survive, and a file Orbit cannot parse
is never overwritten.

## Settings → Remote hosts

Modelled on t3code's environment panel, built from the MCP page's anatomy
(`app/remote_hosts_ui.rs`):

- **Toolbar:** **Add host**.
- **Cards** (one per host, after t3code's environment cards): name with a
  green **In use** for the active remote session, `SSH user@host:port ·
  status` (Not checked / Connecting… / Connected / Needs attention / pi not
  installed / Installing pi… / Off), an on/off switch and a ⋯ menu (Test
  connection, Edit, Remove with an inline confirm). Under a hairline: the
  directory, the pi version once connected, and any problem with its fix
  (Install pi, Use opc, …). Off keeps the host saved (`"enabled": false`,
  written only when off) and hides it from the Work in picker.
- **Form:** SSH host or alias with `~/.ssh/config` suggestions (concrete
  `Host` aliases; patterns skipped; `Include` followed), Username and Port side
  by side, Remote directory, Display name (defaults to the host), an inline
  error, and **Test connection** / Cancel / Save. Enter saves, Escape cancels.
- **Test connection** runs `orbit_rpc::remote::diagnostics_script` over SSH
  on the background executor. It checks Node availability, pi's version and
  advertised RPC, extension and project trust flags, Git's version, directory
  read/write/search permissions and free MiB on that filesystem (`df -Pk`).
  It checks permission bits rather than creating a file, so it cannot
  guarantee a write will succeed under quotas. No project or agent starts.
  Only validated numbers and fixed guidance reach the report, not banners,
  paths, raw stderr or help text. The normal launch probe stays separate:
  optional Git features do not gate starting a task.
  To test with a verified key-authenticated alias, set `ORBIT_TEST_SSH_HOST`
  and `ORBIT_TEST_SSH_DIR` to the alias and an empty disposable directory,
  then run `cargo test -p orbit-pi --bin orbit-pi -- --ignored --exact remote_hosts::tests::live_remote_diagnostics --nocapture`.
  The test also checks a nonexistent child; remove the still-empty directory.
- Editing the host the active remote session uses updates it for the next
  restart; the running process keeps its connection.

## Launch

```
ssh -T -o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=15 \
    -o ServerAliveCountMax=3 [-p PORT] -- HOST "sh -lc '<script>'"
```

The script, in order:

1. puts Node on `PATH` and reads a versioned extension bundle from stdin
   through the host's Node. `install.cjs` stages the title, quota and subagent
   sources under `~/.orbit-pi/remote-bundle-v1-<hash>/assets/`, verifies every
   byte when another connection already published that version, and never
   touches the first newline-delimited RPC request that follows the advertised
   byte count;
2. writes the access guard (`index.js`, `policy.js`, `package.json`) to
   `~/.orbit-pi/remote-guard/` and the workflow extension (same three files)
   to `~/.orbit-pi/remote-workflow/`, with quoted heredocs;
3. writes `{"mode":"supervised"}` to `~/.orbit-pi/access.json` on the host;
4. `cd`s into `dir` (exit 66 if missing);
5. refuses to continue without the guard (exit 78);
6. checks `pi` is on the login shell's PATH (exit 127);
7. `exec`s `env ORBIT_WORKFLOW_MODE=<mode> pi --mode rpc (--approve only for a
   trusted remote workspace, otherwise --no-approve) --extension
   ~/.orbit-pi/remote-guard/index.js --extension ~/.orbit-pi/remote-workflow/index.js
   --extension ~/.orbit-pi/remote-bundle-v1-<hash>/index.js`. The bundle entry
   registers auto-title, quota and subagents; the subagent tool reads agents
   from the host's pi agent directory, not this Mac's Settings.
   The decision is persisted locally per remote account+directory; an unknown or
   denied workspace never loads project resources and no local MCP secrets are
   forwarded in either state.

The whole script is one argument of the remote shell's `-c`, which Linux caps
at 128 KiB; a test keeps the shipped guard, workflow and installer under
96 KiB. The extension sources themselves cross on stdin, so a larger bundle
does not grow that argument.

**Workflow mode on the host.** `ORBIT_WORKFLOW_MODE` covers a new session until
the host's store has its id, or an existing session only when its stored value
is an exact Plan/Build/Ask. Missing or invalid state sends no launch value, so
the session's own valid branch record wins instead of an invented Build.
Changing the chip mid-session writes the session's entry into
the host's `~/.orbit-pi/workflow.json` over a short ssh of its own
(`orbit_rpc::remote::set_workflow_mode_script`, run by the host's Node, merged
through a temp file and a rename); the extension reads it on its next hook. A
failed write raises a toast naming the host, so the chip never claims a mode
the host did not get.

## Safety

- **Fails closed.** No remote session starts without the guard: Orbit
  refuses if the guard could not be materialized locally, and the script
  refuses if it is missing on the host.
- **Always supervised.** The host's access mode is rewritten to `supervised`
  on every launch, whatever the local access chip says.
- **Keys first, password only when asked for.** Every connection is first
  tried with `BatchMode=yes` (keys and the agent, no prompt). See *Passwords*
  below for what happens when the server refuses every key.
- Host and directory are validated (no leading `-`, no whitespace or control
  characters, absolute path) and shell-quoted.

## Connection sharing

On Unix, background SSH helpers inspect the effective configuration with
`ssh -G` before connecting. For key-based connections without a configured
control socket, active master settings or forwarding, Orbit requests
`ControlMaster=auto` and `ControlPersist=60`. The socket lives in the private
`~/.orbit-pi/ssh/` directory. Its name combines the requested SSH alias and
port hash with OpenSSH's `%C` (resolved endpoint). Separate project folders
on the same account can share it. Session launches use the most recent
helper decision for that account, or ordinary SSH if none is available.

An unsafe or overlong socket path, failed configuration check or Windows
client leaves the original SSH invocation intact. Interactive sign-in and
commands carrying an askpass password do not request Orbit-managed sharing.
OpenSSH can still apply the user's own settings. A shared connection can
outlive its last channel by 60 seconds; this does **not** keep pi alive when
the session channel closes.

To check reuse with a trusted key-authenticated alias without forwards,
run the following on Unix. It compares the server's connection tuple across
two commands without printing endpoint addresses or starting pi.

```sh
ORBIT_TEST_SSH_HOST=orbit-test cargo test -p orbit-rpc --test remote_fake_ssh -- \
  --ignored --exact live_ssh_reuses_one_connection_across_helpers --nocapture
```

## Private tunnels

Orbit always calls the system `ssh`, so any path that ends in an SSH connection
works without changes — the recommended way to reach a home server or a laptop
is a private tunnel rather than a public address.

- **Tailscale / ZeroTier.** Add a host with the MagicDNS name (`buildbox`) or the
  tailnet address (`100.x.y.z`). Tailscale ACLs are *additional* to the SSH host
  key, never a replacement: Orbit still verifies the key (`NoHostAuthentication
  ForLocalhost=no` even for `localhost`). An expired node key or an offline node
  looks like a connect timeout, not an auth failure, so no password dialog
  appears.
- **Tailscale SSH** (`tailscale up --ssh`): Orbit still runs `ssh <name>` and
  still pins the host key; the tailnet policy authorises the login. Keep the key
  pin — it is one trust step and keeps one policy across every target.
- **Cloudflare Tunnel / a jump host.** Put the stanza in `~/.ssh/config`:

  ```sshconfig
  Host buildbox
    HostName buildbox.example.com
    ProxyCommand cloudflared access ssh --hostname %h
  ```

  Orbit's host-key policy disables the proxy-command host-auth bypass
  (`NoHostAuthenticationForProxyCommand=no`), so a proxy can never weaken
  verification. `ProxyJump` works the same way; a changed key on either hop
  blocks the connection with OpenSSH's own message.
- **What a tunnel does not fix.** The target still needs POSIX `sh`, `node`,
  `git` and `pi` on the login PATH, and an absolute folder. A tunnel that
  reaches a container or a distro is an ordinary SSH target with the lifecycle
  notes in [the target comparison](../../../docs/plans/remote-targets.md).

## Passwords

After t3code's flow (`app/ssh_auth_ui.rs`):

1. A connection (Test connection, a row's Test, or starting a task from the
   Work in picker) runs the read-only probe with `BatchMode=yes`.
2. If ssh reports `Permission denied (…)` and lists `password` or
   `keyboard-interactive`, Orbit opens the **SSH password** dialog (a masked
   field that refuses copy). A server that lists only `publickey` gets an
   explanation instead of a prompt.
3. The probe runs again with `BatchMode=no`, `NumberOfPasswordPrompts=1` and
   `SSH_ASKPASS` pointed at `~/.orbit-pi/ssh-askpass/askpass.sh` on Unix (0700,
   holds no secret), or at the Orbit executable itself on Windows, re-entered
   before single-instance/GPUI setup via `ORBIT_SSH_ASKPASS_HELPER=1`. The
   password is in `ORBIT_SSH_AUTH_SECRET` on that one ssh process only
   (`SSH_ASKPASS_REQUIRE=force`); it is never in argv, a helper file or a log.
4. Both helpers use the same decision order: they print the password for
   password and verification-code prompts, answer `no` to "trust this host key?
   (yes/no)", and decline key passphrases, so the account password is never
   offered as a passphrase and a host key is never accepted silently.
5. A refused password is forgotten at once and asked again, up to three tries.
   An accepted one is kept in memory for that ssh account (`user@host:port`)
   until Orbit quits, and reused by the session spawn and its restarts. It is
   never written to disk or logged.
6. An unknown host key is inspected with OpenSSH in a separate askpass
   exchange that never authenticates or runs a remote command. Orbit shows the
   algorithm and SHA256 fingerprint in the confirmation card; **Trust this
   server** reconnects, checks the same key, and lets OpenSSH write it to
   `known_hosts`. **Cancel** leaves `known_hosts` unchanged. A changed key is
   never offered; it keeps its distinct `ssh-keygen -R` guidance.

## What a failed check says

The probe prints `orbit-probe: started` before anything else, and runs
`pi --version` with no stdin and no update check, so a failure names its step:

- **Cloud root guard.** Oracle Cloud, AWS and Ubuntu cloud images put a forced
  command in `/root/.ssh/authorized_keys` that prints `Please login as the user
  "opc" rather than the user "root".`, sleeps 10 seconds and exits **142**. No
  profile or command of Orbit's runs. Orbit reads the account out of that line
  and the row (and the form) offers **Use opc**, which saves that username and
  tests again. t3code has no special case for this; it fails generically.
- **Login profile** — no start marker on stdout and nothing on stderr: the
  host's `/etc/profile` or `~/.profile` ended the shell; the status's signal
  is named (142 = SIGALRM).
- **pi** — `pi --version (<path>) failed with status N: <pi's last line>`, so a
  different program named `pi` on the login PATH is visible.
- **pi missing** — the scripts look for `pi` on the login `PATH` and then in
  pi's usual install places (`~/.pi/agent/bin`, `~/.local/bin`,
  `~/.npm-global/bin`, `~/.bun/bin`, pnpm, nvm, `/usr/local/bin`,
  `/opt/homebrew/bin`), putting the found directory on `PATH` so an npm or nvm
  install finds its `node`. Ubuntu's `~/.bashrc` stops early outside a
  terminal, so a `PATH` line there never reaches a login shell; this is the
  usual reason a terminal finds `pi` and Orbit did not. When none exists, the
  row says pi is not installed and offers **Install pi** and **Copy command**.
  **Install pi** (`orbit_rpc::remote::install_script`, started only by that
  click) runs over the same ssh connection with no terminal and no sudo:
  Node.js 22 from `nodejs.org/dist/latest-v22.x` into
  `~/.local/share/pi-node` when the host has no Node 22.19+, checked against
  the release's `SHASUMS256.txt` (refused when no `sha256sum`/`shasum` exists,
  where pi's installer would skip the check); then `https://pi.dev/install.sh`
  saved to a temp file and run with stdin closed, which takes the installer's
  unattended route (no `/dev/tty`: install with defaults, no profile edits);
  then the session lookup confirms it and the row is tested again. pi's
  launcher adds `~/.local/share/pi-node/current/bin` to `PATH` itself, so no
  profile change is needed. **Copy command** keeps the manual route:
  `ssh -t user@host 'curl -fsSL https://pi.dev/install.sh | sh'`. t3code does
  the same for its own server (it downloads a verified runtime into
  `~/.t3/runtime`); for agent CLIs it only documents the login PATH.
- Any status above 128 is shown with its signal name.

The scripts run under the user's own login shell, as t3code's launch does:
`sh -c '<dispatch>' orbit '<script>'`, where the dispatcher runs bash, zsh or
ksh as a login shell (their own profile files set `PATH`) and has it `exec sh`
on the script; any other shell gets `sh -l`.

## Providers on a host

- **API keys, entirely in Orbit.** The host view's **Add API key** lists the
  built-in providers that accept a key (signed-in ones marked). The key is
  typed into a masked field, or **Use this Mac's key** reads this Mac's own
  `api_key` entry for that provider. It is written by
  `set_api_key_script`: the key arrives on ssh's **stdin** (never a command
  line, never a file on this Mac), and the host's Node merges
  `{"type": "api_key", "key": …}` into `~/.pi/agent/auth.json` through a
  0600 temp file and a rename, refusing a file it cannot parse.
- **Not copied:** OAuth credentials (providers rotate refresh tokens, so two
  machines sharing one sign each other out) and `!command` keys (a secret
  manager on this Mac, not the host).
- **Subscriptions** (Claude Pro/Max, ChatGPT/Codex, Copilot) need the
  provider's browser approval once per machine: **Sign in** runs pi's
  `/login` on the host over `ssh -t` in a tab of Orbit's terminal panel
  (Settings steps aside so it is in view; Windows uses the system terminal).
- The This Mac view always acts on this Mac.

## Add a project to a server

After t3code's "Add to another machine". The server clones the project with
**its own git**, and Orbit copies only the ignored files the user ticks. A
separate **Transfer local changes…** action on a host card previews and safely
transfers unpushed commits and working changes to a fresh or clean existing
checkout (below).

- **Where:** the Work in picker's **Add this project to a server…** (under the
  hosts, when a host exists, on the new-task page) and a host card's ⋯ →
  **Add a project from this Mac…** (that host picked).
- **The dialog** (`app/server_clone_ui.rs`) reads the project off the UI
  thread (`server_clone::inspect`): the repository root, `origin` with any
  `user:token@` stripped (it would otherwise land on the server's command line
  and `.git/config`), and `git ls-files --others --ignored --exclude-standard
  --directory` — folders git ignores whole (`node_modules/`) are one skipped
  entry. It shows the clone URL with an SSH / HTTPS switch, the server, the
  folder (`~/<repo>` by default; `~/…` or absolute), and the ignored files with
  `.env`, `.env.*`, `.envrc` and `.dev.vars` ticked. Files over 1 MB are listed
  but cannot be ticked; at most 200 are listed.
- **Connect:** the Remote hosts check (`AuthThen::AddToServer`) against `/` —
  the password prompt, host-key, wrong-user and pi-missing explanations are
  that flow's own. pi must be on the server: its Node writes the files.
- **Clone** (`orbit_rpc::remote::clone_script`): `GIT_TERMINAL_PROMPT=0 git
  clone -- <url> <dest>` with stdin closed, so nothing waits on a prompt. A
  checkout of the same URL already there is reused; a non-empty folder is
  refused. Git's errors stay on **stdout** as `detail` lines with exit 0,
  because the ssh runner reads stderr for the *server's* login problems and a
  clone's "Permission denied (publickey)" is about the git host. They are
  explained as: git missing, host key of the git host not yet trusted, key
  refused, HTTPS login needed, repository not found.
- **Copy** (`copy_files_script`): one ssh run, the files as base64 JSON on
  **stdin**; the host's Node writes each 0600 through a temp file and a
  rename. A path that is absolute, has `..`, or reaches outside the clone
  through a symlinked folder is refused; a symlink at the file's own name is
  replaced, never written through. Files that did not copy are listed in a
  toast.
- **Then:** a host entry for the new folder is saved (`<project> on <host>`,
  reused when one already points there) and a session starts in it — in the
  workspace's own subfolder when the project was opened below its root.

Only pushed commits reach the server; uncommitted work stays on this Mac.

## Remote sessions in the sidebar

pi writes a remote session's file on the host, so this Mac's
`~/.pi/agent/sessions` never has it. The sidebar lists them from the host:

- **Listing** (`orbit_rpc::remote::list_sessions_script`, read-only): the
  host's Node walks `${PI_CODING_AGENT_DIR:-~/.pi/agent}/sessions`, newest
  files first (at most 300), and prints one JSON line per session with only
  what a row shows — id, cwd, pi's latest `session_info` name, the first user
  message's text and the newest user message's time. No transcript and no
  base64 image crosses; drafts (no user message) are skipped like locally;
  files over 16 MB are read head and tail only. `remote_sessions::parse` turns
  the lines into rows.
- **History actions:** a remote row's right-click menu offers Rename, Pin,
  Archive and Delete. Pin, archive and the display name live in
  `~/.orbit-pi/remote-session-meta.json`, keyed by ssh account and host path;
  they never write the host's session file or a local session. Delete first
  checks the connection (so a saved password works), then removes only a path
  inside the host's pi `sessions/` store; it is refused while the session is
  open or has a live/unknown supervised run. The other menu actions stay out
  because they address this Mac's files or processes.
- **Grouping and sorting:** a server is listed once and each session belongs
  to the enabled entry with the deepest folder containing its cwd. In **By
  project**, linked sessions sort by activity alongside local sessions and
  contribute to the project's count and latest activity. **Show more** and
  collapse use the same rules for both. Unlinked entries keep their own host
  groups after the local projects and show their newest eight (the open
  session stays visible). **One list**, **Recent** and **By date** sort
  sessions across hosts and this Mac in one list. Sidebar search and
  **Archived only** remain local.
- **Linking:** "Add to a server" links the entry to the project it cloned.
  Change the link in Settings → Remote hosts → **Local project folder**
  (`RemoteHost::local_dir`; `~/` is the home folder).
- **When:** the live row appears once a user message and its session path
  are known, without waiting for the SSH scan. The scan runs at launch, on
  ⌘R, after a remote turn settles, and on the first successful `get_state`
  from a newly connected or restarted remote pi. A successful **Test
  connection** on a saved host retries a stale list. These scans are quiet; the refresh
  button on a server group or a failed server's status row can open the
  password prompt (`AuthThen::SessionList`).
- **Offline cache:** Orbit restores `~/.orbit-pi/remote-sessions.json` before
  the launch scan. The file is atomically replaced (0600 on Unix), keyed by
  SSH destination and port. It holds only session IDs, file paths, working
  directories, titles and modification times for enabled folders. A title can
  come from the first prompt; the separate preview, transcript and password
  are never written. Disabling or removing a host prunes rows that no other
  enabled folder covers, and removing the last rows deletes the file.
- **Connection state:** while checking or after a failure, cached history
  stays marked. An SSH transport failure shows **Offline**; sign-in, a
  failed scan and a disconnected agent have separate states. Hover for
  details. A successful scan replaces the snapshot, even if empty. The
  duration measures the SSH request including the server scan, not a ping
  or a guarantee the host is still connected. There is no background polling.
- **Resume:** the connection check (`AuthThen::ResumeSession`), then the
  remote start in the session's own cwd, then `switch_session` with the host
  path — the reattach a remote restart uses. The launch carries no
  `ORBIT_WORKFLOW_MODE` (the session's own store entry or recorded mode
  decides) and no default model (a resumed session keeps its own).

## In the app

- **Start:** the new-task page's **Work in** picker lists one row per enabled
  host (tagged *Experimental*), then **Add this project to a server…**. The
  folder picker lists folders only. Hosts are added and edited in Settings →
  Remote hosts.
- **Shown as remote:** the folder chip and the status bar name the host
  (tooltip `ssh:dir`). The branch chip shows the **host's** branch and
  ahead/behind (`remote_git_ui::remote_branch_chip`), from the same read-only
  `git_status_script` the remote Git page uses, read when the session starts,
  after each settled turn and when the Git page opens. It is read-only — a
  checkout would change the server's files — and a press opens the remote Git
  page; a detached HEAD or a folder that is not a repository shows no chip.
  Since then the chip is the same branch **selector** as this Mac's
  (`branch_chip_face` + `BranchPicker`): it opens on the host's branches,
  newest first (`list_branches_script`, read when the chip is pressed), and a
  pick or **Create and checkout new branch…** runs on the host
  (`switch_branch_script`: `git switch`, falling back to `git checkout NAME --`
  so the name is never read as a file to restore; names checked against git's
  ref rules first). Git's errors come back as the toast; the folder is read
  again after every switch.
  The Work-in control is left out.
- **Review:** ⌘⇧R opens the remote repository's uncommitted changes, not a
  single turn. Staged and unstaged changes appear in separate sections. A
  partially staged file can appear in both. Refresh, reopening the pane, a
  branch switch and settling a turn read the host again. There is no remote
  watcher. No local Git fallback, image reads or staging actions are available.
- **Explorer and `@`:** opening Explorer or typing `@` loads one shared index
  for the active session directory (including a resumed session's own cwd).
  In Git it lists tracked and non-ignored untracked files. Outside Git it
  walks the folder, skipping metadata and common dependency/build directories.
  The index stops at 50,000 entries, 24 levels or 2 MiB of JSON. Non-UTF-8
  names and paths with control characters or backslashes are omitted.
  Hidden files are searchable even when hidden in Explorer. Selecting a path
  with spaces inserts a code span, as with local file attachments.
  A settled turn, a branch switch or **… → Refresh** invalidates the index.
  No host watcher runs. Reopen a file to reload its preview. Only regular
  files up to 2 MiB are previewed; symlinks are refused. Markdown and SVG
  appear as source so references cannot load local resources.
- **Off while remote:** Worktrees, file editing and local file operations.
- **Terminal:** click the host chip below the composer or choose **Open Remote
  Terminal** in the command palette. The integrated PTY runs `ssh -t` in a
  separate tab. SSH handles its own prompts. If the session folder is missing,
  the command exits instead of opening a shell in the home directory. The tab
  keeps its SSH destination even when a command changes the terminal title.
  Restart reconnects to the original folder, not the currently selected chat.
  Closing the tab does not stop pi. ⌘J toggles the panel; **+** opens a local tab.
- **Restarts stay remote:** every respawn goes through `OrbitApp::spawn_pi`.
  ⌘N, a folder pick and opening a listed session are local and clear the
  remote state.
- **Leaving:** a remote session is stopped, not parked, with a toast.

## What works in a remote session (audit)

Where each surface gets its data decides whether it is right for a remote
session. RPC = asked of the remote pi (correct); local = this Mac's disk or a
local process (describes the wrong machine); missing = the bundled extension
behind it is not installed on the host (only the access guard is).

| Surface | Source | Remote today | Fix |
|---|---|---|---|
| Chat, streaming, tools, approvals | RPC | Works | — |
| Steer, queue, abort, compaction, retry | RPC | Works | — |
| Rewind, fork, clone | RPC | Works | — |
| `/` commands and skills in the composer | RPC `get_commands` | Works (the host's) | — |
| Image attachments | RPC base64 | Works | — |
| Model and thinking pickers | RPC `get_available_models` | Works: lists the providers signed in **on the host** | — |
| Settings → Providers & models, per machine | a **Machine** selector (This Mac / each enabled host); a host's view is read from its own `pi --list-models` over ssh (`orbit_rpc::remote::list_models_script`) — connected providers, model counts and each model's context / thinking / images; credentials never leave the host | **Done** | — |
| Settings → Providers sign-in | `pi /login` over `ssh -t` on the host during a remote session (`orbit_rpc::remote::login_script` + `interactive_ssh_command`); **Restart pi** then reattaches to the host's session file | **Fixed** | — |
| Settings → Providers API keys, custom providers | This Mac view: local `auth.json`, `models.json`. Host view: **Add API key** (pick a key-based provider, paste the key or **Use this Mac's key**; written into the host's `auth.json` by its own Node, the key on ssh stdin only — `orbit_rpc::remote::set_api_key_script`), and **Sign in** (pi's `/login` over `ssh -t` in a tab of Orbit's own terminal panel, for subscriptions) | **Done**; custom `models.json` providers on a host are edited on the host | Edit a host's `models.json` over ssh |
| Default session model | local `session-defaults.json`; a remote start arms the RPC push (`apply_default_model`), checked against the **host's** catalog | **Fixed**: applied when the host has that model, skipped silently when it does not | — |
| File attachments (non-image) | confirmed destination/size; uploaded over ssh stdin to a private per-session host directory, then folded as `@<host path>` | **Done**: collisions get a suffix, uploads are bounded and chunk-cancelled, and only completed host paths reach the prompt | — |
| `@` file mentions | local index | Host index shared with Explorer | — |
| Access mode chip | local `access.json` | **Fixed**: shows Supervised with a tooltip naming the host; the menu stays shut and says why | — |
| Settings → Permissions rules | local `access-rules.json`; a host's own file on its page | **Done (read-only + import)**: a machine selector; the host's rules are shown as the guard reads them, and **Import rules from this Mac** previews a merge that preserves every host rule before writing | Editing individual host rules here |
| Plan / Build / Ask chip | workflow extension, installed on the host with the guard | **Fixed**: starts in the chosen mode; changes are written to the host's `workflow.json` | — |
| Auto-title | title extension from the remote bundle | **Done**: generated on the host | — |
| Subagents (tool, Settings page) | subagents extension from the remote bundle, the host's agent files | **Done**: the tool delegates on the host; Settings → Subagents still describes this Mac | Per-host agent editing and Settings view |
| Quota / usage meters | quota extension from the remote bundle + the host's `get_entries` | **Done**: meters report the host's configured providers | — |
| Usage page | local session files | Local history only | Read the host's sessions over ssh |
| Git page | **the same `GitPanel`**, sourced from the host: `git_status_script` + `git_changes_script` reads, `git_stage_script`/`git_stage_all_script`/`git_unstage_all_script`/`git_discard_script`/`git_commit_script`/`git_push_script` writes | **Done for Changes, History, Graph and Stashes**: the identical page, commit bar, Review diff, History list with its filters and commit detail, Graph lanes, and stash list/push/pop/apply/drop, with the host named in the header and all data read from and written to the host; staging, discard, commit (message on stdin, `-a` when include-unstaged) and fast-forward-only push are fenced to the branch/HEAD the page showed | The GitHub tabs (they say so on a host rather than showing this Mac's data); merge/rebase/force-push |
| Transfer local commits and working changes | previewed bundle + binary patch + selected files over ssh stdin (`transfer_apply_script`) | **Done**: fresh checkout or clean matching existing checkout; dirty/diverged/conflicts refuse or roll back, secrets and ignored files excluded by default | — |
| Sidebar sessions, resume | the host's own store, listed over ssh (`list_sessions_script`) | **Done**: a group per host entry; a click resumes on the host | — |
| Settings → Skills, Plugins, MCP | local files; the host's skill folders, `settings.json` packages and `mcp.json` names on its pages | **Done (read-only)**: the machine selector names the host and the page shows its inventory, never this Mac's | Editing a host's skills, packages or MCP servers |
| Review | `review_script` via SSH, parsed on the background executor | Read-only repository diff | No turn checkpoints or image previews |
| Files and Explorer | local disk | Read-only host tree and previews | Editing |
| Worktrees | local disk | Off with an explanation | Remote worktrees |
| Terminal (⌘J) | local PTY | Local shells and separate SSH tabs in the session directory | — |
| Port forwards / preview | local processes | **Done**: per-host loopback forwards with conflicts and Close; detected shell ports are offers only, and an explicit confirmation starts the forward before opening a locally constructed preview URL | Keep forwards across app restarts; remote-to-local service discovery |
| Commit message generation | local `pi -p` | Local (and off with Git) | — |
| Notifications, toasts, export | local UI | Works | — |

## Port forwards and previews

Each host card in Settings → Remote hosts has a **Port forwards** section. An
**Add forward** dialog takes a remote port and an optional local port (blank
means the same number) and starts a dedicated
`ssh -N -L 127.0.0.1:<local>:127.0.0.1:<remote>` process. It never joins an
Orbit-managed `ControlMaster`, keeps strict host checking, and exits on forward
failure. The local port is checked before spawning; a bind error is kept as a
visible **Conflict** row. **Close** kills that ssh process and removes the row;
forwards are runtime-only and disappear when the host is removed or the app
exits.

Loopback ports printed by shell tool output (`localhost:`, `127.0.0.1:`,
`0.0.0.0:`, `[::1]:`, `[::]:`) become **offers**: a status-bar **Preview :N**
chip and a **Detected port N** row in the host card. Detection never starts a
forward and never opens a URL. Clicking Preview opens the shared confirmation
card; only after confirmation does Orbit check the connection, start the
forward, wait for `127.0.0.1:<local>` to accept, and open its own constructed
`http://127.0.0.1:<local>/`. Arbitrary URLs in command output are never
opened. **Dismiss** removes an offer, and the forward row's **Open** button
reopens the local preview explicitly.

## Remote file attachments

Attaching a non-image file while the session runs on a host does not send it
immediately. The composer queues a chip and opens the shared confirmation card
with the host, destination directory (`~/.orbit-pi/attachments/<session-token>/`),
each file name and size, and the total size. Cancel removes the queued files
without touching the host. Confirm runs the normal connection check (including
password and host-key prompts), then uploads each file over ssh stdin.

The host script validates the token and basename, enforces the 25 MiB per-file
cap (the app also caps the batch at 50 MiB), reads the complete advertised
byte count before creating any file, and creates the private `0700` directory
and `0600` file with an exclusive open. Existing names get `-2`, `-3`, … suffixes.
Bytes are streamed in chunks; removing the chip cancels an in-flight upload by
killing ssh (no host file exists yet because the script waits for all bytes),
and a completed upload whose chip disappeared is removed with a best-effort
cleanup ssh. The prompt folds an `@<host path>` only when the upload is complete
and belongs to the active host; any pending, failed, local, or other-host file
blocks send with the reason. Image attachments are unchanged and still travel
in pi's prompt image payload.

## Transfer local changes

Each host card has **Transfer local changes…** (`app/server_transfer_ui.rs`,
`transfer.rs`). The modal reads the local repository and the host checkout
(`orbit_rpc::remote::transfer_inspect_script`) off the UI thread, then shows:

- the destination host/folder and whether it is a fresh or existing checkout;
- the local branch and local-only commits (`remote HEAD..HEAD`, or unpushed
  commits for a fresh clone);
- tracked changes, untracked files and ignored files with checkboxes. Tracked
  changes and ordinary untracked files start selected; **ignored and
  secret-looking files (`.env*`, keys, credentials, `.ssh`/`.aws`) are excluded
  by default**. Ticking a secret shows a warning and is the explicit approval;
- a blocked state for dirty, wrong-branch, detached or diverged host checkouts.

Confirming builds a git bundle (full branch), a binary patch limited to the
selected tracked paths, and base64 copies of selected untracked/ignored files
(1 MiB each, 32 MiB total), all sent on stdin to
`transfer_apply_script`. The host refuses a non-empty destination instead of a
checkout, dirty/wrong-branch/diverged existing repositories, or selected files
that already exist. Fresh checkouts clone/initialize in a private temp
directory and move into place only after every step succeeds. Existing
checkouts fast-forward the bundle, check the patch with `git apply --check`
before applying, and copy files exclusively; a conflict, failed copy or signal
rolls back to the pre-transfer HEAD and removes files written by the transfer.
The dialog reports completion or a specific refusal (dirty, diverged, conflict,
exists, no branch) without overwriting host work. Local-only commit transfer
does not replace a host push; after it succeeds the host branch is at the local
HEAD plus the selected working changes.

## Git writes on the host

A remote session opens **the same Git panel** as a local one; the page's header
names the host, and every fact on it comes from that checkout. The Changes tab
is the Review diff view plus the commit bar, exactly as locally: per-file
staged/unstaged rows with git's own added/deleted counts, the file actions
(Stage / Unstage / Discard), **Stage all**, **Discard all**, and the commit bar
(Commit, Commit and push, Push, with the include-unstaged switch and message
generation). Writes run the host scripts: `git add -A --`, `git restore
--staged --`, `git restore --worktree`/`git clean -fdq` for discard, `git commit
-F -` with the message on **stdin** (`-a` when include-unstaged is on), and
`HEAD:refs/heads/<branch>` to the branch's upstream remote (setting it when the
branch has none).

History and Graph are host-backed too: the History list uses the host `git log`
with the same filters (all branches, author, message, path/follow) and the
commit detail card is built from the host's own metadata, name-status and
numstat through the shared parser; the Graph lists the host's local branches
(or all refs) and lays out its lanes with the same local layout code. Stashes
are host-backed as well: the list is `git stash list` on the host, and Push,
Apply, Pop and Drop run the host's own `git stash` (`push --include-untracked`),
with the same confirmations and refresh. The tabs that still read only this Mac
— Issues, Pull requests and Actions — say **“Not on the host checkout yet”** on
a host session instead of showing another machine's repository, and the bar
never offers Pull, Merge, Rebase or a GitHub-repository publish there, because
no host script performs them.

Every write is fenced to what the page showed: the script refuses when the host
branch changed, when HEAD moved since the read, when nothing is staged, or when
the remote is missing. Pushes are never forced; a rejected non-fast-forward,
remote hook, or missing host credential is reported with git's own last lines.
A failing `pre-commit` hook is reported as a failed commit with the hook's
output, and the page re-reads the changed paths so the index is not misreported.
After a successful stage/commit/push the page refreshes, and every failure keeps
its explanation on screen.

Nothing on this page runs a local Git command: the local checkout, its index and
its remotes are never touched while a remote session is on screen.

## Per-machine Settings pages

Permissions, Skills, Plugins and MCP each carry the same **Machine** selector.
With no host there is still a `This Mac` chip, so the page names its subject
rather than leaving it to inference. Choosing a host replaces the page with
that host's inventory; a read failure says so and never borrows local rows.

One SSH read (`machine_inventory_script`) returns the host's
`access-rules.json`, user and project skill folders, package sources from
`settings.json`, and MCP server names from `mcp.json`. It reads no secret
values and writes nothing. The host remains authoritative for all four pages;
they are read-only except for the permission import.

**Import.** The host page shows its rules as the guard reads them. **Import
rules from this Mac** builds a merged document in the preview card: same
scope/target/pattern host rules win, the host's order is preserved, the guard's
200-rule cap holds, and duplicate or unknown local rules are skipped. Cancel
writes nothing. Confirming writes through a 0600 temp file after Node validates
the document, renames it into place, then re-reads the host so the page shows
what the guard will read. A host file that exists but is not valid JSON is not
replaced at all.

## Read-only SSH Review

The host's Node runtime collects Git patches from the repository root with
optional locks, external diff drivers and text conversion disabled. Untracked
regular files use `git diff --no-index`; ignored files and untracked symlinks
are excluded. The response is capped at 2 MiB of JSON and 100 untracked files.
A partial indicator covers these limits and the existing rendered-line cap.
The pane rejects old results after a target change. A failed read offers Retry.

For the opt-in test, create a fresh disposable repository on a verified SSH
host with pi, Node and Git installed. Run inside that empty directory:

```sh
git init -q
printf 'staged\n' >both.txt
git add -- both.txt
printf 'working\n' >both.txt
printf 'new\n' >"new 'file'.txt"
printf '\000\001\002' >z.bin
mkdir 'sub folder'
sha256sum .git/index *.txt z.bin
```

On the client, substitute the verified SSH alias and absolute subdirectory:

```sh
ORBIT_TEST_SSH_HOST=orbit-test ORBIT_TEST_SSH_DIR="/tmp/EXAMPLE/sub folder" \
  cargo test -p orbit-pi --bin orbit-pi -- --ignored --exact remote_hosts::tests::live_remote_review_parses_both_sections_and_binary_files
```

Compare checksums again and remove the disposable repository. This passed on
an ARM64 Linux VPS with Git 2.43.0; the index and file checksums matched.

## Sidebar cache smoke test

Create a disposable directory on the host. From inside it, write a synthetic
session (do not point the test at a real pi store):

```sh
mkdir -p sessions/fixture
printf '{"type":"session","id":"fixture","cwd":"%s"}\n' "$PWD" >sessions/fixture/chat.jsonl
printf '%s\n' '{"type":"message","message":{"role":"user","content":"private preview"}}' \
  '{"type":"session_info","name":"Fixture"}' >>sessions/fixture/chat.jsonl
sha256sum sessions/fixture/chat.jsonl
```

Use the verified alias and that absolute directory on the client:

```sh
ORBIT_TEST_SSH_HOST=orbit-test ORBIT_TEST_SSH_DIR=/tmp/EXAMPLE \
  cargo test -p orbit-pi --bin orbit-pi -- --ignored --exact remote_hosts::tests::live_remote_sidebar_cache_round_trip --nocapture
```

The test overrides `PI_CODING_AGENT_DIR` only for the SSH scan. It checks
the restored title, omitted preview and deletion in an isolated local store.
Compare the checksum again and remove the disposable directory.

## Explorer smoke test

In a new disposable directory on the host, create a nested session fixture:

```sh
git init -q
mkdir -p "Orbit's session/src"
echo other > sibling
echo ignored >> .git/info/exclude
cd "Orbit's session"
echo test > .hidden
printf '%s\n' 'fn main() {}' > "src/Orbit's file.rs"
echo skip > ignored
ln -s ../sibling outside
git add .hidden
```

On the client, use the verified alias and the absolute nested directory:

```sh
ORBIT_TEST_SSH_HOST=orbit-test ORBIT_TEST_SSH_DIR="/tmp/EXAMPLE/Orbit's session" \
  cargo test -p orbit-pi --bin orbit-pi -- --ignored --exact remote_hosts::tests::live_remote_explorer_lists_mentions_and_previews_only_session_files
```

Check the fixture and remove it. On the ARM64 Linux VPS the mention matched
the host file, the preview returned its exact bytes, traversal and symlink
reads failed, and all file checksums (including Git metadata) stayed unchanged.

## SSH terminal smoke test

On Unix, use a previously verified key-authenticated alias. This opens the
same terminal PTY and SSH argument vector as the app with non-interactive
authentication, checks the shell's working directory via the terminal grid,
then exits. It does not start pi or exercise the GUI controls.

```sh
ORBIT_TEST_SSH_HOST=orbit-test cargo test -p orbit-pi --bin orbit-pi -- \
  --ignored --exact terminal::tests::live_remote_terminal_starts_in_the_session_directory
```

## SSH Git smoke test

On Unix, `cargo test -p orbit-rpc --test remote_fake_ssh` checks the Git
probe locally with a fake SSH executable. To exercise real SSH, use an
already verified, key-authenticated disposable account. On that host, run:

```sh
dir=$(mktemp -d)
git init -q "$dir/Orbit's checkout"
printf 'test\n' > "$dir/Orbit's checkout/change.txt"
printf '%s\n' "$dir"
```

On the client, substitute the SSH alias and printed absolute directory:

```sh
ORBIT_TEST_SSH_HOST=orbit-test ORBIT_TEST_SSH_DIR="/tmp/EXAMPLE/Orbit's checkout" \
  cargo test -p orbit-rpc --test remote_fake_ssh -- --ignored --exact live_ssh_reads_git_status
```

The probe expects one changed path, rejects unknown host keys and never
starts pi. Remove the temporary checkout on the disposable host afterwards.
This does not exercise the GUI, password prompts or mid-turn disconnects.

## Durable sessions (OPI-66 prototype)

OPI-66 and OPI-68 extend D20 behind an explicit development opt-in. Set
`ORBIT_SUPERVISED_REMOTE=1` and `ORBIT_SUPERVISOR_BINARY` to a supervisor
binary built for the host, then start a new remote task. `orbit-supervisor`
is a sibling binary from `orbit-rpc`; `launch` detaches it with `setsid` on
Linux (or `nohup` where setsid is unavailable), and `bridge` carries SSH
stdio to its Unix socket. Direct SSH remains the default, and supervisor
failure never silently falls back to direct transport.

A new run's install and launch run on a background thread over their own SSH
connections; the window never waits on them. The bridge opens at once and
waits on the host (up to 90 seconds) for the run's socket. A failed launch
leaves a `launch-failed` marker in the run folder that ends the waiting bridge
immediately, and a failure on the Orbit side reaches the window as a
`start_failed` supervisor error, which forgets the run that never started.

- **Ownership.** A detached, per-run native supervisor owns one guarded
  `pi --mode rpc` child and drains its stdio even without a client. It uses
  the existing guarded launch script and project trust decision. The run
  directory is 0700, the socket and metadata are 0600, with no listening TCP
  port. Admit one writer, reject concurrent attachment, and invalidate old
  writer generations before accepting new commands. The bridge sends a
  lightweight keepalive so an abandoned SSH channel cannot strand the only
  attachment slot.
- **Attach, never implicitly start.** Negotiate a versioned LF-delimited
  JSON envelope outside pi's unchanged RPC. Match the SSH account, canonical
  workspace, trust decision and unique run ID, not just the pi history file.
  Return the current pi session ID on attach. A changed trust decision,
  incompatible version or missing run stops automatic recovery. Offer a
  fresh direct session only by explicit choice after ruling out a live owner.
- **Recovery.** The app tries a fresh bridge immediately and then waits
  1, 3 and 8 seconds between attempts. Each handshake has a 25-second
  deadline. Cancel or Esc leaves the agent alone. Reconnect starts a new
  attempt budget. Changing sessions detaches rather than stopping the run.
  On restart, open the remote row in the sidebar. Orbit looks up its account
  and session path in `remote-runs.json`, checks the enabled folder and trust
  decision, then verifies the run ID, session ID and session path. It does
  not automatically take over the foreground workspace at startup.
- **Management.** Settings → Remote hosts lists every durable run Orbit knows
  for that host. A run attached to this window reads **Running**; a lost
  bridge reads **Disconnected**; a run this app watched exit reads **Stopped**;
  a run persisted by an earlier process reads **Unknown** until an attachment
  proves otherwise. **Reattach** reconnects the run, **Disconnect** drops only
  the SSH bridge (the supervisor keeps owning pi), and **Stop** asks the
  supervisor explicitly. Stopping a detached run waits for the host's `exit`
  frame; only that confirmation removes the saved run, so a slow link or a
  refused attachment leaves it recoverable. Disconnect never deletes history;
  Stop never deletes local or host sessions. Deleting a remote session is
  refused while it is open in the window or any run Orbit knows for that file
  is not seen stopped.
- **Delivery.** The protocol supports bounded sequence replay. For recovery
  Orbit discards historical events and issues fresh `get_state` and
  `get_messages` reads. The supervisor sends a matching `snapshot` frame
  immediately after the messages response, before the next live event. It
  includes activity, the latest partial assistant message when available,
  the latest queue update and unanswered blocking requests. These are held
  in memory separately from replay. The app replaces the transcript and
  drains events after this boundary, even if the replay ring overflowed.
  It never sends a prompt, switches session or replays notifications to
  reconstruct the turn.
- **Writes.** Give each mutation a stable per-run command key. Record its
  acceptance in an owner-only append-only journal and `sync_data` before
  forwarding; repeats are acknowledged as duplicates without execution even
  after cached replies expire. The journal is bounded at 10,000 keys, and a
  corrupt journal fails closed. An unknown outcome requires reconciliation,
  not resubmission. Only forward one `extension_ui_response` for an
  outstanding request ID; while detached leave it pending, never infer
  consent from reconnect or restore a local computer-use grant.
- **Lifecycle.** SSH loss means disconnected, not `ProcessExited` for pi.
  Retry transient failures with capped backoff and cancellation; stop on
  authentication or host-key errors. Intentional detach suppresses retries.
  Abort interrupts the turn; explicit stop terminates the owned child and
  removes its socket. Only confirmed child exit clears live state. If the
  supervisor disappears, report unknown status until ownership is checked;
  history alone cannot prove a turn survived.

Local tests cover identity/protocol rejection, competing writers, command
deduplication, ring eviction, request expiry, duplicate answers, turn
completion while detached, cancellation and owner-only run metadata.

The opt-in `live_supervised_agent_survives_the_ssh_bridge_and_stops_on_request`
test uses a fresh `/tmp/orbit-opi…` workspace, a private test HOME and a
matching host helper. On ARM64 Linux with pi 1.5.2, a test extension opened
a blocking selection. A new bridge recovered the same session and request
ID after SSH loss, explicitly cancelled it, and stopped the agent. No model
was called. Verify exit and remove only that fixture after the test.

Still to verify before enabling by default: a real model stream interrupted
mid-turn, sleep and restart in the GUI, host reboot, and packaged helpers.

## Not done

- Automatic foreground takeover after restart and packaged per-platform
  supervisor binaries. The prototype requires `ORBIT_SUPERVISED_REMOTE=1`
  and `ORBIT_SUPERVISOR_BINARY`.
- Remote file editing. Git writes are limited to staging, committing and pushing the session folder's checkout; merge/rebase and force-push are not offered.
- Offline remote history does not include transcripts. Rename is an Orbit
  display name, not a write to the host's session file.
- Add to a server has no file search (t3code's dialog has one) and does not
  forward this Mac's git credentials: the server needs its own access.
- MCP secrets are not forwarded.
- In-app host-key approval remains Unix-only; on Windows an unknown host key is
  verified in a terminal before Orbit connects.
