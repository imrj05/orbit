//! Opening — and re-opening — the app's one main window.
//!
//! macOS does not quit an app when its last window closes. The Dock icon
//! stays (with the running dot), and clicking it asks the app to show a
//! window again: `applicationShouldHandleReopen:hasVisibleWindows:`, which
//! GPUI surfaces as [`Application::on_reopen`]. An app that never installs a
//! handler answers nothing, so the Dock click is a no-op and only a full quit
//! brings a window back. Orbit installs one here.
//!
//! Reopening restores the *same* shell rather than building a second one —
//! see [`Shell`].

use std::time::Duration;

use gpui::{
    prelude::*, px, size, App, Application, AsyncApp, Bounds, Entity, Focusable, Global,
    WindowBounds, WindowOptions,
};

use crate::{
    app::OrbitApp,
    platform, theme,
    tray::{self, CloseAction, TrayEvent},
    window_state,
};

/// The shell model, parked while no window is open.
///
/// A window only *views* this entity — the pi child process behind it, the
/// streaming transcript, the open session, every in-flight request live in
/// [`OrbitApp`]. Dropping the entity when the window closes would kill the
/// run the user closed the window over, so it is parked in a global instead
/// and the next window re-renders the state that is already there.
#[derive(Default)]
pub struct Shell {
    parked: Option<Entity<OrbitApp>>,
    opening: bool,
    pending_new_tasks: usize,
}

impl Global for Shell {}

/// Answer the Dock's reopen request with a window.
///
/// Registered on the [`Application`] before it runs, because that is where
/// the platform callback lives; macOS only fires it when it reports no
/// visible window, which is exactly the windowless state this handles. The
/// emptiness check is belt-and-braces: a hidden-but-alive window already
/// responds to a Dock click on its own, and a second window is never what
/// the user asked for.
pub fn install_reopen_handler(application: &mut Application) {
    application.on_reopen(|cx| {
        // Only the main window counts: the usage panel or the full-control
        // badge being open must not stand in for it.
        if main_window(cx).is_none() {
            open(cx);
        }
    });
}

/// The main window, if one is open: the window whose root is the shell.
/// Orbit's other windows (the menu-bar usage panel, the full-control badge)
/// have roots of their own and are never it.
pub(crate) fn main_window(cx: &App) -> Option<gpui::WindowHandle<OrbitApp>> {
    cx.windows()
        .into_iter()
        .find_map(|window| window.downcast::<OrbitApp>())
}

/// The one [`OrbitApp`], parked in the [`Shell`] global across window closes.
///
/// Built on the first open and reused afterwards: the pi process and the
/// stream it feeds outlive the window that showed them, so a second window
/// must render the shell that is already there.
///
/// `default_global` installs an empty shell on the first open and leaves the
/// parked one alone on reopen.
fn shell(cx: &mut App) -> Entity<OrbitApp> {
    // Clone out and drop the borrow before creating anything that could touch
    // the global again.
    if let Some(parked) = cx.default_global::<Shell>().parked.clone() {
        return parked;
    }
    let app = cx.new(OrbitApp::new);
    // Detect installed editors/terminals for the header "open in" control
    // (off-thread; icons load once).
    app.update(cx, |app, cx| app.detect_open_in_apps(cx));
    app.update(cx, |app, _| app.seed_quota_from_shared_cache());
    cx.default_global::<Shell>().parked = Some(app.clone());
    spawn_heartbeat(cx, &app);
    // A process-global tray sender must not retain a test's thread-local
    // GPUI executor after its window fixture has been torn down.
    if !cfg!(test) {
        spawn_tray_listener(cx);
    }
    spawn_backdrop_clock(cx, &app);
    app
}

/// Act on a tray click as soon as it lands, instead of on the next heartbeat
/// (up to 250 ms later while Orbit idles in the background). The heartbeat
/// still drains the same queue, so a click is never lost if this ends.
fn spawn_tray_listener(cx: &mut App) {
    use futures::StreamExt as _;
    let mut clicks = tray::subscribe();
    cx.spawn(async move |cx: &mut AsyncApp| {
        while clicks.next().await.is_some() {
            cx.update(handle_tray_events);
        }
    })
    .detach();
}

/// Open the main window, rendering the parked shell when there is one.
pub fn open(cx: &mut App) {
    // Dock and tray requests can arrive before GPUI registers the window.
    if main_window(cx).is_some() || cx.default_global::<Shell>().opening {
        return;
    }
    cx.default_global::<Shell>().opening = true;
    let app = shell(cx);

    // Below this the zones have nothing left to give (`app/window_fit.rs`).
    let min_size = size(
        px(crate::app::window_fit::MIN_W),
        px(crate::app::window_fit::MIN_H),
    );
    let (window_bounds, display_id, opened_as) = initial_bounds(min_size, cx);
    let opening = cx.open_window(
        WindowOptions {
            window_bounds: Some(window_bounds),
            display_id,
            window_min_size: Some(min_size),
            titlebar: Some(platform::titlebar_options()),
            app_id: Some("dev.orbit.pi".into()),
            focus: true,
            // Open already see-through when the Desktop background is on, so
            // the first frame does not flash an opaque window.
            window_background: crate::theme::window_background(*crate::theme::get(cx)),
            ..Default::default()
        },
        move |window, cx| {
            theme::watch_system_appearance(window, cx);
            // What the close button does is the user's choice (#131).
            window.on_window_should_close(cx, should_close);

            // Focus the composer so typing works immediately; track
            // window focus so background notifications know whether
            // the user is already looking at the transcript.
            app.update(cx, |app, cx| {
                app.watch_window_activation(window, cx);
                app.watch_window_bounds(opened_as, window, cx);
                let handle = app.input.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            });

            // Debug builds only: announce the sampler so "the chord did
            // nothing" and "the sampler is not in this binary" are different
            // observations, then honour ORBIT_PERF if it is set.
            #[cfg(debug_assertions)]
            {
                eprintln!("perf: frame sampler ready — \u{2318}\u{2325}P starts a capture");
                crate::perf::note_launch();
                crate::perf::start_from_env(window);
                crate::app::perf_script::start_from_env(&app, window, cx);
            }

            app
        },
    );
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = opening.await;
        cx.update(|cx| {
            let shell = cx.default_global::<Shell>();
            shell.opening = false;
            let pending = std::mem::take(&mut shell.pending_new_tasks);
            match result {
                Ok(window) => {
                    sync_tray(cx);
                    // Window focus alone does not activate NSApp on reopen.
                    cx.activate(true);
                    for _ in 0..pending {
                        new_task(window.into(), cx);
                    }
                }
                Err(error) => eprintln!("Orbit: could not open the main window: {error}"),
            }
        });
    })
    .detach();
}

/// Where the main window opens and the state used to seed its bounds watcher.
/// On Wayland the compositor chooses the initial window state and placement.
/// Other platforms restore the saved state or open maximized over a centered frame.
fn initial_bounds(
    min_size: gpui::Size<gpui::Pixels>,
    cx: &mut App,
) -> (WindowBounds, Option<gpui::DisplayId>, window_state::Saved) {
    let saved = window_state::Saved::load();
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    if gpui::guess_compositor() == "Wayland" {
        let opened_as = window_state::wayland_start(saved, min_size);
        return (WindowBounds::Windowed(opened_as.bounds), None, opened_as);
    }

    let displays = cx.displays();
    let restored = saved.and_then(|saved| {
        let infos: Vec<_> = displays
            .iter()
            .map(|d| window_state::DisplayInfo {
                uuid: d.uuid().ok().map(|u| u.to_string()),
                bounds: d.bounds(),
            })
            .collect();
        let restore = window_state::restore(&saved, &infos, min_size)?;
        Some((restore, infos))
    });
    if let Some((restore, infos)) = restored {
        let display = &displays[restore.display];
        return (
            restore.window_bounds(),
            Some(display.id()),
            window_state::Saved {
                bounds: restore.bounds,
                maximized: restore.maximized,
                fullscreen: restore.fullscreen,
                display: infos[restore.display].uuid.clone(),
            },
        );
    }

    let (w, h) = match cx.primary_display().map(|d| d.bounds().size) {
        Some(s) => (
            (f32::from(s.width) * 0.85).min(1440.),
            (f32::from(s.height) * 0.9).min(920.),
        ),
        None => (1240., 840.),
    };
    let restore_bounds = Bounds::centered(None, size(px(w), px(h)), cx);
    (
        WindowBounds::Maximized(restore_bounds),
        None,
        window_state::Saved {
            bounds: restore_bounds,
            maximized: true,
            fullscreen: false,
            display: None,
        },
    )
}

/// Quit the way ⌘Q / Ctrl+Q does: through the shell, so a quit waits for a
/// fork in flight instead of leaving a branch this run never adopted.
pub fn request_quit(cx: &mut App) {
    let parked = cx
        .try_global::<Shell>()
        .and_then(|shell| shell.parked.clone());
    match parked {
        Some(app) => app.update(cx, |app, cx| {
            app.request_quit(crate::app::QuitRequest::User, cx)
        }),
        None => cx.quit(),
    }
}

/// The window's close button, per Settings → General → Closing the window.
fn should_close(window: &mut gpui::Window, cx: &mut App) -> bool {
    let policy = theme::get(cx).ui.close_behavior;
    match tray::close_action(policy, tray::icon_up()) {
        CloseAction::CloseWindow => true,
        CloseAction::HideWindow => {
            tray::hide_window(window);
            false
        }
        CloseAction::Quit => {
            // Deferred so the quit does not run inside the platform's close
            // callback; a deferred quit (fork in flight) leaves the window up.
            cx.defer(request_quit);
            false
        }
    }
}

/// The tray icon's labels in the current language.
fn tray_labels() -> tray::TrayLabels {
    tray::TrayLabels {
        tooltip: tr!("tray.tooltip"),
        show: tr!("tray.show_orbit"),
        new_task: tr!("menu.new_task"),
        quit: tr!("tray.quit_orbit"),
    }
}

/// Put the tray icon up while the close policy hides to it, and down
/// otherwise. Called on open and whenever the UI preferences change.
pub fn sync_tray(cx: &mut App) {
    let wanted = theme::get(cx).ui.close_behavior == tray::CloseBehavior::HideToTray;
    tray::set_icon(wanted.then(tray_labels).as_ref(), cx);
}

/// Act on the tray icon's clicks, with a full [`App`] in hand.
fn handle_tray_events(cx: &mut App) {
    for event in tray::drain() {
        match event {
            TrayEvent::Show => {
                reveal(cx);
            }
            TrayEvent::NewTask => {
                if let Some(window) = reveal(cx) {
                    new_task(window, cx);
                } else {
                    cx.default_global::<Shell>().pending_new_tasks += 1;
                }
            }
            TrayEvent::Quit => request_quit(cx),
            TrayEvent::TogglePanel(anchor) => {
                let parked = cx
                    .try_global::<Shell>()
                    .and_then(|shell| shell.parked.clone());
                if let Some(app) = parked {
                    crate::app::menubar_ui::toggle_menu_bar_panel(app, anchor, cx);
                }
            }
        }
    }
}

fn new_task(window: gpui::AnyWindowHandle, cx: &mut App) {
    window
        .update(cx, |_, window, cx| {
            window.dispatch_action(Box::new(crate::NewSession), cx)
        })
        .ok();
}

/// Bring the main window back: show the hidden one (Windows), or open a new
/// one onto the parked shell when it was closed (macOS).
pub(crate) fn reveal(cx: &mut App) -> Option<gpui::AnyWindowHandle> {
    crate::app::menubar_ui::close_menu_bar_panel(cx);
    if let Some(window) = main_window(cx) {
        window
            .update(cx, |_, window, _| {
                tray::show_window(window);
                window.activate_window();
            })
            .ok();
        cx.activate(true);
        return Some(window.into());
    }
    open(cx);
    None
}

/// Drain pi events into the UI for the life of the app.
///
/// Spawned on the [`App`], not on a window: a parked shell keeps its pi
/// process running with no window open, so the heartbeat still has to drain
/// its stream, notify a finished run, and reap idle processes. `notify()`
/// with no window open is a no-op, so the repaint half costs nothing.
fn spawn_heartbeat(cx: &mut App, app: &Entity<OrbitApp>) {
    let heartbeat = app.clone();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut delay = IDLE_BEAT;
        loop {
            cx.background_executor().timer(delay).await;
            let beat = heartbeat.update(cx, |app: &mut OrbitApp, cx| {
                let on_screen = app.tick(cx);
                // The headline quota beside the menu-bar icon and in its dial;
                // an unchanged reading costs nothing (the backend compares
                // before touching AppKit).
                tray::set_status(app.menu_bar_status().as_deref(), app.menu_bar_fraction());
                app.check_quota_alerts(cx);
                Beat {
                    on_screen,
                    any: on_screen || app.background_run_live(),
                    frontmost: app.window_frontmost(),
                }
            });
            // Outside the shell's update: showing a window may open one,
            // which renders (and so updates) the shell itself.
            cx.update(handle_tray_events);
            delay = heartbeat_delay(beat);
        }
    })
    .detach();
}

/// The heartbeat's resting cadence: how often pi's stdout is drained.
const IDLE_BEAT: Duration = Duration::from_millis(90);
/// The streaming cadence (~60 Hz), so streamed tokens land smoothly instead
/// of in visible 90 ms batches.
const STREAMING_BEAT: Duration = Duration::from_millis(16);
/// Nothing running and the window behind another app: nobody is waiting on
/// a stream, so the beat only has to notice the rare idle event (a toast
/// lapsing, an extension notice). Waking 11 times a second for that was most
/// of an idle Orbit's energy use.
const BACKGROUND_IDLE_BEAT: Duration = Duration::from_millis(250);

/// What one heartbeat saw, for choosing the next beat's delay.
#[derive(Clone, Copy)]
struct Beat {
    /// The session on screen has a run in flight.
    on_screen: bool,
    /// Any session — on screen or parked — has a run in flight.
    any: bool,
    /// The main window is frontmost.
    frontmost: bool,
}

/// The next beat's delay. Only a run the user can watch in a frontmost window
/// earns the streaming cadence; behind another app the stream still drains
/// every [`IDLE_BEAT`] — nothing is lost, the channel is unbounded — but the
/// window stops repainting at the display rate while someone works elsewhere.
/// With no run anywhere and the window in the background the beat rests at
/// [`BACKGROUND_IDLE_BEAT`]; a run, or the window coming forward, restores
/// the faster beat on the next wake.
fn heartbeat_delay(beat: Beat) -> Duration {
    if beat.on_screen && beat.frontmost {
        STREAMING_BEAT
    } else if beat.any || beat.frontmost {
        IDLE_BEAT
    } else {
        BACKGROUND_IDLE_BEAT
    }
}

/// The new-task dither field's own clock.
///
/// Deliberately not the RPC heartbeat: that beat idles at ~90 ms because that
/// is how often pi's stdout must be drained, and a field drawn on it can only
/// reach ~11 Hz — too few steps for a one-bit screen, whose grain boils rather
/// than flows when a single step turns over several per cent of the plane.
///
/// This loop only advances the field's phase and asks for one repaint. It never
/// drains events, never runs a background poll, and costs a sleeping timer
/// while no new-task page is on screen (and no raster while Reduce Motion
/// holds the frame) — `tick_backdrop` says which cadence applies.
fn spawn_backdrop_clock(cx: &mut App, app: &Entity<OrbitApp>) {
    let field = app.clone();
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            // One beat per field frame while the field is moving (10 Hz; see
            // `backdrop::FPS` for why that is enough). The field only advances
            // a frame when the phase crosses one, so a page that is not on
            // screen asks for nothing.
            let delay = crate::backdrop::frame_interval();
            cx.background_executor().timer(delay).await;
            let moving = field.update(cx, |app: &mut OrbitApp, cx| app.tick_backdrop(cx));
            if !moving {
                // Nothing to animate: wait for the page to come back rather
                // than waking 30 times a second over a session.
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
            }
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_frontmost_live_run_gets_the_streaming_beat() {
        let beat = |on_screen, any, frontmost| {
            heartbeat_delay(Beat {
                on_screen,
                any,
                frontmost,
            })
        };
        assert_eq!(beat(true, true, true), STREAMING_BEAT);
        // Behind another app a live run still drains at the resting beat.
        assert_eq!(beat(true, true, false), IDLE_BEAT);
        // A parked run keeps the resting beat, so its settle notifies promptly.
        assert_eq!(beat(false, true, false), IDLE_BEAT);
        assert_eq!(beat(false, true, true), IDLE_BEAT);
        assert_eq!(beat(false, false, true), IDLE_BEAT);
        // Idle and in the background: the slow beat.
        assert_eq!(beat(false, false, false), BACKGROUND_IDLE_BEAT);
    }
    use crate::theme::{Theme, ThemeId};
    use gpui::TestAppContext;

    /// Regression for #63: after the window closes the app is still alive, so
    /// the next window has to render the parked shell — same `OrbitApp`, same
    /// pi process — instead of building a second one.
    ///
    /// `open()` itself cannot run here: the test platform's `zoom()` is
    /// `unimplemented!()`, so a `WindowBounds::Maximized` window never opens.
    /// This covers the shell hand-off that `open()` depends on.
    #[gpui::test]
    fn reopening_reuses_the_parked_shell(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(Theme::for_id(ThemeId::Orbit));
            let first = shell(cx).entity_id();

            assert_eq!(
                shell(cx).entity_id(),
                first,
                "a second open must reuse the shell, not build another"
            );
            assert_eq!(
                cx.global::<Shell>().parked.as_ref().map(Entity::entity_id),
                Some(first),
                "the shell stays parked for the next window"
            );
        });
    }

    /// Another window of Orbit's (the usage panel, the full-control badge)
    /// is never taken for the main window: a Dock reopen and `reveal` must
    /// still open the main one.
    #[gpui::test]
    fn another_window_is_not_the_main_window(cx: &mut TestAppContext) {
        struct Other;
        impl gpui::Render for Other {
            fn render(
                &mut self,
                _: &mut gpui::Window,
                _: &mut gpui::Context<Self>,
            ) -> impl IntoElement {
                gpui::div()
            }
        }
        cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
        cx.add_window(|_, _| Other);
        cx.update(|cx| {
            assert_eq!(cx.windows().len(), 1);
            assert!(
                main_window(cx).is_none(),
                "the badge is not the main window"
            );
        });
        let main = cx.add_window(|_, cx| OrbitApp::new(cx));
        cx.update(|cx| {
            assert_eq!(
                main_window(cx).map(|w| w.window_id()),
                Some(main.window_id()),
            );
        });
    }
}
