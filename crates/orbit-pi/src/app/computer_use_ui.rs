//! App control (autonomous computer use) in the app: the session's relay host
//! and the approval card a `request_access` raises.
//!
//! **Lifecycle.** A [`ComputerUseHost`] is created beside every *local* pi
//! (`spawn_pi`, and `OrbitApp::new` for the first one) when the helper is
//! bundled; its socket is bound off the UI thread, and the pi gets it as
//! `ORBIT_COMPUTER_USE_SOCKET` and the host admits that pi's pid only. The
//! host moves wherever the client moves (into and out of `ParkedSession`), and
//! is dropped whenever the client is dropped, replaced or exits — the drop
//! revokes every grant. Remote sessions never get one.
//!
//! **The card.** Raised by the host, never by pi (the model's process cannot
//! answer it). It shows in the composer tray beside the access guard's bar and
//! owns the `ComputerApproval` key context (←/→, ↑/↓ and Tab move, ⏎
//! answers, esc denies). The cursor starts on Deny, and ⏎ does nothing for
//! [`CONFIRM_GUARD`] after the card opens or takes focus, so a keystroke meant
//! for the composer can never grant control. It never takes focus from a
//! composer holding an unsent draft: it waits, on screen, until the draft is
//! sent or cleared, or the user clicks it.
//! A parked session's request waits on that session, with a toast saying so,
//! and the card opens when the session is shown again. M1 grants every app of
//! one request together.
//!
//! **Card kinds.** The same card, keyboard, Deny default and ⏎ guard answer
//! four questions ([`CardKind`]): apps (`request_access`), full-screen
//! control, the clipboard, and turning App control on when `request_access`
//! finds it off (its yes writes the setting; the app's own card follows). Each answer goes back to the host call that
//! asked it; a withdrawn card of any kind arrives as `AccessWithdrawn`.
//! While a session holds full control, the floating badge
//! (`computer_badge_ui.rs`) shows, whichever session it is.

use super::permissions_ui::{CapabilitiesOff, ComputerChange};
use super::sidebar::ComputerMark;
use super::*;
use crate::computer_use::host::{ComputerUseHost, HostEvent};
use crate::computer_use::screen::FullControlEvent;
use crate::computer_use::{AppIdentity, Level, Locks};
use crate::theme::tokens::{button, ButtonSize, DynamicSpacing, IconSize, Motion, TextSize};
use crate::ui::button::{Button, ButtonVariant};
use crate::ui::prelude::*;

/// The card's two answers, in keyboard order, which is their painted order
/// (Deny left, Allow right).
const DENY: usize = 0;
const ALLOW: usize = 1;
const CHOICES: usize = 2;

/// How long ⏎ is ignored after the card opens or takes focus.
pub(crate) const CONFIRM_GUARD: Duration = Duration::from_millis(400);

/// What a card asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum CardKind {
    /// `request_access`: the apps in `apps`.
    #[default]
    Apps,
    /// `request_full_control`: the mouse, keyboard and whole screen.
    FullControl,
    /// The first `read_clipboard` / `write_clipboard` of the session.
    Clipboard,
    /// `request_access` while App control is off: turn it on? Each app still
    /// gets its own card afterwards.
    AppControl,
}

/// An unanswered card.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PendingComputerAccess {
    pub request: String,
    pub kind: CardKind,
    /// The apps asked for (empty for the full-control and clipboard cards).
    pub apps: Vec<AppIdentity>,
    /// The keyboard cursor: [`DENY`] (the default) or [`ALLOW`].
    pub highlight: usize,
    /// When the card opened or last took focus; ⏎ waits [`CONFIRM_GUARD`].
    pub armed_at: Instant,
    /// A click on Allow began on this very card.
    pub pressed: bool,
}

impl PendingComputerAccess {
    fn new(request: String, apps: Vec<AppIdentity>) -> Self {
        Self::of(CardKind::Apps, request, apps)
    }

    fn of(kind: CardKind, request: String, apps: Vec<AppIdentity>) -> Self {
        Self {
            request,
            kind,
            apps,
            highlight: DENY,
            armed_at: Instant::now(),
            pressed: false,
        }
    }

    /// The mouse went down on Allow. One card can follow another in the same
    /// place (turn App control on, then allow the app), so a click counts only
    /// for the card it began on, and the second half of a double click, however
    /// slow, for none.
    fn press(&mut self, click_count: usize) {
        self.pressed = click_count == 1;
    }

    /// Whether the mouse coming up on Allow at `now` answers yes.
    fn takes_click(&mut self, now: Instant) -> bool {
        std::mem::take(&mut self.pressed)
            && now.saturating_duration_since(self.armed_at) >= CONFIRM_GUARD
    }

    /// What ⏎ at `now` answers: the highlighted choice, or nothing while
    /// the guard runs (a stray Enter meant for the composer).
    pub(crate) fn confirm_choice(&self, now: Instant) -> Option<bool> {
        (now.saturating_duration_since(self.armed_at) >= CONFIRM_GUARD)
            .then_some(self.highlight == ALLOW)
    }

    /// The host event that raises a card, as a card; `None` for any other.
    fn from_event(event: &HostEvent) -> Option<Self> {
        Some(match event {
            HostEvent::AccessRequested { request, apps } => Self::new(request.clone(), apps.clone()),
            HostEvent::FullControl(FullControlEvent::Requested { request }) => {
                Self::of(CardKind::FullControl, request.clone(), Vec::new())
            }
            HostEvent::ClipboardRequested { request } => {
                Self::of(CardKind::Clipboard, request.clone(), Vec::new())
            }
            HostEvent::AppControlRequested { request } => {
                Self::of(CardKind::AppControl, request.clone(), Vec::new())
            }
            _ => return None,
        })
    }

    /// The toast a parked session's card raises.
    fn parked_notice(&self, chat: &str) -> String {
        match self.kind {
            CardKind::Apps => tr!(
                "computer_use.parked_request",
                chat = chat,
                app = self.app_names()
            ),
            CardKind::FullControl => tr!("computer_use.parked_full_control", chat = chat),
            CardKind::Clipboard => tr!("computer_use.parked_clipboard", chat = chat),
            CardKind::AppControl => tr!("computer_use.parked_app_control", chat = chat),
        }
    }

    fn app_names(&self) -> String {
        self.apps
            .iter()
            .map(|app| app.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// A host for a local pi about to be spawned, or `None` when app control
/// cannot be offered (no bundled helper, no home directory): that pi is
/// spawned without the socket and registers no app tools. Called on the UI
/// thread, so it does no file or socket I/O: the socket is bound off-thread
/// (`ComputerUseHost::start`), and the policy file is read per request by the
/// host, where an unreadable one counts as off.
pub(super) fn start_host(extensions: &BundledExtensions) -> Option<ComputerUseHost> {
    // Tests build many apps; none of them may bind sockets under the real home.
    if cfg!(test) {
        return None;
    }
    let helper = extensions.computer_use_helper()?;
    match ComputerUseHost::start(helper.to_path_buf(), app_locks()) {
        Ok(host) => Some(host),
        Err(err) => {
            eprintln!("[orbit] app control off for this session: {err:#}");
            None
        }
    }
}

/// The process-wide lock map every session's host shares: one chat per app,
/// one chat in full-screen control.
fn app_locks() -> Locks {
    static LOCKS: std::sync::OnceLock<Locks> = std::sync::OnceLock::new();
    LOCKS.get_or_init(Locks::default).clone()
}

/// A host's label: the session list's title when it has one, else
/// `fallback`.
pub(super) fn computer_label(listed: Option<&str>, fallback: impl FnOnce() -> String) -> String {
    listed
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map_or_else(fallback, str::to_owned)
}

/// Bind `host` to the pi that was spawned with its socket. With no client
/// (the spawn failed) the host is dropped.
pub(super) fn pair_host(
    host: Option<ComputerUseHost>,
    client: Option<&PiClient>,
) -> Option<ComputerUseHost> {
    let (host, client) = (host?, client?);
    host.bind_peer(client.child_pid());
    Some(host)
}

pub(super) fn level_line(level: Level) -> String {
    match level {
        Level::View => tr!("computer_use.level_view"),
        Level::Click => tr!("computer_use.level_click"),
        Level::Full => tr!("computer_use.level_full"),
    }
}

/// The line under an app's row: a resolved app with no process yet says the
/// agent may open it.
pub(crate) fn app_note(app: &AppIdentity) -> Option<String> {
    app.pid.is_none().then(|| tr!("computer_use.not_running"))
}

/// Send `allow` for `card` to the host call that asked it.
fn answer_card(host: &ComputerUseHost, card: &PendingComputerAccess, allow: bool) {
    match card.kind {
        CardKind::Apps => host.answer_access(&card.request, allow),
        CardKind::FullControl => host.answer_full_control(&card.request, allow),
        CardKind::Clipboard => host.answer_clipboard(&card.request, allow),
        // A yes is the setting, not an answer: the request goes on once
        // `finish_computer_change` has written it.
        CardKind::AppControl if !allow => host.decline_app_control(&card.request),
        CardKind::AppControl => {}
    }
}

/// Stop for a chat that is not on screen: full control ends (as Stopped,
/// not Revoked), then every grant, and its dock state clears. Shared by the
/// sidebar row menu and Settings' Stop all, whether or not the chat has a
/// session file yet.
pub(super) fn stop_parked_computer(parked: &mut ParkedSession) {
    if let Some(host) = &parked.computer {
        host.stop_full_control();
        host.revoke_all();
    }
    parked.computer_dock.set_granted(false);
    parked.computer_dock.set_full_control(None);
}

/// The names of the apps `host` has granted, in grant order. Takes the host's
/// lock: call it on a `Granted` / `Revoked` event, never per frame.
pub(super) fn granted_names(host: &ComputerUseHost) -> Vec<String> {
    host.granted().into_iter().map(|app| app.name).collect()
}

impl OrbitApp {
    /// Drop the active host (revoking its grants), its card and its dock
    /// state: a new process starts with none of them.
    pub(super) fn drop_computer_host(&mut self) {
        self.computer = None;
        self.computer_access = None;
        self.computer_access_focus_pending = false;
        self.adopt_computer_dock(Default::default());
    }

    /// Make a parked session's host, unanswered card and dock state the
    /// active ones.
    pub(super) fn adopt_computer_host(
        &mut self,
        host: Option<ComputerUseHost>,
        access: Option<PendingComputerAccess>,
        dock: crate::computer_dock::ComputerDock,
    ) {
        self.computer = host;
        self.computer_access = access;
        self.computer_access_focus_pending = self.computer_access.is_some();
        self.adopt_computer_dock(dock);
    }

    /// The apps session `session` (its file; the on-screen session's own
    /// path for the live one) controls, joined with ", ". Read from the
    /// dock's cache, so it is cheap to call while painting.
    pub(crate) fn controlling(&self, session: &Path) -> Option<String> {
        let dock = if self.current_session_path.as_deref() == Some(session) {
            &self.computer_dock
        } else {
            &self.lives.get(session)?.computer_dock
        };
        dock.controlling()
    }

    /// The sidebar's app-control line per session: "Waiting for your
    /// approval" for a parked session whose card waits (the on-screen card
    /// speaks for itself), else "Controlling <apps>" while it holds grants.
    pub(crate) fn sidebar_computer_marks(&self) -> HashMap<PathBuf, ComputerMark> {
        let mut marks = HashMap::new();
        for (path, parked) in &self.lives {
            if parked.computer_access.is_some() {
                marks.insert(path.clone(), ComputerMark::Waiting);
            } else if let Some(apps) = parked.computer_dock.controlling() {
                marks.insert(path.clone(), ComputerMark::Controlling(apps));
            }
        }
        if let Some(path) = &self.current_session_path {
            if let Some(apps) = self.computer_dock.controlling() {
                marks.insert(path.clone(), ComputerMark::Controlling(apps));
            }
        }
        marks
    }

    /// Settings turned capabilities off ([`CapabilitiesOff`]): every session
    /// that holds one loses it now, on screen, parked or waiting to park,
    /// and an open card asking for it is withdrawn. Ending app grants leaves
    /// full control and the clipboard to their own flags. Idempotent: it
    /// runs again once the policy file is written.
    pub(super) fn end_computer_capabilities(&mut self, off: CapabilitiesOff) {
        let CapabilitiesOff {
            apps,
            screen,
            clipboard,
            master,
        } = off;
        let docks = std::iter::once((self.computer.as_ref(), &mut self.computer_dock)).chain(
            self.lives
                .values_mut()
                .chain(self.pending_parks.iter_mut())
                .map(|parked| (parked.computer.as_ref(), &mut parked.computer_dock)),
        );
        for (host, dock) in docks {
            let Some(host) = host else { continue };
            // Its open card goes too (the UI drops it on `AccessWithdrawn`).
            if apps {
                host.withdraw_app_cards(master);
                host.revoke_apps();
                dock.set_granted(false);
            }
            host.withdraw_cards(screen, clipboard);
            if screen {
                host.stop_full_control();
                dock.set_full_control(host.full_control());
            }
            if clipboard {
                host.revoke_clipboard();
            }
        }
    }

    /// The row menu's Stop: every grant of that one session ends, now,
    /// without a question; other sessions keep theirs.
    pub(crate) fn stop_computer_on(&mut self, session: &Path, cx: &mut Context<Self>) {
        if self.current_session_path.as_deref() == Some(session) {
            self.stop_computer_use(cx);
        } else if let Some(parked) = self.lives.get_mut(session) {
            stop_parked_computer(parked);
            cx.notify();
        }
    }

    /// Heartbeat: drain every host, the active session's and each parked
    /// one's. Returns whether anything changed.
    pub(crate) fn tick_computer_use(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        // Each host's label is its chat's title, so another chat's refusal
        // names it; set every beat so a rename follows. Active and parked
        // chats read the same source: the session list's title, else (the
        // active chat only) its live name or title.
        if let Some(host) = &self.computer {
            let listed = self.current_session_path.as_deref().and_then(|path| {
                self.sessions
                    .iter()
                    .find(|session| session.path == path)
                    .map(|session| session.title.as_str())
            });
            host.set_label(&computer_label(listed, || {
                super::format::session_display_title(
                    self.session_name.as_deref(),
                    self.current_title.as_deref(),
                )
            }));
        }
        let active = self
            .computer
            .as_ref()
            .map(ComputerUseHost::drain)
            .unwrap_or_default();
        if !active.is_empty() {
            self.apply_computer_events(active, cx);
            changed = true;
        }
        let glide = Motion::Travel.duration(theme::get(cx));
        let mut notices = Vec::new();
        for (path, parked) in self.lives.iter_mut() {
            let chat = self
                .sessions
                .iter()
                .find(|session| &session.path == path)
                .map(|session| session.title.clone());
            if let Some(host) = &parked.computer {
                host.set_label(&computer_label(chat.as_deref(), || {
                    super::format::session_display_title(None, None)
                }));
            }
            changed |= apply_parked_computer_events(parked, chat, &mut notices, glide);
        }
        // A pending park has no session file yet, so no list title: its
        // host keeps the label it had while it was the active chat.
        for parked in &mut self.pending_parks {
            changed |= apply_parked_computer_events(parked, None, &mut notices, glide);
        }
        for notice in notices {
            match notice {
                Notice::Waiting(text) => self.toast_info(text),
                Notice::Failed => self.toast_error(tr!("computer_use.helper_failed")),
            }
        }
        // Settings → Permissions → Active grants, while that page shows.
        changed |= self.tick_active_grants();
        // The Computer dock: the stream follows its visibility, and a new
        // frame or stop is taken from the slot.
        self.tick_computer_dock(cx);
        // The badge follows whichever session holds full control.
        self.sync_computer_badge(cx);
        // The agent's pointer, over the real window it works in.
        self.sync_computer_pointer(cx);
        if changed {
            cx.notify();
        }
        changed
    }

    /// Apply the active host's events (the test seam).
    pub(crate) fn apply_computer_events(&mut self, events: Vec<HostEvent>, cx: &mut Context<Self>) {
        let glide = Motion::Travel.duration(theme::get(cx));
        for event in events {
            if let Some(card) = PendingComputerAccess::from_event(&event) {
                // The relay runs one tool at a time, so a second card while
                // one is open is unexpected: refuse it rather than strand
                // the first.
                if self.computer_access.is_some() {
                    self.send_computer_answer(&card, false);
                    continue;
                }
                self.computer_access = Some(card);
                self.computer_access_focus_pending = true;
                // The card lives in the composer tray: an enlarged view
                // would cover it while it takes the keyboard.
                self.computer_enlarged = false;
                continue;
            }
            match event {
                HostEvent::AccessRequested { .. }
                | HostEvent::ClipboardRequested { .. }
                | HostEvent::AppControlRequested { .. }
                | HostEvent::FullControl(FullControlEvent::Requested { .. }) => {}
                HostEvent::AccessWithdrawn { request } => {
                    if self
                        .computer_access
                        .as_ref()
                        .is_some_and(|card| card.request == request)
                    {
                        self.computer_access = None;
                        self.computer_access_focus_pending = false;
                    }
                }
                HostEvent::Failed(detail) => {
                    // The detail is English and for the log; the toast says it
                    // in the user's language.
                    eprintln!("[orbit] app control: {detail}");
                    self.toast_error(tr!("computer_use.helper_failed"));
                }
                // The Computer dock: the first grant opens it, actions count.
                HostEvent::Granted(_)
                | HostEvent::Revoked(_)
                | HostEvent::Acted(_)
                | HostEvent::Acting(_)
                | HostEvent::ActingEnded(_) => self.apply_dock_event(&event, glide),
                // Started, paused, resumed or ended (an end may come with
                // no start: Stop during the start): the host's state now.
                HostEvent::FullControl(_) => self.apply_dock_event(&event, glide),
            }
        }
        cx.notify();
    }

    fn send_computer_answer(&mut self, card: &PendingComputerAccess, allow: bool) {
        #[cfg(test)]
        self.computer_answers.push((card.request.clone(), allow));
        if let Some(host) = &self.computer {
            answer_card(host, card, allow);
        }
    }

    /// Answer the open card: every app in it is granted, or none is.
    pub(crate) fn answer_computer_access(&mut self, allow: bool, cx: &mut Context<Self>) {
        let Some(card) = self.computer_access.take() else {
            return;
        };
        self.computer_access_focus_pending = false;
        self.send_computer_answer(&card, allow);
        if allow && card.kind == CardKind::AppControl {
            self.update_computer_permissions(ComputerChange::AppControlOn, cx);
        }
        cx.notify();
    }

    /// App control's setting was written, or could not be: every chat waiting
    /// on its card reads it again.
    pub(super) fn app_control_changed(&self) {
        let parked = self.lives.values().chain(self.pending_parks.iter());
        for host in self
            .computer
            .iter()
            .chain(parked.filter_map(|parked| parked.computer.as_ref()))
        {
            host.app_control_changed();
        }
    }

    fn computer_access_choose(
        &mut self,
        choice: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.answer_computer_access(choice == ALLOW, cx);
        self.input.read(cx).focus_handle(cx).focus(window, cx);
    }

    // ── keyboard (the `ComputerApproval` key context) ──────────────────

    pub(super) fn on_computer_approval_next(
        &mut self,
        _: &crate::ComputerApprovalNext,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_computer_highlight(1, cx);
    }

    pub(super) fn on_computer_approval_prev(
        &mut self,
        _: &crate::ComputerApprovalPrev,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_computer_highlight(CHOICES - 1, cx);
    }

    pub(super) fn on_computer_approval_confirm(
        &mut self,
        _: &crate::ComputerApprovalConfirm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.confirm_computer_access(Instant::now(), cx) {
            self.input.read(cx).focus_handle(cx).focus(window, cx);
        }
    }

    /// ⏎ on the card at `now`: answers the highlighted choice unless the
    /// guard is still running. Returns whether the card was answered.
    pub(crate) fn confirm_computer_access(&mut self, now: Instant, cx: &mut Context<Self>) -> bool {
        let Some(allow) = self
            .computer_access
            .as_ref()
            .and_then(|card| card.confirm_choice(now))
        else {
            return false;
        };
        self.answer_computer_access(allow, cx);
        true
    }

    pub(super) fn on_computer_approval_close(
        &mut self,
        _: &crate::ComputerApprovalClose,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.computer_access_choose(DENY, window, cx);
    }

    pub(crate) fn move_computer_highlight(&mut self, step: usize, cx: &mut Context<Self>) {
        if let Some(card) = self.computer_access.as_mut() {
            card.highlight = (card.highlight + step) % CHOICES;
            cx.notify();
        }
    }

    /// Focus the card when it opens; give the keyboard back to the composer
    /// when it closes without a keystroke (withdrawn, exited, parked).
    ///
    /// A composer with an unsent draft keeps the keyboard: the card waits on
    /// screen and takes focus once the draft is sent or cleared, or when the
    /// user clicks it. Taking focus re-arms the ⏎ guard.
    pub(super) fn sync_computer_access_focus(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.computer_access_focus_pending {
            if self.computer_access.is_none() {
                self.computer_access_focus_pending = false;
                return;
            }
            let input = self.input.read(cx);
            let drafting =
                input.focus_handle(cx).is_focused(window) && !input.text().is_empty();
            if drafting && !self.computer_access_focus.is_focused(window) {
                return;
            }
            self.computer_access_focus_pending = false;
            if let Some(card) = self.computer_access.as_mut() {
                card.armed_at = Instant::now();
            }
            window.focus(&self.computer_access_focus, cx);
        } else if self.computer_access.is_none() && self.computer_access_focus.is_focused(window) {
            self.input.read(cx).focus_handle(cx).focus(window, cx);
        }
    }

    /// The approval card, a band in the composer tray beside the access
    /// guard's bar: what asks, which apps at which level, where their
    /// screenshots go, and Allow for this session / Deny.
    pub(super) fn computer_access_card(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let card = self.computer_access.as_ref()?;
        let theme = *theme::get(cx);
        let (glyph, title, body) = match card.kind {
            CardKind::Apps => (
                "icons/monitor.svg",
                tr!("computer_use.allow_title", app = card.app_names()),
                None,
            ),
            CardKind::FullControl => (
                "icons/monitor.svg",
                tr!("computer_use.full_control_title"),
                Some(tr!("computer_use.full_control_body")),
            ),
            CardKind::Clipboard => (
                "icons/copy.svg",
                tr!("computer_use.clipboard_title"),
                Some(tr!("computer_use.clipboard_body")),
            ),
            CardKind::AppControl => (
                "icons/monitor.svg",
                tr!("computer_use.app_control_title"),
                Some(tr!("computer_use.app_control_body")),
            ),
        };
        let (deny, allow) = match card.kind {
            CardKind::AppControl => (
                tr!("computer_use.app_control_keep_off"),
                tr!("computer_use.app_control_turn_on"),
            ),
            _ => (tr!("computer_use.deny"), tr!("computer_use.allow")),
        };
        // Where what the agent sees goes: screenshots and on-screen text for
        // apps and the screen, the clipboard's text for the clipboard card.
        let provider = match (card.kind, self.model_provider.trim().is_empty()) {
            (CardKind::Clipboard, true) => tr!("computer_use.clipboard_provider_unknown"),
            (CardKind::Clipboard, false) => tr!(
                "computer_use.clipboard_provider",
                provider = crate::providers::provider_display_name(&self.model_provider)
            ),
            (_, true) => tr!("computer_use.provider_unknown"),
            (_, false) => tr!(
                "computer_use.provider",
                provider = crate::providers::provider_display_name(&self.model_provider)
            ),
        };

        let header = div()
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base08.px(&theme))
            .child(
                div()
                    .flex_none()
                    .size(ButtonSize::Medium.height(&theme))
                    .rounded(button::RADIUS.px(&theme))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(theme.accent.opacity(0.16))
                    .child(icon(
                        glyph,
                        IconSize::Medium.px(&theme),
                        theme.accent_text,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(TextSize::Small.px(&theme))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_primary)
                            .child(title),
                    )
                    .child(
                        div()
                            .debug_selector(|| "computer-access-provider".to_string())
                            .text_size(TextSize::Small.px(&theme))
                            .text_color(theme.text_muted)
                            .child(provider),
                    ),
            );
        let body = body.map(|body| {
            div()
                .debug_selector(|| "computer-access-body".to_string())
                .text_size(TextSize::Small.px(&theme))
                .text_color(theme.text_secondary)
                .child(body)
        });

        let apps = card.apps.iter().map(|app| {
            let row = div()
                .flex()
                .items_baseline()
                .gap(DynamicSpacing::Base06.px(&theme))
                .min_w_0()
                .child(
                    div()
                        .flex_none()
                        .text_size(TextSize::Small.px(&theme))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_secondary)
                        .child(app.name.clone()),
                )
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(theme::code_font_family())
                        .text_size(TextSize::XSmall.px(&theme))
                        .text_color(theme.text_muted)
                        .child(app.bundle.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .ml_auto()
                        .text_size(TextSize::Small.px(&theme))
                        .text_color(theme.text_muted)
                        .child(level_line(app.level)),
                );
            // The grant binds when the agent opens it (`open_application`).
            let not_running = app_note(app).map(|note| {
                div()
                    .text_size(TextSize::XSmall.px(&theme))
                    .text_color(theme.text_muted)
                    .child(note)
            });
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(row)
                .children(not_running)
        });

        let choice = |ix: usize, variant: ButtonVariant, label: String, cx: &Context<Self>| {
            let button = Button::keyed(
                ElementId::NamedInteger("computer-access-choice".into(), ix as u64),
                variant,
            )
            .label(label)
            .on_mouse_up(
                &theme,
                cx.listener(move |this, _, window, cx| {
                    let taken = ix != ALLOW
                        || this
                            .computer_access
                            .as_mut()
                            .is_some_and(|card| card.takes_click(Instant::now()));
                    if taken {
                        this.computer_access_choose(ix, window, cx)
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, _| {
                    if let Some(card) = this.computer_access.as_mut().filter(|_| ix == ALLOW) {
                        card.press(event.click_count);
                    }
                }),
            )
            .debug_selector(move || format!("computer-access-choice-{ix}"));
            // The keyboard cursor reads as a strong edge, as on the access bar.
            if card.highlight == ix {
                button.border_color(theme.border_strong)
            } else {
                button
            }
        };
        let buttons = div()
            .flex()
            .justify_end()
            .gap(DynamicSpacing::Base06.px(&theme))
            .child(choice(
                DENY,
                ButtonVariant::Secondary,
                deny,
                cx,
            ))
            .child(choice(
                ALLOW,
                ButtonVariant::Tertiary,
                allow,
                cx,
            ));

        Some(
            div()
                .id("computer-access-card")
                .w_full()
                .px(DynamicSpacing::Base12.px(&theme))
                .py(DynamicSpacing::Base08.px(&theme))
                .flex()
                .flex_col()
                .gap(DynamicSpacing::Base08.px(&theme))
                .key_context("ComputerApproval")
                .track_focus(&self.computer_access_focus)
                .on_action(cx.listener(Self::on_computer_approval_next))
                .on_action(cx.listener(Self::on_computer_approval_prev))
                .on_action(cx.listener(Self::on_computer_approval_confirm))
                .on_action(cx.listener(Self::on_computer_approval_close))
                .child(header)
                .children(body)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(DynamicSpacing::Base02.px(&theme))
                        .children(apps),
                )
                .child(buttons)
                .into_any_element(),
        )
    }
}

/// What a parked session's host asks the window to say.
enum Notice {
    Waiting(String),
    Failed,
}

/// Apply a parked session's host events: a request waits on the session (its
/// card opens when it is shown) and says so in a toast.
fn apply_parked_computer_events(
    parked: &mut ParkedSession,
    chat: Option<String>,
    notices: &mut Vec<Notice>,
    glide: Duration,
) -> bool {
    parked.computer_dock.settle_activity(Instant::now());
    let Some(host) = parked.computer.as_ref() else {
        return false;
    };
    let events = host.drain();
    if events.is_empty() {
        return false;
    }
    for event in events {
        if let Some(card) = PendingComputerAccess::from_event(&event) {
            if parked.computer_access.is_some() {
                answer_card(host, &card, false);
                continue;
            }
            let chat = chat
                .clone()
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| tr!("computer_use.background_chat"));
            notices.push(Notice::Waiting(card.parked_notice(&chat)));
            parked.computer_access = Some(card);
            continue;
        }
        match event {
            HostEvent::AccessRequested { .. }
            | HostEvent::ClipboardRequested { .. }
            | HostEvent::AppControlRequested { .. }
            | HostEvent::FullControl(FullControlEvent::Requested { .. }) => {}
            HostEvent::AccessWithdrawn { request } => {
                if parked
                    .computer_access
                    .as_ref()
                    .is_some_and(|card| card.request == request)
                {
                    parked.computer_access = None;
                }
            }
            HostEvent::Failed(detail) => {
                eprintln!("[orbit] app control: {detail}");
                notices.push(Notice::Failed);
            }
            // A parked session's dock keeps count; it never opens itself
            // while the session is not on screen.
            HostEvent::Granted(_) | HostEvent::Revoked(_) => {
                parked.computer_dock.set_apps(granted_names(host));
            }
            HostEvent::Acted(acted) => {
                parked.computer_dock.on_acted(acted, Instant::now(), glide);
            }
            HostEvent::Acting(acting) => {
                parked.computer_dock.on_acting(acting, Instant::now(), glide);
            }
            HostEvent::ActingEnded(serial) => {
                parked.computer_dock.on_acting_ended(serial, Instant::now());
            }
            // The badge reads the cached state, whichever session holds it.
            HostEvent::FullControl(_) => {
                parked.computer_dock.set_full_control(host.full_control());
            }
        }
    }
    true
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::app::computer_badge_ui::tests::{
        fake_pi, grant_full_control, host, new_app, settings_change, take_host, until,
    };
    use crate::app::permissions_ui::ComputerChange;
    use crate::computer_use::host::tests::Client;
    use serde_json::json;

    /// Asks for `name` through the app's card and allows it.
    pub(crate) fn grant_app(
        cx: &mut gpui::TestAppContext,
        app: &Entity<OrbitApp>,
        c: &mut Client,
        id: &str,
        name: &str,
    ) {
        c.send(json!({"id": id, "tool": "request_access", "params": {"apps": [name]}}));
        until(cx, app, "the app card", |app, _| app.computer_access.is_some());
        cx.update(|cx| app.update(cx, |app, cx| app.answer_computer_access(true, cx)));
        let reply = c.recv().expect("the access reply");
        assert_eq!(reply["result"]["granted"][0]["name"], name, "{reply}");
    }

    fn policy(autonomous: serde_json::Value) -> crate::computer_permissions::ComputerPermissions {
        serde_json::from_value(
            json!({"version": 2, "enabled": true, "blocked": [], "autonomous": autonomous}),
        )
        .unwrap()
    }

    struct Card(Entity<OrbitApp>);
    impl Render for Card {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let card = self.0.update(cx, |app, cx| app.computer_access_card(cx));
            div().size_full().children(card)
        }
    }

    /// Turning App control on is followed by the app's own card in the same
    /// place, so no part of the click that answered the first may answer it.
    #[gpui::test]
    fn a_click_answers_only_the_card_it_began_on(cx: &mut gpui::TestAppContext) {
        let app = new_app(cx);
        let open = |cx: &mut gpui::VisualTestContext, request: &str| {
            app.update(cx, |app, _| {
                let mut card = PendingComputerAccess::new(request.into(), Vec::new());
                card.armed_at = Instant::now().checked_sub(CONFIRM_GUARD * 2).unwrap();
                app.computer_access = Some(card);
            });
        };
        let (_, cx) = cx.add_window_view(|_, _| Card(app.clone()));
        open(cx, "first");
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let allow = cx.debug_bounds("computer-access-choice-1").expect("Allow").center();
        let none = gpui::Modifiers::none();
        let answers = |cx: &mut gpui::VisualTestContext| {
            app.update(cx, |app, _| std::mem::take(&mut app.computer_answers))
        };

        cx.simulate_mouse_down(allow, MouseButton::Left, none);
        open(cx, "second");
        cx.simulate_mouse_up(allow, MouseButton::Left, none);
        assert_eq!(answers(cx), [], "it began on the first card");

        cx.simulate_event(MouseDownEvent {
            position: allow,
            modifiers: none,
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        cx.simulate_event(MouseUpEvent {
            position: allow,
            modifiers: none,
            button: MouseButton::Left,
            click_count: 2,
        });
        assert_eq!(answers(cx), [], "the second half of a slow double click");

        cx.simulate_click(allow, none);
        assert_eq!(answers(cx), [("second".to_string(), true)]);
    }

    #[gpui::test]
    fn app_control_is_turned_on_from_the_chat_and_the_request_goes_on(
        cx: &mut gpui::TestAppContext,
    ) {
        let app = new_app(cx);
        let (fx, mut c) = host("");
        let (_dir, live) = take_host(fx);
        live.set_capabilities(vec![]);
        cx.update(|cx| app.update(cx, |app, _| app.computer = Some(live)));
        let kind = |app: &OrbitApp| app.computer_access.as_ref().map(|card| card.kind);
        c.send(json!({"id": "a", "tool": "request_access", "params": {"apps": ["TextEdit"]}}));
        until(cx, &app, "the turn-on card", |app, _| kind(app) == Some(CardKind::AppControl));
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                assert_eq!(app.computer_access.as_ref().unwrap().highlight, DENY);
                app.answer_computer_access(true, cx);
                assert_eq!(app.computer_changes, vec![ComputerChange::AppControlOn]);
                let host = app.computer.as_ref().unwrap();
                assert!(host.granted().is_empty(), "nothing is granted by it");
                // The write lands.
                host.set_capabilities(vec!["app"]);
                app.finish_computer_change(
                    ComputerChange::AppControlOn,
                    Ok(policy(json!(["app"]))),
                    None,
                    cx,
                );
            })
        });
        until(cx, &app, "the app's own card", |app, _| kind(app) == Some(CardKind::Apps));
        cx.update(|cx| app.update(cx, |app, cx| app.answer_computer_access(true, cx)));
        let reply = c.recv().expect("the reply");
        assert_eq!(reply["result"]["granted"][0]["name"], "TextEdit", "{reply}");
    }

    #[gpui::test]
    fn keeping_app_control_off_or_failing_to_write_it_answers_the_agent(
        cx: &mut gpui::TestAppContext,
    ) {
        let app = new_app(cx);
        let (fx, mut c) = host("");
        let (_dir, live) = take_host(fx);
        live.set_capabilities(vec![]);
        cx.update(|cx| app.update(cx, |app, _| app.computer = Some(live)));
        let ask = |cx: &mut gpui::TestAppContext, c: &mut Client, id: &str, allow: bool| {
            c.send(json!({"id": id, "tool": "request_access", "params": {"apps": ["TextEdit"]}}));
            until(cx, &app, "the turn-on card", |app, _| app.computer_access.is_some());
            cx.update(|cx| app.update(cx, |app, cx| app.answer_computer_access(allow, cx)));
        };
        ask(cx, &mut c, "a", true);
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                let failed = Err("disk full".to_string());
                app.finish_computer_change(ComputerChange::AppControlOn, failed, None, cx);
            })
        });
        assert_eq!(c.recv().unwrap()["message"], crate::computer_use::wire::APP_CONTROL_OFF);
        ask(cx, &mut c, "b", false);
        assert_eq!(c.recv().unwrap()["message"], crate::computer_use::wire::APP_CONTROL_DECLINED);
        cx.update(|cx| {
            assert_eq!(
                app.read(cx).computer_changes,
                vec![ComputerChange::AppControlOn],
                "keeping it off writes nothing"
            );
        });
    }

    #[gpui::test]
    fn turning_app_control_on_waits_for_the_write_under_way(cx: &mut gpui::TestAppContext) {
        let app = new_app(cx);
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                app.computer_permissions_busy = true;
                app.update_computer_permissions(ComputerChange::AppControlOn, cx);
                assert!(app.computer_changes.is_empty(), "one write at a time");
                app.finish_computer_change(ComputerChange::Reload, Ok(policy(json!([]))), None, cx);
                assert_eq!(app.computer_changes, vec![ComputerChange::AppControlOn]);
            })
        });
    }

    #[gpui::test]
    fn a_written_off_change_ends_what_was_granted_since(cx: &mut gpui::TestAppContext) {
        let app = new_app(cx);
        let (fx, mut c) = host("");
        let (_dir, live) = take_host(fx);
        cx.update(|cx| app.update(cx, |app, _| app.computer = Some(live)));
        settings_change(cx, &app, ComputerChange::Autonomous("app", false));
        // A card answered between the first pass and the write.
        grant_app(cx, &app, &mut c, "a", "TextEdit");
        let policy = serde_json::from_value(
            json!({"version": 2, "enabled": true, "blocked": [], "autonomous": []}),
        )
        .unwrap();
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                app.finish_computer_change(ComputerChange::Autonomous("app", false), Ok(policy), None, cx);
                assert!(app.computer.as_ref().unwrap().granted().is_empty(), "ended again");
                assert!(!app.computer_dock.granted());
            })
        });
        // A failed write ends nothing more: the switch is still on.
        grant_app(cx, &app, &mut c, "b", "TextEdit");
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                app.finish_computer_change(
                    ComputerChange::Autonomous("app", false),
                    Err("disk full".into()),
                    None,
                    cx,
                );
                assert_eq!(app.computer.as_ref().unwrap().granted().len(), 1);
            })
        });
    }

    #[gpui::test]
    fn app_capability_off_ends_app_grants_and_cards(cx: &mut gpui::TestAppContext) {
        let app = new_app(cx);
        // A parked chat holding TextEdit, with a card for Notes still open.
        let (fx, mut parked_c) = host("");
        let (parked_dir, parked_host) = take_host(fx);
        let parked_path = parked_dir.path().join("parked.jsonl");
        let pi = fake_pi(parked_dir.path());
        cx.update(|cx| {
            app.update(cx, |app, _| {
                app.adopt_client(pi);
                app.current_session_path = Some(parked_path.clone());
                app.busy = true;
                app.execution.start();
                app.computer = Some(parked_host);
            })
        });
        grant_app(cx, &app, &mut parked_c, "p", "TextEdit");
        parked_c.send(json!({"id": "pn", "tool": "request_access", "params": {"apps": ["Notes"]}}));
        until(cx, &app, "the parked chat's card", |app, _| app.computer_access.is_some());
        cx.update(|cx| app.update(cx, |app, _| app.park_active_session()));
        // A chat with no session file yet (it parks pending) holding Calculator.
        let (fx, mut pending_c) = host("");
        let (pending_dir, pending_host) = take_host(fx);
        let pi = fake_pi(pending_dir.path());
        cx.update(|cx| {
            app.update(cx, |app, _| {
                app.adopt_client(pi);
                app.current_session_path = None;
                app.busy = true;
                app.execution.start();
                app.computer = Some(pending_host);
            })
        });
        grant_app(cx, &app, &mut pending_c, "q", "Calculator");
        cx.update(|cx| app.update(cx, |app, _| app.park_active_session()));
        // The on-screen chat: Calculator, full control, and a card for Notes.
        let (fx, mut c) = host("");
        let (dir, on_screen) = take_host(fx);
        let pi = fake_pi(dir.path());
        cx.update(|cx| {
            app.update(cx, |app, _| {
                app.adopt_client(pi);
                app.current_session_path = Some(dir.path().join("live.jsonl"));
                app.computer = Some(on_screen);
            })
        });
        grant_app(cx, &app, &mut c, "a", "Calculator");
        grant_full_control(cx, &app, &mut c);
        c.send(json!({"id": "n", "tool": "request_access", "params": {"apps": ["Notes"]}}));
        until(cx, &app, "the Notes card", |app, _| app.computer_access.is_some());
        cx.update(|cx| {
            let app = app.read(cx);
            let parked = app.lives.get(&parked_path).expect("parked");
            assert_eq!(parked.computer.as_ref().expect("its host").granted().len(), 1);
            assert!(parked.computer_access.is_some(), "its card waits on it");
            assert_eq!(app.pending_parks.len(), 1);
            let pending = &app.pending_parks[0];
            assert_eq!(pending.computer.as_ref().expect("its host").granted().len(), 1);
            assert!(app.computer_dock.granted());
        });

        settings_change(cx, &app, ComputerChange::Autonomous("app", false));

        let off = |id: &str| {
            json!({"id": id, "error": "cancelled", "message": crate::computer_use::wire::APP_CONTROL_OFF})
        };
        assert_eq!(c.recv().unwrap(), off("n"));
        assert_eq!(parked_c.recv().unwrap(), off("pn"));
        until(cx, &app, "the cards go", |app, _| {
            app.computer_access.is_none()
                && app.lives.get(&parked_path).is_some_and(|p| p.computer_access.is_none())
        });
        cx.update(|cx| {
            let app = app.read(cx);
            let live = app.computer.as_ref().expect("its host");
            assert!(live.granted().is_empty(), "the on-screen chat's apps went");
            assert!(live.full_control().is_some(), "full control stays");
            assert!(!app.computer_dock.granted());
            assert_eq!(app.computer_dock.full_control(), live.full_control());
            let parked = app.lives.get(&parked_path).expect("still parked");
            assert!(parked.computer.as_ref().expect("its host").granted().is_empty());
            assert!(!parked.computer_dock.granted());
            assert_eq!(parked.computer_dock.controlling(), None);
            let pending = &app.pending_parks[0];
            assert!(pending.computer.as_ref().expect("its host").granted().is_empty());
            assert!(!pending.computer_dock.granted());
            assert_eq!(app.computer_changes, vec![ComputerChange::Autonomous("app", false)]);
        });
        let typed = parked_c.call("t", "app_type", json!({"app": "TextEdit", "text": "x", "window": 7}));
        assert_eq!(typed["error"], "not_granted", "{typed}");
        let clicked = pending_c.call("k", "app_click", json!({"app": "Calculator", "x": 1, "y": 1, "window": 7}));
        assert_eq!(clicked["error"], "not_granted", "{clicked}");
        let shot = c.call("s", "screenshot", json!({}));
        assert!(shot.get("result").is_some(), "full control still acts: {shot}");
    }

    #[test]
    fn computer_cards_of_every_kind_name_themselves_in_the_parked_toast() {
        let card = |event| PendingComputerAccess::from_event(&event).expect("a card");
        let full = card(HostEvent::FullControl(FullControlEvent::Requested {
            request: "f".into(),
        }));
        assert_eq!((full.kind, full.request.as_str()), (CardKind::FullControl, "f"));
        assert_eq!(full.parked_notice("Fix the README"), "Fix the README wants full-screen control");
        let clip = card(HostEvent::ClipboardRequested { request: "c".into() });
        assert_eq!(clip.kind, CardKind::Clipboard);
        assert_eq!(clip.parked_notice("Notes"), "Notes wants to use the clipboard");
        assert!(full.apps.is_empty() && clip.apps.is_empty());
        assert!(
            PendingComputerAccess::from_event(&HostEvent::FullControl(FullControlEvent::Paused))
                .is_none(),
            "only requests raise cards"
        );
    }
}
