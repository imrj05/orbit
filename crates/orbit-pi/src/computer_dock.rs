//! The Computer dock's per-session state: how many app actions the agent
//! took, the last one (for the footer's summary), the action ring, and
//! whether the dock already opened itself.
//!
//! Pure state, no I/O and no GPUI: `app/computer_dock_ui.rs` paints it. It
//! rides on the session (parked and restored with it). Whether the dock is
//! *shown* is the app-wide `computer_dock_open` flag, which this model never
//! touches: [`ComputerDock::on_granted`] only tells the caller that this is
//! the session's first grant, the one time the dock opens by itself.
//!
//! Summaries are local UI text: nothing here is logged or sent anywhere.

use std::time::{Duration, Instant};

use crate::computer_use::preview::{Acted, ActedKind};
use crate::computer_use::screen::FullControlState;

/// How long the ring at an action's point shows.
pub(crate) const RING: Duration = Duration::from_millis(600);

/// Typed text longer than this many characters is cut, with "…".
const TYPED_MAX: usize = 40;

/// One session's Computer dock.
#[derive(Debug, Default, Clone)]
pub(crate) struct ComputerDock {
    steps: u32,
    last: Option<Acted>,
    /// When the last pointed action happened and where (fractions of the
    /// window, 0..1).
    ring: Option<(Instant, [f32; 2])>,
    /// The dock opened itself once already (the first grant).
    auto_opened: bool,
    /// The preview stopped (the helper's reason or Stop); the dock keeps
    /// showing why even after the grants are gone.
    stopped: bool,
    /// The session holds at least one grant (refreshed from the host on
    /// `Granted` / `Revoked`).
    granted: bool,
    /// The granted apps' names, cached from the host on `Granted` /
    /// `Revoked` so the sidebar reads them without taking the host's lock.
    apps: Vec<String>,
    /// Full-screen control while this session holds it, cached from the
    /// host on every `FullControl` event so a paint (and the badge) takes
    /// no lock.
    full_control: Option<FullControlState>,
}

impl ComputerDock {
    /// An app tool succeeded: one more step, and a ring where it pointed.
    pub(crate) fn on_acted(&mut self, acted: Acted, now: Instant) {
        self.steps = self.steps.saturating_add(1);
        self.ring = acted.point.map(|point| (now, point));
        self.last = Some(acted);
    }

    /// A grant was approved. True exactly once per session: the caller
    /// opens the dock then, and never again on its own.
    pub(crate) fn on_granted(&mut self) -> bool {
        self.granted = true;
        // Granted again after a stop: the dock is live once more.
        self.stopped = false;
        !std::mem::replace(&mut self.auto_opened, true)
    }

    /// The preview stopped (its reason is in the host's slot).
    pub(crate) fn on_stopped(&mut self) {
        self.stopped = true;
    }

    /// Whether the session still holds a grant. No grant clears the cached
    /// app names too.
    pub(crate) fn set_granted(&mut self, granted: bool) {
        self.granted = granted;
        if !granted {
            self.apps.clear();
        }
    }

    /// The host's granted apps, by name (refreshed on `Granted` / `Revoked`).
    pub(crate) fn set_apps(&mut self, apps: Vec<String>) {
        self.granted = !apps.is_empty();
        self.apps = apps;
    }

    /// Full control as the host now reports it (`None`: not held).
    /// Returns true when it just started: the caller opens the dock then,
    /// once per session, as for a first grant.
    pub(crate) fn set_full_control(&mut self, state: Option<FullControlState>) -> bool {
        let started = state.is_some() && self.full_control.is_none();
        self.full_control = state;
        if started {
            self.stopped = false;
            return !std::mem::replace(&mut self.auto_opened, true);
        }
        false
    }

    pub(crate) fn full_control(&self) -> Option<FullControlState> {
        self.full_control
    }

    /// What this session controls, joined with ", " — its apps, then the
    /// screen while it holds full control; `None` with neither.
    pub(crate) fn controlling(&self) -> Option<String> {
        let mut parts = self.apps.clone();
        if self.full_control.is_some() {
            parts.push(tr!("computer_dock.the_screen"));
        }
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    pub(crate) fn granted(&self) -> bool {
        self.granted
    }

    /// Whether the dock has anything to show: a live grant, or a stream
    /// that stopped and says why.
    pub(crate) fn has_content(&self) -> bool {
        self.granted || self.stopped || self.full_control.is_some()
    }

    pub(crate) fn stopped(&self) -> bool {
        self.stopped
    }

    /// The app the last action was in; `None` for a full-control action,
    /// which names no app.
    pub(crate) fn last_app(&self) -> Option<&str> {
        self.last
            .as_ref()
            .map(|acted| acted.app.as_str())
            .filter(|app| !app.is_empty())
    }

    /// The window the last action was in, when the host knew it.
    pub(crate) fn last_window(&self) -> Option<u64> {
        self.last.as_ref()?.window
    }

    pub(crate) fn steps(&self) -> u32 {
        self.steps
    }

    /// Where the ring is (fractions of the window), while it shows.
    pub(crate) fn ring_point(&self) -> Option<[f32; 2]> {
        self.ring.map(|(_, point)| point)
    }

    /// The ring's opacity at `now`: 1 → 0 over [`RING`] on the motion layer's
    /// linear ramp (a decelerating curve would hide most of the fade), then
    /// gone. With reduce motion it does not fade: fully there for [`RING`],
    /// then gone.
    pub(crate) fn ring_alpha(&self, now: Instant, reduce_motion: bool) -> Option<f32> {
        let (at, _) = self.ring?;
        let elapsed = now.saturating_duration_since(at);
        if elapsed >= RING {
            return None;
        }
        if reduce_motion {
            return Some(1.0);
        }
        let t = elapsed.as_secs_f32() / RING.as_secs_f32();
        Some(1.0 - crate::motion::ease::linear(t))
    }

    /// The last action in words ("Clicked in TextEdit"), localized.
    pub(crate) fn summary(&self) -> Option<String> {
        let acted = self.last.as_ref()?;
        let app = acted.app.as_str();
        // A full-control action has no app (its display is the window).
        if app.is_empty() {
            return Some(screen_summary(&acted.action));
        }
        Some(match &acted.action {
            ActedKind::Screenshot => tr!("computer_dock.did_screenshot", app = app),
            ActedKind::Zoom => tr!("computer_dock.did_zoom", app = app),
            ActedKind::Find => tr!("computer_dock.did_find", app = app),
            ActedKind::Click => tr!("computer_dock.did_click", app = app),
            ActedKind::RightClick => tr!("computer_dock.did_right_click", app = app),
            ActedKind::DoubleClick => tr!("computer_dock.did_double_click", app = app),
            ActedKind::Type(text) => {
                tr!("computer_dock.did_type", text = typed(text), app = app)
            }
            ActedKind::Key(keys) => tr!("computer_dock.did_key", keys = keys, app = app),
            ActedKind::Scroll => tr!("computer_dock.did_scroll", app = app),
            ActedKind::Drag => tr!("computer_dock.did_drag", app = app),
            ActedKind::Menu(path) => {
                tr!("computer_dock.did_menu", path = path.join(" › "), app = app)
            }
            ActedKind::Focus => tr!("computer_dock.did_focus", app = app),
            ActedKind::Open => tr!("computer_dock.did_open", app = app),
        })
    }
}

/// A full-control action in words ("Clicked on the screen"). The host only
/// reports screenshots, clicks, typing, keys and scrolls without an app; any
/// other kind reads as a click-free "Acted on the screen".
fn screen_summary(action: &ActedKind) -> String {
    match action {
        ActedKind::Screenshot => tr!("computer_dock.did_screen_screenshot"),
        ActedKind::Click => tr!("computer_dock.did_screen_click"),
        ActedKind::RightClick => tr!("computer_dock.did_screen_right_click"),
        ActedKind::DoubleClick => tr!("computer_dock.did_screen_double_click"),
        ActedKind::Type(text) => tr!("computer_dock.did_screen_type", text = typed(text)),
        ActedKind::Key(keys) => tr!("computer_dock.did_screen_key", keys = keys),
        ActedKind::Scroll => tr!("computer_dock.did_screen_scroll"),
        _ => tr!("computer_dock.did_screen_other"),
    }
}

/// Typed text as the footer shows it: at most [`TYPED_MAX`] characters, then
/// "…"; line breaks read as spaces so the footer stays one line.
fn typed(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if flat.chars().count() <= TYPED_MAX {
        return flat;
    }
    let mut cut: String = flat.chars().take(TYPED_MAX).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acted(action: ActedKind, point: Option<[f32; 2]>) -> Acted {
        Acted {
            app: "TextEdit".into(),
            action,
            window: Some(7),
            point,
        }
    }

    #[test]
    fn the_dock_opens_itself_once() {
        let mut dock = ComputerDock::default();
        assert!(!dock.has_content());
        assert!(dock.on_granted(), "the first grant opens the dock");
        assert!(!dock.on_granted(), "never again on its own");
        assert!(dock.has_content());
        dock.set_granted(false);
        assert!(!dock.has_content());
        dock.on_stopped();
        assert!(dock.has_content(), "a stop keeps saying why");
    }

    #[test]
    fn steps_count_and_summarize() {
        let mut dock = ComputerDock::default();
        assert_eq!(dock.summary(), None);
        let now = Instant::now();
        dock.on_acted(acted(ActedKind::Click, Some([0.5, 0.25])), now);
        dock.on_acted(acted(ActedKind::Key("cmd+s".into()), None), now);
        assert_eq!(dock.steps(), 2);
        assert_eq!(dock.summary().as_deref(), Some("Pressed cmd+s in TextEdit"));
        assert_eq!(
            dock.ring_point(),
            None,
            "an action with no point leaves no ring"
        );

        let long = "a".repeat(60);
        dock.on_acted(acted(ActedKind::Type(long), None), now);
        assert_eq!(
            dock.summary(),
            Some(format!("Typed “{}…” in TextEdit", "a".repeat(40)))
        );
        dock.on_acted(
            acted(ActedKind::Menu(vec!["File".into(), "Save".into()]), None),
            now,
        );
        assert_eq!(
            dock.summary().as_deref(),
            Some("Chose File › Save in TextEdit")
        );
        assert_eq!(dock.steps(), 4);
    }

    #[test]
    fn computer_screen_actions_read_without_an_app() {
        let mut dock = ComputerDock::default();
        let now = Instant::now();
        let screen = |action| Acted {
            app: String::new(),
            action,
            window: Some(1),
            point: None,
        };
        dock.on_acted(screen(ActedKind::Click), now);
        assert_eq!(dock.summary().as_deref(), Some("Clicked on the screen"));
        assert_eq!(dock.last_app(), None, "no app to name in the header");
        dock.on_acted(screen(ActedKind::Type("hi".into())), now);
        assert_eq!(dock.summary().as_deref(), Some("Typed “hi”"));
        dock.on_acted(screen(ActedKind::Key("cmd+s".into())), now);
        assert_eq!(dock.summary().as_deref(), Some("Pressed cmd+s"));
    }

    #[test]
    fn computer_full_control_opens_the_dock_once_and_counts_as_control() {
        let mut dock = ComputerDock::default();
        let state = FullControlState {
            paused: false,
            tap: true,
            display: 1,
        };
        assert!(dock.set_full_control(Some(state)), "the first start opens it");
        assert!(dock.has_content());
        assert_eq!(dock.controlling().as_deref(), Some("the screen"));
        assert!(!dock.set_full_control(Some(state)), "still on: no reopen");
        dock.set_full_control(None);
        assert!(!dock.set_full_control(Some(state)), "never again on its own");
        dock.set_apps(vec!["TextEdit".into()]);
        assert_eq!(dock.controlling().as_deref(), Some("TextEdit, the screen"));
        assert!(!dock.on_granted(), "the grant shares the one auto-open");
    }

    #[test]
    fn the_ring_fades_and_respects_reduce_motion() {
        let mut dock = ComputerDock::default();
        let at = Instant::now();
        dock.on_acted(acted(ActedKind::Click, Some([0.5, 0.5])), at);
        assert_eq!(dock.ring_point(), Some([0.5, 0.5]));
        let ms = |n| at + Duration::from_millis(n);
        assert_eq!(dock.ring_alpha(ms(0), false), Some(1.0));
        let mid = dock.ring_alpha(ms(300), false).expect("still showing");
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
        assert_eq!(dock.ring_alpha(ms(700), false), None);
        assert_eq!(dock.ring_alpha(ms(300), true), Some(1.0), "no fade");
        assert_eq!(dock.ring_alpha(ms(700), true), None);
    }
}
