# Plan — Remote targets: containers, WSL and private tunnels (OPI-77)

**Status:** Evaluation only. Nothing in this document ships today.
**Scope:** decide which *kinds of machine* Orbit should support as a remote
target, in which order, and what each needs from the existing SSH path. **No
transport change is proposed for the recommended first target.**
**Related:** `remote_hosts.rs` (the host entry), `orbit_rpc::remote` (ssh argv,
launch/bridge/probe scripts, host-key policy), `remote_sessions.rs` (the host's
session store), `supervisor.rs` (durable runs), `app/remote_forwards_ui.rs`
(loopback forwards), `app/server_transfer_ui.rs` (checkout transfer), INTENT
D20 (pi over ssh stdio), D29, and **this plan proposes D30**.

**How to use this document.** §1 states what any target must provide. §2–§4
compare containers, WSL and private tunnels on lifecycle, trust, dependencies
and cleanup. §5 recommends an order. §6 is the test plan. §7 maps the
acceptance criteria. §8 lists the open questions; §9 the docs that change when
each phase ships.

---

## 1. What "remote target" means in Orbit

Orbit does not have a machine abstraction. It has **one validated ssh target**
(`RemoteTarget { host, port, dir }`) and a set of POSIX shell scripts carried on
that ssh stdio. A target is usable only when it satisfies all of these:

| Requirement | Why | Where it is enforced |
|---|---|---|
| `ssh` reaches it non-interactively | every helper, probe, launch and RPC channel is `ssh` | `remote_hosts::run_script_output`, `PiClient::spawn_remote_with_*` |
| `host` is a destination, not an option string | argv injection | `RemoteTarget::validate`, `ssh_args` (`--` before the host) |
| `dir` is an absolute POSIX path | scripts `cd` into it | `RemoteTarget::validate` |
| A POSIX `sh`, plus `node` | the launch/install scripts and the extension bundle installer | `node_on_path`, `launch_script` |
| `git` (for Git-page, transfer and clone) | host-side reads and writes | `git_status_script`, `transfer_apply_script`, `clone_script` |
| `pi` on the login PATH | the agent itself | `locate_pi`, `PI_MISSING_EXIT` |
| OpenSSH host-key verification can reach a key | first-use trust is explicit (OPI-69) | `strict_host_key`, `host_key.rs` |
| The host can hold a Unix socket for a durable run | supervisor is Unix-only | `supervisor.rs` |

Anything that cannot present itself as `ssh` + POSIX + node fails **today**,
without new code. That is the lens for the whole comparison: this issue is
mostly about what Orbit should *say* it supports, not what it must build.

## 2. Containers

A devcontainer, a long-lived Docker/Podman container, or a compose service that
runs `pi`. Three shapes are possible, and they are not equivalent.

### 2A. Container with its own sshd (recommended shape)

The container runs OpenSSH, publishes a loopback port on the host, and the host
entry is `127.0.0.1:<published-port>` with the container's absolute `dir`.

- **Lifecycle:** owned by Docker/Podman/compose, not Orbit. `docker rm`,
  `compose down`, an image rebuild or a host reboot ends the target.
- **Trust:** the container's **host key**. A rebuild regenerates it, which
  Orbit correctly blocks as a changed key (`REMOTE HOST IDENTIFICATION HAS
  CHANGED`) until the user removes the old entry with `ssh-keygen -R`. This is
  safe but noisy; a persistent host key volume or a documented key pin avoids
  the false alarm.
- **Dependencies:** `openssh-server`, a POSIX `sh`, `node`, `git`, `pi` inside
  the image; port publishing on the host; nothing new in Orbit.
- **Cleanup:** no Orbit-side cleanup. A running durable supervisor dies with the
  container, and `remote-runs.json` recovery then reports **Unknown** (OPI-70),
  which is the honest result.
- **Compatibility:** probe, launch, RPC, sessions, `@` index, Explorer, Git,
  Review, transfers, forwards and the extension bundle all work, because the
  container is simply an SSH host. Port forwards target the container's
  `127.0.0.1`, so a dev server must listen inside the container; the forward is
  independent of the container's published ports.

### 2B. `docker exec` behind an SSH host (no sshd in the container)

The host is the SSH server; the container is entered with `docker exec`.

- **Lifecycle:** better — the host survives, only the container is ephemeral.
- **Trust:** the *host's* key, which is already trusted; the container boundary
  is not a security boundary Orbit can verify.
- **Dependencies:** a new transport seam: every script would have to be wrapped
  in `docker exec <id> sh -c …`, and stdio channels (RPC, transfers,
  attachments, supervisor) would need the wrapper too. That is a real code
  change across `PiClient`, the helpers and the guard install.
- **Cleanup:** the container can vanish mid-run; the guard and extension bundle
  are installed inside it, so they vanish too.
- **Verdict:** **not** a first target. It is the right answer only if users ask
  for "run in a container on my existing server" and accept a new transport
  layer (and its tests).

### 2C. Short-lived `docker run --rm` per task

- Orbit would create and destroy the container.
- **Trust:** image provenance becomes the trust anchor; that is a supply-chain
  question Orbit cannot answer.
- **Cleanup:** the run, the work tree and the session file all disappear with
  the container unless a volume is mounted.
- **Verdict:** out of scope. It is a sandboxing feature, not a target type, and
  it contradicts D20's "the host owns its own state".

## 3. WSL

WSL2 is a Linux environment on the same Windows machine. Two shapes.

### 3A. `sshd` inside the distribution (recommended shape)

- **Lifecycle:** the distro survives reboots but stops on `wsl --shutdown`,
  Windows sleep, or an idle timeout; a durable run does not survive that.
- **Trust:** the distro's SSH host key. `localhost` is exempted from
  `/etc/hosts` lookups but **not** from host-key checks — Orbit sets
  `NoHostAuthenticationForLocalhost=no`, so the key is still verified.
- **Dependencies:** `openssh-server` in the distro, port forwarding for WSL2's
  NAT (the distro's IP changes across restarts; a Windows port proxy or
  `localhostForwarding` is needed), `node`, `git`, `pi`.
- **Cleanup:** nothing in Orbit. Distro shutdown ends runs and the supervisor
  socket.
- **Compatibility:** identical to any SSH host once reachable. The known
  friction is WSL2's changing address and the 9p filesystem being slow for
  Explorer/`@` indexing on `/mnt/c`; sessions should live in the distro's own
  filesystem.
- **Verdict:** supportable **today** as documentation plus a Windows setup
  recipe. No code.

### 3B. Native `wsl.exe` transport

Spawn `wsl.exe -d <distro> -- sh -lc …` instead of `ssh`, and speak the same
scripts over stdio.

- **What it buys:** no sshd, no NAT, no host key, faster startup, and a natural
  "local Linux environment" target on Windows.
- **What it costs:** a second transport in `PiClient` and every helper; and,
  more importantly, **a different trust model**. There is no network boundary
  and no host key; the process boundary is the same Windows user. Calling that
  a "remote host" in the UI would overstate the isolation, and the guard's
  "supervised" mode is a policy, not a sandbox (D19).
- **Rule if it is added:** it must be modelled and labelled as *this PC's Linux
  environment*, not as a remote server, with its own entry type and its own
  copy. It must never inherit the "another machine" trust wording, and it must
  not appear in the remote-session sidebar group.
- **Verdict:** a later phase, and a product decision before an engineering one.

## 4. Private tunnels

Tailscale (WireGuard), ZeroTier, Cloudflare Tunnel, or a plain `ssh -L`/jump
host. Every one of them ends in an ordinary `ssh` connection, which is exactly
why Orbit already works with them: the tunnel is configured in `~/.ssh/config`
or a tailnet name, and Orbit calls `ssh`.

| Tunnel | How Orbit reaches it | Trust anchor | Notes |
|---|---|---|---|
| **Tailscale** (tailnet IP / MagicDNS) | host entry = MagicDNS name or `100.x` address, port 22 | the target's SSH host key, plus Tailscale ACLs and key expiry | works today; ACLs are *additional* to the host key, never a replacement; an expired node key surfaces as an ordinary transport failure |
| **Tailscale SSH** (`tailscale up --ssh`) | still `ssh <name>`; the tailnet policy authorises the login | tailnet identity, not the host key | Orbit still runs host-key verification; with Tailscale SSH the same key is stable, so it is a one-time trust. A host that regenerates keys blocks, as designed |
| **Cloudflare Tunnel / SSH over `cloudflared`** | `Host x` + `ProxyCommand cloudflared access ssh --hostname %h` in `~/.ssh/config` | the target's host key | Orbit's `HostKeyPolicy` explicitly disables the proxy-command host-auth bypass, so the proxy cannot weaken verification. Orbit's connection sharing may be skipped when the config has forwards (existing rule) |
| **ZeroTier** | host entry = ZeroTier IP | host key | same as Tailscale without MagicDNS |
| **`ssh -J` jump host** | `ProxyJump` in config, or a jump host in the host field's alias | both keys, verified by OpenSSH | works today; a changed key on either hop blocks with OpenSSH's message |

**Tunnel-specific failure modes worth documenting:** a tailnet that is up but
the node is offline looks like a connect timeout (not an auth failure, so no
password prompt); an expired Tailscale key looks the same; a ProxyCommand that
prints to stderr can pollute the classified stderr (Orbit classifies auth and
host-key messages, so a proxy's "connection refused" is shown as transport).

**Verdict for tunnels:** documentation and a test matrix, not code. Tailscale is
the recommended first target precisely because it needs zero changes and is the
most common private path to a home server or a laptop.

## 5. Recommendation and order

| Order | Target | Work | Why |
|---|---|---|---|
| **1** | **Tailscale (or any private tunnel) to an ordinary SSH host** | Documentation + test matrix only | Zero code, highest reach, and it exercises everything already shipped; the only new failure modes are network-level |
| **2** | **Container with its own sshd** | Documentation + a reference Dockerfile/compose fragment + a host-key persistence note | No Orbit transport change; gives reproducible server environments; the remaining risk is ephemeral lifecycle, which OPI-70 already reports honestly |
| 3 | WSL via `sshd` | Documentation + a Windows setup recipe | Same as (2), plus NAT/address churn; no code |
| 4 | Native `wsl.exe` transport | New transport seam, new entry type, new trust wording | Product decision first, and the largest engineering change in this list |
| — | `docker exec` / per-task `docker run` | New transport / sandboxing | Out of scope for now; revisit only with a concrete request |

**Recommended first target: Tailscale.** It requires no code, no new trust
anchor (the SSH host key stays the anchor), and it is the shape users already
expect for "my server at home".

## 6. Test plan

### Automated (existing harness, no product code)

- **Alias/ProxyCommand reachability:** a `Host orbit-tunnel` stanza with
  `ProxyCommand ssh -W %h:%p <local sshd>` against a disposable local sshd,
  using the existing `ORBIT_TEST_SSH_HOST` / `ORBIT_TEST_SSH_DIR` harness.
  Assert: probe succeeds, launch installs the guard, RPC answers, a session
  lists, Review reads, a transfer applies, a loopback forward reaches a local
  server, and a changed host key is refused.
- **Host-key policy under a proxy:** assert `ssh -G` output with the proxy
  stanza still verifies the key; a fake `ProxyCommand` that exits 255 must be
  reported as transport, not auth.
- **Container shape:** a disposable Linux container running `sshd` with
  `node`/`git`/`pi`, reached on a published loopback port, run through the same
  harness. Assert install, RPC, session list, and that a rebuilt container's new
  host key is refused until removed.
- **Unit:** `RemoteTarget::validate` accepts MagicDNS names, `100.x` addresses
  and host aliases; rejects option-like hosts (already covered); forwarding
  arguments are unchanged for these targets.

### Manual (documented in the reference, not CI)

- Tailscale on two nodes: MagicDNS on/off, ACL that denies SSH, expired node
  key, exit node on, then a full remote session with a password-less key.
- WSL: `sshd` in the distro, Windows port proxy across a distro restart, an
  idle `wsl --shutdown` mid-run (expect **Unknown**), and a session in
  `/mnt/c` versus the distro filesystem (indexing speed).
- Container: `docker rm` mid-run, image rebuild (host key change), and a
  forwarded dev port from inside the container.

### Gate

A target is "supported" only when the automated matrix passes for it and the
manual checklist is completed once on the platform it targets (Tailscale on
macOS; WSL on Windows; container on Linux CI).

## 7. Acceptance criteria (OPI-77)

| Criterion | Where |
|---|---|
| Compare lifecycle, trust, dependencies, cleanup | §2 (containers 2A/2B/2C), §3 (WSL 3A/3B), §4 (tunnels) |
| Include Tailscale | §4, plus the recommended first target in §5 |
| Recommended first target | §5: Tailscale/private tunnel, documentation-only |
| Compatibility with SSH sessions | §1 requirements table and the per-target "Compatibility" lines |
| Test plan before implementation | §6, with automated and manual halves and a gate |
| Document before implementing | §9 lists the docs each phase changes; no product code in this change |

## 8. Open questions

1. **Should an "ephemeral target" warning exist in the UI?** Containers and
   distros can vanish; OPI-70 already shows **Unknown** after a restart, but a
   pre-flight note on the host card ("this target may not survive a reboot")
   would set expectations. Needs a design pass, not this plan.
2. **Host-key persistence recipe.** Ship a compose/Dockerfile example that
   mounts `/etc/ssh/ssh_host_*`, or document `ssh-keygen -R`? *Recommendation:*
   both — the example persists, the reference documents removal.
3. **Tailscale SSH versus host keys.** Orbit keeps verifying host keys even
   when Tailscale SSH authorises the login. Is that redundant or desirable?
   *Recommendation:* keep it; it costs one trust step and keeps one policy for
   every target.
4. **WSL entry type.** If 3B is built, it needs a name (`This PC's Linux
   environment`), its own storage key, and a rule that it cannot be linked to a
   local project the way a remote host can. Product decision.
5. **Windows as a remote host.** Out of scope here: Orbit's remote scripts are
   POSIX (`sh`, node, absolute `/` paths) and the supervisor is Unix-only. A
   Windows host would be a separate transport, not a target variant.

## 9. Docs to change when each phase ships

- **Phase 1 (Tailscale/tunnel) — this change:** add a *Private tunnels* section
  to `crates/orbit-pi/docs/remote-sessions.md` covering the config stanzas,
  failure modes, and the test matrix; add a README line under the remote
  feature; INTENT D30 records the order.
- **Phase 2 (container):** a reference `Dockerfile`/compose fragment in
  `crates/orbit-pi/docs/`, plus the host-key persistence note.
- **Phase 3 (WSL):** a Windows setup recipe, plus a note in the README's
  platform section.
- **Phase 4 (native WSL transport):** `PRIVACY.md` (no new network path, but a
  new local process boundary), the remote-sessions reference, and a new INTENT
  decision if the entry type changes.

`PRIVACY.md` needs no change for phases 1–3: a tunnel is the user's own network
path and Orbit still sends only what it already sends to an SSH host.
