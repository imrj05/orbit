use super::*;
use crate::commands::CommandId;
use crate::theme::tokens::{popover, DynamicSpacing};
use crate::ui::popover::{dropdown_above, dropdown_below, DropdownAlign};

/// The folder picker lists at most this many recent folders; the filter and
/// "Choose folder…" reach the rest. A plain scrolling column, so it stays
/// bounded.
const MAX_RECENT_FOLDERS: usize = 50;

impl OrbitApp {
    /// Rows for the new-task page's folder selector: the recent folders,
    /// newest first — the current workspace pinned to the top, then each
    /// distinct session folder (`load_sessions` pre-sorts by modified time),
    /// then the sidebar's projects no session has touched yet. Only folders:
    /// worktrees and remote hosts are *where* a task runs, the "Work in"
    /// picker's question, so linked worktrees of this repository stay out and
    /// "Choose folder…" covers anywhere else. A folder that no longer exists
    /// is skipped rather than offered as a dead row. Called when the picker
    /// opens, never per frame (it stats each folder).
    pub(super) fn workspace_entries(&self) -> Vec<WorkspaceEntry> {
        let current = self
            .current_workspace
            .clone()
            .or_else(|| std::env::current_dir().ok());
        // Linked worktrees of this repository belong to the Work in picker.
        let worktrees: Vec<&PathBuf> = self
            .worktrees
            .iter()
            .filter(|worktree| !worktree.is_main)
            .map(|worktree| &worktree.path)
            .collect();
        let mut seen: HashSet<PathBuf> = HashSet::new();
        let mut entries: Vec<WorkspaceEntry> = Vec::new();
        let mut push = |path: &Path, note: Option<String>, pinned: bool| {
            if entries.len() >= MAX_RECENT_FOLDERS {
                return;
            }
            let key = sessions::canonical_workspace_path(path);
            if !seen.insert(key) {
                return;
            }
            if !pinned
                && (!path.is_dir()
                    || worktrees
                        .iter()
                        .any(|worktree| crate::worktree::same_path(worktree, path)))
            {
                return;
            }
            entries.push(WorkspaceEntry {
                name: sessions::workspace_label(path),
                path: path.to_path_buf(),
                note,
            });
        };
        if let Some(cwd) = &current {
            push(cwd, None, true);
        }
        for session in &self.sessions {
            push(
                &session.cwd,
                Some(sessions::relative_time(session.modified)),
                false,
            );
        }
        for workspace in &self.workspaces {
            push(workspace, None, false);
        }
        entries
    }

    /// Toggle the workspace picker under the new-task page's folder field.
    /// Mutually exclusive with the other popovers; Escape/outside-down
    /// dismiss returns focus to the composer.
    pub(super) fn toggle_workspace_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu_dismissed_at.swallows() {
            return;
        }
        if self.workspace_picker.take().is_some() {
            window.focus(&self.new_task_folder_focus, cx);
            cx.notify();
            return;
        }
        if self.model_selector.is_some() {
            self.close_model_selector(window, cx);
        }
        self.branch_picker = None;
        self.session_menu = None;
        self.dismiss_work_in_menu();

        let entries = self.workspace_entries();
        let current = self
            .current_workspace
            .clone()
            .or_else(|| std::env::current_dir().ok());
        // Use the chat column's real width, after every visible dock, so the
        // popover stays attached to the chip instead of overflowing from a
        // window-minus-sidebar approximation.
        let main_width = self.main_area_width(window, cx);
        let width = crate::workspace_picker::width_for_window(main_width.into());
        let list_max_h = crate::workspace_picker::list_max_height(
            crate::theme::get(cx),
            window.viewport_size().height,
        );

        let this = cx.weak_entity();
        let on_pick = Box::new(move |folder: PathBuf, window: &mut Window, cx: &mut App| {
            this.update(cx, |app, cx| {
                app.workspace_picker = None;
                // A worktree Git lists but whose folder is gone is reconnected,
                // the way the Work in picker does, rather than failing.
                let missing = app.worktrees.iter().any(|worktree| {
                    worktree.prunable && crate::worktree::same_path(&worktree.path, &folder)
                });
                if missing {
                    app.adopt_worktree(folder, window, cx);
                } else {
                    app.start_task_in_folder(folder, window, cx);
                }
            })
            .ok();
        }) as Box<dyn Fn(PathBuf, &mut Window, &mut App)>;
        let this = cx.weak_entity();
        let on_browse = Box::new(move |window: &mut Window, cx: &mut App| {
            this.update(cx, |app, cx| {
                app.workspace_picker = None;
                cx.notify();
                app.browse_for_folder(window, cx);
            })
            .ok();
        }) as Box<dyn Fn(&mut Window, &mut App)>;
        let this = cx.weak_entity();
        let on_dismiss = Box::new(move |by_mouse: bool, window: &mut Window, cx: &mut App| {
            this.update(cx, |app, cx| {
                if by_mouse {
                    app.menu_dismissed_at.arm();
                }
                app.workspace_picker = None;
                if by_mouse {
                    // Pointer dismissal may be the first half of a click on
                    // another control; preserve the existing composer route
                    // and let that control's own handler take focus next.
                    app.input.read(cx).focus_handle(cx).focus(window, cx);
                } else {
                    // Escape and reactivating the current row are keyboard
                    // dismissals: return to the trigger that opened the flow.
                    window.focus(&app.new_task_folder_focus, cx);
                }
                cx.notify();
            })
            .ok();
        }) as Box<dyn Fn(bool, &mut Window, &mut App)>;

        let picker = cx.new(|cx| {
            WorkspacePicker::new(
                entries,
                current,
                // The active branch, the current checkout's trailing note.
                self.branch.as_ref().map(|branch| branch.name.clone()),
                width,
                list_max_h,
                on_pick,
                on_browse,
                on_dismiss,
                cx,
            )
        });
        window.focus(&picker.read(cx).focus_handle(cx), cx);
        self.workspace_picker = Some(picker);
        cx.notify();
    }

    /// Start a new task rooted at `folder`: spawn a fresh pi process with
    /// that working directory (the agent reads, edits, and runs commands
    /// there), reset the transcript/state, and focus the composer. A run in
    /// flight is parked instead of dropped — its process keeps going in the
    /// background — so starting a task never aborts the current one; an idle
    /// session is torn down (its transcript is already on disk).
    pub(super) fn start_task_in_folder(
        &mut self,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.start_task_in_folder_quiet(folder, cx);
        // Ready to type: the empty state is gone, so put the caret in the
        // composer. Callers with no window (the Worktrees page's Open, the
        // status bar's location rows) use the quiet form.
        self.input.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// [`Self::start_task_in_folder`] without taking a window: the workspace
    /// move, the spawn, and the reset, but no focus change. The caller
    /// notifies.
    pub(super) fn start_task_in_folder_quiet(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        self.start_task_at(TaskPlace::Folder(folder), cx);
    }

    /// Start a new task in `place`: park or drop the session being left,
    /// reset the view, and spawn a fresh pi there. A local folder becomes the
    /// current workspace; a remote host leaves the local workspace alone and
    /// marks the session remote (see [`Self::spawn_pi`]).
    pub(super) fn start_task_at(&mut self, place: TaskPlace, cx: &mut Context<Self>) {
        if self.rewind_transition_pending(cx) {
            return;
        }
        self.cancel_new_task_settle();
        // The folder pick starts a fresh task, which is the New Task page's
        // slot — not the session being left's. Parked before anything clears
        // `current_session_path`, so the draft keeps its own session's key.
        self.swap_to_new_task_draft(cx);
        if self.is_running() || self.shell.is_running() {
            // Blocking native requests stay pending with the parked session.
            self.cancel_custom_surfaces(cx);
            self.park_active_session();
        } else {
            self.drop_client();
        }
        self.execution = SessionExecution::default();
        self.transcript.clear();
        self.current_title = None;
        self.reset_session_name(cx);
        // The parked run's busy state lives with the parked session; this
        // view starts idle.
        self.busy = false;
        let reattach = match &place {
            TaskPlace::Reattach(_, run) => Some(run.clone()),
            _ => None,
        };
        let (workspace, started) = match place {
            TaskPlace::Folder(folder) => {
                self.remote = None;
                self.supervised_run = None;
                // Picking a folder to work in adds it to Orbit's own sidebar list.
                self.add_workspace(folder.clone(), cx);
                self.set_current_workspace(folder.clone(), cx);
                (folder, tr!("pickers.new_task_started"))
            }
            TaskPlace::Remote(host) | TaskPlace::Reattach(host, _) => {
                let started = tr!("remote.task_started", host = host.name.clone());
                self.remote = Some(host);
                self.supervised_run = None;
                self.sync_review_target(cx);
                self.reset_explorer_target(cx);
                (self.workspace_dir(), started)
            }
        };
        self.current_session_path = None;
        self.context = None;
        self.session_usage = None;
        self.reset_turns(cx);
        self.reset_queue();
        if let Some(run) = reattach {
            self.default_model_armed = false;
            self.swap_to_session_draft(run.path.as_deref(), cx);
            self.current_session_path = run.path.clone();
            self.session_id = None;
            // This run has modes of its own already.
            self.forget_session_modes();
            self.supervised_run = Some(run);
            self.composer_focus_pending = true;
            self.reconnect_remote(cx);
            return;
        }
        match self.spawn_pi(&workspace, true) {
            Ok(client) => {
                self.adopt_client(client);
                // A local spawn starts on the default model through its argv;
                // a host may not have that provider, so a remote session gets
                // it over RPC once the host's own catalog confirms it (see
                // `apply_default_model`, which skips a model the host lacks).
                if self.remote.is_some() {
                    self.default_model_armed = true;
                    // The header's branch chip shows the host's own branch.
                    self.refresh_remote_git(cx);
                }
                self.mcp_stamp = self.mcp.fingerprint_for(self.current_workspace.as_deref());
                self.send(CommandBody::GetState, "get_state");
                self.refresh_catalogs();
                // Capability probes queue after the state request.
                self.probe_auth();
                self.set_status(started);
            }
            Err(err) => {
                let message = tr!("runtime.pi_spawn_failed", error = err);
                self.client = None;
                self.runtime.error = Some(message.clone());
                self.set_status(message);
            }
        }
    }

    /// Toggle one of the two composer dropdowns (model / thinking). Opening
    /// one closes the other; clicking the open chip closes it. Re-checks the
    /// catalog on open so the list always reflects the live pi session.
    pub(super) fn toggle_picker(
        &mut self,
        kind: PickerKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker_is_open(kind) {
            self.close_model_selector(window, cx);
            return;
        }
        if self.model_selector.is_some() {
            self.close_model_selector(window, cx);
        }
        self.dismiss_work_in_menu();
        self.open_picker(kind, window, cx);
    }

    pub(super) fn picker_is_open(&self, kind: PickerKind) -> bool {
        matches!(&self.model_selector, Some((open_kind, _)) if *open_kind == kind)
    }

    pub(super) fn open_picker(
        &mut self,
        kind: PickerKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Model and thinking are locked while a run is in flight.
        if self.is_running() {
            return;
        }
        self.refresh_catalogs();
        crate::last_thinking::refresh();
        self.send(CommandBody::GetState, "get_state");
        // Mutually exclusive with the composer's add menu and the new-task
        // page's workspace picker.
        self.add_menu_open = false;
        self.access_menu_open = false;
        self.workspace_picker = None;

        // The popup talks back exclusively through these callbacks; it never
        // borrows app state.
        let this = cx.weak_entity();
        let on_select_model = Box::new(
            move |id: &str, provider: &str, window: &mut Window, cx: &mut App| {
                // A user pick is what "recently used" means — the default push
                // for a fresh session is not recorded.
                crate::recent_models::record(provider, id);
                this.update(cx, |app, cx| {
                    app.set_model(id.to_string(), provider.to_string(), cx);
                    app.close_model_selector(window, cx);
                })
                .ok();
            },
        ) as Box<dyn Fn(&str, &str, &mut Window, &mut App)>;
        let this = cx.weak_entity();
        let on_select_level = Box::new(move |level: &str, window: &mut Window, cx: &mut App| {
            this.update(cx, |app, cx| {
                app.set_thinking_level(level.to_string(), cx);
                app.close_model_selector(window, cx);
            })
            .ok();
        }) as Box<dyn Fn(&str, &mut Window, &mut App)>;
        let this = cx.weak_entity();
        let on_dismiss = Box::new(move |by_mouse: bool, window: &mut Window, cx: &mut App| {
            this.update(cx, |app, cx| {
                // Only mouse dismissals arm the chip's click-through guard.
                if by_mouse {
                    app.menu_dismissed_at.arm();
                }
                app.close_model_selector(window, cx);
            })
            .ok();
        }) as Box<dyn Fn(bool, &mut Window, &mut App)>;
        let this = cx.weak_entity();
        let on_manage_models = Box::new(
            move |provider: Option<&str>, window: &mut Window, cx: &mut App| {
                let provider = provider.map(str::to_owned);
                this.update(cx, |app, cx| {
                    // Close first, so the picker's focus is handed back
                    // before Settings takes over the main pane.
                    app.close_model_selector(window, cx);
                    app.open_models_settings(provider, cx);
                })
                .ok();
            },
        ) as Box<dyn Fn(Option<&str>, &mut Window, &mut App)>;

        let thinking_defaults = match kind {
            PickerKind::Thinking => self.thinking_defaults(),
            PickerKind::Model => Default::default(),
        };
        let selector = cx.new(|cx| {
            ModelSelector::new(
                kind,
                self.picker_models(),
                self.available_thinking_levels.clone(),
                self.model_label.clone(),
                self.model_id.clone(),
                self.model_provider.clone(),
                self.thinking_label.clone(),
                on_select_model,
                on_select_level,
                on_dismiss,
                on_manage_models,
                cx,
            )
            .with_trigger_top(self.chip_top.clone())
            .with_default_model(self.resolve_default_model())
            .with_thinking_defaults(thinking_defaults)
        });
        // Focus the popup's filter input so typing filters immediately.
        window.focus(&selector.read(cx).focus_handle(cx), cx);
        self.model_selector = Some((kind, selector));
        cx.notify();
    }

    /// Drop the popup (if open) and put focus back on the composer.
    pub(super) fn close_model_selector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model_selector.take().is_some() {
            self.input.read(cx).focus_handle(cx).focus(window, cx);
            cx.notify();
        }
    }

    pub(super) fn on_toggle_command_palette(
        &mut self,
        _: &crate::ToggleCommandPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Keyboard path: no gesture guard. A dismissed popover must not be able
        // to swallow the next ⌘P/⌘K — the guard exists for a single pointer
        // gesture that both closes and re-opens, which cannot happen here.
        self.toggle_command_palette_with(false, window, cx);
    }

    /// Exercise the pointer gesture guard in popup tests.
    #[cfg(test)]
    pub(super) fn toggle_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_command_palette_with(true, window, cx);
    }

    /// Hand focus back from a closing surface to the control that opened it.
    ///
    /// The composer takes it instead when the opener is gone, or when it is
    /// mounted but out of sight: the sidebar slides shut rather than
    /// unmounting, so a list or search field inside a hidden sidebar would
    /// still accept keys nobody can see land.
    pub(super) fn return_focus(
        &mut self,
        opener: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sidebar_hidden = !super::view::sidebar_shows(
            self.active_sidebar_visible(),
            self.settings_open,
        );
        let target = opener
            .filter(|opener| !(sidebar_hidden && self.sidebar_focus.contains(opener, window)));
        match target {
            Some(handle) => window.focus(&handle, cx),
            None => self.input.read(cx).focus_handle(cx).focus(window, cx),
        }
    }

    /// Hand focus back to whatever opened the palette, or to the composer when
    /// that control is gone. Every close path goes through here.
    pub(super) fn restore_palette_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let opener = self.palette_return_focus.take();
        self.return_focus(opener, window, cx);
    }

    fn toggle_command_palette_with(
        &mut self,
        by_gesture: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A dismissal from the same click's mouse-down must not immediately
        // re-open — the sidebar Search row opens on mouse-up, and the scrim
        // dismisses on mouse-down.
        if by_gesture && self.menu_dismissed_at.swallows() {
            return;
        }
        if self.command_palette.take().is_some() {
            self.restore_palette_focus(window, cx);
            cx.notify();
            return;
        }
        if self.model_selector.is_some() {
            self.close_model_selector(window, cx);
        }
        self.branch_picker = None;
        self.workspace_picker = None;
        self.session_menu = None;
        self.workspace_menu = None;

        let snapshot = self.palette_snapshot(cx);
        let this = cx.weak_entity();
        let on_open = Box::new(
            move |session: SessionInfo, _window: &mut Window, cx: &mut App| {
                this.update(cx, |app, cx| {
                    app.command_palette = None;
                    app.on_open_session(session, cx);
                })
                .ok();
            },
        ) as Box<dyn Fn(SessionInfo, &mut Window, &mut App)>;
        let this = cx.weak_entity();
        let on_command = Box::new(
            move |command: PaletteCommand, window: &mut Window, cx: &mut App| {
                this.update(cx, |app, cx| {
                    app.command_palette = None;
                    app.restore_palette_focus(window, cx);
                    app.run_palette_command(command, window, cx);
                })
                .ok();
            },
        ) as Box<dyn Fn(PaletteCommand, &mut Window, &mut App)>;
        let this = cx.weak_entity();
        let on_dismiss = Box::new(move |by_mouse: bool, window: &mut Window, cx: &mut App| {
            this.update(cx, |app, cx| {
                if by_mouse {
                    app.menu_dismissed_at.arm();
                }
                app.command_palette = None;
                app.restore_palette_focus(window, cx);
                cx.notify();
            })
            .ok();
        }) as Box<dyn Fn(bool, &mut Window, &mut App)>;

        let palette =
            cx.new(|cx| CommandPalette::new(snapshot, on_open, on_command, on_dismiss, cx));
        // Remember who opened it, then focus the filter.
        let palette_focus = palette.read(cx).focus_handle(cx);
        self.palette_return_focus
            .capture(&palette_focus, window, cx);
        window.focus(&palette_focus, cx);
        self.command_palette = Some(palette);
        cx.notify();
    }

    /// What the palette, and a key on a palette-only command, may offer now.
    fn palette_snapshot(&self, cx: &App) -> PaletteSnapshot {
        // Model and thinking choices are fixed for the duration of a turn, so
        // the palette hides those two commands while a run is in flight.
        let running = self.is_running();
        PaletteSnapshot {
            recent_commands: self.palette_recents.commands().to_vec(),
            sessions: self.sidebar_sessions(),
            active_path: self.current_session_path.clone(),
            active_pinned: self
                .current_session_path
                .as_ref()
                .is_some_and(|path| crate::pins::contains(path)),
            busy: running || self.shell.is_running(),
            can_open_tree: self.can_open_tree() && !running,
            has_local_session: self.has_local_session(),
            session_id: self.session_id.clone(),
            sidebar_visible: self.active_sidebar_visible(),
            side_panel_visible: self.sidepane.read(cx).is_open(),
            terminal_visible: self.terminal_panel.read(cx).is_open(),
            terminal_tabs: self.terminal_panel.read(cx).tab_count(),
            remote_session: self.remote.is_some(),
            project_panel_visible: self.project_panel.read(cx).is_open(),
            can_choose_model: !self.available_models.is_empty() && !running,
            can_choose_thinking: self.can_choose_thinking() && !running,
            fast_mode: self.fast_rate().map(|_| self.fast_mode),
            mcp_servers: self
                .mcp
                .servers()
                .iter()
                .map(|server| command_palette::PaletteMcpServer {
                    name: server.name.clone(),
                    enabled: server.def.enabled,
                })
                .collect(),
        }
    }

    /// A key the person gave a palette-only command: it runs what the palette
    /// would, and only when the palette would list it.
    pub(super) fn on_run_app_command(
        &mut self,
        action: &crate::RunAppCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !command_palette::command_enabled(action.id, &self.palette_snapshot(cx)) {
            return;
        }
        if self.command_palette.take().is_some() {
            self.restore_palette_focus(window, cx);
        }
        self.run_command(action.id, window, cx);
        cx.notify();
    }

    /// Execute a command chosen in the palette (the palette is already
    /// closed; focus returns to the composer unless the command opens
    /// another surface).
    pub(super) fn run_palette_command(
        &mut self,
        command: PaletteCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            PaletteCommand::Run(id) => {
                self.palette_recents.record(id);
                // Tests build the app against the real home directory; only a
                // running app writes the user's list.
                #[cfg(not(test))]
                self.palette_recents.persist();
                self.run_command(id, window, cx)
            }
            PaletteCommand::OpenSettings(section) => {
                // Switch before opening so a retained section is refreshed on re-entry.
                self.set_settings_section(section, cx);
                self.settings_open = true;
                self.sync_terminal_active(cx);
            }
            PaletteCommand::Mcp { name, action } => match action {
                crate::command_palette::McpPaletteAction::Toggle => {
                    self.mcp_toggle_server(name, cx)
                }
                crate::command_palette::McpPaletteAction::Reconnect => {
                    self.mcp_reconnect_server(name, cx)
                }
                crate::command_palette::McpPaletteAction::Test => self.mcp_test_server(name, cx),
            },
        }
    }

    /// Run one registry command by id. The palette is the first caller; the
    /// keymap dispatches the same commands as typed actions, so both paths
    /// meet in one place where the UI can also call them directly.
    pub(super) fn run_command(
        &mut self,
        id: CommandId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match id {
            CommandId::NewSession => self.on_new_session(&crate::NewSession, window, cx),
            CommandId::NewProject => self.new_project(window, cx),
            CommandId::RefreshSessions => self.on_refresh(&crate::RefreshSessions, window, cx),
            CommandId::FocusComposer => {
                self.input.read(cx).focus_handle(cx).focus(window, cx);
            }
            CommandId::FocusSessions => {
                self.on_focus_sessions(&crate::FocusSessions, window, cx);
            }
            // A numbered slot needs its payload action; the palette never
            // lists it, so there is nothing to run here.
            CommandId::OpenSessionSlot => {}
            CommandId::NextSession => self.cycle_session(1, cx),
            CommandId::PrevSession => self.cycle_session(-1, cx),
            CommandId::RenameSession => self.begin_session_rename(window, cx),
            CommandId::PinSession => {
                if let Some(path) = self.current_session_path.clone() {
                    crate::pins::toggle(&path);
                    self.toast_success(if crate::pins::contains(&path) {
                        tr!("sidebar.pin_session")
                    } else {
                        tr!("sidebar.unpin_session")
                    });
                    cx.notify();
                }
            }
            CommandId::CloneSession => self.clone_session(cx),
            CommandId::RewindConversation => self.open_rewind_picker(window, cx),
            CommandId::OpenSessionTree => self.open_session_tree(window, cx),
            CommandId::OpenParentSession => self.open_parent_session(cx),
            CommandId::NewLinkedTask => self.new_linked_task(window, cx),
            CommandId::ExportSessionHtml => self.export_session_html(cx),
            CommandId::CycleModel => self.on_cycle_model(&crate::CycleModel, window, cx),
            CommandId::CycleThinking => {
                self.on_cycle_thinking(&crate::CycleThinking, window, cx)
            }
            CommandId::ExportVisibleTranscript => self.export_markdown(false, cx),
            CommandId::ExportVisibleTranscriptPdf => self.export_visible_pdf(cx),
            CommandId::ExportLastResponsePdf => self.export_last_response_pdf(cx),
            CommandId::CopySessionId => {
                if let Some(id) = self.session_id.clone() {
                    cx.write_to_clipboard(ClipboardItem::new_string(id));
                    self.toast_success(tr!("pickers.session_id_copied"));
                    cx.notify();
                }
            }
            CommandId::DeleteSession => self.arm_active_session_delete(window, cx),
            CommandId::ChooseModel => self.toggle_picker(PickerKind::Model, window, cx),
            CommandId::ChooseThinking => self.toggle_picker(PickerKind::Thinking, window, cx),
            // The guard policy has no chord, so the palette is its keyboard
            // path; the composer chip is the pointer one. Opening the menu
            // moves focus to it, so ↑/↓/Enter/Escape take over from here.
            CommandId::ChooseAccess => self.toggle_access_menu(window, cx),
            // Same shape: the scope chip is the pointer path, the palette the
            // keyboard one.
            CommandId::ChooseWorkflowMode => self.toggle_workflow_menu(window, cx),
            CommandId::ToggleFastMode => self.toggle_fast_mode(cx),
            CommandId::TrustWorkspace => self.open_project_trust_prompt(cx),
            CommandId::AbortRun => self.on_abort(&crate::AbortRun, window, cx),
            CommandId::ToggleCommandPalette => {
                self.on_toggle_command_palette(&crate::ToggleCommandPalette, window, cx)
            }
            CommandId::ToggleSearch => self.on_toggle_search(&crate::ToggleSearch, window, cx),
            CommandId::PrevTurn => self.on_prev_turn(&crate::PrevTurn, window, cx),
            CommandId::NextTurn => self.on_next_turn(&crate::NextTurn, window, cx),
            CommandId::CopyLastResponse => {
                self.on_copy_last_response(&crate::CopyLastResponse, window, cx)
            }
            CommandId::OpenSelectionMenu => {
                self.on_open_selection_menu(&crate::OpenSelectionMenu, window, cx)
            }
            CommandId::ToggleUsage => self.on_toggle_usage(&crate::ToggleUsage, window, cx),
            CommandId::ReviewChanges => {
                self.open_review(cx);
            }
            CommandId::ReviewComment => self.comment_on_changes(window, cx),
            CommandId::OpenGit => {
                self.command_palette = None;
                self.open_git(cx);
            }
            CommandId::OpenWorktrees => {
                self.on_open_worktrees(&crate::OpenWorktrees, window, cx);
            }
            CommandId::FocusSessionSearch => {
                self.focus_session_search(window, cx);
            }
            CommandId::CycleAttention => self.cycle_sidebar_attention(cx),
            CommandId::ToggleSidebar => {
                self.toggle_sidebar(window, cx);
                cx.notify();
            }
            CommandId::ToggleSidePanel => self.toggle_side_pane(cx),
            CommandId::ToggleTerminal => {
                self.terminal_panel
                    .update(cx, |panel, cx| panel.toggle(window, cx));
            }
            CommandId::OpenRemoteTerminal => self.open_remote_terminal(window, cx),
            CommandId::NewTerminalTab => {
                self.on_new_terminal_tab(&crate::NewTerminalTab, window, cx);
            }
            CommandId::CloseTerminalTab => {
                self.on_close_terminal_tab(&crate::CloseTerminalTab, window, cx);
            }
            CommandId::NextTerminalTab => {
                self.on_next_terminal_tab(&crate::NextTerminalTab, window, cx);
            }
            CommandId::PrevTerminalTab => {
                self.on_prev_terminal_tab(&crate::PrevTerminalTab, window, cx);
            }
            // Route through the app so opening the tree also closes Review;
            // the two docks are mutually exclusive.
            CommandId::QuickOpen => self.on_quick_open(&crate::QuickOpen, window, cx),
            CommandId::ToggleProjectPanel => self.toggle_project_panel(cx),
            CommandId::GitTabChanges => self.on_git_tab(0, window, cx),
            CommandId::GitTabHistory => self.on_git_tab(1, window, cx),
            CommandId::GitTabGraph => self.on_git_tab(2, window, cx),
            CommandId::GitTabStashes => self.on_git_tab(3, window, cx),
            CommandId::GitTabIssues => self.on_git_tab(4, window, cx),
            CommandId::GitTabPulls => self.on_git_tab(5, window, cx),
            CommandId::OpenSettings => {
                self.on_open_settings(&crate::OpenSettings, window, cx);
            }
            CommandId::OpenAbout => {
                self.command_palette = None;
                self.on_open_about(&crate::OpenAbout, window, cx);
            }
            CommandId::ManageSubagents => {
                self.command_palette = None;
                // Preserve an open draft, but refresh when reopening the page.
                self.set_settings_section(SettingsSection::Subagents, cx);
                self.settings_open = true;
                self.sync_terminal_active(cx);
            }
            CommandId::OpenMcpSettings => {
                self.command_palette = None;
                self.settings_open = true;
                self.set_settings_section(SettingsSection::Mcp, cx);
                self.sync_terminal_active(cx);
            }
            CommandId::AddMcpServer => {
                self.command_palette = None;
                self.settings_open = true;
                self.set_settings_section(SettingsSection::Mcp, cx);
                self.sync_terminal_active(cx);
                self.mcp_add(window, cx);
            }
            CommandId::RefreshMcpServers => {
                self.command_palette = None;
                self.mcp_refresh(cx);
            }
            CommandId::ReconnectMcpServers => {
                self.command_palette = None;
                self.mcp_reconnect_all(cx);
            }
            CommandId::OpenShortcutHelp => {
                self.settings_open = true;
                self.set_settings_section(SettingsSection::Shortcuts, cx);
                self.sync_terminal_active(cx);
            }
            CommandId::CheckForUpdates => {
                self.on_check_for_updates(&crate::CheckForUpdates, window, cx)
            }
            CommandId::Quit => self.request_quit(crate::app::QuitRequest::User, cx),
            // Context-only commands are dispatched by their own focus nodes
            // (the review tree), never by the palette.
            CommandId::ReviewTreeNext
            | CommandId::ReviewTreePrev
            | CommandId::ReviewTreeToggle
            | CommandId::ReviewFileNext
            | CommandId::ReviewFilePrev
            | CommandId::ReviewHunkNext
            | CommandId::ReviewHunkPrev
            | CommandId::ReviewExpandAll
            | CommandId::ReviewCollapseAll
            | CommandId::ReviewExtendNext
            | CommandId::ReviewExtendPrev
            | CommandId::ReviewThreadNext
            | CommandId::ReviewThreadPrev
            | CommandId::ReviewClose => {}
        }
    }

    /// Toggle the Git branch picker from the status-bar branch chip.
    pub(super) fn toggle_branch_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.branch_operation_pending {
            return;
        }
        if self.menu_dismissed_at.swallows() {
            return;
        }
        if self.branch_picker.take().is_some() {
            self.input.read(cx).focus_handle(cx).focus(window, cx);
            cx.notify();
            return;
        }
        if self.model_selector.is_some() {
            self.close_model_selector(window, cx);
        }
        self.workspace_picker = None;
        self.session_menu = None;
        self.dismiss_work_in_menu();
        // A remote session's branches are the host's: the same picker, read
        // and switched over ssh (`remote_git_ui.rs`).
        if self.remote.is_some() {
            self.open_remote_branch_picker(window, cx);
            return;
        }

        let cwd = match self
            .current_workspace
            .clone()
            .or_else(|| std::env::current_dir().ok())
        {
            Some(cwd) => cwd,
            None => return,
        };
        // Three Git calls, the last reading every branch's commit date: in a
        // large repository that is long enough to hitch a frame, so they run
        // off the UI thread and the chip shows its pending state meanwhile
        // (which also makes a second click wait for this one).
        self.branch_operation_pending = true;
        cx.notify();
        let load_cwd = cwd.clone();
        cx.spawn_in(window, async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move { load_local_branches(&load_cwd) })
                .await;
            let _ = cx.update(|window, cx| {
                let _ = this.update(cx, |app, cx| {
                    app.branch_operation_pending = false;
                    cx.notify();
                    // The workspace may have changed while the list was read.
                    let still_here = app
                        .current_workspace
                        .clone()
                        .or_else(|| std::env::current_dir().ok())
                        .is_some_and(|now| now == cwd);
                    if !still_here || app.remote.is_some() {
                        return;
                    }
                    match loaded {
                        None => app.toast_warning(tr!("git.not_a_repository")),
                        Some(LocalBranches {
                            current,
                            branches,
                            error,
                        }) => {
                            if let Some(err) = error {
                                app.toast_error(tr!("pickers.branch_list_failed", error = err));
                            }
                            app.show_branch_picker(&cwd, current, branches, window, cx);
                        }
                    }
                });
            });
        })
        .detach();
    }

    /// Open the local branch picker on a list [`load_local_branches`] read.
    fn show_branch_picker(
        &mut self,
        cwd: &Path,
        current: String,
        branches: Vec<crate::git::BranchEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let workspace_label = sessions::workspace_label(cwd);

        let this = cx.weak_entity();
        let on_checkout = Box::new(move |branch: String, _window: &mut Window, cx: &mut App| {
            this.update(cx, |app, cx| {
                app.checkout_branch(branch, cx);
            })
            .ok();
        }) as Box<dyn Fn(String, &mut Window, &mut App)>;
        let this = cx.weak_entity();
        let on_create = Box::new(move |name: String, _window: &mut Window, cx: &mut App| {
            this.update(cx, |app, cx| {
                app.create_branch(name, cx);
            })
            .ok();
        }) as Box<dyn Fn(String, &mut Window, &mut App)>;
        let this = cx.weak_entity();
        let on_dismiss = Box::new(move |by_mouse: bool, _window: &mut Window, cx: &mut App| {
            this.update(cx, |app, cx| {
                if by_mouse {
                    app.menu_dismissed_at.arm();
                }
                app.branch_picker = None;
                cx.notify();
            })
            .ok();
        }) as Box<dyn Fn(bool, &mut Window, &mut App)>;

        let picker = cx.new(|cx| {
            BranchPicker::new(
                workspace_label,
                branches,
                current,
                on_checkout,
                on_create,
                on_dismiss,
                cx,
            )
        });
        window.focus(&picker.read(cx).focus_handle(cx), cx);
        self.branch_picker = Some(picker);
        cx.notify();
    }

    pub(super) fn checkout_branch(&mut self, branch: String, cx: &mut Context<Self>) {
        let Some(cwd) = self
            .current_workspace
            .clone()
            .or_else(|| std::env::current_dir().ok())
        else {
            return;
        };
        self.branch_operation_pending = true;
        self.branch_picker = None;
        cx.notify();

        let label = branch.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { crate::git::checkout_branch(&cwd, &branch) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.branch_operation_pending = false;
                match result {
                    Ok(()) => app.toast_success(tr!("pickers.switched_to", label = label)),
                    Err(err) => app.toast_error(tr!("pickers.branch_switch_failed", error = err)),
                }
                app.refresh_branch_status(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn create_branch(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(cwd) = self
            .current_workspace
            .clone()
            .or_else(|| std::env::current_dir().ok())
        else {
            return;
        };
        self.branch_operation_pending = true;
        self.branch_picker = None;
        cx.notify();

        let label = name.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { crate::git::create_and_checkout_branch(&cwd, &name) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.branch_operation_pending = false;
                match result {
                    Ok(()) => app.toast_success(tr!("pickers.created_and_switched", label = label)),
                    // The key's placeholder is `%{err}` — binding `error`
                    // left the literal `%{err}` in the toast.
                    Err(err) => app.toast_error(tr!("pickers.branch_create_failed", err = err)),
                }
                app.refresh_branch_status(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The project picker hanging off its chip on the context row, start-aligned
    /// with it. It clears the row's own inset, so it never sits on the composer's
    /// edge.
    pub(super) fn workspace_picker_popup(
        &self,
        below: bool,
        theme: &crate::theme::Theme,
    ) -> Option<AnyElement> {
        let place = if below { dropdown_below } else { dropdown_above };
        self.workspace_picker.clone().map(|picker| {
            place(
                DropdownAlign::Start,
                popover::MENU_OFFSET + DynamicSpacing::Base08.px(theme),
                picker,
                "anchored_popover-in-7",
                theme,
            )
            .into_any_element()
        })
    }

    /// Popover anchored above the status-bar branch chip: bottom-left of the
    /// menu on the chip's top-left, so the menu clears the chip instead of
    /// covering it. (The anchor point is the chip's top edge, not its bottom.)
    pub(super) fn branch_picker_popup(&self, theme: &crate::theme::Theme) -> Option<AnyElement> {
        self.branch_picker.clone().map(|picker| {
            dropdown_above(
                DropdownAlign::Start,
                popover::MENU_OFFSET,
                picker,
                "anchored_popover-in-8",
                theme,
            )
            .into_any_element()
        })
    }

    /// Popover anchored below the new-task page's branch chip, start-aligned
    /// with it and snapped inside the window.
    pub(super) fn branch_picker_popup_below(
        &self,
        theme: &crate::theme::Theme,
    ) -> Option<AnyElement> {
        self.branch_picker.clone().map(|picker| {
            dropdown_below(
                DropdownAlign::Start,
                popover::MENU_OFFSET,
                picker,
                "anchored_popover-in-8",
                theme,
            )
            .into_any_element()
        })
    }

    /// The model picker's catalog: everything pi offers minus the models
    /// turned off in Settings → Providers & models (#131), keeping the active one.
    pub(super) fn picker_models(&self) -> Vec<ModelEntry> {
        crate::hidden_models::all().picker_models(
            &self.available_models,
            &self.model_provider,
            &self.model_id,
        )
    }

    /// Push the latest catalog/current-selection snapshot into the open
    /// popup (no-op while it is closed).
    pub(super) fn sync_model_selector(&mut self, cx: &mut Context<Self>) {
        if let Some((_, selector)) = &self.model_selector {
            let models = self.picker_models();
            let levels = self.available_thinking_levels.clone();
            let model = self.model_label.clone();
            let model_id = self.model_id.clone();
            let provider = self.model_provider.clone();
            let level = self.thinking_label.clone();
            let default_model = self.resolve_default_model();
            selector.update(cx, |selector, cx| {
                selector.set_catalog(models, levels, model, model_id, provider, level, cx);
                selector.set_default_model(default_model, cx);
            });
        }
    }
}

/// What the local branch picker opens on, read off the UI thread.
struct LocalBranches {
    current: String,
    branches: Vec<crate::git::BranchEntry>,
    /// Listing failed: the picker still opens on the current branch alone,
    /// and this says why in a toast.
    error: Option<String>,
}

/// The local branch picker's Git reads. `None` when `cwd` is not a repository.
fn load_local_branches(cwd: &Path) -> Option<LocalBranches> {
    if !crate::git::is_repo(cwd) {
        return None;
    }
    let current = crate::git::current_branch(cwd).unwrap_or_else(|| "HEAD".into());
    let (branches, error) = match crate::git::list_branch_entries(cwd) {
        Ok(branches) => (branches, None),
        Err(err) => (
            vec![crate::git::BranchEntry {
                name: current.clone(),
                commit_date: None,
            }],
            Some(err),
        ),
    };
    Some(LocalBranches {
        current,
        branches,
        error,
    })
}

#[cfg(test)]
mod branch_loader_tests {
    use super::*;

    fn scratch_dir(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "orbit-branch-loader-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or_default()
        ));
        std::fs::create_dir_all(&root).expect("scratch dir");
        root
    }

    fn git(cwd: &Path, args: &[&str]) {
        let status = crate::git::command(cwd)
            .args(args)
            .status()
            .expect("git runs");
        assert!(status.success(), "git {args:?} failed");
    }

    /// The off-thread read says "not a repository" for a plain folder, and
    /// lists the current branch for a repository.
    #[test]
    fn the_branch_loader_reads_a_repository_and_refuses_a_plain_folder() {
        let plain = scratch_dir("plain");
        assert!(load_local_branches(&plain).is_none());

        let repo = scratch_dir("repo");
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["config", "user.email", "t@example.com"]);
        git(&repo, &["config", "user.name", "T"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
        let loaded = load_local_branches(&repo).expect("a repository");
        assert_eq!(loaded.current, "main");
        assert!(loaded.error.is_none());
        assert!(loaded.branches.iter().any(|entry| entry.name == "main"));

        let _ = std::fs::remove_dir_all(plain);
        let _ = std::fs::remove_dir_all(repo);
    }
}
