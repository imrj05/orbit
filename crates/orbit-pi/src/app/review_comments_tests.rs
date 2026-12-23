//! Review drafts held in the composer: they ride the session's draft, refuse
//! past a limit instead of dropping text, and lead the prompt pi receives.

use super::annotation_tests::window_app;
use super::review_comments_ui::{DraftKind, ReviewDraft};
use super::*;
use crate::composer_send::SendMode;
use crate::review_comments::{format, Anchor, Block, Side, MAX_BODY_CHARS, MAX_DRAFTS, MAX_LINES};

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
    let threads: Vec<_> = blocks.iter().map(|(thread, _)| thread.as_str()).collect();
    assert_eq!(threads, ["r7k2mq4", "r3f9aa1", "r000001"]);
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

/// A follow-up pi refuses gives its comments back even when something else has
/// been typed since.
#[gpui::test]
fn a_refused_follow_up_gives_its_comments_back(cx: &mut gpui::TestAppContext) {
    let (app, cx) = window_app(cx);
    app.update(cx, |app, cx| {
        app.pending_follow_up = Some(sent("Fix these."));
        app.input
            .update(cx, |input, cx| input.set_text("typed since", cx));
        app.on_command_failure("follow_up", Some("no"), cx);
        assert_eq!(ids(app), ["r7k2mq4", "reply-r3f9aa1"]);
        assert_eq!(app.input.read(cx).text(), "typed since");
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
    assert_eq!(fake.prompt_message(), prompt);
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

    // From the message box, Shift+Tab walks back up through the buttons.
    cx.update(|window, cx| {
        window.activate_window();
        app.read(cx).input.read(cx).focus_handle(cx).focus(window, cx);
    });
    cx.run_until_parked();
    for _ in 0..8 {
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
        assert_eq!(super::review_comments_ui::lines_suffix(&anchor), ":10–14 (removed)");
    });
}
