//! The live computer-use view's per-session state: how many app actions the
//! agent took, the one it is taking now (the activity badge), the last one
//! (for the band's summary), the agent's pointer and its click ring, and
//! whether a stopped stream still has something to say.
//!
//! Pure state, no I/O and no GPUI: `app/computer_dock_ui.rs` paints it, as
//! the live band on the composer tray and its enlarged view. It rides on the
//! session (parked and restored with it). The band shows whenever
//! [`ComputerDock::has_content`]; whether it is *enlarged* is the app-wide
//! `computer_enlarged` flag, which this model never touches.
//!
//! Summaries are local UI text: nothing here is logged or sent anywhere.

use std::time::{Duration, Instant};

use crate::computer_use::preview::{Acted, ActedKind, Acting, Aim};
use crate::computer_use::screen::FullControlState;
use crate::motion::transition::Transition;
use crate::theme::tokens::Motion;

/// How long the ring at an action's point shows.
pub(crate) const RING: Duration = Duration::from_millis(600);

/// The shortest time the activity badge names an action. The heartbeat often
/// reads an action's start and end together; without this a quick click would
/// never be seen.
const ACTIVITY_MIN: Duration = Duration::from_millis(800);

/// How long the desktop pointer waits after the last action before it goes.
const DESKTOP_IDLE: Duration = Duration::from_millis(2500);

/// Typed text longer than this many characters is cut, with "…".
const TYPED_MAX: usize = 40;

/// The agent's pointer: where it is over one window (fractions, 0..1),
/// gliding from the last target to the next.
#[derive(Debug, Clone, Copy)]
pub(crate) struct AgentPointer {
    window: u64,
    x: Transition,
    y: Transition,
}

impl AgentPointer {
    pub(crate) fn at(window: u64, [x, y]: [f32; 2], now: Instant) -> Self {
        let ease = Motion::Travel.easing();
        Self {
            window,
            x: Transition::settled(x, now).easing(ease),
            y: Transition::settled(y, now).easing(ease),
        }
    }

    /// Glide to `to` over `glide` (zero under Reduce Motion: it is there at
    /// once). In another window it starts there instead of crossing over.
    pub(crate) fn go(&mut self, window: u64, to: [f32; 2], now: Instant, glide: Duration) {
        if self.window != window {
            *self = Self::at(window, to, now);
        } else if self.target() != to {
            // Both axes restart together, also when only one of them moved.
            let [x, y] = self.position(now);
            *self = Self::at(window, [x, y], now);
            self.x.retarget(to[0], glide, now);
            self.y.retarget(to[1], glide, now);
        }
    }

    pub(crate) fn window(&self) -> u64 {
        self.window
    }

    pub(crate) fn target(&self) -> [f32; 2] {
        [self.x.to(), self.y.to()]
    }

    pub(crate) fn position(&self, now: Instant) -> [f32; 2] {
        if !self.moving(now) {
            return self.target();
        }
        [self.x.value_at(now), self.y.value_at(now)]
    }

    pub(crate) fn moving(&self, now: Instant) -> bool {
        !(self.x.is_done(now) && self.y.is_done(now))
    }
}

/// The ring's opacity at `now` for an action that landed at `at`: 1 → 0 over
/// [`RING`] on the motion layer's linear ramp (a decelerating curve would hide
/// most of the fade), then gone. With reduce motion it does not fade: fully
/// there for [`RING`], then gone. Nothing before `at` (the pointer is on its
/// way).
pub(crate) fn ring_alpha(at: Instant, now: Instant, reduce_motion: bool) -> Option<f32> {
    let elapsed = now.checked_duration_since(at)?;
    if elapsed >= RING {
        return None;
    }
    if reduce_motion {
        return Some(1.0);
    }
    Some(1.0 - crate::motion::ease::linear(elapsed.as_secs_f32() / RING.as_secs_f32()))
}

/// What the desktop pointer shows for one session.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DesktopPointer {
    pub aim: Aim,
    /// The action under way, in words.
    pub label: Option<String>,
    /// When the last pointed action landed, and where in that window.
    pub ring: Option<(Instant, [f32; 2])>,
    /// The session's last sign of work: the latest one owns the pointer.
    pub active_at: Instant,
}

/// The action the activity badge names.
#[derive(Debug, Clone)]
struct Activity {
    serial: u64,
    step: Acted,
    since: Instant,
    ended: bool,
}

/// One session's Computer dock.
#[derive(Debug, Default, Clone)]
pub(crate) struct ComputerDock {
    steps: u32,
    last: Option<Acted>,
    /// When the last pointed action happened and where (fractions of the
    /// window, 0..1).
    ring: Option<(Instant, [f32; 2])>,
    /// The action under way (or just over).
    activity: Option<Activity>,
    pointer: Option<AgentPointer>,
    /// Where the last app action aimed on the desktop, and when the session
    /// last did anything.
    aim: Option<Aim>,
    active_at: Option<Instant>,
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
    /// A tool is starting: the badge names it and the pointer sets off.
    pub(crate) fn on_acting(&mut self, acting: Acting, now: Instant, glide: Duration) {
        let Acting { serial, step, aim } = acting;
        self.point_at(&step, now, glide);
        if aim.is_some() {
            self.aim = aim;
        }
        self.active_at = Some(now);
        self.activity = Some(Activity {
            serial,
            step,
            since: now,
            ended: false,
        });
    }

    /// The tool `serial` ended, whether or not it worked.
    pub(crate) fn on_acting_ended(&mut self, serial: u64, now: Instant) {
        if let Some(activity) = self.activity.as_mut().filter(|a| a.serial == serial) {
            activity.ended = true;
            self.active_at = Some(now);
        }
    }

    /// A tool succeeded: one more step, and a ring where it pointed, once the
    /// pointer is there.
    pub(crate) fn on_acted(&mut self, acted: Acted, now: Instant, glide: Duration) {
        self.steps = self.steps.saturating_add(1);
        self.point_at(&acted, now, glide);
        let lands = match self.pointer {
            Some(pointer) if pointer.moving(now) => now + glide,
            _ => now,
        };
        // Moving the pointer presses nothing.
        self.ring = acted
            .point
            .filter(|_| acted.action != ActedKind::Move)
            .map(|point| (lands, point));
        self.last = Some(acted);
    }

    fn point_at(&mut self, step: &Acted, now: Instant, glide: Duration) {
        let (Some(window), Some(at)) = (step.window, step.point) else {
            return;
        };
        match &mut self.pointer {
            Some(pointer) => pointer.go(window, at, now, glide),
            None => self.pointer = Some(AgentPointer::at(window, at, now)),
        }
    }

    /// Heartbeat: drop an action that ended once it has been readable for
    /// [`ACTIVITY_MIN`]. True when the badge changed.
    pub(crate) fn settle_activity(&mut self, now: Instant) -> bool {
        let over = self
            .activity
            .as_ref()
            .is_some_and(|a| a.ended && now.saturating_duration_since(a.since) >= ACTIVITY_MIN);
        if over {
            self.activity = None;
        }
        over
    }

    /// The action under way, in words ("Clicking").
    pub(crate) fn activity(&self) -> Option<String> {
        self.activity.as_ref().map(|a| activity_line(&a.step))
    }

    pub(crate) fn pointer(&self) -> Option<AgentPointer> {
        self.pointer
    }

    /// The pointer over the real window: while an action runs in it and for
    /// [`DESKTOP_IDLE`] after. Not while the agent works in another window.
    pub(crate) fn desktop_pointer(&self, now: Instant) -> Option<DesktopPointer> {
        let (aim, active_at) = (self.aim?, self.active_at?);
        let elsewhere = self
            .activity
            .as_ref()
            .is_some_and(|a| a.step.window.is_some_and(|window| window != aim.window));
        let running = self.activity.is_some();
        if !self.granted
            || elsewhere
            || !(running || now.saturating_duration_since(active_at) < DESKTOP_IDLE)
        {
            return None;
        }
        Some(DesktopPointer {
            aim,
            label: self.activity(),
            ring: self.ring_in(aim.window),
            active_at,
        })
    }

    /// Nothing is under way and nothing is pointed at: control ended.
    fn clear_pointer(&mut self) {
        self.activity = None;
        self.pointer = None;
        self.aim = None;
        self.active_at = None;
        self.ring = None;
    }

    /// A grant was approved: the view is live (again, after a stop).
    pub(crate) fn on_granted(&mut self) {
        self.granted = true;
        self.stopped = false;
    }

    /// The preview stopped (its reason is in the host's slot).
    pub(crate) fn on_stopped(&mut self) {
        self.stopped = true;
        self.clear_pointer();
    }

    /// The reader closed a stopped band: forget the stop, so the band goes
    /// until the next grant. A live grant or full control keeps it.
    pub(crate) fn dismiss(&mut self) {
        self.stopped = false;
    }

    /// Whether the session still holds a grant. No grant clears the cached
    /// app names too.
    pub(crate) fn set_granted(&mut self, granted: bool) {
        self.granted = granted;
        if !granted {
            self.apps.clear();
            self.forget_pointer_without_control();
        }
    }

    /// The host's granted apps, by name (refreshed on `Granted` / `Revoked`).
    pub(crate) fn set_apps(&mut self, apps: Vec<String>) {
        self.granted = !apps.is_empty();
        self.apps = apps;
        self.forget_pointer_without_control();
    }

    fn forget_pointer_without_control(&mut self) {
        if !self.granted && self.full_control.is_none() {
            self.clear_pointer();
        }
    }

    /// Full control as the host now reports it (`None`: not held). A start
    /// makes the view live again after a stop.
    pub(crate) fn set_full_control(&mut self, state: Option<FullControlState>) {
        if state.is_some() && self.full_control.is_none() {
            self.stopped = false;
        }
        self.full_control = state;
        self.forget_pointer_without_control();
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

    /// The last pointed action's ring, if it was in `window`: when it starts
    /// (once the pointer is there) and where. It stays there when the pointer
    /// sets off again.
    pub(crate) fn ring_in(&self, window: u64) -> Option<(Instant, [f32; 2])> {
        self.ring.filter(|_| self.last_window() == Some(window))
    }

    /// Where the last pointed action landed (fractions of the window).
    #[cfg(test)]
    pub(crate) fn ring_point(&self) -> Option<[f32; 2]> {
        self.ring.map(|(_, point)| point)
    }

    /// The ring's opacity at `now` ([`ring_alpha`]).
    #[cfg(test)]
    pub(crate) fn ring_alpha(&self, now: Instant, reduce_motion: bool) -> Option<f32> {
        ring_alpha(self.ring?.0, now, reduce_motion)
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
            ActedKind::Move => tr!("computer_dock.did_screen_move"),
        })
    }
}

/// An action under way in words, short enough for a badge ("Clicking").
fn activity_line(step: &Acted) -> String {
    match &step.action {
        ActedKind::Screenshot | ActedKind::Zoom => tr!("computer_dock.doing_look"),
        ActedKind::Find => tr!("computer_dock.doing_find"),
        ActedKind::Click => tr!("computer_dock.doing_click"),
        ActedKind::RightClick => tr!("computer_dock.doing_right_click"),
        ActedKind::DoubleClick => tr!("computer_dock.doing_double_click"),
        ActedKind::Type(_) => tr!("computer_dock.doing_type"),
        ActedKind::Key(keys) => tr!("computer_dock.doing_key", keys = keys),
        ActedKind::Scroll => tr!("computer_dock.doing_scroll"),
        ActedKind::Drag => tr!("computer_dock.doing_drag"),
        ActedKind::Menu(_) => tr!("computer_dock.doing_menu"),
        ActedKind::Focus => tr!("computer_dock.doing_focus"),
        ActedKind::Open => tr!("computer_dock.doing_open"),
        ActedKind::Move => tr!("computer_dock.doing_move"),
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
        ActedKind::Move => tr!("computer_dock.did_screen_move"),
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

    const GLIDE: Duration = Duration::from_millis(260);

    fn acted(action: ActedKind, point: Option<[f32; 2]>) -> Acted {
        Acted {
            app: "TextEdit".into(),
            action,
            window: Some(7),
            point,
        }
    }

    #[test]
    fn the_band_shows_while_granted_and_a_stop_stays_until_dismissed() {
        let mut dock = ComputerDock::default();
        assert!(!dock.has_content());
        dock.on_granted();
        assert!(dock.has_content());
        dock.set_granted(false);
        assert!(!dock.has_content());
        dock.on_stopped();
        assert!(dock.has_content(), "a stop keeps saying why");
        dock.dismiss();
        assert!(!dock.has_content(), "closing a stopped band removes it");
        dock.on_stopped();
        dock.on_granted();
        assert!(!dock.stopped(), "a new grant is live again");
        dock.dismiss();
        assert!(dock.has_content(), "dismiss never hides a live grant");
    }

    #[test]
    fn steps_count_and_summarize() {
        let mut dock = ComputerDock::default();
        assert_eq!(dock.summary(), None);
        let now = Instant::now();
        dock.on_acted(acted(ActedKind::Click, Some([0.5, 0.25])), now, GLIDE);
        dock.on_acted(acted(ActedKind::Key("cmd+s".into()), None), now, GLIDE);
        assert_eq!(dock.steps(), 2);
        assert_eq!(dock.summary().as_deref(), Some("Pressed cmd+s in TextEdit"));
        assert_eq!(
            dock.ring_point(),
            None,
            "an action with no point leaves no ring"
        );

        let long = "a".repeat(60);
        dock.on_acted(acted(ActedKind::Type(long), None), now, GLIDE);
        assert_eq!(
            dock.summary(),
            Some(format!("Typed “{}…” in TextEdit", "a".repeat(40)))
        );
        dock.on_acted(
            acted(ActedKind::Menu(vec!["File".into(), "Save".into()]), None),
            now,
            GLIDE,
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
        dock.on_acted(screen(ActedKind::Click), now, GLIDE);
        assert_eq!(dock.summary().as_deref(), Some("Clicked on the screen"));
        assert_eq!(dock.last_app(), None, "no app to name in the header");
        dock.on_acted(screen(ActedKind::Type("hi".into())), now, GLIDE);
        assert_eq!(dock.summary().as_deref(), Some("Typed “hi”"));
        dock.on_acted(screen(ActedKind::Key("cmd+s".into())), now, GLIDE);
        assert_eq!(dock.summary().as_deref(), Some("Pressed cmd+s"));
    }

    #[test]
    fn computer_full_control_counts_as_control_and_clears_a_stop() {
        let mut dock = ComputerDock::default();
        let state = FullControlState {
            paused: false,
            tap: true,
            display: 1,
        };
        dock.on_stopped();
        dock.set_full_control(Some(state));
        assert!(!dock.stopped(), "a start is live again");
        assert!(dock.has_content());
        assert_eq!(dock.controlling().as_deref(), Some("the screen"));
        dock.set_apps(vec!["TextEdit".into()]);
        assert_eq!(dock.controlling().as_deref(), Some("TextEdit, the screen"));
        dock.set_full_control(None);
        assert_eq!(dock.controlling().as_deref(), Some("TextEdit"));
    }

    #[test]
    fn the_ring_fades_and_respects_reduce_motion() {
        let mut dock = ComputerDock::default();
        let at = Instant::now();
        dock.on_acted(acted(ActedKind::Click, Some([0.5, 0.5])), at, GLIDE);
        assert_eq!(dock.ring_point(), Some([0.5, 0.5]));
        let ms = |n| at + Duration::from_millis(n);
        assert_eq!(dock.ring_alpha(ms(0), false), Some(1.0));
        let mid = dock.ring_alpha(ms(300), false).expect("still showing");
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
        assert_eq!(dock.ring_alpha(ms(700), false), None);
        assert_eq!(dock.ring_alpha(ms(300), true), Some(1.0), "no fade");
        assert_eq!(dock.ring_alpha(ms(700), true), None);
    }

    fn acting(serial: u64, action: ActedKind, at: Option<[f32; 2]>) -> Acting {
        Acting {
            serial,
            step: acted(action, at),
            aim: at.map(|at| Aim {
                pid: 42,
                window: 7,
                at,
            }),
        }
    }

    #[test]
    fn the_pointer_glides_and_the_ring_waits_for_it() {
        let mut dock = ComputerDock::default();
        let start = Instant::now();
        let ms = |n| start + Duration::from_millis(n);
        dock.on_acting(acting(1, ActedKind::Click, Some([0.2, 0.2])), start, GLIDE);
        let pointer = dock.pointer().unwrap();
        assert_eq!(
            pointer.position(start),
            [0.2, 0.2],
            "the first target: no glide"
        );
        dock.on_acting(
            acting(2, ActedKind::Click, Some([0.8, 0.2])),
            ms(1000),
            GLIDE,
        );
        // The heartbeat read the click's end along with its start.
        dock.on_acted(acted(ActedKind::Click, Some([0.8, 0.2])), ms(1000), GLIDE);
        let [x, y] = dock.pointer().unwrap().position(ms(1060));
        assert!(x > 0.2 && x < 0.8, "{x}");
        assert_eq!(y, 0.2);
        assert_eq!(dock.ring_alpha(ms(1060), false), None, "still on its way");
        assert_eq!(dock.pointer().unwrap().position(ms(1260)), [0.8, 0.2]);
        assert!(!dock.pointer().unwrap().moving(ms(1260)));
        assert_eq!(dock.ring_alpha(ms(1260), false), Some(1.0));
        // Reduce Motion: it is there at once, and so is the ring.
        dock.on_acting(
            acting(3, ActedKind::Click, Some([0.1, 0.9])),
            ms(3000),
            Duration::ZERO,
        );
        dock.on_acted(
            acted(ActedKind::Click, Some([0.1, 0.9])),
            ms(3000),
            Duration::ZERO,
        );
        assert_eq!(dock.pointer().unwrap().position(ms(3000)), [0.1, 0.9]);
        assert_eq!(dock.ring_alpha(ms(3000), true), Some(1.0));
        // The next target: the ring fades where the click was.
        dock.on_acting(
            acting(4, ActedKind::Click, Some([0.9, 0.1])),
            ms(3100),
            GLIDE,
        );
        assert_eq!(dock.ring_in(7), Some((ms(3000), [0.1, 0.9])));
        assert_eq!(dock.ring_in(8), None, "another window");
    }

    #[test]
    fn the_pointer_does_not_cross_from_one_window_to_another() {
        let now = Instant::now();
        let mut pointer = AgentPointer::at(7, [0.1, 0.1], now);
        pointer.go(8, [0.9, 0.9], now, GLIDE);
        assert_eq!(pointer.position(now), [0.9, 0.9]);
        assert_eq!(pointer.window(), 8);
    }

    #[test]
    fn a_quick_action_stays_named_long_enough_to_read() {
        let mut dock = ComputerDock::default();
        let start = Instant::now();
        let ms = |n| start + Duration::from_millis(n);
        dock.on_acting(acting(1, ActedKind::Click, Some([0.5, 0.5])), start, GLIDE);
        assert_eq!(dock.activity().as_deref(), Some("Clicking"));
        dock.on_acting_ended(1, ms(20));
        assert!(!dock.settle_activity(ms(400)));
        assert!(dock.activity().is_some());
        assert!(dock.settle_activity(ms(900)));
        assert_eq!(dock.activity(), None);
        // A slow one is named for as long as it runs, and an older action's
        // end does not end it.
        dock.on_acting(
            acting(2, ActedKind::Type("secret".into()), None),
            ms(1000),
            GLIDE,
        );
        dock.on_acting_ended(1, ms(1100));
        assert!(!dock.settle_activity(ms(60_000)));
        assert_eq!(
            dock.activity().as_deref(),
            Some("Typing"),
            "never what is being typed: this one shows over other apps"
        );
    }

    #[test]
    fn the_desktop_pointer_shows_only_while_the_agent_works_there() {
        let mut dock = ComputerDock::default();
        let start = Instant::now();
        let ms = |n| start + Duration::from_millis(n);
        dock.set_apps(vec!["TextEdit".into()]);
        dock.on_acting(acting(1, ActedKind::Screenshot, None), start, GLIDE);
        assert_eq!(dock.desktop_pointer(start), None, "nothing pointed at yet");
        dock.on_acting(acting(2, ActedKind::Click, Some([0.5, 0.5])), start, GLIDE);
        assert_eq!(dock.desktop_pointer(start).unwrap().aim.at, [0.5, 0.5]);
        // Typing after the click: it stays where the click was.
        dock.on_acting(acting(3, ActedKind::Type("a".into()), None), ms(100), GLIDE);
        let shown = dock.desktop_pointer(ms(100)).unwrap();
        assert_eq!(
            (shown.aim.at, shown.label.as_deref()),
            ([0.5, 0.5], Some("Typing"))
        );
        dock.on_acting_ended(3, ms(200));
        dock.settle_activity(ms(1000));
        assert!(dock.desktop_pointer(ms(1000)).is_some());
        assert_eq!(dock.desktop_pointer(ms(2700)), None, "idle: it goes");
        // Working in another window: not over this one.
        let mut other = acting(4, ActedKind::Key("a".into()), None);
        other.step.window = Some(9);
        dock.on_acting(other, ms(3000), GLIDE);
        assert_eq!(dock.desktop_pointer(ms(3000)), None);
        // Control ended: gone at once, whatever was running.
        dock.on_acting(
            acting(5, ActedKind::Click, Some([0.5, 0.5])),
            ms(4000),
            GLIDE,
        );
        assert!(dock.desktop_pointer(ms(4000)).is_some());
        dock.set_apps(Vec::new());
        assert_eq!(dock.desktop_pointer(ms(4000)), None);
        assert!(dock.activity().is_none() && dock.pointer().is_none());
    }
}
