//! Relay tool routing: one request from the pi extension in, one reply out.
//! Every check against the grant table happens here, before the helper is
//! asked to look at or touch anything.

use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use super::host::{Answer, HostEvent, PendingAccess, Shared, Shot};
use super::{Action, AppIdentity, ErrorCode, Level, RelayReply, RelayRequest};

/// How long an access card waits for the user before it is withdrawn.
pub(super) const ACCESS_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// How long one helper command may take before it is cancelled.
pub(super) const HELPER_TIMEOUT: Duration = Duration::from_secs(30);

type Outcome = Result<Value, ErrorCode>;

/// Routes one relay request on its own thread; may block on the helper or
/// the user. `conn` is the relay connection it arrived on.
pub(super) fn handle(shared: &Arc<Shared>, conn: u64, request: RelayRequest) -> RelayReply {
    let id = request.id.clone();
    let outcome = match request.tool.as_str() {
        "request_access" => request_access(shared, conn, &request),
        "list_granted_applications" => Ok(json!({"apps": shared.lock().grants.list()})),
        "app_release" => release(shared, &request.params),
        "app_screenshot" => screenshot(shared, &request),
        "app_click" => click(shared, &request),
        _ => Err(ErrorCode::Internal),
    };
    match outcome {
        Ok(result) => RelayReply {
            id,
            result: Some(result),
            error: None,
        },
        Err(code) => RelayReply {
            id,
            result: None,
            error: Some(code),
        },
    }
}

fn str_param<'a>(params: &'a Value, key: &str) -> Result<&'a str, ErrorCode> {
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
    let view_only = request.params.get("maxLevel").and_then(Value::as_str) == Some("view");

    let cancelled = || shared.lock().resolve_cancelled(&request.id);
    let mut apps: Vec<AppIdentity> = Vec::new();
    // Apps that never reached a card, with why: `blocked` (policy, a locked
    // screen, an app Orbit never controls) or `unsupported_by_app` (not
    // running, no such app). Never reported as denied: no one said no.
    let mut unavailable: Vec<(String, ErrorCode)> = Vec::new();
    for name in names {
        if cancelled() {
            return Err(ErrorCode::Cancelled);
        }
        let resolved = shared.helper_call(
            Some(&request.id),
            None,
            json!({"cmd": "resolve", "app": name}),
        );
        if cancelled() {
            return Err(ErrorCode::Cancelled);
        }
        match resolved {
            Ok(value) => {
                let mut app: AppIdentity =
                    serde_json::from_value(value).map_err(|_| ErrorCode::Internal)?;
                if view_only {
                    app.level = Level::View;
                }
                if !apps.iter().any(|a| a.bundle == app.bundle) {
                    apps.push(app);
                }
            }
            Err(code @ (ErrorCode::Blocked | ErrorCode::UnsupportedByApp)) => {
                unavailable.push((name, code));
            }
            Err(code) => return Err(code),
        }
    }
    let unavailable_json: Vec<Value> = unavailable
        .iter()
        .map(|(name, code)| json!({"name": name, "code": code}))
        .collect();
    if apps.is_empty() {
        // Every app blocked: computer use is off, the screen is locked, or
        // the policy refuses them all. Say so as the error it is.
        if unavailable.iter().all(|(_, code)| *code == ErrorCode::Blocked) {
            return Err(ErrorCode::Blocked);
        }
        return Ok(json!({"granted": [], "denied": [], "unavailable": unavailable_json}));
    }

    let (tx, rx) = mpsc::channel();
    {
        let mut st = shared.lock();
        // The relay that asked may have gone, or cancelled, while the helper
        // resolved: checked under the same lock that raises the card.
        if !st.relay_is(conn) || st.resolve_cancelled(&request.id) {
            return Err(ErrorCode::Cancelled);
        }
        if st.access.contains_key(&request.id) {
            return Err(ErrorCode::Internal);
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
    let answer = match rx.recv_timeout(ACCESS_TIMEOUT) {
        Ok(answer) => answer,
        Err(_) => {
            let mut st = shared.lock();
            if st.access.remove(&request.id).is_some() {
                shared.emit(HostEvent::AccessWithdrawn {
                    request: request.id.clone(),
                });
                Answer::Denied
            } else {
                // Answered in the instant the wait gave up: take the answer.
                drop(st);
                rx.try_recv().unwrap_or(Answer::Denied)
            }
        }
    };
    match answer {
        Answer::Granted(granted) => {
            let granted: Vec<Value> = granted
                .iter()
                .map(|a| json!({"name": a.name, "bundle": a.bundle, "level": a.level}))
                .collect();
            Ok(json!({"granted": granted, "denied": [], "unavailable": unavailable_json}))
        }
        // The card was answered no, or left unanswered until it timed out.
        Answer::Denied => {
            let denied: Vec<String> = apps.into_iter().map(|a| a.name).collect();
            Ok(json!({"granted": [], "denied": denied, "unavailable": unavailable_json}))
        }
        Answer::Cancelled => Err(ErrorCode::Cancelled),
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
fn live_grant(shared: &Shared, app: &str, action: Action) -> Result<AppIdentity, ErrorCode> {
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
        st.release(&grant.bundle);
        drop(st);
        shared.emit(HostEvent::Revoked(vec![grant]));
        return Err(ErrorCode::NotGranted);
    }
    st.grants.check(&grant.bundle, grant.pid, action).cloned()
}

fn release(shared: &Shared, params: &Value) -> Outcome {
    let app = str_param(params, "app")?;
    let mut st = shared.lock();
    let found = st
        .grants
        .list()
        .into_iter()
        .find(|g| g.bundle == app || g.name == app);
    let Some(grant) = found else {
        return Ok(json!({"released": false}));
    };
    st.release(&grant.bundle);
    drop(st);
    shared.emit(HostEvent::Revoked(vec![grant]));
    Ok(json!({"released": true}))
}

fn window_param(params: &Value) -> Result<Option<u64>, ErrorCode> {
    match params.get("window") {
        None | Some(Value::Null) => Ok(None),
        Some(w) => w.as_u64().map(Some).ok_or(ErrorCode::Internal),
    }
}

fn numbers<const N: usize>(value: Option<&Value>) -> Option<[f64; N]> {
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

fn screenshot(shared: &Arc<Shared>, request: &RelayRequest) -> Outcome {
    let app = str_param(&request.params, "app")?;
    let window = window_param(&request.params)?;
    let grant = live_grant(shared, app, Action::Observe)?;
    let mut cmd = json!({"cmd": "screenshot", "pid": grant.pid, "bundle": grant.bundle});
    if let Some(w) = window {
        cmd["window"] = Value::from(w);
    }
    let mut result = shared.helper_call(Some(&request.id), Some((&grant, Action::Observe)), cmd)?;
    let shot_window = result.get("window").and_then(Value::as_u64);
    let frame = numbers::<4>(result.get("frame"));
    let size = numbers::<2>(result.get("size")).filter(|s| s[0] > 0.0 && s[1] > 0.0);
    let (Some(shot_window), Some(frame), Some(size)) = (shot_window, frame, size) else {
        return Err(ErrorCode::Internal);
    };
    let mut st = shared.lock();
    // The grant may have been revoked while the helper captured.
    st.grants
        .check(&grant.bundle, grant.pid, Action::Observe)
        .map_err(|_| ErrorCode::NotGranted)?;
    st.shots
        .insert((grant.bundle.clone(), shot_window), Shot { frame, size });
    st.last_window.insert(grant.bundle.clone(), shot_window);
    drop(st);
    result["app"] = Value::from(grant.name);
    Ok(result)
}

/// Converts a point in screenshot image pixels to window points.
fn to_points(shot: Shot, x: f64, y: f64) -> Option<(f64, f64)> {
    let [_, _, fw, fh] = shot.frame;
    let [sw, sh] = shot.size;
    let inside = x.is_finite() && y.is_finite() && (0.0..sw).contains(&x) && (0.0..sh).contains(&y);
    inside.then(|| (x * fw / sw, y * fh / sh))
}

fn click(shared: &Arc<Shared>, request: &RelayRequest) -> Outcome {
    let params = &request.params;
    let app = str_param(params, "app")?;
    let window = window_param(params)?;
    let x = params
        .get("x")
        .and_then(Value::as_f64)
        .ok_or(ErrorCode::Internal)?;
    let y = params
        .get("y")
        .and_then(Value::as_f64)
        .ok_or(ErrorCode::Internal)?;
    let grant = live_grant(shared, app, Action::Click)?;
    let (window, shot) = {
        let st = shared.lock();
        let window = window
            .or_else(|| st.last_window.get(&grant.bundle).copied())
            .ok_or(ErrorCode::WindowGone)?;
        let shot = st
            .shots
            .get(&(grant.bundle.clone(), window))
            .copied()
            .ok_or(ErrorCode::WindowGone)?;
        (window, shot)
    };
    let (x_pt, y_pt) = to_points(shot, x, y).ok_or(ErrorCode::WindowGone)?;
    let result = shared.helper_call(
        Some(&request.id),
        Some((&grant, Action::Click)),
        json!({
            "cmd": "click",
            "pid": grant.pid,
            "bundle": grant.bundle,
            "window": window,
            "frame": shot.frame,
            "x": x_pt,
            "y": y_pt,
        }),
    )?;
    // Revoked while the helper acted: the model must not be told it worked.
    shared
        .lock()
        .grants
        .check(&grant.bundle, grant.pid, Action::Click)
        .map_err(|_| ErrorCode::NotGranted)?;
    Ok(result)
}
