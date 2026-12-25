# Sandboxing: design

Approach and rules approved 2026-12-25. Prior art: [Zed's sandboxing](https://zed.dev/blog/sandboxing).

## Why

Access modes decide when Orbit asks. Once a command runs, nothing limits it, so
a malicious file, web page or pull request can talk the agent into changing or
sending anything the person can. Permission rules match command text, which
`bash -c`, a script or a variable hides. The operating system should enforce the
limit instead, mainly so Full access is reasonable to leave running.

## Goals

- Commands from the agent and its subagents can write only to the project and a
  temporary folder, with no network, unless the person says otherwise.
- Full access still runs without questions inside the sandbox, and **asks before
  leaving it**.
- Local git commits work. Auto-fix still works, asking when it pushes.
- Orbit never claims a sandbox that is not in force, and never silently runs a
  command without one.

**Not goals:** confining pi itself, MCP servers, other extensions' tools, the
Terminal panel, or commands typed with `!`; hiding readable files; containers.

**It would be a failure if** ordinary work (build, test, commit) asked so often
that people turned it off.

## Approaches

1. **Confine each command (picked).** The bundled guard replaces pi's `bash` tool
   and runs each command through the OS sandbox. It can ask per command, as Zed
   does. pi's own file editing stays outside, so the guard checks those paths.
2. Confine the whole pi process. Covers extensions too, but pi needs sign-ins
   and model network access, and every command would inherit both.
3. A container or VM. Strongest, but a heavy install without the person's tools.

## Rules

**Files.** Reads are allowed. Writes are allowed in the session's folder and a
private temporary folder. When that folder is the home folder or contains it,
only the temporary folder is writable. `~/.pi` and `~/.orbit-pi` are never
writable. macOS tools that ignore `$TMPDIR` (`mktemp`, `clang`) may write files
with their own generated names in the user's temp folder.

**Code that would run later, outside the sandbox.** Hooks, config and worktree
pointers in any `.git`, and the project's `.pi`, are read-only. No new `.git` can
be created. Objects, refs, logs and the index are writable, so commits and
branches work, including in linked worktrees, whose git data is outside the
folder. A linked worktree is trusted only if git's own back-pointer names it.

**Network.** Off, including localhost and Unix sockets (Docker, ssh-agent).
Stage 2 adds approval per site through a local proxy.

**System services.** Denied unless on a short list, which leaves out opening
apps, Apple events, the clipboard, launchd and the keychain.

**Leaving.** The agent asks for one command by setting `unsandboxed` and giving a
reason. This always asks, in every access mode. An Allow rule does not cover it;
a Deny rule still refuses. Only the exact command approved runs. A subagent has
no one to ask, so it is refused.

**File edits.** pi's edit and write tools ask in every mode before touching a
path a sandboxed command could not write. This is Orbit's check, not the OS's.

**Subagents** are confined to their parent's folder, whatever folder they start
in; otherwise the agent could widen its own access by delegating.

**When it cannot start.** Orbit says so and asks before each command. Subagents
are refused. An unreadable setting counts as on.

**Visibility.** A switch in Settings → Permissions. The access chip's tooltip and
Session details say when the sandbox is on. The approval bar says plainly that a
command will run outside it.

This changes D19: Full access no longer means "nothing asks" while the sandbox
is on.

## Stages

Each gets its own plan and ships alone.

1. **macOS files.** Everything above, opt-in. Seatbelt through `sandbox-exec`.
2. **[Approvals](2026-12-25-sandboxing-stage-2-design.md).** The proxy, per-site access, Allow for this chat / Always, extra
   writable folders, and the list of saved approvals in Settings.
3. **Linux.** The same rules through Bubblewrap, which people may need to
   install.
4. **SSH hosts.** The same rules on remote machines.
5. **Windows.** An investigation first: Zed's blog and docs disagree on how
   theirs works.

After one release as opt-in, macOS turns it on by default.

## Known limits

- Commands can read secrets, and once stage 2 allows a site they could be sent
  there.
- Code the agent writes is unconfined when the person runs it: build scripts,
  `package.json` scripts, git's `rebase-merge` to-do list.
- A read-write bare repository inside the project can still carry its own config.
- Files other programs keep in the shared temporary folder under names made up
  by `mktemp` or clang can be changed: their names look like the command's own.
- Hooks and config a project keeps among its files are found when the session
  starts. Scripts those hooks call, and folders made later, are not covered.
- A folder can be swapped for a link at the very moment pi's edit tool writes.
- These have to ask: `git init` (also in the temporary folder, so test suites
  that make repositories), `git clone`, adding a worktree or submodule, adding a remote or an upstream,
  Swift builds, `ps`, anything binding a port, and commits signed through an
  agent or the keychain.
- Apple calls `sandbox-exec` deprecated. It is what Zed uses, and has no
  replacement for confining arbitrary commands.

## What was tested

macOS 27.3, pi 1.11.0, throwaway folders:

- **Works inside:** node, npm, python, clang, `cargo check` with a cached
  dependency, `mktemp`, git commit and branch, also in a linked worktree.
- **Refused:** hooks, config, moving or linking `.git`, `.pi`, hard links and
  symlinks to outside files, network, localhost, Unix sockets, `open`, launchd,
  crontab, `defaults`, the clipboard, signals to other processes.
- **pi:** a replaced `bash` runs, keeps its place in the tool list, and does not
  appear in a session started without `bash`.
- **Learned:** Seatbelt patterns have no `{n}` counts; spell repeats out.

Not tested: a real model using the `unsandboxed` option, or older macOS.
