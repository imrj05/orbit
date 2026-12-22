# AGENTS.md — Working on Orbit

Project guidance for agents and humans. Read this before touching the repo.
This is the repo's only agent-instruction file; `marketing/AGENTS.md` is the one
exception — written by `next dev`, and scoped to `marketing/` only.

When this file conflicts with `INTENT.md` on architecture choices, **`INTENT.md` wins**.
Update `INTENT.md` if a recorded decision (D1–D6) changes.

## Read before you touch

Read the relevant sections of [Orbit project reference](docs/agent-reference.md)
before working on the surfaces below. It contains the repo layout, library
reference, localization guide, GPUI notes and pi RPC protocol. For feature
work, also check its current state, run instructions, keybindings and plan.

| Touching | Read first |
|---|---|
| Any GPUI UI, component, styling, interaction, motion or accessibility | `.agents/skills/orbit-design/SKILL.md`, then this file › *Hard rules* — native app UI only, not backend or `marketing/` |
| `crates/orbit-pi` Rust | *Repo layout* (file map), plus *GPUI 0.3.0 API notes* when the change touches GPUI |
| Anything that spawns, drives or parses `pi` | *Pi CLI RPC protocol* |
| An unfamiliar crate or library API | *Library reference* — resolve the version from `Cargo.lock`, never from memory |
| User-visible strings | *Localization* — `locales/en.yml` is the source of truth |
| `contrib/` extensions | *Repo layout* → *Verification* rows for Node |
| `marketing/` only | `marketing/AGENTS.md`; no Cargo |
| Docs, guidance or comments only | *Verification* — `git diff --check`, no build |
| Finishing a feature | *Verification* → *Definition of done* → `INTENT.md` › *Implementation status*, `README.md`, `CHANGELOG.md` |

## What this project is

**Orbit** is a native desktop workbench for the [pi coding agent](https://github.com/earendil-works/pi) —
a chat-style GUI rendered **entirely in Rust** on **GPUI** (Zed's GPU-accelerated UI framework),
speaking the **pi CLI's RPC protocol** directly over stdio.

The reference architecture is [Waku](https://github.com/egoist/waku): native Rust UI on the GPU,
pi as a child process, no web, no webview, no Node daemon.

**Product docs:** `PRODUCT.md` (positioning, capabilities, constraints) · `README.md` (status, setup) ·
`INTENT.md` (decisions and rationale).

## Hard rules

**Native app design system:** Before creating or changing any Orbit GPUI UI,
component, visual styling, interaction, motion or accessibility behavior, read
and apply `.agents/skills/orbit-design/SKILL.md`. Reuse existing theme roles and
components; preserve the current design system unless the user explicitly asks
to change it. This requirement applies to native app UI work, not unrelated
backend or marketing changes.

1. **No web anywhere in the UI.** Do not reintroduce React, Vite, Tauri, webviews, DOM, Tailwind, or Node tooling. New UI is GPUI only. The legacy `src-tauri/` tree has been deleted; never rebuild it.
2. **The pi CLI is the only agent runtime.** Spawn `pi --mode rpc` as a child process per open session and speak newline-delimited JSON over stdio (`crates/orbit-rpc`). There is no Node daemon.
3. **GPUI is pre-1.0 and pinned.** Use Rust 1.100.1 and keep `gpui` and `gpui_platform` at `=0.3.0` (D4). Native features belong on `gpui_platform`; check the workspace vendor patches before consulting upstream. Upgrade deliberately on a schedule, never track `main`.
4. **Performance is a product requirement.** The transcript and sidebar are virtualized (`list()`). The UI drains RPC events on a ~90 ms heartbeat — never block a frame with I/O. Syntax highlighting, when it lands, must be paint-only so streaming never reflows.
5. **Trust pi's truth.** Render real RPC events and on-disk state; nothing decorative pretending to be functional. Access modes the protocol can't deliver are shown as unavailable (or as a static fact), not faked. The sidebar **Search** row opens the command palette (sessions/commands/settings) — it is not a transcript-content search; do not wire a fake one.
6. **A new library API is looked up, not remembered.** Resolve the version from `Cargo.lock` (or `marketing/package-lock.json`), then read that version's docs or source before introducing an unfamiliar API — see *Library reference* in the project reference. Reuse established repo patterns without re-researching the same API on every edit. If both the source and repo leave you guessing, ask instead of inventing.
7. **Shipping changes the docs, not just the code.** When a feature ships, update `INTENT.md` → *Implementation status* (and add or revise a `D#` decision when the architecture changed), refresh the `README.md` features/roadmap, and add a `CHANGELOG.md` `[Unreleased]` entry. A feature is not done until `INTENT.md` describes it.

## Working process — keep the feedback loop short

1. **Scope first.** Read `git status --short`, preserve existing work, and identify
   the affected surface: docs, Rust app, RPC, extensions, or marketing. Use `rg`
   and the file map in the reference to read the owning module and relevant tests; load
   other reference sections only when the task needs them.
2. **Choose verification before editing.** Use the *Verification* table below.
   A docs edit needs no Rust compilation. A local Rust change normally needs a
   package check and relevant tests, not a workspace build on every iteration.
3. **Make one coherent change.** Reuse existing helpers and patterns. Batch
   related edits before compiling; do not run a build after each file save.
   Add regression coverage for changed logic; visual-only tweaks can use a
   focused manual check instead of tests that merely restate the layout.
4. **Verify once, then stop when the evidence is sufficient.** Run the selected
   checks against the final edits. A failing check, later code edit, or uncovered
   behavior justifies another pass; an unchanged successful check does not.
5. **Report the result.** State what changed, which checks actually ran, and any
   remaining limitation. Distinguish type-checking, test execution, linking,
   and manual UI verification; do not claim one proves the others.

## Privacy

Orbit collects no telemetry. There is no analytics crate, no installation
identifier, and no network reporting of product usage; the app talks to the
network only for things the user asked for — update checks, GitHub metadata
for the UI, the images in Markdown the user opens (inline, through the bounded
HTTPS client in `http.rs`), and the model providers the agent is configured to
call. Do not
reintroduce an analytics path. See [`PRIVACY.md`](PRIVACY.md) for what leaves
the machine.

## Definition of done (whole migration)

Every feature in `PRODUCT.md` → `Capabilities` runs natively in the GPUI app against the pi CLI with the same behavior as the legacy UI; legacy `src-tauri` deleted; `bacon run` is the only way to launch.

**For an individual feature:** it runs natively in GPUI against the pi CLI,
passes the applicable checks below, has meaningful coverage for changed logic,
and the docs describe it — `INTENT.md` → *Implementation status* (plus a `D#`
decision when the architecture changed), the `README.md` features/roadmap, and a
`CHANGELOG.md` `[Unreleased]` entry. Update these in the same change that ships
the feature, never as a follow-up. Documentation/process-only edits do not need
feature-status or changelog updates. The workspace must remain buildable with
zero warnings; a full local build is required only under the escalation rules
below, not after every edit.

## Verification

### Select checks by the change

Run commands from the repo root unless stated otherwise. Keep checks warning-free.
Use a real test module/name in place of `<filter>` and confirm the filter ran
tests; a successful run with zero selected tests is not coverage.

| Change | Normal local verification |
|---|---|
| Docs, guidance, comments only | Review the diff and run `git diff --check -- <changed-files>`. No Cargo, app launch, or release build. |
| `orbit-pi` Rust code | `cargo check -p orbit-pi`; for changed logic, `cargo test -p orbit-pi --bin orbit-pi <filter>`. For UI behavior, exercise the affected flow through `bacon run`. |
| `orbit-rpc` Rust code | `cargo check -p orbit-pi` (also checks its RPC dependency); `cargo test -p orbit-rpc --lib` and the relevant fake-server integration target, e.g. `cargo test -p orbit-rpc --test auth_fake_pi`. |
| UI strings / locale files | After adding or removing an `en.yml` key, run `python3 scripts/check_i18n.py --sync` once and translate the new lines; then `python3 scripts/check_i18n.py` and `cargo test -p orbit-pi --bin orbit-pi i18n`. For call-site-only changes, skip the sync and use the app-code checks plus the Python guard. |
| `contrib/` extension or RPC patch | `node --test contrib/<changed-extension>/*.test.mjs`. Add Rust checks when Rust integration changes; build/run the app when validating the embedded extension behavior. |
| `marketing/` only | Read `marketing/AGENTS.md`; run the applicable npm checks from that directory. No Cargo. |
| Build, packaging, CI, dependency, or feature configuration | Validate the affected command/configuration; use the escalation rules below for Rust changes. |

### When to widen verification

- Use `cargo check -p orbit-pi --all-targets` when test-target compilation is
  needed without running tests. A relevant test run already compiles its target.
- Run `cargo clippy -p <affected-package> --all-targets -- -D warnings` for
  substantial Rust changes or when requested. If this is the chosen final pass,
  it also covers type-checking for those targets; do not immediately repeat
  `cargo check` for the same unchanged code.
- Run `cargo build -p orbit-pi` when validating linking, build scripts, native
  resources, or embedded assets. A successful `bacon run` compilation also proves
  the app links; do not follow it with an identical standalone build.
- Run `cargo build --workspace` for workspace/dependency/feature changes, broad
  cross-crate refactors, release preparation, or an explicit full-build request.
  Run `cargo test --workspace` for broad behavior changes, release preparation,
  or an explicit full-suite request. For localized fixes, use focused tests.
- An `OrbitApp` built in a test starts without a pi and with an empty saved layout
  (`layout.rs` keeps one per test thread). A test that needs an agent brings a
  scripted one through `PiClient::spawn_with_bin`.
- Full workspace tests include live pi integration tests: when `pi` is installed
  they can launch real sessions and send model prompts. Prefer unit/fake-server
  targets in the edit loop. Live tests skip when `pi` is missing; session-store
  tests can skip when `~/.pi/agent/sessions` is empty. Report skipped coverage.
- CI (`.github/workflows/ci.yml`) builds on macOS, Linux (ubuntu-22.04), and
  Windows, runs workspace clippy on macOS, and runs the two platform-specific
  modules whose behavior a maintainer machine cannot cover: `repository_clone::`
  (process-group kill on Unix, job-object kill on Windows), `working_folder::`, and
  `worktree::` (real temp repositories and worktrees). **CI does not run the rest of
  the test suite**; execute the relevant tests locally. A local check does not prove
  other platforms pass.

### Avoid duplicate work and cache churn

- Run one Cargo job at a time in this checkout. Reuse an existing bacon job or
  let it finish before starting a manual Cargo command; competing jobs wait on
  the build lock. Do not start another build just because the first is quiet.
- Use `bacon check` for sustained editing/type-checking and `bacon run` when
  exercising the UI. Starting bare `bacon` defaults to the run job, which rebuilds
  and relaunches on saves. Switch jobs with `c` / `r` as needed.
- Keep the existing target directory, toolchain, profile, features, and flags
  stable. Do not routinely run `cargo clean`, change `RUSTFLAGS`, or create a
  fresh `CARGO_TARGET_DIR`: these can invalidate cached work.
- `Cargo.toml` deliberately sets `[profile.dev] incremental = false` after
  arm64 linker failures. Do not flip it as a speed shortcut. The app crate
  itself builds at `opt-level = 0` with `debug = "line-tables-only"`
  (`[profile.dev.package.orbit-pi]`); dependencies stay at `opt-level = 1`.
  That cut an app rebuild from ~113 s to ~17 s — keep it unless a debugger
  session needs full variable info, and then change it locally only. GPUI's
  `test-support` dev feature also makes test builds differ from normal app
  builds; a filtered test reduces execution, not compilation of the app crate.
- If a check is slow, report its command and whether it is waiting on a lock,
  compiling, linking, or running tests. Poll the existing process instead of
  restarting it. Stop after the required checks pass; widen only for a reason.

### Manual app checks

Exercise the affected flow for a localized UI change. Use the full smoke checklist
below for broad app changes or release preparation.

- Run the app: `bacon run` (`cargo install bacon` once). `bacon.toml` defines the live-reload loop: `default_job = "run"` compiles `orbit-pi` and relaunches the window on every save, and `c` / `r` rebind to `check` / `run` inside the bacon TUI. Do not launch with `cargo run -p orbit-pi` when testing. Check: sessions list from disk, new session (`cmd-n`), prompt streams into the transcript, model/thinking pickers, abort (`escape`), settings (`cmd-,`), sidebar toggle. Notifications need an app bundle — `scripts/run-bundled.sh` builds the debug binary into the ad-hoc-signed `Orbit Pi Alpha` (bundle id `dev.orbit.pi.alpha`, Alpha icon) and opens it.
- Windows: the same `bacon run` builds and runs (GPUI renders through DXGI here). `gpui_platform` enables `windows-manifest`; `vendor/gpui/build.rs` skips embedding it so only Orbit's `build.rs` supplies `RT_MANIFEST` (avoids `CVT1100: duplicate resource`). `scripts/bundle-windows.ps1` builds the Inno Setup installer (`scripts/installer/orbit-pi.iss`); it needs Inno Setup 6 (`ISCC.exe`) and, per-user under `%LocalAppData%\Programs`, no elevation. Desktop notifications and the alert sound are still macOS-only stubs. Window chrome is the app's own: the header row carries minimize / maximize / close, drawing a restore glyph when `window.is_maximized()`, and the header strips drag the window through `platform::start_window_drag`. Check them by clicking — `IsIconic`/`IsZoomed` flip, closing exits the process — and check dragging by pressing a header strip and moving the pointer; both were broken while the presses were routed through GPUI's `WindowControlArea` path, which this app's focusable root makes unusable (see the Shell row).
- No `unsafe` without a comment; no new dependencies without a stated reason.
