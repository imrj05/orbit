//! The live preview of one granted window (the Computer dock) and the
//! per-action reports the dock draws.
//!
//! The host keeps one slot per session: the latest frame, replaced on every
//! frame and never queued, or why the stream stopped. It streams only while
//! the UI wants it (`set_preview_wanted(true)`: this session is on screen and
//! its dock is visible). The target is the current display while the session
//! holds full-screen control (Orbit's own windows left out), else the pinned
//! window while its grant is live, else the window of the last successful
//! action. `preview_start` and
//! `preview_stop` are fire-and-forget: queued on the helper's writer under the
//! state lock, their replies dropped by the reader (no `calls` entry). Frames
//! go only to this slot, never to the relay socket, pi or the model.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, MutexGuard};

use base64::Engine as _;
use serde_json::{json, Map, Value};

use super::host::{ComputerUseHost, HostEvent, Shared, State};
use super::relay::{numbers, Target};
use super::{AppIdentity, RelayRequest};

/// The latest frame of the streamed window (`jpeg` already decoded).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PreviewFrame {
    pub serial: u64,
    /// The window's app; empty for a display (full-screen control).
    pub bundle: String,
    /// The window id, or the display id when `bundle` is empty.
    pub window: u64,
    pub jpeg: Vec<u8>,
    pub size: [u32; 2],
    pub title: String,
}

/// Why a stream ended: the helper's own `preview_stopped` reasons, or Stop
/// / a release (`Revoked`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PreviewStop {
    WindowGone,
    Blocked,
    Console,
    Revoked,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) enum PreviewState {
    #[default]
    Idle,
    Live(PreviewFrame),
    Stopped {
        window: u64,
        reason: PreviewStop,
    },
}

/// A window the dock can pin: a live grant's window that has a screenshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreviewWindow {
    pub bundle: String,
    pub app: String,
    pub window: u64,
    pub title: String,
}

/// One successful app tool, for the dock's action line and ring. `point` is
/// a fraction (0..1) of `window`, from the screenshot the tool used; the
/// ring shows only over that same window.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Acted {
    pub app: String,
    pub action: ActedKind,
    pub window: Option<u64>,
    pub point: Option<[f32; 2]>,
}

/// An action that is starting: what [`Acted`] will say if it succeeds, and
/// where on the desktop it aims. Every one is followed by an
/// [`HostEvent::ActingEnded`] with its `serial`, however the action ends.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Acting {
    pub serial: u64,
    pub step: Acted,
    /// `None` for an action with no point, and under full control, where the
    /// real pointer moves.
    pub aim: Option<Aim>,
}

/// Where an app action lands on the desktop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Aim {
    pub pid: i32,
    pub window: u64,
    /// A fraction (0..1) of the window, so the aim follows a window that
    /// moved since its screenshot.
    pub at: [f32; 2],
}

/// Reports an action's end when it goes out of scope, so no early return can
/// leave the UI saying the agent is still clicking.
pub(super) struct ActingGuard<'a> {
    shared: &'a Shared,
    serial: u64,
}

impl Drop for ActingGuard<'_> {
    fn drop(&mut self) {
        self.shared.emit(HostEvent::ActingEnded(self.serial));
    }
}

/// Reports that `step` is starting. Hold the guard until it has ended.
pub(super) fn acting(shared: &Shared, step: Acted, aim: Option<Aim>) -> ActingGuard<'_> {
    static SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let serial = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    shared.emit(HostEvent::Acting(Acting { serial, step, aim }));
    ActingGuard { shared, serial }
}

/// [`acting`] for an app tool; `None` for one the dock does not show.
pub(super) fn begin<'a>(
    shared: &'a Shared,
    request: &RelayRequest,
    grant: &AppIdentity,
    target: &Target,
) -> Option<ActingGuard<'a>> {
    let action = kind(&request.tool, &request.params)?;
    let point = point(&request.tool, &request.params, target);
    let aim = match (grant.pid, target.window, point) {
        (Some(pid), Some(window), Some(at)) => Some(Aim { pid, window, at }),
        _ => None,
    };
    let step = Acted {
        app: grant.name.clone(),
        action,
        window: target.window,
        point,
    };
    Some(acting(shared, step, aim))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ActedKind {
    Screenshot,
    Zoom,
    Find,
    Click,
    RightClick,
    DoubleClick,
    Type(String),
    Key(String),
    Scroll,
    Drag,
    Menu(Vec<String>),
    Focus,
    Open,
    /// The pointer moved (full-screen control only).
    Move,
}

/// (bundle id, window id).
type WindowKey = (String, u64);

/// What a stream shows: one app window, or a whole display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum StreamKey {
    Window(WindowKey),
    Display(u64),
}

impl StreamKey {
    /// The id the helper's `preview` lines carry as `window`.
    fn id(&self) -> u64 {
        match self {
            Self::Window((_, window)) => *window,
            Self::Display(display) => *display,
        }
    }

    /// Whether a revocation of `bundle` (`None`: everything) ends it.
    fn hit_by(&self, bundle: Option<&str>) -> bool {
        match self {
            Self::Window((b, _)) => bundle.is_none_or(|want| want == b),
            Self::Display(_) => bundle.is_none(),
        }
    }
}

/// A frame whose JPEG decodes to more than this is dropped. The helper caps
/// its frames at 192 KiB; this is the host's own bound, with headroom.
const MAX_FRAME_BYTES: usize = 256 * 1024;

/// The preview half of the host state, under the one state lock.
#[derive(Default)]
pub(super) struct Preview {
    wanted: bool,
    pinned: Option<WindowKey>,
    /// The window of the last successful action.
    followed: Option<WindowKey>,
    /// The stream the helper was last told to run, on helper generation `.0`.
    streaming: Option<(u64, StreamKey)>,
    /// A target the helper stopped on its own (gone, blocked, locked): not
    /// restarted until the target changes or the window is acted on again.
    halted: Option<StreamKey>,
    /// A thread is starting a helper for the stream.
    spawning: bool,
    /// Bumped on every slot change; a frame carries the value it set.
    serial: u64,
    slot: PreviewState,
    /// The last title seen per window, for `preview_windows`.
    titles: HashMap<WindowKey, String>,
    /// Windows the helper reported gone: left out of `preview_windows`
    /// until an action reaches them again.
    gone: HashSet<WindowKey>,
}

/// A helper line with no id: a frame or a stop.
pub(super) enum Push {
    Frame {
        window: u64,
        jpeg: Vec<u8>,
        size: [u32; 2],
        title: String,
    },
    Stopped {
        window: u64,
        reason: PreviewStop,
    },
}

impl Push {
    /// Decodes `{"preview":{…}}` / `{"preview_stopped":{…}}`. Anything
    /// malformed (bad base64, a missing window, an unknown reason) is `None`.
    pub(super) fn parse(line: &Map<String, Value>) -> Option<Self> {
        if let Some(p) = line.get("preview") {
            let window = p.get("window")?.as_u64()?;
            let jpeg = base64::engine::general_purpose::STANDARD
                .decode(p.get("jpeg")?.as_str()?)
                .ok()
                .filter(|bytes| !bytes.is_empty() && bytes.len() <= MAX_FRAME_BYTES)?;
            let size = p.get("size")?.as_array()?;
            let side = |i: usize| {
                size.get(i)?
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .filter(|n| *n > 0)
            };
            if size.len() != 2 {
                return None;
            }
            let size = [side(0)?, side(1)?];
            let title = match p.get("title") {
                None | Some(Value::Null) => String::new(),
                Some(t) => t.as_str()?.to_owned(),
            };
            return Some(Self::Frame {
                window,
                jpeg,
                size,
                title,
            });
        }
        let p = line.get("preview_stopped")?;
        let window = p.get("window")?.as_u64()?;
        let reason = match p.get("reason")?.as_str()? {
            "window_gone" => PreviewStop::WindowGone,
            "blocked" => PreviewStop::Blocked,
            "console" => PreviewStop::Console,
            _ => return None,
        };
        Some(Self::Stopped { window, reason })
    }
}

impl State {
    fn preview_slot(&mut self, slot: PreviewState) {
        self.preview.serial += 1;
        self.preview.slot = slot;
    }

    /// What to stream (with the window's app pid): none unless wanted; the
    /// current display while full-screen control is on; else the pinned
    /// window while its grant is live (and running), else the followed one;
    /// none when that target was halted by the helper.
    fn preview_target(&mut self) -> Option<(StreamKey, Option<i32>)> {
        let live = |key: &WindowKey| {
            let pid = self.grants.get(&key.0)?.pid?;
            Some((StreamKey::Window(key.clone()), Some(pid)))
        };
        let target = if !self.preview.wanted {
            None
        } else if let Some(display) = self.screen.display() {
            Some((StreamKey::Display(display), None))
        } else {
            let pinned = self.preview.pinned.as_ref().and_then(live);
            pinned.or_else(|| self.preview.followed.as_ref().and_then(live))
        };
        if self.preview.halted.as_ref() != target.as_ref().map(|(key, _)| key) {
            self.preview.halted = None;
        }
        target.filter(|_| self.preview.halted.is_none())
    }

    /// Brings the helper's stream in line with the policy: `preview_start`
    /// when the target changed, `preview_stop` when there is none. Only
    /// queues; never blocks. True when a stream is wanted but no helper runs
    /// (and no thread is starting one yet): the caller starts one off the
    /// lock ([`Shared::preview_start_helper`]).
    pub(super) fn preview_reconcile(&mut self) -> bool {
        let gen = self.helper_gen();
        if self
            .preview
            .streaming
            .as_ref()
            .is_some_and(|(g, _)| Some(*g) != gen)
        {
            // That helper is gone, and its stream with it. The slot keeps
            // its last frame (a watchdog restart is not a stop).
            self.preview.streaming = None;
        }
        let current = self.preview.streaming.as_ref().map(|(_, key)| key.clone());
        match self.preview_target() {
            None => {
                if current.is_some() {
                    self.helper_send(json!({"cmd": "preview_stop"}));
                    self.preview.streaming = None;
                }
                false
            }
            Some((key, _)) if current.as_ref() == Some(&key) => false,
            Some((key, pid)) => {
                let Some(gen) = gen else {
                    let spawn = !self.preview.spawning;
                    self.preview.spawning = true;
                    return spawn;
                };
                let cmd = match &key {
                    StreamKey::Window((bundle, window)) => {
                        json!({"cmd": "preview_start", "pid": pid, "bundle": bundle, "window": window})
                    }
                    // Orbit's own windows are left out of the display.
                    StreamKey::Display(display) => json!({
                        "cmd": "preview_start",
                        "display": display,
                        "exclude_pid": std::process::id(),
                    }),
                };
                if self.helper_send(cmd) {
                    self.preview.streaming = Some((gen, key));
                }
                false
            }
        }
    }

    /// A frame or stop from helper `gen`. Only the stream in flight counts:
    /// a late line of a replaced stream, another helper or another window is
    /// dropped.
    pub(super) fn preview_push(&mut self, gen: u64, push: Push) {
        let Some((g, key)) = self.preview.streaming.clone() else {
            return;
        };
        if g != gen {
            return;
        }
        let window = key.id();
        let bundle = match &key {
            StreamKey::Window((bundle, _)) => bundle.clone(),
            StreamKey::Display(_) => String::new(),
        };
        match push {
            Push::Frame {
                window: w,
                jpeg,
                size,
                title,
            } if w == window => {
                if matches!(key, StreamKey::Window(_)) {
                    self.preview
                        .titles
                        .insert((bundle.clone(), window), title.clone());
                }
                let serial = self.preview.serial + 1;
                self.preview_slot(PreviewState::Live(PreviewFrame {
                    serial,
                    bundle,
                    window,
                    jpeg,
                    size,
                    title,
                }));
            }
            Push::Stopped { window: w, reason } if w == window => {
                self.preview.streaming = None;
                if let (PreviewStop::WindowGone, StreamKey::Window(gone)) = (reason, &key) {
                    // A pin on a window that no longer exists falls back
                    // to following the agent.
                    if self.preview.pinned.as_ref() == Some(gone) {
                        self.preview.pinned = None;
                    }
                    self.preview.gone.insert(gone.clone());
                }
                self.preview.halted = Some(key);
                self.preview_slot(PreviewState::Stopped { window, reason });
            }
            _ => {}
        }
    }

    /// An app tool succeeded on `window`: the stream follows it, and a
    /// window the helper had stopped is tried again.
    fn preview_follow(&mut self, bundle: &str, window: u64) {
        let key = (bundle.to_owned(), window);
        if self.preview.halted == Some(StreamKey::Window(key.clone())) {
            self.preview.halted = None;
        }
        self.preview.gone.remove(&key);
        self.preview.followed = Some(key);
    }

    /// Grants ended (`None`: all of them): a stream of those apps stops with
    /// `Revoked` and their pin, followed window and titles are forgotten.
    /// True when the stream moves to another app's window and no helper
    /// runs: the caller starts one off the lock, as after
    /// [`Self::preview_reconcile`].
    #[must_use]
    pub(super) fn preview_revoked(&mut self, bundle: Option<&str>) -> bool {
        let hit = |b: &str| bundle.is_none_or(|want| want == b);
        let p = &mut self.preview;
        let shown = match &p.slot {
            PreviewState::Live(frame) if hit(&frame.bundle) => Some(frame.window),
            _ => None,
        };
        let streamed = p
            .streaming
            .as_ref()
            .filter(|(_, key)| key.hit_by(bundle))
            .map(|(_, key)| key.id());
        p.pinned = p.pinned.take().filter(|(b, _)| !hit(b));
        p.followed = p.followed.take().filter(|(b, _)| !hit(b));
        p.halted = p.halted.take().filter(|key| !key.hit_by(bundle));
        p.titles.retain(|(b, _), _| !hit(b));
        p.gone.retain(|(b, _)| !hit(b));
        if let Some(window) = shown.or(streamed) {
            self.preview_slot(PreviewState::Stopped {
                window,
                reason: PreviewStop::Revoked,
            });
        }
        // Queues `preview_stop`, or the start of a remaining target.
        self.preview_reconcile()
    }

    /// Full-screen control ended: a display frame on show becomes `Revoked`
    /// and a halt on a display is forgotten. The caller reconciles: the
    /// target falls back to the window rules.
    pub(super) fn preview_screen_ended(&mut self) {
        let p = &mut self.preview;
        if matches!(p.halted, Some(StreamKey::Display(_))) {
            p.halted = None;
        }
        let shown = match &p.slot {
            PreviewState::Live(frame) if frame.bundle.is_empty() => Some(frame.window),
            _ => None,
        };
        let streamed = match &p.streaming {
            Some((_, StreamKey::Display(d))) => Some(*d),
            _ => None,
        };
        if let Some(window) = shown.or(streamed) {
            self.preview_slot(PreviewState::Stopped {
                window,
                reason: PreviewStop::Revoked,
            });
        }
    }
}

impl Shared {
    /// Re-runs the stream policy, starting a helper off the lock if needed.
    pub(super) fn preview_sync(self: &Arc<Self>) {
        let spawn = self.lock().preview_reconcile();
        if spawn {
            self.preview_start_helper();
        }
    }

    /// Starts a helper for a wanted stream on its own thread (spawning is
    /// not done on the UI thread or under the lock), then re-runs the
    /// policy. A failure raises no `Failed`: the next action or switch
    /// tries again.
    pub(super) fn preview_start_helper(self: &Arc<Self>) {
        let shared = self.clone();
        let spawned = std::thread::Builder::new()
            .name("computer-use-preview".into())
            .spawn(move || {
                let started = !shared.shutting_down() && shared.start_helper().is_ok();
                let mut st = shared.lock();
                st.preview.spawning = false;
                // A helper that died at once asks again: give up for now
                // instead of looping.
                if started && st.preview_reconcile() {
                    st.preview.spawning = false;
                }
            });
        if spawned.is_err() {
            self.lock().preview.spawning = false;
        }
    }
}

/// What a successful app tool was, if the dock shows it.
fn kind(tool: &str, params: &Value) -> Option<ActedKind> {
    let text = |key: &str| params.get(key).and_then(Value::as_str).map(str::to_owned);
    Some(match tool {
        "app_screenshot" => ActedKind::Screenshot,
        "app_zoom" => ActedKind::Zoom,
        "app_ax_find" => ActedKind::Find,
        "app_click" => {
            if params.get("button").and_then(Value::as_str) == Some("right") {
                ActedKind::RightClick
            } else if params.get("count").and_then(Value::as_u64) == Some(2) {
                ActedKind::DoubleClick
            } else {
                ActedKind::Click
            }
        }
        "app_type" => ActedKind::Type(text("text")?),
        "app_key" => ActedKind::Key(text("keys")?),
        "app_scroll" => ActedKind::Scroll,
        "app_drag" => ActedKind::Drag,
        "app_menu" => ActedKind::Menu(serde_json::from_value(params.get("path")?.clone()).ok()?),
        "app_focus" => ActedKind::Focus,
        _ => return None,
    })
}

/// Where a pointer tool acted, as a fraction of the screenshot it used: the
/// click or scroll point, a drag's end, or the middle of the element it named
/// (as the last `app_ax_find` found it).
fn point(tool: &str, params: &Value, target: &Target) -> Option<[f32; 2]> {
    if target.element.is_some() {
        return target.element_at;
    }
    let shot = target.shot?;
    let (x, y) = match tool {
        "app_click" | "app_scroll" => (params.get("x")?.as_f64()?, params.get("y")?.as_f64()?),
        "app_drag" => {
            let [x, y] = numbers::<2>(params.get("to"))?;
            (x, y)
        }
        _ => return None,
    };
    let [sw, sh] = shot.size;
    Some([
        (x / sw).clamp(0.0, 1.0) as f32,
        (y / sh).clamp(0.0, 1.0) as f32,
    ])
}

/// Reports a successful app tool, called by `relay::act_then` with the lock
/// still held from its grant re-check (so a voided call never gets here):
/// the stream follows the acted-on window, then `Acted` is emitted.
pub(super) fn report(
    shared: &Arc<Shared>,
    mut st: MutexGuard<'_, State>,
    request: &RelayRequest,
    grant: &AppIdentity,
    target: &Target,
) {
    let Some(action) = kind(&request.tool, &request.params) else {
        return;
    };
    // A screenshot's window is the one it captured (just recorded).
    let window = if request.tool == "app_screenshot" {
        st.last_window.get(&grant.bundle).copied()
    } else {
        target.window
    };
    if let Some(window) = window {
        st.preview_follow(&grant.bundle, window);
    }
    let spawn = st.preview_reconcile();
    drop(st);
    shared.emit(HostEvent::Acted(Acted {
        app: grant.name.clone(),
        action,
        window,
        point: point(&request.tool, &request.params, target),
    }));
    if spawn {
        shared.preview_start_helper();
    }
}

/// Reports a successful `open_application` (no window, no point).
pub(super) fn report_open(shared: &Shared, grant: &AppIdentity) {
    shared.emit(HostEvent::Acted(opened(grant)));
}

/// The step an `open_application` is.
pub(super) fn opened(grant: &AppIdentity) -> Acted {
    Acted {
        app: grant.name.clone(),
        action: ActedKind::Open,
        window: None,
        point: None,
    }
}

impl ComputerUseHost {
    /// Whether the UI shows this session's preview (session on screen, dock
    /// visible). Only locks and queues; repeating the same value is a no-op.
    pub(crate) fn set_preview_wanted(&self, wanted: bool) {
        self.preview_update(|p| std::mem::replace(&mut p.wanted, wanted) != wanted);
    }

    /// Pins the stream to one window (`None`: follow the last action). Only
    /// locks and queues.
    pub(crate) fn pin_preview(&self, target: Option<(String, u64)>) {
        self.preview_update(|p| {
            if p.pinned == target {
                return false;
            }
            p.pinned = target;
            p.halted = None;
            true
        });
    }

    /// The window the stream is pinned to (`None`: following the agent).
    pub(crate) fn preview_pin(&self) -> Option<(String, u64)> {
        self.shared.lock().preview.pinned.clone()
    }

    /// The slot: a clone of the latest frame or why the stream stopped. Call
    /// it only when [`Self::preview_serial`] changed.
    pub(crate) fn preview(&self) -> PreviewState {
        self.shared.lock().preview.slot.clone()
    }

    /// Changes whenever the slot does. Cheap.
    pub(crate) fn preview_serial(&self) -> u64 {
        self.shared.lock().preview.serial
    }

    /// The windows of live grants that have a screenshot, with the last
    /// title a frame gave each (else `""`), sorted. A window the helper
    /// reported gone is left out until an action reaches it again.
    pub(crate) fn preview_windows(&self) -> Vec<PreviewWindow> {
        let st = self.shared.lock();
        let mut windows: Vec<PreviewWindow> = st
            .shots
            .keys()
            .filter(|key| !st.preview.gone.contains(*key))
            .filter_map(|(bundle, window)| {
                let grant = st.grants.get(bundle)?;
                Some(PreviewWindow {
                    bundle: bundle.clone(),
                    app: grant.name.clone(),
                    window: *window,
                    title: st
                        .preview
                        .titles
                        .get(&(bundle.clone(), *window))
                        .cloned()
                        .unwrap_or_default(),
                })
            })
            .collect();
        windows.sort_by(|a, b| (&a.bundle, a.window).cmp(&(&b.bundle, b.window)));
        windows
    }

    /// Applies `change` under the lock and, when it changed anything,
    /// re-runs the stream policy.
    fn preview_update(&self, change: impl FnOnce(&mut Preview) -> bool) {
        let spawn = {
            let mut st = self.shared.lock();
            if !change(&mut st.preview) {
                return;
            }
            st.preview_reconcile()
        };
        if spawn {
            self.shared.preview_start_helper();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::computer_use::host::tests::{
        fixture_with, shot_session, wait_for, wait_inflight, Fixture, FAKE_HELPER,
    };
    use crate::computer_use::host::HostEvent;
    use serde_json::{json, Value};
    use std::io::BufRead;
    use std::time::{Duration, Instant};

    const TEXTEDIT: &str = "com.apple.TextEdit";
    const CATCH_ALL: &str = r#"    *) printf '{"id":%s,"error":"internal"}\n' "$id" ;;"#;
    const PREVIEW_CASES: &str = r#"    *'"cmd":"preview_start"'*)
      w=$(printf '%s\n' "$line" | sed -n 's/.*"window":\([0-9][0-9]*\).*/\1/p')
      ON_START ;;
    *'"cmd":"preview_stop"'*) printf '{"id":%s,"result":{}}\n' "$id" ;;
"#;

    /// The M1/M2 fake helper, plus `preview_start` running `on_start` (with
    /// `$w` the window) and `preview_stop` answering `{}`.
    fn preview_helper(on_start: &str) -> String {
        assert!(FAKE_HELPER.contains(CATCH_ALL));
        let cases = PREVIEW_CASES.replace("ON_START", on_start);
        FAKE_HELPER.replacen(CATCH_ALL, &format!("{cases}{CATCH_ALL}"), 1)
    }

    /// Shell that writes `n` frames of window `$w`: frame i is the bytes
    /// `f<i:02>`, titled `T<i>`.
    fn frames(n: u32) -> String {
        format!(
            r#"i=1; while [ $i -le {n} ]; do b=$(printf 'f%02d' $i | base64); printf '{{"preview":{{"window":%s,"jpeg":"%s","size":[960,600],"title":"T%s"}}}}\n' "$w" "$b" "$i"; i=$((i+1)); done"#
        )
    }

    /// Polls (≤ 5 s) until `cond` holds.
    fn until(what: &str, cond: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !cond() {
            assert!(Instant::now() < deadline, "never happened: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The window of every `preview_start` the helper read, in order.
    fn starts(fx: &Fixture) -> Vec<u64> {
        fx.log()
            .iter()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["cmd"] == "preview_start")
            .filter_map(|v| v["window"].as_u64())
            .collect()
    }

    /// A round trip through the helper: everything it wrote before this
    /// reply (frames included) has been read by the host.
    fn sync(c: &mut crate::computer_use::host::tests::Client) {
        let out = c.call("sync", "app_list_windows", json!({"app": "TextEdit"}));
        assert!(out.get("result").is_some(), "{out}");
    }

    fn live(fx: &Fixture) -> Option<PreviewFrame> {
        match fx.host.preview() {
            PreviewState::Live(frame) => Some(frame),
            _ => None,
        }
    }

    #[test]
    fn only_the_latest_frame_is_kept() {
        let fx = fixture_with(&preview_helper(&frames(50)));
        fx.host.set_preview_wanted(true);
        let mut c = shot_session(&fx);
        until("the 50th frame", || {
            live(&fx).is_some_and(|f| f.title == "T50")
        });
        sync(&mut c);
        let frame = live(&fx).unwrap();
        assert_eq!(frame.jpeg, b"f50");
        assert!(frame.serial >= 50, "serial {}", frame.serial);
        assert_eq!(fx.host.preview_serial(), frame.serial);
        assert_eq!((frame.bundle.as_str(), frame.window), (TEXTEDIT, 7));
        assert_eq!(frame.size, [960, 600]);
        assert_eq!(
            fx.host.preview_windows(),
            vec![PreviewWindow {
                bundle: TEXTEDIT.into(),
                app: "TextEdit".into(),
                window: 7,
                title: "T50".into(),
            }]
        );
    }

    #[test]
    fn nothing_streams_until_wanted() {
        let fx = fixture_with(&preview_helper(":"));
        let mut c = shot_session(&fx);
        sync(&mut c);
        assert!(starts(&fx).is_empty(), "{:?}", fx.log());
        fx.host.set_preview_wanted(true);
        until("one start", || starts(&fx) == [7]);
        fx.host.set_preview_wanted(true);
        sync(&mut c);
        assert_eq!(starts(&fx), [7], "wanting twice starts once");
        fx.host.set_preview_wanted(false);
        until("one stop", || fx.logged("preview_stop") == 1);
        fx.host.set_preview_wanted(false);
        sync(&mut c);
        assert_eq!(fx.logged("preview_stop"), 1);
        assert_eq!(starts(&fx), [7]);
    }

    #[test]
    fn the_stream_follows_the_last_action_unless_pinned() {
        let fx = fixture_with(&preview_helper(":"));
        fx.host.set_preview_wanted(true);
        let mut c = shot_session(&fx);
        until("start 7", || starts(&fx) == [7]);
        let key = |c: &mut crate::computer_use::host::tests::Client| {
            let out = c.call(
                "k",
                "app_key",
                json!({"app": "TextEdit", "keys": "a", "window": 9}),
            );
            assert!(out.get("result").is_some(), "{out}");
        };
        key(&mut c);
        until("start 9", || starts(&fx) == [7, 9]);
        fx.host.pin_preview(Some((TEXTEDIT.into(), 7)));
        until("pinned 7", || starts(&fx) == [7, 9, 7]);
        key(&mut c);
        sync(&mut c);
        assert_eq!(starts(&fx), [7, 9, 7], "a pinned stream stays put");
        fx.host.pin_preview(None);
        until("back to 9", || starts(&fx) == [7, 9, 7, 9]);
    }

    #[test]
    fn a_pinned_window_closing_falls_back_to_the_followed_one() {
        // Window 7 reports itself gone once the marker exists.
        let fx = fixture_with(&preview_helper(
            r#"if [ "$w" = 7 ] && [ -e "$(dirname "$0")/gone7" ]; then printf '{"preview_stopped":{"window":%s,"reason":"window_gone"}}\n' "$w"; fi"#,
        ));
        fx.host.set_preview_wanted(true);
        let mut c = shot_session(&fx);
        until("start 7", || starts(&fx) == [7]);
        let out = c.call(
            "k",
            "app_key",
            json!({"app": "TextEdit", "keys": "a", "window": 9}),
        );
        assert!(out.get("result").is_some(), "{out}");
        until("following 9", || starts(&fx) == [7, 9]);
        std::fs::write(fx._dir.path().join("gone7"), "").unwrap();
        fx.host.pin_preview(Some((TEXTEDIT.into(), 7)));
        // The pin's window closes at once; with no further action the
        // stream goes back to the agent's last window.
        until("back to 9", || starts(&fx) == [7, 9, 7, 9]);
        assert_eq!(fx.host.preview_pin(), None, "the dead pin is cleared");
    }

    #[test]
    fn stream_stops_when_the_helper_reports_the_window_gone() {
        let fx = fixture_with(&preview_helper(
            r#"printf '{"preview_stopped":{"window":%s,"reason":"window_gone"}}\n' "$w""#,
        ));
        fx.host.set_preview_wanted(true);
        let mut c = shot_session(&fx);
        until("stopped", || {
            fx.host.preview()
                == PreviewState::Stopped {
                    window: 7,
                    reason: PreviewStop::WindowGone,
                }
        });
        sync(&mut c);
        assert_eq!(starts(&fx), [7], "a stopped window is not restarted");
        let events = fx.host.drain();
        assert!(
            !events.iter().any(|e| matches!(e, HostEvent::Failed(_))),
            "{events:?}"
        );
    }

    #[test]
    fn a_start_that_fails_reports_its_window_gone() {
        // The helper's answer to a start it could not begin: the stop line
        // for that window, then the error reply (which the host drops).
        let fx = fixture_with(&preview_helper(
            r#"printf '{"preview_stopped":{"window":%s,"reason":"window_gone"}}\n' "$w"; printf '{"id":%s,"error":"window_gone"}\n' "$id""#,
        ));
        fx.host.set_preview_wanted(true);
        let mut c = shot_session(&fx);
        until("stopped", || {
            fx.host.preview()
                == PreviewState::Stopped {
                    window: 7,
                    reason: PreviewStop::WindowGone,
                }
        });
        sync(&mut c);
        assert_eq!(starts(&fx), [7], "a halted window is not restarted");
        assert!(
            fx.host.preview_windows().is_empty(),
            "a gone window leaves the switcher"
        );
        assert!(
            !fx.host
                .drain()
                .iter()
                .any(|e| matches!(e, HostEvent::Failed(_))),
            "the dropped error reply raises nothing"
        );
        // An action that reaches the window again tries it again.
        let out = c.call(
            "k",
            "app_key",
            json!({"app": "TextEdit", "keys": "a", "window": 7}),
        );
        assert!(out.get("result").is_some(), "{out}");
        until("a second start", || starts(&fx) == [7, 7]);
    }

    #[test]
    fn a_frame_after_a_stop_is_dropped() {
        // A start the stop overtook that captured anyway (what the helper
        // now prevents): its frame arrives after the stop and changes nothing.
        let stop = r#"*'"cmd":"preview_stop"'*) printf '{"id":%s,"result":{}}\n' "$id" ;;"#;
        let late = r#"*'"cmd":"preview_stop"'*) printf '{"id":%s,"result":{}}\n' "$id"; printf '{"preview":{"window":7,"jpeg":"ZjAx","size":[960,600],"title":"late"}}\n' ;;"#;
        let helper = preview_helper(":");
        assert!(helper.contains(stop));
        let fx = fixture_with(&helper.replacen(stop, late, 1));
        fx.host.set_preview_wanted(true);
        let mut c = shot_session(&fx);
        until("a start", || starts(&fx) == [7]);
        fx.host.set_preview_wanted(false);
        until("a stop", || fx.logged("preview_stop") == 1);
        sync(&mut c);
        assert_eq!(fx.host.preview(), PreviewState::Idle);
        assert_eq!(fx.host.preview_serial(), 0);
    }

    #[test]
    fn a_pin_on_a_gone_window_follows_the_agent_again() {
        let fx = fixture_with(&preview_helper(
            r#"printf '{"preview_stopped":{"window":%s,"reason":"window_gone"}}\n' "$w""#,
        ));
        fx.host.set_preview_wanted(true);
        let _c = shot_session(&fx);
        fx.host.pin_preview(Some((TEXTEDIT.into(), 7)));
        until("stopped", || {
            matches!(fx.host.preview(), PreviewState::Stopped { window: 7, .. })
        });
        assert_eq!(fx.host.preview_pin(), None);
    }

    #[test]
    fn stop_ends_grants_and_the_stream() {
        let fx = fixture_with(&preview_helper(&frames(1)));
        fx.host.set_preview_wanted(true);
        let mut c = shot_session(&fx);
        until("a frame", || live(&fx).is_some());
        c.send(
            json!({"id": "k", "tool": "app_key", "params": {"app": "TextEdit", "keys": "slow"}}),
        );
        wait_inflight(&fx.host, "k");
        fx.host.revoke_all();
        // A key press cut off midway may have happened.
        assert_eq!(
            c.recv().unwrap(),
            json!({"id": "k", "error": "cancelled", "message": crate::computer_use::wire::APP_ENDED_MIDWAY})
        );
        assert_eq!(
            fx.host.preview(),
            PreviewState::Stopped {
                window: 7,
                reason: PreviewStop::Revoked,
            }
        );
        assert!(fx.host.granted().is_empty());
        assert!(fx.host.preview_windows().is_empty());
        until("a preview stop", || fx.logged("preview_stop") == 1);
        wait_for(&fx.host, |e| matches!(e, HostEvent::Revoked(_)));
    }

    fn acted(fx: &Fixture) -> Vec<Acted> {
        fx.host
            .drain()
            .into_iter()
            .filter_map(|e| match e {
                HostEvent::Acted(a) => Some(a),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn acted_events_carry_the_action_and_point() {
        let fx = fixture_with(FAKE_HELPER);
        let mut c = shot_session(&fx);
        assert_eq!(
            acted(&fx),
            vec![Acted {
                app: "TextEdit".into(),
                action: ActedKind::Screenshot,
                window: Some(7),
                point: None,
            }]
        );
        let out = c.call(
            "c",
            "app_click",
            json!({"app": "TextEdit", "x": 800, "y": 600}),
        );
        assert!(out.get("result").is_some(), "{out}");
        assert_eq!(
            acted(&fx),
            vec![Acted {
                app: "TextEdit".into(),
                action: ActedKind::Click,
                window: Some(7),
                point: Some([0.5, 0.5]),
            }]
        );
        c.call("t", "app_type", json!({"app": "TextEdit", "text": "Hello"}));
        assert_eq!(
            acted(&fx),
            vec![Acted {
                app: "TextEdit".into(),
                action: ActedKind::Type("Hello".into()),
                window: Some(7),
                point: None,
            }]
        );
        let out = c.call(
            "c2",
            "app_click",
            json!({"app": "TextEdit", "x": 5000, "y": 1}),
        );
        assert_eq!(out, json!({"id": "c2", "error": "window_gone"}));
        let out = c.call("x", "app_menu", json!({"app": "Nope", "path": ["File"]}));
        assert_eq!(out, json!({"id": "x", "error": "not_granted"}));
        assert!(acted(&fx).is_empty(), "a failed call reports nothing");
        let out = c.call(
            "b",
            "app_batch",
            json!({"app": "TextEdit", "steps": [
                {"tool": "app_key", "params": {"keys": "cmd+s"}},
                {"tool": "app_click", "params": {"x": 400, "y": 300, "button": "right"}},
            ]}),
        );
        assert!(out["result"].get("stopped_at").is_none(), "{out}");
        let kinds: Vec<ActedKind> = acted(&fx).into_iter().map(|a| a.action).collect();
        assert_eq!(
            kinds,
            vec![ActedKind::Key("cmd+s".into()), ActedKind::RightClick],
            "each batch step reports itself"
        );
    }

    #[test]
    fn every_action_says_when_it_starts_and_ends_and_where_it_aims() {
        let fx = fixture_with(FAKE_HELPER);
        let mut c = shot_session(&fx);
        let steps = |fx: &Fixture| {
            let mut open = Vec::new();
            let mut started = Vec::new();
            for event in fx.host.drain() {
                match event {
                    HostEvent::Acting(acting) => {
                        open.push(acting.serial);
                        started.push(acting);
                    }
                    HostEvent::Acted(_) => assert_eq!(open.len(), 1, "it succeeds while it runs"),
                    HostEvent::ActingEnded(serial) => {
                        assert_eq!(open.pop(), Some(serial), "each start has its own end");
                    }
                    _ => {}
                }
            }
            assert!(open.is_empty(), "nothing is left running: {open:?}");
            started
        };
        steps(&fx);
        c.call(
            "c",
            "app_click",
            json!({"app": "TextEdit", "x": 800, "y": 600}),
        );
        let started = steps(&fx);
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].step.action, ActedKind::Click);
        let aim = started[0].aim.expect("a click aims at the desktop");
        assert_eq!((aim.window, aim.at), (7, [0.5, 0.5]));

        // A click that fails still ends.
        fx.host.set_helper_timeout(Duration::from_millis(200));
        let out = c.call("k", "app_key", json!({"app": "TextEdit", "keys": "hang"}));
        assert_eq!(out["error"], "timeout");
        let started = steps(&fx);
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].aim, None, "keys have no point");

        // One refused before the helper is asked never starts.
        let out = c.call("n", "app_click", json!({"app": "Nope", "x": 1, "y": 1}));
        assert_eq!(out["error"], "not_granted");
        assert!(steps(&fx).is_empty());
    }

    #[test]
    fn a_watchdog_restart_keeps_the_frame_and_restarts_the_stream() {
        let fx = fixture_with(&preview_helper(&frames(1)));
        fx.host.set_preview_wanted(true);
        let mut c = shot_session(&fx);
        until("a frame", || live(&fx).is_some());
        fx.host.set_helper_timeout(Duration::from_millis(300));
        for i in 0..3 {
            let id = format!("k{i}");
            let out = c.call(&id, "app_key", json!({"app": "TextEdit", "keys": "hang"}));
            assert_eq!(out, json!({"id": id, "error": "timeout"}));
        }
        assert!(live(&fx).is_some(), "a restart is not a stop");
        until("a start on the new helper", || starts(&fx) == [7, 7]);
        let launches = fx.log().iter().filter(|l| *l == "start").count();
        assert_eq!(launches, 2, "{:?}", fx.log());
        until("the new helper's frame", || fx.host.preview_serial() == 2);
        assert_eq!(fx.host.granted().len(), 1);
    }

    #[test]
    fn a_bad_frame_is_dropped() {
        let good = r#"printf '{"preview":{"window":%s,"jpeg":"ZjAx","size":[960,600],"title":"T1"}}\n' "$w""#;
        let bad_b64 = r#"printf '{"preview":{"window":%s,"jpeg":"!!!","size":[960,600],"title":"bad"}}\n' "$w""#;
        let no_window =
            r#"printf '{"preview":{"jpeg":"ZjAy","size":[960,600],"title":"nowin"}}\n'"#;
        let fx = fixture_with(&preview_helper(&format!("{good}; {bad_b64}; {no_window}")));
        fx.host.set_preview_wanted(true);
        let mut c = shot_session(&fx);
        until("a frame", || live(&fx).is_some());
        sync(&mut c);
        let frame = live(&fx).unwrap();
        assert_eq!(frame.jpeg, b"f01");
        assert_eq!(frame.title, "T1");
        assert_eq!(frame.serial, 1, "the bad frames changed nothing");
        assert_eq!(fx.host.preview_serial(), 1);
    }

    #[test]
    fn a_release_that_moves_the_stream_asks_for_a_helper() {
        use crate::computer_use::{AppIdentity, Level};
        let app = |bundle: &str, pid| AppIdentity {
            name: bundle.into(),
            bundle: bundle.into(),
            pid: Some(pid),
            level: Level::Full,
        };
        let mut st = State::default();
        st.grants.grant(app("a", 1));
        st.grants.grant(app("b", 2));
        st.preview.wanted = true;
        st.preview.pinned = Some(("a".into(), 1));
        st.preview.followed = Some(("b".into(), 2));
        // No helper runs: the stream moving to b's window needs one, and the
        // release must say so rather than leave `spawning` set for nobody.
        assert!(st.release("a"), "the caller starts the helper");
        assert!(st.preview.spawning);
        assert!(!st.release("b"), "nothing left to stream");
    }

    #[test]
    fn opening_a_pinned_app_starts_its_stream() {
        let fx = fixture_with(&preview_helper(":"));
        fx.host.bind_peer(std::process::id());
        let mut c = crate::computer_use::host::tests::Client::connect(&fx.host);
        crate::computer_use::host::tests::ask(&fx, &mut c, json!({"apps": ["Notes"]}), true);
        fx.host.set_preview_wanted(true);
        fx.host.pin_preview(Some(("com.apple.Notes".into(), 7)));
        let opened = c.call("o", "open_application", json!({"app": "Notes"}));
        assert_eq!(opened["result"]["launched"], true, "{opened}");
        until("the opened app streams", || starts(&fx) == [7]);
    }

    #[test]
    fn an_oversized_frame_is_dropped() {
        let line = |len: usize| {
            let jpeg = base64::engine::general_purpose::STANDARD.encode(vec![0u8; len]);
            json!({"preview": {"window": 7, "jpeg": jpeg, "size": [960, 600], "title": ""}})
        };
        let parse = |v: Value| Push::parse(v.as_object().unwrap()).is_some();
        assert!(parse(line(256 * 1024)), "256 KiB is allowed");
        assert!(!parse(line(256 * 1024 + 1)), "a byte more is dropped");
    }

    #[test]
    fn frames_never_reach_the_relay() {
        let fx = fixture_with(&preview_helper(&frames(5)));
        fx.host.set_preview_wanted(true);
        let mut c = shot_session(&fx);
        until("five frames", || live(&fx).is_some_and(|f| f.title == "T5"));
        c.stream
            .set_read_timeout(Some(Duration::from_millis(300)))
            .unwrap();
        let mut line = String::new();
        let read: std::io::Result<usize> = c.reader.read_line(&mut line);
        assert!(
            matches!(&read, Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut)),
            "the relay got {read:?}: {line:?}"
        );
        assert!(line.is_empty());
    }
}
