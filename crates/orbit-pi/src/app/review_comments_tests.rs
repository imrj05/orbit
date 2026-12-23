//! Review drafts held in the composer: they ride the session's draft, refuse
//! past a limit instead of dropping text, and lead the prompt pi receives.

use super::annotation_tests::window_app;
use super::review_comments_ui::{DraftKind, ReviewDraft};
use super::*;
use crate::composer_send::SendMode;
use crate::review_comments::{
    format, Anchor, Author, Block, Side, MAX_BODY_CHARS, MAX_DRAFTS, MAX_LINES,
};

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

/// The thread and body of every block a message leads with, and its text.
fn read(message: &str) -> (Vec<(String, String)>, &str) {
    let (blocks, rest) = format::split(message);
    let blocks = blocks
        .into_iter()
        .map(|block| match block {
            Block::Comment { thread, body, .. } | Block::Reply { thread, body } => (thread, body),
        })
        .collect();
    (blocks, rest)
}

/// A prompt as pi stored it: one comment, one reply and `typed`.
fn sent(typed: &str) -> String {
    let (comment, reply) = (comment("r7k2mq4", 1..=2, "Races."), reply("r3f9aa1", "Flickers."));
    let DraftKind::Comment(anchor) = comment.kind else {
        unreachable!()
    };
    let blocks = [
        Block::Comment {
            thread: comment.id,
            anchor,
            body: comment.body,
        },
        Block::Reply {
            thread: "r3f9aa1".into(),
            body: reply.body,
        },
    ];
    format::fold(typed, &blocks)
}

/// Resuming an SSH session, by either route, passes through the New Task page.
/// Neither draft may end up in the other's place.
#[gpui::test]
fn resuming_an_ssh_session_keeps_both_drafts_apart(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let path = PathBuf::from("/sessions/current.jsonl");
    let host = crate::remote_hosts::RemoteHost {
        name: "vps".into(),
        ssh: "vps.example".into(),
        user: None,
        port: None,
        dir: "/srv/app".into(),
        enabled: true,
        local_dir: None,
    };
    for reattach in [true, false] {
        app.update(cx, |app, cx| {
            app.client = None;
            app.remote_hosts = vec![host.clone()];
            // One draft parked for the SSH session, another on the New Task page.
            app.drafts.clear();
            app.current_session_path = Some(path.clone());
            app.composer_is_new_task = false;
            app.load_composer_draft(None, cx);
            assert!(app.save_review_draft(reply("r3f9aa1", "for the session"), cx));
            app.swap_to_new_task_draft(cx);
            app.current_session_path = None;
            app.load_composer_draft(None, cx);
            assert!(app.save_review_draft(comment("r7k2mq4", 1..=1, "for the task"), cx));
            app.input
                .update(cx, |input, cx| input.set_text("task text", cx));

            if reattach {
                let run = remote_ui::SupervisedRun {
                    run_id: "run-42".into(),
                    account: host.account_key(),
                    workspace: host.dir.clone().into(),
                    trust: false,
                    path: Some(path.clone()),
                    session_id: Some("current".into()),
                };
                app.start_task_at(TaskPlace::Reattach(host.clone(), run), cx);
            } else {
                app.switch_to_remote_session("vps".into(), path.display().to_string(), cx);
            }
            assert_eq!(app.current_session_path.as_ref(), Some(&path));
            assert_eq!(ids(app), ["reply-r3f9aa1"], "reattach: {reattach}");
            assert!(app.input.read(cx).text().is_empty());

            app.swap_to_new_task_draft(cx);
            assert_eq!(ids(app), ["r7k2mq4"], "reattach: {reattach}");
            assert_eq!(app.input.read(cx).text(), "task text");
            assert_eq!(app.drafts[&path].review_drafts.len(), 1);
        });
    }
}

/// A run whose session has no name yet starts with an empty composer, and
/// leaving it does not wipe the page's draft.
#[gpui::test]
fn an_unnamed_session_leaves_the_new_task_draft_alone(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    app.update(cx, |app, cx| {
        app.current_session_path = None;
        app.composer_is_new_task = true;
        save_comments(app, 1, cx);
        app.swap_to_session_draft(None, cx);
        assert!(app.review_drafts.is_empty());
        app.swap_to_new_task_draft(cx);
        assert_eq!(app.review_drafts.len(), 1);
    });
}

/// A rewound prompt comes back as drafts and text, so whatever is added next
/// still leaves every comment readable in the message.
#[cfg(unix)]
#[gpui::test]
fn a_rewound_review_can_be_added_to_and_sent_again(cx: &mut gpui::TestAppContext) {
    use super::annotation_tests::{quote, RecordingPi};

    let (app, cx) = window_app(cx);
    let old = [("r7k2mq4", "Races."), ("r3f9aa1", "Flickers.")];
    for add_quote in [false, true] {
        let fake = RecordingPi::start();
        app.update(cx, |app, cx| {
            app.busy = false;
            app.adopt_client(fake.client());
            app.current_workspace = Some(fake.dir.path().to_path_buf());
            app.current_session_path = Some(fake.dir.path().join("source.jsonl"));
            app.composer_is_new_task = false;
            let data = serde_json::json!({"text": sent("Fix these."), "cancelled": false});
            app.on_fork_response(Some(&data), &mut false, cx);
            assert_eq!(app.input.read(cx).text(), "Fix these.");
            assert_eq!(ids(app), ["r7k2mq4", "reply-r3f9aa1"]);

            if add_quote {
                let source = crate::annotation::QuoteSource::Assistant;
                app.add_annotation(quote("a passage"), source, None, cx);
            } else {
                assert!(app.save_review_draft(comment("r000001", 9..=9, "New."), cx));
            }
            let text = app.input.read(cx).text();
            app.submit_as(text, SendMode::FollowUp, cx);
        });
        let message = fake.prompt_message();
        let (blocks, rest) = read(&message);
        let blocks: Vec<_> = blocks.iter().map(|(t, b)| (t.as_str(), b.as_str())).collect();
        if add_quote {
            assert_eq!(blocks, old);
            assert_eq!(rest, "> a passage\n\nFix these.");
        } else {
            assert_eq!(blocks, [old[0], old[1], ("r000001", "New.")]);
            assert_eq!(rest, "Fix these.");
        }
    }
}

/// ↑ recalls a prompt as raw text; its blocks still lead the message.
#[cfg(unix)]
#[gpui::test]
fn a_recalled_review_joins_the_drafts_when_it_is_sent(cx: &mut gpui::TestAppContext) {
    use super::annotation_tests::RecordingPi;

    let (app, cx) = window_app(cx);
    let fake = RecordingPi::start();
    app.update(cx, |app, cx| {
        app.adopt_client(fake.client());
        app.current_workspace = Some(fake.dir.path().to_path_buf());
        assert!(app.save_review_draft(comment("r000001", 9..=9, "New."), cx));
        app.submit_as(sent("Fix these."), SendMode::FollowUp, cx);
    });
    let message = fake.prompt_message();
    let (blocks, rest) = read(&message);
    let bodies: Vec<_> = blocks.iter().map(|(_, body)| body.as_str()).collect();
    assert_eq!(bodies, ["Races.", "Flickers.", "New."]);
    assert_ne!(blocks[0].0, "r7k2mq4", "a comment sent again is a new thread");
    assert_eq!(blocks[1].0, "r3f9aa1", "a reply stays in its thread");
    assert_eq!(blocks[2].0, "r000001");
    assert_eq!(rest, "Fix these.");
}

/// A dropped queue comes back whole: every message's comments as drafts, two
/// replies in one thread as one, and the texts joined.
#[gpui::test]
fn a_dropped_queue_gives_its_comments_back(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let queued = |body: &str, typed: &str| {
        let reply = Block::Reply {
            thread: "r3f9aa1".into(),
            body: body.into(),
        };
        format::fold(typed, &[reply])
    };
    app.update(cx, |app, cx| {
        save_comments(app, 1, cx);
        app.restore_queue_on_clear = true;
        app.queue.follow_up = vec![queued("Two.", ""), queued("Three.", "typed")];
        let rows = app.queued_transcript_rows(cx).expect("queued rows");
        assert_eq!(rows.previews, ["Two.", "typed"], "never the intro");
        let data = serde_json::json!({
            "steering": [queued("One.", "first")],
            "followUp": ["plain", queued("Two.", "")],
        });
        app.on_response("clear_queue", true, Some(&data), None, "c", &mut false, cx);
        assert_eq!(ids(app), ["reply-r3f9aa1", "r000000"]);
        assert_eq!(app.review_drafts[0].body, "One.\n\nTwo.");
        assert_eq!(app.input.read(cx).text(), "first\n\nplain");
    });
}

/// A follow-up pi refuses gives its comments back once, even when something
/// else has been typed and drafted since.
#[cfg(unix)]
#[gpui::test]
fn a_refused_follow_up_gives_its_comments_back(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = ReviewPi::start();
    pi.write("refuse", "no");
    let answered = user_entry("u1", None, &commented("r3f9aa1", "Here."));
    pi.store("entries", &[answered], Some("u1"));
    pi.open(&app, cx);
    app.update(cx, |app, cx| {
        app.busy = true;
        app.execution.start();
        assert!(app.save_review_draft(comment("r7k2mq4", 1..=2, "Races."), cx));
        assert!(app.save_review_draft(reply("r3f9aa1", "Flickers."), cx));
        app.submit_as("Fix these.".into(), SendMode::FollowUp, cx);
        let shown = [("r3f9aa1", vec!["Here."], false)];
        assert_eq!(review_threads(app), shown, "it shows in the queue");
        assert_eq!(app.queue.follow_up.len(), 1);
        app.input
            .update(cx, |input, cx| input.set_text("typed since", cx));
        assert!(app.save_review_draft(reply("r3f9aa1", "More."), cx));
    });
    pump(&app, cx, |app| app.error.is_some());
    app.update(cx, |app, cx| {
        assert_eq!(ids(app), ["r7k2mq4", "reply-r3f9aa1"]);
        assert_eq!(app.review_drafts[1].body, "Flickers.\n\nMore.");
        assert_eq!(app.input.read(cx).text(), "typed since");
        assert!(app.queue.follow_up.is_empty());
    });
}

/// The resend of a regenerate is its own message: whatever is held meanwhile
/// stays in the composer.
#[cfg(unix)]
#[gpui::test]
fn a_regenerate_sends_only_its_own_text(cx: &mut gpui::TestAppContext) {
    use super::annotation_tests::RecordingPi;

    let (app, cx) = window_app(cx);
    let fake = RecordingPi::start();
    let prompt = sent("Fix these.");
    app.update(cx, |app, cx| {
        app.adopt_client(fake.client());
        app.current_workspace = Some(fake.dir.path().to_path_buf());
        app.pending_regenerate = Some(PendingRegenerate {
            state_id: "wanted".into(),
            text: prompt.clone(),
            images: Vec::new(),
        });
        save_comments(app, 1, cx);
        app.input
            .update(cx, |input, cx| input.set_text("next message", cx));
        let state = serde_json::json!({});
        app.on_response("get_state", true, Some(&state), None, "wanted", &mut false, cx);
        assert_eq!(ids(app), ["r000000"]);
        assert_eq!(app.input.read(cx).text(), "next message");
    });
    let message = fake.prompt_message();
    let (blocks, rest) = read(&message);
    let bodies: Vec<_> = blocks.iter().map(|(_, body)| body.as_str()).collect();
    assert_eq!(bodies, ["Races.", "Flickers."]);
    assert_eq!(rest, "Fix these.");
}

/// A new draft, and a row whose button takes the keyboard, scroll into view.
#[gpui::test]
fn the_row_in_use_scrolls_into_view(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    show_composer(&app, cx);
    let shows = |row: &'static str, cx: &mut gpui::VisualTestContext| {
        let area = cx.debug_bounds("review-drafts-row").expect("the rows");
        let row = cx.debug_bounds(row).expect("a row");
        row.top() >= area.top() - px(1.) && row.bottom() <= area.bottom() + px(1.)
    };
    app.update(cx, |app, cx| save_comments(app, 8, cx));
    cx.run_until_parked();
    assert!(shows("review-draft-r000007", cx), "the newest is in view");
    assert!(!shows("review-draft-r000000", cx));

    // From the message box, Shift+Tab walks back up through both controls of
    // each row, to the first row's button.
    cx.update(|window, cx| {
        window.activate_window();
        app.read(cx).input.read(cx).focus_handle(cx).focus(window, cx);
    });
    cx.run_until_parked();
    for _ in 0..15 {
        cx.update(|window, cx| window.focus_prev(cx));
        cx.run_until_parked();
    }
    assert!(shows("review-draft-r000000", cx), "the focused row is in view");
    cx.simulate_keystrokes("enter");
    // A press is the key coming back up; `simulate_keystrokes` only sends it down.
    cx.simulate_event(gpui::KeyUpEvent {
        keystroke: gpui::Keystroke::parse("enter").unwrap(),
    });
    let left = app.read_with(cx, |app, _| ids(app).len());
    assert_eq!(left, 7, "Enter presses the button");
    cx.update(|window, cx| {
        let input = app.read(cx).input.read(cx);
        assert!(input.focus_handle(cx).is_focused(window));
    });
}

/// The numbers of removed lines are the old file's.
#[gpui::test]
fn a_row_on_removed_lines_says_so(cx: &mut gpui::TestAppContext) {
    let ReviewDraft {
        kind: DraftKind::Comment(mut anchor),
        ..
    } = comment("r7k2mq4", 10..=14, "note")
    else {
        unreachable!()
    };
    cx.update(|_| {
        assert_eq!(super::review_comments_ui::lines_suffix(&anchor), ":10–14");
        anchor.side = Side::Old;
        assert_eq!(super::review_comments_ui::lines_suffix(&anchor), ":10–14 (old version)");
    });
}

/// A pi that answers from files beside it, in 1.11's shapes. `entries` is the
/// whole session and `after-<id>` what follows an entry; any other cursor is a
/// dead one. A `hold` file stops the reads, `broken` fails them, `refuse` makes it refuse messages
/// with that error, and `events` is printed after a message is answered.
#[cfg(unix)]
struct ReviewPi {
    dir: tempfile::TempDir,
}

#[cfg(unix)]
impl ReviewPi {
    fn start() -> Self {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("fake-pi dir");
        let script = r#"#!/bin/sh
cd "$(dirname "$0")"
ok() { printf '{"type":"response","id":"%s","command":"%s","success":true,"data":%s}\n' "$id" "$1" "$2"; }
no() { printf '{"type":"response","id":"%s","command":"%s","success":false,"error":"%s"}\n' "$id" "$1" "$2"; }
message() {
  if [ -f refuse ]; then no "$1" "$(cat refuse)"; return; fi
  ok "$1" "{\"disposition\":\"$2\"}"
  if [ -f events ]; then cat events; fi
}
while IFS= read -r line; do
  printf '%s\n' "$line" >> log
  id=$(printf '%s' "$line" | sed -n 's/.*"id":"\([^"]*\)".*/\1/p')
  case "$line" in
    *'"type":"get_state"'*) ok get_state "$(cat state)" ;;
    *'"type":"get_commands"'*) ok get_commands '{"commands":[{"name":"orbit-review-state"}]}' ;;
    *'"type":"get_entries"'*)
      since=$(printf '%s' "$line" | sed -n 's/.*"since":"\([^"]*\)".*/\1/p')
      if [ -f hold ]; then :
      elif [ -f broken ]; then no get_entries "Cannot read the session"
      elif [ -z "$since" ]; then ok get_entries "$(cat entries)"
      elif [ -f "after-$since" ]; then ok get_entries "$(cat "after-$since")"
      else no get_entries "Entry not found: $since"; fi ;;
    *'"type":"switch_session"'*) ok switch_session '{"cancelled":false}' ;;
    *'/orbit-review-state '*) message prompt handled ;;
    *'"type":"prompt"'*) message prompt started ;;
    *'"type":"steer"'*) message steer queued ;;
    *'"type":"follow_up"'*) message follow_up queued ;;
  esac
done
"#;
        let bin = dir.path().join("fake-pi");
        std::fs::write(&bin, script).expect("write fake pi");
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let pi = Self { dir };
        let id = pi.dir.path().file_name().unwrap().to_string_lossy();
        pi.write("state", &serde_json::json!({ "sessionId": id }).to_string());
        pi.store("entries", &[], None);
        pi
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.dir.path().join(name), text).expect("write a reply");
    }

    fn remove(&self, name: &str) {
        std::fs::remove_file(self.dir.path().join(name)).expect("remove a reply");
    }

    fn store(&self, name: &str, entries: &[Value], leaf: Option<&str>) {
        let data = serde_json::json!({ "entries": entries, "leafId": leaf });
        self.write(name, &data.to_string());
    }

    /// The commands of one type it has received.
    fn received(&self, kind: &str) -> Vec<Value> {
        std::fs::read_to_string(self.dir.path().join("log"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|command| command["type"] == kind)
            .collect()
    }

    fn session(&self) -> PathBuf {
        self.dir.path().join("session.jsonl")
    }

    /// Its session as the sidebar lists it.
    fn listed(&self) -> SessionInfo {
        SessionInfo {
            path: self.session(),
            id: "listed".into(),
            cwd: self.dir.path().to_path_buf(),
            title: "Listed".into(),
            first_message: String::new(),
            modified: std::time::SystemTime::UNIX_EPOCH,
        }
    }

    /// Open its session, up to pi having named it and the first read.
    fn open(&self, app: &Entity<OrbitApp>, cx: &mut gpui::VisualTestContext) {
        self.adopt(app, cx);
        pump(app, cx, |app| {
            app.session_id.is_some() && app.review_sync_is_idle()
        });
    }

    fn client(&self) -> PiClient {
        let bin = self.dir.path().join("fake-pi");
        for _ in 0..50 {
            match PiClient::spawn_with_bin(bin.to_str().unwrap(), self.dir.path(), None) {
                Ok(client) => return client,
                // Another test's child, just forked, can still hold the script
                // open for writing ("Text file busy").
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        panic!("the fake pi does not start");
    }

    fn adopt(&self, app: &Entity<OrbitApp>, cx: &mut gpui::VisualTestContext) {
        app.update(cx, |app, cx| {
            app.adopt_client(self.client());
            app.session_id = None;
            app.current_workspace = Some(self.dir.path().to_path_buf());
            app.mcp_stamp = app.mcp.fingerprint_for(Some(self.dir.path()));
            app.current_session_path = Some(self.session());
            app.composer_is_new_task = false;
            state_command(app, cx);
            app.send(CommandBody::GetState, "get_state");
        });
    }
}

/// pi lists the extension's command.
#[cfg(unix)]
fn state_command(app: &mut OrbitApp, cx: &mut Context<OrbitApp>) {
    let data = serde_json::json!({"commands": [
        {"name": "orbit-review-state", "source": "extension"},
        {"name": "generate-title", "source": "extension"},
    ]});
    app.on_response("get_commands", true, Some(&data), None, "c", &mut false, cx);
}

#[cfg(unix)]
fn pump(
    app: &Entity<OrbitApp>,
    cx: &mut gpui::VisualTestContext,
    done: impl FnMut(&OrbitApp) -> bool,
) {
    // Keep the quota poll out of the log these tests read.
    pump_with(app, cx, |app| app.quota_entries_next_poll = in_minutes(10), done);
}

#[cfg(unix)]
fn in_minutes(minutes: u64) -> Instant {
    Instant::now() + Duration::from_secs(minutes * 60)
}

/// [`pump`] with the quota poll on its own clock.
#[cfg(unix)]
fn pump_with_quota(
    app: &Entity<OrbitApp>,
    cx: &mut gpui::VisualTestContext,
    done: impl FnMut(&OrbitApp) -> bool,
) {
    pump_with(app, cx, |_| (), done);
}

#[cfg(unix)]
fn pump_with(
    app: &Entity<OrbitApp>,
    cx: &mut gpui::VisualTestContext,
    mut before: impl FnMut(&mut OrbitApp),
    mut done: impl FnMut(&OrbitApp) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !app.update(cx, |app, cx| {
        before(app);
        app.tick(cx);
        done(app)
    }) {
        assert!(Instant::now() < deadline, "the app never reached the state");
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
}

fn user_entry(id: &str, parent: Option<&str>, text: &str) -> Value {
    serde_json::json!({
        "type": "message", "id": id, "parentId": parent,
        "message": {"role": "user", "content": [{"type": "text", "text": text}]}
    })
}

fn state_entry(id: &str, parent: &str, resolved: bool) -> Value {
    serde_json::json!({
        "type": "custom", "id": id, "parentId": parent, "customType": "orbit:review",
        "data": {"v": 1, "thread": "r7k2mq4", "resolved": resolved}
    })
}

/// A message with one comment, on thread `id`.
fn commented(id: &str, body: &str) -> String {
    let ReviewDraft { id, kind, body } = comment(id, 1..=1, body);
    let DraftKind::Comment(anchor) = kind else {
        unreachable!()
    };
    let thread = Block::Comment {
        thread: id,
        anchor,
        body,
    };
    format::fold("", &[thread])
}

/// Every thread as its id, its comments and whether it is resolved.
fn review_threads(app: &OrbitApp) -> Vec<(&str, Vec<&str>, bool)> {
    let threads = app.review_log.threads().iter();
    threads
        .map(|thread| {
            let bodies = thread.comments.iter().map(|c| c.body.as_str()).collect();
            (thread.id.as_str(), bodies, thread.resolved)
        })
        .collect()
}

/// Send one comment, on thread `id`, as the composer does.
#[cfg(unix)]
fn send_comment(
    app: &mut OrbitApp,
    id: &str,
    body: &str,
    mode: SendMode,
    cx: &mut Context<OrbitApp>,
) {
    assert!(app.save_review_draft(comment(id, 1..=1, body), cx));
    app.submit_as(String::new(), mode, cx);
}

/// A session with one stored thread, opened in the app.
#[cfg(unix)]
fn open_thread(app: &Entity<OrbitApp>, cx: &mut gpui::VisualTestContext) -> ReviewPi {
    let pi = ReviewPi::start();
    let first = user_entry("u1", None, &commented("r7k2mq4", "Races."));
    pi.store("entries", &[first], Some("u1"));
    pi.store("after-u1", &[], Some("u1"));
    pi.open(app, cx);
    pi
}

#[cfg(unix)]
#[gpui::test]
fn opening_a_session_reads_its_threads(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    app.update(cx, |app, _| {
        assert_eq!(review_threads(app), [("r7k2mq4", vec!["Races."], false)]);
        assert_eq!(app.review_log.cursor(), Some("u1"));
    });
    // What the agent does next is read on from there.
    let answer = serde_json::json!({
        "type": "message", "id": "t1", "parentId": "u1", "message": {
            "role": "toolResult", "toolCallId": "call-1", "toolName": "review_reply",
            "isError": false, "content": [],
            "details": {"v": 1, "review": "reply", "thread": "r7k2mq4", "body": "Fixed."}
        }
    });
    pi.store("after-u1", std::slice::from_ref(&answer), Some("t1"));
    app.update(cx, |app, _| app.on_review_message_end(&answer));
    pump(&app, cx, |app| app.review_log.cursor() == Some("t1"));
    app.update(cx, |app, _| {
        assert_eq!(review_threads(app)[0].1, ["Races.", "Fixed."]);
    });
}

/// Everything after which the session can hold new entries or stand on another
/// branch is followed by a read.
#[cfg(unix)]
#[gpui::test]
fn what_changes_the_entries_is_followed_by_a_read(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    let end = |message: Value| serde_json::json!({"type": "message_end", "message": message});
    let tool = |name: &str| end(serde_json::json!({"role": "toolResult", "toolName": name}));
    let events = [
        (end(serde_json::json!({"role": "user", "content": "go"})), 1),
        (tool("review_reply"), 1),
        (tool("read"), 0),
        (end(serde_json::json!({"role": "assistant", "content": []})), 0),
        (serde_json::json!({"type": "compaction_end", "result": {}}), 1),
        (serde_json::json!({"type": "agent_settled", "aborted": false}), 1),
    ];
    // The quota poll, which a settle asks for too, is kept without a cursor.
    let read = || {
        let all = pi.received("get_entries");
        all.iter().filter(|read| read["since"] == "u1").count()
    };
    for (event, reads) in events {
        let before = read();
        // The name after it says when the event itself was handled.
        let done = serde_json::json!({"type": "session_info_changed", "name": event.to_string()});
        pi.write("events", &format!("{event}\n{done}\n"));
        app.update(cx, |app, cx| {
            app.busy = false;
            app.quota_entries_cursor = None;
            app.submit_as("go".into(), SendMode::FollowUp, cx);
        });
        let name = event.to_string();
        pump(&app, cx, |app| {
            app.session_name.as_ref() == Some(&name) && app.review_sync_is_idle()
        });
        assert_eq!(read() - before, reads, "{event}");
    }

    pi.remove("events");
    app.update(cx, |app, cx| {
        for recovery in [false, true] {
            let id = "moved".to_string();
            if recovery {
                app.branch_recovery = Some(id);
            } else {
                app.tree_move = Some(session_tree_ui::TreeMove::to(id));
            }
            app.on_response("prompt", true, None, None, "moved", &mut false, cx);
            assert!(app.review_read_id().is_some(), "recovery: {recovery}");
            app.reset_review_log();
        }
    });
}

/// Asked for again while one runs, a read is followed by one more, not many.
#[cfg(unix)]
#[gpui::test]
fn reads_asked_for_together_are_one_more_read(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    let before = pi.received("get_entries").len();
    app.update(cx, |app, _| {
        for _ in 0..5 {
            app.sync_review_log();
        }
    });
    pump(&app, cx, |app| app.review_sync_is_idle());
    let reads = pi.received("get_entries");
    assert_eq!(reads.len(), before + 2);
    assert!(reads[before..].iter().all(|read| read["since"] == "u1"));
}

#[cfg(unix)]
#[gpui::test]
fn switching_sessions_never_shows_the_other_ones_threads(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let first = open_thread(&app, cx);
    // A read is under way when the session is left.
    first.write("hold", "");
    app.update(cx, |app, _| {
        app.sync_review_log();
        app.park_active_session();
        assert!(review_threads(app).is_empty());
        app.busy = false;
    });

    let second = ReviewPi::start();
    let other = user_entry("x1", None, &commented("r3f9aa1", "Other."));
    second.store("entries", &[other], Some("x1"));
    second.open(&app, cx);
    first.remove("hold");
    app.update(cx, |app, cx| {
        let other = [("r3f9aa1", vec!["Other."], false)];
        assert_eq!(review_threads(app), other);
        // The parked process answers and works on; none of it is this log's.
        let parked = app.lives.get_mut(&first.session()).expect("parked");
        let read = CommandBody::GetEntries { since: None };
        parked.client.send(read).expect("write");
        std::thread::sleep(Duration::from_millis(200));
        app.tick(cx);
        assert_eq!(review_threads(app), other);
    });

    // Reopened, the first reads its entries again.
    app.update(cx, |app, cx| {
        app.switch_to_session(first.listed(), true, cx);
        assert!(review_threads(app).is_empty());
        assert!(app.can_set_review_state(), "the process is not asked again");
    });
    pump(&app, cx, |app| !app.review_log.threads().is_empty());
    app.update(cx, |app, _| {
        assert_eq!(review_threads(app), [("r7k2mq4", vec!["Races."], false)]);
    });
}

/// The same process on another session: a read from before is nobody's, not
/// even the quota poll's.
#[cfg(unix)]
#[gpui::test]
fn a_late_reply_from_the_last_session_is_ignored(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    pi.write("hold", "");
    app.update(cx, |app, cx| {
        app.sync_review_log();
        let late = app.review_read_id().expect("a read").to_string();
        let state = serde_json::json!({"sessionId": "another"});
        app.on_response("get_state", true, Some(&state), None, "s", &mut false, cx);
        assert!(review_threads(app).is_empty());
        let old = [user_entry("u1", None, &commented("r7k2mq4", "Races."))];
        let data = serde_json::json!({"entries": old, "leafId": "u1"});
        app.on_response("get_entries", true, Some(&data), None, &late, &mut false, cx);
        assert!(review_threads(app).is_empty());
        assert_eq!(app.quota_entries_cursor, None);
        assert!(app.review_read_id().is_some(), "the new session is being read");
    });
}

#[cfg(unix)]
#[gpui::test]
fn a_dead_cursor_reads_from_the_start(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    pi.remove("after-u1");
    let new = user_entry("n1", None, &commented("r3f9aa1", "New."));
    pi.store("entries", &[new], Some("n1"));
    app.update(cx, |app, _| app.sync_review_log());
    pump(&app, cx, |app| app.review_log.cursor() == Some("n1"));
    app.update(cx, |app, _| {
        assert_eq!(review_threads(app), [("r3f9aa1", vec!["New."], false)]);
        assert!(app.error.is_none(), "nothing for a person to act on");
    });
}

#[cfg(unix)]
#[gpui::test]
fn a_tool_result_shows_before_its_entry(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    let end = |call: &str, tool: &str, failed: bool, body: &str| {
        serde_json::json!({
            "type": "tool_execution_end", "toolCallId": call, "toolName": tool,
            "isError": failed, "result": {"content": [], "details": {
                "v": 1, "review": "reply", "thread": "r7k2mq4", "body": body
            }}
        })
    };
    let events = [
        end("call-1", "review_reply", false, "Fixed."),
        end("call-2", "review_reply", true, "failed"),
        end("call-3", "other_tool", false, "not ours"),
    ];
    let events: String = events.iter().map(|event| format!("{event}\n")).collect();
    pi.write("events", &events);
    app.update(cx, |app, cx| app.submit_as("go".into(), SendMode::FollowUp, cx));
    pump(&app, cx, |app| review_threads(app)[0].1.len() > 1);
    app.update(cx, |app, _| {
        assert_eq!(review_threads(app)[0].1, ["Races.", "Fixed."]);
        assert_eq!(app.review_log.cursor(), Some("u1"), "no entry was read");
    });
}

#[cfg(unix)]
#[gpui::test]
fn resolve_sends_the_command_and_adds_no_message(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    pi.store("after-u1", &[state_entry("c1", "u1", true)], Some("c1"));
    pi.store("after-c1", &[], Some("c1"));
    app.update(cx, |app, cx| {
        // A run goes on; the command must not touch it.
        app.busy = true;
        app.execution.start();
        let messages = app.transcript.message_count();
        app.set_review_resolved("r7k2mq4", true, cx);
        assert!(review_threads(app)[0].2, "it shows at once");
        assert_eq!(app.transcript.message_count(), messages);
        app.set_review_resolved("r7k2mq4", true, cx);
    });
    pump(&app, cx, |app| app.review_log.cursor() == Some("c1"));
    app.update(cx, |app, _| {
        assert!(review_threads(app)[0].2);
        assert!(app.is_running());
    });
    let prompts = pi.received("prompt");
    assert_eq!(prompts.len(), 1, "a state it already has is not asked for");
    let message = prompts[0]["message"].as_str().unwrap();
    let state = message.strip_prefix("/orbit-review-state ").expect(message);
    let state: Value = serde_json::from_str(state).unwrap();
    assert_eq!(state, serde_json::json!({"thread": "r7k2mq4", "resolved": true}));
}

#[cfg(unix)]
#[gpui::test]
fn a_refused_resolve_is_undone(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    pi.write("refuse", "no");
    app.update(cx, |app, cx| {
        app.busy = true;
        app.execution.start();
        app.set_review_resolved("r7k2mq4", true, cx);
        assert!(review_threads(app)[0].2);
    });
    pump(&app, cx, |app| app.error.is_some());
    app.update(cx, |app, _| {
        assert!(!review_threads(app)[0].2);
        assert!(app.is_running(), "the run it was sent during goes on");
    });
}

/// The extension stores nothing for a thread it does not know.
#[cfg(unix)]
#[gpui::test]
fn a_resolve_that_stored_nothing_is_undone(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let _pi = open_thread(&app, cx);
    app.update(cx, |app, cx| {
        app.set_review_resolved("r7k2mq4", true, cx);
        assert!(review_threads(app)[0].2);
    });
    pump(&app, cx, |app| !review_threads(app)[0].2);
}

#[cfg(unix)]
#[gpui::test]
fn resolve_is_off_without_the_command_or_without_pi(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    app.update(cx, |app, cx| {
        assert!(app.can_set_review_state());
        let none = serde_json::json!({"commands": []});
        app.on_response("get_commands", true, Some(&none), None, "c", &mut false, cx);
        assert!(!app.can_set_review_state());
        app.set_review_resolved("r7k2mq4", true, cx);
        assert!(!review_threads(app)[0].2);

        state_command(app, cx);
        assert!(app.can_set_review_state());
        app.runtime.alive = false;
        assert!(!app.can_set_review_state());
        app.runtime.alive = true;
        app.client = None;
        assert!(!app.can_set_review_state());
        app.set_review_resolved("r7k2mq4", true, cx);
        assert!(!review_threads(app)[0].2);
    });
    assert!(pi.received("prompt").is_empty());
}

/// A thread pi has not stored cannot be resolved: the state would come first.
#[cfg(unix)]
#[gpui::test]
fn resolve_waits_for_the_first_comment_to_be_stored(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    let message = commented("r3f9aa1", "New.");
    app.update(cx, |app, cx| {
        send_comment(app, "r3f9aa1", "New.", SendMode::FollowUp, cx);
        assert_eq!(review_threads(app).len(), 2, "it shows at the send");
        let toasts = app.toasts.len();
        app.set_review_resolved("r3f9aa1", true, cx);
        app.set_review_resolved("r000000", true, cx);
        assert!(!review_threads(app)[1].2);
        assert_eq!(app.toasts.len(), toasts, "refused quietly");
    });
    let stored = user_entry("u2", Some("u1"), &message);
    pi.store("after-u1", std::slice::from_ref(&stored), Some("u2"));
    app.update(cx, |app, cx| {
        app.on_review_message_end(&stored);
        assert_eq!(review_threads(app).len(), 2);
        cx.notify();
    });
    pump(&app, cx, |app| app.review_log.cursor() == Some("u2"));
    app.update(cx, |app, cx| {
        assert_eq!(review_threads(app).len(), 2, "once, not twice");
        app.set_review_resolved("r3f9aa1", true, cx);
        assert!(review_threads(app)[1].2);
    });
}

/// A Reopen stored before the agent's older resolve would lose to it.
#[cfg(unix)]
#[gpui::test]
fn reopen_waits_for_the_agents_resolve_to_be_stored(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    let details = serde_json::json!({
        "v": 1, "review": "state", "thread": "r7k2mq4", "resolved": true
    });
    let held = |app: &mut OrbitApp, cx: &mut Context<OrbitApp>| {
        app.push_review_threads(cx);
        app.sidepane.read(cx).review_threads().unstored.contains("r7k2mq4")
    };
    app.update(cx, |app, cx| {
        app.on_review_tool_end(&serde_json::json!({
            "toolCallId": "call-1", "toolName": "review_resolve", "isError": false,
            "result": {"details": details}
        }));
        assert!(review_threads(app)[0].2, "it shows at once");
        app.set_review_resolved("r7k2mq4", false, cx);
        assert!(review_threads(app)[0].2, "not yet");
        assert!(held(app, cx), "the pane says why");
    });
    let stored = serde_json::json!({
        "type": "message", "id": "t1", "parentId": "u1", "message": {
            "role": "toolResult", "toolCallId": "call-1", "toolName": "review_resolve",
            "isError": false, "content": [], "details": details
        }
    });
    pi.store("after-u1", std::slice::from_ref(&stored), Some("t1"));
    app.update(cx, |app, _| app.on_review_message_end(&stored));
    pump(&app, cx, |app| app.review_log.cursor() == Some("t1"));
    app.update(cx, |app, cx| {
        assert!(!held(app, cx));
        app.set_review_resolved("r7k2mq4", false, cx);
        assert!(!review_threads(app)[0].2);
        assert!(!held(app, cx), "their own Reopen does not hold them up");
    });
    pump(&app, cx, |_| !pi.received("prompt").is_empty());
    assert_eq!(pi.received("prompt").len(), 1);
}

#[gpui::test]
fn the_command_is_not_in_the_slash_menu(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    app.update(cx, |app, cx| {
        let data = serde_json::json!({"commands": [
            {"name": "orbit-review-state", "source": "extension"},
            {"name": "generate-title", "source": "extension"},
        ]});
        app.on_response("get_commands", true, Some(&data), None, "c", &mut false, cx);
        let names: Vec<_> = app.slash_commands.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["generate-title"]);
    });
}

/// The review log and the quota poll read the same entries, each from its own
/// place.
#[cfg(unix)]
#[gpui::test]
fn quota_polling_is_not_affected(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    pi.write("hold", "");
    app.update(cx, |app, cx| {
        assert_eq!(app.quota_entries_cursor.as_deref(), Some("u1"), "both read that far");
        app.sync_review_log();
        let review = app.review_read_id().expect("a read").to_string();
        app.quota_entries_inflight = true;

        // The poll's reply comes first.
        let data = serde_json::json!({"entries": [{"type": "custom", "id": "q9"}], "leafId": "q9"});
        app.on_response("get_entries", true, Some(&data), None, "quota", &mut false, cx);
        assert_eq!(app.quota_entries_cursor.as_deref(), Some("q9"));
        assert!(!app.quota_entries_inflight);
        assert_eq!(app.review_log.cursor(), Some("u1"));
        assert_eq!(app.review_read_id(), Some(review.as_str()));

        app.quota_entries_inflight = true;
        let entries = [state_entry("c1", "u1", true)];
        let data = serde_json::json!({"entries": entries, "leafId": "c1"});
        app.on_response("get_entries", true, Some(&data), None, &review, &mut false, cx);
        assert_eq!(app.review_log.cursor(), Some("c1"));
        assert_eq!(app.quota_entries_cursor.as_deref(), Some("q9"));
        assert!(app.quota_entries_inflight);

        // A dead cursor of the poll's is its own too.
        let error = Some("Entry not found: q9");
        app.on_response("get_entries", false, None, error, "quota", &mut false, cx);
        assert_eq!(app.quota_entries_cursor, None);
        assert_eq!(app.review_log.cursor(), Some("c1"));
    });
}

/// A prompt pi refuses leaves the threads, and its comments are drafts again
/// beside what was written meanwhile.
#[cfg(unix)]
#[gpui::test]
fn a_refused_prompt_gives_its_comments_back(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    pi.write("refuse", "no");
    app.update(cx, |app, cx| {
        assert!(app.save_review_draft(comment("r000001", 2..=2, "Sent."), cx));
        assert!(app.save_review_draft(reply("r7k2mq4", "Still."), cx));
        app.submit_as("typed".into(), SendMode::FollowUp, cx);
        assert_eq!(review_threads(app).len(), 2);
        assert!(app.review_drafts.is_empty());
        assert!(app.save_review_draft(comment("r000002", 3..=3, "Since."), cx));
    });
    pump(&app, cx, |app| app.error.is_some());
    app.update(cx, |app, _| {
        assert_eq!(review_threads(app), [("r7k2mq4", vec!["Races."], false)]);
        assert_eq!(ids(app), ["r000001", "reply-r7k2mq4", "r000002"]);
        assert!(!app.is_running());
    });
}

/// A refused steer leaves the queue as well, so a dropped queue does not bring
/// its comments a second time. A follow-up that was accepted keeps its own.
#[cfg(unix)]
#[gpui::test]
fn a_refused_steer_gives_only_its_own_comments_back(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let _pi = open_thread(&app, cx);
    app.update(cx, |app, cx| {
        app.busy = true;
        app.execution.start();
        app.submit_as(commented("r000001", "Waits."), SendMode::FollowUp, cx);
        assert!(app.save_review_draft(reply("r7k2mq4", "Now."), cx));
        app.submit_as(String::new(), SendMode::Steer, cx);
        let steer = app.review_message_ids().pop().expect("the steer");
        app.on_response("steer", false, None, Some("no"), &steer, &mut false, cx);
        assert_eq!(ids(app), ["reply-r7k2mq4"]);
        assert!(app.queue.steering.is_empty());
        let queue = std::mem::take(&mut app.queue);
        app.take_back_queue(&queue);
        assert_eq!(app.review_drafts[0].body, "Now.");
    });
}

/// Refused after its session was left: the comments wait in that session, with
/// the draft it was parked with.
#[cfg(unix)]
#[gpui::test]
fn comments_refused_in_a_parked_session_go_to_its_draft(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    for named in [true, false] {
        let pi = open_thread(&app, cx);
        pi.write("refuse", "no");
        app.update(cx, |app, cx| {
            if !named {
                app.current_session_path = None;
            }
            app.new_task_draft = None;
            send_comment(app, "r000001", "Sent.", SendMode::FollowUp, cx);
            assert!(app.save_review_draft(comment("r000002", 3..=3, "Since."), cx));
            app.input.update(cx, |input, cx| input.set_text("typed", cx));
            app.save_composer_draft(cx);
            app.park_active_session();
            app.busy = false;
            app.current_session_path = Some("/tmp/orbit-review-open.jsonl".into());
            app.restore_composer_draft(Some(Path::new("/tmp/orbit-review-open.jsonl")), cx);
        });
        let slot = |app: &OrbitApp| -> Vec<String> {
            let draft = match named {
                true => app.drafts.get(&pi.session()),
                false => app.new_task_draft.as_ref(),
            };
            let draft = draft.expect("the draft it was left with");
            assert_eq!(draft.text, "typed");
            draft.review_drafts.iter().map(|d| d.id.clone()).collect()
        };
        pump(&app, cx, |app| slot(app).len() > 1);
        app.update(cx, |app, _| {
            assert_eq!(slot(app), ["r000001", "r000002"], "named: {named}");
            assert!(app.review_drafts.is_empty(), "the open session has none");
            app.lives.clear();
            app.pending_parks.clear();
        });
    }
}

/// A run that ends without storing the prompt takes its comments off the
/// threads: stopped before pi took it.
#[cfg(unix)]
#[gpui::test]
fn a_prompt_stopped_before_it_was_taken_leaves_the_threads(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    pi.write("events", "{\"type\":\"agent_settled\",\"aborted\":true}\n");
    app.update(cx, |app, cx| {
        app.submit_as(commented("r000001", "Never stored."), SendMode::FollowUp, cx);
        assert_eq!(review_threads(app).len(), 2);
    });
    pump(&app, cx, |app| review_threads(app).len() == 1);
}

/// So does a pi that dies, and a prompt an extension kept for itself.
#[cfg(unix)]
#[gpui::test]
fn a_prompt_that_cannot_arrive_leaves_the_threads(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    app.update(cx, |app, cx| {
        app.submit_as(commented("r000001", "Kept."), SendMode::FollowUp, cx);
        let id = app.review_message_ids().pop().expect("the prompt");
        let handled = serde_json::json!({"disposition": "handled"});
        app.on_response("prompt", true, Some(&handled), None, &id, &mut false, cx);
        assert_eq!(review_threads(app).len(), 1);
        assert!(app.review_drafts.is_empty(), "it was not refused");
    });

    // No answer, then an exit; the app would restart it, so stay down.
    pi.write("hold", "");
    app.update(cx, |app, cx| {
        app.auto_restart_scheduled = true;
        app.submit_as(commented("r000002", "Lost."), SendMode::FollowUp, cx);
        assert_eq!(review_threads(app).len(), 2);
        let pid = app.client.as_ref().expect("a client").child_pid();
        let killed = std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status();
        assert!(killed.expect("kill").success());
    });
    pump(&app, cx, |app| app.runtime.exited);
    app.update(cx, |app, _| {
        assert_eq!(review_threads(app), [("r7k2mq4", vec!["Races."], false)]);
    });
}

/// A recalled prompt opens threads of its own: under the old ids its comments
/// would be ignored. Replies stay in their thread.
#[cfg(unix)]
#[gpui::test]
fn a_comment_sent_again_gets_a_thread_of_its_own(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let _pi = open_thread(&app, cx);
    app.update(cx, |app, cx| {
        assert!(app.save_review_draft(reply("r7k2mq4", "And this."), cx));
        app.submit_as(commented("r7k2mq4", "Again."), SendMode::FollowUp, cx);
        let threads = review_threads(app);
        assert_eq!(threads[0], ("r7k2mq4", vec!["Races.", "And this."], false));
        assert_eq!(threads[1].1, ["Again."]);

        // One that waits in the queue has its id too.
        let queued = commented("r000001", "Queued.");
        app.submit_as(queued.clone(), SendMode::FollowUp, cx);
        app.submit_as(queued, SendMode::FollowUp, cx);
        let sent: HashSet<_> = app.queue.follow_up.iter().map(|m| read(m).0).collect();
        assert_eq!(sent.len(), 2);
    });
}

/// A rewind shows the new branch's threads only.
#[cfg(unix)]
#[gpui::test]
fn a_fork_reads_the_new_branch(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    pi.store("entries", &[], None);
    let before = pi.received("get_entries").len();
    app.update(cx, |app, cx| {
        app.review_log.apply_prompt(&commented("r000001", "Live."));
        let data = serde_json::json!({"text": "old", "cancelled": false});
        app.on_fork_response(Some(&data), &mut false, cx);
        assert!(review_threads(app).is_empty());
    });
    pump(&app, cx, |app| app.session_id.is_some() && app.review_sync_is_idle());
    let reads = pi.received("get_entries");
    assert!(reads.len() > before);
    assert!(reads[before].get("since").is_none(), "from the start");
}

/// Recalled right after a cold open, before any entry was read: the log cannot
/// tell that the comment's id is taken.
#[cfg(unix)]
#[gpui::test]
fn a_recalled_comment_gets_a_new_id_before_the_log_is_read(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = ReviewPi::start();
    pi.write("hold", "");
    pi.adopt(&app, cx);
    app.update(cx, |app, cx| {
        assert_eq!(app.review_log.cursor(), None);
        // The same comment is held as a draft too: it goes once.
        assert!(app.save_review_draft(comment("r7k2mq4", 1..=2, "Races."), cx));
        app.submit_as(sent("Fix these."), SendMode::FollowUp, cx);
    });
    pump(&app, cx, |_| !pi.received("prompt").is_empty());
    let prompt = pi.received("prompt").remove(0);
    let (blocks, _) = read(prompt["message"].as_str().unwrap());
    assert_eq!(blocks.len(), 2);
    assert_ne!(blocks[0].0, "r7k2mq4");
    assert_eq!(blocks[1].0, "r3f9aa1");
}

/// While pi replaces the session, it still answers a read from the old one.
#[cfg(unix)]
#[gpui::test]
fn a_new_task_never_shows_the_last_sessions_threads(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    pi.write("hold", "");
    let old = user_entry("u1", None, &commented("r7k2mq4", "Races."));
    let old = serde_json::json!({"entries": [old], "leafId": "u1"});
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.set_review_resolved("r7k2mq4", true, cx);
            let state = app.review_state_id().expect("the command");
            app.on_new_session(&crate::NewSession, window, cx);
            let request = app.new_task_request.clone().expect("reused in place");
            assert!(review_threads(app).is_empty());

            let done = serde_json::json!({"disposition": "handled"});
            app.on_response("prompt", true, Some(&done), None, &state, &mut false, cx);
            let late = app.review_read_id().expect("a read").to_string();
            let new = serde_json::json!({"cancelled": false});
            app.on_response("new_session", true, Some(&new), None, &request, &mut false, cx);
            app.on_response("get_entries", true, Some(&old), None, &late, &mut false, cx);
            let state = serde_json::json!({"sessionId": "brand-new"});
            app.on_response("get_state", true, Some(&state), None, "s", &mut false, cx);
            assert!(review_threads(app).is_empty());
            assert_eq!(app.review_log.cursor(), None);
            assert!(app.review_read_id().is_some(), "the new session is being read");
        });
    });
}

/// Parked before pi listed its commands, a session asks again when it is back.
#[cfg(unix)]
#[gpui::test]
fn a_quick_switch_away_and_back_keeps_resolve(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = ReviewPi::start();
    app.update(cx, |app, _| {
        app.adopt_client(pi.client());
        app.mcp_stamp = app.mcp.fingerprint_for(Some(pi.dir.path()));
        app.current_session_path = Some(pi.session());
        app.send(CommandBody::GetCommands, "get_commands");
        app.park_active_session();
        app.busy = false;
    });
    // The parked process answers, with nobody there to note it.
    pump(&app, cx, |_| !pi.received("get_commands").is_empty());
    std::thread::sleep(Duration::from_millis(100));
    app.update(cx, |app, cx| {
        app.tick(cx);
        app.switch_to_session(pi.listed(), true, cx);
        assert!(!app.can_set_review_state());
    });
    pump(&app, cx, |app| app.can_set_review_state());
}

/// Refused in a parked session pi never named: the New Task page's draft has
/// it, never another unnamed session's composer.
#[cfg(unix)]
#[gpui::test]
fn comments_refused_in_an_unnamed_session_stay_out_of_another(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    for new_task_page in [false, true] {
        let pi = open_thread(&app, cx);
        pi.write("refuse", "no");
        app.update(cx, |app, cx| {
            app.current_session_path = None;
            app.new_task_draft = None;
            send_comment(app, "r000001", "Sent.", SendMode::FollowUp, cx);
            app.park_active_session();
            app.busy = false;
            app.composer_is_new_task = new_task_page;
        });
        let stored = |app: &OrbitApp| match &app.new_task_draft {
            Some(draft) => draft.review_drafts.len(),
            None => 0,
        };
        pump(&app, cx, |app| stored(app) + app.review_drafts.len() > 0);
        app.update(cx, |app, _| {
            let shown = if new_task_page { 1 } else { 0 };
            assert_eq!(app.review_drafts.len(), shown, "page: {new_task_page}");
            assert_eq!(stored(app), 1 - shown);
            app.review_drafts.clear();
            app.pending_parks.clear();
        });
    }
}

/// What was asked before a session was parked is settled while it is parked.
#[cfg(unix)]
#[gpui::test]
fn a_parked_session_keeps_no_answered_requests(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    app.update(cx, |app, cx| {
        app.sync_review_log();
        app.set_review_resolved("r7k2mq4", true, cx);
        app.park_active_session();
        app.busy = false;
        assert_eq!(app.lives[&pi.session()].review_sync.unanswered(), 2);
    });
    pump(&app, cx, |app| {
        app.lives[&pi.session()].review_sync.unanswered() == 0
    });
}

// ── a comment still open in the Review pane ────────────────────────────────

fn write_comment(app: &mut OrbitApp, text: &str, window: &mut Window, cx: &mut Context<OrbitApp>) {
    app.sidepane
        .update(cx, |pane, cx| pane.write_test_comment(text, window, cx));
}

fn bodies(drafts: &[ReviewDraft]) -> Vec<&str> {
    drafts.iter().map(|draft| draft.body.as_str()).collect()
}

#[cfg(unix)]
#[gpui::test]
fn an_open_field_is_saved_as_a_draft_on_send(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let fake = super::annotation_tests::RecordingPi::start();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.adopt_client(fake.client());
            app.current_workspace = Some(fake.dir.path().to_path_buf());
            write_comment(app, "half-written", window, cx);
            app.submit_as("Fix it.".into(), SendMode::FollowUp, cx);
            assert!(!app.sidepane.read(cx).has_open_field());
            assert!(app.review_drafts.is_empty(), "sent");
        });
    });
    let message = fake.prompt_message();
    let (comments, text) = read(&message);
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].1, "half-written");
    assert_eq!(text, "Fix it.");
}

/// Nothing goes out without the comment the person can still see open.
#[cfg(unix)]
#[gpui::test]
fn an_open_field_over_a_limit_holds_the_send(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let fake = super::annotation_tests::RecordingPi::start();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.adopt_client(fake.client());
            write_comment(app, &"x".repeat(MAX_BODY_CHARS + 1), window, cx);
            let toasts = app.toasts.len();
            app.submit_as("Fix it.".into(), SendMode::FollowUp, cx);
            assert!(!app.is_running());
            assert!(app.sidepane.read(cx).has_open_field());
            assert_eq!(app.toasts.len(), toasts + 1);
            assert!(app.sidepane.read(cx).is_open(), "in sight");
            // Closing Review does not lose it, and a later page does not ask.
            app.close_review(cx);
            assert!(app.sidepane.read(cx).has_open_field());
        });
    });
    app.update(cx, |app, cx| {
        let toasts = app.toasts.len();
        app.open_session_details(cx);
        assert_eq!(app.toasts.len(), toasts);
    });
}

#[cfg(unix)]
#[gpui::test]
fn an_open_field_is_saved_as_a_draft_on_session_switch(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let first = open_thread(&app, cx);
    let second = ReviewPi::start();
    // Past the limits too: there is nowhere else to keep it.
    for text in ["half-written".to_string(), "x".repeat(MAX_BODY_CHARS + 1)] {
        cx.update(|window, cx| {
            app.update(cx, |app, cx| {
                write_comment(app, &text, window, cx);
                app.on_open_session(second.listed(), cx);
            });
        });
        app.update(cx, |app, cx| {
            assert!(!app.sidepane.read(cx).has_open_field());
            assert!(app.review_drafts.is_empty(), "the new session has none of it");
            let left = &app.drafts[&first.session()].review_drafts;
            assert_eq!(bodies(left), [&text]);
            app.drafts.clear();
            app.current_session_path = Some(first.session());
        });
    }
}

/// New Task closes the pane before it swaps the composer's drafts.
#[cfg(unix)]
#[gpui::test]
fn an_open_field_stays_with_the_session_a_new_task_leaves(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            write_comment(app, "half-written", window, cx);
            app.on_new_session_in_workspace(pi.dir.path().to_path_buf(), window, cx);
        });
    });
    app.update(cx, |app, _| {
        assert!(app.review_drafts.is_empty());
        let left = &app.drafts[&pi.session()].review_drafts;
        assert_eq!(bodies(left), ["half-written"]);
    });
}

#[gpui::test]
fn an_open_field_is_saved_as_a_draft_when_the_pane_closes(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    type Close = fn(&mut OrbitApp, &mut Context<OrbitApp>);
    let ways: [(&str, Close); 3] = [
        ("its own button", |app, cx| {
            app.sidepane.update(cx, |pane, cx| pane.close(cx))
        }),
        ("the top bar", |app, cx| app.toggle_side_pane(cx)),
        ("another dock", |app, cx| app.open_session_details(cx)),
    ];
    for (way, close) in ways {
        cx.update(|window, cx| {
            app.update(cx, |app, cx| {
                write_comment(app, way, window, cx);
                close(app, cx);
            });
        });
        app.update(cx, |app, cx| {
            assert!(!app.sidepane.read(cx).is_open(), "{way}");
            assert!(!app.sidepane.read(cx).has_open_field(), "{way}");
            assert_eq!(bodies(&app.review_drafts), [way]);
            app.review_drafts.clear();
            // An empty field leaves nothing.
        });
        cx.update(|window, cx| {
            app.update(cx, |app, cx| {
                write_comment(app, " ", window, cx);
                close(app, cx);
            });
        });
        app.update(cx, |app, _| assert!(app.review_drafts.is_empty(), "{way}"));
    }
}

#[gpui::test]
fn the_pane_follows_the_drafts_and_its_requests_reach_them(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    app.update(cx, |app, cx| save_comments(app, 2, cx));
    let shown = |app: &OrbitApp, cx: &App| app.sidepane.read(cx).review_threads().drafts.len();
    app.update(cx, |app, cx| {
        assert_eq!(shown(app, cx), 2);
        app.sidepane.update(cx, |_, cx| {
            cx.emit(crate::sidepane::ReviewCommentEvent::Remove("r000000".into()));
        });
    });
    app.update(cx, |app, cx| {
        assert_eq!(ids(app), ["r000001"]);
        assert_eq!(shown(app, cx), 1);
        // A session of its own has its own drafts.
        app.restore_composer_draft(Some(Path::new("/tmp/orbit-review-d.jsonl")), cx);
    });
    app.update(cx, |app, cx| assert_eq!(shown(app, cx), 0));
}

#[gpui::test]
fn a_draft_row_opens_review(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    show_composer(&app, cx);
    app.update(cx, |app, cx| save_comments(app, 1, cx));
    cx.run_until_parked();
    let row = cx.debug_bounds("review-draft-show-r000000").expect("the row");
    cx.simulate_click(row.center(), gpui::Modifiers::default());
    app.update(cx, |app, cx| assert!(app.sidepane.read(cx).is_open()));
}

/// Leaving a session keeps an over-long comment; sending it needs an edit.
#[cfg(unix)]
#[gpui::test]
fn a_draft_over_a_limit_is_never_sent(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let first = open_thread(&app, cx);
    let second = ReviewPi::start();
    let long = "x".repeat(MAX_BODY_CHARS + 1);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            write_comment(app, &long, window, cx);
            app.on_open_session(second.listed(), cx);
        });
    });
    cx.run_until_parked();
    app.update(cx, |app, cx| app.on_open_session(first.listed(), cx));
    cx.run_until_parked();
    app.update(cx, |app, cx| {
        assert_eq!(bodies(&app.review_drafts), [&long]);
        app.sidepane.update(cx, |pane, cx| pane.close(cx));
        let toasts = app.toasts.len();
        app.submit_as("Fix it.".into(), SendMode::FollowUp, cx);
        assert!(!app.is_running(), "nothing goes out");
        assert_eq!(bodies(&app.review_drafts), [&long]);
        assert_eq!(app.toasts.len(), toasts + 1);
        assert!(app.sidepane.read(cx).is_open(), "the draft is shown");

        // More than a message carries, as a dropped queue can leave behind.
        app.review_drafts.clear();
        for ix in 0..=MAX_DRAFTS as u32 {
            let id = format!("r{ix:06}");
            app.review_drafts.push(comment(&id, ix + 1..=ix + 1, "note"));
        }
        app.submit_as("Fix it.".into(), SendMode::FollowUp, cx);
        assert!(!app.is_running());
        assert_eq!(app.review_drafts.len(), MAX_DRAFTS + 1);

        // One fewer is a message.
        app.review_drafts.pop();
        app.submit_as("Fix it.".into(), SendMode::FollowUp, cx);
        assert!(app.is_running());
    });
}

/// The new session's empty list would take what the old one refused.
#[cfg(unix)]
#[gpui::test]
fn a_refused_comment_never_reaches_the_new_task(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            write_comment(app, "one too many", window, cx);
            save_comments(app, MAX_DRAFTS, cx);
            app.on_new_session_in_workspace(pi.dir.path().to_path_buf(), window, cx);
        });
    });
    cx.run_until_parked();
    app.update(cx, |app, _| {
        assert_eq!(bodies(&app.review_drafts), Vec::<&str>::new());
        let left = &app.drafts[&pi.session()].review_drafts;
        assert_eq!(left.len(), MAX_DRAFTS + 1);
        assert_eq!(left[MAX_DRAFTS].body, "one too many");
    });
}

#[gpui::test]
fn an_open_comment_alone_makes_send_live(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    for (text, live) in [("", false), ("half-written", true)] {
        cx.update(|window, cx| {
            app.update(cx, |app, cx| {
                write_comment(app, text, window, cx);
                assert_eq!(app.send_has_payload(cx), live);
                app.sidepane.update(cx, |pane, cx| pane.take_open_draft(cx));
            });
        });
    }
}

/// A draft emptied in Review is neither sent nor counted.
#[gpui::test]
fn an_emptied_draft_is_not_sent(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            write_comment(app, "Races.", window, cx);
            assert!(app.keep_open_comment(cx));
            let id = app.review_drafts[0].id.clone();
            app.push_review_threads(cx);
            app.sidepane.update(cx, |pane, cx| pane.edit_test_draft(&id, "", window, cx));
            assert_eq!(app.review_drafts.len(), 1, "Escape would keep it");
            assert!(!app.send_has_payload(cx));
            app.submit_as(String::new(), SendMode::FollowUp, cx);
            assert!(app.review_drafts.is_empty());
            assert!(!app.sidepane.read(cx).has_open_field());
        });
    });
}

/// Why Resolve is off reaches the pane, and the transcript gets the places.
#[cfg(unix)]
#[gpui::test]
fn the_pane_hears_why_resolve_is_off(cx: &mut gpui::TestAppContext) {
    use crate::sidepane::StateOff;
    let (app, cx) = window_app(cx);
    let _pi = open_thread(&app, cx);
    let shown = |app: &Entity<OrbitApp>, cx: &mut gpui::VisualTestContext| {
        app.update(cx, |app, cx| {
            app.push_review_threads(cx);
            let view = app.sidepane.read(cx).review_threads();
            (view.state_off, view.unstored.len(), view.threads.len())
        })
    };
    assert_eq!(shown(&app, cx), (None, 0, 1));
    app.update(cx, |app, cx| {
        send_comment(app, "r3f9aa1", "New.", SendMode::FollowUp, cx);
    });
    assert_eq!(shown(&app, cx), (None, 1, 2), "the new one is being saved");
    app.update(cx, |app, cx| {
        let places = &app.review_thread_links(cx).places;
        assert_eq!(places["r7k2mq4"].path, "src/move.rs");
        assert!(places.contains_key("r3f9aa1"));
        app.review_sync = Default::default();
    });
    assert_eq!(shown(&app, cx).0, Some(StateOff::Unsupported));
    app.update(cx, |app, _| app.runtime.alive = false);
    assert_eq!(shown(&app, cx).0, Some(StateOff::NotRunning));
    app.update(cx, |app, cx| {
        app.reset_review_log();
        app.push_review_threads(cx);
        assert!(app.review_thread_links(cx).places.is_empty());
    });
    assert_eq!(shown(&app, cx).2, 0);
}

/// What the Review pane holds: each thread as its id, path, line, comments and
/// whether it is resolved, then how many drafts wait.
#[cfg(unix)]
type Pane = (Vec<(String, String, u32, Vec<(Author, String)>, bool)>, usize);

#[cfg(unix)]
fn pane(app: &Entity<OrbitApp>, cx: &mut gpui::VisualTestContext) -> Pane {
    app.update(cx, |app, cx| {
        app.push_review_threads(cx);
        let view = app.sidepane.read(cx).review_threads();
        let threads = view.threads.iter().map(|thread| {
            let comments = thread.comments.iter();
            (
                thread.id.clone(),
                thread.anchor.path.clone(),
                thread.anchor.start,
                comments.map(|c| (c.author, c.body.clone())).collect(),
                thread.resolved,
            )
        });
        (threads.collect(), view.drafts.len())
    })
}

/// Draft, send, the agent's reply and resolve, a Reopen, then the session read
/// from the start by a new pi: the pane shows the same before and after.
#[cfg(unix)]
#[gpui::test]
fn a_review_round_trip_survives_a_reload(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = ReviewPi::start();
    pi.open(&app, cx);
    app.update(cx, |app, cx| {
        assert!(app.save_review_draft(comment("r7k2mq4", 1..=1, "Races."), cx));
    });
    assert_eq!(pane(&app, cx), (Vec::new(), 1));

    // What this pi holds once the run is over, and what it says during it.
    let sent = commented("r7k2mq4", "Races.");
    let call = |id: &str, parent: &str, call: &str, tool: &str, details: Value| {
        serde_json::json!({
            "type": "message", "id": id, "parentId": parent,
            "message": {
                "role": "toolResult", "toolCallId": call, "toolName": tool,
                "content": [{"type": "text", "text": "ok"}],
                "details": details, "isError": false
            }
        })
    };
    let reply = serde_json::json!({
        "v": 1, "review": "reply", "thread": "r7k2mq4", "body": "Fixed."
    });
    let resolve = serde_json::json!({
        "v": 1, "review": "state", "thread": "r7k2mq4", "resolved": true
    });
    let mut entries = vec![
        user_entry("u1", None, &sent),
        call("t1", "u1", "call-1", "review_reply", reply),
        call("t2", "t1", "call-2", "review_resolve", resolve),
    ];
    pi.store("entries", &entries, Some("t2"));
    let events: String = entries[1..]
        .iter()
        .map(|entry| {
            let message = &entry["message"];
            serde_json::json!({
                "type": "tool_execution_end",
                "toolCallId": message["toolCallId"], "toolName": message["toolName"],
                "isError": false,
                "result": {"content": message["content"], "details": message["details"]}
            })
        })
        .chain([serde_json::json!({"type": "agent_settled", "aborted": false})])
        .map(|event| format!("{event}\n"))
        .collect();
    pi.write("events", &events);
    app.update(cx, |app, cx| app.submit_as(String::new(), SendMode::FollowUp, cx));
    pump(&app, cx, |app| {
        app.review_log.cursor() == Some("t2") && app.review_sync_is_idle() && !app.is_running()
    });
    assert_eq!(pi.received("prompt")[0]["message"], sent.as_str());
    let thread = |resolved| {
        let comments = vec![
            (Author::You, "Races.".to_string()),
            (Author::Agent, "Fixed.".to_string()),
        ];
        let path = "src/move.rs".to_string();
        (vec![("r7k2mq4".to_string(), path, 1, comments, resolved)], 0)
    };
    assert_eq!(pane(&app, cx), thread(true), "answered and resolved");

    // Reopen is the person's, stored by the extension's command.
    pi.remove("events");
    pi.store("after-t2", &[state_entry("c1", "t2", false)], Some("c1"));
    pi.store("after-c1", &[], Some("c1"));
    app.update(cx, |app, cx| app.set_review_resolved("r7k2mq4", false, cx));
    pump(&app, cx, |app| {
        app.review_log.cursor() == Some("c1") && app.review_sync_is_idle()
    });
    let before = pane(&app, cx);
    assert_eq!(before, thread(false));

    // Nothing is kept in Orbit: forget it all and open the session again.
    entries.push(state_entry("c1", "t2", false));
    pi.store("entries", &entries, Some("c1"));
    app.update(cx, |app, _| app.reset_review_log());
    assert_eq!(pane(&app, cx), (Vec::new(), 0));
    pi.open(&app, cx);
    pump(&app, cx, |app| app.review_log.cursor() == Some("c1"));
    assert_eq!(pane(&app, cx), before);
}

/// After a move in the session tree, or with an old prompt recalled, a reply can
/// be about a thread this session does not have. Sent, it would be in none.
#[cfg(unix)]
#[gpui::test]
fn a_reply_to_no_thread_of_this_session_holds_the_send(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    app.update(cx, |app, cx| {
        assert!(app.save_review_draft(comment("r000001", 9..=9, "New."), cx));
        assert!(app.save_review_draft(reply("r3f9aa1", "Flickers."), cx));
        app.input.update(cx, |input, cx| input.set_text("Fix it.", cx));
        let toasts = app.toasts.len();
        app.submit_as("Fix it.".into(), SendMode::FollowUp, cx);
        assert!(!app.is_running(), "nothing goes out");
        assert_eq!(ids(app), ["r000001", "reply-r3f9aa1"]);
        assert_eq!(app.input.read(cx).text(), "Fix it.");
        assert_eq!(app.toasts.len(), toasts + 1);
        let notice = tr!("composer.review_thread_missing").to_string();
        assert!(format!("{:?}", app.toasts).contains(&notice));
        assert!(app.sidepane.read(cx).is_open(), "the reply is shown");
    });
    // There is no diff to read here, so it is under Not in this view.
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.read_with(cx, |app, cx| {
        app.sidepane.read(cx).current_test_thread() != Some("r3f9aa1")
    }) {
        assert!(Instant::now() < deadline, "the reply was never brought up");
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
    app.update(cx, |app, cx| {
        // Recalled with the arrow keys, it is still text.
        app.remove_review_draft("reply-r3f9aa1", cx);
        app.submit_as(sent("Again."), SendMode::FollowUp, cx);
        assert!(!app.is_running());
        assert_eq!(ids(app), ["r000001"]);

        // Without it, and with a reply to a thread that is here, all is sent.
        assert!(app.save_review_draft(reply("r7k2mq4", "Still."), cx));
        app.submit_as("Fix it.".into(), SendMode::FollowUp, cx);
        assert!(app.is_running());
        assert!(app.review_drafts.is_empty());
    });
    pump(&app, cx, |_| !pi.received("prompt").is_empty());
    assert_eq!(pi.received("prompt").len(), 1);
}

/// The reply can be the one still open in Review.
#[cfg(unix)]
#[gpui::test]
fn an_open_reply_to_no_thread_holds_the_send(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let _pi = open_thread(&app, cx);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.review_drafts.push(reply("r3f9aa1", "Flickers."));
            app.push_review_threads(cx);
            app.sidepane.update(cx, |pane, cx| {
                pane.edit_test_draft("reply-r3f9aa1", "Still flickers.", window, cx)
            });
            app.submit_as("Fix it.".into(), SendMode::FollowUp, cx);
            assert!(!app.is_running());
            assert!(app.sidepane.read(cx).has_open_field(), "the text stays");
        });
    });
}

/// A session with nothing in it was read as well.
#[cfg(unix)]
#[gpui::test]
fn a_reply_waits_in_an_empty_session_but_not_before_it_is_read(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let empty = ReviewPi::start();
    empty.open(&app, cx);
    app.update(cx, |app, cx| {
        assert_eq!(app.review_log.cursor(), None);
        assert!(app.save_review_draft(reply("r3f9aa1", "Flickers."), cx));
        app.submit_as("Fix it.".into(), SendMode::FollowUp, cx);
        assert!(!app.is_running(), "there is no such thread");
    });

    let held = ReviewPi::start();
    held.write("hold", "");
    held.adopt(&app, cx);
    app.update(cx, |app, cx| {
        app.submit_as("Fix it.".into(), SendMode::FollowUp, cx);
        assert!(app.is_running(), "nobody knows yet");
    });
}

/// pi moved to another branch: until that is read, the log is of the old one.
#[cfg(unix)]
#[gpui::test]
fn after_a_tree_move_the_log_is_unread_until_it_is_read(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    pi.store("after-u1", &[], None);
    app.update(cx, |app, _| {
        assert!(app.review_log_is_current());
        app.review_branch_moved();
        assert!(!app.review_log_is_current());
    });
    pump(&app, cx, |app| app.review_sync_is_idle());
    app.update(cx, |app, cx| {
        assert!(review_threads(app).is_empty(), "the thread is on the other branch");
        assert!(app.save_review_draft(reply("r7k2mq4", "Still."), cx));
        app.submit_as(String::new(), SendMode::FollowUp, cx);
        assert!(!app.is_running());
    });
}

/// A comment pi refused is a draft again and its thread is gone, but a reply
/// begun in that thread goes out with it.
#[cfg(unix)]
#[gpui::test]
fn a_reply_goes_with_the_comment_that_opens_its_thread(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    pi.write("refuse", "no");
    app.update(cx, |app, cx| {
        send_comment(app, "r000001", "Sent.", SendMode::FollowUp, cx);
        assert!(app.save_review_draft(reply("r000001", "Also."), cx));
        assert!(app.save_review_draft(comment("r000002", 3..=3, "Since."), cx));
    });
    pump(&app, cx, |app| app.error.is_some());
    pi.remove("refuse");
    app.update(cx, |app, cx| {
        assert_eq!(review_threads(app).len(), 1, "the thread left the log");
        assert_eq!(ids(app), ["r000001", "reply-r000001", "r000002"]);
        // Whatever order they are held in, the comment has to come first.
        app.review_drafts.rotate_left(1);
        app.submit_as("typed".into(), SendMode::FollowUp, cx);
        assert!(app.review_drafts.is_empty(), "all of it was sent");
        let threads = review_threads(app);
        assert_eq!(threads[1..], [
            ("r000002", vec!["Since."], false),
            ("r000001", vec!["Sent.", "Also."], false),
        ]);
    });
    pump(&app, cx, |_| pi.received("prompt").len() == 2);
    let prompt = pi.received("prompt").remove(1);
    let (blocks, _) = read(prompt["message"].as_str().unwrap());
    let bodies: Vec<_> = blocks.iter().map(|(_, body)| body.as_str()).collect();
    assert_eq!(bodies, ["Since.", "Sent.", "Also."]);
}

#[cfg(unix)]
#[gpui::test]
fn a_reply_without_the_comment_it_waited_for_is_refused(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let _pi = open_thread(&app, cx);
    app.update(cx, |app, cx| {
        assert!(app.save_review_draft(comment("r000001", 2..=2, "Sent."), cx));
        assert!(app.save_review_draft(reply("r000001", "Also."), cx));
        app.remove_review_draft("r000001", cx);
        app.submit_as(String::new(), SendMode::FollowUp, cx);
        assert!(!app.is_running());
        assert_eq!(ids(app), ["reply-r000001"]);
        let notice = tr!("composer.review_thread_missing").to_string();
        assert!(format!("{:?}", app.toasts).contains(&notice));
    });
}

/// A comment recalled from another session gets an id of its own, and the reply
/// that was sent with it has no other thread to be in.
#[cfg(unix)]
#[gpui::test]
fn a_reply_follows_a_recalled_comment_to_its_new_thread(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let _pi = open_thread(&app, cx);
    app.update(cx, |app, cx| {
        assert!(app.save_review_draft(reply("r000001", "Also."), cx));
        app.submit_as(commented("r000001", "Old."), SendMode::FollowUp, cx);
        let threads = review_threads(app);
        assert_eq!(threads.len(), 2);
        assert_ne!(threads[1].0, "r000001");
        assert_eq!(threads[1].1, ["Old.", "Also."]);
    });
}

/// A read sent before the move can be answered after it, from the old branch.
#[cfg(unix)]
#[gpui::test]
fn a_read_from_before_a_branch_move_does_not_count(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = open_thread(&app, cx);
    pi.write("hold", "");
    let old = serde_json::json!({"entries": [], "leafId": "u1"});
    let moved = serde_json::json!({"entries": [], "leafId": null});
    for recovery in [false, true] {
        app.update(cx, |app, cx| {
            app.sync_review_log();
            let before = app.review_read_id().expect("a read").to_string();
            if recovery {
                app.branch_recovery = Some("moved".into());
            } else {
                app.tree_move = Some(session_tree_ui::TreeMove::to("moved".into()));
            }
            app.on_response("prompt", true, None, None, "moved", &mut false, cx);
            app.on_response("get_entries", true, Some(&old), None, &before, &mut false, cx);
            let after = app.review_read_id().expect("one more").to_string();
            assert_ne!(after, before);
            assert!(!app.review_log_is_current(), "recovery: {recovery}");
            app.on_response("get_entries", true, Some(&moved), None, &after, &mut false, cx);
            assert!(app.review_log_is_current(), "recovery: {recovery}");
            assert!(review_threads(app).is_empty());
        });
    }
}

/// A session with one stored thread and one stored quota snapshot, `q1` last.
#[cfg(unix)]
fn session_with_quota() -> ReviewPi {
    let pi = ReviewPi::start();
    let thread = user_entry("u1", None, &commented("r7k2mq4", "Races."));
    let quota = serde_json::json!({
        "type": "custom", "id": "q1", "parentId": "u1", "customType": "orbit:quota",
        "data": {"providers": [{
            "provider": "anthropic", "kind": "subscription", "plan": "Max",
            "windows": [{"id": "weekly", "label": "Weekly", "usedPercent": 50.0}]
        }]}
    });
    pi.store("entries", &[thread, quota], Some("q1"));
    pi.store("after-q1", &[], Some("q1"));
    pi
}

#[cfg(unix)]
impl ReviewPi {
    /// The cursors of the entry reads it received, the first `from` left out.
    fn reads(&self, from: usize) -> Vec<Option<String>> {
        let reads = self.received("get_entries").into_iter().skip(from);
        reads
            .map(|read| read["since"].as_str().map(str::to_string))
            .collect()
    }
}

/// Both the review log and the quota poll have read up to `id`.
#[cfg(unix)]
fn both_read(app: &OrbitApp, id: &str) -> bool {
    app.review_log.cursor() == Some(id) && app.quota_entries_cursor.as_deref() == Some(id)
}

/// Let what is still to be asked for arrive, short of the next quota poll.
#[cfg(unix)]
fn settle(app: &Entity<OrbitApp>, cx: &mut gpui::VisualTestContext) {
    let until = Instant::now() + Duration::from_millis(300);
    pump_with_quota(app, cx, |_| Instant::now() > until);
}

#[cfg(unix)]
#[gpui::test]
fn opening_a_session_reads_its_entries_once(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = session_with_quota();
    pi.adopt(&app, cx);
    pump_with_quota(&app, cx, |app| both_read(app, "q1"));
    settle(&app, cx);
    assert_eq!(pi.reads(0), [None], "one full read for both");
    app.update(cx, |app, _| {
        assert_eq!(review_threads(app), [("r7k2mq4", vec!["Races."], false)]);
        let plan = app.quota.report("anthropic").and_then(|r| r.plan.clone());
        assert_eq!(plan.as_deref(), Some("Max"));
        assert_eq!(app.quota_entries_bootstrap, 0, "a snapshot landed");
        // From here each goes its own way.
        app.quota_entries_next_poll = Instant::now();
        app.poll_quota_entries();
        assert!(app.quota_entries_inflight);
        assert!(app.review_sync_is_idle());
        app.sync_review_log();
    });
    pump_with_quota(&app, cx, |app| {
        app.review_sync_is_idle() && !app.quota_entries_inflight
    });
    assert_eq!(pi.reads(1), [Some("q1".to_string()), Some("q1".to_string())]);
}

#[cfg(unix)]
#[gpui::test]
fn switching_sessions_reads_each_once(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let first = session_with_quota();
    first.adopt(&app, cx);
    pump_with_quota(&app, cx, |app| both_read(app, "q1"));

    // A cold one: a new process is told which session to open.
    app.update(cx, |app, _| {
        app.park_active_session();
        app.busy = false;
    });
    let second = session_with_quota();
    second.write("entries", r#"{"entries": [{"type": "message", "id": "x1"}], "leafId": "x1"}"#);
    app.update(cx, |app, _| {
        app.adopt_client(second.client());
        app.session_id = None;
        app.current_session_path = Some(second.session());
        let session_path = second.session().to_string_lossy().into_owned();
        app.send(CommandBody::SwitchSession { session_path }, "switch_session");
    });
    pump_with_quota(&app, cx, |app| both_read(app, "x1"));
    settle(&app, cx);
    assert_eq!(second.reads(0), [None]);

    // A warm one: its process is still there.
    let before = first.reads(0).len();
    app.update(cx, |app, cx| {
        app.quota_entries_next_poll = Instant::now();
        app.switch_to_session(first.listed(), true, cx);
    });
    pump_with_quota(&app, cx, |app| both_read(app, "q1"));
    settle(&app, cx);
    assert_eq!(first.reads(before), [None]);
}

#[cfg(unix)]
#[gpui::test]
fn a_fork_or_a_clone_reads_the_new_session_once(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = session_with_quota();
    pi.adopt(&app, cx);
    pump_with_quota(&app, cx, |app| both_read(app, "q1"));
    for named in [None, Some(false), Some(true)] {
        let before = pi.reads(0).len();
        app.update(cx, |app, cx| match named {
            None => {
                let data = serde_json::json!({"text": "old", "cancelled": false});
                app.on_fork_response(Some(&data), &mut false, cx);
            }
            Some(named) => {
                let state = std::fs::read_to_string(pi.dir.path().join("state")).unwrap();
                let id: Value = serde_json::from_str(&state).unwrap();
                let data = if named { id } else { serde_json::json!({}) };
                app.on_response("clone", true, Some(&data), None, "c", &mut false, cx);
            }
        });
        pump_with_quota(&app, cx, |app| app.session_id.is_some() && both_read(app, "q1"));
        settle(&app, cx);
        assert_eq!(pi.reads(before), [None], "clone: {named:?}");
    }
}

/// A failed first read is made again by the next quota poll, for both.
#[cfg(unix)]
#[gpui::test]
fn a_failed_first_read_is_made_again_for_both(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = session_with_quota();
    pi.write("broken", "");
    pi.adopt(&app, cx);
    pump_with_quota(&app, cx, |app| app.session_id.is_some() && app.review_sync_is_idle());
    settle(&app, cx);
    assert_eq!(pi.reads(0), [None], "not before the next poll is due");
    pi.remove("broken");
    app.update(cx, |app, _| {
        assert!(app.error.is_none(), "nothing for a person to act on");
        assert!(!app.quota_entries_inflight);
        app.quota_entries_next_poll = Instant::now();
    });
    pump_with_quota(&app, cx, |app| both_read(app, "q1"));
    settle(&app, cx);
    assert_eq!(pi.reads(1), [None]);
}

/// pi can fail to answer the first read. The quota poll then goes on alone, and
/// its answer shows that the other will not come.
#[cfg(unix)]
#[gpui::test]
fn an_unanswered_first_read_holds_nobody_up(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = session_with_quota();
    pi.write("hold", "");
    pi.adopt(&app, cx);
    pump_with_quota(&app, cx, |app| app.review_read_id().is_some());
    let first = app.update(cx, |app, _| {
        app.quota_entries_next_poll = Instant::now();
        app.poll_quota_entries();
        assert!(!app.quota_entries_inflight, "it waits for the first read");
        app.review_read_id().unwrap().to_string()
    });
    // Once the next command arrives, the read was passed over.
    app.update(cx, |app, _| app.send(CommandBody::GetState, "get_state"));
    pump_with_quota(&app, cx, |_| pi.received("get_state").len() == 2);
    pi.remove("hold");
    app.update(cx, |app, _| {
        app.age_read();
        app.poll_quota_entries();
        assert!(app.quota_entries_inflight, "it waits no longer");
        assert_eq!(app.review_read_id(), Some(first.as_str()), "it may still come");
    });
    pump_with_quota(&app, cx, |app| both_read(app, "q1"));
    assert_eq!(pi.reads(0), [None, None, None]);

    // Asked for again, the review log does not wait for it either.
    app.update(cx, |app, cx| {
        app.reset_review_log();
        app.quota_entries_cursor = None;
        app.sync_review_log();
        let lost = app.review_read_id().unwrap().to_string();
        app.age_read();
        app.sync_review_log();
        let next = app.review_read_id().unwrap().to_string();
        assert_ne!(next, lost);
        // Late after all, it is nobody's.
        let data = serde_json::json!({"entries": [{"type": "custom", "id": "z"}], "leafId": "z"});
        app.on_response("get_entries", true, Some(&data), None, &lost, &mut false, cx);
        assert_eq!(app.review_log.cursor(), None);
        assert_eq!(app.quota_entries_cursor, None);
    });
}

/// A later read can go unanswered as well. The next one starts where it did, and
/// the quota poll has nothing to do with it.
#[cfg(unix)]
#[gpui::test]
fn an_unanswered_later_read_is_made_again(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = session_with_quota();
    pi.adopt(&app, cx);
    pump_with_quota(&app, cx, |app| both_read(app, "q1"));
    pi.write("hold", "");
    let q1 = || Some("q1".to_string());
    for by_quota in [false, true] {
        let before = pi.reads(0).len();
        app.update(cx, |app, cx| {
            app.quota_entries_next_poll = in_minutes(10);
            app.sync_review_log();
            let lost = app.review_read_id().expect("a read").to_string();
            app.sync_review_log();
            assert_eq!(app.review_read_id(), Some(lost.as_str()), "it may still come");
            assert!(!app.first_read_is_shared(), "the poll does not wait for it");

            app.age_read();
            if by_quota {
                // An answer to the poll shows that pi works.
                let data = serde_json::json!({"entries": [], "leafId": "q1"});
                app.on_response("get_entries", true, Some(&data), None, "quota", &mut false, cx);
            } else {
                app.sync_review_log();
            }
            let next = app.review_read_id().expect("a fresh read").to_string();
            assert_ne!(next, lost);

            // Late after all, it is nobody's.
            let late = [state_entry("z", "q1", true)];
            let data = serde_json::json!({"entries": late, "leafId": "z"});
            app.on_response("get_entries", true, Some(&data), None, &lost, &mut false, cx);
            assert_eq!(app.review_log.cursor(), Some("q1"));
            assert_eq!(app.quota_entries_cursor, q1());
            assert_eq!(app.review_read_id(), Some(next.as_str()));

            let data = serde_json::json!({"entries": [], "leafId": "q1"});
            app.on_response("get_entries", true, Some(&data), None, &next, &mut false, cx);
            assert!(app.review_sync_is_idle(), "one read made up for both");
        });
        pump_with_quota(&app, cx, |_| pi.reads(before).len() == 2);
        assert_eq!(pi.reads(before), [q1(), q1()]);
    }
}

/// The session is left while the first read is under way: its reply is ignored,
/// and the quota poll does not wait for it.
#[cfg(unix)]
#[gpui::test]
fn an_ignored_first_read_leaves_the_quota_poll_free(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = session_with_quota();
    pi.write("hold", "");
    pi.adopt(&app, cx);
    pump_with_quota(&app, cx, |app| app.review_read_id().is_some());
    app.update(cx, |app, cx| {
        let first = app.review_read_id().unwrap().to_string();
        app.reset_review_log();
        app.quota_entries_next_poll = Instant::now();
        app.poll_quota_entries();
        assert!(app.quota_entries_inflight);
        let data = serde_json::json!({"entries": [{"type": "custom", "id": "z"}], "leafId": "z"});
        app.on_response("get_entries", true, Some(&data), None, &first, &mut false, cx);
        assert_eq!(app.quota_entries_cursor, None);
        assert!(app.quota_entries_inflight, "its own read is still to be answered");
    });
}

/// Quota shows for people whose pi never names its session, too, but what such
/// a pi stands on is not taken for the session on screen.
#[cfg(unix)]
#[gpui::test]
fn quota_does_not_wait_for_a_name_for_ever(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = session_with_quota();
    for restarted in [false, true] {
        app.update(cx, |app, _| {
            app.session_id = restarted.then(|| "restarted".to_string());
            app.adopt_client(pi.client());
        });
        let before = pi.reads(0).len();
        settle(&app, cx);
        assert_eq!(pi.reads(before), [], "the name may still come");
        app.update(cx, |app, _| {
            assert!(app.quota_entries_next_poll < in_minutes(1));
            app.quota_entries_next_poll = Instant::now();
        });
        pump_with_quota(&app, cx, |app| app.quota_entries_cursor.is_some());
        app.update(cx, |app, _| assert_eq!(app.review_log.cursor(), None));
        assert_eq!(pi.reads(before), [None]);
    }
}

/// Without the quota bridge the review log reads alone, and nothing polls.
#[cfg(unix)]
#[gpui::test]
fn the_first_read_works_without_the_quota_bridge(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = session_with_quota();
    app.update(cx, |app, _| app.extensions = Default::default());
    pi.adopt(&app, cx);
    pump_with_quota(&app, cx, |app| app.review_log.cursor() == Some("q1"));
    settle(&app, cx);
    assert_eq!(pi.reads(0), [None]);
    app.update(cx, |app, _| assert_eq!(app.quota_entries_cursor, None));
}

/// Each finds its own cursor dead and starts over, whatever the other has.
#[cfg(unix)]
#[gpui::test]
fn a_dead_cursor_after_a_shared_read_is_its_owners(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    let pi = session_with_quota();
    pi.adopt(&app, cx);
    pump_with_quota(&app, cx, |app| both_read(app, "q1"));
    pi.remove("after-q1");
    pi.write("entries", r#"{"entries": [{"type": "message", "id": "n1"}], "leafId": "n1"}"#);
    app.update(cx, |app, _| app.sync_review_log());
    pump_with_quota(&app, cx, |app| app.review_log.cursor() == Some("n1"));
    app.update(cx, |app, _| {
        assert_eq!(app.quota_entries_cursor.as_deref(), Some("q1"));
        app.quota_entries_next_poll = Instant::now();
    });
    pump_with_quota(&app, cx, |app| both_read(app, "n1"));
    let q1 = || Some("q1".to_string());
    assert_eq!(pi.reads(1), [q1(), None, q1(), None]);
}
