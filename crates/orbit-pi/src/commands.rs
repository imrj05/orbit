//! The command registry: one table behind the keymap, the command palette,
//! and Settings → Shortcuts.
//!
//! Every user-facing command is declared once in [`COMMANDS`] — its title,
//! category, icon, search keywords, and the chord it advertises. [`BINDINGS`]
//! is the keymap side of the same table: each row names a default chord, a key
//! context, and the command it runs. [`crate::keybindings`] merges the
//! person's changes over those rows, and [`key_bindings`] turns the result
//! into gpui bindings. Display surfaces must render [`CommandSpec::shortcut`]
//! (or [`crate::platform::shortcuts::label`] for raw chords) instead of
//! hand-typing glyphs, so a chip cannot outlive the binding it describes.
//!
//! Text-entry conventions (caret movement, clipboard, modal navigation) are
//! deliberately not commands: they are registered literally in `bind_keys`
//! and never appear in the palette.

use gpui::KeyBinding;

use crate::keybindings::{active, Row};
use crate::platform::shortcuts;

/// Stable identity for one app command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CommandId {
    // Session
    NewSession,
    /// Add a folder to the sidebar as a project, without starting a task.
    /// Palette-only: the new-task page's folder picker carries the pointer
    /// path (#131).
    NewProject,
    RefreshSessions,
    FocusSessions,
    /// ⌘1–⌘9 (payload: which slot).
    OpenSessionSlot,
    NextSession,
    PrevSession,
    RenameSession,
    PinSession,
    CloneSession,
    /// Fork the conversation before an earlier user message. Palette-only: the
    /// transcript's message footer is the pointer path to the same picker.
    RewindConversation,
    /// Move to another branch of the open session.
    OpenSessionTree,
    OpenParentSession,
    /// A new task that pi records as continuing the open session.
    NewLinkedTask,
    ExportSessionHtml,
    ExportVisibleTranscript,
    ExportVisibleTranscriptPdf,
    ExportLastResponsePdf,
    CopySessionId,
    DeleteSession,
    // Agent
    FocusComposer,
    ChooseModel,
    ChooseThinking,
    CycleModel,
    CycleThinking,
    /// Palette-only: the composer chip is the pointer path to the guard policy,
    /// and this is the keyboard one. It deliberately has no chord — see
    /// [`action_binding`].
    ChooseAccess,
    /// Palette-only, same reason as [`Self::ChooseAccess`]: the workflow chip is
    /// a plain div with a mouse handler, so without this the session's scope
    /// could not be changed from the keyboard at all.
    ChooseWorkflowMode,
    /// Palette-only, like the two above. Listed only where the switch shows.
    ToggleFastMode,
    /// Reopen the explicit project-trust decision for this workspace.
    TrustWorkspace,
    AbortRun,
    // Navigation
    ToggleCommandPalette,
    ToggleSearch,
    FocusSessionSearch,
    /// Step the sidebar's attention filter through the non-empty queues, then
    /// back to the full list. Palette-only: the rows are the pointer route.
    CycleAttention,
    PrevTurn,
    NextTurn,
    CopyLastResponse,
    /// The transcript selection's menu (Quote in Composer, copy) from the
    /// keyboard. Help-only: it needs a selection, which the palette cannot see.
    OpenSelectionMenu,
    ToggleUsage,
    ReviewChanges,
    OpenGit,
    OpenWorktrees,
    // Panels
    ToggleSidebar,
    ToggleSidePanel,
    ToggleTerminal,
    NewTerminalTab,
    OpenRemoteTerminal,
    CloseTerminalTab,
    NextTerminalTab,
    PrevTerminalTab,
    QuickOpen,
    ToggleProjectPanel,
    // Review pane (context: `ReviewDiffTree`)
    ReviewTreeNext,
    ReviewTreePrev,
    ReviewTreeToggle,
    ReviewFileNext,
    ReviewFilePrev,
    ReviewHunkNext,
    ReviewHunkPrev,
    ReviewExpandAll,
    ReviewCollapseAll,
    /// Put the line cursor on the diff to comment from the keyboard. Also in
    /// the palette, where it opens Review first.
    ReviewComment,
    ReviewExtendNext,
    ReviewExtendPrev,
    ReviewThreadNext,
    ReviewThreadPrev,
    ReviewClose,
    // Git page tabs
    GitTabChanges,
    GitTabHistory,
    GitTabGraph,
    GitTabStashes,
    GitTabIssues,
    GitTabPulls,
    // Application
    OpenSettings,
    OpenShortcutHelp,
    CheckForUpdates,
    /// Settings → About, palette-only (the app menu carries it too).
    OpenAbout,
    Quit,
    /// Settings → Subagents, palette-only.
    ManageSubagents,
    // MCP (Settings → MCP; palette-only, plus dynamic per-server rows)
    OpenMcpSettings,
    AddMcpServer,
    RefreshMcpServers,
    ReconnectMcpServers,
}

/// Palette group and Settings → Shortcuts section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Category {
    Session,
    Agent,
    Navigation,
    Panels,
    Review,
    Git,
    Application,
}

impl Category {
    /// Display order on the Shortcuts page.
    pub const ORDER: [Self; 7] = [
        Self::Session,
        Self::Agent,
        Self::Navigation,
        Self::Panels,
        Self::Review,
        Self::Git,
        Self::Application,
    ];

    /// Section header key.
    pub fn group_key(self) -> &'static str {
        match self {
            Self::Session => "shortcut.group_session",
            Self::Agent => "shortcut.group_agent",
            Self::Navigation => "shortcut.group_navigation",
            Self::Panels => "shortcut.group_panels",
            Self::Review => "shortcut.group_review",
            Self::Git => "shortcut.group_git",
            Self::Application => "shortcut.group_application",
        }
    }
}

/// One command's metadata.
pub struct CommandSpec {
    pub id: CommandId,
    pub category: Category,
    pub icon: &'static str,
    /// Title key; `alt_title_key` wins when the state flag it describes is on
    /// (a visible sidebar reads "Hide Sidebar").
    pub title_key: &'static str,
    pub alt_title_key: Option<&'static str>,
    /// The advertised chord. `None` means palette-only. Display strings go
    /// through [`CommandSpec::shortcut`]; the actual keymap rows live in
    /// [`BINDINGS`].
    pub chord: Option<&'static str>,
    /// A second advertised chord for the same command. The palette opens on
    /// both `⌘P` and `⌘K`, and a user who learned the latter from the issue
    /// must not be told the other one exists instead.
    pub alt_chord: Option<&'static str>,
    /// Palette fuzzy-search keywords (never displayed).
    pub keywords: &'static str,
    /// List in the command palette.
    pub palette: bool,
    /// List on Settings → Shortcuts.
    pub help: bool,
}

impl CommandSpec {
    /// Every advertised chord as its own display chip, primary first: the
    /// spec's own, or every key in force once the person changed them. The
    /// palette opens on two, so a surface that draws keycaps gets both.
    pub fn shortcuts(&self) -> Vec<String> {
        match self.id {
            // One command, nine chords — show the span, not just ⌘1.
            CommandId::OpenSessionSlot => vec![format!(
                "{}–{}",
                shortcuts::label(shortcuts::FIRST_SESSION_SLOT),
                shortcuts::label(shortcuts::LAST_SESSION_SLOT)
            )],
            id if is_changed(id) => {
                chords(id).iter().map(|chord| shortcuts::label(chord)).collect()
            }
            _ => self
                .chord
                .into_iter()
                .chain(self.alt_chord)
                .map(shortcuts::label)
                .collect(),
        }
    }

    /// The platform's display chip for this command's advertised chords —
    /// one string, for a tooltip or a single inline chip.
    pub fn shortcut(&self) -> Option<String> {
        let chips = self.shortcuts();
        if chips.is_empty() {
            None
        } else {
            Some(chips.join(" / "))
        }
    }
}

/// One keymap row: a chord in a context running a command. Multiple rows for
/// the same command are aliases (`⌘P` and `⌘K` both open the palette).
pub struct Binding {
    pub chord: &'static str,
    /// `None` = global; otherwise the gpui key context that owns it.
    pub context: Option<&'static str>,
    pub id: CommandId,
}

const fn command(
    id: CommandId,
    category: Category,
    icon: &'static str,
    title_key: &'static str,
    keywords: &'static str,
) -> CommandSpec {
    CommandSpec {
        id,
        category,
        icon,
        title_key,
        alt_title_key: None,
        chord: None,
        alt_chord: None,
        keywords,
        palette: true,
        help: false,
    }
}

/// A chorded command: advertised in help as well as the palette.
const fn with_chord(mut spec: CommandSpec, chord: &'static str) -> CommandSpec {
    spec.chord = Some(chord);
    spec.help = true;
    spec
}

const fn with_alt_title(mut spec: CommandSpec, alt_title_key: &'static str) -> CommandSpec {
    spec.alt_title_key = Some(alt_title_key);
    spec
}

/// A command reachable from two chords: the primary one plus an alias.
const fn with_alt_chord(mut spec: CommandSpec, alt_chord: &'static str) -> CommandSpec {
    spec.alt_chord = Some(alt_chord);
    spec
}

/// Context-local command (review tree, Git tabs): in the help reference,
/// never in the palette.
const fn help_only(mut spec: CommandSpec) -> CommandSpec {
    spec.palette = false;
    spec.help = true;
    spec
}

use Category::{Agent, Application, Git, Navigation, Panels, Review, Session};

/// Every app command, in palette and Shortcuts-page order.
pub static COMMANDS: &[CommandSpec] = &[
    // ── Session ────────────────────────────────────────────────────────
    with_chord(
        command(
            CommandId::NewSession,
            Session,
            "icons/task-edit-01.svg",
            "command_palette.new_session",
            "new session chat conversation start task",
        ),
        shortcuts::NEW_SESSION,
    ),
    command(
        CommandId::NewProject,
        Session,
        "icons/folder-plus.svg",
        "command_palette.new_project",
        "new project folder workspace sidebar add directory",
    ),
    with_chord(
        command(
            CommandId::RefreshSessions,
            Session,
            "icons/refresh.svg",
            "command_palette.refresh_sessions",
            "refresh reload resync app agents sessions models providers plugins skills worktrees branch git explorer files usage mcp disk",
        ),
        shortcuts::REFRESH,
    ),
    with_chord(
        command(
            CommandId::FocusSessions,
            Session,
            "icons/layout-left.svg",
            "command_palette.focus_sessions",
            "focus navigate keyboard sessions sidebar arrow keys",
        ),
        shortcuts::FOCUS_SESSIONS,
    ),
    with_chord(
        help_only(command(
            CommandId::OpenSessionSlot,
            Session,
            "icons/chat.svg",
            "command_palette.open_session_slot",
            "go to session number switch jump",
        )),
        shortcuts::FIRST_SESSION_SLOT,
    ),
    with_chord(
        command(
            CommandId::NextSession,
            Session,
            "icons/arrow-down.svg",
            "command_palette.next_session",
            "next session cycle switch tab",
        ),
        "ctrl-tab",
    ),
    with_chord(
        command(
            CommandId::PrevSession,
            Session,
            "icons/arrow-up.svg",
            "command_palette.previous_session",
            "previous session cycle switch tab",
        ),
        "ctrl-shift-tab",
    ),
    command(
        CommandId::RenameSession,
        Session,
        "icons/pencil.svg",
        "command_palette.rename_session",
        "rename title name session",
    ),
    with_alt_title(
        command(
            CommandId::PinSession,
            Session,
            "icons/pin.svg",
            "sidebar.pin_session",
            "pin unpin shortlist favorite session",
        ),
        "sidebar.unpin_session",
    ),
    command(
        CommandId::CloneSession,
        Session,
        "icons/git-fork.svg",
        "command_palette.clone_session",
        "clone duplicate fork copy session branch conversation",
    ),
    command(
        CommandId::RewindConversation,
        Session,
        "icons/rotate-ccw.svg",
        "command_palette.rewind_conversation",
        "rewind fork revert undo back earlier message prompt turn history",
    ),
    command(
        CommandId::OpenSessionTree,
        Session,
        "icons/branch.svg",
        "command_palette.session_tree",
        "session tree branch branches switch go to message history navigate",
    ),
    command(
        CommandId::OpenParentSession,
        Session,
        "icons/arrow-up.svg",
        "command_palette.open_parent_session",
        "open parent session source original forked cloned from",
    ),
    command(
        CommandId::NewLinkedTask,
        Session,
        "icons/git-fork.svg",
        "command_palette.new_linked_task",
        "new linked task session continue parent child follow up",
    ),
    command(
        CommandId::ExportSessionHtml,
        Session,
        "icons/file.svg",
        "command_palette.export_session_html",
        "export save share whole session html page web",
    ),
    command(
        CommandId::ExportVisibleTranscript,
        Session,
        "icons/file.svg",
        "command_palette.export_visible_transcript",
        "export save download conversation transcript markdown",
    ),
    command(
        CommandId::ExportVisibleTranscriptPdf,
        Session,
        "icons/file.svg",
        "command_palette.export_visible_transcript_pdf",
        "export save download conversation transcript pdf",
    ),
    command(
        CommandId::ExportLastResponsePdf,
        Session,
        "icons/file.svg",
        "command_palette.export_last_response_pdf",
        "export save download last response answer pdf",
    ),
    command(
        CommandId::CopySessionId,
        Session,
        "icons/copy.svg",
        "command_palette.copy_session_id",
        "copy session id uuid identifier debug",
    ),
    command(
        CommandId::DeleteSession,
        Session,
        "icons/trash.svg",
        "sidebar.delete_session_menu",
        "delete remove session file disk",
    ),
    // ── Agent ──────────────────────────────────────────────────────────
    command(
        CommandId::FocusComposer,
        Agent,
        "icons/compose.svg",
        "command_palette.focus_composer",
        "focus composer prompt input message write",
    ),
    with_chord(
        command(
            CommandId::ChooseModel,
            Agent,
            "icons/spark.svg",
            "command_palette.choose_model",
            "choose change select model provider agent",
        ),
        shortcuts::CHOOSE_MODEL,
    ),
    with_chord(
        command(
            CommandId::ChooseThinking,
            Agent,
            "icons/thinking-medium.svg",
            "command_palette.choose_thinking_level",
            "choose change select thinking level reasoning effort",
        ),
        shortcuts::CHOOSE_THINKING,
    ),
    with_chord(
        command(
            CommandId::CycleModel,
            Agent,
            "icons/spark.svg",
            "command_palette.cycle_model",
            "cycle next model switch",
        ),
        shortcuts::CYCLE_MODEL,
    ),
    with_chord(
        command(
            CommandId::CycleThinking,
            Agent,
            "icons/thinking-auto.svg",
            "command_palette.cycle_thinking",
            "cycle next thinking level reasoning effort",
        ),
        shortcuts::CYCLE_THINKING,
    ),
    // No chord, deliberately: the three agent-control chips spend the
    // available ones (⌘⇧M, ⌘⇧T), and a guard policy that decides whether the
    // agent may run a command without asking is worth reaching from the
    // keyboard anyway. Palette-only is enough, and the chip stays the pointer
    // path — including when it is showing its glyph alone at the default.
    command(
        CommandId::ChooseAccess,
        Agent,
        "icons/lock.svg",
        "command_palette.choose_access",
        "access mode permission supervised auto accept edits full access guard approve tools",
    ),
    command(
        CommandId::ChooseWorkflowMode,
        Agent,
        "icons/task.svg",
        "command_palette.choose_workflow_mode",
        "workflow mode plan build ask scope read only changes",
    ),
    with_alt_title(
        command(
            CommandId::ToggleFastMode,
            Agent,
            "icons/flash.svg",
            "command_palette.turn_on_fast_mode",
            "toggle fast mode speed priority service tier openai codex",
        ),
        "command_palette.turn_off_fast_mode",
    ),
    command(
        CommandId::TrustWorkspace,
        Agent,
        "icons/lock.svg",
        "trust.command",
        "trust workspace project extensions settings mcp approve folder",
    ),
    with_chord(
        command(
            CommandId::AbortRun,
            Agent,
            "icons/stop-run.svg",
            "command_palette.abort_run",
            "abort stop cancel run agent working",
        ),
        shortcuts::STOP,
    ),
    // ── Navigation ─────────────────────────────────────────────────────
    with_alt_chord(
        with_chord(
            help_only(command(
                CommandId::ToggleCommandPalette,
                Navigation,
                "icons/search.svg",
                "menu.command_palette",
                "command palette search quick open",
            )),
            shortcuts::PALETTE,
        ),
        shortcuts::PALETTE_ALT,
    ),
    with_chord(
        command(
            CommandId::ToggleSearch,
            Navigation,
            "icons/search.svg",
            "menu.find_in_transcript",
            "find search transcript messages",
        ),
        shortcuts::FIND,
    ),
    with_chord(
        command(
            CommandId::FocusSessionSearch,
            Navigation,
            "icons/filter.svg",
            "menu.search_sessions",
            "search sessions sidebar filter find",
        ),
        shortcuts::SESSION_SEARCH,
    ),
    command(
        CommandId::CycleAttention,
        Navigation,
        "icons/eye.svg",
        "command_palette.cycle_attention",
        "attention needs me waiting approval question failed review unread running sessions filter queue",
    ),
    with_chord(
        command(
            CommandId::PrevTurn,
            Navigation,
            "icons/arrow-up.svg",
            "shortcut.prev_turn",
            "previous turn prompt jump transcript",
        ),
        shortcuts::PREV_TURN,
    ),
    with_chord(
        command(
            CommandId::NextTurn,
            Navigation,
            "icons/arrow-down.svg",
            "shortcut.next_turn",
            "next turn prompt jump transcript",
        ),
        shortcuts::NEXT_TURN,
    ),
    with_chord(
        command(
            CommandId::CopyLastResponse,
            Navigation,
            "icons/copy.svg",
            "shortcut.copy_last",
            "copy last response answer message",
        ),
        shortcuts::COPY_LAST_RESPONSE,
    ),
    with_chord(
        help_only(command(
            CommandId::OpenSelectionMenu,
            Navigation,
            "icons/compose.svg",
            "shortcut.selection_menu",
            "selection menu quote composer copy transcript context",
        )),
        shortcuts::SELECTION_MENU,
    ),
    with_chord(
        command(
            CommandId::ToggleUsage,
            Navigation,
            "icons/clock.svg",
            "menu.usage",
            "usage cost tokens analytics",
        ),
        shortcuts::USAGE,
    ),
    with_chord(
        command(
            CommandId::ReviewChanges,
            Navigation,
            "icons/file-diff.svg",
            "command_palette.review_changes",
            "review git diff changes files panel",
        ),
        shortcuts::REVIEW_CHANGES,
    ),
    with_chord(
        command(
            CommandId::OpenGit,
            Navigation,
            "icons/sidebar-git.svg",
            "command_palette.open_git",
            "git commit push branch history graph changes",
        ),
        shortcuts::OPEN_GIT,
    ),
    command(
        CommandId::OpenWorktrees,
        Navigation,
        "icons/worktree.svg",
        "worktree.command_open",
        "worktree worktrees git branch parallel workspace create",
    ),
    // ── Panels ─────────────────────────────────────────────────────────
    with_alt_title(
        with_chord(
            command(
                CommandId::ToggleSidebar,
                Panels,
                "icons/sidebar-toggle.svg",
                "command_palette.show_sidebar",
                "toggle show hide left sidebar sessions history",
            ),
            shortcuts::SIDEBAR,
        ),
        "command_palette.hide_sidebar",
    ),
    with_alt_title(
        command(
            CommandId::ToggleSidePanel,
            Panels,
            "icons/sidebar-toggle-right.svg",
            "command_palette.show_side_panel",
            "toggle show hide right panel review git diff",
        ),
        "command_palette.hide_side_panel",
    ),
    with_alt_title(
        with_chord(
            command(
                CommandId::ToggleTerminal,
                Panels,
                "icons/terminal.svg",
                "command_palette.show_terminal",
                "toggle show hide terminal shell console command line pty",
            ),
            shortcuts::TERMINAL,
        ),
        "command_palette.hide_terminal",
    ),
    command(
        CommandId::OpenRemoteTerminal,
        Panels,
        "icons/server-stack.svg",
        "terminal.open_remote",
        "ssh remote shell server terminal tab vps",
    ),
    with_chord(
        command(
            CommandId::NewTerminalTab,
            Panels,
            "icons/plus.svg",
            "command_palette.new_terminal_tab",
            "new terminal tab shell console spawn another",
        ),
        shortcuts::NEW_TERMINAL_TAB,
    ),
    with_chord(
        command(
            CommandId::CloseTerminalTab,
            Panels,
            "icons/x.svg",
            "command_palette.close_terminal_tab",
            "close terminal tab shell console kill",
        ),
        shortcuts::CLOSE_TERMINAL_TAB,
    ),
    with_chord(
        command(
            CommandId::NextTerminalTab,
            Panels,
            "icons/arrow-down.svg",
            "command_palette.next_terminal_tab",
            "next terminal tab shell console switch cycle",
        ),
        shortcuts::NEXT_TERMINAL_TAB,
    ),
    with_chord(
        command(
            CommandId::PrevTerminalTab,
            Panels,
            "icons/arrow-up.svg",
            "command_palette.prev_terminal_tab",
            "previous terminal tab shell console switch cycle",
        ),
        shortcuts::PREV_TERMINAL_TAB,
    ),
    with_chord(
        command(
            CommandId::QuickOpen,
            Panels,
            "icons/search.svg",
            "explorer.quick_open",
            "quick open file finder explorer fuzzy path workspace",
        ),
        shortcuts::QUICK_OPEN,
    ),
    with_alt_title(
        with_chord(
            command(
                CommandId::ToggleProjectPanel,
                Panels,
                "icons/folder.svg",
                "explorer.show",
                "explorer files project panel tree folders workspace toggle show hide",
            ),
            shortcuts::PROJECT_PANEL,
        ),
        "explorer.hide",
    ),
    // ── Review pane (context: `ReviewDiffTree`) ────────────────────────
    with_chord(
        help_only(command(
            CommandId::ReviewTreeNext,
            Review,
            "icons/arrow-down.svg",
            "sidepane.next_row",
            "review tree next row down",
        )),
        "down",
    ),
    with_chord(
        help_only(command(
            CommandId::ReviewTreePrev,
            Review,
            "icons/arrow-up.svg",
            "sidepane.previous_row",
            "review tree previous row up",
        )),
        "up",
    ),
    with_chord(
        help_only(command(
            CommandId::ReviewTreeToggle,
            Review,
            "icons/chevron-right.svg",
            "sidepane.open_or_toggle",
            "review tree open file toggle folder expand collapse",
        )),
        "enter",
    ),
    with_chord(
        help_only(command(
            CommandId::ReviewFileNext,
            Review,
            "icons/arrow-down.svg",
            "sidepane.next_file",
            "review next changed file",
        )),
        "n",
    ),
    with_chord(
        help_only(command(
            CommandId::ReviewFilePrev,
            Review,
            "icons/arrow-up.svg",
            "sidepane.previous_file",
            "review previous changed file",
        )),
        "p",
    ),
    with_chord(
        help_only(command(
            CommandId::ReviewHunkNext,
            Review,
            "icons/arrow-down.svg",
            "sidepane.next_hunk",
            "review next hunk diff change",
        )),
        "]",
    ),
    with_chord(
        help_only(command(
            CommandId::ReviewHunkPrev,
            Review,
            "icons/arrow-up.svg",
            "sidepane.previous_hunk",
            "review previous hunk diff change",
        )),
        "[",
    ),
    with_chord(
        help_only(command(
            CommandId::ReviewExpandAll,
            Review,
            "icons/expand-all.svg",
            "sidepane.expand_all",
            "review expand all files diffs",
        )),
        "e",
    ),
    with_chord(
        help_only(command(
            CommandId::ReviewCollapseAll,
            Review,
            "icons/collapse-all.svg",
            "sidepane.collapse_all",
            "review collapse all files diffs",
        )),
        "c",
    ),
    with_chord(
        command(
            CommandId::ReviewComment,
            Review,
            "icons/chat.svg",
            "sidepane.comment_on_changes",
            "review comment on changes lines diff feedback agent",
        ),
        "m",
    ),
    with_chord(
        help_only(command(
            CommandId::ReviewExtendNext,
            Review,
            "icons/arrow-down.svg",
            "sidepane.extend_down",
            "review comment extend selection lines down",
        )),
        "shift-down",
    ),
    with_chord(
        help_only(command(
            CommandId::ReviewExtendPrev,
            Review,
            "icons/arrow-up.svg",
            "sidepane.extend_up",
            "review comment extend selection lines up",
        )),
        "shift-up",
    ),
    with_chord(
        help_only(command(
            CommandId::ReviewThreadNext,
            Review,
            "icons/arrow-down.svg",
            "sidepane.next_thread",
            "review next open comment thread",
        )),
        "t",
    ),
    with_chord(
        help_only(command(
            CommandId::ReviewThreadPrev,
            Review,
            "icons/arrow-up.svg",
            "sidepane.previous_thread",
            "review previous open comment thread",
        )),
        "shift-t",
    ),
    with_chord(
        help_only(command(
            CommandId::ReviewClose,
            Review,
            "icons/arrow-left.svg",
            "sidepane.back_to_chat",
            "review back chat composer focus escape",
        )),
        "escape",
    ),
    // ── Git page tabs ──────────────────────────────────────────────────
    with_chord(
        help_only(command(
            CommandId::GitTabChanges,
            Git,
            "icons/file-diff.svg",
            "git_panel.tab_changes",
            "git changes tab working tree",
        )),
        "secondary-alt-1",
    ),
    with_chord(
        help_only(command(
            CommandId::GitTabHistory,
            Git,
            "icons/clock.svg",
            "git_panel.tab_history",
            "git history tab commits",
        )),
        "secondary-alt-2",
    ),
    with_chord(
        help_only(command(
            CommandId::GitTabGraph,
            Git,
            "icons/git-fork.svg",
            "git_panel.tab_graph",
            "git graph tab branches",
        )),
        "secondary-alt-3",
    ),
    with_chord(
        help_only(command(
            CommandId::GitTabStashes,
            Git,
            "icons/archive.svg",
            "git_panel.tab_stashes",
            "git stashes tab stash pop apply drop",
        )),
        "secondary-alt-4",
    ),
    with_chord(
        help_only(command(
            CommandId::GitTabIssues,
            Git,
            "icons/circle-dot.svg",
            "git_panel.tab_issues",
            "git issues tab github",
        )),
        "secondary-alt-5",
    ),
    with_chord(
        help_only(command(
            CommandId::GitTabPulls,
            Git,
            "icons/git-pull-request.svg",
            "git_panel.tab_pulls",
            "git pulls requests tab github",
        )),
        "secondary-alt-6",
    ),
    // ── Application ────────────────────────────────────────────────────
    with_chord(
        command(
            CommandId::OpenSettings,
            Application,
            "icons/settings.svg",
            "menu.settings",
            "settings preferences configure",
        ),
        shortcuts::SETTINGS,
    ),
    with_chord(
        command(
            CommandId::OpenShortcutHelp,
            Application,
            "icons/keyboard.svg",
            "settings.shortcuts",
            "keyboard shortcuts keys reference help",
        ),
        shortcuts::SHORTCUT_HELP,
    ),
    with_chord(
        help_only(command(
            CommandId::CheckForUpdates,
            Application,
            "icons/rotate-ccw.svg",
            "menu.check_for_updates",
            "update upgrade version release",
        )),
        shortcuts::CHECK_UPDATES,
    ),
    command(
        CommandId::OpenAbout,
        Application,
        "icons/info.svg",
        "settings.about",
        "about version release notes license credits",
    ),
    with_chord(
        help_only(command(
            CommandId::Quit,
            Application,
            "icons/x.svg",
            "menu.quit",
            "quit exit close application",
        )),
        shortcuts::QUIT,
    ),
    // ── MCP ────────────────────────────────────────────────────────────
    command(
        CommandId::ManageSubagents,
        Application,
        "icons/task.svg",
        "command_palette.manage_subagents",
        "subagents agents delegate child task scout worker reviewer",
    ),
    command(
        CommandId::OpenMcpSettings,
        Agent,
        "icons/tools/mcp.svg",
        "mcp.command_open",
        "mcp model context protocol servers tools settings",
    ),
    command(
        CommandId::AddMcpServer,
        Agent,
        "icons/plus.svg",
        "mcp.add_server",
        "mcp add server model context protocol tools",
    ),
    command(
        CommandId::RefreshMcpServers,
        Agent,
        "icons/refresh.svg",
        "mcp.command_refresh",
        "mcp refresh reload servers status tools",
    ),
    command(
        CommandId::ReconnectMcpServers,
        Agent,
        "icons/rotate-ccw.svg",
        "mcp.command_reconnect",
        "mcp reconnect restart servers apply configuration",
    ),
];

/// The command table's keymap rows, in registration order.
pub static BINDINGS: &[Binding] = &[
    Binding {
        chord: shortcuts::QUIT,
        context: None,
        id: CommandId::Quit,
    },
    // Escape and ⌘. both abort; Escape is registered first so a context that
    // re-binds it (Terminal, dialogs, the review tree) wins by order.
    Binding {
        chord: "escape",
        context: None,
        id: CommandId::AbortRun,
    },
    Binding {
        chord: "secondary-.",
        context: None,
        id: CommandId::AbortRun,
    },
    Binding {
        chord: shortcuts::NEW_SESSION,
        context: None,
        id: CommandId::NewSession,
    },
    Binding {
        chord: shortcuts::REFRESH,
        context: None,
        id: CommandId::RefreshSessions,
    },
    Binding {
        chord: shortcuts::FOCUS_SESSIONS,
        context: None,
        id: CommandId::FocusSessions,
    },
    // ⌘1…⌘9 (Ctrl+1…0 off macOS): open the Nth session in the sidebar's
    // visible order — numbers match what the user sees.
    Binding {
        chord: "secondary-1",
        context: None,
        id: CommandId::OpenSessionSlot,
    },
    Binding {
        chord: "secondary-2",
        context: None,
        id: CommandId::OpenSessionSlot,
    },
    Binding {
        chord: "secondary-3",
        context: None,
        id: CommandId::OpenSessionSlot,
    },
    Binding {
        chord: "secondary-4",
        context: None,
        id: CommandId::OpenSessionSlot,
    },
    Binding {
        chord: "secondary-5",
        context: None,
        id: CommandId::OpenSessionSlot,
    },
    Binding {
        chord: "secondary-6",
        context: None,
        id: CommandId::OpenSessionSlot,
    },
    Binding {
        chord: "secondary-7",
        context: None,
        id: CommandId::OpenSessionSlot,
    },
    Binding {
        chord: "secondary-8",
        context: None,
        id: CommandId::OpenSessionSlot,
    },
    Binding {
        chord: "secondary-9",
        context: None,
        id: CommandId::OpenSessionSlot,
    },
    // Tab cycling across sessions works on every platform (browsers made
    // Ctrl+Tab the convention); the registry help advertises both.
    Binding {
        chord: "ctrl-tab",
        context: None,
        id: CommandId::NextSession,
    },
    Binding {
        chord: "ctrl-shift-tab",
        context: None,
        id: CommandId::PrevSession,
    },
    Binding {
        chord: shortcuts::SETTINGS,
        context: None,
        id: CommandId::OpenSettings,
    },
    Binding {
        chord: shortcuts::USAGE,
        context: None,
        id: CommandId::ToggleUsage,
    },
    Binding {
        chord: shortcuts::CHOOSE_MODEL,
        context: None,
        id: CommandId::ChooseModel,
    },
    Binding {
        chord: shortcuts::CHOOSE_THINKING,
        context: None,
        id: CommandId::ChooseThinking,
    },
    Binding {
        chord: shortcuts::CYCLE_MODEL,
        context: None,
        id: CommandId::CycleModel,
    },
    Binding {
        chord: shortcuts::CYCLE_THINKING,
        context: None,
        id: CommandId::CycleThinking,
    },
    Binding {
        chord: shortcuts::REVIEW_CHANGES,
        context: None,
        id: CommandId::ReviewChanges,
    },
    Binding {
        chord: shortcuts::OPEN_GIT,
        context: None,
        id: CommandId::OpenGit,
    },
    Binding {
        chord: shortcuts::SHORTCUT_HELP,
        context: None,
        id: CommandId::OpenShortcutHelp,
    },
    Binding {
        chord: shortcuts::PALETTE,
        context: None,
        id: CommandId::ToggleCommandPalette,
    },
    Binding {
        chord: shortcuts::PALETTE_ALT,
        context: None,
        id: CommandId::ToggleCommandPalette,
    },
    Binding {
        chord: shortcuts::FIND,
        context: None,
        id: CommandId::ToggleSearch,
    },
    Binding {
        chord: shortcuts::SESSION_SEARCH,
        context: None,
        id: CommandId::FocusSessionSearch,
    },
    Binding {
        chord: shortcuts::PREV_TURN,
        context: None,
        id: CommandId::PrevTurn,
    },
    Binding {
        chord: shortcuts::NEXT_TURN,
        context: None,
        id: CommandId::NextTurn,
    },
    Binding {
        chord: shortcuts::COPY_LAST_RESPONSE,
        context: None,
        id: CommandId::CopyLastResponse,
    },
    // Registered before the literal keymap in `bind_keys`, so the sidebar's
    // own `shift-f10` (its row menu) wins inside the sidebar by order.
    Binding {
        chord: shortcuts::SELECTION_MENU,
        context: None,
        id: CommandId::OpenSelectionMenu,
    },
    Binding {
        chord: shortcuts::CHECK_UPDATES,
        context: None,
        id: CommandId::CheckForUpdates,
    },
    Binding {
        chord: shortcuts::TERMINAL,
        context: None,
        id: CommandId::ToggleTerminal,
    },
    // Terminal tabs. Scoped to the `Terminal` key context: these chords belong
    // to the shell everywhere else.
    Binding {
        chord: shortcuts::NEW_TERMINAL_TAB,
        context: Some("Terminal"),
        id: CommandId::NewTerminalTab,
    },
    Binding {
        chord: shortcuts::CLOSE_TERMINAL_TAB,
        context: Some("Terminal"),
        id: CommandId::CloseTerminalTab,
    },
    Binding {
        chord: shortcuts::NEXT_TERMINAL_TAB,
        context: Some("Terminal"),
        id: CommandId::NextTerminalTab,
    },
    Binding {
        chord: shortcuts::PREV_TERMINAL_TAB,
        context: Some("Terminal"),
        id: CommandId::PrevTerminalTab,
    },
    Binding {
        chord: shortcuts::SIDEBAR,
        context: None,
        id: CommandId::ToggleSidebar,
    },
    Binding {
        chord: shortcuts::QUICK_OPEN,
        context: None,
        id: CommandId::QuickOpen,
    },
    Binding {
        chord: shortcuts::PROJECT_PANEL,
        context: None,
        id: CommandId::ToggleProjectPanel,
    },
    // Git page tabs: `secondary` so Windows/Linux get Ctrl+1…5 too.
    Binding {
        chord: "secondary-alt-1",
        context: None,
        id: CommandId::GitTabChanges,
    },
    Binding {
        chord: "secondary-alt-2",
        context: None,
        id: CommandId::GitTabHistory,
    },
    Binding {
        chord: "secondary-alt-3",
        context: None,
        id: CommandId::GitTabGraph,
    },
    Binding {
        chord: "secondary-alt-4",
        context: None,
        id: CommandId::GitTabStashes,
    },
    Binding {
        chord: "secondary-alt-5",
        context: None,
        id: CommandId::GitTabIssues,
    },
    Binding {
        chord: "secondary-alt-6",
        context: None,
        id: CommandId::GitTabPulls,
    },
    // Review pane: registered after the global abort so Escape returns to
    // the composer instead of aborting the run.
    Binding {
        chord: "down",
        context: Some("ReviewDiffTree"),
        id: CommandId::ReviewTreeNext,
    },
    Binding {
        chord: "up",
        context: Some("ReviewDiffTree"),
        id: CommandId::ReviewTreePrev,
    },
    Binding {
        chord: "enter",
        context: Some("ReviewDiffTree"),
        id: CommandId::ReviewTreeToggle,
    },
    Binding {
        chord: "space",
        context: Some("ReviewDiffTree"),
        id: CommandId::ReviewTreeToggle,
    },
    Binding {
        chord: "n",
        context: Some("ReviewDiffTree"),
        id: CommandId::ReviewFileNext,
    },
    Binding {
        chord: "p",
        context: Some("ReviewDiffTree"),
        id: CommandId::ReviewFilePrev,
    },
    Binding {
        chord: "]",
        context: Some("ReviewDiffTree"),
        id: CommandId::ReviewHunkNext,
    },
    Binding {
        chord: "[",
        context: Some("ReviewDiffTree"),
        id: CommandId::ReviewHunkPrev,
    },
    Binding {
        chord: "e",
        context: Some("ReviewDiffTree"),
        id: CommandId::ReviewExpandAll,
    },
    Binding {
        chord: "c",
        context: Some("ReviewDiffTree"),
        id: CommandId::ReviewCollapseAll,
    },
    Binding {
        chord: "m",
        context: Some("ReviewDiffTree"),
        id: CommandId::ReviewComment,
    },
    Binding {
        chord: "shift-down",
        context: Some("ReviewDiffTree"),
        id: CommandId::ReviewExtendNext,
    },
    Binding {
        chord: "shift-up",
        context: Some("ReviewDiffTree"),
        id: CommandId::ReviewExtendPrev,
    },
    Binding {
        chord: "t",
        context: Some("ReviewDiffTree"),
        id: CommandId::ReviewThreadNext,
    },
    Binding {
        chord: "shift-t",
        context: Some("ReviewDiffTree"),
        id: CommandId::ReviewThreadPrev,
    },
    // On a thread's own controls, never around its text field: Enter and Space
    // press what has the keyboard.
    Binding {
        chord: "down",
        context: Some("ReviewThread"),
        id: CommandId::ReviewTreeNext,
    },
    Binding {
        chord: "up",
        context: Some("ReviewThread"),
        id: CommandId::ReviewTreePrev,
    },
    Binding {
        chord: "t",
        context: Some("ReviewThread"),
        id: CommandId::ReviewThreadNext,
    },
    Binding {
        chord: "shift-t",
        context: Some("ReviewThread"),
        id: CommandId::ReviewThreadPrev,
    },
    Binding {
        chord: "escape",
        context: Some("ReviewThread"),
        id: CommandId::ReviewClose,
    },
    Binding {
        chord: "escape",
        context: Some("ReviewDiffTree"),
        id: CommandId::ReviewClose,
    },
];

/// The registry spec for `id`. Panics if the id is missing — a spec-less id
/// is a programming error, caught by `every_binding_has_a_spec`.
pub fn spec(id: CommandId) -> &'static CommandSpec {
    COMMANDS
        .iter()
        .find(|spec| spec.id == id)
        .unwrap_or_else(|| panic!("command {id:?} has no spec"))
}

/// The registry command whose `CommandId` name is `name`: how the files in
/// `~/.orbit-pi` spell a command.
pub(crate) fn command_named(name: &str) -> Option<CommandId> {
    COMMANDS
        .iter()
        .map(|spec| spec.id)
        .find(|id| format!("{id:?}") == name)
}

/// Every key that runs the command now, defaults first.
pub fn chords(id: CommandId) -> Vec<String> {
    let mut chords = Vec::new();
    for row in &active().rows {
        if row.id == id && !chords.contains(&row.chord) {
            chords.push(row.chord.clone());
        }
    }
    chords
}

/// Whether the command's keys differ from its defaults.
pub fn is_changed(id: CommandId) -> bool {
    let active = active();
    let now = active.rows.iter().filter(|row| row.id == id);
    let default = BINDINGS.iter().filter(|binding| binding.id == id);
    !now.map(|row| (row.chord.as_str(), row.context))
        .eq(default.map(|binding| (binding.chord, binding.context)))
}

/// The one key to name where there is room for one.
pub fn primary_chord(id: CommandId) -> Option<String> {
    let chords = chords(id);
    let advertised = spec(id).chord;
    chords
        .iter()
        .find(|chord| Some(chord.as_str()) == advertised)
        .or(chords.first())
        .cloned()
}

/// The registry title for a command. `alternate` picks the toggle's other
/// face — a visible sidebar reads "Hide Sidebar".
pub fn title(id: CommandId, alternate: bool) -> String {
    let spec = spec(id);
    if alternate {
        tr!(spec.alt_title_key.unwrap_or(spec.title_key))
    } else {
        tr!(spec.title_key)
    }
}

/// The hover tooltip for a command: its title plus the platform chord when it
/// has one ("Choose Model (⌘⇧M)"). Every command-backed control calls this,
/// so a hover hint can never drift from the keymap.
pub fn tooltip(id: CommandId, alternate: bool) -> String {
    match spec(id).shortcut() {
        Some(chord) => format!("{} ({chord})", title(id, alternate)),
        None => title(id, alternate),
    }
}

/// The typed gpui binding for one row.
fn action_binding(cx: &gpui::App, row: &Row) -> KeyBinding {
    use crate::key_binding;
    use crate::{
        AbortRun, CheckForUpdates, CloseTerminalTab, CopyLastResponse, CycleModel, CycleThinking,
        FocusSessionSearch,
        OpenSelectionMenu,
        FocusSessions, GitTabChanges, GitTabGraph, GitTabHistory, GitTabIssues, GitTabPulls,
        GitTabStashes, NewSession, NewTerminalTab, NextSession, NextTerminalTab, NextTurn, OpenGit,
        OpenSessionSlot, OpenSettings, OpenShortcutHelp, PrevSession, PrevTerminalTab, PrevTurn,
        Quit, RefreshSessions, ReviewChanges, ReviewClose, ReviewCollapseAll, ReviewComment, ReviewExpandAll,
        ReviewExtendNext, ReviewExtendPrev, ReviewFileNext, ReviewFilePrev, ReviewHunkNext,
        ReviewHunkPrev, ReviewThreadNext, ReviewThreadPrev, ReviewTreeNext,
        ReviewTreePrev, ReviewTreeToggle, ToggleCommandPalette, ToggleModelMenu,
        ToggleProjectPanel, ToggleSearch, ToggleSidebar, ToggleTerminal, ToggleThinkingMenu,
        ToggleUsage,
    };
    let chord = row.chord.as_str();
    let modifiers = |name: &str| shortcuts::parts(chord).contains(&name);
    let context = match row.context {
        // On macOS ⌃ keys are the shell's: one the person added stays out of
        // the terminal, so ⌃C still interrupts.
        None if row.added
            && cfg!(target_os = "macos")
            && modifiers("ctrl")
            && !modifiers("secondary") =>
        {
            Some("!Terminal")
        }
        context => context,
    };
    match row.id {
        CommandId::Quit => key_binding(cx, chord, Quit, context),
        CommandId::AbortRun => key_binding(cx, chord, AbortRun, context),
        CommandId::NewSession => key_binding(cx, chord, NewSession, context),
        CommandId::RefreshSessions => key_binding(cx, chord, RefreshSessions, context),
        CommandId::FocusSessions => key_binding(cx, chord, FocusSessions, context),
        CommandId::OpenSessionSlot => {
            // The slot rides the chord (⌘1…⌘9) — the only payload command.
            let slot = chord
                .rsplit('-')
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(1);
            key_binding(cx, chord, OpenSessionSlot { slot }, context)
        }
        CommandId::NextSession => key_binding(cx, chord, NextSession, context),
        CommandId::PrevSession => key_binding(cx, chord, PrevSession, context),
        CommandId::OpenSettings => key_binding(cx, chord, OpenSettings, context),
        CommandId::ToggleUsage => key_binding(cx, chord, ToggleUsage, context),
        CommandId::ChooseModel => key_binding(cx, chord, ToggleModelMenu, context),
        CommandId::ChooseThinking => key_binding(cx, chord, ToggleThinkingMenu, context),
        CommandId::CycleModel => key_binding(cx, chord, CycleModel, context),
        CommandId::CycleThinking => key_binding(cx, chord, CycleThinking, context),
        CommandId::ReviewChanges => key_binding(cx, chord, ReviewChanges, context),
        CommandId::OpenGit => key_binding(cx, chord, OpenGit, context),
        CommandId::OpenShortcutHelp => key_binding(cx, chord, OpenShortcutHelp, context),
        CommandId::ToggleCommandPalette => key_binding(cx, chord, ToggleCommandPalette, context),
        CommandId::ToggleSearch => key_binding(cx, chord, ToggleSearch, context),
        CommandId::FocusSessionSearch => key_binding(cx, chord, FocusSessionSearch, context),
        CommandId::PrevTurn => key_binding(cx, chord, PrevTurn, context),
        CommandId::NextTurn => key_binding(cx, chord, NextTurn, context),
        CommandId::CopyLastResponse => key_binding(cx, chord, CopyLastResponse, context),
        CommandId::OpenSelectionMenu => key_binding(cx, chord, OpenSelectionMenu, context),
        CommandId::CheckForUpdates => key_binding(cx, chord, CheckForUpdates, context),
        CommandId::ToggleTerminal => key_binding(cx, chord, ToggleTerminal, context),
        CommandId::NewTerminalTab => key_binding(cx, chord, NewTerminalTab, context),
        CommandId::CloseTerminalTab => key_binding(cx, chord, CloseTerminalTab, context),
        CommandId::NextTerminalTab => key_binding(cx, chord, NextTerminalTab, context),
        CommandId::PrevTerminalTab => key_binding(cx, chord, PrevTerminalTab, context),
        CommandId::ToggleSidebar => key_binding(cx, chord, ToggleSidebar, context),
        CommandId::QuickOpen => key_binding(cx, chord, crate::QuickOpen, context),
        CommandId::ToggleProjectPanel => key_binding(cx, chord, ToggleProjectPanel, context),
        CommandId::GitTabChanges => key_binding(cx, chord, GitTabChanges, context),
        CommandId::GitTabHistory => key_binding(cx, chord, GitTabHistory, context),
        CommandId::GitTabGraph => key_binding(cx, chord, GitTabGraph, context),
        CommandId::GitTabIssues => key_binding(cx, chord, GitTabIssues, context),
        CommandId::GitTabPulls => key_binding(cx, chord, GitTabPulls, context),
        CommandId::GitTabStashes => key_binding(cx, chord, GitTabStashes, context),
        CommandId::ReviewTreeNext => key_binding(cx, chord, ReviewTreeNext, context),
        CommandId::ReviewTreePrev => key_binding(cx, chord, ReviewTreePrev, context),
        CommandId::ReviewTreeToggle => key_binding(cx, chord, ReviewTreeToggle, context),
        CommandId::ReviewFileNext => key_binding(cx, chord, ReviewFileNext, context),
        CommandId::ReviewFilePrev => key_binding(cx, chord, ReviewFilePrev, context),
        CommandId::ReviewHunkNext => key_binding(cx, chord, ReviewHunkNext, context),
        CommandId::ReviewHunkPrev => key_binding(cx, chord, ReviewHunkPrev, context),
        CommandId::ReviewExpandAll => key_binding(cx, chord, ReviewExpandAll, context),
        CommandId::ReviewCollapseAll => key_binding(cx, chord, ReviewCollapseAll, context),
        CommandId::ReviewComment => key_binding(cx, chord, ReviewComment, context),
        CommandId::ReviewExtendNext => key_binding(cx, chord, ReviewExtendNext, context),
        CommandId::ReviewExtendPrev => key_binding(cx, chord, ReviewExtendPrev, context),
        CommandId::ReviewThreadNext => key_binding(cx, chord, ReviewThreadNext, context),
        CommandId::ReviewThreadPrev => key_binding(cx, chord, ReviewThreadPrev, context),
        CommandId::ReviewClose => key_binding(cx, chord, ReviewClose, context),
        // Palette-only commands share one action.
        CommandId::OpenRemoteTerminal
        | CommandId::RenameSession
        | CommandId::NewProject
        | CommandId::PinSession
        | CommandId::CloneSession
        | CommandId::RewindConversation
        | CommandId::OpenSessionTree
        | CommandId::OpenParentSession
        | CommandId::NewLinkedTask
        | CommandId::ExportSessionHtml
        | CommandId::ExportVisibleTranscript
        | CommandId::ExportVisibleTranscriptPdf
        | CommandId::ExportLastResponsePdf
        | CommandId::CopySessionId
        | CommandId::DeleteSession
        | CommandId::FocusComposer
        | CommandId::ChooseAccess
        | CommandId::ChooseWorkflowMode
        | CommandId::ToggleFastMode
        | CommandId::TrustWorkspace
        | CommandId::CycleAttention
        | CommandId::ToggleSidePanel
        | CommandId::OpenMcpSettings
        | CommandId::OpenWorktrees
        | CommandId::AddMcpServer
        | CommandId::RefreshMcpServers
        | CommandId::ReconnectMcpServers
        | CommandId::OpenAbout
        | CommandId::ManageSubagents => {
            key_binding(cx, chord, crate::RunAppCommand { id: row.id }, context)
        }
    }
}

/// A gpui binding for every key in force: [`BINDINGS`] with the person's
/// changes.
pub fn key_bindings(cx: &gpui::App) -> Vec<KeyBinding> {
    active().rows.iter().map(|row| action_binding(cx, row)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    /// Every control on the composer row is a plain `div` with a mouse handler,
    /// so a chip whose command has neither a chord nor a palette row is a
    /// setting a keyboard-only user cannot change at all. PRODUCT.md promises
    /// every primary workflow is possible without a mouse, and the guard policy
    /// is the one that decides whether the agent may run a command unasked.
    #[test]
    fn composer_controls_are_reachable_without_a_pointer() {
        for id in [
            CommandId::ChooseModel,
            CommandId::ChooseThinking,
            CommandId::ChooseWorkflowMode,
            CommandId::ChooseAccess,
            CommandId::ToggleFastMode,
        ] {
            let spec = spec(id);
            assert!(
                spec.chord.is_some() || spec.palette,
                "{id:?} has a composer chip but no chord and no palette row"
            );
        }
    }

    /// GPUI resolves an icon path through the embedded asset source, and a path
    /// it cannot find is a failure the first time the row is drawn — not a
    /// missing picture. A typo here costs a user their palette, so the whole
    /// registry is checked against the assets that actually ship.
    #[test]
    fn every_command_icon_is_embedded() {
        for spec in COMMANDS {
            let bytes = <crate::assets::Assets as gpui::AssetSource>::load(
                &crate::assets::Assets,
                spec.icon,
            )
            .expect("asset source reads");
            assert!(
                bytes.is_some(),
                "command {:?} points at a missing icon: {}",
                spec.id,
                spec.icon
            );
        }
    }

    /// Every chord the app advertises must be one gpui can parse. A typo here
    /// is a shortcut that silently never fires — the failure mode is invisible
    /// in the app and only shows up as "that key does nothing".
    #[gpui::test]
    fn every_binding_chord_parses(cx: &mut gpui::TestAppContext) {
        let os = cx.update(|cx| cx.platform_info().os);
        for binding in BINDINGS {
            assert!(
                gpui::Keystroke::parse_with_os(binding.chord, os).is_ok(),
                "{:?}: unparseable chord {:?}",
                binding.id,
                binding.chord
            );
        }
        for spec in COMMANDS {
            for chord in spec.chord.into_iter().chain(spec.alt_chord) {
                assert!(
                    gpui::Keystroke::parse_with_os(chord, os).is_ok(),
                    "{:?}: unparseable advertised chord {chord:?}",
                    spec.id
                );
            }
        }
    }

    /// Two bindings on the same chord in the same context is a shadowed
    /// command: one of them can never run, and nothing says which.
    #[gpui::test]
    fn no_two_bindings_share_a_chord_in_one_context(cx: &mut gpui::TestAppContext) {
        let os = cx.update(|cx| cx.platform_info().os);
        let mut seen: Vec<(String, Option<&str>, CommandId)> = Vec::new();
        for binding in BINDINGS {
            let keystroke = gpui::Keystroke::parse_with_os(binding.chord, os).expect("valid chord");
            let key = keystroke.unparse(os);
            if let Some((_, _, other)) = seen
                .iter()
                .find(|(chord, context, _)| *chord == key && *context == binding.context)
            {
                panic!(
                    "{} and {:?} both bind {key} in {:?}",
                    other_label(*other),
                    binding.id,
                    binding.context
                );
            }
            seen.push((key, binding.context, binding.id));
        }

        fn other_label(id: CommandId) -> &'static str {
            spec(id).title_key
        }
    }

    #[test]
    fn every_binding_has_a_spec() {
        for binding in BINDINGS {
            let spec = spec(binding.id);
            assert_eq!(spec.id, binding.id);
        }
    }

    #[gpui::test]
    fn every_default_with_its_own_action_binds_it(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let bindings = key_bindings(cx);
            assert_eq!(bindings.len(), BINDINGS.len());
            for (built, row) in bindings.iter().zip(BINDINGS) {
                assert!(
                    !built.action().as_any().is::<crate::RunAppCommand>(),
                    "{:?} ({}) has a default key but no action of its own",
                    row.id,
                    row.chord
                );
            }
        });
    }

    #[test]
    fn chords_do_not_collide_inside_a_context() {
        let mut seen: HashSet<(&str, Option<&str>)> = HashSet::new();
        for binding in BINDINGS {
            assert!(
                seen.insert((binding.chord, binding.context)),
                "duplicate binding: {} in context {:?}",
                binding.chord,
                binding.context
            );
        }
    }

    #[test]
    fn advertised_chords_match_a_keymap_row() {
        for spec in COMMANDS {
            for chord in spec.chord.into_iter().chain(spec.alt_chord) {
                assert!(
                    BINDINGS
                        .iter()
                        .any(|binding| { binding.id == spec.id && binding.chord == chord }),
                    "{:?} advertises {chord} but no keymap row binds it",
                    spec.id
                );
            }
        }
    }

    /// The palette opens on `⌘P` and `⌘K`. Advertising only the first tells a
    /// user who learned the second that their shortcut does not exist.
    #[test]
    fn the_palette_advertises_both_of_its_chords() {
        let chip = spec(CommandId::ToggleCommandPalette)
            .shortcut()
            .expect("the palette has chords");
        assert!(
            chip.contains(&shortcuts::label(shortcuts::PALETTE)),
            "{chip}"
        );
        assert!(
            chip.contains(&shortcuts::label(shortcuts::PALETTE_ALT)),
            "{chip}"
        );
    }

    /// Phase 6's done-gate, read against what the registry actually ships.
    ///
    /// The gate is "every action reachable from a menu or a shortcut is also
    /// reachable from the palette". Two kinds of command cannot honestly be a
    /// palette row, and both are marked `help_only` (in the Shortcuts
    /// reference, never in the list):
    ///
    /// * **Context-local commands** — the review tree's ↑/↓, the Git tab
    ///   chords. A global row would offer an action that does nothing until a
    ///   specific pane has focus.
    /// * **The palette itself** — `⌘P`/`⌘K` cannot open the palette from inside
    ///   the palette.
    ///
    /// `OpenSessionSlot` is the third shape: one command whose chord carries
    /// the slot (⌘1–⌘9), so a row would have to pick a slot for the user.
    ///
    /// Everything else chorded must be listed. Chordless palette rows are
    /// fine — that is a chip's only keyboard route.
    #[test]
    fn every_chorded_command_has_a_route() {
        for spec in COMMANDS {
            if spec.chord.is_some() || spec.alt_chord.is_some() {
                assert!(
                    spec.palette || spec.help,
                    "{:?} has a chord but neither a palette row nor a help entry",
                    spec.id
                );
            }
        }
        for binding in BINDINGS {
            let spec = spec(binding.id);
            assert!(
                spec.palette || spec.help,
                "{:?} is bound but has no route",
                binding.id
            );
        }
    }

    #[test]
    fn command_ids_are_unique() {
        let mut seen: HashSet<CommandId> = HashSet::new();
        for spec in COMMANDS {
            assert!(seen.insert(spec.id), "duplicate command id {:?}", spec.id);
        }
    }

    #[test]
    fn tooltips_append_the_platform_chord() {
        assert_eq!(
            tooltip(CommandId::ChooseModel, false),
            format!(
                "{} ({})",
                tr!("command_palette.choose_model"),
                shortcuts::label(shortcuts::CHOOSE_MODEL)
            )
        );
        // A chord-less command shows its bare title.
        assert_eq!(
            tooltip(CommandId::ToggleSidePanel, false),
            tr!("command_palette.show_side_panel")
        );
        // A toggle's alternate face is what the hint names.
        assert_eq!(
            tooltip(CommandId::ToggleSidebar, true),
            format!(
                "{} ({})",
                tr!("command_palette.hide_sidebar"),
                shortcuts::label(shortcuts::SIDEBAR)
            )
        );
    }

    #[test]
    fn an_unchanged_command_advertises_what_it_did_before() {
        for spec in COMMANDS {
            if spec.id == CommandId::OpenSessionSlot {
                continue;
            }
            let before: Vec<_> = spec
                .chord
                .into_iter()
                .chain(spec.alt_chord)
                .map(shortcuts::label)
                .collect();
            assert_eq!(spec.shortcuts(), before, "{:?}", spec.id);
        }
    }

    #[gpui::test]
    fn a_changed_command_advertises_its_keys_in_force(cx: &mut gpui::TestAppContext) {
        use crate::keybindings::{apply, Change, Changes};
        let change = |add: &[&str], remove: &[&str]| Change {
            add: add.iter().map(|chord| chord.to_string()).collect(),
            remove: remove.iter().map(|chord| chord.to_string()).collect(),
        };
        cx.update(|cx| {
            apply(
                Changes::from([
                    (CommandId::ToggleTerminal, change(&["f6"], &["secondary-j"])),
                    (CommandId::ToggleSidebar, change(&[], &["secondary-b"])),
                ]),
                cx,
            );
            assert_eq!(primary_chord(CommandId::ToggleTerminal).as_deref(), Some("f6"));
            assert_eq!(
                tooltip(CommandId::ToggleTerminal, false),
                format!("{} (F6)", title(CommandId::ToggleTerminal, false))
            );
            // With no key left, the hint names none.
            assert_eq!(primary_chord(CommandId::ToggleSidebar), None);
            assert_eq!(
                tooltip(CommandId::ToggleSidebar, false),
                title(CommandId::ToggleSidebar, false)
            );
        });
    }

    #[test]
    fn shortcut_help_has_a_row_for_every_help_command_with_a_chord() {
        for spec in COMMANDS.iter().filter(|spec| spec.help) {
            if spec.chord.is_some() {
                // The chip is derived from the same chord the keymap uses, so
                // help can never drift from the binding.
                assert!(spec.shortcut().is_some());
            }
        }
    }
}
