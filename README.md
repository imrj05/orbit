# Orbit PI

[![CI](https://github.com/imrj05/orbit-pi/actions/workflows/ci.yml/badge.svg)](https://github.com/imrj05/orbit-pi/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-1.100.1-orange.svg)](https://rustup.rs/)

![Orbit's banner: the headline "A native workbench for the pi coding agent", the tagline "Chat, review, and commit in one window — the same sessions as the terminal", and macOS, Windows, and Linux listed, beside a screenshot of an Orbit session with its projects sidebar, the agent's summary of a fix, a Changed 1 file card, and the composer set to Build with Claude Opus 5.5.](marketing/public/app-preview.webp)

**Orbit Pi** is a native desktop workbench for the [pi coding agent](https://github.com/earendil-works/pi) — a chat-style GUI rendered entirely in Rust on GPUI, the GPU-accelerated UI framework Zed is built on. It speaks the pi CLI's RPC protocol directly over stdio: no browser, no webview, no Node.

Sessions you create in Orbit and in the terminal are the same sessions (`~/.pi/agent/sessions/`), managed by pi's own session manager.

## Demo

One real task in Orbit, from prompt to commit message. The agent's run plays at
1.5× speed, and the wait for the commit message is shortened. Select it to open the full-size video.

[![A silent recording of Orbit: a task is typed and sent, pi runs commands, adds a failing test and fixes a coupon bug, the diff opens beside the conversation, and the Git page generates a commit message.](marketing/public/demo/orbit-demo-captioned.webp)](marketing/public/demo/orbit-demo-captioned.mp4)

## Screenshots

A live session — streaming transcript, tool rows, and the composer:

![A completed Orbit session: the agent's summary of a rounded-corner fix and a Changed 1 file card with its line counts, above the composer, with the projects sidebar on the left.](marketing/public/screens/session.png)

Usage opens with a trend and a cost breakdown by model, provider or workspace.
The dashed line on cost bars shows average spend per bucket. The session table
shows cost alongside tokens. Choose **Advanced** for more metrics, comparisons
and chart styles. Below the records, point at any summary sparkline to read
that bucket across the whole row. Usage over time draws bars (or an
area), a **Model spotlight** card reads your top model on its own, and Breakdown ranks models,
workspaces, providers and tools as tiles with their change against the previous period.
Models share vivid, distinct colors across breakdown bars, table swatches, the spotlight
and highlighted timelines, with readable dark/light variants. Colors stay consistent when sorting or filtering (twelve color
slots; catalog additions/removals can reassign them):

![Orbit's Usage page with a tokens-per-day chart and a cost breakdown by model, above token, request, cache, and response-time totals and the session table.](marketing/public/screens/usage.png)

| New task | Review |
| --- | --- |
| ![Orbit's new-task page with project, branch, and machine pickers above the prompt, and the workflow mode, model, and thinking level below it.](marketing/public/screens/new-task.png) | ![The Orbit Review panel open beside a session, showing a selected file's diff on the left and the changed-file tree on the right.](marketing/public/screens/review.png) |
| **Git** | **Providers & models** |
| ![Orbit's Git page with a commit box and the changed files on the left, and the selected file's diff on the right.](marketing/public/screens/git.png) | ![Orbit's Providers & models page with the default model, the connected providers, and a checklist of Anthropic models with context sizes.](marketing/public/screens/models.png) |
| **Plugins** | **Skills** |
| ![Orbit's Plugins page listing installed pi packages with update and remove actions.](marketing/public/screens/plugins.png) | ![Orbit's Skills page listing project and global skills with the selected skill's SKILL.md rendered on the right.](marketing/public/screens/skills.png) |
| **MCP** | **Appearance** |
| ![Orbit's MCP page listing five connected servers with their URLs, tool counts, and enable, reconnect, edit, and delete controls.](marketing/public/screens/mcp.png) | ![Orbit's Appearance settings with light, dark, and system modes, theme and accent pickers, and background images.](marketing/public/screens/appearance.png) |
| **General** | **Agent** |
| ![Orbit's General settings showing the connected pi agent, the local session store, the workspace, updates, and notification toggles.](marketing/public/screens/general.png) | ![Orbit's Agent settings with steering and follow-up delivery, auto-compaction, auto-retry, and session titles.](marketing/public/screens/agent.png) |

## Features

**Chat and transcript**

- **New session** (⌘N) opens the composer immediately. Type while pi starts; Send becomes available when pi confirms the new session.

- Command disclosures and contextual controls animate without moving log text, and content you open in the chat fades in with its arrow. Reduce Motion switches directly to the final state.

- **Shell commands** share a panel. Expand a purpose row to see the command and its output. Orbit uses the agent’s description when available, otherwise a local summary or the command itself. Hover or Tab to switch between formatted and raw output or copy the original text.

- [Computer use on macOS](docs/computer-use.md) is bundled with Orbit and off by default: enable it in **Settings → Permissions → Computer use**, grant the macOS permissions it needs, then choose **+ → Start a computer-use task…** in a local chat to review a window, inspect or press a labeled button, or save a short silent recording. You choose the target each time. An opt-in **App control** switch in the same place lets the agent screenshot, click, type, press keys, scroll, drag and use menus in an app you approve for the chat (browsers view-only, terminals click-only), in the background, while a live band above the composer shows the agent's window and names what it is doing, with Enlarge, Open app and Stop. The agent's own pointer shows where it acts, there and over the real window, and never moves your mouse. If the switch is off when the agent needs an app, a card in the chat turns it on. Two more opt-in switches add **full-screen control** (the agent uses your real mouse and keyboard on the whole display, with an always-visible badge, Stop, Esc Esc and pause when you move the mouse) and **clipboard** text access; only one chat can hold an app or the screen at a time. **Active grants** on the same page lists what every chat holds, with Revoke and Stop all, and switching a capability off ends its grants in every chat.

- Chat-style agent sessions — composer with model selection, thinking effort, follow-up queueing, mid-run steering, cancel, and streaming replies
- Send expands when a draft is ready. Its paper plane folds into a Stop square during a run and back when the run ends. Reduce Motion makes both changes instant.
- Live counters roll each changing digit into place. Live token rates, slider values and chart hover values update instantly. Reduce Motion makes all updates instant.
- Tooltips and update-notice actions use subtle transitions that respect Reduce Motion.
- **Pages and Settings sections arrive instead of appearing.** Files, Git, Usage, Worktrees, an expanded terminal and each Settings section fade their content in over the card's own canvas; the card and the Settings nav never move, and Reduce Motion paints the page at once.
- **One workspace card.** The chat, pages, terminal and docks share a single rounded card beside a flat, borderless sidebar; opening a panel moves a divider inside the card, never its outline.
- **Works in a narrow window.** Down to 720px, side panels and the sidebar open over the conversation instead of squeezing it, and return to their places when you widen the window.
- **A calm sidebar.** 32px rows on one text edge, plain project icons, **New session** first, and the sort and view menu on the **Projects** row.
- **Panels that slide instead of snapping.** Opening or closing the sessions sidebar, Review, Subagents, the Explorer or session details eases that panel's own width, and the bottom terminal its own height, with the chat taking the space back on the same curve. A panel can be caught mid-slide and reversed — it resumes from the width on screen rather than jumping — and a closed dock leaves the tree entirely. Reduce Motion takes the end state on the frame it changes.
- **Subagents beside the chat** — open a delegated child from its card into the **Subagents** dock, its own right panel apart from Review, and watch its transcript stream live: what it reads, runs and thinks, and its answer, drawn like the main chat. One entry per subagent shows its state (running, done, failed) and elapsed time, same-named agents are numbered, a top-bar chip brings the dock back, entries follow their session, and a dock you hid stays hidden when you come back
- Transcript text selection like Pi's TUI: drag across messages, double-click a word (paths, `snake_case` and `kebab-case` select whole), triple-click a wrapped line, and drag after either to extend by words or lines
- A send is in flight from the keystroke: pressing Enter flips the composer to Stop and starts the live “Working for…” row at the send, instead of waiting for pi’s first streamed token. A second Enter queues a follow-up rather than racing a second prompt, and a prompt pi rejects unwinds that state
- **Enter behavior** — Settings → Agent → Behavior picks what Enter does: queue a follow-up (default) or steer the running task. Alt/Option+Enter uses the other mode, and ⌘⇧Enter / Ctrl+Shift+Enter always steers; the composer shows platform-aware keycap hints during a run
- **Suggested next message** — after a run, the empty composer can show a likely next message in grey. Press Tab to write it in, then edit or send it; typing hides it and Esc dismisses it. Off by default (Settings → Agent → Follow-up suggestions), because each suggestion is an extra model request
- **Mac text keys** — on macOS, ⌃A / ⌃E, ⌃B / ⌃F and ⌃P / ⌃N move the caret in every text field as they do in native fields and shells. Windows and Linux add Ctrl+E (end of line); there the other keys are Orbit shortcuts
- **Spelling marks in the composer** — misspelled words get a wavy underline once you pause typing, the way a native text view marks them, and right-clicking one offers the checker's suggestions plus **Learn spelling** (Settings → Agent → Check spelling turns it off). The checker skips what is not prose: fenced and inline code, paths, identifiers, commands and `@`-mentions, so a prompt is only marked where it reads as English. No auto-correction, and no grammar checking — a prompt is mostly imperatives and code, which Apple's grammar checker flags even when it is right. macOS only
- Compact hints immediately left of the context-window indicator show both sending modes while the agent is working. Steering takes effect after the current response and tools finish; idle Enter sends normally, and Shift+Enter inserts a new line
- **Questions** — when the agent needs a decision, its options open above the composer: pick one or several, type your own answer, and go back before you submit. It works in every mode and on remote machines with nothing to install, and gives way to a question extension you already use
- **Composer cards** stack above the input, with permission requests and questions closest to it. Queued follow-ups also appear at the end of the transcript until pi takes them. **Clear queue** removes all pending follow-ups and steering messages. Steering stays in the composer.
- **Edit queued messages, send one now, or remove one** — the queue bar above the composer gives every pending steer and follow-up its own **Edit** (inline field, ⏎ saves, Esc cancels) and **Send now**, which moves that message to the front of the steering lane so pi delivers it before the next model call. If the queue may contain images, Orbit leaves it untouched: pi returns queued text but not the attachments needed to rebuild it.
- **Workflow modes** — scope a session to **Plan**, **Build**, or **Ask**: Plan and Ask are read-only (write tools disabled, bash gated), so you can explore and plan before switching to Build
- **Each model keeps its thinking level** — switching back to a model restores the level you last used on it, and a model can be taken off the picker's **Recents**
- **Fast mode for OpenAI** — a **Fast** switch before the model name asks OpenAI for quicker replies, for ChatGPT sign-in and API keys. Its label names the extra cost (2× or 2.5×). Off by default, set per session, and not passed to subagents; SSH sessions do not have it
- GPU-rendered transcript — virtualized so cost is independent of message count, with stick-to-latest streaming and coalesced commits
- GFM markdown and syntax-highlighted code; highlighting is paint-only so streaming code blocks never reflow. Markdown images (issue and PR bodies, agent replies) load inline over HTTPS at their own size, scaled to the column; an image that cannot load shows its alt text and an **Open** action for the browser
- **GitHub bodies as GitHub shows them** — pull requests, issues, comments and reviews keep their inline badges, folding `<details>`, quotes, tables and diagrams, with no webview
- **Wide transcript tables** wrap to fit the chat; past their minimum column width they pan sideways with Shift+wheel; a plain wheel scrolls the conversation
- **Mermaid flowcharts drawn natively** — a `flowchart`/`graph` fence paints as a real diagram
  (GPUI paths and text, no webview), `subgraph` groups included, with the copyable source one
  click away; every other Mermaid diagram type keeps the honest source block instead of a fake
  preview
- In-transcript find (⌘F) and a full-window image lightbox
- **Usage in the menu bar (macOS)** — the menu-bar icon shows the headline quota (`62%`); click it for a two-tab panel — an Overview of spend, a seven-day chart, every provider's tightest limit and spend by provider, and a Providers tab where each provider's session limit sits on an animated dial and its weekly/monthly limits on segmented bars marked with today's norm, reset countdowns and balances, today's and this week's spend with a seven-day bar strip, and a pace line where the provider states the window's length ("Runs out in 1h 40m at this pace") — over any app and with the main window closed. Right-click keeps Show Orbit / New task / Quit. **Usage alerts** notify you when a limit passes your threshold (75–95 %) and when it runs out, once per limit per reset (Settings → General → Usage)
- The session title bar shows the local project logo beside the folder name, trimming transparent padding when available.
- **Session details side panel** — the top bar's `ⓘ` chip opens an inspector in the right dock — rename (or generate a title), the machine, folder, branch and access mode, the instruction files in force, the enabled MCP servers and their state, the branch's pull request (size, checks, review and merge readiness, with Create PR when there is none), model and thinking level, context usage, activity (prompts sent, replies received, tool calls and failures), session token and cost totals, working-tree changes with Review / Commit, and the copyable session id and file shown in full — beside the chat, at the chat's own text size and a width you can drag, sharing the dock with Review and the Explorer
- **Shell commands** — type `!command` to run it in the session's folder; output streams above the message box and joins the conversation. `!!command` keeps it from the model. Escape or Stop ends it
- **Session tree** — the command palette shows every branch of a session and continues from the message you pick. It also opens the parent session and starts a new task linked to this one
- **Next model / next thinking level** — ⌘⇧I and ⌘⇧L (Ctrl on Windows and Linux)
- **Whole session as HTML** — exports every branch with thinking, tool output, images and the system prompt, after a notice listing what the page contains. For local sessions only
- Save any settled response as Markdown from its footer, or export the **visible transcript** from the command palette. Both use a native save dialog and refuse to overwrite files. Exports omit thinking, tool output, and image data; the visible transcript may omit earlier history after compaction
- **Compressed image attachments** — images you attach or paste are downscaled and re-encoded at ingest (1400 px longest edge, 512 KiB base64, JPEG; transparency keeps lossless WebP), so a large screenshot no longer bloats the prompt or the session history; the status line reports the before/after size
- **An attachment tray for images, files, and long pastes** — every queued item is one chip above the input showing what it is (image thumbnail or file-type badge), its name, its size or line count, and its own remove button; two or more chips add a count header with **Clear**. Dropping or picking a non-image file, or pasting one copied in macOS Finder or Windows Explorer, queues it as a file chip instead of splicing a path into the sentence, and on send it folds into the prompt as an `@path` mention the agent opens with its tools. The sent message shows those files as the same chips under the bubble (the path stays selectable), so a reloaded session looks like the live send. Pasting an image file copied in Finder or Windows Explorer attaches its contents rather than its file icon. On Linux, file URI lists exposed as clipboard text are supported; file-only clipboard offers are not yet supported. The **+** menu picks several images or files at once. All three kinds share one eight-item budget
- **Click a file in chat to open it in Orbit** — project files the agent names in inline code or a link, the paths in its tool rows and the changed-files card open in Orbit's file viewer. A short name such as `usage/view.rs` works when only one file matches.
- **Open or save local artifacts from chat** — right-click a path in a local session's main transcript to open it, reveal it in your file manager, copy its path, or save a copy of the file
- **Quote a passage into your next message** — select text in the transcript, then right-click it (or press Shift+F10) and pick **Quote in Composer**: the passage lands above the input as a quote with an optional one-line comment, and sending puts each quote (oldest first) and its comment ahead of what you typed. The quote is the text you saw, not its Markdown source, and the sent message shows it as a quote above your bubble. Up to eight quotes per message; they stay with the session's draft
- Tool activity — bash, edit, read, and thinking rows drawn natively, expanding into Arguments/Output cards with per-section copy

**Sessions**

- Grouped by project, persistent, reopenable, and cross-workspace — or listed **By date** (Pinned, Today, Yesterday, This week, This month, Older) from the sidebar view menu
- **Agent on a VPS over SSH** (*Experimental*, tagged so in Settings and the Work in picker) — add a server in Settings → Remote hosts (SSH host or `~/.ssh/config` alias, optional user and port, remote directory, and a read-only **Test connection** that checks SSH, pi’s RPC and trust flags, Git, directory permissions and free space), then pick it in the new-task page's **Work in** picker (its **Remote** section; **Add remote host…** there opens the same form) and pi runs there — or use **Add this project to a server…** to clone the current project there with the server's own git and copy its `.env` files, its RPC carried over ssh's stdio. The access guard runs on the host. Tries SSH keys first and asks for the password in a masked dialog when the server wants one (kept in memory only; macOS, Linux and Windows). On Windows the native askpass is Orbit re-entered by ssh, so no helper script is written. A new host's SHA256 fingerprint is shown for approval, and Cancel leaves `known_hosts` unchanged. Needs `pi` on the host's login PATH
- **Remote session history** — see cached titles after a restart, even while a host is offline. The sidebar shows the last SSH refresh time in milliseconds or why the list is unavailable. Refresh to retry; reopening a session still requires the host.
- **Remote Explorer and `@` mentions** — browse files in the SSH session’s folder and open read-only previews. Type `@` to search the same host index. It refreshes after turns and branch switches; use **Explorer → … → Refresh** after external changes.
- **Remote Review** — open Review (⌘⇧R) to inspect staged and unstaged changes on the host, including untracked files. Refresh reloads the repository over SSH without staging or writing files.
- **Remote terminal** — click the host name below the composer or run **Open Remote Terminal** from the command palette. The SSH tab starts in the session folder and keeps its host label. **+** still opens a local shell.
- **Durable remote agent (experimental)** — opt in with `ORBIT_SUPERVISED_REMOTE=1` and `ORBIT_SUPERVISOR_BINARY` pointing at a matching `orbit-supervisor` binary. If SSH drops, Orbit tries to reconnect up to four times. Choose **Cancel** or press Esc to stop retrying without stopping pi. After restarting Orbit, reopen the session in the sidebar to recover its conversation, live turn, queue and pending decisions. Direct SSH remains the default; the helper isn’t bundled yet.
- On macOS and Linux, remote sessions and helper commands can reuse the same key-authenticated SSH connection. Orbit keeps it open for 60 seconds after the last channel closes. Password prompts and interactive sign-in use the existing SSH flow.
- SSH sessions use the same sidebar rows as local sessions. In **By project**, a linked server’s sessions sort inside that project; unlinked servers keep their own groups. **One list**, **Recent**, and **By date** sort local and SSH sessions together.
- **Needs you** at the bottom of the sidebar, above the footer, gathers sessions waiting on an approval or question, failed or finished runs you haven't read, and running sessions across every project, each with a count. Click a queue to list just those sessions; click it again or press Esc for the full list. **Show Next Attention Queue** in the command palette does the same from the keyboard
- The sidebar footer shows **today's spend** from pi's own request records (`Today $7.71 · 26.4M`); click it for Usage. It reads only the session files written today; the full usage index still waits for Usage to open. When pi is offline it shows the connection status instead
- Search sidebar sessions with **⌘⇧F** (**Ctrl+Shift+F**); the empty input also shows the command palette shortcut **⌘P** (**Ctrl+P**)
- Session titles lead, with optional prompt previews more prominent than idle ages and branches. Header icons brighten when their panels open.
- Session rows keep titles, prompt previews, age/status, and branches; the open session's row adds `↑n`/`↓n` against upstream, and every row's hover card carries the folder, branch, divergence and provider/model marks. Tinted project marks, semantic status badges, a monochrome branch glyph, one title weight, and a neutral selection fill with a distinct focus outline make the list easier to scan; flat and date lists name each row's workspace and branch, a grouped row adds that line only when its folder differs from the header's, and the section label shows how many sessions it lists
- Session hover and keyboard preview cards use viewport-bounded, scrollable layouts with aligned metadata columns; full paths, branches and all provider/model labels wrap without truncation. A short pointer handoff grace keeps the card open while moving from its row to scroll the details
- **Show first message** in the sidebar view menu toggles prompt previews in grouped and flat lists; off by default and remembered across restarts, without hiding other session metadata
- Orbit-owned project list: **New project** (on the sidebar's **Projects** row, beside the view menu, and in the command palette) adds a folder to the sidebar without starting a task, **Rename…** gives a project a sidebar name without renaming its folder, **Delete project** drops the row without touching pi's sessions, and **Delete project & files** asks once (naming the folder) and then trashes it — refused for a filesystem root, the home folder, a folder holding another project, or a folder a live task is still using
- Sort projects by last activity, recently added, name, or session count
- Reorder projects by dragging a project header onto another one, with **⌥↑** / **⌥↓** from the keyboard cursor, or **Move up** / **Move down** in the header's ⋯ menu — the move edits the displayed order and switches the sort to manual so it stays put. Session rows rearrange the same way inside their own project (drag, **⌥↑** / **⌥↓**, or the row menu), with a newly created task still appearing at the top of its group
- Rename, pin, clone, branch from an earlier message, or delete sessions (including the open one, once its run has stopped), and copy a session id; pinned sessions sort first — right-click a row for its actions
- **Rename Session** and the project sidebar’s **Rename…** use the same focused name dialog. Rename Session is available from the palette, session row menu, and session details. The sidebar opens the dialog immediately; saving a changed title loads the target if needed. Generate title applies a title immediately for a supported, loaded session.
- **Delete Session** uses the centered confirmation card and shows the full title, session file path, and workspace path if known. Scroll long details with the wheel or Page Up / Page Down; Cancel is focused first.
- Address sessions by position — **⌘1…⌘9** (**Ctrl+1…9**) opens the Nth visible session; hold ⌘ (Ctrl on Windows/Linux) to reveal its shortcut in the sidebar. **Ctrl+Tab / Ctrl+Shift+Tab** cycle them
- Sessions written by the CLI or another window refresh the sidebar live
- Choose **Continue** under **Settings → Runtime → Parked processes** to return to a running or idle chat.
- Execution status for sessions observed during this app launch — Running, Waiting for approval/input, Retrying, Compacting, Completed, Failed, Stopped, Disconnected, or Idle. Open and background sessions use the same real pi events; outcomes remain after reading and switching. Historical or externally written sessions get no guessed status
- A turn that ends while you are elsewhere leaves a separate unread mark on its row (a green eye plus "Needs review", or a red cross with a corner dot when it failed) until you open it in the foreground. Reading spends the mark and leaves the Completed/Failed state behind; a collapsed project shows only its header, which carries the most urgent state of the sessions it hides
- Native approvals and input dialogs stay pending when you switch sessions, and return with their answers intact when you reopen the session
- Background turn notifications on macOS, Windows and Linux — a desktop banner and alert sound when the window isn't frontmost, an in-app toast otherwise, and a heads-up when a run is waiting on an extension dialog

**Safeguards**

- **Explicit project trust** — unknown workspaces start with `--no-approve`: project settings, extensions, skills, and MCP servers stay off and MCP secrets are withheld. A native dialog remembers **Trust workspace** or **Continue untrusted** by canonical local folder or remote account+directory; **Trust workspace…** in the command palette revisits a denial. Delegated children inherit trust and MCP secrets only in that same canonical workspace
- Access modes — Supervised, Auto-accept edits, or Full access, chosen from the composer
- Enforced by a bundled pi extension that hooks `tool_call` and confirms mutating calls the mode does not auto-approve
- An inline bar above the composer offers **Allow once / Always allow this tool / Deny** (↑ ↓ ⏎ esc), with the allowlist recorded per mode
- **Permissions** — one row per tool family (commands, edits, reads, fetches, MCP, delegation, other) with `Inherit · Allow · Ask · Deny`, the resolved value shown beside it, and pattern rules beneath (`rm *` → Deny). Switch the scope between every session, main sessions only, or one subagent. Full access is answered before the rules, so nothing asks and nothing is refused there, except what would leave the sandbox while that is on. "`bash` may run, but `rm` asks" needs no mode change; a subagent has no approval window, so its rules are what let a worker use a command at all
- **Sandbox** (macOS, off by default) — Settings → Permissions runs the agent's commands so that they can change only the project and temporary files. Orbit asks when one connects to a new site or needs another folder: allow it once, for the chat or always, and take it back in Settings. Local commits work; git hooks, git config, `.pi` and `.orbit` stay read-only. Everyday git, such as push and pull, does not ask; running anything else outside the sandbox always does, in Full access too. MCP servers, other extensions' tools and `!` commands are not covered, and commands can still read your files
- Without the sandbox, access modes and rules are a confirmation guard, not a boundary. Permission rules change when Orbit asks; they are not a shell parser, so a chained command is never auto-approved by an `allow` rule
- **Subagents** — the model can delegate a scoped task to a child `pi` process with its own context window and get back a short report plus its cost. Children inherit the session's access and workflow modes; a delegation the session mode cannot finish is refused before it spends anything. Cross-workspace children never inherit project trust or MCP secrets
- **Read-only workflow enforcement** — Plan and Ask use conservative per-command shell policies, reject mutating options and subcommands, and default-deny MCP, custom, and orchestration tools even under Full access. Invalid persisted mode state falls back to the session's own branch record instead of silently becoming Build
- **Network and updater bounds** — quota credentials go only to exact official HTTPS origins; clone URLs lose embedded credentials before remote use; avatar responses have HTTPS, timeout, redirect, and size limits. The updater uses an owner-only scratch root and extracts the same open artifact whose signature was verified

**Review and Git**

Settings → **Git Accounts** inspects local Git author settings, generic and host-scoped credential helpers, SSH agent fingerprints and conventional public-key file presence, remote hosts and the GitHub CLI version without managing credentials. Its **Identity for <project>** section sets a name and email for the current repository only (`git config --local`, shared by its worktrees), so a work repository can commit as a different person than your global identity; **Use global identity** removes the override. Git author identity is not authentication; a helper or loaded SSH key does not prove that a valid credential exists or that a remote accepts it. Remote access is not tested. The page does not run `gh auth status`, since it can contact hosts and refresh credentials, so GitHub CLI authentication remains unknown. An optional **Check for updates** action anonymously checks the latest stable GitHub CLI release and shows manual update commands; ordinary status refresh stays offline and Orbit does not run the update. Public-key file detection checks conventional names without opening their contents on Unix; it is unavailable on Windows. Environment-variable indicators reflect only Orbit’s process environment, which may differ from your terminal. Resolve authentication problems manually with your existing tools; credentials may be expired or lack permissions.

- Review side pane with selectable sources — **Last Turn** (exactly what one agent turn changed, from per-turn checkpoints), Uncommitted, Unstaged, Staged, Committed, and Branch; changes arriving during a refresh trigger a follow-up read
- Diff view controls: collapse or expand each file, wrap or pan long lines, unified or side-by-side rows, docked / full page / minimized, a changed-file count with previous / next arrows and the reader's place among the files, and full keyboard operation (Tab focus stops, arrows, `n` / `p` between files, `[` / `]` between hunks)
- **Review comments** — comment on a line or a range in Review (the gutter **+**, or `m`), then send every comment with one message. The agent replies beside the code, resolves what it fixed and can leave comments of its own
- Threads live in the pi session, so they survive restarts and follow rewind and fork; **Resolve** and **Reopen** cost no model call, `t` steps through open threads, and a comment whose code is gone is marked **Outdated**
- Git page in a folder that is not a repository yet: says so and offers **Initialize Git repository** (`git init`, your own default branch name); on a remote session it shows the host's own repository, branch, upstream, changes and last commit instead (read-only)
- Git opens with the sessions sidebar hidden. Graph highlights HEAD and the unified diff carries each change’s color through both line numbers in Orbit dark. You can show it without changing your chat layout. On wide windows, Changes keeps the commit editor and diff side by side even when the working tree is clean, with sync or publish actions below the empty diff. The unified diff shows old and new line numbers side by side. On wide GitHub tabs, use the title bar to create an issue or pull request or refresh workflow runs. On Changes, open **…** to choose the commit message model or include unstaged changes. When included, the checkbox stays visible below the files so you can turn it off.
- Git page for Changes / History / Graph / Stashes (an opened commit shows its files, author and committer, and — with `gh` — its pull request, who merged it, and its CI checks): staging, commit (⌘↵), stash push/pop/apply/drop, sync, push (including force-with-lease), pull, fetch, merge, and rebase, with recovery actions for rejected pushes and conflicts; the branch, Fetch, Pull, Push and Sync sit in the top bar (and in **…** on every tab), and on a wide window Changes is two cards — the commit box and the staged / changed file list beside a one-file diff with a Unified / Split switch, and History is a searchable commit list grouped by day beside the open commit, and Graph is a table of lanes, subject, author, date and hash; Stashes takes a named stash and shows each stash's files and diff beside the list; Issues and Pull requests sit as two cards, a compact list beside the open item
- The commit bar's **Generate** button has its own model picker — a searchable chip beside it — so commit messages can run on a different (or smaller, local) model than the chat session, with **Active session model** restoring the default
- The sidebar's Git button marks changed files and issues or pull requests opened since you last looked (with `gh`; Settings → Privacy turns the GitHub check off), and the Git page's tabs show those counts
- GitHub at a glance on the Git page: the repository's name, visibility and stars (star or unstar in one click) in the tab bar, and the current branch's pull request with its checks and review state on the branch row, or **Create PR** when it has none
- Pull request quick actions: **Ready for review** / **Back to draft**, **Auto-merge**, and **Update branch**; failing checks offer **Re-run failed** and **Fix with agent**, which starts a task with the failed jobs' logs
- Wide **History** views pair a 480px commit list with a 936px detail card: 22px author avatars, Today/Yesterday day headings, Author and Path filter menus, a 20px commit header with **Copy hash** and **Open on GitHub**, and 34px status-letter file rows.
- An **Agent** menu on issues and pull requests: work on an issue on a new linked branch (its PR then says `Closes #N`), fix it on the current branch, review or summarize a PR, or address its unresolved review comments
- **For me** filters (review requested, assigned, created, mentioning me), **Assign me**, and **Request review…**
- A pull request's changed files expand into an inline diff, with a comment button on each line that posts to GitHub
- **Auto-fix pull requests**: after a push Orbit offers to watch the branch's pull request, and has the chat's agent fix failed checks, review comments and merge conflicts and push. It pauses after three tries and never merges or force-pushes. Off until you turn it on for a pull request (with `gh`)
- An **Actions** tab with recent workflow runs (re-run failed, cancel), **Create release…** with generated notes, **Fork and push** when you can't push, **Copy GitHub link** from History and the file viewer, and review requests on the sidebar Git button
- The clone dialog lists your GitHub repositories as you type, and picking one fills in the URL and folder
- **Publish to GitHub** from the Git page's commit bar when a repository has commits but no remote: name it (prefilled from the folder), keep it private or make it public, and `gh repo create` adds it as `origin` and pushes the branch. **New pull request** pushes an unpublished branch first
- Wide issue views keep labels and assignees beside the discussion and the comment box at the bottom. **Fix here** uses the current branch; **Work on issue** starts a new one.
- Wide **Pull requests** views put **Conversation**, **Files** and **Checks** in tabs with real counts, open on failing checks first, and keep the merge box pinned below the scrolling conversation with the current block state and merge controls.
- Git page's Issues and Pull requests tabs through `gh`: browse and filter, file issues and PRs, comment, apply labels, close/reopen, review, merge, and check out a PR's branch — with repository templates and an AI **Generate** action that drafts a title and body from the branch, its commits, optional notes, and the repo's own template
- Git worktrees as first-class workspaces — a Worktrees page lists and creates worktrees (`repo/.wt/113` → `feature/issue-113`), opens them as the active workspace so the Explorer, terminal, Git page, Review, and agent all run there, and supports rename / move / lock / remove / prune / repair
- The status bar's **Work in** chip (in a repository) and the new-task page's folder chip both name where the task runs. In a session the chip lists only that place (the current checkout, or its worktree); on the new-task page it offers the **current checkout**, a **new worktree** (quick create), an **existing worktree** from a searchable flyout (**Existing worktrees ›**), or a **remote host** from Settings → Remote hosts, with **Choose folder…** for any other local directory outside a repository. Renaming, moving, locking and removing worktrees and repository cloning stay on the Worktrees page
- An optional per-repository setup script runs asynchronously with `ORBIT_ROOT_PATH` and `ORBIT_WORKTREE_PATH`

**Explorer and Files**

- **Quick Open File** (⌘O on macOS, Ctrl+O on Windows and Linux) searches workspace paths, including files inside collapsed folders. Use ↑/↓ to select, Enter to open, or Escape to return to the tree.
- **Folder depth** — focus the tree and press 1–9 to expand that many levels or 0 to collapse all folders. The Explorer menu offers depths 1–3 and expand/collapse all. Click the pinned parent path to jump back to that folder.

- Project panel (⌘⇧E, or its own folder button in the top bar) — a gitignore-aware workspace tree with indent guides, expand/collapse, filter, hidden-files toggle, devicons, `M/A/D/R/U` git badges, and keyboard navigation
- The tree is walked *and* built on a background executor, so opening a very large workspace — including a folder with tens of thousands of files in one directory — never blocks a frame; a workspace switch retires a walk still in flight and its result is never shown over the newer one
- File operations from the tree: new file, new folder, rename, and delete to Trash, plus open / reveal / copy path actions
- Files page with a tab strip and an editor for the active workspace: syntax-highlighted editable buffers, Markdown Edit/Preview, images, debounced autosave (and ⌘S) with dirty/saving state, and honest read-only guards for binary, oversized, truncated, and non-UTF-8 files

**Terminal**

- Integrated terminal (⌘J) — a real login shell in a resizable bottom panel, built on `alacritty_terminal` for PTY and VT/ANSI emulation and rendered natively by GPUI: scrollback, click-drag selection (⌘C/⌘V), bracketed paste, a blinking cursor, a per-theme ANSI palette, and restart; the shell follows the active workspace
- **Terminal tabs** — browser-style, with a rounded active tab and the others faded. ⌘T opens another shell in the current workspace, ⌘W closes the active one (the panel closes with its last tab), and ⌘⇧] / ⌘⇧[ (**Ctrl+Shift+] / Ctrl+Shift+[**) step between tabs
- The tab chords are scoped to the terminal, so Ctrl+Tab still reaches the shell. On Windows and Linux, where Ctrl+T and Ctrl+W belong to the shell, the tab chords are Ctrl+Shift+T / Ctrl+Shift+W
- A background tab keeps its PTY alive, so a build left running in one tab keeps running while you work in another, and switching sessions no longer kills the shells
- Each tab carries its login shell’s mark (zsh, bash, fish), with the shell name and start directory on hover

**Workbench**

- Usage, skills, plugins, models, providers, MCP, appearance, and agent/runtime settings, backed by pi's on-disk data; Settings uses the shared UI type and control scale and keeps navigation scrollable in short windows. Tab reaches the section list; arrow keys move focus and Enter opens a section.
- **MCP** — manage pi's MCP servers (global and per project) in Settings → MCP: add / edit / validate, a `${NAME}` secret store, live status and tool lists from `pi mcp list --json`, and applying changes by respawning pi with the session preserved
- Providers — pi's live catalog plus custom endpoints (`models.json`), with API-key or OAuth sign-in and usage meters; connected and unconnected providers are rows on two grouped boards, and clicking a row opens its actions and its models as click-to-select chips (selected = offered by the composer's picker, context window where pi reports one, Hide all / Show all beside the count, and a per-provider **Search models…** field for model ids and names); the row's **Models**/**Configure** dialog edits the ids, endpoint and key without repeating the list. **Accounts** keeps more than one login per provider, custom ones included: each extra account is its own provider row (`ChatGPT (Codex) · Work`) with its own sign-in, and every account is usable in every session at once from the model picker. The picker labels your **Default** model and the one pi recommends for each provider, and the thinking picker labels the level new sessions start on and the one the model's maker advises
- Plugins — install pi packages from npm, git, or a local path, global or per project; update, remove, reinstall, or toggle packages (including standalone local extension files), then use Restart pi to apply the change
- Models — read from pi's own runtime, with a **default session model** and thinking level (Settings → Agent) applied to every new session; the choice lives in Orbit's own store and leaves pi's global settings alone
- **Auto session titles** — a bundled pi extension names any session that has no title yet from its first exchange, with a model picker and an on/off toggle in Settings → Agent
- **Report a bug** — Settings → Report a bug takes an issue type (bug / feature / other) and the bug context, then **Generate draft** writes the title and description with the active session model or a separately selected model
- It files the issue against the project with your build details attached (Orbit version, app ID, OS and architecture, install kind, pi CLI, and `gh` account): through the `gh` CLI when it is signed in, or as a prefilled GitHub new-issue page otherwise
- Screenshots attach too. They upload with `gh issue create --attach` when permitted; otherwise, if the CLI cannot upload them before creating an issue, the web form and saved screenshot folder open so you can drag them in
- **Privacy** — Settings → Privacy archives or deletes idle `pi` sessions on a schedule you choose. Nothing is uploaded
- **Star from About** — with the GitHub CLI signed in, Settings → About stars Orbit's repository in one click. A filled star means Starred, and removing it requires confirmation. Without a signed-in GitHub CLI, the Star button opens the repository in the browser
- Appearance — **Light / Dark / System** as a segmented control, one design system whose fourteen palettes (the Orbit family including the neutral **Orbit Carbon**, Flexoki, Onyx and the near-black, lime-accented **Operational** pair) are picked from compact **Dark theme** and **Light theme** dropdowns (each option previewed by a small swatch in your accent) with one remembered choice each, an **Accent color** dropdown with colour dots, **built-in backgrounds** (gradients, a nature photo, anime-style illustrations and Hokusai / Hiroshige woodblock prints, one click each), **your backgrounds** (the pictures in your own `~/.orbit-pi/wallpapers/library/` folder, listed beside them and never bundled or uploaded), a customizable background (hero or full-window, with artwork effects, effect-intensity and pixel-size controls, and translucent surfaces), bundled interface fonts (including Onest), code fonts, sizes, spacing density, and **interface language** (English, 简体中文, 日本語, 한국어, Español, Français, Deutsch, Português do Brasil, Русский, Italiano, or the system language)
- The workbench uses softly rounded shared controls and cards, with frosted floating surfaces where supported and opaque fallbacks for accessibility and platform preferences.
- **Screen readers** — controls, dialogs and messages carry names, roles and states, and run status and notifications are announced.
- **Desktop background** — a frosted-glass window: the system blurs your desktop behind Orbit (macOS vibrancy, Windows Acrylic) with contrast-floored translucent panes on top; dark palettes only
- **Time format** in Settings → Appearance puts every time in Orbit on a 12-hour or 24-hour clock, or follows your computer.
- **Dithered Hero** in Settings → Appearance → Background applies a fine dither and a bottom fade to your chosen image on the new-task screen. **Bottom fade** also works with Full window wallpapers.
- Wallpaper artwork effects come alive: with **Dither**, **Halftone**, **ASCII** or **Scanlines** on, the new-task page's drifting field, monogram and sweeping light move over the picture in that effect's own style (flowing grain, breathing dots, changing glyphs, lines that swell and thin) on the new-task page. The field is kept light: 10 frames a second, still behind chats and pages, paused while Orbit is in the background, and frozen under Reduce Motion
- In dark palettes on macOS, floating surfaces (menus, pickers, popovers, tooltips, notifications, modals) are frosted glass over the workbench even with no wallpaper; Reduce Transparency or Increase Contrast restores solid cards
- With a full-window wallpaper, every page (Git, Usage, Files, Worktrees, the expanded terminal) and the Review / Explorer / session-details docks are frosted glass cards over the picture, with sticky diff headers frosting the code beneath them
- Tool-call, thought and delegation cards, code blocks and Mermaid diagrams in answers, and the Review / Explorer / session-details docks share one **inspector glass** material: frosted over a wallpaper, and in dark palettes over the bare workbench too, with a contrast-floored tint, no outline, a recessed code well and a quiet lift on an open tool or delegation card (light palettes, Reduce Transparency and Increase Contrast keep opaque cards)
- Sidebar dates stand out from session counts. Expanded thoughts and tool cards have stronger headings than folded rows. Without wallpaper, completed replies use softer body text in dark themes, and expanded activity summaries and file read ranges stand out more clearly.
- Selected sidebar rows keep their highlight with reduced motion. Disabled skill names and oversized file paths remain readable.
- Settings and the command palette share shortcut keycaps. Settings uses compact notices for credential changes.
- Text fields, the file editor and terminal use theme selection colors. Selected editor tokens keep their syntax color when it remains readable.
- Dividers adapt to their surface, with opaque edges retained in Orbit Contrast without wallpaper. Selected rows use an OKLCH lightness midpoint between hover and press. On opaque dark surfaces, the open session is a step brighter and the composer has a stronger border. Custom accents keep their base color, and menus and dialogs use soft, two-layer shadows.
- System follows OS appearance changes live; new installations use System with the neutral **Orbit** and **Orbit Light** themes, while existing theme choices are preserved. A palette changes colour, never geometry
- With no wallpaper set, the new-task page is plain: the card's own fill, with no dot field or monogram and nothing animating
- No telemetry: no analytics client, no identifier, and no queue (see [PRIVACY.md](PRIVACY.md))

**Native**

- Editable shortcuts — Settings → Shortcuts lists every command; add, replace, remove or reset its keys, and search by name or by pressing keys. Changes apply at once and are kept in `~/.orbit-pi/keybindings.json`
- A command palette (⌘P / ⌘K) and a registry-driven shortcut layer: the keymap, palette chips, menu bar and Settings → Shortcuts all read from one command table, with Tab focus traversal, context-aware keys (review tree, pickers, dialogs), custom macOS window chrome, native dialogs, and reduce-motion
- Zed-derived, Orbit-adapted design tokens in `theme/tokens.rs` for spacing, type, controls, elevation and motion. Dynamic spacing follows UI font size and Spacing Density; other tokens use their own resolvers and preferences. Settings, usage, the sidebar, transcript chrome, pickers, modals, the Explorer, Git and terminal use the shared vocabulary.
- **Open in** — open the workspace in a detected editor or terminal right from the header, with each app's real icon
- macOS window handling — closing the window keeps the session, its pi process, and any running stream alive; clicking the Dock icon reopens that same session, and a run that settles with no window open still posts its notification. The window's frame, display, maximized state, and native fullscreen state are restored on the next open; leaving fullscreen returns to the remembered ordinary frame
- A first-run dependency check for `pi`, `node`, and `git` that reports anything missing with its install command
- Signed releases: macOS `.dmg` (signed + notarized, universal) and `.tar.gz`, Windows `.exe` / `.zip`, Linux `.deb` / `.tar.gz`, with signed in-app updates on every platform

- Workspace file watches start in the background. Orbit watches only the root
  for home directories and large trees. Use Refresh for nested file changes in
  those workspaces.

### Linux graphics

On Wayland, the compositor controls Orbit’s initial placement and window state,
including the gaps and borders defined by tiling window managers.

### Linux updates

Extract the release tarball into its own `orbit-pi` or `orbit-pi-*` directory and run `bin/orbit-pi` there. Do not merge it into a shared prefix such as `~/.local` or `/usr`. The in-app installer only replaces a dedicated directory with the known release layout and no extra files or symlinks; on unsupported layouts the updater is normally disabled, so update manually or through your package manager. `ORBIT_FORCE_UPDATER=1` enables checking without installation for development. Existing tarball layouts remain supported. Keep personal files outside the install directory. Linux updates retain the old directory as a hidden `.orbit-pi*.rollback-*` sibling; after checking the new version, you may remove that backup yourself. Release packaging changes must update the updater's layout validation before adding files.

## Structure

Source builds use Rust **1.100.1** (`rust-toolchain.toml`). Orbit pins GPUI core
and `gpui_platform` to **0.3.0**. The platform crate selects native font and
shader support on macOS and Wayland and X11 on Linux.

```
┌───────────────────────────────────────────┐
│  Orbit (Rust) — GPUI, Metal-rendered UI   │
│  crates/orbit-pi                          │
│  window, transcript, markdown, workbench  │
└──────────────┬────────────────────────────┘
               │ newline-delimited JSON RPC over stdio
┌──────────────▼────────────────────────────┐
│  pi CLI (child process, per open session) │
│  pi --mode rpc — sessions, models, tools  │
└──────────────┬────────────────────────────┘
               │
┌──────────────▼────────────────────────────┐
│  ~/.pi/agent/ — sessions, config, usage   │
│  (same data the pi CLI uses)              │
└───────────────────────────────────────────┘
```

Orbit spawns the `pi` CLI as a child process per open session and speaks its RPC protocol: JSON requests on stdin, JSON-line events on stdout (text/thinking deltas, tool calls, question dialogs, settle signals). Everything user-facing is painted by GPUI (Metal on macOS) — no DOM, no CSS, no browser engine. The agent runtime stays `pi` itself, so the model catalog, thinking levels, and persistence remain pi's own.

### Project layout

```
crates/orbit-pi/      The GPUI app — window, transcript, markdown, workbench
                      (src/ui/ is the component layer: one owner per element)
crates/orbit-rpc/     pi CLI RPC client (process lifecycle + JSONL protocol)
contrib/              Bundled pi extensions (access guard, auth/quota bridges)
scripts/make-dmg.sh   Build a signed .app + DMG (arm64 / universal)
scripts/make-prerelease.sh  Notarized, Gatekeeper-verified pre-release build
                      for testing on other Macs (needs NOTARY_PROFILE)
assets/icons/         App icon (logo-icon.png source, icon.icns, icon.png)
marketing/            Next.js landing page
PRODUCT.md            Product definition, capabilities, constraints
INTENT.md             Architecture decisions + phase plan
AGENTS.md             Conventions for agents and humans working on this repo
PRIVACY.md            What Orbit does and does not send
```

## Roadmap

The [Orbit GitHub project](https://github.com/users/imrj05/projects/3) tracks priorities
and progress. To contribute, read [CONTRIBUTING.md](CONTRIBUTING.md) and claim the
linked issue before starting. See [Features](#features) and the [changelog](CHANGELOG.md)
for shipped work.

### Next

| Issue | Area | Planned work |
| --- | --- | --- |
| [#145](https://github.com/imrj05/orbit-pi/issues/145) | Transcript | Show queued follow-ups inline until pi takes them (pending review). |
| [#148](https://github.com/imrj05/orbit-pi/issues/148) | Explorer | Find files by fuzzy path, expand folders to a chosen depth and keep the parent path visible while scrolling. |

### In review

These features are implemented and awaiting manual verification.

| Issue | Area | What to verify |
| --- | --- | --- |
| [#146](https://github.com/imrj05/orbit-pi/issues/146) | Composer | Check the warning shown before sending a chat whose images exceed the provider's limit. |
| [#150](https://github.com/imrj05/orbit-pi/issues/150) | Transcript | Check todo, plan and search cards in a live session. |
| [#151](https://github.com/imrj05/orbit-pi/issues/151) | Accessibility | Listen through the main screens with VoiceOver, Narrator and Orca. |
| [#152](https://github.com/imrj05/orbit-pi/issues/152) | Platform | Check banners, clicks and the alert sound on Windows and on Linux (GNOME and KDE). |
| [#236](https://github.com/imrj05/orbit-pi/issues/236) | Sessions | Verify conversation rewind and fork, Markdown export and SSH sessions on a real VPS. |
| [#237](https://github.com/imrj05/orbit-pi/issues/237) | Design system | Check shared UI components across every color palette. |
| [#238](https://github.com/imrj05/orbit-pi/issues/238) | Platform | Test worktree clone cancellation and the installer on Windows. |

### Backlog

| Issue | Area | Planned work |
| --- | --- | --- |
| [#7](https://github.com/imrj05/orbit-pi/issues/7) | Settings | Add a dedicated view for configuring and debugging pi extensions. |
| [#147](https://github.com/imrj05/orbit-pi/issues/147) | Sessions | Run two sessions side by side. |
| [#153](https://github.com/imrj05/orbit-pi/issues/153) | Transcript | Render Mermaid sequence, state, class and entity-relationship diagrams natively. |
| [#239](https://github.com/imrj05/orbit-pi/issues/239) | Transcript | Add a streaming text veil and limit display updates during streaming to 8.3 Hz. |
| [#241](https://github.com/imrj05/orbit-pi/issues/241) | Settings | Let users inspect individual subagent runs and their transcripts. |
| [#244](https://github.com/imrj05/orbit-pi/issues/244) | Review & Git | Browse remote GitHub commits and their graph. |
| [#245](https://github.com/imrj05/orbit-pi/issues/245) | Composer | Dictate prompts into the composer. |
| [#246](https://github.com/imrj05/orbit-pi/issues/246) | Remote | Send [turn notifications](docs/plans/remote-turn-notifications.md) to paired devices. |
| [#247](https://github.com/imrj05/orbit-pi/issues/247) | Platform | Run pi [directly in WSL](docs/plans/remote-targets.md) without an SSH server. |
| [#248](https://github.com/imrj05/orbit-pi/issues/248) | Remote | Edit and save files on the SSH host. |
| [#249](https://github.com/imrj05/orbit-pi/issues/249) | Remote | Support Git merge, rebase and guarded force-push over SSH. |
| [#250](https://github.com/imrj05/orbit-pi/issues/250) | Design system | Export theme tokens and fonts from Orbit’s design system. |

---

## Credits

Orbit leans on a lot of other people's work. The full license texts ship in
[NOTICE](NOTICE) and beside each asset in the repo.

**The agent**

- [pi](https://github.com/earendil-works/pi) by earendil-works. Orbit ships no
  agent of its own: the CLI is a separate program, installed separately, and the
  model catalog, thinking levels, tools, and session store are all pi's.

**Framework and libraries**

- [GPUI](https://github.com/zed-industries/zed) by Zed Industries (Apache-2.0):
  the GPU UI framework Orbit is built on, and where the spacing, type, elevation,
  and motion tokens in `theme/tokens.rs` come from.
- [Waku](https://github.com/egoist/waku) by egoist (MIT): the review diff, turn
  checkpoints, syntax highlighting, and localization patterns in
  `crates/orbit-pi` follow its approach.
- [alacritty_terminal](https://github.com/alacritty/alacritty) (Apache-2.0): the
  terminal's PTY, grid, and VT/ANSI parsing.
- [rust-i18n](https://github.com/longbridge/rust-i18n) (MIT): the lookup behind
  the app's ten locales.

**Icons**

- [Hugeicons Stroke Rounded](https://hugeicons.com/icons/stroke-rounded) and [Tabler Icons](https://tabler.io/icons) (MIT): [interface icons](crates/orbit-pi/assets/icons/LICENSE.md).
- [Bootstrap Icons](https://icons.getbootstrap.com) (MIT): the sidebar and side-panel toggles.
- [Simple Icons](https://simpleicons.org) (CC0-1.0): the zsh, bash, and fish
  marks on terminal tabs.
- [Nerd Fonts Symbols Only](https://github.com/ryanoasis/nerd-fonts/tree/master/patched-fonts/NerdFontsSymbolsOnly)
  (MIT, Ryan L McIntyre) and the [devicons](https://crates.io/crates/devicons)
  crate (Apache-2.0): the file-type glyphs in the Explorer, composer
  attachments, and tool rows.

**Fonts**

Every family in `crates/orbit-pi/assets/fonts/bundled/` ships under the SIL Open
Font License 1.1: Anonymous Pro, Atkinson Hyperlegible, Cascadia Code, Commit
Mono, DM Mono, DM Sans, Fira Code, Fixel Text, Geist, Geist Mono, IBM Plex Mono,
Inconsolata, Inter, Iosevka, JetBrains Mono, Manrope, Martian Mono, Noto Sans,
Noto Sans Mono, Onest, Roboto, Roboto Mono, Source Code Pro, Source Sans 3, and Space
Mono. IBM Plex Sans and Lilex come from Zed's font set, also OFL 1.1.

**Marketing site**

Built with [Next.js](https://nextjs.org), [React](https://react.dev),
[Tailwind CSS](https://tailwindcss.com), [Base UI](https://base-ui.com),
[HugeIcons for React](https://github.com/hugeicons/hugeicons-react), and
[shadcn/ui](https://ui.shadcn.com) patterns. Sora and Geist Mono are served
through `next/font`. The Apple mark in the download buttons follows
[gilbarbara/logos](https://github.com/gilbarbara/logos) (CC0), and the Tux mark
comes from [tandpfun/skill-icons](https://github.com/tandpfun/skill-icons) (MIT).

**People**

- Rajeshwar Kashyap ([@imrj05](https://github.com/imrj05)), maintainer
- Dumitru Moloșnic, for transcript scrolling and table fixes, per-workspace
  "Open in" preferences, and the configurable Enter behavior ([#11](https://github.com/imrj05/orbit-pi/pull/11),
  [#17](https://github.com/imrj05/orbit-pi/pull/17), [#33](https://github.com/imrj05/orbit-pi/pull/33))
- Bougie ([@bougieL](https://github.com/bougieL)), for reopening the window from
  the macOS Dock ([#63](https://github.com/imrj05/orbit-pi/pull/63))
- Everyone who filed an issue, opened a pull request, or sent a report through
  Settings → Report a bug

Something missing from this list is a bug. Open an issue and it gets fixed.

---

Setup, checks, and commit conventions live in [CONTRIBUTING.md](CONTRIBUTING.md). Orbit is licensed under [Apache-2.0](LICENSE); report vulnerabilities per [SECURITY.md](SECURITY.md). Data handling is documented in [PRIVACY.md](PRIVACY.md).
