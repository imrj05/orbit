//! The full-control badge (macOS): one small floating window, app-wide, that
//! shows while any session holds full-screen control — "Orbit is controlling
//! your screen" with **Stop**, and, while the person's own mouse movement has
//! paused the agent, "Paused — you moved the mouse" with **Resume**.
//!
//! It is a GPUI `PopUp` window (a non-activating `NSPanel`, the D26 menu-bar
//! panel's technique), opened without focus at the top centre of the main
//! display, so it never takes the keyboard from the app the agent works in.
//! On its `NSWindow` it is then raised to the status level, joins every Space
//! (full-screen ones included) and is excluded from screen capture
//! (`sharingType = .none`), so the agent's screenshots never show it.
//!
//! It stays an ordinary, mouse-accepting window on purpose: the helper's
//! pointer check resolves the window under a target point through
//! `CGWindowListCopyWindowInfo`, and a listed window owned by Orbit counts as
//! `never` — so the agent can never click the badge's own Stop. Making it
//! ignore mouse events at the window-server level would drop it from that
//! list, and `sharingType = .none` only hides it from capture, not the list.
//!
//! It owns no session state: the shell pushes the holder's cached
//! [`FullControlState`] into it on the heartbeat (`sync_computer_badge`), and
//! its buttons call back into the shell, which finds the holder — the
//! on-screen session or a parked one.

use std::{cell::Cell, rc::Rc};

use gpui::{
    canvas, size, Bounds, WeakEntity, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind,
    WindowOptions,
};

use super::*;
use crate::computer_dock::ComputerDock;
use crate::computer_use::host::ComputerUseHost;
use crate::computer_use::screen::FullControlState;
use crate::theme::tokens::{ButtonSize, DynamicSpacing, IconSize, Radius, TextSize};
use crate::ui::button::{Button, ButtonVariant};
use crate::ui::prelude::*;

// Bespoke: the badge *is* a window; its frame is window geometry, not a
// component metric. Opened wide, then fitted to the pill on its first frame.
const OPEN_W: f32 = 560.;
const BADGE_H: f32 = 40.;
/// The gap between the top of the display's visible frame (under the menu
/// bar, and the notch where there is one) and the badge.
const GAP: f64 = 6.;

/// The badge window, if open, and the state it was last given.
#[derive(Default)]
pub(crate) struct BadgeSlot {
    window: Option<WindowHandle<ComputerBadge>>,
    shown: Option<FullControlState>,
    /// An open is deferred to the end of the current update.
    opening: bool,
    /// The last open failed (logged once); the next heartbeat tries again.
    failed: bool,
}

impl OrbitApp {
    /// The cached full-control state of the session holding it (only one
    /// can: the screen lock is app-wide), on screen or parked.
    pub(crate) fn full_control_state(&self) -> Option<FullControlState> {
        std::iter::once(&self.computer_dock)
            .chain(self.lives.values().map(|parked| &parked.computer_dock))
            .chain(self.pending_parks.iter().map(|parked| &parked.computer_dock))
            .find_map(ComputerDock::full_control)
    }

    /// Run `f` on the full-control holder's host and dock.
    fn with_full_control_holder(&mut self, f: impl FnOnce(&ComputerUseHost, &mut ComputerDock)) {
        if self.computer_dock.full_control().is_some() {
            if let Some(host) = &self.computer {
                f(host, &mut self.computer_dock);
            }
            return;
        }
        let parked = self
            .lives
            .values_mut()
            .chain(self.pending_parks.iter_mut())
            .find(|parked| parked.computer_dock.full_control().is_some());
        if let Some(parked) = parked {
            if let Some(host) = &parked.computer {
                f(host, &mut parked.computer_dock);
            }
        }
    }

    /// The badge's Stop: full control ends now, whichever session holds it;
    /// its app grants and clipboard grant stay.
    pub(crate) fn stop_full_control_from_badge(&mut self, cx: &mut Context<Self>) {
        self.with_full_control_holder(|host, dock| {
            host.stop_full_control();
            dock.set_full_control(host.full_control());
        });
        self.sync_computer_badge(cx);
        cx.notify();
    }

    /// The badge's Resume: the agent may act again.
    pub(crate) fn resume_full_control_from_badge(&mut self, cx: &mut Context<Self>) {
        self.with_full_control_holder(|host, dock| {
            host.resume_full_control();
            dock.set_full_control(host.full_control());
        });
        self.sync_computer_badge(cx);
        cx.notify();
    }

    /// Heartbeat: open, update or close the badge to match the holder.
    pub(crate) fn sync_computer_badge(&mut self, cx: &mut Context<Self>) {
        let state = self.full_control_state();
        let slot = &mut self.computer_badge;
        match (state, slot.window) {
            (Some(state), Some(handle)) => {
                if slot.shown != Some(state) {
                    slot.shown = Some(state);
                    handle
                        .update(cx, |badge, _, cx| {
                            badge.state = state;
                            cx.notify();
                        })
                        .ok();
                }
            }
            (Some(state), None) => {
                if slot.opening {
                    return;
                }
                slot.opening = true;
                slot.shown = Some(state);
                let shell = cx.entity().downgrade();
                // Opened after this update: the window's first frame must not
                // find the shell already borrowed.
                cx.defer(move |cx| {
                    let logged = shell
                        .read_with(cx, |app, _| app.computer_badge.failed)
                        .unwrap_or(true);
                    let handle = open_badge(shell.clone(), state, logged, cx);
                    shell
                        .update(cx, |app, cx| {
                            let slot = &mut app.computer_badge;
                            slot.opening = false;
                            slot.window = handle;
                            slot.shown = handle.map(|_| state);
                            slot.failed = handle.is_none();
                            // It may have ended (or changed) meanwhile. A
                            // failed open is not retried here, which would
                            // loop within this frame: the next heartbeat
                            // syncs again.
                            if handle.is_some() {
                                app.sync_computer_badge(cx);
                            }
                        })
                        .ok();
                });
            }
            (None, Some(handle)) => {
                slot.window = None;
                slot.shown = None;
                cx.defer(move |cx| {
                    handle
                        .update(cx, |_, window, _| window.remove_window())
                        .ok();
                });
            }
            (None, None) => slot.shown = None,
        }
    }

    /// Whether the badge window is open (tests).
    #[cfg(test)]
    pub(crate) fn computer_badge_open(&self) -> bool {
        self.computer_badge.window.is_some()
    }
}

/// Open the badge on the main display; `logged`: a failure was already
/// reported, so a retry that fails again stays quiet.
fn open_badge(
    shell: WeakEntity<OrbitApp>,
    state: FullControlState,
    logged: bool,
    cx: &mut App,
) -> Option<WindowHandle<ComputerBadge>> {
    let display = cx.primary_display();
    let display_w = display
        .as_ref()
        .map_or(OPEN_W, |display| f32::from(display.bounds().size.width));
    let options = WindowOptions {
        // Centred at the top; `configure_native` then moves it under the
        // menu bar (and notch) from the screen's visible frame.
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: point(px(((display_w - OPEN_W) / 2.).max(0.)), px(GAP as f32)),
            size: size(px(OPEN_W), px(BADGE_H)),
        })),
        titlebar: None,
        // Never key: the person's (and the agent's) app keeps the keyboard.
        focus: false,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        display_id: display.map(|display| display.id()),
        window_background: WindowBackgroundAppearance::Transparent,
        app_id: Some("dev.orbit.pi".into()),
        ..Default::default()
    };
    let opened = cx.open_window(options, |window, cx| {
        configure_native(window);
        cx.new(|_| ComputerBadge {
            shell,
            state,
            fitted: Rc::new(Cell::new(OPEN_W)),
        })
    });
    match opened {
        Ok(handle) => Some(handle),
        Err(err) => {
            if !logged {
                eprintln!("Orbit: could not open the full-control badge: {err}");
            }
            None
        }
    }
}

/// Never key, status level, every Space, never captured, and placed under
/// the menu bar. Test windows have no AppKit window (their raw handle
/// panics).
#[cfg(not(test))]
fn configure_native(window: &Window) {
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{
        NSPanel, NSStatusWindowLevel, NSView, NSWindowCollectionBehavior, NSWindowSharingType,
    };
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: GPUI's AppKit handle points at the window's live content view,
    // which stays alive while `window` is borrowed; `NSView` is its class.
    let view: &NSView = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let Some(native) = view.window() else {
        return;
    };
    // `.none` hides it from every capture (the agent's screenshots, its
    // preview stream) but keeps it in the window list the helper's pointer
    // check reads; see the module comment.
    native.setSharingType(NSWindowSharingType::None);
    native.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::FullScreenAuxiliary,
    );
    native.setLevel(NSStatusWindowLevel);
    // GPUI's pop-up panel may become key on a click; only a control that
    // needs the keyboard should make it so, and the badge has none. A
    // click on Stop or Resume then leaves the frontmost app's key window
    // (and the keyboard focus the agent types into) where it was.
    let object: &AnyObject = &native;
    if let Some(panel) = object.downcast_ref::<NSPanel>() {
        panel.setBecomesKeyOnlyIfNeeded(true);
    }
    // Centred, just under the top of the visible frame: below the menu bar,
    // and below the notch on displays that have one.
    if let Some(screen) = native.screen() {
        let visible = screen.visibleFrame();
        let mut frame = native.frame();
        frame.origin.x = visible.origin.x + (visible.size.width - frame.size.width) / 2.;
        frame.origin.y = visible.origin.y + visible.size.height - GAP - frame.size.height;
        native.setFrame_display(frame, true);
    }
}

#[cfg(test)]
fn configure_native(_: &Window) {}

/// Fit the window's width to the pill, keeping it centred where it is.
#[cfg(not(test))]
fn fit_width(window: &Window, width: f32) {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: as in `configure_native`.
    let view: &NSView = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let Some(native) = view.window() else {
        return;
    };
    let mut frame = native.frame();
    let width = f64::from(width);
    if (frame.size.width - width).abs() < 0.5 {
        return;
    }
    let center = frame.origin.x + frame.size.width / 2.;
    frame.size.width = width;
    frame.origin.x = center - width / 2.;
    native.setFrame_display(frame, true);
}

#[cfg(test)]
fn fit_width(_: &Window, _: f32) {}

/// The badge's root view.
pub(crate) struct ComputerBadge {
    shell: WeakEntity<OrbitApp>,
    state: FullControlState,
    /// The pill width the window was last fitted to.
    fitted: Rc<Cell<f32>>,
}

impl Render for ComputerBadge {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = *theme::get(cx);
        let paused = self.state.paused;
        let line = |text: String, color: Hsla| {
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_size(TextSize::Small.px(&theme))
                .text_color(color)
                .child(text)
        };
        let stop = self.shell.clone();
        let resume = self.shell.clone();
        let resume = paused.then(|| {
            Button::new("computer-badge-resume", ButtonVariant::Tinted)
                .size(ButtonSize::Default)
                .label(tr!("computer_use.badge_resume"))
                .on_click(&theme, move |_, _, cx| {
                    resume
                        .update(cx, |app, cx| app.resume_full_control_from_badge(cx))
                        .ok();
                })
                .debug_selector(|| "computer-badge-resume".to_string())
        });
        let stop = Button::new("computer-badge-stop", ButtonVariant::Danger)
            .size(ButtonSize::Default)
            .icon("icons/stop.svg")
            .label(tr!("computer_use.badge_stop"))
            .on_click(&theme, move |_, _, cx| {
                stop.update(cx, |app, cx| app.stop_full_control_from_badge(cx))
                    .ok();
            })
            .debug_selector(|| "computer-badge-stop".to_string());

        // Measure the pill each frame and fit the window to it once the
        // frame is done (resizing mid-draw would re-enter the window).
        let fitted = self.fitted.clone();
        let measure = canvas(
            move |bounds, window, cx| {
                let width = f32::from(bounds.size.width).ceil();
                if (width - fitted.get()).abs() < 0.5 || width < 1. {
                    return;
                }
                fitted.set(width);
                let handle = window.window_handle();
                cx.defer(move |cx| {
                    handle
                        .update(cx, |_, window, _| fit_width(window, width))
                        .ok();
                });
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        // Bespoke: like the menu-bar panel, this pill *is* a window, so it
        // takes the floating surface's fill and edge but no frost (a blur
        // would sample the window's own clear pixels) and no drop shadow
        // (the window edge would clip it).
        let pill = div()
            .relative()
            .flex_none()
            .h_full()
            .flex()
            .items_center()
            .gap(DynamicSpacing::Base08.px(&theme))
            .pl(DynamicSpacing::Base12.px(&theme))
            .pr(DynamicSpacing::Base06.px(&theme))
            .bg(theme.surface_elevated)
            .border_1()
            .border_color(theme.border_strong)
            .rounded(Radius::XLarge.px(&theme))
            .font_family(theme::ui_font_family())
            .child(icon(
                "icons/monitor.svg",
                IconSize::Small.px(&theme),
                theme.accent_text,
            ))
            .child(
                line(tr!("computer_use.badge"), theme.text_primary).font_weight(FontWeight::MEDIUM),
            )
            .children(paused.then(|| line(tr!("computer_use.badge_paused"), theme.text_secondary)))
            .children(resume)
            .child(stop)
            .child(measure);

        div()
            .id("computer-badge")
            .debug_selector(|| "computer-badge".to_string())
            .size_full()
            .flex()
            .child(pill)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::computer_use::host::tests::{fixture_sharing, Client, Fixture};
    use crate::computer_use::screen::tests::{screen_helper_with, TWO_DISPLAYS};
    use crate::computer_use::Locks;
    use crate::theme::{Theme, ThemeId};
    use serde_json::json;
    use std::time::{Duration, Instant};

    pub(crate) fn new_app(cx: &mut gpui::TestAppContext) -> Entity<OrbitApp> {
        cx.update(|cx| {
            cx.set_global(Theme::for_id(ThemeId::Orbit));
            let app = cx.new(OrbitApp::new);
            app.update(cx, |app, _| {
                app.client = None;
                app.computer = None;
            });
            app
        })
    }

    /// Ticks the computer-use heartbeat (and flushes its deferred window
    /// work) until `step` holds; ≤ 5 s.
    pub(crate) fn until(
        cx: &mut gpui::TestAppContext,
        app: &Entity<OrbitApp>,
        what: &str,
        step: impl Fn(&mut OrbitApp, &mut Context<OrbitApp>) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            cx.update(|cx| app.update(cx, |app, cx| app.tick_computer_use(cx)));
            cx.run_until_parked();
            if cx.update(|cx| app.update(cx, |app, cx| step(app, cx))) {
                return;
            }
            assert!(Instant::now() < deadline, "never happened: {what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// A host on the fake helper with full control and the clipboard, its
    /// "pi" connected; `watch` answers `watch_start` (shell, ends in `;`).
    pub(crate) fn host(watch: &str) -> (Fixture, Client) {
        let fx = fixture_sharing(&screen_helper_with(TWO_DISPLAYS, watch), Locks::default());
        fx.host.bind_peer(std::process::id());
        let c = Client::connect(&fx.host);
        (fx, c)
    }

    pub(crate) fn take_host(fx: Fixture) -> (tempfile::TempDir, ComputerUseHost) {
        let Fixture { _dir, host } = fx;
        (_dir, host)
    }

    /// Asks for full control through the app's card and allows it.
    pub(crate) fn grant_full_control(cx: &mut gpui::TestAppContext, app: &Entity<OrbitApp>, c: &mut Client) {
        c.send(json!({"id": "f", "tool": "request_full_control", "params": {}}));
        until(cx, app, "the full-control card", |app, _| {
            app.computer_access.as_ref().map(|card| card.kind)
                == Some(super::super::computer_use_ui::CardKind::FullControl)
        });
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                assert!(app.computer_access.as_ref().unwrap().apps.is_empty());
                app.answer_computer_access(true, cx);
                assert_eq!(app.computer_answers.last(), Some(&("f".to_string(), true)));
            })
        });
        let reply = c.recv().expect("the request's reply");
        assert_eq!(reply["result"]["granted"], true, "{reply}");
    }

    #[gpui::test]
    fn the_full_control_card_answers_and_opens_the_badge(cx: &mut gpui::TestAppContext) {
        let app = new_app(cx);
        let (fx, mut c) = host("");
        let (_dir, host) = take_host(fx);
        cx.update(|cx| app.update(cx, |app, _| app.computer = Some(host)));
        grant_full_control(cx, &app, &mut c);
        until(cx, &app, "the badge opens", |app, _| app.computer_badge_open());
        cx.update(|cx| {
            let app = app.read(cx);
            assert_eq!(
                app.full_control_state().map(|s| (s.paused, s.tap)),
                Some((false, true))
            );
            assert_eq!(app.computer_dock.controlling().as_deref(), Some("the screen"));
            assert!(app.computer_dock_has_content(), "the dock has it too");
        });
        // A clipboard card is the same card, answered through its own call.
        c.send(json!({"id": "r", "tool": "read_clipboard", "params": {}}));
        until(cx, &app, "the clipboard card", |app, _| {
            app.computer_access.as_ref().map(|card| card.kind)
                == Some(super::super::computer_use_ui::CardKind::Clipboard)
        });
        cx.update(|cx| app.update(cx, |app, cx| app.answer_computer_access(true, cx)));
        assert_eq!(c.recv().unwrap()["result"]["text"], "hello");
        // Released by the model: the badge closes.
        assert_eq!(c.call("x", "release_full_control", json!({}))["result"], json!({}));
        until(cx, &app, "the badge closes", |app, _| {
            !app.computer_badge_open() && app.full_control_state().is_none()
        });
    }

    #[gpui::test]
    fn the_badge_stops_a_parked_sessions_full_control(cx: &mut gpui::TestAppContext) {
        let app = new_app(cx);
        let (fx, mut c) = host("");
        let (dir, host) = take_host(fx);
        let path = dir.path().join("session.jsonl");
        let pi = fake_pi(dir.path());
        cx.update(|cx| {
            app.update(cx, |app, _| {
                app.adopt_client(pi);
                app.current_session_path = Some(path.clone());
                app.busy = true;
                app.execution.start();
                app.computer = Some(host);
            })
        });
        // An app grant first: Stop on the badge must leave it.
        c.send(json!({"id": "a", "tool": "request_access", "params": {"apps": ["TextEdit"]}}));
        until(cx, &app, "the app card", |app, _| app.computer_access.is_some());
        cx.update(|cx| app.update(cx, |app, cx| app.answer_computer_access(true, cx)));
        c.recv().expect("access reply");
        grant_full_control(cx, &app, &mut c);
        until(cx, &app, "the badge opens", |app, _| app.computer_badge_open());
        cx.update(|cx| app.update(cx, |app, _| app.park_active_session()));
        until(cx, &app, "still shown while parked", |app, _| {
            app.computer_badge_open() && app.full_control_state().is_some()
        });
        cx.update(|cx| app.update(cx, |app, cx| app.stop_full_control_from_badge(cx)));
        cx.run_until_parked();
        cx.update(|cx| {
            let app = app.read(cx);
            assert!(!app.computer_badge_open(), "the badge closes at once");
            let parked = app.lives.get(&path).expect("still parked");
            let host = parked.computer.as_ref().expect("its host");
            assert_eq!(host.full_control(), None, "full control ended");
            assert_eq!(host.granted().len(), 1, "its app grant stays");
        });
        let later = c.call("k", "key", json!({"keys": "a"}));
        assert_eq!(later["error"], "not_granted", "{later}");
    }

    #[gpui::test]
    fn pausing_shows_resume_and_resume_resumes(cx: &mut gpui::TestAppContext) {
        let app = new_app(cx);
        let (fx, mut c) = host("");
        let (dir, host) = take_host(fx);
        cx.update(|cx| app.update(cx, |app, _| app.computer = Some(host)));
        grant_full_control(cx, &app, &mut c);
        c.call("s", "screenshot", json!({}));
        // `slowpause` reports a real mouse movement while it runs.
        let out = c.call("k", "key", json!({"keys": "slowpause"}));
        assert!(out.get("result").is_some(), "{out}");
        until(cx, &app, "paused", |app, _| {
            app.full_control_state().is_some_and(|s| s.paused) && app.computer_badge_open()
        });
        let shown = |cx: &mut gpui::TestAppContext, paused: bool| {
            let (_, vcx) = cx.add_window_view(|_, _| ComputerBadge {
                shell: app.downgrade(),
                state: FullControlState {
                    paused,
                    tap: true,
                    display: 1,
                },
                fitted: Rc::new(Cell::new(OPEN_W)),
            });
            vcx.run_until_parked();
            let resume = vcx.debug_bounds("computer-badge-resume").is_some();
            let stop = vcx.debug_bounds("computer-badge-stop").is_some();
            (resume, stop)
        };
        assert_eq!(shown(cx, true), (true, true), "Resume beside Stop");
        assert_eq!(shown(cx, false), (false, true), "Stop only");
        cx.update(|cx| app.update(cx, |app, cx| app.resume_full_control_from_badge(cx)));
        until(cx, &app, "resumed", |app, _| {
            app.full_control_state().is_some_and(|s| !s.paused)
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        let log = dir.path().join("helper.log");
        while !std::fs::read_to_string(&log)
            .unwrap_or_default()
            .contains(r#""cmd":"watch_resume""#)
        {
            assert!(Instant::now() < deadline, "watch_resume never sent");
            std::thread::sleep(Duration::from_millis(10));
        }
        let after = c.call("c", "left_click", json!({"x": 10, "y": 10}));
        assert!(after.get("result").is_some(), "{after}");
    }

    #[gpui::test]
    fn input_monitoring_denied_is_reported_not_fatal(cx: &mut gpui::TestAppContext) {
        // The helper's tap could not be created: full control still starts.
        let app = new_app(cx);
        let (fx, mut c) = host(r#"printf '{"id":%s,"result":{"tap":false}}\n' "$id"; continue;"#);
        let (_dir, host) = take_host(fx);
        cx.update(|cx| app.update(cx, |app, _| app.computer = Some(host)));
        grant_full_control(cx, &app, &mut c);
        until(cx, &app, "started without the tap", |app, _| {
            app.full_control_state().is_some_and(|s| !s.tap) && app.computer_badge_open()
        });
        assert!(c.call("s", "screenshot", json!({})).get("result").is_some());
        // Stop still works (from the dock's Stop too).
        cx.update(|cx| app.update(cx, |app, cx| app.stop_computer_use(cx)));
        until(cx, &app, "the badge closes", |app, _| !app.computer_badge_open());

        // Settings says what is missing, beside the other grants.
        struct SectionProbe(Entity<OrbitApp>);
        impl Render for SectionProbe {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                self.0
                    .read(cx)
                    .computer_use_section(*theme::get(cx), self.0.clone(), true)
            }
        }
        let report = {
            use std::os::unix::fs::PermissionsExt as _;
            let helper = _dir.path().join("status-helper");
            std::fs::write(
                &helper,
                "#!/bin/sh\necho '{\"screen\":true,\"accessibility\":true,\"input_monitoring\":false,\"clipboard\":true}'\n",
            )
            .unwrap();
            std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
            crate::computer_permissions::DevicePermissions::check(&helper).unwrap()
        };
        assert_eq!(report.input_monitoring, Some(false));
        for (autonomous, painted) in [(json!(["screen"]), true), (json!(["app"]), false)] {
            let vcx = cx.add_empty_window();
            vcx.update(|_, cx| {
                app.update(cx, |app, _| {
                    app.computer_permissions = Some(Ok(serde_json::from_value(
                        json!({"version": 2, "enabled": true, "blocked": [], "autonomous": autonomous}),
                    )
                    .unwrap()));
                    app.computer_grants.report = Some(Ok(report));
                })
            });
            vcx.draw(
                point(px(0.), px(0.)),
                gpui::size(px(620.), px(1400.)),
                |_, cx| cx.new(|_| SectionProbe(app.clone())),
            );
            assert_eq!(
                vcx.debug_bounds("computer-input-monitoring-off").is_some(),
                painted,
                "the note shows only while full control is on"
            );
            assert!(vcx.debug_bounds("computer-use-full-screen").is_some());
            assert!(vcx.debug_bounds("computer-use-clipboard").is_some());
            assert!(
                vcx.debug_bounds("computer-clipboard-off").is_none(),
                "the clipboard is allowed"
            );
        }
    }

    /// Grants the clipboard through the app's card.
    pub(crate) fn grant_clipboard(cx: &mut gpui::TestAppContext, app: &Entity<OrbitApp>, c: &mut Client) {
        c.send(json!({"id": "r", "tool": "read_clipboard", "params": {}}));
        until(cx, app, "the clipboard card", |app, _| {
            app.computer_access.as_ref().map(|card| card.kind)
                == Some(super::super::computer_use_ui::CardKind::Clipboard)
        });
        cx.update(|cx| app.update(cx, |app, cx| app.answer_computer_access(true, cx)));
        assert_eq!(c.recv().unwrap()["result"]["text"], "hello");
    }

    pub(crate) fn settings_change(
        cx: &mut gpui::TestAppContext,
        app: &Entity<OrbitApp>,
        change: super::super::permissions_ui::ComputerChange,
    ) {
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                app.computer_permissions_busy = false;
                app.update_computer_permissions(change, cx);
            })
        });
    }

    #[gpui::test]
    fn turning_capabilities_off_in_settings_ends_them_in_a_parked_session(
        cx: &mut gpui::TestAppContext,
    ) {
        use super::super::permissions_ui::ComputerChange;
        let app = new_app(cx);
        let (fx, mut c) = host("");
        let (dir, host) = take_host(fx);
        let path = dir.path().join("session.jsonl");
        let pi = fake_pi(dir.path());
        cx.update(|cx| {
            app.update(cx, |app, _| {
                app.adopt_client(pi);
                app.current_session_path = Some(path.clone());
                app.busy = true;
                app.execution.start();
                app.computer = Some(host);
            })
        });
        grant_full_control(cx, &app, &mut c);
        grant_clipboard(cx, &app, &mut c);
        cx.update(|cx| app.update(cx, |app, _| app.park_active_session()));
        let parked = |cx: &mut gpui::TestAppContext| {
            cx.update(|cx| {
                let app = app.read(cx);
                let host = app.lives.get(&path).and_then(|p| p.computer.as_ref()).expect("parked host");
                (host.full_control().is_some(), host.clipboard_granted())
            })
        };
        assert_eq!(parked(cx), (true, true));
        settings_change(cx, &app, ComputerChange::Autonomous("clipboard", false));
        assert_eq!(parked(cx), (true, false), "only the clipboard ends");
        cx.update(|cx| app.update(cx, |app, _| app.computer_grants.ask_when_checked = true));
        settings_change(cx, &app, ComputerChange::Autonomous("screen", false));
        assert_eq!(parked(cx), (false, false));
        cx.update(|cx| {
            let app = app.read(cx);
            assert!(!app.computer_grants.ask_when_checked, "no macOS ask after turning it off");
            assert!(app.full_control_state().is_none());
        });
        until(cx, &app, "the badge closes", |app, _| !app.computer_badge_open());
        let later = c.call("k", "key", json!({"keys": "a"}));
        assert_eq!(later["error"], "not_granted", "{later}");
    }

    #[gpui::test]
    fn the_master_switch_off_ends_full_control_and_the_clipboard(cx: &mut gpui::TestAppContext) {
        use super::super::permissions_ui::ComputerChange;
        let app = new_app(cx);
        let (fx, mut c) = host("");
        let (_dir, host) = take_host(fx);
        cx.update(|cx| app.update(cx, |app, _| app.computer = Some(host)));
        grant_full_control(cx, &app, &mut c);
        grant_clipboard(cx, &app, &mut c);
        cx.update(|cx| app.update(cx, |app, _| app.computer_grants.ask_when_checked = true));
        settings_change(cx, &app, ComputerChange::Enabled(false));
        cx.update(|cx| {
            let app = app.read(cx);
            let host = app.computer.as_ref().expect("its host");
            assert_eq!(host.full_control(), None);
            assert!(!host.clipboard_granted());
            assert!(app.full_control_state().is_none());
            assert!(!app.computer_grants.ask_when_checked);
            assert_eq!(app.computer_changes, vec![ComputerChange::Enabled(false)]);
        });
    }

    #[gpui::test]
    fn turning_full_control_off_withdraws_its_open_card(cx: &mut gpui::TestAppContext) {
        use super::super::permissions_ui::ComputerChange;
        let app = new_app(cx);
        let (fx, mut c) = host("");
        let (_dir, host) = take_host(fx);
        cx.update(|cx| app.update(cx, |app, _| app.computer = Some(host)));
        c.send(json!({"id": "f", "tool": "request_full_control", "params": {}}));
        until(cx, &app, "the full-control card", |app, _| app.computer_access.is_some());
        settings_change(cx, &app, ComputerChange::Autonomous("screen", false));
        assert_eq!(c.recv().unwrap(), json!({"id": "f", "error": "cancelled"}));
        until(cx, &app, "the card goes", |app, _| app.computer_access.is_none());
        // The clipboard card goes with the master switch.
        c.send(json!({"id": "r", "tool": "read_clipboard", "params": {}}));
        until(cx, &app, "the clipboard card", |app, _| app.computer_access.is_some());
        settings_change(cx, &app, ComputerChange::Enabled(false));
        assert_eq!(c.recv().unwrap(), json!({"id": "r", "error": "cancelled"}));
        until(cx, &app, "the card goes", |app, _| app.computer_access.is_none());
    }

    pub(crate) fn fake_pi(dir: &std::path::Path) -> PiClient {
        use std::os::unix::fs::PermissionsExt as _;
        let bin = dir.join("fake-pi");
        std::fs::write(&bin, "#!/bin/sh\nexec cat >/dev/null\n").expect("write fake pi");
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        PiClient::spawn_with_bin(bin.to_str().expect("utf-8"), dir, None).expect("spawn fake pi")
    }
}
