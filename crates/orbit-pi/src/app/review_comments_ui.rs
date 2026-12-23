//! Review comments and replies held in the composer until the next message:
//! the controller that saves and removes them, the rows above the input, and
//! the blocks a send folds into the prompt. The shape they travel in is
//! `crate::review_comments::format`.
//!
//! Also what keeps the open session's threads (`crate::review_comments::log`)
//! in step with pi: reading its new entries, following what was sent until pi
//! answers, and Resolve and Reopen.

use super::*;
use crate::review_comments::log::is_review_tool;
use crate::review_comments::{
    format, new_thread_id, Anchor, Block, Side, MAX_BODY_CHARS, MAX_DRAFTS, MAX_LINES,
};
use crate::sidepane::{ReviewCommentEvent, ReviewThreads, StateOff};
use crate::theme::tokens::{ButtonSize, DynamicSpacing, IconSize, Radius, TextSize};
use crate::ui::button::IconButton;
use crate::ui::prelude::*;
use crate::ui::style::control::TextTipExt;

/// Rows on show at once; the rest scroll, so the message box stays in place.
const VISIBLE_ROWS: usize = 4;
/// Characters of a comment that its row, its tooltip and its name carry.
const ROW_CHARS: usize = 200;

/// One comment or reply waiting in the composer.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ReviewDraft {
    /// A comment's id is its thread's. A reply's is `reply-<thread>`, so a
    /// thread has one reply draft at most.
    pub id: String,
    pub kind: DraftKind,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DraftKind {
    Comment(Anchor),
    Reply { thread: String },
}

impl From<Block> for ReviewDraft {
    fn from(block: Block) -> Self {
        match block {
            Block::Comment {
                thread,
                anchor,
                body,
            } => Self {
                id: thread,
                kind: DraftKind::Comment(anchor),
                body,
            },
            Block::Reply { thread, body } => Self {
                id: Self::reply_id(&thread),
                kind: DraftKind::Reply { thread },
                body,
            },
        }
    }
}

impl ReviewDraft {
    /// The id of the one reply a thread can have waiting.
    pub(crate) fn reply_id(thread: &str) -> String {
        format!("reply-{thread}")
    }

    /// Whether this is the comment that opens `thread`.
    fn opens(&self, thread: &str) -> bool {
        matches!(self.kind, DraftKind::Comment(_)) && self.id == thread
    }

    fn block(&self) -> Block {
        let body = self.body.clone();
        match &self.kind {
            DraftKind::Comment(anchor) => Block::Comment {
                thread: self.id.clone(),
                anchor: anchor.clone(),
                body,
            },
            DraftKind::Reply { thread } => Block::Reply {
                thread: thread.clone(),
                body,
            },
        }
    }
}

/// Registered by the bundled review extension; never shown in the `/` menu.
const STATE_COMMAND: &str = "orbit-review-state";
/// What the error banner of a refused [`STATE_COMMAND`] is filed under.
const STATE_SOURCE: &str = "review_state";

/// What the open process has yet to answer about reviews, by request id. It
/// moves with the process when its session is parked.
#[derive(Default)]
pub(super) struct ReviewSync {
    /// The process can store a person's Resolve and Reopen.
    state_command: bool,
    /// The `get_entries` request under way for the log.
    read: Option<LogRead>,
    /// Something happened since it was sent, so one more follows it.
    read_again: bool,
    /// Requests from before the log was cleared, and those that went unanswered
    /// for too long. Their replies are not for it, nor for the quota poll.
    old_reads: Vec<String>,
    states: Vec<SentState>,
    /// Messages that carry review blocks: request id and text.
    messages: Vec<SentMessage>,
}

/// A read of the session's entries pi has not answered.
struct LogRead {
    request_id: String,
    sent: Instant,
    /// The quota poll waits for it too.
    shared: bool,
}

impl LogRead {
    /// It went unanswered for so long that it counts as lost.
    fn is_overdue(&self) -> bool {
        self.sent.elapsed() >= QUOTA_ENTRY_POLL_INTERVAL
    }
}

/// A Resolve or Reopen pi has not answered.
struct SentState {
    request_id: String,
    thread: String,
    resolved: bool,
}

/// A message with review blocks pi has not answered.
struct SentMessage {
    request_id: String,
    text: String,
    /// The session it was sent from, if pi had named it.
    session: Option<PathBuf>,
}

impl ReviewSync {
    fn forget_reads(&mut self) {
        let read = self.read.take();
        self.old_reads.extend(read.map(|read| read.request_id));
        self.read_again = false;
    }

    fn read_is_overdue(&self) -> bool {
        self.read.as_ref().is_some_and(LogRead::is_overdue)
    }

    /// Settle a request answered while its session is parked: there is no log
    /// to update. Returns the text if it was a review message.
    pub(super) fn settle_parked(&mut self, request_id: &str) -> Option<String> {
        self.old_reads.retain(|id| id != request_id);
        self.states.retain(|sent| sent.request_id != request_id);
        self.take_sent(request_id).map(|sent| sent.text)
    }

    fn take_sent(&mut self, request_id: &str) -> Option<SentMessage> {
        let answered = |sent: &SentMessage| sent.request_id == request_id;
        let at = self.messages.iter().position(answered)?;
        Some(self.messages.remove(at))
    }
}

/// Take a message pi refused out of the queue's mirror; its comments are back
/// in the composer, and a dropped queue would return them a second time.
pub(super) fn drop_queued(queue: &mut PendingQueue, command: &str, message: &str) {
    let lane = match command {
        "steer" => &mut queue.steering,
        "follow_up" => &mut queue.follow_up,
        _ => return,
    };
    if let Some(at) = lane.iter().position(|text| text == message) {
        lane.remove(at);
    }
}

#[cfg(test)]
impl ReviewSync {
    /// Requests it still expects an answer to.
    pub(super) fn unanswered(&self) -> usize {
        self.old_reads.len() + self.states.len() + self.messages.len()
    }
}

#[cfg(test)]
impl OrbitApp {
    pub(super) fn review_sync_is_idle(&self) -> bool {
        self.review_sync.read.is_none()
    }

    pub(super) fn review_read_id(&self) -> Option<&str> {
        let read = self.review_sync.read.as_ref();
        read.map(|read| read.request_id.as_str())
    }

    /// Make the read under way look as if it went unanswered for long.
    pub(super) fn age_read(&mut self) {
        let read = self.review_sync.read.as_mut().expect("a read");
        let past = read.sent.checked_sub(QUOTA_ENTRY_POLL_INTERVAL);
        read.sent = past.expect("a past");
    }

    /// The request id of the Resolve or Reopen sent last.
    pub(super) fn review_state_id(&self) -> Option<String> {
        let sent = self.review_sync.states.last();
        sent.map(|sent| sent.request_id.clone())
    }

    /// The request ids of the messages pi has not answered, oldest first.
    pub(super) fn review_message_ids(&self) -> Vec<String> {
        let messages = self.review_sync.messages.iter();
        messages.map(|sent| sent.request_id.clone()).collect()
    }
}

impl OrbitApp {
    /// Read the entries pi stored since the last read into the review log. One
    /// read runs at a time; asking meanwhile makes one more follow it, or takes
    /// the place of one that is overdue. The first one reads all entries, so it
    /// serves the quota poll too if that has read none yet.
    pub(super) fn sync_review_log(&mut self) {
        if self.review_sync.read_is_overdue() {
            self.review_sync.forget_reads();
        }
        if self.review_sync.read.is_some() {
            self.review_sync.read_again = true;
            return;
        }
        if !self.client.as_mut().is_some_and(|client| client.is_alive()) {
            return;
        }
        let since = self.review_log.cursor().map(str::to_string);
        let shared = since.is_none() && self.join_first_read();
        let request = self.send_tracked(CommandBody::GetEntries { since }, "get_entries");
        if let Some(request_id) = request {
            self.review_log.read_started();
            self.review_sync.read = Some(LogRead {
                request_id,
                sent: Instant::now(),
                shared,
            });
        }
    }

    /// Whether the quota poll has to wait for the read under way.
    pub(super) fn first_read_is_shared(&self) -> bool {
        let read = self.review_sync.read.as_ref();
        read.is_some_and(|read| read.shared && !read.is_overdue())
    }

    /// Whether the open session's entries were asked for and none came. Before
    /// the log asks itself, pi may stand on another session.
    pub(super) fn review_log_wants_first_read(&self) -> bool {
        self.review_log.was_asked()
            && self.review_log.cursor().is_none()
            && self.review_sync.read.is_none()
    }

    /// pi answered the quota poll, so an overdue read of the log is lost.
    pub(super) fn replace_lost_read(&mut self) {
        if self.review_sync.read_is_overdue() {
            self.sync_review_log();
        }
    }

    /// pi stands on another branch now: read which threads it has.
    pub(super) fn review_branch_moved(&mut self) {
        self.review_log.branch_moved();
        self.sync_review_log();
    }

    /// Whether the log holds every thread the open branch has.
    pub(super) fn review_log_is_current(&self) -> bool {
        // One more read is wanted when the one under way may be too old.
        self.review_log.is_read() && !self.review_sync.read_again
    }

    /// Whether a reply would be in no thread. A comment in the same `send`, or
    /// one that waits in the queue, will have opened its thread by the time the
    /// reply arrives.
    fn has_no_thread(&self, draft: &ReviewDraft, send: &[ReviewDraft]) -> bool {
        let DraftKind::Reply { thread } = &draft.kind else {
            return false;
        };
        self.has_no_such_thread(thread) && !send.iter().any(|held| held.opens(thread))
    }

    /// Whether `thread` is known to be neither in this session nor opened by a
    /// message in the queue.
    fn has_no_such_thread(&self, thread: &str) -> bool {
        let mut threads = self.review_log.threads().iter();
        self.review_log_is_current()
            && !threads.any(|open| open.id == thread)
            && !self.queued_comments().any(|id| id == thread)
    }

    /// The threads that comments waiting in the queue will open.
    fn queued_comments(&self) -> impl Iterator<Item = String> + '_ {
        let queued = self.queue.steering.iter().chain(&self.queue.follow_up);
        comment_ids(queued.flat_map(|message| format::split(message).0))
    }

    /// Read the threads of a session whose entries were not read yet.
    pub(super) fn read_new_review_log(&mut self) {
        if self.review_log.cursor().is_none() && self.review_sync.read.is_none() {
            self.sync_review_log();
        }
    }

    /// Another session is opening in this process, or none: entry ids mean
    /// nothing across sessions, and a read under way is for the old one.
    pub(super) fn reset_review_log(&mut self) {
        self.review_log.clear();
        self.review_sync.forget_reads();
    }

    /// The process is another one, which has nothing to answer yet.
    pub(super) fn forget_review_process(&mut self) {
        self.review_log.clear();
        self.review_sync = ReviewSync::default();
    }

    /// Take a `get_entries` reply if the review log asked for it, and hand it to
    /// the quota poll if that waits for it as well.
    pub(super) fn on_review_entries(
        &mut self,
        id: &str,
        success: bool,
        data: Option<&Value>,
        error: Option<&str>,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(at) = self.review_sync.old_reads.iter().position(|old| old == id) {
            self.review_sync.old_reads.remove(at);
            return true;
        }
        let answered = |read: &mut LogRead| read.request_id == id;
        let Some(read) = self.review_sync.read.take_if(answered) else {
            return false;
        };
        // Overdue, the poll may have gone on alone.
        let alone = self.quota_entries_inflight || self.quota_entries_cursor.is_some();
        if read.shared && !alone {
            self.on_entries_response(success, data, error, cx);
        }
        let mut again = std::mem::take(&mut self.review_sync.read_again);
        let entries = data
            .and_then(|data| data.get("entries"))
            .and_then(Value::as_array);
        if let Some(entries) = entries.filter(|_| success) {
            let leaf = data
                .and_then(|data| data.get("leafId"))
                .and_then(Value::as_str);
            self.review_log.extend(entries, leaf);
        } else if self.review_log.cursor().is_some()
            && error.is_some_and(|error| error.contains("Entry not found"))
        {
            // The session file changed under the cursor.
            self.review_log.restart();
            again = true;
        }
        if again {
            self.sync_review_log();
        }
        true
    }

    /// A stored message can hold comments: a person's, or a review tool's.
    pub(super) fn on_review_message_end(&mut self, value: &Value) {
        let message = value.get("message").unwrap_or(value);
        let stored = match message.get("role").and_then(Value::as_str) {
            Some("user") => true,
            Some("toolResult") => is_review_tool(message),
            _ => false,
        };
        if stored {
            self.sync_review_log();
        }
    }

    /// Show what a review tool did; its entry is stored a moment later.
    pub(super) fn on_review_tool_end(&mut self, value: &Value) {
        if !is_review_tool(value) || value.get("isError").and_then(Value::as_bool) == Some(true) {
            return;
        }
        let call = value.get("toolCallId").and_then(Value::as_str);
        let details = value.get("result").and_then(|result| result.get("details"));
        if let (Some(call), Some(details)) = (call, details) {
            self.review_log.apply_tool_result(call, details);
        }
    }

    /// Follow a written message until pi answers it, if it carries comments.
    pub(super) fn track_review_message(&mut self, request_id: &str, text: &str) {
        if format::split(text).0.is_empty() {
            return;
        }
        self.review_sync.messages.push(SentMessage {
            request_id: request_id.to_string(),
            text: text.to_string(),
            session: self.current_session_path.clone(),
        });
    }

    /// pi answered a message. One that will not reach the conversation leaves
    /// the threads, and a refused one gives its comments back.
    pub(super) fn on_review_message_answer(
        &mut self,
        command: &str,
        id: &str,
        success: bool,
        data: Option<&Value>,
        cx: &mut Context<Self>,
    ) {
        let Some(SentMessage { text, session, .. }) = self.review_sync.take_sent(id) else {
            return;
        };
        let disposition = data
            .and_then(|data| data.get("disposition"))
            .and_then(Value::as_str);
        if command == "prompt" && (!success || disposition == Some("handled")) {
            self.review_log.drop_prompt(&text);
        }
        if success {
            return;
        }
        // `on_command_failure` takes the follow-up it still follows itself.
        if command != "follow_up" || self.pending_follow_up.as_ref() != Some(&text) {
            drop_queued(&mut self.queue, command, &text);
            self.reanchor_queue_edit(cx);
        }
        // A session that had no name when it sent this is the open one still.
        if session.is_none() || session == self.current_session_path {
            let (blocks, _) = format::split(&text);
            self.review_drafts = merge(blocks, std::mem::take(&mut self.review_drafts));
        } else {
            self.give_back_review_drafts(&text, session.as_deref());
        }
        cx.notify();
    }

    /// Hold the comments of a message refused in a session that is not open as
    /// drafts there again. What is there already stays. A session pi never
    /// named shares the New Task page's draft, as in
    /// [`Self::save_composer_draft`]; the composer has it while that page shows.
    pub(super) fn give_back_review_drafts(&mut self, message: &str, session: Option<&Path>) {
        let (blocks, _) = format::split(message);
        let held = match session {
            Some(path) => {
                let draft = self.drafts.entry(path.to_path_buf()).or_default();
                &mut draft.review_drafts
            }
            None if self.composer_is_new_task => &mut self.review_drafts,
            None => &mut self.new_task_draft.get_or_insert_default().review_drafts,
        };
        *held = merge(blocks, std::mem::take(held));
    }

    /// Ask a resumed process for its commands if it was parked before anyone
    /// noted that it has the state command.
    pub(super) fn ask_for_review_command(&mut self) {
        if !self.review_sync.state_command {
            self.send(CommandBody::GetCommands, "get_commands");
        }
    }

    /// Note the state command and take it out of the `/` menu.
    pub(super) fn claim_review_command(&mut self) {
        let before = self.slash_commands.len();
        self.slash_commands
            .retain(|command| command.name != STATE_COMMAND);
        self.review_sync.state_command = self.slash_commands.len() != before;
    }

    /// Why a person's Resolve and Reopen cannot reach pi, if they cannot.
    pub(crate) fn review_state_off(&self) -> Option<StateOff> {
        if !self.runtime_is_live() || self.remote_detached() {
            Some(StateOff::NotRunning)
        } else if !self.review_sync.state_command {
            Some(StateOff::Unsupported)
        } else {
            None
        }
    }

    /// Whether a person's Resolve and Reopen can reach pi.
    pub(crate) fn can_set_review_state(&self) -> bool {
        self.review_state_off().is_none()
    }

    /// Resolve or reopen a thread. It shows at once, and pi stores it without
    /// starting a turn. Quietly refused while the thread waits for an entry, as
    /// [`is_stored`](crate::review_comments::log::ReviewLog::is_stored) says.
    pub(crate) fn set_review_resolved(
        &mut self,
        thread: &str,
        resolved: bool,
        cx: &mut Context<Self>,
    ) {
        let known = |open: &&crate::review_comments::Thread| open.id == thread;
        let shown = self.review_log.threads().iter().find(known);
        if shown.is_none_or(|open| open.resolved == resolved)
            || !self.review_log.is_stored(thread)
            || !self.can_set_review_state()
        {
            return;
        }
        // The command is a prompt: during a fork pi would run it on the new
        // branch.
        if self.rewind_transition_pending(cx) {
            return;
        }
        let state = serde_json::json!({ "thread": thread, "resolved": resolved });
        let sent = self.send_tracked(
            CommandBody::Prompt {
                message: format!("/{STATE_COMMAND} {state}"),
                images: None,
                streaming_behavior: None,
            },
            STATE_SOURCE,
        );
        if let Some(request_id) = sent {
            self.review_log.apply_state(thread, resolved);
            self.review_sync.states.push(SentState {
                request_id,
                thread: thread.to_string(),
                resolved,
            });
        }
        cx.notify();
    }

    /// Take the answer to a state command. It must not reach the handling of a
    /// refused prompt, which ends the run on screen.
    pub(super) fn on_review_state_answer(
        &mut self,
        id: &str,
        success: bool,
        error: Option<&str>,
        cx: &mut Context<Self>,
    ) -> bool {
        let states = &mut self.review_sync.states;
        let Some(at) = states.iter().position(|sent| sent.request_id == id) else {
            return false;
        };
        let SentState {
            thread, resolved, ..
        } = states.remove(at);
        if success {
            self.clear_error_from(STATE_SOURCE);
            self.review_log.state_answered(&thread, resolved);
            self.sync_review_log();
        } else {
            self.review_log.drop_state(&thread, resolved);
            let fallback = tr!("runtime.unspecified_error");
            self.set_error_from(
                STATE_SOURCE,
                tr!(
                    "helpers.command_failed_detail",
                    label = super::format::humanize_command(STATE_SOURCE),
                    detail = error.unwrap_or(&fallback)
                ),
            );
        }
        cx.notify();
        true
    }

    /// Hold a comment or reply for the next message; one with the same id is
    /// replaced where it stands. Returns whether it was saved: past a limit it
    /// is refused with a toast, never cut, and an empty one is not a draft.
    pub(crate) fn save_review_draft(
        &mut self,
        mut draft: ReviewDraft,
        cx: &mut Context<Self>,
    ) -> bool {
        draft.body = draft.body.trim().to_string();
        if draft.body.is_empty() {
            return false;
        }
        if let Some(message) = draft_refusal(&draft, &self.review_drafts) {
            self.toast_warning(message);
            cx.notify();
            return false;
        }
        self.put_review_draft(draft, cx);
        true
    }

    fn put_review_draft(&mut self, draft: ReviewDraft, cx: &mut Context<Self>) {
        let id = draft.id.clone();
        match self.review_drafts.iter_mut().find(|held| held.id == id) {
            Some(held) => *held = draft,
            None => self.review_drafts.push(draft),
        }
        self.reveal_review_draft_row(&id);
        cx.notify();
    }

    /// What the Review pane asked for.
    pub(super) fn on_review_comment(
        &mut self,
        _: Entity<SidePane>,
        event: &ReviewCommentEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            ReviewCommentEvent::Save(draft) => {
                self.save_review_draft(draft.clone(), cx);
            }
            ReviewCommentEvent::Remove(id) => self.remove_review_draft(id, cx),
            ReviewCommentEvent::SetResolved { thread, resolved } => {
                self.set_review_resolved(thread, *resolved, cx)
            }
            ReviewCommentEvent::Notice(message) => {
                self.toast_warning(message.clone());
                cx.notify();
            }
        }
    }

    /// Hand the Review pane the threads and drafts if they changed. Runs after
    /// every change to the app, so it compares before it copies.
    pub(super) fn push_review_threads(&mut self, cx: &mut Context<Self>) {
        let log = &self.review_log;
        let state_off = self.review_state_off();
        let shown = self.sidepane.read(cx).review_threads();
        let same_threads = self.review_shown == log.revision();
        if same_threads && shown.state_off == state_off && shown.drafts == self.review_drafts {
            return;
        }
        let threads = log.threads();
        let unstored = threads.iter().filter(|thread| !log.is_stored(&thread.id));
        let view = Rc::new(ReviewThreads {
            threads: threads.to_vec(),
            drafts: self.review_drafts.clone(),
            state_off,
            unstored: unstored.map(|thread| thread.id.clone()).collect(),
            session: log.session(),
        });
        if !same_threads {
            let place = |thread: &crate::review_comments::Thread| Anchor {
                path: thread.anchor.path.clone(),
                quote: Vec::new(),
                ..thread.anchor
            };
            let places = threads.iter().map(|open| (open.id.clone(), place(open)));
            self.review_places = Rc::new(places.collect());
            self.review_shown = log.revision();
        }
        self.sidepane
            .update(cx, |pane, cx| pane.set_review_threads(view, cx));
    }

    /// Whether a send would carry comments, counting the one open in Review as
    /// it is written there.
    pub(super) fn has_review_drafts(&self, cx: &gpui::App) -> bool {
        let pane = self.sidepane.read(cx);
        let emptied = pane.emptied_draft(cx);
        let mut held = self.review_drafts.iter();
        pane.open_draft(cx).is_some() || held.any(|draft| Some(&*draft.id) != emptied)
    }

    /// Emptying a draft in Review removes it once the person moves on.
    fn drop_emptied_comment(&mut self, cx: &mut Context<Self>) {
        let emptied = self.sidepane.read(cx).emptied_draft(cx);
        if let Some(id) = emptied.map(str::to_string) {
            self.remove_review_draft(&id, cx);
        }
    }

    /// Make a draft of a half-written comment in the Review pane, before
    /// something that would leave it behind. False when a limit refuses it: the
    /// field stays open with its text, and a toast says why.
    pub(super) fn keep_open_comment(&mut self, cx: &mut Context<Self>) -> bool {
        self.drop_emptied_comment(cx);
        let pane = self.sidepane.clone();
        if let Some(draft) = pane.read(cx).open_draft(cx) {
            if !self.save_review_draft(draft, cx) {
                return false;
            }
        }
        pane.update(cx, |pane, cx| pane.take_open_draft(cx));
        true
    }

    /// The same when the session itself is being left. No limit applies: the
    /// text must not be lost, nor stay open over another session.
    pub(super) fn hold_open_comment(&mut self, cx: &mut Context<Self>) {
        self.drop_emptied_comment(cx);
        let pane = self.sidepane.clone();
        if let Some(draft) = pane.update(cx, |pane, cx| pane.take_open_draft(cx)) {
            self.put_review_draft(draft, cx);
        }
    }

    /// Check every comment a send of `text` would carry, the one still open in
    /// Review included. Past a limit, or with a reply to a thread this session
    /// does not have, it says why, shows the comment that is in the way and
    /// returns true.
    pub(super) fn refuse_comments(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let (recalled, _) = format::split(text.trim());
        let mut drafts = merge(recalled, self.review_drafts.clone());
        if let Some(emptied) = self.sidepane.read(cx).emptied_draft(cx) {
            drafts.retain(|draft| draft.id != emptied);
        }
        if let Some(open) = self.sidepane.read(cx).open_draft(cx) {
            match drafts.iter_mut().find(|held| held.id == open.id) {
                Some(held) => *held = open,
                None => drafts.push(open),
            }
        }
        let refused = drafts.iter().enumerate().find_map(|(ix, draft)| {
            let lost = || {
                self.has_no_thread(draft, &drafts)
                    .then(|| tr!("composer.review_thread_missing"))
            };
            let why = draft_refusal(draft, &drafts[..ix]).or_else(lost)?;
            Some((why, draft.id.clone()))
        });
        let Some((message, id)) = refused else {
            return false;
        };
        self.toast_warning(message);
        self.reveal_review_draft_row(&id);
        self.show_in_review(&id, cx);
        cx.notify();
        true
    }

    /// Close the Review pane. Its open comment is taken first: as an event it
    /// would arrive after the caller moved on, perhaps to another session.
    pub(super) fn close_review(&mut self, cx: &mut Context<Self>) {
        if self.sidepane.read(cx).is_open() {
            self.keep_open_comment(cx);
            self.sidepane.update(cx, |pane, cx| pane.hide(cx));
        }
    }

    /// Comment on Changes: open Review with the keyboard on its lines.
    pub(super) fn comment_on_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_review(cx);
        self.sidepane
            .update(cx, |pane, cx| pane.start_line_cursor(window, cx));
    }

    /// What the transcript links to threads with.
    pub(super) fn review_thread_links(
        &self,
        cx: &Context<Self>,
    ) -> crate::transcript_view::ReviewThreadLinks {
        let app = cx.weak_entity();
        crate::transcript_view::ReviewThreadLinks {
            places: self.review_places.clone(),
            open: Rc::new(move |thread, _, cx| {
                app.update(cx, |app, cx| app.show_in_review(&thread, cx)).ok();
            }),
        }
    }

    /// Show a thread or a draft in Review: at its line, or under Not in this
    /// view.
    fn show_in_review(&mut self, id: &str, cx: &mut Context<Self>) {
        self.open_review(cx);
        self.sidepane
            .update(cx, |pane, cx| pane.reveal_thread(id, cx));
    }

    pub(crate) fn remove_review_draft(&mut self, id: &str, cx: &mut Context<Self>) {
        self.review_drafts.retain(|draft| draft.id != id);
        cx.notify();
    }

    /// Take the review blocks out of prompts that return to the composer, hold
    /// them as drafts again ahead of any already there, and hand back the rest
    /// of the text. Left as text, they would no longer lead the next message.
    pub(super) fn take_back_prompts<'a>(
        &mut self,
        prompts: impl IntoIterator<Item = &'a str>,
    ) -> String {
        let mut blocks = Vec::new();
        let mut texts = Vec::new();
        for prompt in prompts {
            let (read, rest) = format::split(prompt);
            blocks.extend(read);
            if !rest.is_empty() {
                texts.push(rest);
            }
        }
        self.review_drafts = merge(blocks, std::mem::take(&mut self.review_drafts));
        texts.join("\n\n")
    }

    /// [`Self::take_back_prompts`] for a dropped queue, steering first.
    pub(super) fn take_back_queue(&mut self, queue: &PendingQueue) -> String {
        let messages = queue.steering.iter().chain(&queue.follow_up);
        self.take_back_prompts(messages.map(String::as_str))
    }

    /// Lead `text` with the blocks it was recalled with and the composer's
    /// review drafts, in the shape `format::split` reads back. A comment that
    /// was sent before opens a thread of its own: a second one under the same
    /// id would be ignored. A recalled one always was, whatever the log, which
    /// may not be read yet, says. A reply comes after the comment that opens its
    /// thread, and goes along to the new one if this session lacks the old.
    pub(super) fn fold_review_drafts(&self, recalled: Vec<Block>, text: &str) -> String {
        let threads = self.review_log.threads().iter();
        let mut used: HashSet<String> = threads.map(|thread| thread.id.clone()).collect();
        used.extend(self.queued_comments());
        used.extend(comment_ids(recalled.iter().cloned()));
        let mut drafts = merge(recalled, self.review_drafts.clone());
        for ix in 0..drafts.len() {
            if matches!(drafts[ix].kind, DraftKind::Comment(_)) && used.contains(&drafts[ix].id) {
                let held = |id: &str| drafts.iter().any(|draft| draft.id == id);
                let new = new_thread_id(|id| used.contains(id) || held(id));
                let old = std::mem::replace(&mut drafts[ix].id, new.clone());
                let reply = ReviewDraft::reply_id(&old);
                let reply = drafts.iter_mut().find(|draft| draft.id == reply);
                if let Some(reply) = reply.filter(|_| self.has_no_such_thread(&old)) {
                    reply.id = ReviewDraft::reply_id(&new);
                    reply.kind = DraftKind::Reply { thread: new };
                }
            }
        }
        comments_before_replies(&mut drafts);
        let blocks: Vec<Block> = drafts.iter().map(ReviewDraft::block).collect();
        format::fold(text, &blocks)
    }

    /// One row per draft above the quotes, oldest first. `None` when there is
    /// none. `theme` is the composer's floating-scoped one, as for
    /// [`Self::annotations_row`].
    pub(super) fn review_drafts_row(
        &self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.review_drafts.is_empty() {
            return None;
        }
        let gap = DynamicSpacing::Base04.px(&theme);
        let row_h = ButtonSize::Medium.height(&theme);
        let mut rows = Vec::with_capacity(self.review_drafts.len());
        for draft in &self.review_drafts {
            rows.push(self.review_draft_row(draft, row_h, theme, window, cx));
        }
        Some(
            div()
                .id("review-drafts")
                .debug_selector(|| "review-drafts-row".to_string())
                .role(gpui::Role::Group)
                .aria_label(tr!("composer.review_drafts", count = rows.len()))
                .w_full()
                .flex_none()
                .max_h(row_h * VISIBLE_ROWS as f32 + gap * (VISIBLE_ROWS - 1) as f32)
                .overflow_y_scroll()
                .track_scroll(&self.review_drafts_scroll)
                .flex()
                .flex_col()
                .gap(gap)
                .children(rows)
                .into_any_element(),
        )
    }

    fn reveal_review_draft_row(&self, id: &str) {
        if let Some(ix) = self.review_drafts.iter().position(|d| d.id == id) {
            self.review_drafts_scroll.scroll_to_item(ix);
        }
    }

    /// The keyboard focus of a control in a draft's row. Tab reaches rows that
    /// are scrolled out of sight; they come into view then.
    fn review_row_focus(
        control: &str,
        draft: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FocusHandle {
        let app = cx.weak_entity();
        let id = draft.to_string();
        window
            .use_keyed_state(format!("{control}-focus"), cx, |window, cx| {
                let handle = cx.focus_handle().tab_stop(true);
                let shown = cx.on_focus(&handle, window, move |_, _, cx| {
                    let (app, id) = (app.clone(), id.clone());
                    // Focus is reported while the window draws, when a notify
                    // is dropped.
                    cx.defer(move |cx| {
                        app.update(cx, |app, cx| {
                            app.reveal_review_draft_row(&id);
                            cx.notify();
                        })
                        .ok();
                    });
                });
                (handle, shown)
            })
            .read(cx)
            .0
            .clone()
    }

    /// One draft on one line: where it is and what it says (more of it on
    /// hover), which leads to its line in Review, and a remove control.
    fn review_draft_row(
        &self,
        draft: &ReviewDraft,
        height: Pixels,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // The lines stay in view however long the file's name is.
        let (place, name, lines) = match &draft.kind {
            DraftKind::Comment(anchor) => {
                let lines = lines_suffix(anchor);
                let name = anchor.path.rsplit('/').next().unwrap_or(&anchor.path);
                (format!("{}{lines}", anchor.path), name.to_string(), lines)
            }
            DraftKind::Reply { .. } => {
                let label = tr!("composer.review_reply");
                (label.clone(), label, String::new())
            }
        };
        let one_line = sessions::cap_chars(&super::format::queue_preview(&draft.body), ROW_CHARS);
        let row_id = format!("review-draft-{}", draft.id);
        let remove_id = format!("review-draft-remove-{}", draft.id);
        let id = draft.id.clone();
        let show_id = format!("review-draft-show-{}", draft.id);
        let show_focus = Self::review_row_focus(&show_id, &draft.id, window, cx);
        let focus = Self::review_row_focus(&remove_id, &draft.id, window, cx);
        let shown = draft.id.clone();
        div()
            .id(SharedString::from(row_id.clone()))
            .debug_selector(move || row_id.clone())
            .role(gpui::Role::Group)
            .aria_label(format!("{place} {one_line}"))
            .w_full()
            .min_w_0()
            .flex_none()
            .h(height)
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base06.px(&theme))
            .px(DynamicSpacing::Base08.px(&theme))
            .rounded(Radius::Large.px(&theme))
            .border_1()
            .border_color(theme.hairline())
            .raised(annotations::quote_card_face(theme), &theme)
            .text_size(TextSize::Small.px(&theme))
            .child(icon(
                "icons/chat.svg",
                IconSize::Medium.px(&theme),
                theme.text_muted,
            ))
            .child(
                div()
                    .id(SharedString::from(show_id.clone()))
                    .debug_selector(move || show_id.clone())
                    .role(gpui::Role::Button)
                    .aria_label(tr!("composer.review_draft_show"))
                    .track_focus(&show_focus)
                    .focus_ring_reserved(&theme)
                    .rounded(Radius::Compact.px(&theme))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.show_in_review(&shown, cx);
                    }))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .text_tip(format!("{place} {one_line}"))
                    .child(
                        div()
                            .flex_none()
                            .max_w(gpui::relative(0.5))
                            .flex()
                            .text_color(theme.text_secondary)
                            .child(div().min_w_0().truncate().child(name))
                            .child(div().flex_none().child(lines)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(theme.text_primary)
                            .child(one_line),
                    ),
            )
            .child(
                IconButton::new(ElementId::Name(remove_id.clone().into()), "icons/x.svg")
                    .size(ButtonSize::Compact)
                    .ink(theme.text_muted)
                    .tip(tr!("composer.review_draft_remove"))
                    .on_click(
                        &theme,
                        cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.remove_review_draft(&id, cx);
                            // The button is gone; the composer takes the keyboard.
                            this.input.read(cx).focus_handle(cx).focus(window, cx);
                        }),
                    )
                    .track_focus(&focus)
                    .debug_selector(move || remove_id.clone()),
            )
            .into_any_element()
    }
}

/// Move each reply that comes before the comment opening its thread to right
/// after it: a reply to a thread that is not there yet would be in none.
fn comments_before_replies(drafts: &mut [ReviewDraft]) {
    let mut ix = 0;
    while ix < drafts.len() {
        let opener = match &drafts[ix].kind {
            DraftKind::Reply { thread } => {
                drafts[ix..].iter().position(|draft| draft.opens(thread))
            }
            DraftKind::Comment(_) => None,
        };
        match opener {
            Some(after) => drafts[ix..=ix + after].rotate_left(1),
            None => ix += 1,
        }
    }
}

/// The threads these blocks open.
fn comment_ids(blocks: impl Iterator<Item = Block>) -> impl Iterator<Item = String> {
    blocks.filter_map(|block| match block {
        Block::Comment { thread, .. } => Some(thread),
        Block::Reply { .. } => None,
    })
}

/// Why `draft` cannot join the `held` ones, for the person to read. Its body is
/// trimmed already.
pub(crate) fn draft_refusal(draft: &ReviewDraft, held: &[ReviewDraft]) -> Option<String> {
    let too_long = matches!(&draft.kind, DraftKind::Comment(a) if a.quote.len() > MAX_LINES);
    if draft.body.chars().count() > MAX_BODY_CHARS {
        Some(tr!("composer.review_body_limit", count = MAX_BODY_CHARS))
    } else if too_long {
        Some(tr!("composer.review_lines_limit", count = MAX_LINES))
    } else if held.len() >= MAX_DRAFTS && !held.iter().any(|d| d.id == draft.id) {
        Some(tr!("composer.review_draft_limit", count = MAX_DRAFTS))
    } else {
        None
    }
}

/// The lines of an anchor as they follow its path: `:10–14`, and a word when
/// the numbers are the old file's.
pub(crate) fn lines_suffix(anchor: &Anchor) -> String {
    let lines = anchor.lines_label();
    match anchor.side {
        Side::New => format!(":{lines}"),
        Side::Old => format!(":{lines} ({})", tr!("composer.review_old_version")),
    }
}

/// `blocks` as drafts, then `held`. A comment that comes twice keeps its latest
/// words; two replies in one thread become one, as a thread holds one draft.
fn merge(blocks: Vec<Block>, held: Vec<ReviewDraft>) -> Vec<ReviewDraft> {
    let mut drafts: Vec<ReviewDraft> = Vec::with_capacity(blocks.len() + held.len());
    for draft in blocks.into_iter().map(ReviewDraft::from).chain(held) {
        match drafts.iter_mut().find(|d| d.id == draft.id) {
            None => drafts.push(draft),
            Some(old) if old.body == draft.body => {}
            Some(old) => match draft.kind {
                DraftKind::Comment(_) => *old = draft,
                DraftKind::Reply { .. } => old.body = format!("{}\n\n{}", old.body, draft.body),
            },
        }
    }
    drafts
}
