//! The session tree: other branches of the open session, the session it came
//! from, and a new task that continues it.
//!
//! pi's RPC can read a session's entries but has no command that moves
//! between branches; only an extension command may. The bundled quota
//! extension registers [`GO_TO_COMMAND`] for that, so the tree is offered
//! only when pi lists it.

use super::*;
use crate::rewind_picker::RewindPicker;

/// Registered by the bundled extension; never shown in the `/` menu.
pub(super) const GO_TO_COMMAND: &str = "orbit-go-to";

/// A move to another branch. It lasts until that branch's history has been
/// read: a prompt sent before then would join a branch the chat does not show.
pub(super) struct TreeMove {
    /// The move itself, then the history request that follows it.
    request_id: String,
    /// The prompt pi steps back from, to be put in the composer.
    prompt: Option<Value>,
}

#[cfg(test)]
impl TreeMove {
    pub(super) fn to(request_id: String) -> Self {
        Self {
            request_id,
            prompt: None,
        }
    }
}

impl OrbitApp {
    /// Whether the tree can be opened: pi must be able to move in it.
    pub(super) fn can_open_tree(&self) -> bool {
        self.tree_moves && !self.transcript.is_empty()
    }

    /// Note the go-to command and take it out of the `/` menu.
    pub(super) fn claim_tree_command(&mut self) {
        let before = self.slash_commands.len();
        self.slash_commands
            .retain(|command| command.name != GO_TO_COMMAND);
        self.tree_moves = self.slash_commands.len() != before;
    }

    /// Going anywhere mid-run would pull the session out from under it.
    fn tree_blocked(&mut self, cx: &mut Context<Self>) -> bool {
        if self.rewind_transition_pending(cx) || self.shell_blocks(cx) {
            return true;
        }
        if self.is_running() {
            self.toast_warning(tr!("session_tree.stop_first"));
            cx.notify();
            return true;
        }
        false
    }

    pub(super) fn open_session_tree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_open_tree() || self.tree_blocked(cx) {
            return;
        }
        let Some(id) = self.send_tracked(CommandBody::GetEntries { since: None }, "get_entries")
        else {
            cx.notify();
            return;
        };
        self.tree_fetch_id = Some(id);
        self.show_rewind_picker(
            |on_pick, on_dismiss, cx| RewindPicker::tree(on_pick, on_dismiss, cx),
            |app, target, cx| app.go_to_tree_turn(target, cx),
            window,
            cx,
        );
    }

    /// Fill the open tree.
    pub(super) fn on_tree_response(
        &mut self,
        success: bool,
        data: Option<&Value>,
        error: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.tree_fetch_id = None;
        if !success {
            self.rewind_picker = None;
            self.on_command_failure("get_entries", error, cx);
            cx.notify();
            return;
        }
        self.tree_turns = data.map(crate::session_tree::turns).unwrap_or_default();
        if let Some(picker) = self.rewind_picker.clone() {
            let turns = self.tree_turns.clone();
            picker.update(cx, |picker, cx| picker.set_turns(&turns, cx));
        }
        cx.notify();
    }

    fn go_to_tree_turn(&mut self, target: String, cx: &mut Context<Self>) {
        self.rewind_picker = None;
        let turn = std::mem::take(&mut self.tree_turns)
            .into_iter()
            .find(|turn| turn.target == target);
        cx.notify();
        let Some(turn) = turn else { return };
        if turn.current || self.tree_blocked(cx) {
            return;
        }
        self.tree_move = self
            .send_tracked(
                CommandBody::Prompt {
                    message: format!("/{GO_TO_COMMAND} {target}"),
                    images: None,
                    streaming_behavior: None,
                },
                "go_to",
            )
            .map(|request_id| TreeMove {
                request_id,
                prompt: turn.unanswered,
            });
    }

    /// pi answered the move: read the branch it stands on now.
    pub(super) fn on_tree_move_response(&mut self, id: &str, success: bool, cx: &mut Context<Self>) {
        let Some(moved) = self.tree_move.take_if(|moved| moved.request_id == id) else {
            return;
        };
        if success {
            self.review_branch_moved();
        }
        if !success || self.is_running() {
            return;
        }
        if let Some(prompt) = moved.prompt {
            self.restore_prompt(&prompt, cx);
        }
        self.tree_move = self
            .send_tracked(CommandBody::GetMessages, "get_messages")
            .map(|request_id| TreeMove {
                request_id,
                prompt: None,
            });
        self.send(CommandBody::GetState, "get_state");
        self.refresh_context_stats();
    }

    /// The history a move asked for arrived, or cannot be read.
    pub(super) fn on_tree_history(&mut self, id: &str) {
        self.tree_move.take_if(|moved| moved.request_id == id);
    }

    /// Put a stored prompt back in an empty composer, line breaks and images
    /// included.
    fn restore_prompt(&mut self, message: &Value, cx: &mut Context<Self>) {
        if !self.input.read(cx).text().trim().is_empty() {
            return;
        }
        let Some(message) = transcript::ChatMessage::from_value(message) else {
            return;
        };
        let text = self.take_back_prompts([message.text().as_str()]);
        self.input.update(cx, |input, cx| input.set_text(text, cx));
        for (index, image) in message.images.iter().enumerate() {
            self.push_attachment(Attachment::from_image(image, index), cx);
        }
    }

    /// Open the session this one was forked, cloned or continued from.
    pub(super) fn open_parent_session(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.current_session_path.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let from = path.clone();
            let parent = cx
                .background_executor()
                .spawn(async move {
                    sessions::parent_session(&from)
                        .map(|parent| sessions::read_session(&parent).ok_or(parent))
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                // The user moved on while the file was read.
                if app.current_session_path.as_ref() != Some(&path) {
                    return;
                }
                match parent {
                    Some(Ok(session)) => app.on_open_session(session, cx),
                    Some(Err(_)) => app.toast_warning(tr!("session_tree.parent_missing")),
                    None => app.toast_info(tr!("session_tree.no_parent")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Start an empty task that pi records as a continuation of this session.
    pub(super) fn new_linked_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.current_session_path.clone() else {
            return;
        };
        if self.rewind_transition_pending(cx) {
            return;
        }
        self.new_task_parent = Some(path);
        self.on_new_session(&crate::NewSession, window, cx);
        // A task that did not start must not hand its parent to the next one.
        self.new_task_parent = None;
    }
}

#[cfg(test)]
#[path = "session_tree_tests.rs"]
mod tests;
