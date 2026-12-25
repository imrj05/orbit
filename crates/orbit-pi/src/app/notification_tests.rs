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

/// List a session whose folder is gone: it opens without starting an agent.
fn list_session(app: &Entity<OrbitApp>, cx: &mut TestAppContext) -> PathBuf {
    let path = PathBuf::from("/tmp/orbit-banner-click.jsonl");
    let session = SessionInfo {
        path: path.clone(),
        id: "banner-click".into(),
        cwd: PathBuf::from("/tmp/orbit-banner-click-missing"),
        title: "Fix the parser".into(),
        first_message: String::new(),
        modified: SystemTime::UNIX_EPOCH,
    };
    app.update(cx, |app, _| app.sessions.push(session));
    path
}

fn click_the_banner(cx: &mut TestAppContext) {
    let tag = cx.delivered_system_notifications()[0].tag.clone();
    cx.simulate_system_notification_response(SystemNotificationResponse {
        tag,
        action_id: None,
    });
    cx.run_until_parked();
}

#[gpui::test]
async fn a_click_brings_the_window_and_opens_the_session(cx: &mut TestAppContext) {
    let (app, window) = background_shell(cx).await;
    let path = list_session(&app, cx);
    finish_turn(&app, "/tmp/orbit-banner-click.jsonl", cx);
    click_the_banner(cx);

    assert!(window
        .update(cx, |_, window, _| window.is_window_active())
        .unwrap());
    app.read_with(cx, |app, _| {
        assert_eq!(app.current_session_path, Some(path));
    });
}

/// Also for the session already open, where switching is a no-op.
#[gpui::test]
async fn a_click_uncovers_the_chat(cx: &mut TestAppContext) {
    let (app, _window) = background_shell(cx).await;
    let path = list_session(&app, cx);
    finish_turn(&app, "/tmp/orbit-banner-click.jsonl", cx);
    for current in [None, Some(path.clone())] {
        app.update(cx, |app, _| {
            app.current_session_path = current;
            app.settings_open = true;
            app.worktrees_open = true;
        });
        click_the_banner(cx);
        app.read_with(cx, |app, _| {
            assert!(!app.settings_open);
            assert!(!app.worktrees_open);
            assert_eq!(app.current_session_path.as_ref(), Some(&path));
        });
    }
}

#[gpui::test]
async fn a_click_asks_before_dropping_unsaved_subagent_edits(cx: &mut TestAppContext) {
    use subagents_ui::SubagentAction;

    let (app, _window) = background_shell(cx).await;
    let path = list_session(&app, cx);
    finish_turn(&app, "/tmp/orbit-banner-click.jsonl", cx);
    app.update(cx, |app, cx| {
        app.settings_open = true;
        app.settings_section = SettingsSection::Subagents;
        app.subagents = crate::subagent_file::builtin_agents();
        app.selected_subagent = Some(app.subagents[0].name().to_string());
        app.rebuild_subagent_editor(cx);
        let prompt = app.subagent_editor.as_ref().unwrap().prompt.clone();
        prompt.update(cx, |input, cx| input.set_text("edited", cx));
    });
    click_the_banner(cx);
    app.update(cx, |app, cx| {
        assert!(app.settings_open, "the edits stay on screen");
        assert_eq!(app.current_session_path, None);

        app.apply_subagent_action(SubagentAction::ConfirmDiscard, cx);
        assert!(!app.settings_open);
        assert_eq!(app.current_session_path, Some(path));
    });
}

#[gpui::test]
async fn a_click_on_a_deleted_session_only_brings_the_window(cx: &mut TestAppContext) {
    let (app, window) = background_shell(cx).await;
    finish_turn(&app, "/sessions/gone.jsonl", cx);
    let before = app.read_with(cx, |app, _| app.current_session_path.clone());

    click_the_banner(cx);

    assert!(window
        .update(cx, |_, window, _| window.is_window_active())
        .unwrap());
    app.read_with(cx, |app, _| {
        assert_eq!(app.current_session_path, before);
    });
}
