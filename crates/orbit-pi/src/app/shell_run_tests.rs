//! `!command`: what is sent, what the strip and the row show, and what the
//! rest of the app may do while a command runs.
#![cfg(unix)]

use super::*;
use crate::theme::{Theme, ThemeId};
use std::os::unix::fs::PermissionsExt as _;

/// A pi that answers `bash` the way 1.11 does. A command holding `wait` runs
/// until `abort_bash`; one holding `refuse` fails.
struct FakePi {
    dir: tempfile::TempDir,
}

impl FakePi {
    fn start() -> Self {
        let dir = tempfile::tempdir().expect("fake-pi dir");
        let script = format!(
            r#"#!/bin/sh
emit() {{ printf '%s\n' "$1"; }}
while IFS= read -r line; do
  printf '%s\n' "$line" >> '{log}'
  id=$(printf '%s' "$line" | sed -n 's/.*"id":"\([^"]*\)".*/\1/p')
  case "$line" in
    *'"type":"bash"'*)
      emit "{{\"type\":\"bash_execution_update\",\"id\":\"other\",\"delta\":\"not mine\"}}"
      emit "{{\"type\":\"bash_execution_update\",\"id\":\"$id\",\"delta\":\"one\\ntwo\\n\"}}"
      case "$line" in
        *wait*) running=$id ;;
        *refuse*) emit "{{\"type\":\"response\",\"id\":\"$id\",\"command\":\"bash\",\"success\":false,\"error\":\"no shell\"}}" ;;
        *) emit "{{\"type\":\"response\",\"id\":\"$id\",\"command\":\"bash\",\"success\":true,\"data\":{{\"output\":\"one\\ntwo\\n\",\"exitCode\":3,\"cancelled\":false,\"truncated\":false}}}}" ;;
      esac
      ;;
    *'"type":"abort_bash"'*)
      emit "{{\"type\":\"response\",\"id\":\"$running\",\"command\":\"bash\",\"success\":true,\"data\":{{\"output\":\"one\\ntwo\\n\",\"cancelled\":true,\"truncated\":false}}}}"
      emit "{{\"type\":\"response\",\"id\":\"$id\",\"command\":\"abort_bash\",\"success\":true}}"
      ;;
  esac
done
"#,
            log = dir.path().join("log").display()
        );
        let bin = dir.path().join("fake-pi");
        std::fs::write(&bin, script).expect("write fake pi");
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        Self { dir }
    }

    fn sent(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("log")).unwrap_or_default()
    }

    fn adopt(&self, app: &mut OrbitApp) {
        let bin = self.dir.path().join("fake-pi");
        app.adopt_client(
            PiClient::spawn_with_bin(bin.to_str().unwrap(), self.dir.path(), None)
                .expect("spawn fake pi"),
        );
    }
}

fn test_app(cx: &mut gpui::TestAppContext) -> (Entity<OrbitApp>, FakePi) {
    let fake = FakePi::start();
    let app = cx.update(|cx| {
        cx.set_global(Theme::for_id(ThemeId::Orbit));
        cx.new(OrbitApp::new)
    });
    cx.update(|cx| app.update(cx, |app, _| fake.adopt(app)));
    (app, fake)
}

fn pump_until(
    app: &Entity<OrbitApp>,
    cx: &mut gpui::TestAppContext,
    mut done: impl FnMut(&OrbitApp) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.tick(cx);
            app.tick_background(cx);
            done(app)
        })
    }) {
        assert!(Instant::now() < deadline, "the app never reached the state");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn typed(app: &mut OrbitApp, text: &str, cx: &mut Context<OrbitApp>) {
    app.input.update(cx, |input, cx| input.set_text(text, cx));
    app.submit_typed(text.to_string(), SendMode::FollowUp, cx);
}

#[test]
fn only_text_that_starts_with_a_mark_is_a_command() {
    let parsed = |text| ShellCommand::parse(text).map(|shell| (shell.command, shell.excluded));
    assert_eq!(parsed("!ls -la"), Some(("ls -la".into(), false)));
    assert_eq!(parsed("  ! ls\npwd "), Some(("ls\npwd".into(), false)));
    assert_eq!(parsed("!!env"), Some(("env".into(), true)));
    for text in ["", "!", "!!", "! ", "hello!", "run !ls"] {
        assert_eq!(parsed(text), None, "{text:?}");
    }
}

#[test]
fn live_output_keeps_its_end() {
    let mut text = "é".repeat(10);
    keep_tail(&mut text, 5);
    assert_eq!(text, "éé");
    assert_eq!(tail_lines("1\n2\n3\n4\n5\n6\n7\n8\n\n"), "3\n4\n5\n6\n7\n8");
}

#[gpui::test]
fn a_finished_command_becomes_a_row_with_its_result(cx: &mut gpui::TestAppContext) {
    let (app, fake) = test_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            typed(app, "!make test", cx);
            assert!(app.shell.is_running());
            assert!(app.input.read(cx).text().is_empty());
            assert!(!app.is_running(), "the agent has nothing to do with it");
        })
    });
    pump_until(&app, cx, |app| !app.shell.is_running());
    let sent = fake.sent();
    assert!(sent.contains(r#""command":"make test""#), "{sent}");
    assert!(!sent.contains("excludeFromContext"), "{sent}");
    assert!(!sent.contains(r#""type":"prompt""#), "{sent}");
    cx.update(|cx| {
        let transcript = &app.read(cx).transcript;
        assert_eq!(transcript.message_count(), 1);
        assert_eq!(transcript.find_messages("make test"), [0]);
        assert_eq!(transcript.find_messages("two"), [0]);
        let export = transcript.export_visible_markdown(Default::default()).unwrap();
        assert!(export.contains("make test") && export.contains("[Exit code 3.]"), "{export}");
    });
}

#[gpui::test]
fn a_private_command_is_kept_from_the_model(cx: &mut gpui::TestAppContext) {
    let (app, fake) = test_app(cx);
    cx.update(|cx| app.update(cx, |app, cx| typed(app, "!!env", cx)));
    pump_until(&app, cx, |app| !app.shell.is_running());
    assert!(fake.sent().contains(r#""excludeFromContext":true"#), "{}", fake.sent());
}

#[gpui::test]
fn a_result_waits_for_the_run_pi_is_streaming(cx: &mut gpui::TestAppContext) {
    let (app, _fake) = test_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.busy = true;
            app.execution.start();
            typed(app, "!ls", cx);
        })
    });
    pump_until(&app, cx, |app| !app.shell.is_running());
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            assert!(app.transcript.is_empty(), "pi has not stored it yet");
            app.on_shell_event(&Event::AgentSettled { aborted: false }, cx);
            assert_eq!(app.transcript.message_count(), 1);
        })
    });
}

#[gpui::test]
fn stopping_the_command_leaves_the_agent_running(cx: &mut gpui::TestAppContext) {
    let (app, fake) = test_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            typed(app, "!wait", cx);
            typed(app, "!second", cx);
            assert_eq!(app.input.read(cx).text(), "!second", "one at a time");
        })
    });
    pump_until(&app, cx, |app| {
        app.shell.run.as_ref().is_some_and(|run| !run.output.is_empty())
    });
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            assert_eq!(
                app.shell.run.as_ref().unwrap().output,
                "one\ntwo\n",
                "another command's output is not shown"
            );
            assert!(!app.can_reuse_session(), "a new task must not stop it");
            app.clone_session(cx);
            assert!(app.stop_shell(cx));
            assert!(!app.stop_shell(cx), "the next Escape reaches the agent");
        })
    });
    pump_until(&app, cx, |app| !app.shell.is_running());
    let sent = fake.sent();
    assert!(!sent.contains(r#""type":"abort""#), "{sent}");
    assert!(!sent.contains(r#""type":"clone""#), "{sent}");
    assert!(!sent.contains("second"), "{sent}");
    cx.update(|cx| {
        let export = app
            .read(cx)
            .transcript
            .export_visible_markdown(Default::default())
            .unwrap();
        assert!(export.contains("[Stopped before it finished.]"), "{export}");
    });
}

#[gpui::test]
fn a_refused_command_goes_back_to_the_composer(cx: &mut gpui::TestAppContext) {
    let (app, _fake) = test_app(cx);
    cx.update(|cx| app.update(cx, |app, cx| typed(app, "!!refuse", cx)));
    pump_until(&app, cx, |app| !app.shell.is_running());
    cx.update(|cx| {
        let app = app.read(cx);
        assert_eq!(app.input.read(cx).text(), "!!refuse");
        assert!(app.error.as_ref().is_some_and(|error| error.contains("no shell")));
        assert!(app.transcript.is_empty());
    });
}

#[gpui::test]
fn a_command_finishes_in_the_session_it_was_started_in(cx: &mut gpui::TestAppContext) {
    let (app, fake) = test_app(cx);
    let path = fake.dir.path().join("session.jsonl");
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.current_session_path = Some(path.clone());
            typed(app, "!wait", cx);
            app.park_active_session();
            assert!(!app.shell.is_running(), "it left with its session");
            let parked = &app.lives[&path];
            assert!(!parked.busy && parked.has_live_work(), "kept, though the agent is idle");
            parked.client.send(CommandBody::AbortBash).unwrap();
        })
    });
    pump_until(&app, cx, |app| !app.lives[&path].has_live_work());
    cx.update(|cx| {
        let app = app.read(cx);
        assert_eq!(app.lives[&path].transcript.message_count(), 1);
        assert!(app.transcript.is_empty());
    });
}

#[gpui::test]
fn text_orbit_sends_itself_never_runs_as_a_command(cx: &mut gpui::TestAppContext) {
    let (app, fake) = test_app(cx);
    cx.update(|cx| app.update(cx, |app, cx| app.submit("!rm -rf build".into(), cx)));
    pump_until(&app, cx, |_| fake.sent().contains("rm -rf"));
    let sent = fake.sent();
    assert!(sent.contains(r#""type":"prompt""#) && !sent.contains(r#""type":"bash""#), "{sent}");
}

#[gpui::test]
fn the_composer_says_what_a_command_will_do(cx: &mut gpui::TestAppContext) {
    let fake = FakePi::start();
    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let (app, cx) = cx.add_window_view(|_, cx| OrbitApp::new(cx));
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            for dependency in &mut app.deps {
                dependency.installed = true;
            }
            app.setup_open = false;
            fake.adopt(app);
            app.input.update(cx, |input, cx| input.set_text("!wait", cx));
        })
    });
    let viewport = cx.update(|window, _| window.viewport_size());
    let draw = |cx: &mut gpui::VisualTestContext| {
        for _ in 0..2 {
            let _ = cx.draw(point(px(0.), px(0.)), viewport, |_, _| {
                app.clone().into_element()
            });
        }
    };
    draw(cx);
    assert!(cx.debug_bounds("shell-hint").is_some());
    let send = cx.debug_bounds("send-btn").expect("send button").center();
    cx.simulate_click(send, gpui::Modifiers::none());
    draw(cx);
    assert!(cx.debug_bounds("shell-hint").is_none());
    assert!(cx.debug_bounds("shell-run").is_some());
    let stop = cx.debug_bounds("shell-stop").expect("stop button").center();
    cx.simulate_click(stop, gpui::Modifiers::none());
    let deadline = Instant::now() + Duration::from_secs(5);
    while cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.tick(cx);
            app.shell.is_running()
        })
    }) {
        assert!(Instant::now() < deadline, "Stop never ended the command");
        std::thread::sleep(Duration::from_millis(10));
    }
    draw(cx);
    draw(cx);
    assert!(cx.debug_bounds("shell-run").is_none());
    assert!(cx.debug_bounds("shell-row-0").is_some(), "the result is in the transcript");
}

/// Reloading models or credentials restarts pi, which would end the command.
#[gpui::test]
fn a_restart_waits_for_the_command_and_an_mcp_change_follows_it(cx: &mut gpui::TestAppContext) {
    let (app, fake) = test_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.current_session_path = Some(fake.dir.path().join("session.jsonl"));
            typed(app, "!wait", cx);
            // The catalog update may also have begun before the command did.
            app.restart_pi_for_catalog(cx);
            app.provider_apply_credentials(cx);
            app.models_refresh(cx);
            assert!(!app.models_refreshing);
            assert!(app.client.is_some() && app.shell.is_running(), "pi was not replaced");
            assert!(app.current_session_path.is_some());
            let refusal = tr!("shell.stop_first");
            assert!(app.toasts.items().iter().any(|toast| toast.title == refusal));

            app.mcp_apply_at = Some(Instant::now());
            app.tick_mcp(cx);
            assert!(app.mcp_apply_pending && app.mcp_apply_at.is_none(), "put off");
            app.client.as_ref().unwrap().send(CommandBody::AbortBash).unwrap();
        })
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while cx.update(|cx| app.read(cx).shell.is_running()) {
        assert!(Instant::now() < deadline, "the command never ended");
        std::thread::sleep(Duration::from_millis(10));
        // Only the events: a full heartbeat would also run the apply.
        cx.update(|cx| {
            app.update(cx, |app, cx| {
                for event in app.client.as_ref().unwrap().drain_events() {
                    app.on_shell_event(&event, cx);
                }
            })
        });
    }
    cx.update(|cx| assert!(app.read(cx).mcp_apply_at.is_some(), "due once it ended"));
}
