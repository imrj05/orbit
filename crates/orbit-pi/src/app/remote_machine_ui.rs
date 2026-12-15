//! Settings → Permissions, Skills, Plugins and MCP, per machine.
//!
//! The same four pages describe this Mac or one enabled host. A host view is
//! read-only except for one explicit action: importing this Mac's permission
//! rules, previewed in the shared confirmation card and merged without
//! replacing any host rule. Nothing here ever falls back to local state while a
//! host is selected.

use super::confirm_ui::PendingConfirm;
use super::mcp_ui::mcp_text_button;
use super::permissions_ui::note_row;
use super::ssh_auth_ui::AuthThen;
use super::*;
use crate::remote_hosts::{self, RemoteHost};
use crate::remote_machine::{self, RemoteInventory};
use crate::theme::tokens::{ButtonSize, DynamicSpacing, TextSize};
use crate::ui::chip::{ChipButton, ChipStyle};

#[derive(Debug, Clone)]
pub(super) struct RemoteMachineState {
    pub(super) host: String,
    pub(super) inventory: Option<RemoteInventory>,
    pub(super) error: Option<String>,
}

impl OrbitApp {
    pub(super) fn settings_machine_host(&self) -> Option<RemoteHost> {
        let name = self.settings_machine.as_ref()?;
        self.remote_hosts
            .iter()
            .find(|host| &host.name == name && host.enabled)
            .cloned()
    }

    /// Opening one of the four pages picks the session's machine once, then
    /// keeps an explicit choice. A host view is always read again from it.
    pub(super) fn settings_machine_opened(&mut self, cx: &mut Context<Self>) {
        self.reload_remote_hosts(cx);
        self.settings_machine_menu = false;
        if self.settings_machine_host().is_none() {
            self.settings_machine = self.remote.as_ref().map(|host| host.name.clone());
        }
        if let Some(host) = self.settings_machine_host() {
            // Re-opening a page keeps the last read; Refresh is the explicit
            // way to ask the host again.
            let loaded = self.remote_machine.as_ref().is_some_and(|state| {
                state.host == host.name && (state.inventory.is_some() || state.error.is_some())
            });
            if !loaded {
                self.refresh_settings_machine(cx);
            }
        } else {
            self.settings_machine = None;
            self.remote_machine = None;
        }
    }

    pub(super) fn select_settings_machine(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        self.settings_machine_menu = false;
        self.settings_machine = name;
        self.remote_machine = None;
        if self.settings_machine_host().is_some() {
            self.refresh_settings_machine(cx);
        }
        cx.notify();
    }

    pub(super) fn toggle_settings_machine_menu(&mut self, cx: &mut Context<Self>) {
        self.settings_machine_menu = !self.settings_machine_menu;
        cx.notify();
    }

    /// Check the connection first, so a saved password, host-key approval or
    /// cloud root guard is handled exactly as elsewhere.
    pub(super) fn refresh_settings_machine(&mut self, cx: &mut Context<Self>) {
        let Some(host) = self.settings_machine_host() else {
            return;
        };
        self.remote_machine = Some(RemoteMachineState {
            host: host.name.clone(),
            inventory: None,
            error: None,
        });
        self.run_remote_probe(host, AuthThen::MachineInventory, 0, cx);
    }

    pub(super) fn load_remote_machine(&mut self, host: RemoteHost, cx: &mut Context<Self>) {
        // A probe that started for an earlier selection must not overwrite the
        // machine the user is looking at now.
        if self.settings_machine_host().map(|selected| selected.name) != Some(host.name.clone()) {
            return;
        }
        self.remote_machine_request = self.remote_machine_request.wrapping_add(1);
        let request = self.remote_machine_request;
        self.remote_machine = Some(RemoteMachineState {
            host: host.name.clone(),
            inventory: None,
            error: None,
        });
        let secret = self.remote_secret(&host);
        cx.spawn(async move |this, cx| {
            let read_host = host.clone();
            let outcome = cx
                .background_executor()
                .spawn(async move { remote_machine::read(&read_host, secret.as_deref()) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.finish_remote_machine(host, request, outcome, cx)
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn settings_machine_failed(&mut self, message: String) {
        let Some(name) = self.settings_machine.clone() else {
            return;
        };
        self.remote_machine = Some(RemoteMachineState {
            host: name,
            inventory: None,
            error: Some(message),
        });
    }

    fn finish_remote_machine(
        &mut self,
        host: RemoteHost,
        request: u64,
        outcome: Result<RemoteInventory, remote_hosts::ProbeFailure>,
        cx: &mut Context<Self>,
    ) {
        if request != self.remote_machine_request
            || self.settings_machine_host().map(|selected| selected.name) != Some(host.name.clone())
        {
            return;
        }
        let error = match outcome {
            Ok(inventory) => {
                self.remote_machine = Some(RemoteMachineState {
                    host: host.name.clone(),
                    inventory: Some(inventory),
                    error: None,
                });
                None
            }
            Err(failure) => {
                let message = super::remote_providers_ui::failure_text(failure, &host);
                self.remote_machine = Some(RemoteMachineState {
                    host: host.name.clone(),
                    inventory: None,
                    error: Some(message.clone()),
                });
                Some(message)
            }
        };
        if let Some(error) = error {
            self.toast_error(error);
        }
        cx.notify();
    }

    /// The machine selector shared by the four pages. Hidden when there is no
    /// enabled host to choose.
    pub(super) fn settings_machine_selector(
        &self,
        theme: Theme,
        this: Entity<OrbitApp>,
    ) -> Option<AnyElement> {
        let hosts: Vec<&RemoteHost> = self
            .remote_hosts
            .iter()
            .filter(|host| host.enabled)
            .collect();
        if hosts.is_empty() {
            // Still name the machine: a page must never leave "which
            // machine is this?" to inference, even when no host exists.
            return Some(
                div()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .child(
                        div()
                            .text_size(TextSize::Default.px(&theme))
                            .text_color(theme.text_secondary)
                            .child(tr!("remote_machine.machine_label")),
                    )
                    .child(
                        div()
                            .px(DynamicSpacing::Base08.px(&theme))
                            .py(DynamicSpacing::Base04.px(&theme))
                            .rounded(crate::theme::tokens::Radius::Small.px(&theme))
                            .bg(theme.surface_elevated)
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_primary)
                            .child(tr!("providers_remote.this_mac")),
                    )
                    .into_any_element(),
            );
        }
        let selected = self.settings_machine_host();
        let (glyph, label) = match &selected {
            Some(host) => ("icons/cloud.svg", host.name.clone()),
            None => match self.settings_machine.as_deref() {
                // Keep naming the missing host; the page says it is
                // unavailable instead of pretending This Mac was chosen.
                Some(name) => ("icons/cloud.svg", name.to_string()),
                None => ("icons/monitor.svg", tr!("providers_remote.this_mac")),
            },
        };
        let open = self.settings_machine_menu;
        let toggle_this = this.clone();
        let button = div()
            .relative()
            .child(
                ChipButton::new("settings-machine", ChipStyle::Outlined { inset: false })
                    .size(ButtonSize::Large)
                    .selector("settings-machine")
                    .icon(glyph)
                    .label(label)
                    .open(open)
                    .on_mouse_up(&theme, move |_, _, cx| {
                        cx.stop_propagation();
                        toggle_this.update(cx, |app, cx| app.toggle_settings_machine_menu(cx));
                    }),
            )
            .children(open.then(|| {
                super::remote_providers_ui::machine_menu_with(
                    &hosts,
                    selected.as_ref(),
                    theme,
                    this.clone(),
                    "settings-machine",
                    std::rc::Rc::new(|app, pick, cx| app.select_settings_machine(pick, cx)),
                )
            }));
        Some(
            div()
                .flex()
                .items_center()
                .gap(DynamicSpacing::Base08.px(&theme))
                .child(
                    div()
                        .text_size(TextSize::Default.px(&theme))
                        .text_color(theme.text_secondary)
                        .child(tr!("remote_machine.machine_label")),
                )
                .child(button)
                .into_any_element(),
        )
    }

    /// The host toolbar. Permissions adds Import; every page can re-read.
    pub(super) fn remote_machine_toolbar(
        &self,
        host: &RemoteHost,
        theme: Theme,
        this: Entity<OrbitApp>,
    ) -> AnyElement {
        let mut row = div()
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base08.px(&theme))
            .child(mcp_text_button(
                "remote-machine-refresh".into(),
                tr!("remote_machine.refresh"),
                theme,
                false,
                this.clone(),
                |app, _, cx| app.refresh_settings_machine(cx),
            ));
        if self.settings_section == SettingsSection::Permissions {
            let import_host = host.clone();
            let enabled = self.remote_machine.as_ref().is_some_and(|state| {
                state
                    .inventory
                    .as_ref()
                    .is_some_and(|inventory| !inventory.rules_invalid)
                    && state.host == host.name
                    && !self.permission_rules.entries().is_empty()
            });
            if enabled {
                row = row.child(mcp_text_button(
                    "remote-machine-import".into(),
                    tr!("remote_machine.import_rules"),
                    theme,
                    true,
                    this.clone(),
                    move |app, _, cx| {
                        app.import_permissions_from_local(import_host.clone(), cx);
                    },
                ));
            }
        }
        row.into_any_element()
    }

    /// Open the preview for this Mac → host. The document is built here so the
    /// confirmation names exactly what would be added; cancellation writes
    /// nothing.
    pub(super) fn import_permissions_from_local(
        &mut self,
        host: RemoteHost,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self
            .remote_machine
            .as_ref()
            .filter(|state| state.host == host.name)
        else {
            return;
        };
        // A malformed host file stays blocked even if the button were reached.
        let Some(inventory) = state.inventory.as_ref().filter(|inv| !inv.rules_invalid) else {
            return;
        };
        let local = self.permission_rules.to_json();
        let local: serde_json::Value =
            serde_json::from_str(&local).unwrap_or_else(|_| serde_json::json!({"rules":[]}));
        let import = remote_machine::merge_permissions(inventory.rules.as_ref(), &local);
        if import.added == 0 {
            self.toast_info(tr!("remote_machine.nothing_to_import"));
            cx.notify();
            return;
        }
        self.request_confirm(
            PendingConfirm::ImportPermissions {
                host,
                document: import.document,
                revision: inventory.rules_revision.clone(),
                added_rules: import.added_rules,
                added: import.added,
                skipped: import.skipped,
                host_rules: import.host_rules,
                merged_rules: import.merged_rules,
            },
            cx,
        );
    }

    /// Confirmed: write on the host through a validated 0600 temp file, then
    /// read the file back so the page shows what the guard will actually read.
    pub(super) fn write_remote_permissions(
        &mut self,
        host: RemoteHost,
        document: serde_json::Value,
        revision: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let secret = self.remote_secret(&host);
        let host_for_write = host.clone();
        let document_for_write = document.clone();
        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    remote_machine::write_permissions(
                        &host_for_write,
                        &document_for_write,
                        revision.as_deref(),
                        secret.as_deref(),
                    )
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                match outcome {
                    Ok(()) => {
                        app.toast_success(tr!("remote_machine.imported", host = host.name.clone()));
                        app.load_remote_machine(host, cx);
                    }
                    Err(failure) => {
                        app.toast_error(super::remote_providers_ui::failure_text(failure, &host));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The selected host disappeared or was switched off while its page was
    /// open. Show that, never this Mac's rows.
    pub(super) fn remote_machine_unavailable_rows(
        &self,
        name: &str,
        theme: Theme,
    ) -> Vec<AnyElement> {
        vec![div()
            .debug_selector(|| "remote-machine-unavailable".to_string())
            .child(self.settings_section(
                theme,
                &tr!(
                    "remote_machine.machine_unavailable",
                    host = name.to_string()
                ),
                vec![note_row(
                    &tr!("remote_machine.machine_unavailable_hint"),
                    theme.text_secondary,
                    theme,
                )],
            ))
            .into_any_element()]
    }

    /// Read-only rows for the selected host. `page` picks the section, so each
    /// page still owns its own title and explanation.
    pub(super) fn remote_machine_rows(&self, host: &RemoteHost, theme: Theme) -> Vec<AnyElement> {
        let Some(state) = self
            .remote_machine
            .as_ref()
            .filter(|state| state.host == host.name)
        else {
            return vec![self.settings_section(
                theme,
                &tr!("remote_machine.loading", host = host.name.clone()),
                vec![note_row(&tr!("explorer.loading"), theme.text_muted, theme)],
            )];
        };
        let Some(inventory) = &state.inventory else {
            let message = state
                .error
                .clone()
                .unwrap_or_else(|| tr!("explorer.loading"));
            return vec![self.settings_section(
                theme,
                &tr!("remote_machine.unavailable", host = host.name.clone()),
                vec![note_row(&message, theme.error, theme)],
            )];
        };
        let (id, section) = match self.settings_section {
            SettingsSection::Permissions => (
                "permissions",
                self.remote_permissions_section(host, inventory, theme),
            ),
            SettingsSection::Plugins => (
                "plugins",
                self.remote_plugins_section(host, inventory, theme),
            ),
            SettingsSection::Mcp => ("mcp", self.remote_mcp_section(host, inventory, theme)),
            SettingsSection::Skills => {
                ("skills", self.remote_skills_section(host, inventory, theme))
            }
            _ => return Vec::new(),
        };
        vec![div()
            .debug_selector(move || format!("remote-machine-page-{id}"))
            .child(section)
            .into_any_element()]
    }

    fn remote_permissions_section(
        &self,
        host: &RemoteHost,
        inventory: &RemoteInventory,
        theme: Theme,
    ) -> AnyElement {
        let rules = inventory
            .rules
            .as_ref()
            .map(|doc| crate::permissions::Rules::from_json(&doc.to_string()))
            .unwrap_or_default();
        let mut rows = Vec::new();
        if inventory.rules_invalid {
            rows.push(note_row(
                &tr!("remote_machine.rules_invalid", host = host.name.clone()),
                theme.error,
                theme,
            ));
        } else if rules.entries().is_empty() {
            rows.push(note_row(
                &tr!("remote_machine.no_rules", host = host.name.clone()),
                theme.text_muted,
                theme,
            ));
        } else {
            for rule in rules.entries() {
                let detail = format!(
                    "{} · {} · {}",
                    rule.scope.as_wire(),
                    rule.target.label(),
                    if rule.pattern.is_empty() {
                        tr!("permissions.every_call")
                    } else {
                        rule.pattern.clone()
                    }
                );
                rows.push(self.setting_row(theme, &rule.action.label(), Some(&detail), None, None));
            }
        }
        rows.push(self.setting_row(
            theme,
            &tr!("remote_machine.import_rules"),
            Some(&tr!("remote_machine.import_hint", host = host.name.clone())),
            None,
            None,
        ));
        self.settings_section_desc(
            theme,
            &tr!("remote_machine.permissions_title", host = host.name.clone()),
            Some(&tr!("remote_machine.read_only_hint")),
            rows,
        )
    }

    fn remote_skills_section(
        &self,
        host: &RemoteHost,
        inventory: &RemoteInventory,
        theme: Theme,
    ) -> AnyElement {
        let rows = if inventory.skills.is_empty() {
            vec![note_row(
                &tr!("remote_machine.no_skills", host = host.name.clone()),
                theme.text_muted,
                theme,
            )]
        } else {
            inventory
                .skills
                .iter()
                .map(|skill| {
                    self.setting_row(
                        theme,
                        &skill.name,
                        Some(&format!("{} · {}", skill.scope, skill.path)),
                        None,
                        None,
                    )
                })
                .collect()
        };
        self.settings_section_desc(
            theme,
            &tr!("remote_machine.skills_title", host = host.name.clone()),
            Some(&tr!("remote_machine.read_only_hint")),
            rows,
        )
    }

    fn remote_plugins_section(
        &self,
        host: &RemoteHost,
        inventory: &RemoteInventory,
        theme: Theme,
    ) -> AnyElement {
        let rows = if inventory.packages.is_empty() {
            vec![note_row(
                &tr!("remote_machine.no_plugins", host = host.name.clone()),
                theme.text_muted,
                theme,
            )]
        } else {
            inventory
                .packages
                .iter()
                .map(|package| {
                    self.setting_row(
                        theme,
                        &package.source,
                        Some(&format!(
                            "{} · {}",
                            package.scope,
                            if package.enabled {
                                tr!("remote_machine.enabled")
                            } else {
                                tr!("remote_machine.disabled")
                            }
                        )),
                        None,
                        None,
                    )
                })
                .collect()
        };
        self.settings_section_desc(
            theme,
            &tr!("remote_machine.plugins_title", host = host.name.clone()),
            Some(&tr!("remote_machine.read_only_hint")),
            rows,
        )
    }

    fn remote_mcp_section(
        &self,
        host: &RemoteHost,
        inventory: &RemoteInventory,
        theme: Theme,
    ) -> AnyElement {
        let rows = if inventory.mcp.is_empty() {
            vec![note_row(
                &tr!("remote_machine.no_mcp", host = host.name.clone()),
                theme.text_muted,
                theme,
            )]
        } else {
            inventory
                .mcp
                .iter()
                .map(|server| {
                    self.setting_row(theme, &server.name, Some(&server.scope), None, None)
                })
                .collect()
        };
        self.settings_section_desc(
            theme,
            &tr!("remote_machine.mcp_title", host = host.name.clone()),
            Some(&tr!("remote_machine.read_only_hint")),
            rows,
        )
    }
}
