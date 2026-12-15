# Plan — Remote turn notifications across devices (OPI-76)

**Status:** Design only. Nothing in this document ships today.
**Scope:** an opt-in, content-blind delivery path from a paired Orbit install to
a user's other devices (phone, tablet, second Mac), plus the pairing, revocation
and consent surfaces it needs. **No change to pi, to the guard, or to the RPC
protocol.**
**Related:** `notifications.rs` (today's local banners), `remote_sessions_ui.rs`
and `remote_recovery.rs` (remote turn state), `supervisor.rs` (a host-side owner
for a run), `PRIVACY.md` (what leaves the machine), INTENT D1 (RPC over stdio),
D20 (remote sessions), D27 (computer use: an explicit approval per capability),
and **this plan proposes INTENT D29**.

**How to use this document.** §1–§9 are the design. §10 is the consent UX, §11
the threat model, §12 the work plan, §13 the test plan, §14 the open decisions.
Nothing here may be implemented without §14's decisions being closed, because
two of them (push transport and relay key custody) change the privacy story.

---

## 1. Goal

A turn finishes on an agent that runs on a server, or in a long local run, while
the person is away from the Mac. Orbit already shows a local banner when the
window is not frontmost (`notifications.rs`). This feature answers the next
question: **can the user be told on their phone, without Orbit becoming a
telemetry channel and without transcript content leaving their control?**

Three constraints frame the answer, in order:

1. **Off by default, and explicit.** Notifications across devices are a new
   network path. Like computer use (D27), they need one deliberate approval, and
   the approval names exactly what is sent.
2. **No transcript by default, ever.** The default payload carries an event
   kind and an opaque deep link — no prompt, no reply, no tool name, no file
   path, no repository name, no session title. Titles and host names are
   separate, opt-in fields with their own consent copy.
3. **No identifier creep.** Orbit has no installation id and no analytics
   (PRIVACY.md). Any device identifier here exists only to address a push and is
   random, revocable, and never reused as a usage signal.

## 2. What exists today

| Concern | Today |
|---|---|
| Local banner | `notifications.rs` posts a macOS banner (or an `osascript` fallback) when the window is not frontmost; the click routes back to the session. macOS-only for now. |
| When a turn settles | The app knows: `turn_end`/settle handling in `app/events.rs`, including parked sessions (`ParkedInteraction`). |
| Remote turns | `remote_sessions_ui.rs` tracks list status; `remote_recovery.rs` keeps detached runs; the supervisor owns pi when `ORBIT_SUPERVISED_REMOTE=1`. |
| Network | Update feed, GitHub metadata via `gh`/HTTPS, Markdown images, and the model provider. No relay, no push, no account system. |

There is no device registry, no relay, and no push entitlement. This plan adds
all three, behind a switch that starts off.

## 3. Delivery options, and the tradeoffs

The hard part is not the push; it is *who sends the push when the Mac is
asleep*. Four options were compared.

| Option | Works when the Mac is asleep | Content the sender must hold | Cost / risk | Verdict |
|---|---|---|---|---|
| **A. Direct APNs from the Mac** (app holds an APNs key) | No — the Mac sends the push, so a sleeping Mac sends nothing | Transcript-free payload; APNs key in the app binary or Keychain | No relay to run, but an APNs key in a shipped desktop app is extractable; Android/FCM doubles the credential work; still fails the offline case it exists for | Rejected as the only path |
| **B. Orbit relay, content-blind** (chosen) | Only if a sender other than the sleeping Mac exists (see §7) | Ciphertext addressed to device keys; relay holds routing metadata only | A service to run, and its metadata (timing, volume, device tokens, IP) is visible to it | **Chosen**, with the sender limits in §7 stated honestly |
| **C. User-supplied webhook / ntfy endpoint** | Yes — the endpoint is always up; the Mac still has to send | Plaintext payload, or user-managed encryption | No service to run, and the user owns the trust boundary; awkward for a phone, no revocation story, payloads are usually plaintext | Keep as an **advanced** option later, not the default |
| **D. Email** | Yes, if the Mac sends before sleeping | Full content risk; deliverability; no deep link | Cheap, but the worst privacy default and a poor interaction | Rejected |

**Why B.** It is the only option that can grow a sender that is not the sleeping
Mac (§7), it can be content-blind for the desktop path, and it gives one place
to revoke a device. Its cost is a service and its metadata; both are named in
§11 rather than hidden.

**What B does not fix.** A phone's lock screen is rendered by the OS. iOS and
Android display the push `alert` text *before* an app extension can decrypt
anything. So the default notification **text is generic** ("Orbit: a turn
finished") even under end-to-end encryption. A Notification Service Extension
that decrypts a richer body on-device is a later opt-in, and it is the only way
to show a session title on the lock screen without the relay seeing it.

## 4. What a notification may contain

The envelope is versioned JSON, and the default field set is deliberately
boring. Everything above the line ships; everything below is an explicit
opt-in, per device.

Always:

| Field | Example | Why |
|---|---|---|
| `v` | `1` | Versioning |
| `event` | `turn_finished` \| `needs_attention` \| `run_failed` | The only semantic content |
| `at` | RFC 3339 | Ordering and the rate limiter |
| `id` | random 128-bit | Deduplication, and nothing else |
| `link` | opaque single-use token | Opens the app at the right session; the relay cannot resolve it |

Only with **“Include the session title”** (per device, off by default):
`title` — the same name the sidebar shows. Never the first message.

Only with **“Include the server name”** (per device, off by default):
`host` — the remote host entry's display name.

Never, in any configuration:

- prompt or reply text, streaming partials, or tool output;
- tool names, arguments, commands, or file paths;
- repository names, branch names, commit messages, or diffs;
- model names, token counts, or cost;
- screenshots or attachments;
- any credential, token, or header from the session.

`event = needs_attention` is emitted when a run is blocked on an extension
dialog or an approval (`ParkedInteraction::Waiting`), so "your run is waiting"
is expressible without saying what it waits for.

**Golden rule:** a unit test asserts that the serialized default envelope
contains none of the forbidden fields, and a second test asserts that the
opt-in fields appear only when their switch is on. A change that adds a field
has to update the golden file and that test.

## 5. Devices, keys, and pairing

Each receiving device generates a key pair **on the device**:

- X25519 for the envelope (`libsodium` sealed box or an equivalent, chosen in
  §14) so only that device can read the payload;
- Ed25519 for device authentication to the relay.

The private keys never leave the device; only public keys are registered.

**Pairing** (the only way a device is added):

1. The desktop shows a short code (6 digits) and a QR code in
   **Settings → Notifications → Other devices → Pair a device**. The code is
   single-use and expires in 5 minutes.
2. The device posts its public keys and a human-readable name ("Pixel 9") to
   the relay together with the code.
3. The desktop confirms the device name and fingerprint on screen, then signs
   the registration with the desktop's own key. Until that signature exists the
   relay refuses to route anything to the device.
4. The relay stores `device_id`, both public keys, the name, `created_at`,
   `last_seen`, and nothing else.

Pairing is refused when the feature is off, when the code has expired or was
already used, and when the desktop does not confirm. A device that never gets
confirmed is dropped after the code expires.

**Revocation:**

- **Settings → Notifications → Other devices** lists paired devices with name,
  paired date and last delivery attempt.
- **Revoke** deletes the device's public keys locally and posts a signed
  revocation to the relay. The relay stops routing, deletes any queued
  envelopes for that device, and forgets its push token.
- Revoking the last device, or turning the feature off, revokes every device —
  turning the switch off is not a silent "pause" that keeps a phone addressable.
- A lost device is a one-click revocation; there is no "sign out everywhere"
  that leaves stale keys, because keys live only on the device and the relay.

**Rotation:** the desktop's relay credential is short-lived (refresh token +
access token, the pattern the update check already uses for HTTP). Device keys
are rotated by re-pairing; the old keys are revoked first.

## 6. The sender, and what "offline" means

The person-visible question is: *"If I close my laptop, will my phone tell me
when the server's agent finishes?"* The honest answer depends on a sender.

### Phase 1 — the desktop is the sender

The Orbit app sends envelopes while it runs. If the Mac sleeps, the app cannot
send, and **no notification is delivered**; the event is not queued locally
"for later" because a stale notification is worse than none. The UI says this
plainly under the switch: *"Notifications are sent while Orbit is open. If this
Mac sleeps, nothing is sent."*

This is enough for the common case: a long local run, or a remote run watched
from a Mac that is awake in the background.

### Phase 2 — the host sends for a supervised run

For a durable remote run (`ORBIT_SUPERVISED_REMOTE=1`), the supervisor already
owns pi on the host and survives the SSH bridge. It can also be the sender:

- At launch, the desktop mints a **per-run send token** scoped to that run id,
  device set and event kinds, expiring with the run (max 24 h), and writes it
  into the run directory at 0600.
- The supervisor posts a generic envelope when the run settles. It holds no
  transcript-free guarantee beyond its own code, so the token is scoped to
  *send only*, cannot register devices, cannot read queued envelopes, and is
  destroyed with the run.
- Tradeoff, stated in the UI: a host-side token can be read by anyone who can
  read that account's run directory. It sends event kinds and timestamps, and
  nothing else. Pairing a phone therefore also pairs the *host* as a sender for
  that run only.

Phase 2 is opt-in per host ("Allow this server to notify while my Mac is
closed"), and it is off even when Phase 1 is on. If the tradeoff is not
acceptable, Phase 1 remains the permanent answer.

### What is never a sender

- The relay cannot originate events; it only routes signed envelopes.
- A webhook path (option C) sends from whichever side the user configures, and
  is documented as such when it ships.
- No background daemon is installed on the Mac.

## 7. Consent, and how it is shown

Three surfaces, each with a single job.

1. **Settings → Notifications** gets one new group, **Other devices**, with a
   switch that starts off. Turning it on opens a sheet that shows a *literal
   sample envelope* (the JSON a phone would receive, generated from the golden
   fixture), the network endpoints, the retention (§8), and the sentence from
   §6 about sleeping Macs. **Continue** enables it; **Cancel** leaves it off and
   writes nothing.
2. **Pair a device** (the code and QR flow in §5) is reachable only while the
   switch is on.
3. **Per-device options** (title, host name) live beside the device row, so the
   consent for richer content is attached to the device that receives it, not
   hidden in a global toggle.

Turning the switch off revokes every device (§5) and says so before it does it.

Nothing is sent before a device is paired **and** confirmed on the desktop.

## 8. Retention, rate limits, and failure behavior

- **Retention:** an envelope that cannot be delivered is dropped after 10
  minutes (or when the run ends), whichever is sooner. The relay stores at most
  one pending envelope per device; a newer event replaces an older one. There is
  no history, no inbox, and no read receipts.
- **Rate limits:** at most one notification per session per 30 seconds, and 20
  per device per hour. A burst (a fan-out of subagents settling) coalesces into
  one "N runs finished" envelope. Exceeding the limit drops, never queues.
- **Duplicates:** the device drops an `id` it has already shown.
- **Failure:** if the relay is unreachable, the app shows a quiet one-line status
  in Settings (never a modal), and the turn proceeds normally. Notifications
  never block, retry aggressively, or fail a run.
- **Unpairing the relay:** the relay may be self-hosted (§14). A self-hosted
  relay is an endpoint URL plus the user's own key material; the desktop
  refuses an `http://` endpoint (except loopback) for the same reason Markdown
  images do.

## 9. What this is not

- Not a remote-control channel. A notification opens the app; it cannot approve
  an action, answer a dialog, or send a prompt. Approvals stay in the app
  (D27's rule: consent is given where the action is visible).
- Not a sync channel. Sessions, transcripts, and settings stay where they are.
- Not a presence system or a "who is online" feature. `last_seen` exists only so
  the device list is useful, and it is written when a delivery is attempted, not
  on a timer.
- Not telemetry. No envelope is emitted that is not the direct result of a turn
  the user started, and no envelope carries a usage signal.

## 10. Threat model

| Adversary | Sees | Mitigation |
|---|---|---|
| Relay operator / relay compromise | Routing metadata: device ids, push tokens, envelope timing and size, source IP | Content is encrypted per device; default text is generic; retention is 10 minutes; self-hosting is supported |
| Push provider (APNs/FCM) | The alert text the OS displays, device token, timing | Default alert is generic; richer text requires the on-device extension opt-in |
| Stolen phone | Its own decrypted notifications, and its keys | Revoke from the desktop; keys are per device; no other device is affected |
| Stolen Mac | The relay credential and the device list | Credential is short-lived; revoking from another paired device is possible if one exists; otherwise revoke at the relay (self-hosted) or contact the operator |
| Malicious host (Phase 2) | The per-run send token | Token is send-only, run-scoped, ≤24 h, destroyed with the run |
| Network attacker | TLS metadata | HTTPS only; certificate validation as today |
| Replay | A captured envelope | `id` dedup on device; envelope expiry; relay rejects envelopes older than the retention window |

The relay never learns which session a notification belongs to: the deep link is
an opaque token resolved by the desktop when the app opens, and it is
single-use.

## 11. Work plan

| Phase | Work | Gate |
|---|---|---|
| 0 — design | This document plus INTENT D29 | The open decisions in §14 are closed, or explicitly deferred with an owner |
| 1 — envelope | `notifications_remote.rs`: envelope type, serialization, golden fixture, forbidden-field test, rate limiter, dedup | Unit tests only; no network code |
| 2 — relay | Minimal relay: registration, signed routing, queue-of-one, 10-minute expiry, revocation; self-hostable; no payload storage | Local relay integration test: pair, send, revoke |
| 3 — pairing | Settings → Notifications → Other devices; code + QR; desktop confirmation; device list; revoke | Manual pairing with a real phone; automated fake-device test |
| 4 — sender (desktop) | Hook turn settle / `needs_attention` / failure to the envelope, behind the switch | End-to-end test with a fake relay; manual run with a real device |
| 5 — host sender | Supervisor-side send with a run-scoped token, behind a per-host switch | Supervisor lifecycle test (fake relay), plus the documented token tradeoff |
| 6 — richer text | On-device decryption extension (iOS/Android), opt-in | Manual on a real device; the relay must remain content-blind in the test |

Each phase is independently shippable and off by default until Phase 4's switch
exists.

## 12. Test plan

- **Envelope:** golden JSON; default envelope contains no forbidden field; the
  opt-in fields appear only with their switches; the rate limiter coalesces and
  drops; duplicate ids are ignored.
- **Crypto:** sealed-box round trip with a test key pair; a payload for device A
  cannot be opened by device B; revocation makes the relay refuse.
- **Pairing:** expired code, reused code, unconfirmed registration, wrong
  fingerprint confirmation, and a revoked device.
- **Relay:** queue-of-one replacement, 10-minute expiry, rejection of unsigned
  envelopes, rejection of an envelope for a revoked device, and no payload
  persistence on disk (the test inspects the data directory).
- **Sender:** a turn settle emits exactly one envelope; a `needs_attention`
  event emits one; a failure emits one; a sleeping app emits none (Phase 1).
- **Supervisor:** the run token expires with the run and cannot register a
  device.
- **Privacy:** the end-to-end test asserts the relay's stored rows and the push
  body contain none of the forbidden fields, including when the title opt-in is
  on for a *different* device.

## 13. Acceptance criteria (OPI-76)

| Criterion | Where |
|---|---|
| Define delivery when Orbit is offline | §6: Phase 1 sends nothing when the Mac sleeps and says so; Phase 2 is the opt-in host sender with its tradeoff |
| Device authorization | §5: on-device keys, 5-minute single-use code, desktop confirmation |
| Revocation | §5: per-device revoke, revoke-all on disable, relay drops keys and queue |
| Privacy boundaries | §4 field table, §8 retention, §10 threat model |
| Explicit consent | §7: off by default, sample envelope shown, per-device opt-ins |
| Excludes transcript content by default | §4 golden-rule tests, §12 privacy test |
| Delivery tradeoffs documented | §3 table, §6 offline behavior, §11 phasing |

## 14. Open decisions (close before Phase 2)

1. **Relay custody.** Run it, or ship self-host-only first? Self-host-only is
   more private and far less work, but pairing becomes a config file rather than
   a QR code. *Recommendation:* self-host-only for Phase 2, with the hosted
   relay as a later product decision.
2. **Crypto.** `libsodium` sealed boxes versus `age`/`hpke` via `ring`. The
   dependency must be audited and vendored consistently with D4's pinning.
3. **Push transport.** APNs only (matching today's macOS-only local banners) or
   APNs + FCM. *Recommendation:* APNs first; Android only if a mobile client
   exists.
4. **Richer text.** Is the on-device extension worth the mobile code? If not,
   the lock screen stays generic forever, which may be fine.
5. **Host sender default.** Off, with the token tradeoff documented per host.
6. **Whether "needs_attention" should include the request kind** (select/input)
   without its text. *Recommendation:* no; the kind alone is not actionable.

## 15. Docs to update when this ships

- `PRIVACY.md` — a new "Other devices" bullet under *What leaves your machine*,
  naming the relay metadata, retention, and revocation, plus the self-hosted
  endpoint control.
- `README.md` — the feature list and roadmap row.
- `CHANGELOG.md` — `[Unreleased]` **Added**.
- `docs/plans/remote-turn-notifications.md` — status header.
- INTENT D29 — status line once Phase 4 ships.
