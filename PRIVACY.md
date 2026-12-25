# Orbit Privacy

Orbit is local-first. Your source code, projects, terminal, AI conversations,
and usage history stay on your machine.

**Orbit collects no telemetry.** There is no analytics client, no installation
or session identifier, no usage reporting, and no third-party tracking SDK in
the app. Nothing about how you use Orbit is sent anywhere.

## What leaves your machine

Orbit talks to the network only for things you asked for, plus the images in
the Markdown you open (below):

* **Update checks** — the app fetches its own signed release feed to see whether
  a newer version exists, and to download it if you accept.
* **GitHub metadata** — author avatars and repository data shown in the Git and
  GitHub panels.
* **New issues and pull requests** — while the app is open, every 5 minutes
  and when its window comes forward, Orbit asks GitHub through your signed-in
  `gh` for the current repository's open issues and pull requests (when each
  was opened and by whom), to mark the sidebar's Git button when any are new
  since you last looked. Without `gh`, a sign-in or a GitHub remote nothing is
  asked. Turn it off in Settings → Privacy → GitHub.
* **The branch's pull request** — while session details is open, Orbit asks
  GitHub through your signed-in `gh` about the current branch's pull request,
  at most once a minute. With the GitHub check above turned off, it asks only
  when you open the panel or press Retry.
* **Auto-fix** — after you push a branch, Orbit asks GitHub through your
  signed-in `gh` whether it has an open pull request, up to ten times, a minute
  apart, to offer Auto-fix. Turn that off in Settings → Privacy → GitHub; it is
  also off with the check for new issues and pull requests. For each pull
  request you turn Auto-fix on for, Orbit then asks for its checks, reviews and
  merge state every 1 to 5 minutes while the app is open, whether a commenter
  can push to the repository, and the logs of failed checks. Those logs and
  comments go into the chat, and so to your model provider. Which pull requests
  you turned on or declined is kept in `~/.orbit-pi/auto-fix.json`.
* **Starring Orbit** — the first time Settings → About opens in a launch, Orbit
  asks GitHub through your signed-in `gh` whether you have starred its
  repository; it stars or unstars only when you click the button.
* **Model providers** — prompts, context, and tool output are sent to whichever
  provider your `pi` agent is configured to use, exactly as the `pi` CLI does on
  its own. That traffic is governed by the provider's policy, not Orbit's.

* **Computer use (bundled on macOS, off by default)** — after you choose a window and approve sharing, its screenshot or button labels become tool output in your pi session and are sent to the configured model. A recording saves a silent movie to the location you choose; only its path enters the conversation. A button press returns completion, not screen contents. With the opt-in full-screen control switch, a screenshot of your whole display (without Orbit's windows) is sent to the model; with the clipboard switch, the clipboard text the agent reads is. If another chat holds an app or the screen, the refusal sent to the model includes that chat's title. Installing Orbit does not grant Screen Recording or Accessibility access. Turning computer use on asks macOS for the permissions required by unblocked operations; it doesn't capture anything. The switch and per-operation blocks are stored on this Mac in `~/.orbit-pi/computer-use-permissions.json`. These settings cannot grant unattended control. The helper does not monitor the desktop between requests. While full-screen control is on, and only then, the helper runs a listen-only input tap (it needs macOS's Input Monitoring permission, asked for when you turn full-screen control on): it reads only whether a key is Escape (two in a row stop control) and how far the mouse moved (your own movement pauses control). It never sees which other keys you press, never changes or blocks input, and stores and sends nothing; the tap ends when full control does. See [setup and limits](docs/computer-use.md).

* **Images in Markdown** — an image in a GitHub issue or pull request body,
  or in an agent's reply, loads inline as soon as it is on screen. Its host
  sees an ordinary image request from your IP address, as a browser showing the
  same page would; a tracking pixel in that Markdown would see it too. Images
  load over HTTPS only (a plain `http://` image is not fetched), with a 5 s
  connect and 15 s total timeout, at most 5 redirects and an 8 MiB response cap.
  Local `file://` and `data:` images are never loaded. An image that cannot
  load shows its alt text and an **Open** action that hands the HTTPS URL to
  your browser. A host that resolves to a private, loopback, or link-local
  address is refused, so an image in that Markdown cannot reach your own
  machine or your LAN. Exported PDFs still leave remote images out.

GitHub avatar downloads use the same HTTPS client and limits.

None of these carry a telemetry identifier, and Orbit adds no tracking data to
them.

## What Orbit stores locally

Orbit keeps its own settings and state under `~/.orbit-pi/`, and reads session
data that `pi` writes. This never leaves your machine except through the
provider calls above:

* workspace list, marks, and sort preferences;
* the remote sidebar cache (`remote-sessions.json`, owner-only on Unix): the
  SSH account, session ID, remote file and folder paths, last activity time and
  title for up to 300 sessions per account. An unnamed session's title can
  contain the first 80 characters of a prompt. No separate message previews,
  transcripts or passwords are cached. Removing or disabling a host drops
  rows outside the remaining enabled folders on that account;
* for opt-in supervised SSH sessions, `remote-runs.json` (owner-only on Unix)
  maps the SSH account, workspace, project trust choice and remote session
  file and ID to a supervisor run ID. It stores no commands, messages,
  queue contents, answers or passwords. Confirmed exit or removal of the
  last enabled host covering that folder clears the mapping;
* explicit workspace project-trust decisions (`project-trust.json`), including
  canonical local folders and remote account+directory identities;
* while the sandbox is on, the names of sites its commands connect to pass
  through a small proxy on this Mac, which asks you about new ones. It keeps no
  record and sends nothing to Orbit;
* the sites and folders you always allow sandboxed commands to reach
  (`sandbox-allow.json`, readable only by you), until you remove them in
  Settings → Permissions;
* theme, appearance, and interface preferences, including your favorite
  and recently used models;
* window, terminal, and layout state;
* session-retention policy;
* the live event log of each delegated subagent (`subagent-logs/`, readable
  only by you), so its tab can show what it did; logs older than a week are
  removed when the next delegation starts.

There is no `analytics.json`, no pseudonymous identifier, and no queue of
events.

## Privacy controls

**Cross-device turn notifications are not implemented yet.** The planned design
([`docs/plans/remote-turn-notifications.md`](docs/plans/remote-turn-notifications.md),
INTENT D29) is an opt-in relay that would send a fixed, tiny envelope — an event
kind, a timestamp, a random id and an opaque deep link — with the session title
and host name as separate per-device opt-ins, and no transcript content in any
configuration. Nothing is sent until the user enables the feature and confirms a
paired device on this Mac; turning it off revokes every paired device. When it
ships, this file gains an *Other devices* bullet under **What leaves your
machine** naming the relay metadata (device ids, push tokens, timing, envelope
size, source IP), its ten-minute retention, and the self-hosted endpoint
control.

**Settings → Privacy** holds the session-retention control. It lets you
archive or delete old `pi` sessions on a schedule you choose, entirely on your
machine. Orbit never uploads anything from that store.

## Source of truth

The absence of telemetry is enforced structurally: there is no
`crates/orbit-analytics` crate and no `crate::analytics` module. If a
telemetry path is ever reconsidered, this document must change first.
