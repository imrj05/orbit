//! Background events leave as system banners, and a clicked banner comes back
//! as its session. Test builds send every platform's banners through GPUI's
//! test platform, which is the path Windows and Linux ship.

use super::*;
use crate::theme::{Theme, ThemeId};
use crate::toast::ToastKind;
use gpui::{SystemNotificationResponse, TestAppContext, WindowOptions};

/// A shell in a window that is behind another app, with the sound off so a
/// test run stays quiet.
async fn background_shell(
    cx: &mut TestAppContext,
) -> (Entity<OrbitApp>, gpui::WindowHandle<OrbitApp>) {
    let (app, window) = cx.update(|cx| {
        cx.set_global(Theme::for_id(ThemeId::Orbit));
        let app = cx.new(OrbitApp::new);
        app.update(cx, |app, _| {
            app.window_active = false;
            app.notification_prefs = notifications::Prefs {
                desktop: true,
                sound: false,
                toasts: true,
            };
        });
        let root = app.clone();
        let window = cx.open_window(WindowOptions::default(), move |_, _| root);
        (app, window)
    });
    (app, window.await.expect("open a window"))
}

fn finish_turn(app: &Entity<OrbitApp>, session: &str, cx: &mut TestAppContext) {
    app.update(cx, |app, cx| {
        app.post_notification(
            Some(Path::new(session)),
            Some("Fix the parser"),
            "Turn finished",
            "All tests pass.",
            ToastKind::Success,
            cx,
        );
    });
}

#[gpui::test]
async fn a_background_event_is_a_banner_with_its_session(cx: &mut TestAppContext) {
    let (app, _window) = background_shell(cx).await;
    finish_turn(&app, "/sessions/a.jsonl", cx);

    let banners = cx.delivered_system_notifications();
    assert_eq!(banners.len(), 1, "the app named itself, so it is delivered");
    assert_eq!(banners[0].title, "Fix the parser");
    assert_eq!(banners[0].body, "Turn finished\nAll tests pass.");

    // A newer event from the same session takes the older banner's place.
    finish_turn(&app, "/sessions/a.jsonl", cx);
    finish_turn(&app, "/sessions/b.jsonl", cx);
    assert_eq!(cx.delivered_system_notifications().len(), 2);
}

#[gpui::test]
async fn no_banner_in_front_or_when_switched_off(cx: &mut TestAppContext) {
    let (app, _window) = background_shell(cx).await;
    app.update(cx, |app, _| app.window_active = true);
    finish_turn(&app, "/sessions/a.jsonl", cx);
    app.update(cx, |app, _| {
        app.window_active = false;
        app.notification_prefs.desktop = false;
    });
    finish_turn(&app, "/sessions/a.jsonl", cx);
    assert!(cx.shown_system_notifications().is_empty());
}

#[gpui::test]
async fn a_click_brings_the_window_and_opens_the_session(cx: &mut TestAppContext) {
    let (app, window) = background_shell(cx).await;
    // A folder that is gone opens the session without starting an agent.
    let session = SessionInfo {
        path: PathBuf::from("/tmp/orbit-banner-click.jsonl"),
        id: "banner-click".into(),
        cwd: PathBuf::from("/tmp/orbit-banner-click-missing"),
        title: "Fix the parser".into(),
        first_message: String::new(),
        modified: SystemTime::UNIX_EPOCH,
    };
    let path = session.path.clone();
    app.update(cx, |app, _| app.sessions.push(session));
    finish_turn(&app, "/tmp/orbit-banner-click.jsonl", cx);

    let tag = cx.delivered_system_notifications()[0].tag.clone();
    cx.simulate_system_notification_response(SystemNotificationResponse {
        tag,
        action_id: None,
    });
    cx.run_until_parked();

    assert!(window
        .update(cx, |_, window, _| window.is_window_active())
        .unwrap());
    app.read_with(cx, |app, _| {
        assert_eq!(app.current_session_path, Some(path));
    });
}

#[gpui::test]
async fn a_click_on_a_deleted_session_only_brings_the_window(cx: &mut TestAppContext) {
    let (app, window) = background_shell(cx).await;
    finish_turn(&app, "/sessions/gone.jsonl", cx);
    let before = app.read_with(cx, |app, _| app.current_session_path.clone());

    let tag = cx.delivered_system_notifications()[0].tag.clone();
    cx.simulate_system_notification_response(SystemNotificationResponse {
        tag,
        action_id: None,
    });
    cx.run_until_parked();

    assert!(window
        .update(cx, |_, window, _| window.is_window_active())
        .unwrap());
    app.read_with(cx, |app, _| {
        assert_eq!(app.current_session_path, before);
    });
}
