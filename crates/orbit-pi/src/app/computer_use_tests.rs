//! The app-control approval card: how host events open and close it, and
//! that an answer reaches the host exactly once. No live host here — the
//! answers the card sends are recorded on `computer_answers` in tests.
#![cfg(target_os = "macos")]

use super::*;
use crate::computer_use::host::HostEvent;
use crate::computer_use::{AppIdentity, Level};
use crate::theme::{Theme, ThemeId};

fn text_edit() -> AppIdentity {
    AppIdentity {
        name: "TextEdit".into(),
        bundle: "com.apple.TextEdit".into(),
        pid: Some(42),
        level: Level::Click,
    }
}

fn requested(id: &str) -> HostEvent {
    HostEvent::AccessRequested {
        request: id.into(),
        apps: vec![text_edit()],
    }
}

fn with_app(cx: &mut gpui::TestAppContext, f: impl FnOnce(&mut OrbitApp, &mut Context<OrbitApp>)) {
    cx.update(|cx| {
        cx.set_global(Theme::for_id(ThemeId::Orbit));
        let app = cx.new(OrbitApp::new);
        app.update(cx, |app, cx| {
            app.client = None;
            app.computer = None;
            f(app, cx);
        });
    });
}

#[gpui::test]
fn aborted_request_closes_the_card_without_granting(cx: &mut gpui::TestAppContext) {
    with_app(cx, |app, cx| {
        app.apply_computer_events(vec![requested("r1")], cx);
        let card = app.computer_access.as_ref().expect("the card opens");
        assert_eq!(card.request, "r1");
        assert_eq!(card.apps, vec![text_edit()]);

        app.apply_computer_events(
            vec![HostEvent::AccessWithdrawn {
                request: "r1".into(),
            }],
            cx,
        );
        assert!(
            app.computer_access.is_none(),
            "a withdrawn request closes the card"
        );
        assert!(
            app.computer_answers.is_empty(),
            "nothing was granted or denied"
        );
    });
}

#[gpui::test]
fn allow_answers_the_host_and_clears_the_card(cx: &mut gpui::TestAppContext) {
    with_app(cx, |app, cx| {
        app.apply_computer_events(vec![requested("r1")], cx);
        app.answer_computer_access(true, cx);
        assert!(app.computer_access.is_none());
        assert_eq!(app.computer_answers, vec![("r1".to_string(), true)]);
        // A second answer with no card open sends nothing.
        app.answer_computer_access(false, cx);
        assert_eq!(app.computer_answers.len(), 1);
    });
}

#[gpui::test]
fn a_withdrawal_for_another_request_keeps_the_card(cx: &mut gpui::TestAppContext) {
    with_app(cx, |app, cx| {
        app.apply_computer_events(vec![requested("r1")], cx);
        app.apply_computer_events(
            vec![HostEvent::AccessWithdrawn {
                request: "other".into(),
            }],
            cx,
        );
        assert!(app.computer_access.is_some());
    });
}

#[gpui::test]
fn a_second_request_while_a_card_is_open_is_denied(cx: &mut gpui::TestAppContext) {
    with_app(cx, |app, cx| {
        app.apply_computer_events(vec![requested("r1"), requested("r2")], cx);
        assert_eq!(
            app.computer_access.as_ref().map(|c| c.request.as_str()),
            Some("r1")
        );
        assert_eq!(app.computer_answers, vec![("r2".to_string(), false)]);
    });
}

#[gpui::test]
fn enter_right_after_the_card_opens_does_not_grant(cx: &mut gpui::TestAppContext) {
    use std::time::{Duration, Instant};
    with_app(cx, |app, cx| {
        app.apply_computer_events(vec![requested("r1")], cx);
        let opened = app.computer_access.as_ref().unwrap().armed_at;
        // A stray Enter (meant for the composer) inside the guard is ignored.
        assert!(!app.confirm_computer_access(opened + Duration::from_millis(50), cx));
        assert!(app.computer_access.is_some(), "the card stays open");
        assert!(app.computer_answers.is_empty(), "nothing was granted");
        // Even after the guard, the default answer is Deny.
        let later = Instant::now() + super::computer_use_ui::CONFIRM_GUARD;
        assert!(app.confirm_computer_access(later, cx));
        assert_eq!(app.computer_answers, vec![("r1".to_string(), false)]);
    });
}

#[gpui::test]
fn the_cursor_starts_on_deny_and_moves_in_painted_order(cx: &mut gpui::TestAppContext) {
    use std::time::Instant;
    with_app(cx, |app, cx| {
        app.apply_computer_events(vec![requested("r1")], cx);
        let later = Instant::now() + super::computer_use_ui::CONFIRM_GUARD;
        let card = app.computer_access.as_ref().unwrap();
        assert_eq!(card.confirm_choice(later), Some(false), "Deny first");
        // → (next) lands on Allow, which is painted right of Deny.
        app.move_computer_highlight(1, cx);
        let card = app.computer_access.as_ref().unwrap();
        assert_eq!(card.confirm_choice(later), Some(true));
        assert!(app.confirm_computer_access(later, cx));
        assert_eq!(app.computer_answers, vec![("r1".to_string(), true)]);
    });
}

/// A scripted pi: `body` is the shell script after the shebang. The tempdir
/// (and the script) go when the returned guard drops.
fn fake_pi(body: &str) -> (tempfile::TempDir, PathBuf) {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().expect("fake-pi dir");
    let bin = dir.path().join("fake-pi");
    std::fs::write(&bin, format!("#!/bin/sh\n{body}\n")).expect("write fake pi");
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    (dir, bin)
}

fn spawn_fake(bin: &Path, cwd: &Path) -> PiClient {
    PiClient::spawn_with_bin(bin.to_str().expect("utf-8 path"), cwd, None).expect("spawn fake pi")
}

fn new_app(cx: &mut gpui::TestAppContext) -> Entity<OrbitApp> {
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

#[gpui::test]
fn parking_keeps_the_card_and_resume_restores_it(cx: &mut gpui::TestAppContext) {
    let app = new_app(cx);
    let (dir, bin) = fake_pi("exec cat >/dev/null");
    let path = dir.path().join("session.jsonl");
    let session = SessionInfo {
        path: path.clone(),
        id: "computer-card".into(),
        cwd: dir.path().to_path_buf(),
        title: "App control".into(),
        first_message: "open TextEdit".into(),
        modified: SystemTime::now(),
    };
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            let client = spawn_fake(&bin, dir.path());
            app.adopt_client(client);
            app.current_session_path = Some(path.clone());
            app.busy = true;
            app.execution.start();
            app.apply_computer_events(vec![requested("r1")], cx);

            app.park_active_session();
            assert!(app.computer_access.is_none(), "the card leaves with the session");
            assert!(!app.computer_access_focus_pending);
            let parked = app.lives.get(&path).expect("the session parks");
            assert_eq!(
                parked.computer_access.as_ref().map(|c| c.request.as_str()),
                Some("r1"),
                "parking keeps the unanswered card on the session"
            );
            assert!(app.computer_answers.is_empty(), "parking answers nothing");

            app.switch_to_session(session.clone(), true, cx);
            assert_eq!(
                app.computer_access.as_ref().map(|c| c.request.as_str()),
                Some("r1"),
                "resuming the session reopens its card"
            );
            assert!(app.computer_access_focus_pending, "and it asks for focus");
            assert!(app.computer_answers.is_empty());
        });
    });
}

#[gpui::test]
fn process_exit_clears_an_open_card(cx: &mut gpui::TestAppContext) {
    let app = new_app(cx);
    let (dir, bin) = fake_pi("exit 0");
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            let client = spawn_fake(&bin, dir.path());
            app.adopt_client(client);
            app.apply_computer_events(vec![requested("r1")], cx);
            assert!(app.computer_access.is_some());
        });
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let exited = cx.update(|cx| {
            app.update(cx, |app, cx| {
                app.tick(cx);
                app.runtime.exited
            })
        });
        if exited {
            break;
        }
        assert!(Instant::now() < deadline, "the fake pi never exited");
        std::thread::sleep(Duration::from_millis(10));
    }
    cx.update(|cx| {
        app.update(cx, |app, _| {
            assert!(app.computer_access.is_none(), "a dead pi's card goes with it");
            assert!(!app.computer_access_focus_pending);
            assert!(app.computer_answers.is_empty(), "nobody is left to answer");
        });
    });
}

#[gpui::test]
fn drop_client_clears_an_open_card(cx: &mut gpui::TestAppContext) {
    let app = new_app(cx);
    let (dir, bin) = fake_pi("exec cat >/dev/null");
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            let client = spawn_fake(&bin, dir.path());
            app.adopt_client(client);
            app.apply_computer_events(vec![requested("r1")], cx);
            assert!(app.computer_access.is_some());

            app.drop_client();
            assert!(app.client.is_none());
            assert!(app.computer_access.is_none(), "stopping pi closes its card");
            assert!(!app.computer_access_focus_pending);
            assert!(app.computer_answers.is_empty());
        });
    });
}

#[test]
fn only_an_app_without_a_process_says_it_is_not_running() {
    use super::computer_use_ui::app_note;
    assert_eq!(app_note(&text_edit()), None);
    let closed = AppIdentity {
        pid: None,
        ..text_edit()
    };
    assert_eq!(
        app_note(&closed).as_deref(),
        Some("Not running — the agent may open it")
    );
}

#[gpui::test]
fn a_second_full_control_or_clipboard_card_is_refused(cx: &mut gpui::TestAppContext) {
    use super::computer_use_ui::CardKind;
    use crate::computer_use::screen::FullControlEvent;
    with_app(cx, |app, cx| {
        app.apply_computer_events(
            vec![
                HostEvent::FullControl(FullControlEvent::Requested {
                    request: "f".into(),
                }),
                HostEvent::ClipboardRequested {
                    request: "c".into(),
                },
                requested("r"),
            ],
            cx,
        );
        let card = app.computer_access.as_ref().expect("the first card stays");
        assert_eq!((card.kind, card.request.as_str()), (CardKind::FullControl, "f"));
        assert_eq!(
            app.computer_answers,
            vec![("c".to_string(), false), ("r".to_string(), false)],
            "the later cards are denied at once"
        );
        // Withdrawn like any card.
        app.apply_computer_events(
            vec![HostEvent::AccessWithdrawn {
                request: "f".into(),
            }],
            cx,
        );
        assert!(app.computer_access.is_none());
        // A clipboard card answers through its own kind.
        app.apply_computer_events(
            vec![HostEvent::ClipboardRequested {
                request: "c2".into(),
            }],
            cx,
        );
        assert_eq!(app.computer_access.as_ref().map(|c| c.kind), Some(CardKind::Clipboard));
        app.answer_computer_access(false, cx);
        assert_eq!(app.computer_answers.last(), Some(&("c2".to_string(), false)));
    });
}
