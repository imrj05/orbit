//! The suggested next message is ghost text in the empty composer: Tab, `→`,
//! or a click on its keycap writes it in, Escape declines it, and it never
//! shows once what it was generated for has changed.

use super::*;
use crate::widgets::{ExtensionWidget, WidgetPlacement};

const SUGGESTION: &str = "Run the tests and fix what fails";
const KEYCAP: &str = "accept-follow-up-suggestion";

fn offer(app: &mut OrbitApp, text: &str, cx: &mut Context<OrbitApp>) {
    let payload = serde_json::json!({
        "mode": app.access_mode.as_wire(),
        "workflow": app.workflow_mode.as_wire(),
        "suggestions": [text],
    });
    app.extension_widgets = vec![ExtensionWidget {
        key: "orbit-follow-up-suggestions".into(),
        placement: WidgetPlacement::AboveEditor,
        lines: vec![payload.to_string()],
    }];
    app.sync_composer_placeholder(cx);
    cx.notify();
}

fn open_app(cx: &mut gpui::TestAppContext) -> (Entity<OrbitApp>, &mut gpui::VisualTestContext) {
    use crate::theme::{Theme, ThemeId};

    cx.update(|cx| {
        cx.set_global(Theme::for_id(ThemeId::Orbit));
        cx.set_global(crate::theme::AppearancePrefs::default());
        crate::bind_keys(cx);
    });
    let (app, cx) = cx.add_window_view(|window, cx| {
        let mut app = OrbitApp::new(cx);
        for dependency in &mut app.deps {
            dependency.installed = true;
        }
        app.setup_open = false;
        // Not the arrangement another test saved.
        app.layout_restored = true;
        app.settings_open = false;
        app.suggestions.enabled = true;
        app.busy = false;
        app.input.read(cx).focus_handle(cx).focus(window, cx);
        offer(&mut app, SUGGESTION, cx);
        app
    });
    cx.simulate_resize(gpui::size(px(960.), px(640.)));
    cx.run_until_parked();
    (app, cx)
}

fn ghost(app: &Entity<OrbitApp>, cx: &mut gpui::VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let input = app.read(cx).input.read(cx);
        input.visible_suggestion().map(|text| text.to_string())
    })
}

fn draft(app: &Entity<OrbitApp>, cx: &mut gpui::VisualTestContext) -> String {
    cx.read(|cx| app.read(cx).input.read(cx).text())
}

#[gpui::test]
fn tab_writes_the_suggestion_into_the_composer_without_sending(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_app(cx);
    cx.read(|cx| {
        let input = app.read(cx).input.read(cx);
        assert_eq!(input.resolved_placeholder().as_ref(), SUGGESTION);
        assert!(input.text().is_empty(), "an offer is not a draft");
    });
    assert!(cx.debug_bounds(KEYCAP).is_some());

    cx.simulate_keystrokes("tab");
    assert_eq!(draft(&app, cx), SUGGESTION);
    assert_eq!(ghost(&app, cx), None);
    cx.update(|window, cx| {
        let app = app.read(cx);
        assert!(app.input.read(cx).focus_handle(cx).is_focused(window));
        assert!(!app.busy && !app.is_running(), "accepting never sends");
    });
    // One ordinary edit: undo takes it back out.
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(draft(&app, cx), "");
    // With nothing on offer, Tab is the focus-traversal key again.
    cx.simulate_keystrokes("tab");
    cx.update(|window, cx| {
        let input = app.read(cx).input.read(cx);
        assert!(!input.focus_handle(cx).is_focused(window));
    });
}

/// `→` takes the offer the way Tab does. In an empty field the caret has
/// nowhere to go, so the key is free; typing anything replaces the offer with
/// ordinary ghost-free text, and the arrow goes back to moving the caret.
#[gpui::test]
fn right_arrow_writes_the_suggestion_into_the_composer(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_app(cx);
    cx.simulate_keystrokes("right");
    assert_eq!(draft(&app, cx), SUGGESTION);
    assert_eq!(ghost(&app, cx), None);
    cx.update(|window, cx| {
        let app = app.read(cx);
        assert!(app.input.read(cx).focus_handle(cx).is_focused(window));
        assert!(!app.busy && !app.is_running(), "accepting never sends");
    });
    // Undo takes it back out; nothing is on offer again, so `→` is a caret move.
    cx.simulate_keystrokes("secondary-z");
    assert_eq!(draft(&app, cx), "");
    cx.simulate_keystrokes("right");
    assert_eq!(draft(&app, cx), "");
}

#[gpui::test]
fn clicking_the_keycap_accepts(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_app(cx);
    let cap = cx.debug_bounds(KEYCAP).expect("keycap laid out");
    cx.simulate_click(cap.center(), gpui::Modifiers::default());
    assert_eq!(draft(&app, cx), SUGGESTION);
}

#[gpui::test]
fn typing_hides_the_suggestion_and_escape_declines_it(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_app(cx);
    cx.simulate_input("x");
    assert_eq!(ghost(&app, cx), None);
    cx.run_until_parked();
    assert!(cx.debug_bounds(KEYCAP).is_none());
    cx.simulate_keystrokes("backspace");
    assert_eq!(ghost(&app, cx).as_deref(), Some(SUGGESTION));

    cx.simulate_keystrokes("escape");
    assert_eq!(ghost(&app, cx), None);
    app.update(cx, |app, cx| app.sync_composer_placeholder(cx));
    assert_eq!(ghost(&app, cx), None, "a declined offer stays away");
    assert_eq!(draft(&app, cx), "");
}

/// The modes are checked again on Tab, not only on the heartbeat.
#[gpui::test]
fn a_stale_suggestion_is_neither_shown_nor_accepted(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_app(cx);
    app.update(cx, |app, _| {
        app.workflow_mode = match app.workflow_mode {
            crate::workflow::WorkflowMode::Build => crate::workflow::WorkflowMode::Plan,
            _ => crate::workflow::WorkflowMode::Build,
        }
    });
    cx.simulate_keystrokes("tab");
    assert_eq!(draft(&app, cx), "");

    app.update(cx, |app, cx| {
        offer(app, SUGGESTION, cx);
        app.busy = true;
        app.sync_composer_placeholder(cx);
    });
    assert_eq!(ghost(&app, cx), None, "hidden during a run");
    app.update(cx, |app, cx| {
        app.busy = false;
        app.suggestions.enabled = false;
        app.sync_composer_placeholder(cx);
    });
    assert_eq!(ghost(&app, cx), None, "hidden when switched off");
}

/// A long suggestion wraps and grows the box instead of running out of it.
#[gpui::test]
fn a_long_suggestion_wraps_inside_the_composer(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_app(cx);
    let short = cx.debug_bounds("composer-input").expect("input laid out");
    app.update(cx, |app, cx| offer(app, &"refactor it ".repeat(15), cx));
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let long = cx.debug_bounds("composer-input").expect("input laid out");
    let cap = cx.debug_bounds(KEYCAP).expect("keycap laid out");
    assert!(long.size.height > short.size.height, "{short:?} {long:?}");
    assert_eq!(long.size.width, short.size.width);
    assert!(
        cap.left() >= long.right(),
        "the keycap never covers the text"
    );
}

/// The offer was for an empty composer; a review draft waiting there is
/// already the next message.
#[gpui::test]
fn a_review_draft_takes_the_suggestion_away(cx: &mut gpui::TestAppContext) {
    use super::review_comments_ui::{DraftKind, ReviewDraft};

    let (app, cx) = open_app(cx);
    assert!(ghost(&app, cx).is_some());
    app.update(cx, |app, cx| {
        let draft = ReviewDraft {
            id: "reply-r3f9aa1".into(),
            kind: DraftKind::Reply {
                thread: "r3f9aa1".into(),
            },
            body: "Still flickers.".into(),
        };
        assert!(app.save_review_draft(draft, cx));
        app.sync_composer_placeholder(cx);
    });
    cx.run_until_parked();
    assert_eq!(ghost(&app, cx), None);
}
