//! Remote sessions in the sidebar: one group per enabled remote host entry,
//! listing the sessions that ran in its folder on that server, newest first.
//! Opening one resumes it **on the host** — the remote start (connection
//! check, password prompt, guard, workflow extension) followed by
//! `switch_session` with the host's own path, the same reattach a remote
//! restart uses. pi reads the transcript there; nothing is copied here.
//!
//! The lists come from `remote_hosts::list_sessions` (one read-only ssh run per
//! server, shared by every entry on that server) and are fetched at launch,
//! after a remote turn settles, on ⌘R, and from a group's refresh button.
//! Launch and settle fetches never ask for a password; the refresh button may.

use super::remote_ui::TaskPlace;
use super::ssh_auth_ui::AuthThen;
use super::*;
use crate::motion::{follow_group, Follow};
use crate::motion::Hover;
use crate::remote_hosts::{self, ProbeFailure, RemoteHost};
use crate::remote_sessions::{self, RemoteSession};
use crate::theme::tokens::{list_item, ButtonSize, DynamicSpacing, IconSize, TextSize};
use crate::ui::button::IconButton;
use crate::ui::prelude::*;

/// What a server's list is doing, beside the sessions it last returned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum RemoteListStatus {
    #[default]
    Idle,
    Cached,
    Loading(u64),
    Synced(Duration),
    SignIn,
    Offline(String),
    Failed(String),
    Disconnected,
}

impl RemoteListStatus {
    pub(super) fn stale(&self) -> bool {
        !matches!(self, Self::Idle | Self::Synced(_))
    }
}

/// The remote row a context menu belongs to. Unlike a local session path this
/// is never handed to a filesystem or process API on this Mac.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteSessionMenu {
    pub(crate) host: RemoteHost,
    pub(crate) session: RemoteSession,
}

/// A remote session row: everything it paints and what opening it needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteSessionRow {
    pub(crate) host: RemoteHost,
    pub(crate) session: RemoteSession,
    pub(crate) account: String,
    pub(crate) active: bool,
    pub(crate) cached: bool,
    pub(crate) status: Option<SessionStatus>,
}

impl RemoteSessionRow {
    /// Presentation data for the shared session row; the paths still live on
    /// the host and must not be passed to local filesystem actions.
    pub(super) fn display_info(&self) -> SessionInfo {
        let session = &self.session;
        SessionInfo {
            path: PathBuf::from(&session.path),
            id: session.id.clone(),
            cwd: PathBuf::from(&session.cwd),
            title: crate::remote_session_meta::name_for(&self.account, &session.path)
                .unwrap_or_else(|| session.title.clone()),
            first_message: session.first_message.clone(),
            modified: session.modified,
        }
    }
}

impl OrbitApp {
    pub(super) fn restore_remote_sessions(&mut self, cx: &mut Context<Self>) {
        if cfg!(test) {
            return;
        }
        let path = workspace_store_dir().join("remote-sessions.json");
        let supervised = std::env::var("ORBIT_SUPERVISED_REMOTE").as_deref() == Ok("1");
        self.remote_recovery.unavailable = supervised;
        cx.spawn(async move |this, cx| {
            let (cached, runs) = cx
                .background_executor()
                .spawn(async move {
                    let runs = if supervised {
                        remote_recovery::load_runs(&path.with_file_name("remote-runs.json"))
                    } else {
                        Ok(Vec::new())
                    };
                    (remote_sessions::read_cache(&path), runs)
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.remote_recovery.unavailable = runs.is_err();
                if let Ok(runs) = runs {
                    app.remote_recovery.runs = runs;
                }
                app.reload_remote_hosts(cx);
                app.merge_remote_cache(cached, cx);
                app.scan_remote_accounts(false, cx);
            });
        })
        .detach();
    }

    pub(super) fn merge_remote_cache(
        &mut self,
        mut cached: remote_sessions::Lists,
        cx: &mut Context<Self>,
    ) {
        let before = cached.values().map(Vec::len).sum::<usize>();
        remote_sessions::restrict(&mut cached, &self.remote_hosts);
        let pruned = before != cached.values().map(Vec::len).sum::<usize>();
        for (account, rows) in cached {
            // Even a successful empty result supersedes the launch snapshot.
            if !matches!(
                self.remote_session_status.get(&account),
                Some(RemoteListStatus::Synced(_))
            ) {
                self.remote_session_status
                    .entry(account.clone())
                    .or_insert(RemoteListStatus::Cached);
                self.remote_session_lists.entry(account).or_insert(rows);
            }
        }
        if pruned {
            self.save_remote_cache(cx);
        }
        cx.notify();
    }

    pub(super) fn update_remote_session_hosts(
        &mut self,
        hosts: Vec<RemoteHost>,
        cx: &mut Context<Self>,
    ) {
        let had_hosts = !self.remote_hosts.is_empty();
        self.remote_hosts = hosts;
        self.prune_remote_runs(cx);
        let hosts = self.remote_hosts.clone();
        self.prune_remote_forwards(&hosts);
        self.remote_session_status.retain(|account, _| {
            self.remote_hosts
                .iter()
                .any(|h| h.enabled && h.account_key() == *account)
        });
        remote_sessions::restrict(&mut self.remote_session_lists, &self.remote_hosts);
        if had_hosts {
            self.save_remote_cache(cx);
        }
    }

    fn save_remote_cache(&mut self, cx: &mut Context<Self>) {
        let path = workspace_store_dir().join("remote-sessions.json");
        let lists = self.remote_session_lists.clone();
        // An older write must never finish after removal or a newer scan.
        let previous = self.remote_cache_save.take();
        self.remote_cache_save = Some(cx.background_executor().spawn(async move {
            if let Some(previous) = previous {
                previous.await;
            }
            remote_sessions::write_cache(&path, &lists);
        }));
    }

    /// A successful Test connection is a chance to recover a stale sidebar.
    pub(super) fn refresh_reconnected_host(&mut self, host: RemoteHost, cx: &mut Context<Self>) {
        if host.enabled
            && self.remote_hosts.contains(&host)
            && self
                .remote_session_status
                .get(&host.account_key())
                .is_none_or(RemoteListStatus::stale)
        {
            self.fetch_remote_sessions(host, 0, false, cx);
        }
    }

    pub(super) fn remote_session_disconnected(&mut self) {
        self.remote_refresh_on_ready = false;
        if let Some(host) = &self.remote {
            self.remote_session_status
                .insert(host.account_key(), RemoteListStatus::Disconnected);
        }
    }

    /// Fetch every enabled server's session list. `interactive` lets a
    /// server that wants a password ask for one; the quiet fetches (launch,
    /// ⌘R) only note that it needs a login.
    pub(super) fn refresh_remote_sessions(&mut self, interactive: bool, cx: &mut Context<Self>) {
        // Tests build the app without a network: never read this machine's
        // host list or reach its servers from one.
        if cfg!(test) {
            return;
        }
        self.reload_remote_hosts(cx);
        self.scan_remote_accounts(interactive, cx);
    }

    fn scan_remote_accounts(&mut self, interactive: bool, cx: &mut Context<Self>) {
        let mut seen = HashSet::new();
        let hosts: Vec<RemoteHost> = self
            .remote_hosts
            .iter()
            .filter(|host| host.enabled && seen.insert(host.account_key()))
            .cloned()
            .collect();
        for host in hosts {
            self.fetch_remote_sessions(host, 0, interactive, cx);
        }
    }

    /// Refetch the server the live remote session runs on: a settled turn may
    /// have made its session listable (pi lists a session once it has a
    /// message).
    pub(super) fn refresh_active_remote_sessions(&mut self, cx: &mut Context<Self>) {
        if let Some(host) = self.remote.clone() {
            self.fetch_remote_sessions(host, 0, false, cx);
        }
    }

    pub(super) fn fetch_remote_sessions(
        &mut self,
        host: RemoteHost,
        attempt: u8,
        interactive: bool,
        cx: &mut Context<Self>,
    ) {
        let key = host.account_key();
        if matches!(
            self.remote_session_status.get(&key),
            Some(RemoteListStatus::Loading(_))
        ) {
            return;
        }
        self.remote_list_request = self.remote_list_request.wrapping_add(1);
        let request = self.remote_list_request;
        self.remote_session_status
            .insert(key.clone(), RemoteListStatus::Loading(request));
        cx.notify();
        // Tests drive the same loading and completion paths without SSH.
        if cfg!(test) {
            return;
        }
        let secret = self.remote_secret(&host);
        cx.spawn(async move |this, cx| {
            let list_host = host.clone();
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    // Measure the SSH operation, including the host scan, not UI queue time.
                    let start = Instant::now();
                    remote_hosts::list_sessions(&list_host, secret.as_deref())
                        .map(|rows| (rows, start.elapsed()))
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                if app.remote_session_status.get(&key) == Some(&RemoteListStatus::Loading(request))
                {
                    app.finish_remote_sessions(host, attempt, interactive, outcome, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn finish_remote_sessions(
        &mut self,
        host: RemoteHost,
        attempt: u8,
        interactive: bool,
        outcome: Result<(Vec<RemoteSession>, Duration), ProbeFailure>,
        cx: &mut Context<Self>,
    ) {
        let key = host.account_key();
        let status = self.remote_session_status.entry(key.clone()).or_default();
        match outcome {
            Ok((sessions, elapsed)) => {
                *status = RemoteListStatus::Synced(elapsed);
                self.remote_session_lists.insert(key, sessions);
                remote_sessions::restrict(&mut self.remote_session_lists, &self.remote_hosts);
                self.save_remote_cache(cx);
            }
            Err(ProbeFailure::Transport(message)) => {
                *status = RemoteListStatus::Offline(message);
            }
            // The refresh button: password prompts, host keys and the rest
            // are explained the way every remote check explains them, and an
            // explanation lands on the group (see `remote_sessions_failed`).
            Err(failure) if interactive => {
                *status = RemoteListStatus::SignIn;
                let name = host.name.clone();
                self.finish_remote_probe(
                    host,
                    AuthThen::SessionList(name),
                    attempt,
                    Err(failure),
                    cx,
                );
            }
            // A quiet fetch never asks: a server that wants a password says
            // so on its group, and its refresh button asks.
            Err(ProbeFailure::NeedsPassword { .. } | ProbeFailure::WrongPassword) => {
                *status = RemoteListStatus::SignIn;
            }
            Err(failure) => {
                *status = RemoteListStatus::Failed(super::remote_providers_ui::failure_text(
                    failure, &host,
                ));
            }
        }
        cx.notify();
    }

    /// A group can temporarily belong to the live host after it is removed
    /// from Settings. Its refresh button and errors still use that account.
    fn remote_sidebar_host(&self, name: &str) -> Option<&RemoteHost> {
        self.remote_hosts
            .iter()
            .find(|host| host.name == name)
            .or_else(|| {
                self.remote
                    .as_ref()
                    .filter(|host| host.enabled && host.name == name)
            })
    }

    /// A refresh that could not list `name`'s server: say why on its group.
    pub(super) fn remote_sessions_failed(&mut self, name: &str, message: String) {
        let Some(account) = self.remote_sidebar_host(name).map(RemoteHost::account_key) else {
            return;
        };
        self.remote_session_status
            .insert(account, RemoteListStatus::Failed(message));
    }

    /// The refresh button on a server group.
    pub(super) fn refresh_remote_host_sessions(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Some(host) = self.remote_sidebar_host(name).cloned() {
            self.fetch_remote_sessions(host, 0, true, cx);
        }
    }

    pub(super) fn toggle_remote_session_group(&mut self, name: &str, cx: &mut Context<Self>) {
        if !self.remote_sessions_collapsed.remove(name) {
            self.remote_sessions_collapsed.insert(name.to_string());
        }
        cx.notify();
    }

    /// Enabled host entries and their sessions, newest first. Keep empty
    /// entries so the sidebar can show their list status and refresh action.
    pub(super) fn remote_sidebar_groups(&self) -> Vec<(RemoteHost, Vec<RemoteSession>)> {
        let mut seen = HashMap::<String, HashSet<&str>>::new();
        let mut groups: Vec<_> =
            remote_sessions::group(&self.remote_hosts, &self.remote_session_lists)
                .into_iter()
                .map(|(host, sessions)| {
                    let paths = seen.entry(host.account_key()).or_default();
                    let sessions = sessions
                        .into_iter()
                        .filter(|session| paths.insert(session.path.as_str()))
                        .cloned()
                        .collect::<Vec<_>>();
                    (host.clone(), sessions)
                })
                .collect();

        if let Some((live, active)) = self.remote_sidebar_active_session() {
            let account = live.account_key();
            let target = groups
                .iter()
                .enumerate()
                .filter(|(_, (host, _))| {
                    host.account_key() == account
                        && remote_sessions::belongs_to(&active.cwd, &host.dir)
                })
                .max_by_key(|(_, (host, _))| host.dir.trim_end_matches('/').len())
                .map(|(ix, _)| ix)
                .or_else(|| {
                    groups.iter().position(|(host, _)| {
                        host.name == live.name && host.account_key() == account
                    })
                });
            // A running host may have been removed from Settings. Give its
            // active row a group, but never shadow a saved entry's name or
            // resurrect its disabled history.
            let target = target.or_else(|| {
                if live.enabled && !self.remote_hosts.iter().any(|host| host.name == live.name) {
                    let ix = groups.len();
                    groups.push((live.clone(), Vec::new()));
                    Some(ix)
                } else {
                    None
                }
            });
            if let Some(target) = target {
                for (host, sessions) in &mut groups {
                    if host.account_key() == account {
                        sessions.retain(|session| session.path != active.path);
                    }
                }
                groups[target].1.push(active);
            }
        }

        let filter = self.sidebar_archived_filter;
        for (host, sessions) in &mut groups {
            let account = host.account_key();
            sessions.retain(|session| match filter {
                SidebarArchivedFilter::Show => true,
                SidebarArchivedFilter::Hide => {
                    !crate::remote_session_meta::is_archived(&account, &session.path)
                }
                SidebarArchivedFilter::Only => {
                    crate::remote_session_meta::is_archived(&account, &session.path)
                }
            });
            sessions.sort_by(|a, b| {
                let pinned = |session: &RemoteSession| {
                    crate::remote_session_meta::lookup(&account, &session.path)
                        .is_some_and(|entry| entry.pinned)
                };
                pinned(b)
                    .cmp(&pinned(a))
                    .then_with(|| b.modified.cmp(&a.modified))
                    .then_with(|| b.path.cmp(&a.path))
            });
        }
        if filter == SidebarArchivedFilter::Only {
            groups.retain(|(_, sessions)| !sessions.is_empty());
        }
        groups
    }

    /// Overlay the open session before its first list refresh and while the
    /// server's snapshot lags behind the live title or newest user prompt.
    fn remote_sidebar_active_session(&self) -> Option<(&RemoteHost, RemoteSession)> {
        let live = self.remote.as_ref()?;
        let path = self.current_session_path.as_deref()?;
        let cached = self
            .remote_session_lists
            .get(&live.account_key())
            .into_iter()
            .flatten()
            .filter(|session| Path::new(&session.path) == path)
            .max_by_key(|session| session.modified);
        let first = self
            .transcript
            .first_user_message()
            .map(|prompt| prompt.replace('\n', " "));
        let first = first
            .as_deref()
            .or(cached.map(|row| row.first_message.as_str()))?;
        let title = [self.session_name.as_deref(), self.current_title.as_deref()]
            .into_iter()
            .flatten()
            .find(|name| !name.trim().is_empty())
            .or(cached.map(|row| row.title.as_str()))
            .unwrap_or(first);
        let id = cached
            .map(|row| row.id.as_str())
            .or(self.session_id.as_deref())
            .or_else(|| path.file_stem().and_then(|stem| stem.to_str()))
            .unwrap_or_default();
        let modified = self
            .transcript
            .last_user_message_at()
            .or(cached.map(|row| row.modified))
            .unwrap_or(UNIX_EPOCH);
        Some((
            live,
            RemoteSession {
                path: path.to_str()?.to_owned(),
                id: id.to_owned(),
                cwd: cached
                    .map_or(live.dir.as_str(), |row| row.cwd.as_str())
                    .to_owned(),
                title: sessions::cap_chars(title, 80),
                first_message: sessions::cap_chars(first, 110),
                modified,
            },
        ))
    }

    /// A normal collapsible host header with its server's latest list status.
    pub(super) fn remote_host_sidebar_row(
        &self,
        host: &RemoteHost,
        count: usize,
        status_only: bool,
    ) -> SideRow {
        SideRow::RemoteHost {
            name: host.name.clone(),
            count,
            collapsed: self.remote_sessions_collapsed.contains(&host.name),
            status_only,
            status: self
                .remote_session_status
                .get(&host.account_key())
                .cloned()
                .unwrap_or_default(),
        }
    }

    /// Whether `session` on `host` is the one on screen.
    pub(super) fn is_active_remote_session(&self, host: &RemoteHost, path: &str) -> bool {
        self.remote
            .as_ref()
            .is_some_and(|live| live.account_key() == host.account_key())
            && self.current_session_path.as_deref() == Some(Path::new(path))
    }

    /// Delete a confirmed remote session file on the host. The row, its
    /// Orbit-owned history preferences and the cache entry go with it; no
    /// local session is touched and no agent is stopped from here.
    pub(super) fn delete_remote_session(
        &mut self,
        host: RemoteHost,
        path: String,
        cx: &mut Context<Self>,
    ) {
        // Checked again here: an agent may have started or been restored for
        // this file between the menu, the confirmation and a sign-in prompt.
        if self.remote_session_delete_blocked(&host, &path) {
            self.toast_warning(tr!("remote_sessions.delete_live"));
            cx.notify();
            return;
        }
        let account = host.account_key();
        let name = host.name.clone();
        let secret = self.remote_secret(&host);
        cx.spawn(async move |this, cx| {
            let host_for_delete = host.clone();
            let path_for_delete = path.clone();
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    remote_hosts::delete_session(
                        &host_for_delete,
                        &path_for_delete,
                        secret.as_deref(),
                    )
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                match outcome {
                    Ok(()) => {
                        if let Some(rows) = app.remote_session_lists.get_mut(&account) {
                            rows.retain(|session| session.path != path);
                        }
                        crate::remote_session_meta::remove(&account, &path);
                        app.save_remote_cache(cx);
                        app.toast_success(tr!("remote_sessions.deleted", host = name.clone()));
                    }
                    Err(failure) => {
                        let error = match failure {
                            ProbeFailure::Transport(message) | ProbeFailure::Other(message) => {
                                message
                            }
                            ProbeFailure::NeedsPassword { .. } | ProbeFailure::WrongPassword => {
                                tr!("remote_hosts.password_required")
                            }
                            _ => tr!("remote_hosts.status_failed"),
                        };
                        app.toast_error(tr!(
                            "remote_sessions.delete_failed",
                            host = name.clone(),
                            error = error
                        ));
                    }
                }
                app.set_status(String::new());
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Open a remote session: check the connection (asking for a password
    /// when the server wants one), then resume it there.
    pub(super) fn open_remote_session(
        &mut self,
        host: RemoteHost,
        session: RemoteSession,
        cx: &mut Context<Self>,
    ) {
        self.close_sidebar_over(cx);
        if self.is_active_remote_session(&host, &session.path) {
            if self.remote_detached() {
                self.reconnect_remote(cx);
            }
            return;
        }
        // pi runs where the session ran, which may be below the entry's folder.
        let place = RemoteHost {
            dir: session.cwd.clone(),
            ..host
        };
        self.run_remote_probe(place, AuthThen::ResumeSession(session.path), 0, cx);
    }

    /// Connected: start pi on the host and point it at the session's file
    /// there. A resumed session keeps its own model and workflow mode, so the
    /// launch carries neither (see `remote_launch_workflow`).
    pub(super) fn resume_remote_session_on(
        &mut self,
        host: RemoteHost,
        path: String,
        cx: &mut Context<Self>,
    ) {
        // A corrupt or not-yet-loaded index cannot prove that this file
        // has no live owner. Never race a fresh launch against recovery.
        if self.remote_recovery.unavailable {
            self.toast_warning(tr!(
                "errors.could_not_read",
                path = "remote-runs.json",
                error = tr!("explorer.read_error")
            ));
            return;
        }
        if let Some(run) = self
            .remote_recovery
            .runs
            .iter()
            .find(|run| {
                run.account == host.account_key() && run.path.as_deref() == Some(Path::new(&path))
            })
            .cloned()
        {
            self.start_task_at(TaskPlace::Reattach(host, run), cx);
            return;
        }
        let name = host.name.clone();
        self.remote_resuming = true;
        self.start_task_at(TaskPlace::Remote(host), cx);
        self.remote_resuming = false;
        if self.client.is_none() {
            // The spawn failed; its banner says why.
            return;
        }
        self.switch_to_remote_session(name, path, cx);
    }

    /// A fresh pi is up on the host: point it at the session's file there.
    pub(super) fn switch_to_remote_session(
        &mut self,
        host: String,
        path: String,
        cx: &mut Context<Self>,
    ) {
        self.default_model_armed = false;
        self.swap_to_session_draft(Some(Path::new(&path)), cx);
        self.current_session_path = Some(PathBuf::from(&path));
        self.send(
            CommandBody::SwitchSession { session_path: path },
            "switch_session",
        );
        self.set_status(tr!("remote_sessions.resumed", host = host));
        self.composer_focus_pending = true;
        cx.notify();
    }
}

/// A server group's header: the server glyph and the entry's name, then a
/// count and last refresh time, spinner, or reason it could not list; the
/// refresh button fades in on hover. A press toggles the group.
#[allow(clippy::too_many_arguments)]
pub(super) fn render_remote_host_row(
    name: &str,
    count: usize,
    collapsed: bool,
    status_only: bool,
    status: &RemoteListStatus,
    this: &Entity<OrbitApp>,
    cursor: bool,
    theme: Theme,
) -> AnyElement {
    let toggle = this.clone();
    let refresh = this.clone();
    let (toggle_name, refresh_name) = (name.to_string(), name.to_string());
    let id = format!("remote-host-group-{name}");
    let detail = |label: String, tip: String, ink| {
        div()
            .id(ElementId::Name(format!("remote-host-state-{name}").into()))
            .debug_selector({
                let name = name.to_owned();
                move || format!("remote-host-state-{name}")
            })
            .flex_none()
            .max_w(px(110.))
            .truncate()
            .text_size(TextSize::XSmall.px(&theme))
            .text_color(ink)
            .tip(tip)
            .child(label)
            .into_any_element()
    };
    let loading = matches!(status, RemoteListStatus::Loading(_));
    let trailing = match status {
        RemoteListStatus::Cached => detail(
            tr!("remote_sessions.cached"),
            tr!("remote_sessions.refresh"),
            theme.text_muted,
        ),
        // The refresh button beside it turns, and stays in view, while it reads.
        RemoteListStatus::Loading(_) => div().into_any_element(),
        RemoteListStatus::Synced(elapsed) => {
            let ms = elapsed.as_millis();
            detail(
                tr!("remote_sessions.elapsed", ms = ms),
                tr!("remote_sessions.last_sync", ms = ms),
                theme.text_muted,
            )
        }
        RemoteListStatus::SignIn => detail(
            tr!("settings.sign_in"),
            tr!("remote_sessions.needs_login"),
            theme.warning,
        ),
        RemoteListStatus::Offline(error) => {
            detail(tr!("status.offline"), error.clone(), theme.warning)
        }
        RemoteListStatus::Failed(error) => {
            detail(tr!("sidebar.status_failed"), error.clone(), theme.warning)
        }
        RemoteListStatus::Disconnected => detail(
            tr!("sidebar.status_disconnected"),
            tr!("remote_sessions.refresh"),
            theme.warning,
        ),
        RemoteListStatus::Idle => div().into_any_element(),
    };
    let selector = id.clone();
    div()
        .w_full()
        .pt(DynamicSpacing::Base12.px(&theme))
        .pb(DynamicSpacing::Base02.px(&theme))
        .child(crate::motion::hover(
            div()
                .id(ElementId::Name(id.clone().into()))
                .group("remote-host-row")
                .debug_selector(move || selector.clone())
                .w_full()
                // A project header's frame (the B layout): the sidebar's
                // 32px row, its inset and its tile column, so a server's
                // name and the sessions under it share the rail's text edge.
                .min_h(ButtonSize::Large.height(&theme))
                .pl(super::sidebar::sidebar_row_inset(&theme))
                .pr(DynamicSpacing::Base06.px(&theme))
                .rounded(list_item::RADIUS.px(&theme))
                .flex()
                .items_center()
                .gap(super::sidebar::sidebar_tile_gap(&theme))
                .cursor_pointer()
                .border_1()
                .border_color(theme.hairline().opacity(0.))
                .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                    toggle.update(cx, |app, cx| {
                        if status_only {
                            app.refresh_remote_host_sessions(&toggle_name, cx);
                        } else {
                            app.toggle_remote_session_group(&toggle_name, cx);
                        }
                    });
                })
                // A server is not a project: its glyph stays bare and
                // neutral, centred in a tile-wide slot so the name still
                // lands on the text edge.
                .child(
                    div()
                        .flex_none()
                        .size(super::sidebar::sidebar_tile(&theme))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(
                            "icons/server-stack.svg",
                            IconSize::Medium.px(&theme),
                            theme.text_muted,
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_size(TextSize::Small.px(&theme))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_secondary)
                        .child(crate::ui::text::EllipsizedLine::new(name.to_string())),
                )
                .child({
                    let button = IconButton::glyph(
                        ElementId::Name(format!("remote-host-refresh-{name}").into()),
                        refresh_glyph(
                            ElementId::Name(format!("remote-host-refresh-spin-{name}").into()),
                            ButtonSize::Compact.icon_size().px(&theme),
                            loading,
                            theme.text_muted,
                            theme,
                        ),
                    )
                    .size(ButtonSize::Compact)
                    .tip(tr!("remote_sessions.refresh"))
                    .faded(&theme, |el| {
                        el.on_mouse_up(
                            MouseButton::Left,
                            move |_, _, cx| {
                                cx.stop_propagation();
                                refresh.update(cx, |app, cx| {
                                    app.refresh_remote_host_sessions(&refresh_name, cx)
                                });
                            },
                        )
                    });
                    if status_only || cursor || loading {
                        button
                    } else {
                        follow_group(div(), "remote-host-row", Follow::Reveal)
                            .flex_none()
                            .child(button)
                            .into_any_element()
                    }
                })
                .when(count > 0 && !status_only, |row| {
                    row.child(
                        div()
                            .flex_none()
                            .text_size(TextSize::XSmall.px(&theme))
                            .text_color(theme.text_muted)
                            .child(crate::ui::text::number("remote-count", count.to_string())),
                    )
                })
                .child(trailing)
                // The disclosure rides the trailing edge, as on a project
                // header.
                .when(!status_only, |row| {
                    row.child(dropdown_chevron(
                        format!("remote-host-group-caret-{name}"),
                        !collapsed,
                        IconSize::XSmall.px(&theme),
                        theme.text_muted,
                        &theme,
                    ))
                }),
            id,
            &theme,
            Hover::over(cursor.then_some(theme.hover_wash()), theme.hover_wash()),
        ))
        .into_any_element()
}
