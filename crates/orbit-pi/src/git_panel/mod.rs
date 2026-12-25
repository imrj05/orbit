//! The **Git page** — a full main-area surface (like Settings): six tabs and
//! a commit bar.
//!
//! - **Changes**: staged/unstaged file lists with per-file stage, unstage, and
//!   discard; the commit bar combines the branch, a conventional-commit input,
//!   a one-shot generate button, and Commit / Commit and push / Push.
//! - **History**: the commit log with refs, author, and relative time, plus
//!   all-branches / author / file filters; a row expands to its commit files.
//! - **Graph**: the same commits drawn as a lane graph over the shared row
//!   design, laid out by [`crate::git::layout_graph`], with an all-refs toggle.
//! - **Stashes**: the repository's stash list.
//! - **Issues** and **Pulls**: the `gh`-backed GitHub lists — present only
//!   when the `gh` CLI is installed — with filters, detail, and commenting.
//!
//! All Git I/O runs on the background executor; the page paints cached state
//! and is owned by [`crate::app::OrbitApp`].

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui::{
    canvas, deferred, div, fill, hsla, point, prelude::*, px, size, AnyElement, Background, Bounds,
    ClickEvent, Context, Div, Entity, FocusHandle, Focusable, FontWeight, Hsla, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Render, ScrollHandle,
    Stateful, Subscription, Window,
};

use crate::motion::{follow_group, Follow, Lift, LiftExt};
use crate::app::ModelEntry;
use crate::commit_message;
use crate::commit_model::{CommitModel, CommitModelConfig};
use crate::gh;
use crate::gh_templates::{self, RepoTemplate};
use crate::git::{self, CommitEntry, StatusRow};
use crate::git_ops::{self, InProgress};
use crate::issue_message::{self, DraftKind};
use crate::model_selector::provider_icon;
use crate::motion::Hover;
use crate::sidepane::{FileActions, SectionActions, SidePane};
use crate::theme::tokens::RaisedExt;
use crate::theme::tokens::{
    button, context_menu, input, panel, picker, ButtonSize, DynamicSpacing, IconSize, Radius,
    StyledExt, TextSize,
};
use crate::theme::{self, Theme, ThemeMode};
use crate::ui::a11y::A11yExt;
use crate::ui::banner::{Banner, BannerTone};
use crate::ui::button::IconButton;
use crate::ui::button::{Button, ButtonVariant};
use crate::ui::chip::{ChipButton, ChipStyle};
use crate::ui::confirm::ConfirmPrompt;
use crate::ui::diff::{DiffGutter, DiffRow, DiffTone};
use crate::ui::feedback::{empty_state_with_action, refresh_glyph, EmptyFill};
use crate::ui::field::TextField;
use crate::ui::popover::{dropdown_below, DropdownAlign};
use crate::ui::popover::{popover_list, popover_picker, PopoverExt};
use crate::ui::prelude::{TextTipExt, TipExt};
use crate::ui::prelude::{
    button_frame, context_menu_separator, icon, icon_button_frame, icon_dyn, menu_header,
    menu_section_header, nerd_font_family, picker_entry, picker_header, picker_surface,
    provider_mark_color, spinner, ModalWidthExt, PressedRamp, BUTTON_GROUP,
};
use crate::ui::resize::{resize_handle, ResizeAxis, ResizeLook};
use crate::ui::row::{list_row, RowState};
use crate::ui::style::control::ControlExt;
use crate::ui::style::surface::SurfaceExt;
use crate::ui::tab::Tab;

pub(crate) mod branch_pull;
mod failure;
pub(crate) mod widgets;

use failure::{ActionError, RecoveryAction};
use widgets::{
    action_button, check_box, empty_note, form_action_button, load_more, ref_badge, row_button, status_color,
};

/// Callback the app installs so a changed-file row can open its diff in the
/// Review pane.
pub type OpenFile = std::rc::Rc<dyn Fn(String, &mut Window, &mut gpui::App)>;

/// Callback the app installs so a history/conflict file can open in the Files
/// editor. The path is absolute; the label is workspace-relative.
pub type OpenPath = std::rc::Rc<dyn Fn(PathBuf, String, &mut Window, &mut gpui::App)>;

/// Callback the app installs so the panel's Back button also leaves the Git
/// page (the app owns that flag, not the panel).
pub type Close = std::rc::Rc<dyn Fn(&mut Window, &mut gpui::App)>;

/// Start a new task for a GitHub detail in the panel's workspace.
pub type StartGithubTask = std::rc::Rc<dyn Fn(PathBuf, String, &mut Window, &mut gpui::App)>;

const HISTORY_PAGE: usize = 40;

/// How long the repository summary and the branch's pull request stay fresh.
/// Tab switches and Git operations re-read them only after this, or when the
/// branch changed; the refresh button always does.
const GITHUB_META_TTL: Duration = Duration::from_secs(60);
/// How much of each failed job's log "Fix with agent" hands the agent (its
/// tail, where the failure is), and for how many failed jobs at most.
const FIX_LOG_BYTES: usize = 12 * 1024;
const MAX_FIX_LOGS: usize = 3;

/// The most changed-file rows a commit/PR detail renders. Beyond this the
/// list is summarized, so one enormous commit cannot stall a frame.
const MAX_FILE_ROWS: usize = 300;

/// How long the header refresh button keeps spinning after a click, so a
/// fast git read still reads as acknowledged (the same floor Settings uses).
const REFRESH_FEEDBACK: Duration = Duration::from_millis(650);

/// Width of the branch / PR-base / ref pickers — one family, one width.
const BRANCH_MENU_W: f32 = 320.;

/// The GitHub list pane: its built-in width, the bounds a drag may reach, and
/// the width the detail pane beside it always keeps.
pub(crate) const GITHUB_LIST_DEFAULT_W: f32 = 460.;
pub(crate) const GITHUB_LIST_MIN_W: f32 = 240.;
pub(crate) const GITHUB_LIST_MAX_W: f32 = 460.;
const GITHUB_DETAIL_MIN_W: f32 = 400.;
/// The GitHub bodies of a pull request page and of an issue page. The two pages
/// can hold the same document numbers, and what is open in them is kept apart.
const PULL_DOCS: u64 = 0;
const ISSUE_DOCS: u64 = 1;
/// The grab strip between the list and the detail. Its 1px divider is drawn
/// inside it, so the divider is a handle rather than a static rule.
const GITHUB_LIST_HANDLE_W: f32 = 8.;
/// The page gutters around the two GitHub cards (8px each side).
const GITHUB_PAGE_GUTTERS: f32 = 16.;

/// Width of the commit bar's model picker, and how tall its list grows before
/// it scrolls (roughly eight rows).
const COMMIT_MODEL_MENU_W: f32 = 340.;
const COMMIT_MODEL_LIST_MAX_H: f32 = 300.;

/// Width of the "…" action dropdowns (branch actions, file actions).
const ACTION_MENU_W: f32 = 220.;

/// GitHub's answer for one opened commit. `Loading` carries the previous
/// answer, if any, so a re-open keeps it on screen instead of blanking.
#[derive(Debug, Clone)]
enum CommitGithubState {
    Loading(Option<gh::CommitGithub>),
    Ready(gh::CommitGithub),
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GitTab {
    Changes,
    History,
    Graph,
    Stashes,
    Issues,
    Pulls,
    Actions,
}

/// Which GitHub dropdown is open on the Issues / Pull requests tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GithubMenu {
    /// The issue detail's Agent menu.
    IssueAgent,
    /// The pull request detail's Agent menu.
    PullAgent,
    /// The issue list's "for me" filter.
    IssueMine,
    /// The pull request list's "for me" filter.
    PullMine,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LabelMenuTarget {
    Filter,
    Issue,
}

/// Which History search-bar filter dropdown is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HistoryMenu {
    Author,
    Path,
}

/// The seven-character form of a full commit hash, for a status note.
fn short_hash(sha: &str) -> String {
    sha.chars().take(7).collect()
}

/// Which commit-bar action is running, for the button state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GitAction {
    Commit,
    CommitAndPush,
    Push,
    Pull,
    Sync,
    Merge,
    Rebase,
    ForcePush,
}

impl GitAction {
    /// The step it starts on; `None` for a commit, whose button says so.
    fn first_step(self) -> Option<git::NetworkStep> {
        use git::NetworkStep;
        match self {
            GitAction::Commit | GitAction::CommitAndPush => None,
            GitAction::Push | GitAction::ForcePush => Some(NetworkStep::Pushing),
            GitAction::Pull => Some(NetworkStep::Pulling),
            GitAction::Sync => Some(NetworkStep::Fetching),
            GitAction::Merge => Some(NetworkStep::Merging),
            GitAction::Rebase => Some(NetworkStep::Rebasing),
        }
    }

    /// Whether it fetches, and so owes Git its held-back cleanup.
    fn fetches(self) -> bool {
        matches!(
            self,
            GitAction::Pull | GitAction::Sync | GitAction::Merge | GitAction::Rebase
        )
    }
}

/// One of the network actions the top bar and the "…" menu both offer.
struct Transfer {
    id: &'static str,
    row_id: &'static str,
    icon: &'static str,
    label: String,
    /// `None` is a plain fetch, which is not a [`GitAction`].
    action: Option<GitAction>,
    enabled: bool,
}

fn network_step_label(step: git::NetworkStep) -> String {
    use git::NetworkStep;
    match step {
        NetworkStep::Fetching => tr!("git_panel.step_fetching"),
        NetworkStep::Pulling => tr!("git_panel.step_pulling"),
        NetworkStep::Merging => tr!("git_panel.step_merging"),
        NetworkStep::Rebasing => tr!("git_panel.step_rebasing"),
        NetworkStep::Pushing => tr!("git_panel.step_pushing"),
    }
}

/// A destructive action waiting for the user's confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PendingConfirm {
    /// Overwrite the remote with the local branch (`--force-with-lease`).
    ForcePush,
    /// Abandon the in-progress merge/rebase/cherry-pick.
    Abort(InProgress),
    /// Delete a branch (force-discarding unmerged commits).
    DeleteBranch(String),
    /// Merge a pull request after confirmation.
    MergePull {
        number: u64,
        method: gh::MergeMethod,
        delete_branch: bool,
    },
    /// Discard every unstaged change in the working tree.
    DiscardAll,
    /// Discard one changed file's unstaged edits.
    DiscardPath(String),
}

/// Which ref picker is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RefTarget {
    /// "Merge branch…": merge the chosen ref into the current branch.
    Merge,
    /// "Rebase onto…": rebase the current branch onto the chosen ref.
    Rebase,
    /// The new-PR form's base branch picker.
    PrBase,
}

/// What the one-field name prompt is for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum BranchPrompt {
    /// Create and check out a branch from HEAD.
    New,
    /// Rename the current branch (carries its name).
    Rename(String),
    /// Create a GitHub repository for this folder (`gh repo create`) and add
    /// it as `origin`. The field holds the repository name.
    Publish,
    /// Ask people to review pull request `number`; the field holds logins.
    Reviewers(u64),
    /// Comment on one line of pull request `number`'s diff.
    LineComment {
        number: u64,
        path: String,
        line: u64,
        side: &'static str,
    },
    /// Tag and publish a release from the current branch.
    Release,
}

/// Which New form's repository-template picker is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DraftForm {
    Issue,
    PullRequest,
}

/// What to do once the user answers the "stage unstaged changes?" prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingAfterStage {
    Generate,
    Commit(GitAction),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PullSection {
    Conversation,
    Files,
    Checks,
}

/// Unstable checks can be optional. Only GitHub's actual merge restrictions
/// prevent an immediate merge; auto-merge is a separate operation.
fn pull_merge_blocked(pull: &gh::GhPull) -> bool {
    pull.is_draft
        || pull.mergeable.as_deref() == Some("CONFLICTING")
        || matches!(
            pull.merge_state_status.as_deref(),
            Some("BLOCKED" | "DIRTY" | "BEHIND" | "DRAFT")
        )
}

/// A pull request's diff key: its number and the head commit it was read at.
type PrDiffKey = (u64, String);

/// Whether the diff for `shown` must be read now: a file of it is open, and
/// neither the cached diff nor the read in flight is for this number at this
/// head. A read for another pull request, or for an older head, never counts.
fn pr_diff_needs_read(
    shown: &PrDiffKey,
    any_open: bool,
    cached: Option<&PrDiffKey>,
    loading: Option<&PrDiffKey>,
) -> bool {
    any_open && cached != Some(shown) && loading != Some(shown)
}

pub struct GitPanel {
    open: bool,
    tab: GitTab,
    workspace: Option<PathBuf>,
    /// The host this page describes while the session runs remotely. `None` is
    /// this Mac. The page is the same one either way; only the source of the
    /// facts and the place writes land differ.
    remote: Option<crate::remote_hosts::RemoteHost>,
    /// The SSH password this app already holds for `remote`, if any. Memory
    /// only, pushed by the app; it never reaches disk.
    remote_password: Option<String>,
    /// The host checkout's full HEAD and upstream name from the last remote
    /// branch read: the fence every remote write is checked against.
    remote_head: Option<String>,
    remote_upstream: Option<String>,
    /// Bumped whenever `remote` (or its password) changes. A host read
    /// captures it, and its reply lands only while both the generation and
    /// the full target — folder included — still match.
    remote_generation: u64,
    /// Provider/model used for one-shot commit-message generation.
    provider: String,
    model: String,
    /// The selected model's context window, when the catalog reports one. Sizes
    /// the commit-message prompt so a big change set still fits.
    context_window: Option<u64>,

    // ── commit bar ──
    message: Entity<crate::composer::ComposerInput>,
    /// The model the commit message is generated with: an explicit pick from
    /// the commit bar's chip, or the session model. Persisted by
    /// [`crate::commit_model`].
    commit_model: CommitModelConfig,
    /// pi's model catalog, for the chip's searchable list and the picked
    /// model's context window.
    models: Vec<ModelEntry>,
    /// Whether the commit bar's model picker is open, its search field, the
    /// highlighted row, and the list's scroll position.
    commit_model_menu_open: bool,
    commit_model_filter: Entity<crate::composer::ComposerInput>,
    _commit_model_filter_sub: Subscription,
    commit_model_needle: String,
    commit_model_highlight: usize,
    commit_model_scroll: ScrollHandle,
    /// Set when an outside mouse-down closed the menu, so the chip's following
    /// mouse-up does not toggle it back open.
    commit_model_dismissed_at: crate::ui::popover::DismissGuard,
    include_unstaged: bool,
    /// How many messages were generated for the current change set, and the
    /// last one shown. A regeneration is told about both so it cannot quietly
    /// repeat the message the user rejected.
    generate_attempt: usize,
    last_generated: Option<String>,
    pending: Option<GitAction>,
    /// What the running network action is doing, named in the top bar.
    network_step: Option<git::NetworkStep>,
    generating: bool,
    /// A pending "stage unstaged changes first?" confirmation.
    stage_prompt: Option<PendingAfterStage>,
    /// A destructive action waiting for confirmation (force push / abort).
    pending_confirm: Option<PendingConfirm>,
    /// The last commit-bar action, so a failed one can be retried. Kept even
    /// across failures because the failure banner's Retry reads it.
    last_action: Option<(GitAction, Option<String>)>,
    /// True while a continue/abort/skip runs off-thread.
    operation_busy: bool,

    // ── changes ──
    staged: Vec<StatusRow>,
    unstaged: Vec<StatusRow>,
    changes_loading: bool,
    changes_error: Option<String>,
    /// The workspace is not inside a Git work tree: the page shows the
    /// Initialize state instead of the tabs' (empty) contents.
    not_a_repo: bool,
    /// `git init` is running for the workspace.
    init_busy: bool,
    /// The last operation failure, painted as a persistent banner above the
    /// tab body. Cleared by a later success or the dismiss button.
    failure: Option<ActionError>,
    /// Path awaiting a discard confirmation.
    pending_discard: Option<String>,
    /// Merge/rebase/cherry-pick/revert/bisect Git has left half-finished, if
    /// any. Drives the operation bar and the conflict recovery actions.
    git_operation: Option<InProgress>,
    /// Files with unresolved conflicts while `git_operation` is active.
    conflicts: Vec<String>,
    /// The Changes tab's review browser — the same view as the Review pane,
    /// embedded so the Git page shows the identical diff UI (source filter,
    /// wrap/split toggles, changed-files tree, inline diffs).
    review: Entity<SidePane>,

    // ── history ──
    history: Vec<CommitEntry>,
    history_loading: bool,
    history_error: Option<String>,
    /// The expanded commit's detail (message body + changed files).
    commit_detail: Option<git::CommitDetail>,
    commit_detail_loading: bool,
    /// GitHub's facts about opened commits (pull requests, CI checks), by
    /// hash. Re-asked on every open so checks stay current; the last answer
    /// keeps painting while the new one is in flight.
    commit_github: HashMap<String, CommitGithubState>,
    /// The commit row currently expanded, if any.
    selected_commit: Option<String>,
    /// Focus for the History / Issues / Pull requests list (`GitList`).
    list_focus: FocusHandle,
    /// The confirm prompt's two footer stops. Cancel takes the keyboard when
    /// a prompt opens; Tab then reaches the destructive button.
    confirm_cancel_focus: FocusHandle,
    confirm_ok_focus: FocusHandle,
    /// Whether the last frame showed a confirm prompt, so opening one can
    /// hand the keyboard to Cancel instead of leaving it on the page behind.
    confirm_showing: bool,
    /// The keyboard cursor in the active tab's list. Separate from the
    /// selection: opening a row runs `git` or `gh`, so stepping through rows
    /// only moves this, and Enter opens.
    list_cursor: Option<usize>,
    /// Whether `list_focus` held focus at the last render; the tab bodies
    /// draw the cursor only then.
    list_focused: bool,
    /// The active tab's list scroller. One row is one child, so a moved
    /// cursor can be scrolled into view by index.
    list_scroll: ScrollHandle,
    /// Active History filters (all-branches, author, path, grep).
    history_filter: git::HistoryFilter,
    /// The open History Author / Path filter dropdown.
    history_menu: Option<HistoryMenu>,
    /// Suppresses the dismissed trigger's own click-through toggle.
    history_menu_dismissed: Option<(HistoryMenu, Instant)>,
    /// The highlighted row of the open History dropdown. The keyboard stays on
    /// its trigger, so closing the menu leaves focus where it was opened.
    history_menu_cursor: usize,
    history_menu_scroll: ScrollHandle,
    history_author_focus: FocusHandle,
    history_path_focus: FocusHandle,
    history_branches_focus: FocusHandle,
    /// An open per-file actions menu: (workspace-relative path, commit hash).
    file_menu: Option<(String, String)>,

    // ── graph (all local branches) ──
    graph: Vec<git::GraphRow>,
    graph_loading: bool,
    graph_error: Option<String>,
    /// Whether the graph also includes remote-tracking branches and tags.
    graph_all_refs: bool,

    // ── refs / branches / stash ──
    /// Merge/rebase targets: local branches, remote-tracking branches, tags.
    refs: Vec<git_ops::RefEntry>,
    /// Which ref picker is open, if any.
    ref_menu: Option<RefTarget>,
    /// How a branch merge combines the target (ff / merge commit / squash).
    merge_mode: git_ops::MergeMode,
    /// The branch-name field used by the New/Rename prompt.
    branch_input: Entity<crate::composer::ComposerInput>,
    /// A pending New/Rename branch prompt.
    branch_prompt: Option<BranchPrompt>,
    /// The stash stack, newest first.
    stashes: Vec<git_ops::StashEntry>,
    /// The stash the Stashes detail card shows, by its commit: `stash@{n}`
    /// names another stash as soon as the stack moves.
    selected_stash: Option<String>,
    /// The shown stash's files, keyed by repository and stash commit.
    stash_diff: Option<(PathBuf, String, Result<Vec<gh::PrDiffFile>, String>)>,
    /// The file of the shown stash whose diff is open.
    stash_file: Option<String>,
    /// The stash form's optional name (`git stash push -m`).
    stash_message: Entity<crate::composer::ComposerInput>,
    /// Whether the stash form takes untracked files too.
    stash_include_untracked: bool,

    // ── github (gh CLI) ──
    /// Whether the `gh` binary is installed and runnable.
    gh_installed: bool,
    /// Whether `gh` has a signed-in host.
    gh_authenticated: bool,
    /// Auth error or version line, shown in the Issues/Pulls setup state.
    gh_detail: String,
    /// The signed-in account (login + avatar), for the branch row's chip.
    gh_user: Option<gh::GhUser>,
    /// The GitHub repository behind the remote (stars, forks, visibility),
    /// for the tab bar's summary. `None` until read, or when it is not one.
    repo_info: Option<gh::GhRepo>,
    /// A star / unstar request is in flight.
    repo_star_busy: bool,
    /// The checked-out branch's pull request: `None` until read (or when
    /// GitHub could not answer), `Some(None)` when the branch has none.
    branch_pull: Option<Option<gh::GhPull>>,
    /// Why the last pull request read had no answer.
    branch_pull_error: Option<String>,
    /// When session details last asked, and for which branch.
    branch_pull_read: Option<(Instant, String)>,
    /// Bumped by each read, so a late reply for another branch or repository
    /// is dropped.
    github_meta_generation: u64,
    /// When the GitHub facts above were last read, and for which branch.
    github_meta_at: Option<(Instant, Option<String>)>,
    /// The open GitHub dropdown (Agent menus, "for me" filters).
    github_menu: Option<GithubMenu>,
    github_menu_dismissed_at: crate::ui::popover::DismissGuard,
    /// The open pull request's diff, read on the first file expanded. Keyed
    /// by number *and* head commit: new commits pushed to the pull request
    /// make the cached diff stale, and an inline comment must be placed on
    /// the lines of the commit it is sent against.
    pr_diff: Option<(PrDiffKey, Result<Vec<gh::PrDiffFile>, String>)>,
    /// The diff being read, by the same key. Per key rather than one flag, so
    /// a read for one pull request never suppresses another's.
    pr_diff_loading: Option<PrDiffKey>,
    /// Files whose diff is expanded inline in the pull request detail.
    pr_diff_open: HashSet<String>,
    /// What the reader opened in the GitHub bodies on the page: `<details>` and
    /// a diagram's source. Issues and pull requests are namespaces of it.
    doc_folds: crate::transcript_view::ExpandedBlocks,
    /// The Actions tab: recent workflow runs.
    runs: Vec<gh::GhRun>,
    /// The run the Actions detail card shows.
    selected_run: Option<u64>,
    /// The shown run's jobs, keyed by run.
    run_jobs: Option<(u64, Result<Vec<gh::GhRunJob>, String>)>,
    /// The job whose log is open.
    run_job: Option<u64>,
    /// The open job's log, keyed by job.
    run_log: Option<(u64, Result<String, String>)>,
    /// A fix-with-agent handoff is reading the run's logs.
    run_fix_busy: bool,
    runs_loading: bool,
    /// The run whose failed jobs are being restarted right now.
    run_rerunning: Option<u64>,
    /// The busy pull request action is a rerun of its failed checks.
    checks_rerunning: bool,
    runs_error: Option<String>,
    /// Every branch's runs instead of the current branch's.
    runs_all_branches: bool,
    /// The release prompt's "draft" choice.
    release_draft: bool,
    /// Redraws the page when the embedded diff changes its selection, so
    /// the Changes column's highlight and the diff header follow it.
    _review_sub: Subscription,
    /// Whether the `gh` probe has run for this workspace. The probe is two
    /// subprocesses, so it is not repeated on every tab switch — only on the
    /// first load, on a workspace change, and on the manual refresh.
    gh_probed: bool,

    /// Issues and pull requests opened since the user last looked, from the
    /// app's background check (`git_activity`); the tabs show them as counts.
    github_new_issues: usize,
    github_new_pulls: usize,

    // ── issues (gh) ──
    issues: Vec<gh::GhIssue>,
    issues_loading: bool,
    issues_error: Option<String>,
    issue_filter: gh::IssueFilter,
    issue_search: Entity<crate::composer::ComposerInput>,
    /// History's message search (`git log --grep`), applied on Enter.
    history_search: Entity<crate::composer::ComposerInput>,
    /// The issue whose detail view is open, if any.
    issue_detail: Option<gh::GhIssue>,
    issue_detail_loading: bool,
    issue_request: u64,
    selected_issue: Option<u64>,
    issue_comment: Entity<crate::composer::ComposerInput>,
    issue_comment_owner: Option<u64>,
    issue_comment_drafts: HashMap<u64, String>,
    /// Repository labels for the picker.
    issue_labels: Vec<gh::GhLabel>,
    label_menu: Option<LabelMenuTarget>,
    label_menu_dismissed: Option<(LabelMenuTarget, Instant)>,
    /// True while an issue mutation runs.
    issue_busy: bool,
    /// The new-issue form.
    issue_new_open: bool,
    issue_new_title: Entity<crate::composer::ComposerInput>,
    issue_new_body: Entity<crate::composer::ComposerInput>,
    /// Optional free-form notes that steer the generated issue draft.
    issue_new_hint: Entity<crate::composer::ComposerInput>,
    /// True while a one-shot pi draft request runs for the issue form.
    issue_generating: bool,

    // ── pull requests (gh) ──
    pulls: Vec<gh::GhPull>,
    pulls_loading: bool,
    pulls_error: Option<String>,
    pr_filter: gh::PrFilter,
    pr_search: Entity<crate::composer::ComposerInput>,
    /// The PR whose detail view is open, if any.
    pr_detail: Option<gh::GhPull>,
    /// None follows the initial check rollup until the user picks a section.
    pr_section: Option<PullSection>,
    pr_detail_loading: bool,
    /// Full-detail failure while the list's summary remains usable.
    pr_detail_error: Option<String>,
    pr_request: u64,
    selected_pr: Option<u64>,
    pr_comment: Entity<crate::composer::ComposerInput>,
    pr_comment_owner: Option<u64>,
    pr_comment_drafts: HashMap<u64, String>,
    pr_busy: bool,
    /// The merge method the merge confirmation will use.
    pr_merge_method: gh::MergeMethod,
    pr_delete_branch: bool,
    /// The new-PR form.
    pr_new_open: bool,
    pr_new_title: Entity<crate::composer::ComposerInput>,
    pr_new_body: Entity<crate::composer::ComposerInput>,
    /// Optional free-form notes that steer the generated PR draft.
    pr_new_hint: Entity<crate::composer::ComposerInput>,
    /// True while a one-shot pi draft request runs for the PR form.
    pr_generating: bool,
    pr_new_base: Option<String>,
    pr_new_draft: bool,

    // ── repository templates (issue / pull request) ──
    /// Issue templates discovered under `.github/ISSUE_TEMPLATE` (or the
    /// legacy single-file locations).
    issue_templates: Vec<RepoTemplate>,
    /// Pull-request templates discovered in the repository.
    pr_templates: Vec<RepoTemplate>,
    /// The selected issue template (`None` = a blank body).
    issue_template: Option<usize>,
    /// The selected pull-request template (`None` = a blank body).
    pr_template: Option<usize>,
    /// Which New form's template menu is open, if any.
    template_menu: Option<DraftForm>,

    /// Width of the Git page, supplied by its host after sidebar layout.
    page_width: Pixels,
    /// The width the user picked for the GitHub list pane in the Issues/Pulls
    /// split view. This is the preference: [`github_list_pane_width`] clamps
    /// only the displayed width, so a narrow window never overwrites it.
    github_list_width: Pixels,
    /// Where the divider drag started, so it tracks the pointer from the width
    /// that was on screen rather than re-anchoring every move.
    github_list_drag: Option<GithubListDrag>,

    // ── header ──
    branch: Option<String>,
    ahead_behind: Option<(usize, usize)>,
    /// Whether HEAD resolves (drives "Publish branch" on a fresh branch).
    has_commits: bool,
    /// Whether the repository has any remote. Without one, pushing has
    /// nowhere to go, so the page offers Publish to GitHub instead.
    has_remote: bool,
    /// The Publish to GitHub prompt's visibility choice (private by default).
    publish_private: bool,
    branches: Vec<git::BranchEntry>,
    /// Branches most recently checked out (from the HEAD reflog), newest
    /// first: the picker's "Recent branches" section.
    recent_branches: Vec<String>,
    branch_menu_open: bool,
    /// The branch picker's search field.
    branch_filter: Entity<crate::composer::ComposerInput>,
    /// Keeps the picker re-rendering as the search field changes.
    _branch_filter_sub: Subscription,
    /// Set when the branch menu is dismissed by an outside mouse-down so the
    /// chip's following mouse-up does not toggle it straight back open.
    menu_dismissed_at: crate::ui::popover::DismissGuard,
    /// Whether the branch-actions ("…") dropdown beside Sync is open.
    branch_more_open: bool,
    /// Outside-click dismiss timestamp for the "…" menu (its own gesture
    /// guard, so it never collides with the branch chip's).
    branch_more_dismissed_at: crate::ui::popover::DismissGuard,
    branch_operation: bool,
    /// Manual-refresh feedback: the header button spins until this instant
    /// (and while the active tab's data is in flight), so a click is always
    /// acknowledged even when the git read finishes inside one frame.
    refresh_spin_until: Option<Instant>,

    /// One-line feedback (success/failure) with a short TTL.
    status: Option<(String, Instant)>,
    /// `origin` mapped to a commit-permalink base (GitHub/GitLab/Bitbucket),
    /// when the repo has one. `None` hides every commit link.
    remote_web: Option<git::RemoteWeb>,
    /// Opens a changed file's diff in the Review pane (installed by the app).
    on_open_file: Option<OpenFile>,
    /// Opens a file in the Files editor (installed by the app).
    on_open_path: Option<OpenPath>,
    on_start_github_task: Option<StartGithubTask>,
    /// Leaves the Git page entirely (installed by the app).
    on_close: Option<Close>,
}

impl GitPanel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let message = cx.new(|cx| {
            crate::composer::ComposerInput::new(cx)
                .with_placeholder_key("git_panel.commit_message_leave_blank_to_generate")
                // Not `Composer Picker`: the commit box owns Enter (newline)
                // and Cmd/Ctrl+Enter (commit) through the `GitCommitMessage`
                // bindings, so no picker chords are needed here.
                .with_key_context("Composer GitCommitMessage")
                .with_max_lines(6)
        });
        let branch_input = cx.new(|cx| {
            crate::composer::ComposerInput::new(cx)
                .with_placeholder_key("git_panel.branch_name_placeholder")
                .with_key_context("Composer Picker")
                .with_max_lines(1)
                .with_wrap(false)
        });
        let stash_message = cx.new(|cx| {
            crate::composer::ComposerInput::new(cx)
                .with_placeholder_key("git_panel.stash_name_placeholder")
                .with_key_context("Composer Picker")
                .with_max_lines(1)
                .with_wrap(false)
        });
        let history_search = cx.new(|cx| {
            crate::composer::ComposerInput::new(cx)
                .with_placeholder_key("git_panel.history_search_placeholder")
                .with_key_context("Composer Picker")
                .with_max_lines(1)
                .with_wrap(false)
        });
        let issue_search = cx.new(|cx| {
            crate::composer::ComposerInput::new(cx)
                .with_placeholder_key("git_panel.issue_search_placeholder")
                .with_key_context("Composer Picker")
                .with_max_lines(1)
                .with_wrap(false)
        });
        let issue_comment = cx.new(|cx| {
            crate::composer::ComposerInput::new(cx)
                .with_placeholder_key("git_panel.issue_comment_placeholder")
                .with_key_context("Composer Picker")
                .with_max_lines(5)
        });
        let issue_new_title = cx.new(|cx| {
            crate::composer::ComposerInput::new(cx)
                .with_placeholder_key("git_panel.issue_title_placeholder")
                .with_key_context("Composer Picker")
                .with_max_lines(1)
                .with_wrap(false)
        });
        let issue_new_body = cx.new(|cx| {
            crate::composer::ComposerInput::new(cx)
                .with_placeholder_key("git_panel.issue_body_placeholder")
                .with_key_context("Composer Picker")
                .with_max_lines(8)
        });
        let issue_new_hint = cx.new(|cx| {
            crate::composer::ComposerInput::new(cx)
                .with_placeholder_key("git_panel.draft_notes_placeholder")
                .with_key_context("Composer Picker")
                .with_max_lines(3)
        });
        let pr_search = cx.new(|cx| {
            crate::composer::ComposerInput::new(cx)
                .with_placeholder_key("git_panel.pr_search_placeholder")
                .with_key_context("Composer Picker")
                .with_max_lines(1)
                .with_wrap(false)
        });
        let pr_comment = cx.new(|cx| {
            crate::composer::ComposerInput::new(cx)
                .with_placeholder_key("git_panel.pr_comment_placeholder")
                .with_key_context("Composer Picker")
                .with_max_lines(5)
        });
        let pr_new_title = cx.new(|cx| {
            crate::composer::ComposerInput::new(cx)
                .with_placeholder_key("git_panel.pr_title_placeholder")
                .with_key_context("Composer Picker")
                .with_max_lines(1)
                .with_wrap(false)
        });
        let pr_new_body = cx.new(|cx| {
            crate::composer::ComposerInput::new(cx)
                .with_placeholder_key("git_panel.pr_body_placeholder")
                .with_key_context("Composer Picker")
                .with_max_lines(10)
        });
        let pr_new_hint = cx.new(|cx| {
            crate::composer::ComposerInput::new(cx)
                .with_placeholder_key("git_panel.draft_notes_placeholder")
                .with_key_context("Composer Picker")
                .with_max_lines(3)
        });
        let branch_filter = cx.new(|cx| {
            crate::composer::ComposerInput::new(cx)
                .with_placeholder_key("git_panel.search_branches")
                .with_key_context("Composer Picker")
                .with_max_lines(1)
                .with_wrap(false)
        });
        let branch_filter_sub = cx.observe(&branch_filter, |_, _, cx| cx.notify());
        let commit_model_filter = cx.new(|cx| {
            crate::composer::ComposerInput::new(cx)
                .with_placeholder_key("git_panel.search_models")
                .with_key_context("Composer Picker")
                .with_max_lines(1)
                .with_wrap(false)
        });
        let commit_model_filter_sub = cx.observe(&commit_model_filter, |this, filter, cx| {
            let needle = filter.read(cx).text().to_lowercase();
            if needle != this.commit_model_needle {
                // Filtering lands on the first *model*, not on the session
                // row, so typing + Enter does not silently reset the choice.
                let rows = commit_model_rows(&this.models, &needle);
                this.commit_model_needle = needle;
                this.commit_model_highlight = if rows.len() > 1 { 1 } else { 0 };
                cx.notify();
            }
        });
        // The embedded review browser shares the Review pane's rendering, so
        // the Git page's Changes tab is exactly the Review UI.
        let review = cx.new(|cx| {
            let mut pane = SidePane::new(cx);
            pane.set_embedded(true, cx);
            pane
        });
        let review_sub = cx.observe(&review, |_, _, cx| cx.notify());
        Self {
            open: false,
            tab: GitTab::Changes,
            workspace: None,
            remote: None,
            remote_password: None,
            remote_head: None,
            remote_generation: 0,
            remote_upstream: None,
            provider: String::new(),
            model: String::new(),
            context_window: None,
            message,
            commit_model: CommitModelConfig::load(),
            models: Vec::new(),
            commit_model_menu_open: false,
            commit_model_filter,
            _commit_model_filter_sub: commit_model_filter_sub,
            commit_model_needle: String::new(),
            commit_model_highlight: 0,
            commit_model_scroll: ScrollHandle::new(),
            commit_model_dismissed_at: crate::ui::popover::DismissGuard::default(),
            include_unstaged: false,
            generate_attempt: 0,
            last_generated: None,
            pending: None,
            network_step: None,
            generating: false,
            stage_prompt: None,
            pending_confirm: None,
            last_action: None,
            operation_busy: false,
            staged: Vec::new(),
            unstaged: Vec::new(),
            changes_loading: false,
            changes_error: None,
            not_a_repo: false,
            init_busy: false,
            failure: None,
            pending_discard: None,
            git_operation: None,
            conflicts: Vec::new(),
            review,
            history: Vec::new(),
            history_loading: false,
            history_error: None,
            commit_detail: None,
            commit_detail_loading: false,
            commit_github: HashMap::new(),
            selected_commit: None,
            list_focus: cx.focus_handle().tab_stop(true),
            confirm_cancel_focus: cx.focus_handle().tab_stop(true),
            confirm_ok_focus: cx.focus_handle().tab_stop(true),
            confirm_showing: false,
            list_cursor: None,
            list_focused: false,
            list_scroll: ScrollHandle::new(),
            history_filter: git::HistoryFilter::default(),
            history_menu: None,
            history_menu_dismissed: None,
            history_menu_cursor: 0,
            history_menu_scroll: ScrollHandle::new(),
            history_author_focus: cx.focus_handle().tab_stop(true),
            history_path_focus: cx.focus_handle().tab_stop(true),
            history_branches_focus: cx.focus_handle().tab_stop(true),
            file_menu: None,
            graph: Vec::new(),
            graph_loading: false,
            graph_error: None,
            graph_all_refs: false,
            refs: Vec::new(),
            ref_menu: None,
            merge_mode: git_ops::MergeMode::Merge,
            branch_input,
            branch_prompt: None,
            stashes: Vec::new(),
            selected_stash: None,
            stash_diff: None,
            stash_file: None,
            stash_message,
            stash_include_untracked: true,
            gh_installed: false,
            gh_authenticated: false,
            gh_detail: String::new(),
            gh_user: None,
            _review_sub: review_sub,
            gh_probed: false,
            repo_info: None,
            repo_star_busy: false,
            branch_pull: None,
            branch_pull_error: None,
            branch_pull_read: None,
            github_meta_generation: 0,
            github_meta_at: None,
            github_menu: None,
            github_menu_dismissed_at: Default::default(),
            pr_diff: None,
            pr_diff_loading: None,
            pr_diff_open: HashSet::new(),
            doc_folds: Default::default(),
            runs: Vec::new(),
            selected_run: None,
            run_jobs: None,
            run_job: None,
            run_log: None,
            run_fix_busy: false,
            runs_loading: false,
            run_rerunning: None,
            checks_rerunning: false,
            runs_error: None,
            runs_all_branches: false,
            release_draft: false,
            github_new_issues: 0,
            github_new_pulls: 0,
            issues: Vec::new(),
            issues_loading: false,
            issues_error: None,
            issue_filter: gh::IssueFilter::default(),
            issue_search,
            history_search,
            issue_detail: None,
            issue_detail_loading: false,
            issue_request: 0,
            selected_issue: None,
            issue_comment,
            issue_comment_owner: None,
            issue_comment_drafts: HashMap::new(),
            issue_labels: Vec::new(),
            label_menu: None,
            label_menu_dismissed: None,
            issue_busy: false,
            issue_new_open: false,
            issue_new_title,
            issue_new_body,
            issue_new_hint,
            issue_generating: false,
            pulls: Vec::new(),
            pulls_loading: false,
            pulls_error: None,
            pr_filter: gh::PrFilter::default(),
            pr_search,
            pr_detail: None,
            pr_section: None,
            pr_detail_loading: false,
            pr_detail_error: None,
            pr_request: 0,
            selected_pr: None,
            pr_comment,
            pr_comment_owner: None,
            pr_comment_drafts: HashMap::new(),
            pr_busy: false,
            pr_merge_method: gh::MergeMethod::default(),
            pr_delete_branch: false,
            pr_new_open: false,
            pr_new_title,
            pr_new_body,
            pr_new_hint,
            pr_generating: false,
            pr_new_base: None,
            pr_new_draft: false,
            issue_templates: Vec::new(),
            pr_templates: Vec::new(),
            issue_template: None,
            pr_template: None,
            template_menu: None,
            page_width: px(0.),
            github_list_width: px(
                crate::layout::github_list_width().unwrap_or(GITHUB_LIST_DEFAULT_W)
            ),
            github_list_drag: None,
            branch: None,
            ahead_behind: None,
            has_commits: false,
            // Assume a remote until the first read says otherwise, so a
            // repository with one never flashes the Publish action.
            has_remote: true,
            publish_private: true,
            branches: Vec::new(),
            recent_branches: Vec::new(),
            branch_menu_open: false,
            branch_filter,
            _branch_filter_sub: branch_filter_sub,
            menu_dismissed_at: crate::ui::popover::DismissGuard::default(),
            branch_more_open: false,
            branch_more_dismissed_at: crate::ui::popover::DismissGuard::default(),
            branch_operation: false,
            refresh_spin_until: None,
            status: None,
            remote_web: None,
            on_open_file: None,
            on_open_path: None,
            on_start_github_task: None,
            on_close: None,
        }
    }

    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.open = true;
        // Wake the embedded review browser; it loads the diff on demand.
        self.review.update(cx, |pane, cx| pane.show_review(cx));
        self.refresh_all(cx);
        cx.notify();
    }

    pub fn hide(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        // Park the embedded review browser so it stops reloading while the
        // Git page is off screen.
        self.review.update(cx, |pane, cx| pane.close(cx));
        self.branch_menu_open = false;
        self.branch_more_open = false;
        self.commit_model_menu_open = false;
        cx.notify();
    }

    /// Switch to a tab by index (0=Changes, 1=History, 2=Graph, 3=Stashes,
    /// 4=Issues, 5=Pull requests), reloading it. Driven by the ⌘1–⌘6
    /// shortcuts.
    pub fn set_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        let tab = match index {
            1 => GitTab::History,
            2 => GitTab::Graph,
            3 => GitTab::Stashes,
            4 => GitTab::Issues,
            5 => GitTab::Pulls,
            6 => GitTab::Actions,
            _ => GitTab::Changes,
        };
        if self.tab != tab {
            self.tab = tab;
            self.list_cursor = None;
            self.branch_menu_open = false;
            self.branch_more_open = false;
            self.commit_model_menu_open = false;
            self.ref_menu = None;
            self.refresh_all(cx);
        }
        cx.notify();
    }

    /// The GitHub list on screen right now, if the page is open on one. The
    /// app marks it seen when the user arrives on it.
    pub fn github_tab(&self) -> Option<crate::git_activity::Kind> {
        if !self.open {
            return None;
        }
        match self.tab {
            GitTab::Issues => Some(crate::git_activity::Kind::Issues),
            GitTab::Pulls => Some(crate::git_activity::Kind::Pulls),
            _ => None,
        }
    }

    /// The background check's new issue / pull request counts.
    pub fn set_github_new(&mut self, issues: usize, pulls: usize, cx: &mut Context<Self>) {
        if (self.github_new_issues, self.github_new_pulls) != (issues, pulls) {
            self.github_new_issues = issues;
            self.github_new_pulls = pulls;
            cx.notify();
        }
    }

    /// Changed files in the working tree: a path staged *and* edited again
    /// is one file, not two.
    fn changed_file_count(&self) -> usize {
        let mut paths: std::collections::HashSet<&str> =
            self.staged.iter().map(|row| row.path.as_str()).collect();
        paths.extend(self.unstaged.iter().map(|row| row.path.as_str()));
        paths.len()
    }

    /// Seed History/Graph from a host read, for tests that never reach one.
    #[cfg(test)]
    pub(crate) fn set_remote_history(
        &mut self,
        commits: Vec<git::CommitEntry>,
        graph: Vec<git::GraphRow>,
    ) {
        self.history = commits;
        self.graph = graph;
        self.history_loading = false;
        self.graph_loading = false;
        self.history_error = None;
        self.graph_error = None;
    }

    /// Seed the host source from a read, for tests that never reach a host.
    #[cfg(test)]
    pub(crate) fn set_remote_snapshot(
        &mut self,
        branch: Option<String>,
        head: Option<String>,
        upstream: Option<String>,
        unstaged: Vec<git::StatusRow>,
        cx: &mut Context<Self>,
    ) {
        self.branch = branch;
        self.remote_head = head;
        self.remote_upstream = upstream;
        // Split as the host read does: a row can be staged, unstaged or both.
        self.staged = unstaged.iter().filter(|row| row.staged()).cloned().collect();
        self.unstaged = unstaged.into_iter().filter(|row| row.unstaged()).collect();
        self.not_a_repo = false;
        self.install_review_actions(cx);
        self.install_review_section_actions(cx);
        cx.notify();
    }

    /// The generation a host read started now would carry.
    #[cfg(test)]
    pub(crate) fn remote_generation(&self) -> u64 {
        self.remote_generation
    }

    /// Whether a host reply from `host`, started at `generation`, would land.
    #[cfg(test)]
    pub(crate) fn accepts_remote_reply(
        &self,
        host: &crate::remote_hosts::RemoteHost,
        generation: u64,
    ) -> bool {
        self.remote_reply_current(host, generation)
    }

    /// Whether the failure banner shows what `set_failure(raw)` would.
    #[cfg(test)]
    pub(crate) fn shows_failure(&self, raw: &str) -> bool {
        let expected = ActionError::from_raw(raw);
        self.failure
            .as_ref()
            .is_some_and(|failure| failure.title == expected.title && failure.detail == expected.detail)
    }

    /// The commit bar's Commit, as the button or Cmd/Ctrl+Enter runs it.
    #[cfg(test)]
    pub(crate) fn commit_for_test(&mut self, cx: &mut Context<Self>) {
        self.on_commit(GitAction::Commit, cx);
    }

    /// The Generate button's action.
    #[cfg(test)]
    pub(crate) fn generate_for_test(&mut self, cx: &mut Context<Self>) {
        self.generate(cx);
    }

    /// The active tab's shortcut index (`0` = Changes … `5` = Pull requests).
    /// Tests use it to assert which tab a chip or shortcut lands on.
    #[cfg(test)]
    pub(crate) fn active_tab_index(&self) -> usize {
        match self.tab {
            GitTab::Changes => 0,
            GitTab::History => 1,
            GitTab::Graph => 2,
            GitTab::Stashes => 3,
            GitTab::Issues => 4,
            GitTab::Pulls => 5,
            GitTab::Actions => 6,
        }
    }

    /// Reload the page when the workspace changes under it (file edit, stage,
    /// commit, checkout). A no-op while the page is closed.
    ///
    /// Only status + branch are re-read: `refresh_all` grows the History/Graph
    /// page window, and this fires on every debounced tree change, so growing
    /// here would inflate pagination during a run. Those tabs still refresh on
    /// open, on their own actions, and via the panel's refresh button.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.refresh_status(cx);
            self.refresh_branch(cx);
            cx.notify();
        }
    }

    /// Keep the panel's workspace and agent in sync with the app.
    pub fn set_context(
        &mut self,
        workspace: Option<PathBuf>,
        provider: String,
        model: String,
        context_window: Option<u64>,
        models: Vec<ModelEntry>,
        cx: &mut Context<Self>,
    ) {
        if workspace != self.workspace {
            self.workspace = workspace;
            self.not_a_repo = false;
            self.init_busy = false;
            self.commit_model_menu_open = false;
            // The embedded review browser follows the workspace too, so its
            // diff reloads for the new repository.
            let review_workspace = self.workspace.clone();
            self.review
                .update(cx, |pane, cx| pane.set_workspace(review_workspace, cx));
            self.staged.clear();
            self.unstaged.clear();
            // The old tree's per-section actions must not linger on the new
            // one.
            self.review
                .update(cx, |pane, cx| pane.set_section_actions(None, cx));
            self.history.clear();
            self.graph.clear();
            self.remote_web = None;
            self.status = None;
            self.selected_commit = None;
            self.commit_detail = None;
            self.commit_github.clear();
            self.history_filter = git::HistoryFilter::default();
            self.history_menu = None;
            self.history_menu_dismissed = None;
            self.file_menu = None;
            self.issues.clear();
            self.selected_issue = None;
            self.issue_detail = None;
            self.issue_detail_loading = false;
            self.issue_comment_owner = None;
            self.issue_comment_drafts.clear();
            self.issue_comment.update(cx, |input, cx| input.clear(cx));
            self.label_menu = None;
            self.issue_new_open = false;
            self.issue_generating = false;
            self.issue_filter = gh::IssueFilter::default();
            self.pulls.clear();
            self.selected_pr = None;
            self.pr_detail = None;
            self.pr_detail_loading = false;
            self.pr_detail_error = None;
            self.pr_comment_owner = None;
            self.pr_comment_drafts.clear();
            self.pr_comment.update(cx, |input, cx| input.clear(cx));
            self.pr_new_open = false;
            self.pr_generating = false;
            self.pr_filter = gh::PrFilter::default();
            self.issue_templates.clear();
            self.pr_templates.clear();
            self.issue_template = None;
            self.pr_template = None;
            self.template_menu = None;
            self.gh_probed = false;
            self.repo_info = None;
            self.reset_branch_pull();
            self.github_menu = None;
            self.pr_diff = None;
            self.pr_diff_open.clear();
            self.runs.clear();
            self.runs_error = None;
            self.stashes.clear();
            self.selected_stash = None;
            self.stash_diff = None;
            self.stash_file = None;
            if self.open {
                self.refresh_all(cx);
            }
        }
        self.provider = provider;
        self.model = model;
        self.context_window = context_window;
        self.models = models;
    }

    /// Install the callback that opens a changed file's diff in Review.
    pub fn set_open_file(&mut self, open: OpenFile) {
        self.on_open_file = Some(open);
    }

    /// Install the callback that opens a workspace file in the Files editor.
    pub fn set_open_path(&mut self, open: OpenPath) {
        self.on_open_path = Some(open);
    }

    /// Install the callback for starting a task from a GitHub detail.
    pub fn set_start_github_task(&mut self, start: StartGithubTask) {
        self.on_start_github_task = Some(start);
    }

    /// Queue a new task after the panel's event handler releases its borrow.
    /// `review` selects a PR review rather than an issue fix.
    fn start_github_task(
        &mut self,
        url: &str,
        review: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(start) = self.on_start_github_task.clone() else {
            return;
        };
        let Some(workspace) = self.workspace.clone() else {
            self.set_status(tr!("git_panel.status_no_workspace"));
            cx.notify();
            return;
        };
        let url = url.trim();
        if !url.starts_with("https://") || url.chars().any(char::is_whitespace) {
            self.set_status("The GitHub item has no valid URL. Refresh and try again.");
            cx.notify();
            return;
        }
        let prompt = if review {
            format!("Review this pull request: {url}")
        } else {
            format!("Fix this issue: {url}")
        };
        window.defer(cx, move |window, cx| start(workspace, prompt, window, cx));
    }

    /// Keep the embedded review browser's session id and turn number current.
    /// The Git page does not render Last Turn; the pane stores the pair
    /// without reloading its diff.
    pub fn set_review_turn_context(
        &mut self,
        session: Option<String>,
        latest_turn: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.review.update(cx, |pane, cx| {
            pane.set_turn_context(session, latest_turn, cx)
        });
    }

    /// Feed the embedded review browser the width of the surface hosting it,
    /// so its responsive toolbar and changed-files tree match the page.
    pub fn set_review_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        if self.page_width != width {
            self.page_width = width;
            cx.notify();
        }
        // Beside the Changes column the diff card gets what the column and
        // the gutters leave, and shows one file at a time (the column picks
        // it); stacked, it is the continuous diff again.
        let column = if self.tab == GitTab::Changes {
            self.tab.column_width(width)
        } else {
            None
        };
        let review_width = column.map_or(width, |w| width - w - px(CARD_GUTTERS));
        self.review.update(cx, |pane, cx| {
            pane.set_available_width(review_width, cx);
            pane.set_single_file(column.is_some(), cx);
        });
    }

    /// Apply a stored GitHub list width. This is the user's preference, so it is
    /// clamped only to the draggable range — never to the detail reserve, which
    /// belongs to the displayed width alone.
    pub fn set_github_list_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        let width = width.clamp(px(GITHUB_LIST_MIN_W), px(GITHUB_LIST_MAX_W));
        if self.github_list_width != width {
            self.github_list_width = width;
            cx.notify();
        }
    }

    /// Mark the embedded review browser stale so its diff reloads on the next
    /// paint. Skipped while the Git page is closed, so a settled run does not
    /// read a diff nobody is looking at.
    pub fn mark_review_stale(&mut self, cx: &mut Context<Self>) {
        if self.open {
            self.review
                .update(cx, |pane, cx| pane.mark_review_stale(cx));
        }
    }

    /// Rebuild the per-file action rows the embedded review shows beside each
    /// changed file (stage / unstage / discard), reflecting the latest status.
    /// Called whenever `git status` lands so the rows never go stale.
    fn install_review_actions(&mut self, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        let staged: HashSet<String> = self.staged.iter().map(|row| row.path.clone()).collect();
        let unstaged: HashSet<String> = self.unstaged.iter().map(|row| row.path.clone()).collect();
        let actions: FileActions = std::rc::Rc::new(move |file, theme| {
            let path = file.path.clone();
            let is_staged = staged.contains(path.as_str());
            let is_unstaged = unstaged.contains(path.as_str());
            if !is_staged && !is_unstaged {
                return None;
            }
            let actions = div()
                .flex()
                .flex_none()
                .items_center()
                .gap(DynamicSpacing::Base02.px(&theme));
            let mut row = follow_group(actions, "review-file-header", Follow::Reveal);
            if is_unstaged {
                let stage_path = path.clone();
                let weak_stage = weak.clone();
                row = row.child(review_action_icon(
                    format!("review-stage-{path}"),
                    "icons/plus.svg",
                    "git_panel.tip_stage",
                    theme,
                    move |_, _, cx| {
                        let _ =
                            weak_stage.update(cx, |panel, cx| panel.stage(stage_path.clone(), cx));
                    },
                ));
            }
            if is_staged {
                let unstage_path = path.clone();
                let weak_unstage = weak.clone();
                row = row.child(review_action_icon(
                    format!("review-unstage-{path}"),
                    "icons/minus.svg",
                    "git_panel.tip_unstage",
                    theme,
                    move |_, _, cx| {
                        let _ = weak_unstage
                            .update(cx, |panel, cx| panel.unstage(unstage_path.clone(), cx));
                    },
                ));
            }
            if is_unstaged {
                let discard_path = path.clone();
                let weak_discard = weak.clone();
                row = row.child(review_action_icon(
                    format!("review-discard-{path}"),
                    "icons/trash.svg",
                    "git_panel.tip_discard",
                    theme,
                    move |_, _, cx| {
                        let _ = weak_discard.update(cx, |panel, cx| {
                            panel.pending_confirm =
                                Some(PendingConfirm::DiscardPath(discard_path.clone()));
                            cx.notify();
                        });
                    },
                ));
            }
            Some(row.into_any_element())
        });
        self.review
            .update(cx, |pane, cx| pane.set_file_actions(actions, cx));
    }

    /// Install the per-section bulk actions the embedded review attaches to
    /// its grouped strips: Stage all plus the whole-tree discard on the
    /// Changes section, and Unstage all on the Staged section. Rebuilt
    /// alongside the per-file rows so each strip's buttons always match the
    /// latest status, and cleared on a clean tree.
    fn install_review_section_actions(&mut self, cx: &mut Context<Self>) {
        if self.staged.is_empty() && self.unstaged.is_empty() {
            self.review
                .update(cx, |pane, cx| pane.set_section_actions(None, cx));
            return;
        }
        let weak = cx.entity().downgrade();
        let has_staged = !self.staged.is_empty();
        let has_unstaged = !self.unstaged.is_empty();
        // The strips carry the localized label the parser was fed, so the host
        // matches on the same strings to route each section its own action.
        let staged_label = tr!("git_panel.section_staged");
        let changes_label = tr!("git_panel.section_changes");
        let actions: SectionActions = std::rc::Rc::new(move |label, sticky, theme| {
            let id = |slug: &str| {
                gpui::ElementId::Name(
                    format!(
                        "review-section-{slug}-{}",
                        if sticky { "sticky" } else { "row" }
                    )
                    .into(),
                )
            };
            if label == changes_label.as_str() {
                let mut row = div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(DynamicSpacing::Base04.px(&theme));
                if has_unstaged {
                    let weak = weak.clone();
                    row = row.child(review_toolbar_button(
                        id("stage-all"),
                        "icons/plus.svg",
                        tr!("git_panel.stage_all"),
                        theme.text_secondary,
                        theme,
                        move |_, _, cx| {
                            let _ = weak.update(cx, |panel, cx| panel.stage_all(cx));
                        },
                    ));
                }
                // Discard every unstaged change behind a confirmation; the
                // Staged section is a deliberate state and stays untouched.
                if has_unstaged {
                    let weak = weak.clone();
                    row = row.child(review_toolbar_button(
                        id("discard-all"),
                        "icons/trash.svg",
                        tr!("git_panel.discard_all"),
                        theme.error,
                        theme,
                        move |_, _, cx| {
                            let _ = weak.update(cx, |panel, cx| {
                                panel.pending_confirm = Some(PendingConfirm::DiscardAll);
                                cx.notify();
                            });
                        },
                    ));
                }
                return (has_unstaged || !has_staged).then(|| row.into_any_element());
            }
            if has_staged && label == staged_label.as_str() {
                let weak = weak.clone();
                return Some(review_toolbar_button(
                    id("unstage-all"),
                    "icons/minus.svg",
                    tr!("git_panel.unstage_all"),
                    theme.text_secondary,
                    theme,
                    move |_, _, cx| {
                        let _ = weak.update(cx, |panel, cx| panel.unstage_all(cx));
                    },
                ));
            }
            None
        });
        self.review
            .update(cx, |pane, cx| pane.set_section_actions(Some(actions), cx));
    }

    /// Install the callback that leaves the Git page (Back button).
    pub fn set_on_close(&mut self, close: Close) {
        self.on_close = Some(close);
    }

    fn cwd(&self) -> Option<PathBuf> {
        // A remote page has no local folder: every local command here would
        // read or write the wrong machine.
        if self.remote.is_some() {
            return None;
        }
        self.workspace
            .clone()
            .or_else(|| std::env::current_dir().ok())
    }

    /// The folder the page names, whichever machine it is on.
    pub fn folder_label(&self) -> String {
        match &self.remote {
            Some(host) => host.dir.clone(),
            None => self
                .cwd()
                .map(|cwd| cwd.display().to_string())
                .unwrap_or_default(),
        }
    }

    /// Point the page at a host, or back at this Mac. The embedded Review
    /// browser follows, so its diff comes from the same machine.
    pub fn set_remote(
        &mut self,
        remote: Option<crate::remote_hosts::RemoteHost>,
        password: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if remote == self.remote && password == self.remote_password {
            return;
        }
        self.remote_password = password;
        self.remote = remote.clone();
        self.remote_generation = self.remote_generation.wrapping_add(1);
        // A host change invalidates everything the old machine reported.
        self.remote_head = None;
        self.remote_upstream = None;
        self.staged.clear();
        self.unstaged.clear();
        self.history.clear();
        self.graph.clear();
        self.stashes.clear();
        self.branches.clear();
        self.refs.clear();
        self.branch = None;
        self.ahead_behind = None;
        self.remote_web = None;
        self.repo_info = None;
        self.reset_branch_pull();
        self.status = None;
        self.selected_commit = None;
        self.commit_detail = None;
        self.history_menu = None;
        self.history_menu_dismissed = None;
        self.not_a_repo = false;
        self.changes_error = None;
        self.failure = None;
        self.review_workspace(remote, cx);
        if self.open {
            self.refresh_all(cx);
        }
        cx.notify();
    }

    /// Whether a host read started at `generation` for `host` may still land:
    /// the page must describe the same host account *and* folder, and no
    /// target change may have happened in between.
    fn remote_reply_current(
        &self,
        host: &crate::remote_hosts::RemoteHost,
        generation: u64,
    ) -> bool {
        self.remote_generation == generation && self.remote.as_ref() == Some(host)
    }

    /// Hand the embedded review browser the same target the page describes.
    fn review_workspace(
        &mut self,
        remote: Option<crate::remote_hosts::RemoteHost>,
        cx: &mut Context<Self>,
    ) {
        let workspace = remote.is_none().then(|| self.workspace.clone()).flatten();
        self.review
            .update(cx, |pane, cx| pane.set_review_target(workspace, remote, cx));
    }

    // ── data loading ───────────────────────────────────────────────────

    fn refresh_all(&mut self, cx: &mut Context<Self>) {
        self.refresh_status(cx);
        self.refresh_branch(cx);
        self.refresh_gh(cx);
        self.refresh_templates(cx);
        match self.tab {
            GitTab::History => self.refresh_history(cx),
            GitTab::Graph => self.refresh_graph(cx),
            GitTab::Issues => self.refresh_issues(cx),
            GitTab::Pulls => self.refresh_pulls(cx),
            GitTab::Actions => self.refresh_runs(cx),
            // Stashes ride along with the branch refresh above.
            GitTab::Changes | GitTab::Stashes => {}
        }
    }

    /// Refresh from the header button: same reload, plus a short minimum spin
    /// so the click is visibly acknowledged even when the read is instant.
    fn refresh_from_button(&mut self, cx: &mut Context<Self>) {
        // The manual refresh re-probes `gh` (auth may have changed since).
        self.gh_probed = false;
        self.refresh_all(cx);
        self.hold_refresh_arrow(cx);
    }

    /// Keep the refresh arrow turning for a moment after a click, so a read
    /// that returns at once still shows it was asked for.
    fn hold_refresh_arrow(&mut self, cx: &mut Context<Self>) {
        self.refresh_spin_until = Some(Instant::now() + REFRESH_FEEDBACK);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REFRESH_FEEDBACK).await;
            let _ = this.update(cx, |panel, cx| {
                // A second click extends the floor; only the last timer clears.
                if panel
                    .refresh_spin_until
                    .is_some_and(|until| Instant::now() >= until)
                {
                    panel.refresh_spin_until = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Whether the active tab's data is in flight.
    fn tab_loading(&self) -> bool {
        match self.tab {
            GitTab::Changes => self.changes_loading,
            GitTab::History => self.history_loading,
            GitTab::Graph => self.graph_loading,
            GitTab::Issues => self.issues_loading,
            GitTab::Pulls => self.pulls_loading,
            GitTab::Actions => self.runs_loading,
            GitTab::Stashes => false,
        }
    }

    /// Whether the top bar shows its own spinner. Never for a read the visible
    /// Refresh button already reports: one wait gets one indicator.
    fn header_spinner(&self) -> bool {
        // The button is there only where the page is wide enough for it.
        let refresh_shown = self.tab == GitTab::Actions && self.github_title_actions();
        self.network_step.is_some() || (self.tab_loading() && !refresh_shown)
    }

    fn refresh_status(&mut self, cx: &mut Context<Self>) {
        if let Some(host) = self.remote.clone() {
            self.refresh_status_remote(host, cx);
            return;
        }
        let Some(cwd) = self.cwd() else {
            return;
        };
        self.changes_loading = true;
        self.changes_error = None;
        // The embedded review browser owns the diff read; marking it stale
        // here reloads it in step with `git status`. Only the Changes tab
        // mounts it, so the reload waits for a tab that shows it.
        if self.tab == GitTab::Changes {
            self.review
                .update(cx, |pane, cx| pane.mark_review_stale(cx));
        }
        self.spawn_data(
            cx,
            move || {
                if !git::is_repo(&cwd) {
                    return Ok(None);
                }
                let rows = git::status_rows(&cwd)?;
                let operation = git_ops::operation_state(&cwd);
                let conflicts = match operation {
                    Some(_) => git_ops::conflicted_files(&cwd),
                    None => Vec::new(),
                };
                Ok(Some((rows, operation, conflicts)))
            },
            |panel, result, cx| {
                panel.changes_loading = false;
                panel.not_a_repo = matches!(result, Ok(None));
                match result {
                    Ok(None) => {
                        panel.staged.clear();
                        panel.unstaged.clear();
                        panel.git_operation = None;
                        panel.conflicts.clear();
                    }
                    Ok(Some((rows, operation, conflicts))) => {
                        let staged: Vec<StatusRow> =
                            rows.iter().filter(|row| row.staged()).cloned().collect();
                        let unstaged: Vec<StatusRow> =
                            rows.iter().filter(|row| row.unstaged()).cloned().collect();
                        // Only a changed change set retires the generated message:
                        // the watcher refreshes on every save, and a regeneration
                        // for the same diff must still see the rejected attempt.
                        if staged != panel.staged || unstaged != panel.unstaged {
                            panel.generate_attempt = 0;
                            panel.last_generated = None;
                        }
                        panel.staged = staged;
                        panel.unstaged = unstaged;
                        panel.git_operation = operation;
                        panel.conflicts = conflicts;
                        panel.install_review_actions(cx);
                        panel.install_review_section_actions(cx);
                    }
                    Err(err) => {
                        panel.changes_error = Some(err);
                        panel.git_operation = None;
                        panel.conflicts.clear();
                    }
                }
                cx.notify();
            },
        );
    }

    /// The host checkout's changed paths, with git's own per-file stats.
    fn refresh_status_remote(
        &mut self,
        host: crate::remote_hosts::RemoteHost,
        cx: &mut Context<Self>,
    ) {
        self.changes_loading = true;
        self.changes_error = None;
        if self.tab == GitTab::Changes {
            self.review
                .update(cx, |pane, cx| pane.mark_review_stale(cx));
        }
        // Tests build the page without a host.
        if cfg!(test) {
            return;
        }
        let password = self.remote_password.clone();
        let generation = self.remote_generation;
        cx.spawn(async move |this, cx| {
            let host_for_read = host.clone();
            let secret = password.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::remote_hosts::git_changes(&host_for_read, secret.as_deref())
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                // A late read for another host must never land here.
                if !panel.remote_reply_current(&host, generation) {
                    return;
                }
                panel.changes_loading = false;
                match result {
                    Ok(changes) => {
                        let rows: Vec<StatusRow> =
                            changes.iter().map(|change| change.status_row()).collect();
                        let staged: Vec<StatusRow> =
                            rows.iter().filter(|row| row.staged()).cloned().collect();
                        let unstaged: Vec<StatusRow> =
                            rows.iter().filter(|row| row.unstaged()).cloned().collect();
                        if staged != panel.staged || unstaged != panel.unstaged {
                            panel.generate_attempt = 0;
                            panel.last_generated = None;
                        }
                        panel.staged = staged;
                        panel.unstaged = unstaged;
                        panel.not_a_repo = false;
                        panel.git_operation = None;
                        panel.conflicts.clear();
                        panel.install_review_actions(cx);
                        panel.install_review_section_actions(cx);
                    }
                    Err(failure) => {
                        panel.changes_error = Some(match failure {
                            crate::remote_hosts::ProbeFailure::NeedsPassword { .. }
                            | crate::remote_hosts::ProbeFailure::WrongPassword => {
                                tr!("remote_sessions.needs_login")
                            }
                            other => crate::app::remote_providers_ui::failure_text(other, &host),
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The host checkout's branch, upstream and branch list.
    fn refresh_branch_remote(
        &mut self,
        host: crate::remote_hosts::RemoteHost,
        cx: &mut Context<Self>,
    ) {
        if cfg!(test) {
            return;
        }
        let password = self.remote_password.clone();
        let generation = self.remote_generation;
        cx.spawn(async move |this, cx| {
            let host_for_read = host.clone();
            let secret = password.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    let status = crate::remote_hosts::git_status(&host_for_read, secret.as_deref());
                    let branches =
                        crate::remote_hosts::list_branches(&host_for_read, secret.as_deref());
                    let stashes =
                        crate::remote_hosts::list_stashes(&host_for_read, secret.as_deref());
                    (status, branches, stashes)
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                if !panel.remote_reply_current(&host, generation) {
                    return;
                }
                let (status, branches, stashes) = result;
                panel.stashes = stashes.unwrap_or_default();
                panel.sync_stash_selection(cx);
                panel.remote_head = None;
                panel.remote_upstream = None;
                if let Ok(crate::remote_hosts::RemoteGit::Repository(repo)) = status {
                    panel.remote_head = repo.head_sha.clone();
                    panel.remote_upstream = repo.upstream.clone();
                    let snapshot = crate::remote_hosts::RemoteBranch::from_status(
                        &repo,
                        branches.unwrap_or_default(),
                    );
                    panel.branch = snapshot.branch;
                    panel.ahead_behind = snapshot
                        .ahead_behind
                        .map(|(ahead, behind)| (ahead as usize, behind as usize));
                    panel.branches = snapshot.branches;
                    panel.has_commits = snapshot.has_commits;
                    panel.has_remote = snapshot.has_remote;
                    panel.not_a_repo = false;
                } else if matches!(status, Ok(crate::remote_hosts::RemoteGit::NotARepository)) {
                    panel.not_a_repo = true;
                    panel.staged.clear();
                    panel.unstaged.clear();
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_branch(&mut self, cx: &mut Context<Self>) {
        if let Some(host) = self.remote.clone() {
            self.refresh_branch_remote(host, cx);
            return;
        }
        let Some(cwd) = self.cwd() else {
            return;
        };
        let target = cwd.clone();
        self.spawn_data(
            cx,
            move || {
                Ok((
                    git::current_branch(&cwd),
                    git::ahead_behind(&cwd),
                    git::list_branch_entries(&cwd).unwrap_or_default(),
                    git::recent_branches(&cwd),
                    git::has_commits(&cwd),
                    git::remote_web(&cwd),
                    git_ops::list_refs(&cwd),
                    git_ops::list_stashes(&cwd),
                    !git_ops::list_remotes(&cwd).is_empty(),
                ))
            },
            move |panel, result, cx| {
                // The page moved to another repository while this one was read.
                if panel.cwd().as_ref() != Some(&target) {
                    return;
                }
                if let Ok((
                    branch,
                    ahead_behind,
                    branches,
                    recent_branches,
                    has_commits,
                    remote_web,
                    refs,
                    stashes,
                    has_remote,
                )) = result
                {
                    panel.has_remote = has_remote;
                    panel.set_checked_out(branch);
                    panel.ahead_behind = ahead_behind;
                    panel.branches = branches;
                    panel.recent_branches = recent_branches;
                    panel.has_commits = has_commits;
                    panel.remote_web = remote_web;
                    panel.refs = refs;
                    panel.stashes = stashes;
                    panel.sync_stash_selection(cx);
                    panel.refresh_github_meta(false, cx);
                }
                cx.notify();
            },
        );
    }

    /// Probe the `gh` CLI (availability + sign-in) for the Issues and Pull
    /// requests tabs. Two quick subprocesses, run off-thread; never blocks a
    /// frame.
    fn refresh_gh(&mut self, cx: &mut Context<Self>) {
        if self.gh_probed {
            return;
        }
        let Some(cwd) = self.cwd() else {
            return;
        };
        self.spawn_data(
            cx,
            move || {
                let status = gh::status(&cwd);
                // The account chip needs the login + avatar; only ask `gh api`
                // once auth status says there is a signed-in host.
                let user = status
                    .authenticated
                    .then(|| gh::current_user(&cwd).ok())
                    .flatten();
                Ok((status, user))
            },
            |panel, result, cx| {
                if let Ok((status, user)) = result {
                    panel.gh_installed = status.installed;
                    panel.gh_authenticated = status.authenticated;
                    panel.gh_detail = status.detail;
                    panel.gh_user = user;
                }
                panel.gh_probed = true;
                // A fresh probe (first open, or the refresh button) re-reads
                // the repository summary and the branch's pull request.
                panel.refresh_github_meta(true, cx);
                cx.notify();
            },
        );
    }

    // ── repository summary + the branch's pull request ─────────────────

    /// Read the repository summary and the checked-out branch's pull request
    /// through `gh`. Skipped while signed out or without a remote; otherwise
    /// throttled to [`GITHUB_META_TTL`] per branch unless `force`.
    fn refresh_github_meta(&mut self, force: bool, cx: &mut Context<Self>) {
        if !self.gh_authenticated || !self.has_remote {
            self.repo_info = None;
            self.branch_pull = None;
            self.branch_pull_error = None;
            return;
        }
        let fresh = self
            .github_meta_at
            .as_ref()
            .is_some_and(|(at, branch)| at.elapsed() < GITHUB_META_TTL && *branch == self.branch);
        if fresh && !force {
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        self.github_meta_at = Some((Instant::now(), self.branch.clone()));
        self.github_meta_generation = self.github_meta_generation.wrapping_add(1);
        let generation = self.github_meta_generation;
        let need_repo = force || self.repo_info.is_none();
        self.spawn_data(
            cx,
            move || {
                let repo = need_repo.then(|| gh::repo_info(&cwd).ok()).flatten();
                Ok((repo, gh::pull_for_branch(&cwd)))
            },
            move |panel, result, cx| {
                if panel.github_meta_generation != generation {
                    return;
                }
                if let Ok((repo, pull)) = result {
                    if need_repo {
                        panel.repo_info = repo;
                    }
                    (panel.branch_pull, panel.branch_pull_error) = match pull {
                        Ok(pull) => (Some(pull), None),
                        Err(error) => (None, Some(error)),
                    };
                }
                cx.notify();
            },
        );
    }

    /// Star or unstar the repository with the user's own `gh` account.
    fn toggle_repo_star(&mut self, cx: &mut Context<Self>) {
        if self.repo_star_busy {
            return;
        }
        let Some(repo) = self.repo_info.as_ref() else {
            return;
        };
        let Some((owner, name)) = repo.slug() else {
            return;
        };
        let target = !repo.starred;
        self.repo_star_busy = true;
        cx.notify();
        self.spawn_data(
            cx,
            move || gh::set_repo_starred(&owner, &name, target).map(|()| target),
            |panel, result, cx| {
                panel.repo_star_busy = false;
                match result {
                    Ok(starred) => {
                        if let Some(repo) = panel.repo_info.as_mut() {
                            repo.starred = starred;
                            repo.stars = if starred {
                                repo.stars + 1
                            } else {
                                repo.stars.saturating_sub(1)
                            };
                        }
                    }
                    Err(err) => panel.set_failure(err),
                }
                cx.notify();
            },
        );
    }

    /// Show the Pull requests tab, as clicking its tab does.
    fn show_pulls_tab(&mut self, cx: &mut Context<Self>) {
        if self.tab != GitTab::Pulls {
            self.tab = GitTab::Pulls;
            self.refresh_all(cx);
        }
    }

    /// Open the branch's pull request in the Pull requests tab.
    pub(crate) fn open_branch_pull(&mut self, number: u64, cx: &mut Context<Self>) {
        self.show_pulls_tab(cx);
        self.open_pull(number, cx);
        cx.notify();
    }

    /// Start a pull request for the checked-out branch.
    pub(crate) fn create_branch_pull(&mut self, cx: &mut Context<Self>) {
        self.show_pulls_tab(cx);
        self.open_pull_new(cx);
        cx.notify();
    }

    // ── pull request quick actions ─────────────────────────────────────

    fn set_pull_ready(&mut self, ready: bool, cx: &mut Context<Self>) {
        let Some(number) = self.pr_detail.as_ref().map(|pull| pull.number) else {
            return;
        };
        let Some(cwd) = self.cwd() else { return };
        self.github_meta_at = None;
        self.run_pr_op(move || gh::set_pull_ready(&cwd, number, ready), cx);
    }

    fn toggle_auto_merge(&mut self, cx: &mut Context<Self>) {
        let Some(pull) = self.pr_detail.as_ref() else {
            return;
        };
        let number = pull.number;
        let method = pull.auto_merge.is_none().then_some(self.pr_merge_method);
        let Some(cwd) = self.cwd() else { return };
        self.run_pr_op(move || gh::set_auto_merge(&cwd, number, method), cx);
    }

    fn update_pull_branch(&mut self, cx: &mut Context<Self>) {
        let Some(number) = self.pr_detail.as_ref().map(|pull| pull.number) else {
            return;
        };
        let Some(cwd) = self.cwd() else { return };
        self.run_pr_op(move || gh::update_pull_branch(&cwd, number), cx);
    }

    // ── CI: re-run and fix with the agent ──────────────────────────────

    /// Re-run the failed jobs of every failed GitHub Actions run on the
    /// open pull request.
    fn rerun_failed_checks(&mut self, cx: &mut Context<Self>) {
        let Some(pull) = self.pr_detail.as_ref() else {
            return;
        };
        let mut runs: Vec<u64> = failed_actions(pull)
            .into_iter()
            .map(|(_, run, _)| run)
            .collect();
        runs.sort_unstable();
        runs.dedup();
        if runs.is_empty() {
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        self.run_pr_op(
            move || {
                for run in &runs {
                    gh::rerun_failed(&cwd, *run)?;
                }
                Ok(tr!("git_panel.checks_rerun_started"))
            },
            cx,
        );
        self.checks_rerunning = true;
    }

    /// Start an agent task that fixes the failing checks, seeded with the
    /// failed jobs' logs. Only offered while the pull request's branch is
    /// checked out, so the agent edits the right branch.
    fn fix_checks_with_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pull) = self.pr_detail.as_ref() else {
            return;
        };
        let Some(start) = self.on_start_github_task.clone() else {
            return;
        };
        let Some(workspace) = self.workspace.clone() else {
            self.set_status(tr!("git_panel.status_no_workspace"));
            cx.notify();
            return;
        };
        let mut jobs = failed_actions(pull);
        jobs.truncate(MAX_FIX_LOGS);
        let others: Vec<String> = pull
            .checks
            .iter()
            .filter(|check| check.bucket_kind() == gh::CheckBucket::Failed)
            .filter(|check| gh::actions_ids(check.link()).is_none())
            .map(|check| check.label().to_string())
            .collect();
        let url = pull.url.clone();
        let head = pull.head_ref.clone();
        let cwd = workspace.clone();
        self.pr_busy = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let logs = cx
                .background_executor()
                .spawn(async move {
                    jobs.into_iter()
                        .map(|(name, run, job)| {
                            let log = gh::failed_log(&cwd, run, job, FIX_LOG_BYTES)
                                .unwrap_or_else(|err| err);
                            (name, log)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let prompt = fix_checks_prompt(&url, &head, &logs, &others);
            Self::update_in_origin(this, cx, |panel, window, cx| {
                panel.pr_busy = false;
                cx.notify();
                // Deferred: starting a task updates the app, which owns
                // this panel.
                window.defer(cx, move |window, cx| start(workspace, prompt, window, cx));
            });
        })
        .detach();
    }

    // WeakEntity::update_in looks up the panel's current window, which may
    // be absent if the user switched pages while the GitHub job ran.
    fn update_in_origin(
        this: gpui::WeakEntity<Self>,
        cx: &mut gpui::AsyncWindowContext,
        update: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>),
    ) {
        let _ = cx.update(|window, cx| {
            let _ = this.update(cx, |panel, cx| update(panel, window, cx));
        });
    }

    // ── GitHub dropdowns: Agent menus and "for me" filters ─────────────

    fn toggle_github_menu(&mut self, menu: GithubMenu, cx: &mut Context<Self>) {
        // The outside-click dismiss runs on mouse-down for the same press, so
        // a click inside its wake-up window is the close, not a reopen.
        if !self.github_menu_dismissed_at.swallows() {
            self.github_menu = if self.github_menu == Some(menu) {
                None
            } else {
                Some(menu)
            };
        }
        cx.notify();
    }

    /// The floating list a GitHub dropdown opens under its chip.
    fn github_menu_popup(
        &self,
        menu: GithubMenu,
        rows: Vec<AnyElement>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.github_menu != Some(menu) {
            return None;
        }
        let list = popover_list(div().id("git-github-menu"), &theme)
            .w(px(ACTION_MENU_W))
            .dismiss_on_outside(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.github_menu = None;
                this.github_menu_dismissed_at.arm();
                cx.notify();
            }))
            .children(rows);
        Some(dropdown_below(
            DropdownAlign::Start,
            px(6.),
            list,
            "anchored_popover-in-github",
            &theme,
        ))
    }

    /// The **Agent ▾** chip on an issue or a pull request: every way to hand
    /// it to the agent, in one menu instead of a row of buttons.
    fn agent_chip(
        &self,
        id: &'static str,
        menu: GithubMenu,
        disabled: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.github_menu == Some(menu);
        let floating = theme.for_floating();
        let rows = match (open, menu) {
            (true, GithubMenu::IssueAgent) => self.issue_agent_rows(floating, cx),
            (true, GithubMenu::PullAgent) => self.pull_agent_rows(floating, cx),
            _ => Vec::new(),
        };
        div()
            .relative()
            .flex_none()
            .child(
                ChipButton::new(id, ChipStyle::Select)
                    .size(ButtonSize::Medium)
                    .leading(icon(
                        "icons/spark.svg",
                        ButtonSize::Medium.icon_size().px(&theme),
                        theme.accent_text,
                    ))
                    .label(tr!("git_panel.agent"))
                    .open(open)
                    .disabled(
                        disabled
                            || self.on_start_github_task.is_none()
                            || self.pr_busy
                            || self.operation_busy,
                    )
                    .on_click(
                        &theme,
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.toggle_github_menu(menu, cx)
                        }),
                    ),
            )
            .children(self.github_menu_popup(menu, rows, floating, cx))
            .into_any_element()
    }

    fn issue_agent_rows(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            menu_row(
                "git-agent-work-issue",
                "icons/branch.svg",
                &tr!("git_panel.agent_work_on_issue"),
                theme,
                cx.listener(|this, _: &ClickEvent, window, cx| this.work_on_issue(window, cx)),
            ),
            menu_row(
                "git-agent-fix-issue",
                "icons/spark.svg",
                &tr!("git_panel.agent_fix_here"),
                theme,
                cx.listener(|this, _: &ClickEvent, window, cx| this.fix_issue_here(window, cx)),
            ),
        ]
    }

    fn pull_agent_rows(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            menu_row(
                "git-agent-review",
                "icons/eye.svg",
                &tr!("git_panel.review_with_agent"),
                theme,
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.review_pull_with_agent(window, cx)
                }),
            ),
            menu_row(
                "git-agent-summarize",
                "icons/spark.svg",
                &tr!("git_panel.agent_summarize_pr"),
                theme,
                cx.listener(|this, _: &ClickEvent, window, cx| this.summarize_pull(window, cx)),
            ),
            menu_row(
                "git-agent-address",
                "icons/chat.svg",
                &tr!("git_panel.agent_address_comments"),
                theme,
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.address_review_comments(window, cx)
                }),
            ),
        ]
    }

    /// The list's **For me** filter: everyone's items, or the ones waiting on
    /// the signed-in user.
    fn mine_chip(
        &self,
        menu: GithubMenu,
        current: gh::Mine,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.github_menu == Some(menu);
        let floating = theme.for_floating();
        let options: &[gh::Mine] = if menu == GithubMenu::PullMine {
            &[
                gh::Mine::Everyone,
                gh::Mine::ReviewRequested,
                gh::Mine::Assigned,
                gh::Mine::Created,
            ]
        } else {
            &[
                gh::Mine::Everyone,
                gh::Mine::Assigned,
                gh::Mine::Created,
                gh::Mine::Mentioned,
            ]
        };
        let rows = if open {
            options
                .iter()
                .map(|&option| {
                    menu_row(
                        mine_row_id(menu, option),
                        if option == current {
                            "icons/check.svg"
                        } else {
                            mine_icon(option)
                        },
                        &mine_label(option),
                        floating,
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_mine(menu, option, cx)
                        }),
                    )
                })
                .collect()
        } else {
            Vec::new()
        };
        div()
            .relative()
            .flex_none()
            .child(
                ChipButton::new(
                    if menu == GithubMenu::PullMine {
                        "git-pr-mine"
                    } else {
                        "git-issue-mine"
                    },
                    ChipStyle::Select,
                )
                .icon("icons/filter.svg")
                .label(mine_label(current))
                .selected(current != gh::Mine::Everyone)
                .caret(true)
                .open(open)
                .on_click(
                    &theme,
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.toggle_github_menu(menu, cx)
                    }),
                ),
            )
            .children(self.github_menu_popup(menu, rows, floating, cx))
            .into_any_element()
    }

    fn set_mine(&mut self, menu: GithubMenu, mine: gh::Mine, cx: &mut Context<Self>) {
        self.github_menu = None;
        match menu {
            GithubMenu::IssueMine => {
                self.issue_filter.mine = mine;
                self.refresh_issues(cx);
            }
            GithubMenu::PullMine => {
                self.pr_filter.mine = mine;
                self.refresh_pulls(cx);
            }
            GithubMenu::IssueAgent | GithubMenu::PullAgent => {}
        }
        cx.notify();
    }

    // ── agent tasks from issues and pull requests ──────────────────────

    /// Start an agent task in this workspace with `prompt`.
    fn launch_agent(&mut self, prompt: String, window: &mut Window, cx: &mut Context<Self>) {
        self.github_menu = None;
        let Some(start) = self.on_start_github_task.clone() else {
            return;
        };
        let Some(workspace) = self.workspace.clone() else {
            self.set_status(tr!("git_panel.status_no_workspace"));
            cx.notify();
            return;
        };
        cx.notify();
        // Deferred: starting a task updates the app, which owns this panel.
        window.defer(cx, move |window, cx| start(workspace, prompt, window, cx));
    }

    /// Fix the open issue on the branch that is checked out now.
    fn fix_issue_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(issue) = self.issue_detail.as_ref() else {
            return;
        };
        let prompt = issue_prompt(issue, None);
        self.launch_agent(prompt, window, cx);
    }

    /// Create a branch linked to the open issue (`gh issue develop`), check
    /// it out, remember the issue for the pull request's `Closes #n`, and
    /// start the agent there. Refused with uncommitted work, like checkout.
    fn work_on_issue(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.github_menu = None;
        let Some(issue) = self.issue_detail.clone() else {
            return;
        };
        if self.git_operation.is_some() || !self.staged.is_empty() || !self.unstaged.is_empty() {
            self.set_failure(tr!("git_panel.work_on_issue_dirty"));
            cx.notify();
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        self.operation_busy = true;
        cx.notify();
        let number = issue.number;
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let branch = gh::develop_issue(&cwd, number)?;
                    git::set_branch_issue(&cwd, &branch, number)?;
                    Ok::<String, String>(branch)
                })
                .await;
            Self::update_in_origin(this, cx, |panel, window, cx| {
                panel.operation_busy = false;
                match result {
                    Ok(branch) => {
                        panel.clear_failure();
                        panel.set_status(tr!(
                            "git_panel.issue_branch_created",
                            name = branch.clone()
                        ));
                        panel.refresh_all(cx);
                        panel.launch_agent(issue_prompt(&issue, Some(&branch)), window, cx);
                    }
                    Err(err) => panel.set_failure(err),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn review_pull_with_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.github_menu = None;
        let Some(url) = self.pr_detail.as_ref().map(|pull| pull.url.clone()) else {
            return;
        };
        self.start_github_task(&url, true, window, cx);
    }

    fn summarize_pull(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pull) = self.pr_detail.as_ref() else {
            return;
        };
        let prompt = summarize_pull_prompt(pull);
        self.launch_agent(prompt, window, cx);
    }

    /// Hand the pull request's unresolved review comments to the agent. Like
    /// fixing checks, it needs the pull request's branch checked out.
    fn address_review_comments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.github_menu = None;
        let Some(pull) = self.pr_detail.as_ref() else {
            return;
        };
        if self.branch.as_deref() != Some(pull.head_ref.as_str()) {
            self.set_failure(tr!("git_panel.checks_fix_needs_branch"));
            cx.notify();
            return;
        }
        let Some((owner, name)) = gh::url_repo_slug(&pull.url) else {
            return;
        };
        let (number, url, head) = (pull.number, pull.url.clone(), pull.head_ref.clone());
        self.pr_busy = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { gh::review_threads(&owner, &name, number) })
                .await;
            Self::update_in_origin(this, cx, |panel, window, cx| {
                panel.pr_busy = false;
                match result {
                    Ok(threads) if threads.is_empty() => {
                        panel.set_status(tr!("git_panel.no_unresolved_comments"))
                    }
                    Ok(threads) => {
                        let prompt = address_comments_prompt(&url, &head, &threads);
                        panel.launch_agent(prompt, window, cx);
                    }
                    Err(err) => panel.set_failure(err),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ── people ─────────────────────────────────────────────────────────

    /// **Assign me** / **Unassign me** on an issue (`kind` = `issue`) or a
    /// pull request (`pr`). Shown once `gh` has named the signed-in user.
    fn assign_me_button(
        &self,
        id: &'static str,
        kind: &'static str,
        number: u64,
        assignees: &[gh::GhUser],
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let me = self.gh_user.as_ref()?.login.clone();
        let assigned = assignees
            .iter()
            .any(|user| user.login.eq_ignore_ascii_case(&me));
        Some(action_button(
            id,
            &if assigned {
                tr!("git_panel.unassign_me")
            } else {
                tr!("git_panel.assign_me")
            },
            Some(
                icon(
                    "icons/at-sign.svg",
                    ButtonSize::Medium.icon_size().px(&theme),
                    theme.text_secondary,
                )
                .into_any_element(),
            ),
            false,
            self.pr_busy || self.issue_busy,
            theme,
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                let Some(cwd) = this.cwd() else { return };
                let assign = !assigned;
                if kind == "issue" {
                    this.run_issue_op(move || gh::assign_me(&cwd, "issue", number, assign), cx);
                } else {
                    this.run_pr_op(move || gh::assign_me(&cwd, "pr", number, assign), cx);
                }
            }),
        ))
    }

    // ── pull request diff, inline ──────────────────────────────────────

    /// Expand or fold one file's diff in the pull request detail. The whole
    /// diff is read once, on the first file opened.
    fn toggle_pr_file(&mut self, path: String, cx: &mut Context<Self>) {
        if !self.pr_diff_open.remove(&path) {
            self.pr_diff_open.insert(path);
        }
        self.ensure_pr_diff(cx);
        cx.notify();
    }

    /// The key of the pull request detail on screen: its number and the head
    /// commit GitHub last reported.
    fn shown_pr_diff_key(&self) -> Option<PrDiffKey> {
        self.pr_detail
            .as_ref()
            .map(|pull| (pull.number, pull.head_oid.clone()))
    }

    /// Read the shown pull request's diff when a file of it is expanded and
    /// no diff for its current head is cached or already being read. Called
    /// when a file opens, when the detail (re)loads with a new head, and when
    /// another read finishes — so a read for one pull request that was in
    /// flight while the reader moved to another never strands the second.
    fn ensure_pr_diff(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.shown_pr_diff_key() else {
            return;
        };
        if !pr_diff_needs_read(
            &key,
            !self.pr_diff_open.is_empty(),
            self.pr_diff.as_ref().map(|(cached, _)| cached),
            self.pr_diff_loading.as_ref(),
        ) {
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        self.pr_diff_loading = Some(key.clone());
        let number = key.0;
        self.spawn_data(
            cx,
            move || Ok(gh::pull_diff(&cwd, number)),
            move |panel, result, cx| {
                if panel.pr_diff_loading.as_ref() == Some(&key) {
                    panel.pr_diff_loading = None;
                }
                panel.pr_diff = Some((key, result.and_then(|files| files)));
                // The reader may have moved on while this read ran.
                panel.ensure_pr_diff(cx);
                cx.notify();
            },
        );
    }

    /// One file's diff under its row: numbered lines in the diff tones, and a
    /// comment button on each line (shown on hover) that posts to GitHub.
    fn pr_file_diff(
        &self,
        number: u64,
        path: &str,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let frame = div()
            .mx(DynamicSpacing::Base12.px(&theme))
            .mb(DynamicSpacing::Base06.px(&theme))
            .rounded(Radius::Medium.px(&theme))
            .border_1()
            .border_color(theme.hairline_subtle())
            .overflow_hidden()
            .flex()
            .flex_col();
        let note = |text: String| {
            div()
                .px(DynamicSpacing::Base12.px(&theme))
                .py(DynamicSpacing::Base06.px(&theme))
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_muted)
                .child(text)
        };
        let shown = self.shown_pr_diff_key();
        let files = match self
            .pr_diff
            .as_ref()
            .filter(|(key, _)| key.0 == number && Some(key) == shown.as_ref())
        {
            None => {
                return frame
                    .child(note(tr!("git_panel.diff_loading")))
                    .into_any_element()
            }
            Some((_, Err(err))) => return frame.child(note(err.clone())).into_any_element(),
            Some((_, Ok(files))) => files,
        };
        let Some(file) = files.iter().find(|file| file.path == path) else {
            return frame
                .child(note(tr!("git_panel.diff_no_text")))
                .into_any_element();
        };
        if file.lines.is_empty() {
            return frame
                .child(note(tr!("git_panel.diff_no_text")))
                .into_any_element();
        }
        let gutter = DiffGutter::Number {
            width: px(44.),
            divider: true,
        };
        let mut rows = frame
            .font_family(theme::code_font_family())
            .text_size(TextSize::XSmall.px(&theme));
        for (ix, line) in file.lines.iter().enumerate() {
            if line.kind == gh::PrLineKind::Hunk {
                rows = rows.child(
                    div()
                        .px(DynamicSpacing::Base08.px(&theme))
                        .py(DynamicSpacing::Base02.px(&theme))
                        .bg(theme.surface_secondary)
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .child(line.text.clone()),
                );
                continue;
            }
            let tone = match line.kind {
                gh::PrLineKind::Added => DiffTone::Addition,
                gh::PrLineKind::Removed => DiffTone::Deletion,
                _ => DiffTone::Context,
            };
            let number_text = line
                .new_line
                .or(line.old_line)
                .map(|n| n.to_string())
                .unwrap_or_default();
            let body = div()
                .pl(DynamicSpacing::Base06.px(&theme))
                .child(if line.text.is_empty() {
                    " ".to_string()
                } else {
                    line.text.clone()
                });
            let mut row = div()
                .id(gpui::ElementId::Name(format!("pr-line-{path}-{ix}").into()))
                .relative()
                .group("pr-diff-line")
                .lift(&theme, Lift::default())
                .child(
                    DiffRow::new(
                        tone,
                        div().text_color(tone.ink(&theme)).child(number_text),
                        body,
                    )
                    .gutter(gutter)
                    .min_h(px(18.))
                    .render(&theme),
                );
            if let Some((anchor, side)) = gh::comment_anchor(line) {
                let path = path.to_string();
                row = row.child(
                    div().absolute().top_0().right(px(4.)).child(
                        follow_group(div(), "pr-diff-line", Follow::Reveal)
                            .flex_none()
                            // Revealed on row hover.
                            .child(
                                IconButton::new(
                                    gpui::ElementId::Name(format!("pr-line-comment-{path}-{ix}").into()),
                                    "icons/chat.svg",
                                )
                                .size(ButtonSize::Compact)
                                .tip(tr!("git_panel.comment_on_line"))
                                .on_click(
                                    &theme,
                                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                                        cx.stop_propagation();
                                        this.open_branch_prompt(
                                            BranchPrompt::LineComment {
                                                number,
                                                path: path.clone(),
                                                line: anchor,
                                                side,
                                            },
                                            window,
                                            cx,
                                        )
                                    }),
                                )
                            ),
                    ),
                );
            }
            rows = rows.child(row);
        }
        if file.hidden > 0 {
            rows = rows.child(note(tr!("git_panel.diff_more_lines", count = file.hidden)));
        }
        rows.into_any_element()
    }

    // ── Actions tab ────────────────────────────────────────────────────

    fn refresh_runs(&mut self, cx: &mut Context<Self>) {
        if !self.gh_installed {
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        let branch = if self.runs_all_branches {
            None
        } else {
            self.branch.clone()
        };
        self.runs_loading = true;
        self.runs_error = None;
        self.spawn_data(
            cx,
            move || gh::list_runs(&cwd, branch.as_deref()),
            |panel, result, cx| {
                panel.runs_loading = false;
                match result {
                    Ok(runs) => {
                        panel.runs = runs;
                        panel.sync_run_selection(cx);
                    }
                    Err(err) => {
                        panel.runs.clear();
                        panel.runs_error = Some(err);
                    }
                }
                cx.notify();
            },
        );
    }

    ///
    /// `rerun` names the run whose failed jobs are restarting, so its own arrow
    /// turns until GitHub answers.
    fn run_actions_op<F>(&mut self, rerun: Option<u64>, work: F, cx: &mut Context<Self>)
    where
        F: FnOnce() -> Result<String, String> + Send + 'static,
    {
        if rerun.is_some() {
            self.run_rerunning = rerun;
            cx.notify();
        }
        self.spawn_data(cx, work, move |panel, result, cx| {
            if rerun.is_some() && panel.run_rerunning == rerun {
                panel.run_rerunning = None;
            }
            match result {
                Ok(note) => {
                    panel.clear_failure();
                    panel.set_status(note);
                }
                Err(err) => panel.set_failure(err),
            }
            panel.refresh_runs(cx);
            cx.notify();
        });
    }

    /// After the runs reload: keep the shown run when it is still listed,
    /// else show the newest, and read its jobs again (a running run moves).
    fn sync_run_selection(&mut self, cx: &mut Context<Self>) {
        let keep = self
            .selected_run
            .filter(|id| self.runs.iter().any(|run| run.id == *id));
        match keep.or_else(|| self.runs.first().map(|run| run.id)) {
            Some(id) => {
                if Some(id) != self.selected_run {
                    self.run_job = None;
                    self.run_log = None;
                }
                self.selected_run = Some(id);
                self.load_run_jobs(cx);
            }
            None => {
                self.selected_run = None;
                self.run_jobs = None;
                self.run_job = None;
                self.run_log = None;
            }
        }
    }

    fn select_run(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.selected_run != Some(id) {
            self.selected_run = Some(id);
            self.run_jobs = None;
            self.run_job = None;
            self.run_log = None;
            self.load_run_jobs(cx);
        }
        cx.notify();
    }

    /// Read the shown run's jobs; when they land, open the first failed job
    /// (or the first) unless one is already open.
    fn load_run_jobs(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected_run else { return };
        if cfg!(test) {
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        self.spawn_data(
            cx,
            move || Ok(gh::run_jobs(&cwd, id)),
            move |panel, result, cx| {
                if panel.selected_run != Some(id) {
                    return;
                }
                let jobs = result.and_then(|jobs| jobs);
                if let Ok(list) = &jobs {
                    let open = panel
                        .run_job
                        .filter(|job| list.iter().any(|item| item.id == *job))
                        .or_else(|| {
                            list.iter()
                                .find(|job| job.bucket() == gh::CheckBucket::Failed)
                                .or(list.first())
                                .map(|job| job.id)
                        });
                    panel.run_job = open;
                }
                panel.run_jobs = Some((id, jobs));
                panel.load_run_log(false, cx);
                cx.notify();
            },
        );
    }

    fn select_run_job(&mut self, job: u64, cx: &mut Context<Self>) {
        if self.run_job != Some(job) {
            self.run_job = Some(job);
            self.load_run_log(true, cx);
        }
        cx.notify();
    }

    /// Read the open job's log: its failed steps when it failed, the end of
    /// the whole log otherwise. A running job has none yet.
    fn load_run_log(&mut self, force: bool, cx: &mut Context<Self>) {
        let (Some(run), Some(job_id)) = (self.selected_run, self.run_job) else {
            return;
        };
        let Some(job) = self.shown_run_jobs().and_then(|jobs| {
            jobs.iter().find(|job| job.id == job_id).cloned()
        }) else {
            return;
        };
        if job.is_running() || cfg!(test) {
            return;
        }
        if !force && self.run_log.as_ref().is_some_and(|(shown, _)| *shown == job_id) {
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        let failed = job.bucket() == gh::CheckBucket::Failed;
        self.run_log = None;
        self.spawn_data(
            cx,
            move || Ok(gh::job_log(&cwd, run, job_id, failed, RUN_LOG_BYTES)),
            move |panel, result, cx| {
                if panel.run_job == Some(job_id) {
                    panel.run_log = Some((job_id, result.and_then(|log| log)));
                }
                cx.notify();
            },
        );
    }

    /// The shown run's jobs, when they are read.
    fn shown_run_jobs(&self) -> Option<&[gh::GhRunJob]> {
        let run = self.selected_run?;
        match self.run_jobs.as_ref() {
            Some((id, Ok(jobs))) if *id == run => Some(jobs),
            _ => None,
        }
    }

    /// Start an agent task seeded with the failed jobs' logs. Offered only
    /// while the run's branch is checked out, so the agent edits it.
    fn fix_run_with_agent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(run) = self
            .selected_run
            .and_then(|id| self.runs.iter().find(|run| run.id == id))
            .cloned()
        else {
            return;
        };
        let Some(start) = self.on_start_github_task.clone() else {
            return;
        };
        let Some(workspace) = self.workspace.clone() else {
            self.set_status(tr!("git_panel.status_no_workspace"));
            cx.notify();
            return;
        };
        let mut failed: Vec<(String, u64)> = self
            .shown_run_jobs()
            .unwrap_or_default()
            .iter()
            .filter(|job| job.bucket() == gh::CheckBucket::Failed)
            .map(|job| (job.name.clone(), job.id))
            .collect();
        failed.truncate(MAX_FIX_LOGS);
        let cwd = workspace.clone();
        self.run_fix_busy = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let run_id = run.id;
            let (logs, branch) = cx
                .background_executor()
                .spawn(async move {
                    let logs = failed
                        .into_iter()
                        .map(|(name, job)| {
                            let log = gh::job_log(&cwd, run_id, job, true, FIX_LOG_BYTES)
                                .unwrap_or_else(|err| err);
                            (name, log)
                        })
                        .collect::<Vec<_>>();
                    (logs, git::current_branch(&cwd))
                })
                .await;
            let prompt = fix_run_prompt(&run, &logs);
            Self::update_in_origin(this, cx, |panel, window, cx| {
                if !panel.finish_fix_run(&workspace, branch.as_deref(), &run.branch, cx) {
                    return;
                }
                window.defer(cx, move |window, cx| start(workspace, prompt, window, cx));
            });
        })
        .detach();
    }

    /// Reading the logs takes a moment, and the page or the branch can move on
    /// meanwhile. Whether the agent may still start: only in the project it was
    /// asked for, and only while the run's branch is checked out there.
    fn finish_fix_run(
        &mut self,
        workspace: &std::path::Path,
        checked_out: Option<&str>,
        run_branch: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        self.run_fix_busy = false;
        cx.notify();
        if self.remote.is_some() || self.workspace.as_deref() != Some(workspace) {
            return false;
        }
        if checked_out != Some(run_branch) {
            self.set_status(tr!(
                "git_panel.fix_run_other_branch",
                branch = run_branch.to_string()
            ));
            return false;
        }
        true
    }

    fn actions_tab(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let column = GitTab::Actions.column_width(self.page_width);
        let scope = div()
            .flex_none()
            .px(DynamicSpacing::Base16.px(&theme))
            .py(DynamicSpacing::Base08.px(&theme))
            .border_b_1()
            .border_color(theme.hairline())
            .flex()
            .flex_wrap()
            .items_center()
            .gap(DynamicSpacing::Base02.px(&theme))
            .child(github_state_tab(
                "git-runs-branch",
                &tr!("git_panel.runs_this_branch"),
                !self.runs_all_branches,
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.runs_all_branches = false;
                    this.refresh_runs(cx);
                }),
            ))
            .child(github_state_tab(
                "git-runs-all",
                &tr!("git_panel.runs_all_branches"),
                self.runs_all_branches,
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.runs_all_branches = true;
                    this.refresh_runs(cx);
                }),
            ));
        let body: AnyElement = if !self.gh_authenticated {
            empty_note(
                theme,
                "icons/github.svg",
                &tr!("git_panel.gh_auth_title"),
                Some(&tr!("git_panel.gh_auth_body")),
            )
        } else if let Some(error) = &self.runs_error {
            empty_note(
                theme,
                "icons/circle-x.svg",
                &tr!("git_panel.runs_unavailable"),
                Some(error),
            )
        } else if self.runs.is_empty() {
            empty_note(
                theme,
                "icons/rocket-01.svg",
                &if self.runs_loading {
                    tr!("git_panel.loading")
                } else {
                    tr!("git_panel.runs_empty")
                },
                None,
            )
        } else if column.is_some() {
            self.runs_day_list(theme, cx)
        } else {
            div()
                .id("git-runs-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(DynamicSpacing::Base08.px(&theme))
                .flex()
                .flex_col()
                .gap(DynamicSpacing::Base02.px(&theme))
                .children(self.runs.iter().map(|run| self.run_row(run, theme, cx)))
                .into_any_element()
        };
        if let Some(column) = column {
            // The Cape design: the runs and the shown run as two cards.
            return div()
                .debug_selector(|| "git-runs-split".into())
                .flex_1()
                .min_h_0()
                .flex()
                .gap(DynamicSpacing::Base08.px(&theme))
                .px(DynamicSpacing::Base08.px(&theme))
                .pb(DynamicSpacing::Base08.px(&theme))
                .child(
                    div()
                        .debug_selector(|| "git-runs-column".into())
                        .w(column)
                        .flex_none()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .map(|card| git_card(card, theme))
                        .child(scope.border_b_0())
                        .child(body),
                )
                .child(
                    div()
                        .debug_selector(|| "git-run-detail".into())
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .map(|card| git_card(card, theme))
                        .child(self.run_detail(theme, cx)),
                )
                .into_any_element();
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(scope)
            .child(body)
            .into_any_element()
    }

    /// The runs under local-day labels, as History groups its commits.
    fn runs_day_list(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let now = chrono::Local::now();
        let mut previous: Option<String> = None;
        let mut list = div()
            .id("git-runs-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .pb(DynamicSpacing::Base08.px(&theme));
        for run in &self.runs {
            let day = history_day_label(rfc3339_seconds(&run.created_at), now);
            if day.is_some() && day != previous {
                list = list.child(
                    div()
                        .px(DynamicSpacing::Base16.px(&theme))
                        .pt(DynamicSpacing::Base12.px(&theme))
                        .pb(DynamicSpacing::Base04.px(&theme))
                        .child(group_label(
                            day.clone().unwrap_or_default(),
                            &theme,
                        )),
                );
                previous = day;
            }
            let id = run.id;
            list = list.child(run_list_row(
                run,
                self.selected_run == Some(id),
                theme,
                cx.listener(move |this, _: &ClickEvent, _, cx| this.select_run(id, cx)),
            ));
        }
        list.into_any_element()
    }

    /// The shown run: its state, workflow, event, branch and age over its
    /// title; the commit, duration and job tally; its actions; then its jobs
    /// beside the open job's log, and the agent handoff for a failure.
    fn run_detail(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(run) = self
            .selected_run
            .and_then(|id| self.runs.iter().find(|run| run.id == id))
        else {
            return empty_note(
                theme,
                "icons/rocket-01.svg",
                &tr!("git_panel.select_run_hint"),
                None,
            );
        };
        let id = run.id;
        let (state, color, glyph) = check_status_parts(run.bucket(), theme);
        let meta = [
            (run.number > 0).then(|| format!("{} #{}", run.workflow, run.number)),
            (!run.event.is_empty()).then(|| run.event.clone()),
            (!run.branch.is_empty()).then(|| run.branch.clone()),
            Some(gh::relative_time(&run.created_at)),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" \u{00b7} ");
        let mut actions = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base06.px(&theme));
        if !run.url.is_empty() {
            let url = run.url.clone();
            actions = actions.child(
                Button::new("git-run-detail-open", ButtonVariant::Secondary)
                    .size(ButtonSize::Medium)
                    .label(tr!("git_panel.open_on_github"))
                    .on_click(&theme, move |_, _, cx| cx.open_url(&url)),
            );
        }
        if run.is_running() {
            actions = actions.child(
                Button::new("git-run-detail-cancel", ButtonVariant::QuietDestructive)
                    .size(ButtonSize::Medium)
                    .label(tr!("git_panel.run_cancel"))
                    .on_click(
                        &theme,
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            let Some(cwd) = this.cwd() else { return };
                            this.run_actions_op(None, move || gh::cancel_run(&cwd, id), cx);
                        }),
                    ),
            );
        }
        if run.bucket() == gh::CheckBucket::Failed {
            actions = actions.child(
                Button::new("git-run-detail-rerun", ButtonVariant::Primary)
                    .size(ButtonSize::Medium)
                    .label(tr!("git_panel.rerun_failed_jobs"))
                    .on_click(
                        &theme,
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            let Some(cwd) = this.cwd() else { return };
                            this.run_actions_op(
                            Some(id),
                                move || {
                                    gh::rerun_failed(&cwd, id)
                                        .map(|()| tr!("git_panel.checks_rerun_started"))
                                },
                                cx,
                            );
                        }),
                    ),
            );
        }
        let header = div()
            .flex()
            .items_start()
            .gap(DynamicSpacing::Base12.px(&theme))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(DynamicSpacing::Base06.px(&theme))
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(DynamicSpacing::Base08.px(&theme))
                            .child(state_chip(&state, color, Some(glyph), theme))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(TextSize::Small.px(&theme))
                                    .text_color(theme.text_muted)
                                    .child(meta),
                            ),
                    )
                    .child(
                        div()
                            .debug_selector(|| "git-run-detail-title".into())
                            .text_size(theme.ui_px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .whitespace_normal()
                            .child(run.title.clone()),
                    ),
            )
            .child(actions);
        let jobs = self.shown_run_jobs();
        let fact = |label: String, value: String| {
            div()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base06.px(&theme))
                .child(div().text_color(theme.text_muted).child(label))
                .child(div().text_color(theme.text_secondary).child(value))
        };
        let mut facts = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(DynamicSpacing::Base16.px(&theme))
            .text_size(TextSize::Small.px(&theme));
        if !run.head_sha.is_empty() {
            facts = facts.child(
                fact(
                    tr!("git_panel.detail_commit"),
                    run.head_sha.chars().take(7).collect(),
                )
                .font_family(theme::code_font_family()),
            );
        }
        if !run.is_running() {
            if let Some(duration) = run_duration(&run.created_at, &run.updated_at) {
                facts = facts.child(fact(tr!("git_panel.run_duration_label"), duration));
            }
        }
        if let Some(tally) = jobs.and_then(job_tally) {
            facts = facts.child(fact(tr!("git_panel.run_jobs_label"), tally));
        }
        let body = match self.run_jobs.as_ref().filter(|(shown, _)| *shown == id) {
            None => div()
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_muted)
                .child(tr!("git_panel.loading"))
                .into_any_element(),
            Some((_, Err(err))) => div()
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_muted)
                .child(err.clone())
                .into_any_element(),
            Some((_, Ok(jobs))) => self.run_jobs_and_log(jobs, theme, cx),
        };
        let fix = (run.bucket() == gh::CheckBucket::Failed && self.on_start_github_task.is_some())
            .then(|| {
                let on_branch = self.branch.as_deref() == Some(run.branch.as_str());
                div()
                    .debug_selector(|| "git-run-fix".into())
                    .flex_none()
                    .p(DynamicSpacing::Base12.px(&theme))
                    .rounded(crate::theme::tokens::panel::RADIUS.px(&theme))
                    .border_1()
                    .border_color(theme.hairline_subtle())
                    .bg(theme.page_fill(theme.surface_elevated))
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .child(icon(
                        "icons/magic-wand.svg",
                        IconSize::Medium.px(&theme),
                        theme.text_muted,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_secondary)
                            .child(if on_branch {
                                tr!("git_panel.fix_run_hint")
                            } else {
                                tr!("git_panel.fix_run_other_branch", branch = run.branch.clone())
                            }),
                    )
                    .child(
                        Button::new("git-run-fix", ButtonVariant::Secondary)
                            .size(ButtonSize::Medium)
                            .label(tr!("git_panel.fix_with_agent"))
                            .loading(self.run_fix_busy)
                            .disabled(!on_branch || self.run_fix_busy || jobs.is_none())
                            .on_click(
                                &theme,
                                cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.fix_run_with_agent(window, cx)
                                }),
                            ),
                    )
            });
        div()
            .flex_1()
            .min_h_0()
            .px(DynamicSpacing::Base24.px(&theme))
            .py(DynamicSpacing::Base20.px(&theme))
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base16.px(&theme))
            .child(header)
            .child(facts)
            .child(div().flex_1().min_h_0().flex().child(body))
            .children(fix)
            .into_any_element()
    }

    /// A run's jobs in a column beside the open job's log.
    fn run_jobs_and_log(
        &self,
        jobs: &[gh::GhRunJob],
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut column = div()
            .id("git-run-jobs")
            .w(px(RUN_JOBS_W))
            .flex_none()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base02.px(&theme));
        for job in jobs {
            let job_id = job.id;
            let (_, color, glyph) = check_status_parts(job.bucket(), theme);
            let name = format!("git-run-job-{job_id}");
            let duration = if job.is_running() {
                None
            } else {
                run_duration(&job.started_at, &job.completed_at)
            };
            let row = div()
                .id(gpui::ElementId::Name(name.clone().into()))
                .h(px(32.))
                .px(DynamicSpacing::Base08.px(&theme))
                .rounded(Radius::Medium.px(&theme))
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base08.px(&theme))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.select_run_job(job_id, cx)
                }))
                .child(icon(glyph, IconSize::Medium.px(&theme), color))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(TextSize::Small.px(&theme))
                        .text_color(theme.text_primary)
                        .child(job.name.clone()),
                )
                .children(duration.map(|duration| {
                    div()
                        .flex_none()
                        .text_size(TextSize::XSmall.px(&theme))
                        .text_color(theme.text_muted)
                        .child(duration)
                }));
            column = column.child(list_row(
                row,
                name,
                RowState::of(self.run_job == Some(job_id), false),
                &theme,
            ));
        }
        let open = self
            .run_job
            .and_then(|job| jobs.iter().find(|item| item.id == job));
        let note = |text: String| {
            div()
                .p(DynamicSpacing::Base12.px(&theme))
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_muted)
                .child(text)
                .into_any_element()
        };
        let log_text = self
            .run_log
            .as_ref()
            .filter(|(job, _)| Some(*job) == self.run_job)
            .and_then(|(_, log)| log.as_ref().ok())
            .cloned();
        let log_body = match open {
            None => note(tr!("git_panel.select_run_hint")),
            Some(job) if job.is_running() => note(tr!("git_panel.run_log_pending")),
            Some(job) => match self.run_log.as_ref().filter(|(shown, _)| *shown == job.id) {
                None => note(tr!("git_panel.loading")),
                Some((_, Err(err))) => note(err.clone()),
                Some((_, Ok(log))) => run_log_lines(log, theme),
            },
        };
        let log_header = open.map(|job| {
            div()
                .flex_none()
                .h(px(40.))
                .px(DynamicSpacing::Base12.px(&theme))
                .border_b_1()
                .border_color(theme.hairline_subtle())
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base08.px(&theme))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(TextSize::Small.px(&theme))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_primary)
                        .child(job.name.clone()),
                )
                .children(log_text.map(|log| {
                    Button::new("git-run-copy-log", ButtonVariant::Ghost)
                        .size(ButtonSize::Default)
                        .label(tr!("git_panel.copy_log"))
                        .on_click(&theme, move |_, _, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(log.clone()))
                        })
                }))
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .gap(DynamicSpacing::Base12.px(&theme))
            .child(column)
            .child(
                div()
                    .debug_selector(|| "git-run-log".into())
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .rounded(Radius::Medium.px(&theme))
                    .border_1()
                    .border_color(theme.hairline_subtle())
                    .bg(theme.page_fill(theme.surface))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .children(log_header)
                    .child(log_body),
            )
            .into_any_element()
    }

    fn run_row(&self, run: &gh::GhRun, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let (label, color, glyph) = check_status_parts(run.bucket(), theme);
        let id = run.id;
        let url = run.url.clone();
        let details = [
            run.workflow.as_str(),
            run.branch.as_str(),
            run.event.as_str(),
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .chain(std::iter::once(gh::relative_time(&run.created_at)))
        .collect::<Vec<_>>()
        .join(" · ");
        let row = div()
            .id(gpui::ElementId::Name(format!("git-run-{id}").into()))
            .group("git-row")
            .px(DynamicSpacing::Base12.px(&theme))
            .py(DynamicSpacing::Base06.px(&theme))
            .rounded(Radius::Medium.px(&theme))
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base08.px(&theme))
            .child(icon(glyph, IconSize::Medium.px(&theme), color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_primary)
                            .child(run.title.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(TextSize::XSmall.px(&theme))
                            .text_color(theme.text_muted)
                            .child(details),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(TextSize::XSmall.px(&theme))
                    .text_color(color)
                    .child(label),
            )
            .children((run.bucket() == gh::CheckBucket::Failed).then(|| {
                widgets::row_refresh_button(
                    format!("git-run-rerun-{id}"),
                    self.run_rerunning == Some(id),
                    "git_panel.checks_rerun_failed",
                    theme,
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let Some(cwd) = this.cwd() else { return };
                        this.run_actions_op(
                            Some(id),
                            move || {
                                gh::rerun_failed(&cwd, id)
                                    .map(|()| tr!("git_panel.checks_rerun_started"))
                            },
                            cx,
                        );
                    }),
                )
            }))
            .children(run.is_running().then(|| {
                row_button(
                    format!("git-run-cancel-{id}"),
                    "icons/stop-square.svg",
                    "git_panel.run_cancel",
                    theme,
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let Some(cwd) = this.cwd() else { return };
                        this.run_actions_op(None, move || gh::cancel_run(&cwd, id), cx);
                    }),
                )
            }))
            .children((!url.is_empty()).then(|| {
                row_button(
                    format!("git-run-open-{id}"),
                    "icons/arrow-up-right.svg",
                    "git_panel.open_on_github",
                    theme,
                    move |_, _, cx| cx.open_url(&url),
                )
            }));
        crate::motion::hover(row, format!("git-run-{id}"), &theme, Hover::row(&theme))
    }

    // ── issues ─────────────────────────────────────────────────────────

    /// Load the issue list under the current filter. Repository labels for the
    /// picker are fetched once, on the first load.
    fn refresh_issues(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd() else { return };
        self.issues_loading = true;
        self.issues_error = None;
        let filter = self.issue_filter.clone();
        let need_labels = self.issue_labels.is_empty();
        self.spawn_data(
            cx,
            move || {
                let issues = gh::list_issues(&cwd, &filter)?;
                let labels = if need_labels {
                    gh::list_labels(&cwd).unwrap_or_default()
                } else {
                    Vec::new()
                };
                Ok((issues, labels))
            },
            |panel, result, cx| {
                panel.issues_loading = false;
                match result {
                    Ok((issues, labels)) => {
                        panel.issues = issues;
                        if !labels.is_empty() {
                            panel.issue_labels = labels;
                        }
                    }
                    Err(err) => panel.issues_error = Some(err),
                }
                cx.notify();
            },
        );
    }

    /// Load one issue (body + comments) into the detail view.
    fn open_issue(&mut self, number: u64, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd() else { return };
        switch_comment_draft(
            &self.issue_comment,
            &mut self.issue_comment_owner,
            &mut self.issue_comment_drafts,
            number,
            cx,
        );
        self.issue_detail = None;
        if self.selected_issue != Some(number) {
            self.close_folds(ISSUE_DOCS);
        }
        self.selected_issue = Some(number);
        self.issue_request = self.issue_request.wrapping_add(1);
        let request = self.issue_request;
        self.issue_detail_loading = true;
        self.label_menu = None;
        cx.notify();
        self.spawn_data(
            cx,
            move || gh::view_issue(&cwd, number),
            move |panel, result, cx| {
                if panel.selected_issue != Some(number) || panel.issue_request != request {
                    return;
                }
                panel.issue_detail_loading = false;
                match result {
                    Ok(issue) => panel.issue_detail = Some(issue),
                    Err(err) => panel.set_failure(err),
                }
                cx.notify();
            },
        );
    }

    fn close_issue_detail(&mut self, cx: &mut Context<Self>) {
        self.selected_issue = None;
        self.issue_detail_loading = false;
        self.issue_detail = None;
        self.issue_new_open = false;
        self.label_menu = None;
        cx.notify();
    }

    /// Run an issue mutation off-thread, then reload the list and any open
    /// detail so the page reflects GitHub's truth.
    fn run_issue_op<F>(&mut self, work: F, cx: &mut Context<Self>)
    where
        F: FnOnce() -> Result<String, String> + Send + 'static,
    {
        self.issue_busy = true;
        cx.notify();
        self.spawn_data(cx, work, |panel, result, cx| {
            panel.issue_busy = false;
            match result {
                Ok(note) => {
                    panel.clear_failure();
                    panel.set_status(note);
                }
                Err(err) => panel.set_failure(err),
            }
            if panel.tab == GitTab::Issues {
                panel.refresh_issues(cx);
            }
            if let Some(number) = panel.issue_detail.as_ref().map(|issue| issue.number) {
                panel.open_issue(number, cx);
            }
            cx.notify();
        });
    }

    fn comment_issue(&mut self, cx: &mut Context<Self>) {
        let Some(number) = self.issue_detail.as_ref().map(|issue| issue.number) else {
            return;
        };
        let body = self.issue_comment.read(cx).text();
        if body.trim().is_empty() {
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        self.issue_comment.update(cx, |input, cx| input.clear(cx));
        self.run_issue_op(move || gh::comment_issue(&cwd, number, &body), cx);
    }

    fn toggle_issue_state(&mut self, cx: &mut Context<Self>) {
        let Some(issue) = self.issue_detail.as_ref() else {
            return;
        };
        let (number, open) = (issue.number, issue.is_open());
        let Some(cwd) = self.cwd() else { return };
        self.run_issue_op(
            move || {
                if open {
                    gh::close_issue(&cwd, number, None)
                } else {
                    gh::reopen_issue(&cwd, number)
                }
            },
            cx,
        );
    }

    fn toggle_issue_label(&mut self, label: String, cx: &mut Context<Self>) {
        let Some(issue) = self.issue_detail.as_ref() else {
            return;
        };
        let number = issue.number;
        let has = issue.labels.iter().any(|entry| entry.name == label);
        let Some(cwd) = self.cwd() else { return };
        let add = if has { Vec::new() } else { vec![label.clone()] };
        let remove = if has { vec![label] } else { Vec::new() };
        self.run_issue_op(
            move || gh::edit_issue_labels(&cwd, number, &add, &remove),
            cx,
        );
    }

    fn create_issue(&mut self, cx: &mut Context<Self>) {
        let title = self.issue_new_title.read(cx).text().trim().to_string();
        if title.is_empty() {
            self.set_failure(tr!("git_panel.issue_title_required"));
            cx.notify();
            return;
        }
        let body = self.issue_new_body.read(cx).text();
        let labels = self
            .issue_template
            .and_then(|index| self.issue_templates.get(index))
            .map(|template| template.labels.clone())
            .unwrap_or_default();
        let Some(cwd) = self.cwd() else { return };
        self.issue_busy = true;
        cx.notify();
        self.spawn_data(
            cx,
            move || gh::create_issue(&cwd, None, &title, &body, &labels, &[], &[]),
            |panel, result, cx| {
                panel.issue_busy = false;
                match result {
                    Ok(url) => {
                        panel.clear_failure();
                        panel.set_status(tr!("git_panel.issue_created"));
                        panel.issue_new_open = false;
                        panel
                            .issue_new_title
                            .update(cx, |input, cx| input.clear(cx));
                        panel.issue_new_body.update(cx, |input, cx| input.clear(cx));
                        panel.issue_new_hint.update(cx, |input, cx| input.clear(cx));
                        if let Some(number) = url.rsplit('/').next().and_then(|n| n.parse().ok()) {
                            panel.open_issue(number, cx);
                        }
                    }
                    Err(err) => panel.set_failure(err),
                }
                panel.refresh_issues(cx);
                cx.notify();
            },
        );
    }

    /// Load the repository's issue and pull-request templates off-thread.
    fn refresh_templates(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd() else { return };
        self.spawn_data(
            cx,
            move || {
                Ok::<_, String>((
                    gh_templates::issue_templates(&cwd),
                    gh_templates::pull_templates(&cwd),
                ))
            },
            |panel, result, cx| {
                if let Ok((issues, pulls)) = result {
                    let issues_were_empty = panel.issue_templates.is_empty();
                    let pulls_were_empty = panel.pr_templates.is_empty();
                    panel.issue_templates = issues;
                    panel.pr_templates = pulls;
                    panel.issue_template = panel
                        .issue_template
                        .filter(|index| *index < panel.issue_templates.len());
                    panel.pr_template = panel
                        .pr_template
                        .filter(|index| *index < panel.pr_templates.len());

                    // The templates can land after the form opened (they load
                    // off-thread). Apply the lone template the first time it
                    // becomes known, and only onto an untouched body.
                    let apply_issue = issues_were_empty
                        && panel.issue_new_open
                        && panel.issue_template.is_none()
                        && panel.issue_templates.len() == 1
                        && panel.issue_new_body.read(cx).text().trim().is_empty();
                    if apply_issue {
                        panel.apply_issue_template(Some(0), cx);
                    }
                    let apply_pull = pulls_were_empty
                        && panel.pr_new_open
                        && panel.pr_template.is_none()
                        && panel.pr_templates.len() == 1
                        && panel.pr_new_body.read(cx).text().trim().is_empty();
                    if apply_pull {
                        panel.apply_pull_template(Some(0), cx);
                    }
                }
                cx.notify();
            },
        );
    }

    /// The label for the issue form's template chip.
    fn issue_template_label(&self) -> String {
        match self
            .issue_template
            .and_then(|index| self.issue_templates.get(index))
        {
            Some(template) => template.label(),
            None => tr!("git_panel.template_blank"),
        }
    }

    /// The label for the pull-request form's template chip.
    fn pr_template_label(&self) -> String {
        match self
            .pr_template
            .and_then(|index| self.pr_templates.get(index))
        {
            Some(template) => template.label(),
            None => tr!("git_panel.template_blank"),
        }
    }

    /// Open the New issue form, applying the lone issue template when the repo
    /// has exactly one (a chooser would just add a click).
    fn open_issue_new(&mut self, cx: &mut Context<Self>) {
        self.issue_new_open = true;
        self.issue_generating = false;
        self.issue_detail_loading = false;
        self.label_menu = None;
        self.selected_issue = None;
        self.issue_detail = None;
        self.template_menu = None;
        if self.issue_templates.is_empty() {
            self.refresh_templates(cx);
        }
        let default = (self.issue_templates.len() == 1).then_some(0);
        self.apply_issue_template(default, cx);
    }

    /// Open the New pull request form, applying the lone PR template when the
    /// repo has exactly one.
    fn open_pull_new(&mut self, cx: &mut Context<Self>) {
        self.pr_new_base = Some(self.default_base());
        self.pr_new_open = true;
        self.pr_generating = false;
        self.pr_detail_loading = false;
        self.selected_pr = None;
        self.pr_detail = None;
        self.template_menu = None;
        self.ref_menu = None;
        if self.pr_templates.is_empty() {
            self.refresh_templates(cx);
        }
        let default = (self.pr_templates.len() == 1).then_some(0);
        self.apply_pull_template(default, cx);
        self.prefill_closes_issue(cx);
    }

    /// A branch made by **Work on issue** remembers its issue
    /// (`branch.<name>.orbitIssue`); its pull request body starts with
    /// `Closes #<n>`, so merging closes the issue.
    fn prefill_closes_issue(&mut self, cx: &mut Context<Self>) {
        let (Some(cwd), Some(branch)) = (self.cwd(), self.branch.clone()) else {
            return;
        };
        self.spawn_data(
            cx,
            move || Ok(git::branch_issue(&cwd, &branch)),
            |panel, result, cx| {
                let Ok(Some(number)) = result else { return };
                if !panel.pr_new_open {
                    return;
                }
                let line = format!("Closes #{number}");
                let body = panel.pr_new_body.read(cx).text();
                if body.contains(&line) {
                    return;
                }
                let text = if body.trim().is_empty() {
                    line
                } else {
                    format!("{line}\n\n{body}")
                };
                panel
                    .pr_new_body
                    .update(cx, |input, cx| input.set_text(text, cx));
                cx.notify();
            },
        );
    }

    /// Pick an issue template (`None` = blank), prefilling the title prefix and
    /// the body. A blank pick only clears a body that still holds a template
    /// skeleton, so typed prose is never lost.
    fn apply_issue_template(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        self.issue_template = index.filter(|index| *index < self.issue_templates.len());
        self.template_menu = None;
        match self
            .issue_template
            .and_then(|index| self.issue_templates.get(index))
            .cloned()
        {
            Some(template) => {
                self.prefill_title(
                    &self.issue_new_title.clone(),
                    template.title_prefix.as_deref(),
                    cx,
                );
                set_composer_text(&self.issue_new_body, &template.body, cx);
            }
            None => self.clear_template_body(&self.issue_new_body.clone(), cx),
        }
        cx.notify();
    }

    /// Pick a pull-request template (`None` = blank).
    fn apply_pull_template(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        self.pr_template = index.filter(|index| *index < self.pr_templates.len());
        self.template_menu = None;
        match self
            .pr_template
            .and_then(|index| self.pr_templates.get(index))
            .cloned()
        {
            Some(template) => {
                self.prefill_title(
                    &self.pr_new_title.clone(),
                    template.title_prefix.as_deref(),
                    cx,
                );
                set_composer_text(&self.pr_new_body, &template.body, cx);
            }
            None => self.clear_template_body(&self.pr_new_body.clone(), cx),
        }
        cx.notify();
    }

    /// Set the title to the template's prefix when the field is still empty.
    fn prefill_title(
        &self,
        input: &Entity<crate::composer::ComposerInput>,
        prefix: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(prefix) = prefix.filter(|value| !value.is_empty()) else {
            return;
        };
        if input.read(cx).text().trim().is_empty() {
            set_composer_text(input, prefix, cx);
        }
    }

    /// Clear a body field only when it still matches a known template skeleton,
    /// so switching back to Blank does not wipe the user's own words.
    fn clear_template_body(
        &self,
        input: &Entity<crate::composer::ComposerInput>,
        cx: &mut Context<Self>,
    ) {
        let current = input.read(cx).text();
        let is_skeleton = self
            .issue_templates
            .iter()
            .chain(self.pr_templates.iter())
            .any(|template| template.body == current);
        if is_skeleton {
            set_composer_text(input, "", cx);
        }
    }

    fn set_template(&mut self, target: DraftForm, index: Option<usize>, cx: &mut Context<Self>) {
        match target {
            DraftForm::Issue => self.apply_issue_template(index, cx),
            DraftForm::PullRequest => self.apply_pull_template(index, cx),
        }
    }

    /// The repository-template picker for either New form. Rendered inside the
    /// form card (which is `relative`), so it tracks the chip without a global
    /// anchor.
    /// A template chip that owns its popover, so the menu anchors to the chip
    /// itself rather than the form card.
    fn template_selector(
        &self,
        theme: Theme,
        target: DraftForm,
        chip_id: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = match target {
            DraftForm::Issue => self.issue_template_label(),
            DraftForm::PullRequest => self.pr_template_label(),
        };
        let open = self.template_menu == Some(target);
        let popup = if open {
            self.template_picker_popup(theme, target, cx)
        } else {
            None
        };
        div()
            .relative()
            .flex()
            .child(dropdown_chip(
                chip_id,
                &label,
                true,
                "icons/file.svg",
                open,
                theme,
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    // The press that closed the menu is still on its way up.
                    if this.menu_dismissed_at.swallows() {
                        return;
                    }
                    this.template_menu = if this.template_menu == Some(target) {
                        None
                    } else {
                        Some(target)
                    };
                    cx.notify();
                }),
            ))
            .children(popup)
            .into_any_element()
    }

    /// The repository-template picker, styled like the top branch selector
    /// (picker surface, list inset, one picker row per entry) and anchored to
    /// the chip that opened it.
    fn template_picker_popup(
        &self,
        theme: Theme,
        target: DraftForm,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = theme.for_floating();
        if self.template_menu != Some(target) {
            return None;
        }
        let (templates, current) = match target {
            DraftForm::Issue => (&self.issue_templates, self.issue_template),
            DraftForm::PullRequest => (&self.pr_templates, self.pr_template),
        };
        let id = match target {
            DraftForm::Issue => "git-issue-template-menu",
            DraftForm::PullRequest => "git-pr-template-menu",
        };
        let scroll_id = match target {
            DraftForm::Issue => "git-issue-template-scroll",
            DraftForm::PullRequest => "git-pr-template-scroll",
        };

        let mut list = div()
            .id(scroll_id)
            .w_full()
            .max_h(px(300.))
            .overflow_y_scroll()
            .py(picker::list_padding_y(&theme))
            .flex()
            .flex_col();
        list = list.child(
            picker_entry(div().id("git-template-blank"), &theme)
                .cursor_pointer()
                .text_color(theme.text_secondary)
                .lift(&theme, Lift::state(&theme))
                .pressed_state(&theme, PressedRamp::Wash)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_template(target, None, cx)
                }))
                .child(icon(
                    "icons/file.svg",
                    context_menu::ICON.px(&theme),
                    theme.text_muted,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(tr!("git_panel.template_blank")),
                )
                .when(current.is_none(), |row| {
                    row.child(icon(
                        "icons/check.svg",
                        context_menu::ICON.px(&theme),
                        theme.accent_text,
                    ))
                }),
        );
        if templates.is_empty() {
            list = list.child(
                picker_entry(div(), &theme)
                    .text_color(theme.text_muted)
                    .child(tr!("git_panel.template_none")),
            );
        }
        for (index, template) in templates.iter().enumerate() {
            let selected = current == Some(index);
            let row = picker_entry(
                div().id(gpui::ElementId::Name(
                    format!("git-template-{index}").into(),
                )),
                &theme,
            )
            .cursor_pointer()
            .text_color(theme.text_secondary)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.set_template(target, Some(index), cx)
            }))
            .child(icon(
                "icons/file.svg",
                context_menu::ICON.px(&theme),
                theme.text_muted,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(template.label())
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(TextSize::XSmall.px(&theme))
                            .text_color(theme.text_muted)
                            .child(template.path.clone()),
                    ),
            )
            .when(selected, |row| {
                row.child(icon(
                    "icons/check.svg",
                    context_menu::ICON.px(&theme),
                    theme.accent_text,
                ))
            });
            list = list.child(crate::motion::hover(
                row,
                format!("git-template-{index}"),
                &theme,
                Hover::row(&theme),
            ));
        }

        let menu = popover_picker(div().id(id), &theme)
            .w(px(BRANCH_MENU_W))
            .dismiss_on_outside(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.template_menu = None;
                this.menu_dismissed_at.arm();
                cx.notify();
            }))
            .child(picker_header(tr!("git_panel.template"), &theme))
            .child(list);
        // Anchor to the chip: the issue form's chip sits near the top, so the
        // menu opens downward; the PR form's chip sits at the bottom, so it
        // opens upward instead of being clipped by the scroll container.
        // The frame holds the position and the menu inside it moves: the
        // entrance owns its element's own `top` and `left`.
        let frame = div().absolute().left(px(0.));
        let (frame, corner) = match target {
            DraftForm::Issue => (frame.top(px(30.)), gpui::Anchor::TopLeft),
            DraftForm::PullRequest => (frame.bottom(px(30.)), gpui::Anchor::BottomLeft),
        };
        let menu = frame.child(crate::ui::popover::popover_enter_from(
            corner,
            format!("{id}-in"),
            menu,
            &theme,
        ));
        // `deferred` keeps the menu's layout in this subtree (so it anchors to
        // the chip) but paints it after the form's other fields, which would
        // otherwise draw over it.
        Some(deferred(menu).into_any_element())
    }

    /// A base-branch chip that owns its popover, mirroring [`Self::template_selector`]
    /// so the picker anchors to the chip.
    fn base_branch_selector(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let label = self
            .pr_new_base
            .clone()
            .unwrap_or_else(|| tr!("git_panel.choose_base"));
        let popup = if self.ref_menu == Some(RefTarget::PrBase) {
            self.pr_base_popup(theme, cx)
        } else {
            None
        };
        div()
            .relative()
            .flex()
            .child(dropdown_chip(
                "git-pr-new-base",
                &label,
                self.pr_new_base.is_some(),
                "icons/branch.svg",
                self.ref_menu == Some(RefTarget::PrBase),
                theme,
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    // mouse-down-out closes the picker; the chip's mouse-up would
                    // otherwise toggle it straight back open on the same gesture
                    // (see AGENTS.md popovers).
                    if this.menu_dismissed_at.swallows() {
                        return;
                    }
                    let opening = this.ref_menu != Some(RefTarget::PrBase);
                    this.ref_menu = if opening {
                        Some(RefTarget::PrBase)
                    } else {
                        None
                    };
                    if opening {
                        this.clear_branch_filter(cx);
                        window.focus(&this.branch_filter.read(cx).focus_handle(cx), cx);
                    }
                    cx.notify();
                }),
            ))
            .children(popup)
            .into_any_element()
    }

    /// The New-PR base picker, styled and anchored like the top branch
    /// selector: a search row over the repository's local branches.
    fn pr_base_popup(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = theme.for_floating();
        if self.ref_menu != Some(RefTarget::PrBase) {
            return None;
        }
        let needle = self.branch_filter.read(cx).text().trim().to_lowercase();
        let matches = |name: &str| needle.is_empty() || name.to_lowercase().contains(&needle);
        let current = self.pr_new_base.clone();
        let mut locals: Vec<String> = self
            .refs
            .iter()
            .filter(|entry| entry.kind == git::RefKind::Branch && matches(entry.name.as_str()))
            .map(|entry| entry.name.clone())
            .collect();
        locals.sort_by_key(|name| name.to_lowercase());

        let mut list = div()
            .id("git-pr-base-scroll")
            .w_full()
            .max_h(px(320.))
            .overflow_y_scroll()
            .py(picker::list_padding_y(&theme))
            .flex()
            .flex_col();
        if locals.is_empty() {
            list = list.child(
                picker_entry(div(), &theme)
                    .text_color(theme.text_muted)
                    .child(tr!("git_panel.no_matching_branches")),
            );
        } else {
            list = list.child(branch_section_label(
                &tr!("git_panel.local_branches"),
                true,
                theme,
            ));
            for name in locals {
                let selected = current.as_deref() == Some(name.as_str());
                let branch = name.clone();
                let id = gpui::ElementId::Name(format!("git-pr-base-{name}").into());
                list = list.child(
                    picker_entry(div().id(id), &theme)
                        .cursor_pointer()
                        .when(selected, |row| {
                            row.bg(theme.selected_wash()).text_color(theme.selection_fg)
                        })
                        .when(!selected, |row| row.text_color(theme.text_secondary))
                        .lift(&theme, Lift::state(&theme).only_if(!selected))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.pr_new_base = Some(branch.clone());
                            this.close_ref_picker(cx);
                        }))
                        .child(icon(
                            "icons/branch.svg",
                            context_menu::ICON.px(&theme),
                            if selected {
                                theme.text_primary
                            } else {
                                theme.text_muted
                            },
                        ))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(name.clone()),
                        )
                        .when(selected, |row| {
                            row.child(icon(
                                "icons/check.svg",
                                context_menu::ICON.px(&theme),
                                theme.text_primary,
                            ))
                        }),
                );
            }
        }

        let menu = popover_picker(div().id("git-pr-base-menu"), &theme)
            .w(px(BRANCH_MENU_W))
            .dismiss_on_outside(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.close_ref_picker(cx);
            }))
            .child(crate::ui::field::search_field(
                self.branch_filter.clone(),
                &theme,
            ))
            .child(list);
        let menu = div()
            .absolute()
            .bottom(px(30.))
            .left(px(0.))
            .child(crate::ui::popover::popover_enter_from(
                gpui::Anchor::BottomLeft,
                "git-pr-base-in",
                menu,
                &theme,
            ));
        Some(deferred(menu).into_any_element())
    }

    /// Ask pi for an issue draft (title + body) from the optional notes field
    /// plus the repository context, falling back to a local heuristic.
    fn generate_issue_draft(&mut self, cx: &mut Context<Self>) {
        if self.issue_generating || self.issue_busy {
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        let hint = self.issue_new_hint.read(cx).text();
        let template = self
            .issue_template
            .and_then(|index| self.issue_templates.get(index))
            .cloned();
        let title_prefix = template
            .as_ref()
            .and_then(|entry| entry.title_prefix.clone());
        let provider = self.provider.clone();
        let model = self.model.clone();
        self.issue_generating = true;
        self.set_status(tr!("git_panel.generating_draft"));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let provider = (!provider.is_empty()).then_some(provider.as_str());
                    let model = (!model.is_empty()).then_some(model.as_str());
                    match issue_message::generate(
                        &cwd,
                        provider,
                        model,
                        DraftKind::Issue,
                        &hint,
                        None,
                        template.as_ref(),
                    ) {
                        Ok(draft) => draft,
                        Err(_) => issue_message::heuristic(
                            &cwd,
                            DraftKind::Issue,
                            &hint,
                            None,
                            template.as_ref(),
                        ),
                    }
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel.issue_generating = false;
                set_composer_text(
                    &panel.issue_new_title,
                    &with_title_prefix(&title_prefix, &result.title),
                    cx,
                );
                set_composer_text(&panel.issue_new_body, &result.body, cx);
                panel.set_status(tr!("git_panel.draft_ready"));
                cx.notify();
            });
        })
        .detach();
    }

    fn set_issue_state(&mut self, state: gh::IssueState, cx: &mut Context<Self>) {
        if self.issue_filter.state == state {
            return;
        }
        self.issue_filter.state = state;
        self.refresh_issues(cx);
        cx.notify();
    }

    fn apply_issue_search(&mut self, cx: &mut Context<Self>) {
        let text = self.issue_search.read(cx).text().trim().to_string();
        self.issue_filter.search = (!text.is_empty()).then_some(text);
        self.refresh_issues(cx);
        cx.notify();
    }

    fn toggle_label_menu(&mut self, target: LabelMenuTarget, cx: &mut Context<Self>) {
        let just_dismissed = self
            .label_menu_dismissed
            .take()
            .is_some_and(|(dismissed, at)| {
                dismissed == target && at.elapsed() < Duration::from_millis(200)
            });
        if !just_dismissed {
            self.label_menu = (self.label_menu != Some(target)).then_some(target);
            cx.notify();
        }
    }

    fn set_issue_label_filter(&mut self, label: Option<String>, cx: &mut Context<Self>) {
        self.issue_filter.label = label;
        self.label_menu = None;
        self.refresh_issues(cx);
        cx.notify();
    }

    fn clear_issue_filter(&mut self, cx: &mut Context<Self>) {
        self.issue_filter = gh::IssueFilter::default();
        let len = self.issue_search.read(cx).text().len();
        self.issue_search
            .update(cx, |input, cx| input.replace_range(0..len, "", cx));
        self.refresh_issues(cx);
        cx.notify();
    }

    // ── pull requests ──────────────────────────────────────────────────

    fn refresh_pulls(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd() else { return };
        self.pulls_loading = true;
        self.pulls_error = None;
        let filter = self.pr_filter.clone();
        self.spawn_data(
            cx,
            move || gh::list_pulls(&cwd, &filter),
            |panel, result, cx| {
                panel.pulls_loading = false;
                match result {
                    Ok(pulls) => panel.pulls = pulls,
                    Err(err) => panel.pulls_error = Some(err),
                }
                cx.notify();
            },
        );
    }

    /// Forget what was open in the `docs` of the page being left.
    fn close_folds(&mut self, docs: u64) {
        self.doc_folds
            .borrow_mut()
            .retain(|(_, namespace, _)| *namespace != docs);
    }

    fn open_pull(&mut self, number: u64, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd() else { return };
        if self.pr_diff.as_ref().map(|(key, _)| key.0) != Some(number) {
            self.pr_diff = None;
            self.pr_diff_open.clear();
        }
        self.github_menu = None;
        switch_comment_draft(
            &self.pr_comment,
            &mut self.pr_comment_owner,
            &mut self.pr_comment_drafts,
            number,
            cx,
        );
        // The list already carries the summary. Keep painting it while the
        // larger description/timeline request is in flight, and on failure.
        self.pr_detail = None;
        self.pr_detail_error = None;
        if self.selected_pr != Some(number) {
            self.pr_section = None;
            self.close_folds(PULL_DOCS);
        }
        self.selected_pr = Some(number);
        self.pr_request = self.pr_request.wrapping_add(1);
        let request = self.pr_request;
        self.pr_detail_loading = true;
        cx.notify();
        self.spawn_data(
            cx,
            move || gh::view_pull(&cwd, number),
            move |panel, result, cx| {
                if panel.selected_pr != Some(number) || panel.pr_request != request {
                    return;
                }
                panel.pr_detail_loading = false;
                match result {
                    Ok(pull) => {
                        panel.pr_detail = Some(pull);
                        // A refresh after new commits carries a new head:
                        // re-read the diff the open files show.
                        panel.ensure_pr_diff(cx);
                    }
                    Err(err) => {
                        panel.pr_detail_error = Some(err.clone());
                        panel.set_failure(err);
                    }
                }
                cx.notify();
            },
        );
    }

    fn close_pull_detail(&mut self, cx: &mut Context<Self>) {
        self.selected_pr = None;
        self.pr_detail_loading = false;
        self.pr_detail_error = None;
        self.pr_detail = None;
        self.pr_new_open = false;
        cx.notify();
    }

    /// Run a PR mutation off-thread, then reload the list and any open detail.
    fn run_pr_op<F>(&mut self, work: F, cx: &mut Context<Self>)
    where
        F: FnOnce() -> Result<String, String> + Send + 'static,
    {
        self.pr_busy = true;
        self.checks_rerunning = false;
        cx.notify();
        self.spawn_data(cx, work, |panel, result, cx| {
            panel.pr_busy = false;
            panel.checks_rerunning = false;
            match result {
                Ok(note) => {
                    panel.clear_failure();
                    panel.set_status(note);
                }
                Err(err) => panel.set_failure(err),
            }
            if panel.tab == GitTab::Pulls {
                panel.refresh_pulls(cx);
            }
            if let Some(number) = panel.pr_detail.as_ref().map(|pull| pull.number) {
                panel.open_pull(number, cx);
            }
            cx.notify();
        });
    }

    fn comment_pull(&mut self, cx: &mut Context<Self>) {
        let Some(number) = self.pr_detail.as_ref().map(|pull| pull.number) else {
            return;
        };
        let body = self.pr_comment.read(cx).text();
        if body.trim().is_empty() {
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        self.pr_comment.update(cx, |input, cx| input.clear(cx));
        self.run_pr_op(move || gh::comment_pull(&cwd, number, &body), cx);
    }

    fn review_pull(&mut self, action: gh::ReviewAction, cx: &mut Context<Self>) {
        let Some(number) = self.pr_detail.as_ref().map(|pull| pull.number) else {
            return;
        };
        let body = self.pr_comment.read(cx).text();
        let Some(cwd) = self.cwd() else { return };
        self.pr_comment.update(cx, |input, cx| input.clear(cx));
        self.run_pr_op(
            move || gh::review_pull(&cwd, number, action, Some(&body)),
            cx,
        );
    }

    /// Confirm the merge first; the popup carries the chosen method.
    fn request_merge_pull(&mut self, cx: &mut Context<Self>) {
        let Some(number) = self.pr_detail.as_ref().map(|pull| pull.number) else {
            return;
        };
        self.pending_confirm = Some(PendingConfirm::MergePull {
            number,
            method: self.pr_merge_method,
            delete_branch: self.pr_delete_branch,
        });
        cx.notify();
    }

    fn toggle_pull_state(&mut self, cx: &mut Context<Self>) {
        let Some(pull) = self.pr_detail.as_ref() else {
            return;
        };
        let (number, open) = (pull.number, pull.is_open());
        let Some(cwd) = self.cwd() else { return };
        self.run_pr_op(
            move || {
                if open {
                    gh::close_pull(&cwd, number)
                } else {
                    gh::reopen_pull(&cwd, number)
                }
            },
            cx,
        );
    }

    fn checkout_pull(&mut self, cx: &mut Context<Self>) {
        let Some(number) = self.pr_detail.as_ref().map(|pull| pull.number) else {
            return;
        };
        // `gh pr checkout` rewrites the worktree; never run it dirty or
        // mid-operation.
        if self.git_operation.is_some() || !self.staged.is_empty() || !self.unstaged.is_empty() {
            self.set_failure(tr!("git_panel.checkout_dirty"));
            cx.notify();
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        self.run_pr_op(move || gh::checkout_pull(&cwd, number), cx);
    }

    fn create_pull(&mut self, cx: &mut Context<Self>) {
        let title = self.pr_new_title.read(cx).text().trim().to_string();
        if title.is_empty() {
            self.set_failure(tr!("git_panel.pr_title_required"));
            cx.notify();
            return;
        }
        let body = self.pr_new_body.read(cx).text();
        let base = self.pr_new_base.clone().unwrap_or_default();
        let draft = self.pr_new_draft;
        let labels = self
            .pr_template
            .and_then(|index| self.pr_templates.get(index))
            .map(|template| template.labels.clone())
            .unwrap_or_default();
        let Some(cwd) = self.cwd() else { return };
        // `gh pr create` runs without prompts, so it cannot offer to push an
        // unpublished branch itself: publish (no upstream) or push (ahead)
        // first. A push failure lands in the failure banner like any push.
        let needs_push = self.ahead_behind.is_none_or(|(ahead, _)| ahead > 0);
        self.pr_busy = true;
        cx.notify();
        self.spawn_data(
            cx,
            move || {
                if needs_push {
                    git::push(&cwd)?;
                }
                gh::create_pull(&cwd, &title, &body, &base, draft, &labels)
            },
            |panel, result, cx| {
                panel.pr_busy = false;
                match result {
                    Ok(url) => {
                        panel.clear_failure();
                        panel.set_status(tr!("git_panel.pr_created"));
                        panel.pr_new_open = false;
                        panel.pr_new_title.update(cx, |input, cx| input.clear(cx));
                        panel.pr_new_body.update(cx, |input, cx| input.clear(cx));
                        panel.pr_new_hint.update(cx, |input, cx| input.clear(cx));
                        if let Some(number) = url.rsplit('/').next().and_then(|n| n.parse().ok()) {
                            panel.open_pull(number, cx);
                        }
                    }
                    Err(err) => panel.set_failure(err),
                }
                panel.refresh_pulls(cx);
                // The push above may have set the upstream or cleared `ahead`,
                // and the branch now has a pull request to show.
                panel.github_meta_at = None;
                panel.refresh_branch(cx);
                cx.notify();
            },
        );
    }

    /// Ask pi for a pull-request draft from the optional notes field plus the
    /// branch's commits and diff against the chosen base.
    fn generate_pull_draft(&mut self, cx: &mut Context<Self>) {
        if self.pr_generating || self.pr_busy {
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        let hint = self.pr_new_hint.read(cx).text();
        let base = self.pr_new_base.clone();
        let template = self
            .pr_template
            .and_then(|index| self.pr_templates.get(index))
            .cloned();
        let title_prefix = template
            .as_ref()
            .and_then(|entry| entry.title_prefix.clone());
        let provider = self.provider.clone();
        let model = self.model.clone();
        self.pr_generating = true;
        self.set_status(tr!("git_panel.generating_draft"));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let provider = (!provider.is_empty()).then_some(provider.as_str());
                    let model = (!model.is_empty()).then_some(model.as_str());
                    match issue_message::generate(
                        &cwd,
                        provider,
                        model,
                        DraftKind::PullRequest,
                        &hint,
                        base.as_deref(),
                        template.as_ref(),
                    ) {
                        Ok(draft) => draft,
                        Err(_) => issue_message::heuristic(
                            &cwd,
                            DraftKind::PullRequest,
                            &hint,
                            base.as_deref(),
                            template.as_ref(),
                        ),
                    }
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel.pr_generating = false;
                set_composer_text(
                    &panel.pr_new_title,
                    &with_title_prefix(&title_prefix, &result.title),
                    cx,
                );
                set_composer_text(&panel.pr_new_body, &result.body, cx);
                panel.set_status(tr!("git_panel.draft_ready"));
                cx.notify();
            });
        })
        .detach();
    }

    fn set_pr_state(&mut self, state: gh::PrState, cx: &mut Context<Self>) {
        if self.pr_filter.state == state {
            return;
        }
        self.pr_filter.state = state;
        self.refresh_pulls(cx);
        cx.notify();
    }

    fn apply_pr_search(&mut self, cx: &mut Context<Self>) {
        let text = self.pr_search.read(cx).text().trim().to_string();
        self.pr_filter.search = (!text.is_empty()).then_some(text);
        self.refresh_pulls(cx);
        cx.notify();
    }

    fn clear_pr_filter(&mut self, cx: &mut Context<Self>) {
        self.pr_filter = gh::PrFilter::default();
        let len = self.pr_search.read(cx).text().len();
        self.pr_search
            .update(cx, |input, cx| input.replace_range(0..len, "", cx));
        self.refresh_pulls(cx);
        cx.notify();
    }

    /// The default base branch for a new PR (`main`/`master` when present).
    fn default_base(&self) -> String {
        for candidate in ["main", "master"] {
            if self.refs.iter().any(|entry| entry.name == candidate) {
                return candidate.to_string();
            }
        }
        self.refs
            .iter()
            .find(|entry| {
                entry.kind == git::RefKind::Branch
                    && Some(entry.name.as_str()) != self.branch.as_deref()
            })
            .map(|entry| entry.name.clone())
            .unwrap_or_else(|| "main".to_string())
    }

    fn refresh_history(&mut self, cx: &mut Context<Self>) {
        self.history_loading = true;
        self.history_error = None;
        let limit = self.history.len().max(HISTORY_PAGE) + HISTORY_PAGE;
        let filter = self.history_filter.clone();
        if let Some(host) = self.remote.clone() {
            if cfg!(test) {
                self.history_loading = false;
                return;
            }
            let password = self.remote_password.clone();
            let generation = self.remote_generation;
            cx.spawn(async move |this, cx| {
                let host_for_read = host.clone();
                let secret = password.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        crate::remote_hosts::git_history(
                            &host_for_read,
                            secret.as_deref(),
                            &filter,
                            limit,
                            0,
                        )
                    })
                    .await;
                let _ = this.update(cx, |panel, cx| {
                    if !panel.remote_reply_current(&host, generation) {
                        return;
                    }
                    panel.history_loading = false;
                    match result {
                        Ok(commits) => panel.history = commits,
                        Err(err) => panel.history_error = Some(err),
                    }
                    cx.notify();
                });
            })
            .detach();
            cx.notify();
            return;
        }
        let Some(cwd) = self.cwd() else {
            return;
        };
        self.spawn_data(
            cx,
            move || git::history_filtered(&cwd, &filter, limit, 0),
            |panel, result, cx| {
                panel.history_loading = false;
                match result {
                    Ok(commits) => panel.history = commits,
                    Err(err) => panel.history_error = Some(err),
                }
                cx.notify();
            },
        );
    }

    // ── keyboard list ──────────────────────────────────────────────────

    /// Make a tab's scroller the keyboard list: it carries the `GitList`
    /// context and focus, answers the cursor actions, and takes focus when
    /// clicked so the keys that follow land here.
    fn keyboard_list(&self, el: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        el.track_focus(&self.list_focus)
            .key_context("GitList")
            .track_scroll(&self.list_scroll)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    window.focus(&this.list_focus, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &crate::GitListPrev, _, cx| {
                this.move_list_cursor(|ix, _| ix.saturating_sub(1), cx)
            }))
            .on_action(cx.listener(|this, _: &crate::GitListNext, _, cx| {
                this.move_list_cursor(|ix, _| ix + 1, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::GitListHome, _, cx| {
                this.move_list_cursor(|_, _| 0, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::GitListEnd, _, cx| {
                this.move_list_cursor(|_, len| len.saturating_sub(1), cx)
            }))
            .on_action(
                cx.listener(|this, _: &crate::GitListConfirm, _, cx| this.open_list_cursor(cx)),
            )
    }

    /// Rows in the active tab's keyboard list.
    fn list_len(&self) -> usize {
        match self.tab {
            GitTab::History => self.history.len(),
            GitTab::Graph => self.graph.len(),
            GitTab::Issues => self.issues.len(),
            GitTab::Pulls => self.pulls.len(),
            GitTab::Changes | GitTab::Stashes | GitTab::Actions => 0,
        }
    }

    /// The open row of the active list, where a fresh cursor starts.
    fn list_selected_index(&self) -> Option<usize> {
        match self.tab {
            GitTab::History => {
                let hash = self.selected_commit.as_deref()?;
                self.history.iter().position(|commit| commit.hash == hash)
            }
            GitTab::Graph => {
                let hash = self.selected_commit.as_deref()?;
                self.graph.iter().position(|row| row.commit.hash == hash)
            }
            GitTab::Issues => {
                let number = self.selected_issue?;
                self.issues.iter().position(|issue| issue.number == number)
            }
            GitTab::Pulls => {
                let number = self.selected_pr?;
                self.pulls.iter().position(|pull| pull.number == number)
            }
            GitTab::Changes | GitTab::Stashes | GitTab::Actions => None,
        }
    }

    /// Whether row `ix` carries the keyboard cursor, drawn only while the list
    /// has focus so a pointer user never sees a stale one.
    fn list_cursor_at(&self, ix: usize) -> bool {
        self.list_focused && self.list_cursor == Some(ix)
    }

    /// Step the cursor. `step` gets the current row (the open row, or the
    /// first, on a fresh cursor) and the row count; the result is clamped, and
    /// the row is scrolled into view.
    fn move_list_cursor(&mut self, step: impl Fn(usize, usize) -> usize, cx: &mut Context<Self>) {
        let len = self.list_len();
        if len == 0 {
            self.list_cursor = None;
            return;
        }
        let next = match self.list_cursor.or_else(|| self.list_selected_index()) {
            Some(current) => step(current.min(len - 1), len),
            // A fresh cursor lands on the first row rather than skipping it.
            None => 0,
        }
        .min(len - 1);
        self.list_cursor = Some(next);
        self.list_scroll.scroll_to_item(next);
        cx.notify();
    }

    /// Enter: open (or, for a commit, expand/collapse) the row under the cursor.
    fn open_list_cursor(&mut self, cx: &mut Context<Self>) {
        let Some(ix) = self.list_cursor.filter(|&ix| ix < self.list_len()) else {
            return;
        };
        match self.tab {
            GitTab::History => {
                let hash = self.history[ix].hash.clone();
                self.toggle_commit(hash, cx);
            }
            GitTab::Graph => {
                let hash = self.graph[ix].commit.hash.clone();
                self.toggle_commit(hash, cx);
            }
            GitTab::Issues => {
                let number = self.issues[ix].number;
                self.open_issue(number, cx);
            }
            GitTab::Pulls => {
                let number = self.pulls[ix].number;
                self.open_pull(number, cx);
            }
            GitTab::Changes | GitTab::Stashes | GitTab::Actions => {}
        }
    }

    /// The list's focus handle when the active tab has a keyboard list, so a
    /// tab shortcut can land on it.
    pub fn list_focus_handle(&self) -> Option<FocusHandle> {
        matches!(
            self.tab,
            GitTab::History | GitTab::Graph | GitTab::Issues | GitTab::Pulls
        )
        .then(|| self.list_focus.clone())
    }

    /// Expand or collapse a commit's detail panel.
    fn toggle_commit(&mut self, hash: String, cx: &mut Context<Self>) {
        self.history_menu = None;
        self.history_menu_dismissed = None;
        if self.selected_commit.as_deref() == Some(hash.as_str()) {
            self.selected_commit = None;
            self.commit_detail = None;
            cx.notify();
            return;
        }
        self.selected_commit = Some(hash.clone());
        self.commit_detail = None;
        self.commit_detail_loading = true;
        self.file_menu = None;
        cx.notify();
        if let Some(host) = self.remote.clone() {
            let password = self.remote_password.clone();
            if cfg!(test) {
                self.commit_detail_loading = false;
                return;
            }
            let generation = self.remote_generation;
            cx.spawn(async move |this, cx| {
                let host_for_read = host.clone();
                let secret = password.clone();
                let rev = hash.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        crate::remote_hosts::git_commit_detail(
                            &host_for_read,
                            secret.as_deref(),
                            &rev,
                        )
                    })
                    .await;
                let _ = this.update(cx, |panel, cx| {
                    if !panel.remote_reply_current(&host, generation) {
                        return;
                    }
                    panel.commit_detail_loading = false;
                    match result {
                        Ok(detail) => panel.commit_detail = Some(detail),
                        Err(err) => panel.set_failure(err),
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        self.load_commit_github(hash.clone(), cwd.clone(), cx);
        self.spawn_data(
            cx,
            move || git::commit_detail(&cwd, &hash),
            |panel, result, cx| {
                panel.commit_detail_loading = false;
                match result {
                    Ok(detail) => panel.commit_detail = Some(detail),
                    Err(err) => panel.set_failure(err),
                }
                cx.notify();
            },
        );
    }

    /// Ask GitHub which pull requests carry `hash` and how its checks went.
    /// Only for a GitHub remote with a signed-in `gh`; anywhere else the card
    /// simply has no GitHub section, rather than a section that cannot load.
    fn load_commit_github(&mut self, hash: String, cwd: PathBuf, cx: &mut Context<Self>) {
        if !self.gh_installed || !self.gh_authenticated {
            return;
        }
        let Some(remote) = self
            .remote_web
            .as_ref()
            .filter(|remote| remote.forge == git::Forge::Github)
        else {
            return;
        };
        let (owner, name) = (remote.owner.clone(), remote.name.clone());
        let previous = match self.commit_github.remove(&hash) {
            Some(CommitGithubState::Ready(info) | CommitGithubState::Loading(Some(info))) => {
                Some(info)
            }
            _ => None,
        };
        self.commit_github
            .insert(hash.clone(), CommitGithubState::Loading(previous));
        self.spawn_data(
            cx,
            {
                let hash = hash.clone();
                move || gh::commit_github(&cwd, &owner, &name, &hash)
            },
            move |panel, result, cx| {
                let state = match result {
                    Ok(info) => CommitGithubState::Ready(info),
                    Err(err) => CommitGithubState::Failed(err),
                };
                panel.commit_github.insert(hash, state);
                cx.notify();
            },
        );
    }

    /// Open one of a commit's pull requests on the Pull requests tab.
    fn open_commit_pull(&mut self, number: u64, cx: &mut Context<Self>) {
        self.set_tab(5, cx);
        self.open_pull(number, cx);
    }

    /// Filter History to one path. `follow` tracks renames — that is the
    /// "File history" action.
    fn filter_history_path(&mut self, path: String, follow: bool, cx: &mut Context<Self>) {
        self.history_filter.path = Some(path);
        self.history_filter.follow = follow;
        self.selected_commit = None;
        self.commit_detail = None;
        self.history_menu = None;
        self.file_menu = None;
        self.refresh_history(cx);
        cx.notify();
    }

    fn filter_history_author(&mut self, author: String, cx: &mut Context<Self>) {
        self.history_filter.author = Some(author);
        self.selected_commit = None;
        self.commit_detail = None;
        self.history_menu = None;
        self.refresh_history(cx);
        cx.notify();
    }

    fn toggle_all_branches(&mut self, cx: &mut Context<Self>) {
        self.history_filter.all_branches = !self.history_filter.all_branches;
        self.refresh_history(cx);
        cx.notify();
    }

    /// Toggle a History filter dropdown, respecting the outside-dismiss guard
    /// so the click-through after a dismissal cannot reopen the same menu.
    fn toggle_history_menu(&mut self, menu: HistoryMenu, cx: &mut Context<Self>) {
        let swallowed = self.history_menu_dismissed.is_some_and(|(dismissed, at)| {
            dismissed == menu && at.elapsed() < crate::ui::popover::CLICK_THROUGH
        });
        if swallowed {
            self.history_menu_dismissed = None;
        } else if self.history_menu == Some(menu) {
            self.history_menu = None;
        } else {
            self.open_history_menu(menu);
        }
        cx.notify();
    }

    /// Open a History dropdown with the filter in force highlighted, or its
    /// first row.
    fn open_history_menu(&mut self, menu: HistoryMenu) {
        let Some(rows) = self.history_menu_rows(menu) else {
            return;
        };
        let active = match menu {
            HistoryMenu::Author => self.history_filter.author.as_ref(),
            HistoryMenu::Path => self.history_filter.path.as_ref(),
        };
        self.history_menu = Some(menu);
        self.history_menu_dismissed = None;
        self.history_menu_cursor = active
            .and_then(|active| rows.iter().position(|row| row == active))
            .unwrap_or(0);
        self.history_menu_scroll.scroll_to_item(self.history_menu_cursor);
    }

    /// What a History dropdown lists; `None` while it cannot open.
    fn history_menu_rows(&self, menu: HistoryMenu) -> Option<Vec<String>> {
        match menu {
            HistoryMenu::Author => Some(self.history_authors()),
            HistoryMenu::Path => self.history_paths(),
        }
    }

    /// Up / Down on a History filter: open its menu, or move the highlight,
    /// wrapping at both ends.
    fn step_history_menu(&mut self, menu: HistoryMenu, forward: bool, cx: &mut Context<Self>) {
        if self.history_menu != Some(menu) {
            self.open_history_menu(menu);
        } else {
            let len = self.history_menu_rows(menu).map_or(0, |rows| rows.len());
            if len > 0 {
                let step = if forward { 1 } else { len - 1 };
                self.history_menu_cursor = (self.history_menu_cursor.min(len - 1) + step) % len;
                self.history_menu_scroll.scroll_to_item(self.history_menu_cursor);
            }
        }
        cx.notify();
    }

    /// Enter on a History filter: open its menu, or pick the highlighted row.
    fn confirm_history_menu(&mut self, menu: HistoryMenu, cx: &mut Context<Self>) {
        if self.history_menu != Some(menu) {
            self.open_history_menu(menu);
            cx.notify();
            return;
        }
        let row = self
            .history_menu_rows(menu)
            .and_then(|rows| rows.into_iter().nth(self.history_menu_cursor));
        if let Some(row) = row {
            self.pick_history_row(menu, row, cx);
        }
    }

    fn pick_history_row(&mut self, menu: HistoryMenu, row: String, cx: &mut Context<Self>) {
        self.history_menu = None;
        self.history_menu_dismissed = None;
        match menu {
            HistoryMenu::Author => self.filter_history_author(row, cx),
            HistoryMenu::Path => self.filter_history_path(row, true, cx),
        }
    }

    fn history_menu_focus(&self, menu: HistoryMenu) -> &FocusHandle {
        match menu {
            HistoryMenu::Author => &self.history_author_focus,
            HistoryMenu::Path => &self.history_path_focus,
        }
    }

    /// The keys a History filter answers while its trigger holds focus. Escape
    /// and Tab go on to the page when there is no menu to close, and Tab also
    /// after closing one.
    fn history_filter_keys(
        &self,
        menu: HistoryMenu,
        trigger: AnyElement,
        popup: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .relative()
            .flex_none()
            .key_context("Picker")
            .on_action(cx.listener(move |this, _: &crate::PickerSelectNext, _, cx| {
                this.step_history_menu(menu, true, cx)
            }))
            .on_action(cx.listener(move |this, _: &crate::PickerSelectPrev, _, cx| {
                this.step_history_menu(menu, false, cx)
            }))
            .on_action(cx.listener(move |this, _: &crate::PickerConfirm, _, cx| {
                this.confirm_history_menu(menu, cx)
            }))
            .on_action(cx.listener(move |this, _: &crate::PickerCancel, _, cx| {
                if this.history_menu.take().is_none() {
                    cx.propagate();
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::FocusNext, _, cx| {
                this.history_menu = None;
                cx.notify();
                cx.propagate();
            }))
            .on_action(cx.listener(|this, _: &crate::FocusPrev, _, cx| {
                this.history_menu = None;
                cx.notify();
                cx.propagate();
            }))
            .child(trigger)
            .children(popup)
            .into_any_element()
    }

    fn dismiss_history_menu(&mut self, menu: HistoryMenu, cx: &mut Context<Self>) {
        self.history_menu = None;
        self.history_menu_dismissed = Some((menu, Instant::now()));
        cx.notify();
    }

    /// The unique authors in the loaded History, in first-seen order.
    fn history_authors(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut authors = Vec::new();
        for commit in &self.history {
            let author = commit.author.trim();
            if !author.is_empty() && seen.insert(author.to_string()) {
                authors.push(author.to_string());
            }
        }
        authors
    }

    /// The current commit's file paths when its detail is loaded for the
    /// selected commit; `None` while no commit / detail is ready.
    fn history_paths(&self) -> Option<Vec<String>> {
        let hash = self.selected_commit.as_deref()?;
        let detail = self.commit_detail.as_ref().filter(|detail| detail.hash == hash)?;
        Some(detail.files.iter().map(|file| file.path.clone()).collect())
    }

    /// Enter in History's search: filter by commit message, or drop the
    /// filter when the field is empty.
    fn apply_history_search(&mut self, cx: &mut Context<Self>) {
        let text = self.history_search.read(cx).text().trim().to_string();
        self.history_filter.grep = (!text.is_empty()).then_some(text);
        self.history_menu = None;
        self.history_menu_dismissed = None;
        self.refresh_history(cx);
        cx.notify();
    }

    fn clear_history_filter(&mut self, cx: &mut Context<Self>) {
        let len = self.history_search.read(cx).text().len();
        self.history_search
            .update(cx, |input, cx| input.replace_range(0..len, "", cx));
        self.history_filter = git::HistoryFilter::default();
        self.selected_commit = None;
        self.commit_detail = None;
        self.history_menu = None;
        self.history_menu_dismissed = None;
        self.refresh_history(cx);
        cx.notify();
    }

    /// Reveal a workspace-relative path in the OS file manager.
    fn reveal_path(&self, path: &str) {
        let Some(base) = self
            .workspace
            .clone()
            .or_else(|| std::env::current_dir().ok())
        else {
            return;
        };
        crate::platform::reveal_in_file_manager(&base.join(path));
    }

    fn open_file_menu(&mut self, path: String, hash: String, cx: &mut Context<Self>) {
        self.file_menu = Some((path, hash));
        cx.notify();
    }

    fn close_file_menu(&mut self, cx: &mut Context<Self>) {
        if self.file_menu.take().is_some() {
            cx.notify();
        }
    }

    /// Fetch the all-branches graph. Grows the window by a page each call, the
    /// same way History does, so "Load more" deepens the graph.
    fn refresh_graph(&mut self, cx: &mut Context<Self>) {
        self.graph_loading = true;
        self.graph_error = None;
        let limit = self.graph.len().max(HISTORY_PAGE) + HISTORY_PAGE;
        let all_refs = self.graph_all_refs;
        if let Some(host) = self.remote.clone() {
            if cfg!(test) {
                self.graph_loading = false;
                return;
            }
            let password = self.remote_password.clone();
            let generation = self.remote_generation;
            cx.spawn(async move |this, cx| {
                let host_for_read = host.clone();
                let secret = password.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        crate::remote_hosts::git_graph(
                            &host_for_read,
                            secret.as_deref(),
                            limit,
                            all_refs,
                        )
                    })
                    .await;
                let _ = this.update(cx, |panel, cx| {
                    if !panel.remote_reply_current(&host, generation) {
                        return;
                    }
                    panel.graph_loading = false;
                    match result {
                        Ok(rows) => panel.graph = rows,
                        Err(err) => panel.graph_error = Some(err),
                    }
                    cx.notify();
                });
            })
            .detach();
            cx.notify();
            return;
        }
        let Some(cwd) = self.cwd() else {
            return;
        };
        self.spawn_data(
            cx,
            move || {
                let commits = git::graph_history(&cwd, limit, all_refs)?;
                Ok(git::layout_graph(&commits))
            },
            |panel, result, cx| {
                panel.graph_loading = false;
                match result {
                    Ok(rows) => panel.graph = rows,
                    Err(err) => panel.graph_error = Some(err),
                }
                cx.notify();
            },
        );
    }

    /// Run blocking Git work off-thread and apply the result on the UI thread.
    fn spawn_data<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> Result<T, String> + Send + 'static,
        apply: impl FnOnce(&mut Self, Result<T, String>, &mut Context<Self>) + Send + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { work() }).await;
            let _ = this.update(cx, |panel, cx| apply(panel, result, cx));
        })
        .detach();
    }

    // ── staging actions ────────────────────────────────────────────────

    fn stage(&mut self, path: String, cx: &mut Context<Self>) {
        if let Some(host) = self.remote.clone() {
            let paths = vec![path];
            let password = self.remote_password.clone();
            self.spawn_data(
                cx,
                move || {
                    crate::remote_hosts::stage_paths(&host, password.as_deref(), &paths, true)
                        .map_err(|failure| {
                            crate::app::remote_providers_ui::failure_text(failure, &host)
                        })?
                        .map(|_| ())
                        .map_err(|failure| failure.text())
                },
                |panel, result, cx| panel.after_git(result, &tr!("git_panel.staged"), cx),
            );
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        self.spawn_data(
            cx,
            move || git::stage_paths(&cwd, &[path]),
            |panel, result, cx| panel.after_git(result, &tr!("git_panel.staged"), cx),
        );
    }

    fn unstage(&mut self, path: String, cx: &mut Context<Self>) {
        if let Some(host) = self.remote.clone() {
            let paths = vec![path];
            let password = self.remote_password.clone();
            self.spawn_data(
                cx,
                move || {
                    crate::remote_hosts::stage_paths(&host, password.as_deref(), &paths, false)
                        .map_err(|failure| {
                            crate::app::remote_providers_ui::failure_text(failure, &host)
                        })?
                        .map(|_| ())
                        .map_err(|failure| failure.text())
                },
                |panel, result, cx| panel.after_git(result, &tr!("git_panel.unstaged"), cx),
            );
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        self.spawn_data(
            cx,
            move || git::unstage_paths(&cwd, &[path]),
            |panel, result, cx| panel.after_git(result, &tr!("git_panel.unstaged"), cx),
        );
    }

    fn stage_all(&mut self, cx: &mut Context<Self>) {
        if let Some(host) = self.remote.clone() {
            let password = self.remote_password.clone();
            self.spawn_data(
                cx,
                move || {
                    crate::remote_hosts::stage_all(&host, password.as_deref(), true)
                        .map_err(|failure| {
                            crate::app::remote_providers_ui::failure_text(failure, &host)
                        })?
                        .map(|_| ())
                        .map_err(|failure| failure.text())
                },
                |panel, result, cx| panel.after_git(result, &tr!("git_panel.staged_all"), cx),
            );
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        self.spawn_data(
            cx,
            move || git::stage_all(&cwd),
            |panel, result, cx| panel.after_git(result, &tr!("git_panel.staged_all"), cx),
        );
    }

    fn unstage_all(&mut self, cx: &mut Context<Self>) {
        if let Some(host) = self.remote.clone() {
            let password = self.remote_password.clone();
            self.spawn_data(
                cx,
                move || {
                    crate::remote_hosts::stage_all(&host, password.as_deref(), false)
                        .map_err(|failure| {
                            crate::app::remote_providers_ui::failure_text(failure, &host)
                        })?
                        .map(|_| ())
                        .map_err(|failure| failure.text())
                },
                |panel, result, cx| panel.after_git(result, &tr!("git_panel.unstaged_all"), cx),
            );
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        self.spawn_data(
            cx,
            move || git::unstage_all(&cwd),
            |panel, result, cx| panel.after_git(result, &tr!("git_panel.unstaged_all"), cx),
        );
    }

    fn discard(&mut self, path: String, cx: &mut Context<Self>) {
        if let Some(host) = self.remote.clone() {
            let paths = vec![path];
            let password = self.remote_password.clone();
            self.pending_discard = None;
            self.spawn_data(
                cx,
                move || {
                    crate::remote_hosts::discard_paths(&host, password.as_deref(), &paths)
                        .map_err(|failure| {
                            crate::app::remote_providers_ui::failure_text(failure, &host)
                        })?
                        .map(|_| ())
                        .map_err(|failure| failure.text())
                },
                |panel, result, cx| {
                    panel.after_git(result, &tr!("git_panel.discarded_changes"), cx)
                },
            );
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        self.pending_discard = None;
        self.spawn_data(
            cx,
            move || git::discard_paths(&cwd, &[path]),
            |panel, result, cx| panel.after_git(result, &tr!("git_panel.discarded_changes"), cx),
        );
    }

    /// Discard every unstaged change in the working tree; staged changes stay.
    fn discard_all_changes(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.operation_busy {
            return;
        }
        if let Some(host) = self.remote.clone() {
            let password = self.remote_password.clone();
            self.pending_discard = None;
            self.spawn_data(
                cx,
                move || {
                    crate::remote_hosts::discard_paths(&host, password.as_deref(), &[])
                        .map_err(|failure| {
                            crate::app::remote_providers_ui::failure_text(failure, &host)
                        })?
                        .map(|_| ())
                        .map_err(|failure| failure.text())
                },
                |panel, result, cx| {
                    panel.after_git(result, &tr!("git_panel.discarded_changes"), cx)
                },
            );
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        self.pending_discard = None;
        self.spawn_data(
            cx,
            move || git::discard_unstaged(&cwd),
            |panel, result, cx| panel.after_git(result, &tr!("git_panel.discarded_changes"), cx),
        );
    }

    /// Initialize Git in the workspace, then load the page as a repository.
    fn init_repository(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd() else { return };
        if self.init_busy {
            return;
        }
        self.init_busy = true;
        cx.notify();
        self.spawn_data(
            cx,
            move || git::init_repository(&cwd),
            |panel, result, cx| {
                panel.init_busy = false;
                if result.is_ok() {
                    panel.not_a_repo = false;
                }
                panel.after_git(result, &tr!("git_panel.repo_initialized"), cx);
            },
        );
    }

    /// The page body outside a repository: what is wrong and the one action
    /// that fixes it.
    fn not_a_repo_state(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let folder = self.folder_label();
        let detail = tr!("git_panel.not_a_repo_detail", folder = folder);
        // Initializing a repository is a local action: offer it only when this
        // page describes this Mac.
        let init = (self.remote.is_none()).then(|| {
            Button::new("git-init-repository", ButtonVariant::Primary)
                .label(if self.init_busy {
                    tr!("git_panel.initializing")
                } else {
                    tr!("git_panel.init_repo")
                })
                .icon("icons/git-commit.svg")
                .disabled(self.init_busy)
                .on_click(
                    &theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.init_repository(cx)),
                )
                .into_any_element()
        });
        empty_state_with_action(
            theme,
            "icons/sidebar-git.svg",
            &tr!("git_panel.fail_not_a_repo"),
            Some(&detail),
            EmptyFill::Grow,
            init,
        )
    }

    /// A tab that is not host-backed yet, said plainly rather than filled with
    /// this Mac's data while the session runs on a host.
    fn host_tab_unavailable(&self, theme: Theme) -> AnyElement {
        let host = self
            .remote
            .as_ref()
            .map(|host| host.name.clone())
            .unwrap_or_default();
        div()
            .debug_selector(|| "git-host-tab-unavailable".to_string())
            .flex_1()
            .min_h_0()
            .child(empty_state_with_action(
                theme,
                "icons/server-stack.svg",
                &tr!("git_panel.host_tab_title"),
                Some(&tr!("git_panel.host_tab_detail", host = host)),
                EmptyFill::Grow,
                None,
            ))
            .into_any_element()
    }

    fn after_git(&mut self, result: Result<(), String>, success: &str, cx: &mut Context<Self>) {
        // Staging/discard failures are not commit-bar actions, so a stale
        // Retry from an earlier push/pull must not linger.
        self.last_action = None;
        match result {
            Ok(()) => {
                self.clear_failure();
                self.set_status(success);
            }
            Err(err) => self.set_failure(err),
        }
        self.refresh_status(cx);
        self.refresh_branch(cx);
        if self.tab == GitTab::History {
            self.refresh_history(cx);
        }
        cx.notify();
    }

    fn set_status(&mut self, message: impl Into<String>) {
        self.status = Some((message.into(), Instant::now()));
    }

    /// Record a Git failure so it survives on the page until dismissed or a
    /// later action succeeds. The raw stderr is classified into a readable
    /// title; both it and the full output are shown (and copyable).
    fn set_failure(&mut self, raw: impl Into<String>) {
        let raw = raw.into();
        self.failure = Some(ActionError::from_raw(&raw));
        // The transient success line and the failure banner never co-exist.
        self.status = None;
    }

    fn clear_failure(&mut self) {
        self.failure = None;
    }

    // ── commit flow ────────────────────────────────────────────────────

    fn on_commit(&mut self, action: GitAction, cx: &mut Context<Self>) {
        // The same gate the commit buttons get from `can_commit`: no work in
        // flight and something to commit. Cmd/Ctrl+Enter reaches this without
        // a disabled button in the way.
        if self.pending.is_some() || self.generating || self.operation_busy {
            return;
        }
        let can_commit =
            !self.staged.is_empty() || (self.include_unstaged && !self.unstaged.is_empty());
        if !can_commit {
            return;
        }
        let message = self.message.read(cx).text();
        if message.trim().is_empty() && self.remote.is_some() {
            // Generation reads the diff on this Mac; a host checkout needs a
            // written message until a host-backed path exists.
            self.set_failure(tr!("remote_git.message_required"));
            cx.notify();
        } else if message.trim().is_empty() {
            self.request_generate(PendingAfterStage::Commit(action), cx);
        } else {
            self.run_git_action(action, Some(message), cx);
        }
    }

    /// The Generate button (and blank-message commits): produce a message.
    fn generate(&mut self, cx: &mut Context<Self>) {
        self.request_generate(PendingAfterStage::Generate, cx);
    }

    /// Generate a message, first asking to stage unstaged changes when there
    /// are any and the user has not already opted into including them.
    fn request_generate(&mut self, pending: PendingAfterStage, cx: &mut Context<Self>) {
        // Generation reads and stages through this Mac's folder; on a host
        // page say so instead of doing nothing.
        if self.remote.is_some() {
            self.set_failure(tr!("remote_git.generate_unavailable"));
            cx.notify();
            return;
        }
        if !self.unstaged.is_empty() && !self.include_unstaged {
            self.stage_prompt = Some(pending);
            cx.notify();
            return;
        }
        self.perform_pending(pending, cx);
    }

    fn perform_pending(&mut self, pending: PendingAfterStage, cx: &mut Context<Self>) {
        match pending {
            PendingAfterStage::Generate => self.generate_then(None, cx),
            PendingAfterStage::Commit(action) => self.generate_then(Some(action), cx),
        }
    }

    /// Prompt choice: stage every change, then run the pending generate.
    fn stage_all_and_generate(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.stage_prompt.take() else {
            return;
        };
        let Some(cwd) = self.cwd() else { return };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { git::stage_all(&cwd) })
                .await;
            let _ = this.update(cx, |panel, cx| {
                match result {
                    Ok(()) => {
                        panel.clear_failure();
                        panel.set_status(tr!("git_panel.staged_all_changes"));
                        panel.refresh_status(cx);
                        panel.perform_pending(pending, cx);
                    }
                    Err(err) => panel.set_failure(err),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Prompt choice: generate from whatever is already staged.
    fn generate_from_staged(&mut self, cx: &mut Context<Self>) {
        if let Some(pending) = self.stage_prompt.take() {
            self.perform_pending(pending, cx);
        }
        cx.notify();
    }

    /// Dismiss the active modal (stage prompt, confirm, or branch prompt).
    pub fn dismiss_modal(&mut self, cx: &mut Context<Self>) {
        let stage = self.stage_prompt.take().is_some();
        let confirm = self.pending_confirm.take().is_some();
        let branch = self.branch_prompt.take().is_some();
        if stage || confirm || branch {
            cx.notify();
        }
    }

    pub fn has_modal(&self) -> bool {
        self.stage_prompt.is_some()
            || self.pending_confirm.is_some()
            || self.branch_prompt.is_some()
    }

    /// Whether a detail/new surface is showing inside a tab (an issue or PR
    /// detail, or a new-issue/new-PR form). Escape steps back to the list
    /// from here before it leaves the Git page. Not gated on the loading
    /// flags: while a detail loads the list is still on screen, so Escape
    /// keeps its page-level meaning.
    pub fn has_transient_view(&self) -> bool {
        self.selected_issue.is_some()
            || self.issue_new_open
            || self.selected_pr.is_some()
            || self.pr_new_open
    }

    /// Close the topmost detail/new surface inside a tab, returning to its
    /// list. Returns whether anything was showing.
    pub fn close_transient_view(&mut self, cx: &mut Context<Self>) -> bool {
        let had = self.has_transient_view();
        if had {
            self.selected_issue = None;
            self.issue_detail = None;
            self.issue_detail_loading = false;
            self.issue_new_open = false;
            self.issue_generating = false;
            self.selected_pr = None;
            self.pr_detail = None;
            self.pr_detail_loading = false;
            self.pr_new_open = false;
            self.pr_generating = false;
            self.label_menu = None;
            self.template_menu = None;
            self.ref_menu = None;
            cx.notify();
        }
        had
    }

    fn generate_then(&mut self, action: Option<GitAction>, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd() else { return };
        self.generating = true;
        self.commit_model_menu_open = false;
        self.set_status(tr!("git_panel.generating_commit_message"));
        cx.notify();
        // The panel's own pick, else the session model (see
        // [`CommitModelConfig::resolve`]). An empty pair lets pi use its own
        // default rather than forcing a model the user never chose.
        let picked = self.commit_model.resolve(&self.provider, &self.model);
        let provider = picked
            .as_ref()
            .map(|model| model.provider.clone())
            .unwrap_or_default();
        let model = picked
            .as_ref()
            .map(|model| model.id.clone())
            .unwrap_or_default();
        let context_window = match &self.commit_model.model {
            Some(model) => self
                .models
                .iter()
                .find(|entry| entry.provider == model.provider && entry.id == model.id)
                .and_then(|entry| entry.context_window),
            None => self.context_window,
        };
        let include_unstaged = self.include_unstaged;
        let attempt = self.generate_attempt;
        let previous = self.last_generated.clone();
        cx.spawn(async move |this, cx| {
            let result: Result<(String, Option<String>), String> = cx
                .background_executor()
                .spawn(async move {
                    // Read the status here rather than trusting the cached rows:
                    // a commit flow stages its changes just before calling this,
                    // and the cached rows would still be the pre-stage set.
                    let rows = git::status_rows(&cwd)?;
                    // The scope decides which patch the prompt describes, so the
                    // message always matches what the commit records.
                    let scope = if include_unstaged {
                        commit_message::Scope::Worktree
                    } else {
                        commit_message::Scope::Staged
                    };
                    let rows: Vec<_> = rows.into_iter().filter(|row| scope.matches(row)).collect();
                    if rows.is_empty() {
                        return Err(tr!("git.no_staged_changes"));
                    }
                    let provider = (!provider.is_empty()).then_some(provider.as_str());
                    let model = (!model.is_empty()).then_some(model.as_str());
                    let options = commit_message::Options {
                        provider,
                        model,
                        scope,
                        attempt,
                        previous: previous.as_deref(),
                        context_window,
                    };
                    match commit_message::generate(&cwd, &options, &rows) {
                        Ok(message) => Ok((message, None)),
                        // Keep the button useful without a model, but say why:
                        // a filename-derived fallback passed off as a generated
                        // message is what makes a wrong message look like a bug.
                        Err(err) => Ok((commit_message::heuristic(&rows), Some(err))),
                    }
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel.generating = false;
                match result {
                    Ok((message, warning)) => {
                        let len = panel.message.read(cx).text().len();
                        panel
                            .message
                            .update(cx, |input, cx| input.replace_range(0..len, &message, cx));
                        panel.last_generated = Some(message.clone());
                        panel.generate_attempt += 1;
                        if let Some(action) = action {
                            panel.run_git_action(action, Some(message), cx);
                            return;
                        }
                        match warning {
                            Some(err) => panel
                                .set_failure(tr!("git_panel.commit_message_fallback", error = err)),
                            None => panel.set_status(tr!("git_panel.commit_message_ready")),
                        }
                    }
                    Err(err) => panel.set_failure(err),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The commit bar's model trigger: the model Generate will ask. `compact`
    /// draws just the provider's mark (the commit card, where Generate and the
    /// ⌘↵ hint share the row); otherwise the chip names the model too. Clicking
    /// opens the picker; while a message is being generated the trigger is
    /// inert, since the in-flight call already captured its model.
    fn commit_model_controls(
        &self,
        compact: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.commit_model_menu_open;
        let enabled = !self.generating;
        let provider = match &self.commit_model.model {
            Some(model) => model.provider.clone(),
            None => self.provider.clone(),
        };
        div()
            .relative()
            .flex_none()
            .children(self.commit_model_menu(theme, cx))
            .child({
                let model_label = self.commit_model_label();
                let chip = if compact {
                    ChipButton::new("git-commit-model", ChipStyle::Select)
                        .size(ButtonSize::Default)
                        .caret(false)
                } else {
                    ChipButton::new("git-commit-model", ChipStyle::Select)
                        .label(model_label.clone())
                        .label_max_w(px(150.))
                };
                chip.disabled(!enabled)
                    .open(enabled && open)
                    .leading(icon_dyn(
                        provider_icon(&provider),
                        if compact {
                            ButtonSize::Default.icon_size()
                        } else {
                            ButtonSize::Medium.icon_size()
                        }
                        .px(&theme),
                        provider_mark_color(&provider, &theme, theme.text_muted),
                    ))
                    .tip(tr!("git_panel.commit_model_tip", name = model_label))
                    .on_click(
                        &theme,
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            // The commit box's own mouse-up refocuses the message
                            // editor; keep it from stealing the popup's search
                            // field.
                            cx.stop_propagation();
                            if this.generating {
                                return;
                            }
                            this.toggle_commit_model_menu(window, cx);
                        }),
                    )
            })
            .into_any_element()
    }

    /// Catalog name for a provider/model pair, falling back to the raw id so an
    /// override pi has not listed (a custom provider) still reads as something.
    fn model_label(&self, provider: &str, id: &str) -> String {
        self.models
            .iter()
            .find(|entry| entry.id == id && (provider.is_empty() || entry.provider == provider))
            .map(|entry| entry.name.clone())
            .unwrap_or_else(|| id.to_string())
    }

    /// The chip's label: the picked model, or the session model it follows.
    fn commit_model_label(&self) -> String {
        match &self.commit_model.model {
            Some(model) => self.model_label(&model.provider, &model.id),
            None if self.model.is_empty() => tr!("settings.active_session_model"),
            None => self.model_label(&self.provider, &self.model),
        }
    }

    /// The picker's selected row: 0 is "follow the session"; the rest index
    /// the visible catalog rows. `None` when an override is set but the search
    /// filtered its row out, so nothing is falsely marked as chosen.
    fn commit_model_selected_row(&self, rows: &[Option<usize>]) -> Option<usize> {
        let Some(picked) = self.commit_model.model.as_ref() else {
            return Some(0);
        };
        rows.iter().position(|row| {
            row.is_some_and(|ix| {
                let entry = &self.models[ix];
                entry.provider == picked.provider && entry.id == picked.id
            })
        })
    }

    fn toggle_commit_model_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // An outside mouse-down closed the menu on this same press; its
        // following mouse-up is the dismissal, not a reopen (the branch chip's
        // gesture guard).
        let just_dismissed = self.commit_model_dismissed_at.swallows();
        if just_dismissed {
            // The click that dismissed the menu was this chip: the editor held
            // focus before the popup opened, so give it back instead of leaving
            // it on the now-hidden search field.
            self.message.read(cx).focus_handle(cx).focus(window, cx);
            return;
        }
        if self.commit_model_menu_open {
            self.close_commit_model_menu(cx);
            self.message.read(cx).focus_handle(cx).focus(window, cx);
            return;
        }
        self.commit_model_menu_open = true;
        self.commit_model_filter
            .update(cx, |input, cx| input.clear(cx));
        self.commit_model_needle.clear();
        let rows = commit_model_rows(&self.models, "");
        self.commit_model_highlight = self.commit_model_selected_row(&rows).unwrap_or(0);
        self.commit_model_scroll
            .scroll_to_item(self.commit_model_highlight);
        window.focus(&self.commit_model_filter.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    fn close_commit_model_menu(&mut self, cx: &mut Context<Self>) {
        if self.commit_model_menu_open {
            self.commit_model_menu_open = false;
            cx.notify();
        }
    }

    /// ↑/↓: move the highlight through the visible rows and keep it on screen.
    fn move_commit_model_highlight(&mut self, delta: isize, cx: &mut Context<Self>) {
        let rows = commit_model_rows(&self.models, &self.commit_model_needle);
        let last = rows.len().saturating_sub(1);
        let current = self.commit_model_highlight.min(last);
        self.commit_model_highlight = if delta < 0 {
            current.saturating_sub(1)
        } else {
            (current + 1).min(last)
        };
        self.commit_model_scroll
            .scroll_to_item(self.commit_model_highlight);
        cx.notify();
    }

    /// Enter: activate the highlighted row.
    fn confirm_commit_model(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = commit_model_rows(&self.models, &self.commit_model_needle);
        let ix = self
            .commit_model_highlight
            .min(rows.len().saturating_sub(1));
        if let Some(row) = rows.get(ix).copied() {
            self.pick_commit_model(row, window, cx);
        }
    }

    /// Persist a pick (`None` = follow the session model) and return focus to
    /// the message editor so the next keystroke continues the commit message.
    fn pick_commit_model(
        &mut self,
        row: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_model.model = row
            .and_then(|ix| self.models.get(ix))
            .map(|entry| CommitModel {
                provider: entry.provider.clone(),
                id: entry.id.clone(),
            });
        self.commit_model.persist();
        self.commit_model_menu_open = false;
        self.message.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// The commit-model popover, anchored below the chip. Its rows are the
    /// session-model option followed by the filtered catalog, so the same
    /// search box serves a one-provider list and a full catalog.
    fn commit_model_menu(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = theme.for_floating();
        if !self.commit_model_menu_open {
            return None;
        }
        let rows = commit_model_rows(&self.models, &self.commit_model_needle);
        let selected = self.commit_model_selected_row(&rows);
        let highlighted = self
            .commit_model_highlight
            .min(rows.len().saturating_sub(1));

        let mut list = div()
            .id("git-commit-model-scroll")
            .w_full()
            .max_h(px(COMMIT_MODEL_LIST_MAX_H))
            .overflow_y_scroll()
            .track_scroll(&self.commit_model_scroll)
            .py(picker::list_padding_y(&theme))
            .flex()
            .flex_col();
        for (ix, row) in rows.iter().enumerate() {
            list = list.child(self.commit_model_row(
                ix,
                *row,
                Some(ix) == selected,
                ix == highlighted,
                theme,
                cx,
            ));
        }

        let menu = picker_surface(div().id("git-commit-model-menu"), &theme)
            .w(px(COMMIT_MODEL_MENU_W))
            .flex()
            .flex_col()
            .overflow_hidden()
            // A click inside the popup is the popup's business: without this
            // the commit box's mouse-up would refocus the message editor and
            // take the caret out of the search field.
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_action(cx.listener(|this, _: &crate::PickerCancel, window, cx| {
                this.close_commit_model_menu(cx);
                this.message.read(cx).focus_handle(cx).focus(window, cx);
            }))
            .on_action(cx.listener(|this, _: &crate::PickerConfirm, window, cx| {
                this.confirm_commit_model(window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::PickerSelectNext, _, cx| {
                this.move_commit_model_highlight(1, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::PickerSelectPrev, _, cx| {
                this.move_commit_model_highlight(-1, cx)
            }))
            .dismiss_on_outside(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.commit_model_dismissed_at.arm();
                this.close_commit_model_menu(cx);
            }))
            .child(crate::ui::field::search_field(
                self.commit_model_filter.clone(),
                &theme,
            ))
            .child(list);

        Some(
            dropdown_below(
                DropdownAlign::Start,
                px(6.),
                menu,
                "anchored_popover-in-18",
                &theme,
            )
            .into_any_element(),
        )
    }

    /// One picker row: the session-model option (`None`) or a catalog model.
    /// Selection is a fill plus the trailing accent check; the keyboard cursor
    /// uses the same fill, so the two never look like different states.
    fn commit_model_row(
        &self,
        ix: usize,
        row: Option<usize>,
        selected: bool,
        highlighted: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (glyph, tint, primary, secondary) = match row {
            Some(model_ix) => {
                let model = &self.models[model_ix];
                (
                    provider_icon(&model.provider),
                    provider_mark_color(&model.provider, &theme, theme.text_muted),
                    model.name.clone(),
                    crate::providers::provider_display_name(&model.provider),
                )
            }
            None => (
                provider_icon(&self.provider),
                provider_mark_color(&self.provider, &theme, theme.text_muted),
                tr!("settings.active_session_model"),
                if self.model.is_empty() {
                    String::new()
                } else {
                    self.model_label(&self.provider, &self.model)
                },
            ),
        };
        let id = gpui::ElementId::NamedInteger("git-commit-model-row".into(), ix as u64);
            picker_entry(div().id(id).group(BUTTON_GROUP), &theme)
                .h(picker::entry_height(&theme))
                .flex_none()
                .cursor_pointer()
                .when(selected, |row| row.bg(theme.selected_wash()))
                .text_color(if selected || highlighted {
                    theme.text_primary
                } else {
                    theme.text_secondary
                })
                .lift(&theme, Lift::wash(&theme).only_if(!selected))
                .cursor(highlighted, theme.selected_wash())
                .pressed()
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.pick_commit_model(row, window, cx);
                }))
        .child(icon_dyn(glyph, context_menu::ICON.px(&theme), tint))
        .child(div().min_w_0().flex_1().truncate().child(primary))
        .children((!secondary.is_empty()).then(|| {
            div()
                .flex_none()
                .max_w(px(120.))
                .truncate()
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_muted)
                .child(secondary)
        }))
        .when(selected, |row| {
            row.child(icon(
                "icons/check.svg",
                context_menu::ICON.px(&theme),
                theme.accent_text,
            ))
        })
        .into_any_element()
    }

    /// Run a commit-bar Git action off-thread. `message` is only used by the
    /// commit actions; push/pull ignore it and never touch the message input.
    fn run_git_action(
        &mut self,
        action: GitAction,
        message: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(host) = self.remote.clone() {
            self.run_remote_git_action(host, action, message, cx);
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        self.pending = Some(action);
        self.network_step = action.first_step();
        // Remember the attempt so the failure banner's Retry can repeat it.
        self.last_action = Some((action, message.clone()));
        cx.notify();
        let include_unstaged = self.include_unstaged;
        let (steps, mut step_rx) = futures::channel::mpsc::unbounded();
        let repository = cwd.clone();
        cx.spawn(async move |this, cx| {
            let work = cx
                .background_executor()
                .spawn(async move {
                    let message = message.unwrap_or_default();
                    match action {
                        GitAction::Commit => git::commit(&cwd, &message, include_unstaged),
                        GitAction::CommitAndPush => git::commit(&cwd, &message, include_unstaged)
                            .and_then(|_| git::push(&cwd)),
                        GitAction::Push => git::push(&cwd),
                        GitAction::Pull => git::pull(&cwd),
                        GitAction::Sync => git::sync(&cwd, |step| {
                            let _ = steps.unbounded_send(step);
                        }),
                        GitAction::Merge => git::merge_upstream(&cwd),
                        GitAction::Rebase => git::rebase_upstream(&cwd),
                        GitAction::ForcePush => git::push_force_with_lease(&cwd),
                    }
                });
            // Ends when the work drops its sender, so no step lands late.
            while let Some(step) = futures::StreamExt::next(&mut step_rx).await {
                let _ = this.update(cx, |panel, cx| {
                    panel.network_step = Some(step);
                    cx.notify();
                });
            }
            let result = work.await;
            if action.fetches() {
                cx.background_executor()
                    .spawn(async move { git::auto_maintenance(&repository) })
                    .detach();
            }
            let _ = this.update(cx, |panel, cx| {
                panel.pending = None;
                panel.network_step = None;
                match result {
                    Ok(note) => {
                        panel.clear_failure();
                        panel.set_status(note);
                        if matches!(action, GitAction::Commit | GitAction::CommitAndPush) {
                            panel.message.update(cx, |input, cx| input.clear(cx));
                        }
                    }
                    Err(err) => {
                        panel.set_failure(err);
                        // A rejected push means the remote moved ahead of us:
                        // refresh the remote-tracking refs so the commit bar
                        // can offer Pull/Merge instead of another doomed push.
                        if matches!(action, GitAction::Push | GitAction::CommitAndPush) {
                            panel.fetch_remote(cx);
                        }
                    }
                }
                panel.refresh_all(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Commit, commit-and-push and push on the host. The host scripts fence on
    /// the branch and HEAD the page showed, never force, and report git's own
    /// rejection text; pull/merge/rebase/force are not offered remotely.
    fn run_remote_git_action(
        &mut self,
        host: crate::remote_hosts::RemoteHost,
        action: GitAction,
        message: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(branch) = self.branch.clone() else {
            self.set_failure(tr!("remote_git.no_branch"));
            cx.notify();
            return;
        };
        // `None` is an unborn branch; only a commit can start from there.
        let head = self.remote_head.clone();
        let upstream = self.remote_upstream.clone();
        let pushes = matches!(action, GitAction::Push | GitAction::CommitAndPush);
        // Commit needs no remote; only the push half checks for one.
        let remote_name = upstream
            .as_deref()
            .and_then(|upstream| upstream.split_once('/').map(|(name, _)| name.to_string()))
            .or_else(|| self.has_remote.then(|| "origin".to_string()));
        if pushes && remote_name.is_none() {
            self.set_failure(tr!("remote_git.no_remote"));
            cx.notify();
            return;
        }
        if action == GitAction::Push && head.is_none() {
            self.set_failure(tr!("remote_git.no_branch"));
            cx.notify();
            return;
        }
        let remote_name = remote_name.unwrap_or_default();
        let set_upstream = upstream.is_none();
        let password = self.remote_password.clone();
        let include_unstaged = self.include_unstaged;
        let message = message.unwrap_or_default();
        self.pending = Some(action);
        self.network_step = action.first_step();
        self.last_action = Some((action, Some(message.clone())));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    // The script's ok is the new full HEAD.
                    let commit = || {
                        crate::remote_hosts::commit_staged(
                            &host,
                            password.as_deref(),
                            &branch,
                            head.as_deref(),
                            &message,
                            include_unstaged,
                        )
                        .map_err(|failure| {
                            crate::app::remote_providers_ui::failure_text(failure, &host)
                        })?
                        .map_err(|failure| failure.text())
                    };
                    // The push is fenced on the branch and on the HEAD it
                    // expects: the page's HEAD, or the commit just made.
                    let push = |expected_head: &str| {
                        crate::remote_hosts::push_branch(
                            &host,
                            password.as_deref(),
                            &branch,
                            &remote_name,
                            expected_head,
                            set_upstream,
                        )
                        .map_err(|failure| {
                            crate::app::remote_providers_ui::failure_text(failure, &host)
                        })?
                        .map_err(|failure| failure.text())
                    };
                    match action {
                        GitAction::Commit => commit().map(|sha| short_hash(&sha)),
                        GitAction::CommitAndPush => commit().and_then(|sha| push(&sha)),
                        GitAction::Push => push(head.as_deref().unwrap_or_default()),
                        // Not offered while remote: they need a host-side
                        // merge/rebase/force path that does not exist.
                        _ => Err(tr!("remote_git.unsupported_action")),
                    }
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel.pending = None;
                panel.network_step = None;
                match result {
                    Ok(note) => {
                        panel.clear_failure();
                        panel.set_status(note);
                        if matches!(action, GitAction::Commit | GitAction::CommitAndPush) {
                            panel.message.update(cx, |input, cx| input.clear(cx));
                        }
                    }
                    Err(err) => panel.set_failure(err),
                }
                panel.refresh_all(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Best-effort `git fetch` after a rejected push. It only updates
    /// remote-tracking refs, so the ahead/behind counts — and therefore the
    /// Pull/Merge button — reflect what the remote actually has.
    fn fetch_remote(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd() else { return };
        let repository = cwd.clone();
        self.network_step = Some(git::NetworkStep::Fetching);
        cx.notify();
        self.spawn_data(
            cx,
            move || git::fetch(&cwd),
            move |panel, _result, cx| {
                // An action started meanwhile names its own step.
                if panel.pending.is_none() {
                    panel.network_step = None;
                }
                cx.background_executor()
                    .spawn(async move { git::auto_maintenance(&repository) })
                    .detach();
                panel.refresh_branch(cx);
                cx.notify();
            },
        );
    }

    // ── recovery ───────────────────────────────────────────────────────

    /// Run one recovery action offered by the failure banner.
    fn recover(&mut self, action: RecoveryAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            RecoveryAction::Pull => self.run_git_action(GitAction::Pull, None, cx),
            RecoveryAction::Merge => self.run_git_action(GitAction::Merge, None, cx),
            RecoveryAction::Rebase => self.run_git_action(GitAction::Rebase, None, cx),
            RecoveryAction::PublishBranch => self.run_git_action(GitAction::Push, None, cx),
            RecoveryAction::PublishToGithub => {
                self.open_branch_prompt(BranchPrompt::Publish, window, cx)
            }
            RecoveryAction::ForkAndPush => self.run_operation(gh::fork_and_push, cx),
            RecoveryAction::ForceWithLease => {
                // Force pushing rewrites the remote; always confirm first.
                self.pending_confirm = Some(PendingConfirm::ForcePush);
                cx.notify();
            }
            RecoveryAction::Retry => {
                if let Some((action, message)) = self.last_action.clone() {
                    self.run_git_action(action, message, cx);
                }
            }
            RecoveryAction::Reauthenticate => {
                // The terminal panel has no "run command" API, so hand the user
                // the exact command and a place to run it rather than fake it.
                cx.write_to_clipboard(gpui::ClipboardItem::new_string("gh auth login".into()));
                self.set_status(
                    match crate::commands::primary_chord(
                        crate::commands::CommandId::ToggleTerminal,
                    ) {
                        Some(chord) => tr!(
                            "git_panel.reauth_copied",
                            keys = crate::platform::shortcuts::label(&chord)
                        ),
                        None => tr!("git_panel.reauth_copied_no_key"),
                    },
                );
                cx.notify();
            }
            RecoveryAction::OpenConflicts => self.open_conflicts(window, cx),
            RecoveryAction::AbortOperation => {
                if let Some(op) = self.git_operation {
                    // Aborting discards resolution work; confirm first.
                    self.pending_confirm = Some(PendingConfirm::Abort(op));
                    cx.notify();
                }
            }
            RecoveryAction::ContinueOperation => self.continue_operation(cx),
            RecoveryAction::SkipOperation => self.skip_operation(cx),
        }
    }

    /// Open the first conflicted file in the Files editor. Conflicts are
    /// resolved there; the operation bar then continues the merge/rebase.
    fn open_conflicts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.conflicts.first().cloned() else {
            self.set_status(tr!("git_panel.no_conflicts"));
            cx.notify();
            return;
        };
        self.open_path(path, window, cx);
    }

    /// Open a workspace-relative path in the Files editor (installed by the
    /// app). No-op when the callback is missing.
    fn open_path(&self, relative: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(on_open) = self.on_open_path.clone() else {
            return;
        };
        let Some(base) = self
            .workspace
            .clone()
            .or_else(|| std::env::current_dir().ok())
        else {
            return;
        };
        on_open(base.join(&relative), relative, window, cx);
    }

    fn continue_operation(&mut self, cx: &mut Context<Self>) {
        let Some(op) = self.git_operation else { return };
        self.run_operation(move |cwd| git_ops::continue_operation(cwd, op), cx);
    }

    fn skip_operation(&mut self, cx: &mut Context<Self>) {
        let Some(op) = self.git_operation else { return };
        self.run_operation(move |cwd| git_ops::skip_operation(cwd, op), cx);
    }

    fn abort_operation(&mut self, op: InProgress, cx: &mut Context<Self>) {
        self.run_operation(move |cwd| git_ops::abort_operation(cwd, op), cx);
    }

    /// Run a continue/abort/skip off-thread and reconcile the page with Git's
    /// resulting state.
    fn run_operation<F>(&mut self, work: F, cx: &mut Context<Self>)
    where
        F: FnOnce(&std::path::Path) -> Result<String, String> + Send + 'static,
    {
        let Some(cwd) = self.cwd() else { return };
        self.operation_busy = true;
        self.clear_failure();
        cx.notify();
        self.spawn_data(
            cx,
            move || work(&cwd),
            |panel, result, cx| {
                panel.operation_busy = false;
                match result {
                    Ok(note) => {
                        panel.clear_failure();
                        panel.set_status(note);
                    }
                    Err(err) => panel.set_failure(err),
                }
                panel.refresh_all(cx);
                cx.notify();
            },
        );
    }

    /// Execute the confirmed destructive action.
    fn confirm_pending(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = self.pending_confirm.take() else {
            return;
        };
        match confirm {
            PendingConfirm::ForcePush => self.run_git_action(GitAction::ForcePush, None, cx),
            PendingConfirm::Abort(op) => self.abort_operation(op, cx),
            PendingConfirm::DeleteBranch(name) => {
                self.run_operation(move |cwd| git_ops::delete_branch(cwd, &name, true), cx)
            }
            PendingConfirm::MergePull {
                number,
                method,
                delete_branch,
            } => {
                let Some(cwd) = self.cwd() else { return };
                self.run_pr_op(
                    move || gh::merge_pull(&cwd, number, method, delete_branch),
                    cx,
                );
            }
            PendingConfirm::DiscardAll => self.discard_all_changes(cx),
            PendingConfirm::DiscardPath(path) => self.discard(path, cx),
        }
    }

    // ── merge / rebase / branches / stash ──────────────────────────────

    /// Merge the chosen ref into the current branch.
    fn merge_ref(&mut self, reference: &str, cx: &mut Context<Self>) {
        let reference = reference.to_string();
        let mode = self.merge_mode;
        self.close_ref_picker(cx);
        self.run_operation(move |cwd| git_ops::merge_ref(cwd, &reference, mode), cx);
    }

    /// Rebase the current branch onto the chosen ref. A dirty worktree is
    /// autostashed rather than refused.
    fn rebase_ref(&mut self, reference: &str, cx: &mut Context<Self>) {
        let reference = reference.to_string();
        let autostash = !self.staged.is_empty() || !self.unstaged.is_empty();
        self.close_ref_picker(cx);
        self.run_operation(
            move |cwd| git_ops::rebase_ref(cwd, &reference, autostash),
            cx,
        );
    }

    fn close_ref_picker(&mut self, cx: &mut Context<Self>) {
        self.ref_menu = None;
        self.branch_menu_open = false;
        self.branch_more_open = false;
        self.menu_dismissed_at.arm();
        cx.notify();
    }

    /// Open the branch-name prompt, prefilled for a rename.
    fn open_branch_prompt(
        &mut self,
        prompt: BranchPrompt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = match &prompt {
            BranchPrompt::New => String::new(),
            BranchPrompt::Rename(name) => name.clone(),
            BranchPrompt::Publish => self
                .cwd()
                .and_then(|cwd| cwd.file_name().map(|n| n.to_string_lossy().into_owned()))
                .map(|folder| gh::suggested_repo_name(&folder))
                .unwrap_or_default(),
            BranchPrompt::Reviewers(_)
            | BranchPrompt::LineComment { .. }
            | BranchPrompt::Release => String::new(),
        };
        let placeholder = match &prompt {
            BranchPrompt::Publish => "git_panel.repo_name_placeholder",
            BranchPrompt::Reviewers(_) => "git_panel.reviewers_placeholder",
            BranchPrompt::LineComment { .. } => "git_panel.line_comment_placeholder",
            BranchPrompt::Release => "git_panel.release_tag_placeholder",
            _ => "git_panel.branch_name_placeholder",
        };
        self.github_menu = None;
        if prompt == BranchPrompt::Publish {
            self.publish_private = true;
        }
        let len = self.branch_input.read(cx).text().len();
        self.branch_input.update(cx, |input, cx| {
            input.set_placeholder_key(placeholder, cx);
            input.replace_range(0..len, &text, cx);
        });
        self.branch_prompt = Some(prompt);
        self.branch_menu_open = false;
        self.branch_more_open = false;
        self.menu_dismissed_at.arm();
        let focus = self.branch_input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Create the new branch or apply the rename.
    fn confirm_branch_prompt(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.branch_prompt.take() else {
            return;
        };
        let name = self.branch_input.read(cx).text().trim().to_string();
        if name.is_empty() {
            self.set_failure(tr!("git.branch_name_empty"));
            cx.notify();
            return;
        }
        match prompt {
            BranchPrompt::New => self.run_operation(
                move |cwd| {
                    git::create_and_checkout_branch(cwd, &name)?;
                    Ok(tr!("git_panel.branch_created", name = name))
                },
                cx,
            ),
            BranchPrompt::Rename(from) => {
                self.run_operation(move |cwd| git_ops::rename_branch(cwd, &from, &name), cx)
            }
            BranchPrompt::Publish => {
                if !gh::valid_repo_name(&name) {
                    self.set_failure(tr!("git_panel.repo_name_invalid"));
                    cx.notify();
                    return;
                }
                let private = self.publish_private;
                self.run_operation(
                    move |cwd| {
                        // `--push` needs a commit; an unborn HEAD publishes
                        // the empty repository and the first push sets it up.
                        let push = git::has_commits(cwd);
                        gh::create_repo(cwd, &name, private, push)?;
                        Ok(tr!("git_panel.published_github", name = name))
                    },
                    cx,
                )
            }
            BranchPrompt::Reviewers(number) => {
                let logins = gh::parse_logins(&name);
                let Some(cwd) = self.cwd() else { return };
                self.run_pr_op(move || gh::request_reviewers(&cwd, number, &logins), cx);
            }
            BranchPrompt::LineComment {
                number,
                path,
                line,
                side,
            } => {
                let Some(pull) = self.pr_detail.as_ref().filter(|pull| pull.number == number)
                else {
                    return;
                };
                let Some((owner, repo)) = gh::url_repo_slug(&pull.url) else {
                    return;
                };
                let commit = pull.head_oid.clone();
                let body = name;
                self.run_pr_op(
                    move || {
                        gh::add_line_comment(
                            &owner, &repo, number, &commit, &path, line, side, &body,
                        )
                    },
                    cx,
                );
            }
            BranchPrompt::Release => {
                if !gh::valid_tag(&name) {
                    self.set_failure(tr!("git_panel.release_tag_invalid"));
                    cx.notify();
                    return;
                }
                let draft = self.release_draft;
                self.run_operation(
                    move |cwd| {
                        let url = gh::create_release(cwd, &name, draft)?;
                        Ok(tr!("git_panel.release_created", url = url))
                    },
                    cx,
                )
            }
        }
    }

    /// Delete a branch, trying the safe `-d` first. An unmerged branch then
    /// asks for confirmation before the forced `-D`.
    fn delete_branch(&mut self, name: String, cx: &mut Context<Self>) {
        self.branch_menu_open = false;
        self.branch_more_open = false;
        self.menu_dismissed_at.arm();
        let Some(cwd) = self.cwd() else { return };
        let for_work = name.clone();
        self.spawn_data(
            cx,
            move || git_ops::delete_branch(&cwd, &for_work, false),
            move |panel, result, cx| {
                match result {
                    Ok(note) => {
                        panel.clear_failure();
                        panel.set_status(note);
                    }
                    // The safe delete refused because the branch has unmerged
                    // commits; offer the forced delete behind a confirmation.
                    Err(err) if err.contains("not fully merged") => {
                        panel.pending_confirm = Some(PendingConfirm::DeleteBranch(name.clone()));
                    }
                    Err(err) => panel.set_failure(err),
                }
                panel.refresh_branch(cx);
                cx.notify();
            },
        );
    }

    fn stash_push(&mut self, cx: &mut Context<Self>) {
        // Stash everything, new files included, so a rebase/checkout can start.
        if self.remote.is_some() {
            self.run_remote_operation("push", 0, tr!("git_panel.stashed"), cx);
            return;
        }
        self.run_operation(move |cwd| git_ops::stash_push(cwd, None, true), cx);
    }

    /// The Stashes form's push: its name and untracked choice on this Mac; a
    /// host keeps its fixed push (everything, unnamed).
    fn stash_push_from_form(&mut self, cx: &mut Context<Self>) {
        if self.remote.is_some() {
            self.stash_push(cx);
            return;
        }
        let message = self.stash_message.read(cx).text().trim().to_string();
        let len = self.stash_message.read(cx).text().len();
        self.stash_message
            .update(cx, |input, cx| input.replace_range(0..len, "", cx));
        let untracked = self.stash_include_untracked;
        self.run_operation(
            move |cwd| git_ops::stash_push(cwd, Some(&message), untracked),
            cx,
        );
    }

    /// Show the stash at commit `hash` in the detail card and read its files.
    fn select_stash(&mut self, hash: String, cx: &mut Context<Self>) {
        if self.selected_stash.as_ref() != Some(&hash) {
            self.selected_stash = Some(hash);
            self.stash_file = None;
        }
        self.load_stash_diff(cx);
        cx.notify();
    }

    /// The stash the detail card shows, while the stack still has it.
    fn shown_stash(&self) -> Option<&git_ops::StashEntry> {
        let hash = self.selected_stash.as_ref()?;
        self.stashes.iter().find(|stash| &stash.hash == hash)
    }

    /// After the stack reloads: keep the shown stash when it is still there,
    /// wherever a push, pop or drop moved it, else show the newest.
    fn sync_stash_selection(&mut self, cx: &mut Context<Self>) {
        let shown = self.shown_stash().or_else(|| self.stashes.first());
        match shown.map(|stash| stash.hash.clone()) {
            Some(hash) => {
                if self.selected_stash.as_ref() != Some(&hash) {
                    self.stash_file = None;
                }
                self.selected_stash = Some(hash);
                self.load_stash_diff(cx);
            }
            None => {
                self.selected_stash = None;
                self.stash_diff = None;
                self.stash_file = None;
            }
        }
    }

    /// Read the shown stash's files unless they are cached for the same
    /// stash. A host's stash contents are not read.
    fn load_stash_diff(&mut self, cx: &mut Context<Self>) {
        let Some(hash) = self.shown_stash().map(|stash| stash.hash.clone()) else {
            return;
        };
        if self.remote.is_some() || cfg!(test) || self.shown_stash_diff().is_some() {
            return;
        }
        let Some(cwd) = self.cwd() else { return };
        let target = cwd.clone();
        let rev = hash.clone();
        self.spawn_data(
            cx,
            move || Ok(git_ops::stash_diff(&cwd, &rev)),
            move |panel, result, cx| {
                panel.finish_stash_diff(target, hash, result.and_then(|files| files));
                cx.notify();
            },
        );
    }

    /// The files read for the shown stash of the current repository.
    fn shown_stash_diff(&self) -> Option<&Result<Vec<gh::PrDiffFile>, String>> {
        let hash = &self.shown_stash()?.hash;
        let cwd = self.cwd()?;
        self.stash_diff
            .as_ref()
            .filter(|(repo, shown, _)| *repo == cwd && shown == hash)
            .map(|(_, _, files)| files)
    }

    /// Keep a stash's files, unless the page moved to another repository or
    /// another stash while they were read.
    fn finish_stash_diff(
        &mut self,
        repo: PathBuf,
        hash: String,
        files: Result<Vec<gh::PrDiffFile>, String>,
    ) {
        if self.cwd().as_ref() != Some(&repo) || self.selected_stash.as_ref() != Some(&hash) {
            return;
        }
        if self.stash_file.is_none() {
            self.stash_file = files
                .as_ref()
                .ok()
                .and_then(|files| files.first())
                .map(|file| file.path.clone());
        }
        self.stash_diff = Some((repo, hash, files));
    }

    fn stash_pop(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.remote.is_some() {
            self.run_remote_operation("pop", index, tr!("git_panel.stash_popped"), cx);
            return;
        }
        self.run_operation(move |cwd| git_ops::stash_pop(cwd, index), cx);
    }

    fn stash_apply(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.remote.is_some() {
            self.run_remote_operation("apply", index, tr!("git_panel.stash_applied"), cx);
            return;
        }
        self.run_operation(move |cwd| git_ops::stash_apply(cwd, index), cx);
    }

    fn stash_drop(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.remote.is_some() {
            self.run_remote_operation("drop", index, tr!("git_panel.stash_dropped"), cx);
            return;
        }
        self.run_operation(move |cwd| git_ops::stash_drop(cwd, index), cx);
    }

    /// Run one stash action on the host, then reload the page like the local
    /// `run_operation` does.
    fn run_remote_operation(
        &mut self,
        action: &'static str,
        index: usize,
        success: String,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.remote.clone() else {
            return;
        };
        if cfg!(test) {
            return;
        }
        let password = self.remote_password.clone();
        self.operation_busy = true;
        self.clear_failure();
        cx.notify();
        self.spawn_data(
            cx,
            move || {
                crate::remote_hosts::stash_action(&host.clone(), password.as_deref(), action, index)
                    .map_err(|failure| {
                        crate::app::remote_providers_ui::failure_text(failure, &host)
                    })?
                    .map(|_| success.clone())
                    .map_err(|failure| failure.text())
            },
            |panel, result, cx| {
                panel.operation_busy = false;
                match result {
                    Ok(note) => {
                        panel.clear_failure();
                        panel.set_status(note);
                    }
                    Err(err) => panel.set_failure(err),
                }
                panel.refresh_all(cx);
                cx.notify();
            },
        );
    }

    fn toggle_branch_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // mouse-down-out closes the menu; the chip's mouse-up would otherwise
        // toggle it open again on the same click (see AGENTS.md popovers).
        if self.menu_dismissed_at.swallows() {
            return;
        }
        // A click on the chip closes the ref picker and toggles the branch menu.
        self.ref_menu = None;
        self.branch_more_open = false;
        let opening = !self.branch_menu_open;
        if opening {
            self.clear_branch_filter(cx);
        }
        self.branch_menu_open = opening;
        if opening {
            window.focus(&self.branch_filter.read(cx).focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn dismiss_branch_menu(&mut self, cx: &mut Context<Self>) {
        if self.branch_menu_open {
            self.branch_menu_open = false;
            self.menu_dismissed_at.arm();
            cx.notify();
        }
    }

    /// Toggle the branch-actions ("…") menu beside Sync.
    fn toggle_branch_more(&mut self, cx: &mut Context<Self>) {
        if self.branch_more_dismissed_at.swallows() {
            return;
        }
        self.branch_menu_open = false;
        self.branch_more_open = !self.branch_more_open;
        cx.notify();
    }

    fn dismiss_branch_more(&mut self, cx: &mut Context<Self>) {
        if self.branch_more_open {
            self.branch_more_open = false;
            self.branch_more_dismissed_at.arm();
            cx.notify();
        }
    }

    /// Reset the branch picker's search field (on open, and after a switch).
    fn clear_branch_filter(&mut self, cx: &mut Context<Self>) {
        self.branch_filter.update(cx, |input, cx| input.clear(cx));
    }

    /// Check out a local branch, or a remote branch by creating its local
    /// tracking branch first.
    fn checkout_branch_ref(&mut self, branch: String, remote: bool, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd() else { return };
        self.branch_menu_open = false;
        self.branch_more_open = false;
        self.menu_dismissed_at.arm();
        self.branch_operation = true;
        self.clear_branch_filter(cx);
        cx.notify();
        self.spawn_data(
            cx,
            move || {
                if remote {
                    git::checkout_remote_branch(&cwd, &branch)
                } else {
                    git::checkout_branch(&cwd, &branch)
                }
            },
            |panel, result, cx| {
                panel.branch_operation = false;
                match result {
                    Ok(()) => {
                        panel.clear_failure();
                        panel.set_status(tr!("git_panel.branch_checked_out"));
                    }
                    Err(err) => {
                        panel.last_action = None;
                        panel.set_failure(err)
                    }
                }
                panel.refresh_branch(cx);
                panel.refresh_status(cx);
                cx.notify();
            },
        );
    }

    // ── rendering ──────────────────────────────────────────────────────

    /// The Git card's title controls, hosted by the shell's top bar: the Back
    /// button and the "Git" title, replacing the session title while Git is
    /// open. Keeping them in the shared top bar means the card itself starts
    /// at its tab bar.
    pub fn top_bar_leading(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let folder = if let Some(host) = &self.remote {
            std::path::Path::new(&host.dir).file_name()
        } else {
            self.workspace.as_deref().and_then(|path| path.file_name())
        }
        .map(|name| name.to_string_lossy().into_owned());
        div()
            .debug_selector(|| "git-top-bar-leading".into())
            .flex()
            .items_center()
            .text_size(theme.ui_px(13.))
            .gap(theme.ui_px(14.))
            .child(
                Button::keyed("git-back", ButtonVariant::Ghost)
                    .size(ButtonSize::Medium)
                    .render(&theme)
                    .px(theme.ui_px(10.))
                    .gap(theme.ui_px(6.))
                    .text_size(theme.ui_px(13.))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        // Close the panel here (we already hold it), then tell
                        // the app to leave the Git page. Calling back into the
                        // panel from that callback would double-borrow it.
                        this.open = false;
                        cx.notify();
                        if let Some(on_close) = this.on_close.clone() {
                            on_close(window, cx);
                        }
                    }))
                    .child(icon(
                        "icons/arrow-left.svg",
                        theme.ui_px(16.),
                        theme.text_secondary,
                    ))
                    .tip(tr!("git_panel.back")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .child(icon(
                        "icons/folder.svg",
                        theme.ui_px(16.),
                        theme.text_muted,
                    ))
                    .children(folder.as_ref().filter(|_| !self.tight_bar(theme)).map(|name| {
                        div()
                            .max_w(px(150.))
                            .truncate()
                            .text_color(theme.text_muted)
                            .child(name.clone())
                    }))
                    .when(folder.is_some() && !self.tight_bar(theme), |row| {
                        row.child(div().text_color(theme.text_muted).child("/"))
                    })
                    .child(
                        div()
                            .text_size(theme.ui_px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .child(tr!("git_panel.title")),
                    )
                    // The page names the machine it describes, so a host's
                    // repository never reads as this Mac's.
                    .children(self.remote.as_ref().map(|host| {
                        div()
                            .debug_selector(|| "git-remote-host".to_string())
                            .flex_none()
                            .px(DynamicSpacing::Base08.px(&theme))
                            .rounded(crate::theme::tokens::Radius::Small.px(&theme))
                            .bg(theme.overlay)
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_secondary)
                            .text_tip(tr!("remote_git.title", host = host.name.clone()))
                            .child(host.name.clone())
                    })),
            )
            .into_any_element()
    }

    /// Whether the title bar is too narrow for every label: the folder's name
    /// goes first.
    fn tight_bar(&self, theme: Theme) -> bool {
        self.page_width < theme.ui_px(860.)
    }

    fn inline_github_filters(&self, theme: Theme) -> bool {
        self.github_title_actions()
            && github_list_pane_width(self.page_width, self.github_list_width) >= theme.ui_px(420.)
    }

    fn github_title_actions(&self) -> bool {
        self.page_width >= px(1000.)
            && self.gh_authenticated
            && self.remote.is_none()
            && matches!(self.tab, GitTab::Issues | GitTab::Pulls | GitTab::Actions)
    }

    /// Wide GitHub pages own the primary action. Local Git tabs and narrow
    /// layouts show the branch and network controls.
    pub fn top_bar_trailing(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let theme = git_theme(theme);
        div()
            .debug_selector(|| "git-top-bar-trailing".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(theme.ui_px(14.))
            .pr(DynamicSpacing::Base04.px(&theme))
            .children(
                self.network_step
                    .map(network_step_label)
                    .or_else(|| {
                        self.status
                            .as_ref()
                            .filter(|(_, at)| at.elapsed() <= Duration::from_secs(6))
                            .map(|(message, _)| message.clone())
                    })
                    .map(|message| {
                        div()
                            .debug_selector(|| "git-top-status".into())
                            .min_w_0()
                            .max_w(px(240.))
                            .truncate()
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_muted)
                            .child(message)
                    }),
            )
            // The refresh lives in "…" now; while a tab reads or an action
            // talks to the remote, a quiet spinner says so. Actions has its own
            // Refresh button, whose arrow turns instead.
            .children(self.header_spinner().then(|| {
                spinner(
                    "git-top-loading",
                    IconSize::Medium.px(&theme),
                    theme.text_muted,
                    theme,
                )
            }))
            .map(|bar| {
                if !self.github_title_actions() {
                    return bar
                        .child(self.branch_controls(theme, cx))
                        .child(self.transfer_buttons(theme, cx));
                }
                let bar = bar.children(self.github_account_chip(theme));
                match self.tab {
                    GitTab::Issues if !self.issue_new_open => bar.child(github_create_button(
                        "git-issue-new",
                        &tr!("git_panel.new_issue"),
                        false,
                        self.issue_busy,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| this.open_issue_new(cx)),
                    )),
                    GitTab::Pulls if !self.pr_new_open => bar.child(github_create_button(
                        "git-pr-new",
                        &tr!("git_panel.new_pull"),
                        false,
                        self.pr_busy,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| this.open_pull_new(cx)),
                    )),
                    GitTab::Actions => bar.child(
                        Button::new("git-runs-refresh", ButtonVariant::Secondary)
                            .icon("icons/refresh.svg")
                            .label(tr!("common.refresh"))
                            .loading(self.runs_loading || self.refresh_spin_until.is_some())
                            .on_click(
                                &theme,
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.refresh_runs(cx);
                                    this.hold_refresh_arrow(cx);
                                }),
                            ),
                    ),
                    _ => bar,
                }
            })
            .child(self.branch_more_controls(theme, cx))
            .into_any_element()
    }

    /// Fetch, Pull, Push and Sync as they stand now, for the top bar's
    /// buttons and the "…" menu's rows.
    fn transfers(&self) -> [Transfer; 4] {
        let busy = self.pending.is_some();
        let fetching = busy || self.network_step.is_some();
        // A host checkout cannot fetch or pull from here (D30); with no
        // remote there is nothing to sync with.
        let local_remote = self.has_remote && self.remote.is_none();
        let ahead = self.ahead_behind.map_or(0, |(ahead, _)| ahead);
        [
            Transfer {
                id: "git-top-fetch",
                row_id: "git-more-fetch",
                icon: "icons/cloud-download.svg",
                label: tr!("git_panel.fetch"),
                action: None,
                enabled: local_remote && !fetching,
            },
            Transfer {
                id: "git-top-pull",
                row_id: "git-more-pull",
                icon: "icons/arrow-down.svg",
                label: tr!("git_panel.pull"),
                action: Some(GitAction::Pull),
                enabled: local_remote && !busy,
            },
            Transfer {
                id: "git-top-push",
                row_id: "git-more-push",
                icon: "icons/arrow-up.svg",
                label: if ahead > 0 {
                    format!("{} {ahead}", tr!("git_panel.push"))
                } else {
                    tr!("git_panel.push")
                },
                action: Some(GitAction::Push),
                enabled: self.has_remote && !busy,
            },
            // Its first step is a fetch, so it waits for a running one.
            Transfer {
                id: "git-top-sync",
                row_id: "git-more-sync",
                icon: "icons/refresh.svg",
                label: tr!("git_panel.sync"),
                action: Some(GitAction::Sync),
                enabled: local_remote && !fetching,
            },
        ]
    }

    fn run_transfer(&mut self, action: Option<GitAction>, cx: &mut Context<Self>) {
        match action {
            Some(action) => self.run_git_action(action, None, cx),
            None => self.fetch_remote(cx),
        }
    }

    /// The top bar's Fetch, Pull, Push and Sync. A bar too narrow for their
    /// labels keeps the icons and moves the names to tooltips.
    fn transfer_buttons(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let transfers = self.transfers();
        // What the title and the chip's frame need, then the branch name (its
        // chip stops growing at 180px) and the labels: some translations are
        // three times the English length.
        let letters: usize = transfers.iter().map(|t| t.label.chars().count()).sum();
        let branch = self.branch.as_ref().map_or(0, |name| name.chars().count());
        let branch_w = (branch as f32 * 7.5).min(180.);
        let labelled = self.page_width >= theme.ui_px(750. + branch_w + 7.5 * letters as f32);
        div()
            .debug_selector(|| "git-transfers".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(DynamicSpacing::Base06.px(&theme))
            .children(transfers.into_iter().map(|transfer| {
                let Transfer { id, icon, label, action, enabled, .. } = transfer;
                let click = cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.run_transfer(action, cx)
                });
                if labelled {
                    let button = Button::new(id, ButtonVariant::Secondary)
                        .icon(icon)
                        .label(label)
                        .disabled(!enabled);
                    // Sync is the one whose name does not say what it runs.
                    let button = if action == Some(GitAction::Sync) {
                        button.tip(tr!("git_panel.tip_sync"))
                    } else {
                        button
                    };
                    button
                        .on_click(&theme, click)
                        .debug_selector(move || id.into())
                        .into_any_element()
                } else {
                    IconButton::new(id, icon)
                        .size(ButtonSize::Medium)
                        .ink(theme.text_secondary)
                        .tip(label)
                        .disabled(!enabled)
                        .on_click(&theme, click)
                        .debug_selector(move || id.into())
                        .into_any_element()
                }
            }))
            .into_any_element()
    }

    /// The branch chip and its ahead/behind, in the top bar's Git controls.
    /// The chip opens the branch picker beneath it.
    fn branch_controls(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let branch = self
            .branch
            .clone()
            .unwrap_or_else(|| tr!("git_panel.detached"));
        let mut chip = ChipButton::new("git-branch-chip", ChipStyle::Picker)
            .size(ButtonSize::Medium)
            .icon("icons/branch.svg")
            .label(branch)
            .label_max_w(px(180.))
            .open(self.branch_menu_open);
        if let Some((ahead, behind)) = self.ahead_behind.filter(|counts| *counts != (0, 0)) {
            chip = chip.trailing(
                div()
                    .text_size(TextSize::Small.px(&theme))
                    .text_color(theme.text_muted)
                    .child(format!("↑{ahead} ↓{behind}")),
            );
        }
        div()
            .relative()
            .children(self.branch_menu(theme, cx))
            .child(chip.on_click(
                &theme,
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.toggle_branch_menu(window, cx);
                }),
            ))
            .into_any_element()
    }

    fn tab_bar(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme {
            surface_active: theme.surface_secondary,
            ..theme
        };
        let mut tabs = vec![
            (GitTab::Changes, "git_panel.tab_changes"),
            (GitTab::History, "git_panel.tab_history"),
            (GitTab::Graph, "git_panel.tab_graph"),
            (GitTab::Stashes, "git_panel.tab_stashes"),
        ];
        // Host tabs only appear when `gh` exists, so a repo without it keeps
        // the page exactly as it was. Sign-in state is handled inside the tab.
        if self.gh_installed {
            tabs.push((GitTab::Issues, "git_panel.tab_issues"));
            tabs.push((GitTab::Pulls, "git_panel.tab_pulls"));
            tabs.push((GitTab::Actions, "git_panel.tab_actions"));
        }
        let changed = self.changed_file_count();
        // Text tabs on the card's first row, no rule under them (D32): the
        // local repository's tabs, a short divider, then GitHub's.
        div()
            .h(DynamicSpacing::Base48.px(&theme) - DynamicSpacing::Base04.px(&theme))
            .flex_none()
            .px(DynamicSpacing::Base20.px(&theme))
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base04.px(&theme))
            .children(tabs.into_iter().map(|(tab, key)| {
                let selected = self.tab == tab;
                // Changes counts the working tree; the GitHub tabs count what
                // is new since the user last opened them, so the number
                // there clears once they look.
                let count = match tab {
                    GitTab::Changes => changed,
                    GitTab::Stashes => self.stashes.len(),
                    GitTab::Issues if !selected => self.github_new_issues,
                    GitTab::Pulls if !selected => self.github_new_pulls,
                    _ => 0,
                };
                let tab_el = Tab::new(
                    gpui::ElementId::Name(
                        format!("git-tab-{}", key.rsplit('.').next().unwrap_or(key)).into(),
                    ),
                    tr!(key).to_string(),
                )
                .size(ButtonSize::Medium)
                .active(selected)
                .count(count)
                .render(&theme)
                .h(theme.ui_px(30.))
                .px(theme.ui_px(11.))
                .gap(theme.ui_px(7.))
                .text_size(theme.ui_px(13.))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if this.tab != tab {
                        this.tab = tab;
                    }
                    this.branch_menu_open = false;
                    this.branch_more_open = false;
                    this.refresh_all(cx);
                    cx.notify();
                }));
                div()
                    .flex()
                    .items_center()
                    .when(tab == GitTab::Issues, |slot| {
                        slot.child(
                            div()
                                .debug_selector(|| "git-tab-divider".into())
                                .w(px(1.))
                                .h(px(16.))
                                .mx(DynamicSpacing::Base08.px(&theme))
                                .bg(theme.hairline_subtle()),
                        )
                    })
                    .child(tab_el)
            }))
            .child(div().flex_1())
            .when(self.inline_github_filters(theme), |bar| match self.tab {
                GitTab::Issues => bar.child(self.mine_chip(
                    GithubMenu::IssueMine,
                    self.issue_filter.mine,
                    theme,
                    cx,
                )),
                GitTab::Pulls => {
                    bar.child(self.mine_chip(GithubMenu::PullMine, self.pr_filter.mine, theme, cx))
                }
                _ => bar,
            })
            // Graph's one filter sits at the tab row's end (the Cape design).
            .children((self.tab == GitTab::Graph).then(|| {
                filter_toggle_chip(
                    "git-graph-all-refs",
                    &tr!("git_panel.all_refs"),
                    Some("icons/branch.svg"),
                    self.graph_all_refs,
                    theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.graph_all_refs = !this.graph_all_refs;
                        this.selected_commit = None;
                        this.commit_detail = None;
                        this.refresh_graph(cx);
                        cx.notify();
                    }),
                )
            }))
            .into_any_element()
    }

    fn github_menu_section(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let account = self
            .gh_user
            .as_ref()
            .filter(|_| !self.github_title_actions());
        let repo = self.repo_summary(theme, cx);
        let pull = self.branch_pull_chip(theme, cx);
        if account.is_none() && repo.is_none() && pull.is_none() {
            return None;
        }
        Some(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap(DynamicSpacing::Base01.px(&theme))
                .children(account.map(|user| {
                    let login = format!("@{}", user.login);
                    picker_entry(div().id("git-menu-account"), &theme)
                        .debug_selector(|| "git-menu-account".into())
                        .h(picker::entry_height(&theme))
                        .text_color(theme.text_primary)
                        .child(
                            div()
                                .flex_none()
                                .w(context_menu::ICON.px(&theme))
                                .flex()
                                .justify_center()
                                .child(avatar_image(user.avatar_url.clone(), &user.login, "", theme)),
                        )
                        .child(div().min_w_0().truncate().child(login.clone()))
                        .tip(login)
                }))
                .children(repo)
                .children(pull)
                .child(menu_separator(theme))
                .into_any_element(),
        )
    }

    /// The overflow menu's repository summary: `owner/name`, which opens the
    /// repository on GitHub, and its star count, which stars or unstars it.
    /// Visibility, language, forks, the default branch and the description
    /// sit in the tooltip, so the strip stays one quiet line.
    fn repo_summary(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let repo = self.repo_info.as_ref()?;
        let url = repo.url.clone();
        let glyph = context_menu::ICON.px(&theme);
        let tip = format!("{}\n{}", repo.name_with_owner, repo_summary_tip(repo));
        Some(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .pr(DynamicSpacing::Base06.px(&theme))
                .child(
                    picker_entry(div().id("git-repo-chip"), &theme)
                        .flex_1()
                        .min_w_0()
                        .h(picker::entry_height(&theme))
                        .cursor_pointer()
                        .text_color(theme.text_secondary)
                        .child(icon(
                            if repo.is_private() {
                                "icons/lock.svg"
                            } else {
                                "icons/github.svg"
                            },
                            glyph,
                            theme.text_muted,
                        ))
                        .child(div().min_w_0().truncate().child(repo.name_with_owner.clone()))
                        .tip(tip)
                        .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| cx.open_url(&url)))
                        .map(|row| crate::motion::hover(row, "git-repo-chip", &theme, Hover::row(&theme))),
                )
                .child(
                    ChipButton::new("git-repo-star", ChipStyle::Picker)
                        .caret(false)
                        .leading(if repo.starred {
                            icon("icons/star-filled.svg", glyph, theme.warning)
                        } else {
                            icon("icons/star.svg", glyph, theme.text_muted)
                        })
                        .label(gh::compact_count(repo.stars))
                        .disabled(self.repo_star_busy)
                        .tip(if repo.starred {
                            tr!("git_panel.repo_unstar")
                        } else {
                            tr!("git_panel.repo_star")
                        })
                        .on_click(
                            &theme,
                            cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_repo_star(cx)),
                        ),
                )
                .into_any_element(),
        )
    }

    /// Open the branch's pull request, or offer to create one on a pushed branch.
    fn branch_pull_chip(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let glyph = context_menu::ICON.px(&theme);
        let row = picker_entry(div().id("git-branch-pull"), &theme)
            .debug_selector(|| "git-menu-pull".into())
            .h(picker::entry_height(&theme))
            .text_color(theme.text_secondary)
            .cursor_pointer();
        let row = match self.branch_pull.as_ref()? {
            Some(pull) => {
                let number = pull.number;
                let (state_glyph, state_color) = pull_state_mark(pull, theme);
                let checks = pull.checks_summary().map(|bucket| check_status_parts(bucket, theme));
                let mut tip = vec![pull.title.clone()];
                tip.extend(checks.as_ref().map(|(label, _, _)| label.clone()));
                tip.extend(review_decision_label(pull.review_decision.as_deref()));
                let tip = tip.join(" · ");
                row.child(icon(state_glyph, glyph, state_color))
                    .child(format!("#{number}"))
                    .children(checks.map(|(_, color, path)| icon(path, glyph, color)))
                    .tip(tip)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.branch_more_open = false;
                        this.open_branch_pull(number, cx)
                    }))
            }
            None => {
                if self.ahead_behind.is_none() || self.branch.as_deref()? == self.default_base() {
                    return None;
                }
                row.child(icon("icons/git-pull-request.svg", glyph, theme.text_muted))
                    .child(tr!("git_panel.create_pr"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.branch_more_open = false;
                        this.create_branch_pull(cx)
                    }))
            }
        };
        Some(crate::motion::hover(row, "git-branch-pull", &theme, Hover::row(&theme)))
    }

    /// The signed-in GitHub account at the right of the branch row: a quiet
    /// avatar pill (the reference's account mark), with the login on hover.
    fn github_account_chip(&self, theme: Theme) -> Option<AnyElement> {
        let user = self.gh_user.as_ref()?;
        let login = user.login.clone();
        Some(
            // Bespoke: an identity mark in a button-sized disc, not an action.
            icon_button_frame(div().id("git-account"), &theme, ButtonSize::Medium)
                .rounded_full()
                .raised(theme.control_face(theme.surface_elevated), &theme)
                .border_1()
                .border_color(theme.hairline())
                .tip(login)
                .child(avatar_image(
                    user.avatar_url.clone(),
                    &user.login,
                    "",
                    theme,
                ))
                .into_any_element(),
        )
    }

    /// The "…" branch-actions button beside Sync. Merge-onto / rebase-onto
    /// and rename live here so the branch picker stays a pure switcher.
    fn branch_more_controls(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        div()
            .relative()
            .flex_none()
            .child(
                IconButton::new("git-branch-more", "icons/more.svg")
                    .size(ButtonSize::Medium)
                    .open(self.branch_more_open)
                    .ink(theme.text_secondary)
                    .tip(tr!("git_panel.tip_more"))
                    .on_click(
                        &theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.toggle_branch_more(cx);
                        }),
                    ),
            )
            .children(self.branch_more_menu(theme, cx))
            .into_any_element()
    }

    /// The branch-actions ("…") dropdown: merge/rebase onto a ref, rename.
    fn branch_more_menu(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = theme.for_floating();
        if !self.branch_more_open {
            return None;
        }
        let mut menu = popover_list(div().id("git-branch-more-popup"), &theme)
            .w(px(360.))
            .dismiss_on_outside(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.dismiss_branch_more(cx);
            }))
            .when(
                self.tab == GitTab::Changes
                    && self.tab.column_width(self.page_width).is_some()
                    && !self.include_unstaged
                    && !self.unstaged.is_empty(),
                |menu| {
                    menu.children(self.column_include_unstaged(theme, cx))
                        .child(menu_separator(theme))
                },
            )
            .children(self.github_menu_section(theme, cx))
            // The same four the top bar carries: the GitHub tabs have no
            // buttons for them, and a narrow bar shows only their icons.
            .children(self.transfers().into_iter().map(|transfer| {
                let action = transfer.action;
                menu_row_when(
                    transfer.enabled,
                    transfer.row_id,
                    transfer.icon,
                    &transfer.label,
                    theme,
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.branch_more_open = false;
                        this.run_transfer(action, cx);
                    }),
                )
            }))
            .child(menu_separator(theme))
            .child(menu_row(
                "git-more-refresh",
                "icons/rotate-ccw.svg",
                &tr!("common.refresh"),
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.branch_more_open = false;
                    this.refresh_from_button(cx);
                }),
            ))
            .child(menu_separator(theme))
            .child(menu_row(
                "git-more-merge",
                "icons/git-merge.svg",
                &tr!("git_panel.merge_branch"),
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.branch_more_open = false;
                    this.ref_menu = Some(RefTarget::Merge);
                    cx.notify();
                }),
            ))
            .child(menu_row(
                "git-more-rebase",
                "icons/git-compare.svg",
                &tr!("git_panel.rebase_onto"),
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.branch_more_open = false;
                    this.ref_menu = Some(RefTarget::Rebase);
                    cx.notify();
                }),
            ));
        if let Some(current) = self.branch.clone() {
            menu = menu.child(menu_separator(theme)).child(menu_row(
                "git-more-rename",
                "icons/pencil.svg",
                &tr!("git_panel.rename_branch"),
                theme,
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.branch_more_open = false;
                    this.open_branch_prompt(BranchPrompt::Rename(current.clone()), window, cx)
                }),
            ));
        }
        if self.gh_authenticated && self.has_remote && self.branch.is_some() {
            menu = menu.child(menu_separator(theme)).child(menu_row(
                "git-more-release",
                "icons/tag-01.svg",
                &tr!("git_panel.create_release"),
                theme,
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.branch_more_open = false;
                    this.release_draft = false;
                    this.open_branch_prompt(BranchPrompt::Release, window, cx)
                }),
            ));
        }
        Some(
            dropdown_below(
                DropdownAlign::End,
                px(6.),
                menu,
                "anchored_popover-in-20",
                &theme,
            )
            .into_any_element(),
        )
    }

    /// The persistent failure banner: a friendly title plus the raw command
    /// output, wrapped in full and copyable. It sits under the tab bar on
    /// every tab, so a push/pull/merge failure cannot be clipped to one
    /// truncated line or expire before it is read.
    fn failure_banner(&self, theme: Theme, cx: &Context<Self>) -> Option<AnyElement> {
        let failure = self.failure.as_ref()?;
        let copy_text = format!("{}: {}", failure.title, failure.detail);
        let mut actions = failure.recovery_actions();
        // Retry only makes sense when there is an attempt to repeat.
        if self.last_action.is_none() {
            actions.retain(|action| *action != RecoveryAction::Retry);
        }
        // With a remote configured, "remote not found" means a wrong URL or
        // missing access; creating another repository would not fix that.
        if self.has_remote {
            actions.retain(|action| *action != RecoveryAction::PublishToGithub);
        }
        // Forking goes through the user's own `gh` account.
        if !self.gh_authenticated {
            actions.retain(|action| *action != RecoveryAction::ForkAndPush);
        }
        let copy = IconButton::new("git-failure-copy", "icons/copy.svg")
            .size(ButtonSize::Compact)
            .ink(theme.text_secondary)
            .tip(tr!("git_panel.tip_copy_error"))
            .on_mouse_up(
                &theme,
                cx.listener(move |_, _, _, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy_text.clone()));
                }),
            );
        let dismiss = IconButton::new("git-failure-dismiss", "icons/x.svg")
            .size(ButtonSize::Compact)
            .ink(theme.text_secondary)
            .tip(tr!("git_panel.tip_dismiss"))
            .on_mouse_up(
                &theme,
                cx.listener(|this, _, _, cx| {
                    this.clear_failure();
                    cx.notify();
                }),
            );
        // The detail is git's own stderr: it can run long, so it scrolls in
        // place instead of pushing the page down.
        let detail = div()
            .id("git-failure-detail")
            .max_h(px(160.))
            .overflow_y_scroll()
            .text_size(TextSize::Small.px(&theme))
            .text_color(theme.text_secondary)
            .whitespace_normal()
            .child(failure.detail.clone());
        let mut banner = Banner::new(BannerTone::Error)
            .id("git-failure")
            .title(failure.title.clone())
            .line(detail)
            .action(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .child(copy)
                    .child(dismiss),
            );
        if !actions.is_empty() {
            banner = banner.line(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(DynamicSpacing::Base06.px(&theme))
                    .pt(DynamicSpacing::Base03.px(&theme))
                    .children(
                        actions
                            .into_iter()
                            .map(|action| recovery_button(action, theme, cx)),
                    ),
            );
        }
        Some(
            div()
                .flex_none()
                .mx(DynamicSpacing::Base20.px(&theme))
                .mt(DynamicSpacing::Base12.px(&theme))
                .child(banner.render(&theme))
                .into_any_element(),
        )
    }

    fn operation_bar(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let op = self.git_operation?;
        let conflicts = self.conflicts.len();
        let can_continue = conflicts == 0 && !self.operation_busy;
        let count_label = if conflicts == 1 {
            tr!("git_panel.op_conflicts_one", count = conflicts)
        } else {
            tr!("git_panel.op_conflicts_other", count = conflicts)
        };

        let mut buttons = div()
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base06.px(&theme))
            .flex_none();
        if op.can_skip() {
            buttons = buttons.child(action_button(
                "git-op-skip",
                &tr!("git_panel.op_skip"),
                None,
                false,
                self.operation_busy,
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| this.skip_operation(cx)),
            ));
        }
        buttons = buttons
            .child(action_button(
                "git-op-abort",
                &tr!("git_panel.op_abort"),
                None,
                false,
                self.operation_busy,
                theme,
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.pending_confirm = Some(PendingConfirm::Abort(op));
                    cx.notify();
                }),
            ))
            .child(action_button(
                "git-op-continue",
                &tr!("git_panel.op_continue"),
                Some(if self.operation_busy {
                    spinner(
                        "git-op-spinner",
                        ButtonSize::Medium.icon_size().px(&theme),
                        theme.accent_text,
                        theme,
                    )
                } else {
                    icon(
                        "icons/check.svg",
                        ButtonSize::Medium.icon_size().px(&theme),
                        theme.action_fg,
                    )
                    .into_any_element()
                }),
                true,
                !can_continue,
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| this.continue_operation(cx)),
            ));

        // An operation in progress is a warning notice: the shared banner,
        // with the operation's own glyph and the controls that finish it.
        let conflict_chips = (!self.conflicts.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap(DynamicSpacing::Base06.px(&theme))
                .children(self.conflicts.iter().take(8).map(|path| {
                    let target = path.clone();
                    Button::keyed(
                        gpui::ElementId::Name(format!("git-conflict-{path}").into()),
                        ButtonVariant::Secondary,
                    )
                    .size(ButtonSize::Default)
                    .render(&theme)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.open_path(target.clone(), window, cx)
                    }))
                    .child(path.clone())
                }))
        });
        let mut banner = Banner::new(BannerTone::Warning)
            .id("git-operation")
            .glyph(icon(
                "icons/git-merge.svg",
                IconSize::Medium.px(&theme),
                theme.warning,
            ))
            .title(tr!(op.label_key()))
            .action(buttons);
        if conflicts > 0 {
            banner = banner.detail(count_label);
        }
        if let Some(chips) = conflict_chips {
            banner = banner.line(chips);
        }
        Some(
            div()
                .flex_none()
                .mx(DynamicSpacing::Base20.px(&theme))
                .mt(DynamicSpacing::Base12.px(&theme))
                .child(banner.render(&theme))
                .into_any_element(),
        )
    }

    fn changes_tab(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let has_changes = !self.staged.is_empty() || !self.unstaged.is_empty();
        if let Some(column) = GitTab::Changes.column_width(self.page_width) {
            // Keep both cards mounted when the last change disappears. The
            // clean review retains its sync and publish actions.
            return div()
                .debug_selector(|| "git-changes-split".into())
                .flex_1()
                .min_h_0()
                .flex()
                .gap(DynamicSpacing::Base08.px(&theme))
                .px(DynamicSpacing::Base08.px(&theme))
                .pb(DynamicSpacing::Base08.px(&theme))
                .child(
                    div()
                        .debug_selector(|| "git-changes-column".into())
                        .w(column)
                        .flex_none()
                        .min_h_0()
                        .overflow_hidden()
                        .map(|card| git_card(card, theme))
                        .flex()
                        .flex_col()
                        .child(self.column_commit_card(theme, cx))
                        .child(self.changes_list(theme, cx))
                        .when(self.include_unstaged, |column| {
                            column.children(self.column_include_unstaged(theme, cx))
                        }),
                )
                .child(
                    div()
                        .debug_selector(|| "git-changes-diff".into())
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .overflow_hidden()
                        .map(|card| git_card(card, theme))
                        // The diff's tinted rows stop short of the card's
                        // rounded bottom corners (a rectangle clip would
                        // square them).
                        .pb(DynamicSpacing::Base12.px(&theme))
                        .flex()
                        .flex_col()
                        .children(self.changes_diff_header(theme, cx))
                        .child(self.review.clone())
                        .children((!has_changes).then(|| self.commit_bar(theme, cx))),
                )
                .into_any_element();
        }
        // A narrow page: the diff browser (the same view the
        // Review pane shows) above the commit bar. Stashes live on their own
        // tab.
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.review.clone())
            .child(self.commit_bar(theme, cx))
            .into_any_element()
    }

    /// The Changes column's commit card (the Cape design): the message
    /// editor on a raised card with Generate and the ⌘↵ hint
    /// along its foot; under it the full-width Commit button and Commit and
    /// push. The include-unstaged option stays below the scrolling list.
    fn column_commit_card(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.pending.is_some() || self.generating || self.operation_busy;
        // What a commit would take: the staged paths, plus the unstaged ones
        // when they are included (a path in both counts once).
        let mut paths: HashSet<&str> = self.staged.iter().map(|row| row.path.as_str()).collect();
        if self.include_unstaged {
            paths.extend(self.unstaged.iter().map(|row| row.path.as_str()));
        }
        let committing = paths.len();
        let can_commit = !busy && committing > 0;
        let commit_label = if self.generating {
            tr!("git_panel.generating_short").to_string()
        } else if committing == 0 {
            tr!("git_panel.commit").to_string()
        } else if committing == 1 {
            tr!("git_panel.commit_files_one", count = committing).to_string()
        } else {
            tr!("git_panel.commit_files_other", count = committing).to_string()
        };
        let generate = {
            let generate = Button::keyed("git-generate", ButtonVariant::Ghost)
                .disabled(self.remote.is_some() || (self.staged.is_empty() && self.unstaged.is_empty()));
            // Generation reads this Mac's folder; a host page keeps the
            // control, disabled, with the reason.
            let generate = match self.remote.is_some() {
                true => generate.tip(tr!("remote_git.generate_unavailable")),
                false => generate,
            };
            generate
                .icon("icons/magic-wand.svg")
                .label(if self.generating {
                    tr!("git_panel.generating_short")
                } else {
                    tr!("git_panel.generate")
                })
                .loading(self.generating)
                .on_click(
                    &theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.generate(cx)),
                )
        };
        let card = div()
            .id("git-commit-box")
            .debug_selector(|| "git-commit-box".into())
            .w_full()
            .min_h(theme.ui_px(144.))
            .min_w_0()
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base08.px(&theme))
            .px(DynamicSpacing::Base12.px(&theme))
            .pt(DynamicSpacing::Base12.px(&theme))
            .pb(theme.ui_px(10.))
            .rounded(crate::theme::tokens::panel::RADIUS.px(&theme))
            .border_1()
            .border_color(theme.hairline_subtle())
            .bg(theme.page_fill(theme.surface_elevated))
            .text_color(theme.text_primary)
            .text_size(theme.ui_px(13.))
            // Clicking the card's padding focuses the editor, as the chat
            // composer does.
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.message.read(cx).focus_handle(cx).focus(window, cx);
                }),
            )
            .on_action(cx.listener(|this, _: &crate::GitCommitSubmit, _, cx| {
                this.on_commit(GitAction::Commit, cx)
            }))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .min_h(px(56.))
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(self.message.clone()),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base04.px(&theme))
                    .child(self.commit_model_controls(true, theme, cx))
                    .child(generate)
                    .child(div().flex_1())
                    .child(crate::ui::prelude::kbd_shortcut("secondary-enter", &theme)),
            );
        let actions = div()
            .debug_selector(|| "git-commit-actions".into())
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base08.px(&theme))
            .child(
                Button::new("git-commit", ButtonVariant::Primary)
                    .size(ButtonSize::Large)
                    .label(commit_label)
                    .loading(self.generating)
                    .disabled(!can_commit)
                    .on_click(
                        &theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.on_commit(GitAction::Commit, cx)
                        }),
                    )
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .justify_center(),
            )
            .child(
                Button::new("git-commit-push", ButtonVariant::Secondary)
                    .size(ButtonSize::Large)
                    .label(tr!("git_panel.commit_and_push"))
                    .disabled(!can_commit)
                    .on_click(
                        &theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.on_commit(GitAction::CommitAndPush, cx)
                        }),
                    )
                    .px(DynamicSpacing::Base12.px(&theme)),
            );
        div()
            .flex_none()
            .px(DynamicSpacing::Base16.px(&theme))
            .pt(DynamicSpacing::Base16.px(&theme))
            .pb(theme.ui_px(14.))
            .flex()
            .flex_col()
            .gap(theme.ui_px(10.))
            .child(card)
            .child(actions)
            .into_any_element()
    }

    fn column_include_unstaged(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        (!self.unstaged.is_empty()).then(|| {
            let row = div().id("git-include-unstaged-row");
            let row = if self.include_unstaged {
                row.h(ButtonSize::Medium.height(&theme))
                    .px(DynamicSpacing::Base06.px(&theme))
                    .mx(DynamicSpacing::Base08.px(&theme))
                    .mb(DynamicSpacing::Base08.px(&theme))
                    .rounded(button::RADIUS.px(&theme))
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .text_size(TextSize::Small.px(&theme))
            } else {
                picker_entry(row, &theme).h(picker::entry_height(&theme))
            };
            row.flex_none()
                .cursor_pointer()
                .lift(&theme, Lift::state(&theme))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.include_unstaged = !this.include_unstaged;
                    this.branch_more_open = false;
                    cx.notify();
                }))
                .child(check_box(self.include_unstaged, theme).when(!self.include_unstaged, |box_| {
                    box_.size(context_menu::ICON.px(&theme))
                }))
                .text_color(theme.text_secondary)
                .child(tr!("git_panel.include_unstaged_changes"))
                .into_any_element()
        })
    }

    /// The diff card's header for the file the column selected: its status
    /// letter, name, folder and line counts, the Unified / Split switch, and
    /// Stage file or Unstage file for the copy shown.
    fn changes_diff_header(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (path, occurrence) = self.review.read(cx).selected_entry()?;
        let split = self.review.read(cx).is_split();
        let staged_row = self.staged.iter().find(|row| row.path == path);
        let staged = occurrence == 0 && staged_row.is_some();
        let (badge, additions, deletions) = if staged {
            let row = staged_row?;
            (row.staged_badge(), row.staged_additions, row.staged_deletions)
        } else {
            let row = self.unstaged.iter().find(|row| row.path == path)?;
            (row.change_badge(), row.unstaged_additions, row.unstaged_deletions)
        };
        let (folder, name) = match path.rsplit_once('/') {
            Some((folder, name)) => (Some(folder.to_string()), name.to_string()),
            None => (None, path.clone()),
        };
        let unified_pane = self.review.clone();
        let split_pane = self.review.clone();
        Some(
            div()
                .debug_selector(|| "git-diff-header".into())
                .h(px(52.))
                .flex_none()
                .px(theme.ui_px(18.))
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base12.px(&theme))
                .child(status_letter(badge, theme))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(DynamicSpacing::Base08.px(&theme))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(theme.ui_px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_primary)
                                .child(name),
                        )
                        .children(folder.map(|folder| {
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(TextSize::Small.px(&theme))
                                .text_color(theme.text_muted)
                                .child(folder)
                        })),
                )
                .child(line_delta(additions, deletions, theme))
                .child(div().flex_1())
                .child(
                    crate::ui::button::ButtonGroup::new()
                        .segment(
                            "git-diff-unified",
                            div().child(tr!("git_panel.unified")),
                            !split,
                            move |_, _, cx| {
                                unified_pane.update(cx, |pane, cx| pane.set_split(false, cx))
                            },
                        )
                        .segment(
                            "git-diff-split",
                            div().child(tr!("git_panel.split")),
                            split,
                            move |_, _, cx| {
                                split_pane.update(cx, |pane, cx| pane.set_split(true, cx))
                            },
                        )
                        .render(&theme),
                )
                .child(
                    Button::new("git-diff-stage-file", ButtonVariant::Secondary)
                        .size(ButtonSize::Medium)
                        .label(if staged {
                            tr!("git_panel.unstage_file")
                        } else {
                            tr!("git_panel.stage_file")
                        })
                        .on_click(
                            &theme,
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if staged {
                                    this.unstage(path.clone(), cx)
                                } else {
                                    this.stage(path.clone(), cx)
                                }
                            }),
                        ),
                )
                .into_any_element(),
        )
    }

    /// The Changes column's file list: Staged, then Changes, each under the
    /// shared group label with its bulk action as a quiet text button. A row
    /// selects its file in the diff; its own stage / unstage / discard show
    /// with the pointer or on the selected row.
    fn changes_list(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.review.read(cx).selected_entry();
        let staged_paths: HashSet<&str> = self.staged.iter().map(|row| row.path.as_str()).collect();
        let mut list = div()
            .id("git-changes-list")
            .debug_selector(|| "git-changes-list".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .pb(DynamicSpacing::Base08.px(&theme));
        let header = |label: String, count: usize, actions: AnyElement| {
            div()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base04.px(&theme))
                .pl(DynamicSpacing::Base16.px(&theme))
                .pr(DynamicSpacing::Base08.px(&theme))
                .flex_none()
                .h(theme.ui_px(37.))
                .pt(DynamicSpacing::Base08.px(&theme))
                .child(section_title(&label, count, theme))
                .child(div().flex_1())
                .child(actions)
        };
        let text_action = |id: &'static str, label: String| {
            Button::new(id, ButtonVariant::Ghost)
                .size(ButtonSize::Default)
                .label(label)
        };
        if !self.staged.is_empty() {
            list = list.child(header(
                tr!("git_panel.section_staged"),
                self.staged.len(),
                text_action("git-list-unstage-all", tr!("git_panel.unstage_all"))
                    .on_click(
                        &theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| this.unstage_all(cx)),
                    )
                    .into_any_element(),
            ));
            for row in &self.staged {
                let entry = ChangeEntry {
                    section: "staged",
                    path: &row.path,
                    badge: row.staged_badge(),
                    additions: row.staged_additions,
                    deletions: row.staged_deletions,
                    occurrence: 0,
                };
                let is_selected = selected
                    .as_ref()
                    .is_some_and(|(path, n)| path == &row.path && *n == 0);
                list = list.child(self.change_row(entry, is_selected, theme, cx));
            }
        }
        if !self.unstaged.is_empty() {
            list = list.child(header(
                tr!("git_panel.section_changes"),
                self.unstaged.len(),
                div()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base02.px(&theme))
                    .child(
                        text_action("git-list-stage-all", tr!("git_panel.stage_all")).on_click(
                            &theme,
                            cx.listener(|this, _: &ClickEvent, _, cx| this.stage_all(cx)),
                        ),
                    )
                    .child(review_toolbar_button(
                        "git-list-discard-all",
                        "icons/trash.svg",
                        tr!("git_panel.discard_all"),
                        theme.error,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.pending_confirm = Some(PendingConfirm::DiscardAll);
                            cx.notify();
                        }),
                    ))
                    .into_any_element(),
            ));
            for row in &self.unstaged {
                // The diff lists a path that is staged too once per section,
                // Staged first: this row means the second copy.
                let occurrence = usize::from(staged_paths.contains(row.path.as_str()));
                let entry = ChangeEntry {
                    section: "changes",
                    path: &row.path,
                    badge: row.change_badge(),
                    additions: row.unstaged_additions,
                    deletions: row.unstaged_deletions,
                    occurrence,
                };
                let is_selected = selected
                    .as_ref()
                    .is_some_and(|(path, n)| path == &row.path && *n == occurrence);
                list = list.child(self.change_row(entry, is_selected, theme, cx));
            }
        }
        list.into_any_element()
    }

    /// One changed file in the Changes column: its status letter, name, its
    /// folder in muted ink, the row's actions and its line counts.
    fn change_row(
        &self,
        entry: ChangeEntry<'_>,
        selected: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = entry.path.to_string();
        let (folder, name) = match path.rsplit_once('/') {
            Some((folder, name)) => (Some(folder.to_string()), name.to_string()),
            None => (None, path.clone()),
        };
        let group: gpui::SharedString = format!("git-change-{}-{path}", entry.section).into();
        let mut actions = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(DynamicSpacing::Base02.px(&theme));
        if entry.section == "staged" {
            let unstage_path = path.clone();
            actions = actions.child(review_action_icon(
                format!("git-list-unstage-{path}"),
                "icons/minus.svg",
                "git_panel.tip_unstage",
                theme,
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.unstage(unstage_path.clone(), cx)
                }),
            ));
        } else {
            let stage_path = path.clone();
            let discard_path = path.clone();
            actions = actions
                .child(review_action_icon(
                    format!("git-list-stage-{path}"),
                    "icons/plus.svg",
                    "git_panel.tip_stage",
                    theme,
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.stage(stage_path.clone(), cx)
                    }),
                ))
                .child(review_action_icon(
                    format!("git-list-discard-{path}"),
                    "icons/trash.svg",
                    "git_panel.tip_discard",
                    theme,
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.pending_confirm =
                            Some(PendingConfirm::DiscardPath(discard_path.clone()));
                        cx.notify();
                    }),
                ));
        }
        let occurrence = entry.occurrence;
        let select_path = path.clone();
        let fade_key = group.clone();
        let row = crate::ui::row::picker_entry(
            div()
                .id(gpui::ElementId::Name(group.clone()))
                .debug_selector({
                    let selector = format!("git-change-row-{}-{path}", entry.section);
                    move || selector
                })
                .group(group),
            &theme,
        )
        .h(ButtonSize::Large.height(&theme))
        .min_h(ButtonSize::Large.height(&theme))
        .flex_none()
        .mx(DynamicSpacing::Base08.px(&theme))
        .px(DynamicSpacing::Base08.px(&theme))
        .py(px(0.))
        .gap(theme.ui_px(10.))
        .text_size(theme.ui_px(13.))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.review.update(cx, |pane, cx| {
                pane.select_path(&select_path, occurrence, cx)
            });
            cx.notify();
        }))
        .child(status_letter(entry.badge, theme))
        .child(
            div()
                .flex_none()
                .max_w(gpui::relative(0.6))
                .truncate()
                .text_color(theme.text_primary)
                .child(name),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_muted)
                .children(folder),
        )
        // The row's actions arrive with its wash; the open row keeps them.
        .child(if selected {
            actions.into_any_element()
        } else {
            follow_group(div(), fade_key.clone(), Follow::Reveal)
                .flex_none()
                .child(actions)
                .into_any_element()
        })
        .child(line_delta(entry.additions, entry.deletions, theme));
        // The selected row keeps its accent wash under the pointer too.
        let hover = Hover::row(&theme).chosen(selected.then(|| theme.accent.opacity(0.13)));
        crate::motion::hover(row, fade_key, &theme, hover)
    }

    fn commit_bar(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.pending.is_some() || self.generating || self.operation_busy;
        let has_changes = !self.staged.is_empty() || !self.unstaged.is_empty();
        let can_commit = !busy
            && (!self.staged.is_empty() || (self.include_unstaged && !self.unstaged.is_empty()));
        let (ahead, has_upstream) = match self.ahead_behind {
            Some((ahead, _)) => (ahead, true),
            None => (0, false),
        };
        let behind = self.ahead_behind.map(|(_, behind)| behind).unwrap_or(0);
        let actions = bar_actions(
            has_changes,
            ahead,
            has_upstream,
            self.has_commits,
            behind,
            self.has_remote,
        );
        // A remote checkout offers only what the host scripts can do: no pull,
        // merge, rebase or force, and no GitHub-repository creation from here.
        let actions = if self.remote.is_some() {
            match actions {
                BarActions::Pull { .. } | BarActions::Merge { .. } => BarActions::UpToDate,
                BarActions::PublishGithub => BarActions::Push { publish: true },
                other => other,
            }
        } else {
            actions
        };
        let commit_and_push_label = tr!("git_panel.commit_and_push");
        let commit_label = if self.generating {
            tr!("git_panel.generating_short")
        } else {
            tr!("git_panel.commit")
        };
        let push_label = if matches!(actions, BarActions::Push { publish: true }) {
            tr!("git_panel.publish_branch")
        } else {
            tr!("git_panel.push")
        };
        // What the bar reports and offers: the status leads, the action
        // trails. Only uncommitted work brings the message editor — a clean
        // tree has nothing for a commit message to describe, so its states
        // (in sync, push, pull, merge) are one row on the page's 16px edge.
        let status_text = |text: String| {
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_muted)
                .child(text)
        };
        let (status, action): (Option<AnyElement>, Option<AnyElement>) = match actions {
            BarActions::Commit => (
                None,
                Some(
                    div()
                        .flex()
                        .items_center()
                        .gap(DynamicSpacing::Base08.px(&theme))
                        .child(action_button(
                            "git-commit-push",
                            &commit_and_push_label,
                            Some(
                                icon(
                                    "icons/cloud-upload.svg",
                                    ButtonSize::Medium.icon_size().px(&theme),
                                    theme.text_secondary,
                                )
                                .into_any_element(),
                            ),
                            false,
                            !can_commit,
                            theme,
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.on_commit(GitAction::CommitAndPush, cx)
                            }),
                        ))
                        .child(action_button(
                            "git-commit",
                            &commit_label,
                            Some(if self.generating {
                                spinner(
                                    "git-commit-spinner",
                                    ButtonSize::Medium.icon_size().px(&theme),
                                    theme.accent_text,
                                    theme,
                                )
                            } else {
                                icon(
                                    "icons/git-commit.svg",
                                    ButtonSize::Medium.icon_size().px(&theme),
                                    if can_commit {
                                        theme.action_fg
                                    } else {
                                        theme.text_muted
                                    },
                                )
                                .into_any_element()
                            }),
                            true,
                            !can_commit,
                            theme,
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.on_commit(GitAction::Commit, cx)
                            }),
                        ))
                        .into_any_element(),
                ),
            ),
            BarActions::Push { publish: _ } => (
                None,
                Some(action_button(
                    "git-push",
                    &push_label,
                    Some(
                        icon(
                            "icons/arrow-up.svg",
                            ButtonSize::Medium.icon_size().px(&theme),
                            if busy {
                                theme.text_muted
                            } else {
                                theme.action_fg
                            },
                        )
                        .into_any_element(),
                    ),
                    true,
                    busy,
                    theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.run_git_action(GitAction::Push, None, cx)
                    }),
                )),
            ),
            BarActions::PublishGithub => (
                Some(status_text(tr!("git_panel.no_remote")).into_any_element()),
                Some(action_button(
                    "git-publish-github",
                    &tr!("git_panel.publish_github"),
                    Some(
                        icon(
                            "icons/github.svg",
                            ButtonSize::Medium.icon_size().px(&theme),
                            if busy {
                                theme.text_muted
                            } else {
                                theme.action_fg
                            },
                        )
                        .into_any_element(),
                    ),
                    true,
                    busy,
                    theme,
                    cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.open_branch_prompt(BranchPrompt::Publish, window, cx)
                    }),
                )),
            ),
            BarActions::Pull { behind } => (
                Some(status_text(tr!("git_panel.behind", count = behind)).into_any_element()),
                Some(action_button(
                    "git-pull",
                    &tr!("git_panel.pull"),
                    Some(
                        icon(
                            "icons/arrow-down.svg",
                            ButtonSize::Medium.icon_size().px(&theme),
                            theme.text_secondary,
                        )
                        .into_any_element(),
                    ),
                    false,
                    busy,
                    theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.run_git_action(GitAction::Pull, None, cx)
                    }),
                )),
            ),
            BarActions::Merge { behind } => (
                Some(
                    status_text(tr!("git_panel.diverged_behind", count = behind))
                        .into_any_element(),
                ),
                Some(action_button(
                    "git-merge",
                    &tr!("git_panel.merge"),
                    Some(
                        icon(
                            "icons/git-merge.svg",
                            ButtonSize::Medium.icon_size().px(&theme),
                            theme.text_secondary,
                        )
                        .into_any_element(),
                    ),
                    false,
                    busy,
                    theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.run_git_action(GitAction::Merge, None, cx)
                    }),
                )),
            ),
            // In sync: the label reads on its own; the check only reinforces it.
            BarActions::UpToDate => (
                Some(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(DynamicSpacing::Base06.px(&theme))
                        .child(icon(
                            "icons/circle-check.svg",
                            IconSize::Medium.px(&theme),
                            theme.success,
                        ))
                        .child(status_text(tr!("git_panel.up_to_date").to_string()))
                        .into_any_element(),
                ),
                None,
            ),
        };
        if !matches!(actions, BarActions::Commit) {
            // One stable status row: the same height in every
            // clean-tree state, so a push or pull settling moves nothing.
            return div()
                .debug_selector(|| "git-sync-status".into())
                .flex_none()
                .h(DynamicSpacing::Base48.px(&theme))
                .px(DynamicSpacing::Base16.px(&theme))
                .border_t_1()
                .border_color(theme.hairline())
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base08.px(&theme))
                .children(status)
                .child(div().flex_1())
                .children(action)
                .into_any_element();
        }
        div()
            .flex_none()
            .px(DynamicSpacing::Base20.px(&theme))
            .pt(DynamicSpacing::Base12.px(&theme))
            .pb(DynamicSpacing::Base12.px(&theme))
            .border_t_1()
            .border_color(theme.hairline())
            .flex()
            .flex_col()
            .child(
                // The commit box mirrors the chat composer: the multi-line
                // message editor and its action row share one rounded, lifted
                // surface. The editor grows to six rows before scrolling, so
                // a conventional-commit body has room; Enter inserts a newline
                // and Cmd/Ctrl+Enter commits.
                div()
                    .id("git-commit-box")
                    .debug_selector(|| "git-commit-box".into())
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(DynamicSpacing::Base12.px(&theme))
                    .px(DynamicSpacing::Base16.px(&theme))
                    .pt(DynamicSpacing::Base12.px(&theme))
                    .pb(DynamicSpacing::Base12.px(&theme))
                    .rounded(input::RADIUS.px(&theme))
                    .border_1()
                    .border_color(theme.hairline())
                    .bg(theme.page_fill(theme.surface_secondary))
                    .text_size(TextSize::Default.px(&theme))
                    // Clicking the box's padding focuses the editor, the way
                    // the chat composer does.
                    .on_mouse_up(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.message.read(cx).focus_handle(cx).focus(window, cx);
                        }),
                    )
                    .on_action(cx.listener(|this, _: &crate::GitCommitSubmit, _, cx| {
                        this.on_commit(GitAction::Commit, cx)
                    }))
                    .child(
                        // A fixed min height keeps the bar stable while the
                        // field is empty, and the editor stretches to fill it
                        // so the whole text area is clickable, not just the
                        // first line.
                        div()
                            .w_full()
                            .min_w_0()
                            .min_h(px(56.))
                            .flex()
                            .flex_col()
                            .child(self.message.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(DynamicSpacing::Base12.px(&theme))
                            .children((!self.unstaged.is_empty()).then(|| {
                                div()
                                    .id("git-include-unstaged-row")
                                    .h(ButtonSize::Medium.height(&theme))
                                    .px(DynamicSpacing::Base06.px(&theme))
                                    .ml(px(-6.))
                                    .rounded(button::RADIUS.px(&theme))
                                    .flex()
                                    .items_center()
                                    .gap(DynamicSpacing::Base08.px(&theme))
                                    .cursor_pointer()
                                    .lift(&theme, Lift::state(&theme))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.include_unstaged = !this.include_unstaged;
                                        cx.notify();
                                    }))
                                    .child(check_box(self.include_unstaged, theme))
                                    .child(
                                        div()
                                            .text_size(TextSize::Small.px(&theme))
                                            .text_color(theme.text_secondary)
                                            .child(tr!("git_panel.include_unstaged_changes")),
                                    )
                                    .children(self.include_unstaged.then(|| {
                                        let (additions, deletions) = self.unstaged_stats();
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(DynamicSpacing::Base08.px(&theme))
                                            .text_size(TextSize::Small.px(&theme))
                                            .child(
                                                div()
                                                    .text_color(theme.success)
                                                    .child(crate::ui::text::number("included-add", format!("+{additions}"))),
                                            )
                                            .child(
                                                div()
                                                    .text_color(theme.error)
                                                    .child(crate::ui::text::number("included-delete", format!("-{deletions}"))),
                                            )
                                    }))
                            }))
                            .child(div().flex_1())
                            .children(has_changes.then(|| {
                                // The model chip and Generate sit left of the
                                // commit actions on the footer row, where they
                                // no longer compete with the message field for
                                // horizontal space.
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(DynamicSpacing::Base08.px(&theme))
                                    .child(self.commit_model_controls(false, theme, cx))
                                    .child({
                                        let generate =
                                            Button::keyed("git-generate", ButtonVariant::Secondary)
                                                .disabled(self.remote.is_some());
                                        // Generation reads this Mac's folder; a host page
                                        // keeps the control, disabled, with the reason.
                                        let generate = match self.remote.is_some() {
                                            true => {
                                                generate.tip(tr!("remote_git.generate_unavailable"))
                                            }
                                            false => generate,
                                        };
                                        generate
                                            .icon("icons/magic-wand.svg")
                                            .label(if self.generating {
                                                tr!("git_panel.generating_short")
                                            } else {
                                                tr!("git_panel.generate")
                                            })
                                            .loading(self.generating)
                                            .on_click(
                                                &theme,
                                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                                    this.generate(cx)
                                                }),
                                            )
                                    })
                            }))
                            .children(action),
                    ),
            )
            .into_any_element()
    }

    /// The unstaged section's aggregate `+N -M`, shown beside the commit
    /// bar's "Include unstaged changes" toggle.
    fn unstaged_stats(&self) -> (u64, u64) {
        let additions = self.unstaged.iter().map(|row| row.unstaged_additions).sum();
        let deletions = self.unstaged.iter().map(|row| row.unstaged_deletions).sum();
        (additions, deletions)
    }

    /// The Stashes tab: the stack with pop / apply / drop, plus the parking
    /// action. It lives on its own tab so the Changes tab stays the review
    /// browser plus commit bar.
    fn stashes_tab(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        if let Some(column) = GitTab::Stashes.column_width(self.page_width) {
            return self.stashes_split_view(column, theme, cx);
        }
        let count = self.stashes.len();
        let has_changes = !self.staged.is_empty() || !self.unstaged.is_empty();
        let mut header = div()
            .id("git-stashes-header")
            .flex_none()
            .px(DynamicSpacing::Base20.px(&theme))
            .pt(DynamicSpacing::Base12.px(&theme))
            .pb(DynamicSpacing::Base08.px(&theme))
            .border_b_1()
            .border_color(theme.hairline())
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base08.px(&theme))
            .child(section_title(&tr!("git_panel.stashes"), count, theme))
            .child(div().flex_1());
        if has_changes {
            header = header.child(
                Button::new("git-stash-all", ButtonVariant::Secondary)
                    .size(ButtonSize::Medium)
                    .icon("icons/archive.svg")
                    .label(tr!("git_panel.stash_changes"))
                    .on_click(
                        &theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.stash_push(cx);
                        }),
                    ),
            );
        }
        let body = if self.stashes.is_empty() {
            empty_note(
                theme,
                "icons/archive.svg",
                &tr!("git_panel.no_stashes"),
                None,
            )
        } else {
            let mut list = div()
                .flex()
                .flex_col()
                .py(DynamicSpacing::Base06.px(&theme));
            for stash in &self.stashes {
                list = list.child(stash_row(stash, theme, cx));
            }
            div()
                .id("git-stashes-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(list)
                .into_any_element()
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(header)
            .child(body)
            .into_any_element()
    }

    /// The Cape design's Stashes: a column with the stash form and the stack,
    /// beside a card for the selected stash.
    fn stashes_split_view(&self, column: Pixels, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div()
            .id("git-stashes-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .pb(DynamicSpacing::Base08.px(&theme))
            .child(
                div()
                    .px(DynamicSpacing::Base16.px(&theme))
                    .pt(DynamicSpacing::Base12.px(&theme))
                    .pb(DynamicSpacing::Base04.px(&theme))
                    .child(section_title(
                        &tr!("git_panel.stashes"),
                        self.stashes.len(),
                        theme,
                    )),
            );
        if self.stashes.is_empty() {
            list = list.child(empty_note(
                theme,
                "icons/archive.svg",
                &tr!("git_panel.no_stashes"),
                None,
            ));
        }
        for stash in &self.stashes {
            let hash = stash.hash.clone();
            list = list.child(stash_list_row(
                stash,
                self.selected_stash.as_ref() == Some(&hash),
                theme,
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.select_stash(hash.clone(), cx)
                }),
            ));
        }
        div()
            .debug_selector(|| "git-stashes-split".into())
            .flex_1()
            .min_h_0()
            .flex()
            .gap(DynamicSpacing::Base08.px(&theme))
            .px(DynamicSpacing::Base08.px(&theme))
            .pb(DynamicSpacing::Base08.px(&theme))
            .child(
                div()
                    .debug_selector(|| "git-stashes-column".into())
                    .w(column)
                    .flex_none()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .map(|card| git_card(card, theme))
                    .child(self.stash_form(theme, cx))
                    .child(list),
            )
            .child(
                div()
                    .debug_selector(|| "git-stashes-detail".into())
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .map(|card| git_card(card, theme))
                    .child(self.stash_detail(theme, cx)),
            )
            .into_any_element()
    }

    /// The stash form on its raised card: an optional name and the untracked
    /// choice (this Mac only — a host's push is fixed), then the button that
    /// counts what it would take.
    fn stash_form(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let local = self.remote.is_none();
        let untracked = local && !self.stash_include_untracked;
        let paths: HashSet<&str> = self
            .staged
            .iter()
            .chain(self.unstaged.iter())
            .filter(|row| !(untracked && row.change_badge() == '?'))
            .map(|row| row.path.as_str())
            .collect();
        let count = paths.len();
        let busy = self.pending.is_some() || self.operation_busy;
        let label = match count {
            0 => tr!("git_panel.stash_changes"),
            1 => tr!("git_panel.stash_count_one", count = count),
            _ => tr!("git_panel.stash_count_other", count = count),
        };
        let button = Button::new("git-stash-push", ButtonVariant::Secondary)
            .size(ButtonSize::Medium)
            .label(label)
            .disabled(busy || count == 0)
            .on_click(
                &theme,
                cx.listener(|this, _: &ClickEvent, _, cx| this.stash_push_from_form(cx)),
            );
        let toggle = local.then(|| {
            let row = div()
                .id("git-stash-untracked-row")
                .h(ButtonSize::Medium.height(&theme))
                .px(DynamicSpacing::Base06.px(&theme))
                .ml(px(-6.))
                .rounded(button::RADIUS.px(&theme))
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base08.px(&theme))
                .child(crate::ui::switch::switch(
                    "git-stash-untracked",
                    tr!("git_panel.include_untracked_files"),
                    self.stash_include_untracked,
                    &theme,
                    {
                        let panel = cx.entity().downgrade();
                        move |_, cx| {
                            let _ = panel.update(cx, |this, cx| {
                                this.stash_include_untracked = !this.stash_include_untracked;
                                cx.notify();
                            });
                        }
                    },
                ))
                .child(
                    div()
                        .id("git-stash-untracked-label")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.stash_include_untracked = !this.stash_include_untracked;
                            cx.notify();
                        }))
                        .text_size(TextSize::Small.px(&theme))
                        .text_color(theme.text_secondary)
                        .child(tr!("git_panel.include_untracked_files")),
                );
            crate::motion::hover(row, "git-stash-untracked-row", &theme, Hover::wash(&theme))
        });
        div()
            .flex_none()
            .px(DynamicSpacing::Base16.px(&theme))
            .pt(DynamicSpacing::Base16.px(&theme))
            .child(
                div()
                    .debug_selector(|| "git-stash-form".into())
                    .p(DynamicSpacing::Base16.px(&theme))
                    .rounded(crate::theme::tokens::panel::RADIUS.px(&theme))
                    .border_1()
                    .border_color(theme.hairline_subtle())
                    .bg(theme.page_fill(theme.surface_elevated))
                    .flex()
                    .flex_col()
                    .gap(DynamicSpacing::Base12.px(&theme))
                    .on_action(cx.listener(|this, _: &crate::PickerConfirm, _, cx| {
                        this.stash_push_from_form(cx)
                    }))
                    .when(local, |form| {
                        form.child(div().w_full().min_w_0().child(self.stash_message.clone()))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(DynamicSpacing::Base08.px(&theme))
                            .children(toggle)
                            .child(div().flex_1())
                            .child(button),
                    ),
            )
            .into_any_element()
    }

    /// The selected stash: its ref, branch and age over its name, Drop /
    /// Apply / Pop, then its files and the open file's diff.
    fn stash_detail(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(stash) = self.shown_stash() else {
            return empty_note(
                theme,
                "icons/archive.svg",
                &tr!("git_panel.select_stash_hint"),
                None,
            );
        };
        let index = stash.index;
        let busy = self.pending.is_some() || self.operation_busy;
        let dot = || div().child("\u{00b7}");
        let meta = div()
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base06.px(&theme))
            .text_size(TextSize::Small.px(&theme))
            .text_color(theme.text_muted)
            .child(
                div()
                    .font_family(theme::code_font_family())
                    .child(format!("stash@{{{index}}}")),
            )
            .children(stash.branch().map(|branch| {
                div()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base06.px(&theme))
                    .child(dot())
                    .child(tr!("git_panel.stash_on_branch", branch = branch))
            }))
            .children((!stash.relative.is_empty()).then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base06.px(&theme))
                    .child(dot())
                    .child(stash.relative.clone())
            }));
        let action = |id: &'static str, variant: ButtonVariant, label: String| {
            Button::new(id, variant)
                .size(ButtonSize::Medium)
                .label(label)
                .disabled(busy)
        };
        let header = div()
            .flex()
            .items_start()
            .gap(DynamicSpacing::Base12.px(&theme))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(DynamicSpacing::Base06.px(&theme))
                    .child(meta)
                    .child(
                        div()
                            .debug_selector(|| "git-stash-detail-title".into())
                            .text_size(theme.ui_px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .whitespace_normal()
                            .child(stash.title().to_string()),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base06.px(&theme))
                    .child(
                        action(
                            "git-stash-detail-drop",
                            ButtonVariant::QuietDestructive,
                            tr!("git_panel.stash_drop_action"),
                        )
                        .tip(tr!("git_panel.tip_stash_drop"))
                        .on_click(
                            &theme,
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.stash_drop(index, cx)
                            }),
                        ),
                    )
                    .child(
                        action(
                            "git-stash-detail-apply",
                            ButtonVariant::Secondary,
                            tr!("git_panel.stash_apply_action"),
                        )
                        .tip(tr!("git_panel.tip_stash_apply"))
                        .on_click(
                            &theme,
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.stash_apply(index, cx)
                            }),
                        ),
                    )
                    .child(
                        action(
                            "git-stash-detail-pop",
                            ButtonVariant::Primary,
                            tr!("git_panel.stash_pop_action"),
                        )
                        .tip(tr!("git_panel.tip_stash_pop"))
                        .on_click(
                            &theme,
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.stash_pop(index, cx)
                            }),
                        ),
                    ),
            );
        let note = |text: String| {
            div()
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_muted)
                .child(text)
                .into_any_element()
        };
        let files = if self.remote.is_some() {
            note(tr!("git_panel.stash_files_on_host"))
        } else {
            match self.shown_stash_diff() {
                None => note(tr!("git_panel.diff_loading")),
                Some(Err(err)) => note(err.clone()),
                Some(Ok(files)) => self.stash_files(files, theme, cx),
            }
        };
        div()
            .id("git-stash-detail-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(DynamicSpacing::Base24.px(&theme))
            .py(DynamicSpacing::Base20.px(&theme))
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base16.px(&theme))
            .child(header)
            .child(files)
            .into_any_element()
    }

    /// A stash's files with their counts, the open one's diff beneath.
    fn stash_files(
        &self,
        files: &[gh::PrDiffFile],
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let counts = |file: &gh::PrDiffFile| {
            file.lines.iter().fold((0u64, 0u64), |(a, d), line| match line.kind {
                gh::PrLineKind::Added => (a + 1, d),
                gh::PrLineKind::Removed => (a, d + 1),
                _ => (a, d),
            })
        };
        let (additions, deletions) = files.iter().map(counts).fold((0, 0), |(a, d), (fa, fd)| {
            (a + fa, d + fd)
        });
        let count_label = if files.len() == 1 {
            tr!("git_panel.stash_files_one", count = files.len())
        } else {
            tr!("git_panel.stash_files_other", count = files.len())
        };
        let mut column = div().flex().flex_col().child(
            div()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base08.px(&theme))
                .pb(DynamicSpacing::Base06.px(&theme))
                .child(files_title(count_label, theme))
                .child(line_delta(additions, deletions, theme)),
        );
        let open = self.stash_file.as_deref();
        for file in files {
            let (added, removed) = counts(file);
            let path = file.path.clone();
            let (folder, name) = match path.rsplit_once('/') {
                Some((folder, name)) => (Some(folder.to_string()), name.to_string()),
                None => (None, path.clone()),
            };
            let row_name = format!("git-stash-file-{path}");
            let selected = open == Some(path.as_str());
            let element = div()
                .id(gpui::ElementId::Name(row_name.clone().into()))
                .mx(px(-8.))
                .h(px(32.))
                .px(DynamicSpacing::Base08.px(&theme))
                .rounded(Radius::Medium.px(&theme))
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base08.px(&theme))
                .on_click(cx.listener({
                    let path = path.clone();
                    move |this, _: &ClickEvent, _, cx| {
                        this.stash_file = Some(path.clone());
                        cx.notify();
                    }
                }))
                .children(stash_file_badge(file).map(|badge| status_letter(badge, theme)))
                .child(
                    div()
                        .flex_none()
                        .max_w(gpui::relative(0.6))
                        .truncate()
                        .text_color(theme.text_primary)
                        .child(name),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(TextSize::Small.px(&theme))
                        .text_color(theme.text_muted)
                        .children(folder),
                )
                .child(line_delta(added, removed, theme));
            column = column.child(list_row(
                element,
                row_name,
                RowState::of(selected, false),
                &theme,
            ));
        }
        if let Some(file) = open.and_then(|open| files.iter().find(|file| file.path == open)) {
            column = column.child(
                div()
                    .pt(DynamicSpacing::Base12.px(&theme))
                    .child(diff_block(file, theme)),
            );
        }
        column.into_any_element()
    }

    fn history_tab(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let column = GitTab::History.column_width(self.page_width);
        let split = column.is_some();
        let mut body = div().flex_1().min_h_0().flex().flex_col();
        if let Some(error) = &self.history_error {
            body = body.child(empty_note(
                theme,
                "icons/circle-x.svg",
                &tr!("git_panel.history_unavailable"),
                Some(error),
            ));
        } else if self.history.is_empty() && self.history_loading {
            body = body.child(empty_note(
                theme,
                "icons/clock.svg",
                &tr!("git_panel.reading_history"),
                None,
            ));
        } else if self.history.is_empty() {
            let detail = if self.history_filter.is_active() {
                tr!("git_panel.no_matching_commits")
            } else {
                tr!("git_panel.commits_will_show_up")
            };
            body = body.child(empty_note(
                theme,
                "icons/clock.svg",
                &tr!("git_panel.no_commits_yet"),
                Some(&detail),
            ));
        } else {
            let history_entity = cx.entity();
            let now = chrono::Local::now();
            let mut previous_day: Option<String> = None;
            let mut list = self
                .keyboard_list(div().id("git-history-scroll"), cx)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .py(DynamicSpacing::Base06.px(&theme));
            let total = self.history.len();
            for (ix, commit) in self.history.iter().enumerate() {
                // One child per commit (row, detail, separator), so the
                // cursor's index is the scroller's child index.
                let mut entry = div().flex().flex_col();
                if split {
                    // The day's label rides on its first commit, keeping one
                    // child per commit for the keyboard cursor.
                    let day = history_day_label(commit.timestamp, now);
                    if day.is_some() && day != previous_day {
                        entry = entry.child(
                            div()
                                .px(theme.ui_px(20.))
                                .pt(DynamicSpacing::Base16.px(&theme))
                                .pb(DynamicSpacing::Base06.px(&theme))
                                .child(group_label(
                                    day.clone().unwrap_or_default(),
                                    &theme,
                                )),
                        );
                        previous_day = day;
                    }
                }
                let url = self
                    .remote_web
                    .as_ref()
                    .map(|remote| remote.commit_url(&commit.hash));
                let selected = self.selected_commit.as_deref() == Some(commit.hash.as_str());
                let on_author = {
                    let entity = history_entity.clone();
                    move |author: String, _window: &mut Window, cx: &mut gpui::App| {
                        entity.update(cx, |panel, cx| panel.filter_history_author(author, cx));
                    }
                };
                if split {
                    list = list.child(entry.child(history_list_row(
                        commit,
                        selected,
                        self.list_cursor_at(ix),
                        theme,
                        cx.listener({
                            let hash = commit.hash.clone();
                            // The detail card always shows a commit: a click
                            // on the open one keeps it.
                            move |this, _: &ClickEvent, _, cx| {
                                if this.selected_commit.as_deref() != Some(hash.as_str()) {
                                    this.toggle_commit(hash.clone(), cx)
                                }
                            }
                        }),
                        on_author,
                    )));
                    continue;
                }
                let row = commit_row(
                    commit,
                    url.as_deref(),
                    selected,
                    self.list_cursor_at(ix),
                    theme,
                    cx.listener({
                        let hash = commit.hash.clone();
                        move |this, _: &ClickEvent, _, cx| this.toggle_commit(hash.clone(), cx)
                    }),
                    on_author,
                );
                entry = entry.child(if selected {
                    let details = self.open_commit_details(&commit.hash, url.as_deref(), theme, cx);
                    commit_card(row, details, theme)
                } else {
                    row
                });
                // The open card carries its own outline; a rule against it
                // would draw a second edge.
                let next_open = self.history.get(ix + 1).is_some_and(|next| {
                    self.selected_commit.as_deref() == Some(next.hash.as_str())
                });
                if ix + 1 < total && !selected && !next_open {
                    entry = entry.child(commit_separator(theme));
                }
                list = list.child(entry);
            }
            if self.history.len() >= HISTORY_PAGE {
                list = list.child(load_more(
                    theme,
                    self.history_loading,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.refresh_history(cx)),
                ));
            }
            body = body.child(list);
        }
        if let Some(column) = column {
            // The Cape design: the commit list and the open commit as two
            // cards on the page.
            return div()
                .debug_selector(|| "git-history-split".into())
                .flex_1()
                .min_h_0()
                .flex()
                .gap(DynamicSpacing::Base08.px(&theme))
                .px(DynamicSpacing::Base08.px(&theme))
                .pb(DynamicSpacing::Base08.px(&theme))
                .child(
                    div()
                        .debug_selector(|| "git-history-column".into())
                        .w(column)
                        .flex_none()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .map(|card| git_card(card, theme))
                        .child(self.history_search_bar(theme, cx))
                        .child(body),
                )
                .child(
                    div()
                        .debug_selector(|| "git-history-detail".into())
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .map(|card| git_card(card, theme))
                        .child(self.history_detail_pane(theme, cx)),
                )
                .into_any_element();
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.history_filter_bar(DynamicSpacing::Base16.px(&theme), true, theme, cx))
            .child(body)
            .into_any_element()
    }

    /// The wide History column's head: the message search, then the all-branches
    /// toggle and the Author and Path filters on a row of their own. Active filters
    /// keep their removable chips on a second row.
    fn history_search_bar(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex_none()
            .flex()
            .flex_col()
            .on_action(
                cx.listener(|this, _: &crate::PickerConfirm, _, cx| this.apply_history_search(cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .px(DynamicSpacing::Base16.px(&theme))
                    .pt(theme.ui_px(14.))
                    .pb(DynamicSpacing::Base04.px(&theme))
                    .child(history_search_field(
                        theme,
                        self.history_search.clone(),
                        "git-history-search",
                        "git_panel.search",
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.apply_history_search(cx)
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base04.px(&theme))
                    .px(DynamicSpacing::Base12.px(&theme))
                    .pt(DynamicSpacing::Base04.px(&theme))
                    .child(self.history_branch_filter(theme, cx))
                    .child(self.history_author_filter(theme, cx))
                    .child(self.history_path_filter(theme, cx)),
            )
            .when(self.history_filter.is_active(), |bar| {
                bar.child(self.history_filter_bar(
                    DynamicSpacing::Base16.px(&theme),
                    false,
                    theme,
                    cx,
                ))
            })
            .into_any_element()
    }

    fn history_branch_filter(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        history_filter_trigger(
            "git-filter-all",
            &tr!("git_panel.all_branches"),
            "icons/branch.svg",
            false,
            self.history_filter.all_branches,
            false,
            None,
            &self.history_branches_focus,
            theme,
            cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_all_branches(cx)),
        )
    }

    fn history_author_filter(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let open = self.history_menu == Some(HistoryMenu::Author);
        let trigger = history_filter_trigger(
            "git-history-filter-author",
            &tr!("git_panel.detail_author"),
            "icons/at-sign.svg",
            open,
            self.history_filter.author.is_some(),
            false,
            None,
            &self.history_author_focus,
            theme,
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_history_menu(HistoryMenu::Author, cx)
            }),
        );
        let popup = open.then(|| self.history_author_menu(theme, cx));
        self.history_filter_keys(HistoryMenu::Author, trigger, popup, cx)
    }

    fn history_path_filter(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let paths = self.history_paths();
        let disabled = paths.is_none();
        let open = self.history_menu == Some(HistoryMenu::Path) && !disabled;
        let tooltip = if self.selected_commit.is_none() {
            Some(tr!("git_panel.select_commit_hint"))
        } else if self.commit_detail_loading {
            Some(tr!("git_panel.reading_commit"))
        } else if disabled {
            Some(tr!("git_panel.commit_unavailable"))
        } else {
            None
        };
        let path_label = {
            let value = tr!("permissions.text.path");
            let mut chars = value.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => value,
            }
        };
        let trigger = history_filter_trigger(
            "git-history-filter-path",
            &path_label,
            "icons/file.svg",
            open,
            self.history_filter.path.is_some(),
            disabled,
            tooltip,
            &self.history_path_focus,
            theme,
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_history_menu(HistoryMenu::Path, cx)
            }),
        );
        let popup = open.then(|| self.history_path_menu(paths.unwrap_or_default(), theme, cx));
        self.history_filter_keys(HistoryMenu::Path, trigger, popup, cx)
    }

    fn history_author_menu(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        self.history_filter_menu(
            HistoryMenu::Author,
            "git-history-author",
            self.history_authors(),
            self.history_filter.author.as_deref(),
            tr!("git_panel.no_commits_yet"),
            px(240.),
            theme,
            cx,
        )
    }

    fn history_path_menu(
        &self,
        paths: Vec<String>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.history_filter_menu(
            HistoryMenu::Path,
            "git-history-path",
            paths,
            self.history_filter.path.as_deref(),
            tr!("git_panel.files_count", count = 0),
            px(300.),
            theme,
            cx,
        )
    }

    /// A History filter's floating list. `name` prefixes its element ids.
    #[allow(clippy::too_many_arguments)]
    fn history_filter_menu(
        &self,
        menu: HistoryMenu,
        name: &'static str,
        rows: Vec<String>,
        active: Option<&str>,
        empty: String,
        width: Pixels,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = theme.for_floating();
        let mut list = div()
            .id(gpui::ElementId::Name(format!("{name}-list").into()))
            .w_full()
            .max_h(px(320.))
            .overflow_y_scroll()
            .track_scroll(&self.history_menu_scroll)
            .py(picker::list_padding_y(&theme))
            .flex()
            .flex_col();
        if rows.is_empty() {
            list = list.child(
                picker_entry(div(), &theme)
                    .text_color(theme.text_muted)
                    .child(empty),
            );
        }
        for (ix, row) in rows.into_iter().enumerate() {
            let picked = row.clone();
            list = list.child(history_menu_row(
                gpui::ElementId::Name(format!("{name}-{ix}").into()),
                row.clone(),
                active == Some(row.as_str()),
                ix == self.history_menu_cursor,
                &theme,
                cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered && this.history_menu_cursor != ix {
                        this.history_menu_cursor = ix;
                        cx.notify();
                    }
                }),
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    window.focus(&this.history_menu_focus(menu).clone(), cx);
                    this.pick_history_row(menu, picked.clone(), cx);
                }),
            ));
        }
        let popup = popover_picker(div().id(gpui::ElementId::Name(format!("{name}-menu").into())), &theme)
            .debug_selector(move || format!("{name}-menu"))
            .w(width)
            .dismiss_on_outside(cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                this.dismiss_history_menu(menu, cx);
            }))
            .child(list);
        dropdown_below(
            DropdownAlign::Start,
            px(6.),
            popup,
            format!("{name}-popover"),
            &theme,
        )
    }

    fn history_branch_toggle(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        filter_toggle_chip(
            "git-filter-all",
            &tr!("git_panel.all_branches"),
            Some("icons/branch.svg"),
            self.history_filter.all_branches,
            theme,
            cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_all_branches(cx)),
        )
    }

    /// The History detail card: the open commit's hash, author and date over
    /// its subject, then the message, facts, GitHub state and files.
    fn history_detail_pane(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(hash) = self.selected_commit.clone() else {
            return empty_note(
                theme,
                "icons/git-commit.svg",
                &tr!("git_panel.select_commit_hint"),
                None,
            );
        };
        let entry = self.history.iter().find(|commit| commit.hash == hash);
        let detail = self
            .commit_detail
            .as_ref()
            .filter(|detail| detail.hash == hash);
        let url = self
            .remote_web
            .as_ref()
            .map(|remote| remote.commit_url(&hash));
        let short = detail
            .map(|detail| detail.short.clone())
            .or_else(|| entry.map(|commit| commit.short.clone()))
            .unwrap_or_else(|| hash.chars().take(7).collect());
        let author = detail
            .map(|detail| detail.author.clone())
            .or_else(|| entry.map(|commit| commit.author.clone()));
        let when = detail
            .map(|detail| absolute_time(&detail.author_date))
            .or_else(|| entry.and_then(|commit| absolute_time_unix(commit.timestamp)))
            .or_else(|| entry.map(|commit| commit.relative.clone()));
        let subject = detail
            .map(|detail| detail.subject.clone())
            .or_else(|| entry.map(|commit| commit.subject.clone()))
            .unwrap_or_default();
        let dot = || div().child("\u{00b7}");
        let meta = div()
            .flex()
            .items_center()
            .gap(theme.ui_px(10.))
            .text_size(TextSize::Small.px(&theme))
            .text_color(theme.text_muted)
            .child(
                div()
                    .font_family(theme::code_font_family())
                    .child(short),
            )
            .children(author.map(|author| {
                div()
                    .flex()
                    .items_center()
                    .gap(theme.ui_px(10.))
                    .child(dot())
                    .child(author)
            }))
            .children(when.map(|when| {
                div()
                    .flex()
                    .items_center()
                    .gap(theme.ui_px(10.))
                    .child(dot())
                    .child(when)
            }));
        let mut header = div()
            .debug_selector(|| "git-history-detail-header".into())
            .px(theme.ui_px(28.))
            .pt(theme.ui_px(24.))
            .pb(theme.ui_px(18.))
            .flex()
            .flex_col()
            .child(meta)
            .child(
                div()
                    .mt(theme.ui_px(10.))
                    .text_size(theme.ui_px(20.))
                    .line_height(theme.ui_px(30.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_primary)
                    .whitespace_normal()
                    .child(subject),
            );
        if let Some(detail) = detail.filter(|detail| !detail.body.is_empty()) {
            header = header.child(
                div()
                    .mt(theme.ui_px(10.))
                    .max_w(theme.ui_px(760.))
                    .text_size(theme.ui_px(13.5))
                    .line_height(theme.ui_px(21.6))
                    .text_color(theme.text_secondary)
                    .whitespace_normal()
                    .child(detail.body.clone()),
            );
        }
        let mut actions = div()
            .mt(theme.ui_px(18.))
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base08.px(&theme))
            .child(action_button(
                "git-history-copy-hash",
                &tr!("git_panel.copy_hash"),
                None,
                false,
                false,
                theme,
                cx.listener({
                    let hash = hash.clone();
                    move |_, _: &ClickEvent, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(hash.clone()))
                    }
                }),
            ));
        if let Some(url) = url.as_ref() {
            let url = url.clone();
            actions = actions.child(action_button(
                "git-history-open-github",
                &tr!("git_panel.open_on_github"),
                None,
                false,
                false,
                theme,
                cx.listener(move |_, _: &ClickEvent, _, cx| cx.open_url(&url)),
            ));
        }
        header = header.child(actions);
        let body = match detail {
            Some(detail) => self.commit_detail_body(detail, url.as_deref(), true, theme, cx),
            None => div()
                .px(theme.ui_px(28.))
                .pb(theme.ui_px(18.))
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_muted)
                .child(tr!(if self.commit_detail_loading {
                    "git_panel.reading_commit"
                } else {
                    "git_panel.commit_unavailable"
                }))
                .into_any_element(),
        };
        div()
            .id("git-history-detail-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(0.))
            .flex()
            .flex_col()
            .child(header)
            .child(body)
            .into_any_element()
    }

    /// The History filter chips: removable author, path (file-history) and
    /// all-branches chips, plus Clear when any filter is active. The narrow
    /// list keeps the all-branches toggle here too.
    fn history_filter_bar(
        &self,
        inset: Pixels,
        include_branch: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let filter = &self.history_filter;
        let mut bar = div()
            .id("git-history-filters")
            .flex_none()
            .flex_wrap()
            .px(inset)
            .py(DynamicSpacing::Base08.px(&theme))
            .border_b_1()
            .border_color(theme.hairline())
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base06.px(&theme));
        if include_branch {
            bar = bar.child(self.history_branch_toggle(theme, cx));
        } else if filter.all_branches {
            bar = bar.child(filter_chip(
                "git-filter-all-active",
                &tr!("git_panel.all_branches"),
                "icons/x.svg",
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.history_filter.all_branches = false;
                    this.refresh_history(cx);
                    cx.notify();
                }),
            ));
        }
        if let Some(author) = filter.author.clone() {
            bar = bar.child(filter_chip(
                "git-filter-author",
                &tr!("git_panel.author_chip", name = author),
                "icons/x.svg",
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.history_filter.author = None;
                    this.history_menu = None;
                    this.refresh_history(cx);
                    cx.notify();
                }),
            ));
        }
        if let Some(path) = filter.path.clone() {
            let label = if filter.follow {
                tr!("git_panel.file_history_chip", path = path)
            } else {
                tr!("git_panel.path_chip", path = path)
            };
            bar = bar.child(filter_chip(
                "git-filter-path",
                &label,
                "icons/x.svg",
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.history_filter.path = None;
                    this.history_filter.follow = false;
                    this.history_menu = None;
                    this.refresh_history(cx);
                    cx.notify();
                }),
            ));
        }
        let active = filter.is_active();
        bar.child(div().flex_1())
            .children(active.then(|| {
                filter_chip(
                    "git-filter-clear",
                    &tr!("git_panel.clear_filter"),
                    "icons/x.svg",
                    theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.clear_history_filter(cx)),
                )
            }))
            .into_any_element()
    }

    /// The expanded commit: full message, committer facts, and changed files
    /// with per-file actions.
    /// The open card's lower half for `hash`: its details, or a one-line
    /// note while they load or when they could not be read.
    fn open_commit_details(
        &self,
        hash: &str,
        url: Option<&str>,
        theme: Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        match self
            .commit_detail
            .as_ref()
            .filter(|detail| detail.hash == hash)
        {
            Some(detail) => self.commit_detail_body(detail, url, false, theme, cx),
            None => detail_pending(
                theme,
                &tr!(if self.commit_detail_loading {
                    "git_panel.reading_commit"
                } else {
                    "git_panel.commit_unavailable"
                }),
            ),
        }
    }

    fn commit_detail_body(
        &self,
        detail: &git::CommitDetail,
        url: Option<&str>,
        in_pane: bool,
        theme: Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let nerd = nerd_font_family(cx);
        let dark = theme.mode == ThemeMode::Dark;
        // The card's lower half: the message, a column of labeled facts,
        // GitHub's pull requests and checks, then the files. Sections are
        // separated by hairlines, not nested boxes.
        // Inset to the row's own padding so labels start under the row's
        // leading mark; the hairline above separates it from the row.
        let mut column = div()
            .debug_selector(|| "git-commit-detail".into())
            // In History's detail card the card is the frame; inline under a
            // row, a hairline parts the two.
            .when(!in_pane, |column| {
                column
                    .border_t_1()
                    .border_color(theme.hairline())
                    .px(DynamicSpacing::Base08.px(&theme))
                    .pt(DynamicSpacing::Base08.px(&theme))
                    .pb(DynamicSpacing::Base12.px(&theme))
            })
            // The wide detail's header owns the 28px inset; the lower
            // sections keep the same edge while the header carries the body.
            .when(in_pane, |column| {
                column
                    .px(theme.ui_px(28.))
                    .pt(theme.ui_px(14.))
                    .pb(theme.ui_px(18.))
            })
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base08.px(&theme));
        if !detail.body.is_empty() && !in_pane {
            column = column
                .child(
                    div()
                        .text_size(TextSize::Small.px(&theme))
                        .line_height(theme.ui_px(18.))
                        .text_color(theme.text_secondary)
                        .whitespace_normal()
                        .child(detail.body.clone()),
                )
                .child(detail_rule(theme));
        }

        // ── facts ──
        let mut facts = div()
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base02.px(&theme));
        // The detail card's header already names the author.
        facts = facts.when(!in_pane, |facts| facts.child(detail_fact(
            &tr!("git_panel.detail_author"),
            person_line(
                &detail.author,
                &detail.author_email,
                &detail.author_date,
                theme,
            ),
            theme,
        )));
        if detail.committer != detail.author {
            facts = facts.child(detail_fact(
                &tr!("git_panel.detail_committer"),
                person_line(&detail.committer, "", &detail.committer_date, theme),
                theme,
            ));
        }
        let hash = detail.hash.clone();
        if !in_pane {
            let mut commit_line = div()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base04.px(&theme))
                .child(
                    div()
                        .font_family(crate::theme::code_font_family())
                        .text_color(theme.text_secondary)
                        .child(detail.short.clone()),
                )
                .child(row_button(
                    "git-detail-copy-hash",
                    "icons/copy.svg",
                    "git_panel.tip_copy_hash",
                    theme,
                    move |_, _, cx| {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(hash.clone()))
                    },
                ));
            if let Some(url) = url.map(str::to_string) {
                commit_line = commit_line.child(row_button(
                    "git-detail-open",
                    "icons/arrow-up-right.svg",
                    "git_panel.open_on_github",
                    theme,
                    move |_, _, cx| cx.open_url(&url),
                ));
            }
            facts = facts.child(detail_fact(
                &tr!("git_panel.detail_commit"),
                commit_line,
                theme,
            ));
        }
        if !detail.parents.is_empty() {
            facts = facts.child(detail_fact(
                &if detail.parents.len() == 1 {
                    tr!("git_panel.detail_parent")
                } else {
                    tr!("git_panel.detail_parents")
                },
                div()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .font_family(crate::theme::code_font_family())
                    .text_color(theme.text_muted)
                    .children(
                        detail
                            .parents
                            .iter()
                            .map(|parent| parent.chars().take(7).collect::<String>()),
                    ),
                theme,
            ));
        }
        column = column.child(facts);

        // ── GitHub: pull requests and checks ──
        if let Some(state) = self.commit_github.get(&detail.hash) {
            if !in_pane {
                column = column.child(detail_rule(theme));
            }
            column = column.child(self.commit_github_section(state, theme, cx));
        }

        // ── files ──
        let (additions, deletions) = detail.files.iter().fold((0, 0), |(a, d), file| {
            (a + file.additions, d + file.deletions)
        });
        let files_header = if in_pane {
            div()
                .pt(theme.ui_px(16.))
                .pb(theme.ui_px(6.))
                .flex()
                .items_center()
                .gap(theme.ui_px(8.))
                .child(files_title(
                    if detail.files.len() == 1 {
                        tr!("git_panel.files_changed_one", count = detail.files.len())
                    } else {
                        tr!("git_panel.files_changed_other", count = detail.files.len())
                    },
                    theme,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(theme.ui_px(6.))
                        .child(delta_stats(additions, deletions, theme)),
                )
        } else {
            div()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base08.px(&theme))
                .text_size(TextSize::Small.px(&theme))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_secondary)
                        .child(tr!("git_panel.files_changed")),
                )
                .child(
                    div()
                        .text_color(theme.text_muted)
                        .child(crate::ui::text::number("detail-files", tr!("git_panel.files_count", count = detail.files.len()))),
                )
                .child(div().flex_1())
                .child(delta_stats(additions, deletions, theme))
        };
        column = column
            .when(!in_pane, |column| column.child(detail_rule(theme)))
            .child(files_header);

        if in_pane {
            let mut files = div().flex().flex_col().gap(px(2.));
            for file in detail.files.iter().take(MAX_FILE_ROWS) {
                let path = file.path.clone();
                let (folder, name) = match path.rsplit_once('/') {
                    Some((folder, name)) => (Some(folder.to_string()), name.to_string()),
                    None => (None, path.clone()),
                };
                let hash = detail.hash.clone();
                files = files.child(
                    div()
                        // Scopes the row's counters, which key by metric alone.
                        .id(gpui::ElementId::Name(
                            format!("git-detail-file-{path}").into(),
                        ))
                        .flex()
                        .items_center()
                        .gap(theme.ui_px(10.))
                        .h(theme.ui_px(34.))
                        .child(status_letter(file.status, theme))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(DynamicSpacing::Base06.px(&theme))
                                .child(
                                    div()
                                        .flex_none()
                                        .max_w(gpui::relative(0.6))
                                        .truncate()
                                        .text_size(theme.ui_px(13.))
                                        .text_color(theme.text_primary)
                                        .child(name),
                                )
                                .children(folder.map(|folder| {
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(TextSize::Small.px(&theme))
                                        .text_color(theme.text_muted)
                                        .child(folder)
                                })),
                        )
                        .child(line_delta(file.additions, file.deletions, theme))
                        .child(
                            div()
                                .relative()
                                .flex_none()
                                .child(row_button(
                                    format!("git-detail-more-{path}"),
                                    "icons/more.svg",
                                    "git_panel.tip_more",
                                    theme,
                                    cx.listener({
                                        let path = path.clone();
                                        let hash = hash.clone();
                                        move |this, _: &ClickEvent, _, cx| {
                                            this.open_file_menu(path.clone(), hash.clone(), cx)
                                        }
                                    }),
                                ))
                                .children(
                                    self.file_menu
                                        .as_ref()
                                        .is_some_and(|(open_path, _)| open_path == &path)
                                        .then(|| self.file_actions_menu(theme, cx))
                                        .flatten(),
                                ),
                        ),
                );
            }
            column = column.child(files);
        } else {
            let glyph_size = IconSize::XSmall.px(&theme);
            let mut files = div().flex().flex_col();
            for file in detail.files.iter().take(MAX_FILE_ROWS) {
                let path = file.path.clone();
                let fallback =
                    icon("icons/file.svg", glyph_size, theme.text_muted).into_any_element();
                let glyph =
                    crate::ui::prelude::file_glyph(&path, dark, nerd.as_ref(), glyph_size, fallback);
                let color = status_color(file.status, theme);
                let hash = detail.hash.clone();
                files = files.child(
                    div()
                        // Scopes the row's counters, which key by metric alone.
                        .id(gpui::ElementId::Name(
                            format!("git-detail-file-{path}").into(),
                        ))
                        .flex()
                        .items_center()
                        .gap(DynamicSpacing::Base08.px(&theme))
                        .h(px(26.))
                        .child(letter_tile(file.status, color, theme))
                        .child(glyph)
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(TextSize::Small.px(&theme))
                                .text_color(theme.text_primary)
                                .child(path.clone()),
                        )
                        .child(delta_stats(file.additions, file.deletions, theme))
                        .child(
                            // The menu hangs from this wrapper, so it opens under
                            // the "…" that asked for it.
                            div()
                                .relative()
                                .flex_none()
                                .child(row_button(
                                    format!("git-detail-more-{path}"),
                                    "icons/more.svg",
                                    "git_panel.tip_more",
                                    theme,
                                    cx.listener({
                                        let path = path.clone();
                                        let hash = hash.clone();
                                        move |this, _: &ClickEvent, _, cx| {
                                            this.open_file_menu(path.clone(), hash.clone(), cx)
                                        }
                                    }),
                                ))
                                .children(
                                    self.file_menu
                                        .as_ref()
                                        .is_some_and(|(open_path, _)| open_path == &path)
                                        .then(|| self.file_actions_menu(theme, cx))
                                        .flatten(),
                                ),
                        ),
                );
            }
            column = column.child(files);
        }
        if detail.files.len() > MAX_FILE_ROWS {
            column = column.child(detail_note(
                theme,
                &tr!(
                    "git_panel.more_files",
                    count = detail.files.len() - MAX_FILE_ROWS
                ),
            ));
        }
        column.into_any_element()
    }

    /// The commit card's GitHub rows: each pull request the commit belongs
    /// to (who opened it, who merged it), then the CI checks — a one-line
    /// tally, with only the checks that need a look listed under it.
    fn commit_github_section(
        &self,
        state: &CommitGithubState,
        theme: Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let info = match state {
            CommitGithubState::Ready(info) | CommitGithubState::Loading(Some(info)) => info,
            CommitGithubState::Loading(None) => {
                return detail_fact(
                    &tr!("git_panel.detail_github"),
                    div()
                        .text_color(theme.text_muted)
                        .child(tr!("git_panel.detail_github_loading")),
                    theme,
                );
            }
            CommitGithubState::Failed(err) => {
                return detail_fact(
                    &tr!("git_panel.detail_github"),
                    div()
                        .id("git-detail-github-error")
                        .min_w_0()
                        .truncate()
                        .text_color(theme.text_muted)
                        .tip(err.clone())
                        .child(tr!("git_panel.detail_github_failed")),
                    theme,
                );
            }
        };
        let mut section = div()
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base02.px(&theme));

        // Pull requests.
        if info.pulls.is_empty() {
            section = section.child(detail_fact(
                &tr!("git_panel.pull_request_kind"),
                div()
                    .text_color(theme.text_muted)
                    .child(tr!("git_panel.detail_no_pull")),
                theme,
            ));
        }
        for (ix, pull) in info.pulls.iter().enumerate() {
            let (label, color, glyph) = commit_pull_state(pull, theme);
            let number = pull.number;
            let title = if pull.title.is_empty() {
                format!("#{number}")
            } else {
                format!("#{number} {}", pull.title)
            };
            let mut people = Vec::new();
            if let Some(author) = &pull.author {
                people.push(tr!("git_panel.detail_opened_by", login = author));
            }
            if let Some(merger) = &pull.merged_by {
                people.push(tr!("git_panel.detail_merged_by", login = merger));
            }
            let mut line = div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base06.px(&theme))
                .child(state_chip(&label, color, Some(glyph), theme))
                .child(
                    crate::ui::button::LinkButton::new(
                        gpui::ElementId::NamedInteger("git-detail-pr".into(), number),
                        title,
                    )
                    .grow()
                    .on_click(
                        &theme,
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_commit_pull(number, cx)
                        }),
                    ),
                )
                .when(!people.is_empty(), |line| {
                    line.child(
                        div()
                            .flex_none()
                            .text_color(theme.text_muted)
                            .child(people.join(" \u{b7} ")),
                    )
                });
            if !pull.url.is_empty() {
                let url = pull.url.clone();
                line = line.child(row_button(
                    format!("git-detail-pr-web-{number}"),
                    "icons/arrow-up-right.svg",
                    "git_panel.open_on_github",
                    theme,
                    move |_, _, cx| cx.open_url(&url),
                ));
            }
            let label = if ix == 0 {
                tr!("git_panel.pull_request_kind")
            } else {
                String::new()
            };
            section = section.child(detail_fact(&label, line, theme));
        }

        // Checks.
        let tally = check_tally(&info.checks);
        let summary = match gh::checks_rollup(&info.checks) {
            None => div()
                .text_color(theme.text_muted)
                .child(tr!("git_panel.no_checks"))
                .into_any_element(),
            Some(bucket) => {
                let (_, color, glyph) = check_status_parts(bucket, theme);
                let mut parts = Vec::new();
                for (count, key) in [
                    (tally.failed, "git_panel.detail_checks_failed"),
                    (tally.pending, "git_panel.detail_checks_running"),
                    (tally.passed, "git_panel.detail_checks_passed"),
                    (tally.skipped, "git_panel.detail_checks_skipped"),
                ] {
                    if count > 0 {
                        parts.push(tr!(key, count = count));
                    }
                }
                div()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base06.px(&theme))
                    .child(icon(glyph, IconSize::XSmall.px(&theme), color))
                    .child(
                        div()
                            .text_color(theme.text_secondary)
                            .child(parts.join(" \u{b7} ")),
                    )
                    .into_any_element()
            }
        };
        section = section.child(detail_fact(&tr!("git_panel.checks"), summary, theme));
        // Passing and skipped checks are a count; the ones that need a look
        // get a row each, worst first.
        let mut attention: Vec<&gh::GhCheck> = info
            .checks
            .iter()
            .filter(|check| {
                matches!(
                    check.bucket_kind(),
                    gh::CheckBucket::Failed | gh::CheckBucket::Pending | gh::CheckBucket::Unknown
                )
            })
            .collect();
        attention.sort_by_key(|check| match check.bucket_kind() {
            gh::CheckBucket::Failed => 0,
            gh::CheckBucket::Pending => 1,
            _ => 2,
        });
        for (ix, check) in attention.iter().take(MAX_CHECK_ROWS).enumerate() {
            let (_, color, glyph) = check_status_parts(check.bucket_kind(), theme);
            let name = if check.name.is_empty() {
                check.context.clone()
            } else {
                check.name.clone()
            };
            let link = [&check.details_url, &check.target_url, &check.link]
                .into_iter()
                .find(|url| !url.is_empty())
                .cloned();
            let mut line = div()
                .min_w_0()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base06.px(&theme))
                .child(icon(glyph, IconSize::XSmall.px(&theme), color))
                .child(
                    div()
                        .flex_none()
                        .max_w(px(220.))
                        .truncate()
                        .text_color(theme.text_primary)
                        .child(name),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.text_muted)
                        .child(check.description.clone()),
                );
            if let Some(link) = link {
                line = line.child(row_button(
                    format!("git-detail-check-{ix}"),
                    "icons/arrow-up-right.svg",
                    "git_panel.detail_open_check",
                    theme,
                    move |_, _, cx| cx.open_url(&link),
                ));
            }
            section = section.child(detail_fact("", line, theme));
        }
        if attention.len() > MAX_CHECK_ROWS {
            section = section.child(detail_fact(
                "",
                div().text_color(theme.text_muted).child(tr!(
                    "git_panel.detail_more_checks",
                    count = attention.len() - MAX_CHECK_ROWS
                )),
                theme,
            ));
        }
        section.into_any_element()
    }

    /// The per-file actions menu: open, reveal, copy path, file history. It
    /// hangs below the row's "…" trigger, deferred so the list's scroll and
    /// clip never cut it off.
    fn file_actions_menu(&self, theme: Theme, cx: &Context<Self>) -> Option<AnyElement> {
        let theme = theme.for_floating();
        let (path, hash) = self.file_menu.clone()?;
        let github_link = self
            .remote_web
            .as_ref()
            .map(|web| web.file_url(&hash, &path, None));
        let menu = popover_list(div().id("git-file-menu"), &theme)
            .w(px(ACTION_MENU_W))
            .dismiss_on_outside(
                cx.listener(|this, _: &MouseDownEvent, _, cx| this.close_file_menu(cx)),
            )
            .child(menu_row(
                "git-file-open",
                "icons/arrow-up-right.svg",
                &tr!("git_panel.open_file"),
                theme,
                cx.listener({
                    let path = path.clone();
                    move |this, _: &ClickEvent, window, cx| {
                        this.close_file_menu(cx);
                        this.open_path(path.clone(), window, cx);
                    }
                }),
            ))
            .child(menu_row(
                "git-file-diff",
                "icons/git-compare.svg",
                &tr!("git_panel.open_diff"),
                theme,
                cx.listener({
                    let path = path.clone();
                    move |this, _: &ClickEvent, window, cx| {
                        this.close_file_menu(cx);
                        if let Some(on_open) = this.on_open_file.clone() {
                            on_open(path.clone(), window, cx);
                        }
                    }
                }),
            ))
            .child(menu_row(
                "git-file-reveal",
                "icons/folder.svg",
                &tr!("git_panel.reveal_file"),
                theme,
                cx.listener({
                    let path = path.clone();
                    move |this, _: &ClickEvent, _, cx| {
                        this.close_file_menu(cx);
                        this.reveal_path(&path);
                    }
                }),
            ))
            .child(menu_row(
                "git-file-copy",
                "icons/copy.svg",
                &tr!("git_panel.copy_path"),
                theme,
                cx.listener({
                    let path = path.clone();
                    move |this, _: &ClickEvent, _, cx| {
                        this.close_file_menu(cx);
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(path.clone()));
                    }
                }),
            ))
            .children(github_link.map(|url| {
                menu_row(
                    "git-file-copy-link",
                    "icons/github.svg",
                    &tr!("git_panel.copy_github_link"),
                    theme,
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.close_file_menu(cx);
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.clone()));
                        this.set_status(tr!("git_panel.link_copied"));
                    }),
                )
            }))
            .child(menu_separator(theme))
            .child(menu_row(
                "git-file-history",
                "icons/clock.svg",
                &tr!("git_panel.file_history"),
                theme,
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.filter_history_path(path.clone(), true, cx)
                }),
            ));
        Some(dropdown_below(
            DropdownAlign::End,
            px(4.),
            menu,
            "anchored_popover-in-18",
            &theme,
        ))
    }

    fn graph_tab(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut body = div().flex_1().min_h_0().flex().flex_col();
        if let Some(error) = &self.graph_error {
            body = body.child(empty_note(
                theme,
                "icons/circle-x.svg",
                &tr!("git_panel.graph_unavailable"),
                Some(error),
            ));
        } else if self.graph.is_empty() && self.graph_loading {
            body = body.child(empty_note(
                theme,
                "icons/git-fork.svg",
                &tr!("git_panel.reading_history"),
                None,
            ));
        } else if self.graph.is_empty() {
            body = body.child(empty_note(
                theme,
                "icons/git-fork.svg",
                &tr!("git_panel.no_commits_yet"),
                Some(&tr!("git_panel.commits_across_branches")),
            ));
        } else {
            let lanes = self.graph.iter().map(|row| row.lane_count).max().unwrap_or(1);
            let mut list = self
                .keyboard_list(div().id("git-graph-scroll"), cx)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .pb(DynamicSpacing::Base06.px(&theme));
            for (ix, row) in self.graph.iter().enumerate() {
                let url = self
                    .remote_web
                    .as_ref()
                    .map(|remote| remote.commit_url(&row.commit.hash));
                let selected = self.selected_commit.as_deref() == Some(row.commit.hash.as_str());
                let row_el = graph_row(
                    row,
                    lanes,
                    selected,
                    self.list_cursor_at(ix),
                    theme,
                    cx.listener({
                        let hash = row.commit.hash.clone();
                        move |this, _: &ClickEvent, _, cx| this.toggle_commit(hash.clone(), cx)
                    }),
                );
                list = list.child(if selected {
                    let details =
                        self.open_commit_details(&row.commit.hash, url.as_deref(), theme, cx);
                    commit_card(row_el, details, theme)
                } else {
                    row_el
                });
                // No separator between Graph rows: the lane gutter spans each
                // row's full height, so touching rows keep lanes drawn.
            }
            if self.graph.len() >= HISTORY_PAGE {
                list = list.child(load_more(
                    theme,
                    self.graph_loading,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.refresh_graph(cx)),
                ));
            }
            body = div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(graph_table_header(lanes, theme))
                .child(body.child(list));
        }
        // The Cape design: the graph is one table on a card.
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .px(DynamicSpacing::Base08.px(&theme))
            .pb(DynamicSpacing::Base08.px(&theme))
            .child(
                div()
                    .debug_selector(|| "git-graph-card".into())
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .map(|card| git_card(card, theme))
                    .child(body),
            )
            .into_any_element()
    }

    // ── issues rendering ───────────────────────────────────────────────

    /// The GitHub list/detail split at the width the divider last left it.
    fn github_split(
        &self,
        list: AnyElement,
        detail: Option<AnyElement>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = github_list_pane_width(self.page_width, self.github_list_width);
        // The pointer leaves the 7px grab strip as soon as the drag starts, so
        // the split itself tracks the move and the release. It is an ancestor
        // of the handle, which means the hit test always includes it.
        div()
            .flex_1()
            .h_full()
            .min_h_0()
            .min_w_0()
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button != Some(MouseButton::Left) {
                    // A move without the button proves the gesture ended even
                    // if the release was delivered elsewhere.
                    this.github_list_drag = None;
                    return;
                }
                let Some((origin_width, origin_x)) = this
                    .github_list_drag
                    .as_ref()
                    .map(|drag| (drag.origin_width, drag.origin_x))
                else {
                    return;
                };
                // Only a change on screen becomes the new preference. When the
                // detail reserve holds the list at its ceiling (or the floor),
                // pushing against that edge leaves the stored width alone
                // instead of replacing it with a page-clamped value.
                let Some(width) = dragged_github_list_pane_width(
                    this.page_width,
                    this.github_list_width,
                    origin_width,
                    origin_x,
                    event.position.x,
                ) else {
                    return;
                };
                this.github_list_width = width;
                if let Some(drag) = this.github_list_drag.as_mut() {
                    drag.moved = true;
                }
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.finish_github_list_resize(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.finish_github_list_resize(cx)),
            )
            .child(github_split_view(
                list,
                detail,
                width,
                self.github_list_handle(theme, cx),
                theme,
            ))
            .into_any_element()
    }

    /// The divider between the GitHub list and its detail: a 7px grab strip
    /// with the seam drawn inside it, replacing the static border the list used
    /// to carry. Dragging it resizes the list; the width is persisted when the
    /// drag ends, so one drag costs one write.
    fn github_list_handle(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        resize_handle(
            "git-github-list-resize",
            &theme,
            ResizeAxis::Horizontal,
            // A gutter between two cards: no line at rest, lit under the
            // pointer.
            ResizeLook::Seam,
        )
        .debug_selector(|| "github-split-handle".into())
        .flex_none()
        .w(px(GITHUB_LIST_HANDLE_W))
        .h_full()
        .flex()
        .justify_center()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, event: &MouseDownEvent, _, _| {
                // Do not stop propagation: the drag's pending-mouse-down
                // listener is registered after this one, and swallowing the
                // event here would leave the divider unable to drag.
                let width = github_list_pane_width(this.page_width, this.github_list_width);
                this.github_list_drag = Some(GithubListDrag {
                    origin_width: width,
                    origin_x: event.position.x,
                    moved: false,
                });
            }),
        )
        .into_any_element()
    }

    /// End a list-divider drag: persist the width it settled on, but only when
    /// the drag actually moved it and the result is inside the draggable range.
    fn finish_github_list_resize(&mut self, cx: &mut Context<Self>) {
        let drag = self.github_list_drag.take();
        if let Some(width) = github_list_width_to_persist(drag.as_ref(), self.github_list_width) {
            crate::layout::set_github_list_width(width);
            cx.notify();
        }
    }

    /// The Issues tab: the real browser once `gh` is installed and signed in,
    /// otherwise the honest setup state.
    fn issues_tab(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        if !self.gh_installed || !self.gh_authenticated {
            return self.gh_setup_tab(
                theme,
                "git_panel.gh_issues_title",
                "git_panel.gh_issues_body",
            );
        }
        if self.issue_new_open {
            return self.issue_new_view(theme, cx);
        }
        if split_github_view(self.page_width) {
            let list = self.issues_list_view(theme, cx);
            let detail = if let Some(issue) = &self.issue_detail {
                Some(self.issue_detail_view(issue, theme, cx))
            } else if self.issue_detail_loading {
                Some(empty_note(
                    theme,
                    "icons/circle-dot.svg",
                    &tr!("git_panel.reading_issues"),
                    None,
                ))
            } else {
                Some(empty_note(
                    theme,
                    "icons/circle-dot.svg",
                    &tr!("git_panel.select_issue"),
                    None,
                ))
            };
            return self.github_split(list, detail, theme, cx);
        }
        if let Some(issue) = &self.issue_detail {
            return self.issue_detail_view(issue, theme, cx);
        }
        self.issues_list_view(theme, cx)
    }

    fn issue_filter_bar(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let filter = &self.issue_filter;
        let state_id = |state: gh::IssueState| match state {
            gh::IssueState::Open => "git-issues-open",
            gh::IssueState::Closed => "git-issues-closed",
            gh::IssueState::All => "git-issues-all",
        };
        let label_label = match filter.label.as_deref() {
            Some(label) => tr!("git_panel.label_chip", name = label),
            None => tr!("git_panel.label_filter"),
        };
        let inline = self.inline_github_filters(theme);
        let states = div()
            .debug_selector(|| "github-filter-states".into())
            .px(DynamicSpacing::Base08.px(&theme))
            .pt(DynamicSpacing::Base08.px(&theme))
            .pb(DynamicSpacing::Base04.px(&theme))
            .when(inline, |row| {
                row.px(px(0.))
                    .py(px(0.))
                    .ml(DynamicSpacing::Base16.px(&theme))
                    .flex_none()
            })
            .flex()
            .flex_wrap()
            .items_center()
            .gap(DynamicSpacing::Base02.px(&theme))
            .child(
                div()
                    .flex()
                    .items_center()
                    .when(inline, |tabs| {
                        tabs.p(px(2.))
                            .rounded(Radius::Large.px(&theme))
                            .bg(theme.page_fill(theme.surface))
                    })
                    .children(
                        [
                            (gh::IssueState::Open, "git_panel.issue_open"),
                            (gh::IssueState::Closed, "git_panel.issue_closed"),
                            (gh::IssueState::All, "git_panel.issue_all"),
                        ]
                        .into_iter()
                        .map(|(state, key)| {
                            let listener = cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.set_issue_state(state, cx)
                            });
                            let active = filter.state == state;
                            if inline {
                                github_filter_tab(
                                    state_id(state),
                                    &tr!(key),
                                    active,
                                    theme,
                                    listener,
                                )
                            } else {
                                github_state_tab(
                                    state_id(state),
                                    &tr!(key),
                                    active,
                                    theme,
                                    listener,
                                )
                            }
                        }),
                    ),
            )
            .child(div().flex_1())
            .when(!inline, |row| {
                row.child(self.mine_chip(GithubMenu::IssueMine, self.issue_filter.mine, theme, cx))
            });
        let compact = compact_github_tools(self.page_width, self.github_list_width);
        let label_trigger = github_label_filter_button(
            "git-issue-label-filter",
            &label_label,
            self.label_menu == Some(LabelMenuTarget::Filter),
            filter.label.is_some(),
            compact,
            theme,
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_label_menu(LabelMenuTarget::Filter, cx);
            }),
        );
        let tools = div()
            .debug_selector(|| "github-filter-tools".into())
            .px(DynamicSpacing::Base08.px(&theme))
            .pb(DynamicSpacing::Base08.px(&theme))
            .when(inline, |row| {
                row.pb(px(0.)).flex_1().min_w(theme.ui_px(190.))
            })
            .flex()
            .flex_wrap()
            .items_center()
            .gap(DynamicSpacing::Base04.px(&theme))
            .child(filter_field(
                theme,
                self.issue_search.clone(),
                "git-issue-search",
                "git_panel.search",
                inline,
                cx.listener(|this, _: &ClickEvent, _, cx| this.apply_issue_search(cx)),
            ))
            .child(self.label_selector(theme, label_trigger, LabelMenuTarget::Filter, cx))
            .children(filter.is_active().then(|| {
                row_button(
                    "git-issue-clear",
                    "icons/x.svg",
                    "git_panel.clear_filter",
                    theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.clear_issue_filter(cx)),
                )
            }))
            .when(!self.github_title_actions(), |tools| {
                tools.child(github_create_button(
                    "git-issue-new",
                    &tr!("git_panel.new_issue"),
                    compact,
                    self.issue_busy,
                    theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.open_issue_new(cx)),
                ))
            });
        div()
            .id("git-issue-filters")
            .debug_selector(|| "github-filter-bar".into())
            .flex_none()
            .flex()
            .when(!inline, |bar| {
                bar.flex_col().border_b_1().border_color(theme.hairline())
            })
            .when(inline, |bar| {
                bar.flex_wrap()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .pt(theme.ui_px(14.))
                    .pb(theme.ui_px(10.))
                    .pr(DynamicSpacing::Base08.px(&theme))
            })
            .child(states)
            .child(tools)
            .into_any_element()
    }

    fn issues_list_view(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut body = div().flex_1().min_h_0().flex().flex_col();
        if let Some(error) = &self.issues_error {
            body = body.child(empty_note(
                theme,
                "icons/circle-x.svg",
                &tr!("git_panel.issues_unavailable"),
                Some(error),
            ));
        } else if self.issues.is_empty() && self.issues_loading {
            body = body.child(empty_note(
                theme,
                "icons/circle-dot.svg",
                &tr!("git_panel.reading_issues"),
                None,
            ));
        } else if self.issues.is_empty() {
            body = body.child(empty_note(
                theme,
                "icons/circle-dot.svg",
                &tr!("git_panel.no_issues"),
                Some(&tr!("git_panel.no_issues_detail")),
            ));
        } else {
            let mut list = self
                .keyboard_list(div().id("git-issue-scroll"), cx)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .px(DynamicSpacing::Base08.px(&theme))
                .pb(DynamicSpacing::Base08.px(&theme));
            for (ix, issue) in self.issues.iter().enumerate() {
                list = list.child(issue_row(
                    issue,
                    self.selected_issue == Some(issue.number),
                    self.list_cursor_at(ix),
                    theme,
                    cx,
                ));
            }
            body = body.child(list);
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.issue_filter_bar(theme, cx))
            .children(
                (self.issue_detail_loading && !split_github_view(self.page_width)).then(|| {
                    empty_note(
                        theme,
                        "icons/circle-dot.svg",
                        &tr!("git_panel.reading_issues"),
                        None,
                    )
                }),
            )
            .child(body)
            .into_any_element()
    }

    fn issue_detail_view(
        &self,
        issue: &gh::GhIssue,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state_color = if issue.is_open() {
            theme.success
        } else {
            theme.error
        };
        let state_label = if issue.is_open() {
            tr!("git_panel.issue_open")
        } else {
            tr!("git_panel.issue_closed")
        };
        let state_glyph = if issue.is_open() {
            "icons/circle-dot.svg"
        } else {
            "icons/circle-check.svg"
        };

        let comments = if issue.comments.len() == 1 {
            tr!("git_panel.issue_comment_one")
        } else {
            tr!("git_panel.issue_comments", count = issue.comments.len())
        };
        let label_editor = {
            let trigger = action_button(
                "git-issue-labels",
                &tr!("git_panel.edit_labels"),
                Some(
                    icon(
                        "icons/tag-01.svg",
                        ButtonSize::Medium.icon_size().px(&theme),
                        theme.text_secondary,
                    )
                    .into_any_element(),
                ),
                false,
                self.issue_busy,
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.toggle_label_menu(LabelMenuTarget::Issue, cx);
                }),
            );
            self.label_selector(theme, trigger, LabelMenuTarget::Issue, cx)
        };
        let assign = self.assign_me_button(
            "git-issue-assign",
            "issue",
            issue.number,
            &issue.assignees,
            theme,
            cx,
        );
        let web = (!issue.url.is_empty()).then(|| {
            let url = issue.url.clone();
            action_button(
                "git-issue-web",
                &tr!("git_panel.open_on_github"),
                Some(
                    icon(
                        "icons/arrow-up-right.svg",
                        ButtonSize::Medium.icon_size().px(&theme),
                        theme.text_secondary,
                    )
                    .into_any_element(),
                ),
                false,
                false,
                theme,
                cx.listener(move |_, _: &ClickEvent, _, cx| cx.open_url(&url)),
            )
        });
        let back = row_button(
            "git-issue-back",
            "icons/arrow-left.svg",
            "git_panel.all_issues",
            theme,
            cx.listener(|this, _: &ClickEvent, _, cx| this.close_issue_detail(cx)),
        );
        let description = if issue.body.trim().is_empty() {
            github_empty_description(theme)
        } else {
            div()
                .debug_selector(|| "github-description".into())
                .w_full()
                .min_w_0()
                .child(crate::transcript_view::render_github_document(
                    &issue.body,
                    0,
                    ISSUE_DOCS,
                    &self.doc_folds,
                    theme,
                ))
                .into_any_element()
        };
        // Measure the remaining card, not the window: dragging the list wider
        // must restore inline metadata before it crowds the conversation.
        let detail_width = self.page_width
            - github_list_pane_width(self.page_width, self.github_list_width)
            - px(GITHUB_LIST_HANDLE_W + GITHUB_PAGE_GUTTERS);
        let rail_width = px(240.);
        if split_github_view(self.page_width) && detail_width >= rail_width + theme.ui_px(560.) {
            let rail = div()
                .id("git-issue-rail")
                .debug_selector(|| "github-issue-rail".into())
                .w(rail_width)
                .flex_none()
                .min_h_0()
                .overflow_y_scroll()
                .px(theme.ui_px(22.))
                .py(DynamicSpacing::Base24.px(&theme))
                .flex()
                .flex_col()
                .items_start()
                .gap(theme.ui_px(22.))
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_secondary)
                .child(
                    div()
                        .flex_none()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(theme.ui_px(7.))
                        .child(group_label(
                            tr!("git_panel.labels"),
                            &theme,
                        ))
                        .children(issue.labels.iter().map(|label| {
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap(theme.ui_px(5.))
                                .text_color(theme.text_muted)
                                .child(
                                    div()
                                        .flex_none()
                                        .size(px(7.))
                                        .rounded_full()
                                        .bg(label_color(&label.color)),
                                )
                                .child(div().min_w_0().child(label.name.clone()))
                        }))
                        .child(label_editor),
                )
                .child(
                    div()
                        .flex_none()
                        .w_full()
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(DynamicSpacing::Base08.px(&theme))
                        .child(group_label(
                            tr!("git_panel.assignees"),
                            &theme,
                        ))
                        .children(issue.assignees.iter().map(|user| {
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .gap(DynamicSpacing::Base08.px(&theme))
                                .child(issue_avatar(&user.login, 20., theme))
                                .child(div().min_w_0().child(user.login.clone()))
                        }))
                        .when(issue.assignees.is_empty(), |group| {
                            group.child(tr!("git_panel.no_assignees"))
                        })
                        .children(assign),
                )
                .children(web);
            let disabled = issue.url.is_empty()
                || self.on_start_github_task.is_none()
                || self.pr_busy
                || self.operation_busy;
            let toolbar = div()
                .flex_none()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(theme.ui_px(10.))
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_muted)
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(DynamicSpacing::Base06.px(&theme))
                        .h(theme.ui_px(24.))
                        .px(theme.ui_px(9.))
                        .rounded_full()
                        .bg(state_color.opacity(0.13))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(state_color)
                        .child(icon(state_glyph, IconSize::XSmall.px(&theme), state_color))
                        .child(state_label),
                )
                .child(div().flex_1().min_w(theme.ui_px(125.)).child(format!(
                    "#{} · {}",
                    issue.number,
                    tr!(
                        "git_panel.issue_opened_by",
                        author = issue.author.login.clone(),
                        time = gh::relative_time(&issue.created_at)
                    )
                )))
                .child(action_button(
                    "git-agent-fix-issue",
                    &tr!("git_panel.issue_fix_here"),
                    None,
                    false,
                    disabled,
                    theme,
                    cx.listener(|this, _: &ClickEvent, window, cx| this.fix_issue_here(window, cx)),
                ))
                .child(
                    div()
                        .debug_selector(|| "github-issue-agent-action".into())
                        .child(action_button(
                            "git-agent-work-issue",
                            &tr!("git_panel.issue_work"),
                            Some(
                                icon(
                                    "icons/spark.svg",
                                    IconSize::Medium.px(&theme),
                                    theme.action_fg,
                                )
                                .into_any_element(),
                            ),
                            true,
                            disabled,
                            theme,
                            cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.work_on_issue(window, cx)
                            }),
                        )),
                );
            let header = div()
                .debug_selector(|| "github-detail-header".into())
                .flex_none()
                .flex()
                .items_center()
                .mt(theme.ui_px(14.))
                .mb(theme.ui_px(14.))
                .child(github_title_line(
                    &issue.title,
                    theme,
                    theme.ui_px(21.),
                    theme.ui_px(30.),
                ));
            let discussion = issue
                .comments
                .iter()
                .enumerate()
                .map(|(ix, comment)| issue_discussion_row(comment, ix + 1, &self.doc_folds, theme));
            let document = div()
                .id("git-issue-detail-scroll")
                .debug_selector(|| "github-detail-scroll".into())
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .max_w(px(720.))
                        .flex()
                        .flex_col()
                        .gap(DynamicSpacing::Base20.px(&theme))
                        .child(description)
                        .children(discussion)
                        .child(
                            div()
                                .debug_selector(|| "github-detail-eyebrow".into())
                                .text_size(TextSize::Small.px(&theme))
                                .text_color(theme.text_muted)
                                .child(format!(
                                    "{} {} · {comments}",
                                    tr!("git_panel.updated"),
                                    gh::relative_time(&issue.updated_at)
                                )),
                        ),
                );
            let composer = div()
                .debug_selector(|| "github-issue-composer".into())
                .flex_none()
                .mt(DynamicSpacing::Base12.px(&theme))
                .px(theme.ui_px(14.))
                .py(DynamicSpacing::Base12.px(&theme))
                .border_1()
                .border_color(theme.hairline_subtle())
                .rounded(panel::RADIUS.px(&theme))
                .bg(theme.page_fill(theme.surface_elevated))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(theme.ui_px(10.))
                .child(
                    div()
                        .flex_1()
                        .min_w(theme.ui_px(140.))
                        .child(self.issue_comment.clone()),
                )
                .child(
                    Button::new("git-issue-state", ButtonVariant::Ghost)
                        .label(if issue.is_open() {
                            tr!("git_panel.close_issue")
                        } else {
                            tr!("git_panel.reopen_issue")
                        })
                        .disabled(self.issue_busy)
                        .on_click(
                            &theme,
                            cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_issue_state(cx)),
                        ),
                )
                .child(action_button(
                    "git-issue-comment",
                    &tr!("git_panel.comment"),
                    None,
                    false,
                    self.issue_busy,
                    theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.comment_issue(cx)),
                ));
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .px(theme.ui_px(28.))
                        .py(DynamicSpacing::Base24.px(&theme))
                        .child(toolbar)
                        .child(header)
                        .child(document)
                        .child(composer),
                )
                .child(rail)
                .into_any_element();
        }
        let actions = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(DynamicSpacing::Base04.px(&theme))
            .child(label_editor)
            .child(
                div()
                    .debug_selector(|| "github-issue-agent-action".into())
                    .child(self.agent_chip(
                        "git-issue-agent",
                        GithubMenu::IssueAgent,
                        issue.url.is_empty(),
                        theme,
                        cx,
                    )),
            )
            .children(assign)
            .children(web);
        let mut meta = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(DynamicSpacing::Base06.px(&theme))
            .text_size(TextSize::Small.px(&theme))
            .text_color(theme.text_muted)
            .child(author_avatar(&issue.author.login, "", theme))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_secondary)
                    .child(issue.author.login.clone()),
            )
            .child("·")
            .child(format!(
                "{} {}",
                tr!("git_panel.opened"),
                gh::relative_time(&issue.created_at)
            ))
            .child("·")
            .child(format!(
                "{} {}",
                tr!("git_panel.updated"),
                gh::relative_time(&issue.updated_at)
            ))
            .child("·")
            .child(comments);
        if !issue.assignees.is_empty() {
            meta = meta.child("·").children(issue.assignees.iter().map(|user| {
                div()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base04.px(&theme))
                    .child(author_avatar(&user.login, "", theme))
                    .child(user.login.clone())
                    .into_any_element()
            }));
        }
        let header = github_detail_header(back, &issue.title, theme);
        let mut details = github_detail_details(theme)
            .child(github_detail_eyebrow(
                &tr!("git_panel.issue_kind"),
                &issue.url,
                issue.number,
                &state_label,
                state_glyph,
                state_color,
                theme,
            ))
            .child(meta)
            .child(actions);
        if !issue.labels.is_empty() {
            details = details.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(DynamicSpacing::Base04.px(&theme))
                    .children(
                        issue
                            .labels
                            .iter()
                            .map(|label| issue_label_chip(label, theme)),
                    ),
            );
        }

        // Metadata and the document share one scroll surface below the fixed header.
        let mut main = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base16.px(&theme))
            .child(description);
        // The description and every comment render Markdown on one page, so
        // each document needs its own id namespace: they share a parent.
        for (ix, comment) in issue.comments.iter().enumerate() {
            main = main.child(issue_comment_card(comment, ix + 1, ISSUE_DOCS, &self.doc_folds, theme));
        }
        main = main.child(composer_field(theme, self.issue_comment.clone(), px(88.)));
        // State toggle and submit share the footer row — close/reopen on the
        // left, comment on the right, the way GitHub groups them.
        main = main.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(DynamicSpacing::Base08.px(&theme))
                .child(action_button(
                    "git-issue-state",
                    &if issue.is_open() {
                        tr!("git_panel.close_issue")
                    } else {
                        tr!("git_panel.reopen_issue")
                    },
                    Some(
                        icon(
                            if issue.is_open() {
                                "icons/x.svg"
                            } else {
                                "icons/refresh.svg"
                            },
                            ButtonSize::Medium.icon_size().px(&theme),
                            theme.text_secondary,
                        )
                        .into_any_element(),
                    ),
                    false,
                    self.issue_busy,
                    theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_issue_state(cx)),
                ))
                .child(div().flex_1())
                .child(action_button(
                    "git-issue-comment",
                    &tr!("git_panel.comment"),
                    Some(
                        icon(
                            "icons/chat.svg",
                            ButtonSize::Medium.icon_size().px(&theme),
                            theme.action_fg,
                        )
                        .into_any_element(),
                    ),
                    true,
                    self.issue_busy,
                    theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.comment_issue(cx)),
                )),
        );

        github_detail_layout("git-issue-detail-scroll", header, details, main, theme)
            .into_any_element()
    }

    fn issue_new_view(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let generate_leading = if self.issue_generating {
            spinner(
                "git-issue-generate-spinner",
                ButtonSize::Medium.icon_size().px(&theme),
                theme.accent_text,
                theme,
            )
        } else {
            icon(
                "icons/spark.svg",
                ButtonSize::Medium.icon_size().px(&theme),
                theme.accent_text,
            )
            .into_any_element()
        };
        let generate_label = if self.issue_generating {
            tr!("git_panel.generating_draft")
        } else {
            tr!("git_panel.generate_draft")
        };
        let card = div()
            .debug_selector(|| "github-new-form".into())
            .w_full()
            .min_w_0()
            .max_w(px(820.))
            .relative()
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base12.px(&theme))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(DynamicSpacing::Base12.px(&theme))
                    .child(
                        div()
                            .text_size(TextSize::Large.px(&theme))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .child(tr!("git_panel.new_issue_title")),
                    )
                    .child(action_button(
                        "git-issue-new-generate",
                        &generate_label,
                        Some(generate_leading),
                        false,
                        self.issue_busy || self.issue_generating,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| this.generate_issue_draft(cx)),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .child(
                        div()
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_muted)
                            .child(tr!("git_panel.template")),
                    )
                    .child(self.template_selector(
                        theme,
                        DraftForm::Issue,
                        "git-issue-template",
                        cx,
                    )),
            )
            .child(composer_field(theme, self.issue_new_hint.clone(), px(0.)))
            .child(composer_field(theme, self.issue_new_title.clone(), px(0.)))
            .child(composer_field(theme, self.issue_new_body.clone(), px(220.)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .child(action_button(
                        "git-issue-new-cancel",
                        &tr!("git_panel.cancel"),
                        None,
                        false,
                        false,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.issue_new_open = false;
                            cx.notify();
                        }),
                    ))
                    .child(action_button(
                        "git-issue-new-create",
                        &tr!("git_panel.create_issue"),
                        None,
                        true,
                        self.issue_busy,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| this.create_issue(cx)),
                    )),
            );
        div()
            .id("git-issue-new-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .px(DynamicSpacing::Base16.px(&theme))
                    .py(DynamicSpacing::Base20.px(&theme))
                    .child(card),
            )
            .into_any_element()
    }

    /// Anchor the picker to its trigger and paint it above the page.
    fn label_selector(
        &self,
        theme: Theme,
        trigger: AnyElement,
        target: LabelMenuTarget,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let popup = if self.label_menu == Some(target) {
            self.label_popup(theme, target, cx)
        } else {
            None
        };
        div()
            .relative()
            .flex()
            .child(trigger)
            .children(popup)
            .into_any_element()
    }

    /// The repository-label picker acts on its trigger's explicit target.
    fn label_popup(
        &self,
        theme: Theme,
        target: LabelMenuTarget,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = theme.for_floating();
        if self.label_menu != Some(target) {
            return None;
        }
        let align_right = target == LabelMenuTarget::Filter;
        let detail = self.issue_detail.clone();
        let mut list = div()
            .id("git-label-scroll")
            .w_full()
            .max_h(px(320.))
            .overflow_y_scroll()
            .py(picker::list_padding_y(&theme))
            .flex()
            .flex_col();
        if self.issue_labels.is_empty() {
            list = list.child(
                picker_entry(div(), &theme)
                    .text_color(theme.text_muted)
                    .child(tr!("git_panel.no_labels")),
            );
        }
        for label in &self.issue_labels {
            let name = label.name.clone();
            let selected = match target {
                LabelMenuTarget::Issue => detail
                    .as_ref()
                    .is_some_and(|issue| issue.labels.iter().any(|entry| entry.name == name)),
                LabelMenuTarget::Filter => {
                    self.issue_filter.label.as_deref() == Some(name.as_str())
                }
            };
            let hover_name = format!("git-label-{name}");
            let id = gpui::ElementId::Name(hover_name.clone().into());
            list = list.child(crate::motion::hover(
                picker_entry(div().id(id), &theme)
                    .cursor_pointer()
                    .text_color(theme.text_secondary)
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| match target {
                            LabelMenuTarget::Issue => this.toggle_issue_label(name.clone(), cx),
                            LabelMenuTarget::Filter => {
                                this.set_issue_label_filter(Some(name.clone()), cx)
                            }
                        }),
                    )
                    // A plain row, not a chip: the label's own colour lives
                    // only in the dot, the name reads as menu text, and the
                    // check holds a fixed slot so names never shift.
                    .child(
                        div()
                            .size(px(8.))
                            .flex_none()
                            .rounded_full()
                            .bg(label_color(&label.color)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(if selected {
                                theme.text_primary
                            } else {
                                theme.text_secondary
                            })
                            .child(label.name.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .size(context_menu::ICON.px(&theme))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(selected, |slot| {
                                slot.child(icon(
                                    "icons/check.svg",
                                    context_menu::ICON.px(&theme),
                                    theme.text_primary,
                                ))
                            }),
                    ),
                hover_name,
                &theme,
                Hover::row(&theme),
            ));
        }
        let menu = popover_picker(div().id("git-label-menu"), &theme)
            .w(px(224.))
            .dismiss_on_outside(cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                this.label_menu = None;
                // Suppress only the dismissed trigger's subsequent mouse-up.
                this.label_menu_dismissed = Some((target, Instant::now()));
                cx.notify();
            }))
            .child(picker_header(tr!("git_panel.labels"), &theme))
            .child(list);
        Some(dropdown_below(
            if align_right {
                DropdownAlign::End
            } else {
                DropdownAlign::Start
            },
            crate::theme::tokens::popover::MENU_OFFSET,
            menu,
            "git-label-popover",
            &theme,
        ))
    }

    // ── pull request rendering ─────────────────────────────────────────

    /// The selected PR's best available data. A list row supplies title,
    /// author, branches, review/check state and diff totals immediately; the
    /// detail response replaces it with the complete document and timeline.
    fn selected_pull(&self) -> Option<&gh::GhPull> {
        self.pr_detail.as_ref().or_else(|| {
            let number = self.selected_pr?;
            self.pulls.iter().find(|pull| pull.number == number)
        })
    }

    fn pulls_tab(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        if !self.gh_installed || !self.gh_authenticated {
            return self.gh_setup_tab(theme, "git_panel.gh_pulls_title", "git_panel.gh_pulls_body");
        }
        if self.pr_new_open {
            return self.pr_new_view(theme, cx);
        }
        if split_github_view(self.page_width) {
            let list = self.pulls_list_view(theme, cx);
            let detail = if let Some(pull) = self.selected_pull() {
                Some(self.pr_detail_view(pull, theme, cx))
            } else if self.pr_detail_loading {
                Some(empty_note(
                    theme,
                    "icons/git-pull-request.svg",
                    &tr!("git_panel.reading_pulls"),
                    None,
                ))
            } else {
                Some(empty_note(
                    theme,
                    "icons/git-pull-request.svg",
                    &tr!("git_panel.select_pull"),
                    None,
                ))
            };
            return self.github_split(list, detail, theme, cx);
        }
        if let Some(pull) = self.selected_pull() {
            return self.pr_detail_view(pull, theme, cx);
        }
        self.pulls_list_view(theme, cx)
    }

    fn pr_filter_bar(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let filter = &self.pr_filter;
        let state_id = |state: gh::PrState| match state {
            gh::PrState::Open => "git-prs-open",
            gh::PrState::Closed => "git-prs-closed",
            gh::PrState::Merged => "git-prs-merged",
            gh::PrState::All => "git-prs-all",
        };
        let inline = self.inline_github_filters(theme);
        let states = div()
            .debug_selector(|| "github-filter-states".into())
            .px(DynamicSpacing::Base08.px(&theme))
            .pt(DynamicSpacing::Base08.px(&theme))
            .pb(DynamicSpacing::Base04.px(&theme))
            .when(inline, |row| {
                row.px(px(0.))
                    .py(px(0.))
                    .ml(DynamicSpacing::Base16.px(&theme))
                    .flex_none()
            })
            .flex()
            .flex_wrap()
            .items_center()
            .gap(DynamicSpacing::Base02.px(&theme))
            .child(
                div()
                    .flex()
                    .items_center()
                    .when(inline, |tabs| {
                        tabs.p(px(2.))
                            .rounded(Radius::Large.px(&theme))
                            .bg(theme.page_fill(theme.surface))
                    })
                    .children(
                        [
                            (gh::PrState::Open, "git_panel.issue_open"),
                            (gh::PrState::Merged, "git_panel.pr_merged"),
                            (gh::PrState::Closed, "git_panel.issue_closed"),
                            (gh::PrState::All, "git_panel.issue_all"),
                        ]
                        .into_iter()
                        .map(|(state, key)| {
                            let listener = cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.set_pr_state(state, cx)
                            });
                            let active = filter.state == state;
                            if inline {
                                github_filter_tab(
                                    state_id(state),
                                    &tr!(key),
                                    active,
                                    theme,
                                    listener,
                                )
                            } else {
                                github_state_tab(
                                    state_id(state),
                                    &tr!(key),
                                    active,
                                    theme,
                                    listener,
                                )
                            }
                        }),
                    ),
            )
            // Whose pull requests: with the states, so the search row keeps
            // its width in a narrow pane.
            .child(div().flex_1())
            .when(!inline, |row| {
                row.child(self.mine_chip(GithubMenu::PullMine, self.pr_filter.mine, theme, cx))
            });
        let compact = compact_github_tools(self.page_width, self.github_list_width);
        let tools = div()
            .debug_selector(|| "github-filter-tools".into())
            .px(DynamicSpacing::Base08.px(&theme))
            .pb(DynamicSpacing::Base08.px(&theme))
            .when(inline, |row| {
                row.pb(px(0.)).flex_1().min_w(theme.ui_px(190.))
            })
            .flex()
            .flex_wrap()
            .items_center()
            .gap(DynamicSpacing::Base04.px(&theme))
            .child(filter_field(
                theme,
                self.pr_search.clone(),
                "git-pr-search",
                "git_panel.search",
                inline,
                cx.listener(|this: &mut GitPanel, _: &ClickEvent, _, cx| this.apply_pr_search(cx)),
            ))
            .children(filter.is_active().then(|| {
                row_button(
                    "git-pr-clear",
                    "icons/x.svg",
                    "git_panel.clear_filter",
                    theme,
                    cx.listener(|this: &mut GitPanel, _: &ClickEvent, _, cx| {
                        this.clear_pr_filter(cx)
                    }),
                )
            }))
            .when(!self.github_title_actions(), |tools| {
                tools.child(github_create_button(
                    "git-pr-new",
                    &tr!("git_panel.new_pull"),
                    compact,
                    self.pr_busy,
                    theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.open_pull_new(cx)),
                ))
            });
        div()
            .id("git-pr-filters")
            .debug_selector(|| "github-filter-bar".into())
            .flex_none()
            .flex()
            .when(!inline, |bar| {
                bar.flex_col().border_b_1().border_color(theme.hairline())
            })
            .when(inline, |bar| {
                bar.flex_wrap()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .pt(theme.ui_px(14.))
                    .pb(theme.ui_px(10.))
                    .pr(DynamicSpacing::Base08.px(&theme))
            })
            .child(states)
            .child(tools)
            .into_any_element()
    }

    fn pulls_list_view(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut body = div().flex_1().min_h_0().flex().flex_col();
        if let Some(error) = &self.pulls_error {
            body = body.child(empty_note(
                theme,
                "icons/circle-x.svg",
                &tr!("git_panel.pulls_unavailable"),
                Some(error),
            ));
        } else if self.pulls.is_empty() && self.pulls_loading {
            body = body.child(empty_note(
                theme,
                "icons/git-pull-request.svg",
                &tr!("git_panel.reading_pulls"),
                None,
            ));
        } else if self.pulls.is_empty() {
            body = body.child(empty_note(
                theme,
                "icons/git-pull-request.svg",
                &tr!("git_panel.no_pulls"),
                Some(&tr!("git_panel.no_pulls_detail")),
            ));
        } else {
            let mut list = self
                .keyboard_list(div().id("git-pr-scroll"), cx)
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .px(DynamicSpacing::Base08.px(&theme))
                .pb(DynamicSpacing::Base08.px(&theme));
            for (ix, pull) in self.pulls.iter().enumerate() {
                list = list.child(pr_row(
                    pull,
                    self.selected_pr == Some(pull.number),
                    self.list_cursor_at(ix),
                    theme,
                    cx,
                ));
            }
            body = body.child(list);
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.pr_filter_bar(theme, cx))
            .children(
                (self.pr_detail_loading && !split_github_view(self.page_width)).then(|| {
                    empty_note(
                        theme,
                        "icons/git-pull-request.svg",
                        &tr!("git_panel.reading_pulls"),
                        None,
                    )
                }),
            )
            .child(body)
            .into_any_element()
    }

    fn pr_detail_view(
        &self,
        pull: &gh::GhPull,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let detail_width = self.page_width
            - github_list_pane_width(self.page_width, self.github_list_width)
            - px(GITHUB_LIST_HANDLE_W + GITHUB_PAGE_GUTTERS);
        let wide = split_github_view(self.page_width) && detail_width >= theme.ui_px(680.);
        let state_color = if pull.is_merged() {
            theme.accent_text
        } else if pull.is_open() {
            theme.success
        } else {
            theme.error
        };
        let state_label = if pull.is_merged() {
            tr!("git_panel.pr_merged")
        } else if pull.is_open() {
            tr!("git_panel.issue_open")
        } else {
            tr!("git_panel.issue_closed")
        };
        let state_glyph = if pull.is_merged() {
            "icons/git-merge.svg"
        } else if pull.is_open() {
            "icons/git-pull-request.svg"
        } else {
            "icons/circle-x.svg"
        };
        let state_label = if pull.is_draft && pull.is_open() {
            tr!("git_panel.pr_draft")
        } else {
            state_label
        };
        let back = row_button(
            "git-pr-back",
            "icons/arrow-left.svg",
            "git_panel.all_pulls",
            theme,
            cx.listener(|this, _: &ClickEvent, _, cx| this.close_pull_detail(cx)),
        );
        if wide {
            let section = self.pr_section.unwrap_or_else(|| {
                if pull.checks_summary() == Some(gh::CheckBucket::Failed) {
                    PullSection::Checks
                } else {
                    PullSection::Conversation
                }
            });
            let badge = div()
                .flex_none()
                .flex()
                .items_center()
                .h(theme.ui_px(24.))
                .px(theme.ui_px(9.))
                .rounded_full()
                .bg(state_color.opacity(0.13))
                .font_weight(FontWeight::MEDIUM)
                .text_color(state_color)
                .child(state_label)
                .into_any_element();
            let header = self.pull_header(pull, badge, None, section, theme, cx);
            let content = self.pull_content(pull, Some(section), theme, cx);
            return div()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .flex()
                .flex_col()
                .child(header)
                .child(
                    div()
                        .id(gpui::ElementId::Name(
                            format!("git-pr-{}-{section:?}", pull.number).into(),
                        ))
                        .debug_selector(|| "github-detail-scroll".into())
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(content.px(theme.ui_px(28.)).py(theme.ui_px(18.))),
                )
                .children(pull.is_open().then(|| self.pull_footer(pull, theme, cx)))
                .into_any_element();
        }
        let meta = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(DynamicSpacing::Base06.px(&theme))
            .text_size(TextSize::Small.px(&theme))
            .text_color(theme.text_muted)
            .child(author_avatar(&pull.author.login, "", theme))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_secondary)
                    .child(pull.author.login.clone()),
            )
            .child("·")
            .child(format!(
                "{} {}",
                tr!("git_panel.opened"),
                gh::relative_time(&pull.created_at)
            ))
            .child("·")
            .child(format!(
                "{} {}",
                tr!("git_panel.updated"),
                gh::relative_time(&pull.updated_at)
            ));
        let branches = div()
            .debug_selector(|| "github-pr-branches".into())
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(DynamicSpacing::Base06.px(&theme))
            .text_size(TextSize::Small.px(&theme))
            .font_family(theme::code_font_family())
            .text_color(theme.text_secondary)
            .child(icon(
                "icons/git-compare.svg",
                IconSize::XSmall.px(&theme),
                theme.text_muted,
            ))
            .child(pull.base_ref.clone())
            .child(div().text_color(theme.text_muted).child("←"))
            .child(pull.head_ref.clone())
            .children(pull.is_draft.then(|| {
                state_chip(
                    &tr!("git_panel.pr_draft"),
                    theme.text_muted,
                    Some("icons/pencil.svg"),
                    theme,
                )
            }));
        let actions = self.pull_tools(pull, theme, cx);
        let summary = div()
            .debug_selector(|| "github-pr-summary".into())
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(DynamicSpacing::Base04.px(&theme))
            .children(review_chip(pull, theme))
            .children(check_bucket_chip(pull.checks_summary(), theme))
            .children(merge_state_summary(pull, theme))
            .child(delta_stats(pull.additions, pull.deletions, theme))
            .child(
                div()
                    .text_size(TextSize::Small.px(&theme))
                    .text_color(theme.text_muted)
                    .child(crate::ui::text::number("pull-files", tr!("git_panel.files_count", count = pull.changed_files))),
            );
        let header = github_detail_header(back, &pull.title, theme);
        let details = github_detail_details(theme)
            .child(github_detail_eyebrow(
                &tr!("git_panel.pull_request_kind"),
                &pull.url,
                pull.number,
                &state_label,
                state_glyph,
                state_color,
                theme,
            ))
            .child(meta)
            .child(branches)
            .child(summary)
            .children(pull_people_line(pull, theme))
            .child(actions);
        let content = self.pull_content(pull, None, theme, cx);
        github_detail_layout("git-pr-detail-scroll", header, details, content, theme)
            .into_any_element()
    }

    fn pull_header(
        &self,
        pull: &gh::GhPull,
        state: AnyElement,
        back: Option<AnyElement>,
        active: PullSection,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let loaded = self.pr_detail.is_some();
        let agent_disabled = !loaded
            || pull.url.is_empty()
            || self.on_start_github_task.is_none()
            || self.pr_busy
            || self.operation_busy;
        let count = pull.commits.len();
        let author = pull.author.login.clone();
        let byline = if !loaded || !pull.is_open() || count == 0 {
            author
        } else if count == 1 {
            tr!("git_panel.pr_commit_one", author = author, count = count)
        } else {
            tr!("git_panel.pr_commit_other", author = author, count = count)
        };
        let meta = format!("#{} · {byline}", pull.number);
        let actions = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(theme.ui_px(10.))
            .child(state)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.text_muted)
                    .child(meta),
            )
            .child(action_button(
                "git-agent-summarize",
                &tr!("git_panel.pr_summarize"),
                None,
                false,
                agent_disabled,
                theme,
                cx.listener(|this, _: &ClickEvent, window, cx| this.summarize_pull(window, cx)),
            ))
            .child(action_button(
                "git-agent-review",
                &tr!("git_panel.review_with_agent"),
                Some(
                    icon(
                        "icons/spark.svg",
                        IconSize::Medium.px(&theme),
                        theme.accent_text,
                    )
                    .into_any_element(),
                ),
                false,
                agent_disabled,
                theme,
                cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.review_pull_with_agent(window, cx)
                }),
            ))
            .child(action_button(
                "git-pr-checkout",
                &tr!("git_panel.pr_checkout"),
                None,
                false,
                !loaded || self.pr_busy || !pull.is_open(),
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| this.checkout_pull(cx)),
            ));
        let title = div()
            .flex()
            .items_center()
            .mt(DynamicSpacing::Base12.px(&theme))
            .children(back.map(|back| {
                div()
                    .debug_selector(|| "github-detail-back".into())
                    .flex_none()
                    .ml(-ButtonSize::Default.height(&theme) - DynamicSpacing::Base02.px(&theme))
                    .mr(DynamicSpacing::Base02.px(&theme))
                    .child(back)
            }))
            .child(github_title_line(
                &pull.title,
                theme,
                theme.ui_px(21.),
                theme.ui_px(30.),
            ));
        let branch = |name: &str| {
            div()
                .min_w_0()
                .truncate()
                .font_family(theme::code_font_family())
                .rounded(Radius::Medium.px(&theme))
                .bg(theme.page_fill(theme.surface_elevated))
                .px(theme.ui_px(7.))
                .py(DynamicSpacing::Base02.px(&theme))
                .child(name.to_string())
        };
        let summary = div()
            .debug_selector(|| "github-pr-summary".into())
            .mt(theme.ui_px(10.))
            .mb(DynamicSpacing::Base16.px(&theme))
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base08.px(&theme))
            .child(branch(&pull.head_ref))
            .child("→")
            .child(branch(&pull.base_ref))
            .child(
                div()
                    .flex_none()
                    .ml(DynamicSpacing::Base08.px(&theme))
                    .child(delta_stats(pull.additions, pull.deletions, theme)),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(theme.text_muted)
                    .child(crate::ui::text::number("header-files", tr!("git_panel.files_count", count = pull.changed_files))),
            );
        let tabs = [
            (
                PullSection::Conversation,
                "git-pr-conversation",
                tr!("context_meter.conversation"),
                loaded.then_some((pull.comments.len() + pull.reviews.len()) as u64),
            ),
            (
                PullSection::Files,
                "git-pr-files",
                tr!("explorer.files"),
                Some(pull.changed_files),
            ),
            (
                PullSection::Checks,
                "git-pr-checks",
                tr!("git_panel.checks"),
                Some(pull.checks.len() as u64),
            ),
        ];
        div()
            .debug_selector(|| "github-detail-header".into())
            .flex_none()
            .flex()
            .flex_col()
            .px(theme.ui_px(28.))
            .pt(theme.ui_px(22.))
            .text_size(TextSize::Small.px(&theme))
            .text_color(theme.text_secondary)
            .border_b_1()
            .border_color(theme.hairline_subtle())
            .child(actions)
            .child(title)
            .child(summary)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(DynamicSpacing::Base12.px(&theme))
                    .children(tabs.into_iter().map(|(section, id, label, count)| {
                        let selected = active == section;
                        div()
                            .debug_selector(move || id.into())
                            .h(theme.ui_px(38.))
                            .flex()
                            .items_center()
                            .when(selected, |tab| tab.border_b_2().border_color(theme.accent))
                            .child(
                                Button::new(id, ButtonVariant::Ghost)
                                    .leading(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(DynamicSpacing::Base06.px(&theme))
                                            .text_size(theme.ui_px(13.))
                                            .text_color(if selected {
                                                theme.text_primary
                                            } else {
                                                theme.text_secondary
                                            })
                                            .child(label)
                                            .children(count.map(|n| {
                                                div()
                                                    .text_color(theme.text_muted)
                                                    .child(n.to_string())
                                            })),
                                    )
                                    .on_click(
                                        &theme,
                                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                                            this.pr_section = Some(section);
                                            this.github_menu = None;
                                            cx.notify();
                                        }),
                                    ),
                            )
                    })),
            )
    }

    fn pull_footer(&self, pull: &gh::GhPull, theme: Theme, cx: &mut Context<Self>) -> gpui::Div {
        let blocked = pull_merge_blocked(pull);
        let mut status = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base02.px(&theme));
        if blocked && !pull.is_draft {
            status = status.child(
                div()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_primary)
                    .child(icon(
                        "icons/info.svg",
                        IconSize::Medium.px(&theme),
                        theme.warning,
                    ))
                    .child(tr!("git_panel.merge_blocked")),
            );
        }
        if !pull.is_draft
            && (pull.merge_state_status.as_deref() != Some("BLOCKED")
                || pull.mergeable.as_deref() == Some("CONFLICTING"))
        {
            status = status.children(merge_state_summary(pull, theme));
        }
        if blocked && !pull.is_draft {
            status = status.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .children(review_chip(pull, theme))
                    .children(check_bucket_chip(pull.checks_summary(), theme)),
            );
        }
        div()
            .debug_selector(|| "github-pr-footer".into())
            .flex_none()
            .mx(DynamicSpacing::Base20.px(&theme))
            .mb(DynamicSpacing::Base20.px(&theme))
            .py(theme.ui_px(14.))
            .px(DynamicSpacing::Base16.px(&theme))
            .rounded(panel::RADIUS.px(&theme))
            .border_1()
            .border_color(theme.hairline_subtle())
            .bg(theme.page_fill(theme.surface_secondary))
            .flex()
            .items_center()
            .flex_wrap()
            .gap(DynamicSpacing::Base12.px(&theme))
            .child(status)
            .when(self.pr_detail.is_some(), |footer| {
                footer.children(self.merge_actions(pull, true, theme, cx))
            })
    }

    fn pull_tools(&self, pull: &gh::GhPull, theme: Theme, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(DynamicSpacing::Base04.px(&theme))
            .child(
                div()
                    .debug_selector(|| "github-pr-agent-action".into())
                    .child(self.agent_chip(
                        "git-pr-agent",
                        GithubMenu::PullAgent,
                        pull.url.is_empty(),
                        theme,
                        cx,
                    )),
            )
            .children(pull.is_open().then(|| {
                let number = pull.number;
                action_button(
                    "git-pr-request-review",
                    &tr!("git_panel.request_review_ellipsis"),
                    Some(
                        icon(
                            "icons/eye.svg",
                            ButtonSize::Medium.icon_size().px(&theme),
                            theme.text_secondary,
                        )
                        .into_any_element(),
                    ),
                    false,
                    self.pr_busy,
                    theme,
                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.open_branch_prompt(BranchPrompt::Reviewers(number), window, cx)
                    }),
                )
            }))
            .children(self.assign_me_button(
                "git-pr-assign",
                "pr",
                pull.number,
                &pull.assignees,
                theme,
                cx,
            ))
            .children((!pull.url.is_empty()).then(|| {
                let url = pull.url.clone();
                action_button(
                    "git-pr-web",
                    &tr!("git_panel.open_on_github"),
                    Some(
                        icon(
                            "icons/arrow-up-right.svg",
                            ButtonSize::Medium.icon_size().px(&theme),
                            theme.text_secondary,
                        )
                        .into_any_element(),
                    ),
                    false,
                    false,
                    theme,
                    cx.listener(move |_, _: &ClickEvent, _, cx| cx.open_url(&url)),
                )
            }))
    }

    fn pull_content(
        &self,
        pull: &gh::GhPull,
        section: Option<PullSection>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let wide = section.is_some();
        let conversation = section.is_none_or(|s| s == PullSection::Conversation);
        let mut content = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base20.px(&theme));
        if self.pr_detail_loading {
            content = content.child(
                div()
                    .debug_selector(|| "github-detail-loading".into())
                    .text_size(TextSize::Small.px(&theme))
                    .text_color(theme.text_muted)
                    .child(tr!("git_panel.reading_pulls")),
            );
        }
        if let Some(error) = &self.pr_detail_error {
            content = content.child(
                div()
                    .debug_selector(|| "github-detail-error".into())
                    .w_full()
                    .min_w_0()
                    .px(DynamicSpacing::Base12.px(&theme))
                    .py(DynamicSpacing::Base08.px(&theme))
                    .rounded(panel::RADIUS.px(&theme))
                    .border_1()
                    .border_color(theme.warning)
                    .text_size(TextSize::Small.px(&theme))
                    .text_color(theme.warning)
                    .whitespace_normal()
                    .child(format!("{}: {error}", tr!("git_panel.pulls_unavailable"))),
            );
        }
        if section == Some(PullSection::Conversation) {
            content = content
                .child(
                    div()
                        .debug_selector(|| "github-detail-eyebrow".into())
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(DynamicSpacing::Base08.px(&theme))
                        .text_size(TextSize::Small.px(&theme))
                        .text_color(theme.text_muted)
                        .child(tr!(
                            "git_panel.issue_opened_by",
                            author = pull.author.login.clone(),
                            time = gh::relative_time(&pull.created_at)
                        ))
                        .child(format!(
                            "· {} {}",
                            tr!("git_panel.updated"),
                            gh::relative_time(&pull.updated_at)
                        ))
                        .children(review_chip(pull, theme))
                        .children(pull_people_line(pull, theme)),
                )
                .child(self.pull_tools(pull, theme, cx));
        }
        if conversation && !pull.labels.is_empty() {
            content = content.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .gap(DynamicSpacing::Base04.px(&theme))
                    .children(
                        pull.labels
                            .iter()
                            .map(|label| issue_label_chip(label, theme)),
                    ),
            );
        }
        // A list-only summary does not know whether the description is empty.
        // Wait for the detail response instead of flashing "No description".
        let loaded = !self.pr_detail_loading && self.pr_detail_error.is_none();
        if conversation && loaded {
            if pull.body.trim().is_empty() {
                content = content.child(github_empty_description(theme));
            } else {
                content = content.child(
                    div()
                        .debug_selector(|| "github-description".into())
                        .w_full()
                        .min_w_0()
                        .child(crate::transcript_view::render_github_document(
                            &pull.body,
                            0,
                            PULL_DOCS,
                            &self.doc_folds,
                            theme,
                        )),
                );
            }
        }

        // Checks.
        if section.is_none_or(|s| s == PullSection::Checks) && !pull.checks.is_empty() {
            let mut rows: Vec<_> = pull.checks.iter().collect();
            if wide {
                rows.sort_by_key(|check| match check.bucket_kind() {
                    gh::CheckBucket::Failed => 0,
                    gh::CheckBucket::Pending | gh::CheckBucket::Unknown => 1,
                    _ => 2,
                });
                let tally = check_tally(&pull.checks);
                let summary = [
                    (tally.failed, "git_panel.detail_checks_failed"),
                    (tally.pending, "git_panel.detail_checks_running"),
                    (tally.passed, "git_panel.detail_checks_passed"),
                    (tally.skipped, "git_panel.detail_checks_skipped"),
                ]
                .into_iter()
                .filter(|(count, _)| *count > 0)
                .map(|(count, key)| tr!(key, count = count))
                .collect::<Vec<_>>()
                .join(", ");
                content = content.gap(theme.ui_px(14.)).child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(summary),
                        )
                        .children(self.check_actions(pull, true, theme, cx)),
                );
            }
            let mut checks = div()
                .debug_selector(|| "github-checks".into())
                .rounded(if wide {
                    theme.ui_px(10.)
                } else {
                    panel::RADIUS.px(&theme)
                })
                .flex()
                .flex_col()
                .when(wide, |card| card.bg(theme.page_fill(theme.background)))
                .when(!wide, |card| {
                    card.bg(theme.page_fill(theme.surface))
                        .border_1()
                        .border_color(theme.hairline())
                        .child(list_section_label(theme, &tr!("git_panel.checks")))
                });
            for (ix, check) in rows.into_iter().enumerate() {
                let label = check.label().to_string();
                let link = check.link().to_string();
                let failed = check.bucket_kind() == gh::CheckBucket::Failed;
                let (status, status_color, status_glyph) =
                    check_status_parts(check.bucket_kind(), theme);
                let mut row = div()
                    .id(("git-pr-check", ix))
                    .group("git-row")
                    .px(DynamicSpacing::Base12.px(&theme))
                    .py(DynamicSpacing::Base06.px(&theme))
                    .rounded(Radius::Medium.px(&theme))
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .when(wide, |row| {
                        row.h(theme.ui_px(34.))
                            .px(theme.ui_px(14.))
                            .py(px(0.))
                            .gap(theme.ui_px(10.))
                    })
                    .lift(&theme, Lift::state(&theme))
                    .child(icon(
                        status_glyph,
                        if wide {
                            IconSize::Medium
                        } else {
                            IconSize::XSmall
                        }
                        .px(&theme),
                        status_color,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_secondary)
                            .when(wide, |name| {
                                name.flex()
                                    .gap(theme.ui_px(10.))
                                    .text_size(theme.ui_px(13.))
                                    .text_color(theme.text_primary)
                            })
                            .child(label)
                            .children((wide && failed && !check.description.is_empty()).then(|| {
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(theme.text_muted)
                                    .child(check.description.clone())
                            })),
                    )
                    .children((!wide).then(|| {
                        div()
                            .flex_none()
                            .text_size(TextSize::XSmall.px(&theme))
                            .text_color(status_color)
                            .child(status.clone())
                    }));
                if !link.is_empty() {
                    if wide {
                        let tip = status.clone();
                        row = row
                            .cursor_pointer()
                            .tip(tip)
                            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                cx.open_url(&link)
                            }));
                    } else {
                        row = row.child(div().flex_none().child(row_button(
                            "git-check-open",
                            "icons/arrow-up-right.svg",
                            "git_panel.open_on_github",
                            theme,
                            move |_, _, cx| cx.open_url(&link),
                        )));
                    }
                }
                checks = checks.child(row);
            }
            if !wide {
                checks = checks.children(self.check_actions(pull, false, theme, cx));
            }
            content = content.child(checks);
        }

        if section == Some(PullSection::Checks) {
            if loaded && pull.checks.is_empty() {
                content = content.child(tr!("git_panel.no_checks"));
            }
            for reviewer in &pull.review_requests {
                let name = reviewer.label();
                if !name.is_empty() {
                    content = content.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(DynamicSpacing::Base12.px(&theme))
                            .child(issue_avatar(&name, 26., theme))
                            .child(tr!("git_panel.pr_requested_reviewer", name = name)),
                    );
                }
            }
            return content;
        }

        // Commits.
        if conversation && !pull.commits.is_empty() {
            let mut commits = div()
                .debug_selector(|| "github-commits".into())
                .rounded(panel::RADIUS.px(&theme))
                .border_1()
                .border_color(theme.hairline())
                .flex()
                .flex_col()
                .child(list_section_label(theme, &tr!("git_panel.commits")));
            for commit in &pull.commits {
                commits = commits.child(
                    div()
                        .px(DynamicSpacing::Base12.px(&theme))
                        .py(DynamicSpacing::Base04.px(&theme))
                        .flex()
                        .items_center()
                        .gap(DynamicSpacing::Base08.px(&theme))
                        .child(
                            div()
                                .font_family(theme::code_font_family())
                                .text_size(TextSize::Small.px(&theme))
                                .text_color(theme.text_muted)
                                .child(commit.oid.chars().take(7).collect::<String>()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(TextSize::Small.px(&theme))
                                .text_color(theme.text_secondary)
                                .child(commit.headline.clone()),
                        ),
                );
            }
            content = content.child(commits);
        }

        // Changed files.
        if section.is_none_or(|s| s == PullSection::Files) && !pull.files.is_empty() {
            let mut files = div()
                .debug_selector(|| "github-files".into())
                .rounded(panel::RADIUS.px(&theme))
                .border_1()
                .border_color(theme.hairline())
                .flex()
                .flex_col()
                .child(list_section_label(theme, &tr!("git_panel.files_changed")));
            let nerd = nerd_font_family(cx);
            let dark = theme.mode == ThemeMode::Dark;
            let glyph_size = IconSize::XSmall.px(&theme);
            for file in pull.files.iter().take(MAX_FILE_ROWS) {
                let path = file.path.clone();
                let status = file.change_type.chars().next().unwrap_or('M');
                let (directory, file_name) = path
                    .rsplit_once('/')
                    .map(|(directory, name)| (format!("{directory}/"), name))
                    .unwrap_or_else(|| (String::new(), path.as_str()));
                let fallback =
                    icon("icons/file.svg", glyph_size, theme.text_muted).into_any_element();
                let glyph = crate::ui::prelude::file_glyph(
                    &path,
                    dark,
                    nerd.as_ref(),
                    glyph_size,
                    fallback,
                );
                let expanded = self.pr_diff_open.contains(&path);
                files = files.child(
                    div()
                        .id(gpui::ElementId::Name(
                            format!("git-pr-file-row-{path}").into(),
                        ))
                        .group("git-row")
                        .cursor_pointer()
                        .px(DynamicSpacing::Base12.px(&theme))
                        .py(DynamicSpacing::Base04.px(&theme))
                        .rounded(Radius::Medium.px(&theme))
                        .flex()
                        .items_center()
                        .gap(DynamicSpacing::Base08.px(&theme))
                        .lift(&theme, Lift::state(&theme))
                        .on_click(cx.listener({
                            let path = path.clone();
                            move |this, _: &ClickEvent, _, cx| this.toggle_pr_file(path.clone(), cx)
                        }))
                        .child(crate::ui::icon::disclosure_chevron(
                            format!("git-pr-file-caret-{path}"),
                            expanded,
                            IconSize::XSmall.px(&theme),
                            theme.text_muted,
                            &theme,
                        ))
                        .child(letter_tile(status, status_color(status, theme), theme))
                        .child(glyph)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(TextSize::Small.px(&theme))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(theme.text_muted)
                                        .child(directory),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .max_w(px(200.))
                                        .truncate()
                                        .text_color(theme.text_primary)
                                        .child(file_name.to_string()),
                                ),
                        )
                        .child(delta_stats(file.additions, file.deletions, theme))
                        .child(div().flex_none().child(row_button(
                            format!("git-pr-file-{path}"),
                            "icons/git-compare.svg",
                            "git_panel.open_diff",
                            theme,
                            cx.listener({
                                let path = path.clone();
                                move |this, _: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    if let Some(on_open) = this.on_open_file.clone() {
                                        on_open(path.clone(), window, cx);
                                    }
                                }
                            }),
                        ))),
                );
                if expanded {
                    files = files.child(self.pr_file_diff(pull.number, &path, theme, cx));
                }
            }
            if pull.files.len() > MAX_FILE_ROWS {
                files = files.child(
                    div()
                        .px(DynamicSpacing::Base12.px(&theme))
                        .py(DynamicSpacing::Base06.px(&theme))
                        .text_size(TextSize::Small.px(&theme))
                        .text_color(theme.text_muted)
                        .child(tr!(
                            "git_panel.more_files",
                            count = pull.files.len() - MAX_FILE_ROWS
                        )),
                );
            }
            content = content.child(files);
        }

        if section == Some(PullSection::Files) {
            if loaded && pull.files.is_empty() && pull.changed_files == 0 {
                content = content.child(tr!("explorer.no_files"));
            }
            return content;
        }

        // The description, the comments and the reviews all render Markdown
        // on this page, so each document names itself: document 0 is the
        // description, the comments follow, then the reviews.
        for (ix, comment) in pull.comments.iter().enumerate() {
            content = content.child(issue_comment_card(comment, ix + 1, PULL_DOCS, &self.doc_folds, theme));
        }
        for (ix, review) in pull.reviews.iter().enumerate() {
            content = content.child(review_card(review, pull.comments.len() + 1 + ix, &self.doc_folds, theme));
        }

        // Merge controls come before the composer: the primary action of the
        // page sits in a card above the comment field, GitHub-style.
        if pull.is_open() {
            let merge_row = div()
                .debug_selector(|| "github-merge-controls".into())
                .rounded(panel::RADIUS.px(&theme))
                .border_1()
                .border_color(theme.hairline())
                .px(DynamicSpacing::Base12.px(&theme))
                .py(DynamicSpacing::Base08.px(&theme))
                .flex()
                .items_center()
                .flex_wrap()
                .gap(DynamicSpacing::Base08.px(&theme))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(DynamicSpacing::Base04.px(&theme))
                        .children(
                            [
                                (gh::MergeMethod::Merge, "git_panel.merge_method_merge"),
                                (gh::MergeMethod::Squash, "git_panel.merge_method_squash"),
                                (gh::MergeMethod::Rebase, "git_panel.merge_method_rebase"),
                            ]
                            .into_iter()
                            .map(|(method, key)| {
                                github_state_tab(
                                    match method {
                                        gh::MergeMethod::Merge => "git-merge-method-merge",
                                        gh::MergeMethod::Squash => "git-merge-method-squash",
                                        gh::MergeMethod::Rebase => "git-merge-method-rebase",
                                    },
                                    &tr!(key),
                                    self.pr_merge_method == method,
                                    theme,
                                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.pr_merge_method = method;
                                        cx.notify();
                                    }),
                                )
                            }),
                        ),
                )
                .child(github_check_toggle(
                    "git-pr-delete-branch",
                    &tr!("git_panel.delete_branch_after"),
                    self.pr_delete_branch,
                    theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.pr_delete_branch = !this.pr_delete_branch;
                        cx.notify();
                    }),
                ))
                .children(pull.auto_merge.is_some().then(|| {
                    div()
                        .w_full()
                        .text_size(TextSize::Small.px(&theme))
                        .text_color(theme.text_muted)
                        .child(tr!("git_panel.pr_auto_merge_note"))
                }))
                .when(!wide, |row| {
                    row.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .justify_center()
                            .gap(DynamicSpacing::Base08.px(&theme))
                            .children(self.merge_actions(pull, false, theme, cx)),
                    )
                });
            content = content.child(merge_row);
        } else {
            content = content.child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .child(action_button(
                        "git-pr-reopen",
                        &tr!("git_panel.reopen_pull"),
                        Some(
                            icon(
                                "icons/refresh.svg",
                                ButtonSize::Medium.icon_size().px(&theme),
                                theme.text_secondary,
                            )
                            .into_any_element(),
                        ),
                        false,
                        self.pr_busy,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_pull_state(cx)),
                    )),
            );
        }
        // The composer follows the merge box; the review actions sit under it,
        // and the quieter utility actions (checkout / close) trail the page.
        content = content.child(composer_field(theme, self.pr_comment.clone(), px(88.)));
        content = content.child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(DynamicSpacing::Base08.px(&theme))
                .child(action_button(
                    "git-pr-comment",
                    &tr!("git_panel.comment"),
                    Some(
                        icon(
                            "icons/chat.svg",
                            ButtonSize::Medium.icon_size().px(&theme),
                            theme.action_fg,
                        )
                        .into_any_element(),
                    ),
                    true,
                    self.pr_busy,
                    theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.comment_pull(cx)),
                ))
                .child(action_button(
                    "git-pr-approve",
                    &tr!("git_panel.approve"),
                    Some(
                        icon(
                            "icons/check.svg",
                            ButtonSize::Medium.icon_size().px(&theme),
                            theme.success,
                        )
                        .into_any_element(),
                    ),
                    false,
                    self.pr_busy,
                    theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.review_pull(gh::ReviewAction::Approve, cx)
                    }),
                ))
                .child(action_button(
                    "git-pr-changes",
                    &tr!("git_panel.request_changes"),
                    Some(
                        icon(
                            "icons/pencil.svg",
                            ButtonSize::Medium.icon_size().px(&theme),
                            theme.warning,
                        )
                        .into_any_element(),
                    ),
                    false,
                    self.pr_busy,
                    theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.review_pull(gh::ReviewAction::RequestChanges, cx)
                    }),
                )),
        );
        // Utility actions last: they are the least primary thing on the page,
        // and "Close" sits here, away from the primary Merge button, so it
        // cannot be hit by a merge-shaped reflex.
        content = content.child(
            div()
                .pt(DynamicSpacing::Base12.px(&theme))
                .border_t_1()
                .border_color(theme.hairline_subtle())
                .flex()
                .items_center()
                .flex_wrap()
                .gap(DynamicSpacing::Base08.px(&theme))
                .children((!wide).then(|| {
                    action_button(
                        "git-pr-checkout",
                        &tr!("git_panel.checkout_pull"),
                        Some(
                            icon(
                                "icons/branch.svg",
                                ButtonSize::Medium.icon_size().px(&theme),
                                theme.text_secondary,
                            )
                            .into_any_element(),
                        ),
                        false,
                        self.pr_busy || !pull.is_open(),
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| this.checkout_pull(cx)),
                    )
                }))
                .children((pull.is_open() && !pull.is_draft).then(|| {
                    action_button(
                        "git-pr-to-draft",
                        &tr!("git_panel.pr_to_draft"),
                        Some(
                            icon(
                                "icons/git-pull-request.svg",
                                ButtonSize::Medium.icon_size().px(&theme),
                                theme.text_secondary,
                            )
                            .into_any_element(),
                        ),
                        false,
                        self.pr_busy,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| this.set_pull_ready(false, cx)),
                    )
                }))
                .children(pull.is_open().then(|| {
                    action_button(
                        "git-pr-close",
                        &tr!("git_panel.close_pull"),
                        Some(
                            icon(
                                "icons/x.svg",
                                ButtonSize::Medium.icon_size().px(&theme),
                                theme.text_secondary,
                            )
                            .into_any_element(),
                        ),
                        false,
                        self.pr_busy,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_pull_state(cx)),
                    )
                })),
        );
        content
    }

    /// The merge card's buttons. A draft can only become ready for review;
    /// otherwise **Update branch** (only while behind the base), auto-merge
    /// on or off with the chosen method, and **Merge**, the primary action.
    fn merge_actions(
        &self,
        pull: &gh::GhPull,
        wide: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let size = ButtonSize::Medium.icon_size().px(&theme);
        if pull.is_draft {
            return vec![action_button(
                "git-pr-ready",
                &tr!("git_panel.pr_ready"),
                Some(icon("icons/eye.svg", size, theme.action_fg).into_any_element()),
                true,
                self.pr_busy,
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| this.set_pull_ready(true, cx)),
            )];
        }
        let mut actions = Vec::new();
        if pull.merge_state_status.as_deref() == Some("BEHIND") {
            actions.push(action_button(
                "git-pr-update-branch",
                &tr!("git_panel.pr_update_branch"),
                Some(icon("icons/arrow-down.svg", size, theme.text_secondary).into_any_element()),
                false,
                self.pr_busy,
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| this.update_pull_branch(cx)),
            ));
        }
        actions.push(action_button(
            "git-pr-auto-merge",
            &if pull.auto_merge.is_some() {
                tr!("git_panel.pr_auto_merge_disable")
            } else {
                tr!("git_panel.pr_auto_merge_enable")
            },
            Some(icon("icons/clock.svg", size, theme.text_secondary).into_any_element()),
            false,
            self.pr_busy,
            theme,
            cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_auto_merge(cx)),
        ));
        actions.push(action_button(
            "git-pr-merge",
            &match (wide, self.pr_merge_method) {
                (true, gh::MergeMethod::Squash) => tr!("git_panel.pr_squash_merge"),
                (true, gh::MergeMethod::Rebase) => tr!("git_panel.pr_rebase_merge"),
                _ => tr!("git_panel.merge_pull"),
            },
            (!wide).then(|| icon("icons/git-merge.svg", size, theme.action_fg).into_any_element()),
            true,
            self.pr_busy || (wide && pull_merge_blocked(pull)),
            theme,
            cx.listener(|this, _: &ClickEvent, _, cx| this.request_merge_pull(cx)),
        ));
        actions
    }

    /// The checks card's footer when a check failed: re-run the failed
    /// Actions jobs, or hand their logs to the agent. Fixing needs the pull
    /// request's branch checked out, and says so instead of guessing.
    fn check_actions(
        &self,
        pull: &gh::GhPull,
        wide: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let failed = pull
            .checks
            .iter()
            .any(|check| check.bucket_kind() == gh::CheckBucket::Failed);
        if !failed || !pull.is_open() {
            return None;
        }
        let size = ButtonSize::Medium.icon_size().px(&theme);
        let rerunnable = !failed_actions(pull).is_empty();
        let on_branch = self.branch.as_deref() == Some(pull.head_ref.as_str());
        let can_fix = on_branch && self.on_start_github_task.is_some();
        Some(
            div()
                .when(!wide, |row| {
                    row.px(DynamicSpacing::Base12.px(&theme))
                        .py(DynamicSpacing::Base08.px(&theme))
                        .border_t_1()
                        .border_color(theme.hairline_subtle())
                })
                .flex()
                .flex_wrap()
                .items_center()
                .gap(DynamicSpacing::Base08.px(&theme))
                .child(action_button(
                    "git-checks-rerun",
                    &tr!("git_panel.checks_rerun_failed"),
                    Some(refresh_glyph(
                        "git-checks-rerun-spin",
                        size,
                        self.checks_rerunning,
                        theme.text_secondary,
                        theme,
                    )),
                    false,
                    self.pr_busy || !rerunnable || (wide && self.pr_detail.is_none()),
                    theme,
                    cx.listener(|this, _: &ClickEvent, _, cx| this.rerun_failed_checks(cx)),
                ))
                .children((!wide || can_fix).then(|| {
                    action_button(
                        "git-checks-fix",
                        &tr!("git_panel.checks_fix_with_agent"),
                        Some(
                            icon("icons/magic-wand.svg", size, theme.text_secondary)
                                .into_any_element(),
                        ),
                        false,
                        self.pr_busy || !can_fix,
                        theme,
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.fix_checks_with_agent(window, cx)
                        }),
                    )
                }))
                .children((!wide && !on_branch).then(|| {
                    div()
                        .min_w_0()
                        .text_size(TextSize::Small.px(&theme))
                        .text_color(theme.text_muted)
                        .child(tr!("git_panel.checks_fix_needs_branch"))
                }))
                .into_any_element(),
        )
    }

    fn pr_new_view(&self, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let generate_leading = if self.pr_generating {
            spinner(
                "git-pr-generate-spinner",
                ButtonSize::Medium.icon_size().px(&theme),
                theme.accent_text,
                theme,
            )
        } else {
            icon(
                "icons/spark.svg",
                ButtonSize::Medium.icon_size().px(&theme),
                theme.accent_text,
            )
            .into_any_element()
        };
        let generate_label = if self.pr_generating {
            tr!("git_panel.generating_draft")
        } else {
            tr!("git_panel.generate_draft")
        };
        let card = div()
            .debug_selector(|| "github-new-form".into())
            .w_full()
            .min_w_0()
            .max_w(px(820.))
            .relative()
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base12.px(&theme))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(DynamicSpacing::Base12.px(&theme))
                    .child(
                        div()
                            .text_size(TextSize::Large.px(&theme))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .child(tr!("git_panel.new_pull_title")),
                    )
                    .child(action_button(
                        "git-pr-new-generate",
                        &generate_label,
                        Some(generate_leading),
                        false,
                        self.pr_busy || self.pr_generating,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| this.generate_pull_draft(cx)),
                    )),
            )
            .child(composer_field(theme, self.pr_new_hint.clone(), px(0.)))
            .child(composer_field(theme, self.pr_new_title.clone(), px(0.)))
            .child(composer_field(theme, self.pr_new_body.clone(), px(220.)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .child(
                        div()
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_muted)
                            .child(tr!("git_panel.base_branch")),
                    )
                    .child(self.base_branch_selector(theme, cx))
                    .child(github_check_toggle(
                        "git-pr-new-draft",
                        &tr!("git_panel.pr_draft"),
                        self.pr_new_draft,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.pr_new_draft = !this.pr_new_draft;
                            cx.notify();
                        }),
                    ))
                    .child(self.template_selector(
                        theme,
                        DraftForm::PullRequest,
                        "git-pr-template",
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .child(action_button(
                        "git-pr-new-cancel",
                        &tr!("git_panel.cancel"),
                        None,
                        false,
                        false,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.pr_new_open = false;
                            cx.notify();
                        }),
                    ))
                    .child(action_button(
                        "git-pr-new-create",
                        &tr!("git_panel.create_pull"),
                        None,
                        true,
                        self.pr_busy,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| this.create_pull(cx)),
                    )),
            );
        div()
            .id("git-pr-new-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .px(DynamicSpacing::Base16.px(&theme))
                    .py(DynamicSpacing::Base20.px(&theme))
                    .child(card),
            )
            .into_any_element()
    }

    /// The Issues / Pull requests body until those browsers land. It is honest
    /// about the `gh` requirement — install or sign in — and never paints fake
    /// data. The host tabs only render when `gh` is installed (see
    /// [`Self::tab_bar`]).
    fn gh_setup_tab(&self, theme: Theme, title_key: &str, body_key: &str) -> AnyElement {
        if !self.gh_installed {
            return empty_note(
                theme,
                "icons/github.svg",
                &tr!("git_panel.gh_missing_title"),
                Some(&tr!("git_panel.gh_missing_body")),
            );
        }
        if !self.gh_authenticated {
            let detail = if self.gh_detail.is_empty() {
                tr!("git_panel.gh_auth_body")
            } else {
                self.gh_detail.clone()
            };
            return empty_note(
                theme,
                "icons/github.svg",
                &tr!("git_panel.gh_auth_title"),
                Some(&detail),
            );
        }
        empty_note(
            theme,
            "icons/github.svg",
            &tr!(title_key),
            Some(&tr!(body_key)),
        )
    }

    /// The tip commit date of a local branch, for the menu's last-active
    /// column. `recent_branches` carries names only (it comes from the reflog),
    /// so its rows read the date from the branch list.
    fn branch_commit_date(&self, name: &str) -> Option<&str> {
        self.branches
            .iter()
            .find(|entry| entry.name == name)
            .and_then(|entry| entry.commit_date.as_deref())
    }

    fn branch_menu(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = theme.for_floating();
        if !self.branch_menu_open {
            return None;
        }
        let needle = self.branch_filter.read(cx).text().trim().to_lowercase();
        let matches = |name: &str| needle.is_empty() || name.to_lowercase().contains(&needle);
        let current = self.branch.clone();

        // The scroll container clips vertically; the surface around it clips
        // horizontally so a long branch name can never spill past the card.
        let mut list = div()
            .id("git-branch-scroll")
            .w_full()
            .max_h(px(460.))
            .overflow_y_scroll()
            .py(picker::list_padding_y(&theme))
            .flex()
            .flex_col();

        // A dirty worktree can block a switch, so say so before the list.
        if !self.staged.is_empty() || !self.unstaged.is_empty() {
            list = list.child(
                Banner::note(
                    BannerTone::Warning,
                    tr!("git_panel.dirty_switch_warning"),
                    &theme,
                )
                .mx(DynamicSpacing::Base04.px(&theme))
                .mb(DynamicSpacing::Base04.px(&theme)),
            );
        }

        list = list.child(
                picker_entry(div().id("git-menu-new-branch").group(BUTTON_GROUP), &theme)
                    .cursor_pointer()
                    .text_color(theme.text_primary)
                    .lift(&theme, Lift::state(&theme))
                    .pressed()
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.open_branch_prompt(BranchPrompt::New, window, cx)
            }))
            .child(icon(
                "icons/plus.svg",
                context_menu::ICON.px(&theme),
                theme.text_muted,
            ))
            .child(tr!("git_panel.create_new_branch")),
        );

        let mut locals: Vec<&git::BranchEntry> = self
            .branches
            .iter()
            .filter(|b| matches(b.name.as_str()))
            .collect();
        locals.sort_by_key(|b| b.name.to_lowercase());

        let remotes: Vec<&git_ops::RefEntry> = self
            .refs
            .iter()
            .filter(|r| r.kind == git::RefKind::Remote && matches(r.name.as_str()))
            .collect();

        // "Recent" is only meaningful before a search narrows the list.
        let recent: Vec<(&str, Option<&str>)> = if needle.is_empty() {
            self.recent_branches
                .iter()
                .take(5)
                .map(|name| (name.as_str(), self.branch_commit_date(name)))
                .collect()
        } else {
            Vec::new()
        };

        let mut first_section = true;
        if !recent.is_empty() {
            list = list.child(branch_section_label(
                &tr!("git_panel.recent_branches"),
                std::mem::take(&mut first_section),
                theme,
            ));
            for (branch, date) in &recent {
                list = list.child(self.branch_row(
                    "recent",
                    branch,
                    *date,
                    current.as_deref(),
                    false,
                    theme,
                    cx,
                ));
            }
        }
        if !locals.is_empty() {
            list = list.child(branch_section_label(
                &tr!("git_panel.local_branches"),
                std::mem::take(&mut first_section),
                theme,
            ));
            for entry in &locals {
                list = list.child(self.branch_row(
                    "local",
                    &entry.name,
                    entry.commit_date.as_deref(),
                    current.as_deref(),
                    false,
                    theme,
                    cx,
                ));
            }
        }
        if !remotes.is_empty() {
            list = list.child(branch_section_label(
                &tr!("git_panel.remote_branches"),
                std::mem::take(&mut first_section),
                theme,
            ));
            for entry in &remotes {
                list = list.child(self.branch_row(
                    "remote",
                    &entry.name,
                    entry.commit_date.as_deref(),
                    current.as_deref(),
                    true,
                    theme,
                    cx,
                ));
            }
        }
        if locals.is_empty() && remotes.is_empty() && recent.is_empty() {
            list = list.child(
                picker_entry(div(), &theme)
                    .text_color(theme.text_muted)
                    .child(tr!("git_panel.no_matching_branches")),
            );
        }

        let menu = popover_picker(div().id("git-branch-menu"), &theme)
            .w(px(BRANCH_MENU_W))
            .dismiss_on_outside(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.dismiss_branch_menu(cx);
            }))
            .child(crate::ui::field::search_field(
                self.branch_filter.clone(),
                &theme,
            ))
            .child(list);

        // Hung from the branch chip in the top bar, right-aligned; the
        // popover is deferred, so the bar's clip does not cut it.
        Some(dropdown_below(
            DropdownAlign::End,
            px(6.),
            menu,
            "git-branch-menu-pop",
            &theme,
        ))
    }

    /// One row in the branch picker: the name, the age of its tip commit, a
    /// `Current` marker for HEAD, and a hover-revealed delete for a
    /// non-current local branch. The age is the row's last child so every
    /// date lands on the same right edge, whatever precedes it. `section` keys
    /// the row: a recent branch is listed again under Local.
    #[allow(clippy::too_many_arguments)]
    fn branch_row(
        &self,
        section: &str,
        name: &str,
        commit_date: Option<&str>,
        current: Option<&str>,
        remote: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = !remote && current == Some(name);
        let branch = name.to_string();
        let branch_delete = name.to_string();
        let key = gpui::SharedString::from(format!("git-branch-{section}-{name}"));
        let mut row = picker_entry(div().id(key.clone()).group("git-branch-row"), &theme)
            .cursor_pointer()
            .when(selected, |row| {
                row.bg(theme.selected_wash()).text_color(theme.selection_fg)
            })
            .when(!selected, |row| row.text_color(theme.text_secondary))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if selected {
                    this.dismiss_branch_menu(cx);
                } else {
                    this.checkout_branch_ref(branch.clone(), remote, cx);
                }
            }))
            .child(icon(
                if remote {
                    "icons/cloud.svg"
                } else {
                    "icons/branch.svg"
                },
                context_menu::ICON.px(&theme),
                if selected {
                    theme.text_primary
                } else {
                    theme.text_muted
                },
            ))
            .child(div().min_w_0().flex_1().truncate().child(name.to_string()));
        if selected {
            row = row.child(
                div()
                    .flex_none()
                    .text_size(TextSize::Small.px(&theme))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.accent_text)
                    .child(tr!("git_panel.current")),
            );
        } else if !remote {
            // Delete a non-current local branch. The safe `-d` is tried first;
            // an unmerged branch then asks before the forced `-D`.
            let delete_id = gpui::ElementId::Name(format!("git-branch-delete-{section}-{name}").into());
            row = row.child(
                follow_group(div(), "git-branch-row", Follow::Reveal)
                    .flex_none()
                    // Revealed on row hover.
                    .child(
                        IconButton::new(delete_id, "icons/trash.svg")
                            .size(ButtonSize::Compact)
                            .tip(tr!("git_panel.tip_delete_branch"))
                            .on_click(
                                &theme,
                                cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.delete_branch(branch_delete.clone(), cx);
                                }),
                            )
                    ),
            );
        }
        if let Some(age) = commit_date.map(crate::gh::relative_time) {
            row = row.child(
                div()
                    .flex_none()
                    .text_size(picker::SECONDARY_TEXT.px(&theme))
                    .text_color(if selected {
                        theme.text_secondary
                    } else {
                        theme.text_muted
                    })
                    .child(age),
            );
        }
        if selected {
            row.into_any_element()
        } else {
            crate::motion::hover(
                row,
                key,
                &theme,
                Hover::row(&theme),
            )
        }
    }

    /// The ref picker opened by "Merge branch…" / "Rebase onto…".
    fn ref_picker_popup(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = theme.for_floating();
        let target = self.ref_menu?;
        // The New-PR base picker is rendered inside the form, anchored to its
        // chip (see [`Self::base_branch_selector`]); this page-level popup only
        // serves the Merge / Rebase targets launched from the branch bar.
        if target == RefTarget::PrBase {
            return None;
        }
        let title = match target {
            RefTarget::Merge => tr!("git_panel.merge_branch"),
            RefTarget::Rebase => tr!("git_panel.rebase_onto"),
            RefTarget::PrBase => tr!("git_panel.base_branch"),
        };
        let mut menu = popover_list(div().id("git-ref-menu"), &theme)
            .absolute()
            .top(px(42.))
            .right(px(12.))
            .w(px(300.))
            .max_h(px(360.))
            .overflow_y_scroll()
            .dismiss_on_outside(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                this.close_ref_picker(cx);
            }))
            .child(menu_header(title, &theme));
        if target == RefTarget::Merge {
            // How the merge combines the target, chosen before picking a ref.
            menu = menu.child(
                div()
                    .px(DynamicSpacing::Base06.px(&theme))
                    .pb(DynamicSpacing::Base04.px(&theme))
                    .flex()
                    .gap(DynamicSpacing::Base04.px(&theme))
                    .children(
                        [
                            (git_ops::MergeMode::Merge, "git_panel.merge_mode_ff"),
                            (git_ops::MergeMode::NoFf, "git_panel.merge_mode_commit"),
                            (git_ops::MergeMode::Squash, "git_panel.merge_mode_squash"),
                        ]
                        .into_iter()
                        .map(|(mode, key)| {
                            let selected = self.merge_mode == mode;
                            ChipButton::new(format!("git-merge-mode-{key}"), ChipStyle::Picker)
                                .size(ButtonSize::Medium)
                                .selected(selected)
                                .label(tr!(key).to_string())
                                .on_click(
                                    &theme,
                                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.merge_mode = mode;
                                        cx.notify();
                                    }),
                                )
                        }),
                    ),
            );
        }
        if self.refs.is_empty() {
            menu = menu.child(
                picker_entry(div(), &theme)
                    .h(picker::entry_height(&theme))
                    .flex_none()
                    .text_color(theme.text_muted)
                    .child(tr!("git_panel.no_refs")),
            );
        }
        for entry in &self.refs {
            // The new-PR base picker only offers branches, not tags/remotes.
            if target == RefTarget::PrBase && entry.kind != git::RefKind::Branch {
                continue;
            }
            let name = entry.name.clone();
            let label = entry.name.clone();
            // A tag and a branch can share a name.
            let hover_name = format!("git-ref-{:?}-{name}", entry.kind);
            let id = gpui::ElementId::Name(hover_name.clone().into());
            menu = menu.child(crate::motion::hover(
                picker_entry(div().id(id), &theme)
                    .h(picker::entry_height(&theme))
                    .flex_none()
                    .cursor_pointer()
                    .text_color(theme.text_secondary)
                    .on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| match target {
                            RefTarget::Merge => this.merge_ref(&name, cx),
                            RefTarget::Rebase => this.rebase_ref(&name, cx),
                            RefTarget::PrBase => {
                                this.pr_new_base = Some(name.clone());
                                this.close_ref_picker(cx);
                            }
                        }),
                    )
                    .child(icon(
                        ref_icon(entry.kind),
                        context_menu::ICON.px(&theme),
                        theme.text_muted,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(label),
                    ),
                hover_name,
                &theme,
                Hover::row(&theme),
            ));
        }
        Some(menu.into_any_element())
    }

    /// The New/Rename branch prompt.
    fn branch_prompt_popup(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = theme.for_floating();
        let prompt = self.branch_prompt.as_ref()?;
        let (title, confirm_label) = match prompt {
            BranchPrompt::New => (
                tr!("git_panel.new_branch_title"),
                tr!("git_panel.create_branch"),
            ),
            BranchPrompt::Rename(_) => (
                tr!("git_panel.rename_branch_title"),
                tr!("git_panel.rename_branch"),
            ),
            BranchPrompt::Publish => (
                tr!("git_panel.publish_github_title"),
                tr!("git_panel.publish"),
            ),
            BranchPrompt::Reviewers(_) => (
                tr!("git_panel.request_review_title"),
                tr!("git_panel.request_review"),
            ),
            BranchPrompt::LineComment { path, line, .. } => (
                tr!(
                    "git_panel.line_comment_title",
                    path = path.clone(),
                    line = *line
                ),
                tr!("git_panel.comment"),
            ),
            BranchPrompt::Release => (
                tr!(
                    "git_panel.release_title",
                    branch = self.branch.clone().unwrap_or_default()
                ),
                tr!("git_panel.release_create"),
            ),
        };
        let private_toggle = match prompt {
            BranchPrompt::Publish => Some(github_check_toggle(
                "git-publish-private",
                &tr!("git_panel.publish_private"),
                self.publish_private,
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.publish_private = !this.publish_private;
                    cx.notify();
                }),
            )),
            BranchPrompt::Release => Some(github_check_toggle(
                "git-release-draft",
                &tr!("git_panel.release_draft"),
                self.release_draft,
                theme,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.release_draft = !this.release_draft;
                    cx.notify();
                }),
            )),
            _ => None,
        };
        let card = div()
            .modal_width(px(420.))
            .elevation_2(&theme)
            .p(DynamicSpacing::Base16.px(&theme))
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base12.px(&theme))
            .dismiss_on_outside(
                cx.listener(|this, _: &MouseDownEvent, _, cx| this.dismiss_modal(cx)),
            )
            .child(
                div()
                    .text_size(TextSize::Default.px(&theme))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_primary)
                    .child(title),
            )
            .child(
                TextField::new(self.branch_input.clone()).render(&theme),
            )
            .children(private_toggle)
            .child(
                div()
                    .mt(DynamicSpacing::Base02.px(&theme))
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .child(form_action_button(
                        "git-branch-prompt-cancel",
                        &tr!("git_panel.cancel"),
                        None,
                        false,
                        false,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| this.dismiss_modal(cx)),
                    ))
                    .child(form_action_button(
                        "git-branch-prompt-ok",
                        &confirm_label,
                        None,
                        true,
                        false,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| this.confirm_branch_prompt(cx)),
                    )),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .px(DynamicSpacing::Base16.px(&theme))
                .child(crate::ui::dialog::scrim_tint(theme.scrim(), &theme))
                .flex()
                .items_center()
                .justify_center()
                .child(crate::motion::enter(
                    card,
                    "git-branch-prompt-in",
                    &theme,
                    crate::theme::tokens::Motion::Layout,
                    None,
                ))
                .into_any_element(),
        )
    }

    /// The "stage unstaged changes?" confirmation, painted over the page.
    fn stage_prompt_popup(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = theme.for_floating();
        self.stage_prompt?;
        let unstaged = self.unstaged.len();
        let staged_empty = self.staged.is_empty();
        let body = if staged_empty {
            if unstaged == 1 {
                tr!("git_panel.stage_prompt_body_empty_one", count = unstaged)
            } else {
                tr!("git_panel.stage_prompt_body_empty_other", count = unstaged)
            }
        } else if unstaged == 1 {
            tr!("git_panel.stage_prompt_body_one", count = unstaged)
        } else {
            tr!("git_panel.stage_prompt_body_other", count = unstaged)
        };
        let card = div()
            .modal_width(px(420.))
            .elevation_2(&theme)
            .p(DynamicSpacing::Base16.px(&theme))
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base12.px(&theme))
            .dismiss_on_outside(
                cx.listener(|this, _: &MouseDownEvent, _, cx| this.dismiss_modal(cx)),
            )
            .child(
                div()
                    .text_size(TextSize::Default.px(&theme))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_primary)
                    .child(if staged_empty {
                        tr!("git_panel.stage_prompt_title_generate")
                    } else {
                        tr!("git_panel.stage_prompt_title_rest")
                    }),
            )
            .child(
                div()
                    .text_size(TextSize::Small.px(&theme))
                    .line_height(theme.ui_px(17.))
                    .text_color(theme.text_secondary)
                    .whitespace_normal()
                    .child(body),
            )
            .child(
                div()
                    .mt(DynamicSpacing::Base02.px(&theme))
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .child(form_action_button(
                        "git-prompt-cancel",
                        &tr!("git_panel.cancel"),
                        None,
                        false,
                        false,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| this.dismiss_modal(cx)),
                    ))
                    .children((!staged_empty).then(|| {
                        action_button(
                            "git-prompt-staged",
                            &tr!("git_panel.use_staged"),
                            None,
                            false,
                            false,
                            theme,
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.generate_from_staged(cx)
                            }),
                        )
                    }))
                    .child(form_action_button(
                        "git-prompt-stage-all",
                        &tr!("git_panel.stage_all_and_generate"),
                        Some(
                            icon(
                                "icons/magic-wand.svg",
                                ButtonSize::Medium.icon_size().px(&theme),
                                theme.action_fg,
                            )
                            .into_any_element(),
                        ),
                        true,
                        false,
                        theme,
                        cx.listener(|this, _: &ClickEvent, _, cx| this.stage_all_and_generate(cx)),
                    )),
            );
        Some(
            div()
                .absolute()
                .inset_0()
                .px(DynamicSpacing::Base16.px(&theme))
                .child(crate::ui::dialog::scrim_tint(theme.scrim(), &theme))
                .flex()
                .items_center()
                .justify_center()
                .child(crate::motion::enter(
                    card,
                    "git-stage-prompt-in",
                    &theme,
                    crate::theme::tokens::Motion::Layout,
                    None,
                ))
                .into_any_element(),
        )
    }

    /// The confirmation for a destructive recovery action (force push, abort).
    fn confirm_popup(
        &mut self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // Opening hands the keyboard to Cancel; closing gives it back to the
        // list, so Escape and Enter keep working in both directions.
        let showing = self.pending_confirm.is_some();
        if showing != self.confirm_showing {
            self.confirm_showing = showing;
            if showing {
                window.focus(&self.confirm_cancel_focus, cx);
            } else {
                window.focus(&self.list_focus, cx);
            }
        }
        if !showing {
            return None;
        }
        let theme = theme.for_floating();
        let confirm = self.pending_confirm.clone()?;
        let (title, body, confirm_label) = match confirm {
            PendingConfirm::ForcePush => (
                tr!("git_panel.confirm_force_title"),
                tr!("git_panel.confirm_force_body"),
                tr!("git_panel.recover_force"),
            ),
            PendingConfirm::Abort(_) => (
                tr!("git_panel.confirm_abort_title"),
                tr!("git_panel.confirm_abort_body"),
                tr!("git_panel.op_abort"),
            ),
            PendingConfirm::DeleteBranch(name) => (
                tr!("git_panel.confirm_delete_title", name = name),
                tr!("git_panel.confirm_delete_body"),
                tr!("git_panel.delete_branch"),
            ),
            PendingConfirm::MergePull { number, method, .. } => {
                let method_label = match method {
                    gh::MergeMethod::Merge => tr!("git_panel.merge_method_merge"),
                    gh::MergeMethod::Squash => tr!("git_panel.merge_method_squash"),
                    gh::MergeMethod::Rebase => tr!("git_panel.merge_method_rebase"),
                };
                (
                    tr!("git_panel.confirm_merge_title", number = number),
                    tr!("git_panel.confirm_merge_body", method = method_label),
                    tr!("git_panel.merge_pull"),
                )
            }
            PendingConfirm::DiscardAll => (
                tr!("git_panel.confirm_discard_all_title"),
                tr!("git_panel.confirm_discard_all_body"),
                tr!("git_panel.discard_all"),
            ),
            PendingConfirm::DiscardPath(path) => (
                tr!("git_panel.confirm_discard_title", name = path),
                tr!("git_panel.confirm_discard_body"),
                tr!("git_panel.discard"),
            ),
        };
        let this = cx.entity();
        let cancel = this.clone();
        Some(
            ConfirmPrompt::new("git-confirm", title)
                .body(body)
                .confirm_label(confirm_label)
                .cancel_label(tr!("git_panel.cancel"))
                .width(px(420.))
                .focus(&self.confirm_cancel_focus, &self.confirm_ok_focus)
                .on_confirm(move |_, cx| this.update(cx, |panel, cx| panel.confirm_pending(cx)))
                .on_cancel(move |_, cx| cancel.update(cx, |panel, cx| panel.dismiss_modal(cx)))
                .layer(&theme)
                .into_any_element(),
        )
    }
}

// (The `OpenFile` callback type is declared near the top of the module.)

/// Flat Git cards sit directly on the title bar surface. Use the opaque
/// well here so the backdrop cannot darken it. Wallpaper keeps its frost.
fn git_card(card: gpui::Div, theme: Theme) -> gpui::Div {
    if theme.for_page().wallpaper.active {
        card.board_surface(&theme, theme.surface_secondary)
    } else {
        card.rounded(panel::RADIUS.px(&theme))
            .border_1()
            .border_color(theme.hairline_subtle())
            .bg(theme.surface_secondary)
    }
}

/// Orbit uses its warm accent for Git's primary actions. Other palettes
/// keep their own action contrast pairs.
fn git_theme(mut theme: Theme) -> Theme {
    if theme.theme_id == theme::ThemeId::Orbit {
        theme.surface_selected = theme.accent.opacity(0.13);
        theme.action = theme.accent;
        theme.action_hover = theme.accent_hover;
        theme.action_pressed = theme.accent_pressed;
        theme.action_fg = theme.accent_fg;
    }
    theme
}

impl Render for GitPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }
        let theme = git_theme(*theme::get(cx));
        self.list_focused = self.list_focus.is_focused(window);
        if self.not_a_repo {
            return div()
                .id("git-page")
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .bg(theme.page_fill(theme.surface))
                .font_family(theme::ui_font_family())
                .flex()
                .flex_col()
                .children(self.failure_banner(theme, cx))
                .child(self.not_a_repo_state(theme, cx))
                .into_any_element();
        }
        // Changes is the same page on either machine. The tabs that still read
        // only this Mac's disk (history, graph, stashes and the GitHub panels)
        // say so on a host session instead of showing another machine's data.
        let host_only = self.remote.is_some()
            && !matches!(
                self.tab,
                GitTab::Changes | GitTab::History | GitTab::Graph | GitTab::Stashes
            );
        let content = if host_only {
            self.host_tab_unavailable(theme)
        } else {
            match self.tab {
                GitTab::Changes => self.changes_tab(theme, cx),
                GitTab::History => self.history_tab(theme, cx),
                GitTab::Graph => self.graph_tab(theme, cx),
                GitTab::Stashes => self.stashes_tab(theme, cx),
                GitTab::Issues => self.issues_tab(theme, cx),
                GitTab::Pulls => self.pulls_tab(theme, cx),
                GitTab::Actions => self.actions_tab(theme, cx),
            }
        };
        div()
            .id("git-page")
            .debug_selector(|| "git-page".to_string())
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .bg(theme.page_fill(theme.surface))
            .font_family(theme::ui_font_family())
            .flex()
            .flex_col()
            .child(self.tab_bar(theme, cx))
            // Failures stay pinned under the tabs (never inside the scrolling
            // body) so push/pull/merge errors are readable on every tab.
            .children(self.failure_banner(theme, cx))
            // An unfinished merge/rebase sits directly under the failure banner,
            // above every tab, so it is the page's single "you are mid-merge"
            // signal regardless of tab.
            .children(self.operation_bar(theme, cx))
            .child(content)
            .children(self.ref_picker_popup(theme, cx))
            .children(self.stage_prompt_popup(theme, cx))
            .children(self.confirm_popup(theme, window, cx))
            .children(self.branch_prompt_popup(theme, cx))
            .into_any_element()
    }
}

/// Two 8px margins and the gap between the cards.
const CARD_GUTTERS: f32 = 24.;

impl GitTab {
    /// Shrink the Cape list only as far as its controls allow before stacking.
    fn column_width(self, page: Pixels) -> Option<Pixels> {
        let (minimum, preferred, detail) = match self {
            Self::Changes => (360., 400., 420.),
            Self::History => (420., 480., 420.),
            Self::Stashes => (360., 420., 420.),
            Self::Actions => (400., 460., 520.),
            // Graph fills the page; Issues and Pulls have a draggable divider.
            Self::Graph | Self::Issues | Self::Pulls => return None,
        };
        let available = page - px(CARD_GUTTERS + detail);
        (available >= px(minimum)).then(|| available.min(px(preferred)))
    }
}

/// Jobs column inside the run card.
const RUN_JOBS_W: f32 = 220.;
/// How much of a job's log the detail reads: its end, where a failure is.
const RUN_LOG_BYTES: usize = 48 * 1024;

/// An RFC 3339 time as Unix seconds, or 0 when it does not parse.
fn rfc3339_seconds(at: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(at)
        .map(|when| when.timestamp())
        .unwrap_or(0)
}

/// The span between two RFC 3339 times, compact: `42s`, `8m 40s`, `1h 5m`.
fn run_duration(start: &str, end: &str) -> Option<String> {
    let (start, end) = (rfc3339_seconds(start), rfc3339_seconds(end));
    if start <= 0 || end < start {
        return None;
    }
    let secs = end - start;
    Some(match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m {}s", secs / 60, secs % 60),
        _ => format!("{}h {}m", secs / 3600, secs % 3600 / 60),
    })
}

/// How a run's jobs stand: `1 failed, 3 passed`. `None` with no jobs.
fn job_tally(jobs: &[gh::GhRunJob]) -> Option<String> {
    if jobs.is_empty() {
        return None;
    }
    let count = |bucket: gh::CheckBucket| jobs.iter().filter(|job| job.bucket() == bucket).count();
    let parts = [
        (count(gh::CheckBucket::Failed), "git_panel.run_jobs_failed"),
        (count(gh::CheckBucket::Pending), "git_panel.run_jobs_running"),
        (count(gh::CheckBucket::Passed), "git_panel.run_jobs_passed"),
        (
            count(gh::CheckBucket::Skipped) + count(gh::CheckBucket::Unknown),
            "git_panel.run_jobs_skipped",
        ),
    ];
    Some(
        parts
            .into_iter()
            .filter(|(count, _)| *count > 0)
            .map(|(count, key)| tr!(key, count = count))
            .collect::<Vec<_>>()
            .join(", "),
    )
}

/// The agent's brief for a failed run: what failed, on which branch, and the
/// end of each failed job's log.
fn fix_run_prompt(run: &gh::GhRun, logs: &[(String, String)]) -> String {
    let mut prompt = format!(
        "Fix the failing GitHub Actions run \"{title}\" ({workflow}) on branch `{branch}`, which is checked out here: {url}\n\n\
         Read each failure, find the cause in the code, fix it, and run the relevant check locally when you can.",
        title = run.title,
        workflow = run.workflow,
        branch = run.branch,
        url = run.url,
    );
    for (name, log) in logs {
        prompt.push_str(&format!(
            "\n\n## Failed job: {name}\n\nEnd of the failed steps' log:\n\n```\n{}\n```",
            log.trim_end()
        ));
    }
    prompt
}

/// A job log as monospaced lines, error lines in the error ink. Only the
/// last lines are drawn; the log was already cut to its end.
fn run_log_lines(log: &str, theme: Theme) -> AnyElement {
    let lines: Vec<&str> = log.lines().collect();
    let shown = &lines[lines.len().saturating_sub(MAX_RUN_LOG_LINES)..];
    div()
        .id("git-run-log-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(DynamicSpacing::Base12.px(&theme))
        .py(DynamicSpacing::Base08.px(&theme))
        .font_family(theme::code_font_family())
        .text_size(TextSize::XSmall.px(&theme))
        .children(shown.iter().map(|line| {
            let error = line.starts_with("##[error]") || line.to_ascii_lowercase().contains("error");
            div()
                .whitespace_nowrap()
                .overflow_hidden()
                .text_color(if error {
                    theme.error
                } else {
                    theme.text_secondary
                })
                .child(if line.is_empty() {
                    " ".to_string()
                } else {
                    line.replace("##[error]", "")
                })
        }))
        .into_any_element()
}

const MAX_RUN_LOG_LINES: usize = 400;

/// One run in the Actions column: its state glyph, title, workflow and
/// branch, then its duration or state at the end.
fn run_list_row(
    run: &gh::GhRun,
    selected: bool,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let (state, color, glyph) = check_status_parts(run.bucket(), theme);
    let name = format!("git-run-row-{}", run.id);
    let trailing = match run.bucket() {
        gh::CheckBucket::Passed | gh::CheckBucket::Failed => {
            run_duration(&run.created_at, &run.updated_at).map(|text| (text, theme.text_muted))
        }
        gh::CheckBucket::Pending => Some((state, theme.warning)),
        _ => Some((state, theme.text_muted)),
    };
    let row = div()
        .id(gpui::ElementId::Name(name.clone().into()))
        .text_size(theme.ui_px(13.))
        .mx(DynamicSpacing::Base08.px(&theme))
        .rounded(Radius::Medium.px(&theme))
        .px(DynamicSpacing::Base12.px(&theme))
        .py(theme.ui_px(10.))
        .flex()
        .items_start()
        .gap(DynamicSpacing::Base08.px(&theme))
        .on_click(listener)
        .child(div().flex_none().pt(px(2.)).child(icon(
            glyph,
            IconSize::Medium.px(&theme),
            color,
        )))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(DynamicSpacing::Base02.px(&theme))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.text_primary)
                        .when(selected, |title| title.font_weight(FontWeight::MEDIUM))
                        .child(run.title.clone()),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(DynamicSpacing::Base08.px(&theme))
                        .text_size(TextSize::XSmall.px(&theme))
                        .text_color(theme.text_muted)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(
                                    [run.workflow.as_str(), run.branch.as_str()]
                                        .into_iter()
                                        .filter(|part| !part.is_empty())
                                        .collect::<Vec<_>>()
                                        .join("  "),
                                ),
                        )
                        .children(trailing.map(|(text, ink)| {
                            div().flex_none().text_color(ink).child(text)
                        })),
                ),
        );
    list_row(row, name, RowState::of(selected, false), &theme)
}

/// One stash in the Stashes column: its name, then its ref, branch and age.
fn stash_list_row(
    stash: &git_ops::StashEntry,
    selected: bool,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let index = stash.index;
    let row_name = format!("git-stash-row-{index}");
    let mut meta = vec![format!("stash@{{{index}}}")];
    if let Some(branch) = stash.branch() {
        meta.push(tr!("git_panel.stash_on_branch", branch = branch));
    }
    if !stash.relative.is_empty() {
        meta.push(stash.relative.clone());
    }
    let element = div()
        .id(gpui::ElementId::Name(row_name.clone().into()))
        .text_size(theme.ui_px(13.))
        .mx(DynamicSpacing::Base08.px(&theme))
        .rounded(Radius::Medium.px(&theme))
        .px(DynamicSpacing::Base12.px(&theme))
        .py(theme.ui_px(10.))
        .flex()
        .flex_col()
        .gap(DynamicSpacing::Base02.px(&theme))
        .on_click(listener)
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(theme.text_primary)
                .when(selected, |title| title.font_weight(FontWeight::MEDIUM))
                .child(stash.title().to_string()),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_muted)
                .child(meta.join(" \u{00b7} ")),
        );
    list_row(element, row_name, RowState::of(selected, false), &theme)
}

/// A stash file's status from its lines: added when every line is new,
/// deleted when every line is gone, modified otherwise. A file with no text
/// lines (binary, a mode change) shows none.
fn stash_file_badge(file: &gh::PrDiffFile) -> Option<char> {
    let kinds = || file.lines.iter().filter(|line| line.kind != gh::PrLineKind::Hunk);
    kinds().next()?;
    Some(if kinds().all(|line| line.kind == gh::PrLineKind::Added) {
        'A'
    } else if kinds().all(|line| line.kind == gh::PrLineKind::Removed) {
        'D'
    } else {
        'M'
    })
}

/// One file's diff as numbered lines in the diff tones, hunk headers between.
fn diff_block(file: &gh::PrDiffFile, theme: Theme) -> AnyElement {
    let frame = div()
        .bg(theme.page_fill(theme.surface))
        .rounded(Radius::Medium.px(&theme))
        .border_1()
        .border_color(theme.hairline_subtle())
        .overflow_hidden()
        .flex()
        .flex_col();
    let note = |text: String| {
        div()
            .px(DynamicSpacing::Base12.px(&theme))
            .py(DynamicSpacing::Base06.px(&theme))
            .text_size(TextSize::Small.px(&theme))
            .text_color(theme.text_muted)
            .child(text)
    };
    if file.lines.is_empty() {
        return frame
            .child(note(tr!("git_panel.diff_no_text")))
            .into_any_element();
    }
    let gutter = DiffGutter::Number {
        width: px(44.),
        divider: true,
    };
    let mut rows = frame
        .debug_selector(|| "git-stash-diff".into())
        .font_family(theme::code_font_family())
        .text_size(TextSize::XSmall.px(&theme));
    for line in &file.lines {
        if line.kind == gh::PrLineKind::Hunk {
            rows = rows.child(
                div()
                    .px(DynamicSpacing::Base08.px(&theme))
                    .py(DynamicSpacing::Base02.px(&theme))
                    .bg(theme.surface_secondary)
                    .text_color(theme.text_muted)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .child(line.text.clone()),
            );
            continue;
        }
        let tone = match line.kind {
            gh::PrLineKind::Added => DiffTone::Addition,
            gh::PrLineKind::Removed => DiffTone::Deletion,
            _ => DiffTone::Context,
        };
        let number = line
            .new_line
            .or(line.old_line)
            .map(|n| n.to_string())
            .unwrap_or_default();
        let body = div()
            .pl(DynamicSpacing::Base06.px(&theme))
            .child(if line.text.is_empty() {
                " ".to_string()
            } else {
                line.text.clone()
            });
        rows = rows.child(
            DiffRow::new(tone, div().text_color(tone.ink(&theme)).child(number), body)
                .gutter(gutter)
                .min_h(px(18.))
                .render(&theme),
        );
    }
    if file.hidden > 0 {
        rows = rows.child(note(tr!("git_panel.diff_more_lines", count = file.hidden)));
    }
    rows.into_any_element()
}

/// The day section a commit falls in, counted in local calendar days: Today,
/// Yesterday, then the date. `None` when git gave no time.
fn history_day_label(timestamp: i64, now: chrono::DateTime<chrono::Local>) -> Option<String> {
    use chrono::Datelike;
    if timestamp <= 0 {
        return None;
    }
    let when = chrono::DateTime::from_timestamp(timestamp, 0)?.with_timezone(&chrono::Local);
    let days = (now.date_naive() - when.date_naive()).num_days();
    Some(match days {
        i64::MIN..=0 => tr!("sidebar.date_today"),
        1 => tr!("sidebar.date_yesterday"),
        _ if when.year() == now.year() => when.format("%b %-d").to_string(),
        _ => when.format("%b %-d, %Y").to_string(),
    })
}

/// One commit in History's column: the author's avatar beside the subject,
/// with the short hash and author (a click filters to them) beneath and the
/// age at the end.
fn history_list_row(
    commit: &CommitEntry,
    selected: bool,
    cursor: bool,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_author: impl Fn(String, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let row_name = format!("git-history-row-{}", commit.short);
    let author = commit.author.clone();
    let author_key = format!("git-history-author-{}", commit.short);
    let author_cell = crate::motion::hover(
        div()
            .id(gpui::ElementId::Name(author_key.clone().into()))
            .min_w_0()
            .truncate()
            .cursor_pointer()
            .on_click(move |_, window, cx: &mut gpui::App| {
                cx.stop_propagation();
                on_author(author.clone(), window, cx);
            })
            .child(commit.author.clone()),
        author_key,
        &theme,
        // The name's ink lifts to the accent: it filters to this author.
        Hover::none().with_ink(theme.text_muted, theme.accent_text),
    );
    let meta = div()
        .min_w_0()
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base08.px(&theme))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_size(TextSize::Small.px(&theme))
        .text_color(theme.text_muted)
        .child(
            div()
                .flex_none()
                .font_family(theme::code_font_family())
                .child(commit.short.clone()),
        )
        .child(author_cell)
        .children(
            commit
                .refs
                .iter()
                .map(|label| ref_badge(&label.name, label.kind, theme)),
        );
    let element = div()
        .id(gpui::ElementId::Name(row_name.clone().into()))
        .text_size(theme.ui_px(13.))
        .mx(DynamicSpacing::Base08.px(&theme))
        .rounded(Radius::Large.px(&theme))
        .px(DynamicSpacing::Base12.px(&theme))
        .py(theme.ui_px(10.))
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base12.px(&theme))
        .on_click(listener)
        .child(
            crate::ui::avatar::Avatar::new(commit.author.clone(), commit.author_email.clone())
                .photo(github_avatar_url(&commit.author, &commit.author_email))
                .diameter(22.)
                .render(&theme),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(theme.ui_px(3.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(theme.text_primary)
                        .font_weight(FontWeight::MEDIUM)
                        .child(commit.subject.clone()),
                )
                .child(meta),
        )
        .child(
            div()
                .flex_none()
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_muted)
                .child(commit.relative.clone()),
        );
    list_row(element, row_name, RowState::of(selected, cursor), &theme)
}

/// A status letter in its semantic ink: the letter is the signal, the
/// colour only reinforces it.
fn status_letter(badge: char, theme: Theme) -> AnyElement {
    div()
        .w(theme.ui_px(16.))
        .flex_none()
        .text_align(gpui::TextAlign::Center)
        .text_size(theme.ui_px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(status_color(badge, theme))
        .child(badge.to_string())
        .into_any_element()
}

/// A file's line counts with only the sides that changed: `+5`, `−3`, or
/// both. Nothing when the file has no textual change.
fn line_delta(additions: u64, deletions: u64, theme: Theme) -> AnyElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base06.px(&theme))
        .text_size(theme.ui_px(11.5))
        .children((additions > 0).then(|| {
            div()
                .text_color(theme.success)
                .child(crate::ui::text::number("git-add", format!("+{additions}")))
        }))
        .children((deletions > 0).then(|| {
            div()
                .text_color(theme.error)
                .child(crate::ui::text::number("git-delete", format!("\u{2212}{deletions}")))
        }))
        .into_any_element()
}

/// What a row of the Changes column shows and which diff copy it selects.
struct ChangeEntry<'a> {
    /// `staged` or `changes`: picks the row's actions and keeps ids unique.
    section: &'static str,
    path: &'a str,
    badge: char,
    additions: u64,
    deletions: u64,
    /// Which copy of `path` in the grouped diff this row means.
    occurrence: usize,
}

/// Reserve enough room for a compact browser and a usable detail surface.
fn split_github_view(width: Pixels) -> bool {
    width >= px(800.)
}

/// The list pane's width inside the split view: never below its own minimum,
/// never wider than the detail pane and its grab strip can afford. `stored` is
/// the persisted choice; clamping here means a narrow window narrows the list
/// without overwriting the width the user picked.
fn github_list_pane_width(page_width: Pixels, stored: Pixels) -> Pixels {
    let reserve = px(GITHUB_DETAIL_MIN_W) + px(GITHUB_LIST_HANDLE_W) + px(GITHUB_PAGE_GUTTERS);
    let ceiling = (page_width - reserve)
        .min(px(GITHUB_LIST_MAX_W))
        .max(px(GITHUB_LIST_MIN_W));
    stored.clamp(px(GITHUB_LIST_MIN_W), ceiling)
}

/// The width a pointer drag asks for, or `None` when the pane is already held
/// at a clamped edge and the pointer push would not move it on screen. Returning
/// `None` is what keeps a narrow page from replacing the stored preference with
/// its clamped display width.
fn dragged_github_list_pane_width(
    page_width: Pixels,
    stored: Pixels,
    origin_width: Pixels,
    origin_x: Pixels,
    pointer_x: Pixels,
) -> Option<Pixels> {
    let shown = github_list_pane_width(page_width, stored);
    let width = github_list_pane_width(page_width, origin_width + pointer_x - origin_x);
    (width != shown).then_some(width)
}

/// The width a release should write, if any: a click or a push against a
/// clamped edge writes nothing, and the value must be inside the draggable
/// range rather than a page-clamped display width.
fn github_list_width_to_persist(drag: Option<&GithubListDrag>, width: Pixels) -> Option<f32> {
    let drag = drag?;
    if !drag.moved {
        return None;
    }
    let width = f32::from(width);
    (GITHUB_LIST_MIN_W..=GITHUB_LIST_MAX_W)
        .contains(&width)
        .then_some(width)
}

/// The list/detail split: the resizable list, the drag handle that replaces its
/// static border, and the detail surface taking the rest.
fn github_split_view(
    list: AnyElement,
    detail: Option<AnyElement>,
    list_width: Pixels,
    handle: AnyElement,
    theme: Theme,
) -> AnyElement {
    // The Cape design: the list and the detail as two cards on the page, the
    // grab strip filling the gutter between them.
    div()
        .flex_1()
        .h_full()
        .min_h_0()
        .min_w_0()
        .flex()
        .px(px(GITHUB_PAGE_GUTTERS / 2.))
        .pb(px(GITHUB_PAGE_GUTTERS / 2.))
        .child(
            div()
                .debug_selector(|| "github-split-list".into())
                .w(list_width)
                .flex_none()
                .min_h_0()
                .flex()
                .flex_col()
                .overflow_hidden()
                .map(|card| git_card(card, theme))
                .child(list),
        )
        .child(handle)
        .child(
            div()
                .debug_selector(|| "github-split-detail".into())
                .flex_1()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .overflow_hidden()
                .map(|card| git_card(card, theme))
                .children(detail),
        )
        .into_any_element()
}

/// The fixed bar above a detail keeps the title beside the back button.
fn github_detail_header(back: AnyElement, title: &str, theme: Theme) -> gpui::Div {
    // Pull the button's frame out so its glyph, not its hover wash, sits on
    // the content edge the document below is aligned to.
    let inset =
        (ButtonSize::Default.height(&theme) - ButtonSize::Default.icon_size().px(&theme)) / 2.;
    div()
        .debug_selector(|| "github-detail-header".into())
        .w_full()
        .min_w_0()
        .flex_none()
        .px(DynamicSpacing::Base16.px(&theme))
        .py(DynamicSpacing::Base12.px(&theme))
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base08.px(&theme))
        .child(
            div()
                .debug_selector(|| "github-detail-back".into())
                .flex_none()
                .ml(-inset)
                .child(back),
        )
        .child(github_detail_pinned_title(title, theme))
}

fn github_detail_details(theme: Theme) -> gpui::Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(DynamicSpacing::Base12.px(&theme))
}

fn github_detail_pinned_title(title: &str, theme: Theme) -> AnyElement {
    github_title_line(title, theme, TextSize::Large.px(&theme), theme.ui_px(22.))
}

fn github_title_line(title: &str, theme: Theme, size: Pixels, leading: Pixels) -> AnyElement {
    // Ellipsized at paint time: see `EllipsizedLine` for why the stock text
    // element painted this title as a lone `…` in the split view.
    let line = crate::ui::text::EllipsizedLine::new(single_line(title));
    #[cfg(test)]
    PINNED_TITLE_PAINTED.with(|slot| *slot.borrow_mut() = Some(line.painted()));
    div()
        .debug_selector(|| "github-detail-pinned-title".into())
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .text_size(size)
        .line_height(leading)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.text_primary)
        .child(line)
        .into_any_element()
}

#[cfg(test)]
mod pr_diff_key_tests {
    use super::{pr_diff_needs_read, PrDiffKey};

    fn key(number: u64, head: &str) -> PrDiffKey {
        (number, head.to_string())
    }

    /// A read for pull request A that is still in flight must not suppress
    /// B's, which the reader opened meanwhile.
    #[test]
    fn another_pull_requests_read_does_not_block_this_one() {
        let b = key(2, "bbb");
        assert!(pr_diff_needs_read(&b, true, None, Some(&key(1, "aaa"))));
        assert!(
            !pr_diff_needs_read(&b, true, None, Some(&b)),
            "B's own read is in flight"
        );
    }

    /// New commits move the head: the diff cached at the old head is stale,
    /// so it is read again rather than shown against the new commit.
    #[test]
    fn a_new_head_makes_the_cached_diff_stale() {
        let old = key(7, "old");
        let new = key(7, "new");
        assert!(
            !pr_diff_needs_read(&old, true, Some(&old), None),
            "cached at this head"
        );
        assert!(
            pr_diff_needs_read(&new, true, Some(&old), None),
            "same number, new head"
        );
    }

    #[test]
    fn nothing_is_read_until_a_file_is_open() {
        assert!(!pr_diff_needs_read(&key(3, "h"), false, None, None));
    }
}

#[cfg(test)]
thread_local! {
    /// The pinned title as last painted, so a test reads the painted text
    /// rather than the bounds of its box.
    static PINNED_TITLE_PAINTED: std::cell::RefCell<
        Option<std::rc::Rc<std::cell::RefCell<gpui::SharedString>>>,
    > = const { std::cell::RefCell::new(None) };
}

/// Type, number, state and repository form one quiet, wrapping eyebrow. State
/// is communicated by both glyph and words, rather than a large colored pill.
fn github_detail_eyebrow(
    kind: &str,
    url: &str,
    number: u64,
    state: &str,
    glyph: &'static str,
    color: Hsla,
    theme: Theme,
) -> AnyElement {
    div()
        .debug_selector(|| "github-detail-eyebrow".into())
        .w_full()
        .min_w_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(DynamicSpacing::Base06.px(&theme))
        .text_size(TextSize::Small.px(&theme))
        .text_color(theme.text_muted)
        .child(icon(
            "icons/github.svg",
            IconSize::XSmall.px(&theme),
            theme.text_secondary,
        ))
        .child(format!("{kind} · #{number}"))
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base04.px(&theme))
                .text_color(color)
                .child(icon(glyph, IconSize::XSmall.px(&theme), color))
                .child(state.to_string()),
        )
        .children(github_repo(url).map(|repo| {
            div()
                .min_w_0()
                .max_w(px(240.))
                .truncate()
                .child(format!("· {repo}"))
        }))
        .into_any_element()
}

fn github_empty_description(theme: Theme) -> AnyElement {
    div()
        .w_full()
        .py(DynamicSpacing::Base08.px(&theme))
        .text_size(TextSize::Default.px(&theme))
        .text_color(theme.text_muted)
        .child(tr!("git_panel.no_description"))
        .into_any_element()
}

/// Keep the identity fixed and let metadata and the document move. A centered maximum
/// width preserves long-line readability on large monitors; on the smallest
/// split detail it fills the available width with a consistent inset.
fn github_detail_layout(
    scroll_id: &'static str,
    header: impl IntoElement,
    details: gpui::Div,
    content: gpui::Div,
    theme: Theme,
) -> gpui::Div {
    div()
        .w_full()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex_none()
                .flex()
                .justify_center()
                .border_b_1()
                .border_color(theme.hairline())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .max_w(px(860.) + DynamicSpacing::Base16.px(&theme) * 2.)
                        .child(header),
                ),
        )
        .child(
            div()
                .id(scroll_id)
                .debug_selector(|| "github-detail-scroll".into())
                .flex_1()
                .min_h_0()
                .min_w_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .items_center()
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex_none()
                        .max_w(px(860.) + DynamicSpacing::Base16.px(&theme) * 2.)
                        .px(DynamicSpacing::Base16.px(&theme))
                        .py(DynamicSpacing::Base20.px(&theme))
                        .flex()
                        .flex_col()
                        .gap(DynamicSpacing::Base20.px(&theme))
                        .child(details)
                        .child(content),
                ),
        )
}

/// What the commit bar offers for the current repository state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BarActions {
    /// Working tree has changes: Commit / Commit and push.
    Commit,
    /// Working tree is clean but there is something to send: Push (or the
    /// first-time Publish branch).
    Push { publish: bool },
    /// Clean and strictly behind the upstream: Pull.
    Pull { behind: usize },
    /// Clean but diverged (ahead *and* behind): pushing is rejected and a
    /// fast-forward pull cannot apply, so offer a real merge.
    Merge { behind: usize },
    /// Clean and in sync: a quiet status label.
    UpToDate,
    /// Clean with commits but no remote at all: create a GitHub repository.
    PublishGithub,
}

fn bar_actions(
    has_changes: bool,
    ahead: usize,
    has_upstream: bool,
    has_commits: bool,
    behind: usize,
    has_remote: bool,
) -> BarActions {
    if has_changes {
        BarActions::Commit
    } else if !has_remote && has_commits {
        BarActions::PublishGithub
    } else if !has_upstream && has_commits {
        BarActions::Push { publish: true }
    } else if ahead > 0 && behind > 0 {
        BarActions::Merge { behind }
    } else if ahead > 0 {
        BarActions::Push { publish: false }
    } else if behind > 0 {
        BarActions::Pull { behind }
    } else {
        BarActions::UpToDate
    }
}

/// One recovery button in the failure banner. The action is a plain intent; the
/// panel's `recover` decides how to run it.
fn recovery_button(action: RecoveryAction, theme: Theme, cx: &Context<GitPanel>) -> AnyElement {
    let (id, key, primary) = match action {
        RecoveryAction::Pull => ("git-recover-pull", "git_panel.recover_pull", false),
        RecoveryAction::Merge => ("git-recover-merge", "git_panel.recover_merge", false),
        RecoveryAction::Rebase => ("git-recover-rebase", "git_panel.recover_rebase", false),
        RecoveryAction::ForceWithLease => ("git-recover-force", "git_panel.recover_force", false),
        RecoveryAction::AbortOperation => ("git-recover-abort", "git_panel.recover_abort", false),
        RecoveryAction::ContinueOperation => {
            ("git-recover-continue", "git_panel.recover_continue", true)
        }
        RecoveryAction::SkipOperation => ("git-recover-skip", "git_panel.recover_skip", false),
        RecoveryAction::OpenConflicts => (
            "git-recover-conflicts",
            "git_panel.recover_open_conflicts",
            false,
        ),
        RecoveryAction::Reauthenticate => ("git-recover-reauth", "git_panel.recover_reauth", false),
        RecoveryAction::Retry => ("git-recover-retry", "git_panel.recover_retry", true),
        RecoveryAction::PublishBranch => ("git-recover-publish", "git_panel.recover_publish", true),
        RecoveryAction::PublishToGithub => (
            "git-recover-publish-github",
            "git_panel.publish_github",
            true,
        ),
        RecoveryAction::ForkAndPush => ("git-recover-fork", "git_panel.fork_and_push", true),
    };
    action_button(
        id,
        &tr!(key),
        None,
        primary,
        false,
        theme,
        cx.listener(move |this, _: &ClickEvent, window, cx| this.recover(action, window, cx)),
    )
}

/// One entry of the Git page's dropdown menus (sync, branch "…", file
/// actions), on the branch selector's picker metrics: one `picker_entry`
/// row, `overlay` hover, and the shared menu icon size.
fn menu_row(
    id: &'static str,
    icon_path: &'static str,
    label: &str,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    menu_row_when(true, id, icon_path, label, theme, listener)
}

/// [`menu_row`], greyed out and inert while `enabled` is false: the row keeps
/// its place so the menu holds its shape.
fn menu_row_when(
    enabled: bool,
    id: &'static str,
    icon_path: &'static str,
    label: &str,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    if !enabled {
        return picker_entry(div().id(id), &theme)
            .debug_selector(move || id.into())
            .a11y_disabled(true)
            .h(picker::entry_height(&theme))
            .flex_none()
            .cursor_not_allowed()
            .text_color(theme.text_disabled)
            .child(icon(
                icon_path,
                context_menu::ICON.px(&theme),
                theme.text_disabled,
            ))
            .child(div().flex_1().min_w_0().truncate().child(label.to_string()))
            .into_any_element();
    }
    crate::motion::fade(
            picker_entry(div().id(id).group(BUTTON_GROUP), &theme)
                .debug_selector(move || id.into())
                .h(picker::entry_height(&theme))
                .flex_none()
                .cursor_pointer()
                .text_color(theme.text_secondary)
        .on_click(listener)
        .child(icon(
            icon_path,
            context_menu::ICON.px(&theme),
            theme.text_muted,
        ))
        .child(div().flex_1().min_w_0().truncate().child(label.to_string())),
        id,
        &theme,
        Hover::row(&theme),
    )
    .pressed()
    .into_any_element()
}

/// A hairline between menu groups (Zed's `ListSeparator`).
fn menu_separator(theme: Theme) -> AnyElement {
    context_menu_separator(&theme).into_any_element()
}

/// A section header in the branch picker ("Recent branches", …): Zed's
/// `ListSubHeader`.
/// `first` is the list's opening section; every later one sits under the rows
/// of the section above and takes the section break.
fn branch_section_label(label: &str, first: bool, theme: Theme) -> AnyElement {
    if first {
        menu_header(label.to_string(), &theme).into_any_element()
    } else {
        menu_section_header(label.to_string(), &theme).into_any_element()
    }
}

/// The glyph for a ref kind in the picker.
fn ref_icon(kind: git::RefKind) -> &'static str {
    match kind {
        git::RefKind::Head | git::RefKind::Branch => "icons/branch.svg",
        git::RefKind::Remote => "icons/cloud.svg",
        git::RefKind::Tag => "icons/tag-01.svg",
    }
}

/// One row in the Stashes section: message plus pop / apply / drop.
fn stash_row(stash: &git_ops::StashEntry, theme: Theme, cx: &Context<GitPanel>) -> AnyElement {
    let index = stash.index;
    let row = div()
        .id(gpui::ElementId::Name(format!("git-stash-{index}").into()))
        .group("git-row")
        .mx(DynamicSpacing::Base12.px(&theme))
        .h(px(32.))
        .px(DynamicSpacing::Base08.px(&theme))
        .rounded(Radius::Medium.px(&theme))
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base08.px(&theme))
        .child(icon(
            "icons/clock.svg",
            IconSize::XSmall.px(&theme),
            theme.text_muted,
        ))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_primary)
                .child(stash.message.clone()),
        )
        // Row actions reveal on hover, matching the changed-file rows above.
        .child(
            follow_group(div(), "git-row", Follow::Reveal)
                .flex_none()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base04.px(&theme))
                .child(row_button(
                    format!("git-stash-pop-{index}"),
                    "icons/arrow-down.svg",
                    "git_panel.tip_stash_pop",
                    theme,
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.stash_pop(index, cx)),
                ))
                .child(row_button(
                    format!("git-stash-apply-{index}"),
                    "icons/check.svg",
                    "git_panel.tip_stash_apply",
                    theme,
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.stash_apply(index, cx)),
                ))
                .child(row_button(
                    format!("git-stash-drop-{index}"),
                    "icons/trash.svg",
                    "git_panel.tip_stash_drop",
                    theme,
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.stash_drop(index, cx)),
                )),
        );
    crate::motion::hover(
        row,
        format!("git-stash-{index}"),
        &theme,
        Hover::wash(&theme),
    )
}

/// Whether the create action collapses to its plus glyph. The label remains in
/// the tooltip, while wider panes show the full action beside the icon.
fn compact_github_tools(page_width: Pixels, stored_list_width: Pixels) -> bool {
    let width = if split_github_view(page_width) {
        github_list_pane_width(page_width, stored_list_width)
    } else {
        page_width
    };
    width < px(360.)
}

/// One quiet state tab in an Issues/Pulls toolbar. Selection is a tonal step,
/// not a row of accent-filled pills competing with the work items below.
fn github_state_tab(
    id: &'static str,
    label: &str,
    active: bool,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    ChipButton::new(id, ChipStyle::Picker)
        .label(label.to_string())
        .selected(active)
        .on_click(&theme, listener)
}

/// One option in the wide filter's segmented state switch: the track is the
/// page rail and the choice is the raised card face, matching the Git workbench.
fn github_filter_tab(
    id: &'static str,
    label: &str,
    active: bool,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let el = div()
        .id(id)
        .h(theme.ui_px(24.))
        .px(theme.ui_px(10.))
        .rounded(Radius::Medium.px(&theme))
        .flex()
        .items_center()
        .text_size(theme.ui_px(12.))
        .font_weight(if active {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        })
        .text_color(if active {
            theme.text_primary
        } else {
            theme.text_secondary
        })
        .child(label.to_string())
        .when(active, |tab| tab.bg(theme.page_fill(theme.surface_elevated)))
        .when(!active, |tab| tab.cursor_pointer().on_click(listener));
    if active {
        el.into_any_element()
    } else {
        crate::motion::hover(el, id, &theme, crate::motion::Hover::wash(&theme))
    }
}

/// A quiet checkbox row used for consequential secondary options such as
/// deleting the PR branch after merge. The checkbox makes its state explicit.
fn github_check_toggle(
    id: &'static str,
    label: &str,
    checked: bool,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    // Bespoke: an explicit checkbox for a consequential option (delete the branch);
    // a ChipButton check shows only when on, which would hide the off state.
    button_frame(div().id(id), &theme, ButtonSize::Default)
        .group(BUTTON_GROUP)
        .border_1()
        .border_color(gpui::transparent_black())
        .text_color(theme.text_secondary)
        .cursor_pointer()
        .lift(&theme, Lift::state(&theme))
        .pressed_state(&theme, PressedRamp::Wash)
        .on_click(listener)
        .child(check_box(checked, theme))
        .child(label.to_string())
        .into_any_element()
}

/// The repository-label picker trigger. Its text is capped and ellipsized so
/// even the longest GitHub label cannot push search or create off the toolbar;
/// in a narrow list it collapses to the tag mark alone, named by its tooltip.
fn github_label_filter_button(
    id: &'static str,
    label: &str,
    open: bool,
    active: bool,
    compact: bool,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let chip = ChipButton::new(id, ChipStyle::Select)
        .selector("github-label-filter")
        .applied(active)
        .placeholder(!active)
        .open(open)
        .leading(icon(
            "icons/tag-01.svg",
            ButtonSize::Medium.icon_size().px(&theme),
            if active {
                theme.accent_text
            } else {
                theme.text_muted
            },
        ));
    let chip = if compact {
        let tip = if active {
            tr!("git_panel.label_chip", name = label)
        } else {
            tr!("git_panel.label_filter")
        };
        chip.caret(false).tip(tip)
    } else {
        chip.label(label.to_string()).max_w(px(104.))
    };
    chip.on_click(&theme, listener)
}

/// Create is the toolbar's one primary action. It keeps its full label when
/// there is room and becomes a labelled, tooltip-equipped plus in a narrow
/// list instead of forcing every other tool to wrap.
fn github_create_button(
    id: &'static str,
    label: &str,
    compact: bool,
    disabled: bool,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    if !compact {
        return div()
            .debug_selector(|| "github-create".into())
            .child(action_button(
                id,
                label,
                Some(
                    icon(
                        "icons/plus.svg",
                        ButtonSize::Medium.icon_size().px(&theme),
                        theme.action_fg,
                    )
                    .into_any_element(),
                ),
                true,
                disabled,
                theme,
                listener,
            ))
            .into_any_element();
    }
    let tooltip = label.to_string();
    // Bespoke: an action-filled icon button (primary create); `Button`'s
    // Primary treatment on an icon-only square.
    let button = icon_button_frame(div().id(id), &theme, ButtonSize::Medium)
        .debug_selector(|| "github-create".into())
        .group(BUTTON_GROUP)
        .border_1()
        .border_color(gpui::transparent_black())
        .raised(theme.action, &theme)
        .text_color(theme.action_fg)
        .cursor_pointer()
        .lift(&theme, Lift::action(&theme).only_if(!disabled))
        .child(icon(
            "icons/plus.svg",
            ButtonSize::Medium.icon_size().px(&theme),
            if disabled {
                theme.text_disabled
            } else {
                theme.action_fg
            },
        ));
    if disabled {
        return button
            .border_color(theme.hairline())
            .bg(theme.overlay)
            .text_color(theme.text_disabled)
            .into_any_element();
    }
    button
        .pressed_state(&theme, PressedRamp::Action)
        .tip(tooltip)
        .on_click(listener)
        .into_any_element()
}

/// A compact `.filt` trigger in History's search row: 26px high, raised face,
/// secondary ink, and an open/active/disabled state that stays readable.
#[allow(clippy::too_many_arguments)]
fn history_filter_trigger(
    id: &'static str,
    label: &str,
    glyph: &'static str,
    open: bool,
    active: bool,
    disabled: bool,
    tooltip: Option<String>,
    focus: &FocusHandle,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let rest_bg = if active || open {
        theme.selected_wash()
    } else {
        // Quiet until it narrows the list or is open, like any picker.
        theme.selected_wash().opacity(0.)
    };
    let ink = if disabled {
        theme.text_disabled
    } else if active || open {
        theme.text_primary
    } else {
        theme.text_secondary
    };
    let base = div()
        .id(id)
        .debug_selector(move || id.to_string())
        // Disabled keeps its stop: picking a path disables the Path filter,
        // and the keyboard must not fall off the page with it.
        .track_focus(focus)
        .focus_ring_reserved(&theme)
        .flex_none()
        .h(ButtonSize::Medium.height(&theme))
        // Less the ring's reserved edge.
        .px(theme.ui_px(9.) - px(1.))
        .rounded(Radius::Large.px(&theme))
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base06.px(&theme))
        .text_size(TextSize::Small.px(&theme))
        .text_color(ink)
        .child(icon(glyph, IconSize::XSmall.px(&theme), ink))
        .child(div().min_w_0().truncate().child(label.to_string()));
    if disabled {
        let el = base.bg(theme.overlay).cursor_not_allowed();
        let el = match tooltip {
            Some(tip) => el.tip(tip),
            None => el,
        };
        return el.into_any_element();
    }
    let el = base.cursor_pointer().on_click(listener);
    let el = match tooltip {
        Some(tip) => el.tip(tip),
        None => el,
    };
    crate::motion::fade(el, id, &theme, Hover::over(Some(rest_bg), theme.hover_wash()))
        .pressed()
        .into_any_element()
}

/// One row in a History filter dropdown: a truncating label and a check slot
/// that preserves the selected row's name. The highlight follows the keyboard
/// and the pointer alike, which `on_hover` reports.
fn history_menu_row(
    id: gpui::ElementId,
    label: String,
    selected: bool,
    highlighted: bool,
    theme: &Theme,
    on_hover: impl Fn(&bool, &mut Window, &mut gpui::App) + 'static,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let ink = if selected {
        theme.text_primary
    } else {
        theme.text_secondary
    };
    picker_entry(div().id(id), theme)
        .flex_none()
        .cursor_pointer()
        .text_color(ink)
        .lift(theme, Lift::wash(theme))
        .cursor(highlighted, theme.hover_wash())
        .pressed_state(theme, PressedRamp::Wash)
        .on_hover(on_hover)
        .on_click(listener)
        .child(div().flex_1().min_w_0().truncate().child(label))
        .child(
            div()
                .flex_none()
                .size(context_menu::ICON.px(theme))
                .flex()
                .items_center()
                .justify_center()
                .when(selected, |slot| {
                    slot.child(icon(
                        "icons/check.svg",
                        context_menu::ICON.px(theme),
                        theme.text_primary,
                    ))
                }),
        )
        .into_any_element()
}

/// A removable filter chip (label plus a trailing glyph). `trailing` is an `×`
/// for chips that clear themselves on click, or a chevron for chips that open
/// a picker, so the affordance always matches the behaviour.
fn filter_chip(
    id: &'static str,
    label: &str,
    trailing: &'static str,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    Button::keyed(id, ButtonVariant::Secondary)
        .size(ButtonSize::Medium)
        .render(&theme)
        .on_click(listener)
        .child(label.to_string())
        .child(icon(
            trailing,
            ButtonSize::Medium.icon_size().px(&theme),
            theme.text_muted,
        ))
        .into_any_element()
}

/// An on/off filter chip ("All branches"). `glyph` is shown only where it adds
/// meaning (a branch-scoped toggle); state and mode chips render label-only so
/// the same icon never stands for two different things.
fn filter_toggle_chip(
    id: &'static str,
    label: &str,
    glyph: Option<&'static str>,
    active: bool,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let chip = ChipButton::new(id, ChipStyle::Select)
        .label(label.to_string())
        .checked(active);
    let chip = match glyph {
        Some(path) => chip.icon(path),
        None => chip,
    };
    chip.on_click(&theme, listener)
}

/// A chip that opens a picker, styled like the top branch selector: the glyph,
/// the current value, and a chevron, filling with the active color while its
/// menu is open. `chosen` is false while `label` is only a prompt.
fn dropdown_chip(
    id: &'static str,
    label: &str,
    chosen: bool,
    glyph: &'static str,
    open: bool,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    ChipButton::new(id, ChipStyle::Select)
        .icon(glyph)
        .label(label.to_string())
        .placeholder(!chosen)
        .label_max_w(px(180.))
        .open(open)
        .on_click(&theme, listener)
}

/// The commit-model picker's rows: the follow-the-session option first, then
/// every catalog model matching `needle` on its name, id, or provider. `None`
/// is the session option; `Some` indexes the catalog.
fn commit_model_rows(models: &[ModelEntry], needle: &str) -> Vec<Option<usize>> {
    let mut rows = vec![None];
    for (ix, model) in models.iter().enumerate() {
        let provider = crate::providers::provider_display_name(&model.provider);
        if needle.is_empty()
            || model.name.to_lowercase().contains(needle)
            || model.id.to_lowercase().contains(needle)
            || model.provider.to_lowercase().contains(needle)
            || provider.to_lowercase().contains(needle)
        {
            rows.push(Some(ix));
        }
    }
    rows
}

/// A small placeholder shown inside an expanding commit row while its detail
/// loads (or when it could not be loaded).
/// The open card's lower half while its details load or after they failed.
fn detail_pending(theme: Theme, label: &str) -> AnyElement {
    div()
        .border_t_1()
        .border_color(theme.hairline())
        .px(DynamicSpacing::Base08.px(&theme))
        .py(DynamicSpacing::Base08.px(&theme))
        .child(detail_note(theme, label))
        .into_any_element()
}

/// A muted one-line note inside the commit card.
fn detail_note(theme: Theme, label: &str) -> AnyElement {
    div()
        .py(DynamicSpacing::Base04.px(&theme))
        .text_size(TextSize::Small.px(&theme))
        .text_color(theme.text_muted)
        .child(label.to_string())
        .into_any_element()
}

// ── Issues ─────────────────────────────────────────────────────────

/// One in-flight divider drag. `origin_width` is what was displayed when the
/// pointer went down (not necessarily the stored preference), so a clamped
/// pane does not lose the width the user had picked.
#[derive(Debug)]
struct GithubListDrag {
    origin_width: Pixels,
    origin_x: Pixels,
    /// Whether the drag ever changed the width on screen. A click or a push
    /// against a clamped edge writes nothing.
    moved: bool,
}

/// The label chips for a list row: up to `take` real chips plus a `+N`
/// indicator when more are hidden, so a heavily labeled item never needs a
/// fourth line to show them all.
fn label_summary(labels: &[gh::GhLabel], take: usize, theme: Theme) -> Vec<AnyElement> {
    let mut chips: Vec<AnyElement> = labels
        .iter()
        .take(take)
        .map(|label| list_label_chip(label, theme))
        .collect();
    if labels.len() > take {
        chips.push(
            div()
                .debug_selector(|| "github-row-label-overflow".into())
                .h(px(18.))
                .flex_none()
                .px(DynamicSpacing::Base06.px(&theme))
                .rounded(Radius::Small.px(&theme))
                .border_1()
                .border_color(theme.hairline())
                .flex()
                .items_center()
                .text_size(TextSize::XSmall.px(&theme))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(format!("+{}", labels.len() - take))
                .into_any_element(),
        );
    }
    chips
}

/// A GitHub item's title flattened to one line. Titles come from GitHub and may
/// carry newlines and runs of whitespace; a row that let them through would grow
/// a second line and break the three-line anatomy.
fn single_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A compact draft marker for a pull-request row: a badge on the header line, so
/// a draft is visible without earning the row a fourth line. The detail header
/// repeats the full draft state.
fn github_draft_marker(theme: Theme) -> AnyElement {
    div()
        .debug_selector(|| "github-row-draft".into())
        .flex_none()
        .h(px(16.))
        .px(DynamicSpacing::Base04.px(&theme))
        .rounded(Radius::Small.px(&theme))
        .border_1()
        .border_color(theme.hairline())
        .flex()
        .items_center()
        .text_size(TextSize::XSmall.px(&theme))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.text_muted)
        .child(tr!("git_panel.pr_draft"))
        .into_any_element()
}

/// The GitHub action on a list row. Always visible — an essential link never
/// waits for a hover — with the tooltip naming the glyph rather than being the
/// only way to find it.
fn github_row_link(number: u64, url: &str, theme: Theme) -> AnyElement {
    let label = tr!("git_panel.open_on_github");
    let url = url.to_owned();
    IconButton::new(
        gpui::ElementId::Name(format!("git-open-{number}").into()),
        "icons/github.svg",
    )
    .size(ButtonSize::Compact)
    .tip(label)
    .on_click(&theme, move |_, _, cx| {
        cx.stop_propagation();
        cx.open_url(&url);
    })
    .debug_selector(|| "github-row-link".into())
    .into_any_element()
}

/// The second line pairs the number with the opening byline or head branch.
fn github_row_header(parts: &GithubRowParts<'_>, theme: Theme) -> AnyElement {
    let issue = parts.kind == "issue";
    let mut header = div()
        .debug_selector(|| "github-row-header".into())
        .w_full()
        .min_w_0()
        .flex()
        .line_height(theme.ui_px(18.))
        .text_size(TextSize::Small.px(&theme))
        .text_color(theme.text_muted)
        .items_center()
        .gap(theme.ui_px(10.))
        .child(
            div()
                .debug_selector(|| "github-row-state".into())
                .min_w_0()
                .truncate()
                .child(format!("#{}", parts.number)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .when(issue, |line| line.debug_selector(|| "github-row-time".into()))
                .when(!issue, |line| line.font_family(theme::code_font_family()))
                .child(if !issue {
                    parts.byline.clone()
                } else if parts.byline.is_empty() {
                    parts.time.clone()
                } else {
                    tr!(
                        "git_panel.issue_opened_by",
                        time = parts.time.clone(),
                        author = parts.byline.clone()
                    )
                }),
        )
        .children(parts.draft.then(|| github_draft_marker(theme)));
    if !parts.url.is_empty() {
        header = header.child(github_row_link(parts.number, parts.url, theme));
    }
    header.into_any_element()
}

/// The title is one line at a definite width, ellipsized when it
/// does not fit. The detail pane shows it in full.
///
/// The run sits inside a flex row with `flex_1 min_w_0` on the text itself. A
/// percentage-width block that is a direct child of the row's column is measured
/// against an indefinite width, so its run truncates at zero and paints nothing
/// but the ellipsis (see DESIGN.md, sidebar rows).
fn github_row_title(parts: &GithubRowParts<'_>, theme: Theme) -> AnyElement {
    div()
        .min_w_0()
        .flex()
        // Clip at the row's content edge, so a long title stops inside the
        // row's padding instead of running to the divider.
        .overflow_hidden()
        .child(
            div()
                .debug_selector(|| "github-row-title".into())
                .text_size(theme.ui_px(13.5))
                .line_height(theme.ui_px(19.5))
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(if parts.emphasized {
                    theme.text_primary
                } else {
                    theme.text_secondary
                })
                .child(single_line(parts.title)),
        )
        .into_any_element()
}

/// Line three: the repository and up to two labels with the `+N` indicator. One
/// line — the repository truncates first, then the chips — because the author,
/// branches, checks, review state and diff stats all live in the detail pane.
fn github_row_meta(parts: &GithubRowParts<'_>, theme: Theme) -> AnyElement {
    let status = |(label, color): &(String, Hsla)| {
        div()
            .min_w_0()
            .flex()
            .items_center()
            .gap(theme.ui_px(5.))
            .whitespace_nowrap()
            .text_size(TextSize::Small.px(&theme))
            .text_color(theme.text_muted)
            .child(div().size(px(7.)).flex_none().rounded_full().bg(*color))
            .child(div().min_w_0().truncate().child(label.clone()))
            .into_any_element()
    };
    let leading: Vec<AnyElement> = if parts.kind == "issue" {
        label_summary(parts.labels, 2, theme)
    } else {
        parts.statuses.iter().map(status).collect()
    };
    div()
        .debug_selector(|| "github-row-meta".into())
        .min_w_0()
        // A fixed line: a row with no labels keeps its three-line height.
        .h(px(18.))
        .flex()
        .items_center()
        .gap(theme.ui_px(10.))
        .overflow_hidden()
        .children(leading)
        .child(div().flex_1())
        .when(parts.kind == "pr", |row| {
            row.child(
                div()
                    .debug_selector(|| "github-row-time".into())
                    .flex_none()
                    .whitespace_nowrap()
                    .text_size(TextSize::Small.px(&theme))
                    .text_color(theme.text_muted)
                    .child(parts.time.clone()),
            )
        })
        .children(parts.comments.filter(|count| *count > 0).map(|count| {
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_size(TextSize::XSmall.px(&theme))
                .text_color(theme.text_muted)
                .child(if count == 1 {
                    tr!("git_panel.issue_comment_one")
                } else {
                    tr!("git_panel.issue_comments", count = count)
                })
        }))
        .into_any_element()
}

/// Extract the repository from a GitHub item URL without fabricating a source.
fn github_repo(url: &str) -> Option<&str> {
    let path = url.split_once("://")?.1.split_once('/')?.1;
    let end = path.match_indices('/').nth(1)?.0;
    let repo = &path[..end];
    (!repo.starts_with('/') && !repo.ends_with('/')).then_some(repo)
}

/// The pieces of a GitHub list row that differ between an issue and a pull
/// request. The anatomy itself — three lines, the truncation and the GitHub
/// action — is shared, so both lists read the same way.
struct GithubRowParts<'a> {
    /// Leading half of the row id (`git-issue-3`), keeping the two lists apart.
    kind: &'static str,
    number: u64,
    glyph: &'static str,
    color: Hsla,
    /// What follows the number on the byline: who opened an issue, a pull
    /// request's head branch.
    byline: String,
    /// A pull request's checks and review state, coloured dot first; when
    /// present they stand in for the labels on the meta line.
    statuses: Vec<(String, Hsla)>,
    /// The compact draft marker on the byline. Only pull requests use it.
    draft: bool,
    /// When it was opened.
    time: String,
    /// The comment count at the meta line's end, when the list query read it.
    comments: Option<usize>,
    title: &'a str,
    url: &'a str,
    labels: &'a [gh::GhLabel],
    /// Primary ink for an open item, secondary for a closed one.
    emphasized: bool,
}

/// One compact GitHub list row: three lines at any normal width. Line one is
/// the title, line two is the number with its byline (opening author or head
/// branch), and line three is the status line with labels or checks and the
/// opening age. The detail carries everything else.
fn github_list_row<P>(
    parts: GithubRowParts<'_>,
    selected: bool,
    cursor: bool,
    theme: Theme,
    on_click: P,
) -> AnyElement
where
    P: Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
{
    let name = format!("git-{}-{}", parts.kind, parts.number);
    let row = div()
        .id(gpui::ElementId::Name(name.clone().into()))
        .debug_selector(|| "github-row".into())
        .group("git-row")
        // The list is a bounded, scrolling column: a shrinkable row would give
        // up height until the clip below left only the header line.
        .flex_none()
        .px(DynamicSpacing::Base12.px(&theme))
        .py(theme.ui_px(10.5))
        .rounded(Radius::Medium.px(&theme))
        .flex()
        .items_start()
        .gap(theme.ui_px(11.))
        .line_height(theme.ui_px(20.))
        // A title longer than the pane must stop at the row's own box. GPUI
        // only ellipsizes a run it measured at a definite width, which a flex
        // row does not provide, so the row clips as well as the run does.
        .overflow_hidden()
        .on_click(on_click)
        // The state glyph heads its own column, level with the title.
        .child(div().flex_none().pt(px(2.)).child(icon(
            parts.glyph,
            IconSize::Medium.px(&theme),
            parts.color,
        )))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                // Children stretch: a column that aligns them to the start
                // also makes their percentage widths indefinite, which zeroes
                // the text runs.
                .gap(DynamicSpacing::Base04.px(&theme))
                .child(github_row_title(&parts, theme))
                .child(github_row_header(&parts, theme))
                .child(github_row_meta(&parts, theme)),
        );
    list_row(row, name, RowState::of(selected, cursor), &theme)
}

/// One issue row in the list: state, title, repository and labels.
fn issue_row(
    issue: &gh::GhIssue,
    selected: bool,
    cursor: bool,
    theme: Theme,
    cx: &Context<GitPanel>,
) -> AnyElement {
    let number = issue.number;
    let open = issue.is_open();
    github_list_row(
        GithubRowParts {
            kind: "issue",
            number,
            glyph: if open {
                "icons/circle-dot.svg"
            } else {
                "icons/circle-check.svg"
            },
            color: if open { theme.success } else { theme.error },
            byline: issue.author.login.clone(),
            statuses: Vec::new(),
            draft: false,
            time: gh::relative_time(&issue.created_at),
            comments: Some(issue.comments.len()),
            title: &issue.title,
            url: &issue.url,
            labels: &issue.labels,
            emphasized: open,
        },
        selected,
        cursor,
        theme,
        cx.listener(move |this, _: &ClickEvent, _, cx| this.open_issue(number, cx)),
    )
}

/// A quiet GitHub label badge. GitHub owns the small status dot's colour; the
/// badge itself stays on the theme's neutral ramp so labels never overpower
/// the title or compete with issue/PR state.
fn issue_label_chip(label: &gh::GhLabel, theme: Theme) -> AnyElement {
    div()
        .h(px(18.))
        .max_w(px(200.))
        .min_w_0()
        .px(DynamicSpacing::Base06.px(&theme))
        .rounded(Radius::Small.px(&theme))
        .bg(theme.surface_hover)
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base04.px(&theme))
        .text_size(TextSize::XSmall.px(&theme))
        .text_color(theme.text_secondary)
        .child(
            div()
                .size(px(6.))
                .flex_none()
                .rounded_full()
                .bg(label_color(&label.color)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(label.name.clone()),
        )
        .into_any_element()
}

/// The same label as [`issue_label_chip`], capped for a one-line list meta
/// row. The detail pane allows a longer, still bounded label name.
fn list_label_chip(label: &gh::GhLabel, theme: Theme) -> AnyElement {
    div()
        .h(px(18.))
        // Sized to the label, not to a cap that shears ordinary names: GPUI
        // only ellipsizes a run it measured at a definite width, so a cap
        // narrower than the word cuts its last glyph in half. The row itself
        // clips an unusually long one, and a shrink floor keeps it in bounds.
        .max_w(px(132.))
        .min_w(px(32.))
        .flex()
        .items_center()
        .gap(theme.ui_px(5.))
        .text_size(TextSize::Small.px(&theme))
        .text_color(theme.text_muted)
        .child(
            div()
                .size(px(7.))
                .flex_none()
                .rounded_full()
                .bg(label_color(&label.color)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(label.name.clone()),
        )
        .into_any_element()
}

/// A 6-digit hex label color (`d73a4a`) as an `Hsla`.
fn label_color(hex: &str) -> Hsla {
    let value = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0x80_80_80);
    Hsla::from(gpui::rgba((value << 8) | 0xff))
}

/// A pill chip for an issue/PR state: an optional leading glyph (circle-dot,
/// check, merge…) plus the label, the way GitHub marks its states.
fn state_chip(label: &str, color: Hsla, glyph: Option<&'static str>, theme: Theme) -> AnyElement {
    div()
        .h(px(20.))
        .px(DynamicSpacing::Base08.px(&theme))
        .rounded(Radius::Small.px(&theme))
        .bg(color.opacity(0.15))
        .border_1()
        .border_color(color.opacity(0.5))
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base04.px(&theme))
        .text_size(TextSize::XSmall.px(&theme))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .children(glyph.map(|path| icon(path, IconSize::Indicator.px(&theme), color)))
        .child(label.to_string())
        .into_any_element()
}

fn switch_comment_draft(
    input: &Entity<crate::composer::ComposerInput>,
    owner: &mut Option<u64>,
    drafts: &mut HashMap<u64, String>,
    number: u64,
    cx: &mut Context<GitPanel>,
) {
    if *owner == Some(number) {
        return;
    }
    if let Some(previous) = *owner {
        let text = input.read(cx).text();
        if text.is_empty() {
            drafts.remove(&previous);
        } else {
            drafts.insert(previous, text);
        }
    }
    let draft = drafts.remove(&number).unwrap_or_default();
    input.update(cx, |field, cx| field.set_text(draft, cx));
    *owner = Some(number);
}

/// Replace a `ComposerInput`'s whole contents in one edit, so a generated
/// draft overwrites whatever the user had typed.
fn set_composer_text(
    input: &Entity<crate::composer::ComposerInput>,
    text: &str,
    cx: &mut Context<GitPanel>,
) {
    let len = input.read(cx).text().len();
    input.update(cx, |field, cx| field.replace_range(0..len, text, cx));
}

/// Prepend a template's title prefix (`bug: `) to a generated title, unless the
/// title already carries it.
fn with_title_prefix(prefix: &Option<String>, title: &str) -> String {
    let Some(prefix) = prefix.as_deref().filter(|value| !value.trim().is_empty()) else {
        return title.to_string();
    };
    let bare = prefix.trim_end();
    if title.starts_with(bare) {
        title.to_string()
    } else {
        format!("{prefix}{title}")
    }
}

/// A bordered field wrapper for a `ComposerInput` (issue title/body/comment).
/// `min_h` is a multi-line field's taller minimum; below the input frame's
/// own minimum it has no effect.
fn composer_field(
    theme: Theme,
    input: Entity<crate::composer::ComposerInput>,
    min_h: Pixels,
) -> AnyElement {
    TextField::new(input)
        .multiline(min_h)
        .render(&theme)
        .into_any_element()
}

/// A compact filter-bar search field: the History search row's 26px inset on
/// the page rail, with no border so it reads as a well rather than a boxed
/// input. Submit stays inside the frame.
fn history_search_field(
    theme: Theme,
    input: Entity<crate::composer::ComposerInput>,
    submit_id: &'static str,
    submit_tip: &'static str,
    on_submit: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let tip = tr!(submit_tip);
    div()
        .debug_selector(|| "github-search-field".into())
        .flex_1()
        .min_w_0()
        .h(theme.ui_px(26.))
        .pl(theme.ui_px(9.))
        .pr(DynamicSpacing::Base02.px(&theme))
        .rounded(input::RADIUS.px(&theme))
        .bg(theme.page_fill(theme.surface))
        .flex()
        .items_center()
        .gap(input::gap(&theme))
        .overflow_hidden()
        .text_size(TextSize::Small.px(&theme))
        .child(icon(
            "icons/search.svg",
            input::ICON.px(&theme),
            theme.text_muted,
        ))
        .child(div().flex_1().min_w_0().child(input))
        .child(
            IconButton::new(submit_id, "icons/arrow-right.svg")
                .size(ButtonSize::Compact)
                .tip(tip)
                .on_click(&theme, on_submit),
        )
}

/// A filter-bar search field: a leading glyph, the input, and the submit
/// affordance inside one frame. Keeping submit in the frame (rather than beside
/// it) leaves the input the row's remaining width, so its placeholder never
/// clips to a fragment in a narrow list pane.
fn filter_field(
    theme: Theme,
    input: Entity<crate::composer::ComposerInput>,
    submit_id: &'static str,
    submit_tip: &'static str,
    inset: bool,
    on_submit: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> impl IntoElement {
    let tip = tr!(submit_tip);
    div()
        .debug_selector(|| "github-search-field".into())
        .flex_1()
        .min_w_0()
        .h(ButtonSize::Medium.height(&theme))
        .pl(input::padding_x(&theme))
        .pr(DynamicSpacing::Base02.px(&theme))
        .rounded(input::RADIUS.px(&theme))
        .when(!inset, |field| field.border_1().border_color(theme.hairline()))
        .bg(if inset {
            theme.page_fill(theme.surface)
        } else {
            theme.page_fill(theme.surface_secondary)
        })
        .flex()
        .items_center()
        .gap(input::gap(&theme))
        .overflow_hidden()
        .text_size(TextSize::Small.px(&theme))
        .child(icon(
            "icons/search.svg",
            input::ICON.px(&theme),
            theme.text_muted,
        ))
        .child(div().flex_1().min_w_0().child(input))
        .child(
            IconButton::new(submit_id, "icons/arrow-right.svg")
                .size(ButtonSize::Compact)
                .tip(tip)
                .on_click(&theme, on_submit),
        )
}

fn issue_avatar(login: &str, diameter: f32, theme: Theme) -> AnyElement {
    crate::ui::avatar::Avatar::new(login.to_string(), String::new())
        .photo(github_avatar_url(login, ""))
        .diameter(diameter)
        .render(&theme)
}

fn issue_discussion_row(
    comment: &gh::GhComment,
    doc_ix: usize,
    folds: &crate::transcript_view::ExpandedBlocks,
    theme: Theme,
) -> AnyElement {
    let author = comment
        .author
        .as_ref()
        .map_or("", |user| user.login.as_str());
    div()
        .debug_selector(|| "github-comment".into())
        .w_full()
        .flex()
        .gap(DynamicSpacing::Base12.px(&theme))
        .child(issue_avatar(author, 26., theme))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(DynamicSpacing::Base04.px(&theme))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(DynamicSpacing::Base08.px(&theme))
                        .text_size(TextSize::Small.px(&theme))
                        .text_color(theme.text_muted)
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_primary)
                                .child(author.to_string()),
                        )
                        .child(gh::relative_time(&comment.created_at)),
                )
                .when(!comment.body.trim().is_empty(), |body| {
                    body.child(crate::transcript_view::render_github_document(
                        &comment.body,
                        doc_ix,
                        ISSUE_DOCS,
                        folds,
                        theme,
                    ))
                }),
        )
        .into_any_element()
}

/// One comment in the discussion: an author line followed by full Markdown.
/// Hairlines and whitespace separate entries; no nested elevated card adds
/// another surface competing with the message.
///
/// `doc_ix` identifies the comment's Markdown among the documents on the
/// page (see [`crate::transcript_view::render_github_document`]).
fn issue_comment_card(
    comment: &gh::GhComment,
    doc_ix: usize,
    docs: u64,
    folds: &crate::transcript_view::ExpandedBlocks,
    theme: Theme,
) -> AnyElement {
    let author = comment
        .author
        .as_ref()
        .map(|user| user.login.clone())
        .unwrap_or_default();
    let has_body = !comment.body.trim().is_empty();
    div()
        .debug_selector(|| "github-comment".into())
        .w_full()
        .min_w_0()
        .pt(DynamicSpacing::Base16.px(&theme))
        .border_t_1()
        .border_color(theme.hairline_subtle())
        .flex()
        .flex_col()
        .gap(DynamicSpacing::Base08.px(&theme))
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(DynamicSpacing::Base06.px(&theme))
                .child(author_avatar(&author, "", theme))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(TextSize::Small.px(&theme))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_primary)
                        .child(author),
                )
                .child(
                    div()
                        .text_size(TextSize::Small.px(&theme))
                        .text_color(theme.text_muted)
                        .child(gh::relative_time(&comment.created_at)),
                ),
        )
        .when(has_body, |card| {
            card.child(div().w_full().min_w_0().child(
                crate::transcript_view::render_github_document(
                    &comment.body,
                    doc_ix,
                    docs,
                    folds,
                    theme,
                ),
            ))
        })
        .into_any_element()
}

// ── Pull requests ───────────────────────────────────────────────────

/// One PR row in the list: state, title, repository and labels — the same
/// three lines as an issue row, plus the compact draft marker on the header
/// line. Review state, checks, diff stats and branches are in the detail pane.
fn pr_row(
    pull: &gh::GhPull,
    selected: bool,
    cursor: bool,
    theme: Theme,
    cx: &Context<GitPanel>,
) -> AnyElement {
    let number = pull.number;
    // Same glyph logic as the detail header, so a merged PR reads as merged
    // here too instead of always drawing the open-PR glyph recoloured.
    let glyph = if pull.is_merged() {
        "icons/git-merge.svg"
    } else if pull.is_open() {
        "icons/git-pull-request.svg"
    } else {
        "icons/circle-x.svg"
    };
    let color = if pull.is_merged() {
        theme.accent_text
    } else if pull.is_open() {
        theme.success
    } else {
        theme.error
    };
    github_list_row(
        GithubRowParts {
            kind: "pr",
            number,
            glyph,
            color,
            byline: pull.head_ref.clone(),
            statuses: pull_row_statuses(pull, theme),
            draft: pull.is_draft,
            time: gh::relative_time(&pull.created_at),
            comments: None,
            title: &pull.title,
            url: &pull.url,
            labels: &pull.labels,
            emphasized: pull.is_open(),
        },
        selected,
        cursor,
        theme,
        cx.listener(move |this, _: &ClickEvent, _, cx| this.open_pull(number, cx)),
    )
}

/// A chip for the PR's overall CI state, or `None` when it has no checks.
fn check_bucket_chip(bucket: Option<gh::CheckBucket>, theme: Theme) -> Option<AnyElement> {
    let bucket = bucket?;
    let (label, color, glyph) = check_status_parts(bucket, theme);
    Some(state_chip(&label, color, Some(glyph), theme))
}

/// The words, semantic colour and glyph for a check. Detail rows use these
/// directly so a full status pill does not consume the check name's width.
fn check_status_parts(bucket: gh::CheckBucket, theme: Theme) -> (String, Hsla, &'static str) {
    match bucket {
        gh::CheckBucket::Passed => (
            tr!("git_panel.checks_passed"),
            theme.success,
            "icons/circle-check.svg",
        ),
        gh::CheckBucket::Failed => (
            tr!("git_panel.checks_failed"),
            theme.error,
            "icons/circle-x.svg",
        ),
        gh::CheckBucket::Pending => (
            tr!("git_panel.checks_pending"),
            theme.warning,
            "icons/clock.svg",
        ),
        gh::CheckBucket::Skipped => (
            tr!("git_panel.checks_skipped"),
            theme.text_muted,
            "icons/minus.svg",
        ),
        gh::CheckBucket::Unknown => (
            tr!("git_panel.checks_pending"),
            theme.text_muted,
            "icons/info.svg",
        ),
    }
}

/// Whether the pull request cannot merge because of conflicts.
fn merge_conflicts(pull: &gh::GhPull) -> bool {
    pull.mergeable.as_deref() == Some("CONFLICTING")
        || pull.merge_state_status.as_deref() == Some("DIRTY")
}

/// The words, semantic colour and glyph for merge readiness, or `None` while
/// GitHub is still working it out.
fn merge_state_parts(pull: &gh::GhPull, theme: Theme) -> Option<(String, Hsla, &'static str)> {
    if merge_conflicts(pull) {
        return Some((
            tr!("git_panel.merge_conflicts"),
            theme.error,
            "icons/circle-x.svg",
        ));
    }
    Some(match pull.merge_state_status.as_deref().unwrap_or("") {
        "CLEAN" => (
            tr!("git_panel.merge_ready"),
            theme.success,
            "icons/circle-check.svg",
        ),
        "BEHIND" => (
            tr!("git_panel.merge_behind"),
            theme.warning,
            "icons/arrow-down.svg",
        ),
        "BLOCKED" => (
            tr!("git_panel.merge_blocked"),
            theme.warning,
            "icons/lock.svg",
        ),
        "UNSTABLE" => (
            tr!("git_panel.merge_unstable"),
            theme.warning,
            "icons/info.svg",
        ),
        _ => return None,
    })
}

/// Merge readiness from the fields already present on the list response.
/// This stays visible even when the optional detail/timeline request fails.
fn merge_state_summary(pull: &gh::GhPull, theme: Theme) -> Option<AnyElement> {
    let (label, color, glyph) = merge_state_parts(pull, theme)?;
    Some(
        div()
            .debug_selector(|| "github-merge-state".into())
            .h(px(20.))
            .flex_none()
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base04.px(&theme))
            .text_size(TextSize::XSmall.px(&theme))
            .font_weight(FontWeight::MEDIUM)
            .text_color(color)
            .child(icon(glyph, IconSize::Indicator.px(&theme), color))
            .child(label)
            .into_any_element(),
    )
}

/// A pull request row's status line: its checks, then its review decision,
/// each a coloured dot with its words.
fn pull_row_statuses(pull: &gh::GhPull, theme: Theme) -> Vec<(String, Hsla)> {
    let mut statuses = Vec::new();
    if let Some(bucket) = pull.checks_summary() {
        let (label, color, _) = check_status_parts(bucket, theme);
        statuses.push((label, color));
    }
    let review = match pull.review_decision.as_deref() {
        Some("APPROVED") => Some((tr!("git_panel.review_approved"), theme.success)),
        Some("CHANGES_REQUESTED") => Some((tr!("git_panel.review_changes"), theme.error)),
        Some("REVIEW_REQUIRED") => Some((tr!("git_panel.review_required"), theme.warning)),
        _ => None,
    };
    statuses.extend(review);
    statuses
}

/// The words, semantic colour and glyph for the PR's review decision, or
/// `None` when GitHub has none.
pub(crate) fn review_parts(
    pull: &gh::GhPull,
    theme: Theme,
) -> Option<(String, Hsla, &'static str)> {
    let decision = pull.review_decision.as_deref()?;
    Some(match decision {
        "APPROVED" => (
            tr!("git_panel.review_approved"),
            theme.success,
            "icons/circle-check.svg",
        ),
        "CHANGES_REQUESTED" => (
            tr!("git_panel.review_changes"),
            theme.error,
            "icons/circle-x.svg",
        ),
        "REVIEW_REQUIRED" => (
            tr!("git_panel.review_required"),
            theme.warning,
            "icons/eye.svg",
        ),
        _ => return None,
    })
}

/// A chip for the PR's review decision, or `None` when GitHub has none.
fn review_chip(pull: &gh::GhPull, theme: Theme) -> Option<AnyElement> {
    let (label, color, glyph) = review_parts(pull, theme)?;
    Some(state_chip(&label, color, Some(glyph), theme))
}

/// One submitted review: author header with a state chip and optional body.
///
/// `doc_ix` identifies the review's Markdown among the documents on the page
/// (see [`crate::transcript_view::render_github_document`]).
fn review_card(
    review: &gh::GhReview,
    doc_ix: usize,
    folds: &crate::transcript_view::ExpandedBlocks,
    theme: Theme,
) -> AnyElement {
    let author = review
        .author
        .as_ref()
        .map(|user| user.login.clone())
        .unwrap_or_default();
    let (label, color, glyph) = match review.state.as_str() {
        "APPROVED" => (
            tr!("git_panel.review_approved"),
            theme.success,
            "icons/circle-check.svg",
        ),
        "CHANGES_REQUESTED" => (
            tr!("git_panel.review_changes"),
            theme.error,
            "icons/circle-x.svg",
        ),
        _ => (
            tr!("git_panel.review_commented"),
            theme.text_muted,
            "icons/chat.svg",
        ),
    };
    let has_body = !review.body.trim().is_empty();
    div()
        .debug_selector(|| "github-review".into())
        .w_full()
        .min_w_0()
        .pt(DynamicSpacing::Base16.px(&theme))
        .border_t_1()
        .border_color(theme.hairline_subtle())
        .flex()
        .flex_col()
        .gap(DynamicSpacing::Base08.px(&theme))
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(DynamicSpacing::Base06.px(&theme))
                .child(author_avatar(&author, "", theme))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(TextSize::Small.px(&theme))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_primary)
                        .child(author),
                )
                .child(state_chip(&label, color, Some(glyph), theme))
                .child(
                    div()
                        .text_size(TextSize::Small.px(&theme))
                        .text_color(theme.text_muted)
                        .child(gh::relative_time(&review.submitted_at)),
                ),
        )
        .when(has_body, |card| {
            card.child(div().w_full().min_w_0().child(
                crate::transcript_view::render_github_document(
                    &review.body,
                    doc_ix,
                    PULL_DOCS,
                    folds,
                    theme,
                ),
            ))
        })
        .into_any_element()
}

/// A small uppercase section header inside a bordered card.
/// The `for me` options' labels, icons and menu-row ids.
fn mine_label(mine: gh::Mine) -> String {
    match mine {
        gh::Mine::Everyone => tr!("git_panel.mine_everyone"),
        gh::Mine::ReviewRequested => tr!("git_panel.mine_review_requested"),
        gh::Mine::Assigned => tr!("git_panel.mine_assigned"),
        gh::Mine::Created => tr!("git_panel.mine_created"),
        gh::Mine::Mentioned => tr!("git_panel.mine_mentioned"),
    }
}

fn mine_icon(mine: gh::Mine) -> &'static str {
    match mine {
        gh::Mine::Everyone => "icons/github.svg",
        gh::Mine::ReviewRequested => "icons/eye.svg",
        gh::Mine::Assigned => "icons/at-sign.svg",
        gh::Mine::Created => "icons/pencil.svg",
        gh::Mine::Mentioned => "icons/chat.svg",
    }
}

fn mine_row_id(menu: GithubMenu, mine: gh::Mine) -> &'static str {
    let pull = menu == GithubMenu::PullMine;
    match (pull, mine) {
        (true, gh::Mine::Everyone) => "git-pr-mine-everyone",
        (true, gh::Mine::ReviewRequested) => "git-pr-mine-review",
        (true, gh::Mine::Assigned) => "git-pr-mine-assigned",
        (true, gh::Mine::Created) => "git-pr-mine-created",
        (true, gh::Mine::Mentioned) => "git-pr-mine-mentioned",
        (false, gh::Mine::Everyone) => "git-issue-mine-everyone",
        (false, gh::Mine::ReviewRequested) => "git-issue-mine-review",
        (false, gh::Mine::Assigned) => "git-issue-mine-assigned",
        (false, gh::Mine::Created) => "git-issue-mine-created",
        (false, gh::Mine::Mentioned) => "git-issue-mine-mentioned",
    }
}

/// The pull request's requested reviewers and assignees, as one muted line.
fn pull_people_line(pull: &gh::GhPull, theme: Theme) -> Option<AnyElement> {
    let reviewers: Vec<String> = pull
        .review_requests
        .iter()
        .map(gh::GhReviewRequest::label)
        .filter(|label| !label.is_empty())
        .map(|label| format!("@{label}"))
        .collect();
    let assignees: Vec<String> = pull
        .assignees
        .iter()
        .map(|user| format!("@{}", user.login))
        .collect();
    let mut parts = Vec::new();
    if !reviewers.is_empty() {
        parts.push(tr!(
            "git_panel.people_reviewers",
            names = reviewers.join(", ")
        ));
    }
    if !assignees.is_empty() {
        parts.push(tr!(
            "git_panel.people_assignees",
            names = assignees.join(", ")
        ));
    }
    if parts.is_empty() {
        return None;
    }
    Some(
        div()
            .w_full()
            .min_w_0()
            .text_size(TextSize::Small.px(&theme))
            .text_color(theme.text_muted)
            .child(parts.join(" · "))
            .into_any_element(),
    )
}

/// The first `max` bytes of `text`, on a character boundary, with a note
/// when something was cut.
fn clip(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{}\n\n[… cut: {} more bytes]",
        &text[..end],
        text.len() - end
    )
}

const ISSUE_BODY_BYTES: usize = 8 * 1024;
const THREAD_BODY_BYTES: usize = 2 * 1024;
const MAX_THREADS: usize = 30;

/// The prompt that hands an issue to the agent. Agent prompts stay English;
/// `branch` is set when **Work on issue** made a linked branch for it.
fn issue_prompt(issue: &gh::GhIssue, branch: Option<&str>) -> String {
    let mut prompt = format!(
        "Work on GitHub issue #{}: {}\n{}\n",
        issue.number, issue.title, issue.url
    );
    if let Some(branch) = branch {
        prompt.push_str(&format!(
            "\nYou are on branch `{branch}`, created for this issue and linked to it on GitHub.\n"
        ));
    }
    let body = issue.body.trim();
    if !body.is_empty() {
        prompt.push_str(&format!("\n## Issue\n\n{}\n", clip(body, ISSUE_BODY_BYTES)));
    }
    prompt.push_str(
        "\nImplement it with a focused change, and run the relevant tests. Ask if the issue is unclear.",
    );
    prompt
}

fn summarize_pull_prompt(pull: &gh::GhPull) -> String {
    format!(
        "Summarize pull request #{} ({}) for a reviewer: {}\n\n\
         Read it with `gh pr view {}` and `gh pr diff {}`. Say what it changes and why, \
         how the change is put together, and anything risky or worth a closer look. \
         Do not change any files.",
        pull.number, pull.title, pull.url, pull.number, pull.number
    )
}

fn address_comments_prompt(url: &str, branch: &str, threads: &[gh::ReviewThread]) -> String {
    let mut prompt = format!(
        "Address the unresolved review comments on pull request {url} \
         (branch `{branch}`, which is checked out here). For each, make the change \
         or explain briefly why not.\n"
    );
    for (ix, thread) in threads.iter().take(MAX_THREADS).enumerate() {
        let place = match thread.line {
            Some(line) => format!("{}:{line}", thread.path),
            None => thread.path.clone(),
        };
        prompt.push_str(&format!("\n## {}. {place}\n", ix + 1));
        for (author, body) in &thread.comments {
            prompt.push_str(&format!(
                "\n@{author}: {}\n",
                clip(body.trim(), THREAD_BODY_BYTES)
            ));
        }
    }
    if threads.len() > MAX_THREADS {
        prompt.push_str(&format!(
            "\n{} more unresolved threads are on GitHub.",
            threads.len() - MAX_THREADS
        ));
    }
    prompt
}

/// The glyph and colour that say a pull request's state on the branch chip.
fn pull_state_mark(pull: &gh::GhPull, theme: Theme) -> (&'static str, Hsla) {
    if pull.is_merged() {
        ("icons/git-merge.svg", theme.accent_text)
    } else if !pull.is_open() {
        ("icons/circle-x.svg", theme.error)
    } else if pull.is_draft {
        ("icons/git-pull-request.svg", theme.text_muted)
    } else {
        ("icons/git-pull-request.svg", theme.success)
    }
}

/// The review decision in words, for tooltips.
fn review_decision_label(decision: Option<&str>) -> Option<String> {
    match decision? {
        "APPROVED" => Some(tr!("git_panel.review_approved")),
        "CHANGES_REQUESTED" => Some(tr!("git_panel.review_changes")),
        "REVIEW_REQUIRED" => Some(tr!("git_panel.review_required")),
        _ => None,
    }
}

/// The repository summary's tooltip: the description, then visibility,
/// language, forks and default branch on one line.
fn repo_summary_tip(repo: &gh::GhRepo) -> String {
    let mut facts = vec![if repo.is_private() {
        tr!("git_panel.repo_private")
    } else {
        tr!("git_panel.repo_public")
    }];
    if let Some(language) = repo.language.as_ref().filter(|l| !l.name.is_empty()) {
        facts.push(language.name.clone());
    }
    facts.push(tr!("git_panel.repo_forks", count = repo.forks));
    if let Some(branch) = repo.default_branch.as_ref().filter(|b| !b.name.is_empty()) {
        facts.push(tr!(
            "git_panel.repo_default_branch",
            name = branch.name.clone()
        ));
    }
    let line = facts.join(" · ");
    match repo
        .description
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
    {
        Some(description) => format!("{description}\n{line}"),
        None => line,
    }
}

/// The failed checks that are GitHub Actions jobs: `(name, run, job)`.
fn failed_actions(pull: &gh::GhPull) -> Vec<(String, u64, Option<u64>)> {
    pull.checks
        .iter()
        .filter(|check| check.bucket_kind() == gh::CheckBucket::Failed)
        .filter_map(|check| {
            gh::actions_ids(check.link()).map(|(run, job)| (check.label().to_string(), run, job))
        })
        .collect()
}

/// The prompt that asks the agent to fix a pull request's failing checks.
/// Agent prompts stay in English (they go to the model, like "Fix this
/// issue"); `logs` are `(check, failed-step log tail)`, `others` the failed
/// checks that are not Actions jobs and have no log to read.
fn fix_checks_prompt(
    url: &str,
    branch: &str,
    logs: &[(String, String)],
    others: &[String],
) -> String {
    let mut prompt = format!(
        "Fix the failing CI checks on pull request {url} (branch `{branch}`, which is checked out here).\n\n\
         Read each failure, find the cause in the code, fix it, and run the relevant check locally when you can."
    );
    for (name, log) in logs {
        prompt.push_str(&format!(
            "\n\n## Failed check: {name}\n\nEnd of the failed steps' log:\n\n```\n{}\n```",
            log.trim_end()
        ));
    }
    if !others.is_empty() {
        prompt.push_str(&format!(
            "\n\nAlso failing, with no log available here: {}.",
            others.join(", ")
        ));
    }
    prompt
}

/// A quiet heading inside a Git card: a day in a list, a table's column, a
/// facet. Sentence case; the uppercase register is the working tree's, whose
/// Staged and Changes groups are the page's own structure.
fn group_label(label: impl Into<gpui::SharedString>, theme: &Theme) -> gpui::Div {
    div()
        .min_w_0()
        .truncate()
        .text_size(TextSize::Small.px(theme))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.text_muted)
        .child(label.into())
}

/// The title over a list of changed files.
fn files_title(label: impl Into<gpui::SharedString>, theme: Theme) -> gpui::Div {
    group_label(label, &theme)
        .flex_1()
        .text_size(TextSize::Default.px(&theme))
        .text_color(theme.text_primary)
}

fn list_section_label(theme: Theme, label: &str) -> AnyElement {
    crate::ui::style::text::section_label(label, &theme)
        .px(DynamicSpacing::Base12.px(&theme))
        .py(DynamicSpacing::Base06.px(&theme))
        .border_b_1()
        .border_color(theme.hairline())
        .into_any_element()
}

// ── Commit card pieces ─────────────────────────────────────────────────────

/// Checks listed by name under the tally; the rest are counted.
const MAX_CHECK_ROWS: usize = 8;

/// The commit card's label column: wide enough for "Committer" in the
/// shipped locales; a longer label truncates rather than pushing values.
const DETAIL_LABEL_W: f32 = 92.;

/// One labeled line of the commit card. An empty label continues the row
/// above (a second pull request, a listed check) at the same indent.
fn detail_fact(label: &str, value: impl IntoElement, theme: Theme) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base12.px(&theme))
        .min_h(px(24.))
        .text_size(TextSize::Small.px(&theme))
        .child(
            div()
                .flex_none()
                .w(px(DETAIL_LABEL_W))
                .truncate()
                .text_color(theme.text_muted)
                .child(label.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .text_color(theme.text_secondary)
                .child(value),
        )
        .into_any_element()
}

/// The hairline between the commit card's sections.
fn detail_rule(theme: Theme) -> AnyElement {
    div()
        .h(px(1.))
        .w_full()
        .bg(theme.hairline())
        .into_any_element()
}

/// `avatar  Name · 3 days ago`, with the exact local time on hover.
fn person_line(name: &str, email: &str, iso: &str, theme: Theme) -> AnyElement {
    div()
        .min_w_0()
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base06.px(&theme))
        .child(author_avatar(name, email, theme))
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_secondary)
                .child(name.to_string()),
        )
        .child(
            div()
                .id(gpui::SharedString::from(format!(
                    "git-detail-when-{name}-{iso}"
                )))
                .min_w_0()
                .truncate()
                .text_color(theme.text_muted)
                .tip(absolute_time(iso))
                .child(gh::relative_time(iso)),
        )
        .into_any_element()
}

/// An ISO-8601 timestamp in the viewer's local time, `Nov 19, 2026 14:05`;
/// anything unparseable is shown as given.
fn absolute_time(iso: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(iso)
        .map(|when| {
            absolute_time_local(&when.with_timezone(&chrono::Local))
        })
        .unwrap_or_else(|_| iso.to_string())
}

/// A commit timestamp in the same local absolute format, for a History row
/// whose full detail has not loaded yet.
fn absolute_time_unix(timestamp: i64) -> Option<String> {
    if timestamp <= 0 {
        return None;
    }
    let when = chrono::DateTime::from_timestamp(timestamp, 0)?.with_timezone(&chrono::Local);
    Some(absolute_time_local(&when))
}

fn absolute_time_local(when: &chrono::DateTime<chrono::Local>) -> String {
    format!("{} {}", when.format("%b %-d, %Y"), crate::clock::time(when))
}

/// The label, colour and glyph of a commit's pull request, matching the
/// Pull requests tab.
fn commit_pull_state(pull: &gh::CommitPull, theme: Theme) -> (String, Hsla, &'static str) {
    if pull.is_merged() {
        (
            tr!("git_panel.pr_merged"),
            theme.accent_text,
            "icons/git-merge.svg",
        )
    } else if pull.is_open() && pull.is_draft {
        (
            tr!("git_panel.pr_draft"),
            theme.text_muted,
            "icons/git-pull-request.svg",
        )
    } else if pull.is_open() {
        (
            tr!("git_panel.issue_open"),
            theme.success,
            "icons/git-pull-request.svg",
        )
    } else {
        (
            tr!("git_panel.issue_closed"),
            theme.error,
            "icons/circle-x.svg",
        )
    }
}

/// How many checks landed in each bucket. Unknown results count as running:
/// GitHub has not reported a conclusion yet.
#[derive(Debug, Default, PartialEq, Eq)]
struct CheckTally {
    passed: usize,
    failed: usize,
    pending: usize,
    skipped: usize,
}

fn check_tally(checks: &[gh::GhCheck]) -> CheckTally {
    let mut tally = CheckTally::default();
    for check in checks {
        match check.bucket_kind() {
            gh::CheckBucket::Passed => tally.passed += 1,
            gh::CheckBucket::Failed => tally.failed += 1,
            gh::CheckBucket::Skipped => tally.skipped += 1,
            gh::CheckBucket::Pending | gh::CheckBucket::Unknown => tally.pending += 1,
        }
    }
    tally
}

// ── Graph tab drawing ──────────────────────────────────────────────────────

/// Horizontal pitch of one lane, padding around the gutter, and the fixed
/// height that keeps every row's lanes aligned.
const LANE_WIDTH: f32 = 14.;
const LANE_PADDING: f32 = 8.;
const GRAPH_STROKE: f32 = 2.;
const GRAPH_NODE_RADIUS: f32 = 4.5;
const GRAPH_ROW_HEIGHT: f32 = 38.;

/// The commit fields a list row shows. History's [`git::CommitEntry`] and
/// Graph's [`git::GraphCommit`] carry the same display data (plus their own
/// extras); one trait lets the shared row builder serve both lists.
trait RowCommit {
    fn short(&self) -> &str;
    fn subject(&self) -> &str;
    fn author(&self) -> &str;
    fn author_email(&self) -> &str;
    fn relative(&self) -> &str;
    fn refs(&self) -> &[git::RefLabel];
}

impl RowCommit for git::CommitEntry {
    fn short(&self) -> &str {
        &self.short
    }
    fn subject(&self) -> &str {
        &self.subject
    }
    fn author(&self) -> &str {
        &self.author
    }
    fn author_email(&self) -> &str {
        &self.author_email
    }
    fn relative(&self) -> &str {
        &self.relative
    }
    fn refs(&self) -> &[git::RefLabel] {
        &self.refs
    }
}

impl RowCommit for git::GraphCommit {
    fn short(&self) -> &str {
        &self.short
    }
    fn subject(&self) -> &str {
        &self.subject
    }
    fn author(&self) -> &str {
        &self.author
    }
    fn author_email(&self) -> &str {
        &self.author_email
    }
    fn relative(&self) -> &str {
        &self.relative
    }
    fn refs(&self) -> &[git::RefLabel] {
        &self.refs
    }
}

/// The shared body of a commit row: the refs + subject line, the author meta
/// line, and the trailing short hash, forge link, and expand caret. History
/// and Graph wrap this with their own leading element (marker disc or lane
/// gutter) and content padding, so one builder keeps the two lists identical
/// where they show the same data. `id_prefix` namespaces the row and hover ids.
#[allow(clippy::too_many_arguments)]
fn commit_row_core(
    id_prefix: &str,
    commit: &impl RowCommit,
    leading: AnyElement,
    url: Option<&str>,
    selected: bool,
    cursor: bool,
    content_padding: Pixels,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_author: Option<impl Fn(String, &mut Window, &mut gpui::App) + 'static>,
) -> AnyElement {
    let row_name = format!("{}-{}", id_prefix, commit.short());

    // Line 1: ref badges, then the subject as the row's primary line.
    let subject_line = div()
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base06.px(&theme))
        .min_w_0()
        .children(
            commit
                .refs()
                .iter()
                .map(|label| ref_badge(&label.name, label.kind, theme)),
        )
        .child(
            div()
                .min_w_0()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(TextSize::Default.px(&theme))
                .text_color(theme.text_primary)
                .child(commit.subject().to_string()),
        );

    // Line 2: avatar, author, dot, relative time — at metadata size. In
    // History the author filters the list to their commits.
    let author_name = commit.author().to_string();
    let author_cell = match on_author {
        Some(on_author) => {
            let clicked = author_name.clone();
            div()
                .id(gpui::ElementId::Name(
                    format!("{}-author-{}", id_prefix, commit.short()).into(),
                ))
                .cursor_pointer()
                .lift(&theme, Lift::ink_accent(&theme))
                .on_click(move |_, window, cx: &mut gpui::App| {
                    cx.stop_propagation();
                    on_author(clicked.clone(), window, cx);
                })
                .child(author_name)
                .into_any_element()
        }
        None => div().child(author_name).into_any_element(),
    };
    let meta = div()
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base06.px(&theme))
        .text_size(TextSize::Small.px(&theme))
        .child(author_avatar(commit.author(), commit.author_email(), theme))
        .child(author_cell)
        .child(
            div()
                .size(px(3.))
                .rounded_full()
                .bg(theme.text_muted.opacity(0.7)),
        )
        .child(
            div()
                .text_color(theme.text_muted)
                .child(commit.relative().to_string()),
        );

    // Trailing: the short hash, the forge link (revealed on row hover — its
    // tooltip and stop-propagation keep it a separate affordance), the caret.
    let mut trailing = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base04.px(&theme))
        .child(
            div()
                .font_family(theme::code_font_family())
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_muted)
                .child(commit.short().to_string()),
        );
    if let Some(url) = url.map(str::to_string) {
        trailing = trailing.child(
            follow_group(div(), "git-row", Follow::Reveal)
                .flex_none()
                .child(row_button(
                    format!("{}-open", id_prefix),
                    "icons/arrow-up-right.svg",
                    "git_panel.open_on_github",
                    theme,
                    move |_, _, cx| cx.open_url(&url),
                )),
        );
    }
    trailing = trailing.child(icon(
        if selected {
            "icons/arrow-down.svg"
        } else {
            "icons/arrow-right.svg"
        },
        IconSize::XSmall.px(&theme),
        theme.text_muted,
    ));

    // The open row is the header of its commit card (`commit_card`): the
    // card supplies the margin, fill and outline, so the row keeps only its
    // top corners and the keyboard cursor / hover wash.
    let element = div()
        .id(gpui::ElementId::Name(row_name.clone().into()))
        .group("git-row")
        .when(!selected, |row| {
            row.mx(DynamicSpacing::Base12.px(&theme))
                .rounded(Radius::Medium.px(&theme))
        })
        .when(selected, |row| row.rounded_t(panel::RADIUS.px(&theme)))
        .px(DynamicSpacing::Base08.px(&theme))
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base08.px(&theme))
        .on_click(listener)
        .child(leading)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(DynamicSpacing::Base03.px(&theme))
                .pt(content_padding)
                .pb(content_padding)
                .child(subject_line)
                .child(meta),
        )
        .child(trailing);
    list_row(element, row_name, RowState::of(false, cursor), &theme)
}

/// An open commit: its row and its details as one card. The 1px outline sits
/// inside the rows' usual margin, so the row's content (and the Graph's lanes)
/// stays on the same x as the closed rows above and below it.
fn commit_card(row: AnyElement, details: AnyElement, theme: Theme) -> AnyElement {
    div()
        .debug_selector(|| "git-commit-card".into())
        .mx(DynamicSpacing::Base12.px(&theme) - px(1.))
        .my(DynamicSpacing::Base04.px(&theme))
        .rounded(panel::RADIUS.px(&theme))
        .border_1()
        .border_color(theme.hairline())
        .bg(theme.page_fill(theme.surface_elevated))
        .flex()
        .flex_col()
        .child(row)
        .child(details)
        .into_any_element()
}

/// The lane gutter for a graph `lanes` wide. Every row takes the widest
/// row's gutter so subjects line up in the Commit column.
fn graph_gutter_width(lanes: usize) -> f32 {
    (LANE_PADDING * 2. + LANE_WIDTH * lanes.max(1) as f32).max(108.)
}

/// Graph's fixed table columns, right of the commit column.
const GRAPH_AUTHOR_W: f32 = 170.;
const GRAPH_DATE_W: f32 = 120.;
const GRAPH_HASH_W: f32 = 84.;

/// The Graph table's column labels, inset like the rows so each label sits
/// over its column.
fn graph_table_header(lanes: usize, theme: Theme) -> AnyElement {
    let label = |text: String, width: Option<f32>, right: bool| {
        let cell = div()
            .flex()
            .when(right, |cell| cell.justify_end())
            .child(group_label(text, &theme));
        match width {
            Some(width) => cell.w(px(width)).flex_none(),
            None => cell.flex_1().min_w_0(),
        }
    };
    div()
        .debug_selector(|| "git-graph-header".into())
        .flex_none()
        .h(px(36.))
        .mx(DynamicSpacing::Base12.px(&theme))
        .pl(px(graph_gutter_width(lanes) + 12.))
        .pr(DynamicSpacing::Base12.px(&theme))
        .flex()
        .items_center()
        .gap_0()
        .border_b_1()
        .border_color(theme.hairline_subtle())
        .child(label(tr!("git_panel.detail_commit"), None, false))
        .child(label(tr!("git_panel.detail_author"), Some(GRAPH_AUTHOR_W), false))
        .child(
            label(tr!("git_panel.column_date"), Some(GRAPH_DATE_W), false)
                .debug_selector(|| "git-graph-head-date".into()),
        )
        .child(label(tr!("git_panel.column_hash"), Some(GRAPH_HASH_W), true))
        .into_any_element()
}

/// One row of the Graph table: the lane drawing, the refs and subject, then
/// the author, age and short hash in their columns. The gutter's fixed height
/// defines the row's height and rows carry no vertical padding or separator,
/// so lanes meet cleanly from one row to the next.
fn graph_row(
    row: &git::GraphRow,
    lanes: usize,
    selected: bool,
    cursor: bool,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let commit = &row.commit;
    let row_name = format!("git-graph-{}", commit.short);
    let cell = |width: f32| {
        div()
            .w(px(width))
            .flex_none()
            .truncate()
            .text_size(TextSize::Small.px(&theme))
            .text_color(theme.text_muted)
    };
    let element = div()
        .id(gpui::ElementId::Name(row_name.clone().into()))
        // The open row heads its commit card, which supplies the inset.
        .when(!selected, |row| {
            row.mx(DynamicSpacing::Base12.px(&theme))
                .rounded(Radius::Medium.px(&theme))
        })
        .when(selected, |row| row.rounded_t(panel::RADIUS.px(&theme)))
        .pr(DynamicSpacing::Base12.px(&theme))
        .flex()
        .items_center()
        .gap_0()
        .on_click(listener)
        .child(graph_gutter(row, lanes, theme))
        .child(div().w(px(12.)).flex_none())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base06.px(&theme))
                .overflow_hidden()
                .children(
                    commit
                        .refs
                        .iter()
                        .map(|label| ref_badge(&label.name, label.kind, theme)),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_color(theme.text_primary)
                        .when(selected, |subject| subject.font_weight(FontWeight::MEDIUM))
                        .text_size(theme.ui_px(13.))
                        .child(commit.subject.clone()),
                ),
        )
        .child(cell(GRAPH_AUTHOR_W).child(commit.author.clone()))
        .child(
            cell(GRAPH_DATE_W)
                .debug_selector({
                    let selector = format!("git-graph-date-{}", commit.short);
                    move || selector
                })
                .child(commit.relative.clone()),
        )
        .child(
            cell(GRAPH_HASH_W)
                .font_family(theme::code_font_family())
                .text_align(gpui::TextAlign::Right)
                .child(commit.short.clone()),
        );
    let head = commit
        .refs
        .iter()
        .any(|label| label.kind == git::RefKind::Head);
    list_row(
        element,
        row_name,
        RowState::of(head && !selected, cursor),
        &theme,
    )
}

/// The lane drawing for one row: a canvas sized to the row's widest lane, with
/// a fixed height so lines meet cleanly across rows.
fn graph_gutter(row: &git::GraphRow, lanes: usize, theme: Theme) -> AnyElement {
    let width = graph_gutter_width(lanes);
    let row = row.clone();
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| paint_graph(window, bounds, &row, theme),
    )
    .flex_none()
    .w(px(width))
    .h(px(GRAPH_ROW_HEIGHT))
    .into_any_element()
}

/// Draw one row's lanes: pass-through verticals, the node's incoming edge, the
/// node-to-parent edges, and the node disc itself.
fn paint_graph(window: &mut Window, bounds: Bounds<Pixels>, row: &git::GraphRow, theme: Theme) {
    let stroke = px(GRAPH_STROKE);
    let lane_x = |lane: usize| -> Pixels {
        bounds.origin.x + px(LANE_PADDING + LANE_WIDTH * lane as f32 + LANE_WIDTH / 2.)
    };
    let top = bounds.origin.y;
    let mid = bounds.origin.y + bounds.size.height / 2.;
    let bottom = bounds.origin.y + bounds.size.height;
    let node_x = lane_x(row.node_lane);

    for &lane in &row.verticals {
        let x = lane_x(lane);
        if let Ok(path) = graph_line(point(x, top), point(x, bottom), stroke) {
            window.paint_path(path, Background::from(lane_color(lane, theme).to_rgb()));
        }
    }
    if row.node_has_incoming {
        if let Ok(path) = graph_line(point(node_x, top), point(node_x, mid), stroke) {
            window.paint_path(
                path,
                Background::from(lane_color(row.node_lane, theme).to_rgb()),
            );
        }
    }
    for &lane in &row.parents {
        if let Ok(path) = graph_line(point(node_x, mid), point(lane_x(lane), bottom), stroke) {
            window.paint_path(path, Background::from(lane_color(lane, theme).to_rgb()));
        }
    }

    let center = point(node_x, mid);
    let origin = point(
        center.x - px(GRAPH_NODE_RADIUS),
        center.y - px(GRAPH_NODE_RADIUS),
    );
    let size = size(px(GRAPH_NODE_RADIUS * 2.), px(GRAPH_NODE_RADIUS * 2.));
    window.paint_quad(
        fill(
            Bounds::new(origin, size),
            Background::from(lane_color(row.node_lane, theme).to_rgb()),
        )
        .corner_radii(px(GRAPH_NODE_RADIUS)),
    );
}

/// A stroked line between two points, or an error when the geometry is invalid.
fn graph_line(
    from: gpui::Point<Pixels>,
    to: gpui::Point<Pixels>,
    stroke: Pixels,
) -> anyhow::Result<gpui::Path> {
    let mut builder = PathBuilder::stroke(stroke);
    builder.move_to(from);
    builder.line_to(to);
    builder.build()
}

/// A stable color per lane column, so a branch keeps its hue down the graph.
fn lane_color(lane: usize, theme: Theme) -> Hsla {
    const HUES: [f32; 8] = [202., 274., 158., 44., 330., 14., 96., 236.];
    let (saturation, lightness) = match theme.mode {
        ThemeMode::Dark => (0.60, 0.62),
        ThemeMode::Light => (0.60, 0.46),
    };
    hsla(HUES[lane % HUES.len()] / 360., saturation, lightness, 1.)
}

/// One row in the History list: an author monogram, the subject with its ref
/// badges, an author · relative-time meta line, and the short hash with an
/// external-link mark when the commit can be opened on the remote.
/// One row in the History list: the leading marker, then the shared commit
/// body — refs and subject over an author · relative-time meta line — with
/// the short hash and a forge link that reveals on hover.
fn commit_row(
    commit: &CommitEntry,
    url: Option<&str>,
    selected: bool,
    cursor: bool,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
    on_author: impl Fn(String, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    commit_row_core(
        "git-commit",
        commit,
        history_marker(theme),
        url,
        selected,
        cursor,
        DynamicSpacing::Base06.px(&theme),
        theme,
        listener,
        Some(on_author),
    )
}

/// Diameter of a row's leading git marker. The separator inset below is
/// derived from it so the two stay aligned.
const HISTORY_LEADING: f32 = 26.;

/// Diameter of the small author avatar in the meta line.
const AUTHOR_AVATAR: f32 = 14.;

/// The far-left marker for a commit row: a git-commit glyph, not a person —
/// identity lives in the small avatar beside the author name.
fn history_marker(theme: Theme) -> AnyElement {
    div()
        .flex_none()
        .size(px(HISTORY_LEADING))
        .rounded_full()
        .bg(theme.control_face(theme.surface_elevated))
        .border_1()
        .border_color(theme.hairline())
        .flex()
        .items_center()
        .justify_center()
        .child(icon(
            "icons/git-commit.svg",
            IconSize::Medium.px(&theme),
            theme.text_muted,
        ))
        .into_any_element()
}

/// A small round avatar shown before the author name: the real GitHub photo
/// when the author's noreply email or name identifies a handle, with the
/// monogram as its fallback (while loading, for accounts with no photo, or for
/// real names that aren't handles). Never leaves a blank slot.
fn author_avatar(name: &str, email: &str, theme: Theme) -> AnyElement {
    avatar_image(github_avatar_url(name, email), name, email, theme)
}

/// A small round avatar from an explicit URL (a GitHub event carries the exact
/// one), falling back to the monogram. `name`/`email` seed the fallback.
fn avatar_image(url: Option<String>, name: &str, email: &str, theme: Theme) -> AnyElement {
    crate::ui::avatar::Avatar::new(name.to_string(), email.to_string())
        .photo(url)
        .diameter(AUTHOR_AVATAR)
        .render(&theme)
}

/// The GitHub avatar URL for a commit author. A user-supplied email→login
/// override wins first (see [`avatar_login_overrides`]); then the login encoded
/// in a GitHub noreply email (`123+login@users.noreply.github.com`) is
/// authoritative over the display name; only when neither is available does a
/// name that already looks like a handle get used. This keeps display names
/// ("Ada Lovelace") from 404-ing and avoids showing the photo of an unrelated
/// account whose handle happens to equal the display name.
///
/// Resolves against GitHub's public profile image endpoint,
/// `https://github.com/<login>.png`, rather than the CDN host directly: it is
/// the documented, stable form and redirects to the same avatar, so every git
/// page (Changes, Commit, Issues, pull requests) shows a live photo.
fn github_avatar_url(name: &str, email: &str) -> Option<String> {
    let handle = resolve_github_login(name, email, avatar_login_overrides())?;
    Some(format!("https://github.com/{handle}.png?size=48"))
}

/// Resolve the GitHub login for an author, consulting the override map first.
/// Split from [`github_avatar_url`] so the map lookup is testable without
/// touching the user's home directory.
fn resolve_github_login(
    name: &str,
    email: &str,
    overrides: &HashMap<String, String>,
) -> Option<String> {
    if let Some(login) = overrides.get(&email.trim().to_ascii_lowercase()) {
        return Some(login.clone());
    }
    github_handle_from_email(email)
        .or_else(|| is_github_handle(name).then(|| name.trim().to_string()))
}

/// Email→login overrides from `~/.orbit-pi/git-avatars.json`, a flat
/// `{ "you@example.com": "github-login" }` map. Commits authored with a
/// personal (non-noreply) address carry no login, so this lets their rows show
/// the real photo instead of the monogram. Read once; a missing or malformed
/// file is simply ignored, and invalid login shapes are dropped.
fn avatar_login_overrides() -> &'static HashMap<String, String> {
    static OVERRIDES: OnceLock<HashMap<String, String>> = OnceLock::new();
    OVERRIDES.get_or_init(|| {
        let Some(home) = crate::platform::home_dir_opt() else {
            return HashMap::new();
        };
        let Ok(raw) = std::fs::read_to_string(home.join(".orbit-pi").join("git-avatars.json"))
        else {
            return HashMap::new();
        };
        let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(&raw)
        else {
            return HashMap::new();
        };
        map.into_iter()
            .filter_map(|(email, login)| {
                let login = login.as_str()?;
                is_github_handle(login)
                    .then(|| (email.trim().to_ascii_lowercase(), login.to_string()))
            })
            .collect()
    })
}

/// The GitHub login from a noreply email, if the address is one. Modern
/// addresses are `12345+login@users.noreply.github.com`; legacy ones are plain
/// `login@users.noreply.github.com`.
fn github_handle_from_email(email: &str) -> Option<String> {
    let (local, domain) = email.trim().rsplit_once('@')?;
    if !domain.eq_ignore_ascii_case("users.noreply.github.com") {
        return None;
    }
    // The numeric segment before '+' is GitHub's account id, never the handle.
    let handle = local.rsplit_once('+').map_or(local, |(_, handle)| handle);
    is_github_handle(handle).then(|| handle.to_string())
}

/// Whether a string is shaped like a GitHub username (alphanumeric or single
/// hyphens).
fn is_github_handle(candidate: &str) -> bool {
    let handle = candidate.trim();
    !handle.is_empty()
        && handle.len() <= 39
        && !handle.starts_with('-')
        && !handle.ends_with('-')
        && !handle.contains("--")
        && handle
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// An icon-only action for the embedded review's file header. Stops
/// propagation so the header's collapse toggle never also fires.
fn review_action_icon(
    id: String,
    icon_path: &'static str,
    tip_key: &'static str,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let label = tr!(tip_key);
    IconButton::new(gpui::ElementId::Name(id.into()), icon_path)
        .tip(label)
        .on_click(&theme, move |event, window, cx| {
            cx.stop_propagation();
            listener(event, window, cx);
        })
        .into_any_element()
}

/// An icon-only bulk action on the embedded review's grouped strips — Stage
/// all / Unstage all / Revert all — wearing the same bare icon frame as the
/// strip's view toggles, with its label moved to the tooltip.
fn review_toolbar_button(
    id: impl Into<gpui::ElementId>,
    icon_path: &'static str,
    label: String,
    color: Hsla,
    theme: Theme,
    listener: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    IconButton::new(id, icon_path)
        .size(ButtonSize::Medium)
        .ink(color)
        .tip(label)
        .on_click(&theme, listener)
        .into_any_element()
}

/// The Changes-tab section heading: the shared group label with its count
/// set inline as quiet metadata (no count pill).
fn section_title(label: &str, count: usize, theme: Theme) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base08.px(&theme))
        .flex_none()
        .child(crate::ui::style::text::section_label(label, &theme).flex_none())
        .child(crate::ui::style::text::section_count(label, count, &theme))
        .into_any_element()
}

/// A status letter on a softly tinted tile: the letter is the signal, the
/// semantic color only washes it (paired, never color alone). Shared by the
/// working-tree rows, the commit-detail files, and a PR's changed files.
fn letter_tile(letter: char, color: Hsla, theme: Theme) -> AnyElement {
    div()
        .size(px(18.))
        .flex_none()
        .rounded(Radius::Small.px(&theme))
        .bg(color.opacity(0.12))
        .flex()
        .items_center()
        .justify_center()
        .text_size(TextSize::XSmall.px(&theme))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(color)
        .child(letter.to_string())
        .into_any_element()
}

/// A compact diffstat pair (`+N` / `−N`) in the semantic add/delete colors.
/// Right-aligned fixed slots keep the columns from jumping as counts change
/// width, and a zero side dims instead of vanishing — a zero is a real fact,
/// not missing data. Shared by the Changes headers and rows, the commit-detail
/// files, and the pull-request diffstats, so the same numbers always look
/// identical no matter which tab renders them.
fn delta_stats(additions: u64, deletions: u64, theme: Theme) -> AnyElement {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(DynamicSpacing::Base06.px(&theme))
        .text_size(TextSize::Small.px(&theme))
        .child(
            div()
                .min_w(px(26.))
                .text_align(gpui::TextAlign::Right)
                .text_color(if additions > 0 {
                    theme.success
                } else {
                    theme.text_muted
                })
                .child(crate::ui::text::number("delta-add", format!("+{additions}"))),
        )
        .child(
            div()
                .min_w(px(26.))
                .text_align(gpui::TextAlign::Right)
                .text_color(if deletions > 0 {
                    theme.error
                } else {
                    theme.text_muted
                })
                .child(crate::ui::text::number("delta-delete", format!("-{deletions}"))),
        )
        .into_any_element()
}

/// A hairline between History rows, inset to the row content the way a commit
/// list separates entries without boxing each one.
fn commit_separator(theme: Theme) -> AnyElement {
    // 12 (row margin) + 8 (row padding) + leading marker + 10 (row gap).
    div()
        .ml(px(12. + 8. + HISTORY_LEADING + 10.))
        .mr(DynamicSpacing::Base20.px(&theme))
        .h(px(1.))
        .bg(theme.hairline())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws only the Git page's commit bar, pinned to the window's foot.
    struct CommitBarProbe(Entity<GitPanel>);

    impl Render for CommitBarProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = *theme::get(cx);
            div()
                .size_full()
                .flex()
                .flex_col()
                .justify_end()
                .child(self.0.update(cx, |panel, cx| panel.commit_bar(theme, cx)))
        }
    }

    /// Draws the commit bar for one git state in a fresh window and returns
    /// the bounds of its status row and its commit box. gpui 0.2.2 keeps a
    /// window's debug bounds across frames, so each state gets its own window
    /// for an absence to mean anything.
    fn commit_bar_in(
        cx: &mut gpui::TestAppContext,
        setup: impl FnOnce(&mut GitPanel),
    ) -> (Option<Bounds<Pixels>>, Option<Bounds<Pixels>>, Pixels) {
        let cx = cx.add_empty_window();
        let panel = cx.update(|_, cx| {
            cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit));
            cx.new(GitPanel::new)
        });
        cx.update(|_, cx| panel.update(cx, |panel, _| setup(panel)));
        let probe = cx.update(|_, cx| cx.new(|_| CommitBarProbe(panel.clone())));
        cx.draw(
            gpui::point(px(0.), px(0.)),
            gpui::size(px(900.), px(400.)),
            |_, _| probe.clone().into_element(),
        );
        let row_h = cx.update(|_, cx| DynamicSpacing::Base48.px(theme::get(cx)));
        (
            cx.debug_bounds("git-sync-status"),
            cx.debug_bounds("git-commit-box"),
            row_h,
        )
    }

    #[gpui::test]
    fn stacked_bar_only_opens_the_editor_for_uncommitted_work(cx: &mut gpui::TestAppContext) {
        // Every clean-tree state — in sync, push, publish, pull, diverged — is
        // one status row as tall as the tab strip, with no message field.
        for ahead_behind in [Some((0, 0)), Some((2, 0)), None, Some((0, 3)), Some((2, 3))] {
            let (row, commit_box, row_h) = commit_bar_in(cx, |panel| {
                panel.ahead_behind = ahead_behind;
                panel.has_commits = true;
            });
            let row = row.unwrap_or_else(|| panic!("{ahead_behind:?}: no status row"));
            assert_eq!(row.size.height, row_h, "{ahead_behind:?}");
            assert!(
                commit_box.is_none(),
                "{ahead_behind:?}: a clean tree offers no commit message"
            );
        }

        // A working-tree change brings the composer-style commit box back.
        let (row, commit_box, _) = commit_bar_in(cx, |panel| {
            panel.has_commits = true;
            panel.unstaged = vec![git::StatusRow {
                path: "src/main.rs".into(),
                orig_path: None,
                index: ' ',
                worktree: 'M',
                staged_additions: 0,
                staged_deletions: 0,
                unstaged_additions: 3,
                unstaged_deletions: 1,
            }];
        });
        assert!(commit_box.is_some());
        assert!(row.is_none());
    }

    /// Draws only the Changes tab, as the Git page lays it out.
    struct ChangesTabProbe(Entity<GitPanel>);

    impl Render for ChangesTabProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = *theme::get(cx);
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(self.0.update(cx, |panel, cx| panel.changes_tab(theme, cx)))
        }
    }

    fn change(path: &str, index: char, worktree: char) -> git::StatusRow {
        git::StatusRow {
            path: path.into(),
            orig_path: None,
            index,
            worktree,
            staged_additions: 2,
            staged_deletions: 1,
            unstaged_additions: 3,
            unstaged_deletions: 0,
        }
    }

    /// Draws the Changes tab `width` wide in a fresh window (debug bounds
    /// outlive a frame) and returns the window to probe.
    fn changes_tab_at(
        cx: &mut gpui::TestAppContext,
        width: f32,
        setup: impl FnOnce(&mut GitPanel),
    ) -> &mut gpui::VisualTestContext {
        let cx = cx.add_empty_window();
        let panel = cx.update(|_, cx| {
            cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit));
            cx.new(GitPanel::new)
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.has_commits = true;
                setup(panel);
                panel.set_review_width(px(width), cx);
            })
        });
        let probe = cx.update(|_, cx| cx.new(|_| ChangesTabProbe(panel.clone())));
        cx.draw(
            gpui::point(px(0.), px(0.)),
            gpui::size(px(width), px(700.)),
            |_, _| probe.clone().into_element(),
        );
        cx
    }

    #[gpui::test]
    fn a_wide_page_puts_the_commit_box_and_file_list_beside_the_diff(
        cx: &mut gpui::TestAppContext,
    ) {
        let cx = changes_tab_at(cx, 1100., |panel| {
            panel.staged = vec![change("src/lib.rs", 'M', ' ')];
            panel.unstaged = vec![change("README.md", ' ', 'M'), change("src/new.rs", '?', '?')];
        });
        let column = cx
            .debug_bounds("git-changes-column")
            .expect("a wide page with changes splits");
        assert_eq!(column.size.width, px(400.));
        let commit_box = cx.debug_bounds("git-commit-box").expect("commit box");
        assert!(
            column.contains(&commit_box.origin) && commit_box.top() < column.top() + px(40.),
            "the commit box opens the column: {commit_box:?} in {column:?}"
        );
        let actions = cx
            .debug_bounds("git-commit-actions")
            .expect("commit actions");
        assert_eq!(commit_box.left() - column.left(), px(17.));
        assert_eq!(commit_box.size.height, px(144.));
        assert_eq!(actions.top() - commit_box.bottom(), px(10.));
        assert_eq!(actions.size.height, px(32.));
        let staged = cx
            .debug_bounds("git-change-row-staged-src/lib.rs")
            .expect("staged row");
        let changed = cx
            .debug_bounds("git-change-row-changes-README.md")
            .expect("changes row");
        let untracked = cx
            .debug_bounds("git-change-row-changes-src/new.rs")
            .expect("untracked row");
        assert!(staged.top() >= actions.bottom(), "the list follows the commit actions");
        assert!(staged.bottom() <= changed.top() && changed.bottom() <= untracked.top());
        assert_eq!(staged.top() - column.top(), px(254.));
        assert_eq!(staged.left() - column.left(), px(9.));
        assert_eq!(column.right() - staged.right(), px(9.));
        assert_eq!(staged.size.height, px(32.));
        assert_eq!(untracked.top(), changed.bottom());
        // Two cards: the column inset from the page edge, the diff card to
        // its right across an 8px gutter, filling the rest of the page.
        let diff = cx.debug_bounds("git-changes-diff").expect("diff card");
        assert_eq!(column.left(), px(8.));
        assert_eq!(diff.left() - column.right(), px(8.));
        assert_eq!(diff.right(), px(1100. - 8.));
    }

    #[test]
    fn git_actions_use_orbit_accent_and_preserve_other_palettes() {
        let orbit = Theme::for_id(crate::theme::ThemeId::Orbit);
        let git = git_theme(orbit);
        assert_eq!(git.action, orbit.accent);
        assert_eq!(git.action_fg, orbit.accent_fg);
        let contrast = Theme::for_id(crate::theme::ThemeId::OrbitContrast);
        assert_eq!(git_theme(contrast).action, contrast.action);
        assert_eq!(
            git_theme(contrast).surface_selected,
            contrast.surface_selected
        );
    }

    #[test]
    fn actions_column_reserves_room_for_the_job_log() {
        assert_eq!(GitTab::Actions.column_width(px(1440.)), Some(px(460.)));
        assert_eq!(GitTab::Actions.column_width(px(944.)), Some(px(400.)));
        assert_eq!(GitTab::Actions.column_width(px(943.)), None);
    }

    #[gpui::test]
    fn changes_layout_depends_on_width_not_worktree_state(
        cx: &mut gpui::TestAppContext,
    ) {
        // Too narrow for a 420px diff beside the column.
        let narrow = changes_tab_at(cx, 803., |panel| {
            panel.unstaged = vec![change("README.md", ' ', 'M')];
        });
        assert!(narrow.debug_bounds("git-changes-column").is_none());
        assert!(narrow.debug_bounds("git-commit-box").is_some(), "the commit bar stays");
        // A clean checkout keeps the editor and the sync actions in separate cards.
        let clean = changes_tab_at(cx, 1100., |panel| panel.ahead_behind = Some((0, 0)));
        let column = clean.debug_bounds("git-changes-column").expect("clean column");
        assert_eq!(column.size.width, px(400.));
        assert!(column.contains(&clean.debug_bounds("git-commit-box").unwrap().origin));
        let diff = clean.debug_bounds("git-changes-diff").expect("diff");
        assert!(diff.contains(&clean.debug_bounds("git-sync-status").unwrap().origin));

        let compact = changes_tab_at(cx, 804., |_| {});
        assert_eq!(compact.debug_bounds("git-changes-column").unwrap().size.width, px(360.));
        assert_eq!(compact.debug_bounds("git-changes-diff").unwrap().size.width, px(420.));
    }

    #[gpui::test]
    fn github_drafts_follow_items_and_reset_with_workspace(cx: &mut gpui::TestAppContext) {
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                for is_issue in [true, false] {
                    let (input, owner, drafts) = if is_issue {
                        (
                            &panel.issue_comment,
                            &mut panel.issue_comment_owner,
                            &mut panel.issue_comment_drafts,
                        )
                    } else {
                        (
                            &panel.pr_comment,
                            &mut panel.pr_comment_owner,
                            &mut panel.pr_comment_drafts,
                        )
                    };
                    switch_comment_draft(input, owner, drafts, 1, cx);
                    set_composer_text(input, "draft one", cx);
                    switch_comment_draft(input, owner, drafts, 2, cx);
                    assert_eq!(input.read(cx).text(), "");
                    set_composer_text(input, "draft two", cx);
                    switch_comment_draft(input, owner, drafts, 1, cx);
                    assert_eq!(input.read(cx).text(), "draft one");
                    switch_comment_draft(input, owner, drafts, 1, cx);
                    assert_eq!(input.read(cx).text(), "draft one");
                    switch_comment_draft(input, owner, drafts, 2, cx);
                    assert_eq!(input.read(cx).text(), "draft two");
                }
                panel.set_context(
                    Some(PathBuf::from("/different-workspace")),
                    String::new(),
                    String::new(),
                    None,
                    Vec::new(),
                    cx,
                );
                assert!(panel.issue_comment.read(cx).text().is_empty());
                assert!(panel.pr_comment.read(cx).text().is_empty());
                assert!(panel.issue_comment_drafts.is_empty());
                assert!(panel.pr_comment_drafts.is_empty());
            })
        });
    }

    struct TemplateChipProbe(Entity<GitPanel>);

    impl Render for TemplateChipProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = *theme::get(cx);
            div().size_full().flex().items_start().child(self.0.update(cx, |panel, cx| {
                panel.template_selector(theme, DraftForm::Issue, "template-probe", cx)
            }))
        }
    }

    /// The press on the chip dismisses the open menu as an outside press; the
    /// click that ends it must not open the menu again.
    #[gpui::test]
    fn the_template_chip_closes_the_menu_it_opened(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        let (_, cx) = cx.add_window_view({
            let panel = panel.clone();
            |_, _| TemplateChipProbe(panel)
        });
        let chip = gpui::point(px(12.), px(12.));
        for open in [true, false, true] {
            cx.simulate_click(chip, gpui::Modifiers::default());
            cx.run_until_parked();
            let menu = cx.update(|_, cx| panel.read(cx).template_menu);
            assert_eq!(menu.is_some(), open);
        }
    }

    /// Outside a repository the page says so and offers `git init`; the
    /// init makes the folder a repository and the page loads as one.
    #[gpui::test]
    fn a_plain_folder_offers_init_and_init_makes_a_repository(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        cx.executor().allow_parking();
        let root = std::env::temp_dir().join(format!(
            "orbit-git-panel-init-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                panel.set_context(
                    Some(root.clone()),
                    String::new(),
                    String::new(),
                    None,
                    Vec::new(),
                    cx,
                );
                panel.show(cx);
            })
        });
        cx.run_until_parked();
        assert!(
            panel.read_with(cx, |panel, _| panel.not_a_repo),
            "a plain folder is not a repository"
        );

        cx.update(|cx| panel.update(cx, |panel, cx| panel.init_repository(cx)));
        cx.run_until_parked();
        assert!(git::is_repo(&root), "init made it a repository");
        let (not_a_repo, busy) =
            panel.read_with(cx, |panel, _| (panel.not_a_repo, panel.init_busy));
        assert!(!not_a_repo && !busy, "the page loads as a repository");
        let _ = std::fs::remove_dir_all(&root);
    }

    struct HistoryTabProbe(Entity<GitPanel>);

    impl Render for HistoryTabProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = *theme::get(cx);
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(self.0.update(cx, |panel, cx| panel.history_tab(theme, cx)))
        }
    }

    fn history_tab_at(cx: &mut gpui::TestAppContext, width: f32) -> &mut gpui::VisualTestContext {
        let cx = cx.add_empty_window();
        let panel = cx.update(|_, cx| {
            cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit));
            cx.new(GitPanel::new)
        });
        let now = chrono::Local::now().timestamp();
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.tab = GitTab::History;
                panel.history = (1..=3)
                    .map(|n| CommitEntry {
                        hash: format!("{n:040}"),
                        short: format!("{n:07}"),
                        author: "Ada".into(),
                        author_email: "ada@example.com".into(),
                        relative: "now".into(),
                        subject: format!("commit {n}"),
                        refs: Vec::new(),
                        timestamp: now,
                    })
                    .collect();
                panel.set_review_width(px(width), cx);
            })
        });
        let probe = cx.update(|_, cx| cx.new(|_| HistoryTabProbe(panel.clone())));
        cx.draw(
            gpui::point(px(0.), px(0.)),
            gpui::size(px(width), px(700.)),
            |_, _| probe.clone().into_element(),
        );
        cx
    }

    /// A wide page lays History out as the Cape design's two cards: the
    /// commit list in a fixed column, the open commit filling the rest.
    #[gpui::test]
    fn a_wide_page_puts_the_commit_list_beside_its_detail(cx: &mut gpui::TestAppContext) {
        let cx = history_tab_at(cx, 1100.);
        let column = cx
            .debug_bounds("git-history-column")
            .expect("a wide page splits History");
        let detail = cx.debug_bounds("git-history-detail").expect("detail card");
        assert_eq!(column.size.width, px(480.));
        assert_eq!(column.left(), px(8.));
        assert_eq!(detail.left() - column.right(), px(8.));
        assert_eq!(detail.right(), px(1100. - 8.));
    }

    #[gpui::test]
    fn history_split_matches_the_cape_metrics(cx: &mut gpui::TestAppContext) {
        let cx = history_tab_at(cx, 1440.);
        let column = cx.debug_bounds("git-history-column").unwrap();
        let detail = cx.debug_bounds("git-history-detail").unwrap();
        assert_eq!(column.size.width, px(480.));
        assert_eq!(detail.size.width, px(936.));
        assert_eq!(column.left(), px(8.));
        assert_eq!(detail.right(), px(1432.));
    }

    #[gpui::test]
    fn a_narrow_page_keeps_history_one_list(cx: &mut gpui::TestAppContext) {
        let cx = history_tab_at(cx, 700.);
        assert!(cx.debug_bounds("git-history-column").is_none());
        assert!(cx.debug_bounds("git-history-detail").is_none());
    }

    #[test]
    fn history_days_read_today_yesterday_then_the_date() {
        use chrono::TimeZone;
        let now = chrono::Local.with_ymd_and_hms(2026, 12, 18, 10, 0, 0).unwrap();
        let at = |y, m, d, h| {
            chrono::Local
                .with_ymd_and_hms(y, m, d, h, 0, 0)
                .unwrap()
                .timestamp()
        };
        assert_eq!(history_day_label(0, now), None, "no time, no section");
        assert_eq!(
            history_day_label(at(2026, 12, 18, 1), now).as_deref(),
            Some("Today")
        );
        assert_eq!(
            history_day_label(at(2026, 12, 17, 23), now).as_deref(),
            Some("Yesterday")
        );
        assert_eq!(
            history_day_label(at(2026, 12, 3, 12), now).as_deref(),
            Some("Dec 3")
        );
        assert_eq!(
            history_day_label(at(2025, 11, 30, 12), now).as_deref(),
            Some("Nov 30, 2025")
        );
    }

    #[gpui::test]
    fn history_filter_options_follow_loaded_data(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        let commit = |n: usize, author: &str| CommitEntry {
            hash: format!("{n:040}"),
            short: format!("{n:07}"),
            author: author.into(),
            author_email: "ada@example.com".into(),
            relative: "now".into(),
            subject: format!("commit {n}"),
            refs: Vec::new(),
            timestamp: 0,
        };
        cx.update(|cx| {
            panel.update(cx, |panel, _| {
                panel.history = vec![
                    commit(1, "Ada"),
                    commit(2, "Bob"),
                    commit(3, "Ada"),
                    commit(4, " "),
                ];
                assert_eq!(
                    panel.history_authors(),
                    vec!["Ada".to_string(), "Bob".to_string()],
                    "unique non-empty authors in first-seen order"
                );
                assert_eq!(panel.history_paths(), None, "no detail is loaded yet");
                panel.selected_commit = Some(format!("{:040}", 1));
                assert_eq!(
                    panel.history_paths(),
                    None,
                    "selecting a commit without its detail keeps Path disabled"
                );
                panel.commit_detail = Some(git::CommitDetail {
                    hash: format!("{:040}", 1),
                    short: format!("{:07}", 1),
                    subject: "commit 1".into(),
                    body: String::new(),
                    author: "Ada".into(),
                    author_email: "ada@example.com".into(),
                    author_date: String::new(),
                    committer: "Ada".into(),
                    committer_date: String::new(),
                    parents: Vec::new(),
                    refs: Vec::new(),
                    files: vec![
                        git::CommitFile {
                            path: "src/a.rs".into(),
                            status: 'M',
                            additions: 1,
                            deletions: 0,
                        },
                        git::CommitFile {
                            path: "README.md".into(),
                            status: 'A',
                            additions: 2,
                            deletions: 0,
                        },
                    ],
                });
                assert_eq!(
                    panel.history_paths(),
                    Some(vec!["src/a.rs".to_string(), "README.md".to_string()])
                );
                panel.selected_commit = Some(format!("{:040}", 2));
                assert_eq!(
                    panel.history_paths(),
                    None,
                    "a stale detail for another commit is not this commit's paths"
                );
            });
        });
    }

    /// Draws only a commit's details: inline under its row, or in the pane.
    struct CommitDetailProbe {
        panel: Entity<GitPanel>,
        detail: git::CommitDetail,
        in_pane: bool,
    }

    impl Render for CommitDetailProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = *theme::get(cx);
            self.panel.update(cx, |panel, cx| {
                panel.commit_detail_body(&self.detail, None, self.in_pane, theme, cx)
            })
        }
    }

    /// Every file's counts keep their own roll. Sharing one would send it from
    /// row to row on each paint, so it would never settle.
    #[gpui::test]
    fn a_commits_file_counts_hold_still(cx: &mut gpui::TestAppContext) {
        let file = |path: &str, additions, deletions| git::CommitFile {
            path: path.into(),
            status: 'M',
            additions,
            deletions,
        };
        for in_pane in [false, true] {
            let detail = git::CommitDetail {
                hash: "abc".into(),
                short: "abc".into(),
                subject: "commit".into(),
                body: String::new(),
                author: "Ada".into(),
                author_email: "ada@example.com".into(),
                author_date: String::new(),
                committer: "Ada".into(),
                committer_date: String::new(),
                parents: Vec::new(),
                refs: Vec::new(),
                files: vec![file("src/a.rs", 1, 2), file("src/b.rs", 34, 56)],
            };
            let (_, cx) = cx.add_window_view(|_, cx| {
                let mut theme = Theme::for_id(crate::theme::ThemeId::Orbit);
                theme.ui.motion = crate::theme::MotionPreference::Full;
                cx.set_global(theme);
                CommitDetailProbe {
                    panel: cx.new(GitPanel::new),
                    detail,
                    in_pane,
                }
            });
            for _ in 0..3 {
                cx.update(|window, _| window.refresh());
                cx.run_until_parked();
            }
            assert!(cx.debug_bounds("git-commit-detail").is_some());
            assert_eq!(
                cx.update(|window, cx| window.simulate_next_frame(cx)),
                0,
                "in_pane {in_pane}: unchanged counts ask for no frames"
            );
        }
    }

    #[gpui::test]
    fn history_menu_dismissal_only_blocks_the_dismissed_trigger(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                // Path opens only over a commit whose files are read.
                panel.selected_commit = Some("abc".into());
                panel.commit_detail = Some(git::CommitDetail {
                    hash: "abc".into(),
                    short: "abc".into(),
                    subject: String::new(),
                    body: String::new(),
                    author: "Ada".into(),
                    author_email: String::new(),
                    author_date: String::new(),
                    committer: "Ada".into(),
                    committer_date: String::new(),
                    parents: Vec::new(),
                    refs: Vec::new(),
                    files: Vec::new(),
                });
                panel.history_menu = Some(HistoryMenu::Author);
                panel.toggle_history_menu(HistoryMenu::Author, cx);
                assert_eq!(panel.history_menu, None);

                panel.history_menu = None;
                panel.dismiss_history_menu(HistoryMenu::Author, cx);
                panel.toggle_history_menu(HistoryMenu::Author, cx);
                assert_eq!(panel.history_menu, None);

                panel.dismiss_history_menu(HistoryMenu::Author, cx);
                panel.toggle_history_menu(HistoryMenu::Path, cx);
                assert_eq!(panel.history_menu, Some(HistoryMenu::Path));

                panel.history_menu = None;
                panel.history_menu_dismissed =
                    Some((HistoryMenu::Author, Instant::now() - Duration::from_secs(1)));
                panel.toggle_history_menu(HistoryMenu::Author, cx);
                assert_eq!(panel.history_menu, Some(HistoryMenu::Author));
            });
        });
    }

    struct GraphTabProbe(Entity<GitPanel>);

    impl Render for GraphTabProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = *theme::get(cx);
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(self.0.update(cx, |panel, cx| panel.graph_tab(theme, cx)))
        }
    }

    /// Graph is one table on a card: the header's Date label sits over
    /// every row's date, whatever lanes the row itself uses.
    #[gpui::test]
    fn the_graph_is_a_table_whose_columns_line_up(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        let panel = cx.update(|_, cx| {
            cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit));
            cx.new(GitPanel::new)
        });
        let commit = |n: usize, parents: Vec<String>| git::GraphCommit {
            hash: format!("{n:040}"),
            short: format!("{n:07}"),
            author: "Ada".into(),
            author_email: "ada@example.com".into(),
            relative: "now".into(),
            subject: format!("commit {n}"),
            parents,
            refs: Vec::new(),
        };
        // A merge (3) of two branches (2 and 1), so rows differ in lanes.
        let graph = git::layout_graph(&[
            commit(3, vec![format!("{:040}", 2), format!("{:040}", 1)]),
            commit(2, vec![format!("{:040}", 0)]),
            commit(1, vec![format!("{:040}", 0)]),
            commit(0, Vec::new()),
        ]);
        assert!(graph.iter().any(|row| row.lane_count > 1));
        cx.update(|_, cx| {
            panel.update(cx, |panel, _| {
                panel.tab = GitTab::Graph;
                panel.graph = graph;
            })
        });
        let probe = cx.update(|_, cx| cx.new(|_| GraphTabProbe(panel.clone())));
        cx.draw(
            gpui::point(px(0.), px(0.)),
            gpui::size(px(1100.), px(700.)),
            |_, _| probe.clone().into_element(),
        );
        let card = cx.debug_bounds("git-graph-card").expect("graph card");
        assert_eq!(card.left(), px(8.));
        let head = cx.debug_bounds("git-graph-head-date").expect("date header");
        for selector in [
            "git-graph-date-0000000",
            "git-graph-date-0000001",
            "git-graph-date-0000002",
            "git-graph-date-0000003",
        ] {
            let date = cx.debug_bounds(selector).expect("row date");
            assert_eq!(date.left(), head.left(), "{selector} sits under its label");
        }
    }

    struct StashesTabProbe(Entity<GitPanel>);

    impl Render for StashesTabProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = *theme::get(cx);
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(self.0.update(cx, |panel, cx| panel.stashes_tab(theme, cx)))
        }
    }

    fn stashes_tab_at(cx: &mut gpui::TestAppContext, width: f32) -> &mut gpui::VisualTestContext {
        let cx = cx.add_empty_window();
        let panel = cx.update(|_, cx| {
            cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit));
            cx.new(GitPanel::new)
        });
        cx.update(|_, cx| {
            panel.update(cx, |panel, cx| {
                panel.tab = GitTab::Stashes;
                panel.stashes = git_ops::parse_stash_lines(
                    "stash@{0}\u{1f}On main: chart\u{1f}2 hours ago\u{1f}aaa\n\
                     stash@{1}\u{1f}WIP on main: 1a2b3c4 tweak\u{1f}1 day ago\u{1f}bbb\n",
                );
                panel.sync_stash_selection(cx);
                panel.set_review_width(px(width), cx);
            })
        });
        let probe = cx.update(|_, cx| cx.new(|_| StashesTabProbe(panel.clone())));
        cx.draw(
            gpui::point(px(0.), px(0.)),
            gpui::size(px(width), px(700.)),
            |_, _| probe.clone().into_element(),
        );
        cx
    }

    /// A wide page lays Stashes out as the Cape design's two cards, the
    /// newest stash shown, the form opening the column.
    #[gpui::test]
    fn a_wide_page_puts_the_stash_list_beside_its_detail(cx: &mut gpui::TestAppContext) {
        let cx = stashes_tab_at(cx, 1100.);
        let column = cx
            .debug_bounds("git-stashes-column")
            .expect("a wide page splits Stashes");
        let detail = cx.debug_bounds("git-stashes-detail").expect("detail card");
        assert_eq!(column.size.width, px(420.));
        assert_eq!(detail.left() - column.right(), px(8.));
        let form = cx.debug_bounds("git-stash-form").expect("stash form");
        assert!(column.contains(&form.origin));
        assert!(
            cx.debug_bounds("git-stash-detail-title").is_some(),
            "the newest stash is shown"
        );
    }

    #[gpui::test]
    fn a_narrow_page_keeps_the_stash_list(cx: &mut gpui::TestAppContext) {
        let cx = stashes_tab_at(cx, 700.);
        assert!(cx.debug_bounds("git-stashes-column").is_none());
    }

    #[test]
    fn a_stash_file_reads_its_status_from_its_lines() {
        let line = |kind| gh::PrDiffLine {
            kind,
            old_line: None,
            new_line: None,
            text: String::new(),
        };
        let file = |kinds: Vec<gh::PrLineKind>| gh::PrDiffFile {
            path: "a".into(),
            lines: kinds.into_iter().map(line).collect(),
            hidden: 0,
        };
        use gh::PrLineKind::*;
        assert_eq!(stash_file_badge(&file(vec![Hunk, Added, Added])), Some('A'));
        assert_eq!(stash_file_badge(&file(vec![Hunk, Removed])), Some('D'));
        assert_eq!(stash_file_badge(&file(vec![Hunk, Context, Added])), Some('M'));
        assert_eq!(stash_file_badge(&file(Vec::new())), None, "binary: no letter");
    }

    /// A stash's files land only for the repository and stash they were read
    /// from, and the shown stash is followed when the stack renumbers.
    #[gpui::test]
    fn stash_files_belong_to_one_repository_and_stash(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        let file = |path: &str| gh::PrDiffFile {
            path: path.into(),
            ..Default::default()
        };
        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                let here = PathBuf::from("/work/here");
                panel.workspace = Some(here.clone());
                // Two unnamed stashes on one commit share their subject.
                panel.stashes = git_ops::parse_stash_lines(
                    "stash@{0}\u{1f}WIP on main: 1 x\u{1f}now\u{1f}aaa\n\
                     stash@{1}\u{1f}WIP on main: 1 x\u{1f}now\u{1f}bbb\n",
                );
                panel.sync_stash_selection(cx);
                panel.finish_stash_diff(here.clone(), "aaa".into(), Ok(vec![file("a.rs")]));
                assert!(panel.shown_stash_diff().is_some());

                // `stash@{0}` popped: the other takes its index and subject.
                panel.stashes = git_ops::parse_stash_lines(
                    "stash@{0}\u{1f}WIP on main: 1 x\u{1f}now\u{1f}bbb\n",
                );
                panel.sync_stash_selection(cx);
                assert_eq!(panel.selected_stash.as_deref(), Some("bbb"));
                assert!(panel.shown_stash_diff().is_none(), "not the popped stash's files");
                panel.finish_stash_diff(here.clone(), "aaa".into(), Ok(vec![file("a.rs")]));
                assert!(panel.shown_stash_diff().is_none(), "a late read is dropped");
                panel.finish_stash_diff(here, "bbb".into(), Ok(vec![file("b.rs")]));
                assert_eq!(panel.stash_file.as_deref(), Some("b.rs"));

                let there = PathBuf::from("/work/there");
                panel.set_context(
                    Some(there),
                    String::new(),
                    String::new(),
                    None,
                    Vec::new(),
                    cx,
                );
                assert!(panel.stashes.is_empty() && panel.stash_diff.is_none());
                panel.selected_stash = Some("bbb".into());
                panel.finish_stash_diff(
                    PathBuf::from("/work/here"),
                    "bbb".into(),
                    Ok(vec![file("b.rs")]),
                );
                assert!(panel.stash_diff.is_none(), "the old repository's read is dropped");
            });
        });
    }

    /// Reading a run's logs takes a moment: the agent starts only where, and
    /// on the branch, it was asked for.
    #[gpui::test]
    fn a_repair_draft_waits_for_the_runs_project_and_branch(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                let here = std::path::Path::new("/work/here");
                panel.workspace = Some(here.into());
                panel.run_fix_busy = true;
                assert!(panel.finish_fix_run(here, Some("fix"), "fix", cx));
                assert!(!panel.run_fix_busy);
                assert!(panel.status.is_none());

                assert!(!panel.finish_fix_run(here, Some("main"), "fix", cx));
                assert!(panel.status.is_some(), "the page says which branch to check out");
                assert!(!panel.finish_fix_run(here, None, "fix", cx), "detached HEAD");

                panel.workspace = Some("/work/there".into());
                assert!(!panel.finish_fix_run(here, Some("fix"), "fix", cx));
            });
        });
    }

    /// The History filters from the keyboard: Enter and the arrows open, step
    /// and pick, Escape closes the menu alone, and focus never leaves the
    /// trigger until Tab moves it on.
    #[gpui::test]
    fn history_filters_open_step_and_close_from_the_keyboard(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit));
            crate::bind_keys(cx);
        });
        let commit = |n: usize, author: &str| CommitEntry {
            hash: format!("{n:040}"),
            short: format!("{n:07}"),
            author: author.into(),
            author_email: "ada@example.com".into(),
            relative: "now".into(),
            subject: format!("commit {n}"),
            refs: Vec::new(),
            timestamp: 0,
        };
        let (panel, cx) = cx.add_window_view(|_, cx| {
            let mut panel = GitPanel::new(cx);
            panel.open = true;
            panel.tab = GitTab::History;
            panel.history = vec![commit(1, "Ada"), commit(2, "Bob"), commit(3, "Cy")];
            panel.set_review_width(px(1100.), cx);
            panel
        });
        cx.simulate_resize(gpui::size(px(1100.), px(700.)));
        cx.run_until_parked();
        cx.update(|window, cx| window.focus(&panel.read(cx).history_author_focus.clone(), cx));
        cx.run_until_parked();
        let state = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| {
                let panel = panel.read(cx);
                (
                    panel.history_menu,
                    panel.history_menu_cursor,
                    panel.history_author_focus.is_focused(window),
                )
            })
        };
        let open = Some(HistoryMenu::Author);

        cx.simulate_keystrokes("enter");
        assert_eq!(state(cx), (open, 0, true), "Enter opens and stays open");
        assert!(cx.debug_bounds("git-history-author-menu").is_some());
        cx.simulate_keystrokes("up");
        assert_eq!(state(cx), (open, 2, true), "the arrows wrap");
        cx.simulate_keystrokes("down down");
        assert_eq!(state(cx), (open, 1, true));
        cx.simulate_keystrokes("escape");
        assert_eq!(state(cx), (None, 1, true), "Escape closes only the menu");

        cx.simulate_keystrokes("down");
        assert_eq!(state(cx), (open, 0, true), "an arrow opens it too");
        cx.simulate_keystrokes("down enter");
        assert_eq!(state(cx), (None, 1, true));
        let author = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, cx| panel.read(cx).history_filter.author.clone())
        };
        assert_eq!(author(cx).as_deref(), Some("Bob"));

        // Path has nothing to list before a commit's files are read.
        cx.update(|window, cx| window.focus(&panel.read(cx).history_path_focus.clone(), cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("enter down");
        assert_eq!(state(cx).0, None);
    }

    /// The History list's keyboard cursor: arrows and `j`/`k` step it without
    /// opening anything, Home/End jump, and Enter expands the commit under it.
    #[gpui::test]
    fn the_history_list_steps_a_cursor_and_enter_opens_its_row(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit));
            crate::bind_keys(cx);
        });
        let commit = |n: usize| CommitEntry {
            hash: format!("{n:040}"),
            short: format!("{n:07}"),
            author: "Ada".into(),
            author_email: "ada@example.com".into(),
            relative: "now".into(),
            subject: format!("commit {n}"),
            refs: Vec::new(),
            timestamp: 0,
        };
        let (panel, cx) = cx.add_window_view(|_, cx| {
            let mut panel = GitPanel::new(cx);
            panel.open = true;
            panel.tab = GitTab::History;
            panel.history = vec![commit(1), commit(2), commit(3)];
            panel
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.focus(&panel.read(cx).list_focus.clone(), cx));
        cx.run_until_parked();

        let cursor =
            |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| panel.read(cx).list_cursor);
        cx.simulate_keystrokes("down");
        assert_eq!(cursor(cx), Some(0), "a fresh cursor lands on the first row");
        cx.simulate_keystrokes("j j");
        assert_eq!(cursor(cx), Some(2));
        cx.simulate_keystrokes("down");
        assert_eq!(cursor(cx), Some(2), "the cursor stops at the last row");
        cx.simulate_keystrokes("k");
        assert_eq!(cursor(cx), Some(1));
        cx.simulate_keystrokes("home");
        assert_eq!(cursor(cx), Some(0));
        cx.simulate_keystrokes("end");
        assert_eq!(cursor(cx), Some(2));
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).selected_commit.clone()),
            None,
            "moving the cursor opens nothing"
        );
        cx.simulate_keystrokes("enter");
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).selected_commit.clone()),
            Some(commit(3).hash),
            "Enter expands the commit under the cursor"
        );
    }

    #[gpui::test]
    async fn switching_comment_drafts_clears_undo_history(cx: &mut gpui::TestAppContext) {
        let panel = cx.update(|cx| {
            cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit));
            cx.new(GitPanel::new)
        });
        let input = cx.update(|cx| panel.read(cx).issue_comment.clone());
        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                switch_comment_draft(
                    &panel.issue_comment,
                    &mut panel.issue_comment_owner,
                    &mut panel.issue_comment_drafts,
                    1,
                    cx,
                );
                set_composer_text(&panel.issue_comment, "draft one", cx);
                switch_comment_draft(
                    &panel.issue_comment,
                    &mut panel.issue_comment_owner,
                    &mut panel.issue_comment_drafts,
                    2,
                    cx,
                );
            });
        });
        let root = input.clone();
        let window = cx
            .update(|cx| cx.open_window(Default::default(), move |_, _| root))
            .await
            .expect("the comment window");
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        cx.simulate_resize(gpui::size(px(500.), px(400.)));
        cx.update(|window, cx| input.read(cx).focus_handle(cx).focus(window, cx));
        cx.run_until_parked();
        cx.update(|_, cx| input.update(cx, |input, cx| input.replace_range(0..0, "new", cx)));
        cx.dispatch_action(crate::Undo);
        assert_eq!(cx.update(|_, cx| input.read(cx).text()), "");
        let revision = cx.update(|_, cx| input.read(cx).revision());
        cx.dispatch_action(crate::Undo);
        assert_eq!(cx.update(|_, cx| input.read(cx).text()), "");
        assert_eq!(
            cx.update(|_, cx| input.read(cx).revision()),
            revision,
            "a leftover undo snapshot would restore the other item's draft"
        );
    }

    #[gpui::test]
    fn label_dismissal_only_blocks_the_same_trigger(cx: &mut gpui::TestAppContext) {
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                for (dismissed, opposite) in [
                    (LabelMenuTarget::Filter, LabelMenuTarget::Issue),
                    (LabelMenuTarget::Issue, LabelMenuTarget::Filter),
                ] {
                    panel.label_menu = None;
                    panel.label_menu_dismissed = Some((dismissed, Instant::now()));
                    panel.toggle_label_menu(dismissed, cx);
                    assert_eq!(panel.label_menu, None);

                    panel.label_menu_dismissed = Some((dismissed, Instant::now()));
                    panel.toggle_label_menu(opposite, cx);
                    assert_eq!(panel.label_menu, Some(opposite));

                    panel.label_menu = None;
                    panel.label_menu_dismissed =
                        Some((dismissed, Instant::now() - Duration::from_secs(1)));
                    panel.toggle_label_menu(dismissed, cx);
                    assert_eq!(panel.label_menu, Some(dismissed));
                }
            });
        });
    }

    #[gpui::test]
    fn github_new_forms_cancel_detail_loading_and_label_menu_is_targeted(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        cx.update(|cx| {
            panel.update(cx, |panel, cx| {
                panel.label_menu = Some(LabelMenuTarget::Filter);
                let theme = *theme::get(cx);
                assert!(panel
                    .label_popup(theme, LabelMenuTarget::Filter, cx)
                    .is_some());
                assert!(panel
                    .label_popup(theme, LabelMenuTarget::Issue, cx)
                    .is_none());
                panel.label_menu = Some(LabelMenuTarget::Issue);
                assert!(panel
                    .label_popup(theme, LabelMenuTarget::Issue, cx)
                    .is_some());
                assert!(panel
                    .label_popup(theme, LabelMenuTarget::Filter, cx)
                    .is_none());
                panel.selected_issue = Some(1);
                panel.issue_detail_loading = true;
                panel.open_issue_new(cx);
                assert!(!panel.issue_detail_loading);
                assert_eq!(panel.selected_issue, None);
                assert_eq!(panel.label_menu, None);
                panel.selected_pr = Some(2);
                panel.pr_detail_loading = true;
                panel.open_pull_new(cx);
                assert!(!panel.pr_detail_loading);
                assert_eq!(panel.selected_pr, None);
            })
        });
    }

    struct ConfirmPopupProbe(Entity<GitPanel>);

    impl Render for ConfirmPopupProbe {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let popup = self.0.update(cx, |panel, cx| {
                panel.confirm_popup(*theme::get(cx), window, cx)
            });
            div().size_full().relative().children(popup)
        }
    }

    #[gpui::test]
    fn discard_confirmation_contains_actions_after_wrapped_content(cx: &mut gpui::TestAppContext) {
        use crate::theme::ThemeId;

        cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
        // The prompt arrives with an entrance; this test measures where it
        // lands, so the reduced-motion path (arrived state, no animation
        // element) is the one whose bounds are worth asserting.
        crate::theme::set_os_reduce_motion_for_test(true);
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        let cx = cx.add_empty_window();
        let mut short_card_height = px(0.);
        for (width, path) in [
            (800., "short.rs"),
            (
                800.,
                ".argent/recordings/screen-recording-43F6B111-4588-41BC-96D7-2A58D84E9BA1-1793269223730.mp4",
            ),
            (
                340.,
                ".argent/recordings/screen-recording-43F6B111-4588-41BC-96D7-2A58D84E9BA1-1793269223730.mp4",
            ),
        ] {
            cx.update(|_, cx| {
                panel.update(cx, |panel, cx| {
                    panel.pending_confirm = Some(PendingConfirm::DiscardPath(path.into()));
                    cx.notify();
                });
            });
            let _ = cx.draw(point(px(0.), px(0.)), size(px(width), px(600.)), |_, cx| {
                cx.new(|_| ConfirmPopupProbe(panel.clone())).into_element()
            });
            let card = cx.debug_bounds("git-confirm-card").unwrap();
            // The question and the consequence share the header, so the
            // header block is what the footer has to clear.
            let header = cx.debug_bounds("git-confirm-title").unwrap();
            let actions = cx.debug_bounds("git-confirm-actions").unwrap();
            // A sub-pixel of rounding between the header's hairline and the
            // footer is not an overlap.
            assert!(
                actions.top() + px(1.) >= header.bottom(),
                "header {header:?}, actions {actions:?}"
            );
            // A wrapped body must never push the footer past the card's
            // edge: the footer is the card's last row, not a floating one.
            assert!(
                actions.bottom() <= card.bottom() + px(1.),
                "width {width}, card {card:?}, actions {actions:?}"
            );
            assert!(card.size.width <= px(width - 32.));
            if path == "short.rs" {
                short_card_height = card.size.height;
            } else {
                assert!(card.size.height > short_card_height);
            }
        }
        crate::theme::set_os_reduce_motion_for_test(false);
    }

    struct GithubHeaderProbe;

    impl Render for GithubHeaderProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = *theme::get(cx);
            let labels = [];
            github_row_header(
                &GithubRowParts {
                    kind: "issue",
                    number: u64::MAX,
                    glyph: "icons/circle-dot.svg",
                    color: theme.success,
                    byline: "A very long translated issue state that must remain readable".into(),
                    statuses: Vec::new(),
                    draft: true,
                    time: "2h ago".into(),
                    comments: Some(2),
                    title: "a title",
                    url: "https://github.com/orbit/app/issues/7",
                    labels: &labels,
                    emphasized: true,
                },
                theme,
            )
        }
    }

    /// Line one holds state, time and the GitHub action in one run: the state
    /// cluster truncates instead of pushing the time onto a second line, which
    /// is the extreme-scale fallback and not the normal case.
    #[gpui::test]
    fn github_header_keeps_state_time_and_link_on_one_line(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        let cx = cx.add_empty_window();
        for width in [208., 240., 320.] {
            cx.draw(point(px(0.), px(0.)), size(px(width), px(400.)), |_, cx| {
                cx.new(|_| GithubHeaderProbe).into_element()
            });
            let header = cx.debug_bounds("github-row-header").unwrap();
            let state = cx.debug_bounds("github-row-state").unwrap();
            let time = cx.debug_bounds("github-row-time").unwrap();
            let link = cx.debug_bounds("github-row-link").unwrap();
            assert!(state.right() <= header.right(), "{state:?} {header:?}");
            assert!(time.right() <= header.right(), "{time:?} {header:?}");
            // Its 24px target reaches 3px past the 18px it lays out as.
            assert!(link.right() <= header.right() + px(3.), "{link:?} {header:?}");
            assert_eq!(
                state.center().y,
                time.center().y,
                "width {width}: the time shares the state's line"
            );
            assert_eq!(
                state.center().y,
                link.center().y,
                "width {width}: the GitHub action shares the state's line"
            );
            assert!(
                time.right() >= state.right(),
                "width {width}: the time sits right of the state cluster"
            );
            assert!(
                link.right() >= time.right(),
                "width {width}: the GitHub action sits right of the time"
            );
        }
    }

    /// Renders one row; `true` floods it with the worst content GitHub can
    /// hand a row.
    struct RowProbe(bool);

    impl Render for RowProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = *theme::get(cx);
            let pathological = self.0;
            let long_title = format!(
                "{}\n\t second line that must not render \n  third line",
                "a title much longer than the list pane, so it has to be truncated ".repeat(3)
            );
            let long_labels = vec![
                gh::GhLabel {
                    name: "a label name long enough to be capped".into(),
                    color: "d73a4a".into(),
                    description: None,
                };
                4
            ];
            let short_labels = vec![gh::GhLabel {
                name: "bug".into(),
                color: "d73a4a".into(),
                description: None,
            }];
            let row = github_list_row(
                GithubRowParts {
                    kind: "issue",
                    number: if pathological { 12842 } else { 7 },
                    glyph: "icons/circle-dot.svg",
                    color: theme.success,
                    statuses: Vec::new(),
                    byline: if pathological {
                        "a-very-long-github-login-that-must-remain-readable".into()
                    } else {
                        "ada".into()
                    },
                    draft: pathological,
                    time: "2 days ago".into(),
                    comments: Some(if pathological { 12842 } else { 2 }),
                    title: if pathological {
                        &long_title
                    } else {
                        "Fix flaky test"
                    },
                    url: if pathological {
                        "https://github.com/a-very-long-owner-name/a-repository-longer-than-the-pane/issues/12842"
                    } else {
                        "https://github.com/orbit/app/issues/7"
                    },
                    labels: if pathological {
                        &long_labels
                    } else {
                        &short_labels
                    },
                    emphasized: true,
                },
                false,
                false,
                theme,
                |_, _, _| {},
            );
            div().w_full().child(row)
        }
    }

    /// A row's height is the same whatever it carries — a title with newlines, a
    /// long repository, four labels, a draft marker — because it is always
    /// exactly three lines. Height that followed content would be the fourth
    /// line the list does not allow.
    #[gpui::test]
    fn github_rows_stay_three_lines_for_any_content(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        let cx = cx.add_empty_window();
        for width in [240., 320.] {
            let mut heights = Vec::new();
            let mut title_heights = Vec::new();
            let mut title_widths = Vec::new();
            for pathological in [false, true] {
                cx.draw(point(px(0.), px(0.)), size(px(width), px(600.)), |_, cx| {
                    cx.new(|_| RowProbe(pathological)).into_element()
                });
                let row = cx.debug_bounds("github-row").unwrap();
                let header = cx.debug_bounds("github-row-header").unwrap();
                let time = cx.debug_bounds("github-row-time").unwrap();
                let title = cx.debug_bounds("github-row-title").unwrap();
                let meta = cx.debug_bounds("github-row-meta").unwrap();
                assert_eq!(
                    header.size.height, time.size.height,
                    "width {width}: the header wrapped onto a second line"
                );
                assert!(title.size.width <= row.size.width, "{title:?} {row:?}");
                assert!(meta.top() >= title.bottom(), "{title:?} {meta:?}");
                heights.push(row.size.height);
                title_heights.push(title.size.height);
                title_widths.push(title.size.width);
            }
            assert_eq!(
                heights[0], heights[1],
                "width {width}: content changed the row's height"
            );
            assert_eq!(
                title_heights[0], title_heights[1],
                "width {width}: an embedded newline or a long title added a title line"
            );
            assert_eq!(
                title_widths[0], title_widths[1],
                "width {width}: the title's width is definite, not content-driven"
            );
        }
    }

    struct RowLinesProbe {
        title: String,
    }

    impl Render for RowLinesProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = *theme::get(cx);
            let labels = [
                github_label("dependencies", "0366d6"),
                github_label("rust", "dea584"),
            ];
            let parts = GithubRowParts {
                kind: "pr",
                number: 113,
                glyph: "icons/git-pull-request.svg",
                color: theme.success,
                byline: "dependabot".into(),
                statuses: Vec::new(),
                draft: false,
                time: "2d ago".into(),
                comments: Some(2),
                title: &self.title,
                url: "https://github.com/imrj05/orbit/pull/113",
                labels: &labels,
                emphasized: true,
            };
            div()
                .w_full()
                .child(github_list_row(parts, false, false, theme, |_, _, _| {}))
        }
    }

    /// Every line of a row fills the row's content box and stays inside it:
    /// a title measured at an indefinite width truncates to a bare ellipsis,
    /// and one that overruns paints under the pane edge. Both read as broken
    /// rows, so the three line boxes must agree on the row's width.
    #[gpui::test]
    fn github_rows_keep_three_full_width_lines_inside_the_row(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        let cx = cx.add_empty_window();
        for width in [240., 320., 420.] {
            for title in [
                "Fix the flaky test".to_string(),
                "chore(deps): bump the cargo group across 1 directory with 10 updates".repeat(3),
            ] {
                let _ = cx.draw(point(px(0.), px(0.)), size(px(width), px(600.)), |_, cx| {
                    cx.new(|_| RowLinesProbe {
                        title: title.clone(),
                    })
                    .into_element()
                });
                let row = cx.debug_bounds("github-row").unwrap();
                let header = cx.debug_bounds("github-row-header").unwrap();
                let line = cx.debug_bounds("github-row-title").unwrap();
                let meta = cx.debug_bounds("github-row-meta").unwrap();
                // One inset on both sides, and all three lines share it.
                let inset = line.left() - row.left();
                assert!(inset > px(0.), "width {width}: {line:?} {row:?}");
                assert_eq!(meta.left(), line.left(), "width {width}: {meta:?}");
                assert_eq!(header.left(), line.left(), "width {width}: {header:?}");
                for (name, bounds) in [("header", header), ("title", line), ("meta", meta)] {
                    assert!(
                        bounds.right() <= row.right(),
                        "width {width}: {name} runs past the row: {bounds:?} {row:?}"
                    );
                }
                // The title fills its column to the row's right padding; the
                // state glyph's column takes the left.
                assert!(
                    row.right() - line.right() <= inset,
                    "width {width}: title box is {} for a {} row",
                    line.size.width,
                    row.size.width
                );
            }
        }
    }

    struct RowListProbe {
        count: usize,
    }

    impl Render for RowListProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = *theme::get(cx);
            // The list's own shape: a bounded, scrolling flex column.
            let mut list = div()
                .id("row-list-probe")
                .size_full()
                .overflow_y_scroll()
                .flex()
                .flex_col();
            for number in 0..self.count as u64 {
                list = list.child(github_list_row(
                    GithubRowParts {
                        kind: "issue",
                        number,
                        glyph: "icons/circle-dot.svg",
                        color: theme.success,
                        byline: "imrj05".into(),
                        statuses: Vec::new(),
                        draft: false,
                        time: "13h ago".into(),
                        comments: Some(2),
                        title: "Fix the flaky test",
                        url: "https://github.com/orbit/app/issues/7",
                        labels: &[],
                        emphasized: true,
                    },
                    false,
                    false,
                    theme,
                    |_, _, _| {},
                ));
            }
            list
        }
    }

    /// A list longer than its pane scrolls; it never squeezes its rows. A
    /// shrinkable row in a bounded column gives up height until only the
    /// header line survives the row's clip, and the title vanishes.
    #[gpui::test]
    fn github_rows_keep_their_height_in_an_overflowing_list(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        let cx = cx.add_empty_window();
        let _ = cx.draw(point(px(0.), px(0.)), size(px(320.), px(600.)), |_, cx| {
            cx.new(|_| RowListProbe { count: 1 }).into_element()
        });
        let natural = cx.debug_bounds("github-row").unwrap().size.height;
        let _ = cx.draw(point(px(0.), px(0.)), size(px(320.), px(600.)), |_, cx| {
            cx.new(|_| RowListProbe { count: 40 }).into_element()
        });
        let row = cx.debug_bounds("github-row").unwrap();
        let title = cx.debug_bounds("github-row-title").unwrap();
        assert_eq!(
            row.size.height, natural,
            "an overflowing list shrank its rows"
        );
        assert!(title.bottom() <= row.bottom(), "{title:?} {row:?}");
    }

    #[test]
    fn github_titles_are_flattened_to_one_line() {
        assert_eq!(single_line("Fix  the\nflaky\ttest "), "Fix the flaky test");
        assert_eq!(single_line("\n\n"), "");
        assert_eq!(single_line("already one line"), "already one line");
    }

    #[derive(Clone, Copy)]
    enum GithubToolbarKind {
        Issues,
        Pulls,
    }

    struct GithubToolbarProbe {
        panel: Entity<GitPanel>,
        kind: GithubToolbarKind,
    }

    impl Render for GithubToolbarProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let toolbar = self.panel.update(cx, |panel, cx| {
                let theme = *theme::get(cx);
                match self.kind {
                    GithubToolbarKind::Issues => panel.issue_filter_bar(theme, cx),
                    GithubToolbarKind::Pulls => panel.pr_filter_bar(theme, cx),
                }
            });
            div().w_full().child(toolbar)
        }
    }

    #[gpui::test]
    fn wide_github_filters_share_one_row_with_search(cx: &mut gpui::TestAppContext) {
        for (tab, kind) in [
            (GitTab::Issues, GithubToolbarKind::Issues),
            (GitTab::Pulls, GithubToolbarKind::Pulls),
        ] {
            let cx = cx.add_empty_window();
            let panel = cx.update(|_, cx| {
                cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit));
                cx.new(GitPanel::new)
            });
            panel.update(cx, |panel, _| {
                panel.tab = tab;
                panel.gh_authenticated = true;
                panel.page_width = px(1440.);
                panel.github_list_width = px(460.);
            });
            let _ = cx.draw(point(px(0.), px(0.)), size(px(458.), px(480.)), |_, cx| {
                cx.new(|_| GithubToolbarProbe { panel, kind })
                    .into_element()
            });
            let states = cx.debug_bounds("github-filter-states").unwrap();
            let search = cx.debug_bounds("github-search-field").unwrap();
            assert!(states.right() <= search.left() && states.bottom() > search.top());
            assert!(search.size.width >= px(120.));
            assert!(cx.debug_bounds("github-create").is_none());
        }
    }

    /// Every tool stays inside its pane, with wrapping reserved for whole
    /// controls rather than clipped search text or an unreachable Create.
    #[gpui::test]
    fn github_toolbars_fit_narrow_and_wide_panes(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        panel.update(cx, |panel, _| {
            panel.issue_filter.label =
                Some("a-repository-label-long-enough-to-exercise-the-picker-cap".into());
        });
        let cx = cx.add_empty_window();
        for width in [240., 320., 420., 680.] {
            for kind in [GithubToolbarKind::Issues, GithubToolbarKind::Pulls] {
                panel.update(cx, |panel, _| {
                    // One pane: at this width the page has no split, so the
                    // list is the page and the toolbar sees its full width.
                    panel.page_width = px(width);
                    panel.github_list_width = px(width);
                });
                let _ = cx.draw(point(px(0.), px(0.)), size(px(width), px(480.)), |_, cx| {
                    cx.new(|_| GithubToolbarProbe {
                        panel: panel.clone(),
                        kind,
                    })
                    .into_element()
                });
                let bar = cx.debug_bounds("github-filter-bar").unwrap();
                let states = cx.debug_bounds("github-filter-states").unwrap();
                let tools = cx.debug_bounds("github-filter-tools").unwrap();
                let search = cx.debug_bounds("github-search-field").unwrap();
                let create = cx.debug_bounds("github-create").unwrap();
                assert!(bar.size.width <= px(width), "width {width}: {bar:?}");
                assert!(states.size.width <= bar.size.width, "{states:?} {bar:?}");
                assert!(search.right() <= tools.right(), "{search:?} {tools:?}");
                // The field owns the row's spare width: it is wide enough for
                // a readable query at the narrowest pane the split allows, so
                // its placeholder never reads as a fragment.
                assert!(
                    search.size.width >= px(120.),
                    "width {width}: {search:?} is too narrow"
                );
                assert!(create.right() <= tools.right(), "{create:?} {tools:?}");
                assert!(create.bottom() <= tools.bottom(), "{create:?} {tools:?}");
            }
        }
    }

    #[gpui::test]
    fn github_menu_groups_account_and_pull(cx: &mut gpui::TestAppContext) {
        let theme = Theme::for_id(crate::theme::ThemeId::Orbit);
        cx.update(|cx| cx.set_global(theme));
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        let cx = cx.add_empty_window();
        struct MenuProbe(Entity<GitPanel>);
        impl Render for MenuProbe {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let theme = *theme::get(cx);
                self.0.update(cx, |panel, cx| panel.github_menu_section(theme, cx).unwrap())
            }
        }
        panel.update(cx, |panel, cx| {
            assert!(panel.github_menu_section(theme, cx).is_none());
            panel.gh_user = Some(github_user("imrj05"));
            panel.branch = Some("feature".into());
            panel.ahead_behind = Some((0, 0));
            panel.branch_pull = Some(None);
        });
        let section = cx.update(|_, cx| cx.new(|_| MenuProbe(panel)));
        let _ = cx.draw(
            point(px(0.), px(0.)),
            size(px(360.), px(200.)),
            move |_, _| div().w_full().flex().flex_col().child(section),
        );
        let account = cx.debug_bounds("git-menu-account").unwrap();
        let pull = cx.debug_bounds("git-menu-pull").unwrap();
        assert!(account.bottom() <= pull.top());
        assert_eq!(account.left(), pull.left());
        for row in [account, pull] {
            assert!((row.size.height - picker::entry_height(&theme)).abs() <= px(1.));
        }
    }

    fn github_user(login: &str) -> gh::GhUser {
        gh::GhUser {
            login: login.into(),
            name: None,
            avatar_url: None,
        }
    }

    fn github_label(name: &str, color: &str) -> gh::GhLabel {
        gh::GhLabel {
            name: name.into(),
            color: color.into(),
            description: None,
        }
    }

    #[derive(Clone)]
    enum GithubDetailFixture {
        Issue(Box<gh::GhIssue>),
        Pull(Box<gh::GhPull>),
    }

    struct GithubDetailProbe {
        panel: Entity<GitPanel>,
        fixture: GithubDetailFixture,
    }

    impl Render for GithubDetailProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.panel.update(cx, |panel, cx| {
                let theme = *theme::get(cx);
                match &self.fixture {
                    GithubDetailFixture::Issue(issue) => {
                        panel.issue_detail_view(issue.as_ref(), theme, cx)
                    }
                    GithubDetailFixture::Pull(pull) => {
                        panel.pr_detail_view(pull.as_ref(), theme, cx)
                    }
                }
            })
        }
    }

    /// The bounded identity stays above the single document scroll surface.
    #[gpui::test]
    fn github_details_keep_header_and_content_inside_the_pane(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        let issue = gh::GhIssue {
            number: 148,
            title: "A detailed issue title that wraps across lines without crowding its actions or metadata".into(),
            state: "OPEN".into(),
            body: "## Summary\n\nThe whole Markdown description remains readable.\n\n- one\n- two\n\n```rust\nfn example() {}\n```".into(),
            author: github_user("a-long-author-login"),
            labels: vec![
                github_label("bug", "d73a4a"),
                github_label("a-long-label-that-wraps-as-a-badge", "0e8a16"),
            ],
            assignees: vec![github_user("reviewer")],
            comments: vec![gh::GhComment {
                author: Some(github_user("commenter")),
                body: "A **complete** comment with its author and time.".into(),
                created_at: "2026-01-02T00:00:00Z".into(),
                url: String::new(),
            }],
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-02T00:00:00Z".into(),
            url: "https://github.com/orbit/a-repository-with-a-long-name/issues/148".into(),
        };
        let pull = gh::GhPull {
            number: 149,
            title: "A detailed pull request title that wraps without covering checks, branches or actions".into(),
            state: "OPEN".into(),
            is_draft: true,
            body: "## Changes\n\nDescription, checks and files all retain their own sections.".into(),
            author: github_user("pull-author"),
            labels: vec![github_label("ready-for-review", "0e8a16")],
            review_decision: Some("REVIEW_REQUIRED".into()),
            mergeable: Some("MERGEABLE".into()),
            merge_state_status: Some("CLEAN".into()),
            head_ref: "feature/a-long-but-readable-head-branch".into(),
            base_ref: "main".into(),
            checks: vec![gh::GhCheck {
                name: "macOS / build and test / a-long-check-name".into(),
                status: "COMPLETED".into(),
                conclusion: "SUCCESS".into(),
                details_url: "https://example.com/check".into(),
                ..Default::default()
            }],
            additions: 24,
            deletions: 4,
            changed_files: 1,
            auto_merge: None,
            head_oid: String::new(),
            assignees: Vec::new(),
            review_requests: Vec::new(),
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-02T00:00:00Z".into(),
            url: "https://github.com/orbit/a-repository-with-a-long-name/pull/149".into(),
            comments: vec![gh::GhComment {
                author: Some(github_user("commenter")),
                body: "A PR comment.".into(),
                created_at: "2026-01-02T00:00:00Z".into(),
                url: String::new(),
            }],
            reviews: Vec::new(),
            commits: vec![gh::GhPullCommit {
                headline: "Keep the complete commit headline readable".into(),
                oid: "0123456789abcdef".into(),
                authors: vec![github_user("pull-author")],
            }],
            files: vec![gh::GhPullFile {
                path: "crates/orbit-pi/src/a-long-directory-name/file.rs".into(),
                additions: 24,
                deletions: 4,
                change_type: "MODIFIED".into(),
            }],
        };
        // Ensure every viewport has enough document to scroll the metadata away.
        let mut issue = issue;
        issue.body = issue.body.repeat(10);
        let mut pull = pull;
        pull.body = pull.body.repeat(10);
        let mut long_issue = issue.clone();
        long_issue.title = "An exceptionally long title stays bounded in the header ".repeat(40);
        let mut long_pull = pull.clone();
        long_pull.title = long_issue.title.clone();
        let cx = cx.add_empty_window();
        for (width, height) in [
            (400., 320.),
            (400., 720.),
            (560., 720.),
            (760., 720.),
            (1200., 720.),
        ] {
            for fixture in [
                GithubDetailFixture::Issue(Box::new(issue.clone())),
                GithubDetailFixture::Pull(Box::new(pull.clone())),
                GithubDetailFixture::Issue(Box::new(long_issue.clone())),
                GithubDetailFixture::Pull(Box::new(long_pull.clone())),
            ] {
                let is_pr = matches!(fixture, GithubDetailFixture::Pull(_));
                let probe = cx.update(|_, cx| {
                    cx.new(|_| GithubDetailProbe {
                        panel: panel.clone(),
                        fixture: fixture.clone(),
                    })
                });
                let draw = |cx: &mut gpui::VisualTestContext| {
                    let _ = cx.draw(
                        point(px(0.), px(0.)),
                        size(px(width), px(height)),
                        |_, _| {
                            div()
                                .w(px(width))
                                .h(px(height))
                                .flex()
                                .flex_col()
                                .child(probe.clone())
                        },
                    );
                };
                draw(cx);
                let header = cx.debug_bounds("github-detail-header").unwrap();
                let back = cx.debug_bounds("github-detail-back");
                let pinned = cx.debug_bounds("github-detail-pinned-title").unwrap();
                let eyebrow = cx.debug_bounds("github-detail-eyebrow").unwrap();
                assert!(cx.debug_bounds("github-detail-title").is_none());
                let scroll = cx.debug_bounds("github-detail-scroll").unwrap();
                let description = cx.debug_bounds("github-description").unwrap();
                let agent_action = cx
                    .debug_bounds(if is_pr {
                        "github-pr-agent-action"
                    } else {
                        "github-issue-agent-action"
                    })
                    .unwrap();
                assert!(
                    agent_action.right() <= scroll.right(),
                    "{agent_action:?} {header:?}"
                );
                assert!(header.size.width <= px(width), "width {width}: {header:?}");
                // Back and the header title share one line in narrow views;
                // the wide PR split shows the list so it has no back button.
                if let Some(back) = back {
                    assert!(back.right() <= pinned.left(), "{back:?} {pinned:?}");
                    assert_eq!(
                        back.top() + back.size.height / 2.,
                        pinned.top() + pinned.size.height / 2.,
                        "{back:?} {pinned:?}"
                    );
                    let theme = Theme::for_id(crate::theme::ThemeId::Orbit);
                    assert_eq!(
                        back.left()
                            + (ButtonSize::Default.height(&theme)
                                - ButtonSize::Default.icon_size().px(&theme))
                                / 2.,
                        description.left()
                    );
                } else {
                    // The wide split has no back arrow; the title sits on the
                    // same content edge as the document below it.
                    assert_eq!(pinned.left(), description.left());
                }
                assert!(pinned.right() <= scroll.right(), "{pinned:?} {scroll:?}");
                assert_eq!(eyebrow.left(), description.left());
                assert!(eyebrow.right() <= scroll.right(), "{eyebrow:?} {scroll:?}");
                assert!(header.bottom() <= scroll.top(), "{header:?} {scroll:?}");
                assert!(
                    scroll.size.height > px(height / 2.),
                    "height {height}: {scroll:?}"
                );
                assert!(
                    description.left() >= scroll.left(),
                    "{description:?} {scroll:?}"
                );
                assert!(
                    description.right() <= scroll.right(),
                    "{description:?} {scroll:?}"
                );
                let comment = cx.debug_bounds("github-comment").unwrap();
                assert!(comment.right() <= scroll.right(), "{comment:?} {scroll:?}");
                cx.simulate_event(gpui::ScrollEvent {
                    position: point(
                        scroll.left() + scroll.size.width / 2.,
                        scroll.top() + px(30.),
                    ),
                    delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-80.))),
                    ..Default::default()
                });
                draw(cx);
                let pinned_after = cx.debug_bounds("github-detail-pinned-title").unwrap();
                let eyebrow_after = cx.debug_bounds("github-detail-eyebrow").unwrap();
                assert_eq!(pinned.top(), pinned_after.top());
                assert!(eyebrow_after.top() < eyebrow.top(), "document must scroll at {width}x{height}, pr={is_pr}: {eyebrow:?} -> {eyebrow_after:?}");
                cx.simulate_event(gpui::ScrollEvent {
                    position: point(
                        scroll.left() + scroll.size.width / 2.,
                        scroll.top() + px(30.),
                    ),
                    delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-1000.))),
                    ..Default::default()
                });
                draw(cx);
                assert_eq!(
                    pinned.top(),
                    cx.debug_bounds("github-detail-pinned-title").unwrap().top()
                );
                assert_eq!(
                    header.size.height,
                    cx.debug_bounds("github-detail-header").unwrap().size.height
                );
                assert!(cx.debug_bounds("github-detail-title").is_none());
                if let Some(eyebrow) = cx.debug_bounds("github-detail-eyebrow") {
                    assert!(
                        eyebrow.bottom() <= scroll.top(),
                        "metadata should scroll away: {eyebrow:?} {scroll:?}"
                    );
                }
                if is_pr {
                    let summary = cx.debug_bounds("github-pr-summary").unwrap();
                    assert!(summary.right() <= scroll.right(), "{summary:?} {scroll:?}");
                    for selector in ["github-checks", "github-commits", "github-files"] {
                        let section = cx.debug_bounds(selector).unwrap();
                        assert!(
                            section.right() <= scroll.right(),
                            "{selector}: {section:?} {scroll:?}"
                        );
                    }
                }
            }
        }
    }

    /// The Git page as the app hosts it: a feature card in the main row.
    struct GitPageProbe(Entity<GitPanel>);

    impl Render for GitPageProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = *theme::get(cx);
            div().size_full().flex().flex_col().child(
                div().flex_1().min_h_0().w_full().flex().relative().child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .pl(DynamicSpacing::Base12.px(&theme))
                        .child(
                            div()
                                .size_full()
                                .flex()
                                .flex_col()
                                .overflow_hidden()
                                .border_1()
                                .child(self.0.clone()),
                        ),
                ),
            )
        }
    }

    struct TopBarProbe(Entity<GitPanel>);

    impl Render for TopBarProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = *theme::get(cx);
            self.0
                .update(cx, |panel, cx| panel.top_bar_trailing(theme, cx))
        }
    }

    /// Actions shows a Refresh button, so its arrow reports the read; the other
    /// tabs refresh from the "…" menu and keep the top bar's spinner.
    #[gpui::test]
    fn one_wait_gets_one_indicator(cx: &mut gpui::TestAppContext) {
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        panel.update(cx, |panel, _| {
            panel.gh_authenticated = true;
            panel.page_width = px(1200.);
            panel.runs_loading = true;
            panel.issues_loading = true;
            panel.tab = GitTab::Issues;
            assert!(panel.header_spinner());
            panel.tab = GitTab::Actions;
            assert!(panel.tab_loading() && !panel.header_spinner());
            // A narrow page has no Refresh button, so the spinner stays.
            panel.page_width = px(900.);
            assert!(panel.header_spinner());
            panel.page_width = px(1200.);
            // A fetch or push is not what that button reports.
            panel.network_step = GitAction::Pull.first_step();
            assert!(panel.header_spinner());
        });
    }

    /// The bar and the "…" menu offer the same four actions, enabled by the
    /// same rule, and the bar still fits when it is narrow.
    #[gpui::test]
    fn the_top_bar_and_its_menu_offer_fetch_pull_push_and_sync(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        panel.update(cx, |panel, _| {
            panel.has_remote = true;
            panel.branch = Some("feature/a-rather-long-branch-name-here".into());
            panel.ahead_behind = Some((3, 2));
            panel.branch_more_open = true;
            let enabled = |panel: &GitPanel| panel.transfers().map(|t| t.enabled);
            assert_eq!(enabled(panel), [true; 4]);
            // Sync starts with a fetch, so neither starts during one.
            panel.network_step = Some(git::NetworkStep::Fetching);
            assert_eq!(enabled(panel), [false, true, true, false]);
            panel.pending = Some(GitAction::Push);
            assert_eq!(enabled(panel), [false; 4]);
            panel.pending = None;
            panel.network_step = None;
            panel.has_remote = false;
            assert_eq!(enabled(panel), [false; 4]);
            panel.has_remote = true;
        });
        let cx = cx.add_empty_window();
        // The title beside the bar leaves it this much at each page width.
        for (page, room, labelled) in [
            (720., 480., false),
            (1070., 696., false),
            (1075., 701., true),
        ] {
            panel.update(cx, |panel, _| panel.page_width = px(page));
            let probe = cx.update(|_, cx| cx.new(|_| TopBarProbe(panel.clone())));
            cx.draw(point(px(0.), px(0.)), size(px(page), px(600.)), |_, _| {
                div().size_full().flex().items_start().child(probe)
            });
            let bar = cx.debug_bounds("git-top-bar-trailing").unwrap();
            assert!(bar.size.width <= px(room), "{page}: {bar:?}");
            for name in ["fetch", "pull", "push", "sync"] {
                let button: &'static str = format!("git-top-{name}").leak();
                let row: &'static str = format!("git-more-{name}").leak();
                let button = cx.debug_bounds(button).expect("a button");
                assert_eq!(button.size.width > px(40.), labelled, "{name} at {page}");
                assert!(cx.debug_bounds(row).is_some(), "{name} is in the menu");
            }
        }
    }

    /// A branch is listed under Recent and again under Local. GPUI panics on a
    /// repeated id while assistive technology is connected, so the top bar's
    /// menus are drawn with it on.
    #[gpui::test]
    fn the_top_bar_menus_give_every_row_its_own_id(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        panel.update(cx, |panel, _| {
            panel.has_remote = true;
            panel.branch = Some("main".into());
            panel.recent_branches = vec!["main".into(), "feature".into()];
            panel.branches = ["main", "feature"]
                .map(|name| git::BranchEntry {
                    name: name.into(),
                    commit_date: None,
                })
                .into();
        });
        let (_, cx) = cx.add_window_view(|_, _| TopBarProbe(panel.clone()));
        cx.simulate_accessibility_activation();
        for branches in [true, false] {
            for has_remote in [true, false] {
                panel.update(cx, |panel, _| {
                    panel.has_remote = has_remote;
                    panel.branch_menu_open = branches;
                    panel.branch_more_open = !branches;
                });
                cx.update(|window, _| window.refresh());
                cx.run_until_parked();
                let tree = cx.update(|window, _| window.debug_a11y_tree_json()).unwrap();
                let shown = if branches { "feature" } else { "Refresh" };
                assert!(tree.contains(shown), "the menu is open");
            }
        }
    }

    /// Issue #231: a running network action says what it is doing.
    #[gpui::test]
    fn the_top_bar_names_the_running_network_step(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        let cx = cx.add_empty_window();
        let mut shown = |step: Option<git::NetworkStep>| {
            panel.update(cx, |panel, _| panel.network_step = step);
            let probe = cx.update(|_, cx| cx.new(|_| TopBarProbe(panel.clone())));
            cx.draw(point(px(0.), px(0.)), size(px(1200.), px(48.)), |_, _| {
                div().size_full().child(probe)
            });
            cx.debug_bounds("git-top-status").is_some()
        };
        assert!(!shown(None));
        for action in [GitAction::Sync, GitAction::Pull, GitAction::Push] {
            assert!(shown(action.first_step()), "{action:?}");
        }
        assert!(!shown(GitAction::Commit.first_step()));
    }

    /// The real page paints the title in its fixed header at every scroll
    /// position, in single and split layouts on both tabs. Long titles retain
    /// their words and end in `…` rather than painting a lone ellipsis.
    #[gpui::test]
    fn github_detail_pinned_title_paints_its_text_on_the_git_page(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        // Fits every width below: headless text advances 0.6em per character, and
        // the wide issue view sets its title at 21px beside a 240px rail.
        let short = "Can Orbit invoke pi on a remote server?";
        let long =
            "chore(deps): bump the cargo group across 1 directory with 11 updates ".repeat(4);
        let long = long.trim_end();
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        let cx = cx.add_empty_window();
        for tab in [GitTab::Issues, GitTab::Pulls] {
            for title in [short, long] {
                panel.update(cx, |panel, _| {
                    panel.open = true;
                    panel.tab = tab;
                    panel.gh_installed = true;
                    panel.gh_authenticated = true;
                    panel.issue_detail = Some(gh::GhIssue {
                        number: 123,
                        title: title.into(),
                        state: "OPEN".into(),
                        body: "As the title states.\n\n".repeat(40),
                        author: github_user("vimbackground"),
                        labels: Vec::new(),
                        assignees: Vec::new(),
                        comments: Vec::new(),
                        created_at: "2026-01-01T00:00:00Z".into(),
                        updated_at: "2026-01-02T00:00:00Z".into(),
                        url: "https://github.com/imrj05/orbit/issues/123".into(),
                    });
                    panel.pr_detail = Some(gh::GhPull {
                        number: 121,
                        title: title.into(),
                        state: "OPEN".into(),
                        is_draft: false,
                        body: "Bumps the cargo group.\n\n".repeat(40),
                        author: github_user("app/dependabot"),
                        labels: Vec::new(),
                        review_decision: Some("REVIEW_REQUIRED".into()),
                        mergeable: Some("MERGEABLE".into()),
                        merge_state_status: Some("BLOCKED".into()),
                        head_ref: "dependabot/cargo/cargo-29041ad6f9".into(),
                        base_ref: "main".into(),
                        checks: Vec::new(),
                        additions: 110,
                        deletions: 108,
                        changed_files: 2,
                        auto_merge: None,
                        head_oid: String::new(),
                        assignees: Vec::new(),
                        review_requests: Vec::new(),
                        created_at: "2026-01-01T00:00:00Z".into(),
                        updated_at: "2026-01-02T00:00:00Z".into(),
                        url: "https://github.com/imrj05/orbit/pull/121".into(),
                        comments: Vec::new(),
                        reviews: Vec::new(),
                        commits: Vec::new(),
                        files: Vec::new(),
                    });
                });
                for width in [760., 1400., 1440.] {
                    panel.update(cx, |panel, cx| panel.set_review_width(px(width - 14.), cx));
                    let probe = cx.update(|_, cx| cx.new(|_| GitPageProbe(panel.clone())));
                    let draw = |cx: &mut gpui::VisualTestContext| {
                        let probe = probe.clone();
                        let _ = cx.draw(
                            point(px(0.), px(0.)),
                            size(px(width), px(if width == 1440. { 900. } else { 640. })),
                            move |_, _| div().size_full().child(probe),
                        );
                    };
                    draw(cx);
                    let header = cx.debug_bounds("github-detail-header").unwrap();
                    let back = cx.debug_bounds("github-detail-back");
                    let pinned = cx.debug_bounds("github-detail-pinned-title").unwrap();
                    let scroll = cx.debug_bounds("github-detail-scroll").unwrap();
                    let eyebrow = cx.debug_bounds("github-detail-eyebrow").unwrap();
                    assert!(cx.debug_bounds("github-detail-title").is_none());
                    if width >= 1400. {
                        assert!(back.is_none());
                    } else {
                        let back = back.unwrap();
                        assert!(back.right() <= pinned.left());
                    }
                    assert!(pinned.right() <= header.right());
                    assert!(header.bottom() <= scroll.top());
                    if tab == GitTab::Issues && width == 1440. {
                        let rail = cx.debug_bounds("github-issue-rail").unwrap();
                        let composer = cx.debug_bounds("github-issue-composer").unwrap();
                        assert_eq!(rail.size.width, px(240.));
                        assert_eq!(composer.left(), scroll.left());
                        assert_eq!(composer.right(), scroll.right());
                        assert!(scroll.bottom() <= composer.top());
                        assert!(composer.right() < rail.left());
                    }
                    let painted_title = || {
                        PINNED_TITLE_PAINTED
                            .with(|slot| slot.borrow().clone())
                            .expect("pinned title rendered")
                            .borrow()
                            .to_string()
                    };
                    let painted = painted_title();
                    let context = format!("{tab:?} at {width}: {painted:?}");
                    if title == short {
                        assert_eq!(painted, title, "{context}");
                    } else {
                        let kept = painted.strip_suffix('\u{2026}').expect(&context);
                        assert!(kept.len() > 20 && title.starts_with(kept), "{context}");
                    }
                    cx.simulate_event(gpui::ScrollEvent {
                        position: point(
                            scroll.left() + scroll.size.width / 2.,
                            scroll.top() + px(30.),
                        ),
                        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-400.))),
                        ..Default::default()
                    });
                    draw(cx);
                    assert!(
                        cx.debug_bounds("github-detail-eyebrow")
                            .is_none_or(|after| after.top() < eyebrow.top()),
                        "{context}"
                    );
                    assert_eq!(cx.debug_bounds("github-detail-header").unwrap(), header);
                    assert_eq!(
                        cx.debug_bounds("github-detail-pinned-title").unwrap(),
                        pinned
                    );
                    assert_eq!(painted_title(), painted, "{context}");
                    // Returning to the top leaves the same title in place.
                    cx.simulate_event(gpui::ScrollEvent {
                        position: point(
                            scroll.left() + scroll.size.width / 2.,
                            scroll.top() + px(30.),
                        ),
                        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(400.))),
                        ..Default::default()
                    });
                    draw(cx);
                    assert_eq!(
                        cx.debug_bounds("github-detail-pinned-title").unwrap(),
                        pinned
                    );
                    assert_eq!(painted_title(), painted, "{context}");
                }
            }
        }
    }

    struct PullsPageProbe(Entity<GitPanel>);

    impl Render for PullsPageProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.0
                .update(cx, |panel, cx| panel.pulls_tab(*theme::get(cx), cx))
        }
    }

    #[gpui::test]
    fn wide_pull_sections_switch_without_moving_the_merge_footer(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        let mut pull: gh::GhPull = serde_json::from_value(serde_json::json!({
            "number": 212, "title": "Workbench layout", "state": "OPEN",
            "author": {"login": "author"}, "headRefName": "workbench", "baseRefName": "main",
            "body": "Details", "changedFiles": 1, "files": [{"path": "src/main.rs"}],
            "mergeStateStatus": "UNSTABLE", "statusCheckRollup": [{"name": "CI", "conclusion": "FAILURE"}]
        })).unwrap();
        assert!(
            !pull_merge_blocked(&pull),
            "a failing check may be optional"
        );
        pull.merge_state_status = Some("BLOCKED".into());
        assert!(pull_merge_blocked(&pull));
        let (_panel, cx) = cx.add_window_view(|_, cx| {
            let mut panel = GitPanel::new(cx);
            panel.open = true;
            panel.tab = GitTab::Pulls;
            panel.gh_installed = true;
            panel.gh_authenticated = true;
            panel.page_width = px(1440.);
            panel.github_list_width = px(460.);
            panel.selected_pr = Some(pull.number);
            panel.pulls = vec![pull.clone()];
            panel.pr_detail = Some(pull);
            panel
        });
        cx.simulate_resize(size(px(1440.), px(900.)));
        cx.run_until_parked();
        let list = cx.debug_bounds("github-split-list").unwrap();
        let detail = cx.debug_bounds("github-split-detail").unwrap();
        let header = cx.debug_bounds("github-detail-header").unwrap();
        let footer = cx.debug_bounds("github-pr-footer").unwrap();
        assert_eq!(list.size.width, px(460.));
        assert_eq!(detail.size.width, px(956.));
        assert_eq!(header.size.width, px(954.));
        assert_eq!(footer.size.width, px(914.));
        assert!(cx.debug_bounds("github-detail-back").is_none());
        assert!(cx.debug_bounds("github-detail-scroll").unwrap().bottom() <= footer.top());
        assert!(cx.debug_bounds("github-checks").is_some());
        for (tab, content) in [
            ("git-pr-files", "github-files"),
            ("git-pr-conversation", "github-description"),
            ("git-pr-checks", "github-checks"),
        ] {
            let at = cx.debug_bounds(tab).unwrap().center();
            cx.simulate_mouse_move(at, None, gpui::Modifiers::none());
            cx.simulate_click(at, gpui::Modifiers::none());
            cx.run_until_parked();
            assert!(cx.debug_bounds(content).is_some(), "{tab}");
            assert_eq!(cx.debug_bounds("github-pr-footer").unwrap(), footer);
        }
    }

    #[gpui::test]
    fn pull_summary_survives_a_detail_request_failure(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        panel.update(cx, |panel, _| {
            panel.gh_installed = true;
            panel.gh_authenticated = true;
            panel.page_width = px(1000.);
            panel.pulls = vec![gh::GhPull {
                number: 113,
                title: "List data keeps the summary visible".into(),
                state: "OPEN".into(),
                is_draft: false,
                body: String::new(),
                author: github_user("dependabot[bot]"),
                labels: vec![github_label("dependencies", "0366d6")],
                review_decision: Some("REVIEW_REQUIRED".into()),
                mergeable: Some("MERGEABLE".into()),
                merge_state_status: Some("BEHIND".into()),
                head_ref: "dependabot/cargo/updates".into(),
                base_ref: "main".into(),
                checks: vec![gh::GhCheck {
                    name: "CI / build".into(),
                    status: "IN_PROGRESS".into(),
                    ..Default::default()
                }],
                additions: 93,
                deletions: 103,
                changed_files: 2,
                auto_merge: None,
                head_oid: String::new(),
                assignees: Vec::new(),
                review_requests: Vec::new(),
                created_at: "2026-01-01T00:00:00Z".into(),
                updated_at: "2026-01-02T00:00:00Z".into(),
                url: "https://github.com/orbit/app/pull/113".into(),
                comments: Vec::new(),
                reviews: Vec::new(),
                commits: Vec::new(),
                files: Vec::new(),
            }];
            panel.selected_pr = Some(113);
            panel.pr_detail = None;
            panel.pr_detail_error = Some("detail request failed".into());
        });
        let cx = cx.add_empty_window();
        let _ = cx.draw(point(px(0.), px(0.)), size(px(1000.), px(640.)), |_, cx| {
            cx.new(|_| PullsPageProbe(panel.clone())).into_element()
        });
        assert!(cx.debug_bounds("github-detail-pinned-title").is_some());
        assert!(cx.debug_bounds("github-pr-summary").is_some());
        assert!(cx.debug_bounds("github-merge-state").is_some());
        assert!(cx.debug_bounds("github-detail-error").is_some());
        assert!(
            cx.debug_bounds("github-description").is_none(),
            "an unknown description must not be replaced by an empty one"
        );
        assert_eq!(
            cx.update(|_, cx| panel.read(cx).selected_pull().map(|pull| pull.number)),
            Some(113)
        );
    }

    struct GithubSplitProbe(Entity<GitPanel>);

    impl Render for GithubSplitProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.0.update(cx, |panel, cx| {
                panel.github_split(
                    div().into_any_element(),
                    Some(div().into_any_element()),
                    *theme::get(cx),
                    cx,
                )
            })
        }
    }

    #[gpui::test]
    fn github_split_gives_detail_the_remaining_width(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::for_id(crate::theme::ThemeId::Orbit)));
        let panel = cx.update(|cx| cx.new(GitPanel::new));
        panel.update(cx, |panel, _| {
            panel.page_width = px(1000.);
            panel.github_list_width = px(GITHUB_LIST_DEFAULT_W);
        });
        let cx = cx.add_empty_window();
        let _ = cx.draw(point(px(0.), px(0.)), size(px(1000.), px(600.)), |_, cx| {
            cx.new(|_| GithubSplitProbe(panel.clone())).into_element()
        });
        let list = cx.debug_bounds("github-split-list").unwrap();
        let handle = cx.debug_bounds("github-split-handle").unwrap();
        let detail = cx.debug_bounds("github-split-detail").unwrap();
        assert_eq!(list.size.width, px(460.));
        assert_eq!(handle.size.width, px(GITHUB_LIST_HANDLE_W));
        assert_eq!(
            detail.size.width,
            px(1000. - GITHUB_LIST_DEFAULT_W - GITHUB_LIST_HANDLE_W - GITHUB_PAGE_GUTTERS)
        );
        // Two cards inset by the page gutter, the handle filling the gap
        // between them.
        assert_eq!(list.left(), px(GITHUB_PAGE_GUTTERS / 2.));
        assert_eq!(detail.right(), px(1000. - GITHUB_PAGE_GUTTERS / 2.));
        assert_eq!(list.right(), handle.left());
        assert_eq!(handle.right(), detail.left());
    }

    /// The pure drag arithmetic: a pointer delta moves the pane, but a push
    /// against a page-clamped edge reports no movement so the stored preference
    /// survives.
    #[test]
    fn github_list_drag_respects_clamped_edges() {
        assert_eq!(
            dragged_github_list_pane_width(px(1000.), px(320.), px(320.), px(323.), px(383.)),
            Some(px(380.))
        );
        // At 800 the pane is held at 376; pushing right cannot move it.
        assert_eq!(
            dragged_github_list_pane_width(px(800.), px(420.), px(376.), px(376.), px(426.)),
            None
        );
        // Pulling left does move it, so that becomes the new preference.
        assert_eq!(
            dragged_github_list_pane_width(px(800.), px(420.), px(376.), px(376.), px(375.)),
            Some(px(375.))
        );
    }

    /// Release writes the settled width, but a click or a push against a
    /// clamped edge writes nothing, and an out-of-range value never reaches the
    /// store.
    #[test]
    fn github_list_width_persists_only_after_a_moved_drag() {
        let moved = GithubListDrag {
            origin_width: px(320.),
            origin_x: px(320.),
            moved: true,
        };
        let still = GithubListDrag {
            moved: false,
            ..moved
        };
        assert_eq!(
            github_list_width_to_persist(Some(&moved), px(380.)),
            Some(380.)
        );
        assert_eq!(github_list_width_to_persist(Some(&still), px(380.)), None);
        assert_eq!(github_list_width_to_persist(None, px(380.)), None);
        assert_eq!(
            github_list_width_to_persist(Some(&moved), px(GITHUB_LIST_MAX_W + 1.)),
            None
        );
    }

    /// The list pane's own clamp: never narrower than it can render, never wider
    /// than the detail pane's reserve allows, whatever a stored value says.
    #[test]
    fn github_list_width_is_clamped_to_its_bounds_and_the_detail_reserve() {
        // A width the user picked survives a page that can afford it.
        assert_eq!(github_list_pane_width(px(1400.), px(320.)), px(320.));
        // The ceiling is the panel maximum, or page - 400 when that is smaller.
        assert_eq!(github_list_pane_width(px(1400.), px(600.)), px(460.));
        // 800 - (400 detail + 8 gutter + 16 page gutters) leaves 376.
        assert_eq!(github_list_pane_width(px(800.), px(420.)), px(376.));
        assert_eq!(github_list_pane_width(px(824.), px(420.)), px(400.));
        // The floor holds even when the page cannot afford the detail reserve.
        assert_eq!(github_list_pane_width(px(700.), px(100.)), px(240.));
        assert_eq!(github_list_pane_width(px(0.), px(320.)), px(240.));
        // The preferred Cape width yields to the detail reserve.
        assert_eq!(
            github_list_pane_width(px(800.), px(GITHUB_LIST_DEFAULT_W)),
            px(376.)
        );
    }

    #[test]
    fn github_item_repository_requires_owner_and_repo() {
        assert_eq!(
            github_repo("https://github.com/orbit/app/issues/42"),
            Some("orbit/app")
        );
        assert_eq!(
            github_repo("https://enterprise.example/team/repo/pull/8"),
            Some("team/repo")
        );
        assert_eq!(github_repo(""), None);
        assert_eq!(github_repo("https://github.com/owner//issues/1"), None);
    }

    #[test]
    fn github_split_respects_available_page_width() {
        assert!(!split_github_view(px(0.)));
        assert!(!split_github_view(px(799.)));
        assert!(split_github_view(px(800.)));
        assert!(split_github_view(px(1200.)));
    }

    #[test]
    fn issue_prompt_names_the_branch_and_clips_long_bodies() {
        let issue = gh::GhIssue {
            number: 12,
            title: "Crash on start".into(),
            url: "https://github.com/o/r/issues/12".into(),
            body: "x".repeat(super::ISSUE_BODY_BYTES + 10),
            ..serde_json::from_str(
                r#"{"number":12,"title":"","state":"OPEN","author":{"login":"a"}}"#,
            )
            .unwrap()
        };
        let prompt = super::issue_prompt(&issue, Some("12-crash-on-start"));
        assert!(prompt.starts_with("Work on GitHub issue #12: Crash on start"));
        assert!(prompt.contains("`12-crash-on-start`"));
        assert!(prompt.contains("[… cut: 10 more bytes]"));
        assert!(!super::issue_prompt(&issue, None).contains("You are on branch"));
    }

    #[test]
    fn address_comments_prompt_lists_each_thread_with_its_place() {
        let threads = vec![gh::ReviewThread {
            path: "src/a.rs".into(),
            line: Some(4),
            comments: vec![("rev".into(), "Rename this".into())],
        }];
        let prompt =
            super::address_comments_prompt("https://github.com/o/r/pull/3", "feat", &threads);
        assert!(prompt.contains("## 1. src/a.rs:4"));
        assert!(prompt.contains("@rev: Rename this"));
        assert!(prompt.contains("`feat`"));
    }

    #[test]
    fn fix_checks_prompt_carries_each_failed_log_and_the_rest_by_name() {
        let prompt = super::fix_checks_prompt(
            "https://github.com/o/r/pull/7",
            "feat/x",
            &[("build".into(), "error[E0308]: mismatched types\n".into())],
            &["external-ci".into()],
        );
        assert!(prompt.contains("https://github.com/o/r/pull/7"));
        assert!(prompt.contains("`feat/x`"));
        assert!(prompt.contains("## Failed check: build"));
        assert!(prompt.contains("```\nerror[E0308]: mismatched types\n```"));
        assert!(prompt.contains("no log available here: external-ci."));
        let no_others = super::fix_checks_prompt("u", "b", &[], &[]);
        assert!(!no_others.contains("no log available"));
    }

    #[test]
    fn repo_summary_tip_puts_the_description_above_the_facts() {
        let repo = gh::GhRepo {
            name_with_owner: "o/r".into(),
            description: Some("  A workbench  ".into()),
            visibility: "PRIVATE".into(),
            forks: 2,
            language: Some(gh::GhNamed {
                name: "Rust".into(),
            }),
            default_branch: Some(gh::GhNamed {
                name: "main".into(),
            }),
            ..Default::default()
        };
        let tip = super::repo_summary_tip(&repo);
        let (description, facts) = tip.split_once('\n').expect("two lines");
        assert_eq!(description, "A workbench");
        assert!(facts.contains("Rust"), "{facts}");
        assert!(facts.contains("main"), "{facts}");
        let bare = gh::GhRepo {
            visibility: "PUBLIC".into(),
            ..Default::default()
        };
        assert!(!super::repo_summary_tip(&bare).contains('\n'));
    }

    /// A pull request row says how its checks and review stand, checks
    /// first; a request with neither says nothing rather than a false state.
    #[test]
    fn a_pull_row_states_its_checks_then_its_review() {
        let theme = Theme::for_id(crate::theme::ThemeId::Orbit);
        let pull = |checks: &str, review: &str| -> gh::GhPull {
            serde_json::from_str(&format!(
                r#"{{"number": 212, "title": "Workbench layout zones", "state": "OPEN",
                    "isDraft": false, "author": {{"login": "imrj05"}},
                    "headRefName": "feat/workbench-layout-zones", "baseRefName": "main",
                    "statusCheckRollup": [{checks}], "reviewDecision": {review},
                    "createdAt": "", "updatedAt": "", "url": ""}}"#
            ))
            .expect("a gh pr list item")
        };
        let failing = pull(
            r#"{"name": "build", "status": "COMPLETED", "conclusion": "FAILURE"}"#,
            r#""REVIEW_REQUIRED""#,
        );
        let statuses = pull_row_statuses(&failing, theme);
        assert_eq!(
            statuses
                .iter()
                .map(|(label, _)| label.as_str())
                .collect::<Vec<_>>(),
            [tr!("git_panel.checks_failed"), tr!("git_panel.review_required")]
        );
        assert_eq!(statuses[0].1, theme.error);
        assert!(pull_row_statuses(&pull("", "null"), theme).is_empty());
    }

    #[test]
    fn review_decisions_have_words() {
        assert!(super::review_decision_label(Some("APPROVED")).is_some());
        assert!(super::review_decision_label(Some("CHANGES_REQUESTED")).is_some());
        assert!(super::review_decision_label(Some("REVIEW_REQUIRED")).is_some());
        assert_eq!(super::review_decision_label(Some("")), None);
        assert_eq!(super::review_decision_label(None), None);
    }

    #[test]
    fn bar_actions_follow_git_state() {
        // Uncommitted changes → commit actions (regardless of unpushed commits).
        assert_eq!(
            bar_actions(true, 0, true, true, 0, true),
            BarActions::Commit
        );
        assert_eq!(
            bar_actions(true, 3, true, true, 0, true),
            BarActions::Commit
        );
        // Clean with unpushed commits → Push.
        assert_eq!(
            bar_actions(false, 2, true, true, 0, true),
            BarActions::Push { publish: false }
        );
        // Clean, no upstream, has commits → Publish branch.
        assert_eq!(
            bar_actions(false, 0, false, true, 0, true),
            BarActions::Push { publish: true }
        );
        // Clean, in sync → up to date.
        assert_eq!(
            bar_actions(false, 0, true, true, 0, true),
            BarActions::UpToDate
        );
        // Clean, behind → Pull with the behind count.
        assert_eq!(
            bar_actions(false, 0, true, true, 4, true),
            BarActions::Pull { behind: 4 }
        );
        // Clean but diverged (ahead and behind) → Merge, not a doomed push.
        assert_eq!(
            bar_actions(false, 2, true, true, 3, true),
            BarActions::Merge { behind: 3 }
        );
        // Empty repo (no commits, no upstream) is not a publish.
        assert_eq!(
            bar_actions(false, 0, false, false, 0, true),
            BarActions::UpToDate
        );
        // Clean with commits but no remote at all → Publish to GitHub, never a
        // push to an `origin` that does not exist.
        assert_eq!(
            bar_actions(false, 0, false, true, 0, false),
            BarActions::PublishGithub
        );
        // Uncommitted changes still lead with Commit; an empty repository with
        // no remote has nothing to publish yet.
        assert_eq!(
            bar_actions(true, 0, false, true, 0, false),
            BarActions::Commit
        );
        assert_eq!(
            bar_actions(false, 0, false, false, 0, false),
            BarActions::UpToDate
        );
    }

    #[test]
    fn commit_model_rows_pin_the_session_option_and_filter_the_catalog() {
        let models = vec![
            ModelEntry {
                id: "qwen3-coder".into(),
                name: "Qwen3 Coder".into(),
                provider: "ollama".into(),
                context_window: Some(128_000),
                thinking_levels: Vec::new(),
            },
            ModelEntry {
                id: "claude-sonnet-4-5".into(),
                name: "Claude Sonnet 4.5".into(),
                provider: "anthropic".into(),
                context_window: Some(200_000),
                thinking_levels: Vec::new(),
            },
        ];
        // "Follow the session model" is always reachable, at row 0, so a
        // search can never hide the way back to the session model.
        assert_eq!(commit_model_rows(&models, ""), vec![None, Some(0), Some(1)]);
        assert_eq!(commit_model_rows(&models, "ollama"), vec![None, Some(0)]);
        assert_eq!(commit_model_rows(&models, "claude"), vec![None, Some(1)]);
        assert_eq!(commit_model_rows(&models, "anthropic"), vec![None, Some(1)]);
        assert_eq!(commit_model_rows(&models, "missing"), vec![None]);
    }

    #[test]
    fn commit_card_tallies_checks_and_counts_unknown_as_running() {
        let check = |conclusion: &str, status: &str| gh::GhCheck {
            name: "ci".into(),
            conclusion: conclusion.into(),
            status: status.into(),
            ..gh::GhCheck::default()
        };
        let checks = [
            check("SUCCESS", "COMPLETED"),
            check("SUCCESS", "COMPLETED"),
            check("FAILURE", "COMPLETED"),
            check("", "IN_PROGRESS"),
            check("SKIPPED", "COMPLETED"),
            check("", ""),
        ];
        assert_eq!(
            check_tally(&checks),
            CheckTally {
                passed: 2,
                failed: 1,
                pending: 2,
                skipped: 1
            }
        );
        assert_eq!(check_tally(&[]), CheckTally::default());
    }

    #[test]
    fn commit_card_absolute_time_keeps_unparseable_input() {
        assert_eq!(absolute_time("not a date"), "not a date");
        let shown = absolute_time("2026-11-19T10:05:00+00:00");
        assert!(shown.contains("2026"), "{shown}");
    }

    #[test]
    fn avatar_url_prefers_noreply_email_login() {
        // The noreply login wins even when the display name is a valid handle.
        assert_eq!(
            github_avatar_url("someone", "12345+real-login@users.noreply.github.com"),
            Some("https://github.com/real-login.png?size=48".into())
        );
        // A display name with spaces no longer hides the login in the email.
        assert_eq!(
            github_avatar_url(
                "Rajeshwar Kashyap",
                "76556671+imrj05@users.noreply.github.com"
            ),
            Some("https://github.com/imrj05.png?size=48".into())
        );
        // Legacy noreply addresses carry the login as the whole local part.
        assert_eq!(
            github_avatar_url("Ada Lovelace", "adal@users.noreply.github.com"),
            Some("https://github.com/adal.png?size=48".into())
        );
    }

    #[test]
    fn avatar_url_falls_back_to_handle_shaped_name() {
        // No usable email → a handle-shaped name is still a candidate.
        assert_eq!(
            github_avatar_url("work-rjkashyap", "work@example.com"),
            Some("https://github.com/work-rjkashyap.png?size=48".into())
        );
        // A real name and a non-noreply address resolve to no photo.
        assert_eq!(github_avatar_url("Ada Lovelace", "ada@example.com"), None);
        // Invalid handle shapes are rejected rather than 404-ing on the forge.
        assert_eq!(github_avatar_url("-bad-", ""), None);
        assert_eq!(github_avatar_url("a--b", ""), None);
    }

    #[test]
    fn avatar_url_uses_email_login_override() {
        // A personal (non-noreply) address resolves through the override map,
        // so historical commits show the real photo instead of the monogram.
        let overrides = HashMap::from([(
            "work.rjkashyap05@gmail.com".to_string(),
            "imrj05".to_string(),
        )]);
        assert_eq!(
            resolve_github_login(
                "Rajeshwar Kashyap",
                "work.rjkashyap05@gmail.com",
                &overrides
            ),
            Some("imrj05".into())
        );
        // The map is consulted case-insensitively and wins over the heuristic.
        assert_eq!(
            resolve_github_login(
                "Rajeshwar Kashyap",
                " Work.RJKashyap05@Gmail.com ",
                &overrides
            ),
            Some("imrj05".into())
        );
        // Without an entry, the heuristic decides as before.
        assert_eq!(
            resolve_github_login("Ada Lovelace", "ada@example.com", &overrides),
            None
        );
    }
}
