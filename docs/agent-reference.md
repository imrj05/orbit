# Orbit project reference

Paths are relative to the repository root.

## Repo layout

```
Cargo.toml              workspace: orbit-pi, orbit-rpc
crates/orbit-pi/        GPUI app — window, shell, chat, settings
  src/main.rs           bootstrap, assets, keybindings, native menu (localized)
  src/main_window.rs    opens the one main window and answers macOS's Dock reopen request
                        (`Application::on_reopen`); owns the `Shell` global that parks the `OrbitApp`
                        entity so a reopened window resumes the same session and pi process, and
                        exposes `main_window(cx)` (the one main window, never the badge);
                        spawns the heartbeat on the app (not the window) so a parked session keeps
                        draining while no window is open
  src/commands.rs       command registry (D13): default keymap rows, palette metadata, labels
  src/keybindings.rs    the person's shortcut changes merged over the registry's defaults, conflict checks,
                        and the keys in force; `keybindings/store.rs` reads and writes
                        `~/.orbit-pi/keybindings.json`
  src/app/shortcuts_ui.rs Settings → Shortcuts: the command list, key recorder, conflict prompt and search
  src/i18n.rs           AppLanguage + locale detection; the `tr!`/`tr_cow!` macros
  locales/              translations: en.yml is the source of truth for keys, one hand-edited
                        file per locale (kept in step by scripts/check_i18n.py --sync)
  src/app.rs            OrbitApp state model + shared types + controller wiring (module map in the file header)
  src/backdrop.rs       the new-task page's backdrop: a painted ordered-dither field (8×8 Bayer screen,
                        four dot sizes) with the app monogram screened into it and a light that crosses it
  src/app/runtime.rs    pi process lifecycle, status/error, provider auth
  src/app/events.rs     heartbeat event drain, RPC response routing, session/workspace watchers
  src/app/session.rs    prompt/queue/turn lifecycle, abort, session switching + navigation
  src/app/pickers.rs    model, command-palette, branch, and new-task workspace pickers
  src/app/composer_ops.rs autocomplete, attachments, "+" add-menu, model/thinking chips
  src/app/annotations.rs transcript quotes in the composer (#187): the text menu's
                        Quote in Composer opener, the quote cards and their comment fields
  src/annotation.rs     the prompt shape a quote travels in: normalize, `fold`, `split`
  src/app/review_comments_ui.rs  review comments (D34): drafts and their composer rows, reading
                        threads from pi, Resolve / Reopen, give-back of refused sends
                        (tests in review_comments_tests.rs)
  src/review_comments/  no GPUI: mod.rs (types, limits, thread ids), format.rs (the prompt
                        blocks), log.rs (session entries → threads), place.rs (thread → diff row)
  src/app/sidebar.rs    sidebar rows + session/workspace row menus; project-list prefs
                        and reordering (header and session-row drag, menu Move
                        up/down, ⌥↑/⌥↓)
  src/app/settings.rs   Settings surface: General/Runtime/Agent/Skills/Subagents/Permissions/Plugins/Models/Appearance/Providers/About (+ provider CRUD, plugin install, model list)
  src/app/permissions_ui.rs  Settings → Permissions: baseline select, scope chips (every session /
                        main only / one subagent), one row per tool family with Inherit·Allow·Ask·Deny,
                        the resolved value, and its pattern rules + inline add form; plus the macOS
                        Computer use section (master switch, per-operation Needs approval / Blocked,
                        the App control / Full-screen control / Clipboard switches, the helper's own
                        Screen Recording / Accessibility / Input Monitoring status and the post-event
                        note, Request permissions), then the Active grants section
  src/app/skills_ui.rs  Settings → Skills master-detail page and its controllers
  src/app/subagents_ui.rs  Settings → Subagents: master-detail list (builtins / user files) + the detail form (tier, mode, model, thinking, description, prompt, model-facing preview), with create/duplicate/rename/disable/delete/undo/reset
  src/app/mcp_ui.rs     Settings → MCP: server list, add/edit modal, probe/apply lifecycle
  src/mcp.rs            MCP domain model: servers, transports, exposure, status, typed errors,
                        secret-reference parsing and error redaction (no MCP protocol code)
  src/mcp/config.rs     reads/writes/validates/merges pi's own mcp.json files (atomic, surgical)
  src/mcp/secrets.rs    MCP `${NAME}` secret store (~/.orbit-pi/mcp-secrets.json, 0600)
  src/mcp/manager.rs    McpManager: one source of truth + `pi mcp list --json` probe + fingerprints
  docs/mcp.md           MCP architecture, configuration, secrets, lifecycle, troubleshooting
  docs/quantum-readiness.md  the release-signing trust model: hybrid Ed25519 + ML-DSA
                        update signatures, key provisioning and rollout order, and why the
                        audit's TLS half cannot be fixed while gpui pins reqwest to ring
  src/app/updater_ui.rs signed-updater modal (check/version+changelog/Download with progress/Restart, Version History), rows, pill, event drain
  src/app/search.rs     in-transcript find (⌘F): matches, counts, prev/next, row wash
  src/app/remote_ui.rs  remote (SSH) sessions: picker host rows, the `spawn_pi` seam every restart
                        uses, the host-config action, and the unavailable state for local-disk surfaces
  src/app/remote_hosts_ui.rs  Settings → Remote hosts: host rows (Test / Edit / Remove), the add/edit
                        modal with `~/.ssh/config` alias suggestions, and the background Test connection
  src/app/remote_providers_ui.rs  Providers & models per machine: the Machine selector, a host's
                        signed-in providers from its own `pi --list-models`, Sign in / Refresh on the host
  src/app/server_clone_ui.rs  "Add to a server": the dialog (server, folder, SSH/HTTPS, ignored files
                        to copy) and the connect → clone → copy → save host → start session flow
  src/app/remote_sessions_ui.rs  a sidebar group per remote host entry (its server's sessions in its
                        folder), the quiet/interactive list fetches, and resume on the host
  src/app/ssh_auth_ui.rs  SSH password logins: keys first, then the masked password dialog and the
                        askpass retry; passwords in memory only, keyed by ssh account
  src/server_clone.rs   the local half of "Add to a server": origin (credentials stripped) and
                        ignored files via git, SSH↔HTTPS URLs, the copy payload, host-output parsing
  src/remote_sessions.rs  a host's session list: parse the host script's lines, group by entry folder
  src/remote_hosts.rs   `~/.orbit-pi/remote-hosts.json`: lenient host list, validated ssh targets,
                        surgical upsert/remove, `~/.ssh/config` alias discovery, the read-only probe
  docs/remote-sessions.md  agent-only SSH sessions: launch script, safety, what is off while remote
  src/app/confirm_ui.rs the workbench's one confirmation prompt: the `PendingConfirm`
                        variants (each owns its wording and the call that finally runs),
                        the layer painted from the app root, and the request/cancel/run
                        entry points every destructive surface asks through
  src/app/toast_ui.rs   in-app toast stack: push/dismiss helpers + the bottom-right layer
  src/app/menubar_ui.rs the macOS menu-bar usage panel (D26): a GPUI `PopUp` window under the
                        status item with Overview (spend tiles, 7-day bars, limits, spend by
                        provider) and Providers (badged quota cards) tabs, opened/closed from tray clicks
  src/menubar.rs        the panel's pure half: status-item title, placement under the item, data age,
                        the spend folds (by day, by provider), provider status, and the menu-bar prefs
                        (`~/.orbit-pi/menubar.json`, incl. the pinned title provider)
  src/quota_alerts.rs   usage alerts: which windows newly passed the threshold or ran out, once per
                        reset, remembered in `~/.orbit-pi/quota-alerts.json`
  src/app/right_dock_ui.rs  the Subagents dock (D25): one tab per delegated subagent opened from
                        a card, the selected child's view in the shared `dock_shell` frame, the
                        top-bar chip and the controller; its own right dock, never a tab on Review
  src/app/git_activity_ui.rs  the sidebar Git button's GitHub half: the background `gh` check
                        (every 5 min + window activation), marking Issues / Pull requests seen
                        on arrival, the Settings → Privacy switch and the button's tooltip
  src/git_identity.rs   a repository's own commit identity: read / validate / save / clear
                        `user.name` + `user.email` with `git config --local` (Settings → Git Accounts)
  src/app/auto_fix_ui.rs  Auto-fix: push offer card, background `gh` readings, sending a fix to a
                        chat on screen, parked or closed, the session details switch (D35)
  src/auto_fix.rs       Auto-fix rules without UI or network: what to send, wait for or pause on,
                        whose comments count, the prompt, `~/.orbit-pi/auto-fix.json`
  src/git_activity.rs   what the Git button flags: changed files + new issues / PRs, "new" =
                        opened after the last view, `~/.orbit-pi/git-activity.json` (switch +
                        per-`owner/name` view times, first sight baselined)
  src/app/repo_star.rs  Settings → About's Star / Starred button: reads and toggles the user's
                        star on Orbit's repo through their signed-in `gh` (browser fallback)
  src/app/view.rs       top-level chrome: sidebar, transcript, composer, status bar, onboarding, image lightbox
  src/app/window_fit.rs how the window gives way: width steps, dock and terminal limits (pure)
  src/app/open_in.rs    installed-editor/terminal detection and the "open in" menu
  src/app/worktrees.rs  Worktrees page + controller: list/create/open/rename/move/lock/remove, setup progress, settings rows
  src/app/pi_update_ui.rs launch-time pi self-update: background check, install, toasts
  src/app/format.rs     formatting and small domain helpers (command labels, queue row identity
                        and previews, session titles, uptime); no UI — elements live in `src/ui/`
  src/auth.rs           non-sensitive provider-auth state machine for the auth.* RPC namespace (login/cancel/timeout/restart recovery)
  src/transcript.rs     virtualized messages (snapshot + stream)
  src/transcript_view.rs Waku-style transcript paint (rail, activity cards, copy); plain-GPUI message rows (no component library)
  src/clock.rs          every clock time: the 12/24-hour setting and the OS default
  src/message_scroller.rs tail-following list + jump-to-latest (original, plain gpui ListState)
  src/mermaid/          native Mermaid subset renderer: flowchart parse (incl. subgraph groups)
                        + layered layout (flowchart.rs), gpui painting (render.rs), text metrics
                        (measure.rs);
                        see docs/mermaid.md — anything outside the subset keeps the source block
  src/composer.rs       multi-line EntityInputHandler (wraps, auto-grows, scrolls)
  src/spellcheck.rs     composer spelling marks + right-click suggestions: which spans are
                        prose, and the AppKit `NSSpellChecker` calls behind them
                        (macOS; no grammar, no autocorrect)
  src/model_selector.rs model / thinking picker popover
  src/recommended_models.rs  pi's recommended model per provider (a copy of pi's
                        `defaultModelPerProvider`; refresh when pi's list changes)
  src/recommended_thinking.rs  the thinking level each model's maker publishes as
                        the one to start on (hand-kept, sources in the header)
  src/thinking_defaults.rs  the level a new session starts at per model: Orbit's
                        default, then pi's settings files, clamped as pi clamps
  src/notifications.rs  background notifications + channel prefs in ~/.orbit-pi/notifications.json: desktop banners (UNUserNotificationCenter; its delegate routes a clicked banner back to the session; osascript fallback when unbundled; GPUI system notifications on Windows and Linux), system alert sound, and in-app toasts (the frontmost-window stand-in for the banner)
  src/toast.rs          the toast stack model: kinds, TTLs, fade, dedupe, cap (painted by app/toast_ui.rs)
  src/gpu_crash.rs      panic hook: a lost GPU ("GPU has crashed" from the pinned renderer)
                        logs one line and exits cleanly instead of a double panic (#213)
  src/run_activity.rs   the macOS App Nap activity held while any session has a run in flight
                        (ended when the last settles; a no-op off macOS)
  src/pi_update.rs      pi self-update check + delegated install: latest-version fetch (pi.dev), version ordering, `pi update self`, failure extraction
  src/command_palette.rs  ⌘P / ⌘K command palette (sections, fuzzy match, modal scrim layer)
  src/workspace_picker.rs new-task folder selector (recent folders + native browse)
  src/wallpaper_builtin.rs built-in backgrounds: generated gradients + bundled images (assets/wallpapers/,
                        credits in its CREDITS.md), written into the managed wallpaper folder and imported
                        like a picked file
  src/wallpaper_library.rs "Your backgrounds": lists the user's own pictures in
                        ~/.orbit-pi/wallpapers/library/ (read-only, never bundled), cached
                        240×150 thumbnails, and the debounced folder watch
  src/workspace_logo.rs project mark lookup for the sidebar header and the new-task folder field, in order:
                        `.orbit-pi/icon.*` override; the icon the project declares in `index.html` or its
                        root component (`<link rel="icon">`, hrefs resolved through `public/`, the root
                        and a nested root's `public/`); the icon its toolchain packages (Xcode
                        `AppIcon.appiconset`, Android `mipmap-*` `ic_launcher`, Tauri/Electron icon
                        dirs); conventional folders with icon-named files ahead of wordmarks; then a
                        bounded 4-level walk for any mark-named image. Candidates rank by shape
                        (square, then resolution) before name, and a macOS `AppIcon.icns` is read
                        from the largest PNG frame inside it; folder glyph when nothing is found
  src/workspace_mark.rs per-workspace sidebar mark: curated icons + semantic tints, persisted in workspaces.json
  src/worktree.rs       Git worktree lifecycle: `WorktreeManager` (list/create/remove/move/lock/unlock/prune/repair), porcelain parsing, name validation, worktree root + `.orbit/worktree.json`
  src/worktree_setup.rs optional worktree setup script: resolution, `ORBIT_ROOT_PATH`/`ORBIT_WORKTREE_PATH`, captured stdout/stderr/exit code (async host in app/worktrees.rs)
  src/right_dock.rs     the Subagents dock's entry model (no Review entry), per session on the
                        transcript; never decides whether the dock is shown
  src/sessions.rs       reads pi's session store (PI_CODING_AGENT_SESSION_DIR, else <agent dir>/sessions; + debounced watcher)
  src/watch.rs          shared debounced fs watching (workspace tree for Review/Git)
  src/explorer/         workspace file tree + file editor
    walk.rs             gitignore-aware background snapshot (`ignore` crate)
    tree.rs             pure tree: expand/collapse, filter, git badges
    panel.rs            ProjectPanel entity: right dock, virtualized tree
    viewer.rs           FileViewer entity: editable code/text, markdown/image views, autosave
  docs/explorer.md      Explorer design (project panel + Files surface)
  docs/worktrees.md     Git worktrees as first-class workspaces: creation, naming, roots, setup scripts, sessions, locking, external worktrees
  src/assets.rs         include_dir AssetSource (SVGs + app icon)
  src/app_icon.rs       dock icon (macOS; Alpha in debug builds) + Settings → About mark
  src/review.rs         git diff model: sources, parsing, context gaps, changed-files tree
  src/review_image.rs   Before / After previews of a diff's changed images: blob reads at the diff's
                        revisions (off-thread, cached by blob id), pixel size and file size
  src/checkpoint.rs     per-turn git snapshot refs (refs/orbit/…) backing Review's Last Turn
  src/highlight.rs      paint-only syntax lexer for diff lines (Waku port, 16 languages)
  src/sidepane.rs       Review pane: virtualized diff, sticky file headers, tree, source menu
  src/sidepane/comments.rs  its comment controls: gutter +, line cursor, the field, scrolling;
                        comments/draw.rs draws drafts and the field, comments/threads.rs
                        threads, the open count and Not in this view
  src/git.rs            git plumbing: branch discovery, review diffs, status/staging/history/graph
  src/gh_html.rs        GitHub bodies (Markdown + raw HTML) → the Markdown transcript_view.rs reads
  src/git_panel.rs      full-page Git surface: Changes / History / Graph + commit bar
  src/terminal.rs       bottom terminal panel (⌘J): tabbed shells (one PTY per tab, background tabs keep
                        running) with each tab's login-shell profile mark; alacritty_terminal VT grid,
                        GPUI canvas render, keys/selection/paste
  src/ui/               the component layer (INTENT.md D22): every UI element has one owner
                        here. `ui/prelude.rs` is the everyday import (`use crate::ui::prelude::*`);
                        named components come from their module. `ui/style/` control states,
                        press, material (`card_surface`) and text (`num_font`, `text_width`, the group label `section_label`/`section_count`);
                        `ui/button.rs` `Button`/`IconButton`/`ButtonGroup`/`LinkButton`;
                        `ui/confirm.rs` `ConfirmPrompt` (the one blocking question before a
                        destructive action); `ui/chip.rs` `ChipButton`/`Badge`;
                        `ui/banner.rs` `Banner`; `ui/a11y.rs` `announcer` and the disabled/toggled
                        states a screen reader is given (tests: `app/a11y_tests.rs`);
                        `ui/feedback.rs` empty/error/spinner/progress/skeleton; `ui/field.rs`
                        `TextField`/`FormRow`/`search_field`; `ui/menu.rs` `MenuState`/`MenuCursor`;
                        `ui/popover.rs` `dropdown_below/above`, `column_menu`, dismissal;
                        `ui/dialog.rs` `ModalHeader`/footer/`modal_button`/`ModalFocus`;
                        `ui/row.rs` picker/nav/setting rows + `RowState`/`list_row`;
                        `ui/text.rs` `EllipsizedLine` (a one-line run that ends in "…" at its painted
                        width; GPUI's `truncate()` does not cut a flex child),
                        `ui/card.rs` `card`/`section`/`stat_tile`, `ui/table.rs`, `ui/tree.rs`, `ui/tab.rs`, `ui/drawer.rs`, `ui/list.rs` (`virtual_list`),
                        `ui/diff.rs`, `ui/status_bar.rs`, `ui/rail.rs`, `ui/toast.rs`,
                        `ui/avatar.rs`, `ui/lightbox.rs`, `ui/kbd.rs`, `ui/switch.rs`,
                        `ui/resize.rs`, `ui/chrome.rs`, `ui/glyph.rs`, `ui/icon.rs`, `ui/tooltip.rs`.
                        `ui/*` may use theme/motion/i18n/gpui and must NOT import a surface
                        (`scripts/check_ui_layers.py`); no element gets a second owner
                        (`scripts/check_ui_owners.py`). See docs/plans/ui-component-layer.md
  src/theme/tokens.rs   Zed design tokens (DynamicSpacing, TextSize, IconSize, ButtonSize, ElevationIndex + elevation_2/3, component metrics) resolved through the Theme; see INTENT.md D11
  src/providers.rs      provider catalog + models.json / auth.json read/write for Settings → Providers (provider metadata introspected from pi-ai; curated table is the fallback)
  src/provider_accounts.rs  extra provider accounts: ~/.orbit-pi/accounts.json (name, provider,
                        `<provider>~<slug>` alias), v1 migration, the alias label registry
  src/app/provider_accounts.rs  Accounts panel (add/rename/remove, sign-in state), account rows,
                        Add/Rename modal, restart pi on change
  src/app/auth_prompt.rs  transient OAuth text/authorization-code field and profile API-key save
  docs/provider-accounts.md  accounts as alias providers: storage, extension, migration, limits
  src/request_budget.rs image bytes in the history vs the model's request-body cap (no UI, no I/O)
  src/transcript_view/tool_lists.rs  todo/plan checklists and search results as list cards
  src/transcript_view/review_rows.rs  sent review comments as cards and the review tools' rows;
                        both open their thread
  src/quota.rs          account quota/balance/spend reducer over the `quota.*` RPC and the bridge's session entries (no secrets, no I/O)
  src/access.rs         access mode (Supervised / Auto-accept edits / Full access): persistence to `~/.orbit-pi/access.json`, which the guard extension reads
  src/sandbox.rs        the sandbox switch (`~/.orbit-pi/sandbox.json`) and the saved sites and folders (`sandbox-allow.json`), both shared with the guard extension (D36)
  src/permissions.rs    per-command / per-agent permission rules: tool families, scope, glob matching,
                        `~/.orbit-pi/access-rules.json` (the guard reads it fresh per call), lenient + atomic;
                        see docs/permissions.md
  src/computer_permissions.rs  computer-use policy (D27): `~/.orbit-pi/computer-use-permissions.json`
                        (off by default, per-operation blocks; strict, never overwritten when invalid)
                        and the helper's `permission-status` / `request-permissions` replies
  src/computer_use/     autonomous app control (D27): `grants.rs` the per-session grant table, levels and `Action`,
                        `wire.rs` helper/relay JSONL types, `host.rs` helper process + per-session
                        socket server, `relay.rs` request routing to the approval card, `peer.rs`
                        peer-pid check, `tools.rs` per-tool routing (params, image↔window points) and
                        `app_batch`; `mod.rs` ties them (macOS only)
  src/app/computer_use_ui.rs  the per-app approval card, toast for a parked chat's request, grant
                        revocation on session close/replace, and Settings-off ending a capability's grants
                        in every chat (`end_computer_capabilities`)
  src/app/computer_grants_ui.rs  Settings → Permissions → Active grants: every chat's grants (on screen,
                        parked, parked before its file) from in-memory host snapshots, re-read on the
                        heartbeat while the page shows; rows address their chat by host socket path, with
                        Revoke (one app / the clipboard), Stop (full control) and Stop all, none asking
  src/computer_use/preview.rs  the live-preview slot (D27): the latest decoded-ready frame per session,
                        the wanted switch, window pinning, stop reasons and `Acted` events
  src/computer_use/locks.rs  one chat per app and one chat in full control: claims with generations, the
                        holder's chat title for refusals
  src/computer_use/screen.rs  full-screen control and the clipboard (D27): the card flow, display and shot
                        state, pause/Resume, Esc Esc, end reasons, the screen tools' routing
  src/app/computer_badge_ui.rs  the full-control badge: a non-activating, capture-excluded panel on every
                        Space with Stop / Resume, synced from the holder's state on the heartbeat
  src/app/computer_pointer_ui.rs  the agent's pointer: `paint_agent_pointer` and `paint_ring` (also used over the live
                        picture) and the click-through window over the real app, hidden while covered
  src/computer_dock.rs  the live computer-use view's per-session state (steps, activity, gliding pointer,
                        last action, fading ring)
  src/app/computer_dock_ui.rs  the live band on the composer tray (thumbnail, step and last action,
                        Open app / Stop / Enlarge) and its enlarged full-window view with the window
                        switcher; the picture decoded off-thread and the heartbeat wiring
  src/computer_dock.rs  the Computer dock's per-session state (steps, last action, fading ring)
  src/app/computer_dock_ui.rs  the Computer dock: window switcher with Follow the agent, Stop, the
                        picture decoded off-thread, the top-bar chip and the heartbeat wiring
  src/layout.rs         persisted workbench layout: resizable panel sizes in `~/.orbit-pi/layout.json` (recorded on drag, flushed by the heartbeat once a drag settles)
  src/last_thinking.rs  the thinking level last used on each model, `~/.orbit-pi/last-thinking.json`, put back after a model switch
  src/small_store.rs    small JSON files a press changes: one writer thread, and a lock on the file against other Orbit processes
  src/fast_mode.rs      OpenAI fast mode: the models with a fast rate (the extension's `models.json`) and the sessions that turned it on, `~/.orbit-pi/fast-mode.json`
  src/workflow.rs       workflow mode (Plan / Build / Ask): per-session persistence to `~/.orbit-pi/workflow.json`, which the workflow extension reads
  src/subagent_file.rs  the agent file format: a lenient reader for `~/.pi/agent/agents/*.md` and a surgical writer that changes only the five keys Orbit owns (name, description, model, thinking, tools), preserving comments, key order, foreign keys and the body
  src/subagents.rs      the Orbit-only half of an agent: `~/.orbit-pi/subagents.json` (enabled, pinned workflow mode, limits), lenient + atomic, preserved for unknown entry fields
  src/subagent_log.rs   a delegated child's live transcript: tails the extension's event log
                        (`~/.orbit-pi/subagent-logs/`, trusted paths only) off the UI thread and
                        feeds pi's own events into a second `Transcript` for its Subagents entry (D24)
  src/subagent.rs       the delegation card's pure half: parses the `subagent/1` details payload leniently and exposes the run's facts (live activity, counts, usage, elapsed); unknown shapes degrade to the generic activity card
  src/bundled_extensions.rs  materializes the bundled pi extensions (quota bridge + access guard + auto-title + workflow + subagents) under `~/.orbit-pi/`, spawns every session with `--extension`, and exports the entry points as `ORBIT_BUNDLED_EXTENSIONS` for child sessions
  src/commit_message.rs one-shot, tool-free `pi -p` conventional-commit generation
  assets/icons/         Hugeicons Stroke Rounded and Tabler SVGs (MIT, 1.5px stroke) + provider brand marks
  assets/fonts/         SymbolsNerdFont-Regular.ttf
  assets/wallpapers/    bundled built-in backgrounds (2560 px JPEGs) + thumbs/ (240 px) + CREDITS.md
  assets/app-icon.png   512px app mark (from assets/icons/logo-icon.png)
  dev-assets/alpha-app-icon.png  512px Alpha mark; macOS debug-only asset overlay (scripts/make-alpha-icon.sh)
crates/orbit-rpc/       pi CLI process + JSONL protocol
  src/client.rs         spawn, writer/reader/stderr threads, kill-on-drop
  src/types.rs          CommandBody / Event (permissive serde) + auth.* / quota.* wire types
  src/remote.rs         ssh target validation, ssh argv, the guarded remote launch script (guard +
                        workflow extension), and the short host scripts (probe, install, key, mode, clone, copy,
                        session list)
  tests/remote_fake_ssh.rs  fake-ssh round trip: guard installed, mode pinned, RPC over ssh stdio
  docs/auth-rpc.md      provider-auth RPC server contract (secrets never cross it)
  docs/quota-rpc.md     provider-quota RPC server contract (normalized, non-secret)
  tests/live_pi.rs      live get_state / prompt / process-alive (skip if no pi)
  tests/live_catalog.rs live get_available_models + thinking levels
  tests/auth_fake_pi.rs scripted-server coverage of the auth.* round trip
  tests/quota_fake_pi.rs scripted-server coverage of the quota.list round trip + `--extension` forwarding
contrib/pi-auth-rpc/    apply.mjs: inject auth.* into an installed pi build
                        (browser OAuth until pi ships the server upstream; also auth.respond
                        for pasted codes and auth.set_api_key through pi's locked writer)
contrib/pi-quota-rpc/    apply.mjs + quota-handler.js: inject quota.list into an
                        installed pi build (per-provider usage adapters)
                        quota-handler.test.mjs: node --test coverage of the
                        network-free adapters (unsupported + dispatch)
contrib/orbit-quota-extension/  Orbit's bundled pi extension (loaded with
                        `pi --extension`): fetches quota via pi's own auth and
                        appends normalized `orbit:quota` session entries.
                        adapters.js is the extension twin of quota-handler.js;
                        index.test.mjs / adapters.test.mjs are `node --test`
contrib/orbit-guard-extension/  Orbit's bundled pi extension (loaded with
                        `pi --extension`): hooks `tool_call`, asks the user
                        (via `ctx.ui.select` → `extension_ui_request`) before
                        mutating calls the active access mode does not
                        auto-approve, offering Allow once / Always allow this
                        tool / Deny. policy.js holds the decision table, the
                        `~/.orbit-pi/access-allow.json` allowlist, and the
                        per-command / per-agent rules Settings → Permissions
                        writes to `~/.orbit-pi/access-rules.json` (rule →
                        allow / ask / deny, most specific scope first);
                        sandbox.js turns the sandbox's rules into a Seatbelt
                        profile and sandbox-tool.js is the `bash` that runs
                        under it (D36; no package.json in the local install).
                        network.js is the proxy that asks about each site a
                        sandboxed command connects to, plain-git.js which
                        git commands leave it unasked, approvals.js what was
                        allowed and for how long
                        (`~/.orbit-pi/sandbox-allow.json`).
                        sandbox.test.mjs drives the real `sandbox-exec`, so it
                        skips inside another sandbox: run it in a terminal.
                        policy.test.mjs / index.test.mjs are `node --test`
contrib/orbit-title-extension/  Orbit's bundled pi extension (loaded with
                        `pi --extension`): when a turn settles, asks a model
                        for a short title from the session's first exchange
                        and sets it with `pi.setSessionName`. Any session
                        without a name is titled (a resumed untitled one
                        included); an existing name is only replaced by the
                        details panel's explicit `/generate-title`, and a
                        transient failure is retried on a later settle, up to
                        three times.
                        Reads `~/.orbit-pi/auto-title.json` (the model is the
                        active session model unless Settings → Agent picks
                        one); title.js is the pure helper set and both
                        files are `node --test` covered
contrib/orbit-workflow-extension/  Orbit's bundled pi extension (loaded with
                        `pi --extension`): scopes a session to Plan/Build/Ask.
                        Plan and Ask drop the write tools (`pi.setActiveTools`),
                        gate `bash` to a read-only allowlist on `tool_call`,
                        and inject mode guidance on `before_agent_start`.
                        Reads the per-session mode from `~/.orbit-pi/workflow.json`
                        fresh on every hook; policy.js is the pure decision
                        table and both files are `node --test` covered
contrib/orbit-review-extension/  Orbit's bundled pi extension (loaded with
                        `pi --extension`, locally and in the SSH bundle, never in a
                        subagent): the `review_comments`, `review_reply`, `review_resolve`
                        and `review_comment` tools (tools.js) and `/orbit-review-state`,
                        which stores Resolve / Reopen without starting a turn (index.js).
                        threads.js reads the same prompt blocks and folds the same entries
                        as `src/review_comments/`; both run `fixtures/{format,fold}.json`.
                        The guard and workflow extensions let these tools run unprompted
                        only when pi reports the `ORBIT_REVIEW_EXTENSION` path as their
                        source. All `node --test` covered
contrib/orbit-ask-extension/  Orbit's bundled pi extension (loaded with
                        `pi --extension`, locally and in the SSH bundle, never in a
                        subagent): the `ask_user_question` tool behind the question panel
                        (`src/ask.rs`), registered on `session_start` unless the user has a
                        question tool of their own. Trusted by the guard and workflow
                        extensions through `ORBIT_ASK_EXTENSION`; `node --test` covered
contrib/orbit-fast-mode-extension/  Orbit's bundled pi extension (loaded with
                        `pi --extension`, never in a subagent or over SSH): adds
                        `service_tier: "priority"` to OpenAI requests of the sessions in
                        `~/.orbit-pi/fast-mode.json`, read on every request, and prices
                        Codex replies at the fast rate. models.json is shared with
                        `src/fast_mode.rs`; `node --test` covered
contrib/orbit-accounts-extension/  Orbit's bundled pi extension (loaded with
                        `pi --extension`): registers every extra account in
                        `~/.orbit-pi/accounts.json` as a copy of its built-in
                        provider under `<provider>~<slug>`, so all accounts
                        sign in separately and are live in one session.
                        aliases.js is the pure helper; `node --test` covered
contrib/orbit-subagents-extension/  Orbit's bundled pi extension (loaded with
                        `pi --extension`): registers the `subagent` tool, which
                        runs one child `pi --mode json -p --no-session` per
                        delegated task and returns only its report and cost.
                        agents.js discovers `~/.pi/agent/agents/*.md` and derives
                        the child's ceiling from its `tools:` line; run.js is the
                        argv/env/prompt + JSONL fold; mode.js reads
                        `~/.orbit-pi/{subagents,workflow,access}.json` and decides
                        what the session mode permits; resources.js forwards the
                        inherited guardrail extensions; log.js tees each child's
                        event lines into `~/.orbit-pi/subagent-logs/` for its live
                        Subagents entry (D24). All `node --test` covered
contrib/orbit-computer-use-extension/  the macOS `computer_use` pi tool (D27):
                        snapshot / buttons / press / record, plus (App control) the relayed
                        `request_access` / `app_screenshot` / `app_click` tools via `relay.js`. Re-reads the policy
                        file before asking, before launching the helper and before
                        returning; never runs remote or in a subagent. SKILL.md is
                        the `orbit-computer-use` skill. Shipped *inside* the helper
                        bundle (Contents/Resources), not under `~/.orbit-pi/`, and
                        loaded with `--extension` + `--skill`; `node --test` covered
contrib/orbit-computer-use-helper/  the native Swift helper, `Orbit Computer Use.app`,
                        nested at `Contents/Helpers/` (and in OUT_DIR for `bacon run`).
                        Relaunches itself as its own responsible process
                        (Responsibility.swift) so macOS grants belong to it, not
                        Orbit; window picker + consent (main.swift), AX buttons and
                        press (Accessibility.swift), window recording
                        (Recording.swift), the per-session serve loop for app control
                        (Serve.swift, Screen.swift full-screen control: displays, shots, input, the Esc Esc / mouse watch tap;
                        Clipboard.swift the text clipboard; with Preview.swift the one-window ScreenCaptureKit preview stream, and ServeAX.swift for the Accessibility plumbing: element find,
                        menu walk, the secure-field chain, window match), shared policy (Policy.swift, tested by
                        tests/PolicyTests.swift). Built and signed by
                        scripts/build-computer-use.sh (from build.rs, run-bundled.sh,
                        make-dmg.sh), which reuses an unchanged signed bundle so
                        grants survive rebuilds. Guide: docs/computer-use.md
assets/icons/           logo-icon.png app-icon source + icon.icns / icon.ico / icon.png
                        + alpha-logo.png / alpha-logo.icns (macOS debug builds)
PRODUCT.md  INTENT.md  README.md  AGENTS.md  PRIVACY.md
```

Workspace edition is **2021**. Use the [pinned Rust toolchain](../rust-toolchain.toml) and the exact GPUI pins in the [app manifest](../crates/orbit-pi/Cargo.toml). The root [`Cargo.lock`](../Cargo.lock) is the lockfile; ignore a nested `crates/orbit-pi/Cargo.lock` if present.

Override the pi binary with `PI_BIN` (default: `pi` on `PATH`).

## Library reference — read the docs before writing usage

The manifests declare dependency requirements; lockfiles record resolved
versions. Look up unfamiliar APIs at the resolved version and follow existing
repo patterns. Keep useful findings for the task instead of repeating lookups.
Look-up order:

1. **This repo.** `rg "gpui::" crates/orbit-pi/src` finds call sites; the file map
   above says which module owns what.
2. **The pinned source** (the authoritative API surface):
   `~/.cargo/registry/src/index.crates.io-*/<crate>-<version>/`. Read the relevant
   source directly; generating local docs with `cargo doc` is optional, not a
   prerequisite for an edit.
3. **docs.rs at the pinned version:** `https://docs.rs/<crate>/<version>`. Thin or
   missing for pre-1.0 crates — then (2) is the doc.
4. **Upstream precedent:** Zed `crates/gpui` for GPUI, the Waku file map below for
   patterns. Precedent, not a spec.

### Rust — UI and app runtime (`crates/orbit-pi`)

| Crate | Owns here | Docs | Repo rules |
|---|---|---|---|
| `gpui`, `gpui_platform` 0.3.0 | elements, windows, input, lists, native backends | `vendor/gpui` · https://docs.rs/gpui_platform/0.3.0 | Exact pins (D4). See *GPUI 0.3.0 API notes*. `list()` needs a definite height; rows are plain flex trees, no component library. |
| `rust-i18n` 4.2 | `t!` lookups, YAML locales | https://docs.rs/rust-i18n/4.2.0 | `locales/en.yml` is the source of truth; other locales are generated. Placeholder binding names must match the key exactly. Never hard-code user-facing English. |
| `rfd` 0.18 | file pickers (attach, screenshots, export) | https://docs.rs/rfd/0.18.0 | Use `AsyncFileDialog`, or gpui's `prompt_for_paths` for folders. **Never** the blocking `FileDialog`: it runs a nested main-thread modal loop that re-enters the app and panics with `already borrowed`. |
| `include_dir` 0.7 | `assets/` as a `gpui::AssetSource` | https://docs.rs/include_dir/0.7.0 | Packaged builds must not read assets from cwd. |
| `ignore` 0.4 | gitignore-aware workspace walk | https://docs.rs/ignore/0.4.0 | Walk off the UI thread and post a snapshot; do not hand-roll `read_dir`. |
| `notify-debouncer-mini` 0.8 | session-store and workspace watchers | https://docs.rs/notify-debouncer-mini/0.8.0 | Debounce, scan off-thread, only drain a list on the heartbeat. A `Rescan` batch means events were lost: refresh everything (`watch::batch_wants_refresh`). |
| `serde` / `serde_json` 1 | JSONL envelopes, on-disk stores | https://serde.rs | Permissive protocol parsing: unknown shapes pass through as raw JSON; no `deny_unknown_fields` on RPC types. |
| `anyhow` 1 | context on fallible plumbing | https://docs.rs/anyhow/1 | `Context` at boundaries; no `unwrap`/`expect` in a render path or on RPC data. |
| `ed25519-dalek` 3 | release-signature verification | https://docs.rs/ed25519-dalek/3 | Verify before writing bytes to disk. No skip or fallback path. |
| `ml-dsa` 0.1.3 | post-quantum release-signature verification (FIPS 204) | https://docs.rs/ml-dsa/0.1.3 | Pure Rust, so no C/CMake build dependency. Ed25519 stays mandatory; an ML-DSA signature is required too whenever the build trusts an ML-DSA key (D28, `docs/quantum-readiness.md`). Never relax that to a fallback. |
| `chrono` 0.4 | local timestamps | https://docs.rs/chrono/0.4 | `default-features = false` + `clock`; formatting only. |
| `base64` 0.22 | image payloads over RPC | https://docs.rs/base64/0.22 | Prompt attachments only, never state files. |
| `image` 0.25 | wallpaper decode, resize, blur, effect | https://docs.rs/image/0.25 | Decode once into the wallpaper cache (`wallpaper::prepare`), bounded by `MAX_EDGE`/`EFFECT_MAX_EDGE`; never re-decode per frame. |
| `devicons` 0.6 | file-type glyphs | https://docs.rs/devicons/0.6 | Needs the bundled Nerd Font; resolve the family once per frame, fall back to text. |
| `unicode-segmentation` 1 | grapheme clusters | https://docs.rs/unicode-segmentation/1 | Caret and selection math is grapheme-based; never index a string by byte. |
| `futures` 0.3 | `BoxFuture` + oneshot for the image loader | https://docs.rs/futures/0.3 | Only the pieces gpui's traits need. |
| `reqwest` (as `zed-reqwest`) 0.12.15-zed | update feeds, avatars, GitHub metadata | https://docs.rs/zed-reqwest | Same crate version gpui links — never add a second `reqwest`. Off-thread, and only traffic the user asked for (see *Privacy*). |
| `url` 2.5 | update-feed URLs, `termy://` deep links, MCP validation | https://docs.rs/url/2.5 | Parse, never string-concat a URL. |
| `alacritty_terminal` 0.26 | terminal grid + VT/ANSI | https://docs.rs/alacritty_terminal/0.26 | `default-features = false`. It owns parsing and the grid; `terminal.rs` owns PTY threads and paint. No second terminal crate. |
| `crossbeam-channel` 0.5 | PTY → UI event channel | https://docs.rs/crossbeam-channel/0.5 | Nothing on the writer thread may block on the UI. |
| `flate2` 1 / `tar` 0.4 | unpack the signed Unix update | https://docs.rs/tar/0.4 | Unpack into a fresh directory; verify before swapping. |
| `libc` 0.2 | `kill(pid, 0)` liveness probe | https://docs.rs/libc/0.2 | Unix only, smallest possible surface. |

### Rust — platform

| Crate | Owns here | Docs | Repo rules |
|---|---|---|---|
| `cocoa` `=0.26.0` | Dock icon when running unbundled | https://docs.rs/cocoa/0.26.0 | Pinned to gpui's own pin; `#[cfg(target_os = "macos")]` only. |
| `notify-rust` 4 (Linux) | is a notification service running | https://docs.rs/notify-rust/4.19.0 | Only `get_server_information`, a blocking D-Bus call, off the UI thread. GPUI posts the banners through the same crate; never post through it directly. |
| `objc2` 0.6 + `objc2-app-kit` / `objc2-foundation` / `objc2-user-notifications` 0.3 + `block2` 0.6 | window chrome, "open in" icons, notification banners, locale | https://docs.rs/objc2/0.6 | One objc2 generation across the tree; enable only the framework features actually used; every `unsafe` block carries a comment. |
| `windows-sys` 0.61 | Win32 shell, GDI, window messages | https://docs.rs/windows-sys/0.61 | `#[cfg(windows)]`; features are opt-in. |
| `raw-window-handle` 0.6 | HWND for window drag and the caption | https://docs.rs/raw-window-handle/0.6 | Must stay on gpui's version. |
| `embed-resource` 3 (build) | exe icon, version metadata, manifest | https://docs.rs/embed-resource/3 | `gpui_platform` enables `windows-manifest`; `vendor/gpui/build.rs` skips embedding a second `RT_MANIFEST` to avoid `CVT1100`. |

`crates/orbit-rpc` depends on `serde`, `serde_json`, and `anyhow` only. Keep it
that way: it is a transport, not a place for UI, HTTP, or runtime helpers.

### Node — bundled pi extensions (`contrib/`)

Zero npm dependencies: plain ESM, Web Platform APIs, and `node --test` for
coverage. The extension API is documented **in the installed pi package**, not
the web — read it before adding a hook:

```
~/.pi/agent/install/releases/$(cat ~/.pi/agent/install/current-version)/node_modules/@earendil-works/pi-coding-agent/docs/
  extensions.md        hooks, ctx.ui, ctx.modelRegistry, setActiveTools
  rpc-extension-ui.md  how ctx.ui.* travels over RPC as extension_ui_request
  rpc.md, settings.md, security.md
```

Rules: fail closed (block the tool call when no UI can confirm), read
`~/.orbit-pi/*.json` fresh on every hook so a settings change re-arms live
sessions, keep the decision table in a pure module (`policy.js`, `title.js`,
`adapters.js`) with a `.test.mjs` beside it, and never add a package — these
files are materialized under `~/.orbit-pi/` and run in the user's pi process.

### Frontend — `marketing/` only

`next` 16.3.5 · `react` / `react-dom` 19.2.8 · `@base-ui/react` 1.8 ·
`@hugeicons/react` · `tailwindcss` v4 · `shadcn` 4 · `tw-animate-css`.
Docs: https://nextjs.org/docs · https://react.dev · https://base-ui.com/react ·
https://tailwindcss.com/docs · https://ui.shadcn.com.

This tree is the landing page, not the app: nothing here may be imported by
`crates/orbit-pi` (Hard rule 1). Use the existing primitives in
`marketing/src/components/ui` and the site's tokens in `globals.css`; do not add
a second component library.

### CLIs Orbit shells out to

| Tool | Used for | Rules |
|---|---|---|
| `pi` | the agent runtime, `pi mcp list --json`, `pi update self` | One child per open session. Docs: the installed package path above; override with `PI_BIN`. |
| `git` | every Git operation, worktrees, plugins from git URLs | No `git2`/libgit2. Run off-thread, read the exit code and stderr, and surface them. |
| `gh` | issues, pull requests, auth status, attachments | May be missing or signed out: branch on that instead of assuming, and fall back to the web flow. |
| `node` | extension and plugin installs, `node --test` | The first-run check reports it missing; never shell to it from a render path. |
| `python3` | repo scripts, stdlib only | `scripts/check_i18n.py` and the other `check_*` guards, release tooling. Not a runtime dependency. |
| `cargo` | build, test, clippy, `cargo doc` | `cargo build --workspace` stays warning-free. |

### Already solved in-repo — do not add a crate for these

- **Markdown/GFM** — the renderer in `transcript_view.rs` is a Waku port and must
  stay paint-only so streaming never reflows.
- **Syntax highlighting** — `highlight.rs` (paint-only diff/code lexer).
- **Charts** — Usage is painted directly in `src/usage/`.
- **Git** — the `git` CLI, not libgit2.
- **State management / DI / component library / a second HTTP client / tokio /
  an editor widget** — gpui entities, `src/ui/`, `widgets.rs`,
  `zed-reqwest`, gpui's smol runtime, and `ComposerInput` cover these.

No new dependency without a stated reason (also in *Verification*). When one is
justified, pin it, say in the PR why the in-repo path or an existing crate does
not cover it, and add it to the table above.

## Localization (i18n)

UI copy is translated through [rust-i18n](https://github.com/longbridgeapp/rust-i18n).
`locales/en.yml` is the **source of truth** for keys, their order, their
placeholders and the English text. Each of the other nine locale files holds
that language's translations and is edited by hand; `check_i18n.py` keeps
them in step with `en.yml`:

```
python3 scripts/check_i18n.py --sync  # add/drop locale keys to match en.yml (keeps translations)
cargo test -p orbit-pi --bin orbit-pi i18n  # completeness guard
python3 scripts/check_i18n.py         # key, placeholder and locale-file guard
python3 scripts/check_states.py       # interaction states must come from the contract
python3 scripts/check_motion.py       # animations must use a motion primitive
python3 scripts/check_keyboard.py     # every key binding lands in a declared context
python3 scripts/check_ui_layers.py    # ui/ imports no surface; material resolved once
python3 scripts/check_a11y.py         # every icon-only control has a name
python3 scripts/check_ui_owners.py    # one owner per UI element; raw buttons/popovers only go down (--update)
python3 scripts/read-perf.py          # frame-time captures from a debug build (⌘⌥P)
python3 scripts/run-perf.py           # scripted frame-time runs; --save / --compare (docs/performance-baseline.md)
```

- **Ships:** English, 简体中文 (`zh-CN`), 日本語 (`ja`), 한국어 (`ko`),
  Español (`es`), Français (`fr`), Deutsch (`de`), Português do Brasil
  (`pt-BR`), Русский (`ru`), Italiano (`it`) — plus `System`, which resolves
  through the OS preferred language (`AppLanguage::from_locale_id`).
- **Call sites:** wrap literals with the crate-root macros — `tr!("key")` for
  plain text, `tr!("key", count = n)` for `%{count}` interpolation, and
  `tr_cow!("key")` only on hot render paths that borrow. Never hard-code
  user-facing English in a render path; add a key instead. The binding name
  must match the key's placeholder exactly (`count = n`, not `total = n`):
  rust-i18n leaves an unbound `%{name}` literal in the rendered string.
  `scripts/check_i18n.py` fails on a key/placeholder mismatch, so run it after
  touching call sites.
- **Translations** live in `locales/<locale>.yml`, under the same key as the
  English. A value left in English is flagged as untranslated unless
  `scripts/i18n_untranslated_baseline.json` lists it; a translation must keep
  the English value's `%{…}` placeholders.
- **Keys** are `surface.slug` (`settings.general`, `transcript.thinking`) so a
  translator sees context; identical English can appear under several keys.
- **Native menu:** `set_app_menus` rebuilds the macOS menu bar when the
  language changes (`theme::set_ui_prefs` calls it).
- **Placeholders:** a `ComposerInput` placeholder must be set with
  `.with_placeholder_key("surface.slug")` (plus `.with_placeholder_var` for
  `%{…}` values), not `.with_placeholder(tr!("…"))`. The key resolves at paint
  time, so long-lived search fields (settings/provider/model filters, the
  side pane, git panel, usage page) follow a language change without being
  rebuilt. `.with_placeholder` is only for literal, untranslated text such as
  `sk-…` or a URL example.

### Adding a string

1. Wrap the literal with `tr!("surface.slug")` at the call site.
2. Add `surface.slug: "English"` to `locales/en.yml` (append; keep key order).
3. Run `python3 scripts/check_i18n.py --sync`: every locale gains the key, in
   `en.yml`'s order, with the English text.
4. Replace that English with the translation in each `locales/<locale>.yml`.
5. Run `python3 scripts/check_i18n.py` and
   `cargo test -p orbit-pi --bin orbit-pi i18n` once after the string edits are complete.

Removing or renaming a key is the same: edit `en.yml`, run `--sync` (a removed
key is dropped from every locale; a renamed one comes back in English, so
carry its translations over).

## Current state

The product is the GPUI app (`bacon run`). The former React/Vite/Tauri
stack is gone; do not resurrect it.

### Shipped architecture

| Area | Source | Current behavior |
|---|---|---|
| Shell | `app.rs`, `view.rs` | Native desktop shell with sidebar, top bar, transcript, composer, status bar, contextual panes, and platform window chrome. |
| Sessions | `sessions.rs`, `app/session.rs` | Reads pi sessions from `PI_CODING_AGENT_SESSION_DIR` or `<agent dir>/sessions/`; supports new/open/switch/clone, workspace grouping, parked background processes, and session persistence. |
| RPC | `crates/orbit-rpc/` | One `pi --mode rpc` child per live session, JSONL over stdio, permissive event parsing, typed commands for the currently used protocol surface. |
| Transcript | `transcript.rs`, `transcript_view.rs`, `message_scroller.rs` | Virtualized streaming transcript with tail-following, jump-to-latest, tool activity, markdown/code rendering, find, and error states. |
| Composer | `composer.rs`, `app/composer_ops.rs` | Multiline input, commands, file mentions, image attachments, queued follow-ups, steer, abort, and access/workflow controls. |
| Explorer / Files | `src/explorer/` | Gitignore-aware workspace tree, keyboard navigation, file editor, Markdown/image views, autosave, file operations, and honest binary/oversized/non-UTF-8 states. |
| Review / Git | `review.rs`, `sidepane.rs`, `review_comments/`, `git.rs`, `git_panel.rs`, `worktree.rs`, `worktree_setup.rs`, `app/worktrees.rs` | Diff review, changed-file navigation, Git status/history/graph, staging, commit, branch operations, comment threads on lines (D34), GitHub issue/PR workflows where `gh` is available, and Git worktrees as first-class workspaces (optional setup script, sessions rooted in the worktree). |
| Agent controls | `access.rs`, `workflow.rs` | Supervised/Auto-accept edits/Full access and Plan/Build/Ask workflow modes. These are extension-backed controls, not a sandbox; `sandbox.rs` switches on the real one (macOS, D36). |
| Settings | `app/settings.rs`, `providers.rs`, `auth.rs`, `quota.rs`, `skills_ui.rs` | General/runtime/agent/worktrees/skills/plugins/models/appearance/providers/about/shortcuts plus provider auth, model catalog, quota, skills and plugin management. |
| Native infrastructure | `notifications.rs`, `pi_update.rs`, `app/open_in.rs` | Desktop notifications, pi self-update, open-in-editor/terminal integration, and native menus. |

### Important implementation truths

- Session truth lives in pi's session store and live RPC events.
- Orbit must not fabricate capabilities, metrics, state, provider information, or
  successful operations.
- Access modes are an extension-backed confirmation guard, not a sandbox. The sandbox (D36, macOS) confines `bash` commands only.
- Plan/Build/Ask are extension-backed workflow modes.
- Git/file/network work that can block rendering must run off the UI thread.
- Long lists and transcripts must remain virtualized.
- The command palette and keyboard shortcuts must invoke the same underlying actions
  as menus/buttons.
- Theme values come from the shared theme system; components must not introduce
  hardcoded palette values.
- Sizes come from `theme::tokens` (Zed's design tokens, D11): new chrome uses
  `DynamicSpacing` / `TextSize` / `IconSize` / `ButtonSize` / `Radius` and
  `elevation_2` / `elevation_3` instead of px literals. Context menus build on
  `context_menu_surface` / `context_menu_entry` / `context_menu_separator`
  (`ui/menu.rs`). A new element extends its `ui/` owner instead of starting a
  second one; a true one-off says why with `// Bespoke:`.
- Public releases cannot assume the author's providers, models, paths, or machine state.
- Provider HTTP bodies have hard caps (measured: `ollama.com/v1` accepts ~7.5 MB and
  returns `413` at ~8 MB; much larger bodies surface as `400 failed to read request
  body`). `read` images stay in the transcript as base64, so long visual-debug
  sessions hit the cap. Fix with `inputLimits.images.resize` via `modelOverrides` in
  `~/.pi/agent/models.json` and a fresh session — see
  `docs/provider-request-limits.md`. Retrying cannot fix it.

### Known gaps

- Rewind/fork paths are implemented for user-message rewind, the response-footer
  fork chooser and a palette action; GUI verification remains outstanding.
- Screen-reader support (#151) has not been checked by ear with VoiceOver, Narrator or Orca;
  its limits are in `INTENT.md` › *Screen readers (#151)*.
- GPUI API changes must be handled deliberately because the pinned version is
  pre-1.0.
- Mermaid coverage is deliberately a subset: `flowchart`/`graph` renders
  natively (`src/mermaid/`, `docs/mermaid.md`); every other diagram type keeps
  the honest source block. Adding a type means a parser + layout in that module,
  not a new pipeline.
- Do not document roadmap work as shipped until it exists in the repository.

## How the app runs

1. `OrbitApp::new` spawns `PiClient::spawn(cwd, None)` so sessions land in pi's default store (`~/.pi/agent/sessions/`), shared with the CLI. Tests pass `Some("/tmp/…")` via `--session-dir`.
2. On connect it sends `get_state`, `get_available_models`, `get_available_thinking_levels`.
3. [`main_window.rs`](../crates/orbit-pi/src/main_window.rs) spawns one heartbeat on the **app**, not the window. `OrbitApp::tick` drains queued pi events without blocking, even after the window closes; reopening does not start another loop. The next delay is 16 ms for a frontmost window showing a live run, 90 ms otherwise if the window is frontmost or any session is running, and 250 ms when idle in the background.
4. Transcript data has two inlets into the same model: `get_messages` rebuilds; `message_start` / `message_update` / `message_end` mutate live.
5. One `PiClient` = one child. Drop kills the process. `ProcessExited` respawns pi on its own (three tries, refilled only by a run that stayed up — see `AUTO_RESTART_LIMIT`), so the app never sits on a dead transport; when the tryouts are spent it raises the banner and the Reconnect button is the way back.
6. A few seconds after launch the pi self-update check runs off-thread (`pi_update.rs`): a newer pi installs through `pi update self` and reports via toasts; up-to-date or offline stays quiet.

## GPUI 0.3.0 API notes (learned on this repo — save re-deriving them)

> **Reference: Zed.** Use Zed source code as a reference when a task concerns GPUI implementation — layout and styling idioms, focus and key dispatch, virtualized lists, menus and popovers, window and platform behavior — or when an in-house `src/ui` primitive needs a proven native precedent. Zed is the canonical GPUI codebase; read its crates, and read the gpui revision pinned in `Cargo.toml` so the APIs match Orbit.

Read `vendor/gpui`, `vendor/gpui_platform_apple` and `vendor/gpui_platform_windows`
for patched code; use the locked registry sources for the factory and Linux.
Both direct dependencies disable defaults. `gpui_platform` enables `font-kit`,
`runtime_shaders`, `wayland` and `x11`; dev dependencies enable `test-support`
on both crates.

- **Lifecycle:** `cx.on_window_closed` takes a two-argument callback. On Linux,
  `tray.rs` uses `cx.set_quit_mode`: `QuitMode::Explicit` with a working tray,
  `QuitMode::LastWindowClosed` without one. No vendor keep-alive flag is needed.
- **Focus and shortcuts:** use `focus_handle(cx).focus(window, cx)` and
  `modifiers.secondary(cx)`. For `secondary-` chords use `main.rs`'s `key_binding`
  helper (`KeyBinding::load` resolves the host OS), not `KeyBinding::new`.

- **Bootstrap** (`main.rs`):
  ```rust
  gpui_platform::application().with_assets(assets::Assets).run(|cx: &mut App| {
      cx.text_system().add_fonts(vec![/* Cow<[u8]> font bytes */]).unwrap();
      let bounds = Bounds::centered(None, size(px(w), px(h)), cx);
      cx.open_window(WindowOptions {
          window_bounds: Some(WindowBounds::Windowed(bounds)),
          titlebar: Some(TitlebarOptions {
              title: Some(SharedString::from("Orbit Pi")),
              appears_transparent: true,
              traffic_light_position: Some(point(px(12.), px(13.))),
              ..Default::default()
          }),
          focus: true, ..Default::default()
      }, |window, cx| { /* Entity<OrbitApp> */ }).unwrap();
      cx.activate(true);
  });
  ```
  Size the window from `cx.primary_display()` (a hardcoded 1240×840 gets clamped top-left on small/scaled screens). `open_window`'s callback is `FnOnce(&mut Window, &mut App) -> Entity<V>`; create entities with `cx.new(|cx| …)`.
- **App icon:** source is `assets/icons/logo-icon.png`. `icon.icns` is for bundled `.app`s (`package.metadata.bundle`); `scripts/make-dmg.sh` ships it under `dev.orbit.pi`. `bacon run` launches without a bundle, so `app_icon::set_dock_icon()` calls AppKit `setApplicationIconImage` with the embedded 512 PNG, and Settings → About paints the same PNG via `img(app_icon::ASSET)`. **macOS debug builds swap in the Alpha mark** (`assets/icons/alpha-logo.png` → derived `alpha-logo.icns` + `crates/orbit-pi/dev-assets/alpha-app-icon.png`, regenerated by `scripts/make-alpha-icon.sh`; a debug-only asset overlay, so release binaries do not embed it): `debug_assertions` selects `alpha-app-icon.png` for the Dock and About, and `scripts/run-bundled.sh` builds the separate `Orbit Pi Alpha` / `dev.orbit.pi.alpha` bundle from the Alpha icns. Release builds, DMG, and CI still take the production branches (Windows/Linux debug builds keep the production mark).
- **DMG background:** `assets/icons/dmg-background.tiff` is the checked-in DMG window art (800x400 points, 1x and 2x in one TIFF), drawn by `swift scripts/make-dmg-background.swift` — edit the script and re-run it, never the TIFF — and copied into the image as `.background/background.tiff` by `scripts/make-dmg.sh`. It carries the instruction line, the chevrons and the edge colour; the instruction is set in Sora, the website's article face (`scripts/fonts/`, OFL; not shipped in the app). Finder draws the icons and their names on top, in the system font, so move the art and the `DMG_*` positions together. A DMG cannot hide Finder's path bar: it is the reader's own setting, not part of `.DS_Store`, and scripting `pathbar visible` only flips it on the Mac that builds the DMG. With it on, about 340pt of the window stays visible, so keep the labels above that. The window is 800x400 with its title bar, so the art's bottom rows are spare for taller title bars. Finder draws icon-view labels in **black** whenever the window has a background picture or colour (only the default background adapts to Dark Mode; no `.DS_Store`/AppleScript field controls label colour), so the art must stay light where the labels print — roughly y 295..320 under the icons at `DMG_APP_X`/`DMG_DROP_X`/`DMG_ICON_Y` in `scripts/make-dmg.sh`.
- **DMG header icon:** `scripts/make-dmg.sh` copies `assets/icons/icon.icns` to `.VolumeIcon.icns` on the image root and sets the volume's custom-icon bit with `SetFile -a C`. Both must run **after** the Finder layout AppleScript: Finder rewrites the volume's icon state while laying out the window and deletes `.VolumeIcon.icns` if it is already there, which leaves the generic disk in the title bar.
- **macOS chrome:** `appears_transparent` + `traffic_light_position` — no objc2. Drag regions: `.window_control_area(WindowControlArea::Drag)` on the sidebar strip and the top-bar spacer. When the sidebar is hidden, pad the top bar so controls clear the traffic lights (`pl` ≈ 76 px). **`WindowControlArea` is inert on macOS** — `on_hit_test_window_control` is a no-op there and only the Windows backend reads the registered hitboxes, so the drag itself is AppKit's titlebar; anything the system normally does with a titlebar press has to be asked for. Double-click-to-zoom is the case that matters: the second `on_mouse_down` (`click_count == 2`) on a drag strip calls `window.titlebar_double_click()`, which reads `AppleActionOnDoubleClick` and runs the user's own Zoom / Minimize / Fill / Do-nothing choice — do not hardcode `zoom_window()` there, and do not add the same call on platforms where AppKit already handles it.
- **Virtualized lists** (transcript **and** sidebar):
  - Transcript uses `message_scroller.rs` (`ListAlignment::Bottom`, 400px overdraw) — Orbit follows the tail with a past-the-end `scroll_to`. Append while following sticks to the live edge; `remeasure_items` grows the streaming row; scroll away shows **Jump to latest**.
  - Rows are plain GPUI flex trees in `transcript_view.rs` (the `Message` component port was removed — no component library anywhere): Start/End alignment, avatar disc, content column, footer. The footer sits outside the avatar row so the 32px disc stays flush with content; the footer is indented `avatar + row gap` to line up with the content column.
  - Sidebar: `ListState::new(count, ListAlignment::Top, overdraw_px)`.
  - `list(state.clone(), move |ix, window, cx| … .into_any_element())` — the closure is `'static`, so capture `Rc<RefCell<_>>` / `Rc<Vec<_>>`, never `&self`.
  - Stick-to-latest: `scroll_to(ListOffset { item_ix: len, offset_in_item: px(0.) })` (past-the-end).
  - Pin tracking: `set_scroll_handler` — for `Bottom` alignment, `is_scrolled` is "not at bottom", and it only fires for real user scrolls, not programmatic `scroll_to`.
- **`list()` needs a definite height:** default `ListSizingBehavior` is **`Auto`** (no intrinsic height). As a plain block child it lays out at height 0 → `prepaint_items` clears its item list → **nothing paints** (while request_layout's overdraw probe still renders ~3 items — the telltale symptom). Fix: `.h_full()` on the list inside a `flex_1` + `min_h_0` parent. Never wrap a `list()` in an outer `overflow_y_scroll()` div — the list scrolls itself.
- **Async:** use `cx.spawn(async move |this, cx| { … })` for entity tasks and `cx.background_executor().timer(dur).await` for delays. Retain the task for cancellation or detach it.
- **Rendering:** `impl Render { fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement }`.
- **Events:** handlers are `cx.listener(Self::method)`; the listener bound is `Fn(&Event, &mut Window, &mut App)` (not `Context<T>`). `.hover(|s| …)` for hover styles.
- **Simulated clicks stop at the composer tray:** in a `#[gpui::test]`, `cx.simulate_click` reaches controls in the window chrome and the composer row (`.debug_bounds("access-chip")` + click works), but **not** anything inside `composer_tray` — `clear-queue` and the queue row's Edit/Send now ignore it whether the app is busy or not, while calling the same handler directly works. A test that drives those controls by click will fail for that reason, not because the control is broken; assert the handler's effect directly, or verify by hand in `bacon run`.
- **Text wrapping:** The assistant transcript uses `.whitespace_normal()`. There is still **no `WhiteSpace::PreWrap`**. For preformatted blocks (thinking, code), render **one `div()` per line** with a fixed height (e.g. `div().h(px(17.)).child(line)`).
- **Any-elements:** `.into_any()` is on `Element` (concrete types); on an opaque `impl IntoElement` return use `.into_any_element()`.
- **Custom text input:** there is no multi-line editor widget we use. `ComposerInput` is an `EntityInputHandler` adapted from gpui's `input` example (grapheme-aware caret, clipboard, IME stubbed). Keep it single-line until a deliberate composer upgrade (INTENT.md risk #3).
- **Key-binding precedence:** bindings are ordered by dispatch-tree depth (deepest/focused node first); ties at the same depth break by **registration order (later wins)**. Bindings with no context count as the deepest depth. The picker filter uses `.with_key_context("Composer Picker")` so backspace still edits, and picker `enter`/`escape`/`arrows` are registered **after** composer bindings in `main.rs` so they win over `Submit` / `AbortRun`.
- **Popovers:** `anchored().position_mode(AnchoredPositionMode::Local).anchor(Anchor::BottomLeft).offset(…).snap_to_window()` + `deferred(entity)` paints a floating popup (`ui::popover::anchored_popover`). Dismiss with `PopoverExt::dismiss_on_outside` (occlude + `on_mouse_down_out`; never call `on_mouse_down_out` directly). **Click-through:** the same click's mouse-up would re-open the chip — the owner's `DismissGuard` is `arm()`ed on dismiss and the trigger returns early when `swallows()`. Layered `BoxShadow`es (`vec![contact, ambient]`) read as a real modal surface.
- **Picker widths are definite:** give a picker popover a fixed (rem-token) width such as `picker::compact_width`, never `min_w`/`max_w` alone. A shrink-to-fit popover leaves a row's `flex_1` text column no room to grow, so the trailing check or tag collapses onto the label (`the_status_bar_picker_rows_tile_at_one_two_line_height` guards it). Long titles and details truncate and show in full on hover through `PickerRow`'s own tooltip.
- **Picker lists:** **do not use `uniform_list` inside a `deferred` + `anchored` popover** — measured layout can collapse to height 0. Use `max_h` + `overflow_y_scroll` + `ScrollHandle` (Zed `ContextMenu` shape). Keyboard nav must `set_offset` to keep the highlighted row in view. `.on_hover` / `.on_click` live on *stateful* elements (`.id(...)` required).
- **Assets:** implement `gpui::AssetSource` over `include_dir!` so packaged builds don't depend on cwd. SVG icons: `img("icons/….svg")` via helpers in `app.rs`. Provider marks live under `assets/icons/providers/`.
- **Fonts:** `cx.text_system().add_fonts` for embedded `Symbols Nerd Font` (devicons) and the curated catalog under `assets/fonts/bundled/`. `assets::register_zed_fonts` loads IBM Plex Sans / Lilex; `assets::register_bundled_fonts` recursively loads the bundled faces so `theme::UI_FONTS` / `CODE_FONTS` resolve without an OS dependency. Each family is a statically instanced, subset 400/500/600/700 TTF with a normalized name table (one typographic family, unique PostScript names) so font-kit weight selection works. Inter, the default UI face, also has Italic and SemiBold Italic.

## Keybindings (current)

These are the defaults. A person can change them in Settings → Shortcuts (`keybindings.rs`).

| Keys | Action | Context |
|---|---|---|
| `cmd-q` | Quit | global |
| `cmd-n` | New session | global |
| `cmd-r` | Reload session list from disk | global |
| `cmd-,` | Settings | global |
| `cmd-p` | Command palette (sessions / commands / settings) | global |
| `cmd-shift-e` | Toggle project panel (Explorer) | global |
| `cmd-o` / `ctrl-o` | Quick Open File | global |
| `0` / `1`–`9` | Collapse all / expand folders to depth | Explorer tree |
| `cmd-w` | Close the active file tab (last tab closes the Files surface) | `Files` |
| `cmd-shift-w` | Close the Files surface | `Files` |
| `cmd-s` | Save the active file now (autosave is on anyway) | `Editor` |
| `cmd-z` / `cmd-shift-z` | Undo / redo | `Composer` / `Editor` |
| `cmd-shift-i` | Next model | global |
| `cmd-shift-l` | Next thinking level | global |
| `cmd-shift-c` | Copy the newest assistant response (footer copy mirror) | global |
| `cmd-up` / `cmd-down` | Jump to previous / next user turn (rail mirror) | global |
| `escape` / `cmd-.` | Close settings → close picker → `abort` | global / Composer |
| `enter` / `cmd-enter` | Submit prompt | `Composer` |
| `shift-enter` | Newline | `Composer` |
| `ctrl-a` / `ctrl-e` | macOS: start / end of the whole line, however it wraps. Windows and Linux have `ctrl-e` only (`ctrl-a` selects all) | `Composer` / `Editor` |
| `ctrl-b` / `ctrl-f` / `ctrl-p` / `ctrl-n` | macOS only: the same as `left` / `right` / `up` / `down`, prompt history included. Elsewhere these are app commands (`control_key_bindings`) | `Composer` / `Editor`; `ctrl-p` / `ctrl-n` also `Picker` |
| `enter` / `escape` / `up` / `down` | Confirm / cancel / move | `Picker` (registered after Composer) |
| `shift-delete` / `shift-backspace` | Take the highlighted model off Recents | `Picker` (model picker) |
| `enter` / `escape` / `up` / `down` | Run / close / move | `AddMenu` (composer "+" menu; registered after Picker) |
| `enter` / `escape` / `up` / `down` | Select / close / move | `AccessMenu` (composer access-mode picker) |
| `enter` / `escape` / `up` / `down` / `home` / `end` / `right` | Open / close / move / first / last / open the Existing worktrees flyout | `WorkInMenu` (worktree "Work in" picker); inside the flyout its search field takes `Composer Picker` keys (↑/↓/Enter, Escape back to the picker) |
| `enter` / `escape` / `up` / `down` / `home` / `end` | Confirm / cancel / move / first / last | `DialogSelect` (extension select dialog) |
| `enter` / `escape` / `up` / `down` | Confirm / deny / move | `Approval` (inline access-guard bar) |
| `enter` / `escape` / `backspace` | Keep the comment / undo the edit / remove the quote when the comment is empty | `AnnotationComment` (a quote's comment field above the composer) |
| `shift-f10` | Open the transcript selection's menu at the selection (Quote in Composer, copy) | global (registry; the `Sidebar` row menu wins inside the sidebar) |
| `enter` / `space` | Fold / unfold the focused transcript activity summary, tool row or thought row | `ActivityToggle` |
| `m` | Comment on Changes: a line cursor on the current hunk (also in the palette) | `ReviewDiffTree` |
| `up` / `down`, `shift-up` / `shift-down`, `enter`, `escape` | With the line cursor: move, extend, open the comment field, leave | `ReviewDiffTree` |
| `t` / `shift-t` | Next / previous open comment thread | `ReviewDiffTree`, `ReviewThread` |
| `cmd-enter` / `ctrl-enter`, `escape` | Save the comment / cancel (with text, the first `escape` only warns) | `ReviewCommentField` |
| `alt-up` / `alt-down` | Move the row under the cursor in the sidebar — a project group, or a session inside its project (the pointer twin is dragging a header or a session row) | `Sidebar` |
| `pageup` / `pagedown` | Scroll the session preview while it is showing — the pointer's, or the one the cursor paints — because the arrows are already moving the row cursor. A no-op with no preview on screen | `Sidebar` |

## Pi CLI RPC protocol (official spec)

- Start: `pi --mode rpc [--provider …] [--model …] [--name …]` — see `packages/coding-agent/docs/rpc.md` in the pi repo.
- **Framing is strict JSONL, LF only.** Split on `\n`; strip a trailing `\r`; never use a reader that splits on `U+2028/U+2029`. `PiClient` uses `read_until(b'\n')`.
- **Typed in `CommandBody` today:** `prompt` (with `images` + `streamingBehavior`), `abort`, `clear_queue`, `steer`/`follow_up` (with `images`), `set_steering_mode`/`set_follow_up_mode`, `compact`, `set_auto_compaction`/`set_auto_retry`/`abort_retry`, `set_session_name`, `new_session` (with `parentSession`), `bash`, `abort_bash`, `export_html`, `switch_session`, `get_state`, `get_messages`, `get_entries`, `get_available_models`, `set_model`, `cycle_model`, `get_available_thinking_levels`, `set_thinking_level`, `cycle_thinking_level`, `get_commands`, `get_session_stats`, `get_fork_messages`, `fork`, `clone`, `auth.list`, `auth.status`, `auth.login`, `auth.logout`, `auth.cancel`, `auth.respond`, `auth.set_api_key`, plus `Raw(Value)` for anything else.
D
- **Used by the UI today:** `prompt`/`follow_up` (text + images), `abort`, `clear_queue`, `set_follow_up_mode`, `compact`, `set_auto_compaction`/`set_auto_retry`/`abort_retry`, `set_session_name`, `new_session`, `switch_session`, `get_state`, `get_messages`, `get_entries` (bridge quota snapshots, review threads and the session tree; see *`get_entries` readers* below), `get_available_models`, `set_model`, `get_available_thinking_levels`, `set_thinking_level`, `get_session_stats`, and the `auth.*` family when the running pi advertises it (falls back to file/Terminal login otherwise; a selected account profile never uses that fallback because Terminal login writes Default). `SessionState` reads `steeringMode`/`followUpMode`/`autoCompactionEnabled`/`sessionName`/`isCompacting`/`pendingMessageCount` from `get_state`; `PendingQueue` mirrors `queue_update`. `steer` is sent by the composer's steer controls; `clone` by ⌘P, and `get_fork_messages` + `fork` by the rewind picker (`rewind.rs` pairs pi's entry ids with transcript rows). `bash`/`abort_bash` run composer text starting with `!` (`app/shell_run.rs`), `export_html` the whole-session export (`app/html_export.rs`), `cycle_thinking_level` the Next Thinking Level command (`data: null` means nothing to switch to; Next Model uses `set_model`, so hidden models are skipped), and `new_session.parentSession` a linked task. The session tree reads a full `get_entries` and moves with the quota extension's `/orbit-go-to` (`app/session_tree_ui.rs`).
- **`get_entries` readers:** three share the command, and `events.rs` routes each reply by request id. The review log (D34, `app/review_comments_ui.rs`) claims its own first, then the session tree (`tree_fetch_id`); the rest is the quota poll. The review log and the quota poll keep separate `since` cursors, and a dead cursor makes each read again from the start. While neither has a cursor they share one full read (`ReviewSync::shared`): the review log sends it, its reply sets both cursors, and a failed one is made again by the next poll. The poll waits for it at most `QUOTA_ENTRY_POLL_INTERVAL`, then reads alone. After a process starts, the first poll waits up to `QUOTA_ENTRY_NAME_WAIT` for `get_state` to name the session, so that it can share. The review log runs one read at a time and asks once more if wanted meanwhile; any read unanswered for `QUOTA_ENTRY_POLL_INTERVAL` is given up at the next sync or poll reply, and its late reply ignored; after a branch move only a read sent since counts as having read the branch. It reads when `get_state` names a session with no cursor, on `agent_settled`, `compaction_end`, a finished user message or review tool result, after a rewind or fork, after a tree move or branch recovery, and after its own state command.
- **Deliberately unused:** `get_tree` (its nesting exceeds serde_json's 128-level limit on long conversations; use `get_entries`) and `get_last_assistant_text` (the transcript already has it).
- **Error handling:** a `response` with `success: false` carries an `error` string. The app never swallows it: `on_command_failure` surfaces it in a dismissible error banner (chat and settings) and re-reads `get_state` to reconcile optimistic UI after `set_model`/thinking/rename failures. A `parse` command, `extension_error` events, failed compaction (`compaction_end.errorMessage`), exhausted `auto_retry_end`, and `send` write failures all route to the same banner. A successful retry of the same command clears its banner (`clear_error_from`): the banner records the source that raised it — the wire command, `parse`, or `agent_error` for a failed assistant message — and a success retires it by comparing that source, never the banner's translated text, so the clear survives a language change and works for send failures whose text carries no command label. A `prompt` is not always a turn: when pi hands it to an extension command it answers `disposition: "handled"` and starts no run, so the composer unwinds the optimistic live row on that answer alone (`started`/`queued` keep it). A *cancel* is never routed to the banner: `request_abort` (Esc) records `abort_requested`, so the `auto_retry_end { success: false, finalError: "Retry cancelled" }` pi answers a stopped retry with is read as the user's own choice, not as a failed retry. **Provider/LLM failures are not responses at all**: pi sets `stopReason: "error"` + `errorMessage` on the final assistant message and emits it via `message_start`/`message_end` (see pi-agent-core `agent-loop.js`). `transcript::message_error` extracts it; the app raises `Agent error: …` and `transcript_view` renders the same text as a red card inline, so a failed turn is never an empty row.
- Events → stdout JSON lines: `agent_start/end/settled`, `turn_start/end`, `message_start/update/end` (`assistantMessageEvent`: `text_delta`, `thinking_delta`, `toolcall_start/delta/end`), `tool_execution_*`, `bash_execution_update`, `queue_update`, `compaction_*`, `auto_retry_*`, `extension_ui_request`, `extension_error`, typed `auth.*` (`Event::Auth`), plus `Unknown` for forward-compat.
- **Provider authentication:** `auth.*` is a first-class RPC namespace. The client reducer is `orbit-pi/src/auth.rs`; the wire types are in `orbit-rpc/src/types.rs`; the server contract (which pi must implement by reusing its provider OAuth + `auth.json`) is `crates/orbit-rpc/docs/auth-rpc.md`. Tokens never cross RPC or GPUI state. **Stock pi 0.85.1 has no server side** — without it Orbit falls back to `pi /login` in Terminal. To get browser OAuth on an installed pi now, run `node contrib/pi-auth-rpc/apply.mjs` (idempotent; `--revert` restores the backup) and restart the agent. `auth_fake_pi.rs` covers the round trip against a scripted server.
- **Provider accounts:** more than one credential per provider, all usable at once. Each extra account is an alias provider (`<provider>~<slug>`) registered by the bundled `contrib/orbit-accounts-extension/` from `~/.orbit-pi/accounts.json`; pi keys credentials by provider id, so each alias signs in through the ordinary `auth.*` flow and is stored in pi's own `auth.json`. Nothing is selected per session. See `crates/orbit-pi/docs/provider-accounts.md` (D21).
- **Provider quota:** `quota.list` is the account-usage sibling of `auth.*`. The client reducer is `orbit-pi/src/quota.rs`; the wire types (`QuotaReport`/`QuotaWindow`/`QuotaBalance`/`QuotaKind`) are in `orbit-rpc/src/types.rs`; the server contract is `crates/orbit-rpc/docs/quota-rpc.md`. pi resolves the credential, verifies the provider origin, rejects redirects, and returns only normalized percentages/counts/resets/amounts — no token, key, or account id. Coverage follows `@narumitw/pi-usage`'s verified reference: Anthropic, ChatGPT Codex, GitHub Copilot, Kimi, MiniMax, Z.AI, OpenCode Go, OpenRouter, Vercel AI Gateway, DeepSeek, Moonshot, xAI, Fireworks, Baseten. Google/Gemini is registered explicitly as `unsupported` (no account-quota API — AI Studio-only). **Ollama Cloud** has a real adapter for both billing generations: the current monthly-credit model via `GET https://ollama.com/api/usage` plus `GET https://ollama.com/api/balance` (included and purchased balances, the latter additive so a balance outage never blanks the meters) with a user-supplied cloud API key, and the legacy 5-hour/weekly model via the authenticated `ollama.com/settings` page parsed behind an isolated `OllamaCloudParser`; that page needs a session cookie, which Orbit no longer collects in the app (a hand-written `ollama_cloud_session` entry in `auth.json` is still read). Credentials are explicit (`auth.json`, 0600; type `api_key`), entered in Settings → Providers → Ollama; the local `models.json` placeholder is never sent to ollama.com and browser cookies are never auto-extracted. Every other provider reports `unsupported`. Reports are per-provider cached 60 s and shared across session processes through `~/.orbit-pi/quota-cache.json`; a 429 backs the provider off 5 → 30 min while the last good reading is served (these endpoints rate-limit). **The default path needs no patch:** `bundled_extensions.rs` materializes the bundled `contrib/orbit-quota-extension/` under `~/.orbit-pi/quota-extension/` and every session process is spawned with `pi --extension <index.js>`; the extension fetches through pi's `ctx.modelRegistry`, appends one `orbit:quota` custom entry **only when the snapshot changes** (never in LLM context), and the app polls `get_entries` with a per-session `since` cursor (60 s, plus `agent_settled`, throttled by `QUOTA_ENTRY_POLL_INTERVAL`). Entry ids are per-session: the cursor resets on a `sessionId` change, a dead cursor is dropped and re-read, and bridge data never flips `QuotaSupport` (so a patched pi is still probed). `node contrib/pi-quota-rpc/apply.mjs` remains available for the `quota.list` server side; `quota_fake_pi.rs` covers the round trip and `--extension` forwarding, and `contrib/orbit-quota-extension/*.test.mjs` (run `node --test`) covers the bridge end to end offline, and `contrib/pi-quota-rpc/quota-handler.test.mjs` covers the patch adapters.
- **User interaction:** `extension_ui_request` (`select`/`confirm`/`input`/`editor`; also fire-and-forget `notify`/`setStatus`/`setWidget`/`setTitle`) on stdout; answer with `extension_ui_response` on stdin. `dialog.rs` + `app/dialogs.rs` render the dialog methods as a blocking modal card and reply (`cancelled` on Escape/scrim). `notify` renders as an in-app toast whose kind follows `notifyType` (`warning`/`error`, else info), `setStatus` surfaces on the status bar, and `set_editor_text` seeds the composer; `setWidget`/`setTitle` are terminal chrome and ignored. `ask_user_question`'s multi-select arrives as an `input` of comma-separated option numbers (pi's RPC fallback), so it is selectable too.
- Envelopes parse **loosely**; unknown shapes flow through as raw JSON so protocol additions don't crash the client.
- **Access guard (resolved without the protocol):** pi has no built-in per-tool permission surface in RPC mode and no sandbox (`pi docs/security.md`); its only tool gate is an extension's `tool_call` hook. Orbit ships one (`contrib/orbit-guard-extension/`) that prompts for mutating calls through `ctx.ui.select` — Allow once / Always allow this tool / Deny — which *does* surface over RPC as an `extension_ui_request` and renders as Orbit's inline approval bar. `--approve`/`--no-approve` remain **project trust** (load project-local settings/extensions/skills), a separate concern not yet wired to the access chip. There is no "Auto" approval mode: the installed pi exposes no `modelRegistry.streamSimple` for extensions, so shipping one would be fake.

## Plan (P0–P6) — see `INTENT.md` for decisions, rationale, estimates, and phase gates

### P0–P2 — Foundation (done)
The transport, workspace, process lifecycle, core data layer, sessions, catalog,
settings, and initial native shell are implemented. See the source files above for the
current implementation; do not use this section as a changelog.

### P3 — Core chat (bulk done)
- ✅ Virtualized transcript, stick-to-latest. ⬜ stream veil (Waku `md/veil.rs`).
- ✅ Event drain on the [adaptive app heartbeat](#how-the-app-runs) coalesces commits. ⬜ explicit ≤8.3 Hz streaming pipeline.
- ✅ Markdown: GFM tables/lists/alerts, one `StyledText` per block, highlight-as-paint, copyable code blocks.
- ✅ Multi-line composer, file attach → base64 images, `/`-command + `@`-file autocomplete, **steer**.
- ✅ Extension dialogs (`select`/`confirm`/`input`/`editor`) as a native modal. ⬜ richer per-tool renderers (bash/thinking dedicated; edit/todo/plan/search/mcp are generic). ✅ tool approval via the access guard's confirm dialog.
- ✅ Diff viewer + per-turn `Last Turn` (that turn's `edit` / `write` calls; the app appends worktree changes the turn made with no call behind them); ✅ image lightbox. Changed files render in the tail summary card **by design** (not per message). ✅ ⌘F transcript find.

### P4 — Workbench (substantially done)
- ✅ Git page (Changes / History / Graph + commit bar, commit-message generation). ✅ Providers: built-in catalog, API-key + OAuth, models.json CRUD, refresh. ✅ Skills, ✅ Plugins (+ search), ✅ **Models** page, ✅ Usage charts + filters + export. ✅ Theme/UI persistence (Orbit store). ✅ Explorer: project panel in the shared right-dock slot (gitignore-aware tree, git badges, filter, hidden toggle) + full-page Files editor (editable, syntax-highlighted code/text with debounced autosave; markdown/image; binary/size guards) + file operations (New File/Folder, Rename, Delete-to-Trash).

### P5 — Mermaid + accessibility (partial)
- ✅ Mermaid `flowchart`/`graph` fences render natively (GPUI paths + text, D2 revised); other
  diagram types keep the copyable source block with an honest label (never faked). ✅ Reduce-motion setting honored by shimmer/spinners/drop fade. ✅ tool approval (`tool_call` guard + access modes; not a sandbox). ✅ focus rings and screen-reader names, roles and announcements (#151).

### P6 — Test & ship (partial)
- ✅ Unit + live tests (skip cleanly without `pi`), ✅ 10k-message model-layer perf test, ✅ signed `.app`/DMG + optional notarization/stapling, ✅ GitHub Actions CI. ✅ on-device frame-time runs (`scripts/run-perf.py`). ⬜ streaming state-machine edge coverage.

## Waku reference file map (pattern reuse, not copy — their gpui is a fork)

| Need | Waku file(s) |
|---|---|
| Transcript + streaming + veil | `src/app/transcript_view.rs`, `src/app/streaming.rs`, `src/md/veil.rs` |
| Markdown renderer / highlight | `src/md/render.rs`, `src/md/highlight.rs`, `src/md/parser.rs` |
| pi RPC transport (adapt to raw protocol) | `crates/waku-core/src/driver/pi.rs` |
| Review diff sources, parsing, sticky headers, changed-files tree | `src/review_diff.rs`, `src/app/right_panel.rs`, `crates/waku-core/src/workspace.rs` (`resolve_diff_range`) |
| Per-turn checkpoints (Last Turn) | `crates/waku-core/src/checkpoint.rs` |
| Diff syntax highlighting | `src/md/highlight.rs` |
| Integrated terminal (PTY + emulator) | `src/terminal.rs`, `crates/waku-core/src/terminal.rs` — both build on `alacritty_terminal` |
| Theme/chrome/sidebar/sessions | `src/theme.rs`, `src/app/window_chrome.rs`, `src/app/sidebar.rs`, `src/app/sessions.rs` |
| Usage/charts | `src/app/usage_page.rs`, `src/app/usage_meter.rs` |
