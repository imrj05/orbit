//! Commenting on the diff: the gutter's + button and its drag, the keyboard's
//! line cursor, the comment field, and draft cards under their lines.
//!
//! The app owns the threads and drafts. It hands them over as [`ReviewThreads`]
//! and hears back through [`ReviewCommentEvent`]; the pane keeps only what is
//! under way: the open field, the lines being picked and the line cursor. The
//! Git page's embedded pane has none of this.

use std::borrow::Cow;
use std::rc::Rc;

use gpui::{FocusHandle, Focusable, MouseButton, MouseMoveEvent, MouseUpEvent, Point, Role};

use super::*;
use crate::app::review_comments_ui::{draft_refusal, lines_suffix, DraftKind, ReviewDraft};
use crate::diff_view::REVIEW_FILE_HEADER_HEIGHT;
use crate::review_comments::place::{anchor_for, place, AnchorError};
use crate::review_comments::{new_thread_id, Anchor, Side, Thread, MAX_DRAFTS, MAX_LINES};
use crate::theme::Tone;
use crate::ui::a11y::announcer;
use crate::ui::chip::Badge;
use crate::ui::field::TextField;
use crate::ui::style::control::ControlExt;

/// Text rows the field grows to before it scrolls.
const FIELD_MAX_LINES: usize = 12;
/// Rows kept above a line the diff jumps to, clear of the sticky file header.
const ROWS_ABOVE: usize = 3;

/// The open session's threads and drafts, as the pane draws them.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct ReviewThreads {
    pub threads: Vec<Thread>,
    pub drafts: Vec<ReviewDraft>,
    /// A person's Resolve and Reopen can reach pi.
    pub can_set_state: bool,
}

/// What the person asked for in the pane.
pub(crate) enum ReviewCommentEvent {
    Save(ReviewDraft),
    Remove(String),
    #[allow(dead_code)] // Sent once the pane draws threads.
    SetResolved {
        thread: String,
        resolved: bool,
    },
    /// Say why nothing happened.
    Notice(String),
}

impl gpui::EventEmitter<ReviewCommentEvent> for SidePane {}

/// The commenting state of one pane.
pub(super) struct Comments {
    view: Rc<ReviewThreads>,
    /// What shows under each list row, by the row that draws it.
    pub(super) rows: HashMap<usize, Vec<Item>>,
    pub(super) field: Option<Field>,
    /// The line under the pointer, which shows the + button.
    hover: Option<Spot>,
    /// Lines being picked with the pointer.
    pub(super) drag: Option<Picked>,
    /// Lines picked with the keyboard; drawn while `focus` has the keyboard.
    pub(super) cursor: Option<Picked>,
    /// The cursor was asked for before there was a diff to put it on.
    cursor_wanted: bool,
    /// Holds the keyboard for the line cursor.
    pub(super) focus: FocusHandle,
    /// A thread or draft to show once the diff under way has loaded.
    reveal: Option<String>,
    /// A row to bring into view once it is measured, after the next draw, and
    /// how often the diff has jumped towards it.
    follow: Option<(usize, u8)>,
    /// The open thread `t` went to last.
    stepped: Option<String>,
    paths: Paths,
    /// The workspace's folder below its repository root (`None` while it is
    /// being read), and the workspace it is for.
    pub(super) prefix: Option<(PathBuf, Option<String>)>,
}

/// Something shown under a line. The numbers index [`ReviewThreads`].
#[derive(Clone, Copy)]
pub(super) enum Item {
    Thread(usize),
    Draft(usize),
    Field,
}

/// One side of one line.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    line: usize,
    side: Side,
}

/// Lines `from..=to` on one side; `to` moves, and may be above `from`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Picked {
    pub(super) from: usize,
    pub(super) to: usize,
    pub(super) side: Side,
}

/// The open comment field.
pub(super) struct Field {
    id: String,
    kind: DraftKind,
    pub(super) input: Entity<ComposerInput>,
    /// The input's own focus.
    focus: FocusHandle,
    /// The draft's text when it was opened, `None` for a new comment.
    saved: Option<String>,
    /// The text revision Escape has warned about; typing leaves it behind.
    warned: Option<u64>,
    /// The source the field last stood in.
    source: Source,
    /// Where it stands now, `None` when its lines are not in view.
    pub(super) spot: Option<FieldSpot>,
    return_focus: Option<FocusHandle>,
}

#[derive(Clone, Copy)]
pub(super) struct FieldSpot {
    /// The list row that draws it.
    pub(super) row: usize,
    file: usize,
    side: Side,
    start: u32,
    end: u32,
}

/// How the diff's paths read from the repository root, as anchors have them.
enum Paths {
    /// Git named them.
    Listed,
    /// They come from recorded calls: the listed path to the root's.
    Recorded(HashMap<String, String>),
    /// The same, before the workspace's place in the repository is known.
    Waiting(Vec<String>),
}

impl Paths {
    fn root_path(&self, listed: &str) -> Option<String> {
        match self {
            Self::Listed => Some(listed.to_string()),
            Self::Recorded(paths) => paths.get(listed).cloned(),
            Self::Waiting(_) => None,
        }
    }

    fn listed(&self, from_root: &str) -> Option<String> {
        match self {
            Self::Listed => Some(from_root.to_string()),
            Self::Recorded(paths) => paths
                .iter()
                .find(|(_, path)| *path == from_root)
                .map(|(listed, _)| listed.clone()),
            Self::Waiting(_) => None,
        }
    }
}

/// How a line is marked.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Picked,
    Cursor,
}

/// A line that can be found again in a newer snapshot.
struct LineKey {
    path: String,
    section: usize,
    side: Side,
    number: u32,
}

/// What a new snapshot should keep on screen.
#[derive(Default)]
pub(super) struct Bookmark {
    cursor: Option<(LineKey, LineKey, Side)>,
    top: Option<(LineKey, Pixels)>,
}

fn number(line: &review::Line, side: Side) -> Option<u32> {
    match side {
        Side::Old => line.old_line,
        Side::New => line.new_line,
    }
}

/// The side a line is on in the unified diff.
fn own_side(line: &review::Line) -> Side {
    match line.kind {
        LineKind::Deletion => Side::Old,
        _ => Side::New,
    }
}

fn line_key(snapshot: &Snapshot, index: usize) -> Option<LineKey> {
    let line = snapshot.lines.get(index)?;
    let file = snapshot.files.get(line.file_index)?;
    let side = own_side(line);
    Some(LineKey {
        path: file.path.clone(),
        section: file.section,
        side,
        number: number(line, side)?,
    })
}

fn find_line(snapshot: &Snapshot, key: &LineKey) -> Option<usize> {
    let file = snapshot
        .files
        .iter()
        .position(|file| file.path == key.path && file.section == key.section)?;
    snapshot.lines.iter().position(|line| {
        line.file_index == file
            && own_side(line) == key.side
            && number(line, key.side) == Some(key.number)
    })
}

/// `Line 42` or `Lines 10–14`, and a word when the numbers are the old file's.
fn lines_name(anchor: &Anchor) -> String {
    let lines = anchor.lines_label();
    let name = if anchor.start == anchor.end {
        tr!("sidepane.comment_line_one", lines = lines)
    } else {
        tr!("sidepane.comment_line_other", lines = lines)
    };
    match anchor.side {
        Side::New => name,
        Side::Old => format!("{name} ({})", tr!("composer.review_old_version")),
    }
}

impl Comments {
    pub(super) fn new(cx: &mut Context<SidePane>) -> Self {
        Self {
            view: Rc::default(),
            rows: HashMap::new(),
            field: None,
            hover: None,
            drag: None,
            cursor: None,
            cursor_wanted: false,
            // Not a tab stop: without a cursor there is nothing to see here.
            focus: cx.focus_handle(),
            reveal: None,
            follow: None,
            stepped: None,
            paths: Paths::Listed,
            prefix: None,
        }
    }

    /// The lines a comment, or a reply through its thread, is about.
    fn anchor_of<'a>(&'a self, kind: &'a DraftKind) -> Option<&'a Anchor> {
        match kind {
            DraftKind::Comment(anchor) => Some(anchor),
            DraftKind::Reply { thread } => {
                let mut threads = self.view.threads.iter();
                threads.find(|open| open.id == *thread).map(|t| &t.anchor)
            }
        }
    }

    /// Everything that belongs under a line. An open draft is its field.
    fn anchored(&self) -> impl Iterator<Item = (Item, &Anchor)> {
        let field = self.field.as_ref();
        let threads = self.view.threads.iter().enumerate();
        let drafts = self.view.drafts.iter().enumerate();
        threads
            .map(|(ix, thread)| (Item::Thread(ix), &thread.anchor))
            .chain(
                drafts
                    .filter(move |(_, draft)| field.is_none_or(|field| field.id != draft.id))
                    .filter_map(|(ix, draft)| {
                        Some((Item::Draft(ix), self.anchor_of(&draft.kind)?))
                    }),
            )
            .chain(field.and_then(|field| Some((Item::Field, self.anchor_of(&field.kind)?))))
    }

    /// The diff is gone, and every line index with it.
    pub(super) fn forget_lines(&mut self) {
        self.rows.clear();
        self.hover = None;
        self.drag = None;
        self.cursor = None;
        self.follow = None;
        self.stepped = None;
        if let Some(field) = &mut self.field {
            field.spot = None;
        }
    }

    /// Nothing is loading any more that could answer these.
    pub(super) fn stop_waiting(&mut self) {
        self.reveal = None;
        self.cursor_wanted = false;
    }
}

// ── what the app calls ─────────────────────────────────────────────────────

impl SidePane {
    pub(crate) fn review_threads(&self) -> &ReviewThreads {
        &self.comments.view
    }

    /// Take the session's threads and drafts after they changed.
    pub(crate) fn set_review_threads(&mut self, view: Rc<ReviewThreads>, cx: &mut Context<Self>) {
        if self.embedded || self.comments.view == view {
            return;
        }
        self.comments.view = view;
        let drafts = &self.comments.view.drafts;
        let removed = |field: &Field| {
            field.saved.is_some() && !drafts.iter().any(|draft| draft.id == field.id)
        };
        if self.comments.field.as_ref().is_some_and(removed) {
            // The draft was removed elsewhere. Edited text stays, as a new one.
            if self.open_draft(cx).is_none() {
                self.close_field(cx);
            } else if let Some(field) = &mut self.comments.field {
                field.saved = None;
            }
        }
        self.place_comments();
        cx.notify();
    }

    /// The open field as a draft, if it holds something to keep.
    pub(crate) fn open_draft(&self, cx: &gpui::App) -> Option<ReviewDraft> {
        let field = self.comments.field.as_ref()?;
        let body = field.input.read(cx).text().trim().to_string();
        if body.is_empty() || field.saved.as_ref() == Some(&body) {
            return None;
        }
        Some(ReviewDraft {
            id: field.id.clone(),
            kind: field.kind.clone(),
            body,
        })
    }

    /// Close the field and hand over what it held, if that is worth keeping.
    pub(crate) fn take_open_draft(&mut self, cx: &mut Context<Self>) -> Option<ReviewDraft> {
        let draft = self.open_draft(cx);
        self.close_field(cx);
        draft
    }

    /// Bring a thread or a draft into view, opening the pane if it is closed.
    /// False when its line is not in the diff on show.
    pub(crate) fn reveal_thread(&mut self, thread: &str, cx: &mut Context<Self>) -> bool {
        if !self.open {
            self.show_review(cx);
        }
        // The diff under way replaces this one, and starts at its top. While
        // paths are awaited, nothing in this one can be found yet.
        let loading = self.review_loading
            || self.review.is_none()
            || matches!(self.comments.paths, Paths::Waiting(_));
        self.comments.reveal = loading.then(|| thread.to_string());
        let loose = |field: &Field| field.id == thread && field.spot.is_none();
        if self.comments.field.as_ref().is_some_and(loose) {
            // It stands above the diff.
            return true;
        }
        let Some(row) = self.row_of(thread) else {
            return false;
        };
        self.show_row(row);
        cx.notify();
        true
    }

    /// Put the line cursor on the current hunk and give it the keyboard.
    pub(crate) fn start_line_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.embedded {
            return;
        }
        window.focus(&self.comments.focus, cx);
        self.begin_cursor();
        cx.notify();
    }
}

// ── placing ────────────────────────────────────────────────────────────────

impl SidePane {
    /// Work out where every thread, draft and the open field stand. Reads the
    /// whole diff, so only after the diff, the layout or what is placed changed.
    pub(super) fn place_comments(&mut self) {
        if self.embedded {
            return;
        }
        let mut rows: HashMap<usize, Vec<Item>> = HashMap::new();
        let mut spot = None;
        if let Some(snapshot) = &self.review {
            let mut items = Vec::new();
            let mut anchors = Vec::new();
            for (item, anchor) in self.comments.anchored() {
                let Some(path) = self.comments.paths.listed(&anchor.path) else {
                    continue;
                };
                items.push(item);
                anchors.push(if path == anchor.path {
                    Cow::Borrowed(anchor)
                } else {
                    Cow::Owned(Anchor {
                        path,
                        ..anchor.clone()
                    })
                });
            }
            if !anchors.is_empty() {
                let refs: Vec<&Anchor> = anchors.iter().map(Cow::as_ref).collect();
                let mut found: Vec<(usize, usize)> = place(snapshot, &refs)
                    .at
                    .into_iter()
                    .flat_map(|(line, placed)| placed.into_iter().map(move |ix| (ix, line)))
                    .collect();
                // Threads oldest first, then drafts, then the field.
                found.sort_unstable();
                for (ix, line) in found {
                    let row = self.drawn_at(line);
                    rows.entry(row).or_default().push(items[ix]);
                    if matches!(items[ix], Item::Field) {
                        let anchor = refs[ix];
                        let end = number(&snapshot.lines[line], anchor.side).unwrap_or(anchor.end);
                        spot = Some(FieldSpot {
                            row,
                            file: snapshot.lines[line].file_index,
                            side: anchor.side,
                            start: (end + 1).saturating_sub(anchor.quote.len() as u32),
                            end,
                        });
                    }
                }
            }
        }
        let before = std::mem::replace(&mut self.comments.rows, rows);
        if let Some(field) = &mut self.comments.field {
            field.spot = spot;
        }
        let mut changed: Vec<usize> = before.into_keys().collect();
        changed.extend(self.comments.rows.keys());
        self.remeasure_rows(changed);
    }

    /// Measure these list rows again, where the reader is. The field's row is
    /// also told to the list, which then keeps drawing it out of sight while it
    /// has the keyboard.
    pub(super) fn remeasure_rows(&self, rows: impl IntoIterator<Item = usize>) {
        let field = self.comments.field.as_ref();
        let field_row = field.and_then(|field| field.spot).map(|spot| spot.row);
        let top = self.diff_list.logical_scroll_top();
        for row in rows {
            if row >= self.diff_list.item_count() {
                continue;
            }
            let focus = field
                .filter(|_| field_row == Some(row))
                .map(|field| field.focus.clone());
            self.diff_list.splice_focusable(row..row + 1, [focus]);
        }
        self.diff_list.scroll_to(top);
    }

    /// Tell a list that was reset which row holds the field.
    pub(super) fn restore_field_row(&self) {
        let field = self.comments.field.as_ref();
        self.remeasure_rows(field.and_then(|field| field.spot).map(|spot| spot.row));
    }

    /// The row that draws a line in the current layout.
    fn drawn_at(&self, line: usize) -> usize {
        if self.split {
            self.split_pairing.drawn_at(line)
        } else {
            line
        }
    }

    fn row_of(&self, id: &str) -> Option<usize> {
        let view = &self.comments.view;
        let is_it = |item: &Item| match item {
            Item::Thread(ix) => view.threads.get(*ix).is_some_and(|open| open.id == id),
            Item::Draft(ix) => view.drafts.get(*ix).is_some_and(|draft| draft.id == id),
            Item::Field => {
                let field = self.comments.field.as_ref();
                field.is_some_and(|field| field.id == id)
            }
        };
        let mut rows = self.comments.rows.iter();
        rows.find(|(_, items)| items.iter().any(is_it))
            .map(|(row, _)| *row)
    }

    /// The paths of the snapshot about to show come from recorded calls, below
    /// the workspace. Where that is in its repository is read off the UI thread,
    /// and never for a host's session.
    pub(super) fn use_recorded_paths(&mut self, calls: Vec<String>, cx: &mut Context<Self>) {
        if self.embedded || self.remote.is_some() {
            self.comments.paths = Paths::Listed;
            return;
        }
        let Some(cwd) = self
            .workspace
            .clone()
            .or_else(|| std::env::current_dir().ok())
        else {
            self.comments.paths = Paths::Listed;
            return;
        };
        match &self.comments.prefix {
            Some((known, Some(prefix))) if *known == cwd => {
                self.comments.paths = Paths::Recorded(recorded_paths(&calls, &cwd, prefix));
                return;
            }
            Some((reading, None)) if *reading == cwd => {
                self.comments.paths = Paths::Waiting(calls);
                return;
            }
            _ => {}
        }
        self.comments.paths = Paths::Waiting(calls);
        self.comments.prefix = Some((cwd.clone(), None));
        cx.spawn(async move |this, cx| {
            let folder = cwd.clone();
            let prefix = cx
                .background_executor()
                .spawn(async move { git::repo_prefix(&folder) })
                .await;
            let _ = this.update(cx, |this, cx| this.take_repo_prefix(cwd, prefix, cx));
        })
        .detach();
    }

    fn take_repo_prefix(&mut self, cwd: PathBuf, prefix: String, cx: &mut Context<Self>) {
        let asked = matches!(&self.comments.prefix, Some((asked, None)) if *asked == cwd);
        if !asked {
            return;
        }
        if let Paths::Waiting(calls) = &self.comments.paths {
            self.comments.paths = Paths::Recorded(recorded_paths(calls, &cwd, &prefix));
        }
        self.comments.prefix = Some((cwd, Some(prefix)));
        self.after_snapshot(cx);
        cx.notify();
    }

    pub(super) fn use_listed_paths(&mut self) {
        self.comments.paths = Paths::Listed;
    }

    /// Show a freshly read diff, keeping what the person is doing on it.
    pub(super) fn show_snapshot(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        let before = self.review.clone();
        let mut bookmark = self.bookmark();
        let opening_file = self.pending_select.is_some();
        self.apply_snapshot(snapshot);
        if self.embedded {
            return;
        }
        if opening_file {
            // The person asked for a file, not for the place they were at.
            bookmark.top = None;
            self.scroll_to_selected_file();
        }
        let same = |(old, new): (&Arc<Snapshot>, &Arc<Snapshot>)| Arc::ptr_eq(old, new);
        if !before.as_ref().zip(self.review.as_ref()).is_some_and(same) {
            self.return_to(bookmark);
        }
        self.after_snapshot(cx);
    }

    fn after_snapshot(&mut self, cx: &mut Context<Self>) {
        self.place_comments();
        self.settle_field(cx);
        if std::mem::take(&mut self.comments.cursor_wanted) {
            self.begin_cursor();
        }
        if let Some(id) = self.comments.reveal.take() {
            self.reveal_thread(&id, cx);
        }
    }

    /// The field's lines may be gone from the diff. In another source it
    /// becomes a draft; after a reload it stays open, above the diff.
    fn settle_field(&mut self, cx: &mut Context<Self>) {
        if self.review.is_none() || matches!(self.comments.paths, Paths::Waiting(_)) {
            return;
        }
        let source = self.source;
        let worth_keeping = self.open_draft(cx).is_some();
        let Some(field) = &mut self.comments.field else {
            return;
        };
        if field.spot.is_some() {
            field.source = source;
        } else if field.source != source || !worth_keeping {
            // Refused, it stays here, and later reloads need not ask again.
            field.source = source;
            self.stow_field(cx);
        }
    }

    /// What to find again in the diff that replaces this one. The scroll is
    /// kept only for someone writing or moving through the lines.
    pub(super) fn bookmark(&self) -> Bookmark {
        let Some(snapshot) = self.review.as_ref().filter(|_| !self.embedded) else {
            return Bookmark::default();
        };
        let picked = self.comments.cursor;
        let cursor = picked.and_then(|picked| {
            let (from, to) = (
                line_key(snapshot, picked.from)?,
                line_key(snapshot, picked.to)?,
            );
            Some((from, to, picked.side))
        });
        let busy = picked.is_some() || self.comments.field.is_some();
        let scroll = self.diff_list.logical_scroll_top();
        let top = busy
            .then(|| {
                (scroll.item_ix..snapshot.lines.len()).find_map(|ix| {
                    let offset = if ix == scroll.item_ix {
                        scroll.offset_in_item
                    } else {
                        px(0.)
                    };
                    Some((line_key(snapshot, ix)?, offset))
                })
            })
            .flatten();
        Bookmark { cursor, top }
    }

    /// Line indexes changed: find the bookmarked lines again.
    pub(super) fn return_to(&mut self, bookmark: Bookmark) {
        self.comments.hover = None;
        self.comments.drag = None;
        self.comments.cursor = None;
        self.comments.follow = None;
        let Some(snapshot) = &self.review else {
            return;
        };
        self.comments.cursor = bookmark.cursor.and_then(|(from, to, side)| {
            let (from, to) = (find_line(snapshot, &from)?, find_line(snapshot, &to)?);
            Some(Picked { from, to, side })
        });
        if let Some((line, offset_in_item)) = bookmark.top {
            if let Some(item_ix) = find_line(snapshot, &line) {
                self.diff_list.scroll_to(ListOffset {
                    item_ix,
                    offset_in_item,
                });
            }
        }
    }
}

/// Each listed path of recorded calls, and the path from the repository root.
fn recorded_paths(
    calls: &[String],
    workspace: &std::path::Path,
    prefix: &str,
) -> HashMap<String, String> {
    calls
        .iter()
        .filter_map(|path| {
            let listed = crate::turn_review::normalize_review_path(path, Some(workspace))?;
            let from_root = crate::turn_review::repository_path(path, workspace, prefix);
            Some((listed, from_root))
        })
        .collect()
}

// ── the field ──────────────────────────────────────────────────────────────

impl SidePane {
    fn notice(&self, message: String, cx: &mut Context<Self>) {
        cx.emit(ReviewCommentEvent::Notice(message));
    }

    /// The anchor for lines picked in this diff, or why there is none.
    fn anchor(&self, picked: Picked) -> Result<Anchor, AnchorError> {
        let snapshot = self.review.as_ref().ok_or(AnchorError::NoLine)?;
        let mut anchor = anchor_for(snapshot, picked.from, picked.to, picked.side)?;
        // The prompt format writes the path on one line.
        anchor.path = self
            .comments
            .paths
            .root_path(&anchor.path)
            .filter(|path| !path.contains('\n'))
            .ok_or(AnchorError::NoLine)?;
        Ok(anchor)
    }

    pub(super) fn comment_on(
        &mut self,
        picked: Picked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.anchor(picked) {
            Ok(anchor) => self.open_new_field(anchor, window, cx),
            Err(AnchorError::TooLong) => {
                self.notice(tr!("composer.review_lines_limit", count = MAX_LINES), cx)
            }
            Err(AnchorError::NoLine) => self.notice(tr!("sidepane.comment_lines_apart"), cx),
        }
    }

    fn open_new_field(&mut self, anchor: Anchor, window: &mut Window, cx: &mut Context<Self>) {
        let kind = DraftKind::Comment(anchor);
        if let Some(field) = self.comments.field.as_ref().filter(|f| f.kind == kind) {
            window.focus(&field.focus, cx);
            return;
        }
        // The open field is about to be one more draft.
        let unsaved = |field: &Field| field.saved.is_none() && self.open_draft(cx).is_some();
        let kept = usize::from(self.comments.field.as_ref().is_some_and(unsaved));
        let view = self.comments.view.clone();
        if view.drafts.len() + kept >= MAX_DRAFTS {
            self.notice(tr!("composer.review_draft_limit", count = MAX_DRAFTS), cx);
            return;
        }
        let open = self.comments.field.as_ref().map(|field| field.id.clone());
        let id = new_thread_id(|id| {
            view.threads.iter().any(|thread| thread.id == id)
                || view.drafts.iter().any(|draft| draft.id == id)
                || open.as_deref() == Some(id)
        });
        self.open_field(id, kind, None, window, cx);
    }

    /// Open a saved draft again, in place.
    fn edit_draft(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut drafts = self.comments.view.drafts.iter();
        if let Some(draft) = drafts.find(|draft| draft.id == id).cloned() {
            self.open_field(draft.id, draft.kind, Some(draft.body), window, cx);
        }
    }

    /// Open the one field there is. What another one held becomes a draft; if
    /// that is refused it stays open instead.
    fn open_field(
        &mut self,
        id: String,
        kind: DraftKind,
        saved: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Closing gives the keyboard back to where it was before any field.
        let before = match &self.comments.field {
            Some(field) => field.return_focus.clone(),
            None => window.focused(cx),
        };
        if !self.stow_field(cx) {
            return;
        }
        let input = cx.new(|cx| {
            let input = ComposerInput::new(cx)
                .with_element_id("review-comment-input")
                .with_placeholder_key("sidepane.comment_placeholder")
                .with_key_context("Composer ReviewCommentField")
                .with_max_lines(FIELD_MAX_LINES);
            match &saved {
                Some(text) => input.with_text(text.clone()),
                None => input,
            }
        });
        let focus = input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        self.comments.field = Some(Field {
            id,
            kind,
            input,
            focus,
            saved,
            warned: None,
            source: self.source,
            spot: None,
            return_focus: before,
        });
        self.place_comments();
        let field = self.comments.field.as_ref();
        self.comments.follow = field.and_then(|field| field.spot).map(|spot| (spot.row, 0));
        cx.notify();
    }

    /// Drop the field, whatever it holds. Returns what had the keyboard before.
    fn close_field(&mut self, cx: &mut Context<Self>) -> Option<FocusHandle> {
        let field = self.comments.field.take()?;
        self.place_comments();
        cx.notify();
        field.return_focus
    }

    /// Close the field, keeping what it holds as a draft. False when a limit
    /// refuses the draft: the field stays open, and the app says why.
    pub(super) fn stow_field(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(draft) = self.open_draft(cx) {
            // Never offered to the app: by the time the event arrives another
            // session may be open, which would take it.
            if let Some(message) = draft_refusal(&draft, &self.comments.view.drafts) {
                self.notice(message, cx);
                return false;
            }
            cx.emit(ReviewCommentEvent::Save(draft));
        }
        self.close_field(cx);
        true
    }

    /// The primary modifier + Enter, and the field's own button.
    fn save_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = &self.comments.field else {
            return;
        };
        // Enter can be the key that confirms an IME candidate; the preedit is
        // still in the buffer.
        if field.input.read(cx).is_composing() {
            return;
        }
        let before = field.return_focus.clone();
        if field.saved.is_some() && field.input.read(cx).text().trim().is_empty() {
            cx.emit(ReviewCommentEvent::Remove(field.id.clone()));
        }
        if self.stow_field(cx) {
            if let Some(before) = before {
                window.focus(&before, cx);
            }
        }
    }

    /// Escape: the first press warns when closing would lose text.
    fn cancel_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let unsaved = self.open_draft(cx).is_some();
        let Some(field) = &mut self.comments.field else {
            return;
        };
        let input = field.input.read(cx);
        if input.is_composing() {
            return;
        }
        let revision = Some(input.revision());
        if unsaved && field.warned != revision {
            field.warned = revision;
            cx.notify();
            return;
        }
        if let Some(before) = self.close_field(cx) {
            window.focus(&before, cx);
        }
    }
}

// ── picking lines with the pointer ─────────────────────────────────────────

impl SidePane {
    /// The list row at a height in the window.
    fn row_at(&self, y: Pixels) -> Option<(usize, gpui::Bounds<Pixels>)> {
        if !self.diff_list.viewport_bounds().contains(&Point {
            x: self.diff_list.viewport_bounds().center().x,
            y,
        }) {
            return None;
        }
        // Rows on screen are measured, and their bottoms only grow.
        let mut low = self.diff_list.logical_scroll_top().item_ix;
        let mut high = self.diff_list.item_count();
        while low < high {
            let middle = low + (high - low) / 2;
            let bounds = self.diff_list.bounds_for_item(middle);
            if bounds.is_some_and(|bounds| bounds.bottom() <= y) {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        Some((low, self.diff_list.bounds_for_item(low)?))
    }

    /// The line that row `row` draws on `side`, side by side.
    fn half(&self, row: usize, side: Side) -> Option<usize> {
        let line = self.review.as_ref()?.lines.get(row)?;
        match (&line.kind, side) {
            (LineKind::Deletion, Side::New) => {
                self.split_pairing.partner.get(row).copied().flatten()
            }
            (LineKind::Addition, Side::Old) => None,
            _ => Some(row),
        }
    }

    /// The line and side under the pointer, if it has a number to comment on.
    fn spot_at(&self, position: Point<Pixels>) -> Option<Spot> {
        let (row, bounds) = self.row_at(position.y)?;
        let snapshot = self.review.as_ref()?;
        let spot = if self.split {
            let side = if position.x < bounds.center().x {
                Side::Old
            } else {
                Side::New
            };
            Spot {
                line: self.half(row, side)?,
                side,
            }
        } else {
            Spot {
                line: row,
                side: own_side(snapshot.lines.get(row)?),
            }
        };
        let line = snapshot.lines.get(spot.line)?;
        number(line, spot.side)?;
        let path = &snapshot.files.get(line.file_index)?.path;
        self.comments.paths.root_path(path)?;
        Some(spot)
    }

    fn comment_pointer(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if let Some(drag) = self.comments.drag {
            if event.pressed_button != Some(MouseButton::Left) {
                // Released outside the window.
                self.comments.drag = None;
                cx.notify();
            } else if let Some(to) = self.drag_target(drag, event.position.y) {
                if to != drag.to {
                    self.comments.drag = Some(Picked { to, ..drag });
                    cx.notify();
                }
            }
            return;
        }
        let hover = if event.pressed_button.is_none() {
            self.spot_at(event.position)
        } else {
            None
        };
        self.set_hover(hover, cx);
    }

    fn set_hover(&mut self, hover: Option<Spot>, cx: &mut Context<Self>) {
        if self.comments.hover != hover {
            self.comments.hover = hover;
            cx.notify();
        }
    }

    /// The line a drag reaches at this height, in the file it began in.
    fn drag_target(&self, drag: Picked, y: Pixels) -> Option<usize> {
        let (row, _) = self.row_at(y)?;
        let line = if self.split {
            self.half(row, drag.side).unwrap_or(row)
        } else {
            row
        };
        let lines = &self.review.as_ref()?.lines;
        let same_file = lines.get(line)?.file_index == lines.get(drag.from)?.file_index;
        let header = matches!(
            lines[line].kind,
            LineKind::FileHeader | LineKind::SectionHeader { .. }
        );
        (same_file && !header).then_some(line)
    }

    fn finish_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(picked) = self.comments.drag.take() {
            self.comment_on(picked, window, cx);
            cx.notify();
        }
    }

    /// The diff's own pointer handling. A drag starts only on the + button;
    /// everything else passes through.
    pub(super) fn watch_pointer(
        &self,
        diff: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        if self.embedded {
            return diff;
        }
        diff.on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
            this.comment_pointer(event, cx);
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|this, _: &MouseUpEvent, window, cx| this.finish_drag(window, cx)),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|this, _: &MouseUpEvent, window, cx| this.finish_drag(window, cx)),
        )
        // The rows move under a still pointer: the button waits for it.
        .on_scroll(cx.listener(|this, _, _, cx| this.set_hover(None, cx)))
        .on_hover(cx.listener(|this, over: &bool, _, cx| {
            if !over {
                this.set_hover(None, cx);
            }
        }))
    }
}

// ── picking lines with the keyboard ────────────────────────────────────────

impl SidePane {
    /// The first line from `start` on, in one direction, a comment can be on.
    fn next_spot(&self, start: usize, direction: isize) -> Option<Spot> {
        let lines = &self.review.as_ref()?.lines;
        let is_spot = |&line: &usize| {
            number(&lines[line], own_side(&lines[line])).is_some()
                && !self.collapsed_files.contains(&lines[line].file_index)
        };
        let line = if direction > 0 {
            (start..lines.len()).find(is_spot)
        } else {
            (0..(start + 1).min(lines.len())).rev().find(is_spot)
        }?;
        Some(Spot {
            line,
            side: own_side(&lines[line]),
        })
    }

    fn begin_cursor(&mut self) {
        // Without the paths no line can be commented on yet.
        let waiting = matches!(self.comments.paths, Paths::Waiting(_));
        let Some(snapshot) = self.review.clone().filter(|_| !waiting) else {
            self.comments.cursor_wanted = true;
            return;
        };
        let lines = &snapshot.lines;
        let start = self
            .diff_cursor
            .filter(|&line| self.is_in_sight(self.drawn_at(line)))
            .unwrap_or_else(|| self.diff_list.logical_scroll_top().item_ix)
            .min(lines.len());
        let hunk = (start..lines.len())
            .find(|&ix| is_hunk_start(lines, ix))
            .or_else(|| (0..start).rev().find(|&ix| is_hunk_start(lines, ix)));
        let Some(hunk) = hunk else {
            return;
        };
        if self.collapsed_files.remove(&lines[hunk].file_index) {
            self.remeasure_diff_rows();
        }
        self.cursor_to(hunk);
    }

    /// Put the cursor on the first line from `start` on.
    fn cursor_to(&mut self, start: usize) {
        if let Some(spot) = self.next_spot(start, 1) {
            self.comments.cursor = Some(Picked {
                from: spot.line,
                to: spot.line,
                side: spot.side,
            });
            self.show_row(self.drawn_at(spot.line));
        }
    }

    /// ↑/↓ move the cursor; with Shift they extend it, in its file and side.
    fn move_line_cursor(&mut self, direction: isize, extend: bool, cx: &mut Context<Self>) {
        let (Some(cursor), Some(snapshot)) = (self.comments.cursor, self.review.clone()) else {
            return;
        };
        let lines = &snapshot.lines;
        let Some(next) = cursor.to.checked_add_signed(direction) else {
            return;
        };
        let moved = if extend {
            let file = lines[cursor.to].file_index;
            let fits = |line: &usize| number(&lines[*line], cursor.side).is_some();
            let in_file = |line: &usize| lines[*line].file_index == file;
            let to = if direction > 0 {
                (next..lines.len()).take_while(in_file).find(fits)
            } else {
                (0..=next).rev().take_while(in_file).find(fits)
            };
            to.map(|to| Picked { to, ..cursor })
        } else {
            self.next_spot(next, direction).map(|spot| Picked {
                from: spot.line,
                to: spot.line,
                side: spot.side,
            })
        };
        if let Some(cursor) = moved {
            self.comments.cursor = Some(cursor);
            self.bring_into_view(self.drawn_at(cursor.to), 0);
            cx.notify();
        }
    }

    /// `t` / Shift+`t`: the next or previous open thread, around the ends.
    fn move_thread(&mut self, direction: isize, cx: &mut Context<Self>) {
        let view = self.comments.view.clone();
        let mut open: Vec<(usize, usize)> = Vec::new();
        for (row, items) in &self.comments.rows {
            for item in items {
                if let Item::Thread(ix) = item {
                    if !view.threads[*ix].resolved {
                        open.push((*row, *ix));
                    }
                }
            }
        }
        if open.is_empty() {
            return;
        }
        open.sort_unstable();
        let last = self.comments.stepped.take();
        let at = open
            .iter()
            .position(|(_, ix)| Some(&view.threads[*ix].id) == last.as_ref());
        let next = match at {
            Some(at) => (at as isize + direction).rem_euclid(open.len() as isize) as usize,
            None => {
                let top = self.diff_list.logical_scroll_top().item_ix;
                let below = open.partition_point(|(row, _)| *row < top);
                if direction > 0 {
                    below % open.len()
                } else {
                    (below + open.len() - 1) % open.len()
                }
            }
        };
        let id = view.threads[open[next].1].id.clone();
        self.reveal_thread(&id, cx);
        self.comments.stepped = Some(id);
    }

    /// Escape: leave the lines, then do what Escape does elsewhere in the pane.
    fn leave_lines(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.comments.cursor_wanted = false;
        if self.comments.cursor.take().is_none() {
            cx.propagate();
            return;
        }
        if self.tree_shown() {
            window.focus(&self.tree_focus, cx);
        }
        cx.notify();
    }

    /// The keys the tree and the line cursor share.
    pub(super) fn review_keys<E: InteractiveElement>(&self, el: E, cx: &mut Context<Self>) -> E {
        el.on_action(cx.listener(|this, _: &crate::ReviewFileNext, window, cx| {
            this.review_move_file(1, cx);
            this.bring_cursor(window);
        }))
        .on_action(cx.listener(|this, _: &crate::ReviewFilePrev, window, cx| {
            this.review_move_file(-1, cx);
            this.bring_cursor(window);
        }))
        .on_action(cx.listener(|this, _: &crate::ReviewHunkNext, window, cx| {
            this.move_hunk_from_cursor(1, window, cx);
        }))
        .on_action(cx.listener(|this, _: &crate::ReviewHunkPrev, window, cx| {
            this.move_hunk_from_cursor(-1, window, cx);
        }))
        .on_action(
            cx.listener(|this, _: &crate::ReviewExpandAll, _, cx| this.review_expand_all(cx)),
        )
        .on_action(
            cx.listener(|this, _: &crate::ReviewCollapseAll, _, cx| this.review_collapse_all(cx)),
        )
        .on_action(cx.listener(|this, _: &crate::ReviewComment, window, cx| {
            this.start_line_cursor(window, cx)
        }))
        .on_action(cx.listener(|this, _: &crate::ReviewThreadNext, _, cx| this.move_thread(1, cx)))
        .on_action(cx.listener(|this, _: &crate::ReviewThreadPrev, _, cx| this.move_thread(-1, cx)))
    }

    /// The cursor, while the keyboard is on it.
    fn live_cursor(&self, window: &Window) -> Option<Picked> {
        let focused = self.comments.focus.is_focused(window);
        self.comments.cursor.filter(|_| focused)
    }

    fn move_hunk_from_cursor(&mut self, direction: isize, window: &Window, cx: &mut Context<Self>) {
        if let Some(cursor) = self.live_cursor(window) {
            self.diff_cursor = Some(cursor.to);
        }
        self.review_move_hunk(direction, cx);
        self.bring_cursor(window);
    }

    /// The diff jumped to a file or a hunk: the cursor, if there is one, goes
    /// along.
    fn bring_cursor(&mut self, window: &Window) {
        if self.live_cursor(window).is_none() {
            return;
        }
        let Some(snapshot) = &self.review else {
            return;
        };
        let file = self.selected_file.and_then(|ix| snapshot.files.get(ix));
        if let Some(start) = self.diff_cursor.or(file.and_then(|file| file.diff_line)) {
            self.cursor_to(start);
        }
    }

    /// Where the line cursor's keys arrive. It lies beside the diff, not around
    /// it: a comment field inside this context would lose its letters to the
    /// pane's single-key shortcuts.
    pub(super) fn line_keys(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.embedded {
            return None;
        }
        let cursor = self.live_cursor(window);
        let keys =
            div()
                .id("review-lines")
                .absolute()
                .size_0()
                .track_focus(&self.comments.focus)
                .key_context("ReviewDiffTree")
                .on_action(cx.listener(|this, _: &crate::ReviewTreeNext, _, cx| {
                    this.move_line_cursor(1, false, cx)
                }))
                .on_action(cx.listener(|this, _: &crate::ReviewTreePrev, _, cx| {
                    this.move_line_cursor(-1, false, cx)
                }))
                .on_action(cx.listener(|this, _: &crate::ReviewExtendNext, _, cx| {
                    this.move_line_cursor(1, true, cx)
                }))
                .on_action(cx.listener(|this, _: &crate::ReviewExtendPrev, _, cx| {
                    this.move_line_cursor(-1, true, cx)
                }))
                .on_action(
                    cx.listener(|this, _: &crate::ReviewTreeToggle, window, cx| {
                        if let Some(cursor) = this.comments.cursor {
                            this.comment_on(cursor, window, cx);
                        }
                    }),
                )
                .on_action(cx.listener(|this, _: &crate::ReviewClose, window, cx| {
                    this.leave_lines(window, cx)
                }));
        Some(
            div()
                .absolute()
                .size_0()
                .child(self.review_keys(keys, cx))
                .child(announcer(
                    "review-line-status",
                    cursor
                        .map(|cursor| self.cursor_text(cursor))
                        .unwrap_or_default(),
                ))
                .into_any_element(),
        )
    }

    /// What a screen reader says for the cursor: the lines and the last text.
    fn cursor_text(&self, cursor: Picked) -> String {
        let Some(lines) = self.review.as_ref().map(|review| &review.lines) else {
            return String::new();
        };
        let at = |line: usize| number(&lines[line], cursor.side).unwrap_or_default();
        let (from, to) = (at(cursor.from), at(cursor.to));
        // Only the numbers: this runs on every frame.
        let anchor = Anchor {
            path: String::new(),
            side: cursor.side,
            start: from.min(to),
            end: from.max(to),
            quote: Vec::new(),
        };
        format!(
            "{} {}",
            lines_name(&anchor),
            lines[cursor.to].content.trim()
        )
    }
}

// ── keeping rows in sight ──────────────────────────────────────────────────

impl SidePane {
    fn is_in_sight(&self, row: usize) -> bool {
        let view = self.diff_list.viewport_bounds();
        self.diff_list.bounds_for_item(row).is_some_and(|bounds| {
            bounds.top() >= view.top() + px(REVIEW_FILE_HEADER_HEIGHT)
                && bounds.bottom() <= view.bottom()
        })
    }

    /// Jump to a row that is out of sight, opening its file if it is folded.
    fn show_row(&mut self, row: usize) {
        let Some(line) = self
            .review
            .as_ref()
            .and_then(|review| review.lines.get(row))
        else {
            return;
        };
        let file = line.file_index;
        self.selected_file = Some(file);
        if self.collapsed_files.remove(&file) {
            self.remeasure_diff_rows();
        }
        self.comments.follow = Some((row, 0));
    }

    /// Drawn right after the diff while a row waits to be followed: only then
    /// is it known how tall the row is, and whether it is in view already.
    pub(super) fn follow_after_draw(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        self.comments.follow?;
        let pane = cx.weak_entity();
        Some(
            gpui::canvas(
                move |_, _, cx| {
                    // A notify is dropped while the window draws.
                    cx.defer(move |cx| {
                        let _ = pane.update(cx, |pane, cx| {
                            if let Some((row, jumps)) = pane.comments.follow.take() {
                                pane.bring_into_view(row, jumps);
                                cx.notify();
                            }
                        });
                    })
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_0(),
        )
    }

    /// Scroll by the least that shows a whole row, or a row taller than the
    /// pane from its line on. One that is far off is jumped to, with a few rows
    /// above it, and settled after the next draw. What is under those rows can
    /// fill the pane; the second jump goes to the row itself.
    fn bring_into_view(&mut self, row: usize, jumps: u8) {
        let view = self.diff_list.viewport_bounds();
        let top = view.top() + px(REVIEW_FILE_HEADER_HEIGHT);
        // Rows are measured a little past the pane, and further on only where
        // the reader has been: positions there are not to be trusted.
        let bounds = self.diff_list.bounds_for_item(row);
        match bounds.filter(|bounds| bounds.top() <= view.bottom() + view.size.height * 0.25) {
            Some(bounds) if bounds.top() < top => {
                self.diff_list.scroll_by(bounds.top() - top);
            }
            Some(bounds) => {
                let past = bounds.bottom() - view.bottom();
                self.diff_list
                    .scroll_by(past.min(bounds.top() - top).max(px(0.)));
            }
            None if jumps < 2 => {
                let above = if jumps == 0 { ROWS_ABOVE } else { 0 };
                self.diff_list.scroll_to(ListOffset {
                    item_ix: row.saturating_sub(above),
                    offset_in_item: px(0.),
                });
                self.comments.follow = Some((row, jumps + 1));
            }
            None => {}
        }
    }
}

// ── drawing ────────────────────────────────────────────────────────────────

impl SidePane {
    /// Whether, and how, a line is marked on one side.
    fn mark(&self, index: usize, side: Side, keyboard: bool) -> Option<Mark> {
        let comments = &self.comments;
        let lines = &self.review.as_ref()?.lines;
        let line = &lines[index];
        let covers = |picked: Picked| {
            let (low, high) = (picked.from.min(picked.to), picked.from.max(picked.to));
            picked.side == side
                && (low..=high).contains(&index)
                && line.file_index == lines[picked.from].file_index
                && (number(line, side).is_some() || matches!(line.kind, LineKind::Gap(_)))
        };
        let cursor = comments.cursor.filter(|_| keyboard);
        if cursor.is_some_and(|cursor| cursor.to == index && cursor.side == side) {
            return Some(Mark::Cursor);
        }
        let in_field = comments
            .field
            .as_ref()
            .and_then(|field| field.spot)
            .is_some_and(|spot| {
                spot.file == line.file_index
                    && spot.side == side
                    && number(line, side).is_some_and(|n| (spot.start..=spot.end).contains(&n))
            });
        (in_field || cursor.is_some_and(covers) || comments.drag.is_some_and(covers))
            .then_some(Mark::Picked)
    }

    /// Add to a list row what commenting shows on it: marks and the + button
    /// over the line, drafts and the field under it. A row with none of that
    /// comes back as it is.
    pub(super) fn with_comments(
        &self,
        row: usize,
        element: AnyElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let comments = &self.comments;
        let under = comments.rows.get(&row);
        // Nearly every row, on nearly every frame.
        let marked = comments.hover.is_some()
            || comments.drag.is_some()
            || comments.cursor.is_some()
            || comments.field.is_some();
        if self.embedded || !(marked || under.is_some()) {
            return element;
        }
        let Some(snapshot) = &self.review else {
            return element;
        };
        let Some(line) = snapshot.lines.get(row) else {
            return element;
        };
        if self.split && self.split_pairing.secondary.get(row) == Some(&true) {
            // Its pair's row draws it, and what is under it.
            return element;
        }
        let theme = *theme::get(cx);
        let folded = self.collapsed_files.contains(&line.file_index);
        let mut over = Vec::new();
        if !folded {
            let keyboard = self.comments.focus.is_focused(window);
            for side in [Side::Old, Side::New] {
                let line = if self.split {
                    self.half(row, side)
                } else {
                    Some(row)
                };
                let Some(line) = line else {
                    continue;
                };
                if let Some(mark) = self.mark(line, side, keyboard) {
                    over.push(self.mark_overlay(mark, side, &theme));
                }
                let hover = self.comments.hover.filter(|_| self.comments.drag.is_none());
                if hover == Some(Spot { line, side }) {
                    over.push(self.add_button(Spot { line, side }, theme, cx));
                }
            }
        }
        let mut cards = Vec::new();
        for item in under.into_iter().flatten() {
            match item {
                // The field stays in sight when its file is folded.
                Item::Field => cards.extend(self.field_card(theme, cx)),
                Item::Draft(ix) if !folded => cards.push(self.draft_card(*ix, theme, cx)),
                Item::Draft(_) | Item::Thread(_) => {}
            }
        }
        if over.is_empty() && cards.is_empty() {
            return element;
        }
        let has_cards = !cards.is_empty();
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .w_full()
                    .min_w_0()
                    .child(element)
                    .children(over),
            )
            .children(has_cards.then(|| {
                self.pinned_row(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(DynamicSpacing::Base12.px(&theme))
                        .py(DynamicSpacing::Base08.px(&theme))
                        .flex()
                        .flex_col()
                        .gap(DynamicSpacing::Base08.px(&theme))
                        .children(cards)
                        .into_any_element(),
                )
            }))
            .into_any_element()
    }

    /// The part of a row that `side` is drawn in, laid over it.
    fn side_overlay(&self, side: Side) -> gpui::Div {
        let area = div().absolute().top_0().bottom_0();
        match (self.split, side) {
            (false, _) => area.left_0().w_full(),
            (true, Side::Old) => area.left_0().w(gpui::relative(0.5)),
            (true, Side::New) => area.left(gpui::relative(0.5)).w(gpui::relative(0.5)),
        }
    }

    fn mark_overlay(&self, mark: Mark, side: Side, theme: &Theme) -> AnyElement {
        let area = self.side_overlay(side).bg(theme.overlay);
        match mark {
            Mark::Picked => area.border_l_2().border_color(theme.accent),
            Mark::Cursor => area
                .debug_selector(|| "review-line-cursor".to_string())
                .border_2()
                .border_color(theme.focus_ring),
        }
        .into_any_element()
    }

    /// The + on the seam between the line's number and its code, over neither.
    fn add_button(&self, spot: Spot, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let lines = self.review.as_ref().map(|review| &review.lines);
        let number = lines.and_then(|lines| number(&lines[spot.line], spot.side));
        let name = tr!(
            "sidepane.comment_on_line",
            line = number.unwrap_or_default()
        );
        let size = ButtonSize::Compact.height(&theme);
        let button = IconButton::new("review-comment-add", "icons/plus.svg")
            .size(ButtonSize::Compact)
            .ink(theme.text_primary)
            .tip(name)
            .on_mouse_down(
                &theme,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    // The press is the button's: it moves no focus and starts
                    // nothing else in the row.
                    window.prevent_default();
                    cx.stop_propagation();
                    this.comments.drag = Some(Picked {
                        from: spot.line,
                        to: spot.line,
                        side: spot.side,
                    });
                    cx.notify();
                }),
            )
            .debug_selector(|| "review-comment-add".to_string());
        self.side_overlay(spot.side)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(diff_gutter_width()) - size * 0.5)
                    .size(size)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(Radius::Compact.px(&theme))
                    .bg(theme.surface_elevated)
                    .child(button),
            )
            .into_any_element()
    }

    /// The face the field and the cards share.
    fn card(id: impl Into<gpui::ElementId>, theme: &Theme) -> gpui::Stateful<gpui::Div> {
        div()
            .id(id)
            .w_full()
            .min_w_0()
            .rounded(Radius::Large.px(theme))
            .border_1()
            .border_color(theme.hairline())
            .bg(theme.page_fill(theme.surface_elevated))
            .text_size(TextSize::Small.px(theme))
    }

    /// What a card is about: its lines, or that it is a reply.
    fn place_name(kind: &DraftKind) -> String {
        match kind {
            DraftKind::Comment(anchor) => lines_name(anchor),
            DraftKind::Reply { .. } => tr!("transcript.review_reply"),
        }
    }

    fn draft_card(&self, ix: usize, theme: Theme, cx: &mut Context<Self>) -> AnyElement {
        let draft = &self.comments.view.drafts[ix];
        let place = Self::place_name(&draft.kind);
        let (edit, remove) = (draft.id.clone(), draft.id.clone());
        let (open_id, remove_id) = (
            format!("review-draft-open-{}", draft.id),
            format!("review-draft-drop-{}", draft.id),
        );
        // One row per line: GPUI has no pre-wrap.
        let body = draft.body.lines().map(|line| {
            let line = if line.is_empty() { " " } else { line };
            div()
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .child(line.to_string())
        });
        let open = div()
            .id(gpui::ElementId::Name(open_id.clone().into()))
            .debug_selector(move || open_id.clone())
            .role(Role::Button)
            .aria_label(tr!("sidepane.comment_edit", lines = place.clone()))
            .tab_index(0)
            .focus_ring_reserved(&theme)
            .flex_1()
            .min_w_0()
            .px(DynamicSpacing::Base12.px(&theme))
            .py(DynamicSpacing::Base08.px(&theme))
            .rounded(Radius::Large.px(&theme))
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base04.px(&theme))
            .cursor_pointer()
            .lift(&theme, Lift::glass(&theme))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.edit_draft(&edit, window, cx);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .text_color(theme.text_muted)
                    .child(Badge::new(tr!("sidepane.comment_draft"), Tone::Neutral).render(&theme))
                    .child(place),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_color(theme.text_primary)
                    .children(body),
            );
        Self::card(
            gpui::ElementId::Name(format!("review-draft-card-{}", draft.id).into()),
            &theme,
        )
        .flex()
        .items_start()
        .child(open)
        .child(
            div()
                .flex_none()
                .p(DynamicSpacing::Base06.px(&theme))
                .child(
                    IconButton::new(
                        gpui::ElementId::Name(remove_id.clone().into()),
                        "icons/x.svg",
                    )
                    .size(ButtonSize::Compact)
                    .ink(theme.text_muted)
                    .tip(tr!("composer.review_draft_remove"))
                    .on_click(
                        &theme,
                        cx.listener(move |_, _: &ClickEvent, _, cx| {
                            cx.emit(ReviewCommentEvent::Remove(remove.clone()));
                        }),
                    )
                    .tab_index(0)
                    .debug_selector(move || remove_id.clone()),
                ),
        )
        .into_any_element()
    }

    fn field_card(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let field = self.comments.field.as_ref()?;
        let loose = field.spot.is_none();
        let place = match &field.kind {
            // Away from its line it names the file too.
            DraftKind::Comment(anchor) if loose => {
                format!("{}{}", anchor.path, lines_suffix(anchor))
            }
            kind => Self::place_name(kind),
        };
        let warned = field.warned == Some(field.input.read(cx).revision());
        // While a diff loads nobody knows yet whether the lines are gone.
        let outdated = loose
            && self.review.is_some()
            && !self.review_loading
            && !matches!(self.comments.paths, Paths::Waiting(_));
        let warning = warned.then(|| {
            let text = tr!("sidepane.comment_discard_warning");
            div()
                .id("review-comment-warning")
                .debug_selector(|| "review-comment-warning".to_string())
                .role(Role::Alert)
                .aria_label(text.clone())
                .min_w_0()
                .text_color(theme.warning)
                .child(text)
        });
        let save = if field.saved.is_some() {
            tr!("common.save")
        } else {
            tr!("sidepane.comment_add")
        };
        Some(
            Self::card("review-comment-field", &theme)
                .debug_selector(|| "review-comment-field".to_string())
                .role(Role::Group)
                .aria_label(place.clone())
                .on_action(
                    cx.listener(|this, _: &crate::ReviewCommentSave, window, cx| {
                        this.save_field(window, cx)
                    }),
                )
                .on_action(
                    cx.listener(|this, _: &crate::ReviewCommentCancel, window, cx| {
                        this.cancel_field(window, cx)
                    }),
                )
                .p(DynamicSpacing::Base08.px(&theme))
                .flex()
                .flex_col()
                .gap(DynamicSpacing::Base08.px(&theme))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(DynamicSpacing::Base08.px(&theme))
                        .text_color(theme.text_muted)
                        .children(outdated.then(|| {
                            Badge::new(tr!("sidepane.comment_outdated"), Tone::Warning)
                                .render(&theme)
                        }))
                        .child(div().min_w_0().truncate().child(place)),
                )
                .child(
                    TextField::new(field.input.clone())
                        .multiline(theme.ui_px(64.))
                        .render(&theme),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(DynamicSpacing::Base08.px(&theme))
                        .children(warning)
                        .child(div().flex_1())
                        .child(
                            Button::new("review-comment-cancel", ButtonVariant::Ghost)
                                .label(tr!("sidebar.cancel"))
                                .size(ButtonSize::Medium)
                                .on_click(
                                    &theme,
                                    cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.cancel_field(window, cx)
                                    }),
                                ),
                        )
                        .child(
                            Button::new("review-comment-save", ButtonVariant::Secondary)
                                .label(save.clone())
                                .size(ButtonSize::Medium)
                                .tip(format!(
                                    "{save} ({})",
                                    crate::platform::shortcuts::label("secondary-enter")
                                ))
                                .on_click(
                                    &theme,
                                    cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.save_field(window, cx)
                                    }),
                                )
                                .debug_selector(|| "review-comment-save".to_string()),
                        ),
                )
                .into_any_element(),
        )
    }

    /// The field above the diff, when its lines are not in it.
    pub(super) fn loose_field(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let field = self.comments.field.as_ref()?;
        if self.embedded || field.spot.is_some() {
            return None;
        }
        let card = self.field_card(theme, cx)?;
        Some(
            div()
                .flex_none()
                .w_full()
                .px(DynamicSpacing::Base12.px(&theme))
                .py(DynamicSpacing::Base08.px(&theme))
                .border_b_1()
                .border_color(theme.hairline())
                .child(card)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
impl SidePane {
    /// Show a small diff and write `text` in a comment on its one added line.
    pub(crate) fn write_test_comment(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open = true;
        self.review_stale = false;
        let patch = "diff --git a/src/lib.rs b/src/lib.rs\n--- a/src/lib.rs\n\
                     +++ b/src/lib.rs\n@@ -1 +1,2 @@\n one\n+two\n";
        let snapshot = review::parse_collected(self.source, "1\t0\tsrc/lib.rs\n", patch, true);
        self.use_listed_paths();
        self.show_snapshot(snapshot, cx);
        let lines = &self.review.as_ref().unwrap().lines;
        let line = lines.iter().position(|line| line.content == "two").unwrap();
        let picked = Picked {
            from: line,
            to: line,
            side: Side::New,
        };
        self.comment_on(picked, window, cx);
        let field = self.comments.field.as_ref().expect("the field opened");
        field
            .input
            .clone()
            .update(cx, |input, cx| input.set_text(text, cx));
    }

    pub(crate) fn has_open_field(&self) -> bool {
        self.comments.field.is_some()
    }
}
