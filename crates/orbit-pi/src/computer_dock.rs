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

    /// The apps this session controls, joined with ", "; `None` with none.
    pub(crate) fn controlling(&self) -> Option<String> {
        (!self.apps.is_empty()).then(|| self.apps.join(", "))
    }

    pub(crate) fn granted(&self) -> bool {
        self.granted
    }

    /// Whether the dock has anything to show: a live grant, or a stream
    /// that stopped and says why.
    pub(crate) fn has_content(&self) -> bool {
        self.granted || self.stopped
    }

    pub(crate) fn stopped(&self) -> bool {
        self.stopped
    }

    /// The app the last action was in.
    pub(crate) fn last_app(&self) -> Option<&str> {
        self.last.as_ref().map(|acted| acted.app.as_str())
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
