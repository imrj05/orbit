# Sandboxing stage 2: sites and folders

Approved 2026-12-25. It builds on [the sandboxing design](2026-12-25-sandboxing-design.md),
whose rules stand unless changed here.

## Why

In stage 1 a sandboxed command has no network, so installing a package means
leaving the sandbox altogether: all files and all sites, for one download. People
who are asked that often stop reading, or turn the sandbox off. Stage 2 lets them
allow just the site or folder a command needs, and remember it.

## Goals

- A command that reaches a new site waits while Orbit asks about that site.
- An answer can last for the command, the chat, or until removed.
- The same for one more writable folder.
- Settings lists everything saved, and removes it.

**Not goals:** wildcards, an "all sites" choice, a list of denied sites, reading
encrypted traffic, sharing approvals through the project, or saving permission to
leave the sandbox. That still asks every time.

**It would be a failure if** a question named anything other than what is then
allowed, or a site became reachable that nobody allowed.

## Approaches

1. **Ask on connection (picked).** The question names the site really being
   reached, and the agent cannot leave one out.
2. Ask before the command, from a list the agent gives, as Zed does. One question
   up front, but a missed site fails the command.
3. Only a list in Settings. No questions, but each new site means a trip there.

## What the person sees

```
npm install wants to connect to registry.npmjs.org
It could also send that site any file it can read.
[Allow once]  [Allow for this chat]  [Always allow]  [Deny]
```

| Answer | Lasts |
|---|---|
| Allow once | until that command ends |
| Allow for this chat | until the chat is closed or Orbit restarts |
| Always allow | in every project, until removed in Settings |
| Deny, or Escape | until that command ends, so retries do not ask again |

This happens in every access mode, Full access included. Questions come one at a
time; several connections to one site share one question. If the command ends
first, its question goes away. A command's time limit pauses while Orbit asks.

When a site is refused, the command's output ends with a line saying which one,
so the agent does not have to guess.

**Settings → Permissions**, under the switch: saved sites and folders, each with
Remove. A removed site is refused from the next connection, a removed folder from
the next command. The existing button in Settings → Privacy that forgets every
"Always allow" forgets these too.

## Rules

**How it is enforced.** Each command gets its own small proxy, running in the
guard and listening on this Mac only. The sandbox lets the command reach that one
port and nothing else. Programs find it through the usual proxy variables; one
that ignores them has no network, as in stage 1. The proxy closes when the
command ends, so anything left running in the background loses its network.

**What a site is.** An exact name, with ports 80 and 443 together. Any other port
is asked about separately and shown. `api.github.com` is not `github.com`. Names
are shown in their plain ASCII form, so a lookalike letter is visible.

**Never reachable,** whatever is allowed: this Mac, private and link-local
addresses, and cloud metadata addresses. The proxy looks the name up itself and
connects to the very address it checked, so a name cannot change its answer in
between. It looks nothing up before the person agrees: a lookup alone can carry
data out in the name.

**Folders.** A command asks in advance with `write`, a list of folders, and
`reason`; the approval bar asks before it runs, with the same four answers. The
question shows the real path and says that programs may use those files later. A
folder must exist. Refused without asking: the home folder or anything containing
it, any folder containing the project or its git data, `~/.pi`, `~/.orbit-pi`, and
any folder inside a `.git` or `.pi`. Every `.git` and `.pi` inside an allowed folder
stays read-only. While a folder is
allowed, every command and pi's edit and write tools can use it without naming it
again; "once" covers only the command that asked.

**Package caches.** npm, pip and bun get a private cache for the chat, because they
can simply download again. Cargo and Go keep theirs, so that packages already there
still work offline; adding to Cargo's needs `~/.cargo/registry` allowed.
The agent is told which.

**Subagents** may use what is saved, and what this chat had allowed when they
started. They cannot ask, so anything else is refused, naming the site.

**Saved approvals** are in `~/.orbit-pi/sandbox-allow.json`, which no sandboxed
command can write. It is read at each connection. A file that cannot be read
allows nothing, and is not overwritten; Settings says so.

**When the proxy cannot start,** the command runs without network. It never runs
with more.

## Left to the builder

The proxy's code and file names, exact wording, how a withdrawn question reaches
Orbit, and how the list looks within the existing Settings design. No new
dependencies: Node's own `http` and `net` are enough.

## Known limits

- An allowed site can receive anything the command can read. `github.com` allows
  uploads as well as downloads.
- The proxy believes the name a program gives. A service hosting many sites can
  be told one name outside the encryption and another inside it.
- Git over SSH needs the person's keys, and over HTTPS often the keychain, so both have
  to leave the sandbox. The person chose that **everyday git leaves without a question**
  (`plain-git.js`). A push can then run the project's git hooks outside the sandbox, and
  scripts those call may be ones the agent wrote.
- Local servers, databases and Docker remain out of reach, as do company sites on
  private addresses and networks that need a proxy of their own.
- Allowing a cache folder lets a command change packages that other projects use.
- pnpm does not install inside the sandbox, nor does Cargo fetch from a git address,
  because it keeps a `.git` in its cache.
- Node uses its built-in certificates, not the Mac's, whose keychain is shut: with
  `NODE_USE_SYSTEM_CA` it would crash. Company sites with their own may fail.
- **Programs written in Go, `gh` among them, cannot use HTTPS inside the sandbox** and
  have to leave it. They check certificates through macOS's `trustd`, which downloads
  from any address a certificate names. Leaving it open let a command send requests
  anywhere without a question, so it is closed. pip is told to use its own list.
- VPNs that answer every name with an address in 198.18.0.0/15, and networks with only
  IPv6 (NAT64), make every site look local, so all are refused.
- A router's own public address is not known to be the person's, so an allowed name
  could lead to it.
- A question from another extension already on screen counts as Deny.

## What was tested

macOS 27.3, stage 1's rules plus one open port, with a throwaway proxy and home
folder:

- **Work:** Node, npm, bun, git over HTTPS, pip; Cargo with `~/.cargo/registry`
  writable. `curl` reached four of five sites. All were tried again after `trustd`
  was closed; Go and `gh` worked only before.
- **With the finished guard and pi's own tool:** npm asked, installed and asked again;
  Cargo asked for its folder and two sites, then ran silently; a 2.5-second question
  did not use up a 2-second limit.
- **Refused:** connecting directly, another port on this Mac, listening on a port.
- **Waiting:** curl, npm and git carried on after 25 seconds.
- **Not enough:** Go with only `~/go/pkg/mod`; pnpm even with its folders moved to
  the temporary one.
- **Failed on its certificate:** macOS's `curl` to `example.com`, which works
  outside the sandbox. Cause unknown; allowing `trustd` did not help.

From reading pi 1.11.0: it hands a command's time limit to the guard's own
runner, so that can pause it; commands have no limit unless the agent sets one;
and a question can be withdrawn on pi's side, but Orbit is not told.
