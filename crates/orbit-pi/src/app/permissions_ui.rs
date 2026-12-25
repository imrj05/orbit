//! Settings → Permissions: one row per tool family, four states each.
//!
//! The page is deliberately flat, because the alternative — an editor with its
//! own scope, family, pattern and action fields — made the simple question
//! ("what may commands do?") read like a form to fill in. Every row here shows:
//!
//! - what is **set** for this scope: `Inherit` (no rule), or `Allow` / `Ask` /
//!   `Deny` as an explicit rule;
//! - what that resolves to, right-aligned as `→ Ask` — the same answer the
//!   guard extension gives, because `Rules::effective_action` mirrors its
//!   precedence;
//! - any **pattern rules** below it (`rm *` → Deny), indented, each removable.
//!
//! The scope chips at the top switch the whole page between every session, main
//! sessions only, and one subagent — that is the per-agent half, without a
//! second editor. Nothing here decides anything: the file written by
//! [`crate::permissions`] is what the guard enforces on the next tool call.
//!
//! Under **Full access** the board is replaced by a single statement, because
//! that mode runs before the rule table: nothing asks and nothing is refused
//! there, so showing editable rules would imply an effect they do not have.
//! Their stored rules survive untouched for when the mode is confined again.
//! The local computer-use helper has its own policy, independent of this board.

use super::*;
use crate::computer_permissions::{ComputerPermissions, DevicePermissions};
use crate::permissions::{Action, Rule, Rules, Scope, Target};
use crate::theme::tokens::{ButtonSize, DynamicSpacing, Radius, TextSize};
use crate::ui::button::{Button, ButtonVariant};
use crate::ui::button::{ButtonGroup};
use crate::ui::chip::{ChipButton, ChipStyle};
use crate::ui::field::TextField;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ComputerChange {
    Reload,
    Enabled(bool),
    Blocked(&'static str, bool),
    /// An autonomous capability (`computer_permissions::CAPS`) on or off.
    Autonomous(&'static str, bool),
    /// The chat's card: App control on, and computer use with it if that is
    /// off too.
    AppControlOn,
}

/// What a Settings change turns off. Each flag ends that capability's grants
/// and open cards in every chat (`OrbitApp::end_computer_capabilities`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct CapabilitiesOff {
    /// App control: app grants and `request_access` cards.
    pub apps: bool,
    /// Full-screen control and its card.
    pub screen: bool,
    /// The clipboard grant and its card.
    pub clipboard: bool,
    /// The master switch (all three): withdrawn cards say computer use is off.
    pub master: bool,
}

impl CapabilitiesOff {
    /// The capabilities `change` turns off, if it turns any off.
    pub(super) fn of(change: ComputerChange) -> Option<Self> {
        let off = Self::default();
        Some(match change {
            ComputerChange::Autonomous("app", false) => Self { apps: true, ..off },
            ComputerChange::Autonomous("screen", false) => Self { screen: true, ..off },
            ComputerChange::Autonomous("clipboard", false) => Self { clipboard: true, ..off },
            ComputerChange::Enabled(false) => Self {
                apps: true,
                screen: true,
                clipboard: true,
                master: true,
            },
            _ => return None,
        })
    }
}

/// macOS can leave a request open while the user disables Orbit's policy.
/// A late helper reply must never replace the status of a newer choice.
#[derive(Default)]
pub(super) struct ComputerGrants {
    generation: u64,
    pub(super) pending: bool,
    pub(super) report: Option<Result<DevicePermissions, String>>,
    /// The person turned full-screen control on while no usable status was
    /// in hand (a check in flight, or none yet): ask macOS once that check
    /// lands, on the same path as Request permissions.
    pub(super) ask_when_checked: bool,
}

impl ComputerGrants {
    fn invalidate(&mut self) {
        self.generation += 1;
        self.pending = false;
        self.report = None;
        self.ask_when_checked = false;
    }

    /// Whether a request can go out now; when not, it is remembered.
    fn ask_now_or_later(&mut self) -> bool {
        let now = !self.pending && matches!(self.report, Some(Ok(_)));
        self.ask_when_checked = !now;
        now
    }

    /// After a check lands: whether the remembered request goes out now. A
    /// failed check drops it (an incompatible helper is never asked).
    fn take_deferred_ask(&mut self) -> bool {
        let ask = std::mem::take(&mut self.ask_when_checked);
        ask && !self.pending && matches!(self.report, Some(Ok(_)))
    }

    fn finish(&mut self, generation: u64, report: Result<DevicePermissions, String>) {
        if generation == self.generation {
            self.report = Some(report);
            self.pending = false;
        }
    }
}

/// What the macOS status rows say, from the policy and the helper's last
/// report: the rows (`None` = no report yet, "Checking…"), the notes under
/// them, and whether anything Request permissions could ask for is missing.
#[derive(Debug, Default, PartialEq)]
pub(super) struct GrantStatus {
    pub(super) rows: Vec<(&'static str, String, Option<bool>)>,
    pub(super) notes: Vec<(&'static str, String)>,
    pub(super) partial: bool,
}

impl GrantStatus {
    pub(super) fn of(
        policy: &ComputerPermissions,
        report: Option<&Result<DevicePermissions, String>>,
    ) -> Self {
        let mut status = Self::default();
        let screen = (tr!("permissions.computer_screen"), policy.needs_screen());
        let ax = (tr!("permissions.computer_ax"), policy.needs_accessibility());
        let input = tr!("permissions.computer_input_monitoring");
        let clipboard = tr!("permissions.computer_clipboard");
        let grants = match report {
            // A failed check says so in its own note; no rows are guessed.
            Some(Err(_)) => return status,
            None => {
                status.rows.push(("screen", screen.0, None));
                status.rows.push(("accessibility", ax.0, None));
                if policy.needs_input_monitoring() {
                    status.rows.push(("input-monitoring", input, None));
                }
                if policy.needs_clipboard() {
                    status.rows.push(("clipboard", clipboard, None));
                }
                return status;
            }
            Some(Ok(grants)) => grants,
        };
        // (key, label, granted, needed, Request permissions can ask)
        let mut statuses = vec![
            ("screen", screen.0, Some(grants.screen), screen.1, true),
            ("accessibility", ax.0, Some(grants.accessibility), ax.1, true),
        ];
        // An older helper reports neither: its rows are left out, not guessed.
        if policy.needs_input_monitoring() {
            statuses.push(("input-monitoring", input, grants.input_monitoring, true, true));
            // Full control still works without it: Stop on the badge and the dock.
            if grants.input_monitoring == Some(false) {
                status
                    .notes
                    .push(("computer-input-monitoring-off", tr!("permissions.input_monitoring_off")));
            }
        }
        // macOS files posting clicks and keys under Accessibility, but the
        // two can disagree after the switch is flipped: say so only then,
        // and only while something posts them. Request permissions asks.
        if policy.needs_post_events() && grants.accessibility && grants.post_events == Some(false) {
            status
                .notes
                .push(("computer-post-events-off", tr!("permissions.post_events_off")));
            status.partial = true;
        }
        if policy.needs_clipboard() {
            // The helper only asks while paste privacy is the system default;
            // after Ask or Always Deny only System Settings can change it, so
            // Request permissions isn't offered for it (an older helper,
            // which doesn't say, still is).
            let asks = grants.clipboard_asks != Some(false);
            statuses.push(("clipboard", clipboard, grants.clipboard, true, asks));
            if grants.clipboard == Some(false) {
                let note = if asks {
                    tr!("permissions.clipboard_off")
                } else {
                    tr!("permissions.clipboard_off_settings")
                };
                status.notes.push(("computer-clipboard-off", note));
            }
        }
        for (key, label, granted, needed, asks) in statuses {
            let Some(granted) = granted else {
                continue;
            };
            status.rows.push((key, label, Some(granted)));
            status.partial |= needed && asks && !granted;
        }
        status
    }
}

/// The inline "add a pattern" form for one family. Only one is open at a time.
pub(super) struct PatternEditor {
    pub(super) target: Target,
    pub(super) action: Action,
    pub(super) pattern: Entity<ComposerInput>,
}

impl OrbitApp {
    // ── state ───────────────────────────────────────────────────────

    /// Re-read the rules and the agents a scope can name. Called when the page
    /// opens, so a hand-edited file or a new agent shows up without a restart.
    pub(super) fn refresh_permissions(&mut self, cx: &mut Context<Self>) {
        self.sandbox_on = crate::sandbox::enabled();
        self.refresh_sandbox_saved(cx);
        self.update_computer_permissions(ComputerChange::Reload, cx);
        self.permission_rules = Rules::load();
        self.permission_agents = crate::subagent_file::discover()
            .0
            .iter()
            .map(|agent| agent.name().to_string())
            .filter(|name| !name.is_empty())
            .collect();
        self.permission_agents.sort();
        self.permission_agents.dedup();
        // A scope whose agent file was deleted would hide every rule silently;
        // fall back to the scope that always exists.
        if let Scope::Agent(name) = &self.permission_scope {
            if !self.permission_agents.contains(name) {
                self.permission_scope = Scope::Any;
            }
        }
        self.pattern_editor = None;
        // Active grants paints from this cache; fill it now rather than on
        // the next heartbeat, so the page never opens on a stale list.
        #[cfg(target_os = "macos")]
        self.refresh_active_grants();
        cx.notify();
    }

    pub(super) fn can_manage_computer_use(&self) -> bool {
        cfg!(target_os = "macos") && self.remote_host_name().is_none()
    }

    pub(super) fn refresh_computer_policy_for_menu(&mut self, cx: &mut Context<Self>) {
        if self.computer_permissions.is_none() && self.extensions.has_computer_use() {
            self.update_computer_permissions(ComputerChange::Reload, cx);
        }
    }

    /// Serialize policy I/O, but never hold the write gate during a system prompt.
    pub(super) fn update_computer_permissions(
        &mut self,
        change: ComputerChange,
        cx: &mut Context<Self>,
    ) {
        if self.computer_permissions_busy || !self.can_manage_computer_use() {
            // A chat is waiting on this one: do it when the current write is
            // done, rather than drop it like a repeated press in Settings.
            self.app_control_wanted |= change == ComputerChange::AppControlOn;
            return;
        }
        // Turning a capability off ends it now in every session that holds
        // it, before the file is written (ending control is safe whatever
        // the write does). A deferred macOS ask for full control goes too.
        let off = CapabilitiesOff::of(change);
        if let Some(off) = off {
            if off.screen {
                self.computer_grants.ask_when_checked = false;
            }
            self.end_computer_capabilities(off);
        }
        // Tests never write the user's real policy: an edit is recorded and
        // goes no further (the file half is `computer_permissions`' tests).
        #[cfg(test)]
        if change != ComputerChange::Reload {
            self.computer_changes.push(change);
            return;
        }
        let helper = self.extensions.computer_use_helper().map(Path::to_owned);
        let turns_on = matches!(
            change,
            ComputerChange::Enabled(true) | ComputerChange::AppControlOn
        );
        if turns_on && helper.is_none() {
            #[cfg(target_os = "macos")]
            if change == ComputerChange::AppControlOn {
                self.app_control_changed();
            }
            return;
        }
        if turns_on || matches!(change, ComputerChange::Enabled(_)) {
            self.computer_grants.invalidate();
        }
        self.computer_permissions_busy = true;
        cx.spawn(async move |this, cx| {
            let (policy, probe) = cx
                .background_executor()
                .spawn(async move {
                    let mut probe = None;
                    let policy = ComputerPermissions::load().and_then(|mut policy| {
                        match change {
                            ComputerChange::Reload => (),
                            ComputerChange::Blocked(op, blocked) => {
                                policy.set_blocked(op, blocked)?
                            }
                            ComputerChange::Autonomous(cap, on) => {
                                policy.set_autonomous(cap, on)?
                            }
                            ComputerChange::Enabled(false) => policy.set_enabled(false)?,
                            ComputerChange::Enabled(true) | ComputerChange::AppControlOn => {
                                // Older helpers only support the four operations. Never opt in
                                // until a real, nonprompting status report proves compatibility.
                                probe = helper.as_deref().map(DevicePermissions::check);
                                if matches!(probe, Some(Ok(_))) {
                                    if change == ComputerChange::AppControlOn {
                                        policy.set_autonomous("app", true)?;
                                    }
                                    policy.set_enabled(true)?;
                                }
                            }
                        }
                        Ok(policy)
                    });
                    (policy, probe)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.finish_computer_change(change, policy, probe, cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// A policy edit's background half came back: take the policy (or its
    /// error) and the probe, then re-read or ask for the macOS grants it
    /// needs. An off change that was written ends its capabilities once
    /// more: a card answered, or a request that passed its capability check,
    /// between the first pass and the write could have granted again.
    pub(super) fn finish_computer_change(
        &mut self,
        change: ComputerChange,
        policy: Result<ComputerPermissions, String>,
        probe: Option<Result<DevicePermissions, String>>,
        cx: &mut Context<Self>,
    ) {
        let enabled = policy.as_ref().is_ok_and(ComputerPermissions::enabled);
        let request =
            matches!(change, ComputerChange::Enabled(true) | ComputerChange::AppControlOn)
                && matches!(probe, Some(Ok(_)))
                && enabled;
        if probe.is_some() {
            self.computer_grants.report = probe;
        } else if matches!(change, ComputerChange::Reload) && !enabled {
            self.computer_grants.invalidate();
        }
        let saved = policy.is_ok();
        let app_control = policy
            .as_ref()
            .is_ok_and(|policy| policy.enabled() && policy.autonomous_enabled("app"));
        self.computer_permissions = Some(policy);
        self.computer_permissions_busy = false;
        // A chat's card asked for this, or the person turned it on in
        // Settings while the card was open.
        if change == ComputerChange::AppControlOn && !app_control {
            self.toast_error(tr!("computer_use.app_control_failed"));
        }
        #[cfg(target_os = "macos")]
        if app_control || change == ComputerChange::AppControlOn {
            self.app_control_changed();
        }
        if std::mem::take(&mut self.app_control_wanted) {
            self.update_computer_permissions(ComputerChange::AppControlOn, cx);
        }
        if saved {
            if let Some(off) = CapabilitiesOff::of(change) {
                self.end_computer_capabilities(off);
            }
        }
        if request || (enabled && matches!(change, ComputerChange::Reload)) {
            self.inspect_computer_grants(request, cx);
        } else if enabled && saved {
            if let ComputerChange::Autonomous(cap, on) = change {
                // Full-screen control's turn-on asks macOS for Input
                // Monitoring (only what is still missing is asked for) —
                // now, or once a status check lands; any other capability
                // re-reads the status so its rows appear.
                let ask = on && cap == "screen" && self.computer_grants.ask_now_or_later();
                self.inspect_computer_grants(ask, cx);
            }
        }
        cx.notify();
    }

    fn inspect_computer_grants(&mut self, request: bool, cx: &mut Context<Self>) {
        let Some(helper) = self.extensions.computer_use_helper().map(Path::to_owned) else {
            return;
        };
        if self.computer_grants.pending
            || self.computer_permissions_busy
            || !self.can_manage_computer_use()
            || !matches!(&self.computer_permissions, Some(Ok(policy)) if policy.enabled())
            || (request && !matches!(self.computer_grants.report, Some(Ok(_))))
        {
            return;
        }
        self.computer_grants.pending = true;
        let generation = self.computer_grants.generation;
        cx.spawn(async move |this, cx| {
            let report = cx
                .background_executor()
                .spawn(async move {
                    if request {
                        DevicePermissions::request(&helper)
                    } else {
                        DevicePermissions::check(&helper)
                    }
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.computer_grants.finish(generation, report);
                if app.computer_grants.take_deferred_ask() {
                    app.inspect_computer_grants(true, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Every scope the page offers, in chip order.
    pub(super) fn scope_choices(&self) -> Vec<Scope> {
        let mut choices = vec![Scope::Any, Scope::Session];
        choices.extend(
            self.permission_agents
                .iter()
                .map(|name| Scope::Agent(name.clone())),
        );
        choices
    }

    /// A scope's chip label. Agent chips are just the agent's name: the row is
    /// already labelled "Applies to", so a prefix would only add noise.
    pub(super) fn scope_label(scope: &Scope) -> String {
        match scope {
            Scope::Any => tr!("permissions.scope.any"),
            Scope::Session => tr!("permissions.scope.session"),
            Scope::Agent(name) => name.clone(),
        }
    }

    pub(super) fn set_permission_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.permission_scope = scope;
        // The pattern form belongs to the scope it was opened in.
        self.pattern_editor = None;
        cx.notify();
    }

    /// Set one family's action in the current scope, or inherit again.
    ///
    /// `None` removes the rule rather than storing the mode's default: a file
    /// that only holds decisions a person made keeps answering "why is this
    /// allowed?" honestly.
    pub(super) fn set_family_action(
        &mut self,
        target: Target,
        action: Option<Action>,
        cx: &mut Context<Self>,
    ) {
        let scope = self.permission_scope.clone();
        self.permission_rules
            .set_family_action(&scope, target, action);
        self.persist_rules(cx);
    }

    pub(super) fn open_pattern_editor(&mut self, target: Target, cx: &mut Context<Self>) {
        let pattern = cx.new(|cx| {
            ComposerInput::new(cx)
                .with_element_id("permission-pattern-input")
                .with_key_context("Composer Picker")
                .with_max_lines(1)
                .with_wrap(false)
                .with_placeholder_key("permissions.pattern_placeholder")
        });
        self.pattern_editor = Some(PatternEditor {
            target,
            action: Action::Deny,
            pattern,
        });
        cx.notify();
    }

    pub(super) fn cancel_pattern_editor(&mut self, cx: &mut Context<Self>) {
        self.pattern_editor = None;
        cx.notify();
    }

    pub(super) fn set_pattern_action(&mut self, action: Action, cx: &mut Context<Self>) {
        if let Some(editor) = self.pattern_editor.as_mut() {
            editor.action = action;
            cx.notify();
        }
    }

    /// Add the pending pattern rule to the current scope.
    pub(super) fn add_pattern(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.pattern_editor.as_ref() else {
            return;
        };
        // A pattern mid-composition still holds the preedit; adding waits for
        // the IME rather than storing half a glob.
        if crate::composer::any_composing(cx, &[&editor.pattern]) {
            return;
        }
        let pattern = editor.pattern.read(cx).text();
        if pattern.trim().is_empty() {
            // "Every call" is the family row above this one, not a pattern.
            return;
        }
        let rule = Rule::new(
            self.permission_scope.clone(),
            editor.target,
            &pattern,
            editor.action,
        );
        if !self.permission_rules.upsert(rule) {
            self.toast_warning(tr!(
                "permissions.rule_limit",
                limit = crate::permissions::MAX_RULES
            ));
            return;
        }
        self.pattern_editor = None;
        self.persist_rules(cx);
    }

    pub(super) fn remove_pattern(&mut self, target: Target, pattern: &str, cx: &mut Context<Self>) {
        let scope = self.permission_scope.clone();
        if self
            .permission_rules
            .remove_pattern(&scope, target, pattern)
        {
            self.persist_rules(cx);
        }
    }

    /// Write the file the guard reads. A failure puts the page back on what is
    /// actually on disk: a rule the guard cannot read is not a rule.
    fn persist_rules(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.permission_rules.save() {
            self.permission_rules = Rules::load();
            self.toast_error(tr!("permissions.save_failed", error = error));
        }
        cx.notify();
    }

    /// Handle the baseline dropdown. Returns whether `kind` belongs here.
    pub(super) fn apply_permission_select(
        &mut self,
        kind: SettingsSelect,
        ix: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        match kind {
            SettingsSelect::AccessMode => {
                if let Some(mode) = AccessMode::ALL.get(ix).copied() {
                    self.set_access_mode(mode, cx);
                }
                true
            }
            _ => false,
        }
    }

    // ── page ────────────────────────────────────────────────────────

    pub(super) fn permissions_rows(
        &self,
        theme: Theme,
        this: Entity<OrbitApp>,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let mut sections = Vec::new();
        if self.can_manage_computer_use() {
            sections.push(self.computer_use_section(
                theme,
                this.clone(),
                self.extensions.has_computer_use(),
            ));
        }
        // Every chat's live grants, with Revoke: only while the installed
        // feature is on (switching it off has already ended them). Shown even
        // beside a remote chat, since local parked chats can hold grants.
        #[cfg(target_os = "macos")]
        if self.active_grants_shown() {
            sections.push(self.active_grants_section(theme, this.clone()));
        }
        if crate::sandbox::supported() && self.extensions.guard().is_some() {
            sections.push(self.sandbox_section(theme, this.clone()));
        }
        sections.push(self.permissions_baseline(theme, this.clone(), cx));
        sections.push(if self.access_mode == AccessMode::FullAccess {
            self.full_access_statement(theme)
        } else {
            self.permissions_tools(theme, this)
        });
        sections
    }

    /// Flip the sandbox switch. The guard reads the file on every call, so what
    /// could not be saved is not in force and the switch stays where it was.
    pub(super) fn set_sandbox(&mut self, on: bool, cx: &mut Context<Self>) {
        match crate::sandbox::set_enabled(on) {
            Ok(()) => self.sandbox_on = on,
            Err(error) => self.toast_error(tr!("sandbox.save_failed", error = error)),
        }
        cx.notify();
    }

    pub(super) fn refresh_sandbox_saved(&mut self, cx: &mut Context<Self>) {
        use crate::sandbox::SavedKind;
        let saved = crate::sandbox::saved();
        self.sandbox_saved_damaged = saved.damaged;
        let sites = saved.sites.into_iter().map(|site| (SavedKind::Site, site));
        let folders = saved.folders.into_iter().map(|folder| (SavedKind::Folder, folder));
        self.sandbox_saved = sites
            .chain(folders)
            .map(|(kind, value)| (kind, value, cx.focus_handle()))
            .collect();
    }

    /// Take back one site or folder. What could not be removed is still
    /// allowed, so its row stays.
    pub(super) fn forget_sandbox_saved(&mut self, kind: crate::sandbox::SavedKind, value: &str, cx: &mut Context<Self>) {
        if let Err(error) = crate::sandbox::forget(kind, value) {
            self.toast_error(tr!("sandbox.forget_failed", error = error));
        }
        self.refresh_sandbox_saved(cx);
        cx.notify();
    }

    fn clear_sandbox_saved(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = crate::sandbox::forget_all() {
            self.toast_error(tr!("sandbox.forget_failed", error = error));
        }
        self.refresh_sandbox_saved(cx);
        cx.notify();
    }

    /// The sites and folders commands may always reach, each with Remove.
    fn sandbox_saved_rows(&self, theme: Theme, this: &Entity<OrbitApp>) -> Vec<AnyElement> {
        use crate::sandbox::SavedKind;
        if self.sandbox_saved_damaged {
            let view = this.clone();
            let clear = Button::new("sandbox-clear", ButtonVariant::Secondary)
                .size(ButtonSize::Large)
                .label(tr!("sandbox.saved_reset"))
                .focus(&self.sandbox_clear_focus)
                .on_click(&theme, move |_, _, cx| {
                    view.update(cx, |app, cx| app.clear_sandbox_saved(cx));
                });
            return vec![div()
                .debug_selector(|| "sandbox-saved-damaged".into())
                .child(self.setting_row(
                    theme,
                    &tr!("sandbox.saved"),
                    Some(&tr!("sandbox.saved_damaged")),
                    None,
                    Some(clear.into_any_element()),
                ))
                .into_any_element()];
        }
        if self.sandbox_saved.is_empty() {
            return if self.sandbox_on {
                vec![div()
                    .debug_selector(|| "sandbox-saved-none".into())
                    .child(note_row(&tr!("sandbox.saved_none"), theme.text_muted, theme))
                    .into_any_element()]
            } else {
                Vec::new()
            };
        }
        self.sandbox_saved
            .iter()
            .enumerate()
            .map(|(ix, (kind, value, focus))| {
                let (kind, view, target) = (*kind, this.clone(), value.clone());
                let remove = Button::new(format!("sandbox-forget-{ix}"), ButtonVariant::Secondary)
                    .size(ButtonSize::Large)
                    .label(tr!("sandbox.forget"))
                    .tip(tr!("sandbox.forget_name", name = value.clone()))
                    .focus(focus)
                    .on_click(&theme, move |_, _, cx| {
                        view.update(cx, |app, cx| app.forget_sandbox_saved(kind, &target, cx));
                    });
                let what = match kind {
                    SavedKind::Site => tr!("sandbox.saved_site"),
                    SavedKind::Folder => tr!("sandbox.saved_folder"),
                };
                div()
                    .debug_selector(move || format!("sandbox-saved-{ix}"))
                    .child(self.setting_row(theme, value, Some(&what), None, Some(remove.into_any_element())))
                    .into_any_element()
            })
            .collect()
    }

    fn sandbox_section(&self, theme: Theme, this: Entity<OrbitApp>) -> AnyElement {
        let saved = self.sandbox_saved_rows(theme, &this);
        let on = self.sandbox_on;
        let title = tr!("sandbox.switch");
        let control = crate::ui::switch::switch("sandbox", title.clone(), on, &theme, move |_, cx| {
            this.update(cx, |app, cx| app.set_sandbox(!on, cx));
        });
        self.settings_section_desc(
            theme,
            &tr!("sandbox.title"),
            Some(&tr!("sandbox.limits")),
            std::iter::once(div()
                .debug_selector(|| "sandbox-row".into())
                .child(self.setting_row(
                    theme,
                    &title,
                    Some(&tr!("sandbox.description")),
                    None,
                    Some(control),
                ))
                .into_any_element())
            .chain(saved)
            .collect(),
        )
    }

    pub(super) fn computer_use_section(
        &self,
        theme: Theme,
        this: Entity<OrbitApp>,
        installed: bool,
    ) -> AnyElement {
        let mut rows = Vec::new();
        if !installed {
            rows.push(note_row(
                &tr!("permissions.computer_install"),
                theme.text_muted,
                theme,
            ));
        }
        match &self.computer_permissions {
            None => rows.push(note_row(&tr!("explorer.loading"), theme.text_muted, theme)),
            Some(Err(error)) => rows.push(note_row(
                &tr!("permissions.computer_unavailable", error = error.as_str()),
                theme.error,
                theme,
            )),
            Some(Ok(policy)) => {
                let enabled = policy.enabled();
                if enabled || installed {
                    let view = this.clone();
                    let control = crate::ui::switch::switch(
                        "computer-use-master",
                        tr!("permissions.computer_enable"),
                        enabled,
                        &theme,
                        move |_, cx| {
                            view.update(cx, |app, cx| {
                                app.update_computer_permissions(
                                    ComputerChange::Enabled(!enabled),
                                    cx,
                                )
                            });
                        },
                    );
                    // No busy meta beside the switch: text that comes and
                    // goes there reflows the row (edits no-op while busy).
                    rows.push(self.setting_row(
                        theme,
                        &tr!("permissions.computer_enable"),
                        None,
                        None,
                        Some(control),
                    ));
                }
                if installed {
                    if let Some(Err(error)) = &self.computer_grants.report {
                        rows.push(note_row(
                            &tr!("permissions.computer_probe_failed", error = error.as_str()),
                            theme.error,
                            theme,
                        ));
                    }
                }
                if installed && enabled {
                    rows.push(self.computer_app_control_row(
                        theme,
                        this.clone(),
                        policy.autonomous_enabled("app"),
                    ));
                    for (cap, id, title, description) in [
                        (
                            "screen",
                            "computer-use-full-screen",
                            tr!("permissions.full_screen"),
                            tr!("permissions.full_screen_description"),
                        ),
                        (
                            "clipboard",
                            "computer-use-clipboard",
                            tr!("permissions.clipboard"),
                            tr!("permissions.clipboard_description"),
                        ),
                    ] {
                        rows.push(self.computer_capability_row(
                            theme,
                            this.clone(),
                            (cap, id),
                            &title,
                            &description,
                            policy.autonomous_enabled(cap),
                        ));
                    }
                    rows.extend(self.computer_grant_rows(theme, this.clone(), policy));
                    for (op, disclosure) in [
                        ("snapshot", tr!("permissions.computer_snapshot")),
                        ("buttons", tr!("permissions.computer_buttons")),
                        ("press", tr!("permissions.computer_press")),
                        ("record", tr!("permissions.computer_record")),
                    ] {
                        rows.push(self.computer_operation_row(
                            theme,
                            this.clone(),
                            op,
                            &disclosure,
                            policy.is_blocked(op),
                        ));
                    }
                }
            }
        }
        self.settings_section_desc(
            theme,
            &tr!("permissions.computer"),
            Some(&tr!("permissions.computer_description")),
            rows,
        )
    }

    fn computer_operation_row(
        &self,
        theme: Theme,
        this: Entity<OrbitApp>,
        op: &'static str,
        disclosure: &str,
        blocked: bool,
    ) -> AnyElement {
        let state = if blocked {
            tr!("permissions.computer_blocked")
        } else {
            tr!("permissions.computer_ask")
        };
        let switch = crate::ui::switch::switch(
            format!("computer-permission-{op}"),
            op,
            !blocked,
            &theme,
            move |_, cx| {
                this.update(cx, |app, cx| {
                    app.update_computer_permissions(ComputerChange::Blocked(op, !blocked), cx);
                });
            },
        );
        let control = div()
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base08.px(&theme))
            .text_size(TextSize::Small.px(&theme))
            .text_color(theme.text_secondary)
            .child(state)
            .child(switch);
        self.setting_row(
            theme,
            op,
            Some(disclosure),
            None,
            Some(control.into_any_element()),
        )
    }

    /// App control: whether the model may ask to see and click apps itself,
    /// each app approved once per chat on its own card.
    fn computer_app_control_row(
        &self,
        theme: Theme,
        this: Entity<OrbitApp>,
        on: bool,
    ) -> AnyElement {
        let control = crate::ui::switch::switch("computer-use-app-control", tr!("permissions.computer_app_control"), on, &theme, move |_, cx| {
            this.update(cx, |app, cx| {
                app.update_computer_permissions(ComputerChange::Autonomous("app", !on), cx);
            });
        });
        self.setting_row(
            theme,
            &tr!("permissions.computer_app_control"),
            Some(&tr!("permissions.computer_app_control_description")),
            None,
            Some(control),
        )
    }

    /// Full-screen control or the clipboard: whether the model may ask for
    /// it, approved once per chat on its own card.
    fn computer_capability_row(
        &self,
        theme: Theme,
        this: Entity<OrbitApp>,
        (cap, id): (&'static str, &'static str),
        title: &str,
        description: &str,
        on: bool,
    ) -> AnyElement {
        let control = crate::ui::switch::switch(id, title.to_string(), on, &theme, move |_, cx| {
            this.update(cx, |app, cx| {
                app.update_computer_permissions(ComputerChange::Autonomous(cap, !on), cx);
            });
        });
        self.setting_row(
            theme,
            title,
            Some(description),
            None,
            Some(control),
        )
    }

    fn computer_grant_rows(&self, theme: Theme, this: Entity<OrbitApp>, policy: &ComputerPermissions) -> Vec<AnyElement> {
        let status = GrantStatus::of(policy, self.computer_grants.report.as_ref());
        let mut rows = Vec::new();
        for (key, label, granted) in status.rows {
            // No report yet: the same rows, saying Checking…, so the page
            // doesn't grow when the first answer lands.
            let text = match granted {
                None => tr!("common.checking"),
                Some(true) => tr!("permissions.computer_granted"),
                Some(false) => tr!("permissions.computer_not_granted"),
            };
            let selector = format!("computer-status-{key}");
            rows.push(
                div()
                    .debug_selector(move || selector.clone())
                    .child(self.setting_row(theme, &label, None, Some(&text), None))
                    .into_any_element(),
            );
        }
        for (selector, note) in status.notes {
            rows.push(
                div()
                    .debug_selector(move || selector.to_owned())
                    .child(note_row(&note, theme.text_secondary, theme))
                    .into_any_element(),
            );
        }
        if status.partial {
            rows.push(note_row(
                &tr!("permissions.computer_privacy_hint"),
                theme.text_secondary,
                theme,
            ));
        }
        // Both buttons are always there (a check in flight disables them,
        // keeping their labels), so nothing below moves while it runs.
        let busy = self.computer_grants.pending || self.computer_permissions_busy;
        let mut actions = row_frame(theme).flex_row().flex_wrap();
        for (request, id, label, focus) in [
            (
                true,
                "computer-use-request",
                tr!("permissions.computer_request"),
                &self.computer_request_focus,
            ),
            (
                false,
                "computer-use-check",
                tr!("permissions.computer_check"),
                &self.computer_check_focus,
            ),
        ] {
            let view = this.clone();
            // Request permissions has nothing to ask while nothing is missing.
            let disabled = busy || (request && !status.partial);
            let mut button = Button::new(id, ButtonVariant::Secondary)
                .size(ButtonSize::Large)
                .label(label)
                .disabled(disabled);
            if !disabled {
                button = button.focus(focus);
            }
            actions = actions.child(
                div()
                    .debug_selector(move || {
                        format!("{id}-{}", if disabled { "disabled" } else { "enabled" })
                    })
                    .child(
                        button
                            .on_click(&theme, move |_, _, cx| {
                                view.update(cx, |app, cx| app.inspect_computer_grants(request, cx));
                            })
                            .debug_selector(move || id.to_owned()),
                    ),
            );
        }
        rows.push(actions.into_any_element());
        rows
    }

    /// What Full access means, in place of the rule board.
    fn full_access_statement(&self, theme: Theme) -> AnyElement {
        self.settings_section_desc(
            theme,
            &tr!("permissions.full_access"),
            Some(&tr!("permissions.full_access_description")),
            vec![self.setting_row(
                theme,
                &tr!("permissions.full_access_row"),
                Some(&if self.sandbox_active() {
                    tr!("sandbox.full_access_row_description")
                } else {
                    tr!("permissions.full_access_row_description")
                }),
                None,
                None,
            )],
        )
    }

    /// The mode every `Inherit` falls back to, with the same three choices the
    /// composer chip offers.
    fn permissions_baseline(
        &self,
        theme: Theme,
        this: Entity<OrbitApp>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let selected = AccessMode::ALL
            .iter()
            .position(|mode| *mode == self.access_mode)
            .unwrap_or(0);
        let control = self.select_control(
            "permissions-access-mode",
            SettingsSelect::AccessMode,
            self.access_mode.label(),
            AccessMode::ALL.iter().map(|mode| mode.label()).collect(),
            selected,
            theme,
            this,
            cx,
        );
        self.settings_section_desc(
            theme,
            &tr!("permissions.baseline"),
            Some(&tr!("permissions.baseline_description")),
            vec![self.setting_row(
                theme,
                &tr!("permissions.access_mode"),
                Some(&self.access_mode.description_in(self.sandbox_active())),
                None,
                Some(control),
            )],
        )
    }

    /// The scope chips and one row per tool family, each with the four-state
    /// control, its resolved value, and its pattern rules.
    fn permissions_tools(&self, theme: Theme, this: Entity<OrbitApp>) -> AnyElement {
        let mut rows = vec![self.scope_row(theme, this.clone())];
        if let Scope::Agent(name) = &self.permission_scope {
            rows.push(note_row(
                &tr!("permissions.agent_note", name = name.as_str()),
                theme.warning,
                theme,
            ));
        }
        for target in Target::FAMILIES {
            rows.push(self.family_row(target, theme, this.clone()));
            for rule in self
                .permission_rules
                .pattern_rules(&self.permission_scope, target)
            {
                rows.push(self.pattern_row(target, rule, theme, this.clone()));
            }
            if self
                .pattern_editor
                .as_ref()
                .is_some_and(|editor| editor.target == target)
            {
                rows.push(self.pattern_editor_row(theme, this.clone()));
            }
        }
        self.settings_section_desc(
            theme,
            &tr!("permissions.tools"),
            Some(&tr!("permissions.tools_description")),
            rows,
        )
    }

    /// Which scope the page is editing. One chip per choice; the selected chip
    /// carries the fill and `text_primary`.
    fn scope_row(&self, theme: Theme, this: Entity<OrbitApp>) -> AnyElement {
        let chips = self
            .scope_choices()
            .into_iter()
            .enumerate()
            .map(|(ix, scope)| {
                let selected = scope == self.permission_scope;
                let label = Self::scope_label(&scope);
                let click_scope = scope.clone();
                let this = this.clone();
                ChipButton::new(format!("permissions-scope-{ix}"), ChipStyle::Select)
                    .size(ButtonSize::Large)
                    .selector(format!("permissions-scope-{ix}"))
                    .label(label)
                    .selected(selected)
                    .on_mouse_up(&theme, move |_, _, cx| {
                    let scope = click_scope.clone();
                    this.update(cx, |app, cx| app.set_permission_scope(scope, cx));
                })
            });
        row_frame(theme)
            .child(row_label(&tr!("permissions.applies_to"), theme))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .gap(DynamicSpacing::Base06.px(&theme))
                    .children(chips),
            )
            .into_any_element()
    }

    /// One family: what is set, what it resolves to, and the control.
    fn family_row(&self, target: Target, theme: Theme, this: Entity<OrbitApp>) -> AnyElement {
        let effective = self.permission_rules.effective_action(
            &self.permission_scope,
            target,
            self.access_mode,
        );
        let stored = self
            .permission_rules
            .family_rule(&self.permission_scope, target);
        let patterns = self
            .permission_rules
            .pattern_rules(&self.permission_scope, target)
            .len();

        let control = action_segments(
            format!("permissions-family-{}", target.as_wire()),
            stored,
            true,
            theme,
            {
                let this = this.clone();
                move |choice, cx| {
                    this.update(cx, |app, cx| app.set_family_action(target, choice, cx));
                }
            },
        );

        // The form replaces the button, so there is never a dead control while
        // a pattern is being typed.
        let open = self
            .pattern_editor
            .as_ref()
            .is_some_and(|editor| editor.target == target);
        let add_pattern = (!open).then(|| {
            let this = this.clone();
            ghost_button(
                format!("permissions-add-pattern-{}", target.as_wire()),
                &tr!("permissions.add_pattern"),
                theme,
            )
            .text_color(theme.text_muted)
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                this.update(cx, |app, cx| app.open_pattern_editor(target, cx));
            })
            .into_any_element()
        });

        row_frame(theme)
            .debug_selector(move || format!("permissions-family-{}", target.as_wire()))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .child(row_label(&target.label(), theme))
                    .child(
                        // The tool list is context, not content: it truncates
                        // rather than pushing the row's answer off the edge.
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_muted)
                            .child(target.hint()),
                    )
                    .when(patterns > 0, |line| {
                        line.child(
                            div()
                                .flex_none()
                                .text_size(TextSize::Small.px(&theme))
                                .text_color(theme.text_muted)
                                .child(crate::ui::text::number("pattern-count", tr!("permissions.pattern_count", count = patterns))),
                        )
                    })
                    .child(effective_label(effective, theme)),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base12.px(&theme))
                    .child(control)
                    .children(add_pattern),
            )
            .into_any_element()
    }

    /// One stored pattern rule: the glob, what it resolves to, and the three
    /// states (a pattern without an explicit action would be pointless).
    fn pattern_row(
        &self,
        target: Target,
        rule: &Rule,
        theme: Theme,
        this: Entity<OrbitApp>,
    ) -> AnyElement {
        let pattern = rule.pattern.clone();
        let control = action_segments(
            format!("permissions-pattern-{}", rule.pattern),
            Some(rule.action),
            false,
            theme,
            {
                let this = this.clone();
                let pattern = pattern.clone();
                // A pattern rule always has an action; "inherit" is not one of
                // its states, so a click stores the choice.
                move |choice, cx| {
                    if let Some(action) = choice {
                        this.update(cx, |app, cx| {
                            app.set_pattern_action_of(target, &pattern, action, cx)
                        });
                    }
                }
            },
        );
        let remove = {
            let this = this.clone();
            let pattern = pattern.clone();
            ghost_button(
                format!("permissions-remove-pattern-{}", rule.pattern),
                &tr!("permissions.remove"),
                theme,
            )
            .text_color(theme.text_muted)
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                let pattern = pattern.clone();
                this.update(cx, |app, cx| app.remove_pattern(target, &pattern, cx));
            })
        };
        div()
            .w_full()
            .pl(DynamicSpacing::Base32.px(&theme))
            .pr(DynamicSpacing::Base16.px(&theme))
            .py(DynamicSpacing::Base08.px(&theme))
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base08.px(&theme))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base08.px(&theme))
                    .child(
                        div()
                            .flex_none()
                            .font_family(theme::code_font_family())
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_primary)
                            .child(format!("\"{}\"", rule.pattern)),
                    )
                    .child(div().flex_1())
                    .child(effective_label(rule.action, theme)),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base12.px(&theme))
                    .child(control)
                    .child(remove),
            )
            .into_any_element()
    }

    /// The inline form that adds one pattern to one family.
    fn pattern_editor_row(&self, theme: Theme, this: Entity<OrbitApp>) -> AnyElement {
        let Some(editor) = self.pattern_editor.as_ref() else {
            return div().into_any_element();
        };
        let target = editor.target;
        let control = action_segments(
            format!("permissions-new-pattern-{}", target.as_wire()),
            Some(editor.action),
            false,
            theme,
            {
                let this = this.clone();
                move |choice, cx| {
                    if let Some(action) = choice {
                        this.update(cx, |app, cx| app.set_pattern_action(action, cx));
                    }
                }
            },
        );
        let add =
            {
                let this = this.clone();
                primary_button("permissions-pattern-add", &tr!("permissions.add"), theme)
                    .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                        this.update(cx, |app, cx| app.add_pattern(cx));
                    })
            };
        let cancel = {
            let this = this.clone();
            ghost_button(
                "permissions-pattern-cancel".into(),
                &tr!("permissions.cancel"),
                theme,
            )
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                this.update(cx, |app, cx| app.cancel_pattern_editor(cx));
            })
        };
        div()
            .w_full()
            .pl(DynamicSpacing::Base32.px(&theme))
            .pr(DynamicSpacing::Base16.px(&theme))
            .py(DynamicSpacing::Base12.px(&theme))
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base08.px(&theme))
            .child(
                div()
                    .text_size(TextSize::Small.px(&theme))
                    .text_color(theme.text_secondary)
                    .child({
                        let example = target.pattern_example();
                        if example.is_empty() {
                            tr!(
                                "permissions.pattern_hint_plain",
                                text = target.matches_text()
                            )
                        } else {
                            tr!(
                                "permissions.pattern_hint",
                                text = target.matches_text(),
                                example = example
                            )
                        }
                    }),
            )
            .child(TextField::new(editor.pattern.clone()).render(&theme))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(DynamicSpacing::Base12.px(&theme))
                    .child(control)
                    .child(add)
                    .child(cancel),
            )
            .into_any_element()
    }

    /// Change a stored pattern's action. Written here so `pattern_row` can keep
    /// its closures small; the rule keeps its place in the file.
    pub(super) fn set_pattern_action_of(
        &mut self,
        target: Target,
        pattern: &str,
        action: Action,
        cx: &mut Context<Self>,
    ) {
        let scope = self.permission_scope.clone();
        self.permission_rules
            .upsert(Rule::new(scope, target, pattern, action));
        self.persist_rules(cx);
    }
}

/// A row of a family board: full width, a comfortable column, hairline rhythm.
fn row_frame(theme: Theme) -> gpui::Div {
    div()
        .w_full()
        .px(DynamicSpacing::Base16.px(&theme))
        .py(DynamicSpacing::Base12.px(&theme))
        .flex()
        .flex_col()
        .gap(DynamicSpacing::Base08.px(&theme))
}

/// A row's leading label.
fn row_label(text: &str, theme: Theme) -> gpui::Div {
    div()
        .flex_none()
        .text_size(TextSize::Default.px(&theme))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.text_primary)
        .child(text.to_string())
}

/// What a row resolves to, right-aligned: `→ Ask`. The label carries the
/// meaning; `Deny` and `Ask` also take their status colour so a refusal reads
/// at a glance without colour being the only signal.
fn effective_label(action: Action, theme: Theme) -> AnyElement {
    let color = match action {
        Action::Allow => theme.text_muted,
        Action::Ask => theme.warning,
        Action::Deny => theme.error,
    };
    div()
        .flex_none()
        .text_size(TextSize::Small.px(&theme))
        .text_color(color)
        .child(tr!("permissions.effective", action = action.label()))
        .into_any_element()
}

/// A four-state (or three-state) control: `Inherit · Allow · Ask · Deny`.
///
/// `selected` is what is *stored* — `None` means the row is inheriting — while
/// the row's `→ …` label says what that resolves to. Choosing `Inherit` stores
/// nothing, so the file only ever holds decisions a person made.
fn action_segments<F>(
    id: String,
    selected: Option<Action>,
    include_inherit: bool,
    theme: Theme,
    on_pick: F,
) -> AnyElement
where
    F: Fn(Option<Action>, &mut App) + Clone + 'static,
{
    let mut choices: Vec<(Option<Action>, String)> = Vec::new();
    if include_inherit {
        choices.push((None, tr!("permissions.inherit")));
    }
    choices.extend(Action::ALL.iter().map(|action| {
        (
            Some(*action),
            tr!(match action {
                Action::Allow => "permissions.action.allow",
                Action::Ask => "permissions.action.ask",
                Action::Deny => "permissions.action.deny",
            }),
        )
    }));
    let mut group = ButtonGroup::new().size(crate::theme::tokens::ButtonSize::Large);
    for (ix, (choice, label)) in choices.into_iter().enumerate() {
        let pick = on_pick.clone();
        let id = format!("{id}-{ix}");
        group = group
            .segment(
                ElementId::Name(id.clone().into()),
                label,
                choice == selected,
                move |_, _, cx| pick(choice, cx),
            )
            .selector(format!("{id}-segment"));
    }
    group.render(&theme).into_any_element()
}

/// A quiet text button: the shared ghost variant at Compact size.
fn ghost_button(
    id: String,
    label: &str,
    theme: Theme,
) -> crate::motion::Hovered<gpui::Stateful<gpui::Div>> {
    Button::new(id, ButtonVariant::Ghost)
        .size(ButtonSize::Compact)
        .label(label.to_string())
        .render(&theme)
        .rounded(Radius::Small.px(&theme))
}

/// The one filled action on the page.
fn primary_button(
    id: &'static str,
    label: &str,
    theme: Theme,
) -> crate::motion::Hovered<gpui::Stateful<gpui::Div>> {
    Button::new(id, ButtonVariant::Primary)
        .size(ButtonSize::Large)
        .label(label.to_string())
        .render(&theme)
        .rounded(Radius::Medium.px(&theme))
}

/// A one-line consequence a row cannot show by itself.
pub(super) fn note_row(text: &str, color: Hsla, theme: Theme) -> AnyElement {
    div()
        .w_full()
        .px(DynamicSpacing::Base16.px(&theme))
        .py(DynamicSpacing::Base08.px(&theme))
        .text_size(TextSize::Small.px(&theme))
        .text_color(color)
        .child(text.to_string())
        .into_any_element()
}

#[cfg(test)]
mod grant_tests {
    use super::*;

    #[test]
    fn disabling_during_a_system_prompt_discards_its_late_reply() {
        let mut grants = ComputerGrants {
            pending: true,
            ..Default::default()
        };
        let prompt = grants.generation;
        grants.invalidate();
        assert!(!grants.pending);
        grants.pending = true; // a later check must stay in flight
        grants.finish(
            prompt,
            Ok(DevicePermissions {
                screen: true,
                accessibility: true,
                input_monitoring: None,
                clipboard: None,
                post_events: None,
                clipboard_asks: None,
            }),
        );
        assert!(grants.pending && grants.report.is_none());
        grants.finish(grants.generation, Err("helper unavailable".into()));
        assert!(!grants.pending && matches!(grants.report, Some(Err(_))));
    }

    fn policy(blocked: &[&str], autonomous: &[&str]) -> ComputerPermissions {
        serde_json::from_value(serde_json::json!({
            "version": 2, "enabled": true, "blocked": blocked, "autonomous": autonomous
        }))
        .unwrap()
    }

    fn report(screen: bool, clipboard: Option<bool>, clipboard_asks: Option<bool>) -> DevicePermissions {
        DevicePermissions {
            screen,
            accessibility: screen,
            input_monitoring: Some(true),
            clipboard,
            post_events: Some(true),
            clipboard_asks,
        }
    }

    /// Request permissions is only offered for the clipboard while the
    /// helper can still raise the paste alert; after Ask or Always Deny the
    /// note sends the person to System Settings instead.
    #[test]
    fn the_clipboard_is_only_partial_while_the_helper_can_ask() {
        let all = ["snapshot", "record", "buttons", "press"];
        let clipboard_only = policy(&all, &["clipboard"]);
        for (asks, partial, note) in [
            (None, true, tr!("permissions.clipboard_off")), // an older helper
            (Some(true), true, tr!("permissions.clipboard_off")),
            (Some(false), false, tr!("permissions.clipboard_off_settings")),
        ] {
            let status = GrantStatus::of(&clipboard_only, Some(&Ok(report(true, Some(false), asks))));
            assert_eq!(status.partial, partial, "{asks:?}");
            assert_eq!(status.notes, vec![("computer-clipboard-off", note)], "{asks:?}");
            assert!(status.rows.contains(&("clipboard", tr!("permissions.computer_clipboard"), Some(false))));
        }
        let granted = GrantStatus::of(&clipboard_only, Some(&Ok(report(true, Some(true), Some(false)))));
        assert!(!granted.partial && granted.notes.is_empty());
    }

    /// With only full-screen control on, the helper needs Screen Recording
    /// and Accessibility, so their absence is something to request.
    #[test]
    fn full_screen_control_alone_needs_screen_and_accessibility() {
        let all = ["snapshot", "record", "buttons", "press"];
        let status = GrantStatus::of(&policy(&all, &["screen"]), Some(&Ok(report(false, None, None))));
        assert!(status.partial);
    }

    /// No report yet: the same rows the report will fill, each "Checking…".
    #[test]
    fn no_report_yet_shows_every_row_as_checking() {
        let status = GrantStatus::of(&policy(&[], &["screen", "clipboard"]), None);
        let keys: Vec<_> = status.rows.iter().map(|(key, _, granted)| (*key, *granted)).collect();
        assert_eq!(
            keys,
            [("screen", None), ("accessibility", None), ("input-monitoring", None), ("clipboard", None)]
        );
        assert!(!status.partial && status.notes.is_empty());
        let status = GrantStatus::of(&policy(&[], &[]), None);
        assert_eq!(status.rows.len(), 2);
        assert!(GrantStatus::of(&policy(&[], &[]), Some(&Err("old helper".into()))).rows.is_empty());
    }

    /// The Full-screen switch turned on while a check was in flight (or with
    /// no status yet) asks once that check lands. The end-to-end path runs
    /// the helper and writes the real policy, which tests never do (the
    /// switch is recorded instead), so the state machine is covered here.
    #[test]
    fn turning_full_screen_on_mid_check_asks_when_the_check_lands() {
        let ok = || {
            Ok(DevicePermissions {
                screen: true,
                accessibility: true,
                input_monitoring: Some(false),
                clipboard: None,
                post_events: None,
                clipboard_asks: None,
            })
        };
        let mut grants = ComputerGrants {
            pending: true,
            ..Default::default()
        };
        assert!(!grants.ask_now_or_later(), "busy: remembered");
        grants.finish(grants.generation, ok());
        assert!(grants.take_deferred_ask(), "asked once the check lands");
        assert!(!grants.take_deferred_ask(), "and only once");

        // With a usable status in hand it goes out at once.
        assert!(grants.ask_now_or_later());
        assert!(!grants.take_deferred_ask());

        // A failed check (an incompatible helper) is never asked.
        let mut grants = ComputerGrants::default();
        assert!(!grants.ask_now_or_later(), "no status yet: remembered");
        grants.pending = true;
        grants.finish(grants.generation, Err("unsupported command".into()));
        assert!(!grants.take_deferred_ask());

        // Turning computer use off forgets it.
        let mut grants = ComputerGrants {
            pending: true,
            ..Default::default()
        };
        grants.ask_now_or_later();
        grants.invalidate();
        grants.pending = true;
        grants.finish(grants.generation, ok());
        assert!(!grants.take_deferred_ask());
    }
}
