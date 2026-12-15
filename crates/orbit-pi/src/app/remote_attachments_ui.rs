//! Non-image attachments on a remote session: confirmation, bounded upload
//! through ssh stdin, cancellation/cleanup, and completion-only host paths.
//! Image attachments stay on pi's unchanged prompt image payload.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use super::confirm_ui::PendingConfirm;
use super::*;
use crate::remote_hosts::RemoteHost;

/// Largest total queued upload for one batch, in addition to orbit-rpc's
/// per-file cap (`REMOTE_ATTACHMENT_MAX_BYTES`).
pub(super) const MAX_REMOTE_ATTACHMENT_TOTAL: u64 =
    orbit_rpc::remote::REMOTE_ATTACHMENT_MAX_BYTES * 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UploadRequestFile {
    pub(crate) upload_id: u64,
    pub(crate) path: PathBuf,
    pub(crate) name: String,
    pub(crate) size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct UploadRequest {
    pub(crate) host: RemoteHost,
    pub(crate) token: String,
    pub(crate) files: Vec<UploadRequestFile>,
}

enum UploadOutcome {
    Uploaded { path: String, name: String },
    Cancelled,
    Failed(String),
}

impl OrbitApp {
    // ── queue and confirm ──────────────────────────────────────────

    fn remote_upload_token(&mut self, host: &RemoteHost) -> String {
        let account = host.account_key();
        let session_key = self
            .current_session_path
            .as_deref()
            .map(|path| path.to_string_lossy().into_owned())
            .or_else(|| self.session_id.clone())
            .unwrap_or_else(|| "draft".into());
        if let Some((known_account, known_session, token)) = &self.remote_attachment_dir {
            if known_account == &account && known_session == &session_key {
                return token.clone();
            }
        }
        let stem = self
            .current_session_path
            .as_deref()
            .and_then(|path| path.file_stem())
            .and_then(|stem| stem.to_str())
            .filter(|stem| !stem.is_empty())
            .map(str::to_owned)
            .or_else(|| self.session_id.clone())
            .unwrap_or_else(|| {
                format!(
                    "draft-{}-{}",
                    std::process::id(),
                    SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_nanos()
                )
            });
        let mut cleaned: String = stem
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                    c
                } else {
                    '-'
                }
            })
            .take(48)
            .collect();
        if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
            cleaned = "session".into();
        }
        let token = format!("session-{cleaned}");
        self.remote_attachment_dir = Some((account, session_key, token.clone()));
        token
    }

    /// Queue one non-image file on a remote session. The file stays unreadable
    /// to the agent until the user confirms the destination/size prompt and
    /// the complete upload succeeds.
    pub(super) fn push_remote_file(
        &mut self,
        mut file: AttachedFile,
        host: RemoteHost,
        cx: &mut Context<Self>,
    ) {
        if file.size == 0 {
            self.toast_error(tr!("remote_attachments.empty_file"));
            cx.notify();
            return;
        }
        if file.size > orbit_rpc::remote::REMOTE_ATTACHMENT_MAX_BYTES {
            self.toast_error(tr!(
                "remote_attachments.too_large",
                name = file.name.clone(),
                limit = crate::attachments::human_bytes(
                    orbit_rpc::remote::REMOTE_ATTACHMENT_MAX_BYTES as usize
                )
            ));
            cx.notify();
            return;
        }
        let account = host.account_key();
        let queued_total: u64 = self
            .files
            .iter()
            .filter(|queued| {
                queued
                    .remote
                    .as_ref()
                    .is_some_and(|remote| remote.host.account_key() == account)
            })
            .map(|queued| queued.size)
            .sum();
        if queued_total.saturating_add(file.size) > MAX_REMOTE_ATTACHMENT_TOTAL {
            self.toast_error(tr!(
                "remote_attachments.total_too_large",
                limit = crate::attachments::human_bytes(MAX_REMOTE_ATTACHMENT_TOTAL as usize)
            ));
            cx.notify();
            return;
        }
        let token = self.remote_upload_token(&host);
        let upload_id = self.remote_upload_next_id.max(1);
        self.remote_upload_next_id = upload_id.wrapping_add(1).max(1);
        file.remote = Some(RemoteFileAttachment {
            host: host.clone(),
            upload_id,
            token: token.clone(),
            host_path: None,
            state: RemoteFileState::AwaitingConfirmation,
        });
        self.files.push(file.clone());
        let prompt_file = UploadRequestFile {
            upload_id,
            path: file.path,
            name: file.name,
            size: file.size,
        };
        match &mut self.pending_confirm {
            Some(PendingConfirm::UploadRemoteFiles {
                host: prompt_host,
                token: prompt_token,
                files,
                total,
            }) if prompt_host.account_key() == host.account_key() && prompt_token == &token => {
                files.push(prompt_file);
                *total += file.size;
            }
            None => self.request_confirm(
                PendingConfirm::UploadRemoteFiles {
                    host,
                    token,
                    files: vec![prompt_file],
                    total: file.size,
                },
                cx,
            ),
            Some(_) => {
                // Do not replace an unrelated confirmation; drop this one.
                self.files.retain(|queued| {
                    queued.remote.as_ref().map(|remote| remote.upload_id) != Some(upload_id)
                });
                self.toast_warning(tr!("remote_attachments.finish_dialog"));
            }
        }
        cx.notify();
    }

    /// Confirm prompt accepted: check the connection (password/host-key flow),
    /// then start the uploads only after that succeeds.
    pub(super) fn confirm_remote_upload(
        &mut self,
        host: RemoteHost,
        token: String,
        files: Vec<UploadRequestFile>,
        cx: &mut Context<Self>,
    ) {
        self.run_remote_probe(
            host.clone(),
            super::ssh_auth_ui::AuthThen::Upload(UploadRequest { host, token, files }),
            0,
            cx,
        );
    }

    /// Confirmation cancelled: remove only the queued files that were awaiting
    /// this prompt. Nothing was uploaded.
    pub(super) fn cancel_remote_upload(
        &mut self,
        files: &[UploadRequestFile],
        cx: &mut Context<Self>,
    ) {
        let ids: Vec<u64> = files.iter().map(|file| file.upload_id).collect();
        self.files.retain(|queued| {
            let Some(remote) = &queued.remote else {
                return true;
            };
            !(ids.contains(&remote.upload_id)
                && remote.state == RemoteFileState::AwaitingConfirmation)
        });
        cx.notify();
    }

    pub(super) fn start_remote_upload_batch(
        &mut self,
        request: UploadRequest,
        cx: &mut Context<Self>,
    ) {
        for file in request.files {
            let Some(ix) = self.files.iter().position(|queued| {
                queued.remote.as_ref().is_some_and(|remote| {
                    remote.upload_id == file.upload_id
                        && remote.host.account_key() == request.host.account_key()
                        && remote.token == request.token
                })
            }) else {
                continue;
            };
            if let Some(remote) = self.files[ix].remote.as_mut() {
                remote.state = RemoteFileState::Uploading;
            }
            self.start_remote_upload_one(request.host.clone(), request.token.clone(), file, cx);
        }
        cx.notify();
    }

    pub(super) fn fail_remote_uploads(
        &mut self,
        request: &UploadRequest,
        message: String,
        cx: &mut Context<Self>,
    ) {
        for file in &request.files {
            let state = message.clone();
            self.update_remote_upload(file.upload_id, move |remote| {
                remote.state = RemoteFileState::Failed(state.clone());
            });
        }
        self.toast_error(message);
        cx.notify();
    }

    // ── upload and cancellation ────────────────────────────────────

    fn start_remote_upload_one(
        &mut self,
        host: RemoteHost,
        token: String,
        file: UploadRequestFile,
        cx: &mut Context<Self>,
    ) {
        let upload_id = file.upload_id;
        let target = match host.target() {
            Ok(target) => target,
            Err(error) => {
                self.fail_upload(upload_id, format!("{error:#}"), cx);
                return;
            }
        };
        let script =
            match orbit_rpc::remote::upload_attachment_script(&token, &file.name, file.size) {
                Ok(script) => script,
                Err(error) => {
                    self.fail_upload(upload_id, format!("{error:#}"), cx);
                    return;
                }
            };
        if std::fs::metadata(&file.path)
            .map(|meta| !meta.is_file() || meta.len() != file.size)
            .unwrap_or(true)
        {
            self.fail_upload(upload_id, tr!("remote_attachments.changed"), cx);
            return;
        }
        let secret = self.remote_secret(&host);
        let cancel = Arc::new(AtomicBool::new(false));
        self.remote_upload_cancels.insert(upload_id, cancel.clone());
        let local_path = file.path.clone();
        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    upload_one(
                        &target,
                        &script,
                        &local_path,
                        file.size,
                        secret.as_deref(),
                        &cancel,
                    )
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.finish_remote_upload(upload_id, host, token, file.name, outcome, cx)
            });
        })
        .detach();
    }

    /// Update one upload wherever its chip currently lives: the composer or a
    /// parked draft. A draft switch must not strand an in-flight upload.
    fn update_remote_upload(
        &mut self,
        upload_id: u64,
        mut update: impl FnMut(&mut RemoteFileAttachment),
    ) -> bool {
        let matches = |file: &AttachedFile| {
            file.remote
                .as_ref()
                .is_some_and(|remote| remote.upload_id == upload_id)
        };
        if let Some(file) = self.files.iter_mut().find(|file| matches(file)) {
            if let Some(remote) = file.remote.as_mut() {
                update(remote);
            }
            return true;
        }
        if let Some(draft) = self.new_task_draft.as_mut() {
            if let Some(file) = draft.files.iter_mut().find(|file| matches(file)) {
                if let Some(remote) = file.remote.as_mut() {
                    update(remote);
                }
                return true;
            }
        }
        for draft in self.drafts.values_mut() {
            if let Some(file) = draft.files.iter_mut().find(|file| matches(file)) {
                if let Some(remote) = file.remote.as_mut() {
                    update(remote);
                }
                return true;
            }
        }
        false
    }

    fn fail_upload(&mut self, upload_id: u64, message: String, cx: &mut Context<Self>) {
        let state = message.clone();
        self.update_remote_upload(upload_id, move |remote| {
            remote.state = RemoteFileState::Failed(state.clone());
        });
        self.toast_error(message);
        cx.notify();
    }

    fn finish_remote_upload(
        &mut self,
        upload_id: u64,
        host: RemoteHost,
        token: String,
        local_name: String,
        outcome: UploadOutcome,
        cx: &mut Context<Self>,
    ) {
        self.remote_upload_cancels.remove(&upload_id);
        match outcome {
            UploadOutcome::Uploaded { path, name } => {
                let host_path = path.clone();
                let found = self.update_remote_upload(upload_id, move |remote| {
                    remote.host_path = Some(host_path.clone());
                    remote.state = RemoteFileState::Uploaded;
                });
                if !found {
                    // The chip was removed while the final write completed;
                    // remove the now-unreferenced host file.
                    self.cleanup_remote_attachment(host, token, name, cx);
                }
            }
            UploadOutcome::Cancelled => {
                let state = tr!("status.cancelled");
                self.update_remote_upload(upload_id, move |remote| {
                    remote.state = RemoteFileState::Failed(state.clone());
                });
            }
            UploadOutcome::Failed(error) => {
                let state = error.clone();
                let found = self.update_remote_upload(upload_id, move |remote| {
                    remote.state = RemoteFileState::Failed(state.clone());
                });
                if found {
                    self.toast_error(tr!(
                        "remote_attachments.upload_failed",
                        name = local_name,
                        error = error
                    ));
                }
            }
        }
        cx.notify();
    }

    fn cancel_upload_token(&mut self, upload_id: u64) {
        if let Some(token) = self.remote_upload_cancels.remove(&upload_id) {
            token.store(true, Ordering::Release);
        }
    }

    fn cleanup_remote_attachment(
        &mut self,
        host: RemoteHost,
        token: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let Ok(script) = orbit_rpc::remote::delete_attachment_script(&token, &name) else {
            return;
        };
        let Ok(target) = host.target() else {
            return;
        };
        let secret = self.remote_secret(&host);
        cx.background_executor()
            .spawn(async move {
                let _ = crate::remote_hosts::run_script_output(
                    &target,
                    &script,
                    secret.as_deref(),
                    "",
                    None,
                );
            })
            .detach();
    }

    /// Remove a chip: cancel an in-flight upload and clean up a completed host
    /// file that will no longer be referenced by a prompt.
    pub(super) fn remove_attached_file(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.files.len() {
            return;
        }
        let file = self.files.remove(ix);
        if let Some(remote) = file.remote {
            match remote.state {
                RemoteFileState::Uploading => self.cancel_upload_token(remote.upload_id),
                RemoteFileState::Uploaded => {
                    if let Some(path) = remote.host_path {
                        if let Some(name) = Path::new(&path)
                            .file_name()
                            .and_then(|name| name.to_str())
                            .map(str::to_owned)
                        {
                            self.cleanup_remote_attachment(remote.host, remote.token, name, cx);
                        }
                    }
                }
                RemoteFileState::AwaitingConfirmation | RemoteFileState::Failed(_) => {}
            }
        }
        cx.notify();
    }

    /// Cancel/discard all queued files (tray Clear and session teardown).
    pub(super) fn discard_all_attached_files(&mut self, cx: &mut Context<Self>) {
        let files = std::mem::take(&mut self.files);
        for file in files {
            if let Some(remote) = file.remote {
                match remote.state {
                    RemoteFileState::Uploading => self.cancel_upload_token(remote.upload_id),
                    RemoteFileState::Uploaded => {
                        if let Some(path) = remote.host_path {
                            if let Some(name) = Path::new(&path)
                                .file_name()
                                .and_then(|name| name.to_str())
                                .map(str::to_owned)
                            {
                                self.cleanup_remote_attachment(remote.host, remote.token, name, cx);
                            }
                        }
                    }
                    RemoteFileState::AwaitingConfirmation | RemoteFileState::Failed(_) => {}
                }
            }
        }
        cx.notify();
    }

    /// Why a remote prompt cannot be sent yet, if any file is not a completed
    /// host path for the current host. `None` means every file is ready.
    pub(super) fn remote_files_block_reason(&self) -> Option<String> {
        let Some(host) = &self.remote else {
            return None;
        };
        for file in &self.files {
            let Some(remote) = &file.remote else {
                return Some(tr!("remote_attachments.not_uploaded"));
            };
            if remote.host.account_key() != host.account_key() {
                return Some(tr!("remote_attachments.wrong_host"));
            }
            match &remote.state {
                RemoteFileState::Uploaded if remote.host_path.is_some() => {}
                RemoteFileState::AwaitingConfirmation | RemoteFileState::Uploading => {
                    return Some(tr!("remote_attachments.wait_for_upload"));
                }
                RemoteFileState::Failed(error) => {
                    return Some(tr!(
                        "remote_attachments.failed_remove",
                        name = file.name.clone(),
                        error = error.clone()
                    ));
                }
                RemoteFileState::Uploaded => {
                    return Some(tr!("remote_attachments.wait_for_upload"));
                }
            }
        }
        None
    }
}

/// Upload one validated file over ssh stdin. Cancellation is checked while
/// writing; once every byte is sent the write is allowed to finish so a
/// successful host file can be reported and cleaned up if the chip is gone.
fn upload_one(
    target: &orbit_rpc::remote::RemoteTarget,
    script: &str,
    local_path: &Path,
    expected_size: u64,
    secret: Option<&str>,
    cancel: &Arc<AtomicBool>,
) -> UploadOutcome {
    if cancel.load(Ordering::Acquire) {
        return UploadOutcome::Cancelled;
    }
    let mut source = match std::fs::File::open(local_path) {
        Ok(file) => file,
        Err(error) => return UploadOutcome::Failed(error.to_string()),
    };
    let args = orbit_rpc::remote::ssh_args(target, script, secret.is_some());
    let mut command = Command::new("ssh");
    command
        .args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(secret) = secret {
        match crate::remote_hosts::askpass_path() {
            Ok(askpass) => orbit_rpc::remote::apply_password(
                &mut command,
                orbit_rpc::remote::SshPassword {
                    askpass: &askpass,
                    secret,
                },
            ),
            Err(error) => return UploadOutcome::Failed(format!("{error:#}")),
        }
    }
    orbit_rpc::hide_console(&mut command);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return UploadOutcome::Failed(error.to_string()),
    };
    let mut stdin = match child.stdin.take() {
        Some(stdin) => stdin,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            return UploadOutcome::Failed("ssh stdin unavailable".into());
        }
    };
    let mut buffer = [0u8; 16 * 1024];
    let mut sent = 0u64;
    while sent < expected_size {
        if cancel.load(Ordering::Acquire) {
            drop(stdin);
            let _ = child.kill();
            let _ = child.wait();
            return UploadOutcome::Cancelled;
        }
        let want = (expected_size - sent).min(buffer.len() as u64) as usize;
        let count = match source.read(&mut buffer[..want]) {
            Ok(0) => {
                drop(stdin);
                let _ = child.kill();
                let _ = child.wait();
                return UploadOutcome::Failed("the local file changed during upload".into());
            }
            Ok(count) => count,
            Err(error) => {
                drop(stdin);
                let _ = child.kill();
                let _ = child.wait();
                return UploadOutcome::Failed(error.to_string());
            }
        };
        if let Err(error) = stdin.write_all(&buffer[..count]) {
            drop(stdin);
            let _ = child.kill();
            let _ = child.wait();
            return UploadOutcome::Failed(error.to_string());
        }
        sent += count as u64;
    }
    drop(stdin);
    let output = match child.wait_with_output() {
        Ok(output) => output,
        Err(error) => return UploadOutcome::Failed(error.to_string()),
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .map(|line| crate::sessions::cap_chars(line.trim(), 160))
            .unwrap_or_else(|| format!("ssh exited with {}", output.status));
        return UploadOutcome::Failed(detail);
    }
    // A login profile may print a banner before the script's JSON; read the
    // last JSON-looking line rather than the whole stdout.
    let stdout = String::from_utf8_lossy(&output.stdout);
    let Some(line) = stdout
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with('{'))
    else {
        return UploadOutcome::Failed("the host did not report an upload result".into());
    };
    let value: serde_json::Value = match serde_json::from_str(line) {
        Ok(value) => value,
        Err(error) => return UploadOutcome::Failed(format!("invalid upload response: {error}")),
    };
    let Some(path) = value.get("path").and_then(serde_json::Value::as_str) else {
        return UploadOutcome::Failed("upload response had no path".into());
    };
    let Some(name) = value
        .get("name")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
    else {
        return UploadOutcome::Failed("upload response had no name".into());
    };
    if value.get("size").and_then(serde_json::Value::as_u64) != Some(expected_size) {
        return UploadOutcome::Failed("host reported a different uploaded size".into());
    }
    UploadOutcome::Uploaded {
        path: path.to_owned(),
        name,
    }
}
