//! Execution state shared by the foreground and parked event pumps. Read/unread
//! state is deliberately separate: reading a result does not undo completion.

use std::path::{Path, PathBuf};

use orbit_rpc::{Event, SessionState};
use serde_json::Value;

use crate::dialog::{ApprovalRequest, DialogRequest};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SessionStatus {
    #[default]
    Idle,
    Running,
    WaitingApproval,
    WaitingInput,
    Retrying,
    Compacting,
    Completed,
    Failed,
    Stopped,
    Disconnected,
}

impl SessionStatus {
    pub(crate) fn is_in_progress(self) -> bool {
        matches!(
            self,
            Self::Running
                | Self::WaitingApproval
                | Self::WaitingInput
                | Self::Retrying
                | Self::Compacting
        )
    }

    pub(crate) fn label(self) -> String {
        match self {
            Self::Idle => tr!("sidebar.status_idle"),
            Self::Running => tr!("sidebar.status_running"),
            Self::WaitingApproval => tr!("sidebar.status_approval"),
            Self::WaitingInput => tr!("sidebar.status_input"),
            Self::Retrying => tr!("sidebar.status_retrying"),
            Self::Compacting => tr!("sidebar.status_compacting"),
            Self::Completed => tr!("sidebar.status_completed"),
            Self::Failed => tr!("sidebar.status_failed"),
            Self::Stopped => tr!("sidebar.status_stopped"),
            Self::Disconnected => tr!("sidebar.status_disconnected"),
        }
    }
}

/// What a screen reader is told about the open chat: each status it moves to.
/// Opening another chat says nothing, since its status is not news.
#[derive(Debug, Default)]
pub(super) struct StatusVoice {
    chat: Option<PathBuf>,
    status: SessionStatus,
    spoken: String,
}

impl StatusVoice {
    pub fn update(&mut self, chat: Option<&Path>, status: SessionStatus) -> String {
        // A new chat gains its path once pi saves it; that is the same chat.
        let same = self.chat.as_deref() == chat || self.chat.is_none();
        if !same {
            self.spoken.clear();
        } else if status != self.status {
            self.spoken = match status {
                SessionStatus::Idle => String::new(),
                status => status.label(),
            };
        }
        self.chat = chat.map(Path::to_path_buf);
        self.status = status;
        self.spoken.clone()
    }
}

#[derive(Clone, Debug)]
pub(super) struct PendingSessionRequest {
    pub id: String,
    pub method: String,
    pub value: Value,
    approval: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct SessionExecution {
    running: bool,
    pub retrying: bool,
    pub compacting: bool,
    outcome: SessionStatus,
    pub pending_request: Option<PendingSessionRequest>,
    pub prompt_id: Option<String>,
    /// The guard said this session's sandbox does not start, so each command
    /// asks. It lasts beyond a turn; the guard says when it works again.
    pub sandbox_failed: bool,
}

impl SessionExecution {
    pub fn from_status(outcome: SessionStatus) -> Self {
        Self {
            outcome,
            ..Self::default()
        }
    }

    /// End the current work, keeping what is true of the process itself.
    fn finish(&mut self, outcome: SessionStatus) {
        *self = Self {
            sandbox_failed: self.sandbox_failed,
            ..Self::from_status(outcome)
        };
    }

    pub fn status(&self) -> SessionStatus {
        if let Some(request) = &self.pending_request {
            if request.approval {
                SessionStatus::WaitingApproval
            } else {
                SessionStatus::WaitingInput
            }
        } else if self.retrying {
            SessionStatus::Retrying
        } else if self.compacting {
            SessionStatus::Compacting
        } else if self.running {
            SessionStatus::Running
        } else {
            self.outcome
        }
    }

    pub fn start(&mut self) {
        if !self.running {
            self.running = true;
            self.outcome = SessionStatus::Idle;
        }
    }

    pub fn respond(&mut self, id: &str) {
        if self
            .pending_request
            .as_ref()
            .is_some_and(|request| request.id == id)
        {
            self.pending_request = None;
        }
    }

    pub fn fail(&mut self) {
        self.finish(SessionStatus::Failed);
    }

    pub fn stop(&mut self) {
        self.finish(SessionStatus::Stopped);
    }

    pub fn reconcile(&mut self, state: &SessionState) {
        if state.is_streaming {
            self.start();
        }
        self.compacting = state.is_compacting;
        // isStreaming can be false between low-level runs or while a dialog
        // blocks a tool. Only agent_settled can complete known active work.
    }

    pub fn apply_event(&mut self, event: &Event) {
        match event {
            Event::AgentStart => self.start(),
            Event::Response {
                id,
                command,
                success,
                data,
                ..
            } if command == "prompt" && self.prompt_id.as_deref() == Some(id) => {
                self.prompt_id = None;
                if !success {
                    self.fail();
                } else if data
                    .as_ref()
                    .and_then(|value| value.get("disposition"))
                    .and_then(Value::as_str)
                    == Some("handled")
                {
                    self.finish(SessionStatus::default());
                }
            }
            Event::MessageEnd { value } => {
                let message = value.get("message").unwrap_or(value);
                if message.get("role").and_then(Value::as_str) == Some("assistant") {
                    self.outcome = match message.get("stopReason").and_then(Value::as_str) {
                        Some("error") => SessionStatus::Failed,
                        Some("aborted") => SessionStatus::Stopped,
                        Some("stop" | "length" | "toolUse") => SessionStatus::Completed,
                        _ => self.outcome,
                    };
                }
            }
            Event::AgentSettled { aborted } => {
                let had_work = self.status().is_in_progress();
                let outcome = if *aborted || self.outcome == SessionStatus::Stopped {
                    SessionStatus::Stopped
                } else if self.outcome == SessionStatus::Failed {
                    SessionStatus::Failed
                } else if had_work {
                    SessionStatus::Completed
                } else {
                    self.outcome
                };
                self.finish(outcome);
            }
            Event::AutoRetryStart { .. } => self.retrying = true,
            Event::AutoRetryEnd { value } => {
                self.retrying = false;
                if value.get("success").and_then(Value::as_bool) == Some(false) {
                    self.outcome = SessionStatus::Failed;
                }
            }
            Event::CompactionStart { .. } => self.compacting = true,
            Event::CompactionEnd { value } => {
                self.compacting = false;
                if value.get("errorMessage").and_then(Value::as_str).is_some() {
                    self.outcome = SessionStatus::Failed;
                }
            }
            Event::ExtensionUiRequest { method, value, .. }
                if method == "setStatus" && value["statusKey"] == crate::sandbox::STATUS_KEY =>
            {
                self.sandbox_failed = value["statusText"].is_string();
            }
            Event::ExtensionUiRequest { method, value, .. }
                if method == "setStatus"
                    && value["statusKey"] == crate::dialog::WITHDRAWN_KEY =>
            {
                if self
                    .pending_request
                    .as_ref()
                    .is_some_and(|pending| pending.value["title"] == value["statusText"])
                {
                    self.pending_request = None;
                }
            }
            Event::ExtensionUiRequest { id, method, value } => {
                if self.pending_request.is_none()
                    && DialogRequest::from_event(id.clone(), method, value).is_some()
                {
                    self.pending_request = Some(PendingSessionRequest {
                        id: id.clone(),
                        method: method.clone(),
                        value: value.clone(),
                        approval: ApprovalRequest::from_event(id.clone(), method, value).is_some(),
                    });
                }
            }
            // A timed-out question has resumed on pi's side. Its next
            // assistant turn retires the request even without a UI reply.
            Event::TurnStart => self.pending_request = None,
            Event::ProcessExited => {
                let status = self.status();
                *self = Self::from_status(
                    if status.is_in_progress() || status == SessionStatus::Idle {
                        SessionStatus::Disconnected
                    } else {
                        status
                    },
                );
            }
            _ => {}
        }
    }
}

impl super::OrbitApp {
    pub(super) fn remember_session_outcome(
        &mut self,
        path: std::path::PathBuf,
        status: SessionStatus,
    ) {
        if !status.is_in_progress() {
            self.session_outcomes.insert(path, status);
        }
    }

    pub(super) fn sidebar_session_statuses(
        &self,
    ) -> std::collections::HashMap<std::path::PathBuf, SessionStatus> {
        let mut statuses = self.session_outcomes.clone();
        for (path, parked) in &self.lives {
            statuses.insert(path.clone(), parked.execution.status());
        }
        if let Some(path) = self
            .current_session_path
            .as_ref()
            .filter(|_| self.remote.is_none())
        {
            statuses.insert(path.clone(), self.execution.status());
        }
        statuses
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_question_taken_back_is_no_longer_waited_for() {
        let event = |method: &str, value: Value| Event::ExtensionUiRequest {
            id: "q".into(),
            method: method.into(),
            value,
        };
        let title = "[orbit-guard] sandbox-site\ta.com — curl a.com";
        let mut state = SessionExecution::default();
        state.start();
        state.apply_event(&event("select", json!({"title": title, "options": ["Deny"]})));
        assert_eq!(state.status(), SessionStatus::WaitingApproval);
        let take_back = |text: &str| event("setStatus", json!({"statusKey": crate::dialog::WITHDRAWN_KEY, "statusText": text}));
        state.apply_event(&take_back("[orbit-guard] sandbox-site\tb.com — curl b.com"));
        assert_eq!(state.status(), SessionStatus::WaitingApproval);
        state.apply_event(&take_back(title));
        assert_eq!(state.status(), SessionStatus::Running);
    }

    #[test]
    fn a_failed_sandbox_is_remembered_until_the_guard_says_it_works() {
        let source = include_str!("../../../../contrib/orbit-guard-extension/sandbox-tool.js");
        assert!(source.contains(&format!("STATUS = \"{}\";", crate::sandbox::STATUS_KEY)));
        let say = |key: &str, text: Option<&str>| Event::ExtensionUiRequest {
            id: "s".into(),
            method: "setStatus".into(),
            value: json!({"statusKey": key, "statusText": text}),
        };
        let mut state = SessionExecution::default();
        state.apply_event(&say("other", Some("unavailable")));
        assert!(!state.sandbox_failed);
        state.apply_event(&say("orbit-sandbox", Some("unavailable")));
        assert!(state.sandbox_failed);
        assert!(state.pending_request.is_none());
        state.start();
        state.apply_event(&Event::AgentSettled { aborted: false });
        assert!(state.sandbox_failed, "it outlives the turn");
        state.stop();
        assert!(state.sandbox_failed);
        state.apply_event(&say("orbit-sandbox", None));
        assert!(!state.sandbox_failed);
        state.apply_event(&say("orbit-sandbox", Some("unavailable")));
        state.apply_event(&Event::ProcessExited);
        assert!(!state.sandbox_failed, "a new process speaks for itself");
    }

    #[test]
    fn the_voice_says_each_new_status_of_one_chat_and_nothing_on_a_switch() {
        let (one, two) = (Path::new("/one"), Path::new("/two"));
        let mut voice = StatusVoice::default();
        assert_eq!(voice.update(None, SessionStatus::Idle), "");
        assert_eq!(voice.update(None, SessionStatus::Running), "Running");
        // Saved mid-turn: still the same chat.
        assert_eq!(voice.update(Some(one), SessionStatus::Running), "Running");
        assert_eq!(
            voice.update(Some(one), SessionStatus::WaitingApproval),
            "Waiting for approval"
        );
        assert_eq!(voice.update(Some(one), SessionStatus::Completed), "Completed");
        // The other chat finished long ago.
        assert_eq!(voice.update(Some(two), SessionStatus::Failed), "");
        assert_eq!(voice.update(Some(two), SessionStatus::Failed), "");
        assert_eq!(voice.update(None, SessionStatus::Idle), "");
    }

    #[test]
    fn agent_end_does_not_complete_queued_or_retrying_work() {
        let mut state = SessionExecution::default();
        state.apply_event(&Event::AgentStart);
        state.apply_event(&Event::AgentEnd { will_retry: false });
        assert_eq!(state.status(), SessionStatus::Running);
        state.apply_event(&Event::AgentSettled { aborted: false });
        assert_eq!(state.status(), SessionStatus::Completed);
        state.reconcile(&SessionState::default());
        assert_eq!(state.status(), SessionStatus::Completed);
    }

    #[test]
    fn settled_failure_and_abort_are_distinct_from_completion() {
        let mut state = SessionExecution::default();
        state.start();
        state.apply_event(&Event::MessageEnd {
            value: json!({"message": {
                "role": "assistant", "stopReason": "error", "errorMessage": "unavailable"
            }}),
        });
        state.apply_event(&Event::AgentSettled { aborted: false });
        assert_eq!(state.status(), SessionStatus::Failed);
        state.start();
        state.apply_event(&Event::AgentSettled { aborted: true });
        assert_eq!(state.status(), SessionStatus::Stopped);
    }

    #[test]
    fn successful_retry_replaces_the_failed_attempt() {
        let mut state = SessionExecution::default();
        state.start();
        state.apply_event(&Event::MessageEnd {
            value: json!({"message": {
                "role": "assistant", "stopReason": "error"
            }}),
        });
        state.apply_event(&Event::AutoRetryStart { value: json!({}) });
        assert_eq!(state.status(), SessionStatus::Retrying);
        state.apply_event(&Event::AgentStart);
        assert_eq!(state.status(), SessionStatus::Retrying);
        state.apply_event(&Event::MessageEnd {
            value: json!({"message": {
                "role": "assistant", "stopReason": "stop"
            }}),
        });
        state.apply_event(&Event::AutoRetryEnd {
            value: json!({"success": true}),
        });
        state.apply_event(&Event::AgentSettled { aborted: false });
        assert_eq!(state.status(), SessionStatus::Completed);
    }

    #[test]
    fn compaction_temporarily_overrides_running_and_completed() {
        for initial in [SessionStatus::Running, SessionStatus::Completed] {
            let mut state = SessionExecution::from_status(initial);
            if initial == SessionStatus::Running {
                state.start();
            }
            state.apply_event(&Event::CompactionStart { value: json!({}) });
            assert_eq!(state.status(), SessionStatus::Compacting);
            state.apply_event(&Event::CompactionEnd { value: json!({}) });
            assert_eq!(state.status(), initial);
        }
    }

    #[test]
    fn only_a_matching_response_clears_a_waiting_request() {
        let mut state = SessionExecution::default();
        state.start();
        state.apply_event(&Event::ExtensionUiRequest {
            id: "approval".into(),
            method: "select".into(),
            value: json!({"title": "[orbit-guard] bash\trm file", "options": ["Allow", "Deny"]}),
        });
        assert_eq!(state.status(), SessionStatus::WaitingApproval);
        state.reconcile(&SessionState::default());
        state.respond("other");
        assert_eq!(state.status(), SessionStatus::WaitingApproval);
        state.respond("approval");
        assert_eq!(state.status(), SessionStatus::Running);
    }

    #[test]
    fn input_waits_but_status_widgets_do_not() {
        let mut state = SessionExecution::default();
        state.start();
        state.apply_event(&Event::ExtensionUiRequest {
            id: "widget".into(),
            method: "setStatus".into(),
            value: json!({}),
        });
        assert_eq!(state.status(), SessionStatus::Running);
        state.apply_event(&Event::ExtensionUiRequest {
            id: "question".into(),
            method: "input".into(),
            value: json!({"title": "Which file?"}),
        });
        assert_eq!(state.status(), SessionStatus::WaitingInput);
        state.apply_event(&Event::TurnStart);
        assert_eq!(state.status(), SessionStatus::Running);
    }

    #[test]
    fn process_exit_cannot_turn_active_work_into_completed() {
        let mut state = SessionExecution::default();
        state.start();
        state.apply_event(&Event::ProcessExited);
        assert_eq!(state.status(), SessionStatus::Disconnected);
        state.reconcile(&SessionState::default());
        assert_eq!(state.status(), SessionStatus::Disconnected);
    }

    #[test]
    fn an_idle_snapshot_and_child_exit_do_not_erase_a_result() {
        for outcome in [
            SessionStatus::Completed,
            SessionStatus::Failed,
            SessionStatus::Stopped,
        ] {
            let mut state = SessionExecution::from_status(outcome);
            state.reconcile(&SessionState::default());
            state.apply_event(&Event::ProcessExited);
            assert_eq!(state.status(), outcome);
        }
    }

    #[test]
    fn an_extension_command_cannot_leave_an_optimistic_run_spinning() {
        let mut state = SessionExecution::default();
        state.start();
        state.prompt_id = Some("send-1".into());
        state.apply_event(&Event::Response {
            id: "other-command".into(),
            command: "prompt".into(),
            success: true,
            data: Some(json!({"disposition": "handled"})),
            error: None,
        });
        assert_eq!(state.status(), SessionStatus::Running);
        state.apply_event(&Event::Response {
            id: "send-1".into(),
            command: "prompt".into(),
            success: true,
            data: Some(json!({"disposition": "handled"})),
            error: None,
        });
        assert_eq!(state.status(), SessionStatus::Idle);
    }

    #[test]
    fn rejected_prompts_and_exhausted_retries_are_failed_not_completed() {
        let mut state = SessionExecution::default();
        state.start();
        state.prompt_id = Some("send-1".into());
        state.apply_event(&Event::Response {
            id: "send-1".into(),
            command: "prompt".into(),
            success: false,
            data: None,
            error: Some("invalid model".into()),
        });
        assert_eq!(state.status(), SessionStatus::Failed);
        state.start();
        state.apply_event(&Event::AutoRetryStart { value: json!({}) });
        state.apply_event(&Event::AutoRetryEnd {
            value: json!({"success": false}),
        });
        state.apply_event(&Event::AgentSettled { aborted: false });
        assert_eq!(state.status(), SessionStatus::Failed);
    }

    #[test]
    fn tool_failure_is_not_session_failure() {
        let mut state = SessionExecution::default();
        state.start();
        state.apply_event(&Event::ToolExecutionEnd {
            value: json!({"isError": true}),
        });
        assert_eq!(state.status(), SessionStatus::Running);
        state.apply_event(&Event::AgentSettled { aborted: false });
        assert_eq!(state.status(), SessionStatus::Completed);
    }
}
