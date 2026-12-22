//! Settings → Permissions → Active grants: every chat's live computer-use
//! grants (apps, full-screen control, the clipboard), each with Revoke.
//!
//! **Source.** Each chat's host answers [`ComputerUseHost::snapshot`] from
//! memory (one short lock, no helper I/O). The heartbeat re-reads them only
//! while this page shows and repaints only when they changed
//! ([`OrbitApp::tick_active_grants`]); painting reads the cached rows, never
//! a host.
//!
//! **Addressing.** A row names its chat's host by the host's socket path,
//! which is unique per host and outlives a park or a switch: a Revoke reaches
//! the chat that painted the row, wherever it now lives (on screen, parked,
//! or parked before its file existed), and a row whose chat has closed
//! matches no host and does nothing.
//!
//! **Actions** never ask, as the dock's Stop does not: Revoke ends one app
//! (the model's `app_release` path), Stop ends full-screen control, Revoke on
//! the clipboard row ends the clipboard, and Stop all is the sidebar row
//! menu's Stop for that chat.

use super::computer_use_ui::{computer_label, granted_names, level_line, stop_parked_computer};
use super::permissions_ui::note_row;
use super::*;
use crate::computer_dock::ComputerDock;
use crate::computer_use::host::{ComputerUseHost, GrantSnapshot};
use crate::computer_use::screen::FullControlState;
use crate::computer_use::AppIdentity;
use crate::theme::tokens::{ButtonSize, DynamicSpacing, TextSize};
use crate::ui::text::EllipsizedLine;
use crate::ui::button::{Button, ButtonVariant};
use crate::ui::style::text::section_label;

/// One chat's grants as the section lists them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ActiveGrantRow {
    /// The chat's session file; `None` while it has none (the on-screen chat
    /// before its first save, or a chat parked before it had one).
    pub session: Option<PathBuf>,
    /// The chat's host, by its socket path: what the row's buttons address.
    pub host: PathBuf,
    /// The chat's title.
    pub chat: String,
    pub snapshot: GrantSnapshot,
}

impl ActiveGrantRow {
    fn of(session: Option<PathBuf>, host: &ComputerUseHost, chat: String) -> Self {
        Self {
            session,
            host: host.socket_path().to_path_buf(),
            chat,
            snapshot: host.snapshot(),
        }
    }

    /// Whether the chat holds any grant (an open card alone counts: the
    /// section says it waits).
    fn is_empty(&self) -> bool {
        let s = &self.snapshot;
        s.apps.is_empty() && s.full_control.is_none() && !s.clipboard && !s.waiting
    }

    /// Whether Stop all has anything to end.
    fn holds_grants(&self) -> bool {
        let s = &self.snapshot;
        !s.apps.is_empty() || s.full_control.is_some() || s.clipboard
    }
}

impl OrbitApp {
    /// Every chat's grants: the on-screen chat first, then parked chats by
    /// title, then chats parked before they had a file. Chats holding
    /// nothing (and with no open card) are left out. Takes each host's lock
    /// briefly: call it on the heartbeat or an action, never per frame.
    pub(crate) fn active_grants(&self) -> Vec<ActiveGrantRow> {
        // One pass over the session list, not one per chat.
        let titles: HashMap<&Path, &str> = self
            .sessions
            .iter()
            .map(|session| (session.path.as_path(), session.title.as_str()))
            .collect();
        let listed = |path: &Path| titles.get(path).copied();
        let mut rows = Vec::new();
        if let Some(host) = &self.computer {
            let chat = computer_label(self.current_session_path.as_deref().and_then(listed), || {
                super::format::session_display_title(
                    self.session_name.as_deref(),
                    self.current_title.as_deref(),
                )
            });
            rows.push(ActiveGrantRow::of(self.current_session_path.clone(), host, chat));
        }
        let mut parked: Vec<ActiveGrantRow> = self
            .lives
            .iter()
            .filter_map(|(path, parked)| {
                let host = parked.computer.as_ref()?;
                let chat = computer_label(listed(path), || {
                    super::format::session_display_title(None, None)
                });
                Some(ActiveGrantRow::of(Some(path.clone()), host, chat))
            })
            .collect();
        // `lives` is a map: order by title, then path, so the list holds still.
        parked.sort_by_cached_key(|row| (row.chat.to_lowercase(), row.session.clone()));
        rows.extend(parked);
        rows.extend(self.pending_parks.iter().filter_map(|parked| {
            let host = parked.computer.as_ref()?;
            Some(ActiveGrantRow::of(None, host, tr!("computer_use.background_chat")))
        }));
        rows.retain(|row| !row.is_empty());
        rows
    }

    /// Re-read every chat's grants into the painted cache. True when they
    /// changed.
    pub(super) fn refresh_active_grants(&mut self) -> bool {
        let rows = self.active_grants();
        if rows == self.computer_active_grants {
            return false;
        }
        self.computer_active_grants = rows;
        true
    }

    /// Heartbeat: while Settings → Permissions is the visible page, re-read
    /// the grants; true (repaint) only when they changed.
    pub(super) fn tick_active_grants(&mut self) -> bool {
        if !self.settings_open
            || self.settings_section != SettingsSection::Permissions
            || !self.active_grants_shown()
        {
            return false;
        }
        // No host anywhere: nothing to read (the common case, every beat).
        let any_host = self.computer.is_some()
            || self
                .lives
                .values()
                .chain(self.pending_parks.iter())
                .any(|parked| parked.computer.is_some());
        if !any_host {
            if self.computer_active_grants.is_empty() {
                return false;
            }
            self.computer_active_grants.clear();
            return true;
        }
        self.refresh_active_grants()
    }

    /// Whether the page carries Active grants: the helper is installed and
    /// the policy is on. Not tied to the on-screen chat, which may be remote
    /// while local parked chats hold grants.
    pub(super) fn active_grants_shown(&self) -> bool {
        self.extensions.has_computer_use()
            && matches!(&self.computer_permissions, Some(Ok(policy)) if policy.enabled())
    }

    /// The chat whose host listens on `key`, with its dock state, wherever
    /// it lives now. `None` once the chat has closed.
    fn computer_host_by_key(&mut self, key: &Path) -> Option<(&ComputerUseHost, &mut ComputerDock)> {
        if self.on_screen_host_is(key) {
            return self.computer.as_ref().map(|host| (host, &mut self.computer_dock));
        }
        let parked = self.parked_by_key(key)?;
        Some((parked.computer.as_ref()?, &mut parked.computer_dock))
    }

    fn on_screen_host_is(&self, key: &Path) -> bool {
        self.computer
            .as_ref()
            .is_some_and(|host| host.socket_path() == key)
    }

    /// The parked chat (with or without a file yet) whose host is on `key`.
    fn parked_by_key(&mut self, key: &Path) -> Option<&mut ParkedSession> {
        self.lives
            .values_mut()
            .chain(self.pending_parks.iter_mut())
            .find(|parked| {
                parked
                    .computer
                    .as_ref()
                    .is_some_and(|host| host.socket_path() == key)
            })
    }

    /// Revoke one app of the chat on `key`. A closed chat: nothing.
    pub(crate) fn revoke_computer_app(&mut self, key: &Path, bundle: &str, cx: &mut Context<Self>) {
        if let Some((host, dock)) = self.computer_host_by_key(key) {
            if host.revoke_app(bundle) {
                dock.set_apps(granted_names(host));
            }
        }
        self.after_grant_action(cx);
    }

    /// End full-screen control in the chat on `key`. A closed chat: nothing.
    pub(crate) fn stop_computer_full_control(&mut self, key: &Path, cx: &mut Context<Self>) {
        if let Some((host, dock)) = self.computer_host_by_key(key) {
            host.stop_full_control();
            dock.set_full_control(host.full_control());
        }
        self.after_grant_action(cx);
    }

    /// End the clipboard grant of the chat on `key`. A closed chat: nothing.
    pub(crate) fn revoke_computer_clipboard(&mut self, key: &Path, cx: &mut Context<Self>) {
        if let Some((host, _)) = self.computer_host_by_key(key) {
            host.revoke_clipboard();
        }
        self.after_grant_action(cx);
    }

    /// Stop all: every grant of the chat on `key` ends, as the sidebar row
    /// menu's Stop does. A closed chat: nothing.
    pub(crate) fn stop_computer_chat(&mut self, key: &Path, cx: &mut Context<Self>) {
        if self.on_screen_host_is(key) {
            self.stop_computer_use(cx);
        } else if let Some(parked) = self.parked_by_key(key) {
            stop_parked_computer(parked);
        }
        self.after_grant_action(cx);
    }

    fn after_grant_action(&mut self, cx: &mut Context<Self>) {
        self.refresh_active_grants();
        cx.notify();
    }

    // ── paint ───────────────────────────────────────────────────────

    /// The section: one board per chat under its title (with Stop all), or
    /// one line saying no chat holds anything.
    pub(super) fn active_grants_section(&self, theme: Theme, this: Entity<OrbitApp>) -> AnyElement {
        let mut section = div()
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base08.px(&theme))
            .child(
                div()
                    .px(DynamicSpacing::Base04.px(&theme))
                    .child(section_label(tr!("permissions.active_grants"), &theme)),
            );
        if self.computer_active_grants.is_empty() {
            let empty = div()
                .debug_selector(|| "computer-active-grants-empty".to_owned())
                .child(note_row(
                    &tr!("permissions.active_grants_empty"),
                    theme.text_muted,
                    theme,
                ))
                .into_any_element();
            return section
                .child(self.settings_group(theme, vec![empty]))
                .into_any_element();
        }
        for (ix, grant) in self.computer_active_grants.iter().enumerate() {
            section = section.child(self.grant_chat(ix, grant, theme, this.clone()));
        }
        section.into_any_element()
    }

    fn grant_chat(
        &self,
        ix: usize,
        grant: &ActiveGrantRow,
        theme: Theme,
        this: Entity<OrbitApp>,
    ) -> AnyElement {
        let key = grant.host.clone();
        let mut header = div()
            .w_full()
            .px(DynamicSpacing::Base04.px(&theme))
            .flex()
            .items_center()
            .justify_between()
            .gap(DynamicSpacing::Base16.px(&theme))
            .child(
                // The chat's own title, in its own case: a plain secondary
                // line under the section's label, never a second label.
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_size(TextSize::Small.px(&theme))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_secondary)
                    .child(EllipsizedLine::new(grant.chat.clone())),
            );
        if grant.holds_grants() {
            let (view, key) = (this.clone(), key.clone());
            let id = format!("active-grant-{ix}-stop-all");
            header = header.child(
                Button::new(id.clone(), ButtonVariant::Ghost)
                    .size(ButtonSize::Compact)
                    .label(tr!("permissions.stop_all"))
                    .on_click(&theme, move |_, _, cx| {
                        view.update(cx, |app, cx| app.stop_computer_chat(&key, cx));
                    })
                    .debug_selector(move || id),
            );
        }
        let mut rows = Vec::new();
        for app in &grant.snapshot.apps {
            let (view, key, bundle) = (this.clone(), key.clone(), app.bundle.clone());
            let id = format!("active-grant-{ix}-revoke-{}", app.bundle);
            let revoke = action_button(id, tr!("permissions.revoke"), theme, move |cx| {
                view.update(cx, |app, cx| app.revoke_computer_app(&key, &bundle, cx));
            });
            let not_running = app_detail(app);
            rows.push(tagged(
                format!("active-grant-{ix}-app-{}", app.bundle),
                self.setting_row(
                    theme,
                    &app.name,
                    Some(&level_line(app.level)),
                    not_running.as_deref(),
                    Some(revoke),
                ),
            ));
        }
        if let Some(state) = grant.snapshot.full_control {
            let (view, key) = (this.clone(), key.clone());
            let stop = action_button(
                format!("active-grant-{ix}-stop"),
                tr!("permissions.stop"),
                theme,
                move |cx| {
                    view.update(cx, |app, cx| app.stop_computer_full_control(&key, cx));
                },
            );
            let paused = full_control_detail(state);
            rows.push(tagged(
                format!("active-grant-{ix}-full-control"),
                self.setting_row(
                    theme,
                    &tr!("permissions.grant_full_control"),
                    None,
                    paused.as_deref(),
                    Some(stop),
                ),
            ));
        }
        if grant.snapshot.clipboard {
            let (view, key) = (this.clone(), key.clone());
            let revoke = action_button(
                format!("active-grant-{ix}-revoke-clipboard"),
                tr!("permissions.revoke"),
                theme,
                move |cx| {
                    view.update(cx, |app, cx| app.revoke_computer_clipboard(&key, cx));
                },
            );
            rows.push(tagged(
                format!("active-grant-{ix}-clipboard"),
                self.setting_row(theme, &tr!("permissions.grant_clipboard"), None, None, Some(revoke)),
            ));
        }
        if grant.snapshot.waiting {
            rows.push(tagged(
                format!("active-grant-{ix}-waiting"),
                self.setting_row(theme, &tr!("permissions.grant_waiting"), None, None, None),
            ));
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(DynamicSpacing::Base04.px(&theme))
            .child(header)
            .child(self.settings_group(theme, rows))
            .into_any_element()
    }
}

/// An app row's detail: "Not running" while the granted app has no process.
fn app_detail(app: &AppIdentity) -> Option<String> {
    app.pid.is_none().then(|| tr!("permissions.grant_not_running"))
}

/// The full-control row's detail: "Paused" while the person has paused it.
fn full_control_detail(state: FullControlState) -> Option<String> {
    state.paused.then(|| tr!("permissions.grant_paused"))
}

/// A row's trailing action: the settings page's Secondary button.
fn action_button(
    id: String,
    label: String,
    theme: Theme,
    act: impl Fn(&mut App) + 'static,
) -> AnyElement {
    let selector = id.clone();
    Button::new(id, ButtonVariant::Secondary)
        .size(ButtonSize::Large)
        .label(label)
        .on_click(&theme, move |_, _, cx| act(cx))
        .debug_selector(move || selector)
        .into_any_element()
}

/// `row`, findable by `selector` in tests.
fn tagged(selector: String, row: AnyElement) -> AnyElement {
    div().debug_selector(move || selector).child(row).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::computer_badge_ui::tests::{
        fake_pi, grant_clipboard, grant_full_control, host, new_app, settings_change, take_host,
        until,
    };
    use crate::app::computer_use_ui::tests::grant_app;
    use crate::app::permissions_ui::ComputerChange;
    use crate::bundled_extensions::BundledExtensions;
    use crate::computer_use::host::tests::Client;
    use serde_json::json;

    const TEXTEDIT: &str = "com.apple.TextEdit";

    /// `debug_bounds` takes `&'static str`.
    fn name(text: String) -> &'static str {
        Box::leak(text.into_boxed_str())
    }

    struct Probe(Entity<OrbitApp>);
    impl Render for Probe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.0
                .read(cx)
                .active_grants_section(*theme::get(cx), self.0.clone())
        }
    }

    /// Paints the section in a fresh window; returns it for `debug_bounds`.
    fn paint<'a>(
        cx: &'a mut gpui::TestAppContext,
        app: &Entity<OrbitApp>,
    ) -> &'a mut gpui::VisualTestContext {
        let vcx = cx.add_empty_window();
        vcx.draw(point(px(0.), px(0.)), gpui::size(px(620.), px(1200.)), |_, cx| {
            cx.new(|_| Probe(app.clone())).into_element()
        });
        vcx
    }

    /// An app on Settings → Permissions, the helper installed and the
    /// policy on, with the on-screen chat's host.
    fn on_screen(
        cx: &mut gpui::TestAppContext,
    ) -> (Entity<OrbitApp>, Client, tempfile::TempDir) {
        let app = new_app(cx);
        let (fx, c) = host("");
        let (dir, host) = take_host(fx);
        cx.update(|cx| {
            app.update(cx, |app, _| {
                app.settings_open = true;
                app.settings_section = SettingsSection::Permissions;
                app.extensions = BundledExtensions::with_computer_use_helper();
                app.computer_permissions = Some(Ok(serde_json::from_value(
                    json!({"version": 2, "enabled": true, "blocked": []}),
                )
                .unwrap()));
                app.current_session_path = Some(dir.path().join("live.jsonl"));
                app.computer = Some(host);
            })
        });
        (app, c, dir)
    }

    /// Parks the on-screen chat (pending when it has no file) and puts a new
    /// local chat on screen.
    fn park_and_replace(
        cx: &mut gpui::TestAppContext,
        app: &Entity<OrbitApp>,
        parked_dir: &tempfile::TempDir,
    ) -> (Client, tempfile::TempDir) {
        park(cx, app, parked_dir);
        let (fx, c) = host("");
        let (dir, host) = take_host(fx);
        let pi = fake_pi(dir.path());
        cx.update(|cx| {
            app.update(cx, |app, _| {
                app.adopt_client(pi);
                app.current_session_path = Some(dir.path().join("live.jsonl"));
                app.computer = Some(host);
            })
        });
        (c, dir)
    }

    fn park(cx: &mut gpui::TestAppContext, app: &Entity<OrbitApp>, dir: &tempfile::TempDir) {
        let pi = fake_pi(dir.path());
        cx.update(|cx| {
            app.update(cx, |app, _| {
                app.adopt_client(pi);
                app.busy = true;
                app.execution.start();
                app.park_active_session();
            })
        });
    }

    fn tick(cx: &mut gpui::TestAppContext, app: &Entity<OrbitApp>) {
        cx.update(|cx| app.update(cx, |app, cx| app.tick_computer_use(cx)));
    }

    fn rows(cx: &mut gpui::TestAppContext, app: &Entity<OrbitApp>) -> Vec<ActiveGrantRow> {
        cx.update(|cx| app.read(cx).computer_active_grants.clone())
    }

    fn key(cx: &mut gpui::TestAppContext, app: &Entity<OrbitApp>, ix: usize) -> PathBuf {
        rows(cx, app)[ix].host.clone()
    }

    #[gpui::test]
    fn active_grants_follow_the_hosts(cx: &mut gpui::TestAppContext) {
        let (app, mut c, _dir) = on_screen(cx);
        grant_app(cx, &app, &mut c, "a", "TextEdit");
        tick(cx, &app);
        let listed = rows(cx, &app);
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(listed[0].snapshot.apps[0].bundle, TEXTEDIT);
        let vcx = paint(cx, &app);
        assert!(vcx.debug_bounds(name(format!("active-grant-0-app-{TEXTEDIT}"))).is_some());
        assert!(vcx.debug_bounds(name(format!("active-grant-0-revoke-{TEXTEDIT}"))).is_some());
        assert!(vcx.debug_bounds("computer-active-grants-empty").is_none());
        // Nothing changed: the heartbeat does not ask for a repaint.
        cx.update(|cx| {
            app.update(cx, |app, _| assert!(!app.tick_active_grants(), "unchanged"))
        });

        cx.update(|cx| {
            let revoked = app.read(cx).computer.as_ref().unwrap().revoke_app(TEXTEDIT);
            assert!(revoked);
        });
        tick(cx, &app);
        assert!(rows(cx, &app).is_empty(), "one tick drops the row");
        let vcx = paint(cx, &app);
        assert!(vcx.debug_bounds(name(format!("active-grant-0-app-{TEXTEDIT}"))).is_none());
        assert!(vcx.debug_bounds("computer-active-grants-empty").is_some());

        // Another Settings page, or Settings closed: the heartbeat reads no host.
        for (open, section) in [
            (true, SettingsSection::General),
            (false, SettingsSection::Permissions),
        ] {
            cx.update(|cx| {
                app.update(cx, |app, _| {
                    app.settings_open = open;
                    app.settings_section = section;
                })
            });
            let id = format!("{open}");
            grant_app(cx, &app, &mut c, &id, "TextEdit");
            tick(cx, &app);
            assert!(rows(cx, &app).is_empty(), "not refreshed while hidden");
            cx.update(|cx| {
                assert!(app.read(cx).computer.as_ref().unwrap().revoke_app(TEXTEDIT));
            });
        }
    }

    #[gpui::test]
    fn active_grants_wait_for_the_installed_feature_to_be_on(cx: &mut gpui::TestAppContext) {
        let (app, mut c, _dir) = on_screen(cx);
        cx.update(|cx| {
            app.update(cx, |app, _| {
                app.computer_permissions = Some(Ok(serde_json::from_value(
                    json!({"version": 2, "enabled": false, "blocked": []}),
                )
                .unwrap()));
            })
        });
        // The heartbeat runs while the grant goes through.
        grant_app(cx, &app, &mut c, "a", "TextEdit");
        tick(cx, &app);
        assert!(rows(cx, &app).is_empty(), "policy off: no host is read");
        cx.update(|cx| {
            app.update(cx, |app, _| {
                app.computer_permissions = Some(Ok(serde_json::from_value(
                    json!({"version": 2, "enabled": true, "blocked": []}),
                )
                .unwrap()));
                app.extensions = BundledExtensions::default();
            })
        });
        tick(cx, &app);
        assert!(rows(cx, &app).is_empty(), "no helper: no host is read");
        cx.update(|cx| {
            app.update(cx, |app, _| app.extensions = BundledExtensions::with_computer_use_helper())
        });
        tick(cx, &app);
        assert_eq!(rows(cx, &app).len(), 1, "installed and on: listed");
    }

    #[gpui::test]
    fn a_remote_chat_on_screen_still_lists_local_parked_grants(cx: &mut gpui::TestAppContext) {
        let (app, mut c, dir) = on_screen(cx);
        grant_app(cx, &app, &mut c, "a", "TextEdit");
        park(cx, &app, &dir);
        cx.update(|cx| {
            app.update(cx, |app, _| {
                app.computer = None;
                app.current_session_path = None;
                app.remote = Some(
                    serde_json::from_value(json!({"name": "box", "ssh": "box", "dir": "/srv"}))
                        .unwrap(),
                );
            })
        });
        tick(cx, &app);
        assert_eq!(rows(cx, &app).len(), 1, "the parked chat's grants");
        let vcx = cx.add_empty_window();
        vcx.draw(point(px(0.), px(0.)), gpui::size(px(960.), px(2400.)), |_, _| app.clone().into_element());
        assert!(
            vcx.debug_bounds(name(format!("active-grant-0-app-{TEXTEDIT}"))).is_some(),
            "the section shows beside a remote chat"
        );
    }

    #[gpui::test]
    fn revoke_from_settings_reaches_a_parked_chat_only(cx: &mut gpui::TestAppContext) {
        let (app, mut parked_c, parked_dir) = on_screen(cx);
        let parked_path = parked_dir.path().join("live.jsonl");
        grant_app(cx, &app, &mut parked_c, "p", "TextEdit");
        let (mut c, _dir) = park_and_replace(cx, &app, &parked_dir);
        grant_app(cx, &app, &mut c, "n", "Notes");
        tick(cx, &app);
        let listed = rows(cx, &app);
        assert_eq!(listed.len(), 2, "{listed:?}");
        assert_eq!(listed[0].snapshot.apps[0].bundle, "com.apple.Notes", "on screen first");
        assert_eq!(listed[1].session.as_deref(), Some(parked_path.as_path()));
        let toasts = cx.update(|cx| app.read(cx).toasts.len());

        // Click the parked chat's Revoke.
        let (_, vcx) = cx.add_window_view(|_, _| Probe(app.clone()));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("active-grant-0-app-com.apple.Notes").is_some());
        let revoke = vcx
            .debug_bounds(name(format!("active-grant-1-revoke-{TEXTEDIT}")))
            .expect("the parked chat's Revoke");
        vcx.simulate_click(revoke.center(), gpui::Modifiers::none());

        cx.update(|cx| {
            let app = app.read(cx);
            let parked = app.lives.get(&parked_path).expect("still parked");
            assert!(parked.computer.as_ref().unwrap().granted().is_empty());
            assert_eq!(parked.computer_dock.controlling(), None);
            let live = app.computer.as_ref().unwrap().granted();
            assert_eq!(live.len(), 1, "the on-screen grant stays");
            assert_eq!(live[0].bundle, "com.apple.Notes");
            assert_eq!(app.computer_active_grants.len(), 1);
        });
        // The parked host's `Revoked` event drains here: still no toast.
        tick(cx, &app);
        assert_eq!(cx.update(|cx| app.read(cx).toasts.len()), toasts, "no toast");
        let typed = parked_c.call("t", "app_type", json!({"app": "TextEdit", "text": "x", "window": 7}));
        assert_eq!(typed["error"], "not_granted", "{typed}");
    }

    #[gpui::test]
    fn a_revoke_for_a_closed_chat_does_nothing(cx: &mut gpui::TestAppContext) {
        let (app, mut gone_c, gone_dir) = on_screen(cx);
        let gone_path = gone_dir.path().join("live.jsonl");
        grant_app(cx, &app, &mut gone_c, "g", "TextEdit");
        let (mut c, _dir) = park_and_replace(cx, &app, &gone_dir);
        grant_app(cx, &app, &mut c, "a", "Calculator");
        grant_full_control(cx, &app, &mut c);
        tick(cx, &app);
        assert_eq!(rows(cx, &app).len(), 2);
        let gone_key = key(cx, &app, 1);

        // The parked chat closes while Settings shows its rows.
        cx.update(|cx| app.update(cx, |app, _| drop(app.lives.remove(&gone_path))));
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                app.revoke_computer_app(&gone_key, "com.apple.calculator", cx);
                app.stop_computer_full_control(&gone_key, cx);
                app.revoke_computer_clipboard(&gone_key, cx);
                app.stop_computer_chat(&gone_key, cx);
            })
        });
        cx.update(|cx| {
            let app = app.read(cx);
            let host = app.computer.as_ref().unwrap();
            assert_eq!(host.granted().len(), 1, "the other chat keeps its app");
            assert!(host.full_control().is_some(), "and its full control");
            assert_eq!(app.computer_active_grants.len(), 1, "the closed chat's rows went");
            assert_ne!(app.computer_active_grants[0].host, gone_key);
        });
    }

    #[gpui::test]
    fn switching_app_control_off_clears_active_grants(cx: &mut gpui::TestAppContext) {
        let (app, mut parked_c, parked_dir) = on_screen(cx);
        grant_app(cx, &app, &mut parked_c, "p", "TextEdit");
        let (mut c, _dir) = park_and_replace(cx, &app, &parked_dir);
        grant_app(cx, &app, &mut c, "a", "Calculator");
        tick(cx, &app);
        assert_eq!(rows(cx, &app).len(), 2);

        settings_change(cx, &app, ComputerChange::Autonomous("app", false));
        tick(cx, &app);
        assert!(rows(cx, &app).is_empty(), "every chat's app grants ended");
        let vcx = paint(cx, &app);
        assert!(vcx.debug_bounds("computer-active-grants-empty").is_some());
    }

    #[gpui::test]
    fn the_empty_state_shows_when_nothing_is_granted(cx: &mut gpui::TestAppContext) {
        let (app, _c, _dir) = on_screen(cx);
        tick(cx, &app);
        assert!(rows(cx, &app).is_empty(), "a host with no grant is left out");
        let vcx = paint(cx, &app);
        assert!(vcx.debug_bounds("computer-active-grants-empty").is_some());
        assert!(vcx.debug_bounds("active-grant-0-stop-all").is_none());
    }

    #[gpui::test]
    fn stop_all_ends_every_grant_of_one_chat(cx: &mut gpui::TestAppContext) {
        let (app, mut parked_c, parked_dir) = on_screen(cx);
        let parked_path = parked_dir.path().join("live.jsonl");
        grant_app(cx, &app, &mut parked_c, "p", "TextEdit");
        grant_full_control(cx, &app, &mut parked_c);
        let (mut c, _dir) = park_and_replace(cx, &app, &parked_dir);
        grant_app(cx, &app, &mut c, "a", "Calculator");
        tick(cx, &app);
        let listed = rows(cx, &app);
        let parked = listed
            .iter()
            .position(|row| row.session.as_deref() == Some(parked_path.as_path()))
            .expect("the parked chat's row");
        assert!(listed[parked].snapshot.full_control.is_some());
        let vcx = paint(cx, &app);
        assert!(vcx.debug_bounds(name(format!("active-grant-{parked}-full-control"))).is_some());
        assert!(vcx.debug_bounds(name(format!("active-grant-{parked}-stop-all"))).is_some());

        let key = listed[parked].host.clone();
        cx.update(|cx| app.update(cx, |app, cx| app.stop_computer_chat(&key, cx)));
        cx.update(|cx| {
            let app = app.read(cx);
            let parked = app.lives.get(&parked_path).expect("still parked");
            let host = parked.computer.as_ref().unwrap();
            assert!(host.granted().is_empty() && host.full_control().is_none());
            assert!(!parked.computer_dock.granted());
            assert_eq!(app.computer.as_ref().unwrap().granted().len(), 1, "the other chat keeps its app");
            assert_eq!(app.computer_active_grants.len(), 1);
            assert_ne!(app.computer_active_grants[0].host, key);
        });
    }

    #[gpui::test]
    fn stop_all_on_the_on_screen_chat(cx: &mut gpui::TestAppContext) {
        let (app, mut c, _dir) = on_screen(cx);
        grant_app(cx, &app, &mut c, "a", "TextEdit");
        grant_full_control(cx, &app, &mut c);
        tick(cx, &app);
        let key = key(cx, &app, 0);
        cx.update(|cx| app.update(cx, |app, cx| app.stop_computer_chat(&key, cx)));
        cx.update(|cx| {
            let app = app.read(cx);
            let host = app.computer.as_ref().unwrap();
            assert!(host.granted().is_empty() && host.full_control().is_none());
            assert!(!app.computer_dock.granted());
            assert!(app.computer_dock.stopped(), "the dock says it stopped, as its own Stop does");
            assert!(app.computer_active_grants.is_empty());
        });
    }

    #[gpui::test]
    fn stopping_full_control_from_settings_keeps_app_grants(cx: &mut gpui::TestAppContext) {
        let (app, mut c, _dir) = on_screen(cx);
        grant_app(cx, &app, &mut c, "a", "TextEdit");
        grant_full_control(cx, &app, &mut c);
        tick(cx, &app);
        let vcx = paint(cx, &app);
        assert!(vcx.debug_bounds("active-grant-0-stop").is_some());
        let key = key(cx, &app, 0);
        cx.update(|cx| app.update(cx, |app, cx| app.stop_computer_full_control(&key, cx)));
        cx.update(|cx| {
            let app = app.read(cx);
            let host = app.computer.as_ref().unwrap();
            assert!(host.full_control().is_none());
            assert_eq!(host.granted().len(), 1, "TextEdit stays");
            assert_eq!(app.computer_dock.full_control(), None);
            let row = &app.computer_active_grants[0];
            assert!(row.snapshot.full_control.is_none());
            assert_eq!(row.snapshot.apps.len(), 1);
        });
        let vcx = paint(cx, &app);
        assert!(vcx.debug_bounds("active-grant-0-full-control").is_none());
    }

    #[gpui::test]
    fn revoking_the_clipboard_from_settings(cx: &mut gpui::TestAppContext) {
        let (app, mut c, _dir) = on_screen(cx);
        grant_app(cx, &app, &mut c, "a", "TextEdit");
        grant_clipboard(cx, &app, &mut c);
        tick(cx, &app);
        assert!(rows(cx, &app)[0].snapshot.clipboard);
        let vcx = paint(cx, &app);
        assert!(vcx.debug_bounds("active-grant-0-clipboard").is_some());
        assert!(vcx.debug_bounds("active-grant-0-revoke-clipboard").is_some());
        let key = key(cx, &app, 0);
        cx.update(|cx| app.update(cx, |app, cx| app.revoke_computer_clipboard(&key, cx)));
        let row = rows(cx, &app);
        assert!(!row[0].snapshot.clipboard);
        assert_eq!(row[0].snapshot.apps.len(), 1, "the app grant stays");
    }

    #[gpui::test]
    fn an_open_card_shows_as_waiting(cx: &mut gpui::TestAppContext) {
        let (app, mut c, _dir) = on_screen(cx);
        c.send(json!({"id": "n", "tool": "request_access", "params": {"apps": ["Notes"]}}));
        until(cx, &app, "the card", |app, _| app.computer_access.is_some());
        tick(cx, &app);
        let listed = rows(cx, &app);
        assert_eq!(listed.len(), 1, "a card alone lists the chat");
        assert!(listed[0].snapshot.waiting && listed[0].snapshot.apps.is_empty());
        let vcx = paint(cx, &app);
        assert!(vcx.debug_bounds("active-grant-0-waiting").is_some());
        assert!(vcx.debug_bounds("active-grant-0-stop-all").is_none(), "nothing to stop");
    }

    #[gpui::test]
    fn actions_reach_a_chat_parked_before_it_had_a_file(cx: &mut gpui::TestAppContext) {
        let (app, mut pending_c, pending_dir) = on_screen(cx);
        cx.update(|cx| app.update(cx, |app, _| app.current_session_path = None));
        grant_app(cx, &app, &mut pending_c, "p", "TextEdit");
        grant_app(cx, &app, &mut pending_c, "q", "Calculator");
        grant_full_control(cx, &app, &mut pending_c);
        let (mut c, _dir) = park_and_replace(cx, &app, &pending_dir);
        grant_app(cx, &app, &mut c, "a", "Notes");
        tick(cx, &app);
        let listed = rows(cx, &app);
        assert_eq!(cx.update(|cx| app.read(cx).pending_parks.len()), 1);
        assert_eq!(listed.len(), 2, "{listed:?}");
        assert_eq!(listed[1].session, None);
        assert_eq!(listed[1].chat, tr!("computer_use.background_chat"));
        let key = listed[1].host.clone();

        cx.update(|cx| app.update(cx, |app, cx| app.revoke_computer_app(&key, TEXTEDIT, cx)));
        cx.update(|cx| {
            let pending = &app.read(cx).pending_parks[0];
            let granted = pending.computer.as_ref().unwrap().granted();
            assert_eq!(granted.len(), 1);
            assert_eq!(granted[0].bundle, "com.apple.calculator");
            let controlling = pending.computer_dock.controlling().unwrap_or_default();
            assert!(controlling.starts_with("Calculator") && !controlling.contains("TextEdit"), "{controlling}");
        });
        cx.update(|cx| app.update(cx, |app, cx| app.stop_computer_chat(&key, cx)));
        cx.update(|cx| {
            let app = app.read(cx);
            let pending = &app.pending_parks[0];
            let host = pending.computer.as_ref().unwrap();
            assert!(host.granted().is_empty() && host.full_control().is_none());
            assert!(!pending.computer_dock.granted());
            assert_eq!(pending.computer_dock.full_control(), None);
            assert_eq!(app.computer.as_ref().unwrap().granted().len(), 1, "on screen untouched");
            assert_eq!(app.computer_active_grants.len(), 1);
        });
    }

    #[gpui::test]
    fn not_running_and_paused_details(cx: &mut gpui::TestAppContext) {
        let (app, mut c, _dir) = on_screen(cx);
        grant_app(cx, &app, &mut c, "a", "TextEdit");
        grant_app(cx, &app, &mut c, "n", "Notes");
        grant_full_control(cx, &app, &mut c);
        c.call("s", "screenshot", json!({}));
        // `slowpause` reports a real mouse movement while it runs.
        let out = c.call("k", "key", json!({"keys": "slowpause"}));
        assert!(out.get("result").is_some(), "{out}");
        until(cx, &app, "paused", |app, _| {
            app.computer_active_grants
                .first()
                .and_then(|row| row.snapshot.full_control)
                .is_some_and(|state| state.paused)
        });
        let row = rows(cx, &app).remove(0);
        let details: Vec<_> = row.snapshot.apps.iter().map(app_detail).collect();
        assert_eq!(details, vec![None, Some(tr!("permissions.grant_not_running"))]);
        assert_eq!(
            row.snapshot.full_control.and_then(full_control_detail),
            Some(tr!("permissions.grant_paused"))
        );
        let running = FullControlState { paused: false, tap: true, display: 1 };
        assert_eq!(full_control_detail(running), None);
    }
}
