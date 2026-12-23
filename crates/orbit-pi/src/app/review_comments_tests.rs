//! Review drafts held in the composer: they ride the session's draft, refuse
//! past a limit instead of dropping text, and lead the prompt pi receives.

use super::annotation_tests::window_app;
use super::review_comments_ui::{DraftKind, ReviewDraft};
use super::*;
use crate::composer_send::SendMode;
use crate::review_comments::{Anchor, Side, MAX_BODY_CHARS, MAX_DRAFTS, MAX_LINES};

fn comment(id: &str, lines: std::ops::RangeInclusive<u32>, body: &str) -> ReviewDraft {
    ReviewDraft {
        id: id.to_string(),
        kind: DraftKind::Comment(Anchor {
            path: "src/move.rs".to_string(),
            side: Side::New,
            start: *lines.start(),
            end: *lines.end(),
            quote: lines.map(|line| format!("line {line}")).collect(),
        }),
        body: body.to_string(),
    }
}

fn reply(thread: &str, body: &str) -> ReviewDraft {
    ReviewDraft {
        id: format!("reply-{thread}"),
        kind: DraftKind::Reply {
            thread: thread.to_string(),
        },
        body: body.to_string(),
    }
}

/// `count` comments on lines 1, 2, …, with ids `r000000`, `r000001`, …
fn save_comments(app: &mut OrbitApp, count: usize, cx: &mut Context<OrbitApp>) {
    for ix in 0..count {
        let line = ix as u32 + 1;
        assert!(app.save_review_draft(comment(&format!("r{ix:06}"), line..=line, "note"), cx));
    }
}

fn ids(app: &OrbitApp) -> Vec<&str> {
    app.review_drafts
        .iter()
        .map(|draft| draft.id.as_str())
        .collect()
}

/// The composer on screen at a size the rows can be measured in.
fn show_composer(app: &Entity<OrbitApp>, cx: &mut gpui::VisualTestContext) {
    app.update(cx, |app, cx| {
        // Keep onboarding from replacing the composer on hosts missing pi.
        for dependency in &mut app.deps {
            dependency.installed = true;
        }
        app.setup_open = false;
        app.layout_restored = true;
        cx.notify();
    });
    cx.simulate_resize(gpui::size(px(1000.), px(800.)));
    cx.run_until_parked();
}

#[gpui::test]
fn drafts_follow_their_session(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let first = PathBuf::from("/tmp/orbit-review-a.jsonl");
    let second = PathBuf::from("/tmp/orbit-review-b.jsonl");
    app.update(cx, |app, cx| {
        app.current_session_path = Some(first.clone());
        app.composer_is_new_task = false;
        let draft = comment("r7k2mq4", 42..=42, "This races.");
        assert!(app.save_review_draft(draft.clone(), cx));
        app.save_composer_draft(cx);
        assert!(
            app.drafts.contains_key(&first),
            "a review draft alone is a draft worth keeping"
        );

        app.current_session_path = Some(second.clone());
        app.restore_composer_draft(Some(&second), cx);
        assert!(app.review_drafts.is_empty(), "another session starts clean");
        app.save_composer_draft(cx);

        app.current_session_path = Some(first.clone());
        app.restore_composer_draft(Some(&first), cx);
        assert_eq!(app.review_drafts, [draft]);
    });
}

/// A session with no draft of its own must not inherit what is on screen.
#[gpui::test]
fn a_session_without_a_draft_clears_the_composer(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    app.update(cx, |app, cx| {
        save_comments(app, 1, cx);
        app.restore_composer_draft(Some(Path::new("/tmp/orbit-review-c.jsonl")), cx);
        assert!(app.review_drafts.is_empty());
    });
}

#[gpui::test]
fn the_twenty_first_draft_is_refused_with_a_toast(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    app.update(cx, |app, cx| {
        save_comments(app, MAX_DRAFTS, cx);
        let toasts = app.toasts.len();
        assert!(!app.save_review_draft(comment("r7k2mq4", 1..=1, "one more"), cx));
        assert_eq!(app.review_drafts.len(), MAX_DRAFTS);
        assert_eq!(app.toasts.len(), toasts + 1, "the refusal is announced");

        // Editing one already held is not one more.
        assert!(app.save_review_draft(comment("r000003", 4..=4, "edited"), cx));
        assert_eq!(app.review_drafts.len(), MAX_DRAFTS);
        assert_eq!(app.review_drafts[3].body, "edited", "it keeps its place");
        assert_eq!(app.toasts.len(), toasts + 1);
    });
}

#[gpui::test]
fn a_body_over_the_limit_is_refused(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    app.update(cx, |app, cx| {
        // Characters, not bytes, and not the blank space around them.
        let longest = "é".repeat(MAX_BODY_CHARS);
        assert!(app.save_review_draft(comment("r7k2mq4", 1..=1, &format!("\n{longest} \n")), cx));
        assert_eq!(app.review_drafts[0].body, longest);

        let toasts = app.toasts.len();
        let over = format!("{longest}é");
        assert!(!app.save_review_draft(reply("r3f9aa1", &over), cx));
        assert_eq!(app.toasts.len(), toasts + 1);
        assert!(!app.save_review_draft(comment("r7k2mq4", 1..=1, &over), cx));
        assert_eq!(app.review_drafts.len(), 1);
        assert_eq!(app.review_drafts[0].body, longest, "a refused edit changes nothing");
    });
}

#[gpui::test]
fn a_comment_on_too_many_lines_is_refused(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    app.update(cx, |app, cx| {
        let most = MAX_LINES as u32;
        assert!(app.save_review_draft(comment("r7k2mq4", 1..=most, "all of it"), cx));
        let toasts = app.toasts.len();
        assert!(!app.save_review_draft(comment("r7k2mq5", 1..=most + 1, "too much"), cx));
        assert_eq!(app.review_drafts.len(), 1);
        assert_eq!(app.toasts.len(), toasts + 1);
    });
}

#[gpui::test]
fn an_empty_body_is_refused_quietly(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    app.update(cx, |app, cx| {
        let toasts = app.toasts.len();
        assert!(!app.save_review_draft(comment("r7k2mq4", 1..=1, " \n\t"), cx));
        assert!(app.review_drafts.is_empty());
        assert_eq!(app.toasts.len(), toasts);
    });
}

#[gpui::test]
fn drafts_alone_make_send_live(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    app.update(cx, |app, cx| {
        assert!(!app.send_has_payload(cx));
        assert!(app.save_review_draft(reply("r3f9aa1", "Still flickers."), cx));
        assert!(app.send_has_payload(cx));
    });
}

#[gpui::test]
fn a_failed_send_keeps_the_drafts(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    app.update(cx, |app, cx| {
        // `window_app` has no pi, so nothing can be written.
        save_comments(app, 2, cx);
        app.submit_as("typed".into(), SendMode::FollowUp, cx);
        assert_eq!(ids(app), ["r000000", "r000001"]);
    });
}

#[gpui::test]
fn removing_a_draft_leaves_the_others(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    app.update(cx, |app, cx| {
        save_comments(app, 3, cx);
        app.remove_review_draft("r000001", cx);
        assert_eq!(ids(app), ["r000000", "r000002"]);
        // One that is already gone is a no-op.
        app.remove_review_draft("r000001", cx);
        assert_eq!(app.review_drafts.len(), 2);
    });
}

/// A GitHub task would replace the composer's text, so it waits for any draft.
#[gpui::test]
fn a_github_task_does_not_start_over_a_review_draft(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            save_comments(app, 1, cx);
            let toasts = app.toasts.len();
            app.start_github_task(std::env::temp_dir(), "fix it".into(), window, cx);
            assert_eq!(app.toasts.len(), toasts + 1);
            assert!(app.input.read(cx).text().is_empty());
            assert_eq!(app.review_drafts.len(), 1);
        });
    });
}

/// A fork whose source has no name yet leaves the composer alone when it holds
/// a draft, and parks the draft with the source when it has one.
#[gpui::test]
fn a_rewind_never_mixes_the_drafts_into_the_new_branch(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let reply = serde_json::json!({"text": "old prompt", "cancelled": false});
    app.update(cx, |app, cx| {
        app.current_session_path = None;
        save_comments(app, 1, cx);
        app.on_fork_response(Some(&reply), &mut false, cx);
        assert!(app.input.read(cx).text().is_empty());
        assert_eq!(app.review_drafts.len(), 1);

        let source = PathBuf::from("/tmp/orbit-review-source.jsonl");
        app.current_session_path = Some(source.clone());
        app.composer_is_new_task = false;
        app.on_fork_response(Some(&reply), &mut false, cx);
        assert_eq!(app.input.read(cx).text(), "old prompt");
        assert!(app.review_drafts.is_empty());
        app.restore_composer_draft(Some(&source), cx);
        assert_eq!(app.review_drafts.len(), 1);
    });
}

/// Four rows show and the rest scroll, so the message box stays in place.
#[gpui::test]
fn rows_past_the_fourth_scroll_in_a_capped_area(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    show_composer(&app, cx);
    assert!(cx.debug_bounds("review-drafts-row").is_none());

    let height = |count: usize, cx: &mut gpui::VisualTestContext| {
        app.update(cx, |app, cx| {
            app.review_drafts.clear();
            save_comments(app, count, cx);
        });
        cx.run_until_parked();
        let area = cx.debug_bounds("review-drafts-row").expect("the rows");
        let last = cx.debug_bounds("review-draft-r000000").expect("a row");
        assert!(last.size.height > px(20.), "a row is not squeezed: {last:?}");
        area.size.height
    };
    let three = height(3, cx);
    let four = height(4, cx);
    assert!(four > three);
    assert_eq!(height(MAX_DRAFTS, cx), four);
}

#[gpui::test]
fn the_remove_button_takes_one_draft_out(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    show_composer(&app, cx);
    app.update(cx, |app, cx| save_comments(app, 2, cx));
    cx.run_until_parked();
    let button = cx
        .debug_bounds("review-draft-remove-r000000")
        .expect("the remove button");
    cx.simulate_click(button.center(), gpui::Modifiers::default());
    cx.update(|window, cx| {
        let app = app.read(cx);
        assert_eq!(ids(app), ["r000001"]);
        assert!(app.input.read(cx).focus_handle(cx).is_focused(window));
    });
}

/// What pi receives: the review blocks, then the quotes, the typed text and
/// the files.
#[cfg(unix)]
#[gpui::test]
fn sending_puts_comments_before_quotes_text_and_files(cx: &mut gpui::TestAppContext) {
    use super::annotation_tests::{quote, RecordingPi};

    let (app, cx) = window_app(cx);
    let fake = RecordingPi::start();
    app.update(cx, |app, cx| {
        app.adopt_client(fake.client());
        app.current_workspace = Some(fake.dir.path().to_path_buf());
        let races = "This races.\n\nIt needs the lock.";
        assert!(app.save_review_draft(comment("r7k2mq4", 42..=43, races), cx));
        assert!(app.save_review_draft(reply("r3f9aa1", " Still flickers. "), cx));
        app.add_annotation(
            quote("a passage"),
            crate::annotation::QuoteSource::Assistant,
            None,
            cx,
        );
        app.files.push(AttachedFile {
            path: fake.dir.path().join("notes.md"),
            name: "notes.md".into(),
            size: 12,
            remote: None,
        });
        app.submit_as("Fix these.".into(), SendMode::FollowUp, cx);
        assert!(app.review_drafts.is_empty(), "sending clears the drafts");
    });
    let message = fake.prompt_message();
    assert_eq!(
        message,
        "Review comments. Answer each in its thread with review_reply; call review_resolve when it is done.\n\
         \n\
         [review r7k2mq4 new 42-43] src/move.rs\n\
         > line 42\n\
         > line 43\n\
         \x20 This races.\n\
         \x20 \n\
         \x20 It needs the lock.\n\
         \n\
         [review-reply r3f9aa1]\n\
         \x20 Still flickers.\n\
         \n\
         > a passage\n\
         \n\
         Fix these.\n\
         \n\
         @notes.md"
    );
}

/// Drafts need no typed text to go out.
#[cfg(unix)]
#[gpui::test]
fn drafts_send_without_typed_text(cx: &mut gpui::TestAppContext) {
    use super::annotation_tests::RecordingPi;

    let (app, cx) = window_app(cx);
    let fake = RecordingPi::start();
    app.update(cx, |app, cx| {
        app.adopt_client(fake.client());
        app.current_workspace = Some(fake.dir.path().to_path_buf());
        assert!(app.save_review_draft(reply("r3f9aa1", "Still flickers."), cx));
        app.submit_as(String::new(), SendMode::FollowUp, cx);
        assert!(app.review_drafts.is_empty());
    });
    let message = fake.prompt_message();
    assert!(message.ends_with("\n\n[review-reply r3f9aa1]\n  Still flickers."));
}
