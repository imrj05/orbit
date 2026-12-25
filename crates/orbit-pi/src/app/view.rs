use super::format::*;
use super::session::{SESSION_DETAILS_MAX_W, SESSION_DETAILS_MIN_W, SESSION_DETAILS_W};
use super::sidebar::*;
use super::*;
use crate::ui::a11y::{announcer, A11yExt};
use crate::motion::Lifted;
use crate::ui::button::{Button, ButtonVariant};
use crate::ui::prelude::*;
use crate::ui::style::text::{section_count, section_label};

use crate::commands::{self, CommandId};
use crate::motion::Hover;
use crate::ui::button::{IconButton};
use crate::ui::chip::{ChipButton, ChipStyle};
use crate::ui::choice::{ChoiceMark, ChoiceRow};
use crate::ui::menu::menu_hint;
use crate::ui::popover::{popover_list, PopoverExt};
use crate::ui::resize::{resize_handle, ResizeAxis, ResizeLook};
use crate::ui::row::option_row;
use crate::ui::status_bar::{status_button, status_message, StatusBar};
use gpui::StyledText;

use crate::theme::tokens::{
    button, context_menu, input, looping, panel, picker, ButtonSize, DynamicSpacing, IconSize,
    Radius, TextSize, BORDER_WIDTH,
};
use crate::theme::Tone;
use crate::ui::button::navigation_icon_button;
use crate::ui::style::surface::SurfaceExt;
use crate::widgets as ext_widgets;
use crate::workspace_mark::{self, WorkspaceMark};

/// Height of a page's top bar. The new-task
/// backdrop is offset by it, so the picture starts below the title exactly
/// where it always has — this is the one value the two must agree on.
pub(super) const TOP_BAR_H: f32 = 48.;

/// The composer input's shortest area, padding included: two lines of text.
const COMPOSER_INPUT_MIN_H: f32 = 76.;
/// What the model, thinking and send half of the toolbar needs before it may
/// share a line with the mode icons on a narrow column.
const COMPOSER_SEND_MIN_W: f32 = 200.;
/// The window height from which the new-task page fits a menu under its
/// composer.
const CONTEXT_MENU_ROOM_H: f32 = 700.;
/// Widest the project picker gets on the context row.
const PROJECT_CHIP_MAX_W: f32 = 220.;

/// How far the workspace card's content sits in from the window: the gutter
/// plus the card's 1px outline (D31).
pub(super) fn card_inset(theme: &Theme) -> Pixels {
    DynamicSpacing::Base08.px(theme) + crate::theme::tokens::BORDER_WIDTH
}

/// The header row's centre line, from the window's top edge. The top bar is
/// inside the card, so everything that shares its row from outside the card
/// (the OS window buttons, the left controls, the sidebar's wordmark) is
/// centred on this line rather than in a bar starting at the window's edge.
pub(super) fn header_center(theme: &Theme) -> Pixels {
    card_inset(theme) + px(TOP_BAR_H / 2.)
}

/// Leading inset that clears the OS window buttons in the titlebar row: the
/// macOS traffic lights when the titlebar is transparent, or a plain edge
/// inset where the system titlebar holds them (see
/// [`platform::titlebar_options`]). The sidebar's drag strip and the main top
/// bar share it so the window's left controls never ride into the OS buttons.
pub(super) const TRAFFIC_LIGHT_CLEARANCE: f32 = platform::WINDOW_CONTROLS_CLEARANCE;

/// Space between the titlebar's left controls. Set to the same 8px the right
/// cluster spaces its chips with (`gap_2`), so the two ends of the bar share
/// one rhythm — a bare 2px let bordered chips read as one crowded block.
const TITLEBAR_CONTROLS_GAP: f32 = 8.;

/// Breathing room between the OS window buttons and the first titlebar
/// control. The traffic-light clearance alone ended flush against them, which
/// made the app's own controls read as part of the caption; the lead gives
/// the overlay its own left margin.
pub(super) const TITLEBAR_CONTROLS_LEAD: f32 = 12.;

/// Combined width of the titlebar's left controls (toggle + history) as laid
/// out by [`OrbitApp::titlebar_left_controls`]: three [`HEADER_CTRL_H`] boxes,
/// two [`TITLEBAR_CONTROLS_GAP`] gaps, and the trailing 6px gap.
pub(super) const TITLEBAR_CONTROLS_W: f32 = HEADER_CTRL_H * 3. + TITLEBAR_CONTROLS_GAP * 2. + 6.;

/// Space between the controls and the session title while the sidebar is
/// collapsed. The cluster's own trailing 6px pad is inside
/// [`TITLEBAR_CONTROLS_W`], so this is what actually separates the last chip
/// from the title — without it the two sit flush once the sidebar stops
/// providing the separation.
pub(super) const TITLEBAR_TITLE_GAP: f32 = 8.;

/// Where the main top bar's content starts when the sidebar is collapsed: past
/// the traffic lights, the controls' lead margin, the (overlaid) window
/// controls, and the gap that keeps the title off them.
pub(super) const TITLEBAR_LEADING: f32 =
    TRAFFIC_LIGHT_CLEARANCE + TITLEBAR_CONTROLS_LEAD + TITLEBAR_CONTROLS_W + TITLEBAR_TITLE_GAP;

/// Space kept between the last titlebar control and the sidebar's right edge
/// while the controls are right-aligned inside the sidebar's strip. The
/// sidebar's 6px resize handle lives against that edge, so the pad keeps the
/// chips off it (and off the sidebar's rounded boundary).
pub(super) const SIDEBAR_EDGE_PAD: f32 = 6.;
/// Width of the wordmark in the sidebar's titlebar drag strip.
pub(super) const SIDEBAR_WORDMARK_W: f32 = 60.;

/// Where the titlebar's left controls sit. While the sidebar is open they
/// right-align inside its strip — [`SIDEBAR_EDGE_PAD`] off the column's right
/// edge, so they ride both a resize drag and the open/close slide. Collapsed,
/// there is no column to hug and the chips fall back to the fixed lead past
/// the OS window buttons.
///
/// Windows is the exception: it has no OS buttons on the left at all — the app
/// paints the caption itself, at the window's right
/// ([`platform::draws_window_controls`]) — so the cluster left-aligns on the
/// fixed lead whether the sidebar is open or not, the way a Windows app's own
/// titlebar controls sit. Nothing else changes there: the lead still clears
/// the window edge, and the wordmark sits after the controls in the drag strip.
/// The debug recorder's live chip: `REC · 128` while a capture runs, nothing
/// when it does not. Debug builds only.
#[cfg(debug_assertions)]
fn perf_recording_chip(theme: &Theme) -> Option<AnyElement> {
    crate::perf::is_active().then(|| {
        let frames = crate::perf::sample_count();
        div()
            .flex_none()
            .h(px(20.))
            .px(px(6.))
            .rounded(button::RADIUS.px(theme))
            .border_1()
            .border_color(theme.accent_text.opacity(0.4))
            .bg(theme.accent_text.opacity(0.12))
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(TextSize::XSmall.px(theme))
            .font_family(theme::code_font_family())
            .text_color(theme.accent_text)
            .child(format!("REC · {frames}"))
            .into_any_element()
    })
}

pub(super) fn titlebar_controls_left(sidebar_visible: bool, sidebar_width: f32) -> f32 {
    if sidebar_visible && !cfg!(windows) {
        sidebar_width - TITLEBAR_CONTROLS_W - SIDEBAR_EDGE_PAD
    } else {
        TRAFFIC_LIGHT_CLEARANCE + TITLEBAR_CONTROLS_LEAD
    }
}

/// Wrap a feature page (Files / Git / Usage) in the card the main column shows
/// below the shared top bar: the card gutter from the sidebar and the window's
/// bottom edge (and its right edge when no dock follows — a dock brings its
/// own), rounded corners, a hairline, and a clipped body. Keeps the top bar
/// and the session context in place instead of swapping the whole column for
/// an edge-to-edge page.
/// A page under the shared top bar: Files, Git, Usage, Worktrees, or the
/// expanded terminal. `page` names the destination for the entrance's identity
/// (`motion::arrive`) — two different pages must never share one animation
/// clock, or the second would inherit the first's finished fade.
fn feature_card(
    theme: Theme,
    body: AnyElement,
    page: &'static str,
    corners: crate::ui::style::surface::corners::CardCorners,
) -> AnyElement {
    div()
        .flex_1()
        .min_h_0()
        // A flex item's minimum width defaults to its content's: without this
        // a page with a wide intrinsic row (the Files tab strip) refuses to
        // shrink and pushes the right dock past the window edge.
        .min_w_0()
        .w_full()
        // Flat and flush, like the sidebar: no gutter and no corner; one
        // hairline where the page meets the top bar.
        .child(
            // Over a full-window wallpaper the card is glass and the page
            // inside paints `page_canvas` (clear), so the frost shows; only
            // the surface is translucent, never its text or controls.
            div()
                .size_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .round_card_corners(&theme, corners)
                .page_card(
                    &theme,
                    crate::ui::style::surface::PaneEdge::Top,
                    // The entrance fades the page *inside* a card that is
                    // already there: the canvas stays opaque, so nothing flashes
                    // the wallpaper through the swap.
                    crate::motion::arrive(
                        div()
                            .size_full()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .bg(theme.page_canvas())
                            .round_card_corners(&theme, corners)
                            .child(body),
                        page,
                        &theme,
                        crate::theme::tokens::Motion::Layout,
                    ),
                ),
        )
        .into_any_element()
}

/// The Access and Workflow mode picker popups share one width.
const MODE_POPUP_W: f32 = 300.;

/// Page content kept clear above the terminal panel — the transcript *and*
/// the composer, which sits between them. Dragging the panel's top edge to the
/// top of the window must not collapse the conversation behind the input.
const TERMINAL_MAIN_RESERVE: f32 = 320.;

/// An invisible layer over its `relative()` parent that writes the parent's
/// top edge (window coordinates) into `top` each time it lays out.
///
/// The composer's picker reads it to cap its height: gpui's `anchored` cannot
/// size a menu, only snap one that does not fit back into the window, which
/// slides it over the trigger. Measuring in prepaint costs no extra frame,
/// because the chip has laid out on every frame before the picker opens.
fn record_top(top: std::rc::Rc<std::cell::Cell<Option<Pixels>>>) -> impl IntoElement {
    gpui::canvas(
        move |bounds, _, _| top.set(Some(bounds.origin.y)),
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// The sidebar toggle's glyph: its panel is filled while the sidebar is on
/// screen and hollow while it is not.
pub(super) fn sidebar_toggle_icon(shown: bool) -> &'static str {
    if shown {
        "icons/sidebar-toggle.svg"
    } else {
        "icons/sidebar-toggle-hidden.svg"
    }
}

/// The side-panel toggle's glyph, [`sidebar_toggle_icon`] mirrored.
pub(super) fn side_panel_toggle_icon(shown: bool) -> &'static str {
    if shown {
        "icons/sidebar-toggle-right.svg"
    } else {
        "icons/sidebar-toggle-right-hidden.svg"
    }
}

/// Whether the sessions sidebar is on screen. The user's toggle is the first
/// word, but a full-window surface (Settings) overrides it — the panel stays
/// mounted and simply does not paint. In a narrow window `visible` is already
/// the panel over the page (`OrbitApp::active_sidebar_visible`).
pub(super) fn sidebar_shows(visible: bool, settings_open: bool) -> bool {
    visible && !settings_open
}

impl Render for OrbitApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Cleared here and set again only where the new-task backdrop is drawn,
        // so a frame that covers it (Settings, a feature page) stops the
        // heartbeat repainting for a field nobody can see.
        self.backdrop_live = false;
        // Land in the arrangement the user left: sizes (read when each panel
        // was built), open panels, sidebar visibility, collapsed groups. It
        // needs a window — opening the terminal spawns a shell — so the restore
        // waits for the first frame instead of running in `new`.
        // Debug builds only: a capture started from `tick` has no window, so the
        // frame hook is armed here, on the first frame after it starts.
        #[cfg(debug_assertions)]
        crate::perf::ensure_armed(window);
        if !self.layout_restored {
            self.layout_restored = true;
            self.apply_stored_arrangement(window, cx);
        }
        // Preview frames the live computer-use view replaced: their GPU
        // textures go now, while there is a window to release them from.
        // The band says it is shown again when this frame builds it.
        #[cfg(target_os = "macos")]
        {
            self.drop_retired_previews(window);
            self.computer_band_shown.set(false);
        }
        if self.session_branch_ready {
            self.session_branch_ready = false;
            self.open_rewind_picker(window, cx);
        }
        // A clicked banner asks for the window; bring it forward on the frame
        // that follows the click (macOS activates the app, but a minimized
        // window would otherwise stay behind).
        if self.activate_window_pending {
            self.activate_window_pending = false;
            window.activate_window();
        }
        // Model / thinking choices are fixed for the duration of a turn. A
        // picker left open when a run begins is dropped so its list cannot
        // still change the model mid-turn; the chips render disabled.
        if self.is_running() {
            self.close_model_selector(window, cx);
        }
        let theme = *theme::get(cx);
        let chat_status = self
            .status_voice
            .update(self.current_session_path.as_deref(), self.execution.status());
        let toast_status = self.toasts.spoken();
        // Warm or refresh the wallpaper cache before the tree is built. The
        // call is a no-op while a load is in flight and when the cache key is
        // current; image work itself runs on the background executor.
        self.ensure_wallpaper(cx);
        // Diagram layout sizes node boxes from shaped text, and the markdown
        // renderer it runs inside has no `window`; hand it the text system for
        // the duration of this frame.
        crate::mermaid::install(window);
        // Sessions the sidebar lists, plus a placeholder for the open one
        // when its file is not on disk yet. Apply every filter (archived,
        // search, attention queue) before building rows so their indices
        // match the sessions rendered and navigated;
        // unfiltered sessions still drive the workspace status glyphs.
        let all_sessions = self.sidebar_sessions();
        let archived_set: HashSet<PathBuf> = crate::archive::all().paths();
        let mut sidebar_sessions = filter_sidebar_sessions(
            all_sessions.clone(),
            self.sidebar_archived_filter,
            &archived_set,
            &self.sidebar_query,
        );
        self.retain_sidebar_attention(&mut sidebar_sessions);
        // A pinned session leads its project group; the sidebar sorts and
        // marks pinned rows from this snapshot (Orbit-owned state).
        let mut pinned_set = crate::pins::all().paths();
        pinned_set.extend(crate::remote_session_meta::pinned_keys());
        let pinned: Rc<HashSet<PathBuf>> = Rc::new(pinned_set);
        // Archived sessions, from the Orbit-owned set — rows in "show
        // archived" mode wear a small archive glyph.
        let archived_paths: Rc<HashSet<PathBuf>> = Rc::new(archived_set);
        // Flat lists, including search results, name each row's workspace.
        let show_workspace =
            self.sidebar_group_by == SidebarGroupBy::OneList || self.sidebar_flat();
        let show_first_message = self.sidebar_show_first_message;
        let show_updated = self.sidebar_show_updated;
        let show_shortcuts = self.sidebar_shortcut_hints;
        // Parked (background) sessions mid-run: they beat an open group's cap,
        // light a collapsed group's header lane, and drive the running loader.
        let running_paths: Rc<HashSet<PathBuf>> = Rc::new(
            self.lives
                .iter()
                .filter(|(_, parked)| parked.busy)
                .map(|(path, _)| path.clone())
                .collect(),
        );
        // Per-workspace glyph: the user's mark icon when set, otherwise a
        // folder status (current / running / archived-only / idle).
        let running_workspaces: HashSet<PathBuf> = filter_archived(
            all_sessions.clone(),
            self.sidebar_archived_filter,
            &archived_paths,
        )
        .iter()
        .filter(|session| running_paths.contains(&session.path))
        .map(|session| session.cwd.clone())
        .collect();
        let archived_only_workspaces: HashSet<PathBuf> = {
            let mut totals: HashMap<PathBuf, (usize, usize)> = HashMap::new();
            for session in &all_sessions {
                let entry = totals.entry(session.cwd.clone()).or_insert((0, 0));
                entry.0 += 1;
                if archived_paths.contains(&session.path) {
                    entry.1 += 1;
                }
            }
            totals
                .into_iter()
                .filter(|(_, (total, archived))| *total > 0 && total == archived)
                .map(|(workspace, _)| workspace)
                .collect()
        };
        let workspace_icons: Rc<HashMap<PathBuf, gpui::SharedString>> = Rc::new(
            self.workspaces
                .iter()
                .map(|workspace| {
                    let mark = self
                        .workspace_marks
                        .get(workspace)
                        .cloned()
                        .unwrap_or_default();
                    let status = if Some(workspace.as_path()) == self.current_workspace.as_deref() {
                        workspace_mark::WorkspaceStatus::Current
                    } else if running_workspaces.contains(workspace) {
                        workspace_mark::WorkspaceStatus::Running
                    } else if archived_only_workspaces.contains(workspace) {
                        workspace_mark::WorkspaceStatus::Archived
                    } else {
                        workspace_mark::WorkspaceStatus::Idle
                    };
                    (
                        workspace.clone(),
                        workspace_mark::resolved_icon_path(&mark, status),
                    )
                })
                .collect(),
        );
        let (side_rows, listed_sessions) = self.sidebar_rows_with_count(&sidebar_sessions, &pinned);
        let side_rows = Rc::new(side_rows);
        let old = self.sidebar_list.item_count();
        if old != side_rows.len() {
            self.sidebar_list.splice(0..old, side_rows.len());
        }
        // A row drag (issue #143): the state is cleared the moment the mouse
        // is up, so an insertion line can never outlive the drag that painted
        // it — including a release outside every drop target, which dispatches
        // no drop at all.
        if !cx.has_active_drag() {
            if self.project_drag.is_some() {
                self.project_drag = None;
            }
            if self.session_drag.is_some() {
                self.session_drag = None;
            }
        }
        let project_drag: Rc<Option<ProjectDragState>> = Rc::new(self.project_drag.clone());
        let session_drag: Rc<Option<SessionDragState>> = Rc::new(self.session_drag.clone());
        // Session rows are rearranged in the grouped list only: a flat list
        // and a search result set order by recency, and a row there has no
        // project block to sit in.
        let sessions_reorderable = self.sessions_reorderable();
        let sessions_data = Rc::new(sidebar_sessions);
        let active_path = Rc::new(
            self.current_session_path
                .clone()
                .filter(|_| self.remote.is_none()),
        );
        let session_menu = Rc::new(self.session_menu.clone());
        let workspace_menu = Rc::new(self.workspace_menu.clone());
        let sidebar_cursor = self.sidebar_cursor;
        let keyboard_card = !self.sidebar_sort_menu && !self.sidebar_show_menu;
        let this = cx.entity();
        // The open session's agent activity drives the sidebar's running
        // loader (parked runs come in via `running_paths` above).
        let agent_running = self.busy || self.transcript.is_streaming();
        // Every live process (running or warm-idle) — guards delete.
        // Per-workspace sidebar marks (icon + tint), read by every header row.
        let marks: Rc<HashMap<PathBuf, WorkspaceMark>> = Rc::new(self.workspace_marks.clone());
        // Branch per project, for the rows' metadata line. Fetched off-thread
        // (`refresh_sidebar_branches`); render only reads it.
        let branches: Rc<HashMap<PathBuf, crate::app::BranchLine>> =
            Rc::new(self.sidebar_branches.clone());
        let logos = Rc::new(self.sidebar_logos.clone());
        // Rows whose last turn settled while the user was elsewhere. The row
        // paints the mark; it never replaces a running / pin / archive glyph
        // (issue #83).
        let review_marks: Rc<HashMap<PathBuf, crate::app::ReviewMark>> =
            Rc::new(self.awaiting_review.clone());
        let session_statuses = Rc::new(self.sidebar_session_statuses());
        let attention_counts = self.attention_counts();
        let computer_marks = Rc::new(self.sidebar_computer_marks());
        // Pinned header for the expanded workspace group currently at the top
        // of the session list: it stays there while that group's own sessions
        // scroll, and the next group's header pushes it away (see
        // `sticky_sidebar_header`). Its row is rendered twice while pinned (the
        // real one scrolls under the overlay), so the pinned index also tells
        // the list to skip that row's workspace menu — the overlay owns the
        // single open popup.
        let sticky = sticky_sidebar_header(&self.sidebar_list, &side_rows);
        let sticky_ix = sticky.as_ref().map(|sticky| sticky.ix);
        let sticky_header = sticky.map(|sticky| {
            div()
                .absolute()
                .top(sticky.top_offset)
                .left_0()
                .w_full()
                // The rail under it frosts, so the band does too.
                .pane_sticky_frost(&theme, theme.surface)
                .child(render_side_row(
                    &side_rows,
                    &sessions_data,
                    active_path.as_deref(),
                    sticky.ix,
                    &this,
                    agent_running,
                    &running_paths,
                    &pinned,
                    &archived_paths,
                    show_workspace,
                    show_first_message,
                    show_updated,
                    show_shortcuts,
                    &marks,
                    &workspace_icons,
                    &logos,
                    &branches,
                    &review_marks,
                    &session_statuses,
                    &computer_marks,
                    session_menu.as_ref().as_ref(),
                    workspace_menu.as_ref().as_ref(),
                    // The overlay is a second paint of a header that already
                    // has a drop target: it never starts or accepts one.
                    &SidebarDragPaint::idle(),
                    sidebar_cursor == Some(sticky.ix),
                    self.session_card.as_deref(),
                    keyboard_card,
                    theme,
                ))
                .into_any_element()
        });

        let workspace_label = self.workspace_label();
        let review_workspace = self.remote.as_ref().map_or_else(
            || self.current_workspace.clone().or_else(|| std::env::current_dir().ok()),
            |host| Some(PathBuf::from(&host.dir)),
        );
        // The rail gates on the main area's width (872px transcript
        // container), which excludes the sessions sidebar when visible.
        let viewport = window.viewport_size();
        // What the width allows. Crossing a step drops the panel opened over the
        // page: it belongs to the narrow window it was opened in.
        let step = super::window_fit::Step::of(viewport.width);
        if step != self.window_step {
            self.window_step = step;
            self.sidebar_over = false;
        }
        // The right side pane is hidden while settings/onboarding own the
        // main area (same rule as the sessions sidebar).
        let pane_open = self.sidepane.read(cx).is_open();
        let pane_visible = pane_open
            && !self.settings_open
            && !self.usage_open
            && self.dependencies_ready();
        // Feature pages (Files / Git / Usage / Worktrees) own the main column, so a
        // full-page Review pane yields to the one that just opened rather than
        // covering it. `OrbitApp::chat_column_covered` (events.rs) answers the
        // same question for the review-mark bookkeeping — keep them in step.
        let viewer_open = self.active_viewer().read(cx).is_open();
        let feature_open = viewer_open || self.git_open || self.usage_open || self.worktrees_open;
        // A page that opens under a full-page Review pane gets the window
        // back; one that was already open does not block maximizing over it.
        if pane_visible
            && feature_open
            && !self.feature_open_last
            && self.sidepane.read(cx).is_full_width()
        {
            self.sidepane
                .update(cx, |pane, cx| pane.leave_full_width(cx));
        }
        self.feature_open_last = feature_open;
        // Expanding the Review pane hides the session view, but it opens the
        // sessions sidebar: switching sessions stays one click away while the
        // review owns the page. The sidebar snaps open with the pane rather
        // than sliding, so the session view never peeks through mid-slide.
        let pane_full = pane_visible && self.sidepane.read(cx).is_full_width();
        if pane_full
            && !self.pane_full_last
            && !self.sidebar_visible
            && !step.sidebar_floats()
        {
            self.sidebar_visible = true;
            // Settled, not slid: the slide would expose the session view through
            // the widening gap for its whole duration, and the reader asked for
            // the review, not for a look at the chat.
            crate::motion::panel::settle(crate::motion::panel::SIDEBAR, true);
        }
        self.pane_full_last = pane_full;
        let sidebar_shown = sidebar_shows(
            self.active_sidebar_visible(),
            self.settings_open,
        );
        // Beside the page it takes room; over it, none.
        let sidebar_beside = sidebar_shown && !step.sidebar_floats();

        // Bottom terminal panel. The chat branch is what renders it, so the
        // full-page surfaces (settings / Git / Usage) hide it by construction;
        // `terminal_visible` exists to stop a hidden shell requesting frames.
        // A full-page Review pane collapses the chat column, terminal
        // included, so it counts as hidden too.
        let terminal_visible = self.terminal_panel.read(cx).is_open()
            && !self.settings_open
            && !self.usage_open
            && !self.git_open
            && !self.worktrees_open
            && !pane_full;
        // The strip shortens before anything else gives way, and closes only
        // when not even its shortest height fits over the conversation.
        let terminal_room = viewport.height
            - card_inset(&theme) * 2.
            - px(TOP_BAR_H)
            - theme.ui_px(TERMINAL_MAIN_RESERVE);
        let terminal_fits = super::window_fit::terminal_height(
            self.terminal_panel.read(cx).wanted_height(),
            terminal_room,
        );
        self.terminal_panel.update(cx, |panel, _| {
            panel.set_ceiling(terminal_fits.unwrap_or(px(0.)));
        });
        // An expanded terminal is a page of its own, like Git or Usage: the
        // chat is skipped and the panel fills the card under the top bar. The
        // docks keep their place — it is the column, not the window.
        // `terminal_visible` already covers the surfaces that hide the panel.
        let terminal_full = terminal_visible && self.terminal_panel.read(cx).is_full_width();
        // The folder picker was sized when it opened; a resize or a dock
        // toggled while it is open must not leave it wider than the column it
        // hangs under, or narrower than it needs to be.
        if let Some(picker) = self.workspace_picker.clone() {
            let width =
                crate::workspace_picker::width_for_window(self.main_area_width(window, cx).into());
            picker.update(cx, |picker, cx| picker.set_width(width, cx));
        }
        // ── project panel (right dock) ── hidden while Settings owns the
        // window, like the sessions sidebar. Sync the workspace each render;
        // a change rebuilds the tree off-thread. The Explorer and the Review
        // pane are mutually exclusive right docks: while Review is open the
        // tree stays closed.
        let explorer_visible =
            self.project_panel.read(cx).is_open() && !self.settings_open && !pane_open;
        let explorer_width = if explorer_visible {
            self.project_panel.read(cx).width()
        } else {
            px(0.)
        };
        // ── session details (right dock) ── shares the slot with Review and
        // the Explorer; opening any one of them closes the others.
        self.session_details_ceiling = step.dock_ceiling(
            viewport.width
                - if sidebar_beside { self.sidebar_width } else { px(0.) }
                - card_inset(&theme) * 2.,
        );
        let details_width = self.session_details_width(cx);
        // ── Subagents (right dock) ── one entry per delegated child; it takes
        // the slot Review would, and borrows Review's width.
        let subagents_width = self.subagent_dock_width(cx);
        // The pane's ceiling. Full width takes the window beside the sidebar
        // and collapses the chat column; docked it leaves the conversation its
        // floor, and floating it leaves a strip of it in sight.
        let beside_sidebar =
            viewport.width - if sidebar_beside { self.sidebar_width } else { px(0.) };
        let pane_ceiling = if self.sidepane.read(cx).is_full_width() {
            beside_sidebar - explorer_width - details_width
        } else {
            step.dock_ceiling(beside_sidebar - card_inset(&theme) * 2.)
        };
        self.sidepane
            .update(cx, |pane, cx| pane.set_available_width(pane_ceiling, cx));
        // Read the pane's width after the ceiling update: a full-width pane
        // has just grown and this frame's layout must see it.
        let pane_width = if pane_visible {
            self.sidepane.read(cx).width()
        } else {
            px(0.)
        };
        let main_width = self.main_area_width(window, cx);
        // Git owns its gutters. Keep the workspace frame when sharing the
        // window with a dock or sidebar so their resize handles still align.
        let standalone_git = self.git_open
            && !self.settings_open
            && !self.setup_open
            && self.dependencies_ready()
            && !sidebar_beside
            && main_width == viewport.width;
        let git_width = if standalone_git {
            main_width
        } else {
            main_width
                - (DynamicSpacing::Base08.px(&theme) + crate::theme::tokens::BORDER_WIDTH) * 2.
        };
        self.git_panel.update(cx, |panel, cx| {
            panel.set_review_width(git_width.max(px(0.)), cx)
        });
        // The new-task page: no transcript yet. That one fact decides where the
        // composer sits, how wide it is, and whether the folder row above it
        // asks where the task runs (see `new_task`).
        let empty = self.transcript.is_empty() && self.queue.follow_up.is_empty();
        // Scale the wrapping threshold with the controls' UI size, so large
        // text cannot crowd Send or hide the mode controls.
        // The composer lines up with the messages: both take one width rule
        // against the panel they share, inside the workspace card.
        let panel_width = (main_width - card_inset(&theme) * 2.).max(px(0.));
        // A floating dock lies over the conversation, but the composer moves
        // clear of it while that leaves it usable.
        let floating_dock = if self.dock_floats(cx) {
            self.dock_width(cx)
        } else {
            px(0.)
        };
        let composer_room = super::window_fit::composer_beside_dock(panel_width, floating_dock);
        let covered = floating_dock > px(0.) && composer_room.is_none();
        if covered != self.covered_draft.is_some() {
            self.covered_draft = covered.then(|| self.input.read(cx).text());
        }
        let composer_clear = if covered { px(0.) } else { floating_dock };
        let composer_panel = panel_width - composer_clear;
        let page_column = f32::from(new_task::column_width(composer_panel));
        let session_column =
            f32::from(crate::transcript_view::conversation_width(composer_panel));
        let composer_compact = (if empty
            || self.new_task_settle_pending
            || new_task::settling(self.new_task_settle_at, &theme)
        {
            page_column
        } else {
            session_column
        }) < f32::from(theme.ui_px(600.));
        // The Usage page lays itself out against the real main-area width, so
        // its tables and grids never overflow the column it is given.
        if self.usage_open {
            let width = f32::from(panel_width);
            self.usage
                .update(cx, |page, cx| page.set_main_width(width, cx));
        }

        // ── top-bar right controls ──
        // When Review owns the right edge, or the chat column is tight, the
        // title and the chips collide. Compact the quota label (the window
        // name drops, the percentage stays).
        // The top bar spans the whole main area, so the docks do not squeeze
        // it — compact only when the main area itself is tight.
        let compact_chrome =
            f32::from(
                main_width
                    + if self.dock_floats(cx) {
                        px(0.)
                    } else {
                        explorer_width + pane_width + details_width + subagents_width
                    },
            ) < 720.;
        // While a feature card is open, its title moves up into the shared top
        // bar (see `GitPanel::top_bar_leading` / `UsagePage::top_bar_leading`);
        // the card's own chrome (branch selector, filters) stays with the view
        // it scopes.
        let git_leading = self.git_open.then(|| {
            self.git_panel
                .update(cx, |panel, cx| panel.top_bar_leading(theme, cx))
        });
        // Git's branch and sync controls sit at the bar's right, before the
        // shell's own controls (the Cape design's title row).
        let git_trailing = self.git_open.then(|| {
            self.git_panel
                .update(cx, |panel, cx| panel.top_bar_trailing(theme, cx))
        });
        let usage_leading = self.usage_open.then(|| {
            self.usage
                .update(cx, |page, cx| page.top_bar_leading(theme, cx))
        });
        let worktrees_leading = self
            .worktrees_open
            .then(|| self.worktrees_top_bar_leading(theme, cx));
        // The expanded shell is a page too, so its Back and title take the same
        // place in the bar (see `TerminalPanel::top_bar_leading`) — but only
        // while it actually owns the column: a Files page opened over it keeps
        // the bar's own leading.
        let terminal_leading = (terminal_full && !feature_open).then(|| {
            self.terminal_panel
                .update(cx, |panel, cx| panel.top_bar_leading(theme, cx))
        });
        let mut top_controls = div()
            .flex_none()
            // A long title ends before the first control, not against it.
            .ml(DynamicSpacing::Base08.px(&theme))
            .flex()
            .items_center()
            .gap_2();
        // The usage pill: MCP state when servers are configured, else the
        // provider quota. Hidden when there is neither, so the bar never shows
        // a fabricated value.
        top_controls = top_controls.children(self.render_quota_chip(compact_chrome, cx));
        // Session details — its own chip right after the usage meter. It
        // toggles the details panel in the right dock (see
        // `render_session_details_panel`).
        // A new task has no session to describe yet, so the chip waits for the
        // first message, like the panel it opens.
        top_controls = top_controls.children(
            self.session_has_details()
                .then(|| self.render_session_details_control(theme, cx)),
        );
        // Debug builds only: while a frame-time capture runs, the bar carries a
        // live count. It is the only feedback that proves frames are arriving —
        // a capture that samples nothing writes no report.
        #[cfg(debug_assertions)]
        {
            top_controls = top_controls.children(perf_recording_chip(&theme));
        }
        top_controls = top_controls.children(self.render_open_in_control(cx));
        // Subagents dock — appears once this session has opened a delegated
        // child, beside Review rather than inside it (#190).
        top_controls = top_controls.children(self.render_subagents_control(theme, cx));
        top_controls = top_controls
            .children(self.render_changes_control(theme, pane_visible, cx))
            .child(self.render_review_panel_control(theme, pane_visible, cx))
            // Terminal toggle — the bottom panel is a live surface a keystroke
            // away (⌘J), so it keeps its own chip beside Review rather than
            // hiding in a menu. See `render_terminal_control`.
            .child(self.render_terminal_control(theme, terminal_visible, cx))
            // Explorer — the project panel's own toggle, after the terminal's.
            .child(self.render_explorer_control(theme, explorer_visible, cx));

        // A blocking extension dialog owns the keyboard while it is open. Focus
        // it (or its text field) once, on the first frame it appears — `tick`
        // has no window to focus with.
        let dialog_layer = self.dialog.clone();
        if let Some(dialog) = &dialog_layer {
            if self.dialog_focus_pending {
                self.dialog_focus_pending = false;
                let focus = dialog.read(cx).focus_handle(cx);
                self.dialog_return_focus.capture(&focus, window, cx);
                window.focus(&focus, cx);
            }
        }
        // A custom-UI surface owns the keyboard while it is open; the newest
        // (top of the stack) takes focus, and closing the last hands focus back
        // to the composer so typing continues.
        if self.custom_ui_focus_pending {
            self.custom_ui_focus_pending = false;
            match self.custom_ui.last() {
                Some(ui) => window.focus(&ui.read(cx).focus_handle(cx), cx),
                None => window.focus(&self.input.read(cx).focus_handle(cx), cx),
            }
        }
        if std::mem::take(&mut self.approval_focus_return) {
            let opener = self.approval_return_focus.take();
            if self.approval_focus.is_focused(window) {
                self.return_focus(opener, window, cx);
            }
        }
        // The inline approval bar owns the keyboard the same way.
        if self.approval_focus_pending {
            self.approval_focus_pending = false;
            self.approval_return_focus
                .capture(&self.approval_focus, window, cx);
            window.focus(&self.approval_focus, cx);
        }
        // The app-control card owns the keyboard the same way.
        #[cfg(target_os = "macos")]
        self.sync_computer_access_focus(window, cx);
        // The rename/move field takes the keyboard when its dialog opens, and
        // hands it back on the first frame after the dialog is gone. Closing
        // runs through many paths (buttons, scrim, Escape, a finished move),
        // and this is the one place that sees all of them.
        if self.worktree_field_focus_pending {
            self.worktree_field_focus_pending = false;
            if matches!(
                self.worktree_dialog,
                Some(WorktreeDialog::Rename { .. } | WorktreeDialog::Move { .. })
            ) {
                let field = self.worktree_field_input.read(cx).focus_handle(cx);
                self.worktree_return_focus.capture(&field, window, cx);
                window.focus(&field, cx);
            }
        } else if self.worktree_dialog.is_none() {
            if let Some(opener) = self.worktree_return_focus.take() {
                self.return_focus(Some(opener), window, cx);
            }
        }
        // The update modal owns the keyboard (Escape dismisses) once open.
        if self.updater_dialog_focus_pending {
            self.updater_dialog_focus_pending = false;
            self.updater_return_focus
                .capture(&self.updater_dialog_focus, window, cx);
            window.focus(&self.updater_dialog_focus, cx);
        }
        // The inline ask panel owns the keyboard while it is open.
        if self.ask_focus_pending {
            self.ask_focus_pending = false;
            let focus = self.ask_focus.clone();
            window.focus(&focus, cx);
        }
        // The SSH password dialog takes the keyboard when it opens, and a
        // remote task started from a background check hands it to the
        // composer once the session is up.
        if self.remote_password_focus_pending {
            self.remote_password_focus_pending = false;
            if let Some(prompt) = &self.remote_password_prompt {
                let focus = prompt.input.read(cx).focus_handle(cx);
                self.remote_password_focus.open(&focus, window, cx);
            }
        }
        if self.project_trust_focus_pending {
            self.project_trust_focus_pending = false;
            if self.project_trust_prompt.is_some() {
                let focus = self.project_trust_focus.clone();
                self.project_trust_modal_focus.open(&focus, window, cx);
            }
        }
        // Each modal's opener gets the keyboard back on the first frame after
        // the modal is gone, however it closed. Runs before the composer
        // hand-off below so a remote task that just started still wins.
        // Settings paints four of them: closing Settings closes them too.
        let in_settings = self.settings_open;
        let closed = [
            self.mcp_editor_focus
                .closed(in_settings && self.mcp_editor.is_some()),
            self.remote_host_editor_focus
                .closed(in_settings && self.remote_host_editor.is_some()),
            self.account_editor_focus
                .closed(in_settings && self.account_editor.is_some()),
            self.remote_key_editor_focus
                .closed(in_settings && self.remote_key_editor.is_some()),
            self.server_clone_focus.closed(self.server_clone.is_some()),
            self.project_rename_focus
                .closed(self.project_rename.is_some()),
            self.session_rename_focus.closed(self.session_name_editing),
            self.remote_password_focus
                .closed(self.remote_password_prompt.is_some()),
            self.project_trust_modal_focus
                .closed(self.project_trust_prompt.is_some()),
        ];
        if let Some(opener) = closed.into_iter().flatten().last() {
            self.return_focus(opener, window, cx);
        }
        if self.composer_focus_pending
            && !self.session_name_editing
            && self.project_rename.is_none()
            && self.remote_password_prompt.is_none()
            && self.project_trust_prompt.is_none()
        {
            self.composer_focus_pending = false;
            window.focus(&self.input.read(cx).focus_handle(cx), cx);
        }
        // Settings → MCP hands the keyboard to the server list so ↑/↓ walk
        // the rows without a mouse.
        if self.mcp_focus_pending {
            self.mcp_focus_pending = false;
            if self.settings_open && self.settings_section == SettingsSection::Mcp {
                window.focus(&self.mcp_list_focus, cx);
            }
        }

        // The page that shows the living field: the new-task page, and nothing
        // over it. Only there does a treated wallpaper move; behind a chat,
        // Settings or a feature page it holds still, so reading and working
        // never pay for a field the page tint all but hides.
        let new_task_showing = empty
            && !self.settings_open
            && self.dependencies_ready()
            && !self.setup_open
            && !(feature_open || pane_full);
        let field_live = new_task_showing && self.window_active;

        // The workspace card's gutter (D31). Every drag that measures from a
        // window edge measures from inside the card's outline instead, so it
        // subtracts `card_inset`.
        let card_gap = DynamicSpacing::Base08.px(&theme);
        let today_spend = self.today_spend.current();
        // Where the card's panes start: the gutter plus its 1px outline.
        let card_inset = card_inset(&theme);
        // The lights are AppKit's, so they are told where the row is rather
        // than laid out with it. The gutter follows the interface density.
        #[cfg(target_os = "macos")]
        {
            let placed = (window.window_handle().window_id(), header_center(&theme));
            if self.traffic_lights_at != Some(placed) {
                self.traffic_lights_at = Some(placed);
                window.defer(cx, move |window, _| {
                    window.set_traffic_light_position(platform::traffic_light_position(placed.1));
                });
            }
        }
        // Which bottom corners of the card a page rounds: a page replaces the
        // chat column, terminal strip included, so only a dock beside it
        // takes a corner away. The docks are views of their own, so they
        // learn that the strip runs under them before they render.
        let dock_open = self.right_dock_open(cx);
        let page_corners = crate::ui::style::surface::corners::card_corners(
            crate::ui::style::surface::corners::CardPane::Main,
            dock_open,
            false,
        );
        crate::ui::style::surface::corners::set_terminal_docked(
            self.terminal_panel.read(cx).is_open()
                && terminal_fits.is_some()
                && !terminal_full
                && !feature_open
                && !pane_full,
        );

        // ── sidebar ── (hidden while the settings surface is open —
        // settings is a full-window surface with its own nav, like the
        // reference UI). The panel slides through `motion::panel::slide`: an
        // eased outer extent clips a fixed-width inner column, so the
        // content never reflows mid-slide. The titlebar row above is outside
        // the panel, so the controls hold their place while it moves.
        let rail: Option<AnyElement> = if self.settings_open {
            None
        } else {
            let open = sidebar_shown;
            let panel_w = f32::from(self.sidebar_width);
            let panel = div()
                .flex_none()
                .h_full()
                .overflow_hidden()
                // The rail is not a box (D31): square and flush with the
                // window, painted by the root behind it, so it needs no
                // fill of its own. Over a full-window wallpaper the root's
                // scrim dims the picture; the rail only frosts it.
                .when(theme.page_glass(), |panel| panel.frosted_pane(&theme))
                // Over the page there is text behind it, so it brings the
                // canvas with it.
                .when(step.sidebar_floats(), |panel| panel.bg(theme.background))
                .child(
                    div()
                        .id("sidebar")
                        .relative()
                        .w(self.sidebar_width)
                        .h_full()
                        .flex()
                        .flex_col()
                        // Keyboard navigation: while this column holds
                        // focus (⌘⇧B) the `Sidebar` context routes the
                        // arrows/Enter/Escape to the row cursor.
                        .track_focus(&self.sidebar_focus)
                        .key_context("Sidebar")
                        // The minimum sidebar width (272px) leaves the
                        // wordmark, OS buttons and overlaid controls
                        // clear of each other at its own lead.
                        .child(window_drag_region(
                            div().h(card_inset + px(TOP_BAR_H)).w_full().relative().child({
                                let controls_left = titlebar_controls_left(true, panel_w);
                                let mark_left = if cfg!(windows) {
                                    controls_left + TITLEBAR_CONTROLS_W + TITLEBAR_TITLE_GAP
                                } else {
                                    // A little breathing room past the traffic
                                    // lights: 80px clearance lands the wordmark
                                    // flush on their edge, so give it its own
                                    // margin like the controls' TITLEBAR_CONTROLS_LEAD.
                                    TRAFFIC_LIGHT_CLEARANCE + TITLEBAR_CONTROLS_LEAD
                                };
                                div()
                                    .absolute()
                                    .left(px(mark_left))
                                    .top(card_inset)
                                    .h(px(TOP_BAR_H))
                                    .flex()
                                    .items_center()
                                    .child(embedded_image_w(
                                        if theme.mode == ThemeMode::Light {
                                            crate::app_icon::LOGO_DARK_ASSET
                                        } else {
                                            crate::app_icon::LOGO_ASSET
                                        },
                                        px(SIDEBAR_WORDMARK_W),
                                    ))
                            }),
                        ))
                        // The B layout: the everyday action first — New
                        // session on its own tile row — then search over
                        // the list. The list's view options and New
                        // project ride the section row below, beside the
                        // label they act on.
                        .child(self.sidebar_create_actions(theme, new_task_showing, cx))
                        .child(
                            div()
                                .px_2()
                                // The two actions sit together; a wider
                                // step parts them from the list below.
                                .pb(DynamicSpacing::Base16.px(&theme))
                                .flex()
                                .items_center()
                                .child(self.sidebar_search_bar(theme)),
                        )
                        // session list (scrolls), grouped by workspace — or
                        // one flat list when grouping is off. The section
                        // header stays mounted either way so the view
                        // toggle is reachable even with no sessions.
                        .child(
                            div()
                                .flex_1()
                                .min_h_0()
                                .flex()
                                .flex_col()
                                // Section label stays visible in every grouping.
                                // A quiet eyebrow (the Label role) and its
                                // count on the rail's tile column, then the
                                // list's own controls at the trailing edge:
                                // New project and the view options (sort,
                                // grouping, filters). Space parts it from
                                // the list (D32) — no rule beside it.
                                .child(
                                    div()
                                        .debug_selector(|| "sidebar-section-row".into())
                                        // The list's 8px gutter, a row's
                                        // hairline and its inset: the
                                        // label starts on the tile column.
                                        // At the other end the sort glyph,
                                        // not its button's frame, meets the
                                        // rows' trailing edge (the last 1px
                                        // is the drawing's side bearing).
                                        .pl(px(8.)
                                            + BORDER_WIDTH
                                            + super::sidebar::sidebar_row_inset(&theme))
                                        .pr(super::sidebar::sidebar_trailing_edge(&theme)
                                            - (ButtonSize::Medium.height(&theme)
                                                - ButtonSize::Medium.icon_size().px(&theme))
                                                / 2.
                                            - px(1.))
                                        .mb(super::sidebar::sidebar_list_gap(
                                            side_rows.first(),
                                            &theme,
                                        ))
                                        .min_h(ButtonSize::Medium.height(&theme))
                                        .flex()
                                        .items_center()
                                        .gap(DynamicSpacing::Base08.px(&theme))
                                        .child(section_label(
                                            // A queue names the list it narrowed.
                                            if let Some(queue) = self.sidebar_attention {
                                                tr!(queue.label_key())
                                            } else {
                                                match self.sidebar_group_by {
                                                    SidebarGroupBy::OneList => {
                                                        tr!("sidebar.all_sessions")
                                                    }
                                                    SidebarGroupBy::Recent => {
                                                        tr!("sidebar.recent")
                                                    }
                                                    SidebarGroupBy::Date => {
                                                        tr!("sidebar.all_sessions")
                                                    }
                                                    SidebarGroupBy::Workspace => {
                                                        tr!("sidebar.projects")
                                                    }
                                                }
                                            },
                                            &theme,
                                        )
                                        .debug_selector(|| "sidebar-section-label".into()))
                                        // How many sessions the list holds,
                                        // in the label's own quiet ink.
                                        .when(listed_sessions > 0, |label| {
                                            label.child(
                                                section_count("sessions", listed_sessions, &theme)
                                                    .debug_selector(|| {
                                                        "sidebar-session-count".into()
                                                    }),
                                            )
                                        })
                                        .child(div().flex_1())
                                        .child(
                                            div()
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .child(self.sidebar_new_project_button(theme, cx))
                                                .child(sidebar_options_button(
                                                    self.sidebar_group_by,
                                                    self.workspace_sort,
                                                    self.sidebar_archived_filter,
                                                    show_first_message,
                                                    show_updated,
                                                    self.sidebar_show_menu,
                                                    self.naming_layout,
                                                    self.layout_name.clone(),
                                                    self.sidebar_sort_menu,
                                                    cx.entity(),
                                                    theme,
                                                )),
                                        ),
                                )
                                .child(if side_rows.is_empty() {
                                    if self.sidebar_attention.is_some() {
                                        empty_attention_state(&theme, cx.entity())
                                    } else if self.sidebar_query.is_empty() {
                                        empty_sessions_state(theme, cx.entity())
                                            .into_any_element()
                                    } else {
                                        empty_search_state(
                                            &theme,
                                            &self.sidebar_query,
                                            self.sidebar_search.clone(),
                                        )
                                    }
                                } else {
                                    div()
                                        .id("sidebar-sessions")
                                        .on_scroll(cx.listener(|app, _, _, cx| {
                                            app.clear_session_card(cx);
                                        }))
                                        .flex_1()
                                        .min_h_0()
                                        .px_2()
                                        .pb_2()
                                        .relative()
                                        .child(
                                            div()
                                                .w_full()
                                                .h_full()
                                                .relative()
                                                // Clips the pinned header as
                                                // the next group pushes it
                                                // up past the list top.
                                                .overflow_hidden()
                                                .child(
                                                    crate::ui::list::virtual_list(
                                                        self.sidebar_list.clone(),
                                                        move |ix, _window, cx| {
                                                            let row_workspace_menu =
                                                                if sticky_ix == Some(ix) {
                                                                    None
                                                                } else {
                                                                    workspace_menu
                                                                        .as_ref()
                                                                        .as_ref()
                                                                };
                                                            render_side_row(
                                                                &side_rows,
                                                                &sessions_data,
                                                                active_path.as_deref(),
                                                                ix,
                                                                &this,
                                                                agent_running,
                                                                &running_paths,
                                                                &pinned,
                                                                &archived_paths,
                                                                show_workspace,
                                                                show_first_message,
                                                                show_updated,
                                                                show_shortcuts,
                                                                &marks,
                                                                &workspace_icons,
                                                                &logos,
                                                                &branches,
                                                                &review_marks,
                                                                &session_statuses,
                                                                &computer_marks,
                                                                session_menu.as_ref().as_ref(),
                                                                row_workspace_menu,
                                                                &SidebarDragPaint {
                                                                    project: project_drag
                                                                        .as_ref()
                                                                        .as_ref(),
                                                                    session: session_drag
                                                                        .as_ref()
                                                                        .as_ref(),
                                                                    interactive: true,
                                                                    sessions:
                                                                        sessions_reorderable,
                                                                },
                                                                sidebar_cursor == Some(ix),
                                                                this.read(cx)
                                                                    .session_card
                                                                    .as_deref(),
                                                                keyboard_card,
                                                                *theme::get(cx),
                                                            )
                                                            .into_any_element()
                                                        },
                                                    )
                                                    .w_full(),
                                                )
                                                .children(sticky_header),
                                        )
                                        .into_any_element()
                                }),
                        )
                        // What needs the reader, across every project
                        // (`attention.rs`); absent while nothing does. It
                        // docks under the list, never above it: the list is
                        // top-anchored, so the section coming and going
                        // moves only the list's bottom edge, never a
                        // session row under the pointer.
                        .children(self.sidebar_attention_section(attention_counts, theme, cx))
                        // Today's spend and the global actions share a quiet
                        // footer. Flat on the canvas like the rest of the rail
                        // (D31): no fill, no divider — two lines of text and
                        // icons, so no slab ends beside the card's rounded
                        // corner. While pi is live and today's sessions have
                        // been read, the left side is today's spend from pi's
                        // own request records; otherwise it is the runtime's
                        // status, so an offline pi is never hidden.
                        .child(
                            div()
                                .id("sidebar-footer")
                                .debug_selector(|| "sidebar-footer".to_string())
                                .h(px(48.))
                                .flex_none()
                                // The figures start on the rail's icon column and
                                // the gear ends under the sort glyph.
                                .pl(px(8.) + BORDER_WIDTH + super::sidebar::sidebar_row_inset(&theme))
                                .pr(super::sidebar::sidebar_trailing_edge(&theme)
                                    - (ButtonSize::Medium.height(&theme)
                                        - ButtonSize::Medium.icon_size().px(&theme))
                                        / 2.)
                                .flex()
                                .items_center()
                                .child(match today_spend.filter(|_| self.runtime_is_live()) {
                                    Some(spend) => self
                                        .sidebar_spend_line(spend, theme, cx)
                                        .into_any_element(),
                                    None => {
                                        let live = self.runtime_is_live();
                                        let retrying = self.sidebar_runtime_retrying();
                                        let (label, dot) = if live {
                                            (tr!("status.connected"), theme.success)
                                        } else if retrying {
                                            (tr!("sidebar.status_retrying"), theme.warning)
                                        } else {
                                            (tr!("status.offline"), theme.error)
                                        };
                                        div()
                                            .id("sidebar-runtime-status")
                                            .flex()
                                            .flex_shrink_1()
                                            .min_w_0()
                                            .h(px(28.))
                                            .items_center()
                                            .gap(DynamicSpacing::Base06.px(&theme))
                                            .lift(&theme, Lift::state(&theme).only_if(!live && !retrying))
                                            .when(!live && !retrying, |status| {
                                                status
                                                    .px(px(4.))
                                                    .rounded(button::RADIUS.px(&theme))
                                                    .cursor_pointer()
                                                    .tip(tr!("view.reconnect"))
                                                    .pressed_state(&theme, PressedRamp::Wash)
                                                    .on_mouse_up(
                                                        MouseButton::Left,
                                                        cx.listener(
                                                            |this, _: &MouseUpEvent, _, cx| {
                                                                this.runtime_restart(cx)
                                                            },
                                                        ),
                                                    )
                                            })
                                            .text_color(theme.text_secondary)
                                            .child({
                                                let dot = div()
                                                    .flex_none()
                                                    .size(px(6.))
                                                    .rounded_full()
                                                    .bg(dot);
                                                if retrying && !theme::loops_paused(cx) {
                                                    dot.with_animation(
                                                        "sidebar-runtime-retrying",
                                                        Animation::new(looping::SPIN).repeat(),
                                                        |dot, phase| {
                                                            let pulse = (phase
                                                                * std::f32::consts::TAU)
                                                                .cos();
                                                            dot.opacity(0.7 + 0.3 * pulse)
                                                        },
                                                    )
                                                    .into_any_element()
                                                } else {
                                                    dot.into_any_element()
                                                }
                                            })
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(TextSize::Small.px(&theme))
                                                    .child(label),
                                            )
                                            .into_any_element()
                                    }
                                })
                                .child(div().flex_1())
                                .when_some(
                                    self.sidebar_updater_button(theme, cx),
                                    |footer, button| {
                                        // Reserve the pill's expanded width
                                        // so its hover reveal grows into
                                        // empty space, not over the label.
                                        footer
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .w(theme.ui_px(
                                                        super::updater_ui::
                                                            UPDATER_PILL_EXPANDED_W,
                                                    ))
                                                    .h_full()
                                                    .flex()
                                                    .items_center()
                                                    .justify_end()
                                                    .child(button),
                                            )
                                            .child(div().w(px(8.)))
                                    },
                                )
                                .child(self.sidebar_footer_actions(theme, cx)),
                        ),
                );
            // The slide owns the outer extent and clips the panel at its
            // settled width, so the sidebar's own content never reflows on
            // the way in or out. It stays mounted while closed (at zero
            // extent) because ⌘⇧B focuses the column through
            // `sidebar_focus`, which has to be in the tree to receive it.
            crate::motion::slide(
                crate::motion::Slide {
                    name: crate::motion::panel::SIDEBAR,
                    open,
                    extent: px(panel_w),
                    anchor: crate::motion::Anchor::Left,
                    mount: crate::motion::Mount::Always,
                },
                &theme,
                || panel.w(px(panel_w)).into_any_element(),
            )
        };
        // In a narrow window the rail lies over the page: out of the row, so its
        // slide moves nothing, and closed by a click anywhere else.
        let (rail_beside, rail_over) = if step.sidebar_floats() {
            (None, rail)
        } else {
            (rail, None)
        };
        let floating = self.dock_floats(cx);

        div()
            .size_full()
            .flex()
            .relative()
            // Over the Desktop background the root paints nothing: the OS
            // frost behind the window is the canvas, and every pane above it
            // takes its contrast-floored translucent fill.
            // Otherwise it is the canvas the bare sidebar sits on and the
            // workspace card floats over (D31).
            .bg(if theme.wallpaper.desktop {
                gpui::transparent_black()
            } else {
                theme.background
            })
            .text_color(theme.text_primary)
            .font_family(theme::ui_font_family())
            // One wallpaper layer behind every surface. Hero-only places it in
            // the main column instead (`new_task_backdrop`); full-window owns
            // the whole root, so the sidebar's translucent fill reveals it.
            .children(if theme.wallpaper.full_window {
                let layer = crate::wallpaper::layer(
                    theme,
                    theme::reduce_motion(cx),
                    self.backdrop_phase,
                    field_live,
                );
                // A treated picture moves only on the new-task page; there its
                // field keeps the backdrop clock running.
                if layer.is_some() && new_task_showing && crate::wallpaper::settings().animates() {
                    self.backdrop_live = true;
                }
                layer
            } else {
                None
            })
            // The picture's one legibility scrim, under the rail, the card and
            // the gutter between them. Each used to paint its own, which left
            // the gutter as a bright frame of undimmed picture.
            .when(theme.page_glass(), |root| {
                root.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(theme.panel_fill(theme.surface)),
                )
            })
            // Dropping files anywhere in the window attaches them (the
            // composer highlights when the drag passes over it).
            .on_drop(cx.listener(Self::on_file_drop))
            .children(rail_beside)
            // ── main ──
            .child(if self.settings_open {
                // Settings owns the whole column — it has its own nav.
                self.render_settings(cx).into_any_element()
            } else if !self.dependencies_ready() {
                // Missing runtime pieces (pi / node): show the setup page
                // with install commands instead of the empty composer.
                self.render_onboarding(cx).into_any_element()
            } else if self.setup_open {
                // The same page on request, from Settings → About.
                self.render_onboarding(cx).into_any_element()
            } else {
                // The shared top bar is always the column's first row. A
                // feature page (Files / Git / Usage) opens as a card below it;
                // the chat fills the column itself.
                // `new_task_backdrop` records whether its visible layer
                // needs animation; nothing above needs to guess.
                // top bar — the window's left controls float over it in the
                // titlebar overlay, so its leading clears them when the sidebar
                // is collapsed. The drag spacer between the title and the right
                // cluster drags the window.
                let main_top_bar = {
                    // Full-window Git has no card around it, so its row is
                    // centred on the header line from the window's top edge.
                    // Its buttons scale with the text and the page paints from
                    // the bar's bottom, so the bar ends below them.
                    let git_center = header_center(&theme);
                    let git_bar_h = px(TOP_BAR_H)
                        .max(git_center + ButtonSize::Medium.height(&theme) / 2. + px(1.));
                    let bar = div()
                        .debug_selector(|| "top-bar".into())
                        .flex_none()
                        .w_full()
                        .flex()
                        .map(|bar| {
                            if standalone_git {
                                bar.h(git_bar_h).items_start()
                            } else {
                                bar.h(px(TOP_BAR_H)).items_center()
                            }
                        })
                        // The bar spans the main area to the window's right
                        // edge, so it owns the caption buttons.
                        .pr(px(if platform::draws_window_controls() {
                            platform::WINDOW_CONTROLS_W
                        } else {
                            12.
                        }))
                        .child({
                            let left = div()
                                .debug_selector(|| "top-bar-content".into())
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                // This row clips, so Git's is as tall as the
                                // header line is the middle of: centred on it,
                                // with room for the controls.
                                .map(|left| {
                                    if standalone_git {
                                        left.h(git_center * 2.)
                                    } else {
                                        left.h_full()
                                    }
                                })
                                .flex()
                                .items_center();
                            if let Some(leading) = git_leading
                                .or(usage_leading)
                                .or(worktrees_leading)
                                .or(terminal_leading)
                            {
                                // A feature page's leading controls (Back and the
                                // page title) are interactive, so they sit outside
                                // the drag region — pressing them must not start a
                                // window move. The bar after them still drags the
                                // window.
                                left.child(leading)
                                    .child(window_drag_region(div().flex_1().min_w_0().map(
                                        |drag| {
                                            // Kept inside the bar, so pressing the
                                            // page below never moves the window.
                                            if standalone_git {
                                                drag.h((git_bar_h - git_center) * 2.)
                                            } else {
                                                drag.h_full()
                                            }
                                        },
                                    )))
                                    .children(git_trailing)
                            } else {
                                // `folder / session`: the folder the session
                                // runs in, then its title. The folder keeps its
                                // width; a long title truncates first.
                                let folder = top_bar_folder_label(
                                    self.remote.as_ref().map(|host| host.dir.as_str()),
                                    self.current_workspace.as_deref(),
                                );
                                window_drag_region(left).child(
                                    div()
                                        .debug_selector(|| "top-bar-title".into())
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .items_center()
                                        .gap(DynamicSpacing::Base06.px(&theme))
                                        .text_size(TextSize::Default.px(&theme))
                                        .when_some(folder, |line, folder| {
                                            let size = IconSize::Medium.px(&theme);
                                            let logo = self.title_logo.as_ref().or(self.workspace_logo.as_ref());
                                            line.child(Self::workspace_mark(
                                                logo.filter(|_| self.remote.is_none()),
                                                size,
                                                button::RADIUS.px(&theme),
                                                theme.text_muted,
                                            ))
                                            .child(
                                                div()
                                                    .flex_shrink_1()
                                                    .min_w_0()
                                                    .max_w(px(200.))
                                                    .truncate()
                                                    .text_color(theme.text_muted)
                                                    .child(folder),
                                            )
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .text_color(theme.text_muted)
                                                    .child("/"),
                                            )
                                        })
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme.text_primary)
                                                .child(session_display_title(
                                                    self.session_name.as_deref(),
                                                    self.current_title.as_deref(),
                                                )),
                                        ),
                                )
                            }
                        })
                        .when(!standalone_git, |bar| bar.child(top_controls));
                    // The lead rides the sidebar's own slide instead of animating
                    // its own clock: `panel_slide` asks for the frames, so
                    // reading its progress here cannot drift from the panel.
                    let settled = if sidebar_shown { 1.0 } else { 0.0 };
                    // A sidebar over the page moves nothing under it.
                    let progress = if step.sidebar_floats() {
                        0.
                    } else {
                        crate::motion::panel::progress(crate::motion::panel::SIDEBAR, settled)
                    };
                    let lead = if standalone_git {
                        TRAFFIC_LIGHT_CLEARANCE + TITLEBAR_CONTROLS_LEAD
                    } else {
                        // The controls are placed from the window's edge and
                        // the title from the card's, so the card's own inset
                        // comes off the collapsed lead.
                        let collapsed = TITLEBAR_LEADING - f32::from(card_inset);
                        collapsed + (20. - collapsed) * progress
                    };
                    bar.pl(px(lead)).into_any_element()
                };
                let body: AnyElement = if pane_full {
                    // The expanded Review pane owns the page; the chat is not
                    // just covered, it is skipped — same as a feature page.
                    div().into_any_element()
                } else if self.git_open {
                    // One Git page: on a remote session it reads and writes the
                    // host checkout through the same panel.
                    self.git_panel.clone().into_any_element()
                } else if let (Some(host), true) = (self.remote_host_name(), self.worktrees_open) {
                    // Worktrees still reads the local disk.
                    remote_unavailable(theme, host)
                } else if viewer_open {
                    self.active_viewer().clone().into_any_element()
                } else if self.usage_open {
                    self.usage.clone().into_any_element()
                } else if self.worktrees_open {
                    self.render_worktrees_page(cx).into_any_element()
                } else {
                    // ── the chat column ──
                    // One column for both pages. The new-task page is not a
                    // second layout: it is this column with the transcript
                    // empty, so the composer takes the middle of the page by
                    // growing the slot above it and keeping a spacer below.
                    // The first send eases both weights to the session's (see
                    // `new_task::settle`), and that is the composer docking.
                    if !empty && std::mem::take(&mut self.new_task_settle_pending) {
                        self.new_task_settle_at = Some(Instant::now());
                    }
                    let settling = !empty && new_task::settling(self.new_task_settle_at, &theme);
                    let composer_theme = theme.for_composer(empty);
                    let settle_gen = self.new_task_settle_gen;
                    let page_w = new_task::column_width(composer_panel);
                    let session_w = px(session_column);
                    let page_frame = new_task::settle_page(page_w);
                    let session_frame = new_task::settle_session(session_w);
                    // The centred composer has room under it, unless the window is
                    // short for its text size; then its menus open upward, as in a
                    // session, rather than landing on their own controls.
                    let menus_below =
                        empty && window.viewport_size().height >= theme.ui_px(CONTEXT_MENU_ROOM_H);
                    // The column's width for this frame: the page's narrow one,
                    // the session's, or the one between them mid-dock (the
                    // animation below owns that last case).
                    let column_w = if empty { page_w } else { session_w };

                    // The transcript's slot. Empty on the new-task page — the
                    // composer owns the page and the slot is the room above it —
                    // and the conversation otherwise. Its element id is stable
                    // across that boundary, so the slot is the same box before
                    // and after the first send.
                    let mut slot = div()
                        .id("transcript-slot")
                        .debug_selector(|| "transcript-slot".to_string())
                        .min_h_0()
                        .w_full()
                        .relative();
                    if !empty {
                        if self.mention_index_workspace != self.current_workspace {
                            self.ensure_mention_index(false, cx);
                        }
                        self.transcript
                            .set_file_opener(self.file_opener(cx), self.project_files());
                        slot = slot
                            .child(self.transcript.render(
                                review_workspace.as_deref(),
                                window.viewport_size().height,
                                panel_width,
                                self.agent_calls,
                                Some(self.review_opener(cx)),
                                Some(self.image_opener(cx)),
                                Some(self.review_thread_links(cx)),
                                // A remote session has no right pane to open into.
                                self.remote.is_none().then(|| self.dock_opener(cx)),
                                Some(self.rewind_opener(cx)),
                                Some(self.regenerate_opener(cx)),
                                Some(self.response_exporter(cx)),
                                Some(self.quote_opener(cx)),
                                self.search_hits(),
                                self.search_active(),
                                self.queued_transcript_rows(cx),
                                cx,
                            ))
                            // In-transcript find bar (⌘F), floating over the
                            // top-right of the transcript.
                            .children(self.transcript_search_bar(cx));
                    }
                    // The slot always owns whatever the composer does not: on
                    // the page that is the space above it, in a session the whole
                    // column (`settle_page`/`settle_session` carry the weights).
                    let slot = new_task::weight(
                        slot,
                        if empty {
                            page_frame.slot
                        } else {
                            session_frame.slot
                        },
                    );
                    // Ink arrives with the dock rather than before it, so the
                    // first message is read in the session layout, not through a
                    // half-moved page.
                    let slot = if settling {
                        slot.with_animation(
                            ElementId::NamedInteger("new-task-settle-ink".into(), settle_gen),
                            Animation::new(Motion::Travel.duration(&theme))
                                .with_easing(new_task::slide_easing),
                            move |el, progress| el.opacity(new_task::transcript_ink(progress)),
                        )
                        .into_any_element()
                    } else {
                        slot.into_any_element()
                    };

                    // The room under the composer. A session has none — the
                    // composer is docked — so this exists only while the page is
                    // centered, and eases away as the composer docks.
                    let gap = if empty {
                        Some(
                            new_task::weight(
                                div()
                                    .id("new-task-gap")
                                    .debug_selector(|| "new-task-gap".to_string())
                                    .w_full(),
                                page_frame.gap,
                            )
                            .into_any_element(),
                        )
                    } else if settling {
                        Some(
                            div()
                                .id("new-task-gap")
                                .debug_selector(|| "new-task-gap".to_string())
                                .w_full()
                                .with_animation(
                                    ElementId::NamedInteger(
                                        "new-task-settle-gap".into(),
                                        settle_gen,
                                    ),
                                    Animation::new(Motion::Travel.duration(&theme))
                                        .with_easing(new_task::slide_easing),
                                    move |el, progress| {
                                        new_task::weight(
                                            el,
                                            new_task::settle(progress, page_w, session_w).gap,
                                        )
                                    },
                                )
                                .into_any_element(),
                        )
                    } else {
                        None
                    };

                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .w_full()
                        .flex()
                        .flex_col()
                        .relative()
                        .child(slot)
                        // floating composer + status bar — one centered column
                        .child({
                            // The column's own width, not its child's: the
                            // padding that used to centre it (`px_4`) is now
                            // inside the number, so the same element can carry
                            // the page's narrow width, the session's, and the
                            // dock between them.
                            let wrap = div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .mx_auto()
                                // Centred in what a floating dock leaves it.
                                .right(composer_clear / 2.)
                                .relative()
                                // The page padding stays on this box, so the
                                // column inside it is exactly `column_w`: the
                                // same 16px the column's width is computed
                                // against, wherever the composer sits.
                                .w(px(f32::from(column_w) + 2. * new_task::PAGE_PAD_X))
                                .px_4()
                                .pb_4()
                                // One centered column: composer + status bar share
                                // the same width so the folder/meta row always
                                // aligns to the composer's edges.
                                .child(
                                    div()
                                        // A stable element identity keeps the
                                        // popovers and inline bars below from
                                        // re-keying when a sibling appears, so
                                        // their animations never restart mid-way.
                                        .id("composer-column")
                                        .w_full()
                                        .flex()
                                        .flex_col()
                                        // `/`-command and `@`-file menu — anchored
                                        // above the composer box (same deferred
                                        // + anchored pattern as the chip pickers)
                                        .children(self.autocomplete_popup(cx))
                                        // Each card covers only the empty foot of the previous one.
                                        .children(self.composer_error(&composer_theme, cx))
                                        .children(self.extension_widgets_above(cx))
                                        .children(self.composer_tray(&composer_theme, cx))
                                        // One frame: the input card, and under it the row
                                        // that says where the task runs. Picker popups
                                        // remain anchored to their chips.
                                        .child(
                                            Self::composer_frame(
                                                &composer_theme,
                                                self.file_drag_hovered,
                                            )
                                                .on_drag_move(cx.listener(Self::on_file_drag_move))
                                                .child(
                                                    Self::composer_card(&composer_theme)
                                                        .on_mouse_up(
                                                            MouseButton::Left,
                                                            cx.listener(Self::on_composer_click),
                                                        )
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .flex()
                                                                .flex_col()
                                                                .gap(DynamicSpacing::Base12.px(&theme))
                                                                .pt(DynamicSpacing::Base16.px(&theme))
                                                                .px(DynamicSpacing::Base16.px(&theme)
                                                                    + DynamicSpacing::Base02.px(&theme))
                                                                // Room for two lines before the box grows,
                                                                // so a short prompt does not resize it.
                                                                .min_h(theme.ui_px(COMPOSER_INPUT_MIN_H))
                                                                .children(self.review_drafts_row(composer_theme.for_floating(), window, cx))
                                                                .children(self.annotations_row(composer_theme.for_floating(), cx))
                                                                .children(self.attachments_row(composer_theme.for_floating(), cx))
                                                                .child(self.composer_field(composer_theme.for_floating(), cx)),
                                                        )
                                                        .child(
                                                            div()
                                                                .min_w_0()
                                                                .px(DynamicSpacing::Base12.px(&theme))
                                                                .pb(DynamicSpacing::Base12.px(&theme))
                                                                .child(self.composer_row(
                                                                    composer_theme.for_floating(),
                                                                    composer_compact,
                                                                    window,
                                                                    cx,
                                                                )),
                                                        ),
                                                )
                                                .child(self.status_bar(
                                                    &workspace_label,
                                                    (empty || settling).then(|| {
                                                        self.project_chip(
                                                            composer_theme.for_floating(),
                                                            menus_below,
                                                            settling,
                                                            settle_gen,
                                                            cx,
                                                        )
                                                    }),
                                                    menus_below,
                                                    composer_theme.for_floating(),
                                                    cx,
                                                ))
                                                // Drop-target overlay: fades
                                                // in over the box while files are
                                                // dragged across it. Absolute, so
                                                // highlighting never shifts layout.
                                                .children(self.file_drag_hovered.then(|| {
                                                    let overlay = div()
                                                        .absolute()
                                                        .inset_0()
                                                        .rounded(input::composer_radius(&theme))
                                                        .bg(theme.surface_secondary.opacity(0.92))
                                                        .border_1()
                                                        .border_color(theme.accent)
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .gap_2()
                                                        .child(icon(
                                                            "icons/plus.svg",
                                                            IconSize::Medium.px(&theme),
                                                            theme.accent_text,
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_size(
                                                                    TextSize::Small.px(&theme),
                                                                )
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(theme.accent_text)
                                                                .child(tr!(
                                                                    "composer.drop_to_attach"
                                                                )),
                                                        );
                                                    popover_enter("drop-overlay", overlay, &theme)
                                                })),
                                        )
                                        // Extension `setWidget` blocks placed
                                        // below the editor.
                                        .children(self.extension_widgets_below(cx)),
                                    );

                            // The width rides the dock: the composer widens
                            // from the page's column to the session's as it
                            // descends, on the same role and clock as the gap
                            // above, so the two read as one move.
                            if settling {
                                wrap.with_animation(
                                    ElementId::NamedInteger(
                                        "new-task-settle-column".into(),
                                        settle_gen,
                                    ),
                                    Animation::new(Motion::Travel.duration(&theme))
                                        .with_easing(new_task::slide_easing),
                                    move |el, progress| {
                                        let width =
                                            new_task::settle(progress, page_w, session_w).width;
                                        el.w(px(f32::from(width) + 2. * new_task::PAGE_PAD_X))
                                    },
                                )
                                .into_any_element()
                            } else {
                                wrap.into_any_element()
                            }
                        })
                        // Room under the composer while the page is centered;
                        // it eases to nothing as the composer docks, and is not
                        // mounted at all in a session.
                        .children(gap)
                        .into_any_element()
                };
                // ── the workspace card ── the top bar, the chat or page, the
                // docked terminal and the right dock share one rounded card,
                // inset 8px from the window so it floats on the canvas beside
                // the bare rail (D31). No `h_full`: the card stretches between
                // the row's edges and its margins are the gap. Opening a pane
                // moves a hairline inside the card, never this outline.
                div()
                    .flex_1()
                    .when(!standalone_git, |card| card.m(card_gap))
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .min_h_0()
                    .relative()
                    .when(!standalone_git, |card| {
                        card.rounded(crate::theme::tokens::workspace::RADIUS.px(&theme))
                            .border_1()
                            .border_color(theme.hairline())
                    })
                    .bg(theme.card_canvas())
                    // The sidebar's resize handle rides the gutter and its
                    // seam lies on the card's own left outline, so hovering
                    // lights the card's edge rather than drawing a second line
                    // beside the rail (D31). It stops short of the corners: a
                    // straight seam would cut across the curves. The
                    // drag-move listener lives on the root so the drag keeps
                    // tracking beyond the handle.
                    .when(sidebar_beside, |card| {
                        let radius = crate::theme::tokens::workspace::RADIUS.px(&theme);
                        card.child(
                            resize_handle(
                                "sidebar-resize-handle",
                                &theme,
                                ResizeAxis::Horizontal,
                                ResizeLook::Seam,
                            )
                            .absolute()
                            .top(radius)
                            .bottom(radius)
                            .left(-card_gap)
                            .w(card_inset)
                            .on_drag(SidebarResize, |_, _, _, cx| cx.new(|_| DragGhost)),
                        )
                    })
                    .children(if feature_open || pane_full {
                        None
                    } else {
                        self.new_task_backdrop(
                            theme,
                            self.backdrop_phase,
                            empty,
                            theme::reduce_motion(cx),
                        )
                    })
                    .child(main_top_bar)
                    // The top bar spans the whole main area; the docks and
                    // the chat/feature sit side by side below it.
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .flex()
                            .relative()
                            .child(if pane_full {
                                div().into_any_element()
                            } else if standalone_git {
                                crate::motion::arrive(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .min_h_0()
                                        .flex()
                                        .flex_col()
                                        .child(body),
                                    "page-git",
                                    &theme,
                                    crate::theme::tokens::Motion::Layout,
                                )
                                .into_any_element()
                            } else if feature_open {
                                // Which page owns the column, for the entrance's
                                // identity: two destinations must not share one
                                // animation clock. The order matches
                                // `feature_open`'s own composition.
                                let page = if viewer_open {
                                    "page-files"
                                } else if self.git_open {
                                    "page-git"
                                } else if self.usage_open {
                                    "page-usage"
                                } else {
                                    "page-worktrees"
                                };
                                feature_card(theme, body, page, page_corners)
                            } else if terminal_full {
                                // The expanded shell owns the page the way Git
                                // and Usage do: the chat is skipped and the
                                // panel fills the card under the top bar.
                                feature_card(
                                    theme,
                                    self.terminal_panel.clone().into_any_element(),
                                    "page-terminal",
                                    page_corners,
                                )
                            } else {
                                body
                            })
                            // Floating, it hugs the same edge under the same top
                            // bar, out of the row so nothing beside it moves.
                            .children(self.right_dock_slide(theme, window, cx).map(|dock| {
                                if !floating {
                                    return dock;
                                }
                                div()
                                    .debug_selector(|| "floating-dock".into())
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .right_0()
                                    .occlude()
                                    .shadow(
                                        crate::theme::tokens::ElevationIndex::ModalSurface
                                            .shadow(&theme),
                                    )
                                    .child(dock)
                                    .into_any_element()
                            })),
                    )
                    // The docked terminal is the card's last row, under the
                    // chat and whichever dock is beside it, so opening one
                    // never narrows the other. It slides on its own height: it
                    // stays mounted while it closes, and the row above takes
                    // the height back on the same curve. A page has no strip,
                    // and an expanded terminal is the page.
                    .children(
                        (!feature_open && !pane_full && !terminal_full)
                            .then(|| {
                                crate::motion::slide(
                                    crate::motion::Slide {
                                        name: crate::motion::panel::TERMINAL,
                                        open: self.terminal_panel.read(cx).is_open()
                                            && terminal_fits.is_some(),
                                        extent: self.terminal_panel.read(cx).height(),
                                        anchor: crate::motion::Anchor::Bottom,
                                        mount: crate::motion::Mount::WhileOpen,
                                    },
                                    &theme,
                                    || self.terminal_panel.clone().into_any_element(),
                                )
                            })
                            .flatten(),
                    )
                    .into_any_element()
            })
            .children(rail_over.map(|rail| {
                div()
                    .debug_selector(|| "sidebar-over".into())
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left_0()
                    .when(sidebar_shown, |over| {
                        over.shadow(crate::theme::tokens::ElevationIndex::ModalSurface.shadow(&theme))
                            .dismiss_on_outside(cx.listener(|app, _, _, cx| {
                                // A menu of the sidebar's own paints outside it.
                                if app.session_menu.is_none()
                                    && app.workspace_menu.is_none()
                                    && !app.sidebar_sort_menu
                                    && !app.sidebar_show_menu
                                {
                                    app.close_sidebar_over(cx);
                                }
                            }))
                    })
                    .child(rail)
            }))
            // ── titlebar controls ── a fixed overlay pinned just past the
            // macOS traffic lights, above both the sidebar and the main column.
            // Standalone Git uses Back in this slot. Settings owns its own nav
            // column — including the Usage page when the sidebar is
            // collapsed, so the toggle (and history arrows) stay reachable;
            // those pages inset their own headers to clear it. The controls
            // right-align inside the sidebar's strip when it is open (hugging
            // its edge, and tracking it through a resize or the slide) and
            // fall back to the fixed lead when it is collapsed; on Windows,
            // which has no left-hand OS buttons, they take that fixed lead
            // whether it is open or not. The container
            // is not itself a hitbox, so the drag strip beneath still drags the
            // window in the gaps between buttons while each button takes its
            // own clicks.
            .children((!self.settings_open && !standalone_git).then(|| {
                let pinned = titlebar_controls_left(false, f32::from(self.sidebar_width));
                let hugging = titlebar_controls_left(true, f32::from(self.sidebar_width));
                let controls = div()
                    .debug_selector(|| "titlebar-controls".into())
                    .absolute()
                    .top(card_inset)
                    .h(px(TOP_BAR_H))
                    .flex()
                    .items_center()
                    .child(self.titlebar_left_controls(sidebar_shown, theme, cx));
                // Rides the sidebar's slide, like the top bar's lead: same
                // clock, so the chips travel the edge instead of snapping to it.
                let settled = if sidebar_shown { 1.0 } else { 0.0 };
                let progress =
                    crate::motion::panel::progress(crate::motion::panel::SIDEBAR, settled);
                controls
                    .left(px(pinned + (hugging - pinned) * progress))
                    .into_any_element()
            }))
            // ── window caption buttons ── the app owns the caption on the
            // platforms where it draws it (`platform::draws_window_controls`),
            // so these sit above *every* surface — settings, git, usage,
            // onboarding, and the session view — and only the headers that
            // reach the window's right edge keep their content clear of them.
            // Drawn before the deferred layers, so an open popover still wins.
            // The chips sit on the header's centre line, and Close is as far
            // from the card's right edge as from its top, so the pair of
            // margins follows the card's rounded corner.
            .children(platform::draws_window_controls().then(|| {
                div()
                    .absolute()
                    .top_0()
                    .right_0()
                    .h(header_center(&theme) + px(HEADER_CTRL_H / 2.))
                    .child(window_controls(
                        theme,
                        window.is_maximized(),
                        card_inset + px((TOP_BAR_H - HEADER_CTRL_H) / 2.),
                    ))
                    .into_any_element()
            }))
            // ── command palette (⌘P) — a full-window deferred layer above
            // every other floating surface; the entity renders its own
            // absolute scrim + centered card.
            .children(
                self.command_palette
                    .clone()
                    .map(|palette| command_palette::layer(palette).into_any_element()),
            )
            // ── rewind picker — the conversation's fork points, a modal opened
            // from a message's footer or from the palette.
            .children(
                self.rewind_picker
                    .clone()
                    .map(|picker| crate::rewind_picker::layer(picker).into_any_element()),
            )
            // ── extension dialog (select / confirm / input / editor) — a
            // blocking modal above every other surface; pi holds the run until
            // the user answers. It cancels the incoming request otherwise.
            // A plain `select` docks inline above the composer instead (see
            // `inline_dialog`), like the questionnaire panel.
            .children(
                dialog_layer
                    .filter(|dialog| !dialog.read(cx).is_inline())
                    .map(|dialog| crate::dialog::layer(dialog).into_any_element()),
            )
            // ── extension custom UI (`ctx.ui.custom`) — the component's own
            // rendered frames, stacked with the newest on top.
            .children(
                self.custom_ui
                    .iter()
                    .map(|ui| crate::custom_ui::layer(ui.clone()).into_any_element()),
            )
            // ── worktrees dialog — create / rename / move / remove,
            // opened from the page and its row menus.
            .children(self.worktree_dialog_layer(theme, cx.entity(), cx))
            // ── SSH password — asked when a remote host refuses every key;
            // above Settings (the Remote hosts form) and the New Task page.
            // ── Add to a server — the clone dialog; under the password prompt
            // its connection check may raise.
            .children(self.server_clone_layer(theme, cx.entity(), cx))
            // A server clone can itself raise the host trust prompt.
            .children(self.confirm_layer(theme, window, cx))
            // ── project and session rename dialogs.
            .children(self.project_rename_layer(theme, cx))
            .children(self.session_rename_layer(theme, cx))
            .children(self.remote_rename_layer(theme, cx))
            .children(self.remote_forward_layer(theme, cx.entity(), cx))
            .children(self.server_transfer_layer(theme, cx.entity(), cx))
            .children(self.remote_password_layer(theme, cx.entity(), cx))
            // ── workspace trust — Orbit's own decision before pi loads
            // project-local code, settings, skills or MCP servers.
            .children(self.project_trust_layer(theme, cx.entity(), cx))
            // ── update modal — the search, changelog, and install decision,
            // opened by the download control and Check for Updates. Below the
            // extension dialog (a run blocks on it) and the lightbox.
            .children(self.updater_dialog_layer(window, cx))
            // ── the enlarged live computer-use view — full-window, opened
            // from the composer tray's live band, shrunk by its button or
            // Escape.
            .children({
                #[cfg(target_os = "macos")]
                {
                    self.render_computer_enlarged(cx)
                }
                #[cfg(not(target_os = "macos"))]
                {
                    None::<AnyElement>
                }
            })
            // ── image lightbox — full-window, above everything; opened from a
            // transcript image tile, dismissed by click or Escape.
            .children(
                self.lightbox
                    .clone()
                    .map(|image| self.lightbox_layer(image, cx)),
            )
            // ── toasts — the in-app stack, topmost so a notification is
            // never buried by whatever surface happens to be open.
            .children(self.toast_layer(cx))
            // What a screen reader hears without moving to it: the open chat
            // starting, waiting or finishing, and each toast.
            .child(announcer("chat-status", chat_status))
            .child(announcer("toast-status", toast_status))
            .child(announcer("auto-fix-status", self.auto_fix_offer_spoken()))
            // Never matched by name: a key with a context rule (`!Terminal`)
            // needs some context to be tested against.
            .key_context("Workbench")
            .track_focus(&self.focus_handle(cx))
            .capture_key_up(cx.listener(|app, _, _, _| app.release_recorded_key()))
            .on_modifiers_changed(
                cx.listener(|app, event: &gpui::ModifiersChangedEvent, _, cx| {
                    app.release_recorded_key();
                    let show = app.window_active && show_session_shortcuts(event.modifiers);
                    if app.sidebar_shortcut_hints != show {
                        app.sidebar_shortcut_hints = show;
                        cx.notify();
                    }
                }),
            )
            // Sidebar resize: fires for every mouse move while the handle
            // drag is active, wherever the pointer travels.
            .on_drag_move(cx.listener(
                move |app: &mut Self,
                 event: &DragMoveEvent<SidebarResize>,
                 _: &mut Window,
                 cx: &mut Context<Self>| {
                    let max = event.bounds.size.width - px(400.);
                    // The seam is the card's left outline, a gutter past the
                    // rail's edge: the rail ends one gutter left of the
                    // pointer, so the card's edge stays under it.
                    let width = (event.event.position.x - card_gap)
                        .clamp(px(SIDEBAR_MIN_W), max.max(px(SIDEBAR_MIN_W)));
                    if width != app.sidebar_width {
                        app.sidebar_width = width;
                        crate::layout::set_sidebar_width(f32::from(width));
                        cx.notify();
                    }
                },
            ))
            .on_drag_move(cx.listener(move |app: &mut Self,
                 event: &DragMoveEvent<crate::explorer::ExplorerResize>,
                 _: &mut Window,
                 cx: &mut Context<Self>| {
                    // The dock sits between the main column and the Review
                    // pane, so its width is the pointer's distance to its
                    // right edge — which the pane owns when it is open.
                    let pane = if app.sidepane.read(cx).is_open()
                        && !app.settings_open
                        && !app.usage_open
                        && app.dependencies_ready()
                    {
                        app.sidepane.read(cx).width()
                    } else {
                        px(0.)
                    };
                    let width = event.bounds.size.width - card_inset - pane - event.event.position.x;
                    app.project_panel
                        .update(cx, |panel, cx| panel.set_width(width, cx));
                },
            ))
            .on_drag_move(cx.listener(move |app: &mut Self,
                 event: &DragMoveEvent<SessionDetailsResize>,
                 _: &mut Window,
                 cx: &mut Context<Self>| {
                    let width = event.bounds.size.width - card_inset - event.event.position.x;
                    app.set_session_details_w(width, cx);
                },
            ))
            .on_drag_move(cx.listener(move |app: &mut Self,
                 event: &DragMoveEvent<SidePaneResize>,
                 _: &mut Window,
                 cx: &mut Context<Self>| {
                    // The pane hugs the card's right edge, so its width is the
                    // distance from the pointer to that edge.
                    let width = event.bounds.size.width - card_inset - event.event.position.x;
                    let max = if app.window_step.dock_floats() {
                        event.bounds.size.width
                    } else {
                        event.bounds.size.width - px(PANE_MAX_RESERVE)
                    };
                    app.sidepane.update(cx, |pane, cx| {
                        pane.set_width(width.min(max), cx);
                    });
                },
            ))
            .on_drag_move(cx.listener(move |app: &mut Self,
                 event: &DragMoveEvent<TerminalResize>,
                 _: &mut Window,
                 cx: &mut Context<Self>| {
                    // The panel hugs the card's bottom edge, so its height is
                    // the distance from the pointer to that edge, capped so the
                    // transcript above it keeps a usable height.
                    let max = (event.bounds.size.height - px(TERMINAL_MAIN_RESERVE))
                        .max(px(TERMINAL_MAIN_RESERVE));
                    let height =
                        (event.bounds.size.height - card_inset - event.event.position.y).min(max);
                    app.terminal_panel
                        .update(cx, |panel, cx| panel.set_height(height, cx));
                },
            ))
            // A project header is being dragged across the sidebar: resolve
            // the landing group from the list's measured row bounds. Root-level
            // so a move between headers keeps tracking wherever the pointer is.
            .on_drag_move(cx.listener(
                |app: &mut Self,
                 event: &DragMoveEvent<ProjectDrag>,
                 _: &mut Window,
                 cx: &mut Context<Self>| {
                    app.on_project_drag_move(event, cx);
                },
            ))
            // The same for a session row, whose landing row must be in the
            // session's own project group.
            .on_drag_move(cx.listener(
                |app: &mut Self,
                 event: &DragMoveEvent<SessionDrag>,
                 _: &mut Window,
                 cx: &mut Context<Self>| {
                    app.on_session_drag_move(event, cx);
                },
            ))
            .on_action(cx.listener(Self::on_submit))
            .on_action(cx.listener(Self::on_steer))
            .on_action(cx.listener(Self::on_send_alternate))
            .on_action(cx.listener(Self::on_autocomplete_accept))
            .on_action(cx.listener(Self::on_abort))
            .on_action(cx.listener(Self::on_new_session))
            .on_action(cx.listener(Self::on_refresh))
            .on_action(cx.listener(Self::on_copy_last_response))
            .on_action(cx.listener(Self::on_open_selection_menu))
            .on_action(cx.listener(Self::on_prev_turn))
            .on_action(cx.listener(Self::on_next_turn))
            .on_action(cx.listener(Self::on_run_app_command))
            .on_action(cx.listener(Self::on_open_settings))
            .on_action(cx.listener(Self::on_open_about))
            .on_action(cx.listener(Self::on_toggle_usage))
            .on_action(cx.listener(Self::on_quick_open))
            .on_action(cx.listener(Self::on_toggle_project_panel))
            .on_action(cx.listener(Self::on_close_files))
            .on_action(cx.listener(Self::on_toggle_terminal))
            .on_action(cx.listener(Self::on_new_terminal_tab))
            .on_action(cx.listener(Self::on_close_terminal_tab))
            .on_action(cx.listener(Self::on_next_terminal_tab))
            .on_action(cx.listener(Self::on_prev_terminal_tab))
            .on_action(cx.listener(Self::on_toggle_sidebar_action))
            .on_action(cx.listener(Self::on_focus_sessions))
            .on_action(cx.listener(Self::on_focus_session_search))
            .on_action(cx.listener(Self::on_open_session_slot))
            .on_action(cx.listener(Self::on_next_session))
            .on_action(cx.listener(Self::on_prev_session))
            .on_action(cx.listener(Self::on_sidebar_prev))
            .on_action(cx.listener(Self::on_sidebar_next))
            .on_action(cx.listener(Self::on_sidebar_home))
            .on_action(cx.listener(Self::on_sidebar_end))
            .on_action(cx.listener(Self::on_sidebar_confirm))
            .on_action(cx.listener(Self::on_sidebar_close))
            .on_action(cx.listener(Self::on_sidebar_move_row_up))
            .on_action(cx.listener(Self::on_sidebar_move_row_down))
            .on_action(cx.listener(Self::on_sidebar_open_row_menu))
            .on_action(cx.listener(Self::on_sidebar_preview_up))
            .on_action(cx.listener(Self::on_sidebar_preview_down))
            .on_action(cx.listener(Self::on_toggle_command_palette))
            // ⌘⌥P starts or stops a frame-time capture (debug builds bind the
            // chord; the body compiles away in release). Registered at the root
            // so it works from any surface.
            .on_action(cx.listener(Self::on_record_frame_times))
            .on_action(cx.listener(Self::on_check_for_updates))
            .on_action(cx.listener(Self::on_toggle_search))
            .on_action(cx.listener(Self::on_toggle_model_menu))
            .on_action(cx.listener(Self::on_toggle_thinking_menu))
            .on_action(cx.listener(Self::on_cycle_model))
            .on_action(cx.listener(Self::on_cycle_thinking))
            .on_action(cx.listener(Self::on_review_changes))
            .on_action(cx.listener(Self::on_open_git))
            .on_action(cx.listener(Self::on_open_shortcut_help))
            .on_action(cx.listener(Self::on_review_close))
            .on_action(cx.listener(Self::on_focus_next))
            .on_action(cx.listener(Self::on_focus_prev))
            .on_action(cx.listener(|this, _: &crate::GitTabChanges, window, cx| {
                this.on_git_tab(0, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::GitTabHistory, window, cx| {
                this.on_git_tab(1, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::GitTabGraph, window, cx| {
                this.on_git_tab(2, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::GitTabStashes, window, cx| {
                this.on_git_tab(3, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::GitTabIssues, window, cx| {
                this.on_git_tab(4, window, cx)
            }))
            .on_action(cx.listener(|this, _: &crate::GitTabPulls, window, cx| {
                this.on_git_tab(5, window, cx)
            }))
    }
}

/// The card an extension `setWidget` block sits on. It floats in the stack
/// beside the composer (above it with the queue and approval cards, or below
/// it above the status bar), so it takes their floating glass: the code plane
/// at its contrast floor over a blurred backdrop, with the hairline kept as
/// its edge, and the opaque `code_bg` card wherever nothing frosts.
fn extension_widget_surface(el: gpui::Div, theme: &Theme) -> gpui::Div {
    el.floating_card_surface(theme, theme.hairline(), theme.code_bg)
}

/// The widget key the bundled suggestions extension reports under. The composer
/// draws it as ghost text, so it never becomes a widget card.
const FOLLOW_UP_WIDGET: &str = "orbit-follow-up-suggestions";

impl OrbitApp {
    /// The extension widgets placed above the composer, if any.
    pub(super) fn extension_widgets_above(&self, cx: &Context<Self>) -> Option<AnyElement> {
        self.extension_widgets_element(WidgetPlacement::AboveEditor, cx)
    }

    /// The extension widgets placed below the composer, if any.
    pub(super) fn extension_widgets_below(&self, cx: &Context<Self>) -> Option<AnyElement> {
        self.extension_widgets_element(WidgetPlacement::BelowEditor, cx)
    }

    /// Render every keyed `setWidget` block for one placement as a small
    /// monospace card. The lines keep the extension's own SGR coloring (see
    /// [`crate::widgets`]), so a todo list or status block reads as intended.
    fn extension_widgets_element(
        &self,
        placement: WidgetPlacement,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let items: Vec<&ExtensionWidget> = self
            .extension_widgets
            .iter()
            .filter(|widget| widget.placement == placement && !widget.lines.is_empty())
            // Drawn inside the empty composer, not as a card around it.
            .filter(|widget| widget.key != FOLLOW_UP_WIDGET)
            .collect();
        if items.is_empty() {
            return None;
        }
        let theme = *theme::get(cx);
        let font = ext_widgets::widget_font();
        let mut column = div()
            .w_full()
            .flex()
            .flex_col()
            .when(placement == WidgetPlacement::BelowEditor, |el| {
                el.gap(DynamicSpacing::Base06.px(&theme))
            });
        for widget in items {
            let selector = format!("ext-widget-{}", widget.key);
            let mut card = div()
                .when(placement == WidgetPlacement::BelowEditor, |el| {
                    extension_widget_surface(el, &theme)
                })
                .id(ElementId::Name(selector.clone().into()))
                .debug_selector(move || selector.clone())
                .w_full()
                .px(DynamicSpacing::Base12.px(&theme))
                .py(DynamicSpacing::Base08.px(&theme))
                .font_family(theme::code_font_family())
                .text_size(theme.code_px(12.))
                .line_height(theme.code_px(18.))
                .text_color(theme.code_text)
                .flex()
                .flex_col()
                .gap(DynamicSpacing::Base02.px(&theme))
                .max_h(px(160.))
                .overflow_y_scroll();
            for line in &widget.lines {
                let (text, runs) = ext_widgets::styled_line(line, &theme, &font);
                card = card.child(StyledText::new(text).with_runs(runs));
            }
            column = match placement {
                WidgetPlacement::AboveEditor => {
                    column.child(div().composer_layer(&theme, theme.code_bg).child(card))
                }
                WidgetPlacement::BelowEditor => column.child(card),
            };
        }
        Some(column.into_any_element())
    }

    /// The next message the suggestions extension offers for this session, or
    /// `None` once anything it was generated for has changed: the setting, a
    /// live run, the access or workflow mode, or what is already attached.
    fn follow_up_suggestion(&self) -> Option<SharedString> {
        if !self.suggestions.enabled
            || self.busy
            || self.is_running()
            || self.attachment_slots_used() > 0
            || !self.annotations.is_empty()
            || !self.review_drafts.is_empty()
        {
            return None;
        }
        let line = self
            .extension_widgets
            .iter()
            .find(|widget| widget.key == FOLLOW_UP_WIDGET)?
            .lines
            .first()?;
        let payload = serde_json::from_str::<Value>(line).ok()?;
        if payload.get("mode").and_then(Value::as_str) != Some(self.access_mode.as_wire())
            || payload.get("workflow").and_then(Value::as_str) != Some(self.workflow_mode.as_wire())
        {
            return None;
        }
        payload
            .get("suggestions")?
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .find(|text| !text.trim().is_empty() && text.chars().count() <= 180)
            .map(|text| SharedString::from(text.to_owned()))
    }

    /// Hand the current suggestion to the composer, which paints it in place
    /// of its placeholder while it is empty.
    pub(super) fn sync_follow_up_suggestion(&mut self, cx: &mut Context<Self>) {
        let suggestion = self.follow_up_suggestion();
        self.input
            .update(cx, |input, cx| input.set_suggestion(suggestion, cx));
    }

    /// Drop the follow-up suggestion. Every path that changes what it was
    /// generated for (a new run, a mode switch, a settings toggle) calls this,
    /// so the key lives here alone.
    pub(super) fn clear_follow_up_suggestions(&mut self, cx: &mut Context<Self>) {
        self.extension_widgets
            .retain(|widget| widget.key != FOLLOW_UP_WIDGET);
        self.input
            .update(cx, |input, cx| input.set_suggestion(None, cx));
    }

    /// Escape takes the offer back, leaving the ordinary placeholder. Returns
    /// whether there was one to dismiss.
    pub(super) fn dismiss_follow_up_suggestion(&mut self, cx: &mut Context<Self>) -> bool {
        if self.input.read(cx).visible_suggestion().is_none() {
            return false;
        }
        self.clear_follow_up_suggestions(cx);
        cx.notify();
        true
    }

    /// Write the suggestion into the composer as an ordinary, undoable edit.
    /// It is never sent from here. Returns whether there was one to accept.
    pub(super) fn accept_follow_up_suggestion(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // The heartbeat may not have caught up with a mode switch yet.
        self.sync_follow_up_suggestion(cx);
        let Some(text) = self.input.read(cx).visible_suggestion() else {
            return false;
        };
        self.clear_follow_up_suggestions(cx);
        self.input
            .update(cx, |input, cx| input.insert_at_caret(&text, cx));
        window.focus(&self.input.read(cx).focus_handle(cx), cx);
        cx.notify();
        true
    }

    /// The composer's text field, with a Tab keycap after it while it offers a
    /// suggestion. The cap names the key and is the pointer's way to accept.
    fn composer_field(&self, theme: Theme, cx: &Context<Self>) -> impl IntoElement + use<> {
        let input = self.input.read(cx);
        let hint = input.visible_suggestion().map(|_| {
            let cap = div()
                .id("accept-follow-up-suggestion")
                .debug_selector(|| "accept-follow-up-suggestion".to_string())
                .rounded(Radius::Small.px(&theme))
                .cursor_pointer()
                .tip(tr!("shortcut.accept"))
                .lift(&theme, Lift::overlay(&theme))
                .on_click(cx.listener(|app, _, window, cx| {
                    app.accept_follow_up_suggestion(window, cx);
                }))
                .child(kbd_shortcut(platform::shortcuts::ACCEPT, &theme));
            // Centred on the first line, however many the suggestion takes.
            div()
                .flex_none()
                .h(input.line_height())
                .flex()
                .items_center()
                .child(cap)
        });
        div()
            .w_full()
            .flex()
            .items_start()
            .gap(DynamicSpacing::Base08.px(&theme))
            .child(self.input.clone())
            .children(hint)
    }

    /// Composer controls on one line. Access and workflow stay visible at every
    /// width; on a narrow column they show their icons alone.
    ///
    /// `theme` is the composer's own material scoped as a floating layer
    /// (`for_composer(..).for_floating()`), handed to every control in the
    /// row: they sit on the frosted composer, so their hover and pressed
    /// washes resolve to ink on that glass instead of opaque ramp steps.
    /// The pickers they open keep the app theme; they are their own layers.
    pub(super) fn composer_row(
        &self,
        theme: Theme,
        compact: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        // Wide: one unbroken line that never shrinks (#199). A wrapping,
        // shrinkable group could drop its last chip below the others when the
        // layout pass measured CJK labels a fraction wider than the sizing
        // pass did, and the card, sized from that pass, left it outside.
        // Narrow: access and workflow give up their labels, not their place.
        let gap = DynamicSpacing::Base04.px(&theme);
        let modes = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(gap)
            .child(self.add_menu_button(theme, cx))
            .child(self.access_chip(theme, compact, cx))
            .child(self.workflow_chip(theme, compact, cx));
        let send = div()
            .min_w_0()
            .flex()
            .flex_1()
            .items_center()
            .gap(gap)
            // Only a column too tight for icons and a send button on one line
            // moves this half under the other.
            .when(compact, |row| {
                row.min_w(theme.ui_px(COMPOSER_SEND_MIN_W))
            })
            .child(div().flex_1().min_w_0())
            // Model and thinking level sit nearly flush, as two pickers of one
            // setting; the gap keeps their hover washes from merging.
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base02.px(&theme))
                    .children(self.fast_mode_chip(theme, compact, cx))
                    .child(self.model_chip(theme, compact, cx))
                    .children(self.thinking_chip(theme, cx)),
            )
            .child(self.send_controls(theme, window, cx));
        div()
            .id("composer-row")
            .min_w_0()
            .flex()
            .items_center()
            .when(compact, |row| row.flex_wrap())
            .gap(gap)
            .child(modes)
            .child(send)
    }

    /// The access-mode chip: a lock glyph, the active mode's label, and a
    /// caret that turns over when the picker opens. Ghost style until
    /// hovered/open, matching the model chip.
    pub(super) fn access_chip(
        &self,
        theme: Theme,
        compact: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        // Supervised is the default, so its name is not news: the chip keeps the
        // glyph alone and names the mode on hover instead. A widened mode
        // (Full access, Auto-accept edits) is a deliberate departure from the
        // default, so that one keeps its label — there the label is the warning,
        // and it should be readable without hovering.
        //
        // The rule reads the mode only, never the open menu: a chip that grew a
        // label on click would shove the workflow chip sideways under the
        // pointer, and the open picker already names the active mode.
        // A remote host runs Supervised whatever this Mac's mode is (its
        // launch script pins it), so the chip shows that and says why.
        let remote = self.remote_host_name().map(str::to_owned);
        let mode = self.session_access_mode();
        let label = mode.label();
        let terse = compact || mode == AccessMode::default();
        let sandboxed = self.session_sandboxed();
        let tip = match &remote {
            Some(host) => tr!("remote.access_chip_tip", host = host.clone()),
            None => self.access_label(),
        };
        div()
            .flex()
            .flex_col()
            .items_start()
            .children(self.access_popup(cx))
            .child({
                let chip = ChipButton::new("access-chip", ChipStyle::Picker)
                    .selector("access-chip")
                    .icon(mode.icon())
                    .open(self.access_menu_open)
                    // The label already names the mode when it is visible;
                    // the terse (icon-only) chip names it in the tooltip.
                    .caret(!terse);
                let chip = if terse {
                    chip.tip(tip)
                } else if sandboxed {
                    chip.label(label).tip(tip)
                } else {
                    chip.label(label)
                };
                chip.on_mouse_up(&theme, cx.listener(Self::on_access_trigger_click))
            })
    }

    /// The shared picker caret. `chevron-down` at rest, so the chip reads as a
    /// menu that opens below it; a half-turn while the menu is open (animated,
    /// reduce-motion aware) so the turn reads as a transition. Resting flat when
    /// closed keeps there from being a reverse flicker. `fg` is the caret color
    /// while open.
    pub(super) fn chip_caret(
        open: bool,
        fg: gpui::Hsla,
        animation_id: &'static str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = *theme::get(cx);
        // One implementation for every picker caret in the app: a half turn on
        // the Interaction role, instant under Reduce Motion, and the ink
        // quietens while the menu is closed. A tree disclosure keeps the
        // right/down pair in `disclosure_chevron`; these chips open a menu.
        dropdown_chevron(
            animation_id,
            open,
            IconSize::XSmall.px(&theme),
            if open { fg } else { theme.text_muted },
            &theme,
        )
    }

    /// The access-mode picker popup, while open. Minimal rows: an icon tile,
    /// the mode name over its one-line description, and an accent check on the
    /// active mode. The popup owns the keyboard via the `AccessMenu` context
    /// and eases in rather than popping.
    pub(super) fn access_popup(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.access_menu_open {
            return None;
        }
        let theme = theme::get(cx).for_floating();
        let this = cx.weak_entity();
        let mut list = div().w_full().flex().flex_col();
        for (ix, mode) in AccessMode::ALL.iter().enumerate() {
            let mode = *mode;
            let highlighted =
                self.access_menu_highlight.selected(AccessMode::ALL.len()) == Some(ix);
            let selected = mode == self.access_mode;
            let this = this.clone();
            let entry = div().id(ElementId::NamedInteger("access-row".into(), ix as u64));
            list = list.child(
                picker_entry(entry, &theme)
                    .cursor_pointer()
                    .when(selected, |row| row.bg(theme.selected_wash()))
                    .lift(&theme, Lift::wash(&theme).only_if(!selected))
                    .cursor(highlighted, theme.selected_wash())
                    .on_hover(move |hovered, _, cx| {
                        if *hovered {
                            this.update(cx, |app, cx| {
                                if app.access_menu_highlight.selected(AccessMode::ALL.len())
                                    != Some(ix)
                                {
                                    app.access_menu_highlight.highlight(ix);
                                    cx.notify();
                                }
                            })
                            .ok();
                        }
                    })
                    .on_mouse_up(MouseButton::Left, {
                        let this = cx.weak_entity();
                        move |_, window, cx| {
                            this.update(cx, |app, cx| app.run_access_menu_item(ix, window, cx))
                                .ok();
                        }
                    })
                    .children(option_row(
                        &theme,
                        mode.icon(),
                        mode.label(),
                        mode.description_in(self.sandbox_active()),
                        selected,
                        highlighted,
                    )),
            );
        }

        let popup = popover_list(div(), &theme)
            .w(px(MODE_POPUP_W))
            .overflow_hidden()
            .key_context("AccessMenu")
            .track_focus(&self.access_menu_focus)
            .on_action(cx.listener(Self::on_access_menu_next))
            .on_action(cx.listener(Self::on_access_menu_prev))
            .on_action(cx.listener(Self::on_access_menu_confirm))
            .on_action(cx.listener(Self::on_access_menu_close))
            .dismiss_on_outside(cx.listener(|app, _, window, cx| {
                app.menu_dismissed_at.arm();
                app.close_access_menu(window, cx);
            }))
            .child(list);

        Some(crate::ui::popover::column_menu(
            popup,
            "anchored_popover-in-12",
            &theme,
        ))
    }

    /// The workflow-mode chip: the active session's scope, opening the
    /// Plan / Build / Ask picker. Ghost style until hovered/open, matching the
    /// access and model chips.
    pub(super) fn workflow_chip(
        &self,
        theme: Theme,
        compact: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        div()
            .flex()
            .flex_col()
            .items_start()
            .children(self.workflow_popup(cx))
            .child({
                let chip = ChipButton::new("workflow-chip", ChipStyle::Picker)
                    .selector("workflow-chip")
                    .icon(self.workflow_mode.icon())
                    .caret(!compact)
                    .open(self.workflow_menu_open);
                let chip = if compact {
                    chip.tip(self.workflow_mode.label())
                } else {
                    chip.label(self.workflow_mode.label())
                };
                // Read-only modes cannot edit; the lock says so at a glance,
                // matching the access chip's motif.
                let chip = if self.workflow_mode.is_read_only() {
                    chip.trailing(icon(
                        "icons/lock.svg",
                        IconSize::Indicator.px(&theme),
                        theme.text_muted,
                    ))
                } else {
                    chip
                };
                chip.on_mouse_up(&theme, cx.listener(Self::on_workflow_trigger_click))
            })
    }

    /// The workflow-mode picker popup, while open. Same construction as the
    /// access popup: an icon tile, the mode over its one-line hint, and an
    /// accent check on the active mode.
    pub(super) fn workflow_popup(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.workflow_menu_open {
            return None;
        }
        let theme = theme::get(cx).for_floating();
        let this = cx.weak_entity();
        let mut list = div().w_full().flex().flex_col();
        for (ix, mode) in WorkflowMode::ALL.iter().enumerate() {
            let mode = *mode;
            let highlighted = ix == self.workflow_menu_highlight.highlighted();
            let selected = mode == self.workflow_mode;
            let this = this.clone();
            let entry = div().id(ElementId::NamedInteger("workflow-row".into(), ix as u64));
            list = list.child(
                picker_entry(entry, &theme)
                    .cursor_pointer()
                    .when(selected, |row| row.bg(theme.selected_wash()))
                    .lift(&theme, Lift::wash(&theme).only_if(!selected))
                    .cursor(highlighted, theme.selected_wash())
                    .on_hover(move |hovered, _, cx| {
                        if *hovered {
                            this.update(cx, |app, cx| {
                                if app.workflow_menu_highlight.highlighted() != ix {
                                    app.workflow_menu_highlight.highlight(ix);
                                    cx.notify();
                                }
                            })
                            .ok();
                        }
                    })
                    .on_mouse_up(MouseButton::Left, {
                        let this = cx.weak_entity();
                        move |_, window, cx| {
                            this.update(cx, |app, cx| app.run_workflow_menu_item(ix, window, cx))
                                .ok();
                        }
                    })
                    .children(option_row(
                        &theme,
                        mode.icon(),
                        mode.label(),
                        mode.description(),
                        selected,
                        highlighted,
                    )),
            );
        }

        let popup = popover_list(div(), &theme)
            .w(px(MODE_POPUP_W))
            .overflow_hidden()
            .key_context("WorkflowMenu")
            .track_focus(&self.workflow_menu_focus)
            .on_action(cx.listener(Self::on_workflow_menu_next))
            .on_action(cx.listener(Self::on_workflow_menu_prev))
            .on_action(cx.listener(Self::on_workflow_menu_confirm))
            .on_action(cx.listener(Self::on_workflow_menu_close))
            .dismiss_on_outside(cx.listener(|app, _, window, cx| {
                app.menu_dismissed_at.arm();
                app.close_workflow_menu(window, cx);
            }))
            .child(list);

        Some(crate::ui::popover::column_menu(
            popup,
            "anchored_popover-in-13",
            &theme,
        ))
    }

    /// Quiet inline hints immediately left of the context meter, including
    /// with an empty draft so running-send modes remain discoverable.
    fn composer_send_hints(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = *theme::get(cx);
        div()
            .id("composer-send-hints")
            .debug_selector(|| "composer-send-hints".to_string())
            .min_w_0()
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base12.px(&theme))
            .text_color(theme.text_muted)
            .children(
                composer_send::shortcut_hints(theme.ui.composer_send_mode, self.is_running())
                    .into_iter()
                    .enumerate()
                    .map(|(ix, (keys, action))| {
                        // Match the adjacent footer controls without adding click behavior.
                        // Bespoke: inert — the send hints borrow a button frame only to align with the footer controls; nothing here is pressable.
                        button_frame(div().id(("composer-hint", ix)), &theme, ButtonSize::Default)
                            .role(gpui::Role::Group)
                            .flex_shrink_1()
                            .min_w_0()
                            .child(
                                div()
                                    .debug_selector(|| "composer-hint-keys".to_string())
                                    .flex_none()
                                    .child(kbd_shortcut(keys, &theme)),
                            )
                            .child(
                                div()
                                    .debug_selector(|| "composer-hint-label".to_string())
                                    .truncate()
                                    .child(action),
                            )
                    }),
            )
    }

    /// The composer's "+" button and its add menu (anchored above the
    /// button, same deferred pattern as the chip pickers). The menu carries
    /// the `AddMenu` key context, so ↑/↓/Enter/Escape drive it while open.
    pub(super) fn add_menu_button(&self, theme: Theme, cx: &Context<Self>) -> impl IntoElement + use<> {
        div()
            .flex()
            .flex_col()
            .items_start()
            .children(self.add_menu_popup(cx))
            .child(
                IconButton::new("attach-chip", "icons/plus.svg")
                    .open(self.add_menu_open)
                    .tip(tr!("composer.add"))
                    .faded(&theme, |el| {
                        el.on_mouse_up(MouseButton::Left, cx.listener(Self::on_add_trigger_click))
                    }),
            )
    }

    /// The add menu popup, while open. Real actions only: attach an image,
    /// attach any file (by path at the caret), or start an @-mention.
    pub(super) fn add_menu_popup(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.add_menu_open {
            return None;
        }
        let theme = theme::get(cx).for_floating();
        let this = cx.weak_entity();
        let mut list = div().w_full().flex().flex_col();
        let items = self.add_menu_items();
        for (ix, (icon_path, label, hint)) in items.iter().enumerate() {
            let highlighted = self.add_menu_highlight.selected(items.len()) == Some(ix);
            let this = this.clone();
            let entry = div().id(ElementId::NamedInteger("add-menu-row".into(), ix as u64));
            list = list.child(
                picker_entry(entry, &theme)
                    .h(picker::entry_height(&theme))
                    .flex_none()
                    .cursor_pointer()
                    .lift(&theme, Lift::wash(&theme))
                    .cursor(highlighted, theme.selected_wash())
                    .on_hover(move |hovered, _, cx| {
                        if *hovered {
                            this.update(cx, |app, cx| {
                                if app.add_menu_highlight.selected(items.len()) != Some(ix)
                                {
                                    app.add_menu_highlight.highlight(ix);
                                    cx.notify();
                                }
                            })
                            .ok();
                        }
                    })
                    .on_mouse_up(MouseButton::Left, {
                        let this = cx.weak_entity();
                        move |_, window, cx| {
                            this.update(cx, |app, cx| app.run_add_menu_item(ix, window, cx))
                                .ok();
                        }
                    })
                    .child(icon(
                        icon_path,
                        context_menu::ICON.px(&theme),
                        theme.text_muted,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(if highlighted {
                                theme.text_primary
                            } else {
                                theme.text_secondary
                            })
                            .child(tr!(*label)),
                    )
                    .when(!hint.is_empty(), |row| row.child(menu_hint(*hint, &theme))),
            );
        }

        let popup = picker_surface(div(), &theme)
            .when(items.len() > 3, |menu| menu.w(picker::compact_width(&theme)))
            .py(picker::list_padding_y(&theme))
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base01.px(&theme))
            .overflow_hidden()
            // The menu owns the keyboard while open (`AddMenu` bindings in
            // main.rs sit deeper than the global escape/enter).
            .key_context("AddMenu")
            .track_focus(&self.add_menu_focus)
            .on_action(cx.listener(Self::on_add_menu_next))
            .on_action(cx.listener(Self::on_add_menu_prev))
            .on_action(cx.listener(Self::on_add_menu_confirm))
            .on_action(cx.listener(Self::on_add_menu_close))
            .dismiss_on_outside(cx.listener(|app, _, window, cx| {
                // Arm the click-through guard so the same click's mouse-up
                // on the "+" button doesn't re-open the menu.
                app.menu_dismissed_at.arm();
                app.close_add_menu(window, cx);
            }))
            .child(list);

        Some(crate::ui::popover::column_menu(
            popup,
            "anchored_popover-in-14",
            &theme,
        ))
    }

    /// The anchored popup for `kind`, when that picker is open. `deferred`
    /// paints it on top of everything; `anchored` takes it out of the layout
    /// and pins its bottom-left corner just above the chip, flipping at the
    /// window edges via `snap_to_window_with_margin`.
    pub(super) fn chip_popup(
        &self,
        kind: PickerKind,
        theme: &Theme,
    ) -> Option<impl IntoElement + use<>> {
        self.model_selector
            .clone()
            .and_then(|(open_kind, selector)| {
                (open_kind == kind).then(move || {
                    crate::ui::popover::column_menu(selector, "anchored_popover-in-15", theme)
                })
            })
    }

    /// The model chip: provider glyph + model name, then a caret only when no
    /// thinking chip follows. Ghost style — configuration is secondary to the
    /// prompt, so chips carry no border or fill until hovered/open. `compact`
    /// clamps the label so narrow windows keep Send reachable.
    pub(super) fn model_chip(
        &self,
        theme: Theme,
        compact: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        // A run in flight dims the chip and swallows clicks until it settles.
        let disabled = self.is_running();
        let open = !disabled && self.picker_is_open(PickerKind::Model);
        let chip = ChipButton::new("model-chip", ChipStyle::Picker)
            .size(ButtonSize::Medium)
            .selector("model-chip")
            .shrink()
            .leading(icon_dyn(
                provider_icon(&self.model_provider),
                ButtonSize::Medium.icon_size().px(&theme),
                provider_mark_color(
                    &self.model_provider,
                    &theme,
                    if disabled {
                        theme.text_disabled
                    } else {
                        theme.text_muted
                    },
                ),
            ))
            .label(self.model_label.clone())
            .label_max_w(px(if compact { 120. } else { 220. }))
            .tip(self.model_label.clone())
            .disabled(disabled)
            .open(open)
            .on_mouse_up(&theme, cx.listener(Self::on_model_trigger_click));
        div()
            .min_w_0()
            .flex()
            .flex_col()
            .items_start()
            .relative()
            .children(self.chip_popup(PickerKind::Model, theme::get(cx)))
            .child(chip)
            // Record where the chip row starts, for the picker's height cap.
            // The thinking chip sits on the same row, so one edge serves both.
            .child(record_top(self.chip_top.clone()))
    }

    /// The thinking-level chip: the reasoning level in muted ink + caret,
    /// flush after the model chip so the two read as one "Model Level ▾"
    /// setting. No level glyph — the word names the level, and a second
    /// icon beside the provider mark doubled the toolbar's iconography.
    ///
    /// Absent when the active model offers nothing to pick. pi reports `["off"]`
    /// for a model without reasoning, and an empty list before the levels have
    /// arrived, so a chip there would advertise a setting that cannot move. It
    /// appears with the first real ladder, and ⌘T plus the palette's Choose
    /// Thinking Level keep the picker reachable whenever it has options.
    pub(super) fn thinking_chip(&self, theme: Theme, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.can_choose_thinking() {
            return None;
        }
        // A run in flight dims the chip and swallows clicks until it settles.
        let disabled = self.is_running();
        let open = !disabled && self.picker_is_open(PickerKind::Thinking);
        let chip = ChipButton::new("thinking-chip", ChipStyle::Picker)
            .size(ButtonSize::Medium)
            .selector("thinking-chip")
            .tip(commands::tooltip(CommandId::ChooseThinking, false))
            .label(thinking_display(&self.thinking_label))
            .disabled(disabled)
            .open(open)
            .on_mouse_up(&theme, cx.listener(Self::on_thinking_trigger_click));
        Some(
            div()
                .flex()
                .flex_col()
                .items_start()
                .children(self.chip_popup(PickerKind::Thinking, theme::get(cx)))
                .child(chip)
                .into_any_element(),
        )
    }

    /// The fast mode switch, before the model it belongs to and only on models
    /// with a fast rate. The bolt is an outline when off and gold when on, the
    /// favorite star's two states. The label carries the cost, so it is read
    /// before the switch is turned on; narrow, the bolt stands alone and the tip
    /// has the cost. Unlike the two pickers it works during a run: turning it off
    /// there stops the extra cost at the next request.
    pub(super) fn fast_mode_chip(
        &self,
        theme: Theme,
        compact: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let rate = self.fast_rate()?;
        let (glyph, ink) = if self.fast_mode {
            ("icons/flash-filled.svg", theme.warning)
        } else {
            ("icons/flash.svg", theme.text_muted)
        };
        let chip = ChipButton::new("fast-mode-chip", ChipStyle::Picker)
            .size(ButtonSize::Medium)
            .selector("fast-mode-chip")
            .glyph_toggle(self.fast_mode)
            .leading(icon(glyph, ButtonSize::Medium.icon_size().px(&theme), ink))
            .tip(rate.tip());
        let chip = if compact { chip } else { chip.label(rate.label()) };
        Some(
            chip.on_mouse_up(
                &theme,
                cx.listener(|app, _: &MouseUpEvent, _, cx| app.toggle_fast_mode(cx)),
            )
            .into_any_element(),
        )
    }

    /// The new-task backdrop layer: the configured wallpaper, or the default
    /// dot grid, absolutely filling the whole chat column below the top bar —
    /// behind the empty state, the floating composer, and the status bar
    /// alike, so the surface is continuous behind all three.
    ///
    /// It lives here rather than inside the empty state because the empty
    /// state is only the `flex_1` slot above the composer: a backdrop scoped
    /// to it ended at the composer's top edge and left the bottom of the
    /// window on a flat slab. An active chat paints no backdrop at all: it
    /// sits on the workspace card's flat fill, so the transcript's scroll
    /// fade (which ends on that fill) never shows a band.
    pub(super) fn new_task_backdrop(
        &mut self,
        theme: Theme,
        phase: f32,
        empty: bool,
        reduce_motion: bool,
    ) -> Option<AnyElement> {
        if !empty {
            return None;
        }
        // A configured wallpaper owns this region. Full-window paints it at
        // the root (behind the sidebar too); hero-only paints exactly this
        // backdrop rect, below the shared top bar. With no wallpaper the page
        // is plain: the workspace card's own fill, no field and no monogram.
        let wallpaper = crate::wallpaper::settings();
        if wallpaper.enabled() {
            // The flag is left alone here: `render` cleared it, and a
            // full-window dithered wallpaper painted at the root has already
            // set it. Only a dithered hero picture sets it below.
            if wallpaper.mode == crate::wallpaper::WallpaperMode::FullWindow {
                return None;
            }
            // Hero places the picture only on this page, so it is live here
            // whenever the window is frontmost.
            let layer = crate::wallpaper::layer(theme, reduce_motion, phase, self.window_active);
            if layer.is_some() && wallpaper.animates() {
                self.backdrop_live = true;
            }
            return Some(
                div()
                    .id("new-task-backdrop")
                    .debug_selector(|| "new-task-backdrop".to_string())
                    .absolute()
                    .top(px(TOP_BAR_H))
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .children(layer)
                    .into_any_element(),
            );
        }
        // No wallpaper: nothing to paint and nothing to animate, so the
        // field's clock never starts.
        self.backdrop_live = false;
        None
    }

    pub(super) fn composer_frame(
        theme: &Theme,
        file_drag_hovered: bool,
    ) -> gpui::Stateful<gpui::Div> {
        let radius = input::composer_radius(theme);
        div()
            .id("composer-box")
            .debug_selector(|| "composer-box".to_string())
            .w_full()
            .relative()
            .bg(theme.composer_frame_fill())
            .rounded(radius)
            .frosted_floating_card(
                theme,
                Self::composer_border_color(theme, file_drag_hovered),
                radius,
            )
            .text_size(TextSize::Reading.px(theme))
            .flex()
            .flex_col()
    }

    /// The raised card the message is written in, at the head of the frame. It
    /// covers the frame's own outline on three sides, so the two share one
    /// silhouette and never draw a double line.
    fn composer_card(theme: &Theme) -> gpui::Stateful<gpui::Div> {
        let edge = if theme.wallpaper.active {
            theme.hairline()
        } else {
            theme.border_strong
        };
        div()
            .id("composer-card")
            .debug_selector(|| "composer-card".to_string())
            .min_w_0()
            .mt(-crate::theme::tokens::BORDER_WIDTH)
            .mx(-crate::theme::tokens::BORDER_WIDTH)
            .bg(theme.composer_fill())
            .rounded(input::composer_radius(theme))
            .border_1()
            .border_color(edge)
            .shadow(theme.card_shadow())
            .flex()
            .flex_col()
    }

    /// The frame's outline: quieter than the input card's, steady on focus;
    /// only a file drag lights it with the accent.
    pub(super) fn composer_border_color(theme: &Theme, file_drag_hovered: bool) -> Hsla {
        if file_drag_hovered {
            theme.accent
        } else {
            theme.hairline_subtle()
        }
    }

    /// Width of the chat column after every visible dock has taken its share.
    /// The workspace picker uses this same measurement instead of treating the
    /// window minus the sidebar as the available area, so Explorer and Review
    /// cannot push its fixed-width card away from the folder chip.
    ///
    /// A panel lying over the page takes nothing from it.
    pub(super) fn main_area_width(&self, window: &Window, cx: &App) -> Pixels {
        let step = super::window_fit::Step::of(window.viewport_size().width);
        let sidebar = if sidebar_shows(self.active_sidebar_visible(), self.settings_open)
            && !step.sidebar_floats()
        {
            self.sidebar_width
        } else {
            px(0.)
        };
        let dock = if self.dock_floats(cx) { px(0.) } else { self.dock_width(cx) };
        (window.viewport_size().width - sidebar - dock).max(px(0.))
    }

    /// Whether an open right dock lies over the conversation. An expanded
    /// Review pane is the page itself, at every width.
    pub(super) fn dock_floats(&self, cx: &App) -> bool {
        self.window_step.dock_floats() && !self.sidepane.read(cx).is_full_width()
    }

    /// The width of whichever right dock is open.
    fn dock_width(&self, cx: &App) -> Pixels {
        let pane_open = self.sidepane.read(cx).is_open();
        let explorer = self.project_panel.read(cx).is_open() && !self.settings_open && !pane_open;
        let review = pane_open
            && !self.settings_open
            && !self.usage_open
            && self.dependencies_ready();
        let mut width = self.session_details_width(cx) + self.subagent_dock_width(cx);
        if explorer {
            width += self.project_panel.read(cx).width();
        }
        if review {
            width += self.sidepane.read(cx).width();
        }
        width
    }

    /// Whether the session-details panel takes the right dock this frame. It
    /// is hidden while Settings owns the window, and gives way to Review or
    /// the Explorer if either is showing (opening them clears it anyway).
    pub(super) fn session_details_visible(&self, cx: &App) -> bool {
        self.session_details_open
            && self.session_has_details()
            && !self.settings_open
            && !self.sidepane.read(cx).is_open()
            && !self.project_panel.read(cx).is_open()
            && !self.subagent_dock_visible(cx)
    }

    /// Whether the Subagents dock takes the right dock this frame: it is
    /// open, this session has an entry to show, and neither Review nor the
    /// Explorer holds the slot (opening either closes it anyway). Hidden
    /// while Settings owns the window, like the other docks.
    pub(super) fn subagent_dock_visible(&self, cx: &App) -> bool {
        self.subagent_dock_open
            && !self.transcript.dock_tabs().is_empty()
            && !self.settings_open
            && !self.sidepane.read(cx).is_open()
            && !self.project_panel.read(cx).is_open()
    }

    /// The width the Subagents dock takes from the main area: Review's docked
    /// width, so trading one dock for the other never moves the chat's edge.
    pub(super) fn subagent_dock_width(&self, cx: &App) -> Pixels {
        if self.subagent_dock_visible(cx) {
            self.sidepane.read(cx).docked_width()
        } else {
            px(0.)
        }
    }

    /// Whether this session has anything for the live computer-use band to
    /// show: a grant, full-screen control, or a stream that stopped and says
    /// why. The band rides on the composer tray; there is no right dock.
    #[cfg(target_os = "macos")]
    pub(super) fn computer_dock_has_content(&self) -> bool {
        self.computer.is_some() && self.computer_dock.has_content()
    }

    /// App control is macOS-only: elsewhere the band has nothing to show.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn computer_dock_has_content(&self) -> bool {
        false
    }

    /// Whether there is a session to describe. The new-task page (no
    /// transcript yet) has no name, context or identifiers worth showing, so
    /// the chip and the panel stay hidden until the first message lands; a
    /// panel the user left open comes back with it.
    pub(super) fn session_has_details(&self) -> bool {
        !self.transcript.is_empty()
    }

    /// The width the session-details dock takes from the main area: its card
    /// plus the gutter beside the chat, or nothing while it is hidden.
    pub(super) fn session_details_width(&self, cx: &App) -> Pixels {
        if self.session_details_visible(cx) {
            self.session_details_extent(theme::get(cx))
        } else {
            px(0.)
        }
    }

    /// The session-details dock's width, open or not: the reader's own, or one
    /// that suits the UI font, held to what the window can give it. The held
    /// width is never saved, so a wider window brings the reader's back.
    pub(super) fn session_details_extent(&self, theme: &Theme) -> Pixels {
        self.session_details_w
            .unwrap_or_else(|| theme.ui_px(SESSION_DETAILS_W))
            .clamp(px(SESSION_DETAILS_MIN_W), px(SESSION_DETAILS_MAX_W))
            .min(self.session_details_ceiling)
    }

    /// Drag the session-details dock to `width`, and remember it.
    pub(super) fn set_session_details_w(&mut self, width: Pixels, cx: &mut Context<Self>) {
        let width = width
            .min(self.session_details_ceiling)
            .clamp(px(SESSION_DETAILS_MIN_W), px(SESSION_DETAILS_MAX_W));
        if self.session_details_w != Some(width) {
            self.session_details_w = Some(width);
            crate::layout::set_details_width(f32::from(width));
            cx.notify();
        }
    }

    /// Which right-dock occupants would show now: Explorer, Review, session
    /// details, Subagents. At most one wins the slot (`right_dock_slide`).
    fn right_dock_visibility(&self, cx: &Context<Self>) -> (bool, bool, bool, bool) {
        let pane_open = self.sidepane.read(cx).is_open();
        let explorer_visible =
            self.project_panel.read(cx).is_open() && !self.settings_open && !pane_open;
        let pane_visible = pane_open
            && !self.settings_open
            && !self.usage_open
            && self.dependencies_ready();
        let details_visible = self.session_details_visible(cx);
        let subagents_visible = self.subagent_dock_visible(cx);
        (explorer_visible, pane_visible, details_visible, subagents_visible)
    }

    /// Whether a right dock is open beside the chat column, and so owns the
    /// workspace card's bottom-right corner (D31).
    pub(super) fn right_dock_open(&self, cx: &Context<Self>) -> bool {
        let (explorer, review, details, subagents) = self.right_dock_visibility(cx);
        explorer || review || details || subagents
    }

    /// The right dock's slot, sliding.
    ///
    /// Review, the Subagents dock, the Explorer and session details all live in
    /// this one slot — `*_visible` makes them mutually exclusive — so they share
    /// one slide, one width and one edge. `DESIGN.md` §Motion System names the
    /// animated property for a panel's open and close as *the panel's own
    /// width*, which is what `motion::panel::slide` eases; the chat column beside
    /// it takes the space back on the same curve.
    ///
    /// Answers `None` once the slot is closed and at rest, so a closed dock is
    /// not in the tree at all and costs nothing to render.
    ///
    /// It re-derives the three `*_visible` flags the render already computed —
    /// they also size the chat column and the top bar — so this method can be
    /// called on its own. Keep the two definitions in step; the pair that
    /// would diverge is `pane_visible`'s exclusion list.
    pub(super) fn right_dock_slide(
        &mut self,
        theme: Theme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (explorer_visible, pane_visible, details_visible, subagents_visible) =
            self.right_dock_visibility(cx);
        let open = explorer_visible || pane_visible || details_visible || subagents_visible;

        let slot = if explorer_visible {
            RightDock::Explorer
        } else if pane_visible {
            RightDock::Review
        } else if subagents_visible {
            RightDock::Subagents
        } else if details_visible {
            RightDock::Details
        } else {
            // Closing: keep painting the dock that was here. Every `*_visible`
            // flag is already false, and the slide still has a card to move.
            self.right_dock_slot
        };
        if open {
            self.right_dock_slot = slot;
        }

        // The extent only has to survive the close, and every dock keeps the
        // width the reader dialled in after it shuts.
        let extent = match slot {
            RightDock::Explorer => self.project_panel.read(cx).width(),
            RightDock::Review => self.sidepane.read(cx).width(),
            RightDock::Details => self.session_details_extent(&theme),
            RightDock::Subagents => self.sidepane.read(cx).docked_width(),
            RightDock::None => px(0.),
        };

        crate::motion::slide(
            crate::motion::Slide {
                name: crate::motion::panel::RIGHT_DOCK,
                open,
                extent,
                anchor: crate::motion::Anchor::Right,
                // A closed dock is not rendered at all: Review, Explorer and
                // details each build real content every frame they are asked to.
                mount: crate::motion::Mount::WhileOpen,
            },
            &theme,
            || match slot {
                RightDock::Explorer => self.project_panel.clone().into_any_element(),
                // Review is the diff and only the diff; a subagent's response
                // has its own dock (#190).
                RightDock::Review => self.sidepane.clone().into_any_element(),
                RightDock::Subagents => {
                    self.render_subagent_dock(theme, window.viewport_size().height, cx)
                }
                RightDock::Details => self.render_session_details_panel(cx),
                RightDock::None => div().into_any_element(),
            },
        )
    }

    /// The project picker at the head of the new-task page's context row. A
    /// session does not have one: its project is fixed, and the top bar names
    /// it. `settling` closes it as the composer docks, so the branch beside it
    /// slides to the edge instead of jumping there.
    pub(super) fn project_chip(
        &self,
        theme: Theme,
        menus_below: bool,
        settling: bool,
        settle_gen: u64,
        cx: &Context<Self>,
    ) -> AnyElement {
        let picker_open = self.workspace_picker.is_some();
        let cwd = self
            .current_workspace
            .clone()
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        // A remote task names its host, and the tooltip says exactly where
        // the agent runs; the local folder is not where this task works.
        let (folder_name, path_label) = match &self.remote {
            Some(host) => (host.name.clone(), host.location()),
            None => (
                sessions::workspace_label(&cwd),
                cwd.to_string_lossy().into_owned(),
            ),
        };
        let size = ButtonSize::Medium;
        let glyph = size.icon_size().px(&theme);

        // Bespoke: it needs track_focus plus a key context and action the chip
        // owner does not expose.
        let chip = button_frame(div().id("pick-folder"), &theme, size)
            .debug_selector(|| "new-task-folder".to_string())
            // It truncates inside its slot instead of pushing the branch and
            // working-directory controls off the row on a narrow window.
            .min_w_0()
            .max_w_full()
            .overflow_hidden()
            .text_color(theme.text_secondary)
            .when(picker_open, |chip| {
                chip.bg(theme.pressed_wash()).text_color(theme.text_primary)
            })
            .lift(&theme, Lift::wash(&theme).only_if(!picker_open))
            .cursor_pointer()
            .pressed_state(
                &theme,
                if picker_open {
                    PressedRamp::Selected
                } else {
                    PressedRamp::Wash
                },
            )
            .track_focus(&self.new_task_folder_focus)
            .tip(path_label)
            .key_context("NewTaskFolder")
            .on_action(
                cx.listener(|app, _: &crate::OpenWorkspacePicker, window, cx| {
                    app.toggle_workspace_picker(window, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|app, _, window, cx| app.toggle_workspace_picker(window, cx)),
            )
            .child(if self.remote.is_some() {
                icon("icons/server-stack.svg", glyph, theme.text_secondary).into_any_element()
            } else {
                Self::workspace_mark(
                    self.workspace_logo.as_ref(),
                    glyph,
                    Radius::Small.px(&theme),
                    theme.text_secondary,
                )
            })
            .child(
                div()
                    .debug_selector(|| "new-task-folder-name".to_string())
                    .min_w_0()
                    .truncate()
                    .child(folder_name),
            )
            .child(Self::chip_caret(
                picker_open,
                theme.text_primary,
                "workspace-caret-turn",
                cx,
            ));

        let slot = div()
            .relative()
            .min_w_0()
            .max_w(px(PROJECT_CHIP_MAX_W))
            .child(chip)
            .children(self.workspace_picker_popup(menus_below, theme::get(cx)));
        if !settling {
            return slot.into_any_element();
        }
        slot.overflow_hidden()
            .with_animation(
                ElementId::NamedInteger("new-task-project".into(), settle_gen),
                Animation::new(Motion::Travel.duration(&theme)).with_easing(new_task::slide_easing),
                move |el, progress| {
                    let (width, ink) = new_task::project_chip(progress);
                    el.max_w(px(PROJECT_CHIP_MAX_W * width)).opacity(ink)
                },
            )
            .into_any_element()
    }

    /// The folder row's leading mark: the project's own logo when one was
    /// found, the folder glyph otherwise. One size for both, so the name's
    /// leading edge never shifts between projects.
    fn workspace_mark(
        logo: Option<&Arc<Image>>,
        size: Pixels,
        radius: Pixels,
        folder_color: gpui::Hsla,
    ) -> AnyElement {
        match logo {
            Some(logo) => img(ImageSource::Image(logo.clone()))
                .size(size)
                .flex_none()
                .rounded(radius)
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            None => icon("icons/folder.svg", size, folder_color).into_any_element(),
        }
    }

    /// Whether every required runtime dependency is installed.
    pub(super) fn dependencies_ready(&self) -> bool {
        onboarding::all_required_installed(&self.deps)
    }

    /// Leave the setup page. Only reachable on request: the page also shows
    /// when something is missing, and then there is nothing to go back to.
    pub(super) fn close_setup(&mut self, cx: &mut Context<Self>) {
        self.setup_open = false;
        cx.notify();
    }

    /// Re-run the dependency probe and, if `pi` just became available, spawn
    /// the agent client. Runs the probe off the main thread and spins the
    /// setup page's Refresh button while it's in flight.
    pub(super) fn refresh_setup(&mut self, cx: &mut Context<Self>) {
        if self.refreshing {
            return; // ignore double-clicks while a refresh is running
        }
        self.refreshing = true;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let (deps, host, pi_install) = cx
                .background_executor()
                .spawn(async {
                    // Short pause so the spinner reads as "working" rather than
                    // a flash before the probe returns.
                    std::thread::sleep(Duration::from_millis(250));
                    let deps = onboarding::check_dependencies();
                    let mut installation =
                        crate::pi_install::detect_from_bin(onboarding::locate("pi"));
                    installation.version = deps
                        .iter()
                        .find(|dep| dep.bin == "pi")
                        .and_then(|dep| dep.version.clone());
                    (deps, platform::host(), installation)
                })
                .await;
            let ready = onboarding::all_required_installed(&deps);
            let _ = this.update(cx, |app, cx| {
                app.deps = deps;
                app.host = host;
                app.pi_install = pi_install;
                app.refreshing = false;
                app.sync_terminal_active(cx);
                if ready && app.client.is_none() {
                    let workspace = app
                        .current_workspace
                        .clone()
                        .or_else(|| std::env::current_dir().ok())
                        .unwrap_or_else(|| PathBuf::from("."));
                    match app.spawn_pi(&workspace, true) {
                        Ok(client) => {
                            app.client = Some(client);
                            app.mcp_stamp = app.mcp.fingerprint_for(Some(&workspace));
                            app.send(CommandBody::GetState, "get_state");
                            app.refresh_catalogs();
                            app.toast_success(tr!("view.connected"));
                        }
                        Err(err) => app.toast_error(tr!("runtime.pi_spawn_failed", error = err)),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Full-page setup screen shown when a required dependency is missing.
    pub(super) fn render_onboarding(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = *theme::get(cx);
        let missing = onboarding::missing_required_count(&self.deps);
        // Opened from Settings → About on a provisioned machine, the page is
        // a report rather than a checklist, so it says so.
        let asked_for = missing == 0;

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .relative()
            .overflow_hidden()
            // Setup contains text throughout the page; the binary new-task
            // screen cannot provide a reliable contrast behind that text.
            .bg(theme.background)
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .px(DynamicSpacing::Base24.px(&theme))
                    .pb(DynamicSpacing::Base40.px(&theme))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(560.))
                            .flex()
                            .flex_col()
                            .gap(px(18.))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .size(px(44.))
                                            .rounded_full()
                                            .bg(theme.accent.opacity(0.12))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(icon(
                                                "icons/spark.svg",
                                                IconSize::Custom(18. / 16.).px(&theme),
                                                theme.accent_text,
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(theme.ui_px(22.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.text_primary)
                                            .child(tr!("view.set_up_orbit")),
                                    )
                                    .child(
                                        div()
                                            .max_w(px(420.))
                                            .text_size(TextSize::Default.px(&theme))
                                            .text_color(theme.text_muted)
                                            .text_align(TextAlign::Center)
                                            .child(if asked_for {
                                                tr!("view.setup_complete_hint")
                                            } else {
                                                tr!("view.setup_missing_hint")
                                            }),
                                    ),
                            )
                            .child(div().flex().flex_col().gap(px(10.)).children(
                                self.deps.iter().enumerate().map(|(ix, dep)| {
                                    self.render_dependency_row(dep, ix, cx).into_any_element()
                                }),
                            ))
                            .child(self.render_host_facts(cx))
                            // An npm-managed pi cannot update in place; the
                            // official installer migrates it. The click is the
                            // confirmation before it removes the npm package.
                            .when(self.pi_install.kind.is_npm(), |col| {
                                col.child(self.render_pi_migration(cx))
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(14.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(DynamicSpacing::Base06.px(&theme))
                                            .text_size(TextSize::Small.px(&theme))
                                            .text_color(theme.text_muted)
                                            .child(
                                                // Green once nothing is
                                                // missing: the page doubles
                                                // as a health report.
                                                div().size(px(8.)).rounded_full().bg(
                                                    if missing > 0 {
                                                        theme.error
                                                    } else {
                                                        theme.success
                                                    },
                                                ),
                                            )
                                            .child(if missing > 0 {
                                                tr!("setup.missing_count", count = missing)
                                            } else {
                                                tr!("setup.ready")
                                            }),
                                    )
                                    .child(
                                        // Medium, like the Done button beside it.
                                        Button::new("refresh-setup", ButtonVariant::Ghost)
                                            .leading(refresh_glyph(
                                            "refresh-spin",
                                            ButtonSize::Medium.icon_size().px(&theme),
                                            self.refreshing,
                                            theme.text_secondary,
                                            theme,
                                        ))
                                            .label(if self.refreshing {
                                                    tr!("common.checking")
                                                } else {
                                                    tr!("common.refresh")
                                                })
                                            .loading(self.refreshing)
                                            .on_click(&theme, {
                                            let this = cx.entity();
                                            move |_, _window, cx| {
                                                this.update(cx, |app, cx| {
                                                    app.refresh_setup(cx);
                                                });
                                            }
                                        }),
                                    )
                                    // Only offered when the page was opened on
                                    // request — with something missing, the
                                    // setup page is the app.
                                    .when(asked_for, |footer| {
                                        footer.child(self.runtime_button(
                                            "setup-done",
                                            &tr!("common.done"),
                                            true,
                                            theme,
                                            cx.entity(),
                                            OrbitApp::close_setup,
                                        ))
                                    }),
                            ),
                    ),
            )
    }

    /// The machine and the paths Orbit reads and writes, under the
    /// dependency list: the OS it is running on, pi's session store, and
    /// Orbit's own config directory.
    ///
    /// Nothing here is installable, so these are quiet rows rather than
    /// dependency cards — but they are what the install commands above have
    /// to work against, and the first thing to check when the app comes up
    /// with an empty sidebar.
    pub(super) fn render_host_facts(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = *theme::get(cx);
        let mut facts = onboarding::host_facts(&self.host);
        // The pi install rows follow the OS and store paths: how pi arrived,
        // where it resolves, and its version.
        facts.extend(onboarding::pi_install_facts(&self.pi_install));
        div()
            .w_full()
            // A panel that hugs its rows: the setup page centres its column, so
            // a shrinkable child here would be clipped instead of grown.
            .flex_none()
            .rounded(panel::RADIUS.px(&theme))
            .border_1()
            .border_color(theme.hairline())
            .overflow_hidden()
            .children(facts.iter().enumerate().map(|(ix, fact)| {
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base12.px(&theme))
                    .px(px(14.))
                    .py(DynamicSpacing::Base08.px(&theme))
                    // Rows are separated by a hairline, so the group reads as
                    // one panel rather than three.
                    .when(ix > 0, |row| row.border_t_1().border_color(theme.hairline()))
                    .child(
                        div()
                            .w(px(88.))
                            .flex_none()
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_muted)
                            .child(fact.label.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_secondary)
                            .child(fact.value.clone()),
                    )
                    .children(fact.note.clone().map(|note| {
                        div()
                            .flex_none()
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(if fact.alert {
                                theme.error
                            } else {
                                theme.text_muted
                            })
                            .child(note)
                    }))
            }))
    }

    /// The npm → official-install migration panel. Shown only when pi was
    /// installed with npm; the button is the explicit confirmation before the
    /// official installer removes the npm package. User data is untouched.
    pub(super) fn render_pi_migration(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = *theme::get(cx);
        let migrating = self.pi_migrating;
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base08.px(&theme))
            .px(px(14.))
            .py(DynamicSpacing::Base12.px(&theme))
            .rounded(panel::RADIUS.px(&theme))
            .bg(theme.surface_elevated)
            .border_1()
            .border_color(theme.hairline())
            .child(
                div()
                    .text_size(TextSize::Default.px(&theme))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_primary)
                    .child(tr!("pi_update.migrate_title")),
            )
            .child(
                div()
                    .text_size(TextSize::Small.px(&theme))
                    .text_color(theme.text_muted)
                    .child(tr!("pi_update.migrate_note")),
            )
            .child(
                Button::new("pi-migrate", ButtonVariant::Ghost)
                    .label(if migrating {
                        tr!("pi_update.migrating")
                    } else {
                        tr!("pi_update.migrate")
                    })
                    .loading(migrating)
                    .on_click(&theme, {
                        let this = cx.entity();
                        move |_, _window, cx| {
                            this.update(cx, |app, cx| app.migrate_pi_install(cx));
                        }
                    }),
            )
    }

    /// One dependency row: status dot, name + detail, and either a version
    /// chip (installed) or the install command with a copy affordance.
    pub(super) fn render_dependency_row(
        &self,
        dep: &Dependency,
        ix: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let theme = *theme::get(cx);
        let status_color = if dep.installed {
            theme.success
        } else {
            theme.error
        };

        div()
            .w_full()
            .px(px(14.))
            .py(DynamicSpacing::Base12.px(&theme))
            .rounded(panel::RADIUS.px(&theme))
            .bg(theme.surface_elevated)
            .border_1()
            .border_color(theme.hairline())
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base12.px(&theme))
            .child(div().size(px(9.)).rounded_full().bg(status_color))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(DynamicSpacing::Base03.px(&theme))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(DynamicSpacing::Base08.px(&theme))
                            .child(
                                div()
                                    .text_size(TextSize::Default.px(&theme))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text_primary)
                                    .child(dep.name),
                            )
                            .child(
                                div()
                                    .text_size(TextSize::Small.px(&theme))
                                    .text_color(theme.text_muted)
                                    .child(if dep.required {
                                        tr!("setup.required")
                                    } else {
                                        tr!("setup.optional")
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_muted)
                            .child(tr!(dep.detail_key)),
                    ),
            )
            .child(if dep.installed {
                div()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base04.px(&theme))
                    .text_size(TextSize::Small.px(&theme))
                    .text_color(theme.success)
                    .child(icon(
                        "icons/check.svg",
                        IconSize::XSmall.px(&theme),
                        theme.success,
                    ))
                    .child(
                        dep.version
                            .clone()
                            .unwrap_or_else(|| tr!("setup.installed")),
                    )
                    .into_any_element()
            } else {
                let cmd = dep.install_hint;
                div()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base06.px(&theme))
                    .child(
                        div()
                            .px(DynamicSpacing::Base08.px(&theme))
                            .py(DynamicSpacing::Base04.px(&theme))
                            .rounded(Radius::Small.px(&theme))
                            .bg(theme.code_bg)
                            .border_1()
                            .border_color(theme.hairline())
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.code_text)
                            .child(cmd),
                    )
                    .child(
                        IconButton::new(("copy", ix), "icons/copy.svg")
                            .size(ButtonSize::Default)
                            .ink(theme.text_secondary)
                            .tip(tr!("common.copy"))
                            .on_click(&theme, move |_, _window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(cmd.to_string()));
                            }),
                    )
                    .into_any_element()
            })
    }

    /// The composer's context row: where the task runs on the left, and what it
    /// is using on the right.
    ///
    /// `project` is the new-task page's picker. While it is on the row it
    /// answers "which folder" (a remote task: "which host"), so the row's own
    /// folder and host chips stay out. `menus_below` opens the menus into the
    /// room under a centred composer.
    pub(super) fn status_bar(
        &self,
        workspace_label: &str,
        project: Option<AnyElement>,
        menus_below: bool,
        theme: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        // Inside a repository the location control is "Work in" — it names the
        // main checkout (as `Local`), a worktree, and the ways to reach a new
        // place, including switching to any other folder. Outside a repository
        // there is nothing to choose, so the plain folder chip stays: it names
        // the workspace and the native dialog changes it.
        // A remote session runs on its host: the local folder, Work-in and
        // branch controls would name the wrong machine, so the host chip
        // opens an SSH shell where the remote session runs.
        let on_page = project.is_some();
        let remote = self.remote.as_ref();
        let remote_chip = remote.filter(|_| !on_page).map(|host| {
            status_button(
                "status-remote-host",
                "icons/server-stack.svg",
                tr!("remote.status_chip", host = host.name.clone()),
                &theme,
            )
            .tip(format!("{} — {}", tr!("terminal.open_remote"), host.location()))
            .debug_selector(|| "status-remote-host".to_string())
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_remote_terminal(window, cx);
            }))
        });
        let branch = if remote.is_some() {
            // The host's own branch, read over ssh.
            self.remote_branch_chip(theme, menus_below, cx)
        } else {
            self.branch_chip(theme, menus_below, cx)
        };
        let work_in = remote
            .is_none()
            .then(|| self.work_in_chip(menus_below, cx))
            .flatten();
        let folder_chip = (work_in.is_none() && remote.is_none() && !on_page).then(|| {
            status_button(
                "status-workspace",
                "icons/folder.svg",
                workspace_label.to_string(),
                &theme,
            )
            .debug_selector(|| "status-workspace".to_string())
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_pick_folder_click))
        });
        StatusBar::new()
            .leading(project)
            .leading(remote_chip)
            .leading(folder_chip)
            .leading(branch)
            .leading(work_in)
            .leading(self.remote_detected_port_chip(theme, cx))
            // Transient status (send failures, attachment limits, branch
            // results): fresh messages only — the tick lets them lapse.
            .trailing(
                self.status_at
                    .is_some_and(|at| at.elapsed() < STATUS_MESSAGE_TTL)
                    .then(|| status_message(ext_widgets::strip_ansi(&self.status, &theme), &theme)),
            )
            // While a run is in flight the hints carry the one thing that is
            // not obvious from the composer: which chord steers the live turn
            // and which queues a follow-up. Idle they only restate the send
            // button a few pixels above, so they stay out of the chrome until
            // there is something to teach.
            .trailing(self.is_running().then(|| self.composer_send_hints(cx)))
            // A fresh task has no context to measure. Leave that space quiet
            // until pi supplies real usage instead of filling the row with a
            // decorative zero; an active session still gets the neutral waiting
            // state while its first snapshot is pending. pi reports the window
            // with zero tokens on a new session, so `Some` alone is not enough.
            .trailing(
                (!on_page || crate::context_meter::has_usage(self.context.as_ref())).then(|| {
                    div()
                        .debug_selector(|| "composer-context-indicator".to_string())
                        .flex_none()
                        .child(self.context_button(cx))
                }),
            )
            .render(&theme)
    }

    /// The branch control: the branch mark, name, ahead/behind counts and the
    /// shared picker caret, opening the branch picker. One implementation serves
    /// the status row in a session and the new-task composer header, so the
    /// two cannot drift.
    ///
    /// `opens_below` places the menu under the new-task header's chip; the
    /// status row sits near the bottom of the window and keeps its menu above.
    pub(super) fn branch_chip(
        &self,
        theme: Theme,
        opens_below: bool,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let branch = self.branch.as_ref()?;
        let open = self.branch_picker.is_some();
        let pending = self.branch_operation_pending;
        let face = Self::branch_chip_face(
            "branch-chip",
            branch.name.clone(),
            branch.ahead_behind,
            open,
            pending,
            None,
            theme,
            cx,
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|app, _, window, cx| {
                if !app.branch_operation_pending {
                    app.toggle_branch_picker(window, cx);
                }
            }),
        );
        let popup = if opens_below {
            self.branch_picker_popup_below(&theme)
        } else {
            self.branch_picker_popup(&theme)
        };
        Some(Self::branch_chip_shell(face, popup))
    }

    /// The branch chip's slot: it yields before the row can crowd, so a long
    /// ref truncates in the name instead of pushing the folder chip or the
    /// status readout off the line. `popup` is the picker hanging off it.
    pub(super) fn branch_chip_shell(
        face: Lifted,
        popup: Option<AnyElement>,
    ) -> AnyElement {
        div()
            .min_w_0()
            .max_w(px(220.))
            .child(
                div()
                    .relative()
                    .min_w_0()
                    .max_w_full()
                    .child(face)
                    .children(popup),
            )
            .into_any_element()
    }

    /// One look for every branch chip — this Mac's and a remote host's — so
    /// the two never drift: the branch glyph, the name (truncated, the whole
    /// ref on hover), ahead/behind when there is something to push or pull,
    /// and the caret. The caller attaches the press. `tip` names the control
    /// when it is not the local picker (the remote chip says whose branch).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn branch_chip_face(
        id: &'static str,
        name: String,
        ahead_behind: Option<(usize, usize)>,
        open: bool,
        pending: bool,
        tip: Option<String>,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Lifted {
        // Bespoke: a trigger with a live pending state (dimmed, inert while a branch
        // operation runs) and ahead/behind counts; ChipButton has no pending state yet.
        button_frame(div().id(id), &theme, ButtonSize::Medium)
            .min_w_0()
            .max_w_full()
            .debug_selector(move || id.to_string())
            .text_color(theme.text_secondary)
            .when(!pending, |chip| chip.cursor_pointer())
            .when(open, |chip| {
                chip.bg(theme.pressed_wash()).text_color(theme.text_primary)
            })
            .lift(&theme, Lift::wash(&theme).only_if(!open && !pending))
            .when(pending, |chip| chip.opacity(0.6))
            .when_some(tip, |chip, tip| chip.tip(tip))
            .child(icon(
                "icons/branch.svg",
                ButtonSize::Medium.icon_size().px(&theme),
                theme.text_secondary,
            ))
            .child(
                div()
                    // A long branch truncates inside the
                    // chip; the tooltip keeps the whole ref
                    // inspectable without widening the row.
                    .min_w_0()
                    .max_w(px(220.))
                    .truncate()
                    .text_tip(name.clone())
                    .child(name),
            )
            .children(
                ahead_behind
                    // `↑0 ↓0` is a row of arrows that says
                    // nothing; the counts appear when there
                    // is something to push or pull.
                    .filter(|(ahead, behind)| *ahead > 0 || *behind > 0)
                    .map(|(ahead, behind)| {
                        div()
                            .flex()
                            .items_center()
                            .gap(DynamicSpacing::Base06.px(&theme))
                            .child(format!("↑{ahead}"))
                            .child(format!("↓{behind}"))
                    }),
            )
            .child(Self::chip_caret(
                open,
                theme.text_primary,
                "branch-caret-turn",
                cx,
            ))
    }

    pub(super) fn context_button(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let entity = cx.entity();
        let theme = *theme::get(cx);
        // Manual compaction is offered only while pi is connected: without a
        // session process there is nothing to compact.
        let on_compact = self.client.is_some().then(|| {
            Rc::new(
                |app: &mut OrbitApp, _window: &mut Window, cx: &mut Context<OrbitApp>| {
                    app.compact_now(cx);
                },
            ) as Rc<dyn Fn(&mut OrbitApp, &mut Window, &mut Context<OrbitApp>)>
        });
        context_meter::context_control(
            ContextMeterData {
                usage: self.context.as_ref(),
                session: self.session_usage.as_ref(),
                conversation_est: self.transcript.estimated_tokens(),
            },
            self.context_popup,
            &entity,
            theme,
            |app, hovered, cx| {
                if app.context_popup == ContextPopup::Details {
                    return;
                }
                app.context_popup = if hovered {
                    ContextPopup::Hover
                } else {
                    ContextPopup::None
                };
                cx.notify();
            },
            |app, _, cx| {
                if app.menu_dismissed_at.swallows() {
                    return;
                }
                app.context_popup = if app.context_popup == ContextPopup::Details {
                    ContextPopup::None
                } else {
                    ContextPopup::Details
                };
                if app.context_popup == ContextPopup::Details {
                    app.refresh_context_stats();
                }
                cx.notify();
            },
            self.is_compacting,
            on_compact,
            |app, _, cx| {
                app.menu_dismissed_at.arm();
                app.context_popup = ContextPopup::None;
                cx.notify();
            },
        )
    }

    /// The window's left titlebar controls: sidebar toggle + session history.
    /// They sit beside the macOS traffic lights in the sidebar's drag strip
    /// when the sessions sidebar is open, and fall back to the main top bar
    /// (clearing the lights) when it is hidden. Windows has no OS buttons on
    /// that side, so the cluster stays left-aligned there either way.
    pub(super) fn titlebar_left_controls(
        &self,
        sidebar_shown: bool,
        theme: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let back_enabled = self.history_index > 0;
        let forward_enabled = self.history_index + 1 < self.session_history.len();
        // The three controls wear the same glass chips as the right cluster
        // ([`header_icon_button`]), so the whole 44px bar reads as one row:
        // a fixed square hit box with a centered Medium icon keeps the toggle
        // and the chevrons optically even (a bare `p_1` lets the toggle's
        // pill drift wider than the chevrons).
        div()
            .flex()
            .items_center()
            .gap(px(TITLEBAR_CONTROLS_GAP))
            .pr(DynamicSpacing::Base06.px(&theme))
            .child(
                header_ghost_button(
                    "toggle-sidebar",
                    &theme,
                    icon(
                        sidebar_toggle_icon(sidebar_shown),
                        ButtonSize::Medium.icon_size().px(&theme),
                        theme.text_secondary,
                    ),
                )
                .block_mouse_except_scroll()
                .tip(commands::tooltip(CommandId::ToggleSidebar, self.active_sidebar_visible()))
                .on_mouse_up(MouseButton::Left, cx.listener(Self::on_toggle_sidebar)),
            )
            .child({
                let button = div()
                    .id("history-back")
                    .block_mouse_except_scroll()
                    .size(px(HEADER_CTRL_H))
                    .rounded(header_ctrl_radius(&theme))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(back_enabled, |b| {
                        b.cursor_pointer()
                            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_history_back))
                    })
                    .role(gpui::Role::Button)
                    .a11y_disabled(!back_enabled)
                    .tip(tr!("view.back"))
                    .child(icon(
                        "icons/arrow-left.svg",
                        ButtonSize::Medium.icon_size().px(&theme),
                        if back_enabled {
                            theme.text_secondary
                        } else {
                            theme.text_muted
                        },
                    ));
                if back_enabled {
                    crate::motion::hover(button, "history-back", &theme, Hover::wash(&theme))
                } else {
                    button.into_any_element()
                }
            })
            .child({
                let button = div()
                    .id("history-forward")
                    .block_mouse_except_scroll()
                    .size(px(HEADER_CTRL_H))
                    .rounded(header_ctrl_radius(&theme))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(forward_enabled, |b| {
                        b.cursor_pointer()
                            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_history_forward))
                    })
                    .role(gpui::Role::Button)
                    .a11y_disabled(!forward_enabled)
                    .tip(tr!("view.forward"))
                    .child(icon(
                        "icons/arrow-right.svg",
                        ButtonSize::Medium.icon_size().px(&theme),
                        if forward_enabled {
                            theme.text_secondary
                        } else {
                            theme.text_muted
                        },
                    ));
                if forward_enabled {
                    crate::motion::hover(button, "history-forward", &theme, Hover::wash(&theme))
                } else {
                    button.into_any_element()
                }
            })
    }

    /// The working tree's `+N −N` as git counts it, while it is dirty: opens the Git page's
    /// **Changes** tab, the diff it names. It steps out while that diff is
    /// already on screen, in Git or in the open Review pane.
    pub(super) fn render_changes_control(
        &self,
        theme: Theme,
        pane_visible: bool,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let tree = self.git_activity;
        let dirty = self.remote.is_none()
            && tree.changes > 0
            && !pane_visible
            && !self.git_open;
        dirty.then(|| {
            let count = |ink, id, text: String| {
                div()
                    .text_size(TextSize::Default.px(&theme))
                    .text_color(ink)
                    .child(crate::ui::text::number(id, text))
            };
            header_chip(
                div()
                    .id("header-changes")
                    .debug_selector(|| "header-changes".into())
                    .group(BUTTON_GROUP)
                    .h(px(HEADER_CTRL_H))
                    .px(ButtonSize::Medium.padding_x(&theme))
                    .rounded(header_ctrl_radius(&theme))
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base06.px(&theme))
                    .cursor_pointer(),
                &theme,
            )
            .pressed()
            .child(count(theme.success, "additions", format!("+{}", tree.additions)))
            .child(count(theme.error, "deletions", format!("-{}", tree.deletions)))
            .tip(commands::tooltip(CommandId::OpenGit, false))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| this.open_git_changes(cx)),
            )
        })
    }

    /// The top bar's Review toggle, held while the pane is open.
    pub(super) fn render_review_panel_control(
        &self,
        theme: Theme,
        pane_visible: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        header_icon_button(
            "toggle-side-pane",
            &theme,
            pane_visible,
            icon(
                side_panel_toggle_icon(pane_visible),
                ButtonSize::Medium.icon_size().px(&theme),
                theme.header_toggle_ink(pane_visible),
            ),
        )
        .tip(commands::tooltip(CommandId::ToggleSidePanel, pane_visible))
        .on_mouse_up(MouseButton::Left, cx.listener(Self::on_toggle_side_pane))
    }

    /// The top bar's terminal toggle (⌘J): one chip, lifting while the bottom
    /// panel is open. It sits directly after the Review chip because the two
    /// panels share the window — each is one click, never a menu away.
    pub(super) fn render_terminal_control(
        &self,
        theme: Theme,
        terminal_visible: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        header_icon_button(
            "header-terminal",
            &theme,
            terminal_visible,
            icon(
                "icons/terminal.svg",
                ButtonSize::Medium.icon_size().px(&theme),
                theme.header_toggle_ink(terminal_visible),
            ),
        )
        .tip(commands::tooltip(
            CommandId::ToggleTerminal,
            terminal_visible,
        ))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _: &MouseUpEvent, window, cx| {
                this.on_toggle_terminal(&crate::ToggleTerminal, window, cx);
            }),
        )
    }

    /// The top bar's session-details chip: toggles the details panel in the
    /// right dock, and stays lifted while that panel is showing.
    pub(super) fn render_session_details_control(
        &self,
        theme: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let open = self.session_details_open;
        div().relative().child(
            header_icon_button(
                "header-session-details",
                &theme,
                open,
                icon(
                    "icons/session-details.svg",
                    ButtonSize::Medium.icon_size().px(&theme),
                    theme.header_toggle_ink(open),
                ),
            )
            .tip(tr!("session.session_details"))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(Self::on_session_details_click),
            ),
        )
    }

    /// The top bar's Explorer toggle (⌘⇧E): its own chip beside the
    /// terminal's, lifting while the project panel is showing. It used to sit
    /// alone in a "…" menu, one click further away than its neighbours.
    pub(super) fn render_explorer_control(
        &self,
        theme: Theme,
        explorer_visible: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        header_icon_button(
            "header-explorer",
            &theme,
            explorer_visible,
            icon(
                "icons/folder.svg",
                ButtonSize::Medium.icon_size().px(&theme),
                theme.header_toggle_ink(explorer_visible),
            ),
        )
        .debug_selector(|| "header-explorer".into())
        .tip(commands::tooltip(
            CommandId::ToggleProjectPanel,
            explorer_visible,
        ))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _: &MouseUpEvent, _, cx| this.toggle_project_panel(cx)),
        )
    }

    /// The sidebar's creation row (#166), first under the wordmark: **New
    /// session** (a task in the current project, ⌘N) as a plain row on the
    /// rail's icon and text columns, its shortcut at the trailing edge. It
    /// holds the selected wash while the new-task page is showing. **New
    /// project** lives on the section row beside the list's view options
    /// (`sidebar_new_project_button`).
    pub(super) fn sidebar_create_actions(
        &self,
        theme: Theme,
        on_new_task: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let tile = div()
            .debug_selector(|| "sidebar-new-session-tile".into())
            .flex_none()
            .child(icon(
                "icons/task-edit-01.svg",
                IconSize::Medium.px(&theme),
                theme.text_secondary,
            ));
        // The new-task page is this row's own page, so the row holds the open
        // session's wash while it shows.
        let new_session = Button::new("sidebar-new-session", ButtonVariant::Ghost)
            .size(ButtonSize::Large)
            .leading(tile)
            .label(tr!("sidebar.new_session"))
            .tip(crate::commands::tooltip(
                crate::commands::CommandId::NewSession,
                false,
            ))
            .on_mouse_up(
                &theme,
                cx.listener(|this, _: &MouseUpEvent, window, cx| {
                    this.on_new_session(&crate::NewSession, window, cx)
                }),
            )
            .flex_1()
            .min_w_0()
            // The session rows' frame: their inset, tile gap and corners, so
            // the tile and label land on the columns the list below uses.
            .pl(super::sidebar::sidebar_row_inset(&theme))
            .gap(super::sidebar::sidebar_tile_gap(&theme))
            .rounded(crate::theme::tokens::list_item::RADIUS.px(&theme))
            .text_color(theme.text_primary)
            .pr(super::sidebar::sidebar_row_inset(&theme))
            .when(on_new_task, |row| row.bg(theme.session_wash()))
            .justify_start()
            .child(div().flex_1())
            .children(
                crate::commands::primary_chord(crate::commands::CommandId::NewSession)
                    .map(|chord| crate::ui::kbd::shortcut_text(&chord, &theme)),
            );
        div()
            .px_2()
            .pb(DynamicSpacing::Base02.px(&theme))
            .flex()
            .items_center()
            .child(new_session)
    }

    /// New project (add a folder without starting a task), icon-only on the
    /// sidebar's section row; the tooltip names it with its shortcut.
    pub(super) fn sidebar_new_project_button(
        &self,
        theme: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        IconButton::new("sidebar-new-project", "icons/folder-plus.svg")
            .size(ButtonSize::Medium)
            .tip(crate::commands::tooltip(
                crate::commands::CommandId::NewProject,
                false,
            ))
            .faded(&theme, |button| {
                button.on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, window, cx| this.new_project(window, cx)),
                )
            })
    }

    /// The footer's spend line: `Today $7.71 · 26.4M`, label muted and the
    /// figures in the numeral face. Opens Usage (⌘U). A cost pi could not
    /// price for every request is a floor and says so (`≥`); a day with no
    /// priced request shows tokens alone rather than a false `$0.00`.
    fn sidebar_spend_line(
        &self,
        spend: crate::menubar::Spend,
        theme: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let figures = spend_figures(&spend);
        div()
            .id("sidebar-today-spend")
            .debug_selector(|| "sidebar-today-spend".into())
            .flex()
            .flex_shrink_1()
            .min_w_0()
            .h(px(28.))
            .px(px(4.))
            .ml(px(-4.))
            .items_center()
            .gap(DynamicSpacing::Base06.px(&theme))
            .rounded(button::RADIUS.px(&theme))
            .cursor_pointer()
            .tip(commands::tooltip(CommandId::ToggleUsage, false))
            .lift(&theme, Lift::state(&theme))
            .pressed_state(&theme, PressedRamp::Wash)
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_usage_nav_click))
            .text_size(TextSize::Small.px(&theme))
            .child(
                div()
                    .flex_none()
                    .text_color(theme.text_muted)
                    .child(tr!("usage.range_today")),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font(crate::usage::view::num_font())
                    .text_color(theme.text_secondary)
                    .child(crate::ui::text::number("today-spend", figures)),
            )
    }

    /// The sidebar footer's utility icons: Git and Settings. Icon-only —
    /// each glyph is labelled by its tooltip, which
    /// also names its chord — so the column keeps labels for the primary
    /// action and the session list alone.
    pub(super) fn sidebar_footer_actions(
        &self,
        theme: Theme,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        // Git — opens (or leaves) the Git page (⌘⇧G). Lives in the footer,
        // ahead of Usage, because it is a workbench destination, not a
        // readout; the top bar keeps it in the "…" overflow.
        // A dot marks local changes or new issues / pull requests; the tooltip
        // names which, so the dot is never the only signal.
        let git = navigation_icon_button(
            div()
                .id("sidebar-git")
                .debug_selector(|| "sidebar-git".into())
                .relative(),
            &theme,
            ButtonSize::Medium,
            self.git_open,
        )
        .tip(self.git_nav_tooltip())
        .on_mouse_up(MouseButton::Left, cx.listener(Self::on_git_nav_click))
        .child(icon(
            "icons/sidebar-git.svg",
            ButtonSize::Medium.icon_size().px(&theme),
            if self.git_open {
                theme.text_primary
            } else {
                theme.text_secondary
            },
        ))
        .children(self.git_activity.any().then(|| {
            // The Tab's unsaved dot, in the accent, on the glyph's top-right
            // corner: inset from the button edge by the gap between the
            // frame and its icon, so it sits on the glyph, not the frame.
            let inset = (ButtonSize::Medium.height(&theme)
                - ButtonSize::Medium.icon_size().px(&theme))
                / 2.
                - DynamicSpacing::Base02.px(&theme);
            div()
                .debug_selector(|| "sidebar-git-dot".into())
                .absolute()
                .top(inset)
                .right(inset)
                .size(DynamicSpacing::Base06.px(&theme))
                .rounded_full()
                .bg(theme.accent)
        }));
        // Usage has no icon here: the spend line beside it opens the page.
        // Settings — toggles the Settings surface (⌘,).
        let settings = navigation_icon_button(
            div().id("settings"),
            &theme,
            ButtonSize::Medium,
            self.settings_open,
        )
        .tip(commands::tooltip(CommandId::OpenSettings, false))
        .on_mouse_up(MouseButton::Left, cx.listener(Self::on_settings_gear_click))
        .child(icon(
            "icons/settings.svg",
            ButtonSize::Medium.icon_size().px(&theme),
            if self.settings_open {
                theme.text_primary
            } else {
                theme.text_secondary
            },
        ));
        div()
            .flex()
            .items_center()
            .child(git)
            .child(settings)
    }

    /// ⌘U: open the Usage page, or leave it if it is already open.
    pub(super) fn on_toggle_usage(
        &mut self,
        _: &crate::ToggleUsage,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.usage_open {
            self.close_usage(cx);
        } else {
            self.open_usage(cx);
        }
    }

    /// The command palette's Choose Model (⌘⇧M): open the model popover.
    pub(super) fn on_toggle_model_menu(
        &mut self,
        _: &crate::ToggleModelMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_picker(PickerKind::Model, window, cx);
    }

    /// The command palette's Choose Thinking Level (⌘⇧T).
    pub(super) fn on_toggle_thinking_menu(
        &mut self,
        _: &crate::ToggleThinkingMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.toggle_picker(PickerKind::Thinking, window, cx);
    }

    /// ⌘⇧R: open the Review pane on the current diff. The pane owns the
    /// reveal/toggle rules; the app only asks for it.
    pub(super) fn on_review_changes(
        &mut self,
        _: &crate::ReviewChanges,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_review(cx);
    }

    /// ⌘/: open Settings → Shortcuts — the full keyboard reference.
    pub(super) fn on_open_shortcut_help(
        &mut self,
        _: &crate::OpenShortcutHelp,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_open = true;
        self.set_settings_section(SettingsSection::Shortcuts, cx);
        self.sync_terminal_active(cx);
    }

    /// Escape from the Review tree: leave keyboard navigation and hand focus
    /// back to the composer, matching the sidebar's Escape behavior.
    pub(super) fn on_review_close(
        &mut self,
        _: &crate::ReviewClose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.input.read(cx).focus_handle(cx), cx);
        cx.notify();
    }

    /// Tab: step to the next workbench surface (composer → sidebar → review
    /// tree → terminal → Explorer → back).
    pub(super) fn on_focus_next(
        &mut self,
        _: &crate::FocusNext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modal_focus_step(false, window, cx) {
            return;
        }
        if self.focus_traversal_blocked() {
            return;
        }
        window.focus_next(cx);
        cx.notify();
    }

    /// Shift-Tab: step to the previous workbench surface.
    pub(super) fn on_focus_prev(
        &mut self,
        _: &crate::FocusPrev,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modal_focus_step(true, window, cx) {
            return;
        }
        if self.focus_traversal_blocked() {
            return;
        }
        window.focus_prev(cx);
        cx.notify();
    }

    /// The open form modal's fields, in the order they are painted — its Tab
    /// ring. `None` when no such modal is open. Only fields that are on screen
    /// are listed: focusing a hidden one would drop the keyboard.
    pub(super) fn modal_fields(&self) -> Option<Vec<Entity<crate::composer::ComposerInput>>> {
        // The confirm prompt has no fields: its Tab ring is the two footer
        // buttons `modal_focus_step` appends.
        if self.pending_confirm.is_some() {
            return Some(Vec::new());
        }
        if self.project_trust_prompt.is_some() {
            return Some(Vec::new());
        }
        if let Some(prompt) = &self.remote_password_prompt {
            return Some(vec![prompt.input.clone()]);
        }
        if let Some(dialog) = &self.server_clone {
            return Some(vec![dialog.folder.clone()]);
        }
        if let Some(rename) = &self.project_rename {
            return Some(vec![rename.input.clone()]);
        }
        if self.session_name_editing {
            return Some(vec![self.session_name_input.clone()]);
        }
        // The rest are painted by the Settings page, so they own the keyboard
        // only while it is open.
        if !self.settings_open {
            return None;
        }
        if let Some(editor) = &self.remote_key_editor {
            return Some(vec![editor.input.clone()]);
        }
        if let Some(editor) = &self.account_editor {
            return Some(vec![editor.label.clone()]);
        }
        if let Some(editor) = &self.remote_host_editor {
            return Some(vec![
                editor.ssh.clone(),
                editor.user.clone(),
                editor.port.clone(),
                editor.dir.clone(),
                editor.name.clone(),
            ]);
        }
        if let Some(editor) = &self.mcp_editor {
            let mut fields = Vec::new();
            if editor.original.is_none() {
                fields.push(editor.name.clone());
            }
            fields.push(editor.description.clone());
            match editor.kind {
                crate::mcp::McpTransportKind::Stdio => fields.extend([
                    editor.command.clone(),
                    editor.args.clone(),
                    editor.env.clone(),
                ]),
                crate::mcp::McpTransportKind::StreamableHttp => {
                    fields.extend([editor.url.clone(), editor.headers.clone()]);
                    if editor.oauth_open {
                        fields.extend([
                            editor.oauth_client_id.clone(),
                            editor.oauth_client_secret.clone(),
                            editor.oauth_callback_port.clone(),
                            editor.oauth_callback_url.clone(),
                            editor.oauth_scope.clone(),
                        ]);
                    }
                }
            }
            return Some(fields);
        }
        None
    }

    /// Tab / Shift-Tab inside an open form modal: step around its own fields
    /// so focus cannot wander into the workbench behind the scrim. Returns
    /// whether a modal owned the key. A field mid-composition keeps the key
    /// (Tab can page IME candidates).
    pub(super) fn modal_focus_step(
        &mut self,
        backwards: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(fields) = self.modal_fields() else {
            return false;
        };
        let composing = fields.iter().any(|field| {
            let field = field.read(cx);
            field.is_composing() && field.focus_handle(cx).is_focused(window)
        });
        if !composing {
            // The fields, then the footer: Cancel, then the primary action.
            let mut stops: Vec<FocusHandle> = fields
                .iter()
                .map(|field| field.read(cx).focus_handle(cx))
                .collect();
            let session_rename = fields.first() == Some(&self.session_name_input);
            if session_rename
                && self.session_rename_target.is_none()
                && self.title_generation.is_none()
                && self.can_generate_title()
            {
                stops.push(self.rename_generate_focus.clone());
            }
            stops.push(self.modal_cancel_focus.clone());
            if !session_rename
                || self.session_rename_target.is_some()
                || self.title_generation.is_none()
            {
                stops.push(self.modal_confirm_focus.clone());
            }
            if self.pending_confirm.is_none()
                && (self.session_name_editing || self.project_rename.is_some())
            {
                stops.push(self.rename_close_focus.clone());
            }
            crate::ui::dialog::focus_ring(&stops, backwards, window, cx);
            cx.notify();
        }
        true
    }

    /// A keyboard-modal surface owns the input while it is open; Tab must not
    /// walk the focus out from under it.
    fn focus_traversal_blocked(&self) -> bool {
        self.pending_confirm.is_some()
            || self.command_palette.is_some()
            || self.model_selector.is_some()
            || self.branch_picker.is_some()
            || self.workspace_picker.is_some()
            || self.rewind_picker.is_some()
            || self.dialog.is_some()
            || self.lightbox.is_some()
            || self.updater_dialog.is_some()
            || self.project_trust_prompt.is_some()
            || self.session_menu.is_some()
            || self.workspace_menu.is_some()
            || self.sidebar_sort_menu
            || self.settings_select.is_some()
    }

    /// The composer's send area: one primary control whose glyph, weight, and
    /// tooltip state what ↵ will do right now, plus a quiet stop while a run is
    /// in flight.
    ///
    /// Sending mid-run queues or steers per the configured send mode, so the
    /// primary slot wears that mode's glyph instead of always showing a paper
    /// plane. Stop is always the *secondary* slot: stopping is a normal action,
    /// not a warning, so it rests neutral and only turns red under the pointer.
    pub(super) fn send_controls(&self, theme: Theme, window: &Window, cx: &Context<Self>) -> AnyElement {
        let running = self.is_running();
        // The same rule `submit_as` uses: text, images, or a collapsed paste
        // all make a sendable message.
        let has_payload = !self.new_task_pending() && self.send_has_payload(cx);
        let mut row = div()
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base04.px(&theme));
        // Queued messages and the control that queued them agree at a glance.
        if let Some(badge) = self.queue_badge(theme) {
            row = row.child(badge);
        }
        if !running {
            return row
                .child(self.send_button(has_payload, false, theme, window, cx))
                .into_any_element();
        }
        // Mid-run with nothing typed, stop is the only action and takes the
        // primary seat rather than sitting beside a dead send. With something
        // typed, both lanes are on screen (#131): the quiet alternate first,
        // then the default lane in the primary seat, so a one-off steer (or a
        // one-off queue) never needs the Enter preference flipped.
        if self.typed_shell(cx).is_some() {
            // A command neither queues nor steers: one button, one meaning.
            row = row.child(self.send_button(has_payload, true, theme, window, cx));
        } else if has_payload {
            row = row
                .child(self.alternate_send_button(theme, cx))
                .child(self.send_button(true, true, theme, window, cx));
        }
        row.child(self.stop_button(theme, cx)).into_any_element()
    }

    /// Whether the composer holds anything a send would deliver: typed text,
    /// an image, a file, a collapsed paste, a quote, or a review draft, saved
    /// or still open in the Review pane. The one rule the control's enabled
    /// state reads, so it can never disagree with `submit_as`.
    pub(super) fn send_has_payload(&self, cx: &Context<Self>) -> bool {
        !self.input.read(cx).text().trim().is_empty()
            || self.attachment_slots_used() > 0
            || !self.annotations.is_empty()
            || self.has_review_drafts(cx)
    }

    /// How many messages are waiting behind the live turn — a quiet count of
    /// small width beside the send control, so a queued follow-up is visible
    /// without moving the eye up to the queue bar.
    fn queue_badge(&self, theme: Theme) -> Option<AnyElement> {
        let count = self.queue.len();
        if count == 0 {
            return None;
        }
        Some(
            crate::ui::chip::Badge::count(count, Tone::Neutral)
                .leading(icon(
                    "icons/clock.svg",
                    IconSize::XSmall.px(&theme),
                    theme.text_muted,
                ))
                .element(&theme)
                .id("queue-badge")
                .debug_selector(|| "queue-badge".to_string())
                .tip(tr!("view.queued_after_task", count = count))
                .into_any_element(),
        )
    }

    /// The primary send control. `running` selects the glyph that matches
    /// what a send actually does (queue a follow-up / steer the live turn),
    /// and `has_payload` drives the resting state: a disabled control when
    /// there is nothing to send, so the button never accepts a click that
    /// silently does nothing.
    pub(super) fn send_button(
        &self,
        has_payload: bool,
        running: bool,
        theme: Theme,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mode = theme.ui.composer_send_mode;
        let shell = self.typed_shell(cx).is_some();
        let (icon_path, action, label) = match (running, mode) {
            _ if shell => (
                Some("icons/terminal.svg"),
                tr!("shell.run_command"),
                tr!("shell.run"),
            ),
            (true, SendMode::FollowUp) => (
                Some("icons/arrow-up.svg"),
                tr!("composer.queue_follow_up"),
                tr!("composer.queue"),
            ),
            (true, SendMode::Steer) => (
                Some("icons/arrow-up-right.svg"),
                tr!("composer.steer_task"),
                tr!("composer.steer"),
            ),
            (false, _) => (None, tr!("composer.send"), tr!("composer.send")),
        };
        let shortcut = if running && !shell {
            mode.shortcut_label(mode)
        } else {
            platform::shortcuts::label(platform::shortcuts::SEND)
        };
        let tooltip = if has_payload {
            tr!("composer.shortcut_hint", keys = shortcut, action = action.clone())
        } else {
            tr!("composer.nothing_to_send")
        };
        let square = ButtonSize::Large.height(&theme);
        let icon_size = ButtonSize::Medium.icon_size().px(&theme);
        let label_size = button::label_size(ButtonSize::Medium).px(&theme);
        let padding_x = ButtonSize::Medium.padding_x(&theme);
        let gap = button::gap(&theme);
        // The labelled pill is exactly its content plus the padding every
        // labelled button uses, measured for this label at this UI size. A
        // fixed reserve used to stand in for the label, so the padding shrank
        // as the UI font grew (and a longer translation would clip), while the
        // icon and the label sat flush with no gap between them.
        let label_width = text_width(window, &label, label_size);
        let labelled = (padding_x * 2. + icon_size + gap + label_width).max(square);
        // One ink for the whole control: the glyph and the label both read
        // `action_fg`, the foreground role of the fill they sit on. The label
        // used to inherit the page ink, so in dark mode it stayed near-white
        // while the fill was light — invisible on the button, however readable
        // it was on the canvas.
        let label_color = if has_payload {
            theme.action_fg
        } else {
            theme.text_disabled
        };
        // Bespoke: the composer's round send/stop controls morph, fill with
        // the action role and own their press ramps.
        let control = icon_button_frame(
            div()
                .id("send-btn")
                .debug_selector(|| "send-btn".to_string()),
            &theme,
            ButtonSize::Large,
        )
        .rounded_full()
        .when(has_payload, |control| {
            control
                .raised(theme.action, &theme)
                .cursor_pointer()
                .on_mouse_up(MouseButton::Left, cx.listener(Self::on_send_click))
        })
        .overflow_hidden()
        .a11y_disabled(!has_payload)
        .tip(tooltip);
        // One wrapper owns both values: the hover fades `action` into
        // `action_hover`, and the state morphs the square into a labelled
        // button on the longer Travel role. Width and label ride the same
        // transition, so the control never changes shape in two steps.
        let send = crate::motion::control(
            control,
            "send-btn",
            &theme,
            crate::theme::tokens::Motion::Interaction,
            crate::theme::tokens::Motion::Travel,
            // With something to send the button always names its action —
            // Send, Queue or Steer — so the two lanes on screen mid-run never
            // have to be told apart by glyph alone.
            if has_payload { 1.0 } else { 0.0 },
            move |control, hover, morphed| {
                control
                    .bg(if has_payload {
                        crate::motion::blend(theme.action, theme.action_hover, hover)
                    } else {
                        theme.overlay
                    })
                    .w(square + (labelled - square) * morphed)
                    .child(match icon_path {
                        Some(path) => icon(path, icon_size, label_color)
                            .debug_selector(|| "send-btn-icon".to_string())
                            .into_any_element(),
                        None => crate::ui::icon::send_stop_icon(false, icon_size, label_color, &theme),
                    })
                    // The label owns its share of the width, so an icon-only
                    // morph collapses it to nothing: a hidden label that kept
                    // its space pushed the glyph off the circle's centre.
                    .child(
                        div()
                            .debug_selector(|| "send-btn-label".to_string())
                            .flex_none()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(label_size)
                            .line_height(relative(crate::theme::tokens::LABEL_LINE_HEIGHT))
                            .text_color(label_color)
                            .ml(gap * morphed)
                            .w(label_width * morphed)
                            .child(label.clone())
                            .opacity(morphed),
                    )
            },
        );
        if has_payload {
            send.pressed().into_any_element()
        } else {
            send.into_any_element()
        }
    }

    /// The lane the Enter preference does *not* pick, as a quiet labelled
    /// pill beside the primary send: "Steer" when Enter queues, "Queue" when
    /// Enter steers. Glyph plus word, so the pair reads as two named choices
    /// rather than two look-alike arrows. Same action as the alternate chord,
    /// which its tooltip names.
    fn alternate_send_button(&self, theme: Theme, cx: &Context<Self>) -> AnyElement {
        let mode = theme.ui.composer_send_mode.opposite();
        let (glyph, label) = match mode {
            SendMode::FollowUp => ("icons/arrow-up.svg", tr!("composer.queue")),
            SendMode::Steer => ("icons/arrow-up-right.svg", tr!("composer.steer")),
        };
        let tooltip = tr!(
            "composer.shortcut_hint",
            keys = mode.shortcut_label(theme.ui.composer_send_mode),
            action = mode.label()
        );
        // Bespoke: the composer's send lanes are round, labelled pills that
        // sit on the glass composer beside the morphing primary; no `Button`
        // variant is fully rounded with an overlay face.
        let button = button_frame(
            div()
                .id("send-alternate-btn")
                .debug_selector(|| "send-alternate-btn".to_string()),
            &theme,
            ButtonSize::Large,
        )
        .rounded_full()
        .border_1()
        .border_color(theme.hairline())
        // `overlay`, not an opaque raised face: the composer is glass over a
        // wallpaper, and this pill is a control floating on it.
        .bg(theme.overlay)
        .cursor_pointer()
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(Self::on_send_alternate_click),
        )
        .tip(tooltip)
        .text_size(button::label_size(ButtonSize::Medium).px(&theme))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.text_secondary)
        .child(icon(
            glyph,
            ButtonSize::Medium.icon_size().px(&theme),
            theme.text_secondary,
        ))
        .child(
            div()
                .debug_selector(|| "send-alternate-label".to_string())
                .whitespace_nowrap()
                .line_height(relative(crate::theme::tokens::LABEL_LINE_HEIGHT))
                .child(label),
        );
        button
            .lift(&theme, Lift::state(&theme))
            .pressed_state(&theme, PressedRamp::Wash)
            .into_any_element()
    }

    /// Stop the run. Neutral at rest — stopping is routine, not a failure — and
    /// only takes the error color under the pointer, so it is unmissable when
    /// actually aimed at and never the loudest thing on a streaming page.
    ///
    /// While a stop is out and pi has not answered, the control says so: the
    /// icon goes quiet and the tooltip names what is being waited on. That is the
    /// state a stuck pi used to hide — the button looked live and did nothing.
    fn stop_button(&self, theme: Theme, cx: &Context<Self>) -> AnyElement {
        let stopping = self.is_stopping();
        let tooltip = if stopping {
            tr!("runtime.stopping_pi")
        } else {
            tr!(
                "composer.shortcut_hint",
                keys = platform::shortcuts::label(platform::shortcuts::STOP),
                action = tr!("shortcut.stop")
            )
        };
        // Bespoke: the composer's round send/stop controls morph, fill with
        // the action role and own their press ramps.
        icon_button_frame(
            div()
                .id("stop-btn")
                .debug_selector(|| "stop-btn".to_string()),
            &theme,
            ButtonSize::Large,
        )
            .group(BUTTON_GROUP)
            .rounded_full()
            .bg(theme.selected_wash())
            .lift(&theme, Lift::danger(&theme))
            .pressed_state(&theme, PressedRamp::Danger)
            .cursor_pointer()
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_abort_mouse))
            .tip(tooltip)
            .child(crate::ui::icon::send_stop_icon(
                true,
                ButtonSize::Medium.icon_size().px(&theme),
                if stopping { theme.text_muted } else { theme.text_primary },
                &theme,
            ))
            .into_any_element()
    }

    /// Persistent run-status strip above the composer: a calm, single-line
    /// account of what pi is doing between turns — waiting out a transient
    /// provider error (with the attempt counter and a real Cancel that sends
    /// `abort_retry`) or compacting the conversation context. Unlike the
    /// status bar's transient messages, this stays up for the whole state.
    pub(super) fn run_status_strip(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let theme = *theme::get(cx);
        if let Some(retry) = &self.retry_detail {
            let attempt = match retry.max {
                Some(max) => tr!("runtime.attempt_of", attempt = retry.attempt, max = max),
                None => tr!("runtime.attempt", attempt = retry.attempt),
            };
            return Some(
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(7.))
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .child(
                        div()
                            .size(px(6.))
                            .flex_none()
                            .rounded_full()
                            .bg(theme.warning),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_secondary)
                            .child(tr!(
                                "runtime.retrying",
                                attempt = attempt,
                                error = retry.error
                            )),
                    )
                    .child(Button::new("cancel-retry", ButtonVariant::Ghost)
                        .size(ButtonSize::Compact)
                        .label(tr!("view.cancel"))
                        .faded(&theme, |el| {
                            el.on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.abort_retry(cx);
                                }),
                            )
                        }))
                    .into_any_element(),
            );
        }
        if self.is_compacting {
            return Some(
                div()
                    .w_full()
                    .px(px(10.))
                    .py(px(7.))
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .child(
                        div()
                            .size(px(6.))
                            .flex_none()
                            .rounded_full()
                            .bg(theme.accent),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_secondary)
                            .child(tr!("view.preparing_conversation_context")),
                    )
                    .into_any_element(),
            );
        }
        None
    }

    /// The inline `ask_user_question` panel: the live question and its options
    /// docked above the composer. It answers the extension's `select` /
    /// `input` requests in place, so a questionnaire never covers the
    /// transcript with a scrim. Every question is buffered locally — Back and
    /// Next step through them so an earlier answer can be changed — and only
    /// the final Submit replays them to the extension. The panel owns the
    /// `AskPanel` key context (↑/↓ move, ⏎ advances, esc declines); its text
    /// field carries `AskInput` so Enter advances rather than submitting the
    /// composer.
    pub(super) fn ask_panel(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let prompt = self.ask.as_ref()?;
        let question = prompt.question()?;
        let theme = *theme::get(cx);
        let submitted = prompt.submitted;
        let cursor = prompt.cursor;
        let total = prompt.total();
        let multi = prompt.is_multi();
        let highlighted = prompt.highlighted();

        let mut card = div()
            .id("ask-panel")
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .key_context("AskPanel")
            .track_focus(&self.ask_focus)
            .on_action(cx.listener(Self::on_ask_next))
            .on_action(cx.listener(Self::on_ask_prev))
            .on_action(cx.listener(Self::on_ask_confirm))
            .on_action(cx.listener(Self::on_ask_submit))
            .on_action(cx.listener(Self::on_ask_close));

        // ── header: icon, header chip, progress ──
        let mut header = div()
            .px(px(14.))
            .pt(DynamicSpacing::Base12.px(&theme))
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base08.px(&theme));
        // "Decision needed" names what the card is before the question
        // says what it is about, so it reads as a request from the agent and
        // not as part of the transcript.
        header = header
            .child(icon(
                "icons/task.svg",
                IconSize::Medium.px(&theme),
                theme.accent_text,
            ))
            .child(
                div()
                    .flex_none()
                    .text_size(TextSize::Small.px(&theme))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_primary)
                    .child(tr!("ask.decision_needed")),
            );
        if !question.header.trim().is_empty() {
            header = header.child(
                div()
                    .flex_none()
                    .px(px(7.))
                    .py(px(2.))
                    .rounded(Radius::Small.px(&theme))
                    .bg(theme.overlay_strong)
                    .text_size(TextSize::XSmall.px(&theme))
                    .line_height(theme.ui_px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_secondary)
                    .child(SharedString::from(question.header.clone())),
            );
        }
        header = header.child(div().flex_1());
        if total > 1 {
            header = header.child(
                div()
                    .flex_none()
                    .text_size(TextSize::Small.px(&theme))
                    .text_color(theme.text_muted)
                    .child(crate::ui::text::number("question-index", tr!("ask.question_of", current = cursor + 1, total = total))),
            );
        }
        // A visible dismiss affordance beside the keyboard hint.
        header = header.child(
            IconButton::new("ask-close", "icons/x.svg")
                .size(ButtonSize::Compact)
                .ink(theme.text_muted)
                .tip(tr!("common.close"))
                .on_click(
                    &theme,
                    cx.listener(|this, _, window, cx| this.ask_cancel(window, cx)),
                ),
        );
        card = card.child(header);

        // ── the question ──
        card = card.child(
            div()
                .px(px(14.))
                .pt(DynamicSpacing::Base08.px(&theme))
                .pb(DynamicSpacing::Base08.px(&theme))
                .whitespace_normal()
                .text_size(TextSize::Large.px(&theme))
                .line_height(theme.ui_px(21.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .child(SharedString::from(question.question.clone())),
        );

        // ── body: one choice row per option, every description visible so
        // the options can be compared without walking the cursor over them ──
        let mut rows = div()
            .px(DynamicSpacing::Base06.px(&theme))
            .pb(DynamicSpacing::Base08.px(&theme))
            .flex()
            .flex_col()
            .gap(px(2.));
        for (ix, option) in question.options.iter().enumerate() {
            let row_highlighted = !submitted && ix == highlighted;
            let checked = multi
                && prompt
                    .checked
                    .get(cursor)
                    .and_then(|row| row.get(ix))
                    .copied()
                    .unwrap_or(false);
            // Single choice: the cursor is the answer Enter commits, so it
            // fills the radio. Multi: the toggles fill their checks.
            let mark = if multi {
                ChoiceMark::Check(checked)
            } else {
                ChoiceMark::Radio(row_highlighted)
            };
            let mut row = ChoiceRow::new(
                ElementId::NamedInteger("ask-option".into(), ix as u64),
                mark,
                &option.label,
            )
            .description(&option.description)
            .highlighted(row_highlighted)
            .interactive(!submitted)
            .render(&theme);
            if !submitted {
                row = row.on_click(cx.listener(move |this, _, _, cx| this.ask_choose(ix, cx)));
            }
            rows = rows.child(row);
        }
        // Single-select questions carry a trailing "Something else…" row
        // that opens the free-text answer.
        if !multi {
            let trailing = question.options.len();
            let row_highlighted = !submitted && trailing == highlighted;
            let mut row = ChoiceRow::new(
                "ask-trailing",
                ChoiceMark::Radio(row_highlighted),
                &tr!("ask.something_else"),
            )
            .highlighted(row_highlighted)
            .interactive(!submitted)
            .render(&theme);
            if !submitted {
                row =
                    row.on_click(cx.listener(move |this, _, _, cx| this.ask_choose(trailing, cx)));
            }
            rows = rows.child(row);
        }
        card = card.child(rows);

        // The focused option's preview (single-select + preview only).
        // Labeled so authored mockups read as preview content, not a
        // second interface.
        if !multi {
            if let Some(option) = question.options.get(highlighted) {
                if let Some(preview) = option.preview.as_deref() {
                    let preview = if preview.chars().count() > 600 {
                        let mut capped: String = preview.chars().take(600).collect();
                        capped.push('…');
                        capped
                    } else {
                        preview.to_string()
                    };
                    card = card.child(
                        div()
                            .mx(DynamicSpacing::Base12.px(&theme))
                            .mb(px(10.))
                            .rounded(panel::RADIUS.px(&theme))
                            .border_1()
                            .border_color(theme.hairline())
                            // A well on the tray's glass: its own contrast
                            // floor where the tray frosts, `background` where
                            // it does not.
                            .bg(theme.inspector_well(theme.background))
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(5.))
                                    .flex()
                                    .items_center()
                                    .gap(DynamicSpacing::Base06.px(&theme))
                                    .border_b_1()
                                    .border_color(theme.hairline())
                                    .child(icon(
                                        "icons/eye.svg",
                                        IconSize::XSmall.px(&theme),
                                        theme.text_muted,
                                    ))
                                    .child(
                                        div()
                                            .text_size(TextSize::XSmall.px(&theme))
                                            .line_height(theme.ui_px(14.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.text_muted)
                                            .child(tr!("ask.preview", label = option.label)),
                                    ),
                            )
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(DynamicSpacing::Base08.px(&theme))
                                    .font_family(theme::code_font_family())
                                    .text_size(theme.code_px(11.))
                                    .line_height(theme.code_px(16.))
                                    .text_color(theme.text_secondary)
                                    .whitespace_normal()
                                    .child(SharedString::from(preview)),
                            ),
                    );
                }
            }
        }

        // The custom-answer field: always on multi questions, and on a
        // single-select question once its "Type something." row is active.
        if prompt.custom_active() {
            card = card.child(
                input_field_frame(div(), &theme)
                    .mx(DynamicSpacing::Base12.px(&theme))
                    .mb(DynamicSpacing::Base08.px(&theme))
                    .child(focus_edge(&prompt.input, &theme))
                    .child(prompt.input.clone()),
            );
        }

        // ── footer: hint + Back / Next (Submit on the last question) ──
        let hint = if submitted {
            tr!("ask.sending")
        } else if multi {
            tr!("ask.hint_multi")
        } else {
            tr!("ask.hint_single")
        };
        let back_disabled = submitted || cursor == 0;
        let back = Button::new("ask-back", ButtonVariant::Tertiary)
            .label(tr!("view.back"))
            .disabled(back_disabled)
            .on_click(
                &theme,
                cx.listener(|this, _, window, cx| this.ask_prev_question(window, cx)),
            );

        let last = cursor + 1 >= total;
        let next_label = if last {
            tr!("ask.submit")
        } else {
            tr!("ask.next")
        };
        let next = Button::new("ask-next", ButtonVariant::Tertiary)
            .label(next_label)
            .disabled(submitted)
            .on_click(
                &theme,
                cx.listener(|this, _, window, cx| this.ask_next_question(window, cx)),
            );

        card = card.child(
            div()
                .h(px(46.))
                .px(DynamicSpacing::Base12.px(&theme))
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base08.px(&theme))
                .border_t_1()
                .border_color(theme.hairline())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(TextSize::Small.px(&theme))
                        .text_color(theme.text_muted)
                        .child(hint),
                )
                .child(back)
                .child(next),
        );

        Some(card.into_any_element())
    }

    /// An extension `select` docked above the composer as a decision card
    /// rather than a scrim modal, so the transcript that led to the question
    /// stays readable. The [`crate::dialog::Dialog`] entity still owns the
    /// answer, its keys and its focus; only where it paints changes.
    pub(super) fn inline_dialog(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let dialog = self.dialog.as_ref()?;
        if !dialog.read(cx).is_inline() {
            return None;
        }
        Some(dialog.clone().into_any_element())
    }

    /// The inline access-guard approval: a compact bar directly above the
    /// composer asking whether a mutating tool call may run. Rendered here
    /// rather than as the scrim modal so the transcript stays visible and the
    /// answer sits next to the composer. Each option is a button; the bar also
    /// owns the `Approval` key context (↑/↓ move, ⏎ confirms, esc denies). It
    /// reveals by animating its own height so the page never jumps.
    pub(super) fn approval_bar(&self, cx: &Context<Self>) -> Option<AnyElement> {
        /// Fixed row height — a single-line prompt, so the reveal can animate
        /// a known height and the surrounding layout can never reflow abruptly.
        const BAR_H: f32 = 48.;
        /// The most a whole command takes under that row before it scrolls.
        const WHOLE_H: f32 = 160.;
        /// Room to reveal the warning and the wrapped answers in.
        const LASTING_H: f32 = 240.;

        let request = self.approval.as_ref()?;
        let theme = *theme::get(cx);
        // An MCP tool's raw name is `mcp__server__tool`; the bar names the
        // server and tool instead so a permission decision is readable.
        let heading =
            if let Some((server, tool)) = crate::transcript_view::mcp_tool_parts(&request.tool) {
                tr!("mcp.allow_tool", server = server, tool = tool)
            } else if let Some(heading) = request.sandbox_heading() {
                heading
            } else if request.tool.trim().is_empty() {
                tr!("approval.permission_needed")
            } else {
                tr!("approval.allow_tool", tool = request.tool)
            };
        let detail = request.shown_detail().to_owned();
        // These have four answers and a warning, which take rows of their own.
        let warning = request.lasting_warning();
        let lasting = warning.is_some();
        // What would leave the sandbox is approved by reading it, so nothing of
        // it may hide behind an ellipsis.
        let whole = request.sandbox_heading().is_some() && !detail.trim().is_empty();

        let mut buttons = div()
            .flex()
            .items_center()
            .when(lasting, |row| row.flex_wrap().justify_end())
            .gap(DynamicSpacing::Base06.px(&theme));
        for (ix, option) in request.options.iter().enumerate() {
            let highlighted = ix == self.approval_highlight;
            let is_deny = option.eq_ignore_ascii_case("deny");
            let is_primary = if lasting {
                ix == 0
            } else {
                !is_deny && !option.to_ascii_lowercase().contains("always")
            };
            let id = ElementId::NamedInteger("approval-option".into(), ix as u64);
            let variant = if is_primary {
                ButtonVariant::Primary
            } else if is_deny {
                ButtonVariant::Ghost
            } else {
                ButtonVariant::Secondary
            };
            let button = Button::keyed(id, variant)
                .size(ButtonSize::Medium)
                .label(option.clone())
                .on_mouse_up(
                    &theme,
                    cx.listener(move |this, _, window, cx| this.approval_choose(ix, window, cx)),
                );
            // The bar holds the keyboard, not its buttons, so the choice Enter
            // would make wears the focus line itself, clear of every face.
            buttons = buttons.child(
                div()
                    .debug_selector(move || format!("approval-option-{ix}"))
                    .p(px(2.))
                    .rounded(button::RADIUS.px(&theme) + px(3.))
                    .border_1()
                    .border_color(if highlighted {
                        theme.focus_ring
                    } else {
                        gpui::transparent_black()
                    })
                    .child(button),
            );
        }

        let row = div()
            .w_full()
            // A site's name may be long, and has to be read whole.
            .map(|row| match lasting {
                true => row.min_h(px(BAR_H)).py(DynamicSpacing::Base08.px(&theme)),
                false => row.h(px(BAR_H)),
            })
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(icon(
                if crate::transcript_view::mcp_tool_parts(&request.tool).is_some() {
                    "icons/tools/mcp.svg"
                } else {
                    "icons/lock.svg"
                },
                IconSize::Medium.px(&theme),
                theme.text_secondary,
            ))
            // One line: the question, then exactly what it is about.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(DynamicSpacing::Base12.px(&theme))
                    .child(
                        div()
                            .debug_selector(|| "approval-heading".to_string())
                            .map(|line| match lasting {
                                true => line.flex_1().min_w_0(),
                                false => line.flex_none().max_w_full().truncate(),
                            })
                            .text_size(TextSize::Default.px(&theme))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_primary)
                            .child(heading),
                    )
                    .when(!whole && !detail.trim().is_empty(), |line| {
                        let detail = detail.clone();
                        line.child(
                            div()
                                .id("approval-detail")
                                .debug_selector(|| "approval-detail".to_string())
                                .min_w_0()
                                .truncate()
                                .font_family(theme::code_font_family())
                                .text_size(theme.code_px(12.))
                                .text_color(theme.text_secondary)
                                .tip(detail.clone())
                                .child(detail),
                        )
                    }),
            );
        let (row, footer) = match warning {
            None => (row.child(buttons), None),
            Some(warning) => (
                row,
                Some(
                    div()
                        .w_full()
                        .flex_none()
                        .pb(DynamicSpacing::Base12.px(&theme))
                        .flex()
                        .flex_col()
                        .gap(DynamicSpacing::Base08.px(&theme))
                        .child(
                            div()
                                .debug_selector(|| "approval-warning".to_string())
                                .text_size(TextSize::Small.px(&theme))
                                .text_color(theme.text_secondary)
                                .child(warning),
                        )
                        .child(buttons),
                ),
            ),
        };

        let bar = div()
            .id("approval-bar")
            .debug_selector(|| "approval-bar".to_string())
            .w_full()
            .px(DynamicSpacing::Base12.px(&theme))
            .flex()
            .flex_col()
            .overflow_hidden()
            .key_context("Approval")
            .track_focus(&self.approval_focus)
            .on_action(cx.listener(Self::on_approval_next))
            .on_action(cx.listener(Self::on_approval_prev))
            .on_action(cx.listener(Self::on_approval_confirm))
            .on_action(cx.listener(Self::on_approval_close))
            .child(row)
            .when(whole, |bar| {
                bar.child(
                    div()
                        .relative()
                        .w_full()
                        .mb(DynamicSpacing::Base12.px(&theme))
                        .child(
                            div()
                                .id(ElementId::Name(
                                    format!("approval-whole-{}", request.id).into(),
                                ))
                                .debug_selector(|| "approval-detail".to_string())
                                .w_full()
                                .max_h(px(WHOLE_H))
                                .pr(DynamicSpacing::Base12.px(&theme))
                                .overflow_y_scroll()
                                .track_scroll(&self.approval_scroll)
                                .font_family(theme::code_font_family())
                                .text_size(theme.code_px(12.))
                                .text_color(theme.text_primary)
                                .child(detail),
                        )
                        // Shows that there is more to read before answering.
                        .child(crate::ui::confirm::target_scroll_indicator(
                            self.approval_scroll.clone(),
                            &theme,
                        )),
                )
            })
            .children(footer);
        let full_h = if lasting {
            BAR_H + WHOLE_H + LASTING_H
        } else if whole {
            BAR_H + WHOLE_H + f32::from(DynamicSpacing::Base12.px(&theme))
        } else {
            BAR_H
        };

        // Reveal by easing the bar's own height from zero, so the
        // prompt unfolds in place instead of the page snapping down a row.
        let bar: AnyElement = if theme::reduce_motion(cx) {
            bar.into_any_element()
        } else {
            bar.with_animation(
                "approval-in",
                Animation::new(Motion::Layout.duration(&theme))
                    .with_easing(Motion::Layout.easing()),
                move |el, d| el.max_h(px(full_h * d)).opacity(d),
            )
            .into_any_element()
        };
        Some(bar)
    }

    /// One layer per active surface, with requests for input nearest the editor.
    pub(super) fn composer_tray(&self, theme: &Theme, cx: &Context<Self>) -> Option<AnyElement> {
        let strips: Vec<AnyElement> = [
            // The live computer-use view first: it stays while the agent
            // controls an app, and the strips that ask for an answer sit
            // nearest the composer below it.
            #[cfg(target_os = "macos")]
            self.computer_live_band(cx),
            self.auto_fix_card(cx),
            self.run_status_strip(cx),
            self.shell_strip(cx),
            self.queue_bar(cx),
            self.ask_panel(cx),
            self.inline_dialog(cx),
            self.approval_bar(cx),
            #[cfg(target_os = "macos")]
            self.computer_access_card(cx),
        ]
        .into_iter()
        .flatten()
        .collect();
        if strips.is_empty() {
            return None;
        }
        Some(
            div()
                .id("composer-tray")
                .debug_selector(|| "composer-tray".to_string())
                .w_full()
                .flex()
                .flex_col()
                .children(strips.into_iter().enumerate().map(|(index, strip)| {
                    div()
                        .debug_selector(move || format!("composer-layer-{index}"))
                        .composer_layer(theme, theme.background)
                        .flex_none()
                        .child(
                            div()
                                .py(DynamicSpacing::Base04.px(theme))
                                .px(DynamicSpacing::Base04.px(theme))
                                .child(strip),
                        )
                }))
                .into_any_element(),
        )
    }

    /// One queue card keeps all messages, their editors and the shared clear action together.
    pub(super) fn queue_bar(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if self.queue.is_empty() {
            return None;
        }
        let theme = *theme::get(cx);
        let count = self.queue.len();
        let only_steering = self.queue.follow_up.is_empty();
        let detail = if only_steering {
            tr!("view.steering_turn", count = count)
        } else if self.queue.steering.is_empty() {
            tr!("view.queued_after_task", count = count)
        } else {
            tr!("view.steering_plus_followups", count = count)
        };

        let mut rows: Vec<AnyElement> = Vec::with_capacity(count);
        for (lane, kind) in [
            (QueueLane::Steer, tr!("view.queue_steer")),
            (QueueLane::FollowUp, tr!("view.queue_follow_up")),
        ] {
            for (index, text) in self.queue.lane(lane).iter().enumerate() {
                let target = QueuedMessage { lane, index };
                rows.push(self.queue_row(target, &kind, text, theme, cx));
            }
        }

        Some(
            div()
                .id("queue-bar")
                .debug_selector(|| "queue-bar".to_string())
                .w_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                // The inline editor's own key context, so Enter saves the
                // message instead of submitting the composer.
                .key_context("QueueEdit")
                .on_action(cx.listener(Self::on_queue_edit_confirm))
                .on_action(cx.listener(Self::on_queue_edit_cancel))
                .child(
                    // When the messages go out and how many wait, then the
                    // one action: a compact dismiss.
                    div()
                        .h(px(30.))
                        .px(DynamicSpacing::Base12.px(&theme))
                        .flex()
                        .items_center()
                        .gap(DynamicSpacing::Base06.px(&theme))
                        .child(
                            div()
                                .id("queue-label")
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(TextSize::Small.px(&theme))
                                .text_color(theme.text_muted)
                                .child(detail),
                        )
                        .child(
                            IconButton::new("clear-queue", "icons/x.svg")
                                .size(ButtonSize::Compact)
                                .tip(tr!("view.clear_queue"))
                                .faded(&theme, |el| {
                                    el.debug_selector(|| "clear-queue".to_string()).on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(Self::on_clear_queue),
                                    )
                                }),
                        ),
                )
                .children(rows)
                .into_any_element(),
        )
    }

    /// One pending-message row: the lane label, the message, and that
    /// message's two actions (edit, send now). Flat, with no border or fill of
    /// its own — the bar around it is already the raised surface, and a card
    /// inside a card doubles the chrome (DESIGN.md's card budget).
    ///
    /// The row under edit swaps its text for an inline field with Save and
    /// Cancel, keeping its lane label so the message never loses its context.
    fn queue_row(
        &self,
        target: QueuedMessage,
        kind: &str,
        text: &str,
        theme: Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        // The open editor, but only while its message is still queued: the
        // target is an index into a list pi owns, so a delivery or a settle can
        // strand it between events.
        let edit = self
            .queue_edit
            .as_ref()
            .filter(|edit| self.queued_message(edit.target).is_some());
        let steer = target.lane == QueueLane::Steer;
        // Only one row is edited at a time, and its siblings' actions would
        // re-index under it, so they stay out of the way until it closes.
        let actions_inert = edit.is_some();
        let protected = self.queue_images.blocks_rebuild();
        // Steering is already delivered before the next model call, so the
        // row that leads that lane is as early as the protocol can get.
        let can_promote = !(steer && target.index == 0);
        // One number for the row's element ids, steering rows first.
        let slot = queue_row_slot(&self.queue, target);
        let row_id = ElementId::NamedInteger("queue-row".into(), slot);

        // The lane as a badge with the same glyph its send button wears, so
        // a queued row and the control that queued it match at a glance.
        let (lane, lane_glyph) = if steer {
            (Tone::Accent, "icons/arrow-up-right.svg")
        } else {
            (Tone::Neutral, "icons/arrow-up.svg")
        };
        // A follow-up is what this list holds, so only the exception is named.
        let label = steer.then(|| div().flex_none().child(
            crate::ui::chip::Badge::new(kind.to_string(), lane)
            .leading(icon(
                lane_glyph,
                IconSize::Indicator.px(&theme),
                theme.tone_ink(lane),
            ))
            .render(&theme),
        ));

        let body: AnyElement = match edit {
            Some(edit) if edit.target == target => {
                let draft = edit.input.read(cx).text();
                let save_live = !protected && !draft.trim().is_empty();
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base04.px(&theme))
                    .child(
                        input_field_frame(div(), &theme)
                            .flex_1()
                            .min_w_0()
                            .child(focus_edge(&edit.input, &theme))
                            .child(div().flex_1().min_w_0().overflow_hidden().child(edit.input.clone())),
                    )
                    .child({
                        let save = IconButton::new(
                            ElementId::NamedInteger("queue-edit-save".into(), slot),
                            "icons/check.svg",
                        )
                        .size(ButtonSize::Compact)
                        .ink(theme.accent_text)
                        .disabled(!save_live);
                        let save = if protected {
                            save.tip(tr!("view.queue_images_protected"))
                        } else if save_live {
                            save.tip(tr!("view.queue_save"))
                        } else {
                            save
                        };
                        save.on_mouse_up(&theme, cx.listener(Self::on_queue_edit_save))
                            .debug_selector(move || format!("queue-row-{slot}-edit-save"))
                    })
                    .child(
                        IconButton::new(
                            ElementId::NamedInteger("queue-edit-cancel".into(), slot),
                            "icons/x.svg",
                        )
                        .size(ButtonSize::Compact)
                        .tip(tr!("view.queue_cancel"))
                        .faded(&theme, |el| {
                            el.debug_selector(move || format!("queue-row-{slot}-edit-cancel"))
                                .on_mouse_up(
                                    MouseButton::Left,
                                    cx.listener(Self::on_queue_edit_cancel_click),
                                )
                        }),
                    )
                    .into_any_element()
            }
            _ => div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_start()
                .gap(DynamicSpacing::Base04.px(&theme))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .line_clamp(2)
                        .text_size(TextSize::Default.px(&theme))
                        .line_height(theme.ui_px(18.))
                        .text_color(theme.text_primary)
                        .child(queue_preview(&crate::review_comments::format::preview(text))),
                )
                .when(!actions_inert, |row| {
                    row.child(
                        // Two quiet icon actions sit at the row's right edge,
                        // in the same register as the header's clear control.
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .child(
                                IconButton::new(
                                    ElementId::NamedInteger("queue-edit".into(), slot),
                                    "icons/pencil.svg",
                                )
                                .size(ButtonSize::Compact)
                                .disabled(protected)
                                .tip(if protected {
                                    tr!("view.queue_images_protected")
                                } else {
                                    tr!("view.queue_edit")
                                })
                                .on_mouse_up(
                                    &theme,
                                    cx.listener(move |this, _, window, cx| {
                                        this.begin_queue_edit(target, window, cx);
                                    }),
                                )
                                .debug_selector(move || format!("queue-row-{slot}-edit")),
                            )
                            .when(can_promote, |actions| {
                                actions.child(
                                    IconButton::new(
                                        ElementId::NamedInteger("queue-send-now".into(), slot),
                                        "icons/arrow-up.svg",
                                    )
                                    .size(ButtonSize::Compact)
                                    .disabled(protected)
                                    .tip(if protected {
                                        tr!("view.queue_images_protected")
                                    } else {
                                        tr!("view.queue_send_now")
                                    })
                                    .on_mouse_up(
                                        &theme,
                                        cx.listener(move |this, _, _, cx| {
                                            this.send_queued_now(target, cx)
                                        }),
                                    )
                                    .debug_selector(move || format!("queue-row-{slot}-send-now")),
                                )
                            })
                            .child(
                                IconButton::new(
                                    ElementId::NamedInteger("queue-remove".into(), slot),
                                    "icons/trash.svg",
                                )
                                .size(ButtonSize::Compact)
                                .disabled(protected)
                                .tip(if protected {
                                    tr!("view.queue_images_protected")
                                } else {
                                    tr!("common.remove")
                                })
                                .on_mouse_up(
                                    &theme,
                                    cx.listener(move |this, _, _, cx| {
                                        this.remove_queued(target, cx)
                                    }),
                                )
                                .debug_selector(move || format!("queue-row-{slot}-remove")),
                            ),
                    )
                })
                .into_any_element(),
        };

        div()
            .id(row_id)
            .debug_selector(move || match target.lane {
                QueueLane::Steer => format!("queue-row-steer-{}", target.index),
                QueueLane::FollowUp => format!("queue-row-follow-up-{}", target.index),
            })
            .w_full()
            .flex()
            .items_start()
            .gap(px(10.))
            .px(DynamicSpacing::Base12.px(&theme))
            .py(px(7.))
            .children(label)
            .child(body)
            .into_any_element()
    }

    fn on_queue_edit_confirm(
        &mut self,
        _: &crate::QueueEditConfirm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_queue_edit(window, cx);
    }

    fn on_queue_edit_cancel(
        &mut self,
        _: &crate::QueueEditCancel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_queue_edit(window, cx);
    }

    fn on_queue_edit_save(
        &mut self,
        _: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_queue_edit(window, cx);
    }

    fn on_queue_edit_cancel_click(
        &mut self,
        _: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_queue_edit(window, cx);
    }

    /// The dismissible error banner: a command / protocol / extension failure
    /// surfaced per the docs' error contract. Persists until dismissed. A
    /// dead pi process offers a one-click Reconnect instead of sending the
    /// user to Settings; every banner can copy its text for a bug report.
    /// ⌘⌥P (debug builds): toggle a frame-time capture and report the summary.
    ///
    /// The first press starts recording and arms the frame hook; the second
    /// writes the summary to `~/.orbit-pi/perf.jsonl` and reports it in a toast.
    /// A capture that nobody stops files itself after two minutes.
    pub(super) fn on_record_frame_times(
        &mut self,
        _: &crate::RecordFrameTimes,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(not(debug_assertions))]
        {
            let _ = (&*window, &*cx);
        }
        // Proves the chord reached the handler at all, which is otherwise
        // indistinguishable from "the key never matched".
        #[cfg(debug_assertions)]
        eprintln!("perf: chord received");
        // Both channels on purpose: the toast is for a window that is running,
        // and stderr is for a terminal that is watching. A debug tool that only
        // reports into the UI is hard to trust while wiring it up.
        #[cfg(debug_assertions)]
        if crate::perf::start("capture") {
            crate::perf::arm(window);
            eprintln!("perf: recording — press ⌘⌥P again to stop");
            self.toast_info(tr!("perf.recording"));
        } else if let Some(summary) = crate::perf::finish() {
            eprintln!("perf: {}", summary.line());
            self.toast_info(summary.line());
        } else {
            eprintln!("perf: no frames were recorded");
            self.toast_warning(tr!("perf.no_frames"));
        }
        cx.notify();
    }

    fn composer_error(&self, theme: &Theme, cx: &Context<Self>) -> Option<AnyElement> {
        let banner = self.runtime_error_notice(*theme, cx)?;
        Some(
            div()
                .composer_layer(theme, theme.background)
                .child(banner.render_content(theme))
                .into_any_element(),
        )
    }

    pub(super) fn error_banner(&self, theme: Theme, cx: &Context<Self>) -> Option<AnyElement> {
        let banner = self.runtime_error_notice(theme, cx)?;
        Some(
            div()
                .w_full()
                .mb(DynamicSpacing::Base08.px(&theme))
                .child(banner.render(&theme))
                .into_any_element(),
        )
    }

    fn runtime_error_notice(
        &self,
        theme: Theme,
        cx: &Context<Self>,
    ) -> Option<crate::ui::banner::Banner> {
        let message = self.error.clone()?;
        let copy_text = message.clone();
        let reconnect = self.runtime.exited || self.remote_detached();
        let mut actions = div().flex().flex_none().items_center().gap_1();
        if self.remote_recovery.retrying() {
            actions = actions.child(
                Button::new("cancel-remote-reconnect", ButtonVariant::Tertiary)
                    .size(ButtonSize::Default)
                    .label(tr!("view.cancel"))
                    .on_mouse_up(&theme, cx.listener(|this, _, _, cx| this.cancel_remote_reconnect(cx))),
            );
        } else if reconnect {
            actions = actions.child(
                Button::new("reconnect-runtime", ButtonVariant::Tertiary)
                    .size(ButtonSize::Default)
                    .label(tr!("view.reconnect"))
                    .on_mouse_up(&theme, cx.listener(|this, _, _, cx| {
                            if this.error_source.as_deref() != Some(REWIND_INTERRUPTED_ERROR_SOURCE)
                            {
                                this.error = None;
                            }
                            this.runtime_restart(cx);
                        })),
            );
        }
        actions = actions
            .child(
                IconButton::new("copy-error", "icons/copy.svg")
                    .size(ButtonSize::Compact)
                    .ink(theme.text_secondary)
                    .tip(tr!("common.copy"))
                    .faded(&theme, |el| {
                        el.on_mouse_up(
                            MouseButton::Left,
                            cx.listener(move |_, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                            }),
                        )
                    }),
            )
            .child(
                IconButton::new("dismiss-error", "icons/x.svg")
                    .size(ButtonSize::Compact)
                    .ink(theme.text_secondary)
                    .tip(tr!("common.dismiss"))
                    .faded(&theme, |el| {
                        el.on_mouse_up(MouseButton::Left, cx.listener(Self::dismiss_error))
                    }),
            );
        Some(
            crate::ui::banner::Banner::new(crate::ui::banner::BannerTone::Error)
                .title(message)
                .hint(tr!("view.error_hint"))
                .action(actions),
        )
    }

    // Steering belongs to the running turn. Only follow-ups have a future
    // transcript position, and pi clears both lanes with one command.
    pub(super) fn queued_transcript_rows(
        &self,
        cx: &Context<Self>,
    ) -> Option<crate::transcript_view::QueuedRows> {
        if self.queue.follow_up.is_empty() {
            return None;
        }
        Some(crate::transcript_view::QueuedRows {
            previews: self
                .queue
                .follow_up
                .iter()
                .map(|text| {
                    // Bound work per frame even for a pasted file.
                    let text = crate::review_comments::format::preview(text);
                    let prefix: String = text.chars().take(512).collect();
                    queue_preview(&prefix)
                })
                .collect(),
            clear: Rc::new(cx.listener(Self::on_clear_queue)),
        })
    }

    /// Discard the pending queue without aborting the run. The composer text
    /// stays untouched (unlike Escape, which restores queued text).
    pub(super) fn on_clear_queue(
        &mut self,
        _: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.restore_queue_on_clear = false;
        self.send(CommandBody::ClearQueue, "clear_queue");
        cx.notify();
    }

    /// Full-window image lightbox: the clicked attachment at `Contain` scale
    /// over a dimmed scrim. Any click (or Escape) closes it. No new surface
    /// for the app — it reads `OrbitApp::lightbox`, set by `image_opener`.
    pub(super) fn lightbox_layer(
        &self,
        image: std::sync::Arc<Image>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = *theme::get(cx);
        crate::ui::lightbox::lightbox(
            image,
            &theme,
            cx.listener(|this, _, _, cx| {
                this.lightbox = None;
                cx.notify();
            }),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod widget_material_tests {
    use super::extension_widget_surface;
    use crate::theme::{self, Theme};
    use gpui::{div, Styled};

    /// An extension widget card takes the same floating glass as the queue
    /// and approval cards it is stacked with: the code plane tinted to its
    /// contrast floor with the blur request in its border channel wherever
    /// floating layers frost, and the opaque `code_bg` card with its hairline
    /// everywhere else.
    #[test]
    fn extension_widget_cards_frost_like_their_neighbours() {
        for base in [Theme::dark(), Theme::light()] {
            for (active, glass) in [(false, false), (true, false), (true, true)] {
                let theme = base.with_wallpaper(theme::SurfaceTreatment {
                    active,
                    glass,
                    card_alpha: 0.8,
                    ..theme::SurfaceTreatment::OPAQUE
                });
                let mut card = extension_widget_surface(div(), &theme);
                let style = card.style();
                assert_eq!(style.background, Some(theme.floating_fill(theme.code_bg).into()));
                match theme.floating_glass_sigma() {
                    Some(sigma) => {
                        assert_eq!(style.border_color, Some(gpui::backdrop_blur_marker(sigma)));
                        assert!(theme.floating_fill(theme.code_bg).a < 1.0);
                    }
                    None => {
                        assert_eq!(style.border_color, Some(theme.hairline()));
                        // Over a wallpaper with glass off the card keeps the
                        // user's translucent card tint (no blur), like its
                        // neighbours; with no wallpaper it is opaque.
                        if !active {
                            assert_eq!(theme.floating_fill(theme.code_bg), theme.code_bg);
                        }
                    }
                }
            }
        }
    }
}

/// The figures after `Today` in the sidebar footer: `$7.71 · 26.4M`. A cost
/// pi could not price for every request is a floor (`≥$7.71`); a day whose
/// requests carried no price at all shows tokens alone, never a false `$0.00`.
pub(super) fn spend_figures(spend: &crate::menubar::Spend) -> String {
    use crate::usage::format;
    let tokens = format::compact(spend.tokens);
    if spend.requests > 0 && spend.priced == 0 {
        tokens
    } else if spend.partial() {
        format!("≥{} · {tokens}", format::cost(spend.cost_usd))
    } else {
        format!("{} · {tokens}", format::cost(spend.cost_usd))
    }
}

#[cfg(test)]
mod spend_figures_tests {
    use super::spend_figures;
    use crate::menubar::Spend;

    fn spend(requests: u64, priced: u64, tokens: u64, cost_usd: f64) -> Spend {
        Spend { requests, tokens, cost_usd, priced }
    }

    #[test]
    fn a_fully_priced_day_shows_cost_and_tokens() {
        assert_eq!(spend_figures(&spend(4, 4, 26_400_000, 7.71)), "$7.71 · 26.4M");
    }

    #[test]
    fn a_partly_priced_day_marks_its_cost_as_a_floor() {
        assert_eq!(spend_figures(&spend(4, 3, 1_200, 0.5)), "≥$0.50 · 1.2K");
    }

    #[test]
    fn an_unpriced_day_shows_tokens_without_a_false_zero_cost() {
        assert_eq!(spend_figures(&spend(2, 0, 980, 0.0)), "980");
    }

    #[test]
    fn a_quiet_day_reads_zero() {
        assert_eq!(spend_figures(&spend(0, 0, 0, 0.0)), "$0.00 · 0");
    }
}
