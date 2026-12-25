# INTENT.md — Decisions, rationale, and plan

This file captures **why** Orbit was rebuilt as a native app and the decisions that shape it.
It is the source of truth for architecture choices; when AGENTS.md or README.md conflict with
a decision recorded here, this file wins. Update it when a decision changes (and say why).

**Maintenance contract:** every shipped feature updates the *Implementation status* below — and
adds or revises a `D#` decision when the architecture changed. A feature is not done until this
file describes it. `CHANGELOG.md` records what shipped; this file records why, and the
architecture that follows from it.

## Vision

Orbit is a **100% Rust, GPU-rendered desktop workbench for the pi coding agent** —
the same architecture as Waku, scoped to pi only — with **every current feature preserved**:

- no browser, no webview, no Node.js daemon anywhere in the app
- UI rendered by GPUI (the framework Zed is built on) on Metal
- the pi CLI (`pi --mode rpc`) as the only agent runtime, spoken to over stdio JSONL
- same sessions as the terminal (pi's session store: `PI_CODING_AGENT_SESSION_DIR`, else the
  agent directory — `PI_CODING_AGENT_DIR` or `~/.pi/agent` — plus `sessions/`), pi's own catalog, thinking levels, and persistence

## Decisions

### D1 — Transport: pi CLI RPC over stdio (replaces the Node daemon + SSE)
**Choice:** spawn `pi --mode rpc` as a child process per open session; JSONL commands on stdin,
JSONL events on stdout. Retire `agent/` (pi-coding-agent SDK daemon) and the SSE surface.

**Rationale (verified against the official RPC spec, `packages/coding-agent/docs/rpc.md`):**
- streaming text/thinking, tool calls, model catalog (`get_available_models`), thinking levels
  (`get_available_thinking_levels`), prompt-with-images, steer/abort/clear_queue, session ops
  (switch/new/fork/clone/rename/get_tree/get_entries), slash commands (`get_commands`)
- user interaction via the extension UI sub-protocol (`extension_ui_request`/`extension_ui_response`:
  `select`/`confirm`/`input`/`editor` dialogs) — covers question prompts and approval UI
- providers CRUD and scoped models are file-based (`~/.pi/…` config), readable/writable from Rust
- removes Node as a runtime, the bundled `pi-sse.mjs` sidecar, and localhost port management

**Residual risk:** per-tool *permission* requests in RPC mode are unverified (pi's permission
system is TUI/launch-flag territory; Waku sidesteps with `--approve`). **Resolved:** pi core has no
per-tool permission surface in RPC mode and no sandbox, but an extension's `tool_call` hook can
block/confirm and `ctx.ui.select` *does* surface over RPC as `extension_ui_request`. Orbit ships
`contrib/orbit-guard-extension/` for its Supervised / Auto-accept edits / Full access modes rather
than faking a pi-native mode. `--approve` is project trust (a separate concern). The Node daemon is
removed and is not a fallback.

### D2 — Mermaid diagrams
**Choice (revised):** a **native GPUI renderer for a Mermaid subset** — option (c) below — shipped
for `flowchart`/`graph` (TD/TB, BT, LR, RL; common node shapes; chained and labelled edges;
`subgraph` groups drawn as titled frames).
Everything outside the subset keeps the code-block fallback. Fences are still parsed as ordinary
code blocks, so the transcript's block model, copy path, and fold state are unchanged; the
renderer upgrades a fence to a diagram at paint time and offers the source behind a disclosure.
The original "code-block fallback only" choice and the two alternatives it weighed:
(a) graphviz DOT for flowchart/sequence and (b) a hidden native WKWebView used solely as a
**rasterizer** are both **rejected**: (b) reopens the no-webview rule for one feature, and (a)
trades a large dependency plus a translation step for diagrams whose source the agent already
wrote in Mermaid.
**Reason:** no good native Rust Mermaid exists, so the renderer is ours; a full custom renderer is
2–3 weeks and still won't cover gantt/pie — which is why the subset is explicit and the fallback is
the default for anything outside it. **Never present a diagram that isn't rendered:** a fence the
parser does not fully understand (another diagram type, an unparsable statement) falls back to the
copyable source rather than drawing a partial graph. Layout is
cached by source + interface font and needs no JS, no webview, and no network.
**Cost of the subset:** sequence, class, state, gantt, pie, ER, and journey are not drawn yet; each
is its own parser + layout in `src/mermaid/`.

### D3 — Rollout: full commit to GPUI (supersedes the original staged plan)
**Choice (revised):** the web stack (React/Vite/Tauri/Node daemon) was **removed from the repo** and the GPUI app is the only app. The original plan kept both apps alive until chat parity; that was superseded when the web stack was deleted at the user's direction.
**Consequence:** with no fallback UI, the GPUI app is the product, and the parity contract below was the build-forward backlog rather than a switch-over checklist. P3/P4 have since landed (see Implementation status); the deleted web app remains recoverable from git history if a reference implementation is ever needed.

### D4 — GPUI pinned to crates.io, not tracking main
**Choice (#219):** Pin `gpui` and `gpui_platform` to `=0.3.0` with defaults off.
The platform factory owns `font-kit`, `runtime_shaders`, `wayland` and `x11`.
Patch published core, Apple and Windows sources under `vendor/`; upgrade them
together, never from `git main`. `rust-toolchain.toml` pins Rust 1.100.1.
**Reason:** pre-1.0 API with frequent breaking changes; reproducibility for users and CI.
**Note:** `runtime_shaders` compiles Metal shaders at app start via the GPU driver, because this
machine lacks the Xcode MetalToolchain (`metal` CLI). For release builds, consider installing
the Metal toolchain and precompiling shaders (drop the feature) to shave startup time.

### D5 — Platform: macOS first-class, Windows/Linux shipped best-effort
**Choice (revised):** macOS is the first-class target — signed + notarized `.app`/DMG, native
window chrome and menu bar, desktop notifications. Windows (`scripts/bundle-windows.ps1` → Inno
Setup installer / bare `.exe`) and Linux (`scripts/bundle-linux.sh` → `.deb` / `.tar.gz`) build
from the same codebase and ship via `.github/workflows/release.yml`; they are best-effort
(`continue-on-error`) until those platforms are validated.
**Reason:** the app was written cross-platform from the start (`secondary` modifiers, its own
window chrome on Windows, no macOS-only assumptions in shared code), so once the macOS app
shipped the earlier "out of scope" framing no longer held. The dev machine is macOS, which is
why its backend (Metal + font-kit) got first attention.
**Open platform gaps:** Windows/Linux native polish and signing remain.

### D6 — Reference, don't vendor
Waku's gpui is a fork (`waku-webview` branch) — **their code is pattern reference, not
copy-paste** for our pinned 0.3.0. Reuse the *designs*: stream veil, one-StyledText-per-block
markdown, highlight-as-paint, coalesced ≤8.3 Hz commits, per-session process management.

### D7 — Provider OAuth is an RPC capability, not client logic
**Choice:** provider authentication is a first-class `auth.*` RPC namespace. Orbit defines the
wire contract (`crates/orbit-rpc/docs/auth-rpc.md`), reduces the events into non-sensitive UI
state (`crates/orbit-pi/src/auth.rs`), and opens authorization URLs with the OS. The **pi**
process implements the server side by reusing its existing provider auth/OAuth implementations
and its `~/.pi/agent/auth.json` credential store. Orbit never implements a provider OAuth flow,
never reads token material, and never persists tokens.

**Rationale:** credential storage and refresh already live in pi; duplicating them in Rust
would fork the source of truth and risk token leakage into GPUI state. Login session ids,
structured error codes, cancellation, timeout, and restart recovery make the async flow
deterministic on the client.

**Compatibility:** a pi build without `auth.*` replies "Unknown command", which Orbit treats as
*unsupported* and falls back to the existing file/Terminal login path. Existing provider
functionality is preserved; nothing is faked.

**Interim server side:** stock pi has no `auth.*` handlers, so `contrib/pi-auth-rpc/apply.mjs`
injects them into an installed pi by wrapping `ModelRuntime.login`/`logout`/`listCredentials`
(reusing pi's OAuth and `auth.json`). It writes a `.orbit-orig` backup and reverts with
`--revert`; re-run it after `pi update`. Upstreaming the handlers is the durable fix.

### D8 — Workflow modes: per-session scope via a `tool_call`/`before_agent_start` extension
**Choice:** a session is scoped **Plan**, **Build**, or **Ask**. Orbit persists the
mode per pi session id in `~/.orbit-pi/workflow.json` (a map), and the bundled
`contrib/orbit-workflow-extension/` reads it fresh on every hook. Plan and Ask drop
the write tools with `pi.setActiveTools`, default-deny MCP, custom, and orchestration
tools, gate `bash` to conservative per-utility read-only policies on `tool_call`,
and inject hidden guidance on `before_agent_start`; Build is the neutral default. The mode is also written into the session as an `orbit:workflow` entry so
it survives resume and branch; if another process moved the session on while this one was
opening it, the entry is written with the next prompt instead (D10).

**Rationale:** pi exposes no RPC command for active tools or the system prompt, so
extension hooks are the only honest mechanism — the same call D1 made for access
modes. Per-session (not global like `access.json`) because scope is a property of
the task, and up to six parked sessions run at once. Reading the store fresh on every
hook re-arms a live session with no restart.

**Residual:** this is a guard, not a sandbox (pi ships none).

### D9 — Localization: `en.yml` owns the keys, each locale file owns its translations
**Choice:** all user-facing copy goes through the crate-root `tr!` / `tr_cow!` macros
(`crates/orbit-pi/src/i18n.rs`). `locales/en.yml` is the source of truth for keys, their order and
placeholders; each of the other nine locale files is hand-edited and holds that language's
translations. `scripts/check_i18n.py` fails on a locale that is missing a key, keeps a stale one,
drifts from `en.yml`'s order or drops a placeholder, and `--sync` brings every locale in line
(new keys arrive in English, to be translated); `cargo test -p orbit-pi i18n` guards completeness.
*Revised:* translations used to live in sixty `scripts/i18n_glossary*.py` tables keyed by the
English text and were generated into the locale files. That stored every translation twice, let a
later table silently override an earlier one (91 conflicts), and tied one translation to every key
sharing an English string; the locale files are now the only copy. Ships English, 简体中文, 日本語, 한국어,
Español, Français, Deutsch, Português do Brasil, Русский, Italiano — plus `System`, which walks
the OS preferred-language list and picks the first shipped language.
**Rationale:** ten hand-maintained locale files drift unless something checks them; a guard that
compares each file to `en.yml` (keys, order, placeholders) plus an untranslated-string baseline
keeps them honest without blocking releases, and with one copy of each translation. Long-lived fields resolve
placeholders from keys at paint time, so a language change is live (including the native menu
bar) without rebuilding them. **Consequence:** new copy adds an `en.yml` key, a `--sync`, and a
translation in each locale file — hard-coded English in a render path is a bug.

### D10 — Provider quota: a bundled extension bridge over pi's own credentials
**Choice:** account usage (quota / balance / spend) is read by the bundled
`contrib/orbit-quota-extension/`, loaded with `pi --extension` like the access/workflow guards.
It fetches through pi's own authenticated `ctx.modelRegistry`, appends normalized `orbit:quota`
custom session entries **only when the snapshot changes** (never in LLM context), and the app
polls `get_entries` with a per-session `since` cursor; `crates/orbit-pi/src/quota.rs` reduces
them to non-secret UI state, and `crates/orbit-rpc/docs/quota-rpc.md` is the optional
`quota.list` server contract for a patched pi. Only normalized percentages / counts / resets /
amounts cross the boundary — never a token, key, or account id.
**Rationale:** the same reasoning as D7 — credential storage and refresh already live in pi, so
a Rust re-implementation would fork the source of truth and risk leaking secrets into GPUI
state. A snapshot is also held back while the session file ends in an entry this pi process has
never seen (`sessionMovedOn`): another process has written to the session, pi would append from
its older in-memory tip, and since pi reopens a file at its last line the snapshot would hide
those messages. The workflow extension (D8) applies the same check when a session opens. Messages
sent to one session from two processes still fork it. Sessions forked before this check are
repaired on open: when only `orbit:*` entries separate the tip from the newest message, the quota
extension registers `/orbit-show-latest`; Orbit runs it as soon as pi lists it (and keeps it out of
the `/` menu) and pi's `navigateTree` moves to the newest messages. Going back with `/tree` left the
same shape, so the move is automatic only when file order proves two writers (the bookkeeping began
before the newest message was written); otherwise the command asks first. Every tree move now appends
an `orbit:branch` entry, which keeps a repair or a deliberate rewind on the next open, with or
without a provider to report on. Nothing already in the file is rewritten.
The extension path needs no pi patch and degrades to `unsupported` per provider (Gemini,
for example, has no account-quota API). **Residual:** coverage is per-provider and rate-limited.
Every session process runs its own copy of the bridge, so reports are cached 60 s in
`~/.orbit-pi/quota-cache.json` (0600, normalized reports only) and shared by all of them — any
number of open sessions asks a provider at most once a minute. The `quota.list` patch Orbit
applies to pi reads and writes the same file: it runs in the same pi process as the bridge but
as a separate module, and while it kept only its own memory, Orbit's `quota.list` refresh asked
Anthropic again seconds after the bridge had, drew the 429, and its error replaced the bridge's
good reading in the app. A provider that answers 429
(Anthropic's usage API does) is not asked again for 5 minutes, doubling to 30, across processes;
meanwhile its last good reading is served with its own `fetchedAt`, and a card whose reading is
over 10 minutes old says "As of …" (`quota::stale_since`). A provider without a verified adapter reports `unsupported` rather
than an invented number. An extra provider account (`<provider>~<slug>`, D21) is metered by its
base provider's adapter with the alias's own credential, so each account reports separately.

### D11 — Design tokens: Zed's sizing vocabulary, resolved through Orbit's theme
**Choice:** `crates/orbit-pi/src/theme/tokens.rs` uses a Zed-derived vocabulary adapted
to Orbit: `DynamicSpacing` (Base00–Base48 × three densities), `TextSize` / `HeadlineSize` /
`BufferLineHeight`, `IconSize`, `ButtonSize`, `ListItemSpacing`, `Radius`, `ElevationIndex`,
`Motion`, and per-component metrics. Orbit's radius ramp and restrained elevation differ
from Zed's original values. Dynamic spacing resolves the Compact / Default / Comfortable
anchors at 80 / 100 / 120% density, interpolates between them, then follows UI font scaling.
Other tokens have their own resolvers: radii use fixed pixel steps plus the user's corner
rounding, while motion durations do not scale with font size or density. UI transitions use
`Motion` roles; charts and looping affordances have separate cadences. Colors remain Orbit's
semantic palette. The Orbit design skill specifies the shared non-color grammar.
**Rationale:** the UI audit found no shared sizing layer: ~1,200 per-call-site px literals, 17
distinct text sizes, 12 radii, and chrome heights that did not follow the UI font size. Zed is
a useful GPUI precedent, and adapting its token vocabulary gives every surface a shared
scale while allowing Orbit's design to evolve. **Consequence:** new chrome sizes through
`tokens` instead of literals; surfaces migrate one at a time. Context menus (sidebar session /
workspace, Explorer, Git sync / branch / file), the tooltip, and the extension dialog are on
the tokens, as are the floating modals (provider usage / API-key / provider editor, the update
dialog, and the custom-UI card) via `elevation_3` and the `modal` metrics; the legacy heavier
`popover_shadow` is gone. Sidebar session / workspace rows use Zed's list-item radius and the
`TextSize` / `DynamicSpacing` scales, as do the transcript's message rows, user bubbles, tool /
question card shells, error strips, the usage footer, and the settings section / group / row
chrome and keycap chips. The sidebar's Search / Usage controls share one
`button_frame(ButtonSize::Large)`. The ad-hoc `Theme::space` (density-only) helper is gone: every spacing
site now resolves through `DynamicSpacing`, so chrome tracks the UI font size as well as
density. UI type is on the `TextSize` scale across every surface (471 of 517 `.text_size` sites);
what remains is sub-10px badge glyphs, 17px+ display headings, and editor / code text. Corner
radii are on the `Radius` scale: gpui's fixed `rounded_sm/md/lg/xl` helpers and every on-scale
`rounded(px(N))` are gone (only 23 off-scale bespoke radii remained at that sweep). One-shot
UI transitions use `Motion` roles, layered on `AnimationDuration`; charts, looping affordances
(spinner, shimmer, streaming pulses) and feedback timers keep their own cadences. The settings page is
on the token scales throughout — its side nav, headers, sections, rows, toolbars, selects, cards,
and modals read `DynamicSpacing` / `TextSize` / `Radius` / `ButtonSize`, and it has no `ui_px` or
gpui spacing utility left; only bespoke geometry remains (avatar / dot / toggle sizes, fixed
panel and modal widths). The Usage page and its `chart` / `heatmap` / `table` / `filters` /
`tooltip` / `sparkline` modules are likewise on the token scales for spacing, type, and radius;
only their chart / table geometry is bespoke. The page itself is one continuous read — trend
and spend shares, metrics, Records, Summary, Model spotlight, Breakdown, Daily activity — with each
section's selector inside its card rather than a page-level Simple | Details switch. The
Summary board is a row of KPI cards with a 40px line each (the bklit KPI-sparkline recipe):
the four figures read the range at rest, and pointing at any line points the whole row at that
bucket — figure, date, change, and secondary line — with the line drawn in on first paint,
morphed when the range changes, and highlighted (no hover animation) where the pointer reads. Usage over time draws **Bars** (the
default) or **Area** (`ChartStyle`, persisted as `chart_style` in `~/.orbit-pi/usage.json`): bars
use the accent for cost and neutral ink for other totals, a highlighted slice is drawn from
the same baseline inside the total's quiet-ink bars, and the previous window stays a dashed line.
The **Model spotlight** card (`aggregate::model_spotlight`, one pass over the requests) reads the
range's top model — or one picked from its "Also used" links, kept for the session only — as a
large token figure with sessions and cost (requests when the model has no price table), the
provider and the first-ever request date, and a bar strip of its tokens per bucket: faint
tracks, model-colored bars, one lit bar (the hovered bucket, else the peak) with its figure, and only
the first and last dates on the axis. The Breakdown section's four tabs share one ranked tile
grid (`rank_tile` / `rank_grid`, four columns on a wide page, two on a narrow one, cut by the
board's hairlines): rank, a brand tile from the picker's own marks, the name, the figure large
with its unit and share, the scope line, a thin share track, and — for models, providers and
workspaces when the range has a window before — the change against it
(`aggregate::previous_shares` + `row_change`), or a quiet **New** tag when the row had no usage
then; the table under it leads each name with the same mark. Every single-line input box in the app routes through
`input_field_frame` (or the `input::*` metrics directly, in the extension dialog) — the main
composer, the file editor, and the inline tree rename are the deliberate exceptions, and each is
its own component rather than an `InputField`. Every search box in the app shares one look — the
picker search row (`picker_search_frame`): the command palette, all pickers, the Explorer /
Sidepane filters, the settings / Git / Usage searches, and the transcript find bar. The Git
panel's tab strip and branch row are on the tokens too (one shared `tab_bar` for Changes /
History / Graph / Issues / Pulls). The 2026-10 spacing sweep finished the holdout chrome: the
top-level view (sidebar / onboarding / popovers), the transcript's row chrome, the session
strip, the Sidepane review rows, diff view, the context meter, the Explorer panel and viewer,
the update dialog, the Skills page, the custom-UI surfaces, the Git panel widgets, and the
dialogs — every on-scale `p/px/py/pl/pr/pt/pb/m*/gap(px(N))` site in the app now resolves through
`DynamicSpacing`. What stays px on purpose: 1–2px optical nudges (dot / badge insets), the
legacy 6–10px rhythm values with no token equivalent (10/14/18/22 — folded into the scale or
retired by design, pending), and bespoke geometry (widths, heights, icon and dot sizes).
The palette set is fourteen, in one design system (D15): eight dark and six light. The blue
design holds **Orbit Azure** / **Orbit Azure Light** and was the appearance default until D33, while
**Orbit** / **Orbit Light** are the neutral default pair, and **Operational** /
**Operational Light** sit in the same Dark and Light galleries as every other palette. Primary
buttons fill from a role separate from the identity accent — `action` / `action_hover` /
`action_pressed` with `action_fg` ink — because some palettes key their buttons to a light
neutral with dark ink while Azure keys them to its accent; `accent` / `accent_hover` /
`accent_pressed` stay the identity hue for selection washes, focus, tints, and accent text
(see DESIGN.md, *The Primary-Action Role*).

### D12 — Default session model: Orbit-owned config, applied at spawn and session birth
**Choice:** one optional default model (`provider` + `modelId`) and thinking level for new
sessions, persisted to Orbit's own `~/.orbit-pi/session-defaults.json`. An empty slot means
pi's own startup default is left alone. The choice is applied through both paths a session
can be born on: `--provider` / `--model` / `--thinking` flags at process spawn
(`BundledExtensions::spawn`), which cover the first session, and `set_model` /
`set_thinking_level` RPC for every later `new_session` inside a live process.
`switch_session` and `clone` deliberately do not override a resumed session. Settings →
Agent and Providers & models both expose the model plus a thinking-level select, on one
board each and over the same persisted default, so either page edits one setting; the
thinking select stays a disabled `pi default` chip until a model is picked. The thinking options are derived from the
catalog entry exactly like pi's `getSupportedThinkingLevels` (`reasoning` +
`thinkingLevelMap`); a model or level pi's catalog does not support is skipped, and a
malformed file loads as no default. Per-mode defaults were deliberately dropped: mode is a
per-session scope (D8), not a reason for a different startup model, and the composer chip
already changes model/thinking per session.
**Rationale:** one pi process hosts many sessions and a `new_session` re-applies the
spawn-time CLI flags to each one, but those flags are frozen at spawn: a default
changed while the process is live would only reach a new session through the RPC
path, and RPC alone would leave the first session on pi's global default. Orbit owns
the file for the same reason themes do (D9):
`~/.pi/agent/settings.json` is global to the machine, is rewritten by pi itself, and
writing it would silently change terminal `pi` sessions. Deriving the thinking ladder from
the catalog keeps the settings control honest for the selected model instead of showing
the live session's levels; fail-soft keeps a stale id or level from poisoning a session.
**Consequence:** new sessions only — a resumed session keeps the model and thinking level
recorded in its file, and a manual composer choice wins until the next new session.

### D13 — Command registry is the source of truth for keys, palette, and help
**Choice:** app commands live in one static table (`crates/orbit-pi/src/commands.rs`): id,
category, title/detail i18n keys, icon, palette/help flags, and the advertised chord.
`BINDINGS` rows name the chord, key context, and command, and `key_bindings()` turns them
into the typed gpui bindings that `bind_keys` installs first. The command palette builds
its rows from the registry; Settings → Shortcuts renders the same table; both label
chords through `platform::shortcuts::label`, which formats canonical chords
(`secondary-n`) per platform. Text-entry conventions and modal keymaps stay literal in
`bind_keys` — they are conventions, not commands. Tests reject duplicate
(chord, context) pairs, missing specs, missing keymap rows, and chords that do not parse.
**Rationale:** the previous layout had four sources for one shortcut (the keymap literal,
hand-typed glyph constants, palette items, and the settings reference) which had already
drifted: `cmd-` bindings never fired on Windows/Linux, and `secondary-period` advertised
a chord gpui never matches (the key is `.`). One table makes drift impossible at
test time and is the only way “discoverable keyboard-first” stays true as commands are
added.
**Consequence:** a new app command is added once — spec, `BINDINGS` row, and a `CommandId`
run arm — and appears in the palette, the shortcut reference, and the keymap together.
Context actions (the review tree, Git tabs) are registry commands too, but never palette
rows.
**Editable layer (2026-12-25):** the registry owns the *defaults*; the person's changes sit
over them in `~/.orbit-pi/keybindings.json`, and `keybindings.rs` merges the two into the one
map that the keymap, the menu bar and every label read. The file holds only what changed
(`{ "ToggleTerminal": { "add": [...], "remove": [...] } }`), so new defaults still arrive with
updates. Keys are compared as parsed keystrokes, never as text: `ctrl-j` and `secondary-j` are
one key off macOS. The person's key beats a default; `Esc`, `Tab`, Quit, ⌘1–⌘9 and the literal
text-entry rows cannot be changed or taken. A file that is not JSON is never written over.

### D14 — Git worktrees are workspaces, not a parallel filesystem
**Choice:** a Git worktree is modeled by a dedicated `WorktreeManager`
(`crates/orbit-pi/src/worktree.rs`, with the optional setup script in
`worktree_setup.rs`) and driven only through the `git worktree` porcelain; the UI
(`app/worktrees.rs`) consumes that abstraction. Opening a worktree sets
`current_workspace` and adds it to the project list like any other folder — the
Explorer, terminal, Git page, Review, MCP scope, file watcher, and agent read that one
path, so no second filesystem abstraction exists. Worktree **name**, **branch**, and
**path** stay separate identities; renames move only the directory.
**Rationale:** sessions already persist an absolute `cwd`, and every consumer already
reads the active workspace path. A separate worktree-specific layer would duplicate
that plumbing and create a second source of truth for “where the agent runs”. The
porcelain requirement (never editing `.git/worktrees` or `.git/config` by hand) keeps
Orbit compatible with Git's own metadata format across versions.
**Consequence:** new workspace-scoped features get worktree support for free by honoring
`current_workspace`; worktree lifecycle/UI changes stay in `worktree.rs` / `app/worktrees.rs`.
A missing worktree surfaces a notice rather than silently re-pointing a session at the
main repository.

### D15 — One design system; palettes are colorways, not forks

The shared visual language uses softly rounded controls and cards, with frosted
floating surfaces where supported and soft shadows for separation. Palette roles,
contrast floors and opaque accessibility fallbacks remain common to every colorway.
**Choice:** there is one design system. Classic (the Orbit family, Flexoki, Onyx) and
Operational used to be separate `DesignSystem` values behind their own Settings switch; once
both shared the same radius, typography and elevation grammar the split only hid palettes,
so `DesignSystem` was removed. `AppearancePrefs` keeps one remembered palette per
appearance — any palette of that appearance, Operational included — and
`AppearancePrefs::resolve` honors Light/Dark/System. Operational still supplies its own
palette and `surface_selected` row wash. Preferences written with
`"design_system": "operational"` migrate to the Operational pair, so what was on screen
stays on screen.
**Rationale:** a second widget tree or parallel CSS-like layer would duplicate every surface
and drift; a palette-family switch on top of a shared grammar only made two of thirteen
palettes harder to find.
**Consequence:** new visual rules use semantic `Theme` roles and shared `theme/tokens.rs`
resolvers; never branch geometry on a palette. New palettes join `ThemeId::ALL` and the
palette-invariant tests, and appear in Settings → Appearance's Dark or Light gallery through
`themes_for(mode)`, the one ordering the tiles and their keyboard handler resolve through.

### D16 — Git account diagnostics are local and read-only

Settings → Git Accounts inspects effective Git author settings, normalized generic and host-scoped helper configuration, SSH agent public fingerprints, conventional public-key file presence, sanitized remote hosts, GitHub CLI version and the presence (not values) of selected environment variables. Its separate, explicitly requested release check makes an anonymous request to GitHub for the latest stable `gh` version and shows manual package-manager commands; ordinary status refresh stays local and Orbit never runs the update. It does not manage credentials, execute helpers, inspect private keys or test remote access. The page edits exactly one thing — a repository-local `user.name` / `user.email` override for the current project — and never the global identity. Commit identity is not authentication, and helper or agent presence does not establish valid credentials or remote permissions. `gh auth status` may access the network and refresh credentials, so this local-only inspector does not run it and reports GitHub authentication as unknown. Desktop process environment can differ from the interactive shell; users resolve authentication manually in their own tools. No additional service or secret store is involved.

### D17 — The check reads the feed; a download is a user's decision

**Choice:** `Updater::start_check` fetches only the per-architecture appcast
(`updater.rs::fetch_feed`) and publishes `Available` with a `ReleaseOffer` — the
release's version, notes, artifact URL, length, and signature. The artifact is
downloaded, length-checked, signature-verified, and staged only when
`Updater::download_available_update` is called from the modal's **Download**
button, which reports throttled `Progress` events and can be cancelled. A
verified payload publishes `Ready`; the install handoff is a separate press
(**Restart & Update**). The modal shows the target version beside the running
build and links the release page whose body is the notes it renders inline.
**Rationale:** the old flow downloaded during a silent launch check, so the
user's first sight of a release came after the bytes had moved, and the pill
had to mean "downloaded" while wearing a download arrow — the wrong affordance
for a restart. Splitting read from fetch makes the changelog and version
genuinely precede the download, gives the download a real progress bar, and
makes the silent launch check cost one small request.
**Consequence:** `UpdateStatus` distinguishes offer (`Available`) from payload
(`Ready`); release details stay on the worker and only the version, notes, and
progress cross into a frame. Anything that gates on "staged" must gate on
`Ready`, and the modal's primary action changes meaning with that status.

### D18 — Subagents: a delegation tool over child `pi` processes

**Choice:** Orbit ships one bundled extension (`contrib/orbit-subagents-extension/`) that registers a
`subagent` tool. A call spawns a child `pi --mode json -p --no-session` process per task and returns
the child's final text plus its summed `usage`; the child's transcript, tool arguments and file
contents never enter the parent's context. An agent is a markdown file in
`~/.pi/agent/agents/*.md` (the path `pi-subagents` reads) with `name`, `description`, `model`,
`thinking` and `tools`. The child's **ceiling** is derived from that `tools:` line, passed as
`ORBIT_SUBAGENT_CEILING`, and the guard clamps every child tool call against it even under Full
access. Before spawning, the extension intersects the ceiling with the session's access and workflow
modes: a run that cannot finish is refused with the remedy instead of spending tokens and dying on
its first denied call.
**Rationale:** the parent's context and the user's money are the scarce resources. Delegation pays
only when the child's reading stays in the child, so the report is capped at 4 KiB, the cost rides
the tool result (pi folds it into session totals), and the child is a normal session in the same
workspace with the same guardrails — there is no second permission system to drift. The tool stands
down when another extension already owns the name (`pi-subagents`), because two implementations
racing for one name is worse than one honest absence.
**Consequence:** `subagent/1` is the `details` contract the transcript card parses (absent or foreign
details degrade to the generic card). The guard classifies `subagent` as `delegate` and allows it in
every mode: the child cannot exceed the mode and the extension refuses impossible runs, so a prompt
would approve nothing. Depth is 1 and applies to Orbit's own tool; a third-party delegation extension
loaded in the child is not constrained by it. D23 scopes approval and exact MCP
secret inheritance to the same canonical workspace; cross-workspace children
use `--no-approve` and drop those secrets.

### D19 — Permissions: rules over the guard, per command and per agent

**Choice:** the access mode stays the global baseline, and a second layer —
*granular rules* — lives in `~/.orbit-pi/access-rules.json`, written by
Settings → Permissions and read fresh by the guard extension on every tool call.
A rule names a scope (`any` / `session` / `agent:<name>`), a tool family (the
guard's own `classify()` kinds plus `any`), an optional glob on the call's
salient argument, and an action (`allow` / `ask` / `deny`). Precedence: **Full
access is answered before the table** — it means "nothing asks, nothing is
refused", so no rule can turn it back into a prompt; in a confined mode the
scopes resolve most-specific first, then deny > ask > allow inside the winning
scope, then the mode's default. The subagent ceiling is clamped before any
rule. `deny` blocks
without a prompt, `ask` with no UI to ask through is refused, and an `allow`
never covers a compound shell command.

**Rationale:** the mode could only answer "ask for everything" or "ask for
nothing", and `grantable()` already refused tool-wide grants for `bash` and MCP
for exactly that reason — one approval would have covered every future command.
Rules close that gap without a second decision engine: `policy.js` keeps the
one decision table, and `permissions.rs` only describes it (the defaults table is
mirrored for the page's baseline, with a test on each side). Per-agent scoping is
free because a child already carries `ORBIT_SUBAGENT_AGENT`, and it is where the
feature pays most: a child has no approval window, so an `allow` rule is what
lets a worker run `git status` at all.

**Consequence:** `net` (`webfetch`, `websearch`) became its own family so a fetch
can be gated, while its mode default stays `allow` — no existing session changed
behaviour. The file has one writer each: the app owns `access-rules.json`, the
extension owns `access-allow.json`, so there is no read-modify-write race. A
rule is a guard, not a sandbox (that is D36): command matching is a glob, not a shell parser,
which is why an `allow` is refused for chained/redirected/substituted commands
and why `deny` re-checks every segment.

### D20 — Remote sessions: pi over ssh stdio, agent only

**Choice:** a remote session is the same `PiClient` driving
`ssh -T -o BatchMode=yes … HOST "sh -lc '<script>'"`, where the script installs
the access guard under `~/.orbit-pi/remote-guard/`, pins the host's
`~/.orbit-pi/access.json` to `supervised`, refuses to continue without the
guard (exit 78) or without `pi` on the login PATH (exit 127), and `exec`s
`pi --mode rpc (--approve only when D23 trusts the remote workspace, otherwise
--no-approve) --extension <guard>`. Hosts live in
`~/.orbit-pi/remote-hosts.json`, managed from Settings → Remote hosts (add/edit
form with `~/.ssh/config` alias suggestions and a read-only Test connection
probe) and written surgically — only the keys Orbit owns change. Git status and Review read from the host; SSH terminal tabs are explicit.
Explorer and `@` share the host's session-relative file list. Previews use a
separate read-only viewer; Worktrees stays unavailable rather than showing
the local disk while `OrbitApp::remote` is set.

**Rationale:** pi's RPC is already JSONL over stdio, and ssh carries stdio
unchanged, so nothing new crosses the wire and `orbit-rpc` keeps its
serde/anyhow-only dependency set. The alternative t3code takes — run a full
server on the host, forward a port, pair a bearer session — exists because its
remote side is a web server; Orbit's is a CLI. Rendering the local disk beside a
remote agent would describe the wrong machine, which D1's "trust pi's truth"
forbids, so those surfaces say so instead.

**Consequence:** one spawn seam (`OrbitApp::spawn_pi`) carries every restart
(Start, reconnect, MCP apply, forced-stop respawn) so a remote session never
comes back local; ⌘N, a folder pick and a listed session are local by
construction. A remote session is not parked: its file lives on the host, so a
parked process could never be resumed, and it is stopped with a toast instead.
The workflow extension ships with the guard (`RemoteLaunch.extensions`): the
mode starts as `ORBIT_WORKFLOW_MODE` and later changes are written into the
host's own store over ssh, because the extension reads that file, not this
Mac's. A project reaches a host by `git clone` there with its own git access,
and the ignored files a clone cannot bring are copied one by one on stdin into
the clone. A host card's **Transfer local changes…** previews the branch,
local-only commits and selected working files (secret-looking and ignored files
are excluded by default; an explicit tick warns before sending): commits travel
as a git bundle and tracked changes as a binary patch, with selected untracked
files copied without overwriting existing host paths. The host refuses dirty,
wrong-branch or diverged checkouts, verifies the bundle and patch before
applying, rolls back a failed apply to the pre-transfer HEAD, and builds a
fresh checkout in a temp directory before moving it into place. The host also receives a versioned bundle carrying
auto-title, quota and subagents, streamed on stdin before the first RPC request
and installed beside the guard without growing the single-argument launch
script; the subagent tool discovers the host's own agent definitions. First-use
host keys are read with OpenSSH in a separate askpass exchange that neither
authenticates nor runs a remote command, then shown as the algorithm and SHA256
fingerprint in the shared confirmation card. Only an explicitly approved,
unchanged key is written to the host's `known_hosts`; Cancel leaves it
untouched, and a changed key stays blocked with removal guidance. Settings →
Permissions, Skills, Plugins and MCP carry one **Machine** selector and always
name their subject (including `This Mac`). A host page reads that host's own
rules, skill folders, package sources and MCP server names in one read-only
round trip; if it cannot, it says so and never falls back to local rows. The
only host write there is an explicitly confirmed permission import: the preview
merges this Mac's rules into the host's document, preserves every existing host
rule and the guard's cap, writes through a validated 0600 temp file, then reads
the file back. Each host card also manages loopback port forwards as dedicated
`ssh -N -L` processes on 127.0.0.1, with pre-bind conflict detection, visible
failure rows and an explicit Close that kills only that process. Shell output
containing loopback ports is only an offer: a status-bar or host-card Preview
opens the confirmation card, and only after confirmation does Orbit start the
forward and open its own `http://127.0.0.1:<local>/` URL. No URL printed by a
command is auto-opened. Not yet: editing host skills, packages or MCP servers,
persisting forwards across restarts, MCP secrets forwarding, and in-app
host-key approval on Windows (its password askpass is native and works there;
host-key trust is still verified in a terminal).
Passwords follow t3code: keys first in `BatchMode`; on `Permission denied`
with a password method listed, a masked dialog asks, and the probe reruns with
`SSH_ASKPASS` pointed at a secret-free helper that reads the password from one
ssh process's environment. Memory only, keyed by ssh account, dropped when
refused.

**Supervised evolution (OPI-66/68 prototype, opt-in):** durable SSH sessions separate
the lifetime of pi from the lifetime of the SSH client. Direct stdio above
remains the default unless `ORBIT_SUPERVISED_REMOTE=1` and a matching
`ORBIT_SUPERVISOR_BINARY` are supplied. The Unix supervisor owns guarded pi,
uses a same-account 0700/0600 socket and run directory, rejects concurrent
writers, journals accepted command keys before forwarding, and keeps bounded
replay. Explicit stop kills the owned child. [Reattachment](crates/orbit-pi/docs/remote-sessions.md#durable-sessions-opi-66-prototype)
uses two fresh reads and a supervisor snapshot ordered after `get_messages`,
not historical RPC responses that might trigger actions. No local fallback
or Node daemon. Settings → Remote hosts lists each host's durable runs as
Running, Disconnected, Stopped or Unknown. Reattach reconnects, Disconnect
drops only the SSH bridge, and Stop asks the supervisor explicitly and keeps
the saved run until the host confirms the exit; a run
persisted by an earlier Orbit stays Unknown until an attachment proves
otherwise. A new run's install and launch happen off the UI thread while the
bridge waits on the host for the run's socket. A remote session row offers Rename, Pin, Archive and confirmed
Delete. The first three live in Orbit's own `remote-session-meta.json`, keyed by
ssh account and host path; Delete runs only against a path inside the host's pi
session store, and a live or unknown run blocks it.

### D21 — Multiple accounts per provider: every account is its own provider

**Choice (revised):** an extra account is an *alias provider*. Its metadata
(name, provider, alias) lives in `~/.orbit-pi/accounts.json`; the bundled
`contrib/orbit-accounts-extension/` registers, at pi startup, a copy of the
built-in provider (`builtinProviders()` from pi-ai) under the alias id
`<provider>~<slug>` and the name `<Provider> · <name>`. pi keys credentials by
provider id, so each account signs in (browser, device code, pasted code or API
key, through the ordinary `auth.*` flow), refreshes and is stored separately in
pi's own `~/.pi/agent/auth.json`. The Default account is the built-in provider
itself. Every account is live in every session at once: their models sit side by
side in the model picker, and nothing is selected per session.

**Rationale:** the first version routed one account per provider per session
through a pi patch (since removed), so two accounts of one provider
could never be used in the same session and switching restarted pi. A complete
`Provider` registered by an extension carries the base provider's OAuth login,
refresh and streaming unchanged (verified against pi 1.5.2: `auth.list` lists the
alias with `browser` and `device_code`, `--list-models` lists its models, and a
request dispatches with the alias's own credential). No patch, no copied token,
no restart on use.

**Consequence:** adding, renaming or removing an account restarts pi (it
registers providers at startup) — at once when idle, otherwise through the
"Restart pi" banner. Removing an account signs it out (its `auth.json` entry is
deleted). The alias slug is fixed at creation; a rename changes only the name.
A `models.json` custom provider's account is registered from a copy of its
entry without the `apiKey`: pi falls back to that key when a provider has no
stored credential, which would run an account on the Default one's key. Remote sessions use the host's own providers. Version-1 stores
(`provider-accounts.json` + per-profile `auth.json`) migrate on load: each
credential is *moved* under its alias (never overwriting a live entry), the old
folders are deleted, the per-session bindings are dropped, and the old file is
left as an empty version-1 store so an older Orbit build still starts. The
per-session routing plumbing and its pi patch have been removed: no spawn path,
parked session or sign-in branch knows about a selected account. Labels: an extra account reads
`<Provider> · <name>`, and the provider's own credential reads
`<Provider> · Default` once it has an extra account beside it (the bare id is
pi's default credential for that provider, so it is one account among several,
not the whole provider). Remote hosts keep the plain provider name — their
credentials are the host's, not this store's.

### D22 — UI components: one owner per element, in `ui/`

**Choice:** every UI element family has exactly one defining file under
`crates/orbit-pi/src/ui/` — `Button`, `IconButton`, `ButtonGroup`,
`LinkButton`, `ChipButton`, `Badge`, `Banner`, `TextField`, `FormRow`,
`TreeRow`, `DiffRow`, `StatusBar`, `ModalHeader`, the table, tabs, menus,
popovers and the rest (DESIGN.md §Components lists them). Surfaces import
`crate::ui::prelude::*` and the named components; they own content, state and
actions, never an element's look. Two style tiers stay: zero-cost traits in
`ui/style/` (states, material, text) and components that own composition or
behaviour. Entities (`ComposerInput`, `FileViewer`, terminals) are unchanged.

**Rationale:** the design-system audit finished the vocabulary (roles,
tokens, states, motion) but each surface still re-assembled the same shells —
44 button functions, 24 popup renderers, 95 row renderers — so "primary" or
"selected" drifted between screens. One owner makes a fix land everywhere at
once and lets a guard prove it.

**Consequence:** `app/helpers.rs` is deleted (formatting lives in
`app/format.rs`). `scripts/check_ui_layers.py` keeps `ui/` from importing a
surface; `scripts/check_ui_owners.py` fails a second definition of a
component or owning function and any raw popover / dismissal / segment
primitive outside `ui/`. A one-off control that cannot use its component (the
composer's morphing send button, the updater pill) carries a `// Bespoke:`
comment saying why. The migration's declared visual changes are recorded in
`docs/plans/ui-component-layer.md` §6.2–§6.13.

### D23 — Project trust is explicit and scoped to the canonical workspace

**Choice:** Orbit no longer treats opening a folder as consent to execute its code. Every
pi process starts with `--no-approve` unless `~/.orbit-pi/project-trust.json` contains an
explicit trusted decision for that canonical local workspace or remote account+directory.
Unknown and denied workspaces keep Orbit's explicitly loaded extensions but do not load
project settings, extensions, skills, or MCP servers, and receive no MCP secret environment.
A native dialog persists Trust / Continue untrusted; the palette can revisit a denial. Trust
changes restart only after the active run settles. Local MCP commands always use the local
decision, never the remote session's.

**Consequence:** delegated children inherit approval only when their canonical cwd is the
same trusted workspace. Cross-workspace children use `--no-approve`, drop the exact exported
secret-name set, and re-apply Orbit-owned guardrail variables after secret removal. Plan/Ask
use conservative per-utility shell policies and default-deny MCP, custom, and orchestration
tools; invalid workflow evidence falls through to the session branch instead of becoming
Build. Remote Markdown images load inline through the same bounded client avatars use
(HTTPS only, timeouts, bounded redirects, an 8 MiB body cap); this revises the earlier
passive-link rule at the user's request (2026-11-23), and `PRIVACY.md` says what an image
host can see.
Updater verification consumes the same open file it verified, scratch directories are
owner-only, feed/error writes are bounded and non-following, clone URLs lose userinfo and
query credentials, and quota adapters require exact official HTTPS origins.

**Rationale:** project trust, tool approval, and workflow scope are separate controls. A
repository author, model response, remote document, or another local OS user must not cross
one of those boundaries without an explicit user decision or verified byte stream.

### D24 — A delegated child's live transcript is its own event stream

**Choice:** the subagents extension tees every JSONL line a child `pi --mode json` prints,
verbatim, into `~/.orbit-pi/subagent-logs/<run>-<child>.jsonl` (0600, `log.js`) and names the
file in the child's `subagent/1` details (`log`). A child's side-pane tab tails that file off the
UI thread on the heartbeat (`subagent_log.rs`: byte offset + partial line, ≤ 4 MiB per read) and
feeds each line through `Event::parse_line` into a second `Transcript`, painted by
`Transcript::render`. Children still run `--no-session`.

**Consequence:** a child streams in the pane exactly as the main session streams in the chat —
thoughts, tool calls with their output, the answer — with the same rows (activity groups, the
file-read listing, Markdown), and a finished child replays from its log. The `details` summary
stays bounded and is still what the card and the parent model see. The path is honoured only
when it is a plain `.jsonl` directly inside Orbit's own log directory, because a session file
can carry `details` from anywhere. Without a readable local log (an older extension, a remote
host, an unwritable home) the tab shows the summary panel as before. Logs older than a week are
removed when a run starts.

**Rationale:** pi's own event stream is the truth of what a child did (hard rule 5); widening the
`details` payload toward a transcript would resend the whole history on every 400 ms update,
while the event log only grows at its end and needs no new parser — the app already turns those
exact events into a transcript.

### D25 — Subagents are their own right dock, not tabs on Review

**Choice:** a delegated child opened from its card (the "Open in Subagents" icon on the child's row, reachable with the card closed) lands in a **Subagents**
dock of its own (`RightDock::Subagents`): a header with the count, a strip with one tab per opened child
(state mark, name, close; it scrolls sideways past the dock's edge), then the selected child's
transcript under a status line that carries its elapsed time. It shares the right-dock
slot with Review, the Explorer and session details — one at a time, opening any one closes the
others — and borrows Review's docked width (`SidePane::docked_width`), so trading the two never
moves the chat's edge. The entries (`right_dock.rs`) still ride on the session's `Transcript`;
whether the dock shows is the app-wide `subagent_dock_open` flag, set only by a card's open control
or the top-bar Subagents chip, which appears once the session has an entry.

**Consequence:** Review is the diff and nothing else; it no longer paints a tab strip, and the
`DockHeader` callback that injected one is gone. A subagent's response is never filed under the
review section (#190). Closing the last entry hides the dock instead of falling back to Review.
Supersedes the tabbed right pane described in the D24-era status notes.

### D26 — The menu-bar usage panel is a GPUI `PopUp` window, not an AppKit popover

**Choice:** a primary click on the macOS status item opens a panel of the provider quota cards
under it; a secondary click (right button or Control-click) keeps the Show / New task / Quit menu.
The panel is a GPUI window of `WindowKind::PopUp` — in the vendored gpui a non-activating
`NSPanel` at pop-up level — rendered by `app/menubar_ui.rs` from the same `quota_provider_card`
the top-bar popover uses, viewing the parked `OrbitApp`. It owns no data and repaints when the
shell does. The status item's title carries the headline quota (`62%`, the window
`QuotaManager::headline` meters for the top-bar pill). AppKit stays in `tray/macos.rs`, which only
reports the click and the item's frame (`TrayEvent::TogglePanel(PanelAnchor)`) and pins the
panel's top edge while it fits its content; the placement, title and age rules are pure functions
in `menubar.rs`.

**Why:** an `NSPopover` would need a second UI stack in AppKit for the cards, meters and theme the
app already draws in GPUI. A non-activating panel opens over whatever app is frontmost without
bringing Orbit forward, and works while the main window is closed, because the shell (and its
pi process and quota cache) is parked.

**Consequence:** tray clicks now wake the app immediately through a channel
(`tray::subscribe`) instead of waiting for the next heartbeat; the heartbeat still drains the same
queue. The panel takes key status when it opens, so Escape and an outside click (key status
lost) close it, and a `DismissGuard` stops the closing click from reopening it. The status item
exists only while the close policy hides to the tray (the macOS default).

### D27 — Native computer use: one human approval per app per session, owned by Orbit

Computer use acts only on grants a person gave in Orbit. Grants are issued only by Orbit's native approval cards (Allow for this session / Deny, keyboard operable), raised by Orbit's host rather than through `extension_ui_request`, so neither pi nor the model can answer them. An app grant is scoped to app × session × level; full-screen control and the clipboard are separate per-session grants with their own cards. Every grant is revocable at once, never held by pi or the model, and never persisted. Orbit's host (`src/computer_use/`) owns the grant table and serves each session on its own Unix socket that accepts only that chat's pi process (peer check); the extension relays tool calls over it. The helper re-checks policy, app identity and an unlocked console on every command, so a stale grant cannot act. The helper's consent-free `serve` mode answers only to the Orbit that ships it (its parent's executable path, plus the same Developer ID team for a signed release), so no other process, pi's `bash` included, can drive it around the cards. The general Full access mode cannot override any of this.

The app-control *setting* may also be turned on from the chat. `request_access` with it (or the master switch) off raises a card of the same kind; its yes writes the policy file as Settings does, and the request then goes on to the app's own card. Turning it on never grants an app, a no holds for the chat, and the model cannot answer it either.

Every macOS build includes the helper; the packaged Orbit app carries it at `Contents/Helpers/Orbit Computer Use.app`. A nested app bundle lets the helper present native consent and request OS permissions independently of the model, while keeping its version tied to Orbit. Orbit never compiles it at runtime and neither uses nor removes a previous standalone copy.

The helper must be its own *responsible process*. macOS charges Screen Recording and Accessibility to the process that launched a child, so a helper simply exec'd by pi would run on Orbit's grants, and a grant meant for it would land on Orbit, where pi's `bash` and every other child inherit it. The helper therefore relaunches itself once with responsibility disclaimed (`responsibility_spawnattrs_setdisclaim`, private libsystem SPI resolved at run time) before any permission-checked call, and refuses to run if it cannot. Orbit itself never needs either grant.

The extension and skill are local only; neither is passed to remote sessions or forwarded to subagents.

The four one-shot operations of the `computer_use` tool (snapshot / buttons / press / record) keep a fresh human choice on every call: the tool accepts an operation, never a target, executable or output path, and the person picks the window each time. Settings → Permissions blocks each of them separately. Everything else sits behind an off-by-default master switch and three off-by-default capability switches, **App control**, **Full-screen control** and **Clipboard** (policy file v2, `autonomous` list; also off after an upgrade).

Levels follow the app, by bundle id: browsers view-only, terminals and IDEs click-only, everything else full. System Settings, authentication UI, Keychain, Passwords, Orbit and the helper are never offered. Secure text fields are refused at every level, and full-screen control never lifts a level: the frontmost app, the app under the pointer and the key-focus owner must all allow an action.

A grant ends on any of these:
- the app quits or relaunches (that app's grant);
- the model's `app_release` (one app) or `release_full_control`;
- Stop: the chat's live band's ends every grant of the chat; the badge's and Esc Esc end full control;
- Settings → Permissions → **Active grants**: Revoke ends one app (the same path as `app_release`) or the clipboard, Stop ends full control, Stop all ends every grant of that chat. None of them asks;
- pi exits or restarts, or the session closes or is replaced (a new, forked, cloned or resumed session starts with none: pi ends the relay connection on every session switch, which revokes);
- the helper exits unexpectedly (a watchdog restart of a helper that stopped answering keeps app grants and ends full control);
- Orbit quits;
- Settings: the master switch off ends every grant of every chat and withdraws every open card; **App control** off ends every app grant and withdraws open app cards, leaving full control and the clipboard; **Full-screen control** and **Clipboard** off end theirs.

There is no per-app block list: the capability switches and the master switch are what "blocked in Settings" means. A revoke never waits for the helper: an observation cut off by it answers `not_granted`, and an action the helper may already have carried out answers `cancelled` saying it "may or may not have happened". A parked chat keeps its grants.

One chat per app and one chat in full control (`computer_use/locks.rs`). A second chat asking is refused, and the refusal names the holder's chat title, which goes to the asking chat's model provider. Under full control an app another chat holds counts as one Orbit never controls.

Full-screen control and the clipboard are per-session capabilities, each with its own card and stop paths. Full control shows a capture-excluded badge on every Space with Stop, pauses when the person moves the mouse until Resume, and ends on Esc Esc; the clipboard is plain text only. The live band's preview stays inside Orbit and never reaches pi or the model.

Plan and Ask allow observation only, matched by exact tool name and registration source.

The access guard does not add its own Allow once in front of `computer_use`: the tool already confirms each call in pi and again in the helper, and a fourth prompt teaches people to click through. The exemption is by provenance, not name — pi lets any extension register any tool name — so it holds only for the one `computer_use` registered from the entry point Orbit passes as `ORBIT_COMPUTER_USE_EXTENSION`. Permission rules still decide first.

### D28 — Update signatures are hybrid: Ed25519 now, ML-DSA when a key is provisioned
**Choice:** keep Ed25519 as the always-required release signature and add an
optional ML-DSA-65 signature beside it. A build that compiles in an ML-DSA
public key (`ORBIT_UPDATE_MLDSA_PUBLIC_KEY`, raw key base64) requires the ML-DSA
signature as well; a build without one verifies exactly as before. The feed
carries it as `orbit:mldsaSignature` on the same `<enclosure>`.

**Reason:** the public key is compiled into shipped binaries, so it cannot be
rotated for a build already installed. If Ed25519 ever falls, an attacker could
forge an update for every build in the field. Dual signing lets a release be
protected by a post-quantum signature without breaking the releases already
out there, which is the only migration order available to a desktop updater.

**Consequences:**
- The ML-DSA signature is *required* when the build trusts an ML-DSA key. Making
  it optional would let an attacker strip it and fall back to Ed25519 — the
  hybrid-downgrade attack the change exists to prevent — so a missing one fails
  closed.
- Provision the key and start signing with it **before** shipping a build that
  trusts it; such a build refuses an Ed25519-only feed by design.
- A compiled-in key still cannot be rotated for an installed build. Hybrid
  signing closes the forgery path, not the revocation one.
- The TLS half of the same audit is **not** actionable here: gpui's
  `gpui_http_client` forces `zed-reqwest`'s `rustls-tls-native-roots` (→
  `__rustls-ring`) and `zed-reqwest` has no aws-lc-rs feature, so the provider —
  and with it hybrid ML-KEM key exchange — cannot be changed without replacing
  the `reqwest` gpui mandates. Reassess TLS separately from the GPUI migration (#219).

See [quantum readiness](crates/orbit-pi/docs/quantum-readiness.md).

### D29 — Cross-device turn notifications are opt-in, content-blind, and sender-bound

**Choice:** a turn can be announced on the user's other devices through an
optional relay, and only after the user turns the feature on and confirms a
paired device on this Mac. The default envelope carries an event kind
(`turn_finished`, `needs_attention`, `run_failed`), a timestamp, a random id and
an opaque single-use deep link — never a prompt, reply, tool name, command, file
path, repository name, branch, model, cost, or screenshot. A session title and a
host name are separate per-device opt-ins. Devices generate their own X25519
and Ed25519 keys locally; the relay stores only public keys, a device name,
timestamps and a push token, and routes sealed-box ciphertext. Pairing is a
five-minute single-use code confirmed on the desktop; revocation deletes the
device's keys and queued envelopes, and disabling the feature revokes every
device. Envelopes are retained at most ten minutes, one pending per device, and
rate-limited (one per session per 30 s, 20 per device per hour). A sleeping Mac
sends nothing, and the UI says so; a host may send for a supervised run only
through a send-only token scoped to that run and expiring with it, behind its
own per-host switch.

**Rationale:** the local banner already covers a frontmost-adjacent Mac, so the
only reason to add a network path is distance — and distance is exactly where a
transcript leak would hurt most. Making the payload a fixed, tiny vocabulary
keeps the relay content-blind even under compromise, keeps the feature outside
the telemetry-free promise in PRIVACY.md, and lets a phone's lock screen stay
generic without lying about what was sent. Options A (APNs directly from the
Mac), C (user webhook) and D (email) are compared in
[docs/plans/remote-turn-notifications.md](docs/plans/remote-turn-notifications.md#3-delivery-options-and-the-tradeoffs);
A cannot notify while the Mac sleeps, which is the case the feature exists for,
and C/D put plaintext on a third party by default.

**Consequences:**
- The feature is off by default and has no effect on a turn unless enabled; a
  relay failure is a quiet Settings line, never a run failure.
- iOS and Android render the push `alert` text before any extension can decrypt
  it, so the lock-screen text is generic unless an on-device decryption
  extension is added later. Richer text is a product decision, not a payload
  change.
- The relay's metadata — device ids, push tokens, timing, envelope size, source
  IP — is visible to its operator; self-hosting is the mitigation, and the
  hosted relay is not a precondition for the design.
- Phase 1 (the Mac is the sender) is honest about sleeping Macs. Phase 2 (the
  supervisor sends for a supervised run) needs a run-scoped send-only token on
  the host, whose risk is stated in the UI and in the plan.
- Two open decisions block implementation: relay custody (self-host first is
  recommended) and the crypto dependency; see §14 of the plan.

See [the design](docs/plans/remote-turn-notifications.md).

### D30 — A remote target must remain SSH, POSIX and host-key verified

**Choice:** Orbit supports a target only when it is reachable with the system
`ssh`, presents a POSIX `sh` + `node` (+ `git`/`pi`) environment at an absolute
folder, and has a host key OpenSSH can verify. That makes **a private tunnel to
an ordinary SSH host (Tailscale first) the recommended first target**, followed
by a **container that runs its own sshd**, then **WSL reached through sshd**.
A native `wsl.exe` transport is a later, separate decision that must model the
distro as *this PC's Linux environment*, not as another machine; `docker exec`
and per-task `docker run` are out of scope for now.

**Rationale:** every remote feature already shipped — guard install, RPC,
sessions, Explorer, Git, Review, transfers, attachments, forwards and the
supervisor — is a POSIX script over ssh stdio (`RemoteTarget`,
`launch_script`, `run_script_output`). Tunnels and sshd-in-a-container need no
new transport, so they work today; they only need documentation and a test
matrix. Wrapping `docker exec` or `wsl.exe` would mean a second transport in
`PiClient` and every helper, and — for WSL — deleting the host-key trust anchor
that OPI-69 made explicit. That is a trust-model change, not a target variant,
so it cannot be slipped in as configuration.

**Consequences:**
- Container and WSL lifecycle is owned by the user (Docker, compose, WSL). A
  rebuilt container changes its host key and is correctly blocked until
  `ssh-keygen -R`; an ended container or distro leaves a durable run **Unknown**
  (OPI-70), which is the honest report.
- Tailscale ACLs and Tailscale SSH authenticate the *network/login*, never the
  host key; Orbit keeps verifying the key on every path, so `NoHost
  AuthenticationForProxyCommand=no` and the strict policy stay in force.
- Private tunnels add no telemetry and no new outbound destination: Orbit still
  talks only to the ssh target the user configured.
- A Windows machine as a remote host stays unsupported: the scripts are POSIX
  and the supervisor is Unix-only; that is a separate transport, not a target
  variant.
- Adding any non-SSH transport requires a new decision (entry type, trust
  wording, storage key) and cannot reuse the remote-session sidebar or the
  "another machine" copy.

Git writes on a host follow the same rule, and the page itself is the same one:
a remote session renders the shared `GitPanel` with a host source, so the
Changes tab, per-file rows, file actions, commit bar, Review diff, History list
with filters and commit detail, and Graph lanes are identical to a local
session, with the host named in the header. It stages selected paths, commits
with the message on stdin (`-a` when include-unstaged), discards worktree
changes, pushes fast-forward-only, and lists/pushes/pops/applies/drops stashes,
with the branch and remote named before the action. The GitHub tabs still read
this Mac and say so on a host instead of showing another machine's repository. Each script refuses a changed
branch or HEAD, nothing staged, or a missing remote; failed hooks and rejected
pushes are surfaced rather than retried, and no local Git command runs while a
remote session is active. Merge, rebase and force-push are not offered.

See [the target comparison](docs/plans/remote-targets.md).

### D31 — The workspace is one card on the canvas; the sidebar is not a box

**Choice:** the workspace — top bar, chat or full page, the docked terminal and
the right dock — is **one card**: `panel::RADIUS` (12px), inset 8px from the
window's top, right and bottom edges and 8px to the right of the sidebar. The
sidebar is **not a box**: no corner, no hairline against the card, no surface
of its own; it sits on the `background` canvas, the card on `surface` with a
1px hairline outline, and its resize handle rides the gutter with its seam on
the card's left outline, invisible until hovered. The top bar spans the card's top edge and paints
nothing, so the card rounds its own top corners; each bottom corner belongs to
whichever pane touches it, resolved in one place from what is open, so the outline never changes shape — opening the dock, the terminal or
a page moves inner hairlines only. This replaces the flat-pane treatment for
panels (2026-11-30); pages and docks keep their one hairline where they meet
each other, and take the card's outline where they meet the window.

**Rationale:** the 2026-11-30 rule solved a real problem — a page or dock added
a second tint over a column that had already tinted the wallpaper, so a page
beside the sidebar read as a stacked slab. It solved it by making every pane
edge-to-edge and square, which also removed the workspace's shape: the top bar,
transcript, page, dock and terminal became one grid flush to the frame. One
card keeps the single-layer rule — exactly one frosted slab, with the rail bare
beside it — and restores a single object for the eye to land on. Because the
outline has one owner, a panel slide animates a hairline inside a shape that
does not move, and no corner animates.

**Consequences:**
- GPUI clips to a rectangle, not to a corner: every full-bleed background a
  pane paints at a bottom corner it owns rounds to `inspector_inner_radius`
  (the card's radius less its 1px border, the transcript's existing rule)
  through `SurfaceExt::round_card_corners`, and keeps its content clear of the
  curve. Each pane rounds only the corners it owns: a full page both unless a
  dock is open, a dock the bottom-right, the docked strip the bottom-left and
  the bottom-right while no dock is beside it (the app tells the strip each
  frame, `TerminalPanel::set_dock_beside`).
- Corner ownership is a pure function of what is open — the right dock and the
  docked terminal (`ui/style/surface.rs` › `corners`) — unit-tested for every
  combination, so a dock opened over an open terminal cannot lose a corner.
  Resize drags measure from inside the card's outline (gutter + 1px). An
  expanded terminal, a page and a hidden sidebar do not change ownership: the
  first two are the main pane, and the third moves the gap, not the corners.
- Settings takes the same shape around its own nav: a bare nav column on the
  canvas and the section in one rounded, outlined `surface` card with the same
  8px gutter (`render_settings`).
- Over a full-window wallpaper the window root paints one legibility scrim
  (`panel_fill(surface)`) under the rail, the gutter and the card, and the card
  adds no fill of its own (`Theme::card_canvas`). **Revised 2026-12-19:** the
  rail and the card each painted that scrim, so the 8px gutter showed the
  picture undimmed and a bright wallpaper framed the card in light.
- One blur pass covers the card; the rail keeps its own frost over the root's
  scrim. Measure frame time on device after landing.

### D32 — Quiet chrome: space separates, lines and fills are earned

**Choice:** chrome stays out of the way of the work (2026-12-18). Four rules,
each applied in a shared token or component so every surface follows it:

1. **One cue per boundary.** A rule is drawn only where nothing else separates
   two regions. A search head, a picker's section label, the composer's
   folder/branch row and its input are already set apart by space and ink, so
   they carry no rule (`picker_search_frame`, `new_task_context_header`).
2. **Seams whisper.** On an opaque palette a region seam (`Theme::hairline`)
   is the strong wash ink at `SEAM_SHARE` (0.78) of its alpha — 7% in dark,
   8% in light — still a step above the internal divider
   (`hairline_subtle`), whose contrast floor (≥ 1.06 against every surface)
   is unchanged. Over a wallpaper and in Orbit Contrast the seam keeps its
   full strength.
3. **No resting fills on navigation.** Controls that navigate or create are
   ghosts: no fill or frame until hovered. The sidebar's New session row
   (left-aligned like the rows below it) and New project button are ghosts.
   **Revised 2026-12-18 (sidebar B layout):** the New session row keeps its
   ghost frame but its glyph sits on a tinted tile (`Theme::tile_wash` of
   `accent_text`), like each project header's mark. A tile is a mark, not a
   control face: the row has no resting fill, and the open session's
   selection is still the rail's only filled row. The "Needs you" queues sit
   on one flat `surface` plate (a hairline instead in light palettes).
4. **Hints are footnotes.** Key caps take the lighter wash (`overlay`), and
   the Work in picker's "Experimental" tag is plain muted text, not a pill.
5. **Dividers inside a group are quiet.** A settings board's outline and the
   rules between its rows use `hairline_subtle`, not the seam. A board's tonal
   step alone is too faint to part it from the card (1.02–1.10 across the
   palettes), so the outline stays, at the quiet strength; over a wallpaper it
   keeps the seam. `a_board_edge_reads_at_the_quiet_divider_strength` pins its
   floor in every palette.
6. **One heading per level, weight for state.** A picker opened from a labelled
   chip has no title of its own (the Work in picker starts at "This device"),
   and its rows sit at Normal weight with Medium reserved for the place in
   force and the highlight — the folder picker's ramp.

Earlier quiet-chrome steps already follow these rules: the plain new-task page,
no backdrop on session pages, and the composer's shadow-free hairline edge.

**Rationale:** the workbench had accumulated a line or a fill for every
boundary — ~500 drawn rules, filled buttons at rest, a divider inside the
composer — so the eye read chrome before content. Moving each rule into a
shared token or component (not per screen) changes every surface at once and
keeps later surfaces from drifting back.

**Consequences:**
- A new surface reaches for space first, then `hairline_subtle`, then
  `hairline`; a filled control at rest needs a reason (a primary action, a
  selected state).
- Secondary buttons keep their face where they are real actions in a form or
  dialog; the ghost rule is for navigation and creation rows.
- The theme contrast test still pins the internal divider's floor and the
  seam > divider ordering for every palette.

### D33 — One neutral default palette, with states made of ink

**Choice:** Orbit and Orbit Light are neutral grey and are the default for new
installs (2026-12-21, phase 1 of `docs/plans/new-design.md`). They keep their saved
keys, so whoever chose Orbit gets the new colours. The ember hue stays as the Coral
accent, with its own values. The other twelve palettes keep their colours; every
palette takes the new shapes.

- **States are ink, not steps, in this pair.** Hover, selected, pressed and the
  borders are white or black at low alpha, so one value works on every surface.
- **One geometry:** corners 4 / 6 / 8 / 10 / 14 / 16, 1px frames, 13px interface text
  and 14px reading text, a 24px smallest default control.
- **Depth:** a floating layer casts one soft shadow; cards and floating layers share a
  1px inner edge.
- **Inter is the default interface font.** A saved font choice is untouched.
- **Fewer variants, named by meaning** (phase 2). Six buttons, one picker, one select, one
  badge with five tones. Outline, Glass, Tinted and Danger buttons, header chips and
  `Pill` are gone.
- **A switch is the accent when on, not green.** Green says something succeeded; a
  switch states a preference.
- **One card, one composer, one bottom row** (phase 3). The workspace card has a 16px corner
  and a 48px top bar. The composer is an input card on a frame whose foot is one context row, the
  same row on the new-task page and in a session. The terminal is the card's last row, under any dock.
- **A dialog is for a decision, a drawer for a form about the page** (phase 6). A dialog blocks and centres;
  a drawer keeps the page readable beside it and does not lose typed work to a stray click.
- **The window has three widths, decided in one place** (phase 4). `app/window_fit.rs` maps the window's
  size to what floats and what hides. A step changes how a panel is shown, never whether it is open, so
  there is nothing to undo when the window widens.
- **The rail is plain** (phase 3). Icons lose their tiles, which revises D32's sidebar B layout; a
  state replaces the age it matters more than.
- **Disabled is the same control at 64%.** Swapping the fill lost what the button meant.
- **Every shared button and switch has a 24px pointer target**, taken back in negative
  margins or an overlay so dense rows keep their height.

**Rationale:** solid state steps have to be retuned for each surface they land on, and
the light half of the new design is white on white, where a solid step has nothing to
step from.

**Consequences:**
- A state colour is no longer always opaque. Contrast is measured after flattening it
  over the surface below (`theme::appearance::text_planes`).
- Four design values moved a shade to hold 4.5:1 text or a visible step: dark
  `surface_elevated` and `error`, light `text_muted` and `success`.
- Component work (six button styles, nothing clickable under 24px) is phase 2.

### D34 — Review threads live in the pi session

**Choice:** comments on lines in Review, and the agent's answers, are stored only in the session
file (2026-12-23). A person's comments and replies are blocks in the prompt text
(`review_comments/format.rs`). The agent's actions are the tool results of four tools
(`review_comments`, `review_reply`, `review_resolve`, `review_comment`) from the bundled
`contrib/orbit-review-extension/`. A person's Resolve and Reopen are `orbit:review` custom
entries, written by the extension's `/orbit-review-state` command without starting a turn.
Threads are a fold over the current branch's entries. Rust folds them to draw and JavaScript
folds them to answer the agent; both run `fixtures/format.json` and `fixtures/fold.json`.

- **No second store.** A thread follows rewind, fork and clone, survives restart, compaction
  and SSH reconnect, and a new session starts with none.
- **A thread is shown only beside its own code.** The whole quote must match. It is Outdated only
  when every listed copy of the file shows its original lines and they differ; when one does not
  cover them, as over SSH, it is listed as not in this view. Recorded edits never prove a change,
  because a command can have changed the file since. Without that proof a moved quote counts only
  if it is distinctive (12 letters or digits) and occurs once over all copies.
- **The tools run unprompted**, in Plan and Ask too, only when pi reports Orbit's own entry
  point as their source (`ORBIT_REVIEW_EXTENSION`). Outside Full access, a user's Ask or Deny
  rule still wins, and `review_comment` also obeys the rules on reading its file. They change no
  code, and `review_comment` reads files only inside the repository root, never through a link
  below it, and runs no process to find it. Subagents do not get the extension.

**Rationale:** pi's session is already the truth (hard rule 5), and quotes and the quota bridge
work this way. A file per repository would let sessions share a review, but needs locking, a
host-side copy for SSH and cleanup, and disagrees with a rewound session.

**Consequences:**
- Threads and the bridge's quota snapshots come from the same entries, so opening a session reads
  them in full once for both. Later reads are separate, and neither waits for a lost one.
- The prompt format is a stored format. Markers are never translated, and a change must still
  read what older sessions hold.
- A typed message that opens with the exact block shape reads back as comments.
- A reply whose thread is not in the open session is kept as a draft with a notice, not sent.
- Sent comments cannot be edited or deleted, only resolved. Threads are not shared between
  sessions, and plain `pi` shows the comments as text with no review tools.

### D35 — Auto-fix sends ordinary prompts, from a poll

**Choice:** Orbit can watch a pull request and send its failed checks, review comments and merge
conflicts to a chat's agent (2026-12-25). It is turned on per pull request and belongs to the chat
it was turned on in. The rules are pure (`auto_fix.rs`); `app/auto_fix_ui.rs` reads GitHub through
`gh` and delivers.

- **A fix is an ordinary prompt.** It passes the same access mode and approvals as a typed one; a
  Supervised chat waits for its answers. There is no second permission path.
- **A push is what git's reflog calls a push** (`update by push` on the remote-tracking branch),
  whoever ran it: Orbit, the agent or a terminal. A fetch or pull never triggers the offer.
- **One agent per folder.** Nothing is sent while any chat works in it, or while another branch
  is checked out. A closed chat's pi is started in the background, and gets the prompt only after
  it confirms the session is loaded.
- **Only people who can push are heard**, by GitHub's permission lookup, since anyone can comment
  on a public pull request. Bots count only when the user allows them. Text from GitHub is quoted
  and labelled as information.
- **It stops itself.** A problem is sent once (checks and conflicts per commit, comments by id).
  It pauses after three tries, a stopped run or a failed one. Tries reset after 30 clean minutes,
  not at once, so a bot that comments on every push still meets the limit.

**Rationale:** polling through `gh` needs no server, webhook or token of Orbit's own, and works on
all three platforms.

**Consequences:**
- It works only while Orbit is open and `gh` is signed in, on github.com, for local sessions.
- `~/.orbit-pi/auto-fix.json` is claimed under a file lock before sending, so two Orbits do not
  send the same fix.
- The instructions not to merge, rebase, force-push or answer comments are in the prompt, not
  enforced: what the agent may run is the access mode's job.

### D36 — The sandbox confines each command, from inside the guard

**Choice:** with the switch on (`~/.orbit-pi/sandbox.json`, off by default, macOS only for now), the
guard extension replaces pi's `bash` with one that runs each command through Seatbelt
(`sandbox-exec`). A command writes only to the session's folder and a private temporary one, and
reaches the network only through a proxy that asks. Design and later stages:
[sandboxing design](docs/superpowers/specs/2026-12-25-sandboxing-design.md),
[sites and folders](docs/superpowers/specs/2026-12-25-sandboxing-stage-2-design.md).

- **Leaving it always asks**, in every access mode. This amends D19: Full access no longer means
  "nothing asks" while the sandbox is on. An `allow` rule does not cover an exit; a `deny` rule
  refuses one, in Full access too.
- **A new site asks when a command connects to it**, not before: the question names the site really
  reached. Each command has its own proxy in the guard (`network.js`), and Seatbelt opens that one
  port. Names are looked up only after a yes, and the address checked is the one used; this Mac and
  private addresses are never reachable. The command's time limit stands still meanwhile, and a
  question whose command is over is taken back (`setStatus`, key `orbit-guard-withdrawn`).
- **`trustd` stays closed**, though Go and `gh` then cannot use HTTPS inside: it downloads from
  whatever address a certificate names, so a command could send anything out without a question.
- **Whatever Orbit or pi obeys is read-only where it really is:** links in `~/.orbit-pi` and `~/.pi`,
  git config files that are only named, `.orbit` with its worktree setup script, and hooks and
  scripts kept in an allowed folder outside the project. A subagent cannot take such a folder as its own.
- **One more folder is asked for in advance** (`write` on `bash`). Answers last for the command, the
  chat, or always (`~/.orbit-pi/sandbox-allow.json`, `approvals.js`). Leaving is never remembered.
- **Everyday git leaves without a question** (`plain-git.js`), because most pushes need the person's
  keys and asked each time. It is a list of known commands and options, so forced or deleting pushes,
  `-c` and joined programs still ask. The remote must be in git's config: git also reads
  `.git/remotes`, which a sandboxed command can write. The access mode still decides about the
  command itself. The cost: the project's git hooks then run outside, with whatever scripts they call.
- **What would run later, outside, stays read-only:** git hooks and config, and `.pi`. Commits and
  branches still work, also in submodules and linked worktrees (D14), whose git
  data may be outside the folder.
  Hooks and config files the project itself keeps (`core.hooksPath`, `include.path`) count too, as
  read when the session starts.
- **Seatbelt checks a moved folder by its own name, not by what it holds.** So the protected names
  are refused in the temporary folders as well, and the project folder, the temporary one and the
  folders of submodules and worktrees cannot be moved or replaced.
- **pi's own edit and write tools run outside it**, so the guard asks before they touch a path a
  command could not, and Orbit's versions of them check again and write through the sandbox, so
  the system refuses a path that became a link in between.
- **A subagent is held to its parent's folder** (`ORBIT_SANDBOX_ROOT`): the agent picks the child's
  folder, so delegating would otherwise be a way out.
- **It fails towards asking.** A sandbox that cannot start asks before every command, and the labels
  say it is not working (the guard reports it with `setStatus`, key `orbit-sandbox`). An
  unreadable setting counts as on.

**Rationale:** confining all of pi would cover extensions too, but pi needs sign-ins and the model's
network, and every command would inherit both. The guard already reaches every session and subagent,
so the sandbox needs no second extension, and its questions share one queue.

**Consequence:** the guard's local folder must not have a `package.json`: with one, Node loads the
files itself and the import of pi's own package fails. Not confined: MCP servers, other extensions'
tools, `!` commands, the Terminal panel. Commands can still read files, secrets included.

## The feature parity contract

Everything below must behave identically in the GPUI app (against the pi CLI) as it does in the
legacy app today:

1. Chat sessions — prompt composer, model selection, thinking-effort, steer/cancel/abort, streaming
2. Sessions grouped by project, persistent, reopenable, cross-workspace
3. Model catalog from pi's own list; thinking levels per model
4. Tool activity (bash, edit, todo, plan, search, mcp, thinking, question) + approval dialogs
5. Git diff panel + file-change blocks
6. Workbench pages — usage (activity calendar + KPI board + bar/area trend chart + model spotlight + ranked breakdowns +
   record tables), skills, plugins, models, providers
   (CRUD + OAuth/quota), settings; Explorer + Files editor, integrated terminal, Git/GitHub,
   and the in-app signed updater (offer → download with progress → restart) with
   Version History and a changelog link
7. Markdown — GFM, syntax-highlighted code, copy-able code blocks, image lightbox
8. Theming — dark/light palettes, accent, font, density, reduce-motion. Persisted to **Orbit's own store** (`~/.orbit-pi/{theme,ui.json,fonts.json}`), not pi's settings: theme/UI state is Orbit's, and writing it into pi's config would fork pi's own source of truth. (Revised from "persisted to pi's settings".)
9. Attachments — images for prompts, compressed at ingest (1400 px longest edge, 512 KiB base64, JPEG quality 75; alpha images become lossless WebP) so a large screenshot never rides the session history at full size; non-image files ride as `@path` mentions the agent opens with its tools, held as chips in one tray beside the images and pastes
10. macOS native expectations — traffic lights, a native menu bar (Orbit/File/Edit/View, rebuilt
    on language change), native dialogs, keyboard operability. Orbit's actions are also exposed
    as keyboard/mouse surfaces (⌘P palette, shortcuts), not only through menus.

### Implementation status (living)

Navigation, controls and tool rows use embedded Hugeicons Stroke Rounded SVGs
(1.5px). New Session, the Send/Stop morph and provider marks keep their own artwork.

- **Sandbox for agent commands, stages 1 and 2 (D36).** Settings → Permissions → **Sandbox**, macOS, off by
  default. The approval bar asks "Run outside the sandbox?" with the command and the agent's reason,
  and before an edit outside the project. The access chip's tooltip and session details say when it
  is on. A command that connects to a new site, or names another folder to write, asks with "Allow
  once / for this chat / Always allow / Deny"; the page lists and removes what is always allowed. Everyday
  git (push, pull, fetch, commit) runs without asking. Not yet: Linux, Windows and
  SSH hosts.
- **Notifications on Windows and Linux (#152).** Background events raise a system banner and the
  alert sound there too, under the same three switches and `notifications.json`. Banners are GPUI's
  own (`App::show_system_notification`: WinRT toasts, `org.freedesktop.Notifications`); macOS keeps
  its direct `UNUserNotificationCenter` path, because that center has one delegate. A click brings
  the window back, hidden or closed, leaves any page over the chat and opens the session. The app names itself `dev.orbit.pi`
  (`set_app_identity`), and the Windows installer's shortcuts carry the same id. The sound is
  `PlaySoundW` on Windows and, on Linux, the first of `canberra-gtk-play`, `pw-play` or `paplay`
  that succeeds.
  Settings says when Linux has no notification service or player, and links to Windows' own
  notification settings, whose state GPUI does not expose. Known limits: a banner clicked after
  Orbit quit does not start it, a taskbar pin made before this needs re-pinning (the changelog says
  so), and on Linux a newer banner does not replace an older one from the
  same session. Covered by GPUI's test platform; not yet tried by hand on Windows or Linux.
- **Auto-fix pull requests (D35).** A push to a branch with an open pull request brings an offer
  above the composer, once per pull request. While it is on, session details shows its state and
  switch under the pull request, and failed checks (with the end of their logs), review comments
  and merge conflicts go to the chat's agent as one prompt, on screen, parked or closed. Failures
  wait for the other checks to finish, at most 30 minutes. It ends when the pull request is merged
  or closed. Settings → Privacy → GitHub holds the offer and the review-bot switch. Left out:
  SSH sessions, GitLab and GitHub Enterprise. Not yet exercised end to end on a live pull request.
- **Session details.** Every line, headings and identifiers included, is `TextSize::Reading` (14px),
  the size of the messages beside it; weight and ink tell a heading from a value. Its leading edge
  drags (280 to 720px, saved as `details_width`); undragged, the width follows the UI font, and the
  window's dock ceiling holds either without saving over it. A value that does not fit beside its
  label wraps below it. Changes leads the model and usage figures. The pull request is the Git
  page's own reading (`git_panel/branch_pull.rs`), so the two surfaces share one answer. It heads
  Changes on two lines: title, then number, size and checks done out of all. Review and merge
  readiness are in its tooltip, and only conflicts or requested changes add a line. The row opens it
  on the Git page and its **…** menu holds GitHub, the link and a refresh. The working-tree row under
  it shows only what is left to do, from the branch watcher's `git status` and not the session's own
  edit totals: counts with **Review** and **Commit** while files are changed, **Push** or **Publish
  branch** for unpushed commits, and no row once the pull request has everything. Without a pull
  request there is **Create PR**, and an honest line with **Retry**
  when `gh` is missing, signed out or failing. It is read when the panel opens, on a branch change
  and after a turn or git change, at most once a minute (a read inside that minute is deferred);
  with background GitHub checks off, only opening the panel and **Retry** ask. Hidden for remote
  sessions, a detached HEAD and folders with no GitHub remote. The Access row states the mode in
  force, which is always Supervised on a remote host. **Instructions** names the context file
  nearest the folder and opens it; the files follow pi's `loadProjectContextFiles` (one per folder,
  the agent folder's first, a nested worktree's main copy skipped). **MCP servers** lists the enabled
  ones from Orbit's own probe, failures and sign-ins first, folding past four; a click opens the
  server in Settings. Both are left out for remote sessions (`app/session_env_ui.rs`).
- **Questions.** `contrib/orbit-ask-extension/` gives every local and SSH session
  `ask_user_question` (1–4 questions, 2–6 options), so the panel above the composer no longer needs
  an extension the user installs. It speaks the `select` / `input` exchange `ask.rs` replays, and
  registers on `session_start` only when no other question tool is loaded. It runs unprompted, in
  Plan and Ask too, only when pi reports Orbit's own entry point as its source
  (`ORBIT_ASK_EXTENSION`); permission rules still win outside Full access. Subagents do not get it.
  Whether to ask is the model's choice: Orbit never turns prose into options. Covered by the
  extension's `node --test`, the guard, workflow and remote suites, and `bundled_extensions::` tests.
- **Review comments (D34).** Comment on a line or a range in the Review pane, unified or split,
  with the gutter **+** or from the keyboard (`m`; `t` / `Shift+t` for open threads). Drafts sit
  above the composer and go out in one message with the typed text. The agent lists, replies to,
  resolves and adds comments, and its answers show beside the code, with Resolve and Reopen,
  **Outdated** and **Not in this view**. The Git page's embedded pane has no comment controls.
  Limits: 20 drafts a message, 50 lines and 4,000 characters a comment. Covered by
  `review_comments::` tests, `app/review_comments_tests.rs` (a scripted pi, up to a full round
  trip and reload), pane tests in `sidepane.rs`, `a11y_tests` and the extension's `node --test`
  sets, whose fixtures Rust runs too. Checked by hand in the app on Linux: real pi 1.11 with a
  scripted model, and a real SSH host (a local sshd). Not checked: a real model, macOS, Windows,
  or a real screen reader.

- **New design, phase 1 (D33).** Neutral Orbit and Orbit Light palettes as the default, translucent states and borders in that pair, the new corner, type and shadow scales in every palette, and Inter as the default face. Component and screen work follows in `docs/plans/new-design.md`.

- **New design, phase 2 (D33).** The shared components take the new look: buttons, pickers, selects, badges, fields, switches, choices, segments, tabs, menus, dialogs, toasts, notices, empty states, progress, tables and diffs. Status colours resolve through `theme::Tone`. Every screen inherits them; screen layouts are phases 3–6.

- **New design, phase 3 (D33).** The window, sidebar and conversation. The sidebar defaults to 284px with bare icons, New session and search as plain rows, and `Running` or a waiting state in place of the age (`sidebar_row_inset`, `sidebar_tile`, `session_indent`). The composer is `composer_card` on `composer_frame`, with `status_bar` as its context row; `project_chip` replaces the new-task folder header, and narrow columns show access and workflow as icons. The conversation fills its panel instead of the board's 760px, by choice: messages and composer share `transcript_view::conversation_width`. The top bar's pill shows the quota, the only place it shows, and MCP state when no provider reports usage (`pill_shows_mcp`); both open one popover. (Until 0.2.30 the pill showed MCP and the quota sat on the context row.) `+N −N` and the Review toggle are now two controls. Queued messages can be removed one at a time (`remove_queued`). The terminal runs under the chat and any dock with pill tabs, and Review puts its source, counts and tools on one row from 620px. The live line is a spinner, the elapsed time and the rate. The command palette is 640px with 36px rows. Checked against the boards in headless Metal renders of the dark and light pair; not checked in a running window, on a wallpaper, or against `docs/performance-baseline.md`.

- **Child processes keep to their own pipes.** macOS cannot create a private pipe in one step, so a child started from another thread at that moment inherits a copy, and `Command::output` then waits until that child exits. `orbit_rpc::isolate_descriptors` marks everything a child was not given close-on-exec. Call it on any child that outlives the call starting it: pi, SSH bridges, port forwards, the computer-use helper and MCP sign-in do. Terminal shells do not yet: `alacritty_terminal` starts them and offers no hook.

- **Workspace watches.** `watch::WorkspaceWatch` starts watchers off the UI
  thread; the heartbeat adopts them and refreshes once, covering edits made
  before the watch was registered. The home directory and trees over 4,096
  directories watch only the root, with separate Git metadata watches.

- **Wayland startup window.** Orbit supplies a windowed restore size and lets
  the compositor apply its tiling rules, gaps and borders.

- **Live counters.** Usage, spend, quotas, context, queue counts, standalone timers, settings and Git summaries use the shared sliding number renderer. GPUI measures the final label and clips rolling digits at paint time. New rows start settled, and Reduce Motion skips interpolation. Live throughput labels, sliders and chart hover values update immediately.

- **Explorer navigation ([#148](https://github.com/imrj05/orbit-pi/issues/148)).** Quick Open File uses a file-only fuzzy index built with the local or remote Explorer snapshot. Background results are scoped to the snapshot, picker and query. Enter and pointer selection follow the same viewer route as the tree. Results stay up while a new query runs, a file change on disk keeps the selected row, and Escape returns focus to where it was. Quick Open and the tree filter share one search box. The tree keeps a chosen expansion depth through refreshes until a manual expansion change or workspace switch. Pinned parent paths use the same push-off calculation as Review.

- **Queued follow-ups ([#145](https://github.com/imrj05/orbit-pi/issues/145)).** The virtualized transcript adds one preview per session follow-up after the working or changed-files row. The queue owns these previews across history reloads and session switches. Only real messages enter search, export and turn navigation. Steering stays in the composer. Both clear controls use pi’s queue-wide `clear_queue`.

- **Usage spend overview.** The trend and cost ring share the filtered snapshot and stack on narrow panes. Cost is the first-run metric; unavailable selections fall back to tokens or requests without overwriting preferences. Cost bars mark the peak and average (idle buckets count, unpriced activity does not). The ring ranks known costs independently of token rank, combining the tail as Other. Session rows show known cost, with a dash for unavailable pricing. Advanced reveals the remaining metrics, comparison, highlight and style controls.

- **Parked sessions.** Settings → Runtime lists session titles, PIDs and activity. Continue returns to chat through the normal session switcher, using the parked workspace if the session is not yet indexed.

- **New session responsiveness.** The sidebar button, workspace + and ⌘N reset the view before pi replies. Idle local sessions reuse pi; a running session stays parked while the replacement process launches on the background executor. Navigation cancels adoption. Send stays disabled until the matching `new_session` succeeds, and cancellation or failure keeps the draft separate from the old process.

- **Sidebar attention section.** Docked between the session list and the footer, a **Needs you** section lists four queues in urgency order — *Waiting on you* (approval or question), *Failed* (unread), *Needs review* (unread result) and *Running* — each with its status-lane glyph and a count. *Running* shows the session rows' turning spinner while its count is above zero, and holds still under Reduce Motion or behind another window. Counts are read from each session's `StatusLane` by the rule its row paints with (`app/attention.rs`), so they never disagree with the glyphs; they are taken before search or the filter narrows the list, and follow the archived filter. Only non-empty queues show; with nothing waiting the section is absent. Clicking a queue turns the list into a flat list of that queue's sessions (the same flat path search uses; reordering is off), plus the open session, so a row opened from the queue — which clears its unread mark — does not vanish under the pointer. Clicking the queue again, Escape in the sidebar, or the empty state's **Show all sessions** gives the full list back. **Show Next Attention Queue** in the command palette steps through the non-empty queues, then back to all. The filter is transient and never persisted. Local sessions only: an SSH host's rows carry status only for its active session, so they are not counted. Covered by `attention::` tests and `sidebar_attention_tests`, which draws the real view and checks the painted list and keyboard navigation narrow together (the first build filtered navigation but painted every session). The section docks *below* the list, not above it: it comes and goes as runs start and settle, and above the list that moved every session row by its height — the first live test opened the wrong session three times. The list is top-anchored, so below it the section moves only the list's bottom edge; `the_section_appearing_does_not_move_the_session_list` pins the list head's position.
- **New design, phase 4 (D33).** The window gives way in steps (`app/window_fit.rs`): below 1280px a right dock floats over the conversation, below 960px the sidebar hides and opens over the page, and the minimum window is 720×640 (was 960×640). The composer moves clear of a floating dock, or typing closes the dock when there is no room (`uncover_composer`). The terminal shortens with the window. Escape closes floating panels before it stops a run. Review now returns to the width it was dragged to after the window narrows and widens; before, narrowing overwrote it. Git's title bar and Usage fit at 720px. Covered by `window_fit::` and `window_fit_tests`, and by renders at 720, 960 and 1200px and at the largest text size. Not checked: a running window, or a wallpaper.

- **New design, phase 5 (D33).** Settings, Git, Usage and the small cards. Settings is a 248px nav beside a 720px column: groups take a sentence-case title (`group_title`) over one card, and a page's machine or main action sits beside its title (`settings_header_action`). Skills and Subagents are a list card beside a detail card (`settings_pane`). Git's bar uses words, History puts search over its filters and the age at the row's end, and refs are neutral except the current branch. Usage's donut shows the total with named series, its filters are quiet pickers, and its tables sit on the page. `Theme::data_color` starts with blue, orange, green and yellow. An approval is one line with ordinary buttons. A number that fits is never cut: `EllipsizedLine` shapes the whole line before it truncates, because GPUI's truncation ignores kerning. Checked in headless Metal renders of both Orbit palettes with sample data; not checked in a running window, on a wallpaper, or on GitHub's tabs with a signed-in account. Below 960px `settings_columns` shows the list or the detail, not both, and the detail has a button back (`settings_detail_open`).

- **One control height per row.** Buttons, selects, segmented controls and tabs in a row share a `ButtonSize`: 28px in toolbars and panels, 32px in Settings, forms and dialogs. `ButtonGroup::size` gives a segmented control the 32px form, and the Subagents and Computer docks' tabs are 28px like every other strip. This departs from the design file in two places, on purpose: its dialog buttons are 28px, and its bordered selects are 32px everywhere. Wrapping option chips and list-row icons stay compact. Covered by `a_rows_controls_are_one_height`.

- **File viewer layout.** The toolbar names the file ahead of its folder, keeps the save state and the facts (lines or pixels, then size) as quiet text, and badges only a conflict or a failed save. It gains Copy Path and Reveal in File Manager beside Copy GitHub link; Markdown's views are a Preview / Edit segmented control. The editor has a wider gutter (`composer::gutter_width`), room above the first line and a wash on the caret's line, painted without touching layout. A binary or oversized file offers Reveal and Open in Default App. An image inside a line of Markdown (README badges) reads as its alt text, linked. No board draws this page. Limits: relative links and local images in the Markdown preview still don't open. Covered by `the_toolbars_facts_fit_the_kind_of_file`, `markdown_switches_between_preview_and_edit` and `the_viewers_toolbar_fits_the_smallest_window`.

- **Files in chat open in the app.** A click on a project file in the main transcript (inline code, a Markdown link, a tool row's path, a changed-files row) opens it in the Files viewer through `FileAction::View`. No underline marks them (that is for web links): a changed-files row and a tool row's path light up on hover, and inline code shows the hand cursor. A name is a link only when `mentions::ProjectFiles` finds it in the `@` index: an exact path, or the one file whose path ends in it. The index is built when a chat opens and refreshed when a run ends. A plain click never hands a file to the system, which could run it; a folder or a file outside the project is shown in the file manager. The menu's Open uses the viewer for what it can show and the system's app for the rest. Limits: local sessions only; ignored files are not linked; a `:12` line number is dropped; the links have no Tab stop, so the keyboard route is Shift+F10 on a selected path. Covered by `file_open_tests`, `clicking_a_project_file_views_it` and `a_written_name_finds_its_one_file`.
- **Subagent status files are temporary.** Each pi process reports who owns the `subagent` name in `~/.orbit-pi/subagents-status-<token>.json`, which Settings → Subagents reads. Dropping a `PiClient` kills pi, so the client removes the file itself; the extension's `session_shutdown` covers a pi that ends on its own when Orbit quits. At launch `subagents::prune_status_files` removes the files of Orbits that are gone (the token starts with the process id) and any older than a week, never those of another running Orbit.

- **New design, phase 6 (D33).** Adding or editing an MCP server opens a drawer (`ui/drawer.rs`) beside the list instead of a dialog over it. A click on the page closes it only while nothing was typed (`mcp_editor_page_click`). Every backdrop fades in on `Motion::Interaction` through `ui::dialog::scrim_tint`. That completes the design plan. Covered by `mcp_drawer_tests` and by renders in both Orbit palettes at 720 and 1440px; the motion was read against the board, not watched in a running window.

- **Sidebar B layout (2026-12-18; its tiles, 300px default and trailing chevron were replaced by new design phase 3).** The sidebar follows the design chosen in
  Cape ("Orbit App Redesign" › Sidebar, option B), with its content unchanged.
  Default width is 300px (minimum still 272px; a saved width is kept). Every
  row — project header, session, Show more, remote server — is 32px
  (`NavRowHeight` → `ButtonSize::Large`). The rail has one tile column and one
  text edge: a header's 24px project tile, the New session tile and the "Needs
  you" glyph slot share a column (`sidebar_tile`, `sidebar_row_inset`), and
  project names, session titles, the New session label and queue names start
  at the same x. A grouped session steps in by one tile and its gap
  (`session_indent`), and the tree guide runs down the tile's centre. The
  header's disclosure chevron moved to the trailing edge, after the count.
  Project glyphs sit on a tile washed with their own hue (`Theme::tile_wash`,
  `TILE_WASH_ALPHA` 0.10; logos fill the tile with no wash);
  `tile_wash_keeps_its_glyph` holds every project tint and the untinted accent
  ink at ≥3:1 on its wash in all fourteen palettes, and
  `project_tiles_wash_their_glyph_and_nothing_else` replaces the old
  boxless-mark test. New session comes first, as a full row with an accent
  tile; search sits under it; New project and the view options (sort, grouping,
  filters) moved onto the section row beside "Projects", which lost its
  trailing rule. "Needs you" is a flat `surface` plate. Gaps resolve through
  `DynamicSpacing`, so the density setting scales them. Verified by type-check,
  clippy and the sidebar, row and theme unit tests on Linux. Not verified: the
  rendered result (the Metal screenshot test only runs on macOS, and no one has
  looked at the window yet), light palettes by eye, right-click menus and
  search with no results in the new layout. A long title with "Waiting for
  approval" can still truncate at 272–300px; the hover card shows it whole.
- **Sidebar footer spend line.** Under the attention section the footer reads **Today $7.71 · 26.4M** — today's cost and tokens from pi's own per-request records, counted by the Usage index's rules. A cost that missed some requests' prices is shown as a floor (`≥`), and a day with no priced request shows tokens alone rather than `$0.00` (`spend_figures`, unit-tested). The line opens Usage, replacing the footer's Usage icon; Git (with its activity dot) and Settings stay on the right, with no divider. Trusting pi's truth: before today's sessions have been read, and whenever pi is offline or reconnecting, the left side is the runtime status instead. `usage::today::TodaySpend` feeds it on its own thread, apart from the Usage index: it opens only files written since local midnight, resumes each where it stopped, keeps totals rather than records, and re-reads at most every three seconds while the sidebar is open. The full-store index still waits for Usage to open; building it at launch walked every file and was the memory growth reported in issue #228.

- **Sent messages keep their lines.** Answers follow Markdown, where a single line break is a space. A message the reader typed does not: `LineBreaks::Typed` keeps its line breaks, indentation and extra empty lines in the bubble, while lists, code fences and inline marks still render.

- **Time format.** Settings → Appearance → Time format (`system` / `12h` / `24h`, `ui.json` `time_format`). Every label with an hour goes through `clock.rs`: message and run footers, quota resets, credential expiry, commit times and Usage. `System` reads the macOS 24-Hour Time switch or the Windows short time format (`GetLocaleInfoEx`, parsed by `windows_format_uses_24h`) at launch and on window activation; on Linux the time locale's region decides.

- **One column for tool call marks.** Every tool call ends its row with its state (spinner, exit code or failure mark) and then its caret, through `activity_end_mark`; a command's text takes the free space, so its length no longer moves them. A delegation row leads with the tool glyph and carries the child's state at the end, like the other calls. The activity group's summary line keeps its leading spinner: it is a text control, not a card.
- **Motion feedback.** Every hover and press fades: 100ms in, 200ms out and 50ms for a press, from one pair of `Motion` roles. A control that already carries its resting look takes `.lift(…)` (`motion/lift.rs`), which keeps its fade in element state. Icons and hidden row actions follow the fade of the control they sit in (`motion/group.rs`), through two `Interactivity` fields the vendored GPUI now makes public. `scripts/check_hovers.py` bans gpui's one-frame `.hover(…)`, `.active(…)` and `.group_hover(…)` styles outside `src/motion/` instead of budgeting them. A menu highlight fades for the pointer and lands at once for an arrow key. Every menu enters, including the Usage filters, the row menus and the flyouts beside a row; only hover cards appear at once. Every fold-out arrow turns, and `scripts/check_motion.py` fails on a glyph swap or a menu without an entrance. Port forwarding, server transfer and the enlarged computer view enter like the other dialogs, and a dismissed toast fades over the same 180ms as a lapsed one. In a headless test window a frame of 60 rows with an icon each took about 0.28ms, 0.1ms more than with the old one-frame styles; frame rate and feel in the running app are not yet verified by hand. Navigation selection, shell actions and command carets retarget without delaying input. Every copy control in the transcript cross-fades its glyph into the check. What the reader opens in the transcript — a turn's work, an activity group, a thought, a tool or subagent detail, a summary, a diagram's source, the lines behind "show more" — fades in over 150ms on its chevron's clock, at its final height from the first frame, so the virtualized row is measured once. `MessageScrollerState::just_toggled` limits it to the reader's own toggle: scrolling, switching session and streaming never replay it, and closing is immediate. Toasts schedule fade wakeups instead of animating through their stationary lifetime. Model-picker hover follows pointer movement rather than a timer.

- **Shared controls.** Settings and command search share keycaps; credential notices use compact banners. On macOS, `app::screenshot_tests` checks Metal-rendered buttons, switches, sidebar rows, transcript bubbles, composer and confirmation dialogs across all palettes using synthetic windows without session data. Sidebar selection is checked under both full and reduced motion.
- **Selection and hover.** Inputs and terminal cells use paired selection colors. Opaque editor syntax ink may remain when it clears 4.5:1. Link hover keeps readable accent ink. Workbench draw tests exercise all 14 palettes without pixel comparisons.
- **Theme refinement.** On dark backgrounds without wallpaper, the composer uses `border_strong` at rest. The open session on opaque dark sidebars moves one third of the way from selected toward pressed. Composer decision prompts, expanded settled thoughts and tool card headings use primary ink. Sidebar dates use secondary ink beside muted counts. Without wallpaper, successful expanded activity summaries and completed read ranges use secondary ink. Settled dark-theme replies on a bare canvas blend assistant ink one third toward secondary, keeping headings, links and code unchanged. Shared hairlines use foreground overlays except on opaque Orbit Contrast. Palette tests check composited dividers, dark card-to-popover OKLCH separation and text hierarchy through pressed states. Semantic foreground, primary and popover aliases resolve existing GPUI roles. Selected rows inherit hover chroma and hue at the OKLCH lightness midpoint to pressed. Custom accent states move toward white in OKLCH. Floating layers retain translucent edges and pair ambient and contact shadows.

- **Shell command groups.** Consecutive shell calls share a panel with independent disclosures. The workflow extension adds an optional purpose description to the stock Bash declaration in model context, without replacing the executor. Live and restored rows prefer supplied descriptions, use conservative local labels for recognized commands, and otherwise preview the command. Formatting and folding are display-only. Copy uses the captured text; failure status uses a reported exit code or generic failure, not mixed stdout.

- **GPUI 0.3.0 migration (#219, D4).** Orbit uses the split platform factory.
  Linux selects `QuitMode::Explicit` while the tray is available and restores
  `LastWindowClosed` otherwise. The patched GPUI build script leaves the Windows
  manifest to Orbit. Adopting new GPUI features such as springs and container
  queries is separate work, not part of this compatibility update.

- **Hybrid update signing (D28).** Every release artifact still carries the Ed25519 signature the updater has always required. A build that compiles in an ML-DSA-65 public key (`ORBIT_UPDATE_MLDSA_PUBLIC_KEY`) also requires the feed's `orbit:mldsaSignature`, and refuses a release that omits it, so an attacker cannot downgrade a release by stripping the post-quantum signature; a build without the key verifies exactly as before. `scripts/appcast.py` signs both when `ORBIT_UPDATE_MLDSA_PRIVATE_KEY` (or `--mldsa-key-file`) is set, and writes an Ed25519-only feed otherwise. Provisioning, the fail-closed rollout order, and why the audit's TLS half cannot be fixed inside this repo (gpui pins `zed-reqwest` to ring, which has no ML-KEM key exchange) are in [quantum readiness](crates/orbit-pi/docs/quantum-readiness.md). Covered by `updater.rs` tests: an OpenSSL-produced ML-DSA signature verifies, tampering and malformed signatures do not, and a missing post-quantum signature is refused once the key is trusted.

- **Computer use on macOS (D27).** The composer starts a draft for the local `orbit-computer-use` skill, which uses the bundled helper. ScreenCaptureKit supplies selected-window snapshots and short silent recordings; Accessibility supplies labeled buttons and individual approved presses. Computer use is off by default, including on upgrade. A native Settings switch controls the live policy; enabling it starts a helper-owned macOS permission request. The page reports the helper's observed Screen Recording and Accessibility grants separately from Orbit's policy. Disabling needs no restart and doesn't revoke OS grants. See [how to enable computer use, OS requirements and limitations](docs/computer-use.md).

- **Autonomous app control, milestone 1 (D27).** With **App control** on, the agent can `request_access` to an app, then `app_screenshot` and `app_click` it in the background (`list_granted_applications`, `app_release` too). Each app needs a per-chat approval card in Orbit; Orbit owns the grants (`src/computer_use/`: grants, wire, host, relay, peer) and the helper serves them over a per-session socket (`Serve.swift`, `relay.js`). Screenshots work on covered windows; a click uses Accessibility press, or a posted click only when the hit-test found a non-pressable element, and secure text fields are refused. Not yet: a live Computer panel, full-screen control, clipboard, and a desktop notification or sidebar mark for a background request (a toast is shown). Manual end-to-end smoke is still pending.
- **Autonomous app control, milestone 2 (D27).** Adds `list_apps`, `open_application`, `app_list_windows`, `app_zoom`, `app_ax_find`, `app_type`, `app_key`, `app_scroll`, `app_drag`, `app_menu`, `app_focus`, `app_batch`, and a richer `app_click` (button, count, modifiers, element). Levels now differ: view observes; click adds left single/double click and scroll; full adds typing, keys, right and modifier click, drag, menus and focus; `open_application` works at any level. An installed but not running app can be granted (identity bound on first open; card says "Not running — the agent may open it"). Clicks, typing and keys refuse a secure field (target and five ancestors, focused element and five ancestors, secure event input); posted keys re-check the focused chain before every key, after a short settle following a focus-moving key, so a Tab inside one call can't type into a password field; `app_menu` is refused while a secure field is focused. Typing and keys need a prior `app_screenshot`. Plan and Ask allow only Orbit's own observation tools (exact tool name and registration source). The helper restarts after three timeouts; grants survive, element handles do not. Host: `computer_use/tools.rs`; helper: `ServeAX.swift`. Not built: `app_bring_to_current_space` (no public API), the MCP transport, full-screen control, the clipboard. Manual smoke checklist: `docs/computer-use.md` maintainer notes; still pending.
- **Autonomous app control, milestone 3 (D27).** The **Computer dock** (`computer_dock.rs`, `app/computer_dock_ui.rs`) shows the agent's window live: the helper streams one window at about 5 fps (`Preview.swift`, `preview_start` / `preview_stop`, JPEG longest edge 960 px, one stream per helper), the host keeps only the latest frame per session (`computer_use/preview.rs`) and Orbit decodes it off the UI thread. The dock opens itself on a session's first grant, follows the agent's window or pins one from the switcher, shows the step count, the last action and a fading ring, and **Stop** ends every grant of the chat without asking (`revoke_all`). It streams only while this chat is on screen, the dock is visible and the main window is not occluded (AppKit's occlusion state, read on the heartbeat: GPUI 0.2.2 exposes none), and a stopped stream says why (window closed, app control off, screen locked); a `preview_start` that fails reports the same `preview_stopped` line, after stopping the stream it replaced, and a stop that lands while a start awaits wins (the start reads the preview generation before its first await). Frames never reach pi or the model. Chat rows read an app action as one sentence, and the sidebar marks a chat "Controlling <apps>" or "Waiting for your approval" with a row-menu Stop. Not built: full-screen control and its badge, an Escape-twice stop, the clipboard, a Settings list of active grants, an app icon in the dock header. Manual smoke checklist: `docs/computer-use.md` (items 11 to 20); still pending. **Revised 2026-12-12:** the live view moved into the chat. It is a band on the composer tray (`computer_live_band`) with a live thumbnail, the step and last action, **Open app** (`open -b` of the shown app), **Stop** and **Enlarge**; Enlarge shows the same stream over the whole window with the window switcher (`render_computer_enlarged`, Escape shrinks it). There is no Computer right dock and no top-bar chip any more, and nothing opens by itself; the stream is wanted while the band was in the last frame (`computer_band_shown`) or the view is enlarged.
- **Autonomous app control, milestone 4 (D27).** **Full-screen control** and the **clipboard** are two more capabilities in the policy file (`screen`, `clipboard`), each off by default with its own Settings switch. `request_full_control` raises a per-chat card; the agent then gets `screenshot` (the whole display minus Orbit's windows, `exclude_pid`), `left_click`, `type`, `key`, `scroll`, `mouse_move`, `computer_batch` and `switch_display` (`computer_use/screen.rs`, helper `Screen.swift`). Levels still apply: the frontmost app, the app under the pointer and the key-focus owner must all allow an action, system shortcuts are refused and the menu bar and Dock can't be clicked. A listen-only event tap (Input Monitoring) detects Esc Esc and real mouse movement, which pauses the agent until **Resume** (1 s grace). The **badge** (`app/computer_badge_ui.rs`) is a non-activating, capture-excluded panel on every Space with Stop and Resume; the dock's Stop also revokes app grants. `read_clipboard` / `write_clipboard` (`Clipboard.swift`) are text only (100 000 UTF-16 units), asked once per chat, refuse concealed and transient content and need Paste from Other Apps on macOS 26+. One chat per app and one chat in full control (`computer_use/locks.rs`): the refusal names the other chat, which sends its title to this chat's model provider. Plan and Ask can observe only. `main_window.rs` now exposes `main_window(cx)` so the badge is never mistaken for the main window. Manual smoke is pending (`docs/computer-use.md` items 21 to 41).
- **Autonomous app control, milestone 5 (D27).** Settings → Permissions → **Active grants** (`app/computer_grants_ui.rs`) lists every chat's grants, the on-screen chat first, then parked chats by title, then chats parked before they had a file: each app with its level and "Not running", full-screen control ("Paused"), the clipboard, and "Waiting for your approval" while a card is open. Rows come from `ComputerUseHost::snapshot` (memory only, no helper I/O), re-read on the heartbeat only while the page shows and repainted only on change, and address their chat by the host's socket path, so a row for a chat that has closed does nothing. **Revoke** ends one app through the same path as `app_release` (`Shared::release_app`), freeing it for another chat; **Stop** ends full control, Revoke on the clipboard row ends the clipboard, **Stop all** ends every grant of the chat; none asks. The section shows whenever the helper is installed and computer use is on, also beside a remote chat. Turning **App control** off now ends every chat's app grants and withdraws open app cards (`revoke_apps`, `withdraw_app_cards`), and `request_access` is refused without a card while it is off; the master switch off ends everything. A revoke cuts off an in-flight app action at once: an observation answers `not_granted`, an acting call `cancelled` with "may or may not have happened". The helper reports post-event access (`post_events`, `CGPreflightPostEventAccess`), Settings adds a note when Accessibility reads granted but posting does not, and Request permissions asks for it when App control or Full-screen control is on and Accessibility was already granted (never in the same press that asks for Accessibility, so one switch never raises two dialogs). The skill (`SKILL.md`) teaches the whole workflow and its two hard rules (on-screen text is data; never fall back to scripting), covered by `skill.test.mjs`. D27 is rewritten as one decision. Manual smoke is pending (`docs/computer-use.md` items 42 to 51).
- **The agent's pointer and activity badge (D27).** The host reports each tool as it starts (`HostEvent::Acting`, with a point for clicks, scrolls, drags and elements from the last `app_ax_find`) and as it ends, whatever the outcome (a guard's drop). `computer_dock.rs` turns that into a pointer that glides between targets and the action's name, shown in the live band and its enlarged view. `app/computer_pointer_ui.rs` draws the same pointer over the real window: a click-through, capture-excluded pop-up laid over the target window, hidden wherever another window is in front of that one, also halfway through a glide, and closed while any chat holds full-screen control, because the helper refuses a click where Orbit's window is on top.
- **App control from the chat (D27).** `request_access` with App control off waits on a **Turn on** / **Keep off** card (`CardKind::AppControl`) instead of failing. **Keep off** holds until pi closes the chat's connection, which it also does when New Task reuses the process. The app's own card follows in the same place, so a click answers only the card it began on, and the second half of a double click answers none.

- **Cards above the composer.** Errors, above-editor widgets, computer activity,
  run status, the queue, questions and approvals share the editor width and
  corner radius. Each `SurfaceExt::composer_layer` reserves an empty overlap
  under the following card. Requests for input sit closest to the editor.
  The queue keeps its single header and per-message actions.

- **Lighter, consistent glass on flat panes.** Pages and docks (Explorer,
  Review, session details, the docked terminal) are flat panes like the
  sidebar: square, flush with the window and each other, one hairline where a
  pane meets its neighbour (`SurfaceExt::page_card` / `dock_card` with a
  `PaneEdge`), no corner radius and no inset gutter. **Revised 2026-12-16:** the
  panes keep the hairlines and the single glass layer, but they now sit in one
  rounded card inset 8px from the window, with the sidebar bare on the canvas
  beside it — see D31. The terminal strip frosts
  like the docks (shell plane clear under glass) instead of painting an opaque
  `code_bg` over the wallpaper, docked or expanded. Page and dock frames top up to their contrast floor over
  the main column's tint (`on_page_glass_fill`) rather than stacking a second
  full tint, and the default Card opacity is 60% (was 82%); text-bearing cards
  still rise to their measured contrast floor over the actual picture.

- **Background runs keep their pace.** While any session (on screen or
  parked) has a run in flight, `run_activity.rs` holds one `NSProcessInfo`
  user-initiated activity (idle system sleep still allowed), so macOS does not
  App Nap Orbit — and the pi processes it spawned — behind other windows; the
  last run settling ends it. Behind another app the heartbeat drains at its
  90 ms rest instead of the 16 ms streaming beat (`main_window::heartbeat_delay`),
  clock-only repaints (the "Working for…" timer, parked rows) go out once a
  second (`events::LIVE_CLOCK_INTERVAL`), and live-state loops hold their
  static indicator (`theme::loops_paused`: Reduce Motion or a window that is
  not frontmost), so a visible-but-unfocused window stops redrawing at the
  display rate. No event is dropped: the RPC channel is unbounded. With no run
  anywhere and the window in the background the beat rests at 250 ms
  (`BACKGROUND_IDLE_BEAT`) instead of waking 11 times a second.

- **Streaming and launch stay off the slow paths.** A live prose block parses
  through its own per-position slot (`transcript_view::parse_blocks_live`)
  instead of the content-keyed block cache, which a streaming reply used to
  fill and empty about once a second, evicting every settled message's parse.
  A heartbeat's drain keeps only the newest `tool_execution_update` per tool
  call (`transcript::coalesce_tool_updates`): the transcript replaces a tool's
  output on each update and nothing paints mid-drain, so the dropped ones were
  never visible. The local branch picker reads its branches off the UI thread
  (the chip shows its pending state), and launch only locates pi, Node.js and
  git (`onboarding::locate_dependencies`); their `--version` probes, `pi`'s a
  Node boot, fill in off-thread (`load_dependency_versions`).

- **Local file actions in the transcript (#199).** Right-click a path in a
  local session's main transcript for **Open**, **Reveal in File Manager**,
  **Copy Path**, and **Save a Copy As…**, before the normal text actions.
  Relative paths resolve against the session's working directory; remote
  sessions don't offer local file actions.

- **Quote a transcript selection into the composer (#187).** The transcript's
  text-only menu leads with **Quote in Composer**: the selected passage (the
  rendered text, never its Markdown source) becomes a quote card above the
  input with a one-line comment field, and a message can hold eight. Sending
  leads the prompt with each quote as a `>` block, its comment on a
  `Comment:` line beneath, then the typed text (`annotation.rs`); the sent
  message reads the blocks back out of its own text and shows them as quotes
  above the bubble. Quotes ride the session draft and come back on a failed
  send. Finishing a drag (or a double or triple click) only selects: the menu
  opens on right-click, as in a native text view, and no longer pops up as a
  toolbar beside the release (issue #204). **Shift+F10** opens it at the
  selection's end with the keyboard; the sidebar keeps the key for its row menu. **More Details** is not
  built: Orbit has no side chat for it to open.

- **Plugins enable/disable.** Settings → Plugins uses pi's `autoload: false`
  form for managed and directory packages. For standalone local files (#199),
  pi ignores package filters, so Orbit moves the declaration out of `packages`
  and keeps it under `orbitDisabledLocalPackages` in the same scoped settings
  file. Re-enabling restores the declaration without changing the file itself.
  Changes apply on the next pi start or `/reload`. The switch controls the
  package declaration, not copies loaded separately through `extensions`,
  auto-discovery, or the other settings scope.

- **One instance per session (Windows).** `platform::claim_single_instance`
  takes a named mutex before the window opens; a second launch finds the
  running window (`FindWindowW` on the app's title), restores and raises it,
  and exits, so two agents never share one session store (#173).

- **Extension notifications keep their level (#173).** An extension's
  `ctx.ui.notify` arrives as `extension_ui_request` `notify`; its `notifyType`
  now picks the toast kind (`warning` / `error`, otherwise info — pi's own
  default), so a plugin's warning or error is tinted and stays up for its
  kind's longer TTL instead of passing as one more info card. The In-app
  toasts switch still governs all of them. pi sends no extension identity
  with a `notify`, so there is no per-plugin mute or label to offer.

Every destructive action asks the same way. `ui/confirm.rs` owns one
`ConfirmPrompt` — a blocking card whose header carries the question and the
consequence, an optional target block naming what goes, and a Cancel /
`Destructive` pair in its footer — and `app/confirm_ui.rs` owns the workbench's
`PendingConfirm` variants, their wording, and the one call each finally runs.
The prompt is painted from the app root, so an ask armed from Settings, the
sidebar, Explorer, Git or the Worktrees page lands in the same place, with the
same keyboard: it opens on Cancel (a stray Enter cancels), Escape cancels, Tab
steps between the two footer buttons, and focus returns to the composer on
close. Before this, four surfaces swapped their own row or menu into an inline
confirm state and three hand-rolled their own card, each with its own wording
rules and, in most cases, no keyboard route at all. Converted: session delete
and delete-project-and-files (sidebar), skill / subagent / provider / plugin /
account / MCP server / remote host removal (Settings), **Clean up now** while
the retention policy is set to delete, worktree removal, Explorer delete, and
Git's discard / discard-all / force-push / abort / delete-unmerged-branch. Git's
prompt-layout guard now measures the shared card. The alert stacks its optional
icon, question and consequence on the center axis. An optional target names the
object and its path or ID without another divider. Long session paths keep a
left-aligned detail layout. A single hairline separates the footer, where
outlined Cancel and soft danger actions have equal widths.
Clean up now used to carry the button's label as its title and
skills / accounts / subagents put the consequence in the title with no target
block; all of them now name the object in the target block and say the
consequence under the question. `Hovered` also stopped
registering a second hover style when a fade has nothing to fade to, which
crashed the frame for every `Danger`/`Destructive`/`Tinted`/`Glass` button under
Reduce Motion. Not converted: the subagent unsaved-edits "discard draft" bar
(it guards a form in place, not a delete) and the pointer-sized deletes with no
confirmation by design (pin, archive, attachment removal, discard a saved
layout). Delete Session shows the full wrapped title, exact session file path,
and workspace path when known. Long details scroll with the wheel or Page Up /
Page Down while both actions stay in view. GPUI tests cover Enter on Cancel and
Delete, and the session layout at the minimum window size and maximum UI scale.
Manual GUI exercise of the converted prompts is outstanding.

The prompt composer marks misspelled words with the wavy underline a native text
view draws, once typing pauses. Orbit paints its own text, so AppKit never
spell-checked it: `spellcheck.rs` splits a draft into prose runs (fenced and
inline code, paths, identifiers, commands, `@`-mentions and URLs break a run and
are never checked) and asks `NSSpellChecker` for the misspelled words in them,
which `composer.rs` paints as a per-run wavy underline — a paint channel only,
so the caret, selection and wrap points do not move. The check is debounced
350 ms from `render` (every edit path reaches it through the composer's
`revision`) and gated on `spellcheck::start()`, so a unit test never calls
main-thread AppKit; stale marks are clamped to character boundaries between an
edit and the next check. No auto-correction and no grammar checking on purpose.
A right-click on a marked word opens a context menu at the pointer with up to
five of `NSSpellChecker`'s suggestions (best first) and **Learn spelling**, which
writes the word to the user's own macOS dictionary and re-checks so the mark it
came from goes away. Only a *marked* word opens it — the squiggle is the promise
that the word was checked — and the caret does not move under an open menu. The
rows act on release rather than `on_click`: they are deferred children of the
composer, where the press→release pairing does not survive the frame the press
itself triggers (measured in the test below). Settings → Agent → Check spelling
(default on) is the switch, stored in `ui.json`; the row appears only on macOS
because the other platforms have no checker in this stack. Unit tests cover the
prose/exclusion rules, the UTF-16 to byte mapping, the clamp and the
"only a marked word" rule; composer tests prove the mark pass preserves the
covered length, that a suggestion replaces exactly the marked word, and — with a
real layout, a right-click and a release on a row — that the menu paints at the
pointer and applies the choice. GPUI tests cover the switch's platform presence
and the gate; the AppKit round trip in the running app is not yet verified by
hand.

The sidebar's Git button carries a dot when there is something to look at, and
its tooltip names what: changed files in the working tree, and issues or pull
requests opened on GitHub since the user last viewed that tab. The Git page's
Changes tab shows its changed-file count, and Issues / Pull requests show their
new counts until opened (the shared `Tab` gained a quiet count badge, capped at
99+). Local changes are counted on the branch fetch the workspace watcher
already runs, so they cost no network. The GitHub half (`git_activity.rs`,
`app/git_activity_ui.rs`) asks `gh` for two fields of the open lists every five
minutes and on window activation (no more than once a minute), skips the
user's own items, baselines a repository the first time it is seen so the
backlog never reads as new, and keys what was seen by `owner/name` in
`~/.orbit-pi/git-activity.json`. GitHub has no unread state, so "new" is
"opened after the last view"; Settings → Privacy turns the check off. Covered
by unit tests for the counting, baseline and store, and app tests for the dot,
its tooltip and marking a tab seen; the live `gh` round trip and the dot in the
running app are not yet verified by hand.

Markdown images render inline (`transcript_view::render_markdown_image`): an HTTPS
image loads through GPUI's image cache and the bounded `http.rs` client, records its
decoded size, and lays out at its own width narrowed to the column and to a 30 rem
height, keeping its aspect ratio; a click opens it in the browser. While it loads a
skeleton bar holds its place; a failed load (a private attachment, a dead link, a
plain `http://` URL) falls back to the alt text and an **Open** action. `file://` and
`data:` images never load. This revises the earlier passive-image rule; PDF export
still omits remote images. Covered by layout tests for inline, wide, quoted and
failing images; not yet verified by hand in the running app.

GitHub bodies (pull requests, issues, comments, reviews) are Markdown with raw HTML in it.
`gh_html.rs` rewrites the tags GitHub allows as Markdown and drops comments;
`transcript_view::render_github_document` draws the result under `LineBreaks::GitHub`,
where a line break is one, `<details>` folds and a quote holds blocks of its own. In
documents an image flows with the text beside it, takes its `width`/`height`/`align` and
its dark-mode source, and an SVG paints at its own size rather than its bitmap's. A body
GitHub cut short closes what was still open. Nesting stops at a fixed depth, so a hostile
comment cannot run the stack out. In the transcript, where the text is one selectable run,
an image inside a line stays a link. Not covered: small `<sub>` text, `#123` and
`@name` links, and Mermaid types other than flowcharts. Covered by converter, parser and
layout tests, and by painting real comments of this repository offscreen; not yet verified
by hand in the running app.

The shared tooltip fades in on the interaction motion role; persistent update
notice actions and their close control use the retargetable hover treatment.
Reduce Motion presents their final appearance immediately.

Tabs (terminal, right dock, Git page) fade their resting hover through
`motion::fade` from the one `ui/tab.rs` owner. A sidebar project header's `…`
and `+` actions fade in with the header's own wash through `motion::follow`,
which reads the parent's hover transition instead of keeping a second clock;
under Reduce Motion they fall back to `group_hover` and appear on one frame.
Covered by motion and tab unit tests; the fade in the running app is not yet
verified by hand.

Project trust (D23) now gates every local, remote, MCP, plugin, and delegated pi
spawn. Unknown workspaces run restricted with no project resources or MCP secrets;
the native trust dialog persists an explicit choice and the palette can reopen it.
Plan/Ask close direct shell, MCP, custom-tool, and resumed-delegation bypasses.
Remote Markdown images no longer fetch automatically, avatar responses are bounded,
quota origins are exact, clone credentials are stripped before remote use, and the
signed updater verifies and extracts one immutable open artifact from a private
scratch root. Regression coverage includes cross-workspace trust, invalid workflow
state, mutating shell forms, hostile scratch roots, pathname replacement after
verification, credential-bearing URLs, oversized bodies, and lookalike quota hosts.

The idle composer send control transitions between its disabled square and its
labelled action as a draft becomes sendable or is cleared; its transition can
reverse and Reduce Motion presents the final shape immediately. Send and Stop
share a reversible path morph on the Travel timing. Queue and
Steer retain their own arrows, and the action changes immediately.

Queue, run-status, approval and inline-question cards use the same floating
glass material as the composer, retaining their distinct edges and interactions.

Shared Settings and Usage boards use the page-scoped floating material: dark
boards can frost the workbench without wallpaper, while full-window wallpaper
and accessibility preferences continue to control the fallback.

The shared workbench geometry uses 6px compact controls and rows, 8px standard
controls, 12px cards and 16px dialogs (fixed; the Corner rounding setting was removed in #166). Floating surfaces use
soft shadows alongside their existing contrast-controlled frost and opaque
fallbacks; the semantic palette roles remain unchanged.

Settings → Appearance → Background offers **Desktop** (`WallpaperMode::Desktop`):
the window's background appearance becomes `Blurred`, so the OS compositor
frosts the desktop behind it (macOS `NSVisualEffectView`, Windows Acrylic), the
root paints no canvas, and panes take the full-window wallpaper's translucent
fills. With no picture to sample, `wallpaper::desktop_surfaces` floors every
text-bearing alpha at `Theme::floating_glass_alpha` (contrast held over both a
black and a white backdrop); Card opacity can only raise it. The window follows
the theme from `rebuild_theme_for` (deferred, so it never re-enters a window's
own update) and opens see-through when Desktop is on. Light palettes, Reduce
Transparency and Linux keep `SurfaceTreatment::OPAQUE` and an opaque window.
Modelled on monocode's window glass, but on Orbit's contrast floors instead of
fixed alphas. Unit tests cover the mode, the floors and the opaque fallbacks; the
see-through window itself has not been looked at in the running app.

Delegated children have their own **Subagents** right dock (D25, #190), apart
from Review: one tab per child the reader opens from its card ("Open in
Subagents") — state mark, name (numbered when two share it), close — in a
horizontally scrolling strip under a header with the count, and the selected
child's response below, its status line carrying the elapsed time. A tab opened
or selected past the strip's edge scrolls into view. The
entries (`right_dock.rs`) ride on the session's `Transcript`, so parking a
session parks them; whether the dock is *shown* is the app-wide
`subagent_dock_open` flag, set only by that click or the top-bar Subagents chip
(shown once the session has an entry). Returning to a session therefore
restores its entries without popping a hidden dock open — the rule upstream
needed `aafd644f` to patch in. Review, the Explorer, session details and
Subagents trade one right-dock slot; Subagents borrows Review's docked width.
Closing the last entry hides the dock. The selected child paints in the shared
`dock_shell` frame (width, resize handle, card) with
`transcript_view::render_subagent_panel`: a header (state mark, name, status
badge, elapsed · tools · tokens · cost, a live "now" line), error and blocked
banners, then the full task, setup and tool badges, steps and report in inset
wells filled with `page_fill`, so they stay on the pane's glass. The steps and
report builders are shared with the card's inline log. The panel also streams
the child's reasoning (`thinkingText`, a tail ≤ 4,000 chars) and each step's
result (`output`, a head ≤ 1,200 chars, live from `tool_execution_update`):
optional `subagent/1` fields the bundled extension adds (additive per D-L),
display only, never sent to the parent model. This is
Orbit's own `subagent/1` delegation data, not upstream's dock, which reads the
third-party `pi-subagents` async protocol. Covered by model tests, controller
tests (open, hide-then-return, reload, close-last, Review trading the slot, the
chip) and GPUI tests for the dock, its tabs on one row, Review without entries and the
card's button; exercised by hand in the app (open two children, switch to Review
and back with the chip, close an entry, close the dock). Gap: the tabs are
pointer-driven; they are not yet keyboard stops.

Transcript text selection counts its own clicks (Pi TUI's `getClickCount`:
same block, visual line and word within 500 ms, cycling 1 → 2 → 3 → 1)
instead of trusting GPUI's `click_count`. Two selects the word — UAX #29
segments merged across Pi's joiners `/ - + \ ~ _ .` — and three the wrapped
row from the text layout; drags after either snap to words or rows, and those
presses never resolve a link on release. Unit tests cover word segmentation,
the click cycle, drag snapping and past-the-end hits, and GPUI tests drive real
double- and triple-clicks; not yet tried by hand in the running app.

Settings → About stars Orbit's repository through the user's signed-in `gh`
(`gh api /user/starred/OWNER/REPO`; GET to read, PUT on click, DELETE after confirmation). The
state is read once per launch when About is first shown; a missing or
signed-out `gh`, or a token without the scope, turns the same Star button into
a link that opens the repository in the browser. No token is collected by Orbit.
About itself is an identity header (mark, name, description, one
"Version · GPUI" line) over one board — Updates, the pi agent, and Source with
Star beside GitHub. Covered by unit tests for the slug, the 404 classification
and the state machine, plus a GPUI layout test for the header and the
Star/GitHub row; the live `gh` round trip and the page in the running app are
not yet manually verified.

The main window restores its frame and display from `~/.orbit-pi/window.json`,
with windowed, maximized, and native fullscreen as distinct states. Fullscreen
keeps the ordinary restore frame, so leaving it recovers the previous size;
older state files without a fullscreen flag remain compatible (#131).

Settings' Back control and section list are keyboard stops. The list's focus
ring moves separately from the open section: Up/Down and Home/End move the
cursor, and Enter or Space opens the focused section. Back or Escape returns
focus to the opener when it is still available.

With no wallpaper, the new-task page holds a static dithered backdrop in
**System** and **Reduced** motion. **Full** motion animates that field while the
window is in the foreground.

Settings → Appearance → Background offers a **Dithered Hero** preset for a
chosen image: Hero only, Dither at 1× and 35% intensity, 40% image opacity, no
image blur, and a bottom fade. The separate **Bottom fade** preference works in
both Hero and Full window placements and blends into the live theme canvas at
paint time, without modifying the source image or changing wallpaper defaults.

With no wallpaper configured the new-task page is **plain** (2026-12-18): the
workspace card's own `surface` fill, no dot field and no monogram, and the
field's clock never starts (`new_task_backdrop` returns no layer and clears
`backdrop_live`; `the_new_task_page_is_plain_without_a_wallpaper` pins it under
every motion preference). The empty wallpaper preview in Settings is the same
plain fill. The field below lives on only as a picture's artwork effect.

A wallpaper with any artwork effect on (Dither, Halftone, ASCII or Scanlines,
at any strength, Hero or Full window) carries the new-task page's living
field: `backdrop::overlay` paints the same drifting tone, screened monogram
and sweeping light on a clear plane over the treated picture, at the picture's
own image opacity, printed through the effect's own `backdrop::Screen` —
ordered dither, halftone dots whose area is the tone, the ASCII ramp shared
with `wallpaper_fx`, or fixed scanlines whose thickness follows the tone
(they once rolled downward, which turned over a third of the plane per frame
and strobed; `no_screen_flickers_between_frames` now holds every screen under
3 % per frame) — at the effect's pixel size. It shares the
backdrop's clock and raster-ahead cache, and moves only on the new-task page
in a frontmost window; behind a chat, Settings or a feature page it holds the
frame it was showing, and Reduce Motion freezes it. The Settings preview shows
it at rest.

The field is deliberately light. It runs at 10 Hz, not 30: the field drifts so
slowly that at 30 Hz consecutive frames differed in 0.01–0.03 % of their pixels,
while each frame paid for a full raster, a texture upload and a whole-window
repaint with every frosted pane's backdrop blur. Both the new-task backdrop and
the wallpaper field also stop whenever the window is in the background
(`OrbitApp::tick_backdrop` reads `window_active`), dropping their clock and
asking for no repaint, and resume from the frame they held. Covered by unit
tests for the clear raster, every screen, which settings animate, the 10 Hz
beat and the background pause (each screen rasters within the cost of the
original dither); a manual pass in the
running app, including frame cost behind frosted panes, is still outstanding.

The composer's caret obeys the same rule (issue #213). A window behind another
app keeps its focused element, so a caret blinking on focus alone repainted the
whole window twice a second for nobody; `composer::caret_should_blink` now
requires the window to be frontmost too, holds a solid caret otherwise, and the
refresh GPUI issues on activation restarts it.

A lost GPU exits cleanly instead of panicking twice (`gpu_crash.rs`, #213). A
driver reset of the context (an i915 hang) makes the pinned `blade-graphics`
renderer panic with "GPU has crashed"; nothing can draw again in that process,
and unwinding poisons the renderer's lock into a second panic. A panic hook
installed before GPUI starts recognises that message, writes one plain line to
stderr (the journal) and exits with code 3 before unwinding; pi children see
EOF on their pipes and end with it. Every other panic reaches the default hook
unchanged. Recovering the window in place would need the renderer to rebuild
its device, which the pinned GPUI does not offer (D4).

The component layer (D22) is complete: every element family has one owner in
`crates/orbit-pi/src/ui/`, surfaces import `crate::ui::prelude`, `app/helpers.rs`
is gone, and `scripts/check_ui_owners.py` guards ownership. The Explorer,
transcript and sidebar context menus work from the keyboard (Shift-F10 / the
Menu key opens a sidebar row's menu) and form-modal footer buttons are Tab
stops. Covered by focused unit and GPUI layout tests; a manual pass across
palettes in the running app is still outstanding.

The remote status chip and **Open Remote Terminal** palette command start
a separate interactive SSH tab in the session directory. The local PTY
launches ssh directly with a validated argument vector, not a command for
the local shell. The tab retains its original destination across chat changes
and restart. Closing it leaves pi alone; **+** still starts a local shell.

Remote sessions (D20) reuse eligible key-authenticated OpenSSH connections
on Unix. Background helpers check the SSH configuration and prepare a private
control socket; RPC spawns reuse that decision without blocking on config I/O.
Orbit's master expires after 60 idle seconds. This shares transport, not pi
process lifetime. Password-bearing commands never start an Orbit-managed master.

Remote sessions (D20) ship agent-only SSH sessions: Settings → Remote hosts
(host list with Test / Edit / Remove, an add/edit form with `~/.ssh/config` alias
suggestions, an optional user and port, and a read-only **Test connection**),
per-host cards with an on/off switch and a ⋯ menu, a Machine selector on Providers & models (a host's providers read from its own `pi --list-models`; sign-in with pi's `/login` on the host), **Install pi** over ssh (pi's
installer, plus checksum-verified Node.js 22 when missing; no sudo), explained
failures (cloud root guard with **Use opc**, signals, pi missing), lookup through
the user's own login shell and pi's install folders,
host rows in the "Work in" picker (the new-task folder picker lists folders
only; the host config lives in Settings → Remote hosts), the host named on the folder chip and the
status bar, read-only **Test connection** diagnostics for SSH, pi version and CLI capabilities, Git version, directory access and free space (validated fields only, not raw SSH or tool output), the unavailable state on Worktrees, a read-only Git page that
shows the host's own repository facts for the session's folder (root, branch,
upstream and ahead/behind, changed files, last commit, `origin`; read over ssh
with `git_status_script`, nothing written on the host) and the same read's
branch in the same header/status-bar branch selector as local sessions
(refreshed at start and after each turn; the picker lists the host's branches
and switches or creates them there over ssh), read-only Review of the host
repository (staged and unstaged sections, regular untracked files, no local
checkpoint or image reads, bounded to 2 MiB and 100 untracked files), read-only
Explorer and `@` suggestions sharing a bounded host index (`app/remote_files_ui.rs`),
refreshed on demand after turns and branch changes. Remote previews read regular
files up to 2 MiB over SSH and never enter the local editor or autosave path.
Non-image file attachments are confirmed before transfer with the host
destination and total size, uploaded over ssh stdin to a private per-session
`~/.orbit-pi/attachments/<token>/` directory (0600 files, collision-safe names,
25 MiB per file / 50 MiB total), and folded into the prompt only as completed
host paths. Removing a chip or clearing the tray cancels in-flight uploads and
cleans up completed host files; images remain on pi's unchanged RPC image
payload. **Add a project to a server** (clone on the host with its own git, then the
ticked ignored files over ssh stdin; a host entry saved for the clone and
linked to the local project, so its sessions list inside that project's sidebar
group — any entry can be linked from the form's optional **Local project
folder**), the
guard and the workflow extension installed and the mode pinned to
Supervised on every launch (the access chip shows that and stays locked), the
Plan / Build / Ask mode synced to the host's store, and the default model
applied over RPC when the host's catalog has it, and each host's sessions listed in the sidebar (read from the host's own store over ssh, metadata only) and resumed there with `switch_session`. Orbit caches up to 300 rows per SSH account for enabled roots in `remote-sessions.json`, without separate prompt previews or transcripts. The sidebar distinguishes cached results, transport failures, sign-in and scan failures. Timing is the last successful SSH listing duration, not a persistent connection or a ping. A new remote process's first successful `get_state` refreshes the list. Removing or disabling a host prunes rows no longer covered by an enabled folder. Covered by `orbit-rpc`'s fake-ssh transport
test, `remote_hosts`' store tests (surgical writes, unique names, alias
discovery) and the app's `remote_ui_tests`. Live VPS probes cover Git status,
connection sharing, the terminal PTY and Review; manual GUI verification remains. In the sidebar, SSH sessions share local session row
layout and ordering. Linked remote sessions count and sort within their
project; **One list**, **Recent**, and **By date** sort across machines. The
open SSH session comes from live RPC before the first SSH list refresh, and
the sidebar matches it by account and host path, not by local path.
Opt-in supervised sessions retry broken bridges with bounded backoff, Cancel
and Esc. Opening a saved sidebar row after restart uses `remote-runs.json`
to identify the same run. It verifies trust, workspace and pi session before
restoring the conversation, live reply, queue and unanswered requests.
A real SSH test recovered and explicitly cancelled a blocking pi selection;
model-stream interruption and manual GUI verification remain outstanding.

Settings → Git Accounts provides the local-only, read-only Git diagnostics described in D16; it does not check remote access or manage credentials. Its one write is the current repository's own commit identity: *Identity for <project>* saves `user.name` / `user.email` with `git config --local` (validated, off the UI thread, shared by the repository's worktrees) and *Use global identity* unsets them; the global `~/.gitconfig` is never written (`git_identity.rs`, `app/git_accounts_ui.rs`).

The third round of #131 refines the workbench around projects and models. A
session's **Delete session…** row is always listed — disabled with the reason
while pi's process still owns the file, instead of vanishing — and the macOS-only
**Reveal in Finder** row is gone. A project's ⋯ menu now separates **Delete
project** (drop the sidebar row; pi's sessions untouched) from **Delete project &
files** (a confirmation that names the folder, then `platform::trash_path`
off-thread, with the row removed only on success); `project_delete_refusal`
refuses a filesystem root, the home folder, a folder that contains another
project, and a folder a live task still works in, and its cases are covered in
`sidebar_remove_tests`. **New project…** (command palette) adds a folder to the sidebar with no pi session
(`OrbitApp::new_project` → `add_workspace`); since #166 it is also a
labelled button beside New session on the sidebar's own creation row under
search (`sidebar_create_actions`: a square icon-only New project leading, a labelled New session filling the rest, both Secondary); the search row
keeps search and the view menu. `Button` labels now truncate with an ellipsis
when their row squeezes them. #166 also adds a project display name (`WorkspaceMark::name`,
stored as `name` in `workspaces.json` beside icon and tint, edited from the
header menu's **Rename…** in `app/project_rename_ui.rs`): the group's identity
stays the folder label, so a rename moves no collapsed state, order or pin.
Project and session renames share a one-field form dialog using the shared
form header, scrollable body, and inset Cancel / Save changes footer in
`ui/dialog.rs`. The palette,
session row menu, and details pencil open the session form without changing
the dock. A sidebar rename opens immediately, without loading the target;
Cancel and unchanged names leave the current session on screen. Saving a
changed name for another session loads it and sends pi's `set_session_name`
only after `get_state` confirms the target file. The field takes focus and Tab
stays in the form.
The session form also offers the details dock's **Generate title** wand when
pi advertises it. Generation applies immediately; the form reflects the result
unless the user has edited the draft since asking. The command's own reply
releases its loading state, even when no title is produced.
**Delete session…** is enabled for any session without a run in flight
(`session_delete_blocked`); confirming on the open session first hands the
window to a new task (which parks it), then drops the parked process before
removing the file. The session menu's **Branch from a message…** opens the
rewind picker, switching to the session first and waiting for its `get_state`.
**Session tree** (`session_tree.rs`, `app/session_tree_ui.rs`) lists every
prompt of the open session, indented where it forks. It reads `get_entries`,
not `get_tree`: pi nests each entry inside its parent, so an ordinary long
conversation exceeds serde_json's 128-level limit. pi's RPC cannot move between
branches, so the quota extension registers `/orbit-go-to` (hidden from the `/`
menu) which calls `navigateTree`; without it the command is not offered. A
prompt with no answer goes back to an empty composer, line breaks and images
included, because pi steps to the message before it. Sends and session changes
wait until the new branch's history is read. **Open Parent Session** reads `parentSession` from the
session header; **New Task Linked to This Session** passes it to `new_session`.
**Shell commands** (`app/shell_run.rs`): `!command` sends pi's `bash`,
`!!command` adds `excludeFromContext`. Only text typed in the composer can run;
`submit_as` always sends a prompt, so a regenerated message starting with `!`
cannot. One runs at a time per session. It counts as live work, so its process
is not evicted, restarted, rewound or cloned under it, and it finishes in the
background after a switch. pi sends no message event for the result, so the row
is added from the response, or at `agent_settled` when a run is streaming,
which is when pi stores it. Escape stops the command before the agent. An MCP
change made meanwhile is applied when the command ends.
**Next Model** steps through the picker's list with `set_model`: pi's
`cycle_model` does not know which models are hidden in Settings.
**HTML export** (`app/html_export.rs`): pi would overwrite its target, so it
writes to a private folder and Orbit copies with `create_new`. Exports can
overlap. **Not offered:**
`get_last_assistant_text`, because Copy Last Response already has the text.
**Limits:** pi does not save a session holding only shell commands until the
first answer; a reconnected remote session loses the live card, not the stored
result; HTML export and the parent commands are for local sessions; an export
still being written when you switch session is dropped.
A launch with no remembered folder uses `first_launch_workspace`:
the process cwd unless it is a filesystem root or inside the executable's
directory, otherwise the home folder. The **Work in** picker groups its rows
under two section labels painted inside the first row of each section
(`work_in_section_start`, so the row count `scroll_to_item` uses is
unchanged): **This device** and **Remote**, the latter carrying the single
Experimental tag. Remote always ends with `WorkInRow::AddRemoteHost`, which
opens Settings → Remote hosts with the add-host form (the form is painted by
Settings). Settings → Providers & models renders
connected and unconnected providers as rows on two grouped boards (the shared
`settings_group` surface, not a card grid). A row's head is one line — brand mark, name,
status, one truncated facts line, and on the right only the model count, the first
sign-in action while the provider is not connected, and a disclosure chevron. Clicking the
head opens the row's panel: every other action on a full-width wrapping bar (provider
buttons stop propagation so they never toggle the row), the sign-in progress card, and
the provider's models as a two-column, height-bounded list of click-to-select chips. The
panel opens by default for the session model's provider, whenever the search or Favorites
filter narrows the list, while a sign-in runs and while a removal is confirmed; a hand
toggle is kept per provider in `provider_models_open`. A selected chip means
the composer's picker offers that model, a click writes the hide-list
(`hidden_models`), the context window shows where pi reports one, and Hide all / Show all
sits beside the count. Each expanded list has a **Search models…** field matching model
ids and display names, case-insensitively. Search drafts are independent per provider/account
and survive folding the row; an empty result keeps the field visible. Local search only
filters chips: visibility counts and Show all / Hide all keep their section-wide scope.
The row's **Models**/**Configure** dialog edits the ids, endpoint
and key (the text field is the bulk-paste path; **Fetch models** adds the endpoint's ids to
it) and does not repeat the list.

The composer's model picker labels two kinds of model. **Default** is the model
new sessions start on (`session_default`, resolved against the live catalog, so
an unset or missing default labels nothing). **Recommended** is pi's own pick for
the provider (`recommended_models.rs`): RPC does not expose pi's
`defaultModelPerProvider`, so this is a copy from pi 1.11.0 to refresh when pi's
changes. Extra accounts follow their provider; a provider pi has no pick for gets
no label.

The thinking picker labels levels the same way. **Default** is the level a new
session on the current model starts at (`thinking_defaults.rs`): Orbit's session
default for its own model, else pi's order over `settings.json` (user, then a
trusted project's), `modelThinkingLevels` → `defaultThinkingLevel` → `medium`,
clamped to the model's levels as pi clamps it. pi does not expose the answer over
RPC, so the files are read once when the picker opens; in a remote session, whose
pi reads the host's files, only Orbit's own default is labelled. **Recommended** is
the level the model's maker publishes as the one to start on
(`recommended_thinking.rs`, a hand-kept table with its sources): no provider sends
one, so a model without published advice gets no label, and an API default alone
does not count as advice.

A model comes back at the level **last used** on it. pi starts every `set_model` at the level in
its settings, so Orbit notes the level a person picks, cycles to or sends a message at
(`last_thinking.rs`, `~/.orbit-pi/last-thinking.json`, per provider and model) and sends it once
pi has answered the switch, unless a level was chosen in the meantime; sent earlier, pi's own reset would overwrite it. A model never used
gets Orbit's session default when it is that model, and is otherwise left to pi, as is a level
the model no longer has. New and resumed sessions are untouched (D12).

A row in **Recents** has a remove button, with `shift-delete` / `shift-backspace` as its keyboard
route. It takes the model off that list only: the model stays under its provider or Favorites,
keeps its level, and returns to Recents when it is next picked.

**Fast mode** asks OpenAI for its Fast service tier. pi 1.11.0 has no setting for it, so
`contrib/orbit-fast-mode-extension/` adds `service_tier: "priority"` in
`before_provider_request` for sessions listed in `~/.orbit-pi/fast-mode.json`, read on every
request. The composer's **Fast** switch (`fast_mode.rs`) writes that file: off by default, per
session, so a new task, a clone and a subagent start at the standard speed. The file can also be
written by another Orbit window or by the agent, so an open session's switch is checked against it
every second and says so when it changes. A choice made before the task has an id waits for that
task and is dropped when another session is opened first. This file, the levels above and Recents
are written on one thread (`small_store.rs`), so a slow disk holds up no frame; a change to the
first two locks its file, so two Orbit processes do not undo each other's. Both sides use one
`models.json`: the models with a fast rate and how many times the usage each takes (ChatGPT
sign-in 2× or 2.5×, API key 2×), hand-kept from OpenAI's pricing pages. The switch is hidden for
every other model, in SSH sessions (the extension is not in their bundle) and when the extension
could not be installed. Codex answers `default` for requests it served fast, and pi corrects its
cost only for a tier it set itself, so the extension doubles the cost of those replies; API-key
replies are priced from OpenAI's own answer. **Claude Code** has no switch, for fast mode or for
Ultracode: `pi-claude-code` starts `claude` with its own settings, no tools and one turn per
request, so there is no way in for the first and nothing for the second to orchestrate.

Provider **accounts** (D21) ship as an **Accounts** panel in each provider's row
(add, rename, remove, and each account's sign-in state) and as one provider row per
account right after its provider, where that account signs in and manages its
models. All accounts are live in every session at once and appear in the model
picker as `<Provider> · <name>`. Covered by the account-store tests (aliases,
migration, sign-out on remove), the rendered Providers-page test, the bundled
extension tests and `contrib/orbit-accounts-extension` `node --test`. Accounts of
`models.json` custom providers work the same way and sign in with an API key.

Subagents (D18) ship the delegation tool, agent discovery, the three run modes, the caps, the
mode/ceiling pre-flight, child cost reporting and the delegation card (per-child rows with the
current step, the run's usage and mode, a blocked/refused banner, and — expanded — the child's real
steps and its report). The parent's working line names the child while it runs, and the turn header
counts delegations instead of "Ran 1 tool". Settings → Subagents manages the whole
library in-app: the list groups builtins and user files, and the detail column edits the capability
tier (which writes the `tools:` line and derives the child's ceiling), the workflow mode, the model,
the thinking level, the description and the prompt. Saves are surgical — only the five keys Orbit
owns change, and a file edited elsewhere is never clobbered without an explicit overwrite; a user
agent can be created, duplicated, renamed, disabled, deleted (Undo restores the exact bytes) and
reset to builtin. A builtin has no file of its own, so saving one writes the user override that
takes precedence; the form's primary button says Create for a draft and Save for anything that
already has a file, stays disabled until the form differs from what was loaded, and carries the
override path in its tooltip. Leaving the page or switching settings sections with unsaved edits
holds the navigation and names the destination it was going to before the edits are dropped. A child's Subagents entry shows its live transcript (D24): the child's own pi
events, read from the extension's event log and painted with the chat's rows, under a one-line
status (state mark, status); each entry wears the child's state mark and elapsed time, and two
entries for the same agent are numbered. Without a readable local log the entry keeps the summary panel. Covered by
`node --test` (log module, the tee end to end), `subagent_log` unit tests and a GPUI test for the
transcript, the fallback and the numbered tabs; not yet tried by hand with a real delegation.

Permissions (D19) ship Settings → Permissions as one flat list, not an editor:
a scope row (every session / main sessions only / one subagent), then one row per
tool family carrying `Inherit · Allow · Ask · Deny`, the value that resolves to
(`→ Ask`), and its pattern rules indented beneath it (`rm *` → Deny) with an
inline form to add one. `Inherit` stores nothing, so the file only holds
decisions a person made. Under Full access the board is replaced by a statement
of what that mode does, because the mode short-circuits the table. The guard
enforces the same file on every tool call, live sessions included; a `deny`
blocks with a reason the model can act on, and an `ask` in a child (which has no
approval window) is refused.
`contrib/orbit-guard-extension/*.test.mjs` covers the engine and the entry point,
`permissions.rs` covers the store, and `app/permissions_ui_tests.rs` covers the
page. `docs/permissions.md` is the reference.

The Report a bug draft generator has a searchable model selector. It defaults to the active session model and saves an independent override in `~/.orbit-pi/bug-report-model.json`, leaving both the session and commit-message model unchanged.

Review and the Git page show a changed picture (PNG, JPEG, GIF, WebP, BMP, TIFF) as its Before and After sides with pixel size and file size instead of "Binary file changed" (`review_image.rs`): each side is the blob `<rev>:<path>` at the revisions the diff was taken between (`ReviewDiff::range`, per section in the grouped Changes view), read off the UI thread and cached by blob id, so a watcher refresh re-reads nothing unchanged; a blob over 20 MB keeps its sizes without a picture; each picture is decoded in that background task into a bounded still thumbnail (`RenderImage`: one frame, at most 36 MP decoded, 640 × 320 kept) rather than handed to GPUI as bytes — `ImageSource::Image` would decode every GIF frame at full size and keep it in GPUI's asset cache for the whole run — and a thumbnail that leaves the blob cache has its texture released on the pane's next render (`Window::drop_image`); and the conversation's own call-based diffs (no revisions) keep the binary line. Review and the Git page re-read a diff when a change or manual refresh arrives during an in-flight load; failures are surfaced rather than silently leaving an old snapshot. Bug reports with screenshots fall back to the browser and open the saved screenshot folder when `gh` rejects an upload before issue creation, including its repository-write-access preflight.

Where space permits, the Review toolbar shows the changed-file total beside the ±stats and previous / next file arrows with the reader's place among them (`12/187`). On narrower panes the total is shown in the navigator instead, and the navigator also folds away when space is tight. The arrows and the `n` / `p` shortcuts use the same step, measured from the file at the top of the diff rather than a tree selection scrolled away from, and both go inert at the first and last file.

Floating glass without a wallpaper: in dark palettes on macOS, every floating
layer built on `elevation_2` / `elevation_3` (menus, pickers, popovers,
tooltips, toasts, modals, the jump-to-latest button) frosts the workbench
behind it through the vendored backdrop pass at `FLOATING_GLASS_BLUR` (24 pt)
under a tint of `surface_elevated` at `Theme::floating_glass_alpha`: the lowest alpha
from `FLOATING_GLASS_MIN_ALPHA` (0.55) up at which the palette's primary and
secondary text keep their WCAG targets over both a black and a white backdrop
(0.62 for Onyx, up to 0.82 for Flexoki), computed from the live colours. `Theme::floating_glass_sigma` is the one rule: over a wallpaper it
defers to `glass_sigma` (so Glass panes still turns it off); light palettes,
renderers without the pass, and macOS Reduce Transparency / Increase Contrast
(read with Reduce Motion at launch and on window activation) keep the opaque
card. Structural panes frost only over a wallpaper; the composer also uses the
contrast-controlled floating material on the bare dark workbench.

Inspector glass: the transcript's cards (tool calls, thoughts, delegations,
questions, summaries) and the right-dock cards (session details, Review,
Explorer) frost under the same floating rule — so in dark palettes they are glass
even with no wallpaper. `SurfaceExt::inspector_card` frames a transcript card
(`Theme::inspector_fill` tint and frost — no top-edge highlight and no outline: the 1px border stays transparent, carrying only the
blur request); `SurfaceExt::dock_card` frames a dock, whose root paints
`Theme::dock_canvas` (clear while `Theme::dock_glass`); a tool call's
command/output plane is `Theme::inspector_well`, held at the code background's own
contrast floor. An expanded tool card takes `ElevationIndex::ElevatedSurface`'s
contact shadow while frosted. Over a wallpaper with Glass panes off, and on a hero
wallpaper for the docks, everything stays opaque. The renderer cost is one
backdrop pass per visible card; on-device frame-time measurement is outstanding.
Every builder of such a layer scopes its theme with `Theme::for_floating()`, so
the rows and controls inside take the ink washes (`hover_wash`, `pressed_wash`,
`selected_wash`) on the frost instead of the palette's opaque state steps; over a
wallpaper the same washes already apply everywhere. Faceless controls in `ui/`
(rows, tree rows, quiet chips, icon buttons, tabs) and the surfaces' own
highlighted / selected rows all read those washes; buttons and chips with an
opaque face keep the palette steps on their face. Info / success / warning
banners and the Usage skeleton use `page_fill`, so they are translucent on a glass
page.

Settings → Appearance → Theme is one compact row per choice: Light / Dark / System
as a segmented control, and Dark theme, Light theme and Accent color as the
standard Settings dropdown (search, keyboard, virtualized list). Palette options
lead with a small swatch (canvas, sidebar, accent, with the current accent
applied); accent options with a dot of the accent they would give the palette on
screen. The former picture cards and thumbnail galleries are gone.

Built-in backgrounds (`wallpaper_builtin.rs`): Settings → Appearance →
Background offers four rows of one-click backgrounds: Gradients (seven
generated gradients, rendered with GPUI's own `linear_gradient` math so the
thumbnail is the image), Nature, Anime and Japanese art (eight bundled 2560 px
JPEGs under `assets/wallpapers/`, ~5.5 MB, with 240 px thumbnails; Unsplash
License images and public-domain Hokusai / Hiroshige prints, credited in
`assets/wallpapers/CREDITS.md` and named in each tooltip). Picking one writes the
file into the managed wallpaper folder off the UI thread and imports it through
the ordinary wallpaper path, so placement, blur, effects, glass and
accent-from-image apply unchanged; it replaces the current image as a picked file
does. No network is involved.

Your backgrounds (`wallpaper_library.rs`): below the built-in rows, Settings →
Appearance → Background lists the pictures in `~/.orbit-pi/wallpapers/library/`
as the same tiles, wrapping across the row, with **Open folder** (creating the
folder first). Orbit only reads that folder: images there are never bundled,
uploaded or changed, which is what lets a picture licensed for use on the user's
own device (a Freepik download, say) be a background without Orbit distributing
it. Listing runs off the UI thread in two passes: the folder with any cached
thumbnails first, then the missing 240×150 thumbnails decoded into
`~/.orbit-pi/wallpapers/library-thumbs/` (named by a hash of name, size and
modification time; orphans pruned). It starts the first time Appearance is
shown, and a debounced watch on the folder, polled on the heartbeat, lists it
again when pictures come or go. Picking one imports it through the ordinary
wallpaper path. Because `include_dir!` embeds all of `assets/`, a test
(`the_bundled_folder_holds_only_catalogued_images`) fails if an image in
`assets/wallpapers/` is not a catalogued, credited built-in.

Glass pages over a full-window wallpaper: the feature pages (Git, Usage, Files,
Worktrees, the expanded terminal) and the dock cards (Review, Explorer, session
details) frame themselves with `SurfaceExt::page_card` — the panel radius, the
contrast-floored `card_fill(surface_secondary)` tint, a frost at `GLASS_BLUR`
and the hairline ring painted after the page. Each page root paints
`Theme::page_canvas` (transparent over glass; previously an opaque `background`
that hid the glass entirely), raised surfaces inside it — diff file headers, the
commit box, history detail cards, usage boards, table headers — use
`Theme::page_fill`, and the Review diff's sticky section / file headers frost
the rows under them (`page_sticky_frost`, falling back to the page's composited
appearance when Glass panes is off). `Theme::for_page` scopes all of it to
full-window mode: hero wallpaper is never behind a page, so those pages, and
every page without a wallpaper, resolve to their opaque palette fills exactly
as before. The terminal grid keeps its own opaque background (ANSI owns its
colours). Settings' nav column frosts like the session sidebar, and so do the
Skills and Subagents list columns (their page roots stay clear like every other
Settings section); wells nested inside Settings cards and the About banner take
`card_fill` tints rather than opaque slabs. The sidebar's sticky project header
frosts with the rail through `SurfaceExt::pane_sticky_frost` and keeps the opaque
surface when Glass is off, so rows never print through it. The reader's bubble
is `SurfaceExt::edgeless_card` (the panel corner, `Theme::glass_fill`, frost only
under glass, no hairline); `glass_fill` is also the composer's and the tool
card's code plane's fill. Every Settings modal dims with `scrim_modal`, the Git
page's in-page confirmations with `scrim`, the sidebar drag preview is an
`elevation_2` floating layer, and the composer's second send disc rests on
`overlay` like the controls around it. Inline errors in dialogs and forms are
`Banner::note` (the tone's own card tint, a Small glyph, error ink for an error and
secondary ink otherwise), as is the Git branch menu's dirty-worktree warning; the transcript's failed-turn
card and the Git page's operation-in-progress card are ordinary `Banner`s. The
MCP server switch and Settings' sidebar toggle are the shared `ui::switch`, MCP
tags are `Badge`s on a card-tinted face, the extension dialog's input is a
`TextField`, the open Settings section reads `selected_wash`, and the top-bar
chips' gradient stops are `Theme::header_chip_fill` / `header_chip_lift`.

Usage models share categorical colors across breakdown tracks, table swatches,
spotlight bars/readouts and highlighted-model timelines/legends. Provider brand
marks and labels stay faithful/neutral; totals and previous periods stay neutral,
and provider/workspace/tool breakdowns keep the app accent. `model_color_slots`
assigns ordinals from the full catalog sorted by provider id + raw model id, not
scan order or usage rank, so sorting, searching, filtering and date changes do not
recolor a model. Rescans of the same catalog retain assignments; adding/removing
identities can shift later slots. `Theme::data_color` resolves twelve vivid,
saturated slots at paint time (then repeats); adjacent slots step around a curated
categorical wheel, with brighter dark-theme and darker light-theme variants,
independent of the UI accent. No persistence, dependencies or stacked-chart redesign. Palette contrast
and assignment regression tests cover the contract.

Appearance's interface-font picker includes bundled Onest in Regular, Medium,
SemiBold, and Bold weights; it works offline without an OS font installation.
The default interface face and saved font preferences remain unchanged.

The transcript title trims transparent launcher padding from local raster logos in the background before rounding their corners. The sidebar and pickers keep the original image. Remote sessions and projects without a logo keep the folder icon.

Done: streaming transcript + virtualization; markdown + highlighting; composer with steering, follow-ups, cancel, autocomplete, attachments; extension dialogs; diff/Review + Git page (outside a repository it says so and offers **Initialize Git repository**, a plain `git init` that keeps the user's `init.defaultBranch`) + GitHub issues/PRs (where `gh` is available) + **Publish to GitHub** for a repository with no remote (`gh repo create --source . --remote origin`, private by default; the `RemoteMissing` failure offers it while no remote exists) and a push before **New pull request** when the branch is unpublished or ahead; a tab-bar repository summary (name, visibility, star count that stars/unstars) and a branch-row pull-request chip (state, checks, review; **Create PR** when none), both read through `gh` and throttled to once a minute per branch; PR quick actions (ready ↔ draft, auto-merge, update branch) and, on failing checks, **Re-run failed** plus **Fix with agent** (a task seeded with the failed Actions jobs' log tails, only while the PR's branch is checked out); and the clone dialog's "Your repositories" list (`gh repo list`); an **Agent ▾** dropdown on issues (work on issue via `gh issue develop` with `branch.<b>.orbitIssue` feeding the PR's `Closes #n`, or fix on the current branch) and pull requests (review, summarize, address unresolved review threads read through `gh api graphql`, every page of 100 followed by cursor); **For me** list filters on `gh`'s `@me` flags, **Assign me** and **Request review…**; a pull request's inline per-file diff (`gh pr diff`, capped at 600 lines a file, cached per number *and* head commit so a push re-reads it, Git-quoted paths decoded) with line comments through `gh api`; an **Actions** tab (`gh run list`, re-run failed, cancel; no polling); **Create release…** (`gh release create --generate-notes --target <pushed HEAD SHA>`; refused until a remote branch contains HEAD); **Fork and push** on a `NoPushAccess` failure; **Copy GitHub link** in History and the Files viewer; and review requests counted on the sidebar Git button; sessions (list/switch/new/delete/clone/cross-workspace, plus **rewind** — pi's `fork` at an earlier user message, which branches the conversation into a new session file, keeps the old one in the sidebar, and hands the forked-from prompt back to the composer) over an Orbit-owned project list (only folders the user added; removing one never touches pi) whose groups sort by activity, added date, name, or session count — or, from the view menu, one list under local-calendar day sections (**By date**: Pinned, Today, Yesterday, This week, This month, Older; `build_date_sidebar_rows`), with a **warm process pool** so re-opening a recent session is a resume, not a Node spawn; Git worktrees as first-class workspaces (`worktree.rs` + the Worktrees page: discovery, create from a new/existing branch, open/rename/move/lock/remove/prune/repair, configurable `.wt` root, optional async setup script with `ORBIT_ROOT_PATH`/`ORBIT_WORKTREE_PATH`, sessions rooted in and restored to the worktree — D14) plus **Work in** on the status bar in a repository and on the new-task page — in a session it lists only where the task runs (the current checkout, or its worktree); on the new-task page it lists the current checkout (and the active linked worktree, checked), **New worktree** (the Worktrees page's quick-create dialog), **Existing worktrees ›** — a flyout beside the picker with a search field over every linked worktree (branch over path; ↑/↓/Enter, Escape back; → opens it) — and every enabled remote host (`remote_hosts.rs`; hosts are read once when the picker opens, and picking one runs the same guarded launch as the new-task picker) — while the new-task page's folder selector answers only *which folder* (recent folders — the current one, then session folders newest-first, then sidebar projects, existing folders only, linked worktrees left to Work in — plus **Choose folder…**), so the two pickers never offer the same row; Work in also carries **Add this project to a server…** under the hosts, and host rows carry the **Experimental** tag; a worktree is marked with `icons/worktree.svg` (folder + branch), never the branch glyph — while the remaining worktree verbs (rename, move, lock, remove) and worktree creation (from a new or existing branch, including a remote ref checked out as a local tracking branch via `create_tracking_branch`, because `git worktree add <path> origin/feat` leaves a detached HEAD), opening a worktree folder with `git worktree repair`, and repository cloning all live on the Worktrees page (the Windows job-object clone-cancellation path is covered on the Windows CI leg; manual GUI verification remains); Explorer project panel (its own top-bar button; a two-line workspace header with New File / New Folder and a "…" menu for Refresh, Collapse All Folders and hidden files; an inset filter field; indent guides) + editable Files surface; a **session-details panel** in the right dock (the top bar's `ⓘ` chip toggles it: an inspector of Session / Environment / Model / Context / Activity / Usage / Changes / Details sections, every value read from live state — the branch watcher, `get_session_stats` context usage and session token/cost totals, the transcript's own prompt / reply / tool-call counts (`Transcript::activity_counts`), the working-tree counts — and none shown before it is known (no cache rows when nothing was cached, no Cost row without a cost table); rows take a minimum height that grows with the UI font, and the session id and file wrap in full in the code face instead of truncating; it takes the dock one at a time with Review and the Explorer, and no outside click dismisses it); integrated terminal (⌘J, with a full-width expand that opens it as a page with its own top-bar Back and title); usage, skills, plugins, models, providers, settings pages; transcript find; image lightbox; theming (dark/light/system with picture cards; fourteen palettes in one design system (Orbit Carbon the neutral dark one), chosen from Dark and Light thumbnail galleries; accent swatches; a Background board with an empty state, segmented placement and a separate Image adjustments board) + reduce-motion; localization (ten locales + System, D9); in-app signed updater + Version History (D17); notifications; open-in-editor; signed/notarizable macOS packaging + best-effort Windows/Linux bundles (D5); CI; access modes (a guard, not a sandbox), workflow modes (Plan/Build/Ask per D8), and the auto-title / quota extension bridges (D10); Zed design tokens (D11) with context menus, the tooltip, the extension dialog, the floating modal cards (provider usage / API-key / editor, update dialog, custom UI), the sidebar session / workspace rows, the transcript's message / card chrome, the settings section / group / row chrome, UI type on `TextSize` across every surface, corner radii on `Radius`, and one-shot UI motion on `Motion` roles migrated onto them.

Finder file URLs and Windows CF_HDROP lists take precedence over clipboard preview images: pasted image files enter the image queue, and other files enter the existing file-reference queue. On Linux, file URI lists exposed as clipboard text use the same queue; GPUI cannot currently read file-only clipboard offers. Plain path text stays text.

Attached images are compressed when they are queued (`attachments.rs`): the
longest edge is capped at 1400 px (never upscaled), opaque images are re-encoded
as JPEG with quality stepping down to keep the base64 payload within 512 KiB, and
images with transparency become lossless WebP. Images already under both caps pass
through untouched, and animated GIFs pass through so their frames survive. The
composer chip and bug-report screenshots both read the compressed bytes, and the
status line reports the before/after size when an image shrank.

The composer holds every queued item in one attachment tray (`attachments_row` in
`app/composer_ops.rs`): images, non-image files, and collapsed long pastes are the
same chip — a leading 20px slot (image thumbnail, or the file type's devicons mark drawn
bare, with no tinted square behind it, and centred by the glyph's ink because icon artwork
is not centred in its font cell; the type's short label on a tinted square fills the slot
when no Nerd Font is available), the name, one secondary fact (size or line count), and an
always-visible remove button — and a tray of two or more grows a
count header with a **Clear** action. Files do not ride the wire as bytes, because
pi's `prompt` payload carries text and images only; they fold into the prompt text on
send as `@path` mentions (`fold_attached_files` in `app/session.rs`), workspace-relative
when possible and backticked when the path contains whitespace, so the agent opens
them with its own tools. The sent user message reads that block back out of its own
text (`split_attached_files`) and renders it as the same chips under the bubble, which
is why a reloaded session shows the same thing as the live send — the presentation is
derived from the message, not from local-only metadata. All three kinds share the
eight-item `MAX_ATTACHMENTS` budget, which the composer's send button, the drain paths,
and the pickers all read through one predicate.

Transcript quotes (issue #187) sit above that tray, one card each
(`annotations_row` in `app/annotations.rs`): the passage on one line, all of it and the
side it came from on hover, a remove control, and a one-line comment field. The field
takes the keyboard when the quote is added; Enter keeps the comment, Escape undoes the
edit (never the quote), and Backspace in an empty field removes the quote — a binding in
the `AnnotationComment` context, since GPUI runs bindings before key listeners. Quotes
travel the way files do: in the prompt text, because the text is all pi keeps.
`annotation::fold` leads the prompt with one `>` block per quote, oldest first, with an
optional `Comment:` line (a parse marker, never translated), and `annotation::split`
reads them back off the front of a sent message, so a reloaded session shows the same
quote cards as the live send. A typed message that itself opens with `>` lines reads back
as a quote — the same trade `split_attached_files` makes. Quotes are capped at 4,000
characters (cut with `…`) and eight per message, outside the attachment budget.

The transcript's text menu opens one way: right-click, or Shift+F10 (the
`OpenSelectionMenu` command). It takes the keyboard, hands it back on close, and owns the
next press, which only dismisses it. A selection toolbar that opened on every finished
drag was removed (issue #204): it covered the text being read and answered a gesture
that, in every other text view, only selects.

Session metadata is cached per file (`sessions.rs`) keyed on the file's
`(mtime, length)`, so a turn settle or watcher reload re-reads only the session
files that actually grew instead of rescanning the whole store; a reload that
changed nothing is skipped. The transcript's tok/s readout is labeled `avg`
because it averages output tokens over the whole request (prefill plus decode).
The navigation rail's user-turn index is likewise cached in `Transcript` and
rebuilt only when the message list changes, and debug builds log one local
`[orbit:perf]` line per settle (window, cache, prompt, output, duration, rate).

Workspace groups can be reordered (issue #143). Dragging a project header
carries a chip with the project's name, paints an insertion line on the header a
release would use (targets come from the list's own measured row bounds, so a
scrolled or virtualized list resolves correctly), and writes the new order on
the drop; the header menu's **Move up** / **Move down** rows (listed disabled at
an edge, with the reason) and ⌥↑/⌥↓ while the sidebar has keyboard focus run the
same `move_project_group`. A move is always applied to the order the sidebar is
showing — that displayed order is pinned into `workspaces.json` first, so a drag
can never contradict what the user saw — and the first move pins
`workspace_sort` to Manual (with a toast) rather than being silently re-sorted
away. `sidebar_sort_tests` covers the reorder algebra, the displayed-order pin
and the edge no-op; the pointer drag itself has not yet been checked in the GUI
by hand.

Sessions inside a project group can be rearranged the same way, as long as the
sidebar is showing the grouped list. A session row carries its own drag (a chip
with the session title, an insertion line on the landing row) and only accepts a
drop from its own project — a session never leaves its folder. `⌥↑`/`⌥↓` and the
row menu's **Move up** / **Move down** run the same `move_session`, which pins
that group's current display order into `session_order` (one ordered path list
per project label, `~/.orbit-pi/session-order.json`) and persists it. Ordering is
then: pinned sessions, then sessions nobody has arranged (recency — a task
created after the group was arranged still appears at the top), then the arranged
block. Flat, Recent and search lists keep pure recency and show no session move
affordance. `session_order`'s store tests, `sidebar_sort_tests` (the rank sort,
the reorder algebra, a persisted move, a refused cross-project move) and
`sidebar_drag_tests` (the insert line paints only on the landing row) cover it;
the drag gesture is unverified in the GUI.

The sidebar keeps the title, prompt preview, status/age, branch/divergence,
provider/model marks, and pin/archive indicators. Flat mode and search name each
row's workspace; grouped mode names it once in the project header, and a row there
shows the location line only when its folder is not the header's — a branch belongs
to a folder, so repeating it down one group told the reader nothing. Tinted project
marks and count badges establish hierarchy, semantic status washes distinguish
outcomes, and primary-ink titles lead secondary previews and muted metadata.
The selected row is marked by `surface_selected` alone — a neutral step of the
palette's own ramp under every accent — with no outline, no "current" badge and no
heavier title; the keyboard cursor adds a full focus outline even when that row
is selected.
Preview and branch tooltips expose truncated text without widening the
sidebar, while the session title stays a single visible line (its row tooltip
names the keyboard shortcut instead). Spacing and mark geometry follow the
existing theme tokens, and the list remains virtualized with the same session
data and action handlers.
The sidebar view menu's **Show first message** toggle hides or restores the preview
in both grouped and flat lists. It defaults to hidden — a grouped row is one 28px
line until the preview or a differing location grows it — and persists as
`show_first_message` in `workspaces.json`; missing or invalid values keep previews
hidden. Toggling remeasures rows while retaining the logical scroll anchor, and
never edits session content or hides other metadata. When enabled, the message line
shows the whole prompt — pi titles a session from that message, so the two
can start alike, but the title is capped at 80 characters while a row shows
about thirty, so trimming the message to a "remainder" hid the end of the ask
instead of de-duplicating it. Branch metadata is a
per-project cache (`OrbitApp::sidebar_branches`), filled off-thread by
`git branch --show-current` + `rev-list --left-right` at launch and whenever the
project list or the current checkout changes, so rendering a row never spawns
git; a project that is not a repository, or is on a detached HEAD, has no branch
item rather than an empty slot, and `↑n`/`↓n` appear only for non-zero counts
(`divergence_labels`). Row actions are the right-click context menu's job — the
session row carries no hover-revealed `…`, which is why the title owns the full
line width and why the keyboard/palette delete path anchors its confirmation to
the row itself.

The session hover/keyboard preview card groups title and optional prompt summary,
then folder/workspace and its full monospace path, with branch and divergence on
a separate row with the same icon/text columns (no nested branch indent).
All provider/model labels wrap in full; the card uses a definite viewport-derived
width and maximum height with vertical scrolling instead of hiding metadata.
The optional Open shortcut is a quiet divided footer. Compact grouping and explicit
1.3 line height retain readability. Shared floating elevation, the 500 ms opening
delay, cached data and keyboard preview path remain; a 200 ms leave grace permits
pointer handoff into the card for scrolling, including a keyboard-opened preview.
No I/O is added to rendering. Keyboard-only scrolling
of preview contents and on-device visual verification remain unverified.

Idle session rows use secondary ink for prompt previews and muted ink for age and location. Open rows lift metadata to secondary. Header panel toggles use muted ink when closed and primary when open. Over full-window wallpaper, neutral row text uses primary ink and closed toggles use secondary for contrast.

Session rows show execution status independently of read/unread state. The same
`SessionExecution` reducer consumes the foreground and parked sessions' real pi
events: Running, Waiting for approval/input, Retrying, Compacting, Completed,
Failed, Stopped, Disconnected, or Idle when no outcome is known. Only
`agent_settled` completes a run; `agent_end` may still lead to retries or queued
work. **A stop the user asked for is the one local exception**: `abort` is only a
request, and a pi whose event loop is stuck never reads it, so an unanswered stop
is given a grace period and then escalated in Orbit — the turn is closed and the
process replaced, instead of Stop being a dead button. The request stays a
request (pi's own settle still wins the race); it just cannot hang forever.
The RPC parser preserves the settle's `aborted` bit, including stops before
an assistant message exists. Outcomes survive reading, switching, and warm-process
reaping for this app launch (`session_outcomes`); historical and externally written
sessions carry no status label until observed, rather than guessing from old files. Tool errors alone do not fail the session.

Native approval/dialog/questionnaire surfaces park with their session, including
partially entered answers, and background requests wait instead of being denied.
Opening the session restores its surface; waiting sessions remain busy and visible
under collapsed project groups. Custom terminal surfaces still cancel on departure.

Session rows spend exactly one glyph on execution state, in a fixed 16px **status
lane** at the leading edge of the row's state line (`status_lane`, `status_lane_icon`,
`status_lane_ink`, `status_lane_words`): accent spinner while running, amber lock for
an approval gate or chat glyph for a question, green check for a read result, green
eye for an unread one, red cross for a failure or a dead process, mute stop for an
aborted run, and no glyph at all for Idle / Unknown (the lane still reserves its
width). Only the spinner animates. Blocked, unread, and failed states add words in
place of the age, so colour is never the only signal; the tooltip names the rest.

A turn that settles while the user is not reading it leaves a separate unread mark on
its row (`OrbitApp::awaiting_review`) — a green eye with "Needs review", or a red cross
with a small corner dot when the turn failed. The execution glyph underneath
distinguishes Completed from Failed and remains after the mark is spent, so reading a
result costs the mark, not the outcome. Only the mark clears when the session is
genuinely in front of the user — `transcript_in_front` (window frontmost, and no
full-page surface covering the chat area: Files, Git, Usage, Worktrees, or a
full-width Review pane, the same rule the renderer uses to hide the chat column),
checked once on the heartbeat rather than from a hook on each path that can bring a
session into view. That single rule is what keeps the distinction honest: selecting a
row in a background window does not spend the mark, and a settle behind a full-page
surface or another app still leaves one. Marks are memory-only — a cold start does
not guess what was read elsewhere. A collapsed project group shows its header and
nothing else (issue #204: with one or two sessions per project, rows kept under the
header made collapsing look broken); the header instead carries the most urgent state
of the sessions it hides — blocked, unread failure, running, unread result
(`collapsed_group_lane`) — so a marked result is still announced before it is seen.

Workspace-list and last-workspace persistence use isolated, self-cleaning
per-thread directories under tests. Simulated session switches must never add
fixture folders to the user's real `~/.orbit-pi/workspaces.json` or replace the
last workspace.

During a run the composer footer shows Queue and Steer shortcuts in the same
platform-aware keycaps as the sidebar. Their order and chords follow the chosen
Enter behavior; the hints stay hidden while idle.

Settings uses the same UI type and button scale as the rest of the workbench:
readable page and section headings, regular-sized row descriptions, 32px selects,
and neutral selected navigation. Navigation rows keep their height and scroll
instead of compressing in short windows.

Holding ⌘ (Ctrl on Windows/Linux) reveals numbered keycaps beside the first
nine visible sidebar sessions. The hints follow the same filtered, sorted row
order as the session-switching shortcuts and disappear on release or blur.

The empty sidebar session search shows **⌘P / Ctrl+P** as compact grouped
keycaps for the separate command palette, with a tooltip naming that action.
**⌘⇧F / Ctrl+Shift+F** focuses the session search itself; **⌘P / ⌘K** open
the command palette. The footer no longer duplicates a Search icon.

Every icon-only button carries the app's native tooltip — a localized label, usually
with its shortcut appended (the send / stop button set the register) — across the top
bar, sidebar, transcript copy / diff controls, composer add button, window caption
buttons, Explorer, Review pane, Git, Usage, terminal, settings, and the picker / dialog
controls, so no glyph is a guess. A button that already shows its label does not repeat
it on hover: New Task, the Git tabs, and a widened access chip keep their visible text
as the label, while truncated text and icon-only controls keep a tooltip.

The top bar's dirty-tree `+N −N` chip shows git's own count of uncommitted lines (the
branch watcher's `git status`) and opens the Git page on **Changes**, so the
counts reveal the files they name instead of opening Review; the plain
side-panel glyph still toggles the Review dock.

The Git page uses the shell title row for Back and **folder / Git**.
Local tabs show the branch, ahead/behind counts and outlined Fetch, Pull,
Push and Sync actions, each with its icon; a bar too narrow for the labels
keeps the icons and names them in tooltips. The **…** menu lists the same
four on every tab, disabled by the same rule. On signed-in GitHub pages at least 1000px wide the account
and the current tab's action take their place (New issue, New pull request
or Refresh). The **…** menu holds repository information, the star control,
the branch pull request and additional Git actions. When the list has room,
the Issues and Pull requests filters share a row with search and the
assignee/author scope moves to the end of the tab row. Narrow layouts keep
creation and scope in the list. The tabs use inline counts and a short divider
before the GitHub tabs.

Git uses opaque secondary surfaces on flat themes and keeps the frosted cards over wallpaper. In Orbit dark, primary Git actions use the accent pair and the unified diff uses a continuous tint through the line numbers. Graph marks HEAD when its detail is closed. History and Graph omit Load more for lists shorter than one page.

Git opens with the sessions sidebar hidden. With both sides closed, the Git page owns the window edges, replacing the workspace frame and chat controls with a 48px title bar, 44px tab row and one 8px gutter around the cards. Toggling the sidebar on the Git page leaves
the saved chat layout alone. The list columns shrink before the cards stack:
Changes and Stashes to 360px, History to 420px, Actions to 400px (460px preferred).

On a page at least 804px wide, **Changes** is two cards on
the page (`board_surface`, 8px gutters): a 400px column and the diff. The column
opens with the commit card — a 144px minimum at default scale, with Generate
and the ⌘↵ hint along its foot, then a
full-width **Commit N files** (the staged paths, plus unstaged ones when included,
a path in both counting once) beside **Commit and push**. The **…** menu offers the model picker and the option to include unstaged changes. When enabled, the toggle moves below the file list to keep the commit scope visible. **Staged** and **Changes** each appear
under the shared group label
with a text action (Unstage all; Stage all plus Discard all), and one 32px row per file:
a plain status letter, the name, its folder in muted ink, the row's stage / unstage
/ discard (with the pointer or on the selected row) and only the line counts that
changed. The diff card shows one file at a time (`SidePane::set_single_file`):
every line outside the selected file, and the file and section headers, draw at no
height, so split view, gap expansion and keyboard file stepping work unchanged. Its
header names the file (status letter, name, folder, counts) with a Unified / Split
switch and **Stage file** or **Unstage file** for the copy shown. In this card,
unified rows have separate 52px old/new number columns and a 22px line height
at default scale. Hunk headers span the card. The stacked and docked Review
layouts retain one number column. A row selects its
file through `SidePane::select_path`: a path both staged and changed appears once
per section, Staged first, so the row names which copy it means, and the page
redraws on the pane's changes to follow its selection (`SidePane::selected_entry`).
The design's per-hunk "Unstage hunk" is not offered: there is no hunk staging yet. A
clean tree keeps both cards, disables Generate and commit, and shows sync or
publish actions below the empty diff. Only a narrower page stacks the diff above
the commit bar. The
list rows are not yet keyboard stops; the diff's own file navigation is the keyboard
path.

On a page at least 864px wide, **History** is two cards as well: a 480px commit
column and the 936px open commit card on a 1440px window. The column opens with a
26px inset message search (`git log -i --grep`, applied on Enter; local and host
checkouts alike) beside **Author** and **Path** filter triggers; Author lists the
unique authors in the loaded history and Path lists the open commit detail's files
(disabled with a reason until a commit detail is loaded), both using real
dropdowns with outside-dismiss guards. All branches remains available as a
functional toggle/filter chip, and active filters stay on a removable row. Commits
sit under local-day labels — Today, Yesterday, then the date — read from the author
time each `git log` line carries (`%at`, `CommitEntry::timestamp`; a missing time
shows no label). A row is the author's 22px avatar beside the subject, with the
short hash, clickable author, age and real refs beneath, without decorative dots;
the open row holds the selected fill. The detail card heads the commit with a 20px
subject, body copy capped at 760px, and its hash, author and exact date in a 28px
inset header; **Copy hash** (and **Open on GitHub** when a remote exists) sit in
the action row. Facts and files use the same 28px inset, with 34px status-letter
file rows, basename + folder, and only the changed additions/deletions. Narrow
pages keep the one-column list with inline cards and the old compact facts. The
design's Checkout, Cherry-pick and Revert buttons and its Signed fact are not
drawn: the panel has no such commit actions and reads no signatures yet.

On a page at least 804px wide, **Stashes** is two cards: a 420px column and the
selected stash. The column opens with the stash form on a raised card — an optional
name (`git stash push -m`) and **Include untracked files**, then **Stash N
changes**, counting the changed paths it would take — and lists the stack: each
stash's name (git's `On <branch>: ` prefix dropped from a named one), its ref,
branch and age (`%cr`, now on every `git stash list` line, local and host). The
newest stash is shown until another is picked. The selection and its files are keyed
by repository and stash commit (`%H`, on the same line), because a push, pop or drop
renumbers the stack and unnamed stashes share a subject
(`GitPanel::sync_stash_selection`). The detail card heads
the stash with its ref, branch and age over its name, with **Drop** (danger),
**Apply** and **Pop**, then its files with their counts — read with `git stash show
-p --include-untracked` (`git_ops::stash_diff`, falling back to tracked files on git
older than 2.32) and parsed by the pull-request diff parser — and the open file's
numbered diff. A host's stash contents are not read yet: its card says so, its form
keeps the fixed push (everything, unnamed), and Drop / Apply / Pop work there as
before. A narrower page keeps the one-column list.

**Issues** and **Pull requests** share one list/detail split, now drawn as two cards
with 8px page gutters; the drag strip between them fills the middle gutter and
lights only under the pointer (`ResizeLook::Seam`; the old `Border` look had no
other user and is gone). The width reserve counts the gutters, and the list's
built-in width is 460px, subject to the detail reserve; a width the user dragged is kept. A list row follows the Cape
design: the state glyph in its own column, then the title, then the number with
its byline, then a status line. An issue's byline is
`#N opened … by author` and its status line its labels (a dot and the name) with the comment
count at the end. A pull request's byline is `#N head-branch`, and its status line
is its checks and its review decision, each a coloured dot and words
(`pull_row_statuses`, from the `statusCheckRollup` and `reviewDecision` the list
query already reads), with the opening age at the right; its labels stay in the detail. A PR row has no comment count —
the list query reads no comments, so it shows none rather than a false zero. The repository name left the rows (every row in a repo's list shares
it), and the open row is marked by its fill alone. The detail keeps its own header,
facts and actions inside its card. With room for a 240px rail alongside the
conversation, Issues shows labels and assignees there, exposes **Fix here** and
**Work on issue** directly, and pins the comment composer below the discussion.
Narrower panes keep inline metadata and the Agent menu. The issue query does
not provide linked items, so there is no Linked section.

Wide **Pull requests** use the Cape three-tab detail: **Conversation**, **Files**
and **Checks**, with their real counts. A failing rollup opens on Checks; failed
checks sort first, the tally names failed/passed/running/skipped, failed checks
show their output excerpt, and the rerun/agent-fix actions stay available.
Requested reviewers sit under the checks. The merge box stays pinned below the
scrolling content with the real blocked state, the existing merge-method choice,
update branch, auto-merge and confirmation; the conversation keeps labels,
commits, comments, reviews and branch controls. Narrower panes keep one
continuous detail with a back button and inline checks and merge controls. The
wide split omits the back button on both Issues and Pull requests because the
list stays visible. The pull
request query does not provide check durations, reviewer-request times, exact
behind counts or a required-check explanation, so those stay absent. A pull
request's **Summarize** / **Review with agent** / **Checkout** actions sit in the
header, matching the design.

**Graph** is one table on a card at any width: a header (Commit, Author, Date,
Hash) over single-line rows of a fixed height, so the lane drawing meets from row
to row. Each row is the lane gutter — every row takes the widest row's gutter, so
subjects line up under Commit — then the ref badges and subject, the author, the
age and the short hash in fixed columns. The **All refs** toggle moved from a bar
above the list to the end of the tab row, shown only on Graph.

Opening a commit on **Graph**, or on a narrow **History**, shows one quiet card: the message, a
column of labeled facts (Author and, when different, Committer, each with a relative
time and the exact local time on hover; the short hash with copy / open-on-GitHub;
parents), then a **GitHub** section and the changed files with their totals. The
GitHub section is one `gh api graphql` round trip per opened commit (`gh::commit_github`),
asked only for a GitHub `origin` with a signed-in `gh` and re-asked on every open so
checks stay current (the previous answer keeps painting meanwhile). It lists each pull
request GitHub associates with the commit — state, title (opens it on the Pull requests
tab), who opened it and who merged it — and the CI checks as a tally with only failing
and running checks listed by name. Git records no "pushed by"; the merger on GitHub is
the closest true fact and is labeled as such. A commit GitHub has not seen shows "Not in
a pull request" / "No checks"; a failed request says so with the error on hover.

The Git page's **Issues** and **Pull requests** tabs gained a **Generate** action: the
**New issue** and **New pull request** forms take optional free-form notes, then draft a
title and Markdown body with the same one-shot, tool-free `pi -p` call the commit-message
button uses (`issue_message.rs`), falling back to a local heuristic built from the branch's
commits and changed files when pi is unavailable. The forms also read the repository's own
templates (`gh_templates.rs`): a lone issue/PR template applies automatically, several are
chosen from a **Template** picker, the body is prefilled with the template's skeleton (YAML
issue forms are flattened to Markdown), the template's title prefix and labels are applied,
and the generator is told to fill the template faithfully. Those tabs were also tightened
for scanning — labels collapse to `+N`, every row ends in a fixed relative-time column, and
the PR list drops its duplicated state pill — and the PR detail now shares the issue
detail's reading-column + metadata-rail layout (review, checks, changes, branches,
timeline).

The commit bar's **Generate** button has its own model picker (`commit_model.rs` +
the chip beside Generate). Commit messages are a short, cheap task, so they do not
have to run on the session model; the chip opens a searchable catalog with each
provider's mark, and its first row always restores **Active session model**. The pick
persists to `~/.orbit-pi/commit-model.json` (Orbit-owned, like the auto-title slot) and
the commit prompt is then sized from the picked model's own context window, so a small
local model gets a smaller diff budget instead of an overflowing prompt. The provider
and model id are passed straight to the one-shot `pi -p` call, so a custom provider
that pi resolves through an extension still works even when its catalog entry has not
arrived; issue/PR drafts keep using the session model.

The in-app bug report (Settings → Report a bug) picks an issue type (bug /
feature / other, which sets the GitHub label and the generated section
headings), takes free-form context at the top, and drafts the issue title and
description from it with the selected model (the active session model by default) — the same one-shot, tool-free
`pi -p` call the Git page's generator uses (`issue_message.rs`), with a
kind-aware prompt that returns a heading-free description so the form supplies
the section headings; when pi is unavailable the draft falls back to the notes
themselves. Screenshots are supported too: they upload with
`gh issue create --attach` when `gh` supports the upload and the account has permission (Orbit writes them to a temp
directory first). Otherwise, when the CLI reports a pre-creation limitation or is signed out, GitHub's prefilled web form and the saved image folder open for the user to drag the images in.
Filing goes to `imrj05/orbit-pi` with the machine's build details attached — Orbit
version, app ID (`dev.orbit.pi`), OS and architecture, install kind, pi CLI
version, and the signed-in `gh` account — through `gh issue create --repo` when
the CLI is installed and authenticated, falling back to GitHub's new-issue page
with the title, body, and label prefilled. `gh` keeps ownership of the token:
Orbit still never stores one (`bug_report.rs`).

Settings → Privacy pairs session retention with the guard's remembered tool
approvals.

Composer sending is configurable in Settings → Agent → Behavior: Enter queues a follow-up
by default or steers the running task, with Alt/Option+Enter selecting the opposite mode.
The explicit ⌘⇧Enter / Ctrl+Shift+Enter steering shortcut stays fixed. The choice is a
live, global Orbit UI preference (`composer_send_mode` in `~/.orbit-pi/ui.json`), not a
pi setting; it affects future sends only, never an existing queue. Idle sends remain
normal prompts. Compact Send/Steer/Queue hints sit on the right side of the composer
footer, immediately left of the context-window indicator, without a newline hint.
These persistent hints, button tooltips, and the Shortcuts reference track the
preference, with dedicated chat-only shortcut context to protect other fields.
Non-blocking optional model questions remain outside this change.

Terminal tabs are the shared pill tabs (`ui/tab.rs`).

Follow-up suggestions (opt-in, Settings → Agent) are one next message painted as ghost
text in the empty composer, replacing the earlier row of three chips. The bundled
`orbit-suggestions-extension` still reports through the `orbit-follow-up-suggestions`
widget, which the composer draws itself rather than as a widget card. The text is never
content: Tab, or a click on the keycap beside it, inserts it as one undoable edit and
never sends; typing hides it and emptying the field restores it; Esc declines it. Tab
resolves in order: an open completion, the suggestion, then focus traversal. The setting,
run state, access and workflow modes and attachments are rechecked on acceptance, so a
stale offer is not inserted (`app/view.rs`, `composer.rs`,
`app/follow_up_suggestion_tests.rs`).

A message already queued can be changed before pi delivers it (issue #79). The queue
bar gives each pending steer or follow-up its own **Edit** (an inline field on the row,
⏎ saves, Esc cancels) and **Send now**. pi's protocol has no per-message queue command —
`queue_update` reports bare strings and `clear_queue` drops everything — so either action
rebuilds the queue: `clear_queue`, then re-queue every survivor in its original lane and
order. "Send now" re-queues that message as the *first* steering message, which is pi's
earliest delivery point short of aborting the run; the leading steer therefore offers no
Send now, since it is already next. The mirror is updated optimistically and the
`clear_queue` echo is skipped for that one rebuild, so the bar never blinks through the
empty state; `queue_update` stays authoritative and re-anchors or closes an open field
(`app/session.rs`, `app/view.rs`). If any queued message may carry an image, Orbit
blocks both rebuild actions rather than silently replaying text alone. This also covers
a nonempty queue recovered from a remote agent, whose attachment state is unknown.

Turn completion requests a sidebar session scan from the watcher worker. The current
list stays visible until the snapshot arrives; a newer refresh or optimistic rename
invalidates an older scan result.

Compaction and branch summaries are visible in the transcript: pi's
`compactionSummary` / `branchSummary` context messages now render as boundary
cards ("Compaction — Compacted from N tokens", click to expand the summary
markdown) instead of being filtered out, and a successful `compaction_end`
re-reads `get_messages` so the live chat adopts pi's compacted projection
(summary + kept entries) instead of holding the pre-compaction history until
the session is reopened.

Screen readers (#151) — GPUI 0.3 publishes an AccessKit tree (NSAccessibility, UI
Automation, AT-SPI) while assistive technology is connected, and builds nothing otherwise.
The vendored GPUI adds painted text to it and treats anything clickable as a button
(`vendor/gpui/README.orbit.md` › *Accessibility*); `ui/` components set role, name and
state. `.tip(…)` is an icon-only control's name, so the tooltip and the spoken name cannot
differ; `scripts/check_a11y.py` fails on one without, in CI. Transcript rows are articles
named by author, with headings by level. Run status, toasts and the row the arrow keys are
on in the palette and pickers are live regions (`ui::a11y::announcer`): focus stays in the
search field there, so nothing else would be read. A masked field exposes only its mask.
Text fields accept a value written by assistive technology as one undoable edit.
`app/a11y_tests.rs` reads the real tree for every settings page, the sidebar, a chat and the
palette, and fails on a control with no name or no press action. Known limits: a text field
reports its whole value, not the caret, selection or lines, so character-by-character review
and inserting at the caret through the accessibility API do not work; rows outside a
virtualized list's viewport are absent until scrolled to; a streaming reply is announced
when its state changes, not word by word. The macOS tree and button presses were checked in
the running app; nobody has yet listened to it with VoiceOver, Narrator or Orca.

List tool cards (#150) — `transcript_view/tool_lists.rs` draws `todo` / `todo_write` /
`plan` / `update_plan` as a checklist and `grep` / `search` / `find` / `glob` results as
rows grouped by file, in place of the Arguments and Output sections. A list's state comes
from the result's `details` first, then its arguments. Each item's state is also named for
screen readers. Parsing is all or nothing: a payload
with any part it cannot read, and every failed call, keeps the generic card. Long lists fold
through `render_folding_rows`, shared with the inline edit diff.

Oversized-request warning (#146) — `request_budget.rs` adds up the base64 images in the
history since the last compaction, plus the ones queued and attached, and compares them with the
model's request cap: `inputLimits.maxRequestBytes` from pi's catalog, else the measured
value in `docs/provider-request-limits.md`. Past it, a toast appears before the send, once
per session, and the send still goes out. Without a known cap there is no warning. Only
images are counted, so a request just under the cap can still be refused.

Agent call details — an activity group or a tool card the reader has not opened
themselves — default to following the run: open while the turn streams, closed
once it settles. Settings → Agent → Agent call details can pin them always
expanded or always collapsed instead. The mode is a global Orbit UI preference
(`~/.orbit-pi/agent-calls.json`, `agent_call_display.rs`), not a pi setting; an
explicit per-group or per-call toggle always wins, so the setting only moves the
default and never fights the reader.

The sessions sidebar reads as three levels, not one: the "Projects" section
label in muted 12px, a project group header in the accent's hue at body-ink
brightness — or in the project's own mark tint, when the user picked one — and
session titles a step below at secondary. Before this a header and the rows
under it shared the same ink at the same size, so a long list of projects and
sessions was a wall of identically colored lines. Project names keep the body
ink's lightness and vary only in hue and saturation (`workspace_mark::label_ink`,
`name_ink`): that is what keeps a tinted name above the AA floor in every
palette, since several curated tints are fill/glyph colors too dark to read as
text. A tint the palette collapsed onto body ink falls back to the default hue.

The keyboard layer is command-registry driven (`commands.rs`, D13): every app
command declares its chord once, and the command palette, Settings →
Shortcuts, and tooltips all render from that table. Settings → Shortcuts edits
the keys (`app/shortcuts_ui.rs`): **+** records the next key press, × removes
one, **Reset** and **Reset all** restore defaults, and a key another command
has is moved only after **Replace**. The recorder is a keystroke interceptor
installed ahead of the app's others, so recording ⌘N starts no session, and a
key that stays down is ignored until it is released. Search takes a name or
pressed keys. A change applies at once and is saved off the UI thread. On
macOS a ⌃ key added without ⌘ does not fire in the terminal or in pi's custom
screens, so ⌃C still interrupts; both also consume ⌃ keys, or macOS would offer
them to the menu bar. On macOS, text fields take ⌃A/E/B/F/P/N as native ones do
(`control_key_bindings`), so no command can have those keys; ⌃A and ⌃E go to the
ends of the whole line, where ⌘← and ⌘→ stop at the wrapped row's. Off macOS all
but Ctrl+E are commands or Select All, which keep them. Two-step shortcuts, import and export, and reloading a hand edit
while Orbit runs are not supported. The palette gained session
rename/pin/clone/delete, model and thinking pickers (⌘⇧M / ⌘⇧T), Review
(⌘⇧R), and the shortcut reference (⌘/). Session management is number- and
cycle-addressable: ⌘1…⌘9 open the Nth session in the sidebar's visible order
and Ctrl+Tab / Ctrl+Shift+Tab cycle sessions (the Git page tabs moved to
⌘⌥1…⌘⌥6 to free the numbers). Hover hints come from the same registry
(`commands::tooltip`), so the model/thinking chips, New Task, Search/Usage
rows, top-bar toggles, and Git tabs name their chord on hover — and a session
row shows its ⌘1…⌘9 slot. The Review pane is fully keyboard navigable —
Tab / Shift-Tab traverse the workbench's focus stops (composer, sidebar,
review tree, terminal, Explorer), the tree takes arrows and Enter, and
`n`/`p` jump changed files, `[`/`]` hunks, `e`/`c` expand or collapse every
file, Escape returns to the chat; the composer's autocomplete and the terminal
keep Tab for themselves. `secondary` chords replaced the macOS-only `cmd-`
bindings (Editor clipboard/undo/save, Files close, Git tabs), so Windows and
Linux get the same shortcuts, and the dead ⌘. abort chord was fixed (gpui's key
name is `.`, not `period`).

A transcript table opts out of GPUI's vertical-to-horizontal wheel fallback
(`restrict_scroll_to_axis`), as tool-output scrollers already do. A plain
wheel scrolls the conversation; **Shift+wheel** pans the table horizontally
and is consumed only if the table can move in that direction. The virtualized
transcript lets its rows handle the wheel before scrolling itself.

A wide transcript table fits the pane first: each column keeps its
content-weighted width (capped at 340px) as a flex basis and shrinks in
proportion, wrapping its cells, down to a 96px floor. Only a table whose
floors still exceed the pane scrolls horizontally.

Inside the integrated terminal a key name is a wire format, not a hint: the
program behind the PTY only ever sees bytes. Windows reports the spacebar as
the named key `space` with no `key_char`, and the terminal's encoder routes
named keys through its table — a name missing there is a keystroke dropped
before it reaches the program. The space forms are encoded explicitly: space
as a byte, Ctrl+Space as NUL the way `pi` and other TUIs bind it, with
regression tests for the plain, Ctrl, and Alt forms.

The Explorer builds its tree off the UI thread and in linear time. The walk was
already on the background executor, but `TreeIndex::build` — one insert per entry,
then a sort per directory — ran inside the `update` that published the result,
so it ran on the main thread; and each insert scanned the siblings already there,
which made a folder holding many files quadratic. 20 000 files in one directory
cost ~1.5 s of the main thread and froze the window. The build now happens in the
same background task as the walk, with the UI thread only storing the finished
index. The insert is linear because the snapshot is sorted by *path component*
before it is walked, so a sibling that already exists is always the last child:
the key is the path with `/` replaced by NUL, which cannot occur in a path, so
ordinary byte order becomes component order (`/` otherwise sorts after `-` and
`.`, putting `a/b-c` before `a/b/d`). A workspace switch or the hidden-files
toggle now bumps a walk generation, and a superseded walk hands the `loading`
slot to the request it superseded instead of dropping it — the panel could
previously sit on a spinner until another event arrived. `render` no longer
re-flattens the whole tree every frame; the filter observer and the row-changing
events already do that. Measured in one process, best of seven: 1.568 s → 27.5 ms
on a single 20 000-file directory (57×) and 161 ms → 42 ms on a realistic 22 000-
entry tree (3.9×). Covered by `tree.rs` tests for the insert order and the
directory/file tie, and by `panel.rs` tests for the asynchronous publish and the
superseded walk.

A background file change costs no walk unless something on screen shows the
result. The watcher fires for anything written under the workspace, which in a
home folder never stops, and each fire used to walk the whole tree twice: once
for the closed Explorer and once for the `@` index. The index had a two-second
throttle but no check for a walk still running, so a walk slower than that was
joined by another, and another, each holding its own copy of the paths (#228).
Measured on a 200 000-entry tree: one walk 72 MB resident, sixteen at once
898 MB, of which 765 MB stayed after they finished. Now a change only marks both
stale. The `@` menu rebuilds its index when it asks for it, one walk at a time,
and a closed Explorer walks when it opens. An open Explorer rests four times as
long as its last walk took (30 s at most) between background walks. Orbit's own
file operations skip every wait. Covered by `mention_index_tests.rs` and
`panel.rs` tests; not yet measured on Windows.

**Menu-bar usage panel (macOS, D26).** The status item shows the headline quota beside its
mark — drawn as a template dial filled to that window's use (`menubar::dial_icon_alpha`, rebuilt
only when the whole percent changes; the plain Orbit mark when there is no window to gauge), the
percentage in monospaced digits — (the active model's provider, or one the user pins in Settings → General → Usage,
`menubar::Prefs::title_provider`) and opens a two-tab panel, on Providers first (the tab is remembered while the app runs). Its header carries a live/offline
dot (live while a pi process is up, since only a running session fetches readings) and the data
age. **Overview** holds stat tiles (today / this week cost and tokens, requests), the seven days as
8-cell columns under localized weekday labels with the peak day's figure
(`menubar::weekday_slots`), one row per provider showing the same limit for all — the 5-hour session, else the
provider's main window (the Providers dial) — named with its reset, as a cell bar with its norm tick and a badge when it is not OK,
and this week's spend per provider as cell bars — all on one `chart::DRAW` reveal when the
tab is shown; a balance-only provider keeps the row's three lines — its first balance as the figure,
"Balance · <label>" as the caption and its other balances as pills where the bar would be — and any non-zero use lights at least
one cell or tick (`lit_cells`), so 1 % never paints as nothing (`menubar::spend_by_provider`, records tied to a provider through
their model, as the Usage page does). **Providers** holds a card per provider: the rolling 5-hour window (else the most-used one) on
a 30-tick dial, and every metered window as a 24-cell bar — that window first, then the rest
longest first — with a tick at
**today's norm** — the share of the window gone by (`menubar::norm`, from `windowMs` and the
reset time) — and a line weighing use against it (`menubar::norm_delta`: "45% to spare",
"+9% over the norm"). Dial and bars are canvas-painted and fill on the `chart::DRAW` clock
when the card appears (Reduce Motion paints them full). A balance-only provider (DeepSeek,
Moonshot) gets the same dial card: the headline balance in the dial, the ring split by what it is
made of, and each part as a cell bar of its share with its amount — real fractions of the
headline (`menubar::balance_parts`), never drawn as a limit. An errored provider
keeps the plain quota card. The in-app usage popover shows the same cards
(`menubar_ui::usage_card`, painted full there since it opens many times a day, with its hide
toggle in the name row); names and captions wrap rather than truncate, and a bar narrower
than 24 legible cells uses fewer (`BAR_MIN_CELL`) (plan, windows with meters and
reset countdowns, balances, errors), each with a status badge — OK, Running low (a window past
the alert threshold, the rule the alerts use), Limit reached, Error (`menubar::provider_status`) —
with how long ago the data was fetched, a refresh control,
and Show Orbit / Usage details / Quit. Data older than five minutes is re-fetched when the panel
opens. The Overview's spend — today's and this week's cost and tokens (local days, the week
from Monday) and the seven-day bars — is folded from the Usage page's index of pi's
session files (`menubar::spend_summary`); a period with unpriced requests shows its cost as a
floor (`≥ $1.24`). Every quota meter — here and in the top-bar popover — carries a **pace** line
when the provider states the window's length (`windowMs`: Anthropic's named windows, Codex's
`limit_window_seconds`): "On pace to last until it resets" or "Runs out in 1h 40m at this pace",
projected from the average rate so far (`quota::pace`) and withheld when the length is unknown,
the window is used up, or under a twentieth of it has passed. **Usage alerts** post through the
ordinary notification channels (toast while the window is in front, else banner and sound,
each obeying its switch) when a window passes the user's threshold (75 / 80 / 90 / 95 %,
default 80) and again when it runs out — once per level per window per reset, remembered in
`~/.orbit-pi/quota-alerts.json` so a restart does not repeat them (`quota_alerts::due_alerts`).
A window without a reset time, an errored report and a held-back reading never alert. With every notification channel off, alerts are held rather than marked posted. Settings →
General → Usage turns the menu-bar title (macOS) and the alerts on or off and picks the
threshold; both live in `~/.orbit-pi/menubar.json`. At launch the cards and the title start from
the bridge's shared cache (`quota::load_shared_cache`, seeded from the startup path only, so
tests never read the real home folder) until the first snapshot lands; a seeded reading keeps
its `fetchedAt`, so an old one is labelled and never alerts. Not yet: the panel on Windows and Linux (a
tray icon there still opens the menu; the panel would hang above the taskbar and needs a
bottom-anchored fit, untested off macOS). Covered by `menubar.rs` tests for the title,
placement, age and spend fold, `quota.rs` tests for pace, the adapter tests for `windowMs`; the
panel was exercised by hand.

Open: migrating the remaining surfaces (the settings page's toolbars / cards / controls, transcript inner content, the modal bodies' inner text, the remaining sub-10px / 17px+ type, and off-scale radii) onto the D11 tokens; drawn scrollbars (gpui 0.2.2 draws none); on-device scroll-perf measurement; stream veil + an explicit ≤8.3 Hz streaming commit pipeline; screen-reader labeling (gpui 0.2.2 exposes no accessibility tree); richer per-tool renderers (bash/thinking are dedicated, the rest generic).

## Non-goals (explicitly out of scope)

- Any web technology in the UI — no webview surfaces as UI, no React, no HTML/CSS
- Multi-provider support à la Waku (pi only; Oh My Pi *may* come later as a second RPC flavor)
- Always-latest GPUI (the app is pinned, D4)
- Fabricating permission modes, diagrams, or perf claims the protocol/renderer can't deliver

## Phases — outcome (the original plan, kept for the record)

The staged plan below is history: P0–P4 shipped and P5/P6 are partial. The GPUI app is the only
app (D3), so this is a status board rather than a forward schedule. `cargo run -p orbit-pi` is
the product; the per-item detail lives in AGENTS.md.

| Phase | Deliverable | Status |
|---|---|---|
| P0 | Transport + workspace + process spawner + RPC client + first live round-trip | ✅ Shipped |
| P1 | Shell, theme, fonts, sidebar sessions | ✅ Shipped |
| P2 | Data layer: serde models, sessions/catalog/workbench clients | ✅ Shipped |
| P3 | Core chat: transcript, streaming, markdown, composer, tools, diff | ✅ Shipped (stream veil + explicit ≤8.3 Hz pipeline open) |
| P4 | Workbench pages + settings persistence | ✅ Shipped (plus Explorer/Files, terminal, Git/GitHub, localization, updater) |
| P5 | Mermaid + a11y | ◐ Native flowchart rendering + code-block fallback for the rest + reduce-motion shipped; other diagram types open; screen-reader names, roles and announcements shipped (#151), a listening pass open; keyboard focus now paints a 2px `focus_ring` edge on buttons and switches (WCAG 2.4.11), tree rows still unpainted |
| P6 | Tests, perf harness, packaging/notarization, CI | ◐ Unit/live tests, 10k perf test, signed `.app`/DMG, CI shipped; repeatable on-device frame-time runs for streaming, scroll, palette and divider drag, with before/after comparison (`scripts/run-perf.py`, #149); streaming edge coverage open |

Transcript Markdown export is available from each settled response's footer and,
for the visible projection, from the command palette; it excludes thinking, tool
output and image data and refuses to overwrite existing files. Manual GUI
verification remains open (`docs/plans/transcript-actions.md`).

Open backlog (detail in AGENTS.md): stream veil, explicit streaming commit pipeline, a VoiceOver listening pass, richer
per-tool renderers, Windows/Linux native polish.

## Top risks (with mitigations)

1. **P3 scope** — *resolved:* was the dominant estimate (25–40 days); it shipped by keeping the
   Waku pattern map (AGENTS.md), one-StyledText-per-block markdown from day one, and tool
   renderers by spec.
2. **Tool approval protocol gap (D1 residual)** — resolved: pi exposes no native per-tool permission in RPC mode, so Orbit enforces access modes through a bundled `tool_call` extension that prompts via `ctx.ui.select` (Allow once / Always allow this tool / Deny), rendered natively as an inline bar. Settings → Permissions adds per-command and per-agent rules over the same guard (D19), so "`bash` may run but `rm` asks" no longer needs a mode change.
3. **Composer editor** — *resolved:* the multi-line `ComposerInput` (`EntityInputHandler`) has
   shipped, wrapping, auto-growing, and scrolling. Reuse it for new text controls rather than
   introducing another editor abstraction.
4. **Mermaid coverage** — a native renderer covers flowcharts only; every other diagram type
   keeps the honest code-block fallback (D2), so no fence ever draws a partial graph.
5. **GPUI churn** — pinned 0.3.0 (D4); upgrade separately against the patched and registry sources.
6. **Velocity** — Rust UI iteration is 3–5× slower than React hot-reload; the estimates assume
   this, not hope.
