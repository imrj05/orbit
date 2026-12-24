//! The workbench's one confirmation prompt: what is waiting for a second
//! click, the words for it, and the layer that asks.
//!
//! A surface arms [`PendingConfirm`] instead of swapping its own row into a
//! confirm state; the prompt does the asking, and the same variant runs the
//! action when the user confirms. That keeps one card, one keyboard
//! contract, and one place where "Delete" means something.
//!
//! The layer is painted from the app root (`view.rs`), above Settings, so an
//! action armed from any page asks in the same place.

use super::*;
use crate::theme::tokens::{DynamicSpacing, IconSize, TextSize};
use crate::ui::glyph::{icon_tile, TileLook};
use crate::ui::{confirm::ConfirmPrompt, icon::icon};

/// A destructive action waiting on the user's answer. Each variant owns its
/// wording and the one call that finally runs it.
#[derive(Clone)]
pub(crate) enum PendingConfirm {
    TrustHost(Box<ssh_auth_ui::HostTrust>),
    /// Settings → Skills → Delete: the skill's directory on disk.
    DeleteSkill {
        /// The skill's folder — what the prompt removes.
        dir: PathBuf,
        /// The skill's name, so the prompt names it above the path.
        name: String,
    },
    /// Settings → Providers & models → Remove: the models.json entry.
    RemoveProvider { id: String, name: String },
    /// Settings → Plugins → Remove: the installed package source.
    RemovePlugin {
        source: String,
        project: bool,
        name: String,
    },
    /// Settings → MCP → Remove: one configured server.
    RemoveMcpServer { name: String },
    /// Settings → Remote hosts → Remove: one host entry.
    RemoveRemoteHost { name: String },
    /// Settings → Providers & models → Accounts → Remove: a profile and its
    /// credential.
    RemoveAccount {
        id: String,
        label: String,
        alias: String,
    },
    /// Sidebar → session row menu → Delete session…: pi's session file.
    DeleteSession {
        path: PathBuf,
        /// The row's title, so the prompt names the conversation.
        title: String,
        /// The captured working directory, if known.
        cwd: Option<PathBuf>,
    },
    /// Sidebar → remote session row menu → Delete session…: the session file
    /// on the host. Never a local session.
    DeleteRemoteSession {
        host: crate::remote_hosts::RemoteHost,
        path: String,
        title: String,
    },
    /// A detected remote loopback port: start a forward and open the local
    /// preview only after this confirmation.
    PreviewPort {
        host: crate::remote_hosts::RemoteHost,
        remote_port: u16,
        local_port: u16,
    },
    /// A non-image attachment batch waiting to be uploaded to a remote host.
    UploadRemoteFiles {
        host: crate::remote_hosts::RemoteHost,
        token: String,
        files: Vec<super::remote_attachments_ui::UploadRequestFile>,
        total: u64,
    },
    /// Settings → Permissions → Import: this Mac's rules merged into the
    /// selected host's policy, after a preview.
    ImportPermissions {
        host: crate::remote_hosts::RemoteHost,
        document: serde_json::Value,
        /// The host rules file's revision the preview read; the write refuses
        /// a file that changed since.
        revision: Option<String>,
        added_rules: Vec<String>,
        added: usize,
        skipped: usize,
        host_rules: usize,
        merged_rules: usize,
    },
    /// Sidebar → project menu → Delete project & files: the folder on disk.
    DeleteWorkspaceFiles { cwd: PathBuf, label: String },
    /// Settings → Privacy → Clean up now, while the policy is set to delete:
    /// every old session file goes in one pass.
    RunSessionRetention,
    /// Settings → Shortcuts → Reset all: every change, and the file they are in.
    ResetShortcuts,
    UnstarOrbit,
    /// Settings → Subagents → Delete: the agent file on disk.
    DeleteSubagent {
        path: PathBuf,
        name: String,
        /// The file shadows a built-in of the same name, so deleting it
        /// brings the built-in back.
        overrides_builtin: bool,
    },
}

impl PendingConfirm {
    /// The element id prefix, so each prompt's parts are addressable and two
    /// surfaces never share one.
    fn id(&self) -> &'static str {
        match self {
            Self::DeleteSkill { .. } => "skill-delete-confirm",
            Self::DeleteSession { .. } => "session-delete-confirm",
            Self::DeleteRemoteSession { .. } => "remote-session-delete-confirm",
            Self::ImportPermissions { .. } => "permissions-import-confirm",
            Self::PreviewPort { .. } => "remote-port-preview-confirm",
            Self::UploadRemoteFiles { .. } => "remote-upload-confirm",
            Self::DeleteWorkspaceFiles { .. } => "workspace-delete-files-confirm",
            Self::RemoveProvider { .. } => "provider-remove-confirm",
            Self::RemovePlugin { .. } => "plugin-remove-confirm",
            Self::RemoveMcpServer { .. } => "mcp-remove-confirm",
            Self::TrustHost(_) => "remote-host-trust-confirm",
            Self::RemoveRemoteHost { .. } => "remote-host-remove-confirm",
            Self::RemoveAccount { .. } => "provider-account-remove-confirm",
            Self::UnstarOrbit => "about-unstar-confirm",
            Self::RunSessionRetention => "session-retention-confirm",
            Self::ResetShortcuts => "shortcuts-reset-confirm",
            Self::DeleteSubagent { .. } => "subagent-delete-confirm",
        }
    }

    /// The question, kept a question: the object it names is in the target
    /// block below it, and what happens to it is [`body`](Self::body).
    fn title(&self) -> String {
        match self {
            Self::DeleteSkill { .. } => tr!("skills_ui.delete_confirm"),
            Self::DeleteSession { .. } | Self::DeleteRemoteSession { .. } => {
                tr!("sidebar.delete_this_session")
            }
            Self::ImportPermissions { .. } => tr!("remote_machine.import_title"),
            Self::PreviewPort { remote_port, .. } => {
                tr!("remote_ports.preview_title", port = *remote_port)
            }
            Self::UploadRemoteFiles { host, .. } => {
                tr!("remote_attachments.confirm_title", host = host.name.clone())
            }
            Self::DeleteWorkspaceFiles { label, .. } => {
                tr!("sidebar.delete_project_confirm", name = label)
            }
            Self::UnstarOrbit => tr!("settings.unstar_confirm"),
            Self::RunSessionRetention => tr!("settings.session_retention_confirm"),
            Self::ResetShortcuts => tr!("shortcut.reset_all_title"),
            Self::RemoveProvider { .. } => tr!("settings.remove_this_provider"),
            Self::RemovePlugin { .. } => tr!("settings.remove_this_plugin"),
            Self::RemoveMcpServer { .. } => tr!("mcp.remove_confirm"),
            Self::TrustHost(_) => tr!("remote_hosts.verify_title"),
            Self::RemoveRemoteHost { .. } => tr!("remote_hosts.remove_confirm"),
            Self::RemoveAccount { .. } => tr!("accounts.remove_confirm"),
            Self::DeleteSubagent { .. } => tr!("subagents_ui.delete_confirm"),
        }
    }

    /// What happens to it, and whether it can be undone.
    fn body(&self) -> String {
        match self {
            Self::DeleteSkill { .. } => tr!("skills_ui.delete_confirm_body"),
            Self::DeleteSession { .. } => tr!("sidebar.removes_the_session_file_from_disk"),
            Self::DeleteRemoteSession { host, .. } => tr!(
                "remote_sessions.delete_confirm_body",
                host = host.name.clone()
            ),
            Self::PreviewPort {
                host,
                remote_port,
                local_port,
            } => tr!(
                "remote_ports.preview_body",
                host = host.name.clone(),
                remote = *remote_port,
                local = *local_port
            ),
            Self::UploadRemoteFiles {
                host,
                token,
                files,
                total,
            } => tr!(
                "remote_attachments.confirm_body",
                host = host.name.clone(),
                count = files.len(),
                total = crate::attachments::human_bytes(*total as usize),
                destination = format!("~/.orbit-pi/attachments/{token}/")
            ),
            Self::ImportPermissions {
                host,
                added,
                skipped,
                host_rules,
                merged_rules,
                ..
            } => tr!(
                "remote_machine.import_body",
                host = host.name.clone(),
                added = *added,
                skipped = *skipped,
                host_rules = *host_rules,
                merged_rules = *merged_rules
            ),
            Self::DeleteWorkspaceFiles { .. } => {
                if crate::platform::TRASH_IS_RECOVERABLE {
                    tr!("sidebar.delete_project_body_trash")
                } else {
                    tr!("sidebar.delete_project_body_permanent")
                }
            }
            Self::UnstarOrbit => tr!("settings.unstar_tip"),
            Self::RunSessionRetention => tr!("settings.session_retention_confirm_body"),
            Self::ResetShortcuts => tr!("shortcut.reset_all_body"),
            Self::RemoveProvider { .. } => tr!("settings.remove_provider_body"),
            Self::RemovePlugin { .. } => tr!("settings.remove_plugin_body"),
            Self::RemoveMcpServer { .. } => tr!("mcp.remove_confirm_body"),
            Self::TrustHost(_) => tr!("remote_hosts.verify_body"),
            Self::RemoveRemoteHost { .. } => tr!("remote_hosts.remove_confirm_body"),
            Self::RemoveAccount { .. } => tr!("accounts.remove_confirm_body"),
            Self::DeleteSubagent {
                name,
                overrides_builtin,
                ..
            } => {
                if *overrides_builtin {
                    tr!("subagents_ui.reset_confirm_body", name = name)
                } else {
                    tr!("subagents_ui.delete_confirm_body")
                }
            }
        }
    }

    /// The object the prompt names, on its own, so the question stays a
    /// question and the target is still readable when a path is long.
    fn target(&self, theme: &Theme) -> Option<AnyElement> {
        match self {
            Self::UnstarOrbit => None,
            Self::RunSessionRetention => None,
            Self::ResetShortcuts => None,
            Self::TrustHost(trust) => Some(object_line(
                &format!("{}-host", self.id()),
                trust.key.fingerprint.clone(),
                Some(format!(
                    "{} · {}",
                    trust.key.algorithm,
                    ssh_auth_ui::ssh_command(&trust.host)
                )),
                theme,
            )),
            Self::DeleteSkill { dir, name } => Some(object_line(
                self.id(),
                name.clone(),
                Some(crate::skills::display_path(dir)),
                theme,
            )),
            Self::DeleteSession { title, cwd, path } => {
                Some(session_target(title, cwd.as_deref(), path, theme))
            }
            Self::DeleteWorkspaceFiles { label, cwd } => Some(object_line(
                self.id(),
                label.clone(),
                Some(cwd.display().to_string()),
                theme,
            )),
            Self::RemoveProvider { id, name } => Some(object_line(
                self.id(),
                name.clone(),
                Some(id.clone()),
                theme,
            )),
            Self::RemovePlugin { source, name, .. } => Some(object_line(
                self.id(),
                name.clone(),
                Some(source.clone()),
                theme,
            )),
            Self::RemoveMcpServer { name } | Self::RemoveRemoteHost { name } => {
                Some(object_line(self.id(), name.clone(), None, theme))
            }
            Self::UploadRemoteFiles {
                host,
                token,
                files,
                ..
            } => {
                let mut block = div()
                    .flex()
                    .flex_col()
                    .gap(DynamicSpacing::Base04.px(theme))
                    .child(object_line(
                        self.id(),
                        host.name.clone(),
                        Some(format!("~/.orbit-pi/attachments/{token}/")),
                        theme,
                    ));
                for file in files.iter().take(8) {
                    block = block.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(DynamicSpacing::Base08.px(theme))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(TextSize::Small.px(theme))
                                    .text_color(theme.text_secondary)
                                    .child(file.name.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .font_family(theme::code_font_family())
                                    .text_size(TextSize::XSmall.px(theme))
                                    .text_color(theme.text_muted)
                                    .child(crate::attachments::human_bytes(file.size as usize)),
                            ),
                    );
                }
                Some(block.into_any_element())
            }
            Self::PreviewPort {
                host, remote_port, ..
            } => Some(object_line(
                self.id(),
                format!("{} · {remote_port}", host.name),
                Some(host.connection_label()),
                theme,
            )),
            Self::ImportPermissions {
                host,
                added_rules,
                added,
                ..
            } => {
                let mut block = div()
                    .flex()
                    .flex_col()
                    .gap(DynamicSpacing::Base04.px(theme))
                    .child(object_line(
                        self.id(),
                        format!("{} · {added}", host.name),
                        Some(host.connection_label()),
                        theme,
                    ));
                for rule in added_rules.iter().take(8) {
                    block = block.child(
                        div()
                            .font_family(theme::code_font_family())
                            .text_size(TextSize::XSmall.px(theme))
                            .text_color(theme.text_muted)
                            .child(rule.clone()),
                    );
                }
                if added_rules.len() > 8 {
                    block = block.child(
                        div()
                            .text_size(TextSize::XSmall.px(theme))
                            .text_color(theme.text_muted)
                            .child(format!("+{}", added_rules.len() - 8)),
                    );
                }
                Some(block.into_any_element())
            }
            Self::DeleteRemoteSession { host, path, title } => Some(object_line(
                self.id(),
                title.clone(),
                Some(format!("{} · {}", host.name, path)),
                theme,
            )),
            Self::RemoveAccount { label, alias, .. } => Some(object_line(
                self.id(),
                label.clone(),
                Some(alias.clone()),
                theme,
            )),
            Self::DeleteSubagent { path, name, .. } => Some(object_line(
                self.id(),
                name.clone(),
                Some(path.display().to_string()),
                theme,
            )),
        }
    }

    fn confirm_label(&self) -> String {
        match self {
            Self::DeleteSkill { .. }
            | Self::DeleteSession { .. }
            | Self::DeleteRemoteSession { .. }
            | Self::DeleteWorkspaceFiles { .. } => tr!("sidebar.delete"),
            Self::ImportPermissions { .. } => tr!("remote_machine.import_accept"),
            Self::PreviewPort { .. } => tr!("remote_ports.preview_accept"),
            Self::UploadRemoteFiles { .. } => tr!("remote_attachments.confirm_accept"),
            Self::UnstarOrbit => tr!("settings.remove"),
            Self::RunSessionRetention => tr!("settings.session_retention_mode_delete"),
            Self::ResetShortcuts => tr!("shortcut.reset_all"),
            Self::RemoveProvider { .. } => tr!("settings.remove"),
            Self::RemovePlugin { .. } => tr!("settings.remove"),
            Self::RemoveMcpServer { .. } => tr!("mcp.remove"),
            Self::TrustHost(_) => tr!("remote_hosts.verify_accept"),
            Self::RemoveRemoteHost { .. } => tr!("remote_hosts.remove"),
            Self::RemoveAccount { .. } => tr!("settings.remove"),
            Self::DeleteSubagent { .. } => tr!("subagents_ui.delete"),
        }
    }

    /// How wide the card is. A prompt naming a path wants more room than one
    /// naming a provider.
    fn width(&self, theme: &Theme) -> Pixels {
        match self {
            Self::TrustHost(_) => theme.rems(34.),
            Self::DeleteSession { .. }
            | Self::DeleteRemoteSession { .. }
            | Self::DeleteWorkspaceFiles { .. } => px(480.),
            Self::ImportPermissions { .. }
            | Self::PreviewPort { .. }
            | Self::UploadRemoteFiles { .. } => theme.rems(34.),
            _ => theme.rems(20.),
        }
    }

    fn prompt(&self, theme: &Theme, session_scroll: &ScrollHandle) -> ConfirmPrompt {
        let mut prompt = ConfirmPrompt::new(self.id(), self.title())
            .width(self.width(theme))
            .cancel_label(tr!("view.cancel"))
            .confirm_label(self.confirm_label())
            .body(self.body());
        if !matches!(self, Self::TrustHost(_)) {
            prompt = prompt.leading(destructive_mark(theme));
        }
        if let Some(target) = self.target(theme) {
            prompt = prompt.target(target);
        }
        if matches!(self, Self::DeleteSession { .. }) {
            prompt = prompt.scroll_target(session_scroll);
        }
        prompt
    }
}

/// The media every confirmation carries beside its question: the destructive
/// glyph on the shared danger-washed tile, so the consequence reads before the
/// sentence does.
fn destructive_mark(theme: &Theme) -> AnyElement {
    icon_tile(
        icon(
            "icons/trash.svg",
            IconSize::Custom(1.5).px(theme),
            theme.error,
        ),
        TileLook::Destructive,
        theme,
    )
    .debug_selector(|| "confirm-mark".into())
    .into_any_element()
}

fn session_target(title: &str, cwd: Option<&Path>, path: &Path, theme: &Theme) -> AnyElement {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(DynamicSpacing::Base12.px(theme))
        .child(
            div()
                .debug_selector(|| "session-delete-confirm-target-title".into())
                .whitespace_normal()
                .text_size(TextSize::Default.px(theme))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_primary)
                .child(title.to_owned()),
        )
        .children(cwd.filter(|cwd| !cwd.as_os_str().is_empty()).map(|cwd| {
            session_path_row(
                "session-delete-confirm-workspace",
                "icons/folder.svg",
                tr!("session.detail_workspace"),
                cwd,
                theme,
            )
        }))
        .child(session_path_row(
            "session-delete-confirm-file",
            "icons/file.svg",
            tr!("session.detail_file"),
            path,
            theme,
        ))
        .into_any_element()
}

fn session_path_row(
    id: &'static str,
    glyph: &'static str,
    label: String,
    path: &Path,
    theme: &Theme,
) -> impl IntoElement {
    div()
        .flex()
        .items_start()
        .gap(DynamicSpacing::Base08.px(theme))
        .child(
            div()
                .flex_none()
                .child(icon(glyph, IconSize::Medium.px(theme), theme.text_muted)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(DynamicSpacing::Base02.px(theme))
                .whitespace_normal()
                .text_left()
                .text_size(TextSize::Small.px(theme))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_primary)
                        .child(label),
                )
                .child(
                    div()
                        .debug_selector(move || id.into())
                        .font_family(theme::code_font_family())
                        .text_color(theme.text_secondary)
                        .child(path.display().to_string()),
                ),
        )
}

/// The target block: a wrapped name over a quiet detail (a provider id, a
/// package source, an account alias) in the code face. Both take the card's
/// width so long names and paths wrap within it.
fn object_line(id: &str, label: String, detail: Option<String>, theme: &Theme) -> AnyElement {
    let mut block = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(DynamicSpacing::Base02.px(theme))
        .child(
            div()
                .debug_selector({
                    let id = id.to_string();
                    move || format!("{id}-target-title")
                })
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .text_size(TextSize::Default.px(theme))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_primary)
                .child(label),
        );
    if let Some(detail) = detail {
        block = block.child(
            div()
                .debug_selector({
                    let id = id.to_string();
                    move || format!("{id}-target-detail")
                })
                .w_full()
                .min_w_0()
                .whitespace_normal()
                .font_family(theme::code_font_family())
                .text_size(TextSize::XSmall.px(theme))
                .text_color(theme.text_muted)
                .child(detail),
        );
    }
    block.into_any_element()
}

impl OrbitApp {
    /// Ask before running `confirm`. The prompt takes the keyboard, so a
    /// stray Enter lands on Cancel rather than on the destructive button.
    pub(super) fn request_confirm(&mut self, confirm: PendingConfirm, cx: &mut Context<Self>) {
        if matches!(confirm, PendingConfirm::DeleteSession { .. }) {
            self.session_delete_scroll = ScrollHandle::new();
        }
        self.pending_confirm = Some(confirm);
        cx.notify();
    }

    /// Back out without running anything.
    pub(super) fn cancel_confirm(&mut self, cx: &mut Context<Self>) {
        if let Some(confirm) = self.pending_confirm.take() {
            match confirm {
                PendingConfirm::TrustHost(trust) => self.cancel_host_trust(&trust, cx),
                PendingConfirm::UploadRemoteFiles { files, .. } => {
                    self.cancel_remote_upload(&files, cx)
                }
                _ => {}
            }
            cx.notify();
        }
    }

    /// The destructive half: the only path from the prompt to the action.
    pub(super) fn run_pending_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(confirm) = self.pending_confirm.take() else {
            return;
        };
        match confirm {
            PendingConfirm::TrustHost(trust) => self.approve_host_trust(*trust, cx),
            PendingConfirm::ImportPermissions {
                host,
                document,
                revision,
                ..
            } => self.write_remote_permissions(host, document, revision, cx),
            PendingConfirm::UploadRemoteFiles {
                host,
                token,
                files,
                ..
            } => self.confirm_remote_upload(host, token, files, cx),
            PendingConfirm::PreviewPort {
                host,
                remote_port,
                local_port,
            } => self.run_remote_probe(
                host.clone(),
                super::ssh_auth_ui::AuthThen::Forward(
                    super::remote_forwards_ui::ForwardRequest {
                        host,
                        remote_port,
                        local_port,
                        preview: true,
                    },
                ),
                0,
                cx,
            ),
            PendingConfirm::DeleteSkill { dir, .. } => self.delete_skill_dir(dir, cx),
            PendingConfirm::DeleteSession { path, .. } => {
                self.delete_session_file(path, window, cx)
            }
            PendingConfirm::DeleteRemoteSession { host, path, .. } => self.run_remote_probe(
                host,
                super::ssh_auth_ui::AuthThen::RemoteDelete(path),
                0,
                cx,
            ),
            PendingConfirm::DeleteWorkspaceFiles { cwd, label } => {
                self.delete_workspace_files(cwd, label, cx)
            }
            PendingConfirm::UnstarOrbit => self.set_repo_star(false, cx),
            PendingConfirm::RunSessionRetention => self.clean_up_sessions_now(cx),
            PendingConfirm::ResetShortcuts => self.reset_all_shortcuts(cx),
            PendingConfirm::RemoveProvider { id, .. } => self.provider_remove(id, cx),
            PendingConfirm::RemovePlugin {
                source, project, ..
            } => self.plugin_remove_confirmed(source, project, cx),
            PendingConfirm::RemoveMcpServer { name } => self.mcp_confirm_remove(name, cx),
            PendingConfirm::RemoveRemoteHost { name } => self.remote_host_confirm_remove(name, cx),
            PendingConfirm::RemoveAccount { id, .. } => self.account_remove(id, cx),
            PendingConfirm::DeleteSubagent { .. } => {
                // The ConfirmDelete action still owns the unsaved-edits
                // guard, exactly as the inline button did.
                self.apply_subagent_action(subagents_ui::SubagentAction::ConfirmDelete, cx)
            }
        }
    }

    /// The prompt, or `None` when nothing is waiting on an answer.
    pub(super) fn confirm_layer(
        &mut self,
        theme: Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // Opening hands the keyboard to Cancel; closing gives it back to the
        // composer, so it is never left on a button that no longer exists.
        let showing = self.pending_confirm.is_some();
        if showing != self.confirm_showing {
            self.confirm_showing = showing;
            if showing {
                window.focus(&self.modal_cancel_focus, cx);
            } else {
                self.return_focus(None, window, cx);
            }
        }
        let confirm = self.pending_confirm.as_ref()?;
        let this = cx.entity();
        let cancelling = this.clone();
        Some(
            confirm
                .prompt(&theme, &self.session_delete_scroll)
                .focus(&self.modal_cancel_focus, &self.modal_confirm_focus)
                .on_confirm(move |window, cx| {
                    this.update(cx, |app, cx| app.run_pending_confirm(window, cx))
                })
                .on_cancel(move |_, cx| cancelling.update(cx, |app, cx| app.cancel_confirm(cx)))
                .layer(&theme)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_variant() -> Vec<PendingConfirm> {
        vec![
            PendingConfirm::UploadRemoteFiles {
                host: crate::remote_hosts::RemoteHost {
                    name: "vps".into(),
                    ssh: "vps.example".into(),
                    user: None,
                    port: None,
                    dir: "/srv/app".into(),
                    enabled: true,
                    local_dir: None,
                },
                token: "session-a".into(),
                files: vec![
                    super::remote_attachments_ui::UploadRequestFile {
                        upload_id: 1,
                        path: PathBuf::from("/tmp/notes.md"),
                        name: "notes.md".into(),
                        size: 12,
                    },
                ],
                total: 12,
            },
            PendingConfirm::DeleteSkill {
                dir: PathBuf::from("/tmp/skills/notes"),
                name: "notes".into(),
            },
            PendingConfirm::DeleteSession {
                path: PathBuf::from("/tmp/sessions/s1.jsonl"),
                title: "s1".into(),
                cwd: Some(PathBuf::from("/tmp/projects/alpha")),
            },
            PendingConfirm::DeleteWorkspaceFiles {
                cwd: PathBuf::from("/tmp/projects/alpha"),
                label: "alpha".into(),
            },
            PendingConfirm::RemoveProvider {
                id: "acme".into(),
                name: "Acme".into(),
            },
            PendingConfirm::RemovePlugin {
                source: "github:acme/tools".into(),
                project: false,
                name: "tools".into(),
            },
            PendingConfirm::RemoveMcpServer {
                name: "docs".into(),
            },
            PendingConfirm::RemoveRemoteHost {
                name: "alpha".into(),
            },
            PendingConfirm::RunSessionRetention,
            PendingConfirm::ResetShortcuts,
            PendingConfirm::RemoveAccount {
                id: "openai~work".into(),
                label: "Work".into(),
                alias: "openai~work".into(),
            },
            PendingConfirm::PreviewPort {
                host: crate::remote_hosts::RemoteHost {
                    name: "vps".into(),
                    ssh: "vps.example".into(),
                    user: None,
                    port: None,
                    dir: "/srv/app".into(),
                    enabled: true,
                    local_dir: None,
                },
                remote_port: 3000,
                local_port: 3000,
            },
            PendingConfirm::ImportPermissions {
                host: crate::remote_hosts::RemoteHost {
                    name: "vps".into(),
                    ssh: "vps.example".into(),
                    user: None,
                    port: None,
                    dir: "/srv/app".into(),
                    enabled: true,
                    local_dir: None,
                },
                document: serde_json::json!({"version":1,"rules":[]}),
                revision: Some("absent".into()),
                added_rules: vec!["any · exec → deny".into()],
                added: 1,
                skipped: 0,
                host_rules: 2,
                merged_rules: 3,
            },
            PendingConfirm::DeleteRemoteSession {
                host: crate::remote_hosts::RemoteHost {
                    name: "vps".into(),
                    ssh: "vps.example".into(),
                    user: None,
                    port: None,
                    dir: "/srv/app".into(),
                    enabled: true,
                    local_dir: None,
                },
                path: "/srv/app/.pi/sessions/a.jsonl".into(),
                title: "a".into(),
            },
            PendingConfirm::DeleteSubagent {
                path: PathBuf::from("/tmp/agents/scout.md"),
                name: "scout".into(),
                overrides_builtin: false,
            },
            PendingConfirm::TrustHost(Box::new(ssh_auth_ui::HostTrust::new(
                crate::remote_hosts::RemoteHost {
                    name: "vps".into(),
                    ssh: "vps.example".into(),
                    user: None,
                    port: None,
                    dir: "/srv/app".into(),
                    enabled: true,
                    local_dir: None,
                },
                orbit_rpc::remote::HostKeyFingerprint::new(
                    "ssh-ed25519",
                    format!("SHA256:{}", "A".repeat(43)),
                    &orbit_rpc::remote::RemoteTarget {
                        host: "vps.example".into(),
                        port: None,
                        dir: "/srv/app".into(),
                    },
                )
                .unwrap(),
                ssh_auth_ui::AuthThen::RowTest("vps".into()),
                0,
            ))),
        ]
    }

    struct PromptProbe;

    impl gpui::Render for PromptProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = *crate::theme::get(cx);
            let target = object_line(
                "probe-confirm",
                "Review guidelines for code changes and an exceptionally long conversation title that should wrap onto another line".into(),
                Some(
                    "unbroken-session-folder-name-which-is-extremely-long-and-must-wrap-inside-the-confirmation-dialog-without-truncation".into(),
                ),
                &theme,
            );
            div().size_full().relative().child(
                ConfirmPrompt::new("probe-confirm", "Delete this?")
                    .target(target)
                    .on_confirm(|_, _| {})
                    .on_cancel(|_, _| {})
                    .layer(&theme),
            )
        }
    }

    /// Both lines wrap, including a long unbroken detail, within the card.
    #[gpui::test]
    fn target_lines_wrap_within_the_card(cx: &mut gpui::TestAppContext) {
        use crate::theme::ThemeId;
        use gpui::{point, px, size};

        cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
        crate::theme::set_os_reduce_motion_for_test(true);
        let cx = cx.add_empty_window();
        cx.draw(point(px(0.), px(0.)), size(px(900.), px(600.)), |_, cx| {
            cx.new(|_| PromptProbe).into_element()
        });
        let card = cx
            .debug_bounds("probe-confirm-card")
            .expect("the card paints");
        let body = cx
            .debug_bounds("probe-confirm-body")
            .expect("the body paints");
        assert!(
            body.size.width > card.size.width - px(4.),
            "body {body:?} inside {card:?}"
        );
        for selector in ["probe-confirm-target-title", "probe-confirm-target-detail"] {
            let line = cx.debug_bounds(selector).expect("the target line paints");
            assert!(
                line.size.width > px(120.),
                "{selector} collapsed to {line:?} inside {body:?}"
            );
            assert!(
                line.size.height > px(25.),
                "{selector} did not wrap: {line:?}"
            );
            assert!(
                line.left() >= body.left() && line.right() <= body.right() + px(1.),
                "{selector} {line:?} runs outside {body:?}"
            );
        }
        crate::theme::set_os_reduce_motion_for_test(false);
    }

    struct SessionModalProbe {
        prompt: PendingConfirm,
        scroll: ScrollHandle,
        cancel: FocusHandle,
        confirm: FocusHandle,
    }

    impl Render for SessionModalProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let theme = theme::get(cx);
            div().relative().size_full().child(
                self.prompt
                    .prompt(theme, &self.scroll)
                    .focus(&self.cancel, &self.confirm)
                    .layer(theme),
            )
        }
    }

    fn open_session_modal(
        cx: &mut gpui::TestAppContext,
        prefs: theme::UiPrefs,
        prompt: PendingConfirm,
    ) -> (Entity<SessionModalProbe>, &mut gpui::VisualTestContext) {
        cx.update(|cx| {
            let mut theme = Theme::for_id(theme::ThemeId::Orbit);
            theme.ui = prefs;
            theme.ui.motion = theme::MotionPreference::Reduced;
            cx.set_global(theme);
            cx.set_global(theme::AppearancePrefs::default());
            crate::bind_keys(cx);
        });
        let (probe, cx) = cx.add_window_view(|window, cx| {
            let cancel = cx.focus_handle();
            window.focus(&cancel, cx);
            SessionModalProbe {
                prompt,
                scroll: ScrollHandle::new(),
                cancel,
                confirm: cx.focus_handle(),
            }
        });
        cx.simulate_resize(gpui::size(px(960.), px(640.)));
        cx.run_until_parked();
        (probe, cx)
    }

    #[gpui::test]
    fn session_delete_lays_out_the_full_title_and_paths_at_minimum_window(
        cx: &mut gpui::TestAppContext,
    ) {
        let (probe, cx) = open_session_modal(
            cx,
            theme::UiPrefs::default(),
            PendingConfirm::DeleteSession {
                title: "Review guidelines for code changes and a long conversation title "
                    .repeat(3),
                cwd: Some(PathBuf::from(format!("/work/{}", "workspace".repeat(15)))),
                path: PathBuf::from(format!("/store/sessions/{}.jsonl", "session".repeat(24))),
            },
        );
        let mut bounds = |id| {
            cx.debug_bounds(id)
                .unwrap_or_else(|| panic!("missing {id}"))
        };
        let card = bounds("session-delete-confirm-card");
        let body = bounds("session-delete-confirm-body");
        let title = bounds("session-delete-confirm-target-title");
        let cwd = bounds("session-delete-confirm-workspace");
        let file = bounds("session-delete-confirm-file");
        let actions = bounds("session-delete-confirm-actions");
        assert_eq!(card.size.width, px(480.));
        for line in [title, cwd, file] {
            assert!(line.size.height > px(25.), "text did not wrap: {line:?}");
            assert!(line.left() >= body.left() && line.right() <= body.right());
        }
        assert!(title.bottom() < cwd.top() && cwd.bottom() < file.top());
        assert!(
            file.bottom() <= body.bottom() && body.bottom() <= actions.top() + px(1.),
            "file {file:?}, body {body:?}, actions {actions:?}"
        );
        assert!(actions.bottom() <= card.bottom() && card.bottom() <= px(640.));
        cx.update(|window, cx| {
            assert!(probe.read(cx).cancel.is_focused(window));
        });
    }

    #[gpui::test]
    fn session_delete_pages_long_content_at_maximum_scale_without_hiding_actions(
        cx: &mut gpui::TestAppContext,
    ) {
        let (probe, cx) = open_session_modal(
            cx,
            theme::UiPrefs {
                ui_font_size: *theme::FONT_SIZES.last().unwrap(),
                spacing_density: *theme::SPACING_DENSITIES.last().unwrap(),
                ..Default::default()
            },
            PendingConfirm::DeleteSession {
                title: "Review guidelines for code changes and a long conversation title "
                    .repeat(30),
                cwd: None,
                path: PathBuf::from(format!("/store/sessions/{}.jsonl", "session".repeat(30))),
            },
        );
        assert!(cx
            .debug_bounds("session-delete-confirm-workspace")
            .is_none());
        let card = cx.debug_bounds("session-delete-confirm-card").unwrap();
        let actions = cx.debug_bounds("session-delete-confirm-actions").unwrap();
        assert!(
            card.top() >= px(0.) && card.bottom() <= px(640.),
            "{card:?}"
        );
        assert!(actions.bottom() <= card.bottom());
        let scroll = cx.update(|_, cx| probe.read(cx).scroll.clone());
        assert!(scroll.max_offset().y > px(0.));
        assert_eq!(scroll.offset().y, px(0.));

        cx.simulate_keystrokes("pagedown");
        cx.run_until_parked();
        let paged = scroll.offset().y;
        assert!(
            paged < px(0.),
            "Page Down must reach the scroll body from Cancel"
        );
        assert_eq!(
            cx.debug_bounds("session-delete-confirm-actions"),
            Some(actions)
        );
        cx.simulate_keystrokes("pageup");
        cx.run_until_parked();
        assert_eq!(scroll.offset().y, px(0.));

        for _ in 0..10 {
            cx.simulate_keystrokes("pagedown");
            cx.run_until_parked();
        }
        assert_eq!(scroll.offset().y, -scroll.max_offset().y);
        let file = cx.debug_bounds("session-delete-confirm-file").unwrap();
        let body = scroll.bounds();
        assert!(file.top() >= body.top() && file.bottom() <= body.bottom() + px(1.));
        assert_eq!(
            cx.debug_bounds("session-delete-confirm-actions"),
            Some(actions)
        );
    }

    /// A prompt that now carries a consequence line, with no scrollable
    /// target, still keeps its footer inside the window at the largest UI
    /// scale — the media and the header grow, the card does not push its
    /// actions off.
    #[gpui::test]
    fn a_described_prompt_keeps_its_actions_at_maximum_scale(cx: &mut gpui::TestAppContext) {
        let (_, cx) = open_session_modal(
            cx,
            theme::UiPrefs {
                ui_font_size: *theme::FONT_SIZES.last().unwrap(),
                spacing_density: *theme::SPACING_DENSITIES.last().unwrap(),
                ..Default::default()
            },
            PendingConfirm::RemoveMcpServer {
                name: "a-very-long-mcp-server-name-that-has-to-wrap-inside-the-card".into(),
            },
        );
        let mut bounds = |id| {
            cx.debug_bounds(id)
                .unwrap_or_else(|| panic!("missing {id}"))
        };
        let card = bounds("mcp-remove-confirm-card");
        let header = bounds("mcp-remove-confirm-title");
        let mark = bounds("confirm-mark");
        let heading = bounds("mcp-remove-confirm-heading");
        let body = bounds("mcp-remove-confirm-body");
        let target = bounds("mcp-remove-confirm-target-title");
        let actions = bounds("mcp-remove-confirm-actions");
        let cancel = bounds("mcp-remove-confirm-cancel-button");
        let confirm = bounds("mcp-remove-confirm-confirm-button");
        // The media is the alert-dialog proportion (40px holding a 24px
        // glyph), not a 16px glyph floating beside the paragraph.
        assert!(
            mark.size.width >= px(36.),
            "mark {mark:?} is the size of a row tile, not a dialog media"
        );
        // The mark leads, the question and its consequence read beside it.
        assert!(
            mark.right() < heading.left(),
            "mark {mark:?} overlaps the heading {heading:?}"
        );
        assert!(
            heading.size.height > mark.size.height,
            "heading {heading:?} collapsed beside the media"
        );
        assert!(confirm.right() <= actions.right());
        assert!(cancel.right() < confirm.left());
        assert!(
            mark.left() >= header.left() && mark.right() < header.right(),
            "mark {mark:?} runs outside {header:?}"
        );
        assert!(
            header.bottom() <= body.top() + px(1.),
            "header {header:?} overlaps body {body:?}"
        );
        assert!(
            target.left() >= body.left() && target.right() <= body.right() + px(1.),
            "target {target:?} runs outside body {body:?}"
        );
        assert!(
            body.bottom() <= actions.top() + px(1.),
            "body {body:?} overlaps actions {actions:?}"
        );
        assert!(actions.bottom() <= card.bottom() + px(1.));
        assert!(
            card.top() >= px(0.) && card.bottom() <= px(640.),
            "{card:?}"
        );
    }

    /// Each surface owns its prompt id and its own verb, so two armed asks
    /// never paint the same element ids and none falls back to a bare "OK".
    /// Every card asks a question and says the consequence under it; the
    /// object it acts on rides in the target block.
    #[test]
    fn each_removal_names_its_object_and_its_own_prompt() {
        let theme = Theme::for_id(crate::theme::ThemeId::ALL[0]);
        let mut ids = std::collections::HashSet::new();
        for confirm in every_variant() {
            assert!(ids.insert(confirm.id()), "{} is used twice", confirm.id());
            assert!(
                !confirm.title().is_empty(),
                "{} has no question",
                confirm.id()
            );
            assert!(
                !confirm.body().is_empty(),
                "{} does not say what happens",
                confirm.id()
            );
            assert_ne!(
                confirm.title(),
                confirm.body(),
                "{} asks and answers with one sentence",
                confirm.id()
            );
            assert!(
                !confirm.confirm_label().is_empty(),
                "{} has no action label",
                confirm.id()
            );
            // These act on everything of their kind at once; every other
            // prompt has one object to name.
            if !matches!(
                confirm,
                PendingConfirm::RunSessionRetention | PendingConfirm::ResetShortcuts
            ) {
                assert!(
                    confirm.target(&theme).is_some(),
                    "{} names no object",
                    confirm.id()
                );
            }
        }

        let provider = PendingConfirm::RemoveProvider {
            id: "acme".into(),
            name: "Acme".into(),
        };
        assert_eq!(
            provider.title(),
            tr!("settings.remove_this_provider").to_string()
        );

        // The account's name is the target's title; the card asks the
        // question and the body carries the sign-out.
        let account = PendingConfirm::RemoveAccount {
            id: "openai~work".into(),
            label: "Work".into(),
            alias: "openai~work".into(),
        };
        assert_eq!(account.title(), tr!("accounts.remove_confirm").to_string());
        assert_eq!(
            account.body(),
            tr!("accounts.remove_confirm_body").to_string()
        );

        // A file that shadows a built-in says the built-in comes back; a
        // plain agent file says Undo can restore it.
        let plain = PendingConfirm::DeleteSubagent {
            path: PathBuf::from("/tmp/agents/scout.md"),
            name: "scout".into(),
            overrides_builtin: false,
        };
        let override_file = PendingConfirm::DeleteSubagent {
            path: PathBuf::from("/tmp/agents/scout.md"),
            name: "scout".into(),
            overrides_builtin: true,
        };
        assert_eq!(plain.title(), override_file.title());
        assert_eq!(
            plain.body(),
            tr!("subagents_ui.delete_confirm_body").to_string()
        );
        assert_eq!(
            override_file.body(),
            tr!("subagents_ui.reset_confirm_body", name = "scout").to_string()
        );
        assert_ne!(plain.body(), override_file.body());
    }
}
