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
        pid: 42,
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
