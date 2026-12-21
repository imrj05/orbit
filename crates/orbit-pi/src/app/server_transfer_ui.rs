//! Preview and explicit confirmation for transferring local commits and
//! working changes to a remote checkout. All git work runs off the UI thread;
//! the host script refuses dirty/diverged checkouts and rolls back failures.

use std::sync::atomic::{AtomicU64, Ordering};

use super::ssh_auth_ui::AuthThen;
use super::*;
use crate::remote_hosts::{self, ProbeFailure, RemoteHost};
use crate::theme::tokens::{DynamicSpacing, TextSize};
use crate::transfer::{self, RemoteCheckout, TransferFileKind, TransferPlan};
use crate::ui::banner::{Banner, BannerTone};
use crate::ui::button::ButtonVariant;
use crate::ui::dialog::modal_button;
use crate::ui::prelude::*;

static NEXT_TRANSFER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TransferPhase {
    Inspecting,
    Ready,
    Building,
    Applying,
    Done(String),
}

pub(crate) struct ServerTransferDialog {
    generation: u64,
    host: RemoteHost,
    dest: String,
    workspace: PathBuf,
    phase: TransferPhase,
    plan: Option<TransferPlan>,
    error: Option<String>,
}

#[cfg(test)]
impl ServerTransferDialog {
    pub(super) fn test_ready(
        host: RemoteHost,
        dest: String,
        workspace: PathBuf,
        plan: TransferPlan,
    ) -> Self {
        Self {
            generation: 1,
            host,
            dest,
            workspace,
            phase: TransferPhase::Ready,
            plan: Some(plan),
            error: None,
        }
    }
}

impl OrbitApp {
    pub(super) fn open_server_transfer(&mut self, host_name: String, cx: &mut Context<Self>) {
        let Some(host) = self
            .remote_hosts
            .iter()
            .find(|host| host.name == host_name && host.enabled)
            .cloned()
        else {
            self.toast_warning(tr!("transfer.host_missing"));
            cx.notify();
            return;
        };
        let workspace = self
            .current_workspace
            .clone()
            .or_else(|| std::env::current_dir().ok());
        let Some(workspace) = workspace else {
            self.toast_error(tr!("transfer.no_workspace"));
            cx.notify();
            return;
        };
        let generation = NEXT_TRANSFER.fetch_add(1, Ordering::Relaxed);
        self.server_transfer = Some(ServerTransferDialog {
            generation,
            host: host.clone(),
            dest: host.dir.clone(),
            workspace,
            phase: TransferPhase::Inspecting,
            plan: None,
            error: None,
        });
        self.run_remote_probe(host, AuthThen::ServerTransfer(generation), 0, cx);
        cx.notify();
    }

    pub(super) fn close_server_transfer(&mut self, cx: &mut Context<Self>) {
        let busy = self.server_transfer.as_ref().is_some_and(|dialog| {
            matches!(
                dialog.phase,
                TransferPhase::Inspecting | TransferPhase::Building | TransferPhase::Applying
            )
        });
        if !busy && self.server_transfer.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn server_transfer_alive(&self, generation: u64) -> bool {
        self.server_transfer
            .as_ref()
            .is_some_and(|dialog| dialog.generation == generation)
    }

    pub(super) fn fail_server_transfer(
        &mut self,
        generation: u64,
        message: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(dialog) = self
            .server_transfer
            .as_mut()
            .filter(|dialog| dialog.generation == generation)
        {
            if dialog.phase == TransferPhase::Inspecting {
                dialog.phase = TransferPhase::Ready;
                dialog.error = Some(message.clone());
            }
        }
        self.toast_error(message);
        cx.notify();
    }

    /// Connection check passed. Read the local and host checkouts off-thread.
    pub(super) fn start_server_transfer(
        &mut self,
        host: RemoteHost,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self
            .server_transfer
            .as_ref()
            .filter(|dialog| dialog.generation == generation)
        else {
            return;
        };
        let workspace = dialog.workspace.clone();
        let dest = dialog.dest.clone();
        let secret = self.remote_secret(&host);
        cx.spawn(async move |this, cx| {
            let host_for_inspect = host.clone();
            let dest_for_inspect = dest.clone();
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let local = transfer::inspect_local(&workspace);
                    let remote = remote_hosts::inspect_transfer(
                        &host_for_inspect,
                        &dest_for_inspect,
                        secret.as_deref(),
                    );
                    (local, remote)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.finish_server_transfer(host, generation, outcome, cx)
            });
        })
        .detach();
        cx.notify();
    }

    fn finish_server_transfer(
        &mut self,
        host: RemoteHost,
        generation: u64,
        outcome: (
            Result<transfer::LocalTransfer, String>,
            Result<RemoteCheckout, ProbeFailure>,
        ),
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = self
            .server_transfer
            .as_mut()
            .filter(|dialog| dialog.generation == generation)
        else {
            return;
        };
        let (local, remote) = outcome;
        let local = match local {
            Ok(local) => local,
            Err(error) => {
                dialog.phase = TransferPhase::Ready;
                dialog.error = Some(error);
                cx.notify();
                return;
            }
        };
        let remote = match remote {
            Ok(remote) => remote,
            Err(failure) => {
                dialog.phase = TransferPhase::Ready;
                dialog.error = Some(super::remote_providers_ui::failure_text(failure, &host));
                cx.notify();
                return;
            }
        };
        let plan = transfer::plan_transfer(local, remote);
        dialog.phase = TransferPhase::Ready;
        // A rebuilt preview keeps the note that says why it was rebuilt.
        let moved = tr!("transfer.local_moved");
        dialog.error = dialog.error.take().filter(|error| *error == moved);
        dialog.plan = Some(plan);
        cx.notify();
    }

    pub(super) fn server_transfer_toggle(&mut self, path: String, cx: &mut Context<Self>) {
        if let Some(dialog) = self.server_transfer.as_mut() {
            if !matches!(dialog.phase, TransferPhase::Ready) {
                return;
            }
            if let Some(plan) = dialog.plan.as_mut() {
                if let Some(file) = plan.local.files.iter_mut().find(|file| file.path == path) {
                    if !file.too_large {
                        file.selected = !file.selected;
                    }
                }
            }
        }
        cx.notify();
    }

    pub(super) fn server_transfer_submit(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.server_transfer.as_ref() else {
            return;
        };
        if !matches!(dialog.phase, TransferPhase::Ready) {
            return;
        }
        let Some(plan) = dialog.plan.clone() else {
            return;
        };
        if plan.blocked.is_some() || !transfer_has_changes(&plan) {
            return;
        }
        let host = dialog.host.clone();
        let dest = dialog.dest.clone();
        let generation = dialog.generation;
        if let Some(dialog) = self.server_transfer.as_mut() {
            dialog.phase = TransferPhase::Building;
            dialog.error = None;
        }
        let secret = self.remote_secret(&host);
        cx.spawn(async move |this, cx| {
            let payload = cx
                .background_executor()
                .spawn(async move {
                    let payload = transfer::build_payload(&plan);
                    let moved = payload.is_err() && transfer::local_moved(&plan);
                    (payload, moved)
                })
                .await;
            let payload = match payload {
                (Ok(payload), _) => payload,
                (Err(error), moved) => {
                    let _ = this.update(cx, |app, cx| {
                        let Some(dialog) = app
                            .server_transfer
                            .as_mut()
                            .filter(|dialog| dialog.generation == generation)
                        else {
                            return;
                        };
                        dialog.error = Some(error);
                        if moved {
                            // Read both checkouts again so the preview shows
                            // what would be sent now; nothing was sent.
                            dialog.phase = TransferPhase::Inspecting;
                            dialog.plan = None;
                            app.start_server_transfer(host.clone(), generation, cx);
                        } else {
                            dialog.phase = TransferPhase::Ready;
                        }
                        cx.notify();
                    });
                    return;
                }
            };
            let _ = this.update(cx, |app, cx| {
                if let Some(dialog) = app
                    .server_transfer
                    .as_mut()
                    .filter(|dialog| dialog.generation == generation)
                {
                    dialog.phase = TransferPhase::Applying;
                }
                cx.notify();
            });
            let host_for_apply = host.clone();
            let dest_for_apply = dest.clone();
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    remote_hosts::apply_transfer(
                        &host_for_apply,
                        &dest_for_apply,
                        &payload,
                        secret.as_deref(),
                    )
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                let Some(dialog) = app
                    .server_transfer
                    .as_mut()
                    .filter(|dialog| dialog.generation == generation)
                else {
                    return;
                };
                match outcome {
                    Ok(transfer::TransferApplyResult::Ok(head)) => {
                        dialog.phase = TransferPhase::Done(head);
                        app.toast_success(tr!("transfer.done", host = host.name.clone()));
                    }
                    Ok(failed @ transfer::TransferApplyResult::Failed { .. }) => {
                        dialog.phase = TransferPhase::Ready;
                        dialog.error = Some(transfer::apply_failure_text(&failed));
                    }
                    Err(failure) => {
                        dialog.phase = TransferPhase::Ready;
                        dialog.error =
                            Some(super::remote_providers_ui::failure_text(failure, &host));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn server_transfer_layer(
        &self,
        theme: Theme,
        this: Entity<OrbitApp>,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let dialog = self.server_transfer.as_ref()?;
        let theme = theme.for_floating();
        let body = match &dialog.phase {
            TransferPhase::Inspecting => div()
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_muted)
                .child(tr!("transfer.inspecting", host = dialog.host.name.clone()))
                .into_any_element(),
            TransferPhase::Done(head) => div()
                .flex()
                .flex_col()
                .gap(DynamicSpacing::Base08.px(&theme))
                .child(
                    div()
                        .text_size(TextSize::Default.px(&theme))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_primary)
                        .child(tr!("transfer.complete", host = dialog.host.name.clone())),
                )
                .child(
                    div()
                        .font_family(theme::code_font_family())
                        .text_size(TextSize::XSmall.px(&theme))
                        .text_color(theme.text_muted)
                        .child(head.clone()),
                )
                .into_any_element(),
            TransferPhase::Ready | TransferPhase::Building | TransferPhase::Applying => {
                let Some(plan) = &dialog.plan else {
                    let message = dialog
                        .error
                        .clone()
                        .unwrap_or_else(|| tr!("transfer.unavailable"));
                    return Some(
                        self.transfer_modal(
                            &theme,
                            dialog,
                            div()
                                .child(Banner::note(BannerTone::Error, message, &theme))
                                .into_any_element(),
                            false,
                            this.clone(),
                            cx,
                        ),
                    );
                };
                self.transfer_preview(theme, dialog, plan, this.clone(), cx)
            }
        };
        let can_go = matches!(dialog.phase, TransferPhase::Done(_));
        Some(self.transfer_modal(&theme, dialog, body, can_go, this, cx))
    }

    fn transfer_preview(
        &self,
        theme: Theme,
        dialog: &ServerTransferDialog,
        plan: &TransferPlan,
        this: Entity<OrbitApp>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let mut body = div()
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base12.px(&theme))
            .child(
                div()
                    .text_size(TextSize::Small.px(&theme))
                    .text_color(theme.text_secondary)
                    .child(tr!(
                        "transfer.destination",
                        host = dialog.host.name.clone(),
                        dest = dialog.dest.clone()
                    )),
            )
            .child(
                div()
                    .text_size(TextSize::XSmall.px(&theme))
                    .text_color(theme.text_muted)
                    .child(if plan.fresh {
                        tr!(
                            "transfer.fresh_checkout",
                            branch = plan.local.branch.clone()
                        )
                    } else {
                        tr!(
                            "transfer.existing_checkout",
                            branch = plan.local.branch.clone(),
                            head = plan
                                .expected_head
                                .as_deref()
                                .map(|head| head.chars().take(8).collect::<String>())
                                .unwrap_or_default()
                        )
                    }),
            );
        if let Some(error) = &dialog.error {
            body = body.child(Banner::note(BannerTone::Error, error.clone(), &theme));
        }
        if let Some(blocked) = &plan.blocked {
            body = body.child(Banner::note(BannerTone::Error, blocked.clone(), &theme));
        }
        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap(DynamicSpacing::Base04.px(&theme))
                .child(
                    div()
                        .text_size(TextSize::Small.px(&theme))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_secondary)
                        .child(crate::ui::text::number("transfer-commits", tr!("transfer.commits", count = plan.commits.len()))),
                )
                .when(plan.commits.is_empty(), |col| {
                    col.child(
                        div()
                            .text_size(TextSize::XSmall.px(&theme))
                            .text_color(theme.text_muted)
                            .child(tr!("transfer.no_commits")),
                    )
                })
                .children(plan.commits.iter().take(8).map(|commit| {
                    div()
                        .flex()
                        .items_center()
                        .gap(DynamicSpacing::Base06.px(&theme))
                        .child(
                            div()
                                .font_family(theme::code_font_family())
                                .text_size(TextSize::XSmall.px(&theme))
                                .text_color(theme.text_muted)
                                .child(commit.short.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(TextSize::Small.px(&theme))
                                .text_color(theme.text_primary)
                                .child(commit.subject.clone()),
                        )
                }))
                .when(plan.commits.len() > 8, |col| {
                    col.child(
                        div()
                            .text_size(TextSize::XSmall.px(&theme))
                            .text_color(theme.text_muted)
                            .child(crate::ui::text::number("more-commits", tr!("transfer.more_commits", count = plan.commits.len() - 8))),
                    )
                }),
        );
        let selected_count = plan.local.files.iter().filter(|file| file.selected).count();
        let mut file_list = div()
            .id("transfer-files")
            .max_h(px(220.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .rounded(crate::theme::tokens::panel::RADIUS.px(&theme))
            .border_1()
            .border_color(theme.hairline());
        for (ix, file) in plan.local.files.iter().enumerate() {
            let disabled = file.too_large;
            let path = file.path.clone();
            let row_this = this.clone();
            let selector = format!("transfer-file-{ix}");
            let kind = match file.kind {
                TransferFileKind::Tracked => tr!("transfer.kind_tracked"),
                TransferFileKind::Untracked => tr!("transfer.kind_untracked"),
                TransferFileKind::Ignored => tr!("transfer.kind_ignored"),
            };
            let mut label = format!("{path} · {kind}");
            if file.secret {
                label.push_str(&format!(" · {}", tr!("transfer.kind_secret")));
            }
            let size = if disabled {
                tr!("server_clone.too_large")
            } else {
                crate::skills::format_size(file.size)
            };
            let row = div()
                .id(ElementId::Name(selector.clone().into()))
                .debug_selector(move || selector.clone())
                .flex_none()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base08.px(&theme))
                .px(DynamicSpacing::Base08.px(&theme))
                .py(DynamicSpacing::Base04.px(&theme))
                .when(!disabled, |row| row.cursor_pointer())
                .child(
                    crate::git_panel::widgets::check_box(file.selected, theme)
                        .when(disabled, |box_| {
                            box_.border_color(theme.text_disabled).bg(theme.overlay)
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(theme::code_font_family())
                        .text_size(TextSize::Small.px(&theme))
                        .text_color(if file.secret {
                            theme.warning
                        } else if disabled {
                            theme.text_secondary
                        } else {
                            theme.text_primary
                        })
                        .child(label),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(TextSize::XSmall.px(&theme))
                        .text_color(theme.text_muted)
                        .child(size),
                )
                .when(!disabled, |row| {
                    row.on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        row_this.update(cx, |app, cx| app.server_transfer_toggle(path.clone(), cx));
                    })
                });
            file_list = file_list.child(crate::motion::hover(
                row,
                format!("transfer-file-{ix}"),
                &theme,
                crate::motion::Hover::wash(&theme),
            ));
        }
        body = body
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(TextSize::Small.px(&theme))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_secondary)
                            .child(tr!(
                                "transfer.files",
                                count = selected_count,
                                total = plan.local.files.len()
                            )),
                    )
                    .when(plan.local.truncated, |line| {
                        line.child(
                            div()
                                .text_size(TextSize::XSmall.px(&theme))
                                .text_color(theme.text_muted)
                                .child(tr!("transfer.truncated")),
                        )
                    }),
            )
            .child(file_list);
        let selected_secret = plan
            .local
            .files
            .iter()
            .any(|file| file.selected && file.secret);
        let selected_ignored = plan
            .local
            .files
            .iter()
            .any(|file| file.selected && file.kind == TransferFileKind::Ignored);
        if selected_secret {
            body = body.child(Banner::note(
                BannerTone::Warning,
                tr!("transfer.secret_warning"),
                &theme,
            ));
        } else if selected_ignored {
            body = body.child(
                div()
                    .text_size(TextSize::XSmall.px(&theme))
                    .text_color(theme.text_muted)
                    .child(tr!("transfer.ignored_warning")),
            );
        }
        if matches!(
            dialog.phase,
            TransferPhase::Building | TransferPhase::Applying
        ) {
            body = body.child(
                div()
                    .text_size(TextSize::Small.px(&theme))
                    .text_color(theme.text_secondary)
                    .child(tr!("transfer.working")),
            );
        }
        let _ = cx;
        body.into_any_element()
    }

    fn transfer_modal(
        &self,
        theme: &Theme,
        dialog: &ServerTransferDialog,
        body: AnyElement,
        done: bool,
        this: Entity<OrbitApp>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let busy = matches!(
            dialog.phase,
            TransferPhase::Inspecting | TransferPhase::Building | TransferPhase::Applying
        );
        let blocked = dialog
            .plan
            .as_ref()
            .is_some_and(|plan| plan.blocked.is_some() || !transfer_has_changes(plan));
        let footer = div()
            .flex_none()
            .px(crate::theme::tokens::modal::footer_padding(theme))
            .py(crate::theme::tokens::modal::footer_padding(theme))
            .flex()
            .items_center()
            .gap(crate::theme::tokens::modal::footer_gap(theme))
            .border_t_1()
            .border_color(theme.hairline())
            .child(div().flex_1())
            .child({
                let this = this.clone();
                modal_button(
                    "transfer-close",
                    if done {
                        tr!("settings.close")
                    } else {
                        tr!("view.cancel")
                    },
                    ButtonVariant::Secondary,
                    &self.modal_cancel_focus,
                )
                .disabled(busy)
                .on_click(theme, move |_, _, cx| {
                    this.update(cx, |app, cx| app.close_server_transfer(cx))
                })
            });
        let footer = if done {
            footer
        } else {
            let this = this.clone();
            footer.child(
                modal_button(
                    "transfer-submit",
                    tr!("transfer.confirm"),
                    ButtonVariant::Primary,
                    &self.modal_confirm_focus,
                )
                .disabled(busy || blocked)
                .on_click(theme, move |_, _, cx| {
                    this.update(cx, |app, cx| app.server_transfer_submit(cx))
                }),
            )
        };
        let card = crate::ui::dialog::modal_card(theme)
            .debug_selector(|| "server-transfer-dialog".to_string())
            .modal_width(px(600.))
            .max_h(relative(0.86))
            .key_context("Picker")
            .on_action(
                cx.listener(|app, _: &crate::PickerCancel, _, cx| app.close_server_transfer(cx)),
            )
            .child(crate::ui::dialog::modal_header(
                theme,
                tr!("transfer.title", host = dialog.host.name.clone()),
                None,
            ))
            .child(
                div()
                    .id("transfer-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(crate::theme::tokens::modal::section_padding_x(theme, false))
                    .py(DynamicSpacing::Base16.px(theme))
                    .child(body),
            )
            .child(footer);
        crate::ui::dialog::modal_scrim(theme)
            .child(crate::motion::enter(
                card,
                "server-transfer-in",
                theme,
                crate::theme::tokens::Motion::Layout,
                None,
            ))
            .into_any_element()
    }
}

fn transfer_has_changes(plan: &TransferPlan) -> bool {
    !plan.commits.is_empty() && plan.bundle_needed
        || !plan.local.files.is_empty() && plan.local.files.iter().any(|file| file.selected)
        || plan.bundle_needed && plan.local.head.is_some()
}
