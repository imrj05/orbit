//! The `app_*` relay tools: each validates its params, then goes through
//! [`relay::act`] (live grant for its action, window + last screenshot, the
//! helper command, the grant re-checked after). Coordinates the model sends
//! and gets back are always image pixels of the window's latest
//! `app_screenshot`; the helper works in window points.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{json, Value};

use super::host::{app_ended_midway, Guard, Shared, Shot};
use super::relay::{
    self, act, act_then, from_points, live_app, numbers, str_param, to_points, window_param,
    Outcome,
};
use super::{preview, Action, ErrorCode, RelayRequest};

/// `app_type` text limit, in UTF-16 code units (as the helper counts).
const MAX_TYPE_UNITS: usize = 2000;
/// `app_key` repeat range.
const MAX_KEY_REPEAT: u64 = 50;
/// `app_ax_find` query limit, in bytes.
const MAX_QUERY_BYTES: usize = 200;
/// `app_menu` path: items and bytes per item.
const MAX_MENU_DEPTH: usize = 6;
const MAX_MENU_ITEM_BYTES: usize = 128;
/// `app_batch` step limit.
const MAX_BATCH_STEPS: usize = 20;
/// Tools a batch step may name. `app_screenshot` / `app_zoom` only last.
const STEP_TOOLS: &[&str] = &[
    "app_screenshot",
    "app_zoom",
    "app_list_windows",
    "app_ax_find",
    "app_click",
    "app_type",
    "app_key",
    "app_scroll",
    "app_drag",
    "app_menu",
    "app_focus",
];

/// Routes every single (non-batch) tool that is not handled in `relay`.
pub(super) fn route(shared: &Arc<Shared>, tool: &str, request: &RelayRequest) -> Outcome {
    match tool {
        "list_apps" => list_apps(shared, request),
        "open_application" => open_application(shared, request),
        "app_screenshot" => screenshot(shared, request),
        "app_list_windows" => list_windows(shared, request),
        "app_zoom" => zoom(shared, request),
        "app_ax_find" => ax_find(shared, request),
        "app_click" => click(shared, request),
        "app_type" => type_text(shared, request),
        "app_key" => key(shared, request),
        "app_scroll" => scroll(shared, request),
        "app_drag" => drag(shared, request),
        "app_menu" => menu(shared, request),
        "app_focus" => focus(shared, request),
        _ => Err(ErrorCode::Internal.into()),
    }
}

/// The param `key`, unless absent or `null`.
fn present<'a>(params: &'a Value, key: &str) -> Option<&'a Value> {
    params.get(key).filter(|v| !v.is_null())
}

fn finite(value: Option<&Value>) -> Result<f64, ErrorCode> {
    value
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .ok_or(ErrorCode::Internal)
}

/// Running and installed apps; needs no grant.
fn list_apps(shared: &Arc<Shared>, request: &RelayRequest) -> Outcome {
    shared.helper_call_full(Some(&request.id), None, json!({"cmd": "list_apps"}))
}

/// Launches a granted app that was not running (without activating it) and
/// binds its pid to the grant. Any level may open. Already running: nothing
/// is launched. The reply carries no pid.
fn open_application(shared: &Arc<Shared>, request: &RelayRequest) -> Outcome {
    let app = str_param(&request.params, "app")?;
    let grant = live_app(shared, app)?;
    if grant.pid.is_some() {
        // Nothing was opened: no "Opened …" step for the dock.
        return Ok(json!({"app": grant.name, "launched": false}));
    }
    let step = preview::opened(&grant);
    let _acting = preview::acting(shared, step, None);
    let result = shared.helper_call_full(
        Some(&request.id),
        Some(Guard::Granted(&grant)),
        json!({"cmd": "open", "bundle": grant.bundle}),
    )?;
    let pid = result
        .get("pid")
        .and_then(Value::as_i64)
        .and_then(|p| i32::try_from(p).ok())
        .filter(|p| *p > 0)
        .ok_or(ErrorCode::Internal)?;
    let mut st = shared.lock();
    match st.grants.get(&grant.bundle).map(|g| g.pid) {
        Some(None) => {
            st.grants.bind_pid(&grant.bundle, pid);
        }
        // Bound meanwhile (a second open) to this same process.
        Some(Some(bound)) if bound == pid => {}
        // Released, or bound to another process, while the helper launched:
        // the launch may well have happened.
        _ => return Err(app_ended_midway()),
    }
    drop(st);
    // A pinned or followed window of this app can stream now it has a pid.
    shared.preview_sync();
    preview::report_open(shared, &grant);
    Ok(json!({"app": grant.name, "launched": true}))
}

fn screenshot(shared: &Arc<Shared>, request: &RelayRequest) -> Outcome {
    let window = window_param(&request.params)?;
    act_then(
        shared,
        request,
        Action::Observe,
        // Only an explicit window: otherwise the helper picks the main one.
        |_, _| {
            let mut cmd = json!({"cmd": "screenshot"});
            if let Some(w) = window {
                cmd["window"] = Value::from(w);
            }
            Ok(cmd)
        },
        |st, grant, _, mut result| {
            let shot_window = result.get("window").and_then(Value::as_u64);
            let frame = numbers::<4>(result.get("frame"));
            let size = numbers::<2>(result.get("size")).filter(|s| s[0] > 0.0 && s[1] > 0.0);
            let (Some(shot_window), Some(frame), Some(size)) = (shot_window, frame, size) else {
                return Err(ErrorCode::Internal.into());
            };
            // A window with no area is gone (minimized mid-capture, closing).
            if frame[2] <= 0.0 || frame[3] <= 0.0 {
                return Err(ErrorCode::WindowGone.into());
            }
            st.shots
                .insert((grant.bundle.clone(), shot_window), Shot { frame, size });
            st.last_window.insert(grant.bundle.clone(), shot_window);
            result["app"] = Value::from(grant.name.clone());
            Ok(result)
        },
    )
}

fn list_windows(shared: &Arc<Shared>, request: &RelayRequest) -> Outcome {
    act_then(
        shared,
        request,
        Action::Observe,
        |_, _| Ok(json!({"cmd": "windows"})),
        |_, grant, _, mut result| {
            result["app"] = Value::from(grant.name.clone());
            Ok(result)
        },
    )
}

/// A region of the last screenshot (image pixels) at up to 2×. The image is
/// for looking only: it does not become the window's screenshot.
fn zoom(shared: &Arc<Shared>, request: &RelayRequest) -> Outcome {
    let [x, y, w, h] = numbers::<4>(request.params.get("region")).ok_or(ErrorCode::Internal)?;
    act_then(
        shared,
        request,
        Action::Observe,
        |_, target| {
            let (window, shot) = target.shot()?;
            let [sw, sh] = shot.size;
            let inside = x >= 0.0 && y >= 0.0 && w > 0.0 && h > 0.0 && x + w <= sw && y + h <= sh;
            if !inside {
                return Err(ErrorCode::Internal);
            }
            let [_, _, fw, fh] = shot.frame;
            let (sx, sy) = (fw / sw, fh / sh);
            Ok(json!({
                "cmd": "zoom",
                "window": window,
                "frame": shot.frame,
                "region": [x * sx, y * sy, w * sx, h * sy],
            }))
        },
        |_, grant, _, mut result| {
            result["app"] = Value::from(grant.name.clone());
            Ok(result)
        },
    )
}

/// Elements of the last screenshotted window whose name matches `query`.
/// Frames come back in image pixels; elements outside the image are left
/// out. Handles are `"<generation>:<id>"`, valid until the next find.
fn ax_find(shared: &Arc<Shared>, request: &RelayRequest) -> Outcome {
    let query = str_param(&request.params, "query")?;
    if query.is_empty() || query.len() > MAX_QUERY_BYTES {
        return Err(ErrorCode::Internal.into());
    }
    act_then(
        shared,
        request,
        Action::Observe,
        |_, target| {
            let (window, _) = target.shot()?;
            Ok(json!({"cmd": "find", "window": window, "query": query}))
        },
        |st, grant, target, result| {
            let (window, shot) = target.shot()?;
            let generation = result
                .get("generation")
                .and_then(Value::as_u64)
                .ok_or(ErrorCode::Internal)?;
            let found = result
                .get("elements")
                .and_then(Value::as_array)
                .ok_or(ErrorCode::Internal)?;
            let [sw, sh] = shot.size;
            let mut elements = Vec::new();
            let mut points = HashMap::new();
            for e in found {
                let id = e
                    .get("id")
                    .and_then(Value::as_u64)
                    .ok_or(ErrorCode::Internal)?;
                let frame = numbers::<4>(e.get("frame")).ok_or(ErrorCode::Internal)?;
                let px = from_points(shot, frame);
                let (cx, cy) = (px[0] + px[2] / 2.0, px[1] + px[3] / 2.0);
                if !((0.0..sw).contains(&cx) && (0.0..sh).contains(&cy)) {
                    continue;
                }
                points.insert((generation, id), [(cx / sw) as f32, (cy / sh) as f32]);
                elements.push(json!({
                    "element": format!("{generation}:{id}"),
                    "role": e.get("role").cloned().unwrap_or(Value::Null),
                    "label": e.get("label").cloned().unwrap_or(Value::Null),
                    "frame": px,
                }));
            }
            st.elements
                .insert((grant.bundle.clone(), window), generation);
            // A new find makes every earlier handle refused.
            st.element_points = points;
            Ok(json!({"elements": elements}))
        },
    )
}

/// A click at image pixels (x, y) or on an `app_ax_find` element. A plain
/// left single or double click is `Click`; anything else is `Interact`.
fn click(shared: &Arc<Shared>, request: &RelayRequest) -> Outcome {
    let params = &request.params;
    let button = match present(params, "button") {
        None => "left",
        Some(b) => b
            .as_str()
            .filter(|b| matches!(*b, "left" | "right"))
            .ok_or(ErrorCode::Internal)?,
    };
    let count = match present(params, "count") {
        None => 1,
        Some(c) => c
            .as_u64()
            .filter(|c| matches!(c, 1 | 2))
            .ok_or(ErrorCode::Internal)?,
    };
    let modifiers: Vec<String> = match present(params, "modifiers") {
        None => Vec::new(),
        Some(m) => serde_json::from_value(m.clone()).map_err(|_| ErrorCode::Internal)?,
    };
    let point = match (present(params, "x"), present(params, "y")) {
        (None, None) => None,
        (x, y) => Some((finite(x)?, finite(y)?)),
    };
    if point.is_some() == present(params, "element").is_some() {
        return Err(ErrorCode::Internal.into());
    }
    let action = if button == "left" && modifiers.is_empty() {
        Action::Click
    } else {
        Action::Interact
    };
    act(shared, request, action, |_, target| {
        let mut cmd = json!({
            "cmd": "click",
            "button": button,
            "count": count,
            "modifiers": modifiers,
        });
        match (target.element, point) {
            (Some((generation, id)), _) => {
                cmd["window"] = Value::from(target.window()?);
                cmd["element"] = json!({"id": id, "generation": generation});
            }
            (None, Some((x, y))) => {
                let (window, shot) = target.shot()?;
                let (x, y) = to_points(shot, x, y).ok_or(ErrorCode::WindowGone)?;
                cmd["window"] = Value::from(window);
                cmd["frame"] = json!(shot.frame);
                cmd["x"] = json!(x);
                cmd["y"] = json!(y);
            }
            (None, None) => return Err(ErrorCode::Internal),
        }
        Ok(cmd)
    })
}

/// Types `text` into the focused element, or into an `app_ax_find` element.
fn type_text(shared: &Arc<Shared>, request: &RelayRequest) -> Outcome {
    let text = str_param(&request.params, "text")?;
    if text.is_empty() || text.encode_utf16().count() > MAX_TYPE_UNITS {
        return Err(ErrorCode::Internal.into());
    }
    act(shared, request, Action::Interact, |_, target| {
        let mut cmd = json!({"cmd": "type", "window": target.window()?, "text": text});
        if let Some((generation, id)) = target.element {
            cmd["element"] = json!({"id": id, "generation": generation});
        }
        Ok(cmd)
    })
}

/// Key combos such as `"cmd+shift+s return"`, `repeat` times (1–50).
fn key(shared: &Arc<Shared>, request: &RelayRequest) -> Outcome {
    let keys = str_param(&request.params, "keys")?;
    let repeat = match present(&request.params, "repeat") {
        None => 1,
        Some(r) => r
            .as_u64()
            .filter(|r| (1..=MAX_KEY_REPEAT).contains(r))
            .ok_or(ErrorCode::Internal)?,
    };
    if keys.trim().is_empty() {
        return Err(ErrorCode::Internal.into());
    }
    act(shared, request, Action::Interact, |_, target| {
        Ok(json!({"cmd": "key", "window": target.window()?, "keys": keys, "repeat": repeat}))
    })
}

/// Scrolls at image pixels (x, y). `dx`/`dy` pass through: positive `dy`
/// scrolls down (shows what is below), positive `dx` scrolls right.
fn scroll(shared: &Arc<Shared>, request: &RelayRequest) -> Outcome {
    let params = &request.params;
    let (x, y) = (finite(params.get("x"))?, finite(params.get("y"))?);
    let (dx, dy) = (finite(params.get("dx"))?, finite(params.get("dy"))?);
    act(shared, request, Action::Click, |_, target| {
        let (window, shot) = target.shot()?;
        let (x, y) = to_points(shot, x, y).ok_or(ErrorCode::WindowGone)?;
        Ok(json!({
            "cmd": "scroll", "window": window, "frame": shot.frame,
            "x": x, "y": y, "dx": dx, "dy": dy,
        }))
    })
}

/// Drags from one image-pixel point to another, both inside the image.
fn drag(shared: &Arc<Shared>, request: &RelayRequest) -> Outcome {
    let from = numbers::<2>(request.params.get("from")).ok_or(ErrorCode::Internal)?;
    let to = numbers::<2>(request.params.get("to")).ok_or(ErrorCode::Internal)?;
    act(shared, request, Action::Interact, |_, target| {
        let (window, shot) = target.shot()?;
        let from = to_points(shot, from[0], from[1]).ok_or(ErrorCode::WindowGone)?;
        let to = to_points(shot, to[0], to[1]).ok_or(ErrorCode::WindowGone)?;
        Ok(json!({
            "cmd": "drag", "window": window, "frame": shot.frame,
            "from": [from.0, from.1], "to": [to.0, to.1],
        }))
    })
}

/// Presses a menu-bar item by its exact titles, e.g. `["File", "New"]`.
fn menu(shared: &Arc<Shared>, request: &RelayRequest) -> Outcome {
    let path: Vec<String> = request
        .params
        .get("path")
        .cloned()
        .and_then(|p| serde_json::from_value(p).ok())
        .ok_or(ErrorCode::Internal)?;
    let fits = |item: &String| !item.is_empty() && item.len() <= MAX_MENU_ITEM_BYTES;
    if path.is_empty() || path.len() > MAX_MENU_DEPTH || !path.iter().all(fits) {
        return Err(ErrorCode::Internal.into());
    }
    act(shared, request, Action::Interact, |_, _| {
        Ok(json!({"cmd": "menu", "path": path}))
    })
}

/// Raises the window and activates the app: it takes focus from the user.
fn focus(shared: &Arc<Shared>, request: &RelayRequest) -> Outcome {
    act(shared, request, Action::Focus, |_, target| {
        Ok(json!({"cmd": "focus", "window": target.window()?}))
    })
}

/// Forgets a batch id's registration however the batch ends.
struct Batching<'a> {
    shared: &'a Shared,
    id: &'a str,
}

impl Drop for Batching<'_> {
    fn drop(&mut self) {
        self.shared.lock().batches.remove(self.id);
    }
}

/// Runs up to 20 `app_*` steps on one app, in order, each through
/// `relay::handle` (so every check applies), stopping at the first error or
/// at a cancel. A step that failed is never retried. The last step's image
/// (screenshot or zoom) comes back as `last_image`, not inside its result.
pub(super) fn batch(shared: &Arc<Shared>, conn: u64, request: &RelayRequest) -> Outcome {
    // First, so the entry the relay reader registered goes however this ends.
    let _batching = Batching {
        shared,
        id: &request.id,
    };
    let app = str_param(&request.params, "app")?;
    let raw = request
        .params
        .get("steps")
        .and_then(Value::as_array)
        .ok_or(ErrorCode::Internal)?;
    if raw.is_empty() || raw.len() > MAX_BATCH_STEPS {
        return Err(ErrorCode::Internal.into());
    }
    let last = raw.len() - 1;
    let mut steps = Vec::with_capacity(raw.len());
    for (i, step) in raw.iter().enumerate() {
        let tool = str_param(step, "tool")?;
        if !STEP_TOOLS.contains(&tool) {
            return Err(ErrorCode::Internal.into());
        }
        if matches!(tool, "app_screenshot" | "app_zoom") && i != last {
            return Err(ErrorCode::Internal.into());
        }
        let mut params = match present(step, "params") {
            None => json!({}),
            Some(p) if p.is_object() => p.clone(),
            Some(_) => return Err(ErrorCode::Internal.into()),
        };
        params["app"] = Value::from(app);
        steps.push((tool.to_owned(), params));
    }

    let mut done: Vec<Value> = Vec::new();
    let mut stopped_at = None;
    let mut last_image = None;
    for (i, (tool, params)) in steps.into_iter().enumerate() {
        if shared.lock().batch_cancelled(&request.id) {
            done.push(json!({"tool": tool, "ok": false, "error": ErrorCode::Cancelled}));
            stopped_at = Some(i);
            break;
        }
        // The batch's own id, so a relay cancel reaches the step's command.
        let step = RelayRequest {
            id: request.id.clone(),
            tool: tool.clone(),
            params,
        };
        let reply = relay::handle(shared, conn, step);
        match (reply.result, reply.error) {
            (Some(mut result), None) => {
                if i == last {
                    last_image = result.as_object_mut().and_then(|r| r.remove("jpeg"));
                }
                done.push(json!({"tool": tool, "ok": true, "result": result}));
            }
            (_, error) => {
                let error = error.unwrap_or(ErrorCode::Internal);
                let mut step = json!({"tool": tool, "ok": false, "error": error});
                // The step's own text (e.g. an action a revoke cut off).
                if let Some(message) = reply.message {
                    step["message"] = Value::from(message);
                }
                done.push(step);
                stopped_at = Some(i);
                break;
            }
        }
    }
    let mut reply = json!({"steps": done});
    if let Some(i) = stopped_at {
        reply["stopped_at"] = Value::from(i);
    }
    if let Some(image) = last_image {
        reply["last_image"] = image;
    }
    Ok(reply)
}
