//! Commenting on the diff: the gutter's + button and its drag, the keyboard's
//! line cursor, the comment field, and where threads and drafts stand: under
//! their line, under their file's header once the line is gone, or above the
//! diff when it does not show them.
//!
//! The app owns the threads and drafts. It hands them over as [`ReviewThreads`]
//! and hears back through [`ReviewCommentEvent`]; the pane keeps only what is
//! under way: the open field, the lines being picked and the line cursor. The
//! Git page's embedded pane has none of this.

mod draw;
mod threads;

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{Bounds, FocusHandle, Focusable, MouseButton, MouseMoveEvent, MouseUpEvent, Point};

use super::*;
use crate::app::review_comments_ui::{draft_refusal, DraftKind, ReviewDraft};
use crate::diff_view::REVIEW_FILE_HEADER_HEIGHT;
use crate::review_comments::place::{anchor_for, place, AnchorError};
use crate::review_comments::{new_thread_id, Anchor, Side, Thread, MAX_DRAFTS, MAX_LINES};
use crate::transcript_view::ExpandedBlocks;
use crate::ui::a11y::announcer;

/// Text rows the field grows to before it scrolls.
const FIELD_MAX_LINES: usize = 12;
/// Rows kept above a line the diff jumps to, clear of the sticky file header.
const ROWS_ABOVE: usize = 3;

/// The open session's threads and drafts, as the pane draws them.
#[derive(Clone, Default, PartialEq)]
pub(crate) struct ReviewThreads {
    pub threads: Vec<Thread>,
    pub drafts: Vec<ReviewDraft>,
    /// Why a person's Resolve and Reopen cannot reach pi, if they cannot.
    pub state_off: Option<StateOff>,
    /// Threads pi has yet to store, whose state cannot be set until then.
    pub unstored: HashSet<String>,
    /// [`ReviewLog::session`]: with another number, what the reader opened is
    /// forgotten.
    ///
    /// [`ReviewLog::session`]: crate::review_comments::log::ReviewLog::session
    pub session: u64,
}

/// Why no thread can be resolved or reopened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StateOff {
    /// pi is not running, or its host is out of reach.
    NotRunning,
    /// The review extension did not load.
    Unsupported,
}

/// What the person asked for in the pane.
pub(crate) enum ReviewCommentEvent {
    Save(ReviewDraft),
    Remove(String),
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
    /// The draft the last field was saved as, until the app hands it back.
    saved_field: Option<String>,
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
    /// What to bring into view after the next draw.
    follow: Option<Follow>,
    /// Where the card [`Follow`] names was drawn.
    card_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The thread or draft the reader was brought to last, which is marked.
    /// `t` goes on from it.
    pub(super) current: Option<String>,
    /// Holds the keyboard for the card of `current`, when it got there from
    /// inside the threads.
    pub(super) card_focus: FocusHandle,
    /// Said to screen readers when `current` changes, until the line cursor
    /// moves.
    spoken: String,
    /// Open threads in the session.
    pub(super) open_threads: usize,
    /// Resolved threads shown in full.
    unfolded: HashSet<String>,
    /// Threads whose original code is shown whole.
    whole_code: HashSet<String>,
    /// What is open in each comment: a diagram's source. By thread and the
    /// comment's place in it.
    expanded: RefCell<HashMap<(String, usize), ExpandedBlocks>>,
    away: Away,
    /// How wide the diff is, as of the last draw.
    width: Cell<Pixels>,
    /// The row at the top of the diff is about to change its height.
    regrow: Cell<Option<Regrow>>,
    /// Rows laid out to settle the top row.
    #[cfg(test)]
    pub(super) measured: Cell<usize>,
    /// How tall what stands above the diff is, `None` for a new diff.
    above: Rc<Cell<Option<Pixels>>>,
    paths: Paths,
    /// The workspace's folder below its repository root (`None` while it is
    /// being read), and the workspace it is for.
    pub(super) prefix: Option<(PathBuf, Option<String>)>,
}

/// The **Not in this view** section: what the diff has no place for.
struct Away {
    items: Vec<(Item, String)>,
    open: bool,
    /// The ids of the entries that are opened.
    shown: HashSet<String>,
    list: ListState,
    /// The height of all entries together, once they were drawn.
    height: Option<Pixels>,
    /// The entry of the thread the open field answers in.
    field_at: Option<usize>,
    /// The entry the arrow keys are at. Its row is the list's one tab stop.
    cursor: Cell<usize>,
    /// The keyboard is on that row, or on the section's own.
    focus: FocusHandle,
    header_focus: FocusHandle,
    /// Around all of the cursor's entry: while the keyboard is in it, the list
    /// draws it even out of sight.
    holder: FocusHandle,
    /// An entry whose end is to be brought into view.
    follow: Option<usize>,
}

/// The partly hidden row at the top of the diff, before it is measured again.
#[derive(Clone, Copy)]
struct Regrow {
    row: usize,
    /// How much of it was scrolled off, and how much was left.
    hidden: Pixels,
    left: Pixels,
    /// When what stands below it, not its own text, is to stay where it is.
    keep_below: KeepBelow,
}

#[derive(Clone, Copy, PartialEq)]
enum KeepBelow {
    /// The reader sees mostly that.
    Always,
    /// The reader is in the row, whose text stays while there is more of it.
    /// When some goes, as in a fold, what is below is what can be kept.
    IfShorter,
    /// The reader's own comment field came or went, at the end of the text they
    /// are in. That stays unless none of it is left.
    IfGone,
    /// The reader changed the row, or sees nothing below it.
    Never,
}

/// Who changed what stands under a row.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Change {
    /// The reader folded or opened something in it.
    Reader,
    /// The reader's comment field opened or closed, or became a draft.
    Field,
    /// The diff, the session or the agent.
    Other,
}

/// A list row to bring into view.
struct Follow {
    row: usize,
    /// How often the diff has jumped towards it.
    jumps: u8,
    /// The card in it that matters, when the row is taller than the pane.
    card: Option<String>,
}

impl Regrow {
    /// Scroll to where the reader's text is in place again. `height_of`
    /// measures a row.
    fn settle(self, list: &ListState, mut height_of: impl FnMut(usize) -> Pixels) {
        let top = list.logical_scroll_top();
        if top.item_ix != self.row {
            // The list was sent elsewhere meanwhile.
            return;
        }
        let height = height_of(self.row);
        // What stands above the diff may have moved it already.
        let moved = top.offset_in_item - self.hidden;
        let shorter = height < self.hidden + self.left;
        let keep_below = match self.keep_below {
            KeepBelow::Always => true,
            KeepBelow::IfShorter => shorter,
            KeepBelow::IfGone => height <= self.hidden,
            KeepBelow::Never => false,
        };
        let mut offset_in_item = if keep_below {
            height - self.left + moved
        } else if top.offset_in_item < height {
            top.offset_in_item
        } else {
            px(0.)
        };
        // Shorter now than what was left of it, rows above it come in. The list
        // need not have measured those yet.
        let mut item_ix = self.row;
        while offset_in_item < px(0.) && item_ix > 0 {
            item_ix -= 1;
            offset_in_item += height_of(item_ix);
        }
        list.scroll_to(ListOffset {
            item_ix,
            offset_in_item: offset_in_item.max(px(0.)),
        });
    }
}

impl Follow {
    fn new(row: usize, card: Option<String>) -> Self {
        Self {
            row,
            jumps: 0,
            card,
        }
    }
}

/// Something shown under a line. The numbers index [`ReviewThreads`].
#[derive(Clone, Copy, Debug, PartialEq)]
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
    /// Its lines are known to have changed.
    outdated: bool,
    return_focus: Option<FocusHandle>,
}

/// `start..=end` is empty for a reply under a file's header: its lines are gone.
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

/// The thread a thread's or a draft's id is about. A comment's draft has the id
/// its thread will have.
fn thread_of(id: &str) -> &str {
    id.strip_prefix("reply-").unwrap_or(id)
}

impl Comments {
    pub(super) fn new(cx: &mut Context<SidePane>) -> Self {
        Self {
            view: Rc::default(),
            rows: HashMap::new(),
            field: None,
            saved_field: None,
            hover: None,
            drag: None,
            cursor: None,
            cursor_wanted: false,
            // Not a tab stop: without a cursor there is nothing to see here.
            focus: cx.focus_handle(),
            reveal: None,
            follow: None,
            card_bounds: Rc::default(),
            current: None,
            card_focus: cx.focus_handle(),
            spoken: String::new(),
            open_threads: 0,
            unfolded: HashSet::new(),
            whole_code: HashSet::new(),
            expanded: RefCell::default(),
            away: Away {
                items: Vec::new(),
                open: false,
                shown: HashSet::new(),
                // More than the section is ever tall, so that short content is
                // measured whole.
                list: ListState::new(0, ListAlignment::Top, px(1_000.)),
                height: None,
                field_at: None,
                cursor: Cell::new(0),
                focus: cx.focus_handle().tab_stop(true),
                header_focus: cx.focus_handle().tab_stop(true),
                holder: cx.focus_handle(),
                follow: None,
            },
            width: Cell::new(px(0.)),
            regrow: Cell::new(None),
            #[cfg(test)]
            measured: Cell::new(0),
            above: Rc::default(),
            paths: Paths::Listed,
            prefix: None,
        }
    }

    /// The lines a comment, or a reply through its thread, is about.
    fn anchor_of<'a>(&'a self, kind: &'a DraftKind) -> Option<&'a Anchor> {
        match kind {
            DraftKind::Comment(anchor) => Some(anchor),
            DraftKind::Reply { thread } => self.thread(thread).map(|thread| &thread.anchor),
        }
    }

    fn thread(&self, id: &str) -> Option<&Thread> {
        self.view.threads.iter().find(|thread| thread.id == id)
    }

    /// The thread the open field answers in.
    fn replying_to(&self) -> Option<&str> {
        match &self.field.as_ref()?.kind {
            DraftKind::Reply { thread } => Some(thread),
            DraftKind::Comment(_) => None,
        }
    }

    /// The open field stands in its thread under **Not in this view**.
    fn field_is_away(&self) -> bool {
        let entry = self.away.field_at.and_then(|at| self.away.items.get(at));
        entry.is_some_and(|(_, id)| self.away.open && self.away.shown.contains(id))
    }

    /// The entry of a thread or draft under **Not in this view**.
    fn away_at(&self, id: &str) -> Option<usize> {
        self.away.items.iter().position(|(_, held)| held == id)
    }

    /// Everything to place, with the lines it is about. An open draft is its
    /// field, and a reply stands in its thread. One whose thread is gone (after
    /// a rewind) has no lines.
    fn anchored(&self) -> impl Iterator<Item = (Item, &str, Option<&Anchor>)> {
        let field = self.field.as_ref();
        let threads = self.view.threads.iter().enumerate();
        let drafts = self.view.drafts.iter().enumerate();
        let ids: HashSet<&str> = threads.clone().map(|(_, thread)| &*thread.id).collect();
        threads
            .map(|(ix, thread)| (Item::Thread(ix), &*thread.id, Some(&thread.anchor)))
            .chain(
                drafts
                    .filter(move |(_, draft)| field.is_none_or(|field| field.id != draft.id))
                    .filter_map(move |(ix, draft)| match &draft.kind {
                        DraftKind::Comment(anchor) => {
                            Some((Item::Draft(ix), &*draft.id, Some(anchor)))
                        }
                        DraftKind::Reply { thread } => (!ids.contains(&**thread)).then_some((
                            Item::Draft(ix),
                            &*draft.id,
                            None,
                        )),
                    }),
            )
            .chain(field.map(|field| (Item::Field, &*field.id, self.anchor_of(&field.kind))))
    }

    /// The diff is gone, and every line index with it.
    pub(super) fn forget_lines(&mut self) {
        self.rows.clear();
        self.hover = None;
        self.drag = None;
        self.cursor = None;
        self.follow = None;
        self.current = None;
        self.away.items.clear();
        self.away.field_at = None;
        self.away.list.reset(0);
        self.regrow.set(None);
        self.above.set(None);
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
        if self.comments.view.session != view.session {
            let comments = &mut self.comments;
            comments.current = None;
            comments.spoken.clear();
            comments.unfolded.clear();
            comments.whole_code.clear();
            comments.expanded.get_mut().clear();
            comments.away.open = false;
            comments.away.shown.clear();
        }
        // A thread folds when it is resolved, however it was opened before.
        let before = &self.comments.view.threads;
        let was_open: HashSet<&str> = before
            .iter()
            .filter(|thread| !thread.resolved)
            .map(|thread| &*thread.id)
            .collect();
        for thread in view.threads.iter().filter(|thread| thread.resolved) {
            if was_open.contains(&*thread.id) {
                self.comments.unfolded.remove(&thread.id);
            }
        }
        // Saving a reply is one act, though the draft comes back from the app.
        let saved = self.comments.saved_field.take();
        let before = &self.comments.view;
        let others = |view: &ReviewThreads| -> Vec<ReviewDraft> {
            let drafts = view.drafts.iter();
            let others = drafts.filter(|draft| Some(&draft.id) != saved.as_ref());
            others.cloned().collect()
        };
        let own = saved.is_some()
            && before.session == view.session
            && before.threads == view.threads
            && others(before) == others(&view);
        let change = if own { Change::Field } else { Change::Other };
        self.comments.view = view;
        let open = |thread: &&Thread| !thread.resolved;
        self.comments.open_threads = self.comments.view.threads.iter().filter(open).count();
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
        self.place_comments_after(change);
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

    /// The saved draft that is open and that the person has emptied. Unless they
    /// press Escape, it counts as removed.
    pub(crate) fn emptied_draft(&self, cx: &gpui::App) -> Option<&str> {
        let field = self.comments.field.as_ref()?;
        let empty = field.input.read(cx).text().trim().is_empty();
        (field.saved.is_some() && empty).then_some(&*field.id)
    }

    /// Close the field and hand over what it held, if that is worth keeping.
    pub(crate) fn take_open_draft(&mut self, cx: &mut Context<Self>) -> Option<ReviewDraft> {
        let draft = self.open_draft(cx);
        self.close_field(cx);
        draft
    }

    /// Bring a thread or a draft into view, opening the pane if it is closed.
    /// What the diff does not show is opened under **Not in this view**. False
    /// when it is in neither, or when that is not known yet.
    pub(crate) fn reveal_thread(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if !self.open {
            self.show_review(cx);
        }
        // The diff under way replaces this one, and starts at its top.
        let loading = self.review_loading || self.diff_is_awaited();
        self.comments.reveal = loading.then(|| id.to_string());
        let loose = |field: &Field| field.id == id && field.spot.is_none();
        if self.comments.field.as_ref().is_some_and(loose) && !self.comments.field_is_away() {
            // It stands above the diff.
            return true;
        }
        let thread = thread_of(id);
        let resolved = self
            .comments
            .thread(thread)
            .is_some_and(|open| open.resolved);
        if let Some(row) = self.row_of(id) {
            if resolved && self.comments.unfolded.insert(thread.to_string()) {
                self.remeasure_rows([row], Change::Reader);
            }
            self.show_row(row, Some(thread.to_string()));
        } else if loading {
            return false;
        } else {
            // A reply whose thread is gone is there itself.
            let away = self.comments.away_at(thread);
            let Some(at) = away.or_else(|| self.comments.away_at(id)) else {
                return false;
            };
            self.show_away(at);
        }
        let before = self.comments.current.replace(thread.to_string());
        for id in before.iter().map(String::as_str).chain([thread]) {
            // The list has to know which row the keyboard may be in.
            if let Some(row) = self.row_of(id) {
                self.remeasure_rows([row], Change::Reader);
            }
        }
        self.comments.spoken = self.comments.words_for(thread);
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
    /// No diff is on show because one is still to come, or its paths are not
    /// known yet: what is not in it cannot be told.
    fn diff_is_awaited(&self) -> bool {
        matches!(self.comments.paths, Paths::Waiting(_))
            || (self.review.is_none() && self.review_error.is_none())
                && (self.review_loading || self.review_stale || self.checkpoint_awaited())
    }

    /// Work out where every thread, draft and the open field stand. Reads the
    /// whole diff, so only after the diff, the layout or what is placed changed.
    pub(super) fn place_comments(&mut self) {
        self.place_comments_after(Change::Other);
    }

    fn place_comments_after(&mut self, change: Change) {
        if self.embedded {
            return;
        }
        let mut rows: HashMap<usize, Vec<Item>> = HashMap::new();
        let mut away = Vec::new();
        let mut spot = None;
        let mut field_outdated = false;
        let awaited = self.diff_is_awaited();
        // An error is shown in the place of the diff.
        let snapshot = self.review.as_ref().filter(|_| self.review_error.is_none());
        let mut items = Vec::new();
        let mut anchors = Vec::new();
        for (item, id, anchor) in self.comments.anchored() {
            let listed = anchor
                .filter(|_| snapshot.is_some())
                .and_then(|anchor| Some((anchor, self.comments.paths.listed(&anchor.path)?)));
            let Some((anchor, path)) = listed else {
                if item != Item::Field && !awaited {
                    away.push((item, id.to_string()));
                }
                continue;
            };
            items.push((item, id));
            anchors.push(if path == anchor.path {
                Cow::Borrowed(anchor)
            } else {
                Cow::Owned(Anchor {
                    path,
                    ..anchor.clone()
                })
            });
        }
        if let Some(snapshot) = snapshot.filter(|_| !anchors.is_empty()) {
            let refs: Vec<&Anchor> = anchors.iter().map(Cow::as_ref).collect();
            let placed = place(snapshot, &refs);
            let mut found: Vec<(usize, usize)> = Vec::new();
            for (line, here) in placed.at {
                found.extend(here.into_iter().map(|ix| (ix, line)));
            }
            for (file, here) in placed.outdated {
                let header = snapshot.files[file].diff_line;
                field_outdated |= here.iter().any(|&ix| items[ix].0 == Item::Field);
                let reply = self.comments.replying_to().is_some();
                // A new comment that lost its lines stays above the diff.
                let here = here
                    .into_iter()
                    .filter(|&ix| reply || items[ix].0 != Item::Field);
                found.extend(here.filter_map(|ix| Some((ix, header?))));
            }
            // Threads oldest first, then drafts, then the field.
            found.sort_unstable();
            for (ix, line) in found {
                let row = self.drawn_at(line);
                let item = items[ix].0;
                rows.entry(row).or_default().push(item);
                if item == Item::Field {
                    let anchor = refs[ix];
                    let (start, end) = match number(&snapshot.lines[line], anchor.side) {
                        Some(end) => ((end + 1).saturating_sub(anchor.quote.len() as u32), end),
                        None if matches!(snapshot.lines[line].kind, LineKind::Gap(_)) => {
                            (anchor.start, anchor.end)
                        }
                        None => (1, 0),
                    };
                    spot = Some(FieldSpot {
                        row,
                        file: snapshot.lines[line].file_index,
                        side: anchor.side,
                        start,
                        end,
                    });
                }
            }
            let elsewhere = placed.elsewhere.into_iter().map(|ix| items[ix]);
            let elsewhere = elsewhere.filter(|(item, _)| *item != Item::Field);
            away.extend(elsewhere.map(|(item, id)| (item, id.to_string())));
            away.sort_by_key(|(item, _)| match item {
                Item::Thread(ix) => (0, *ix),
                Item::Draft(ix) => (1, *ix),
                Item::Field => (2, 0),
            });
        }
        let before = std::mem::replace(&mut self.comments.rows, rows);
        if let Some(field) = &mut self.comments.field {
            field.spot = spot;
            field.outdated = field_outdated;
        }
        self.comments.set_away(away);
        let mut changed: Vec<usize> = before.into_keys().collect();
        changed.extend(self.comments.rows.keys());
        self.remeasure_rows(changed, change);
    }

    /// Measure these list rows again, where the reader is. The rows of the field
    /// and of the current thread are also told to the list, which then keeps
    /// drawing them out of sight while they have the keyboard.
    pub(super) fn remeasure_rows(&self, rows: impl IntoIterator<Item = usize>, change: Change) {
        let comments = &self.comments;
        let field = comments.field.as_ref();
        let field_row = field.and_then(|field| field.spot).map(|spot| spot.row);
        let current_row = comments.current.as_ref().and_then(|id| self.row_of(id));
        let top = self.diff_list.logical_scroll_top();
        for row in rows {
            if row >= self.diff_list.item_count() {
                continue;
            }
            if row == top.item_ix && top.offset_in_item > px(0.) {
                self.note_top_row(top, change);
            }
            let focus = match field.filter(|_| field_row == Some(row)) {
                Some(field) => Some(field.focus.clone()),
                None => (current_row == Some(row)).then(|| comments.card_focus.clone()),
            };
            self.diff_list.splice_focusable(row..row + 1, [focus]);
        }
        self.diff_list.scroll_to(top);
    }

    /// Remember what the reader sees of the top row, unless its height is gone
    /// already.
    fn note_top_row(&self, top: ListOffset, change: Change) {
        let view = self.diff_list.viewport_bounds();
        if let Some(bounds) = self.diff_list.bounds_for_item(top.item_ix) {
            let left = bounds.bottom() - view.top();
            let keep_below = match change {
                Change::Reader => KeepBelow::Never,
                Change::Field => KeepBelow::IfGone,
                Change::Other if left >= view.size.height => KeepBelow::Never,
                Change::Other if left < view.size.height * 0.5 => KeepBelow::Always,
                Change::Other => KeepBelow::IfShorter,
            };
            self.comments.regrow.set(Some(Regrow {
                row: top.item_ix,
                hidden: top.offset_in_item,
                left,
                keep_below,
            }));
        }
    }

    /// Measures the top row anew just before the diff is laid out, and scrolls
    /// so that what the reader saw stays where it is.
    pub(super) fn settle_top_row(
        &self,
        current_file: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        self.comments.regrow.get()?;
        let pane = cx.weak_entity();
        Some(
            gpui::canvas(
                move |_, window, cx| {
                    let Some(pane) = pane.upgrade() else {
                        return;
                    };
                    let Some(regrow) = pane.read(cx).comments.regrow.take() else {
                        return;
                    };
                    let list = pane.read(cx).diff_list.clone();
                    let width = list.viewport_bounds().size.width;
                    let space = gpui::size(width.into(), gpui::AvailableSpace::MinContent);
                    regrow.settle(&list, |ix| {
                        if pane.read(cx).has_no_height(ix) {
                            return px(0.);
                        }
                        #[cfg(test)]
                        {
                            let measured = &pane.read(cx).comments.measured;
                            measured.set(measured.get() + 1);
                        }
                        let mut row = pane.update(cx, |pane, cx| {
                            let row = pane.render_diff_line(ix, current_file, cx);
                            pane.with_comments(ix, row, window, cx)
                        });
                        row.layout_as_root(space, window, cx).height
                    });
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_0(),
        )
    }

    /// Known without laying the row out: there can be thousands of these in a
    /// row, as in a collapsed file. A comment field stays in sight even there.
    fn has_no_height(&self, row: usize) -> bool {
        let line = self
            .review
            .as_ref()
            .and_then(|review| review.lines.get(row));
        line.is_some_and(|line| self.is_empty_row(row, line))
            && !self.comments.rows.contains_key(&row)
    }

    /// Tell a list that was reset which row holds the field.
    pub(super) fn restore_field_row(&self) {
        let field = self.comments.field.as_ref();
        let row = field.and_then(|field| field.spot).map(|spot| spot.row);
        self.remeasure_rows(row, Change::Reader);
    }

    /// The row that draws a line in the current layout.
    fn drawn_at(&self, line: usize) -> usize {
        if self.split {
            self.split_pairing.drawn_at(line)
        } else {
            line
        }
    }

    /// The row a thread, a draft or the field is drawn in; a reply is in its
    /// thread.
    fn row_of(&self, id: &str) -> Option<usize> {
        let view = &self.comments.view;
        let id = thread_of(id);
        let is_it = |item: &Item| match item {
            Item::Thread(ix) => view.threads.get(*ix).is_some_and(|open| open.id == id),
            Item::Draft(ix) => view.drafts.get(*ix).is_some_and(|draft| draft.id == id),
            Item::Field => {
                let field = self.comments.field.as_ref();
                field.is_some_and(|field| thread_of(&field.id) == id)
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
            if bookmark.top.is_none() {
                self.comments.above.set(None);
            }
            self.return_to(bookmark);
        }
        self.after_snapshot(cx);
    }

    /// Reading the diff failed: nothing can be shown in it.
    pub(super) fn after_failed_load(&mut self, cx: &mut Context<Self>) {
        let reveal = self.comments.reveal.take();
        self.comments.stop_waiting();
        self.place_comments();
        if let Some(id) = reveal {
            self.reveal_thread(&id, cx);
        }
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
    /// becomes a draft; after a reload it stays open, whatever it holds.
    fn settle_field(&mut self, cx: &mut Context<Self>) {
        if self.review.is_none() || matches!(self.comments.paths, Paths::Waiting(_)) {
            return;
        }
        let source = self.source;
        let Some(field) = &mut self.comments.field else {
            return;
        };
        // Last Turn goes on to the next turn by itself.
        let same = match (field.source, source) {
            (Source::LastTurn { .. }, Source::LastTurn { .. }) => true,
            (before, now) => before == now,
        };
        // Refused, it stays here, and later reloads need not ask again.
        field.source = source;
        if field.spot.is_none() && !same {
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
        if !self.has_room_for_a_draft(cx) {
            return;
        }
        let view = self.comments.view.clone();
        let open = self.comments.field.as_ref().map(|field| field.id.clone());
        let id = new_thread_id(|id| {
            view.threads.iter().any(|thread| thread.id == id)
                || view.drafts.iter().any(|draft| draft.id == id)
                || open.as_deref() == Some(id)
        });
        self.open_field(id, kind, None, window, cx);
    }

    /// Whether a message can carry one more draft; if not, the app says so. The
    /// open field is about to be one, or to stop being one.
    fn has_room_for_a_draft(&self, cx: &mut Context<Self>) -> bool {
        let unsaved = |field: &Field| field.saved.is_none() && self.open_draft(cx).is_some();
        let kept = usize::from(self.comments.field.as_ref().is_some_and(unsaved));
        let gone = usize::from(self.emptied_draft(cx).is_some());
        let room = self.comments.view.drafts.len() + kept < MAX_DRAFTS + gone;
        if !room {
            self.notice(tr!("composer.review_draft_limit", count = MAX_DRAFTS), cx);
        }
        room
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
            outdated: false,
            return_focus: before,
        });
        self.place_comments_after(Change::Field);
        let field = self.comments.field.as_ref();
        self.comments.follow = field.and_then(|field| {
            let row = field.spot?.row;
            Some(Follow::new(row, Some(field.id.clone())))
        });
        if let Some(at) = self.comments.away.field_at {
            self.show_away(at);
            self.comments.away.follow = Some(at);
        }
        cx.notify();
    }

    /// Drop the field, whatever it holds. Returns what had the keyboard before.
    fn close_field(&mut self, cx: &mut Context<Self>) -> Option<FocusHandle> {
        let field = self.comments.field.take()?;
        self.place_comments_after(Change::Field);
        cx.notify();
        field.return_focus
    }

    /// Close the field, keeping what it holds as a draft; a draft the person
    /// emptied is removed. False when a limit refuses the draft: the field stays
    /// open, and the app says why.
    pub(super) fn stow_field(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(id) = self.emptied_draft(cx) {
            cx.emit(ReviewCommentEvent::Remove(id.to_string()));
        }
        if let Some(draft) = self.open_draft(cx) {
            // Never offered to the app: by the time the event arrives another
            // session may be open, which would take it.
            if let Some(message) = draft_refusal(&draft, &self.comments.view.drafts) {
                self.notice(message, cx);
                return false;
            }
            self.comments.saved_field = Some(draft.id.clone());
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
        self.comments.spoken.clear();
        if let Some(spot) = self.next_spot(start, 1) {
            self.comments.cursor = Some(Picked {
                from: spot.line,
                to: spot.line,
                side: spot.side,
            });
            self.show_row(self.drawn_at(spot.line), None);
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
            self.comments.spoken.clear();
            self.comments.cursor = Some(cursor);
            self.bring_into_view(Follow::new(self.drawn_at(cursor.to), None));
            cx.notify();
        }
    }

    /// `t` / Shift+`t` and the header's count: the next or previous open thread,
    /// in the order of the diff, then those that are not in it, around the ends.
    pub(super) fn move_thread(&mut self, direction: isize, cx: &mut Context<Self>) {
        let comments = &self.comments;
        let threads = &comments.view.threads;
        let open = |item: &Item| match item {
            Item::Thread(ix) if !threads[*ix].resolved => Some(*ix),
            _ => None,
        };
        let mut placed: Vec<(usize, usize)> = Vec::new();
        for (row, items) in &comments.rows {
            placed.extend(items.iter().filter_map(open).map(|ix| (*row, ix)));
        }
        placed.sort_unstable();
        let top = self.diff_list.logical_scroll_top().item_ix;
        let below = placed.partition_point(|(row, _)| *row < top);
        let mut stops: Vec<usize> = placed.into_iter().map(|(_, ix)| ix).collect();
        stops.extend(
            comments
                .away
                .items
                .iter()
                .filter_map(|(item, _)| open(item)),
        );
        if stops.is_empty() {
            return;
        }
        let at = stops
            .iter()
            .position(|&ix| Some(&threads[ix].id) == comments.current.as_ref());
        let count = stops.len() as isize;
        let next = match at {
            Some(at) => at as isize + direction,
            None if direction > 0 => below as isize,
            None => below as isize - 1,
        };
        let id = threads[stops[next.rem_euclid(count) as usize]].id.clone();
        self.reveal_thread(&id, cx);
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
                    match cursor {
                        Some(cursor) if self.comments.spoken.is_empty() => self.cursor_text(cursor),
                        _ => self.comments.spoken.clone(),
                    },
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
    fn show_row(&mut self, row: usize, card: Option<String>) {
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
        self.comments.follow = Some(Follow::new(row, card));
    }

    /// Drawn right after the diff while a row waits to be followed: only then
    /// is it known how tall the row is, and whether it is in view already.
    pub(super) fn follow_after_draw(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        self.comments.follow.as_ref()?;
        let pane = cx.weak_entity();
        Some(
            gpui::canvas(
                move |_, _, cx| {
                    // A notify is dropped while the window draws.
                    cx.defer(move |cx| {
                        let _ = pane.update(cx, |pane, cx| {
                            if let Some(follow) = pane.comments.follow.take() {
                                pane.bring_into_view(follow);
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

    /// Scroll by the least that shows a whole row, or, in a row taller than the
    /// pane, the card in question, from its top on if that is too tall as well.
    /// A row that is far off is jumped to, with a few rows above it, and settled
    /// after the next draw. What is under those rows can fill the pane; the
    /// second jump goes to the row itself.
    fn bring_into_view(&mut self, follow: Follow) {
        let Follow { row, jumps, card } = follow;
        let view = self.diff_list.viewport_bounds();
        let lines = self.review.as_ref().map(|review| &review.lines);
        let line = lines.and_then(|lines| lines.get(row));
        // A file's own header is what sticks to the top.
        let pinned = match line.map(|line| &line.kind) {
            Some(LineKind::FileHeader) => px(0.),
            _ => px(REVIEW_FILE_HEADER_HEIGHT),
        };
        // Rows are measured a little past the pane, and further on only where
        // the reader has been: positions there are not to be trusted. This has
        // to stay under the list's overdraw.
        let trusted = view.bottom() + (view.size.height * 0.25).min(px(DIFF_OVERDRAW) * 0.9);
        let bounds = self.diff_list.bounds_for_item(row);
        let drawn = self.comments.card_bounds.take();
        match bounds.filter(|bounds| bounds.top() <= trusted) {
            Some(bounds) => {
                let tall = bounds.size.height > view.size.height - pinned;
                // Its border, and a little air.
                let card = drawn.filter(|_| tall && card.is_some());
                let card = card.map(|card| card.dilate(px(4.)));
                let (bounds, top) = match card {
                    Some(card) => (card, view.top() + px(REVIEW_FILE_HEADER_HEIGHT)),
                    None => (bounds, view.top() + pinned),
                };
                let past = bounds.bottom() - view.bottom();
                self.diff_list.scroll_by(if bounds.top() < top {
                    bounds.top() - top
                } else {
                    past.min(bounds.top() - top).max(px(0.))
                });
            }
            None if jumps < 2 => {
                let above = if jumps == 0 { ROWS_ABOVE } else { 0 };
                self.diff_list.scroll_to(ListOffset {
                    item_ix: row.saturating_sub(above),
                    offset_in_item: px(0.),
                });
                self.comments.follow = Some(Follow {
                    row,
                    jumps: jumps + 1,
                    card,
                });
            }
            None => {}
        }
    }
}

#[cfg(test)]
impl Comments {
    /// As a wheel does, without the reader's keyboard.
    pub(super) fn scroll_away_to_end(&self) {
        self.away.list.scroll_to(ListOffset {
            item_ix: self.away.items.len() - 1,
            offset_in_item: px(0.),
        });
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

    /// Open a draft and replace its text.
    pub(crate) fn edit_test_draft(
        &mut self,
        id: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_draft(id, window, cx);
        let field = self.comments.field.as_ref().expect("the field opened");
        let input = field.input.clone();
        input.update(cx, |input, cx| input.set_text(text, cx));
    }

    /// The thread the reader was brought to last.
    pub(crate) fn current_test_thread(&self) -> Option<&str> {
        self.comments.current.as_deref()
    }

    pub(crate) fn has_open_field(&self) -> bool {
        self.comments.field.is_some()
    }
}
