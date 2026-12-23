//! The app side of autonomous computer use: the relay socket the session's pi
//! extension connects to, the per-chat grant table, and the long-lived native
//! helper (`<helper> serve`) that resolves apps, captures and clicks.
//!
//! Threads: one accept thread, one reader per relay connection (at most one
//! live), one short-lived thread per relay request (they may wait on the
//! helper or on the user), and per helper process one writer (the only code
//! that touches its stdin, fed by an unbounded queue) and one reader (which
//! also reaps it). The UI only calls the non-blocking methods below and drains
//! [`HostEvent`]s on its heartbeat. The live window preview (its slot, the
//! stream policy and the action reports) is in `preview.rs`; it shares the
//! one state lock and the helper's writer queue.
//!
//! Locks: `Shared::state` is the one lock over all routing state, and it is
//! never held across blocking I/O: helper commands and cancels are pushed
//! onto the helper's unbounded queue under it (a push never blocks), and the
//! one FIFO keeps every command ahead of a cancel queued after it. The relay
//! writer has its own leaf `Mutex`, never held while taking `state` and never
//! taken with `state` held. The app-wide [`Locks`] map is the same kind of
//! leaf: claimed before and released after `state` sections, never inside
//! one (see `locks.rs`). No two locks are ever nested.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use serde_json::Value;

use super::preview::{self, Acted, Acting, Preview};
use super::screen::{self, EndReason, FullControlEvent, FullControlState, ScreenState};
use super::{
    peer, relay, wire, Action, AppIdentity, ErrorCode, Failure, Grants, HelperError, Locks,
    RelayCancel, RelayIn, RelayReply, SessionId,
};

/// A relay line longer than this ends the connection. Requests are small,
/// except `write_clipboard` (≤ 100 000 UTF-16 units, JSON-escaped).
const MAX_RELAY_LINE: u64 = 1024 * 1024;
/// A helper line longer than this ends the helper (screenshots are bounded).
const MAX_HELPER_LINE: u64 = 32 * 1024 * 1024;
/// Consecutive helper timeouts after which the helper is taken as stuck and
/// stopped; the next command starts a fresh one.
const STUCK_AFTER_TIMEOUTS: u32 = 3;
/// At most one helper restart per this long for a missing Screen Recording
/// or post-event grant, so a permission that is truly off doesn't respawn
/// the helper on every call.
const PERMISSION_RETIRE_EVERY: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum HostEvent {
    AccessRequested {
        request: String,
        apps: Vec<AppIdentity>,
    },
    AccessWithdrawn {
        request: String,
    },
    /// `request_access` came while app control is off: the card that offers
    /// to turn it on. Answered by [`ComputerUseHost::decline_app_control`] or,
    /// once the setting is written, [`ComputerUseHost::app_control_changed`].
    AppControlRequested {
        request: String,
    },
    Granted(Vec<AppIdentity>),
    Revoked(Vec<AppIdentity>),
    Failed(String),
    /// An app tool succeeded (after its grant re-check): what the dock draws.
    /// A full-control action has an empty `app` and its display as `window`.
    Acted(Acted),
    /// A tool is starting, and later has ended (whether or not it worked):
    /// what the activity badge and the agent's pointer draw.
    Acting(Acting),
    ActingEnded(u64),
    /// Full-screen control: its card, start, pause, resume and end.
    FullControl(FullControlEvent),
    /// The clipboard card for relay request `request`. A card withdrawn
    /// (timeout, cancel) is `AccessWithdrawn` with the same id, as is a
    /// full-control card.
    ClipboardRequested {
        request: String,
    },
}

/// One chat's grants as Settings lists them: read from the host's memory in
/// one short `state` section ([`ComputerUseHost::snapshot`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct GrantSnapshot {
    /// The granted apps, in grant order (`pid: None`: not running yet).
    pub apps: Vec<AppIdentity>,
    /// Full-screen control, while this chat holds it.
    pub full_control: Option<FullControlState>,
    /// Whether the clipboard is granted.
    pub clipboard: bool,
    /// Whether a card (apps, full control or the clipboard) is open.
    pub waiting: bool,
}

/// How a pending access card ended, sent to the request thread waiting on it.
pub(super) enum Answer {
    /// The apps granted, and (name, holder label) for each app another chat
    /// claimed while the card was open.
    Granted {
        granted: Vec<AppIdentity>,
        in_use: Vec<(String, String)>,
    },
    Denied,
    Cancelled,
    /// Withdrawn because Settings turned a switch off: `cancelled`, with
    /// this text saying which.
    Withdrawn(&'static str),
}

pub(super) struct PendingAccess {
    /// Empty for the card that offers to turn app control on.
    pub apps: Vec<AppIdentity>,
    pub answer: Sender<Answer>,
}

/// The last screenshot of one window: its frame (window points) and the
/// image's pixel size, so a click in image pixels can be scaled to points.
#[derive(Debug, Clone, Copy)]
pub(super) struct Shot {
    pub frame: [f64; 4],
    pub size: [f64; 2],
}

struct Relay {
    conn: u64,
    stream: UnixStream,
}

pub(super) struct Helper {
    gen: u64,
    pid: u32,
    /// The helper's command queue. Only its writer thread touches stdin.
    queue: Sender<Value>,
}

impl Helper {
    /// Stops the helper with SIGTERM. Dropping `self` drops its queue, so
    /// its writer closes stdin too. Called with `state` held, right after the
    /// helper was taken out of `state.helper`.
    fn stop(self) {
        // SAFETY: the helper's reader thread reaps it only after it has seen
        // `state.helper` cleared (in `helper_exited`, under the same lock the
        // caller holds), so the pid is still our unreaped child here and
        // cannot have been reused. SIGTERM has no memory-safety implications.
        unsafe { libc::kill(self.pid as libc::pid_t, libc::SIGTERM) };
    }
}

/// What a helper command is checked against before it is queued.
pub(super) enum Guard<'a> {
    /// The grant must permit the action (the same pid, a level that allows it).
    Act(&'a AppIdentity, Action),
    /// The grant must still exist with this pid (`None`: not running yet),
    /// at any level: `open_application`.
    Granted(&'a AppIdentity),
    /// Full-screen control must be active under screen-lock generation
    /// `gen`, and (`act`) not paused. Ending it voids the call.
    Screen { gen: u64, act: bool },
    /// The clipboard must be granted. Revoking it voids the call; `write`
    /// says which text the voided call gets.
    Clipboard { write: bool },
}

/// What a helper command acts on, so the matching revocation voids it.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum CallOn {
    Nothing,
    /// An app command; `acts`: it changes something (a click, typing, keys,
    /// a scroll, a drag, a menu, focus, a launch), so a revoke cut it off
    /// midway and it may have happened.
    App { bundle: String, acts: bool },
    Screen,
    /// A clipboard command; `true` for a write.
    Clipboard(bool),
}

/// Settings' answer for one autonomous capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Capability {
    On,
    /// The capability is off.
    Off,
    /// Computer use is off altogether (the master switch).
    MasterOff,
}

struct Call {
    gen: u64,
    on: CallOn,
    reply: Sender<Result<Value, Failure>>,
}

#[derive(Default)]
pub(super) struct State {
    bound_pid: Option<i32>,
    relay: Option<Relay>,
    next_conn: u64,
    pub grants: Grants,
    /// Bundle → the generation of this session's claim in the app-wide
    /// [`Locks`], beside its grant: written where the grant is recorded,
    /// moved to `unclaimed` where it is dropped.
    pub claims: HashMap<String, u64>,
    /// Claims of grants dropped by a `state` section, waiting to be released
    /// right after it (R1: never inside it). See [`Shared::settle`].
    unclaimed: Vec<(String, u64)>,
    /// Screen-lock generations dropped the same way.
    pub unclaimed_screen: Vec<u64>,
    /// Events a `state` section raised, emitted by [`Shared::settle`] after it.
    pub outbox: Vec<HostEvent>,
    /// Full-screen control and the clipboard grant.
    pub screen: ScreenState,
    /// Keyed by (bundle, window id).
    pub shots: HashMap<(String, u64), Shot>,
    /// The window each bundle was last screenshotted in.
    pub last_window: HashMap<String, u64>,
    /// The helper's element-table generation of the latest `app_ax_find`,
    /// keyed by (bundle, window id).
    pub elements: HashMap<(String, u64), u64>,
    /// The middle of each element of that `app_ax_find`, as a fraction of its
    /// window, by (generation, id). Only for drawing where an element click
    /// lands: the helper finds the element itself.
    pub element_points: HashMap<(u64, u64), [f32; 2]>,
    /// `app_batch` ids still running, registered before their thread starts
    /// so a cancel can never overtake them; `true` once cancelled.
    pub batches: HashMap<String, bool>,
    /// Pending access cards, keyed by the relay request id.
    pub access: HashMap<String, PendingAccess>,
    /// The person kept app control off when this chat asked.
    pub app_control_declined: bool,
    /// Relay request id → the helper command it is waiting on.
    pub inflight: HashMap<String, u64>,
    /// `request_access` ids still resolving, registered before their thread
    /// starts so a cancel can never overtake them; `true` once cancelled.
    pub resolving: HashMap<String, bool>,
    /// Every other relay request still running (`app_batch` and
    /// `computer_batch` are in `batches`), registered before its thread
    /// starts so a cancel read before its helper command is queued is never
    /// lost; `true` once cancelled or its relay closed.
    pub requests: HashMap<String, bool>,
    helper: Option<Helper>,
    next_helper_gen: u64,
    next_helper_id: u64,
    /// The last line the current (or most recent) helper wrote to stderr, with
    /// its gen. `serve` reports a startup refusal — no interactive desktop, not
    /// started by Orbit — only there, so without this an `internal` reply could
    /// not say why the helper never answered.
    helper_stderr: Option<(u64, String)>,
    calls: HashMap<u64, Call>,
    /// Consecutive commands of the current helper that got no reply in time.
    helper_timeouts: u32,
    /// When a helper was last retired for a missing permission.
    permission_retired: Option<Instant>,
    /// The live preview: slot, wanted switch, pin, the stream in flight.
    pub preview: Preview,
}

impl State {
    /// `internal`, plus the dead helper's last stderr line when it left one.
    /// That line is the only place `serve` reports a startup refusal, so it is
    /// what turns an opaque `internal` into a reason.
    fn internal_failure(&self) -> Failure {
        let latest = self
            .helper_stderr
            .as_ref()
            .filter(|(gen, _)| *gen == self.next_helper_gen);
        match latest {
            Some((_, line)) => Failure::with(
                ErrorCode::Internal,
                format!("The computer-use helper stopped before it could start: {line}"),
            ),
            None => ErrorCode::Internal.into(),
        }
    }

    /// Whether `request_access` `id` was cancelled (or forgotten because its
    /// relay closed) while it resolved.
    pub(super) fn resolve_cancelled(&self, id: &str) -> bool {
        !matches!(self.resolving.get(id), Some(false))
    }

    /// Whether batch `id` was cancelled (or forgotten because its relay
    /// closed) while it ran.
    pub(super) fn batch_cancelled(&self, id: &str) -> bool {
        !matches!(self.batches.get(id), Some(false))
    }

    pub(super) fn relay_is(&self, conn: u64) -> bool {
        self.relay.as_ref().is_some_and(|r| r.conn == conn)
    }

    /// Revokes every grant (full-screen control and the clipboard included)
    /// and forgets every screenshot; the preview stops (`Revoked`).
    pub(super) fn revoke_all(&mut self) -> Vec<AppIdentity> {
        // Full control first, without re-targeting the stream: the app
        // revocation below reconciles it once, with nothing left to stream.
        self.screen_take(EndReason::Revoked);
        self.screen_revoke_clipboard();
        self.void_calls(None);
        self.shots.clear();
        self.last_window.clear();
        self.elements.clear();
        let revoked = self.grants.revoke_all();
        self.unclaimed.extend(self.claims.drain());
        // No grant is left, so no stream target is either: nothing can
        // need a helper (a target needs a live grant's pid).
        let spawn = self.preview_revoked(None);
        debug_assert!(!spawn, "a stream target with no grant");
        revoked
    }

    /// Revokes every app grant and forgets their screenshots and element
    /// handles, voiding their in-flight commands; full-screen control and
    /// the clipboard stay (unlike [`Self::revoke_all`]). True in `.1` when
    /// the preview needs a helper started, as for [`Self::release`].
    #[must_use]
    pub(super) fn revoke_apps(&mut self) -> (Vec<AppIdentity>, bool) {
        self.void_calls(None);
        self.shots.clear();
        self.last_window.clear();
        self.elements.clear();
        let revoked = self.grants.revoke_all();
        self.unclaimed.extend(self.claims.drain());
        // Per app, not `preview_revoked(None)`: that would stop a
        // full-control display stream too.
        let mut spawn = false;
        for app in &revoked {
            spawn |= self.preview_revoked(Some(&app.bundle));
        }
        (revoked, spawn)
    }

    /// The running helper's generation, if one is running.
    pub(super) fn helper_gen(&self) -> Option<u64> {
        self.helper.as_ref().map(|h| h.gen)
    }

    /// Queues a fire-and-forget command on the running helper: it gets an
    /// id but no `calls` entry, so its reply is dropped by the reader. Never
    /// blocks. False when no helper is running.
    pub(super) fn helper_send(&mut self, mut cmd: Value) -> bool {
        self.next_helper_id += 1;
        cmd["id"] = Value::from(self.next_helper_id);
        self.helper
            .as_ref()
            .is_some_and(|h| h.queue.send(cmd).is_ok())
    }

    /// Queues `cancel` for helper command `target` behind everything already
    /// queued, so it can never overtake its target. Never blocks; no reply is
    /// expected (the target itself is answered `cancelled`).
    fn send_cancel(&mut self, target: u64) {
        self.next_helper_id += 1;
        let id = self.next_helper_id;
        if let Some(helper) = &self.helper {
            let _ = helper
                .queue
                .send(serde_json::json!({"id": id, "cmd": "cancel", "target": target}));
        }
    }

    /// Voids every in-flight app command on `bundle` (all of them for
    /// `None`) and queues a helper cancel for each: an observing one answers
    /// `not_granted`, an acting one `cancelled` with [`super::wire::APP_ENDED_MIDWAY`]
    /// (it may have happened).
    fn void_calls(&mut self, bundle: Option<&str>) {
        let on_app = |on: &CallOn, acting: bool| match on {
            CallOn::App { bundle: b, acts } => {
                *acts == acting && bundle.is_none_or(|want| want == b)
            }
            _ => false,
        };
        self.void_where(ErrorCode::NotGranted.into(), |on| on_app(on, false));
        self.void_where(app_ended_midway(), |on| on_app(on, true));
    }

    /// Answers `error` to every in-flight command whose target matches and
    /// queues a helper cancel for each.
    pub(super) fn void_where(&mut self, error: Failure, hit: impl Fn(&CallOn) -> bool) {
        let ids: Vec<u64> = self
            .calls
            .iter()
            .filter(|(_, c)| hit(&c.on))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            if let Some(call) = self.calls.remove(&id) {
                let _ = call.reply.send(Err(error.clone()));
                self.send_cancel(id);
            }
        }
    }

    /// Releases one bundle's grant and its screenshots. True when the
    /// preview moved to another app's window and needs a helper started:
    /// the caller runs [`Shared::preview_start_helper`] off the lock.
    #[must_use]
    pub(super) fn release(&mut self, bundle: &str) -> bool {
        self.void_calls(Some(bundle));
        self.shots.retain(|(b, _), _| b != bundle);
        self.elements.retain(|(b, _), _| b != bundle);
        self.last_window.remove(bundle);
        self.grants.release(bundle);
        if let Some(gen) = self.claims.remove(bundle) {
            self.unclaimed.push((bundle.to_owned(), gen));
        }
        self.preview_revoked(Some(bundle))
    }

    /// Helper `gen` answered `permission_screen` / `permission_events`.
    /// macOS usually applies a Screen Recording or Input Monitoring grant
    /// only to a new process, so a long-lived helper keeps refusing after
    /// the person allowed it: retire it so the next command spawns a fresh
    /// one. Unlike the watchdog this ends nothing: grants, the clipboard and
    /// screenshots stay (element handles are the old helper's and go). Not
    /// while full control runs (it can't without Screen Recording anyway,
    /// and its tap is this helper's), not while the helper has other
    /// commands in flight, and at most once per
    /// [`PERMISSION_RETIRE_EVERY`]. True when it was retired. Never blocks.
    fn retire_for_permission(&mut self, gen: u64, now: Instant) -> bool {
        if self.helper.as_ref().map(|h| h.gen) != Some(gen)
            || self.screen.controlling()
            || self.calls.values().any(|c| c.gen == gen)
            || self
                .permission_retired
                .is_some_and(|at| now.duration_since(at) < PERMISSION_RETIRE_EVERY)
        {
            return false;
        }
        self.permission_retired = Some(now);
        if let Some(helper) = self.helper.take() {
            helper.stop();
        }
        // `helper_exited` will see another generation and return early, so
        // nothing is revoked.
        self.elements.clear();
        true
    }

    /// Helper command `gen` got no reply in time. After
    /// [`STUCK_AFTER_TIMEOUTS`] in a row the helper is stopped and its other
    /// in-flight commands are answered `timeout`; the next command spawns a
    /// fresh helper. Grants stay: the apps did not change. Element handles
    /// do not: the new helper's element table starts its generations over,
    /// so an old `3:0` could name a different element of a later find.
    /// Screenshots stay: their window ids and frames are the system's, not
    /// the helper's. Never blocks.
    fn helper_timed_out(&mut self, gen: u64) {
        if self.helper.as_ref().map(|h| h.gen) != Some(gen) {
            return;
        }
        self.helper_timeouts += 1;
        if self.helper_timeouts < STUCK_AFTER_TIMEOUTS {
            return;
        }
        self.helper_timeouts = 0;
        if let Some(helper) = self.helper.take() {
            helper.stop();
        }
        // `helper_exited` will see another generation and return early, so
        // the stopped helper's handles are forgotten here.
        self.elements.clear();
        let ids: Vec<u64> = self
            .calls
            .iter()
            .filter(|(_, c)| c.gen == gen)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            if let Some(call) = self.calls.remove(&id) {
                let _ = call.reply.send(Err(ErrorCode::Timeout.into()));
            }
        }
        // Full control watched through that helper's tap: it ends (the
        // caller settles, releasing the screen claim).
        self.screen_take(EndReason::HelperExited);
        eprintln!(
            "[orbit] the computer-use helper stopped answering; it was stopped and will restart"
        );
    }
}

pub(super) struct Shared {
    state: Mutex<State>,
    events: Sender<HostEvent>,
    helper_path: PathBuf,
    shutdown: AtomicBool,
    /// Whether a refused connection has been logged (once per host).
    refusal_logged: AtomicBool,
    /// How long one helper command may take, in milliseconds.
    helper_timeout_ms: AtomicU64,
    /// How long a full-control or clipboard card waits, in milliseconds.
    card_timeout_ms: AtomicU64,
    /// Tests only: the master switch and the policy's `autonomous`
    /// capabilities, instead of the policy file.
    #[cfg(test)]
    test_capabilities: Mutex<(bool, Vec<&'static str>)>,
    /// The app-wide lock map, shared with every other session's host. Never
    /// taken with `state` held.
    pub locks: Locks,
    /// This host's identity in `locks`.
    pub session: SessionId,
}

impl Shared {
    pub(super) fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// How long a full-control or clipboard card waits for the person.
    pub(super) fn card_timeout(&self) -> Duration {
        Duration::from_millis(self.card_timeout_ms.load(Ordering::Relaxed))
    }

    /// Whether Settings has computer use on and autonomous capability `cap`
    /// with it. Reads the policy file: never call with `state` held. An
    /// unreadable policy is off.
    pub(super) fn capability(&self, cap: &str) -> Capability {
        #[cfg(test)]
        let (enabled, on) = {
            let policy = self
                .test_capabilities
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            (policy.0, policy.1.contains(&cap))
        };
        #[cfg(not(test))]
        let (enabled, on) = match crate::computer_permissions::ComputerPermissions::load() {
            Ok(policy) => (policy.enabled(), policy.autonomous_enabled(cap)),
            Err(_) => (true, false),
        };
        match (enabled, on) {
            (false, _) => Capability::MasterOff,
            (true, false) => Capability::Off,
            (true, true) => Capability::On,
        }
    }

    pub(super) fn shutting_down(&self) -> bool {
        self.shutdown.load(Ordering::SeqCst)
    }

    pub(super) fn emit(&self, event: HostEvent) {
        let _ = self.events.send(event);
    }

    /// Grants `revoked` were dropped (in a `state` section that has ended):
    /// the claims that section set aside are released and the UI is told.
    /// Never call with `state` held.
    pub(super) fn revoked(&self, revoked: Vec<AppIdentity>) {
        self.settle();
        if !revoked.is_empty() {
            self.emit(HostEvent::Revoked(revoked));
        }
    }

    /// Ends the grant `app` names (bundle id exactly, or app name) and
    /// returns it: its in-flight commands are voided (an observation
    /// `not_granted`, an action `cancelled` with [`super::wire::APP_ENDED_MIDWAY`]),
    /// its screenshots forgotten, its claim released by the generation read
    /// here, `Revoked` emitted and the preview moved on. The one path behind
    /// the model's `app_release` and Settings' Revoke. Never blocks; never
    /// call with `state` held.
    pub(super) fn release_app(self: &Arc<Self>, app: &str) -> Option<AppIdentity> {
        let mut st = self.lock();
        let grant = st
            .grants
            .list()
            .into_iter()
            .find(|g| g.bundle == app || g.name == app)?;
        let spawn = st.release(&grant.bundle);
        drop(st);
        self.revoked(vec![grant.clone()]);
        if spawn {
            self.preview_start_helper();
        }
        Some(grant)
    }

    /// After a `state` section has ended: emits the events it raised and
    /// releases the claims it set aside (apps and the screen, each by the
    /// generation read there). Never call with `state` held (R1).
    pub(super) fn settle(&self) {
        let (apps, screens) = {
            let mut st = self.lock();
            // Emitted under the lock (a send never blocks), so two threads
            // settling at once can never reorder them.
            for event in st.outbox.drain(..) {
                self.emit(event);
            }
            (
                std::mem::take(&mut st.unclaimed),
                std::mem::take(&mut st.unclaimed_screen),
            )
        };
        if !apps.is_empty() {
            self.locks.release_apps(self.session, &apps);
        }
        for gen in screens {
            self.locks.release_screen(self.session, gen);
        }
    }

    /// Sends one command to the helper (spawning it on first use) and waits
    /// for its reply. `relay_id` lets a relay cancel reach the command.
    ///
    /// With `guard`, the grant is checked under the same lock that registers
    /// and queues the call, so a revoke either comes first (`not_granted`,
    /// nothing sent) or voids the call and queues its cancel behind it.
    pub(super) fn helper_call(
        self: &Arc<Self>,
        relay_id: Option<&str>,
        guard: Option<Guard<'_>>,
        cmd: Value,
    ) -> Result<Value, ErrorCode> {
        self.helper_call_full(relay_id, guard, cmd)
            .map_err(|f| f.code)
    }

    /// [`Self::helper_call`], keeping the model text a helper `detail` or a
    /// guard gives (full-screen control, the clipboard).
    pub(super) fn helper_call_full(
        self: &Arc<Self>,
        relay_id: Option<&str>,
        guard: Option<Guard<'_>>,
        mut cmd: Value,
    ) -> Result<Value, Failure> {
        self.ensure_helper()?;
        // An app this chat claimed while another chat's full-control action
        // was in flight (its `held` list read before the claim): act only
        // once that action is done. Outside `state` (R1).
        let acting_on = match &guard {
            Some(Guard::Act(app, action)) if *action != Action::Observe => Some(&app.bundle),
            Some(Guard::Granted(app)) => Some(&app.bundle),
            _ => None,
        };
        if let Some(bundle) = acting_on {
            let timeout = Duration::from_millis(self.helper_timeout_ms.load(Ordering::Relaxed));
            self.locks
                .wait_for_screen_actions(self.session, bundle, timeout)
                .map_err(|chat| Failure::with(ErrorCode::InUse, wire::screen_in_use(&chat)))?;
        }
        let (tx, rx) = mpsc::channel();
        let on = match &guard {
            Some(Guard::Act(app, action)) => CallOn::App {
                bundle: app.bundle.clone(),
                acts: *action != Action::Observe,
            },
            // Opening launches the app.
            Some(Guard::Granted(app)) => CallOn::App {
                bundle: app.bundle.clone(),
                acts: true,
            },
            Some(Guard::Screen { .. }) => CallOn::Screen,
            Some(Guard::Clipboard { write }) => CallOn::Clipboard(*write),
            None => CallOn::Nothing,
        };
        let (id, gen) = {
            let mut st = self.lock();
            match guard {
                Some(Guard::Act(app, action)) => {
                    st.grants
                        .check(&app.bundle, app.pid, action)
                        .map_err(|_| ErrorCode::NotGranted)?;
                }
                Some(Guard::Granted(app)) => {
                    if st.grants.get(&app.bundle).is_none_or(|g| g.pid != app.pid) {
                        return Err(ErrorCode::NotGranted.into());
                    }
                }
                Some(Guard::Screen { gen, act }) => st.screen.check(gen, act)?,
                Some(Guard::Clipboard { .. }) => st.screen.check_clipboard()?,
                None => {}
            }
            // A batch cancelled between its steps queues nothing more.
            // So does a request cancelled before its command was queued:
            // checked in the same section that registers `inflight`, so a
            // cancel is either seen here or finds the command there.
            if relay_id.is_some_and(|rid| {
                st.batches.get(rid) == Some(&true) || st.requests.get(rid) == Some(&true)
            }) {
                return Err(ErrorCode::Cancelled.into());
            }
            // The helper may have exited since `ensure_helper`.
            let Some(gen) = st.helper.as_ref().map(|h| h.gen) else {
                return Err(st.internal_failure());
            };
            st.next_helper_id += 1;
            let id = st.next_helper_id;
            cmd["id"] = Value::from(id);
            let queued = st
                .helper
                .as_ref()
                .is_some_and(|h| h.queue.send(cmd).is_ok());
            if !queued {
                return Err(ErrorCode::Internal.into());
            }
            st.calls.insert(id, Call { gen, on, reply: tx });
            if let Some(rid) = relay_id {
                st.inflight.insert(rid.to_owned(), id);
            }
            (id, gen)
        };
        let timeout = Duration::from_millis(self.helper_timeout_ms.load(Ordering::Relaxed));
        let outcome = match rx.recv_timeout(timeout) {
            Ok(outcome) => outcome,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let mut st = self.lock();
                // Answered (or voided) in the instant the wait gave up.
                if let Ok(outcome) = rx.try_recv() {
                    outcome
                } else {
                    st.send_cancel(id);
                    st.helper_timed_out(gen);
                    Err(ErrorCode::Timeout.into())
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(ErrorCode::Internal.into()),
        };
        let mut st = self.lock();
        st.calls.remove(&id);
        if let Some(rid) = relay_id {
            if st.inflight.get(rid) == Some(&id) {
                st.inflight.remove(rid);
            }
        }
        let retired = matches!(
            &outcome,
            Err(f) if matches!(f.code, ErrorCode::PermissionScreen | ErrorCode::PermissionEvents)
        ) && st.retire_for_permission(gen, Instant::now());
        drop(st);
        if retired {
            // A preview stream died with that helper: start it again on the next.
            self.preview_sync();
        }
        if matches!(&outcome, Err(f) if f.code == ErrorCode::Timeout) {
            // The watchdog may have replaced the helper (ending full
            // control): its claim goes, and a wanted stream is started again
            // on the next one.
            self.settle();
            self.preview_sync();
        }
        outcome
    }

    /// Forwards a relay cancel: withdraws a pending access card, or cancels
    /// the helper command the request is waiting on. Unknown ids are ignored.
    pub(super) fn cancel(&self, relay_id: &str) {
        let mut st = self.lock();
        if st.screen_withdraw_card(relay_id) {
            drop(st);
            self.emit(HostEvent::AccessWithdrawn {
                request: relay_id.to_owned(),
            });
            self.settle();
            return;
        }
        if let Some(pending) = st.access.remove(relay_id) {
            let _ = pending.answer.send(Answer::Cancelled);
            self.emit(HostEvent::AccessWithdrawn {
                request: relay_id.to_owned(),
            });
            return;
        }
        if let Some(cancelled) = st.resolving.get_mut(relay_id) {
            *cancelled = true;
        }
        if let Some(cancelled) = st.batches.get_mut(relay_id) {
            *cancelled = true;
        }
        if let Some(cancelled) = st.requests.get_mut(relay_id) {
            *cancelled = true;
        }
        if let Some(&target) = st.inflight.get(relay_id) {
            st.send_cancel(target);
        }
    }

    /// Starts `<helper> serve` unless one is running. The process is spawned
    /// without `state` held; if another thread installed a helper meanwhile
    /// (or the host is shutting down), the new one is stopped.
    fn ensure_helper(self: &Arc<Self>) -> Result<(), ErrorCode> {
        self.start_helper().map_err(|e| {
            self.emit(HostEvent::Failed(format!(
                "Could not start the computer-use helper: {e}"
            )));
            ErrorCode::Internal
        })
    }

    /// [`Self::ensure_helper`] without the `Failed` event (the preview's
    /// own start must never raise one).
    pub(super) fn start_helper(self: &Arc<Self>) -> anyhow::Result<()> {
        let gen = {
            let mut st = self.lock();
            if st.helper.is_some() {
                return Ok(());
            }
            st.next_helper_gen += 1;
            st.next_helper_gen
        };
        let helper = self.spawn_helper(gen)?;
        let mut st = self.lock();
        if st.helper.is_none() && !self.shutdown.load(Ordering::SeqCst) {
            st.helper = Some(helper);
            st.helper_timeouts = 0;
        }
        // Otherwise dropping `helper` drops its queue: the writer closes
        // stdin, the helper exits on EOF and its reader reaps it.
        Ok(())
    }

    /// Spawns `<helper> serve` with its writer and reader threads. Never
    /// called with `state` held.
    fn spawn_helper(self: &Arc<Self>, gen: u64) -> anyhow::Result<Helper> {
        let mut command = Command::new(&self.helper_path);
        command
            .arg("serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        orbit_rpc::isolate_descriptors(&mut command);
        let mut child = command
            .spawn()
            .with_context(|| format!("spawn {}", self.helper_path.display()))?;
        let (Some(stdin), Some(stdout), Some(stderr)) = (
            child.stdin.take(),
            child.stdout.take(),
            child.stderr.take(),
        ) else {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("helper pipes missing");
        };
        let (queue, commands) = mpsc::channel::<Value>();
        let writer = std::thread::Builder::new()
            .name("computer-use-helper-in".into())
            .spawn(move || helper_writer(stdin, commands));
        if let Err(e) = writer {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e).context("helper writer thread");
        }
        let shared = self.clone();
        let errors = std::thread::Builder::new()
            .name("computer-use-helper-err".into())
            .spawn(move || helper_stderr(shared, gen, stderr));
        if let Err(e) = errors {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e).context("helper stderr thread");
        }
        let pid = child.id();
        let shared = self.clone();
        let reader = std::thread::Builder::new()
            .name("computer-use-helper-out".into())
            .spawn(move || helper_reader(shared, gen, child, stdout));
        if let Err(e) = reader {
            // The closure (and the Child in it) is gone; stop the process.
            // SAFETY: `pid` is our own unreaped child, so it cannot have been
            // reused; SIGKILL on it has no memory-safety implications.
            unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
            return Err(e).context("helper reader thread");
        }
        Ok(Helper { gen, pid, queue })
    }

    /// The helper `gen` closed its stdout: fail its pending commands and
    /// revoke every grant (the session's eyes and hands are gone).
    fn helper_exited(&self, gen: u64) {
        let mut st = self.lock();
        if st.helper.as_ref().map(|h| h.gen) != Some(gen) {
            return;
        }
        st.helper = None;
        let ids: Vec<u64> = st
            .calls
            .iter()
            .filter(|(_, c)| c.gen == gen)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            if let Some(call) = st.calls.remove(&id) {
                let _ = call.reply.send(Err(st.internal_failure()));
            }
        }
        // Before `revoke_all`, so full control ends for the reason it did.
        st.screen_take(EndReason::HelperExited);
        let revoked = st.revoke_all();
        drop(st);
        if !self.shutdown.load(Ordering::SeqCst) {
            self.emit(HostEvent::Failed(
                "The computer-use helper stopped.".to_owned(),
            ));
        }
        self.revoked(revoked);
    }

    /// The relay connection `conn` closed: withdraw its cards, cancel its
    /// helper commands and revoke every grant.
    fn relay_closed(&self, conn: u64) {
        let mut st = self.lock();
        if !st.relay_is(conn) {
            return;
        }
        st.relay = None;
        // pi closes it when it moves to another chat, whose answer may differ.
        st.app_control_declined = false;
        st.resolving.clear();
        st.batches.clear();
        for cancelled in st.requests.values_mut() {
            *cancelled = true;
        }
        let mut withdrawn: Vec<String> = st.access.keys().cloned().collect();
        for (_, pending) in st.access.drain() {
            let _ = pending.answer.send(Answer::Cancelled);
        }
        withdrawn.extend(st.screen_withdraw_all_cards());
        let targets: Vec<u64> = st.inflight.drain().map(|(_, id)| id).collect();
        // App commands are voided (and cancelled) by `revoke_all`; cancel the
        // rest (resolves) here.
        let revoked = st.revoke_all();
        for target in targets {
            if st.calls.contains_key(&target) {
                st.send_cancel(target);
            }
        }
        drop(st);
        for request in withdrawn {
            self.emit(HostEvent::AccessWithdrawn { request });
        }
        self.revoked(revoked);
    }
}

/// An acting app command cut off by a revoke: it may have happened.
pub(super) fn app_ended_midway() -> Failure {
    Failure::with(ErrorCode::Cancelled, super::wire::APP_ENDED_MIDWAY)
}

/// Serves the relay socket and owns the session's grants.
pub(crate) struct ComputerUseHost {
    socket: PathBuf,
    pub(super) shared: Arc<Shared>,
    events: Receiver<HostEvent>,
}

impl ComputerUseHost {
    /// A host whose relay socket under `~/.orbit-pi/run/` is bound off the
    /// calling thread (see [`Self::start_deferred`]). `locks` is the
    /// app-wide map shared by every session's host.
    pub(crate) fn start(helper: PathBuf, locks: Locks) -> anyhow::Result<Self> {
        let home = crate::platform::home_dir_opt()
            .filter(|home| home.is_absolute())
            .context("no absolute home directory")?;
        Self::start_deferred(&home.join(".orbit-pi").join("run"), helper, locks)
    }

    /// Binds `cu-<16 hex>.sock` (0600) in `run_dir` (made 0700) before
    /// returning, and starts accepting. The helper is spawned lazily, on the
    /// first command. Tests use it to talk to the socket at once.
    #[cfg(test)]
    pub(crate) fn start_in(run_dir: &Path, helper: PathBuf, locks: Locks) -> anyhow::Result<Self> {
        let socket = run_dir.join(format!("cu-{}.sock", random_hex()));
        let listener = bind_socket(run_dir, &socket)?;
        let host = Self::new(socket, helper, locks);
        let accept = host.shared.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("computer-use-accept".into())
            .spawn(move || accept_loop(accept, listener))
        {
            // Dropping `host` removes the socket.
            drop(host);
            return Err(e.into());
        }
        Ok(host)
    }

    /// For the UI thread, which spawns the pi right after: only the socket
    /// path is chosen here (no file or socket I/O). A thread of its own makes
    /// `run_dir`, sweeps stale sockets, binds and then accepts. The pi's
    /// extension connects lazily and again on its next call, so a bind that
    /// lands a moment after pi starts is never seen; one that fails leaves
    /// the path unbound and the session's app tools report computer use
    /// stopped.
    pub(crate) fn start_deferred(
        run_dir: &Path,
        helper: PathBuf,
        locks: Locks,
    ) -> anyhow::Result<Self> {
        let socket = run_dir.join(format!("cu-{}.sock", random_hex()));
        let host = Self::new(socket.clone(), helper, locks);
        let accept = host.shared.clone();
        let run_dir = run_dir.to_owned();
        std::thread::Builder::new()
            .name("computer-use-accept".into())
            .spawn(move || match bind_socket(&run_dir, &socket) {
                // Dropped while binding: the drop found no socket to remove.
                Ok(_) if accept.shutting_down() => {
                    let _ = std::fs::remove_file(&socket);
                }
                Ok(listener) => accept_loop(accept, listener),
                Err(err) => eprintln!("[orbit] app control off for this session: {err:#}"),
            })
            .context("computer-use accept thread")?;
        Ok(host)
    }

    fn new(socket: PathBuf, helper: PathBuf, locks: Locks) -> Self {
        let (events_tx, events) = mpsc::channel();
        let shared = Arc::new(Shared {
            state: Mutex::new(State::default()),
            events: events_tx,
            helper_path: helper,
            shutdown: AtomicBool::new(false),
            refusal_logged: AtomicBool::new(false),
            helper_timeout_ms: AtomicU64::new(relay::HELPER_TIMEOUT.as_millis() as u64),
            card_timeout_ms: AtomicU64::new(relay::ACCESS_TIMEOUT.as_millis() as u64),
            #[cfg(test)]
            test_capabilities: Mutex::new((true, vec!["app", "clipboard"])),
            locks,
            session: SessionId::next(),
        });
        Self {
            socket,
            shared,
            events,
        }
    }

    pub(crate) fn socket_path(&self) -> &Path {
        &self.socket
    }

    /// Admits connections from process `pid` (the session's pi) only.
    pub(crate) fn bind_peer(&self, pid: u32) {
        self.shared.lock().bound_pid = i32::try_from(pid).ok();
    }

    /// The chat's title, which another chat's refusal names. Cheap: call it
    /// on every heartbeat so a rename follows.
    pub(crate) fn set_label(&self, label: &str) {
        self.shared.locks.set_label(self.shared.session, label);
    }

    pub(crate) fn drain(&self) -> Vec<HostEvent> {
        self.events.try_iter().collect()
    }

    /// The user's answer to the access card for relay request `request`.
    ///
    /// Allowing claims each app in the app-wide lock map first (outside the
    /// `state` lock); an app another chat claimed while the card was open is
    /// reported `in_use` instead of granted. A card withdrawn meanwhile gives
    /// back the claims this answer made.
    pub(crate) fn answer_access(&self, request: &str, allow: bool) {
        let shared = &self.shared;
        let apps = {
            let mut st = shared.lock();
            if !allow {
                if let Some(pending) = st.access.remove(request) {
                    let _ = pending.answer.send(Answer::Denied);
                }
                return;
            }
            let Some(pending) = st.access.get(request) else {
                return;
            };
            pending.apps.clone()
        };
        let mut claimed = Vec::new();
        let mut in_use = Vec::new();
        for app in apps {
            match shared.locks.claim_app(shared.session, &app.bundle) {
                Ok(gen) => claimed.push((app, gen)),
                Err(label) => in_use.push((app.name, label)),
            }
        }
        self.settle_access(request, claimed, in_use);
    }

    /// The second half of an allowed answer, once the apps are claimed:
    /// records the grants with their claims' generations, or (the card was
    /// withdrawn meanwhile) keeps a claim only where its app is still
    /// granted and hands the rest back. Never holds `state` and `Locks`
    /// together.
    fn settle_access(
        &self,
        request: &str,
        claimed: Vec<(AppIdentity, u64)>,
        in_use: Vec<(String, String)>,
    ) {
        let shared = &self.shared;
        let mut st = shared.lock();
        let Some(pending) = st.access.remove(request) else {
            // Withdrawn meanwhile. A claim of an app this session still has
            // granted is now that grant's claim (it replaced the older
            // generation); every other claim goes back.
            let mut give_back = Vec::new();
            for (app, gen) in claimed {
                if st.grants.get(&app.bundle).is_some() {
                    st.claims.insert(app.bundle, gen);
                } else {
                    give_back.push((app.bundle, gen));
                }
            }
            drop(st);
            shared.locks.release_apps(shared.session, &give_back);
            return;
        };
        let mut granted = Vec::with_capacity(claimed.len());
        for (app, gen) in claimed {
            st.grants.grant(app.clone());
            st.claims.insert(app.bundle.clone(), gen);
            granted.push(app);
        }
        drop(st);
        if !granted.is_empty() {
            shared.emit(HostEvent::Granted(granted.clone()));
        }
        let _ = pending.answer.send(Answer::Granted { granted, in_use });
    }

    /// Stop and the relay gone: ends every grant (the apps, full-screen
    /// control and the clipboard), voids in-flight helper commands (an
    /// observation `not_granted`; an app action `cancelled` with
    /// [`super::wire::APP_ENDED_MIDWAY`], a full-control action or clipboard write
    /// `cancelled` with its own midway text) and stops the preview stream
    /// (`Revoked`). Never blocks.
    pub(crate) fn revoke_all(&self) {
        let revoked = self.shared.lock().revoke_all();
        self.shared.revoked(revoked);
    }

    /// Settings turned app control off: every app grant ends now (an
    /// in-flight observation answers `not_granted`, an action `cancelled`
    /// with [`super::wire::APP_ENDED_MIDWAY`]; claims are released, `Revoked` is
    /// emitted); full-screen control and the clipboard stay. Never blocks.
    pub(crate) fn revoke_apps(&self) {
        let (revoked, spawn) = self.shared.lock().revoke_apps();
        self.shared.revoked(revoked);
        if spawn {
            self.shared.preview_start_helper();
        }
    }

    /// Settings' Revoke for one app of this chat: the same path as the
    /// model's `app_release`. True when a grant ended. Never blocks.
    pub(crate) fn revoke_app(&self, bundle: &str) -> bool {
        self.shared.release_app(bundle).is_some()
    }

    /// Settings turned app control (`master_off`: computer use altogether)
    /// off: an open `request_access` card is withdrawn (its request answers
    /// `cancelled` with the text naming that switch, the UI gets
    /// `AccessWithdrawn`; a claim an Allow made meanwhile goes back in
    /// `settle_access`), and a request still resolving its apps is cancelled
    /// before it can raise one. Full-control and clipboard cards are
    /// [`Self::withdraw_cards`]'. Never blocks.
    pub(crate) fn withdraw_app_cards(&self, master_off: bool) {
        let why = if master_off {
            super::wire::COMPUTER_USE_OFF
        } else {
            super::wire::APP_CONTROL_OFF
        };
        {
            let mut st = self.shared.lock();
            for cancelled in st.resolving.values_mut() {
                *cancelled = true;
            }
            let pending: Vec<(String, PendingAccess)> = st.access.drain().collect();
            for (request, pending) in pending {
                let _ = pending.answer.send(Answer::Withdrawn(why));
                st.outbox.push(HostEvent::AccessWithdrawn { request });
            }
        }
        self.shared.settle();
    }

    /// The person kept app control off on the card `request` raised.
    pub(crate) fn decline_app_control(&self, request: &str) {
        let pending = self.shared.lock().access.remove(request);
        if let Some(pending) = pending {
            let _ = pending.answer.send(Answer::Denied);
        }
    }

    /// The app control setting was written (or failed to be): a request
    /// waiting for it reads the setting again and goes on, or says it is still
    /// off, and its card goes. Never blocks.
    pub(crate) fn app_control_changed(&self) {
        let waiting: Vec<PendingAccess> = {
            let mut st = self.shared.lock();
            let waiting: Vec<String> = st
                .access
                .iter()
                .filter(|(_, pending)| pending.apps.is_empty())
                .map(|(request, _)| request.clone())
                .collect();
            waiting
                .into_iter()
                .filter_map(|request| {
                    let pending = st.access.remove(&request)?;
                    st.outbox.push(HostEvent::AccessWithdrawn { request });
                    Some(pending)
                })
                .collect()
        };
        // The card goes before its request goes on: the app's card has the same
        // request id, and a withdrawal after it would take that one away.
        self.shared.settle();
        for pending in waiting {
            let _ = pending.answer.send(Answer::Granted {
                granted: Vec::new(),
                in_use: Vec::new(),
            });
        }
    }

    /// This chat's grants and whether a card is open, for Settings. One
    /// short `state` section; no helper I/O, never blocks.
    pub(crate) fn snapshot(&self) -> GrantSnapshot {
        let st = self.shared.lock();
        GrantSnapshot {
            apps: st.grants.list(),
            full_control: st.screen.state(),
            clipboard: st.screen.clipboard(),
            waiting: !st.access.is_empty() || st.screen.card_open(),
        }
    }

    /// Shortens the full-control and clipboard card timeout (tests only).
    #[cfg(test)]
    pub(crate) fn set_card_timeout(&self, timeout: Duration) {
        self.shared
            .card_timeout_ms
            .store(timeout.as_millis() as u64, Ordering::Relaxed);
    }

    /// The `autonomous` capabilities Settings has on (tests only).
    #[cfg(test)]
    pub(crate) fn set_capabilities(&self, caps: Vec<&'static str>) {
        self.shared
            .test_capabilities
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .1 = caps;
    }

    /// Settings' master switch (tests only).
    #[cfg(test)]
    pub(crate) fn set_computer_use_enabled(&self, enabled: bool) {
        self.shared
            .test_capabilities
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .0 = enabled;
    }

    /// Shortens the helper timeout (tests only).
    #[cfg(test)]
    pub(crate) fn set_helper_timeout(&self, timeout: Duration) {
        self.shared
            .helper_timeout_ms
            .store(timeout.as_millis() as u64, Ordering::Relaxed);
    }

    pub(crate) fn granted(&self) -> Vec<AppIdentity> {
        self.shared.lock().grants.list()
    }
}

impl Drop for ComputerUseHost {
    fn drop(&mut self) {
        self.shared.shutdown.store(true, Ordering::SeqCst);
        {
            let mut st = self.shared.lock();
            if let Some(helper) = st.helper.take() {
                helper.stop();
            }
            if let Some(relay) = st.relay.take() {
                let _ = relay.stream.shutdown(std::net::Shutdown::Both);
            }
            for (_, pending) in st.access.drain() {
                let _ = pending.answer.send(Answer::Cancelled);
            }
            for (_, call) in st.calls.drain() {
                let _ = call.reply.send(Err(ErrorCode::Cancelled.into()));
            }
            st.screen_withdraw_all_cards();
        }
        // After the `state` section: every claim of this session goes.
        self.shared.locks.release_all(self.shared.session);
        // Wake the accept thread so it sees `shutdown` and drops the listener.
        let _ = UnixStream::connect(&self.socket);
        let _ = std::fs::remove_file(&self.socket);
    }
}

/// Removes `cu-*.sock` sockets in `run_dir` that nothing listens on any more
/// (left behind when a host's `Drop` never ran: a crash, a kill). Only a
/// socket whose connect is refused (`ECONNREFUSED`) goes; a live one, a
/// non-socket and every other name are left alone.
fn remove_stale_sockets(run_dir: &Path) {
    use std::os::unix::fs::FileTypeExt;
    let Ok(entries) = std::fs::read_dir(run_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !(name.starts_with("cu-") && name.ends_with(".sock")) {
            continue;
        }
        if !entry.file_type().is_ok_and(|kind| kind.is_socket()) {
            continue;
        }
        let path = entry.path();
        if let Err(err) = UnixStream::connect(&path) {
            if err.kind() == std::io::ErrorKind::ConnectionRefused {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

fn accept_loop(shared: Arc<Shared>, listener: UnixListener) {
    for stream in listener.incoming() {
        if shared.shutdown.load(Ordering::SeqCst) {
            break;
        }
        match stream {
            Ok(stream) => admit(&shared, stream),
            // Out of descriptors and the like: back off instead of spinning.
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    }
}

/// Admits the bound peer's one connection; anyone else is closed unanswered.
fn admit(shared: &Arc<Shared>, stream: UnixStream) {
    let refuse = |stream: UnixStream| {
        let _ = stream.shutdown(std::net::Shutdown::Both);
    };
    let Ok(pid) = peer::peer_pid(&stream) else {
        return refuse(stream);
    };
    let (Ok(reader), Ok(writer), Ok(held)) =
        (stream.try_clone(), stream.try_clone(), stream.try_clone())
    else {
        return refuse(stream);
    };
    let mut st = shared.lock();
    if st.bound_pid != Some(pid) || st.relay.is_some() {
        let bound = st.bound_pid;
        drop(st);
        // Once per host, so a pi behind a forking `PI_BIN` wrapper (whose
        // connecting pid is not the spawned one) is diagnosable. Orbit's own
        // stale-socket probe (`remove_stale_sockets`) is not worth a line.
        let own = i32::try_from(std::process::id()).ok() == Some(pid);
        if !own && !shared.refusal_logged.swap(true, Ordering::SeqCst) {
            eprintln!(
                "[orbit] app control refused a relay connection: peer pid {pid}, bound pid {}",
                bound.map_or_else(|| "none".to_owned(), |b| b.to_string())
            );
        }
        return refuse(stream);
    }
    st.next_conn += 1;
    let conn = st.next_conn;
    st.relay = Some(Relay { conn, stream: held });
    drop(st);
    let writer = Arc::new(Mutex::new(writer));
    let reader_shared = shared.clone();
    let spawned = std::thread::Builder::new()
        .name("computer-use-relay".into())
        .spawn(move || relay_reader(reader_shared, conn, reader, writer));
    if spawned.is_err() {
        refuse(stream);
        shared.relay_closed(conn);
    }
}

fn relay_reader(
    shared: Arc<Shared>,
    conn: u64,
    stream: UnixStream,
    writer: Arc<Mutex<UnixStream>>,
) {
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    while let Some(()) = read_bounded(&mut reader, &mut line, MAX_RELAY_LINE) {
        match serde_json::from_slice::<RelayIn>(&line) {
            Ok(RelayIn::Request(request)) => {
                let (task_shared, task_writer) = (shared.clone(), writer.clone());
                let id = request.id.clone();
                // Registered here, in line order, so a cancel read next
                // always finds it (see `relay::request_access`).
                let access = request.tool == "request_access";
                let batch = matches!(request.tool.as_str(), "app_batch" | "computer_batch");
                let single = !access && !batch;
                if access {
                    shared.lock().resolving.insert(id.clone(), false);
                } else if batch {
                    shared.lock().batches.insert(id.clone(), false);
                } else {
                    shared.lock().requests.insert(id.clone(), false);
                }
                let spawned = std::thread::Builder::new()
                    .name("computer-use-request".into())
                    .spawn(move || {
                        let rid = request.id.clone();
                        let reply = relay::handle(&task_shared, conn, request);
                        if single {
                            task_shared.lock().requests.remove(&rid);
                        }
                        write_line(&task_writer, &reply);
                    });
                if spawned.is_err() {
                    if access {
                        shared.lock().resolving.remove(&id);
                    } else if batch {
                        shared.lock().batches.remove(&id);
                    } else {
                        shared.lock().requests.remove(&id);
                    }
                    let reply = RelayReply {
                        id,
                        result: None,
                        error: Some(ErrorCode::Internal),
                        message: None,
                    };
                    write_line(&writer, &reply);
                }
            }
            Ok(RelayIn::Cancel(RelayCancel { cancel })) => shared.cancel(&cancel),
            // Not a request: no id to answer, so nothing is sent.
            Err(_) => {}
        }
    }
    shared.relay_closed(conn);
}

/// Keeps the last line the helper wrote to stderr. `serve` reports a startup
/// refusal only there and the host otherwise discards it, so this is what lets
/// an `internal` reply name the reason instead of shrugging.
fn helper_stderr(shared: Arc<Shared>, gen: u64, stderr: ChildStderr) {
    let mut reader = BufReader::new(stderr);
    let mut line = Vec::new();
    while let Some(()) = read_bounded(&mut reader, &mut line, MAX_HELPER_LINE) {
        let Ok(text) = std::str::from_utf8(&line) else {
            continue;
        };
        let text = text.trim();
        if !text.is_empty() {
            shared.lock().helper_stderr = Some((gen, text.to_owned()));
        }
    }
}

fn helper_reader(shared: Arc<Shared>, gen: u64, mut child: Child, stdout: ChildStdout) {
    let mut reader = BufReader::new(stdout);
    let mut line = Vec::new();
    while let Some(()) = read_bounded(&mut reader, &mut line, MAX_HELPER_LINE) {
        let Ok(Value::Object(mut reply)) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        let Some(id) = reply.get("id").and_then(Value::as_u64) else {
            // A watch-tap line (Esc Esc, a real mouse movement).
            if let Some(event) = reply.get("screen_event").and_then(Value::as_str) {
                screen::on_screen_event(&shared, gen, event);
                continue;
            }
            // A preview frame or stop: decoded here, off the lock; it never
            // touches `calls` or the watchdog count.
            if let Some(push) = preview::Push::parse(&reply) {
                let stopped = matches!(push, preview::Push::Stopped { .. });
                let spawn = {
                    let mut st = shared.lock();
                    st.preview_push(gen, push);
                    // A stop may have cleared a dead pin: the followed
                    // window (if live) takes over without waiting for the
                    // agent's next action.
                    stopped && st.preview_reconcile()
                };
                if spawn {
                    shared.preview_start_helper();
                }
            }
            continue;
        };
        let outcome = match reply.remove("result") {
            Some(result) => Ok(result),
            None => Err(Failure::from(HelperError::from_reply(&reply))),
        };
        let mut st = shared.lock();
        if let Some(call) = st.calls.remove(&id) {
            // A reply to a live command: this helper is answering.
            if st.helper.as_ref().map(|h| h.gen) == Some(gen) {
                st.helper_timeouts = 0;
            }
            let _ = call.reply.send(outcome);
        }
    }
    shared.helper_exited(gen);
    // Stdout is closed, so the helper is on its way out; make sure, then reap.
    let _ = child.kill();
    let _ = child.wait();
}

/// Reads one `\n`-terminated line (without the newline) into `buf`. `None`
/// at EOF, on a read error, or when a line exceeds `max` bytes.
fn read_bounded(reader: &mut impl BufRead, buf: &mut Vec<u8>, max: u64) -> Option<()> {
    buf.clear();
    match reader.by_ref().take(max + 1).read_until(b'\n', buf) {
        Ok(0) | Err(_) => None,
        Ok(_) if buf.last() == Some(&b'\n') => {
            buf.pop();
            Some(())
        }
        // No newline: either the stream ended mid-line or the line is too long.
        Ok(_) => (buf.len() as u64 <= max).then_some(()),
    }
}

/// Writes one JSON line through a leaf lock; false when the peer is gone.
fn write_line<W: Write>(sink: &Mutex<W>, value: &impl serde::Serialize) -> bool {
    let mut sink = sink.lock().unwrap_or_else(|e| e.into_inner());
    write_locked(&mut *sink, value)
}

/// The helper's writer thread: the only code that writes to its stdin. It
/// ends when the queue's sender is dropped (helper gone from the table) or a
/// write fails (helper dead), closing stdin either way.
fn helper_writer(mut stdin: ChildStdin, commands: Receiver<Value>) {
    for command in commands {
        if !write_locked(&mut stdin, &command) {
            break;
        }
    }
}

/// Writes one JSON line to an already locked sink.
fn write_locked(sink: &mut impl Write, value: &impl serde::Serialize) -> bool {
    let Ok(mut bytes) = serde_json::to_vec(value) else {
        return false;
    };
    bytes.push(b'\n');
    sink.write_all(&bytes).and_then(|()| sink.flush()).is_ok()
}

/// Makes `run_dir` (0700), sweeps stale sockets and binds `socket` (0600).
fn bind_socket(run_dir: &Path, socket: &Path) -> anyhow::Result<UnixListener> {
    std::fs::create_dir_all(run_dir).with_context(|| format!("create {}", run_dir.display()))?;
    let meta = std::fs::symlink_metadata(run_dir)?;
    anyhow::ensure!(meta.is_dir(), "{} is not a directory", run_dir.display());
    std::fs::set_permissions(run_dir, std::fs::Permissions::from_mode(0o700))?;
    remove_stale_sockets(run_dir);
    let listener =
        UnixListener::bind(socket).with_context(|| format!("bind {}", socket.display()))?;
    if let Err(e) = std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600)) {
        let _ = std::fs::remove_file(socket);
        return Err(e.into());
    }
    Ok(listener)
}

fn random_hex() -> String {
    let mut bytes = [0u8; 8];
    // SAFETY: `bytes` is a live, writable buffer of exactly the length
    // passed; arc4random_buf only writes within it and cannot fail.
    unsafe { libc::arc4random_buf(bytes.as_mut_ptr().cast(), bytes.len()) };
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::computer_use::locks::{Locks, SessionId};
    use crate::computer_use::Level;
    use serde_json::{json, Value};
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};

    pub(crate) const FAKE_HELPER: &str = r#"#!/bin/sh
log="$(dirname "$0")/helper.log"
echo start >> "$log"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$log"
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"window":99'*) exit 0 ;;
    *'"cmd":"cancel"'*) ;;
    *'"cmd":"resolve"'*)
      case "$line" in
        *'"Notes"'*) printf '{"id":%s,"result":{"name":"Notes","bundle":"com.apple.Notes","pid":null,"level":"full"}}\n' "$id" ;;
        *'"Calculator"'*) printf '{"id":%s,"result":{"name":"Calculator","bundle":"com.apple.calculator","pid":%s,"level":"click"}}\n' "$id" "$PPID" ;;
        *'"Slow"'*) sleep 1; printf '{"id":%s,"result":{"name":"Slow","bundle":"com.example.Slow","pid":%s,"level":"full"}}\n' "$id" "$PPID" ;;
        *'"TextEdit"'*) printf '{"id":%s,"result":{"name":"TextEdit","bundle":"com.apple.TextEdit","pid":%s,"level":"full"}}\n' "$id" "$PPID" ;;
        *'"Keychain Access"'*) printf '{"id":%s,"error":"blocked"}\n' "$id" ;;
        *) printf '{"id":%s,"error":"unsupported_by_app"}\n' "$id" ;;
      esac ;;
    *'"cmd":"screenshot"'*'"window":5'*|*'"window":5'*'"cmd":"screenshot"'*) sleep 1; printf '{"id":%s,"result":{"window":5,"frame":[0,0,100,100],"size":[100,100],"jpeg":"AAAA"}}\n' "$id" ;;
    *'"cmd":"screenshot"'*) printf '{"id":%s,"result":{"window":7,"frame":[100,100,800,600],"size":[1600,1200],"jpeg":"AAAA"}}\n' "$id" ;;
    *'"cmd":"click"'*)
      case "$line" in *'"y":0.0'*) sleep 1 ;; esac
      printf '{"id":%s,"result":{"method":"ax","sent":%s}}\n' "$id" "$line" ;;
    *'"cmd":"list_apps"'*) printf '{"id":%s,"result":{"apps":[{"name":"TextEdit","bundle":"com.apple.TextEdit","running":true}]}}\n' "$id" ;;
    *'"cmd":"open"'*) printf '{"id":%s,"result":{"pid":%s}}\n' "$id" "$PPID" ;;
    *'"cmd":"find"'*) printf '{"id":%s,"result":{"generation":3,"elements":[{"id":0,"role":"AXButton","label":"Save","frame":[10,20,30,40]},{"id":1,"role":"AXButton","label":"Far","frame":[900,20,10,10]}]}}\n' "$id" ;;
    *'"cmd":"zoom"'*) printf '{"id":%s,"result":{"jpeg":"BBBB","size":[400,200],"sent":%s}}\n' "$id" "$line" ;;
    *'"cmd":"key"'*)
      case "$line" in
        *'"keys":"hang"'*) sleep 30 </dev/null >/dev/null ;;
        *'"keys":"slow"'*) sleep 1 ;;
        *'"keys":"slower"'*) sleep 2; echo slower-done >> "$log" ;;
      esac
      printf '{"id":%s,"result":{"sent":%s}}\n' "$id" "$line" ;;
    *'"cmd":"type"'*'"text":"slow"'*) sleep 1; printf '{"id":%s,"result":{"sent":%s}}\n' "$id" "$line" ;;
    *'"cmd":"type"'*|*'"cmd":"scroll"'*|*'"cmd":"drag"'*|*'"cmd":"menu"'*|*'"cmd":"focus"'*|*'"cmd":"windows"'*)
      printf '{"id":%s,"result":{"sent":%s}}\n' "$id" "$line" ;;
    *) printf '{"id":%s,"error":"internal"}\n' "$id" ;;
  esac
done
"#;

    pub(crate) struct Fixture {
        pub(crate) _dir: tempfile::TempDir,
        pub(crate) host: ComputerUseHost,
    }

    fn fixture() -> Fixture {
        fixture_with(FAKE_HELPER)
    }

    impl Fixture {
        /// Every line the fake helper read, plus one `start` per launch.
        pub(crate) fn log(&self) -> Vec<String> {
            std::fs::read_to_string(self._dir.path().join("helper.log"))
                .unwrap_or_default()
                .lines()
                .map(str::to_owned)
                .collect()
        }
        pub(crate) fn logged(&self, cmd: &str) -> usize {
            let needle = format!(r#""cmd":"{cmd}""#);
            self.log().iter().filter(|l| l.contains(&needle)).count()
        }
    }

    pub(crate) fn fixture_with(script: &str) -> Fixture {
        fixture_sharing(script, Locks::default())
    }

    /// A host whose lock map is `locks` (shared with other hosts).
    pub(crate) fn fixture_sharing(script: &str, locks: Locks) -> Fixture {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join("fake-helper");
        std::fs::write(&helper, script).unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
        let host = ComputerUseHost::start_in(&dir.path().join("run"), helper, locks).unwrap();
        Fixture { _dir: dir, host }
    }

    pub(crate) struct Client {
        pub(crate) stream: UnixStream,
        pub(crate) reader: BufReader<UnixStream>,
    }

    impl Client {
        pub(crate) fn connect(host: &ComputerUseHost) -> Self {
            let stream = UnixStream::connect(host.socket_path()).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(30)))
                .unwrap();
            let reader = BufReader::new(stream.try_clone().unwrap());
            Client { stream, reader }
        }
        pub(crate) fn send(&mut self, v: Value) {
            // A refused connection may already be closed; the read reports it.
            let _ = self.stream.write_all(format!("{v}\n").as_bytes());
        }
        /// The next reply, or `None` at EOF / reset. Panics after 30 s, which a
        /// real hang reaches and a busy machine does not: a helper's death is
        /// seen when its pipe closes, and a shell another test started in that
        /// instant can hold a copy open for a while (`isolate_descriptors`).
        pub(crate) fn recv(&mut self) -> Option<Value> {
            let mut line = String::new();
            match self.reader.read_line(&mut line) {
                Ok(0) => None,
                Ok(_) => Some(serde_json::from_str(&line).unwrap()),
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => None,
                Err(e) => panic!("no reply: {e}"),
            }
        }
        pub(crate) fn call(
            &mut self,
            id: &str,
            tool: &str,
            params: Value,
        ) -> Value {
            self.send(json!({"id": id, "tool": tool, "params": params}));
            self.recv().expect("a reply")
        }
    }

    /// Polls `drain` (≤ 2 s) until an event matches; returns everything seen.
    pub(crate) fn wait_for(
        host: &ComputerUseHost,
        pred: impl Fn(&HostEvent) -> bool,
    ) -> Vec<HostEvent> {
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut seen = Vec::new();
        loop {
            seen.extend(host.drain());
            if seen.iter().any(&pred) {
                return seen;
            }
            assert!(Instant::now() < deadline, "event never arrived: {seen:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn requested(e: &HostEvent) -> bool {
        matches!(e, HostEvent::AccessRequested { .. })
    }

    /// Asks for `apps`, waits for the card, answers it, returns the reply.
    pub(crate) fn ask(
        fx: &Fixture,
        c: &mut Client,
        params: Value,
        allow: bool,
    ) -> Value {
        c.send(json!({"id": "acc", "tool": "request_access", "params": params}));
        let seen = wait_for(&fx.host, requested);
        let Some(HostEvent::AccessRequested { request, .. }) = seen.into_iter().find(requested)
        else {
            unreachable!()
        };
        fx.host.answer_access(&request, allow);
        c.recv().expect("access reply")
    }

    #[test]
    fn socket_refuses_a_peer_that_is_not_pi() {
        let fx = fixture();
        fx.host.bind_peer(999_999);
        let mut c = Client::connect(&fx.host);
        c.send(json!({"id": "1", "tool": "list_granted_applications", "params": {}}));
        assert_eq!(c.recv(), None);
    }

    #[test]
    fn socket_refuses_everyone_until_a_peer_is_bound() {
        let fx = fixture();
        let mut c = Client::connect(&fx.host);
        c.send(json!({"id": "1", "tool": "list_granted_applications", "params": {}}));
        assert_eq!(c.recv(), None);
    }

    #[test]
    fn start_removes_only_stale_relay_sockets() {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        std::fs::create_dir_all(&run).unwrap();
        // Bound then dropped: the file stays and connecting is refused.
        let stale = run.join("cu-0000000000000000.sock");
        drop(UnixListener::bind(&stale).unwrap());
        let foreign = run.join("other.sock");
        drop(UnixListener::bind(&foreign).unwrap());
        let live = run.join("cu-1111111111111111.sock");
        let _listener = UnixListener::bind(&live).unwrap();
        let plain = run.join("cu-2222222222222222.sock");
        std::fs::write(&plain, b"").unwrap();
        // A dropped listener can take a moment to refuse: wait until it
        // does, so the start below sees it dead.
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match UnixStream::connect(&stale) {
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => break,
                _ => {
                    assert!(Instant::now() < deadline, "the stale socket never refused");
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
        let helper = dir.path().join("helper");
        let host = ComputerUseHost::start_in(&run, helper, Locks::default()).unwrap();
        assert!(!stale.exists(), "a dead relay socket is removed");
        assert!(live.exists(), "a live socket is kept");
        assert!(foreign.exists(), "other names are never touched");
        assert!(plain.exists(), "a non-socket is never touched");
        assert!(host.socket_path().exists());
    }

    #[test]
    fn socket_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let fx = fixture();
        let sock = std::fs::metadata(fx.host.socket_path()).unwrap();
        assert_eq!(sock.permissions().mode() & 0o777, 0o600);
        let dir = std::fs::metadata(fx.host.socket_path().parent().unwrap()).unwrap();
        assert_eq!(dir.permissions().mode() & 0o777, 0o700);
        let path = fx.host.socket_path().to_path_buf();
        drop(fx.host);
        assert!(!path.exists(), "the socket is unlinked on drop");
    }

    #[test]
    fn socket_accepts_bound_peer_and_one_connection_only() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut first = Client::connect(&fx.host);
        assert_eq!(
            first.call("1", "list_granted_applications", json!({})),
            json!({"id": "1", "result": {"apps": []}})
        );
        let mut second = Client::connect(&fx.host);
        second.send(json!({"id": "2", "tool": "list_granted_applications", "params": {}}));
        assert_eq!(second.recv(), None);
        assert_eq!(
            first.call("3", "nonsense", json!({})),
            json!({"id": "3", "error": "internal"})
        );
    }

    #[test]
    fn request_access_waits_for_answer() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        c.send(json!({"id": "acc", "tool": "request_access", "params": {"apps": ["TextEdit"]}}));
        let seen = wait_for(&fx.host, requested);
        let Some(HostEvent::AccessRequested { request, apps }) = seen.into_iter().find(requested)
        else {
            unreachable!()
        };
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].bundle, "com.apple.TextEdit");
        assert!(
            fx.host.granted().is_empty(),
            "nothing is granted before the answer"
        );
        fx.host.answer_access(&request, true);
        let reply = c.recv().unwrap();
        assert_eq!(
            reply,
            json!({"id": "acc", "result": {
                "granted": [{"name": "TextEdit", "bundle": "com.apple.TextEdit", "level": "full"}],
                "denied": [],
                "unavailable": []
            }})
        );
        let granted = fx.host.granted();
        assert_eq!(granted.len(), 1);
        assert_eq!(granted[0].name, "TextEdit");
        wait_for(
            &fx.host,
            |e| matches!(e, HostEvent::Granted(a) if a.len() == 1),
        );
        let listed = c.call("2", "list_granted_applications", json!({}));
        assert_eq!(listed["result"]["apps"][0]["bundle"], "com.apple.TextEdit");
    }

    #[test]
    fn denied_access_grants_nothing() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        let reply = ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), false);
        assert_eq!(
            reply,
            json!({"id": "acc", "result": {"granted": [], "denied": ["TextEdit"], "unavailable": []}})
        );
        assert!(fx.host.granted().is_empty());
    }

    #[test]
    fn apps_that_never_reach_a_card_are_unavailable_not_denied() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        let reply = ask(
            &fx,
            &mut c,
            json!({"apps": ["TextEdit", "Keychain Access", "Nowhere"]}),
            false,
        );
        assert_eq!(
            reply,
            json!({"id": "acc", "result": {
                "granted": [],
                "denied": ["TextEdit"],
                "unavailable": [
                    {"name": "Keychain Access", "code": "blocked"},
                    {"name": "Nowhere", "code": "unsupported_by_app"}
                ]
            }})
        );
    }

    #[test]
    fn every_app_blocked_is_the_blocked_error() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        let reply = c.call(
            "acc",
            "request_access",
            json!({"apps": ["Keychain Access"]}),
        );
        assert_eq!(reply, json!({"id": "acc", "error": "blocked"}));
        assert!(!fx.host.drain().iter().any(requested));
    }

    #[test]
    fn max_level_view_clamps_grant() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        let reply = ask(
            &fx,
            &mut c,
            json!({"apps": ["TextEdit"], "maxLevel": "view"}),
            true,
        );
        assert_eq!(reply["result"]["granted"][0]["level"], "view");
        assert_eq!(fx.host.granted()[0].level, Level::View);
        c.call("s", "app_screenshot", json!({"app": "TextEdit"}));
        let click = c.call("c", "app_click", json!({"app": "TextEdit", "x": 1, "y": 1}));
        assert_eq!(click, json!({"id": "c", "error": "not_granted"}));
    }

    #[test]
    fn unavailable_apps_get_no_card() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        let reply = c.call(
            "acc",
            "request_access",
            json!({"apps": ["Keychain Access", "Nowhere"]}),
        );
        assert_eq!(
            reply,
            json!({"id": "acc", "result": {"granted": [], "denied": [], "unavailable": [
                {"name": "Keychain Access", "code": "blocked"},
                {"name": "Nowhere", "code": "unsupported_by_app"}
            ]}})
        );
        assert!(!fx.host.drain().iter().any(requested));
    }

    #[test]
    fn cancel_withdraws_a_pending_access_request() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        c.send(json!({"id": "acc", "tool": "request_access", "params": {"apps": ["TextEdit"]}}));
        wait_for(&fx.host, requested);
        c.send(json!({"cancel": "acc"}));
        assert_eq!(
            c.recv().unwrap(),
            json!({"id": "acc", "error": "cancelled"})
        );
        wait_for(
            &fx.host,
            |e| matches!(e, HostEvent::AccessWithdrawn { request } if request == "acc"),
        );
        fx.host.answer_access("acc", true);
        assert!(
            fx.host.granted().is_empty(),
            "a withdrawn card grants nothing"
        );
    }

    #[test]
    fn a_deferred_host_binds_off_thread_and_a_drop_never_leaves_its_socket() {
        let dir = tempfile::tempdir().unwrap();
        let run = dir.path().join("run");
        let helper = dir.path().join("helper");
        let host = ComputerUseHost::start_deferred(&run, helper.clone(), Locks::default()).unwrap();
        let socket = host.socket_path().to_owned();
        assert!(socket.starts_with(&run));
        let deadline = Instant::now() + Duration::from_secs(5);
        while UnixStream::connect(&socket).is_err() {
            assert!(Instant::now() < deadline, "the socket was never bound");
            std::thread::sleep(Duration::from_millis(5));
        }
        let mode = std::fs::metadata(&socket).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        drop(host);
        assert!(!socket.exists(), "a drop removes the bound socket");
        // Dropped at once, likely before its bind: nothing is left behind.
        for _ in 0..20 {
            let host =
                ComputerUseHost::start_deferred(&run, helper.clone(), Locks::default()).unwrap();
            let socket = host.socket_path().to_owned();
            drop(host);
            let deadline = Instant::now() + Duration::from_millis(500);
            while Instant::now() < deadline && socket.exists() {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(!socket.exists(), "{} was left behind", socket.display());
        }
    }

    #[test]
    fn a_cancel_read_before_the_command_is_queued_is_kept() {
        let fx = fixture();
        let shared = &fx.host.shared;
        // As the relay reader registers a request before its thread starts;
        // the cancel lands before the thread reaches the helper.
        shared.lock().requests.insert("r".into(), false);
        shared.cancel("r");
        let outcome = shared.helper_call_full(Some("r"), None, json!({"cmd": "cancel_probe"}));
        assert_eq!(outcome.unwrap_err().code, ErrorCode::Cancelled);
        assert!(shared.lock().inflight.is_empty());
        assert!(
            !fx.log().iter().any(|line| line.contains("cancel_probe")),
            "a cancelled request queues nothing: {:?}",
            fx.log()
        );
        // An unrelated request is unaffected.
        shared.lock().requests.insert("s".into(), false);
        assert!(shared
            .helper_call_full(Some("s"), None, json!({"cmd": "list_apps"}))
            .is_ok());
    }

    #[test]
    fn cancel_during_resolve_never_raises_a_card() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        // The fake helper takes a second to resolve "Slow"; cancel meanwhile.
        c.send(json!({"id": "acc", "tool": "request_access", "params": {"apps": ["Slow"]}}));
        c.send(json!({"cancel": "acc"}));
        assert_eq!(
            c.recv().unwrap(),
            json!({"id": "acc", "error": "cancelled"})
        );
        let deadline = Instant::now() + Duration::from_millis(500);
        let mut seen = Vec::new();
        while Instant::now() < deadline {
            seen.extend(fx.host.drain());
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            !seen.iter().any(requested),
            "no card after a cancel: {seen:?}"
        );
        assert!(fx.host.granted().is_empty());
        // The connection is still usable.
        assert_eq!(
            c.call("1", "list_granted_applications", json!({})),
            json!({"id": "1", "result": {"apps": []}})
        );
    }

    #[test]
    fn click_scales_image_pixels_to_window_points_after_a_screenshot() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        assert_eq!(
            c.call("s0", "app_screenshot", json!({"app": "TextEdit"})),
            json!({"id": "s0", "error": "not_granted"})
        );
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        let early = c.call(
            "c0",
            "app_click",
            json!({"app": "TextEdit", "x": 10, "y": 10}),
        );
        assert_eq!(early, json!({"id": "c0", "error": "window_gone"}));
        let shot = c.call("s1", "app_screenshot", json!({"app": "TextEdit"}));
        assert_eq!(
            shot,
            json!({"id": "s1", "result": {
                "window": 7, "frame": [100, 100, 800, 600], "size": [1600, 1200],
                "jpeg": "AAAA", "app": "TextEdit"
            }})
        );
        let click = c.call(
            "c1",
            "app_click",
            json!({"app": "TextEdit", "x": 800, "y": 300}),
        );
        let sent = &click["result"]["sent"];
        assert_eq!(click["result"]["method"], "ax");
        assert_eq!(sent["cmd"], "click");
        assert_eq!(sent["bundle"], "com.apple.TextEdit");
        assert_eq!(sent["window"], 7);
        assert_eq!(sent["x"].as_f64(), Some(400.0));
        assert_eq!(sent["y"].as_f64(), Some(150.0));
        let frame: Vec<f64> = serde_json::from_value(sent["frame"].clone()).unwrap();
        assert_eq!(frame, vec![100.0, 100.0, 800.0, 600.0]);
        for (x, y) in [(1600.0, 10.0), (10.0, 1200.0), (-1.0, 10.0)] {
            let out = c.call(
                "c2",
                "app_click",
                json!({"app": "TextEdit", "x": x, "y": y}),
            );
            assert_eq!(out, json!({"id": "c2", "error": "window_gone"}));
        }
        let other = c.call(
            "c3",
            "app_click",
            json!({"app": "TextEdit", "x": 1, "y": 1, "window": 8}),
        );
        assert_eq!(other, json!({"id": "c3", "error": "window_gone"}));
    }

    #[test]
    fn a_second_session_is_refused_until_the_first_releases() {
        let locks = Locks::default();
        let a = fixture_sharing(FAKE_HELPER, locks.clone());
        let b = fixture_sharing(FAKE_HELPER, locks.clone());
        a.host.set_label("Fix the README");
        b.host.set_label("Other chat");
        a.host.bind_peer(std::process::id());
        b.host.bind_peer(std::process::id());
        let mut ca = Client::connect(&a.host);
        let mut cb = Client::connect(&b.host);
        ask(&a, &mut ca, json!({"apps": ["TextEdit"]}), true);
        assert_eq!(a.host.granted().len(), 1);

        // B never reaches a card: TextEdit is A's.
        let reply = cb.call("b1", "request_access", json!({"apps": ["TextEdit"]}));
        assert_eq!(
            reply,
            json!({"id": "b1", "result": {
                "granted": [],
                "denied": [],
                "unavailable": [{"name": "TextEdit", "code": "in_use", "chat": "Fix the README"}]
            }})
        );
        assert!(
            !b.host.drain().iter().any(requested),
            "no card for an app another chat holds"
        );
        assert!(b.host.granted().is_empty());

        // A releases it: B's next request reaches the card.
        let out = ca.call("r", "app_release", json!({"app": "TextEdit"}));
        assert_eq!(out["result"]["released"], true);
        let reply = ask(&b, &mut cb, json!({"apps": ["TextEdit"]}), true);
        assert_eq!(
            reply["result"]["granted"][0]["bundle"],
            "com.apple.TextEdit"
        );

        // Now A is the one refused, with B's label.
        let reply = ca.call("a2", "request_access", json!({"apps": ["TextEdit"]}));
        assert_eq!(reply["result"]["unavailable"][0]["chat"], "Other chat");
    }

    #[test]
    fn a_claim_lost_while_the_card_was_open_is_in_use_not_granted() {
        let locks = Locks::default();
        let fx = fixture_sharing(FAKE_HELPER, locks.clone());
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        c.send(json!({"id": "acc", "tool": "request_access", "params": {"apps": ["TextEdit"]}}));
        let seen = wait_for(&fx.host, requested);
        let Some(HostEvent::AccessRequested { request, .. }) = seen.into_iter().find(requested)
        else {
            unreachable!()
        };
        // Another chat got TextEdit while this card waited.
        let other = SessionId::next();
        locks.set_label(other, "Elsewhere");
        locks.claim_app(other, "com.apple.TextEdit").unwrap();
        fx.host.answer_access(&request, true);
        let reply = c.recv().unwrap();
        assert_eq!(reply["result"]["granted"], json!([]));
        assert_eq!(
            reply["result"]["unavailable"],
            json!([{"name": "TextEdit", "code": "in_use", "chat": "Elsewhere"}])
        );
        assert!(fx.host.granted().is_empty());
    }

    #[test]
    fn dropping_a_host_releases_its_locks() {
        let locks = Locks::default();
        let a = fixture_sharing(FAKE_HELPER, locks.clone());
        a.host.bind_peer(std::process::id());
        let mut ca = Client::connect(&a.host);
        ask(&a, &mut ca, json!({"apps": ["TextEdit"]}), true);
        let other = SessionId::next();
        assert!(locks.claim_app(other, "com.apple.TextEdit").is_err());
        // The relay is still connected: only the host's drop releases.
        drop(a);
        assert!(locks.claim_app(other, "com.apple.TextEdit").is_ok());
        drop(ca);
    }

    #[test]
    fn a_helper_exit_releases_the_app_lock() {
        let locks = Locks::default();
        let fx = fixture_sharing(FAKE_HELPER, locks.clone());
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        let other = SessionId::next();
        assert!(locks.claim_app(other, "com.apple.TextEdit").is_err());
        let out = c.call(
            "s",
            "app_screenshot",
            json!({"app": "TextEdit", "window": 99}),
        );
        assert_eq!(out["error"], "internal");
        wait_for(&fx.host, |e| matches!(e, HostEvent::Revoked(_)));
        assert!(locks.claim_app(other, "com.apple.TextEdit").is_ok());
    }

    #[test]
    fn a_dead_app_process_releases_the_app_lock() {
        // TextEdit resolves to a pid that never exists (above pid_max).
        let live = r#""bundle":"com.apple.TextEdit","pid":%s,"level":"full"}}\n' "$id" "$PPID""#;
        let dead = r#""bundle":"com.apple.TextEdit","pid":999999,"level":"full"}}\n' "$id""#;
        assert!(FAKE_HELPER.contains(live));
        let locks = Locks::default();
        let fx = fixture_sharing(&FAKE_HELPER.replacen(live, dead, 1), locks.clone());
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        let other = SessionId::next();
        assert!(locks.claim_app(other, "com.apple.TextEdit").is_err());
        let out = c.call("s", "app_screenshot", json!({"app": "TextEdit"}));
        assert_eq!(out["error"], "not_granted");
        assert!(locks.claim_app(other, "com.apple.TextEdit").is_ok());
    }

    /// Raises a card for `apps` with id `id` and returns once it is up.
    fn raise(fx: &Fixture, c: &mut Client, id: &str, apps: Value) {
        c.send(json!({"id": id, "tool": "request_access", "params": {"apps": apps}}));
        wait_for(&fx.host, requested);
    }

    #[test]
    fn a_withdrawn_card_hands_back_its_claims_but_keeps_a_live_grants() {
        let locks = Locks::default();
        let fx = fixture_sharing(FAKE_HELPER, locks.clone());
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        let session = fx.host.shared.session;
        let old = fx.host.shared.lock().claims["com.apple.TextEdit"];
        raise(&fx, &mut c, "w", json!(["TextEdit", "Calculator"]));
        let apps = fx.host.shared.lock().access["w"].apps.clone();
        // Claimed (the first half of an answer), then the card is withdrawn
        // before the second half runs.
        let claimed: Vec<(AppIdentity, u64)> = apps
            .into_iter()
            .map(|app| {
                let gen = locks.claim_app(session, &app.bundle).unwrap();
                (app, gen)
            })
            .collect();
        c.send(json!({"cancel": "w"}));
        assert_eq!(c.recv().unwrap()["error"], "cancelled");
        fx.host.settle_access("w", claimed.clone(), Vec::new());
        let other = SessionId::next();
        assert!(
            locks.claim_app(other, "com.apple.calculator").is_ok(),
            "a claim with no grant goes back"
        );
        assert!(
            locks.claim_app(other, "com.apple.TextEdit").is_err(),
            "the live grant keeps its claim"
        );
        let now = fx.host.shared.lock().claims["com.apple.TextEdit"];
        assert_ne!(now, old, "the grant took the newer claim's generation");
        assert_eq!(fx.host.granted().len(), 1);
    }

    #[test]
    fn a_late_release_with_a_stale_generation_keeps_a_regranted_claim() {
        let locks = Locks::default();
        let fx = fixture_sharing(FAKE_HELPER, locks.clone());
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        let stale = fx.host.shared.lock().claims["com.apple.TextEdit"];
        // Granted again: a fresh claim generation replaces the old one.
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        assert_ne!(fx.host.shared.lock().claims["com.apple.TextEdit"], stale);
        // A revocation that read the old generation releases only after
        // the new grant was recorded.
        fx.host
            .shared
            .lock()
            .unclaimed
            .push(("com.apple.TextEdit".into(), stale));
        fx.host.shared.revoked(Vec::new());
        let other = SessionId::next();
        assert!(
            locks.claim_app(other, "com.apple.TextEdit").is_err(),
            "the live grant's claim survives a stale release"
        );
        assert_eq!(fx.host.granted().len(), 1);
    }

    #[test]
    fn every_revocation_releases_the_app_lock() {
        let locks = Locks::default();
        let fx = fixture_sharing(FAKE_HELPER, locks.clone());
        fx.host.bind_peer(std::process::id());
        let other = SessionId::next();
        // Stop (revoke_all).
        let mut c = Client::connect(&fx.host);
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        assert!(locks.claim_app(other, "com.apple.TextEdit").is_err());
        fx.host.revoke_all();
        assert!(locks.claim_app(other, "com.apple.TextEdit").is_ok());
        locks.release_all(other);
        // The relay closing.
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        assert!(locks.claim_app(other, "com.apple.TextEdit").is_err());
        drop(c);
        wait_for(&fx.host, |e| matches!(e, HostEvent::Revoked(_)));
        assert!(locks.claim_app(other, "com.apple.TextEdit").is_ok());
    }

    #[test]
    fn release_drops_one_grant() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        let out = c.call("r", "app_release", json!({"app": "TextEdit"}));
        assert_eq!(out, json!({"id": "r", "result": {"released": true}}));
        assert!(fx.host.granted().is_empty());
        wait_for(
            &fx.host,
            |e| matches!(e, HostEvent::Revoked(a) if a.len() == 1),
        );
    }

    #[test]
    fn revoking_one_app_ends_its_inflight_call_and_frees_its_lock() {
        let locks = Locks::default();
        let a = fixture_sharing(FAKE_HELPER, locks.clone());
        let b = fixture_sharing(FAKE_HELPER, locks.clone());
        a.host.set_label("A chat");
        a.host.bind_peer(std::process::id());
        b.host.bind_peer(std::process::id());
        let mut ca = Client::connect(&a.host);
        let mut cb = Client::connect(&b.host);
        ask(&a, &mut ca, json!({"apps": ["TextEdit", "Calculator"]}), true);
        // "slow" makes the fake helper take a second over this typing.
        ca.send(json!({"id": "t", "tool": "app_type", "params": {"app": "TextEdit", "text": "slow", "window": 7}}));
        wait_inflight(&a.host, "t");
        let started = Instant::now();
        assert!(a.host.revoke_app("com.apple.TextEdit"));
        let reply = ca.recv().expect("the typing's reply");
        assert_eq!(
            reply,
            json!({"id": "t", "error": "cancelled", "message": crate::computer_use::wire::APP_ENDED_MIDWAY}),
            "typing cut off midway may have happened"
        );
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "a revoke must not wait for the helper"
        );
        let anyone = SessionId::next();
        assert_eq!(locks.app_holder(anyone, "com.apple.TextEdit"), None, "TextEdit is free");
        // Only TextEdit went: Calculator stays A's.
        let left: Vec<String> = a.host.granted().into_iter().map(|g| g.bundle).collect();
        assert_eq!(left, vec!["com.apple.calculator"]);
        assert_eq!(
            locks.app_holder(anyone, "com.apple.calculator"),
            Some("A chat".into())
        );
        // A's next action on TextEdit is simply not granted.
        let later = ca.call("t2", "app_type", json!({"app": "TextEdit", "text": "x", "window": 7}));
        assert_eq!(later, json!({"id": "t2", "error": "not_granted"}));
        // B's request reaches its card and is granted.
        let reply = ask(&b, &mut cb, json!({"apps": ["TextEdit"]}), true);
        assert_eq!(reply["result"]["granted"][0]["bundle"], "com.apple.TextEdit");
    }

    #[test]
    fn an_observation_cut_off_by_a_revoke_stays_not_granted() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        // Window 5 makes the fake helper take a second over this capture.
        c.send(json!({"id": "s", "tool": "app_screenshot", "params": {"app": "TextEdit", "window": 5}}));
        wait_inflight(&fx.host, "s");
        assert!(fx.host.revoke_app("com.apple.TextEdit"));
        assert_eq!(c.recv().unwrap(), json!({"id": "s", "error": "not_granted"}));
    }

    fn enabling(e: &HostEvent) -> bool {
        matches!(e, HostEvent::AppControlRequested { .. })
    }

    #[test]
    fn app_control_off_asks_to_turn_it_on_and_then_for_the_app() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        for (id, master) in [("a", true), ("b", false)] {
            fx.host.set_capabilities(vec![]);
            fx.host.set_computer_use_enabled(master);
            let resolved = fx.logged("resolve");
            c.send(json!({"id": id, "tool": "request_access", "params": {"apps": ["TextEdit"]}}));
            wait_for(&fx.host, enabling);
            assert_eq!(fx.logged("resolve"), resolved, "nothing resolves while it is off");
            // The person turned it on: the same call goes on to the app's card.
            fx.host.set_capabilities(vec!["app"]);
            fx.host.set_computer_use_enabled(true);
            fx.host.app_control_changed();
            let seen = wait_for(&fx.host, requested);
            // Both cards have the request's id: a withdrawal after the app's
            // card would close that one.
            let gone = |e: &HostEvent| matches!(e, HostEvent::AccessWithdrawn { .. });
            let (closed, opened) = (seen.iter().position(gone), seen.iter().position(requested));
            assert!(closed.is_some() && closed < opened, "{seen:?}");
            assert!(!fx.host.drain().iter().any(gone));
            assert!(fx.host.granted().is_empty(), "turning it on grants no app");
            fx.host.answer_access(id, true);
            let reply = c.recv().expect("the reply");
            assert_eq!(reply["result"]["granted"][0]["name"], "TextEdit", "{reply}");
            fx.host.revoke_all();
        }
    }

    #[test]
    fn keeping_app_control_off_holds_for_the_chat() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        fx.host.set_capabilities(vec![]);
        let declined = |id: &str| {
            json!({"id": id, "error": "blocked", "message": crate::computer_use::wire::APP_CONTROL_DECLINED})
        };
        c.send(json!({"id": "a", "tool": "request_access", "params": {"apps": ["TextEdit"]}}));
        wait_for(&fx.host, enabling);
        fx.host.decline_app_control("a");
        assert_eq!(c.recv().unwrap(), declined("a"));
        let again = c.call("b", "request_access", json!({"apps": ["TextEdit"]}));
        assert_eq!(again, declined("b"));
        assert!(!fx.host.drain().iter().any(enabling), "the agent cannot keep asking");
        // Turned on in Settings, it works as usual.
        fx.host.set_capabilities(vec!["app"]);
        c.send(json!({"id": "d", "tool": "request_access", "params": {"apps": ["TextEdit"]}}));
        wait_for(&fx.host, requested);
        fx.host.answer_access("d", false);
        assert!(c.recv().is_some());
    }

    #[test]
    fn keeping_app_control_off_does_not_hold_for_the_next_chat() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        fx.host.set_capabilities(vec![]);
        let ask = json!({"id": "a", "tool": "request_access", "params": {"apps": ["TextEdit"]}});
        c.send(ask.clone());
        wait_for(&fx.host, enabling);
        fx.host.decline_app_control("a");
        assert!(c.recv().is_some());
        // New Task in the same pi: its extension closes the connection with the
        // old chat and opens one for the new chat.
        drop(c);
        let deadline = Instant::now() + Duration::from_secs(5);
        while fx.host.shared.lock().relay.is_some() {
            assert!(Instant::now() < deadline, "the old chat's connection never closed");
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut c = Client::connect(&fx.host);
        c.send(ask);
        wait_for(&fx.host, enabling);
        fx.host.decline_app_control("a");
        assert!(c.recv().is_some());
    }

    #[test]
    fn a_setting_that_could_not_be_written_says_app_control_is_off() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        fx.host.set_capabilities(vec![]);
        c.send(json!({"id": "a", "tool": "request_access", "params": {"apps": ["TextEdit"]}}));
        wait_for(&fx.host, enabling);
        fx.host.app_control_changed();
        assert_eq!(
            c.recv().unwrap(),
            json!({"id": "a", "error": "blocked", "message": crate::computer_use::wire::APP_CONTROL_OFF})
        );
        // A cancelled call takes its card along.
        c.send(json!({"id": "b", "tool": "request_access", "params": {"apps": ["TextEdit"]}}));
        wait_for(&fx.host, enabling);
        c.send(json!({"cancel": "b"}));
        assert_eq!(c.recv().unwrap()["error"], "cancelled");
        wait_for(&fx.host, |e| matches!(e, HostEvent::AccessWithdrawn { request } if request == "b"));
    }

    #[test]
    fn a_withdrawn_app_card_says_which_switch_went_off() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        for (id, master, text) in [
            ("a", false, crate::computer_use::wire::APP_CONTROL_OFF),
            ("b", true, crate::computer_use::wire::COMPUTER_USE_OFF),
        ] {
            c.send(json!({"id": id, "tool": "request_access", "params": {"apps": ["TextEdit"]}}));
            wait_for(&fx.host, requested);
            fx.host.withdraw_app_cards(master);
            assert_eq!(
                c.recv().unwrap(),
                json!({"id": id, "error": "cancelled", "message": text})
            );
            wait_for(&fx.host, |e| matches!(e, HostEvent::AccessWithdrawn { request } if request == id));
        }
    }

    #[test]
    fn app_control_turned_off_while_resolving_raises_no_app_card() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        let off = |id: &str, text: &str| json!({"id": id, "error": "blocked", "message": text});
        // Off while the helper resolves the app ("Slow" takes a second).
        fx.host.set_capabilities(vec!["app"]);
        c.send(json!({"id": "b", "tool": "request_access", "params": {"apps": ["Slow"]}}));
        let deadline = Instant::now() + Duration::from_secs(2);
        while fx.logged("resolve") < 1 {
            assert!(Instant::now() < deadline, "the resolve never reached the helper");
            std::thread::sleep(Duration::from_millis(5));
        }
        fx.host.set_capabilities(vec![]);
        let reply = c.recv().expect("the reply");
        assert_eq!(reply, off("b", crate::computer_use::wire::APP_CONTROL_OFF));
        assert!(
            !fx.host.drain().iter().any(requested),
            "no card was ever raised"
        );
        assert!(fx.host.granted().is_empty());
    }

    #[test]
    fn revoke_app_of_an_unknown_bundle_is_false() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        fx.host.drain();
        assert!(!fx.host.revoke_app("com.example.Nope"));
        assert_eq!(fx.host.granted().len(), 1);
        assert!(
            !fx.host.drain().iter().any(|e| matches!(e, HostEvent::Revoked(_))),
            "nothing was revoked"
        );
        // A second revoke of the same app finds nothing.
        assert!(fx.host.revoke_app("com.apple.TextEdit"));
        assert!(!fx.host.revoke_app("com.apple.TextEdit"));
    }

    #[test]
    fn app_release_and_revoke_app_share_one_path() {
        let locks = Locks::default();
        let fx = fixture_sharing(FAKE_HELPER, locks.clone());
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        let other = SessionId::next();
        let mut revoked = Vec::new();
        for from_settings in [false, true] {
            ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
            fx.host.drain();
            assert!(locks.claim_app(other, "com.apple.TextEdit").is_err());
            if from_settings {
                assert!(fx.host.revoke_app("com.apple.TextEdit"));
            } else {
                let out = c.call("r", "app_release", json!({"app": "TextEdit"}));
                assert_eq!(out["result"]["released"], true);
            }
            let seen = wait_for(&fx.host, |e| matches!(e, HostEvent::Revoked(_)));
            revoked.push(
                seen.into_iter()
                    .filter(|e| matches!(e, HostEvent::Revoked(_)))
                    .collect::<Vec<_>>(),
            );
            assert!(fx.host.granted().is_empty());
            assert!(locks.claim_app(other, "com.apple.TextEdit").is_ok(), "the claim went");
            locks.release_all(other);
        }
        assert_eq!(revoked[0], revoked[1], "the same Revoked event");
    }

    #[test]
    fn closing_relay_revokes() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        assert_eq!(fx.host.granted().len(), 1);
        drop(c);
        wait_for(
            &fx.host,
            |e| matches!(e, HostEvent::Revoked(a) if a.len() == 1),
        );
        assert!(fx.host.granted().is_empty());
        // The slot is free again for the bound peer.
        let mut again = Client::connect(&fx.host);
        assert_eq!(
            again.call("1", "list_granted_applications", json!({})),
            json!({"id": "1", "result": {"apps": []}})
        );
    }

    #[test]
    fn helper_exit_fails_pending_and_revokes() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        let out = c.call(
            "s",
            "app_screenshot",
            json!({"app": "TextEdit", "window": 99}),
        );
        assert_eq!(out, json!({"id": "s", "error": "internal"}));
        let seen = wait_for(
            &fx.host,
            |e| matches!(e, HostEvent::Revoked(a) if a.len() == 1),
        );
        assert!(seen.iter().any(|e| matches!(e, HostEvent::Failed(_))));
        assert!(fx.host.granted().is_empty());
        // The next command starts a fresh helper.
        let again = ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        assert_eq!(
            again["result"]["granted"][0]["bundle"],
            "com.apple.TextEdit"
        );
    }

    /// Polls (≤ 2 s) until relay request `id` is waiting on the helper.
    pub(crate) fn wait_inflight(host: &ComputerUseHost, id: &str) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !host.shared.lock().inflight.contains_key(id) {
            assert!(Instant::now() < deadline, "{id} never reached the helper");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn revoke_during_a_slow_click_says_it_may_have_happened() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        c.call("s", "app_screenshot", json!({"app": "TextEdit"}));
        // y = 0 makes the fake helper take a second over this click.
        c.send(
            json!({"id": "c", "tool": "app_click", "params": {"app": "TextEdit", "x": 4, "y": 0}}),
        );
        wait_inflight(&fx.host, "c");
        let started = Instant::now();
        fx.host.revoke_all();
        assert_eq!(
            c.recv().unwrap(),
            json!({"id": "c", "error": "cancelled", "message": crate::computer_use::wire::APP_ENDED_MIDWAY})
        );
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "Stop must not wait for the helper"
        );
        // The helper's late success for the voided click is never relayed.
        assert_eq!(
            c.call("1", "list_granted_applications", json!({})),
            json!({"id": "1", "result": {"apps": []}})
        );
    }

    #[test]
    fn release_during_a_slow_screenshot_answers_not_granted() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        // Window 5 makes the fake helper take a second over this capture.
        c.send(json!({"id": "s", "tool": "app_screenshot", "params": {"app": "TextEdit", "window": 5}}));
        wait_inflight(&fx.host, "s");
        let started = Instant::now();
        c.send(json!({"id": "r", "tool": "app_release", "params": {"app": "TextEdit"}}));
        let mut replies = vec![c.recv().unwrap(), c.recv().unwrap()];
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "release must not wait for the helper"
        );
        replies.sort_by_key(|r| r["id"].as_str().map(str::to_owned));
        assert_eq!(
            replies,
            vec![
                json!({"id": "r", "result": {"released": true}}),
                json!({"id": "s", "error": "not_granted"}),
            ]
        );
        let click = c.call(
            "c",
            "app_click",
            json!({"app": "TextEdit", "x": 1, "y": 1, "window": 5}),
        );
        assert_eq!(click, json!({"id": "c", "error": "not_granted"}));
    }

    #[test]
    fn malformed_request_access_leaves_no_resolving_entry() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        let out = c.call("bad", "request_access", json!({"apps": "TextEdit"}));
        assert_eq!(out, json!({"id": "bad", "error": "internal"}));
        assert!(fx.host.shared.lock().resolving.is_empty());
    }

    #[test]
    fn a_helper_that_stops_reading_never_blocks_the_ui() {
        // Reads one line, then never reads stdin again: the pipe fills.
        let fx = fixture_with("#!/bin/sh\nIFS= read -r line\nexec sleep 1000\n");
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        // Four ~60 KB resolve commands: well past a 64 KB pipe buffer.
        let big = "a".repeat(60_000);
        for i in 0..4 {
            c.send(
                json!({"id": format!("a{i}"), "tool": "request_access", "params": {"apps": [big]}}),
            );
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        while fx.host.shared.lock().calls.len() < 4 {
            assert!(Instant::now() < deadline, "commands never queued");
            std::thread::sleep(Duration::from_millis(5));
        }
        // Let the writer thread fill the pipe and block on it.
        std::thread::sleep(Duration::from_millis(100));
        // Run the UI calls on another thread so a hang fails instead of
        // stalling the suite.
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let time = |f: &dyn Fn()| {
                let started = Instant::now();
                f();
                started.elapsed()
            };
            let _ = tx.send(("granted", time(&|| drop(fx.host.granted()))));
            let _ = tx.send(("revoke_all", time(&|| fx.host.revoke_all())));
            let _ = tx.send(("answer_access", time(&|| fx.host.answer_access("a0", true))));
            let started = Instant::now();
            drop(fx);
            let _ = tx.send(("drop", started.elapsed()));
        });
        for _ in 0..4 {
            let (name, took) = rx
                .recv_timeout(Duration::from_secs(2))
                .expect("a UI call hung on the helper");
            assert!(took < Duration::from_millis(200), "{name} took {took:?}");
        }
        drop(c);
    }

    /// `serve` reports a startup refusal only on stderr, and the host used to
    /// discard it: the reply said `internal` and nothing else. The last line the
    /// helper wrote is now part of the `internal` reply.
    #[test]
    fn an_internal_reply_names_the_helpers_last_stderr_line() {
        let script = r#"#!/bin/sh
echo "Not started by Orbit." >&2
exit 1
"#;
        let fx = fixture_with(script);
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        // A death races its own stderr reader, so the line may land after the
        // reply does: retry as a user would, until one carries it.
        let deadline = Instant::now() + Duration::from_secs(10);
        let out = loop {
            let out = c.call("l", "list_apps", json!({}));
            if !out["message"].is_null() || Instant::now() > deadline {
                break out;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(out["error"], "internal");
        assert_eq!(
            out["message"],
            "The computer-use helper stopped before it could start: Not started by Orbit."
        );
    }

    /// A helper that lacked Screen Recording keeps lacking it until it is a
    /// new process: a `permission_screen` reply retires it (grants kept), and
    /// the next call runs on a fresh helper. A second refusal within the
    /// rate limit does not respawn again.
    #[test]
    fn a_permission_refusal_retires_the_helper_and_keeps_grants() {
        let script = r#"#!/bin/sh
log="$(dirname "$0")/helper.log"
echo start >> "$log"
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$log"
  id=$(printf '%s\n' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"cmd":"cancel"'*) ;;
    *'"cmd":"resolve"'*) printf '{"id":%s,"result":{"name":"TextEdit","bundle":"com.apple.TextEdit","pid":%s,"level":"full"}}\n' "$id" "$PPID" ;;
    *'"cmd":"screenshot"'*) printf '{"id":%s,"error":"permission_screen"}\n' "$id" ;;
    *) printf '{"id":%s,"error":"internal"}\n' "$id" ;;
  esac
done
"#;
        let fx = fixture_with(script);
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        let starts = || fx.log().iter().filter(|l| *l == "start").count();
        assert_eq!(starts(), 1);
        let out = c.call("s1", "app_screenshot", json!({"app": "TextEdit"}));
        assert_eq!(out["error"], "permission_screen");
        assert!(fx.host.shared.lock().helper.is_none(), "retired");
        assert_eq!(fx.host.granted().len(), 1, "grants kept");
        let out = c.call("s2", "app_screenshot", json!({"app": "TextEdit"}));
        assert_eq!(out["error"], "permission_screen");
        assert_eq!(starts(), 2, "the second call ran on a fresh helper");
        assert!(
            fx.host.shared.lock().helper.is_some(),
            "within the rate limit the helper is kept"
        );
        let out = c.call("s3", "app_screenshot", json!({"app": "TextEdit"}));
        assert_eq!(out["error"], "permission_screen");
        assert_eq!(starts(), 2, "no respawn within 10 s");
        assert_eq!(fx.host.granted().len(), 1, "grants still kept");
        assert!(
            !fx.host.drain().iter().any(|e| matches!(e, HostEvent::Revoked(_) | HostEvent::Failed(_))),
            "nothing was revoked or reported failed"
        );
    }

    #[test]
    fn the_permission_retire_skips_a_stale_or_busy_helper() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        fx.host.shared.start_helper().unwrap();
        let mut st = fx.host.shared.lock();
        let gen = st.helper_gen().unwrap();
        assert!(!st.retire_for_permission(gen + 1, Instant::now()), "a stale generation");
        let (tx, _rx) = mpsc::channel();
        st.calls.insert(99, Call { gen, on: CallOn::Nothing, reply: tx });
        assert!(!st.retire_for_permission(gen, Instant::now()), "another command in flight");
        st.calls.remove(&99);
        let now = Instant::now();
        assert!(st.retire_for_permission(gen, now));
        assert!(st.helper.is_none());
    }

    #[test]
    fn revoke_all_empties_the_table() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        ask(&fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        fx.host.revoke_all();
        assert!(fx.host.granted().is_empty());
        wait_for(
            &fx.host,
            |e| matches!(e, HostEvent::Revoked(a) if a.len() == 1),
        );
        let out = c.call("s", "app_screenshot", json!({"app": "TextEdit"}));
        assert_eq!(out, json!({"id": "s", "error": "not_granted"}));
    }

    /// A granted TextEdit with a screenshot of window 7 (800×600 pt, 1600×1200 px).
    pub(crate) fn shot_session(fx: &Fixture) -> Client {
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        ask(fx, &mut c, json!({"apps": ["TextEdit"]}), true);
        let shot = c.call("s", "app_screenshot", json!({"app": "TextEdit"}));
        assert_eq!(shot["result"]["window"], 7);
        c
    }

    #[test]
    fn empty_request_access_is_internal() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        let out = c.call("acc", "request_access", json!({"apps": []}));
        assert_eq!(out, json!({"id": "acc", "error": "internal"}));
    }

    #[test]
    fn batch_stops_at_revoke_and_never_replays() {
        let fx = fixture();
        let mut c = shot_session(&fx);
        let step = json!({"tool": "app_key", "params": {"keys": "slow"}});
        c.send(json!({"id": "b", "tool": "app_batch", "params": {
            "app": "TextEdit", "steps": [step.clone(), step.clone(), step]
        }}));
        // Step 2 has reached the helper once two keys are logged.
        let deadline = Instant::now() + Duration::from_secs(3);
        while fx.logged("key") < 2 {
            assert!(Instant::now() < deadline, "step 2 never reached the helper");
            std::thread::sleep(Duration::from_millis(10));
        }
        fx.host.revoke_all();
        let reply = c.recv().expect("batch reply");
        assert_eq!(reply["id"], "b");
        let steps = reply["result"]["steps"].as_array().unwrap();
        assert_eq!(steps.len(), 2, "{reply}");
        assert_eq!(steps[0]["tool"], "app_key");
        assert_eq!(steps[0]["ok"], true);
        assert_eq!(steps[1]["ok"], false);
        assert_eq!(steps[1]["error"], "cancelled", "a key cut off may have happened");
        assert_eq!(steps[1]["message"], crate::computer_use::wire::APP_ENDED_MIDWAY);
        assert_eq!(reply["result"]["stopped_at"], 1);
        std::thread::sleep(Duration::from_millis(1200));
        assert_eq!(fx.logged("key"), 2, "a stopped batch never replays");
    }

    #[test]
    fn batch_cancel_stops_before_the_next_step() {
        let fx = fixture();
        let mut c = shot_session(&fx);
        let step = json!({"tool": "app_key", "params": {"keys": "slow"}});
        c.send(json!({"id": "b", "tool": "app_batch", "params": {
            "app": "TextEdit", "steps": [step.clone(), step]
        }}));
        let deadline = Instant::now() + Duration::from_secs(3);
        while fx.logged("key") < 1 {
            assert!(Instant::now() < deadline, "step 1 never reached the helper");
            std::thread::sleep(Duration::from_millis(10));
        }
        c.send(json!({"cancel": "b"}));
        let reply = c.recv().expect("batch reply");
        // The fake helper ignores cancels, so step 1 finishes; step 2 never runs.
        assert_eq!(reply["result"]["stopped_at"], 1, "{reply}");
        assert_eq!(reply["result"]["steps"][0]["ok"], true);
        assert_eq!(reply["result"]["steps"][1]["error"], "cancelled");
        std::thread::sleep(Duration::from_millis(1200));
        assert_eq!(fx.logged("key"), 1);
    }

    #[test]
    fn batch_rejects_nested_batch_and_early_screenshot() {
        let fx = fixture();
        let mut c = shot_session(&fx);
        let key = json!({"tool": "app_key", "params": {"keys": "a"}});
        let bad = [
            vec![json!({"tool": "app_batch", "params": {"steps": []}})],
            vec![json!({"tool": "app_screenshot", "params": {}}), key.clone()],
            vec![
                json!({"tool": "app_zoom", "params": {"region": [0, 0, 10, 10]}}),
                key.clone(),
            ],
            vec![json!({"tool": "app_release", "params": {}})],
            vec![json!({"tool": "request_access", "params": {"apps": ["TextEdit"]}})],
            vec![],
            vec![key.clone(); 21],
        ];
        for steps in bad {
            let out = c.call("b", "app_batch", json!({"app": "TextEdit", "steps": steps}));
            assert_eq!(out, json!({"id": "b", "error": "internal"}), "{steps:?}");
        }
        assert_eq!(fx.logged("key"), 0, "a refused batch runs nothing");
        let ok = c.call(
            "b",
            "app_batch",
            json!({"app": "TextEdit", "steps": [key, {"tool": "app_screenshot", "params": {}}]}),
        );
        let result = &ok["result"];
        assert_eq!(result["steps"][0]["ok"], true, "{ok}");
        assert_eq!(result["steps"][1]["ok"], true);
        assert_eq!(result["last_image"], "AAAA");
        assert!(result["steps"][1]["result"].get("jpeg").is_none());
        assert!(result.get("stopped_at").is_none());
        // The batch's app is injected into every step.
        assert_eq!(
            result["steps"][0]["result"]["sent"]["bundle"],
            "com.apple.TextEdit"
        );
    }

    #[test]
    fn view_grant_cannot_type_and_click_grant_cannot_right_click() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        ask(
            &fx,
            &mut c,
            json!({"apps": ["TextEdit"], "maxLevel": "view"}),
            true,
        );
        ask(&fx, &mut c, json!({"apps": ["Calculator"]}), true);
        c.call("s1", "app_screenshot", json!({"app": "TextEdit"}));
        c.call("s2", "app_screenshot", json!({"app": "Calculator"}));
        let refused = |c: &mut Client, tool: &str, params: Value| {
            let out = c.call("x", tool, params);
            assert_eq!(out, json!({"id": "x", "error": "not_granted"}), "{tool}");
        };
        let allowed = |c: &mut Client, tool: &str, params: Value| {
            let out = c.call("x", tool, params);
            assert!(out.get("result").is_some(), "{tool}: {out}");
        };
        refused(&mut c, "app_type", json!({"app": "TextEdit", "text": "hi"}));
        refused(&mut c, "app_key", json!({"app": "TextEdit", "keys": "a"}));
        refused(
            &mut c,
            "app_click",
            json!({"app": "TextEdit", "x": 1, "y": 1}),
        );
        refused(
            &mut c,
            "app_scroll",
            json!({"app": "TextEdit", "x": 1, "y": 1, "dx": 0, "dy": 5}),
        );
        refused(&mut c, "app_focus", json!({"app": "TextEdit"}));
        allowed(&mut c, "app_list_windows", json!({"app": "TextEdit"}));

        allowed(
            &mut c,
            "app_click",
            json!({"app": "Calculator", "x": 1, "y": 1}),
        );
        allowed(
            &mut c,
            "app_click",
            json!({"app": "Calculator", "x": 1, "y": 1, "count": 2}),
        );
        allowed(
            &mut c,
            "app_scroll",
            json!({"app": "Calculator", "x": 1, "y": 1, "dx": 0, "dy": 5}),
        );
        refused(
            &mut c,
            "app_click",
            json!({"app": "Calculator", "x": 1, "y": 1, "button": "right"}),
        );
        refused(
            &mut c,
            "app_click",
            json!({"app": "Calculator", "x": 1, "y": 1, "modifiers": ["cmd"]}),
        );
        refused(
            &mut c,
            "app_type",
            json!({"app": "Calculator", "text": "1"}),
        );
        refused(
            &mut c,
            "app_drag",
            json!({"app": "Calculator", "from": [1, 1], "to": [5, 5]}),
        );
        refused(
            &mut c,
            "app_menu",
            json!({"app": "Calculator", "path": ["View"]}),
        );
        refused(&mut c, "app_focus", json!({"app": "Calculator"}));
        assert_eq!(fx.logged("type"), 0);
    }

    #[test]
    fn open_application_binds_pid_for_a_not_running_grant() {
        let fx = fixture();
        fx.host.bind_peer(std::process::id());
        let mut c = Client::connect(&fx.host);
        c.send(json!({"id": "acc", "tool": "request_access", "params": {"apps": ["Notes"]}}));
        let seen = wait_for(&fx.host, requested);
        let Some(HostEvent::AccessRequested { request, apps }) = seen.into_iter().find(requested)
        else {
            unreachable!()
        };
        assert_eq!(apps[0].pid, None, "an installed app is a normal candidate");
        fx.host.answer_access(&request, true);
        c.recv().unwrap();
        assert_eq!(
            c.call("s", "app_screenshot", json!({"app": "Notes"})),
            json!({"id": "s", "error": "not_running"})
        );
        assert_eq!(
            c.call("o0", "open_application", json!({"app": "Nowhere"})),
            json!({"id": "o0", "error": "not_granted"})
        );
        let opened = c.call("o", "open_application", json!({"app": "Notes"}));
        assert_eq!(opened["result"]["app"], "Notes", "{opened}");
        assert_eq!(opened["result"]["launched"], true);
        let opens = |fx: &Fixture| {
            fx.host
                .drain()
                .iter()
                .filter(|e| {
                    matches!(e, HostEvent::Acted(a) if a.action == crate::computer_use::preview::ActedKind::Open)
                })
                .count()
        };
        assert_eq!(opens(&fx), 1, "a launch is an Opened step");
        assert!(
            opened["result"].get("pid").is_none(),
            "no pid reaches the model"
        );
        let pid = fx.host.granted()[0].pid.expect("bound");
        assert!(pid > 0);
        let shot = c.call("s2", "app_screenshot", json!({"app": "Notes"}));
        assert_eq!(shot["result"]["window"], 7, "{shot}");
        // Already running: nothing is launched again.
        let again = c.call("o2", "open_application", json!({"app": "Notes"}));
        assert_eq!(again["result"]["launched"], false);
        assert_eq!(fx.logged("open"), 1);
        assert_eq!(opens(&fx), 0, "nothing was opened, so no Opened step");
        let apps = c.call("l", "list_apps", json!({}));
        assert_eq!(apps["result"]["apps"][0]["bundle"], "com.apple.TextEdit");
    }

    #[test]
    fn ax_find_frames_are_image_pixels() {
        let fx = fixture();
        let mut c = shot_session(&fx);
        let found = c.call(
            "f",
            "app_ax_find",
            json!({"app": "TextEdit", "query": "Save"}),
        );
        assert_eq!(
            found,
            json!({"id": "f", "result": {"elements": [
                {"element": "3:0", "role": "AXButton", "label": "Save", "frame": [20.0, 40.0, 60.0, 80.0]}
            ]}})
        );
        let click = c.call(
            "c",
            "app_click",
            json!({"app": "TextEdit", "element": "3:0"}),
        );
        let sent = &click["result"]["sent"];
        assert_eq!(
            sent["element"],
            json!({"id": 0, "generation": 3}),
            "{click}"
        );
        // The pointer goes to the middle of the element's frame.
        let aim = fx.host.drain().into_iter().rev().find_map(|event| match event {
            HostEvent::Acting(acting) => acting.aim,
            _ => None,
        });
        assert_eq!(aim.map(|aim| aim.at), Some([50. / 1600., 80. / 1200.]));
        assert_eq!(sent["window"], 7);
        for bad in ["2:0", "x", "3:"] {
            let out = c.call("c", "app_click", json!({"app": "TextEdit", "element": bad}));
            assert_ne!(out.get("result"), Some(&Value::Null));
            assert!(out.get("error").is_some(), "{bad}: {out}");
        }
        let both = c.call(
            "c",
            "app_click",
            json!({"app": "TextEdit", "element": "3:0", "x": 1, "y": 1}),
        );
        assert_eq!(both, json!({"id": "c", "error": "internal"}));
        // Zoom: image pixels to window points; the reply is an image, not a new shot.
        let zoom = c.call(
            "z",
            "app_zoom",
            json!({"app": "TextEdit", "region": [200, 100, 400, 300]}),
        );
        let region: Vec<f64> =
            serde_json::from_value(zoom["result"]["sent"]["region"].clone()).unwrap();
        assert_eq!(region, vec![100.0, 50.0, 200.0, 150.0]);
        assert_eq!(zoom["result"]["jpeg"], "BBBB");
        assert_eq!(zoom["result"]["app"], "TextEdit");
        let click = c.call(
            "c2",
            "app_click",
            json!({"app": "TextEdit", "x": 800, "y": 300}),
        );
        assert_eq!(
            click["result"]["sent"]["x"].as_f64(),
            Some(400.0),
            "shots unchanged by zoom"
        );
        // Scroll and drag points are converted too; scroll deltas pass through.
        let scroll = c.call(
            "sc",
            "app_scroll",
            json!({"app": "TextEdit", "x": 800, "y": 300, "dx": -3, "dy": 120}),
        );
        let sent = &scroll["result"]["sent"];
        assert_eq!(
            (sent["x"].as_f64(), sent["dy"].as_f64(), sent["dx"].as_f64()),
            (Some(400.0), Some(120.0), Some(-3.0))
        );
        let drag = c.call(
            "d",
            "app_drag",
            json!({"app": "TextEdit", "from": [0, 0], "to": [1600, 1200]}),
        );
        assert_eq!(
            drag,
            json!({"id": "d", "error": "window_gone"}),
            "to is outside the image"
        );
        let drag = c.call(
            "d",
            "app_drag",
            json!({"app": "TextEdit", "from": [0, 0], "to": [800, 600]}),
        );
        let to: Vec<f64> = serde_json::from_value(drag["result"]["sent"]["to"].clone()).unwrap();
        assert_eq!(to, vec![400.0, 300.0]);
    }

    #[test]
    fn three_timeouts_restart_the_helper() {
        let fx = fixture();
        let mut c = shot_session(&fx);
        // Short only around the hanging keys, so spawn latency under a loaded
        // parallel run can't time out the setup or the recovery calls.
        fx.host.set_helper_timeout(Duration::from_millis(300));
        for i in 0..3 {
            let id = format!("k{i}");
            let out = c.call(&id, "app_key", json!({"app": "TextEdit", "keys": "hang"}));
            assert_eq!(out, json!({"id": id, "error": "timeout"}));
        }
        assert_eq!(fx.host.granted().len(), 1, "a restart keeps the grants");
        fx.host.set_helper_timeout(relay::HELPER_TIMEOUT);
        let shot = c.call("s9", "app_screenshot", json!({"app": "TextEdit"}));
        assert_eq!(shot["result"]["window"], 7, "{shot}");
        let starts = fx.log().iter().filter(|l| *l == "start").count();
        assert_eq!(starts, 2, "the stuck helper was replaced");
    }

    #[test]
    fn a_reply_resets_the_timeout_count() {
        let fx = fixture();
        let mut c = shot_session(&fx);
        fx.host.set_helper_timeout(Duration::from_millis(1000));
        let mut slow = 0;
        let mut timeout = |c: &mut Client, id: &str| {
            let out = c.call(id, "app_key", json!({"app": "TextEdit", "keys": "slower"}));
            assert_eq!(out, json!({"id": id, "error": "timeout"}));
            // Wait until the helper has finished the slow key, so the next
            // command is answered at once instead of queuing behind it.
            slow += 1;
            let deadline = Instant::now() + Duration::from_secs(5);
            while fx.log().iter().filter(|l| *l == "slower-done").count() < slow {
                assert!(Instant::now() < deadline, "the slow key never finished");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        timeout(&mut c, "k1");
        let ok = c.call("a", "app_key", json!({"app": "TextEdit", "keys": "a"}));
        assert!(ok.get("result").is_some(), "{ok}");
        timeout(&mut c, "k2");
        timeout(&mut c, "k3");
        let starts = fx.log().iter().filter(|l| *l == "start").count();
        assert_eq!(starts, 1, "a reply between timeouts resets the count");
    }

    #[test]
    fn a_watchdog_restart_invalidates_element_handles() {
        let fx = fixture();
        let mut c = shot_session(&fx);
        let found = c.call("f", "app_ax_find", json!({"app": "TextEdit", "query": "Save"}));
        assert_eq!(found["result"]["elements"][0]["element"], "3:0", "{found}");
        fx.host.set_helper_timeout(Duration::from_millis(500));
        for i in 0..3 {
            let id = format!("k{i}");
            let out = c.call(&id, "app_key", json!({"app": "TextEdit", "keys": "hang"}));
            assert_eq!(out, json!({"id": id, "error": "timeout"}));
        }
        fx.host.set_helper_timeout(relay::HELPER_TIMEOUT);
        // The fresh helper restarts its generations, so "3:0" must not reach it.
        let click = c.call("c", "app_click", json!({"app": "TextEdit", "element": "3:0"}));
        assert_eq!(click, json!({"id": "c", "error": "window_gone"}));
        assert_eq!(fx.logged("click"), 0, "the stale handle was never sent");
        // A new find works against the new helper.
        let again = c.call("f2", "app_ax_find", json!({"app": "TextEdit", "query": "Save"}));
        assert_eq!(again["result"]["elements"][0]["element"], "3:0", "{again}");
        let starts = fx.log().iter().filter(|l| *l == "start").count();
        assert_eq!(starts, 2, "the stuck helper was replaced");
    }
}
