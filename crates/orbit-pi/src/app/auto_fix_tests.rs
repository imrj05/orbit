//! Auto-fix in the app: when it asks, and that a fix reaches its chat on
//! screen, in the background or closed. pi is a script, and `gh` never runs:
//! the readings are made here.

use super::auto_fix_ui::*;
use super::*;
use crate::auto_fix::{Comment, Pause, Problem, Snapshot};
use crate::git::Push;
use crate::theme::{Theme, ThemeId};
use std::os::unix::fs::PermissionsExt as _;

const URL: &str = "https://github.com/o/r/pull/7";

/// A pi that answers every command and writes down what it was sent.
struct FakePi {
    dir: tempfile::TempDir,
}

impl FakePi {
    fn new() -> Self {
        Self::answering(r#""success":true,"data":{}"#)
    }

    fn answering(reply: &str) -> Self {
        let dir = tempfile::tempdir().expect("dir");
        let script = format!(
            r#"#!/bin/sh
while IFS= read -r line; do
  printf '%s\n' "$line" >> '{log}'
  id=$(printf '%s' "$line" | sed -n 's/.*"id":"\([^"]*\)".*/\1/p')
  type=$(printf '%s' "$line" | sed -n 's/.*"type":"\([^"]*\)".*/\1/p')
  printf '{{"type":"response","id":"%s","command":"%s",{reply}}}\n' "$id" "$type"
done
"#,
            log = dir.path().join("log").display(),
        );
        let bin = dir.path().join("pi");
        std::fs::write(&bin, script).expect("script");
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        std::fs::write(dir.path().join("chat.jsonl"), "").expect("session");
        Self { dir }
    }

    fn spawn(&self) -> PiClient {
        let bin = self.dir.path().join("pi");
        PiClient::spawn_with_bin(bin.to_str().unwrap(), self.dir.path(), None).expect("fake pi")
    }

    fn session(&self) -> PathBuf {
        self.dir.path().join("chat.jsonl")
    }

    fn got(&self, text: &str) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let log = std::fs::read_to_string(self.dir.path().join("log")).unwrap_or_default();
            if log.contains(text) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }
}

/// The app with `fake`'s folder and chat open on branch `feat`.
fn open<'a>(
    fake: &FakePi,
    cx: &'a mut gpui::TestAppContext,
) -> (Entity<OrbitApp>, &'a mut gpui::VisualTestContext) {
    cx.update(|cx| {
        let mut theme = Theme::for_id(ThemeId::Orbit);
        theme.ui.motion = crate::theme::MotionPreference::Reduced;
        cx.set_global(theme);
        cx.set_global(crate::theme::AppearancePrefs::default());
    });
    let (app, cx) = cx.add_window_view(|_, cx| OrbitApp::new(cx));
    cx.simulate_resize(gpui::size(px(1400.), px(1200.)));
    // The launch folder's own branch is read first.
    cx.run_until_parked();
    app.update(cx, |app, _| {
        for dependency in &mut app.deps {
            dependency.installed = true;
        }
        app.setup_open = false;
        app.transcript.append_user_message("hello", Vec::new());
        app.adopt_client(fake.spawn());
        app.session_id = Some("sid".into());
        app.current_session_path = Some(fake.session());
        app.current_workspace = Some(fake.dir.path().into());
        app.branch = Some(BranchStatus {
            name: "feat".into(),
            ahead_behind: Some((0, 0)),
        });
    });
    (app, cx)
}

fn draw(cx: &mut gpui::VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn click(id: &'static str, cx: &mut gpui::VisualTestContext) {
    let at = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} is drawn")).center();
    cx.simulate_click(at, gpui::Modifiers::default());
    draw(cx);
}

fn push(commit: &str, at: u64) -> Push {
    Push {
        commit: commit.into(),
        at,
    }
}

fn pull(state: &str) -> crate::gh::GhPull {
    serde_json::from_value(serde_json::json!({
        "number": 7, "title": "Fix login", "state": state, "author": {"login": "octo"}, "url": URL,
    }))
    .unwrap()
}

fn turn_on(app: &Entity<OrbitApp>, cx: &mut gpui::VisualTestContext) {
    app.update(cx, |app, cx| {
        app.set_auto_fix(URL.into(), 7, true, cx);
        app.tick_auto_fix(cx);
    });
}

/// GitHub has one review comment on commit `head`.
fn reading(head: &str, branch: &str) -> Reading {
    let comment = Problem::Comment(Comment {
        id: format!("c-{head}"),
        place: "a.rs:1".into(),
        said: vec![("ann".into(), "Rename this".into())],
    });
    Reading {
        now: Snapshot {
            open: true,
            merged: false,
            head: head.into(),
            pending: false,
            problems: vec![comment],
        },
        bots: 0,
        base: "main".into(),
        branch: Some(branch.into()),
        session_exists: true,
        saved: None,
    }
}

fn apply(app: &Entity<OrbitApp>, reading: Reading, cx: &mut gpui::VisualTestContext) {
    app.update(cx, |app, cx| app.apply_auto_fix(URL, Ok(reading), 0, cx));
    cx.run_until_parked();
}

fn state(app: &Entity<OrbitApp>, cx: &mut gpui::VisualTestContext) -> Option<State> {
    app.read_with(cx, |app, _| app.auto_fix.state(URL))
}

fn paused(app: &Entity<OrbitApp>, cx: &mut gpui::VisualTestContext) -> Option<Pause> {
    app.read_with(cx, |app, _| app.auto_fix.store.pulls[URL].paused)
}

#[gpui::test]
fn a_push_with_an_open_pull_request_is_offered_once(cx: &mut gpui::TestAppContext) {
    let fake = FakePi::new();
    let (app, cx) = open(&fake, cx);
    let folder: PathBuf = fake.dir.path().into();
    let pushed = |app: &Entity<OrbitApp>, push, pull, cx: &mut gpui::VisualTestContext| {
        app.update(cx, |app, cx| {
            app.note_push(folder.clone(), "feat".into(), push);
            app.pushed_pull_read(folder.clone(), "feat".into(), pull, cx);
        });
        draw(cx);
    };
    pushed(&app, push("old", 1), Some(pull("OPEN")), cx);
    assert!(cx.debug_bounds("auto-fix-card").is_none(), "pushed before Orbit started");
    pushed(&app, push("a", u64::MAX), Some(pull("CLOSED")), cx);
    assert!(cx.debug_bounds("auto-fix-card").is_none(), "nothing to fix there");
    // Opened a moment after the push: the same push is still looked up.
    app.update(cx, |app, cx| {
        app.pushed_pull_read(folder.clone(), "feat".into(), Some(pull("OPEN")), cx)
    });
    draw(cx);
    assert!(cx.debug_bounds("auto-fix-card").is_some());
    app.update(cx, |app, _| app.branch.as_mut().unwrap().name = "other".into());
    draw(cx);
    assert!(cx.debug_bounds("auto-fix-card").is_none(), "another branch");
    app.update(cx, |app, _| app.branch.as_mut().unwrap().name = "feat".into());
    draw(cx);
    click("auto-fix-not-now", cx);
    assert!(cx.debug_bounds("auto-fix-card").is_none());
    pushed(&app, push("b", u64::MAX), Some(pull("OPEN")), cx);
    assert!(cx.debug_bounds("auto-fix-card").is_none(), "declined, so not asked again");
}

#[gpui::test]
fn turning_the_offer_off_in_settings_asks_nothing(cx: &mut gpui::TestAppContext) {
    let fake = FakePi::new();
    let (app, cx) = open(&fake, cx);
    app.update(cx, |app, cx| {
        app.toggle_auto_fix_offer(cx);
        app.note_push(fake.dir.path().into(), "feat".into(), push("a", u64::MAX));
        app.pushed_pull_read(fake.dir.path().into(), "feat".into(), Some(pull("OPEN")), cx);
    });
    draw(cx);
    assert!(cx.debug_bounds("auto-fix-card").is_none());
}

#[gpui::test]
fn a_fix_goes_to_the_open_chat_and_leaves_the_draft(cx: &mut gpui::TestAppContext) {
    let fake = FakePi::new();
    let (app, cx) = open(&fake, cx);
    app.update(cx, |app, cx| {
        app.input.update(cx, |input, cx| input.set_text("half a thought", cx));
    });
    turn_on(&app, cx);
    apply(&app, reading("one", "other"), cx);
    assert_eq!(state(&app, cx), Some(State::OtherBranch));

    app.update(cx, |app, _| app.busy = true);
    apply(&app, reading("one", "feat"), cx);
    assert_eq!(state(&app, cx), Some(State::Busy), "the agent is working");

    app.update(cx, |app, _| app.busy = false);
    apply(&app, reading("one", "feat"), cx);
    assert_eq!(state(&app, cx), Some(State::Fixing));
    assert!(fake.got("Rename this"));
    app.read_with(cx, |app, cx| {
        assert!(app.is_running());
        assert_eq!(app.input.read(cx).text(), "half a thought");
        assert_eq!(app.auto_fix.store.pulls[URL].tries, 1);
    });

    // Done: read again, and the comment that was sent is no longer news.
    app.update(cx, |app, cx| {
        app.busy = false;
        app.transcript.abandon_reply();
        app.execution = SessionExecution::from_status(SessionStatus::Completed);
        app.tick_auto_fix(cx);
    });
    assert_eq!(state(&app, cx), Some(State::Reading));
    apply(&app, reading("one", "feat"), cx);
    assert_eq!(state(&app, cx), Some(State::Clean));
}

#[gpui::test]
fn stopping_a_fix_pauses_and_turning_it_on_starts_over(cx: &mut gpui::TestAppContext) {
    let fake = FakePi::new();
    let (app, cx) = open(&fake, cx);
    turn_on(&app, cx);
    apply(&app, reading("one", "feat"), cx);
    app.update(cx, |app, cx| {
        app.busy = false;
        app.transcript.abandon_reply();
        app.execution.stop();
        app.tick_auto_fix(cx);
    });
    assert_eq!(paused(&app, cx), Some(Pause::Stopped));
    app.update(cx, |app, cx| {
        app.open_session_details(cx);
        app.git_activity.changes = 1;
        app.git_panel.update(cx, |panel, cx| {
            panel.show_branch_pull_for_test("feat", Some(pull("OPEN")), cx)
        });
    });
    draw(cx);
    assert!(cx.debug_bounds("sess-auto-fix").is_some());
    click("sess-auto-fix-switch", cx);
    assert_eq!(paused(&app, cx), None);
    app.read_with(cx, |app, _| assert_eq!(app.auto_fix.store.pulls[URL].tries, 0));
    click("sess-auto-fix-switch", cx);
    app.read_with(cx, |app, _| assert!(!app.auto_fix.store.pulls[URL].on));
}

#[gpui::test]
fn a_fix_reaches_a_chat_in_the_background(cx: &mut gpui::TestAppContext) {
    let fake = FakePi::new();
    let (app, cx) = open(&fake, cx);
    turn_on(&app, cx);
    app.update(cx, |app, _| app.park_active_session());
    apply(&app, reading("one", "feat"), cx);
    assert_eq!(state(&app, cx), Some(State::Fixing));
    assert!(fake.got("Rename this"));
    app.update(cx, |app, cx| {
        assert_eq!(app.current_session_path, None, "the screen did not change");
        assert!(app.lives[&fake.session()].busy);
        app.tick_auto_fix(cx);
        let parked = app.lives.get_mut(&fake.session()).unwrap();
        parked.busy = false;
        parked.execution.fail();
        app.tick_auto_fix(cx);
    });
    assert_eq!(paused(&app, cx), Some(Pause::Failed));
}

#[gpui::test]
fn a_fix_starts_the_agent_of_a_closed_chat(cx: &mut gpui::TestAppContext) {
    let fake = FakePi::new();
    let (app, cx) = open(&fake, cx);
    turn_on(&app, cx);
    app.update(cx, |app, cx| {
        app.drop_client();
        app.current_session_path = None;
        let client = fake.spawn();
        load_session(&client, &fake.session()).expect("the chat loads");
        let watch = app.auto_fix.store.pulls[URL].clone();
        let woken = Woken {
            pi: remote_ui::LocalPi::for_test(client),
            messages: None,
            mcp_stamp: 0,
        };
        assert!(app.prompt_chat(&watch, "Fix the build".into(), Some(woken), cx));
        assert!(app.lives[&fake.session()].busy);
    });
    assert!(fake.got("switch_session") && fake.got("Fix the build"));
}

#[test]
fn a_chat_that_does_not_load_is_never_prompted() {
    let refused = FakePi::answering(r#""success":false,"error":"no such session""#);
    let error = load_session(&refused.spawn(), &refused.session()).unwrap_err();
    assert_eq!(error, "no such session");
    let cancelled = FakePi::answering(r#""success":true,"data":{"cancelled":true}"#);
    assert!(load_session(&cancelled.spawn(), &cancelled.session()).is_err());
}

#[gpui::test]
fn it_ends_with_the_pull_request(cx: &mut gpui::TestAppContext) {
    let fake = FakePi::new();
    let (app, cx) = open(&fake, cx);
    turn_on(&app, cx);
    let mut merged = reading("one", "feat");
    (merged.now.open, merged.now.merged) = (false, true);
    apply(&app, merged, cx);
    app.read_with(cx, |app, _| assert!(app.auto_fix.store.pulls.is_empty()));
}
