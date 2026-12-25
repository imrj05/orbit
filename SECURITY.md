# Security Policy

## Supported versions

Orbit is pre-1.0. Security fixes are made against the latest release and the
`main` branch.

| Version | Supported |
| ------- | --------- |
| `main` (latest) | ✅ |
| Latest tagged release | ✅ |
| Older releases | ❌ |

## Reporting a vulnerability

Please report vulnerabilities **privately** — do not open a public issue.

Use GitHub's [private vulnerability reporting](https://github.com/imrj05/orbit/security/advisories/new)
on this repository, or email the maintainer at
**info@orbitpi.app**.

Include, where possible:

- A description of the issue and its impact
- Steps to reproduce, or a proof of concept
- The Orbit version, macOS version, and how Orbit was installed
  (`cargo run`, `.app` bundle, DMG)
- The `pi` CLI version (`pi --version`)

You can expect an acknowledgement within a few days and a status update as the
report is triaged. Please give us a reasonable window to ship a fix before any
public disclosure.

## Scope and security model

Orbit is a local desktop client. It spawns the `pi` coding agent as a child
process and gives it the same local tool access you would have in a terminal.
A few properties are **by design** and are not vulnerabilities on their own:

- **Orbit runs the agent with full local tool access.** The agent can read,
  edit, and run commands in your workspace as your user. This is the point of
  the tool.
- **Access modes are a confirmation guard, not a sandbox.** Supervised /
  Auto-accept edits / Full access decide which mutating tool calls prompt first.
  A mode that auto-approves a call is not an isolation boundary.
- **The sandbox is a boundary, for commands only.** It is macOS only and off by
  default (Settings → Permissions). While it is on, macOS holds the agent's
  `bash` commands, and its subagents', to writing in the project and a temporary
  folder, unless the user approves one command. They reach the network only
  through a proxy on this Mac that asks about each new site, and write other
  folders only once the user allows them; an answer lasts for the command, the
  chat, or until removed in Settings. This Mac and the networks it is in cannot
  be allowed. An allowed site can receive anything the command can read, and the
  proxy believes the name a program gives, so a service that hosts many sites can
  be told another inside the encryption. Git hooks, git
  config, `.pi`, `.orbit` and Orbit's and pi's own settings stay read-only.
  Everyday git (`push`, `pull`, `fetch`, `commit`, with a remote from git's
  config) leaves the sandbox without a question, so the project's git hooks, and
  any script they call, run unconfined then. By design it does **not** cover pi itself, MCP
  servers, other extensions' tools, `!` commands or the Terminal panel; commands
  can read any file the user can, and change files other programs keep under
  names made up by `mktemp` in the shared temporary folder; and code the agent writes is unconfined when
  the user runs it. pi's edit and write tools are checked by Orbit before they
  leave the project and again as they write, not held by the system: a command
  running at that very moment could still redirect one.
- **Project trust is explicit.** Unknown and denied workspaces run with
  `--no-approve`: project settings, extensions, skills, and MCP servers stay
  disabled and MCP secrets are withheld. Only an explicit decision stored in
  `~/.orbit-pi/project-trust.json` enables them for a canonical local folder or
  remote account+directory. Subagents inherit that approval only in the same
  canonical workspace.
- **Plan/Ask are read-only workflow guards, not sandboxes.** They use
  conservative per-command shell policies and default-deny MCP, custom, and
  orchestration tools. Invalid persisted mode state falls through to the
  session's branch record rather than becoming Build.
- **Session data lives in pi's own store** (`~/.pi/agent/`, `~/.orbit-pi/`).
  Orbit reads and writes the same files the `pi` CLI does.

Reports we do want: memory-safety bugs, command or prompt injection that crosses
a boundary Orbit claims to enforce, a sandboxed command that changes something
outside it or reaches the network without approval, credentials leaking across the RPC surface
(see `crates/orbit-rpc/docs/auth-rpc.md` and `quota-rpc.md`), or the signed
updater accepting an unverifiable artifact.
