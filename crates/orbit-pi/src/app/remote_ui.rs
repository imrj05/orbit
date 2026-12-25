//! Remote (SSH) sessions in the app: where a new task runs, the one spawn
//! seam every restart goes through, and the honest "not on this machine"
//! state for surfaces that read the local disk. Hosts are managed in
//! Settings → Remote hosts (`remote_hosts_ui.rs`).
//!
//! Git, Review, Explorer and file previews read from the host. Worktrees
//! remain unavailable rather than showing the wrong machine's files.

use super::*;
use crate::remote_hosts::RemoteHost;
use crate::ui::prelude::*;

/// The durable run a remote client is attached to. Only the transport is
/// replaceable: run id, workspace and trust bind the next attachment.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct SupervisedRun {
    pub(crate) run_id: String,
    pub(crate) account: String,
    pub(crate) workspace: PathBuf,
    pub(crate) trust: bool,
    pub(crate) session_id: Option<String>,
    pub(crate) path: Option<PathBuf>,
}

/// Where a new task runs.
pub(crate) enum TaskPlace {
    /// A local folder; it becomes the current workspace.
    Folder(PathBuf),
    /// A configured remote host; the local workspace is left as it was.
    Remote(RemoteHost),
    Reattach(RemoteHost, SupervisedRun),
}

pub(super) struct LocalPi {
    client: PiClient,
    #[cfg(target_os = "macos")]
    computer: Option<crate::computer_use::host::ComputerUseHost>,
}

impl LocalPi {
    #[cfg(all(test, unix))]
    pub(super) fn for_test(client: PiClient) -> Self {
        Self {
            client,
            #[cfg(target_os = "macos")]
            computer: None,
        }
    }

    pub(super) fn client(&self) -> &PiClient {
        &self.client
    }

    /// Keep it as a chat in the background that was never on screen.
    pub(super) fn into_parked(
        self,
        workspace: PathBuf,
        transcript: Transcript,
        turns: crate::turn_review::TurnClock,
        mcp_stamp: u64,
    ) -> ParkedSession {
        ParkedSession {
            client: self.client,
            workspace: Some(workspace),
            #[cfg(target_os = "macos")]
            computer: self.computer,
            #[cfg(target_os = "macos")]
            computer_access: None,
            #[cfg(target_os = "macos")]
            computer_dock: Default::default(),
            transcript,
            busy: false,
            execution: SessionExecution::default(),
            interaction: ParkedInteraction::default(),
            retry_detail: None,
            mcp_stamp,
            turns,
            widgets: Vec::new(),
            queue: PendingQueue::default(),
            queue_images: Default::default(),
            shell: Default::default(),
            tree_moves: false,
            review_sync: Default::default(),
            parked_at: Instant::now(),
        }
    }

    pub(super) fn install(self, _app: &mut OrbitApp) -> PiClient {
        #[cfg(target_os = "macos")]
        {
            _app.computer = self.computer;
        }
        self.client
    }
}

impl OrbitApp {
    pub(super) fn open_remote_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = &self.remote else {
            return;
        };
        if let Err(error) = host.target().and_then(|target| {
            self.terminal_panel
                .update(cx, |panel, cx| panel.new_remote_tab(target, window, cx))
        }) {
            self.toast_error(format!("{error:#}"));
        }
        cx.notify();
    }

    /// Spawn pi for the session this view is showing: on the remote host
    /// while the session is remote, otherwise locally in `workspace`. Every
    /// restart path (Start, reconnect, MCP apply, forced-stop respawn) goes
    /// through here so a remote session never quietly comes back local.
    pub(super) fn spawn_pi(
        &mut self,
        workspace: &Path,
        apply_default: bool,
    ) -> anyhow::Result<orbit_rpc::PiClient> {
        let decision = self.project_trust_for(workspace);
        self.prompt_for_unknown_trust(workspace, decision);
        let approve_project = decision.is_trusted();
        // Every caller replaces the active client with this spawn's result
        // (or clears it on failure), so the host paired with the outgoing
        // client goes now: dropping it revokes every grant. A remote session
        // never gets a host.
        #[cfg(target_os = "macos")]
        self.drop_computer_host();
        match self.remote.clone() {
            Some(host) => {
                let secret = self.remote_secret(&host);
                let target = host.target()?;
                let workflow = self.remote_launch_workflow().map(WorkflowMode::as_wire);
                if std::env::var("ORBIT_SUPERVISED_REMOTE").as_deref() == Ok("1") {
                    let trust = approve_project;
                    anyhow::ensure!(
                        self.supervised_run.is_none(),
                        "reattach the existing remote run instead"
                    );
                    let run = SupervisedRun {
                        run_id: format!(
                            "run-{}-{:x}",
                            std::process::id(),
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_nanos()
                        ),
                        account: host.account_key(),
                        workspace: PathBuf::from(&target.dir),
                        trust,
                        session_id: None,
                        path: None,
                    };
                    let client = self.extensions.spawn_remote_supervised(
                        &host,
                        &target,
                        secret.as_deref(),
                        workflow,
                        trust,
                        &run.run_id,
                        0,
                        true,
                    )?;
                    self.supervised_run = Some(run);
                    Ok(client)
                } else {
                    self.supervised_run = None;
                    self.extensions.spawn_remote(
                        &target,
                        secret.as_deref(),
                        workflow,
                        approve_project,
                    )
                }
            }
            None => {
                let launch = self.prepare_local_pi(workspace, apply_default, approve_project)?;
                Ok(launch()?.install(self))
            }
        }
    }

    /// Snapshot MCP secrets and trust settings on the UI thread. The launch itself
    /// owns its inputs so New Session can run it on the background executor.
    pub(super) fn prepare_local_pi(
        &mut self,
        workspace: &Path,
        apply_default: bool,
        approve_project: bool,
    ) -> anyhow::Result<impl FnOnce() -> anyhow::Result<LocalPi> + Send + 'static> {
        let mcp_env = if approve_project {
            self.mcp.secret_env()
        } else {
            Vec::new()
        };
        let workspace = workspace.to_owned();
        let extensions = self.extensions.clone();
        Ok(move || {
            #[cfg(target_os = "macos")]
            let computer = super::computer_use_ui::start_host(&extensions);
            #[cfg(target_os = "macos")]
            let computer_socket = computer.as_ref().map(|host| host.socket_path());
            #[cfg(not(target_os = "macos"))]
            let computer_socket: Option<&Path> = None;
            let client = extensions.spawn(
                &workspace,
                apply_default,
                &mcp_env,
                approve_project,
                computer_socket,
            )?;
            Ok(LocalPi {
                #[cfg(target_os = "macos")]
                computer: super::computer_use_ui::pair_host(computer, Some(&client)),
                client,
            })
        })
    }

    pub(super) fn on_supervisor_connected(&mut self, cx: &mut Context<Self>) {
        self.runtime.alive = true;
        self.runtime.exited = false;
        if let Some(host) = &self.remote {
            self.remote_session_status.remove(&host.account_key());
        }
        cx.notify();
    }

    pub(super) fn on_supervisor_disconnected(&mut self, cx: &mut Context<Self>) {
        // A command's answer is lost with the bridge; its stored result comes
        // back with the conversation.
        self.shell = Default::default();
        let Some(host) = &self.remote else {
            return;
        };
        self.remote_session_status.insert(
            host.account_key(),
            remote_sessions_ui::RemoteListStatus::Disconnected,
        );
        // This is only the SSH bridge. The supervisor still owns the agent.
        self.runtime.alive = false;
        self.runtime.exited = false;
        let retry = self.client.as_ref().is_some_and(|client| {
            let stderr = client.recent_stderr(200).join("\n");
            !orbit_rpc::remote::is_auth_failure(&stderr)
                && orbit_rpc::remote::host_key_problem(&stderr).is_none()
        });
        if retry {
            self.reconnect_remote(cx);
        } else {
            self.client = None;
            self.clear_remote_interactions();
            self.abort_sent_at = None;
            self.auth.on_disconnect();
            self.quota.on_disconnect();
            self.cancel_remote_reconnect(cx);
        }
        cx.notify();
    }

    pub(super) fn on_supervisor_error(
        &mut self,
        code: &str,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        if code == orbit_rpc::client::StartFailure::CODE {
            // Install or launch failed beside a waiting bridge: no agent ever
            // started, so there is no run to reattach or recover.
            self.client = None;
            self.supervised_run = None;
            self.on_supervisor_disconnected(cx);
        } else if matches!(
            code,
            "identity_mismatch" | "protocol_mismatch" | "bad_version" | "bad_hello"
        ) {
            self.client = None;
            self.on_supervisor_disconnected(cx);
        }
        self.toast_warning(tr!(
            "remote.supervisor_error",
            code = code.to_owned(),
            error = message.to_owned()
        ));
        cx.notify();
    }

    /// The workflow mode a remote pi starts in. The host's store has no entry
    /// for a session it has not started yet, so the launch carries the mode
    /// as `ORBIT_WORKFLOW_MODE`: a New Task choice, an exact stored mode when
    /// one exists, otherwise Build for a new session. Resumed or ambiguous
    /// sessions get no launch value, so their own store or branch record
    /// decides instead of an invented Build masking Plan/Ask.
    pub(super) fn remote_launch_workflow(&self) -> Option<WorkflowMode> {
        if let Some(mode) = self.workflow_pending {
            return Some(mode);
        }
        // A resumed session's own store entry or branch record decides. An
        // invalid/missing local value must never be normalized to Build and
        // then used to mask a valid Plan/Ask branch entry.
        if self.remote_resuming {
            return None;
        }
        match self.session_id.as_deref() {
            Some(session_id) => crate::workflow::load_valid_for(session_id),
            None => Some(WorkflowMode::default()),
        }
    }

    /// Mirror a workflow change into the host's `~/.orbit-pi/workflow.json`,
    /// which the workflow extension there reads on every hook. Runs over a
    /// short ssh of its own, off the UI thread; a failure says the mode did
    /// not reach the host rather than letting the chip claim it did.
    pub(super) fn sync_remote_workflow(
        &mut self,
        session_id: String,
        mode: WorkflowMode,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.remote.clone() else {
            return;
        };
        let secret = self.remote_secret(&host);
        cx.spawn(async move |this, cx| {
            let host_name = host.name.clone();
            let host_for_text = host.clone();
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    crate::remote_hosts::set_workflow_mode(
                        &host,
                        secret.as_deref(),
                        &session_id,
                        mode.as_wire(),
                    )
                })
                .await;
            if let Err(failure) = outcome {
                let _ = this.update(cx, |app, cx| {
                    app.toast_warning(tr!(
                        "remote.workflow_sync_failed",
                        mode = mode.label(),
                        host = host_name,
                        error = super::remote_providers_ui::failure_text(failure, &host_for_text)
                    ));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// The remote host's name while the active session runs there.
    pub(super) fn remote_host_name(&self) -> Option<&str> {
        self.remote.as_ref().map(|host| host.name.as_str())
    }

    /// Say why a local-disk surface is unavailable, instead of opening it on
    /// the wrong machine. Returns whether the caller should stop.
    pub(super) fn block_local_surface_for_remote(&mut self) -> bool {
        let Some(name) = self.remote_host_name().map(str::to_owned) else {
            return false;
        };
        self.toast_info(tr!("remote.surface_unavailable", host = name));
        true
    }
}

/// The Worktrees page while the session is remote.
pub(super) fn remote_unavailable(theme: Theme, host: &str) -> AnyElement {
    empty_state(
        theme,
        "icons/server-stack.svg",
        &tr!("remote.unavailable_title", host = host.to_string()),
        Some(&tr!("remote.unavailable_detail")),
        EmptyFill::Full,
    )
}
