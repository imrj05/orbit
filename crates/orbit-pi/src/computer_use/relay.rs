//! Relay tool routing: one request from the pi extension in, one reply out.
//! Every check against the grant table happens here, before the helper is
//! asked to look at or touch anything. The per-tool `app_*` routes live in
//! `tools.rs`; they all go through [`act`].

use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use super::host::{app_ended_midway, Answer, Capability, Guard, HostEvent, PendingAccess, Shared, Shot, State};
use super::{
    preview, screen, tools, Action, AppIdentity, ErrorCode, Failure, Level, RelayReply,
    RelayRequest, wire,
};

/// How long an access card waits for the user before it is withdrawn.
pub(super) const ACCESS_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// How long one helper command may take before it is cancelled. `app_type`
/// of 2000 characters (~10 s) and `open` (up to 10 s) fit well inside.
pub(super) const HELPER_TIMEOUT: Duration = Duration::from_secs(30);

/// A tool's result, or its error code with any model-facing text.
pub(super) type Outcome = Result<Value, Failure>;

/// Routes one relay request on its own thread; may block on the helper or
/// the user. `conn` is the relay connection it arrived on.
pub(super) fn handle(shared: &Arc<Shared>, conn: u64, request: RelayRequest) -> RelayReply {
    let id = request.id.clone();
    let outcome: Result<Value, Failure> = match request.tool.as_str() {
        "request_access" => request_access(shared, conn, &request),
        "list_granted_applications" => Ok(json!({"apps": shared.lock().grants.list()})),
        "app_release" => release(shared, &request.params),
        "app_batch" => tools::batch(shared, conn, &request),
        tool if screen::is_tool(tool) => screen::route(shared, conn, &request),
        tool => tools::route(shared, tool, &request),
    };
    match outcome {
        Ok(result) => RelayReply {
            id,
            result: Some(result),
            error: None,
            message: None,
        },
        Err(failure) => RelayReply {
            id,
            result: None,
            error: Some(failure.code),
            message: failure.message,
        },
    }
}

pub(super) fn str_param<'a>(params: &'a Value, key: &str) -> Result<&'a str, ErrorCode> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or(ErrorCode::Internal)
}

fn request_access(shared: &Arc<Shared>, conn: u64, request: &RelayRequest) -> Outcome {
    // First, so the entry the relay reader registered goes however this ends.
    let _resolving = Resolving {
        shared,
        id: &request.id,
    };
    let names: Vec<String> = request
        .params
        .get("apps")
        .and_then(Value::as_array)
        .ok_or(ErrorCode::Internal)?
        .iter()
        .map(|v| v.as_str().map(str::to_owned).ok_or(ErrorCode::Internal))
        .collect::<Result<_, _>>()?;
    if names.is_empty() {
        return Err(ErrorCode::Internal.into());
    }
    let view_only = request.params.get("maxLevel").and_then(Value::as_str) == Some("view");
    // Before resolving: with app control off the helper refuses every app.
    // The person can turn it on from the chat; if they do not, the model
    // hears why, not a bare `blocked`.
    if let Err(off) = app_control_on(shared) {
        ask_for_app_control(shared, conn, request, off)?;
    }

    let cancelled = || shared.lock().resolve_cancelled(&request.id);
    let mut apps: Vec<AppIdentity> = Vec::new();
    // Apps that never reached a card, with why: `blocked` (policy, a locked
    // screen, an app Orbit never controls), `unsupported_by_app` (no such
    // app) or `in_use` (another chat holds it; its label rides along). Never
    // reported as denied: no one said no. An installed app that is not
    // running resolves with `pid: null` and is a normal candidate.
    let mut unavailable: Vec<Unavailable> = Vec::new();
    for name in names {
        if cancelled() {
            return Err(ErrorCode::Cancelled.into());
        }
        let resolved = shared.helper_call(
            Some(&request.id),
            None,
            json!({"cmd": "resolve", "app": name}),
        );
        if cancelled() {
            return Err(ErrorCode::Cancelled.into());
        }
        match resolved {
            Ok(value) => {
                let mut app: AppIdentity =
                    serde_json::from_value(value).map_err(|_| ErrorCode::Internal)?;
                if view_only {
                    app.level = Level::View;
                }
                // Not under `state`: the lock map is a leaf (R1).
                if let Some(chat) = shared.locks.app_holder(shared.session, &app.bundle) {
                    if !unavailable.iter().any(|u| u.name == app.name) {
                        unavailable.push(Unavailable::in_use(app.name, chat));
                    }
                } else if !apps.iter().any(|a| a.bundle == app.bundle) {
                    apps.push(app);
                }
            }
            Err(code @ (ErrorCode::Blocked | ErrorCode::UnsupportedByApp)) => {
                unavailable.push(Unavailable {
                    name,
                    code,
                    chat: None,
                });
            }
            Err(code) => return Err(code.into()),
        }
    }
    if apps.is_empty() {
        // Every app blocked: computer use is off, the screen is locked, or
        // the policy refuses them all. Say so as the error it is.
        if unavailable.iter().all(|u| u.code == ErrorCode::Blocked) {
            return Err(ErrorCode::Blocked.into());
        }
        return Ok(
            json!({"granted": [], "denied": [], "unavailable": Unavailable::json(&unavailable)}),
        );
    }

    // Again: Settings may have turned app control off while the helper
    // resolved (its switch withdraws open cards, not one about to open).
    app_control_on(shared)?;
    let (tx, rx) = mpsc::channel();
    {
        let mut st = shared.lock();
        // The relay that asked may have gone, or cancelled, while the helper
        // resolved: checked under the same lock that raises the card.
        if !st.relay_is(conn) || st.resolve_cancelled(&request.id) {
            return Err(ErrorCode::Cancelled.into());
        }
        if st.access.contains_key(&request.id) {
            return Err(ErrorCode::Internal.into());
        }
        st.access.insert(
            request.id.clone(),
            PendingAccess {
                apps: apps.clone(),
                answer: tx,
            },
        );
        shared.emit(HostEvent::AccessRequested {
            request: request.id.clone(),
            apps: apps.clone(),
        });
    }
    match wait_for_card(shared, &request.id, &rx).unwrap_or(Answer::Denied) {
        Answer::Granted { granted, in_use } => {
            let granted: Vec<Value> = granted
                .iter()
                .map(|a| json!({"name": a.name, "bundle": a.bundle, "level": a.level}))
                .collect();
            unavailable.extend(
                in_use
                    .into_iter()
                    .map(|(name, chat)| Unavailable::in_use(name, chat)),
            );
            Ok(
                json!({"granted": granted, "denied": [], "unavailable": Unavailable::json(&unavailable)}),
            )
        }
        // The card was answered no, or left unanswered until it timed out.
        Answer::Denied => {
            let denied: Vec<String> = apps.into_iter().map(|a| a.name).collect();
            Ok(
                json!({"granted": [], "denied": denied, "unavailable": Unavailable::json(&unavailable)}),
            )
        }
        Answer::Cancelled => Err(ErrorCode::Cancelled.into()),
        Answer::Withdrawn(why) => Err(Failure::with(ErrorCode::Cancelled, why)),
    }
}

/// Waits for the card `id` raised. `None` when no one answered in time; the
/// card is withdrawn then.
fn wait_for_card(shared: &Shared, id: &str, rx: &mpsc::Receiver<Answer>) -> Option<Answer> {
    if let Ok(answer) = rx.recv_timeout(ACCESS_TIMEOUT) {
        return Some(answer);
    }
    let mut st = shared.lock();
    if st.access.remove(id).is_some() {
        shared.emit(HostEvent::AccessWithdrawn {
            request: id.to_owned(),
        });
        return None;
    }
    // Answered in the instant the wait gave up: take the answer.
    drop(st);
    rx.try_recv().ok()
}

/// App control is off: ask the person, on a card, to turn it on, and go on
/// once it is (`Ok`). Only the person's press changes the setting, and each
/// app still gets its own card after it. A no holds for the rest of the chat,
/// so the agent cannot keep asking.
fn ask_for_app_control(
    shared: &Arc<Shared>,
    conn: u64,
    request: &RelayRequest,
    off: Failure,
) -> Result<(), Failure> {
    let declined = || Failure::with(ErrorCode::Blocked, wire::APP_CONTROL_DECLINED);
    let (tx, rx) = mpsc::channel();
    {
        let mut st = shared.lock();
        if st.app_control_declined {
            return Err(declined());
        }
        if !st.relay_is(conn) || st.resolve_cancelled(&request.id) {
            return Err(ErrorCode::Cancelled.into());
        }
        if st.access.contains_key(&request.id) {
            return Err(ErrorCode::Internal.into());
        }
        st.access.insert(
            request.id.clone(),
            PendingAccess {
                apps: Vec::new(),
                answer: tx,
            },
        );
        shared.emit(HostEvent::AppControlRequested {
            request: request.id.clone(),
        });
    }
    match wait_for_card(shared, &request.id, &rx) {
        // The setting was written, or could not be: read what it is now.
        Some(Answer::Granted { .. }) => app_control_on(shared),
        Some(Answer::Denied) => {
            let mut st = shared.lock();
            // Not for a chat that has since taken this one's place.
            st.app_control_declined |= st.relay_is(conn);
            Err(declined())
        }
        Some(Answer::Cancelled) => Err(ErrorCode::Cancelled.into()),
        Some(Answer::Withdrawn(why)) => Err(Failure::with(ErrorCode::Cancelled, why)),
        None => Err(off),
    }
}

/// Whether Settings has app control (and computer use) on; off is `blocked`
/// with the text saying which switch. Reads the policy file: never call with
/// `state` held.
fn app_control_on(shared: &Shared) -> Result<(), Failure> {
    match shared.capability("app") {
        Capability::On => Ok(()),
        Capability::Off => Err(Failure::with(ErrorCode::Blocked, wire::APP_CONTROL_OFF)),
        Capability::MasterOff => Err(Failure::with(ErrorCode::Blocked, wire::COMPUTER_USE_OFF)),
    }
}

/// An app that never reached (or left) the card, and why.
struct Unavailable {
    name: String,
    code: ErrorCode,
    /// For `in_use`: the label of the chat holding the app.
    chat: Option<String>,
}

impl Unavailable {
    fn in_use(name: String, chat: String) -> Self {
        Self {
            name,
            code: ErrorCode::InUse,
            chat: Some(chat),
        }
    }

    fn json(all: &[Self]) -> Vec<Value> {
        all.iter()
            .map(|u| match &u.chat {
                Some(chat) => json!({"name": u.name, "code": u.code, "chat": chat}),
                None => json!({"name": u.name, "code": u.code}),
            })
            .collect()
    }
}

/// Forgets a `request_access` id's resolving entry however the call ends.
struct Resolving<'a> {
    shared: &'a Shared,
    id: &'a str,
}

impl Drop for Resolving<'_> {
    fn drop(&mut self) {
        self.shared.lock().resolving.remove(self.id);
    }
}

/// The grant `app` names (bundle id exactly, or app name), if its process
/// is still alive and the grant permits `action`. A dead process voids it.
pub(super) fn live_grant(
    shared: &Arc<Shared>,
    app: &str,
    action: Action,
) -> Result<AppIdentity, ErrorCode> {
    let grant = live_app(shared, app)?;
    shared
        .lock()
        .grants
        .check(&grant.bundle, grant.pid, action)
        .cloned()
}

/// The grant `app` names at any level, if its process is still alive (or it
/// was granted while not running). A dead process voids it.
pub(super) fn live_app(shared: &Arc<Shared>, app: &str) -> Result<AppIdentity, ErrorCode> {
    let mut st = shared.lock();
    let grant = st
        .grants
        .list()
        .into_iter()
        .find(|g| g.bundle == app || g.name == app)
        .ok_or(ErrorCode::NotGranted)?;
    // SAFETY: signal 0 only checks that the pid exists; nothing is sent.
    let alive = grant
        .pid
        .is_none_or(|pid| pid > 0 && unsafe { libc::kill(pid, 0) } == 0);
    if !alive {
        let spawn = st.release(&grant.bundle);
        drop(st);
        shared.revoked(vec![grant]);
        if spawn {
            shared.preview_start_helper();
        }
        return Err(ErrorCode::NotGranted);
    }
    Ok(grant)
}

/// `app_release`: the same path as Settings' Revoke ([`Shared::release_app`]).
fn release(shared: &Arc<Shared>, params: &Value) -> Outcome {
    let app = str_param(params, "app")?;
    Ok(json!({"released": shared.release_app(app).is_some()}))
}

pub(super) fn window_param(params: &Value) -> Result<Option<u64>, ErrorCode> {
    match params.get("window") {
        None | Some(Value::Null) => Ok(None),
        Some(w) => w.as_u64().map(Some).ok_or(ErrorCode::Internal),
    }
}

pub(super) fn numbers<const N: usize>(value: Option<&Value>) -> Option<[f64; N]> {
    let items = value?.as_array()?;
    if items.len() != N {
        return None;
    }
    let mut out = [0.0; N];
    for (slot, item) in out.iter_mut().zip(items) {
        *slot = item.as_f64().filter(|n| n.is_finite())?;
    }
    Some(out)
}

/// Converts a point in screenshot image pixels to window points.
pub(super) fn to_points(shot: Shot, x: f64, y: f64) -> Option<(f64, f64)> {
    let [_, _, fw, fh] = shot.frame;
    let [sw, sh] = shot.size;
    let inside = x.is_finite() && y.is_finite() && (0.0..sw).contains(&x) && (0.0..sh).contains(&y);
    inside.then(|| (x * fw / sw, y * fh / sh))
}

/// Converts a rect in window points to screenshot image pixels (the inverse
/// of [`to_points`]).
pub(super) fn from_points(shot: Shot, rect: [f64; 4]) -> [f64; 4] {
    let [_, _, fw, fh] = shot.frame;
    let [sw, sh] = shot.size;
    let (sx, sy) = (sw / fw, sh / fh);
    [rect[0] * sx, rect[1] * sy, rect[2] * sx, rect[3] * sy]
}

/// What a tool acts on in the granted app: the window (the `window` param,
/// else the element's window, else the last screenshotted one), that
/// window's last screenshot, and the element handle, if the tool took one.
pub(super) struct Target {
    pub window: Option<u64>,
    pub shot: Option<Shot>,
    /// (generation, id) from an `app_ax_find` handle `"<generation>:<id>"`.
    pub element: Option<(u64, u64)>,
    /// Where that element was found, as a fraction of its window.
    pub element_at: Option<[f32; 2]>,
}

impl Target {
    pub(super) fn window(&self) -> Result<u64, ErrorCode> {
        self.window.ok_or(ErrorCode::WindowGone)
    }
    /// The window and its last screenshot, for tools that take coordinates.
    pub(super) fn shot(&self) -> Result<(u64, Shot), ErrorCode> {
        Ok((self.window()?, self.shot.ok_or(ErrorCode::WindowGone)?))
    }
}

/// Parses an element handle `"<generation>:<id>"`.
fn element_param(params: &Value) -> Result<Option<(u64, u64)>, ErrorCode> {
    match params.get("element") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => {
            let (generation, id) = v
                .as_str()
                .and_then(|s| s.split_once(':'))
                .ok_or(ErrorCode::Internal)?;
            match (generation.parse(), id.parse()) {
                (Ok(generation), Ok(id)) => Ok(Some((generation, id))),
                _ => Err(ErrorCode::Internal),
            }
        }
    }
}

/// One app action: the live grant for `action`, the window and its last
/// screenshot, `build` the helper command (`pid` and `bundle` are added
/// here), the helper call (checked and voidable under the state lock), then
/// the grant re-checked: a revoke while the helper worked is `not_granted`.
pub(super) fn act(
    shared: &Arc<Shared>,
    request: &RelayRequest,
    action: Action,
    build: impl FnOnce(&AppIdentity, &Target) -> Result<Value, ErrorCode>,
) -> Outcome {
    act_then(shared, request, action, build, |_, _, _, result| Ok(result))
}

/// [`act`], with `finish` run on the helper's result under the same lock as
/// the re-check (it must not block): records a screenshot, an element table.
pub(super) fn act_then(
    shared: &Arc<Shared>,
    request: &RelayRequest,
    action: Action,
    build: impl FnOnce(&AppIdentity, &Target) -> Result<Value, ErrorCode>,
    finish: impl FnOnce(&mut State, &AppIdentity, &Target, Value) -> Outcome,
) -> Outcome {
    let params = &request.params;
    let app = str_param(params, "app")?;
    let window = window_param(params)?;
    let element = match request.tool.as_str() {
        "app_click" | "app_type" => element_param(params)?,
        _ => None,
    };
    let grant = live_grant(shared, app, action)?;
    let target = {
        let st = shared.lock();
        let window = match element {
            Some((generation, _)) => {
                // Generations are unique across the helper's windows.
                let found = st
                    .elements
                    .iter()
                    .find(|((bundle, _), g)| *bundle == grant.bundle && **g == generation)
                    .map(|((_, w), _)| *w)
                    .ok_or(ErrorCode::WindowGone)?;
                if window.is_some_and(|w| w != found) {
                    return Err(ErrorCode::WindowGone.into());
                }
                Some(found)
            }
            None => window.or_else(|| st.last_window.get(&grant.bundle).copied()),
        };
        let shot = window.and_then(|w| st.shots.get(&(grant.bundle.clone(), w)).copied());
        Target {
            window,
            shot,
            element,
            element_at: element.and_then(|key| st.element_points.get(&key).copied()),
        }
    };
    let mut cmd = build(&grant, &target)?;
    if !cmd.is_object() {
        return Err(ErrorCode::Internal.into());
    }
    cmd["pid"] = json!(grant.pid);
    cmd["bundle"] = Value::from(grant.bundle.clone());
    let _acting = preview::begin(shared, request, &grant, &target);
    let result =
        shared.helper_call_full(Some(&request.id), Some(Guard::Act(&grant, action)), cmd)?;
    let mut st = shared.lock();
    // Revoked while the helper acted: the model must not be told it worked,
    // nor (for an action) that it did not.
    st.grants
        .check(&grant.bundle, grant.pid, action)
        .map_err(|_| match action {
            Action::Observe => Failure::from(ErrorCode::NotGranted),
            _ => app_ended_midway(),
        })?;
    let out = finish(&mut st, &grant, &target, result)?;
    // Still under the re-check's lock: the dock's report and the stream's
    // target follow only what really happened.
    preview::report(shared, st, request, &grant, &target);
    Ok(out)
}
