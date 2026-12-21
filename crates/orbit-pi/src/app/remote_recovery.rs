//! Replace a lost SSH bridge, never the remote process. Reopening a saved
//! sidebar row uses the same path and never sends switch_session or a prompt.
use super::remote_ui::SupervisedRun;
use super::*;
use crate::remote_hosts::RemoteHost;
use orbit_rpc::client::{RecoveredSession, RecoveryFailure};
use std::sync::atomic::{AtomicBool, Ordering};

const BACKOFF: [u64; 4] = [0, 1, 3, 8];
const SOURCE: &str = "remote_reconnect";

/// What a durable remote agent is doing, as far as Orbit can know. `Unknown`
/// is deliberate: a run persisted by an earlier Orbit may be gone, and this
/// app must not claim it is running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RemoteAgentState {
    Running,
    Disconnected,
    Stopped,
    Unknown,
}

impl RemoteAgentState {
    pub(super) fn label(self) -> String {
        match self {
            Self::Running => tr!("remote_agents.running"),
            Self::Disconnected => tr!("remote_agents.disconnected"),
            Self::Stopped => tr!("remote_agents.stopped"),
            Self::Unknown => tr!("remote_agents.unknown"),
        }
    }
}

#[derive(Default)]
pub(super) struct Recovery {
    pub(super) runs: Vec<SupervisedRun>,
    /// Runs observed ending in this app session. Kept out of the persisted
    /// list so Orbit never offers a dead run as recoverable.
    pub(super) stopped: Vec<SupervisedRun>,
    pub(super) unavailable: bool,
    pub(super) requests: Vec<Event>,
    cancel: Option<Arc<AtomicBool>>,
    save: Option<gpui::Task<()>>,
}

impl Recovery {
    pub(super) fn retrying(&self) -> bool {
        self.cancel.is_some()
    }

    fn cancel(&mut self) {
        if let Some(token) = self.cancel.take() {
            token.store(true, Ordering::Release);
        }
    }
}

pub(super) fn load_runs(path: &Path) -> std::io::Result<Vec<SupervisedRun>> {
    use std::io::{Error, ErrorKind, Read};
    let file = match fs::File::open(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        other => other?,
    };
    let runs: Vec<SupervisedRun> =
        serde_json::from_reader(file.take(4 * 1024 * 1024)).map_err(Error::other)?;
    if runs.iter().any(|r| {
        r.path.is_none()
            || r.session_id.as_deref().is_none_or(str::is_empty)
            || orbit_rpc::remote::validate_run_id(&r.run_id).is_err()
    }) {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(runs)
}

impl SupervisedRun {
    fn allowed(&self, hosts: &[RemoteHost]) -> bool {
        let Some(dir) = self.workspace.to_str() else {
            return false;
        };
        dir.starts_with('/')
            && !dir.split('/').any(|p| p == "..")
            && hosts.iter().any(|h| {
                h.enabled
                    && h.account_key() == self.account
                    && crate::remote_sessions::belongs_to(dir, &h.dir)
            })
    }
}

impl OrbitApp {
    fn save_remote_runs(&mut self, cx: &mut Context<Self>) {
        if self.remote_recovery.unavailable {
            return;
        }
        let path = workspace_store_dir().join("remote-runs.json");
        let runs = self.remote_recovery.runs.clone();
        let previous = self.remote_recovery.save.take();
        self.remote_recovery.save = Some(cx.background_executor().spawn(async move {
            if let Some(task) = previous {
                task.await;
            }
            if runs.is_empty() {
                let _ = fs::remove_file(path);
            } else if let Ok(data) = serde_json::to_string(&runs) {
                let _ = crate::mcp::config::write_atomic_secure(&path, &data);
            }
        }));
    }

    pub(super) fn remember_remote_run(&mut self, data: &Value, cx: &mut Context<Self>) {
        let Some(run) = &mut self.supervised_run else {
            return;
        };
        let (Some(path), Some(id)) = (data["sessionFile"].as_str(), data["sessionId"].as_str())
        else {
            return;
        };
        // A fresh pi can reply before a requested switch_session has landed.
        if self.current_session_path.as_deref() != Some(Path::new(path)) || id.is_empty() {
            return;
        }
        run.session_id = Some(id.to_owned());
        run.path = Some(path.into());
        let runs = &mut self.remote_recovery.runs;
        if !run.allowed(&self.remote_hosts) || runs.contains(run) {
            return;
        }
        runs.retain(|r| r.account != run.account || (r.path != run.path && r.run_id != run.run_id));
        runs.push(run.clone());
        self.save_remote_runs(cx);
    }

    pub(super) fn prune_remote_runs(&mut self, cx: &mut Context<Self>) {
        let runs = &mut self.remote_recovery.runs;
        let before = runs.len();
        runs.retain(|run| run.allowed(&self.remote_hosts));
        if runs.len() != before {
            self.save_remote_runs(cx);
        }
        if self.remote_recovery.retrying() && !self.can_reconnect_remote() {
            self.cancel_remote_reconnect(cx);
        }
    }

    pub(super) fn forget_exited_run(&mut self, cx: &mut Context<Self>) {
        if let Some(run) = self.supervised_run.take() {
            self.leave_remote_recovery();
            self.remote_recovery
                .runs
                .retain(|r| r.run_id != run.run_id || r.account != run.account);
            if run.allowed(&self.remote_hosts)
                && !self
                    .remote_recovery
                    .stopped
                    .iter()
                    .any(|stopped| stopped.run_id == run.run_id && stopped.account == run.account)
            {
                self.remote_recovery.stopped.push(run);
            }
            self.save_remote_runs(cx);
        }
    }

    /// Every durable run Orbit knows for `host`: the recoverable list plus
    /// those this app watched stop. Newest run id first, stable otherwise.
    pub(super) fn remote_runs_for(&self, host: &RemoteHost) -> Vec<SupervisedRun> {
        let account = host.account_key();
        let mut seen = std::collections::HashSet::new();
        self.supervised_run
            .iter()
            .chain(self.remote_recovery.runs.iter())
            .chain(self.remote_recovery.stopped.iter())
            .filter(|run| {
                run.account == account && seen.insert((run.run_id.clone(), run.account.clone()))
            })
            .cloned()
            .collect()
    }

    /// Whether deleting the host session file at `path` could pull history
    /// from under an agent: it is the session open in this window on that
    /// account, or a supervised run Orbit knows for it — attached, detached
    /// after a switch, or restored as `Unknown` — has not been seen to stop.
    pub(super) fn remote_session_delete_blocked(&self, host: &RemoteHost, path: &str) -> bool {
        let account = host.account_key();
        let open = self
            .remote
            .as_ref()
            .is_some_and(|open| open.account_key() == account)
            && self.current_session_path.as_deref() == Some(Path::new(path));
        open || self.remote_runs_for(host).iter().any(|run| {
            run.path.as_deref() == Some(Path::new(path))
                && self.remote_agent_state(run) != RemoteAgentState::Stopped
        })
    }

    pub(super) fn remote_agent_state(&self, run: &SupervisedRun) -> RemoteAgentState {
        if self
            .remote_recovery
            .stopped
            .iter()
            .any(|stopped| stopped.run_id == run.run_id && stopped.account == run.account)
        {
            return RemoteAgentState::Stopped;
        }
        let current = self
            .supervised_run
            .as_ref()
            .is_some_and(|current| current.run_id == run.run_id && current.account == run.account);
        if !current {
            return RemoteAgentState::Unknown;
        }
        if self.remote_recovery.retrying() {
            return RemoteAgentState::Disconnected;
        }
        if self.client.is_some() && self.runtime_is_live() {
            return RemoteAgentState::Running;
        }
        if self.runtime.exited {
            return RemoteAgentState::Stopped;
        }
        RemoteAgentState::Disconnected
    }

    /// Open the run again. The current detached run reconnects in place; a
    /// historical one goes through the normal guarded reattach path.
    pub(super) fn reattach_remote_agent(
        &mut self,
        host: &RemoteHost,
        run: &SupervisedRun,
        cx: &mut Context<Self>,
    ) {
        if self.remote_detached()
            && self
                .supervised_run
                .as_ref()
                .is_some_and(|current| current.run_id == run.run_id)
        {
            self.reconnect_remote(cx);
            return;
        }
        self.start_task_at(
            super::remote_ui::TaskPlace::Reattach(host.clone(), run.clone()),
            cx,
        );
    }

    /// Drop the SSH bridge while the supervisor keeps owning the agent.
    pub(super) fn disconnect_remote_agent(&mut self, run: &SupervisedRun, cx: &mut Context<Self>) {
        if self
            .supervised_run
            .as_ref()
            .is_some_and(|current| current.run_id == run.run_id)
            && self.client.is_some()
        {
            self.drop_client();
            self.runtime.alive = false;
            self.runtime.exited = false;
            self.cancel_remote_reconnect(cx);
        }
    }

    /// Explicitly stop a run. The current attached bridge asks the supervisor
    /// directly; another run gets a short bridge of its own that sends the
    /// stop and waits for the host to confirm the exit before it closes. Only
    /// a confirmed exit removes the saved run.
    pub(super) fn stop_remote_agent(
        &mut self,
        host: &RemoteHost,
        run: &SupervisedRun,
        cx: &mut Context<Self>,
    ) {
        if self
            .supervised_run
            .as_ref()
            .is_some_and(|current| current.run_id == run.run_id)
            && self.client.is_some()
        {
            self.runtime_stop(cx);
            return;
        }
        if self
            .supervised_run
            .as_ref()
            .is_some_and(|current| current.run_id == run.run_id)
        {
            self.cancel_remote_reconnect(cx);
        }
        let host = host.clone();
        let run = run.clone();
        let stopped_run = run.clone();
        let secret = self.remote_secret(&host);
        let extensions = self.extensions.clone();
        cx.spawn(async move |this, cx| {
            let target = match host.target() {
                Ok(target) => target,
                Err(_) => {
                    let _ = this.update(cx, |app, cx| {
                        app.toast_error(tr!("remote_agents.stop_failed", host = host.name.clone()));
                        cx.notify();
                    });
                    return;
                }
            };
            let host_for_spawn = host.clone();
            let run_for_spawn = run.clone();
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let client = extensions.spawn_remote_supervised(
                        &host_for_spawn,
                        &target,
                        secret.as_deref(),
                        None,
                        run_for_spawn.trust,
                        &run_for_spawn.run_id,
                        0,
                        false,
                    )?;
                    // Wait for the host's exit frame before this bridge is
                    // dropped and the saved run forgotten: a slow link or a
                    // refused attach must leave the run recoverable.
                    client.stop_supervised_and_wait(std::time::Duration::from_secs(15))?;
                    Ok::<_, anyhow::Error>(())
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if outcome.is_ok() {
                    app.remote_recovery
                        .runs
                        .retain(|known| known.run_id != stopped_run.run_id);
                    if !app
                        .remote_recovery
                        .stopped
                        .iter()
                        .any(|known| known.run_id == stopped_run.run_id)
                    {
                        app.remote_recovery.stopped.push(stopped_run);
                    }
                    app.save_remote_runs(cx);
                    app.toast_info(tr!(
                        "remote_agents.stop_requested",
                        host = host.name.clone()
                    ));
                } else {
                    app.toast_error(tr!("remote_agents.stop_failed", host = host.name.clone()));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn remote_detached(&self) -> bool {
        self.supervised_run.is_some() && self.client.is_none()
    }

    fn can_reconnect_remote(&self) -> bool {
        let (Some(run), Some(host)) = (&self.supervised_run, &self.remote) else {
            return false;
        };
        !self.account_switching
            && run.allowed(&self.remote_hosts)
            && run.account == host.account_key()
            && run.workspace == Path::new(&host.dir)
            && run.trust == self.project_trust_for(&run.workspace).is_trusted()
            && run.path == self.current_session_path
    }

    pub(super) fn clear_remote_interactions(&mut self) {
        // Do not let a stale click or a committed questionnaire answer a new
        // request. Only the fresh supervisor snapshot can restore a decision.
        self.dialog = None;
        self.approval = None;
        self.dialog_focus_pending = false;
        self.approval_focus_pending = false;
        self.ask = None;
        self.ask_replay = None;
        self.ask_tool_id = None;
        self.ask_questions.clear();
        self.ask_focus_pending = false;
        self.custom_ui.clear();
        self.custom_ui_focus_pending = false;
        self.remote_recovery.requests.clear();
    }

    pub(super) fn leave_remote_recovery(&mut self) {
        self.remote_recovery.cancel();
        self.remote_recovery.requests.clear();
        self.clear_error_from(SOURCE);
    }

    pub(super) fn cancel_remote_reconnect(&mut self, cx: &mut Context<Self>) {
        self.remote_recovery.cancel();
        self.set_error_from(SOURCE, tr!("remote.transport_disconnected"));
        cx.notify();
    }

    pub(super) fn reconnect_remote(&mut self, cx: &mut Context<Self>) {
        if self.remote_recovery.retrying() {
            return;
        }
        self.client = None;
        self.runtime.alive = false;
        self.runtime.exited = false;
        self.abort_sent_at = None;
        self.clear_remote_interactions();
        self.auth.on_disconnect();
        self.quota.on_disconnect();
        if !self.can_reconnect_remote() {
            self.cancel_remote_reconnect(cx);
            return;
        }
        let token = Arc::new(AtomicBool::new(false));
        self.remote_recovery.cancel = Some(token.clone());
        cx.spawn(async move |this, cx| {
            for (attempt, delay) in BACKOFF.into_iter().enumerate() {
                if delay != 0 {
                    cx.background_executor()
                        .timer(Duration::from_secs(delay))
                        .await;
                }
                if token.load(Ordering::Acquire) {
                    return;
                }
                let Ok(Some((host, run, extensions, secret))) = this.update(cx, |app, cx| {
                    if !app.can_reconnect_remote() {
                        app.cancel_remote_reconnect(cx);
                        return None;
                    }
                    let host = app.remote.clone()?;
                    app.set_error_from(
                        SOURCE,
                        tr!(
                            "remote.reconnecting",
                            host = host.name.clone(),
                            attempt = attempt + 1,
                            total = BACKOFF.len()
                        ),
                    );
                    cx.notify();
                    Some((
                        host.clone(),
                        app.supervised_run.clone()?,
                        app.extensions.clone(),
                        app.remote_secret(&host),
                    ))
                }) else {
                    return;
                };
                let cancelled = token.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        if cancelled.load(Ordering::Acquire) {
                            return Err(RecoveryFailure::Refused);
                        }
                        let target = host.target().map_err(|_| RecoveryFailure::Refused)?;
                        let client = extensions
                            .spawn_remote_supervised(
                                &host,
                                &target,
                                secret.as_deref(),
                                None,
                                run.trust,
                                &run.run_id,
                                0,
                                false,
                            )
                            .map_err(|_| RecoveryFailure::Refused)?;
                        let snapshot =
                            client.recover_supervised(run.session_id.as_deref(), &cancelled)?;
                        if let Some(path) = run.path.as_deref() {
                            if snapshot.state["sessionFile"].as_str().map(Path::new) != Some(path) {
                                return Err(RecoveryFailure::Refused);
                            }
                        }
                        Ok((client, snapshot))
                    })
                    .await;
                if token.load(Ordering::Acquire) {
                    return;
                }
                if matches!(result, Err(RecoveryFailure::Transport)) && attempt + 1 < BACKOFF.len()
                {
                    continue;
                }
                let _ = this.update(cx, |app, cx| {
                    if let Ok((client, snapshot)) = result {
                        if app.can_reconnect_remote() {
                            app.leave_remote_recovery();
                            app.adopt_client(client);
                            app.on_supervisor_connected(cx);
                            app.restore_remote_turn(snapshot, cx);
                            return;
                        }
                    }
                    app.cancel_remote_reconnect(cx);
                });
                break;
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn restore_remote_turn(
        &mut self,
        recovered: RecoveredSession,
        cx: &mut Context<Self>,
    ) {
        let RecoveredSession {
            mut state,
            messages,
            turn,
        } = recovered;
        self.pending_regenerate = None;
        self.pending_session_rename = None;
        self.pending_session_branch = None;
        self.prompt_in_flight = None;
        self.pending_follow_up = None;
        self.pending_agent_error = None;
        self.abort_requested = false;
        self.default_model_armed = false;
        self.retrying = false;
        self.retry_detail = None;
        self.reset_queue();
        self.execution = SessionExecution::default();
        // The turn fence is newer than get_state: settle or start may have
        // happened between the two reads.
        state["isStreaming"] = turn["active"].clone();
        self.on_response("get_state", true, Some(&state), None, "", &mut false, cx);
        self.apply_messages_snapshot(&messages, cx);
        self.turns.open = turn["active"] == true;
        self.queue = PendingQueue::from_value(&turn["queue"]);
        // Reattachment has no local provenance for the host's pending payloads.
        self.queue_images.may_have_images = !self.queue.is_empty();
        if turn["active"] == true
            && turn["partial"]["role"] == "assistant"
            && messages["messages"].as_array().and_then(|m| m.last()) != Some(&turn["partial"])
        {
            self.transcript.apply_event(&Event::MessageStart {
                value: turn["partial"].clone(),
            });
        }
        if let Some(requests) = turn["requests"].as_array() {
            self.remote_recovery.requests = requests
                .iter()
                .filter_map(|r| {
                    Some(Event::ExtensionUiRequest {
                        id: r["id"].as_str()?.into(),
                        method: r["method"].as_str()?.into(),
                        value: r.clone(),
                    })
                })
                .collect();
        }
        self.show_recovered_request(cx);
        self.busy = self.execution.status().is_in_progress();
        self.refresh_catalogs();
        self.probe_auth();
        self.refresh_remote_git(cx);
        cx.notify();
    }

    pub(super) fn show_recovered_request(&mut self, cx: &mut Context<Self>) {
        if self.dialog.is_some()
            || self.approval.is_some()
            || self.execution.pending_request.is_some()
        {
            return;
        }
        if let Some(event) = self.remote_recovery.requests.pop() {
            self.execution.apply_event(&event);
            if let Event::ExtensionUiRequest { id, method, value } = event {
                self.handle_extension_ui_request(id, &method, &value, cx);
            }
        }
    }
}
