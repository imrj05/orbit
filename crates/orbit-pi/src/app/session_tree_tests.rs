//! The session tree, linked tasks, HTML export and cycling, against a pi that
//! answers in 1.11's shapes.
#![cfg(unix)]

use super::*;
use crate::theme::{Theme, ThemeId};
use std::os::unix::fs::PermissionsExt as _;

/// One pixel.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

struct FakePi {
    dir: tempfile::TempDir,
}

impl FakePi {
    /// `cycled` is the data the thinking cycle answers with.
    fn start(cycled: &str) -> Self {
        let dir = tempfile::tempdir().expect("fake-pi dir");
        let entries = serde_json::json!({
            "entries": [
                {"type": "message", "id": "u1", "parentId": null, "message": {"role": "user", "content": "start"}},
                {"type": "message", "id": "a1", "parentId": "u1", "message": {"role": "assistant", "content": []}},
                {"type": "message", "id": "u2", "parentId": "a1", "message": {"role": "user", "content": "try A"}},
                {"type": "message", "id": "a2", "parentId": "u2", "message": {"role": "assistant", "content": []}},
                {"type": "message", "id": "u3", "parentId": "a1", "message": {"role": "user", "content": [
                    {"type": "text", "text": "try B:\n    let b = 1;"},
                    {"type": "image", "mimeType": "image/png", "data": PNG}
                ]}},
            ],
            "leafId": "a1"
        });
        let messages = serde_json::json!({"messages": [{"role": "user", "content": "moved here"}]});
        for (name, data) in [("entries", entries), ("messages", messages)] {
            std::fs::write(dir.path().join(name), data.to_string()).unwrap();
        }
        std::fs::write(dir.path().join("cycled"), cycled).unwrap();
        let script = format!(
            r#"#!/bin/sh
cd '{dir}'
ok() {{ printf '{{"type":"response","id":"%s","command":"%s","success":true,"data":%s}}\n' "$id" "$1" "$2"; }}
while IFS= read -r line; do
  printf '%s\n' "$line" >> log
  id=$(printf '%s' "$line" | sed -n 's/.*"id":"\([^"]*\)".*/\1/p')
  case "$line" in
    *'"type":"get_entries"'*) ok get_entries "$(cat entries)" ;;
    *'"type":"get_messages"'*) ok get_messages "$(cat messages)" ;;
    *'"type":"prompt"'*) ok prompt '{{"disposition":"handled"}}' ;;
    *'"type":"set_model"'*)
      # Like pi: a new model starts at the level in the settings.
      printf '%s' "$line" | sed -n 's/.*"modelId":"\([^"]*\)".*/\1/p' > model
      echo high > level
      ok set_model '{{}}' ;;
    *'"type":"set_thinking_level"'*)
      printf '%s' "$line" | sed -n 's/.*"level":"\([^"]*\)".*/\1/p' > level
      ok set_thinking_level null ;;
    *'"type":"get_state"'*)
      [ -f level ] && ok get_state "{{\"model\":{{\"id\":\"$(cat model)\",\"provider\":\"$(cat provider)\"}},\"thinkingLevel\":\"$(cat level)\"}}" ;;
    *'"type":"cycle_thinking_level"'*) ok cycle_thinking_level "$(cat cycled)" ;;
    *'"type":"export_html"'*)
      out=$(printf '%s' "$line" | sed -n 's/.*"outputPath":"\([^"]*\)".*/\1/p')
      printf '<html>session</html>' > "$out"
      ok export_html "{{\"path\":\"$out\"}}"
      ;;
  esac
done
"#,
            dir = dir.path().display()
        );
        let bin = dir.path().join("fake-pi");
        std::fs::write(&bin, script).expect("write fake pi");
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        Self { dir }
    }

    fn sent(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("log")).unwrap_or_default()
    }
}

fn app_on(fake: &FakePi, cx: &mut gpui::TestAppContext) -> Entity<OrbitApp> {
    cx.update(|cx| {
        cx.set_global(Theme::for_id(ThemeId::Orbit));
        let app = cx.new(OrbitApp::new);
        app.update(cx, |app, _| {
            let bin = fake.dir.path().join("fake-pi");
            app.adopt_client(
                PiClient::spawn_with_bin(bin.to_str().unwrap(), fake.dir.path(), None)
                    .expect("spawn fake pi"),
            );
            app.transcript.load_from(&serde_json::json!({
                "messages": [{"role": "user", "content": "start"}]
            }));
            app.current_session_path = Some(fake.dir.path().join("session.jsonl"));
        });
        app
    })
}

fn pump_until(
    app: &Entity<OrbitApp>,
    cx: &mut gpui::VisualTestContext,
    mut done: impl FnMut(&OrbitApp) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.tick(cx);
            done(app)
        })
    }) {
        assert!(Instant::now() < deadline, "the app never reached the state");
        std::thread::sleep(Duration::from_millis(10));
        cx.run_until_parked();
    }
}

fn commands(app: &mut OrbitApp, names: &[&str], cx: &mut Context<OrbitApp>) {
    let commands: Vec<_> = names
        .iter()
        .map(|name| serde_json::json!({"name": name, "source": "extension"}))
        .collect();
    let data = serde_json::json!({ "commands": commands });
    app.on_response("get_commands", true, Some(&data), None, "c", &mut false, cx);
}

#[gpui::test]
fn choosing_a_turn_moves_the_session_and_reloads_it(cx: &mut gpui::TestAppContext) {
    let fake = FakePi::start("null");
    let app = app_on(&fake, cx);
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.open_session_tree(window, cx);
            assert!(app.rewind_picker.is_none(), "pi cannot move without the extension");
            commands(app, &["review", GO_TO_COMMAND], cx);
            assert!(app.can_open_tree());
            assert!(app.slash_commands.iter().all(|command| command.name != GO_TO_COMMAND));
            app.open_session_tree(window, cx);
            assert!(app.rewind_picker.is_some());
        })
    });
    pump_until(&app, cx, |app| app.tree_fetch_id.is_none());
    cx.update(|window, cx| {
        let picker = app.read(cx).rewind_picker.clone().unwrap();
        assert_eq!(picker.read(cx).highlighted_entry().as_deref(), Some("a1"));
        picker.update(cx, |picker, cx| picker.step_for_test(1, cx));
        picker.update(cx, |picker, cx| picker.confirm_for_test(window, cx));
        assert!(app.read(cx).rewind_picker.is_none());
    });
    pump_until(&app, cx, |app| app.transcript.find_messages("moved here") == [0]);
    assert!(fake.sent().contains("/orbit-go-to a2"), "{}", fake.sent());
    cx.update(|_, cx| assert!(app.read(cx).input.read(cx).text().is_empty()));
}

#[gpui::test]
fn an_unanswered_prompt_returns_to_the_composer(cx: &mut gpui::TestAppContext) {
    let fake = FakePi::start("null");
    let app = app_on(&fake, cx);
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            commands(app, &[GO_TO_COMMAND], cx);
            app.open_session_tree(window, cx);
        })
    });
    pump_until(&app, cx, |app| app.tree_fetch_id.is_none());
    cx.update(|_, cx| app.update(cx, |app, cx| app.go_to_tree_turn("u3".into(), cx)));
    pump_until(&app, cx, |app| app.transcript.find_messages("moved here") == [0]);
    cx.update(|_, cx| {
        let app = app.read(cx);
        assert_eq!(app.input.read(cx).text(), "try B:\n    let b = 1;", "as it was written");
        assert_eq!(app.attachments.len(), 1, "with its image");
        assert_eq!(app.attachments[0].data, PNG);
    });
}

#[gpui::test]
fn the_tree_stays_shut_during_a_run_and_the_current_turn_does_nothing(
    cx: &mut gpui::TestAppContext,
) {
    let fake = FakePi::start("null");
    let app = app_on(&fake, cx);
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            commands(app, &[GO_TO_COMMAND], cx);
            app.busy = true;
            app.open_session_tree(window, cx);
            assert!(app.rewind_picker.is_none());
            app.busy = false;
            app.open_session_tree(window, cx);
        })
    });
    pump_until(&app, cx, |app| app.tree_fetch_id.is_none());
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.go_to_tree_turn("a1".into(), cx);
            assert!(app.tree_move.is_none());
        })
    });
}

#[gpui::test]
fn a_session_resumed_from_the_background_keeps_its_tree(cx: &mut gpui::TestAppContext) {
    let fake = FakePi::start("null");
    let app = app_on(&fake, cx);
    let path = fake.dir.path().join("session.jsonl");
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            commands(app, &[GO_TO_COMMAND], cx);
            app.park_active_session();
            app.lives.get_mut(&path).unwrap().mcp_stamp =
                app.mcp.fingerprint_for(Some(fake.dir.path()));
            app.tree_moves = false;
            let session = SessionInfo {
                path: path.clone(),
                id: "s".into(),
                cwd: fake.dir.path().to_path_buf(),
                title: String::new(),
                first_message: String::new(),
                modified: std::time::SystemTime::now(),
            };
            app.on_open_session(session, cx);
            assert!(app.lives.is_empty(), "resumed, not started again");
            assert!(app.can_open_tree());
        })
    });
}

#[gpui::test]
fn a_linked_task_names_its_parent_once(cx: &mut gpui::TestAppContext) {
    let fake = FakePi::start("null");
    let app = app_on(&fake, cx);
    let parent = fake.dir.path().join("session.jsonl");
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.new_linked_task(window, cx);
            assert!(app.new_task_request.is_some());
            assert!(app.new_task_parent.is_none());
            // The next plain task must not inherit it.
            app.new_task_request = None;
            app.on_new_session(&crate::NewSession, window, cx);
        })
    });
    pump_until(&app, cx, |_| fake.sent().matches("new_session").count() == 2);
    let sent = fake.sent();
    assert_eq!(
        sent.matches(&format!(r#""parentSession":"{}""#, parent.display())).count(),
        1,
        "{sent}"
    );
}

#[gpui::test]
fn the_parent_session_opens_from_the_header(cx: &mut gpui::TestAppContext) {
    let fake = FakePi::start("null");
    let app = app_on(&fake, cx);
    let dir = fake.dir.path();
    let (child, parent) = (dir.join("session.jsonl"), dir.join("parent.jsonl"));
    let header = |id: &str| serde_json::json!({"type": "session", "id": id, "cwd": dir});
    let mut linked = header("child");
    linked["parentSession"] = parent.to_string_lossy().into();
    std::fs::write(&child, format!("{linked}\n")).unwrap();
    let prompt = serde_json::json!({
        "type": "message", "id": "u1", "parentId": null,
        "message": {"role": "user", "content": "where it began"}
    });
    std::fs::write(&parent, format!("{}\n{prompt}\n", header("parent"))).unwrap();
    let cx = cx.add_empty_window();
    cx.update(|_, cx| app.update(cx, |app, cx| app.open_parent_session(cx)));
    pump_until(&app, cx, |app| app.current_session_path.as_ref() == Some(&parent));
}

#[gpui::test]
fn html_is_saved_without_replacing_a_file(cx: &mut gpui::TestAppContext) {
    let fake = FakePi::start("null");
    let app = app_on(&fake, cx);
    let saved = fake.dir.path().join("saved.html");
    let cx = cx.add_empty_window();
    cx.update(|_, cx| app.update(cx, |app, cx| app.request_html_export(saved.clone(), cx)));
    pump_until(&app, cx, |_| {
        std::fs::read_to_string(&saved).is_ok_and(|page| page == "<html>session</html>")
    });
    std::fs::write(&saved, "mine").unwrap();
    let toasts = cx.update(|_, cx| app.read(cx).toasts.len());
    cx.update(|_, cx| app.update(cx, |app, cx| app.request_html_export(saved.clone(), cx)));
    pump_until(&app, cx, |app| app.html_exports.is_empty() && app.toasts.len() > toasts);
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), "mine");
    // A second export does not cancel the one pi is still writing.
    let both = ["first.html", "second.html"].map(|name| fake.dir.path().join(name));
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            both.iter().for_each(|path| app.request_html_export(path.clone(), cx));
            assert_eq!(app.html_exports.len(), 2);
        })
    });
    pump_until(&app, cx, |_| {
        both.iter().all(|path| {
            std::fs::read_to_string(path).is_ok_and(|page| page == "<html>session</html>")
        })
    });
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            app.remote = Some(
                serde_json::from_value(
                    serde_json::json!({"name": "box", "ssh": "box", "dir": "/srv"}),
                )
                .unwrap(),
            );
            assert!(!app.has_local_session(), "the page would land on the server");
        })
    });
}

#[gpui::test]
fn cycling_thinking_rereads_the_state_or_says_there_is_nothing_else(cx: &mut gpui::TestAppContext) {
    for (cycled, rereads) in [(r#"{"model":{},"level":"high"}"#, true), ("null", false)] {
        let fake = FakePi::start(cycled);
        let app = app_on(&fake, cx);
        let cx = cx.add_empty_window();
        cx.update(|window, cx| {
            app.update(cx, |app, cx| {
                app.on_cycle_model(&crate::CycleModel, window, cx);
                app.on_cycle_thinking(&crate::CycleThinking, window, cx);
                app.available_thinking_levels = vec!["off".into(), "high".into()];
                app.on_cycle_thinking(&crate::CycleThinking, window, cx);
                assert!(app.toasts.is_empty());
            })
        });
        if rereads {
            pump_until(&app, cx, |_| fake.sent().contains(r#""type":"get_state""#));
        } else {
            pump_until(&app, cx, |app| !app.toasts.is_empty());
            assert!(!fake.sent().contains(r#""type":"get_state""#));
        }
        assert!(!fake.sent().contains(r#""type":"set_model""#), "no models are known");
        assert_eq!(fake.sent().matches("cycle_thinking_level").count(), 1);
    }
}

/// Until the new branch is on screen, a prompt would join a branch the chat
/// does not show.
#[gpui::test]
fn a_move_holds_sends_until_its_history_is_read(cx: &mut gpui::TestAppContext) {
    let fake = FakePi::start("null");
    let app = app_on(&fake, cx);
    let cx = cx.add_empty_window();
    let send = |app: &mut OrbitApp, cx: &mut Context<OrbitApp>| {
        app.input.update(cx, |input, cx| input.set_text("next", cx));
        app.submit_typed("next".into(), SendMode::FollowUp, cx);
        app.input.read(cx).text()
    };
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            commands(app, &[GO_TO_COMMAND], cx);
            app.open_session_tree(window, cx);
        })
    });
    pump_until(&app, cx, |app| app.tree_fetch_id.is_none());
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.go_to_tree_turn("a2".into(), cx);
            assert_eq!(send(app, cx), "next", "the draft stays");
            // pi answered the move; its history is still on the way.
            let id = app.tree_move.as_ref().unwrap().request_id.clone();
            app.on_tree_move_response(&id, true, cx);
            assert_eq!(send(app, cx), "next");
            assert!(!app.busy);
            let waiting = tr!("session_tree.in_progress");
            assert!(app.toasts.items().iter().any(|toast| toast.title == waiting));
        })
    });
    pump_until(&app, cx, |app| app.tree_move.is_none());
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            assert_eq!(app.transcript.find_messages("moved here"), [0]);
            assert_eq!(send(app, cx), "", "sent");
        })
    });
}

#[gpui::test]
fn the_next_model_is_one_the_picker_shows(cx: &mut gpui::TestAppContext) {
    // The hide-list is shared by the whole process.
    const PROVIDER: &str = "cycle-test";
    let fake = FakePi::start("null");
    let app = app_on(&fake, cx);
    let cx = cx.add_empty_window();
    crate::hidden_models::set(PROVIDER, "b", true);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            let model = |id: &str| ModelEntry {
                id: id.into(),
                name: id.to_uppercase(),
                provider: PROVIDER.into(),
                context_window: None,
                thinking_levels: Vec::new(),
            };
            app.available_models = ["a", "b", "c"].map(model).into();
            app.model_provider = PROVIDER.into();
            app.model_id = "a".into();
            app.on_cycle_model(&crate::CycleModel, window, cx);
            assert_eq!((app.model_id.as_str(), app.model_label.as_str()), ("c", "C"));
            app.on_cycle_model(&crate::CycleModel, window, cx);
            assert_eq!(app.model_id, "a", "a second press steps on, and wraps");
            assert!(app.toasts.is_empty());
            app.available_models.truncate(2);
            app.on_cycle_model(&crate::CycleModel, window, cx);
            assert_eq!(app.model_id, "a");
            assert_eq!(app.toasts.len(), 1, "there is no other one");
        })
    });
    crate::hidden_models::set(PROVIDER, "b", false);
    pump_until(&app, cx, |_| fake.sent().matches(r#""type":"set_model""#).count() == 2);
    assert!(!fake.sent().contains(r#""modelId":"b""#), "{}", fake.sent());
}

/// pi starts every switch at the level in its settings, so without this a
/// model never comes back the way it was left.
#[gpui::test]
fn a_model_comes_back_at_the_level_last_used_on_it(cx: &mut gpui::TestAppContext) {
    // The store is shared by the whole process.
    const PROVIDER: &str = "level-test";
    let fake = FakePi::start("null");
    std::fs::write(fake.dir.path().join("provider"), PROVIDER).unwrap();
    let app = app_on(&fake, cx);
    let cx = cx.add_empty_window();
    let switch = |id: &str, level: &str, cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            app.update(cx, |app, cx| app.set_model(id.into(), PROVIDER.into(), cx));
        });
        pump_until(&app, cx, |app| {
            app.model_switch.is_none() && app.model_id == id && app.thinking_label == level
        });
    };
    let pick = |level: &str, cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| {
            app.update(cx, |app, cx| app.set_thinking_level(level.into(), cx));
        });
        pump_until(&app, cx, |app| app.thinking_label == level);
    };
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            let model = |id: &str| ModelEntry {
                id: id.into(),
                name: id.to_uppercase(),
                provider: PROVIDER.into(),
                context_window: None,
                thinking_levels: ["off", "low", "medium", "high"].map(String::from).into(),
            };
            app.available_models = ["a", "b", "c"].map(model).into();
            app.available_thinking_levels = app.available_models[0].thinking_levels.clone();
            app.session_default = crate::session_defaults::SessionDefault {
                provider: Some(PROVIDER.into()),
                model_id: Some("c".into()),
                thinking: Some("medium".into()),
            };
        })
    });

    switch("a", "high", cx);
    pick("low", cx);
    switch("b", "high", cx);
    switch("a", "low", cx);
    // Picking the model that is already active keeps its level too.
    switch("a", "low", cx);
    // Never used: Orbit's default for the default model.
    switch("c", "medium", cx);

    // Sending counts as using the level, also when it was not picked here.
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.input.update(cx, |input, cx| input.set_text("hi", cx));
            app.submit_typed("hi".into(), SendMode::FollowUp, cx);
        })
    });
    assert_eq!(crate::last_thinking::last(PROVIDER, "c").as_deref(), Some("medium"));

    // A quick second switch must not get the first one's level, nor record it.
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.set_model("a".into(), PROVIDER.into(), cx);
            app.set_model("b".into(), PROVIDER.into(), cx);
            app.note_thinking_used();
        })
    });
    pump_until(&app, cx, |app| app.model_switch.is_none());
    cx.update(|_, cx| {
        let app = app.read(cx);
        assert_eq!((app.model_id.as_str(), app.thinking_label.as_str()), ("b", "high"));
    });
    assert_eq!(crate::last_thinking::last(PROVIDER, "b"), None);

    // A level chosen while a switch is under way is for the new model, and what
    // was last used on it no longer comes back on top.
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.set_model("a".into(), PROVIDER.into(), cx);
            assert_eq!(app.model_switch.as_ref().unwrap().level.as_deref(), Some("low"));
            app.on_cycle_thinking(&crate::CycleThinking, window, cx);
            assert_eq!(app.model_switch.as_ref().unwrap().level, None);
            app.note_thinking_picked("medium");
        })
    });
    pump_until(&app, cx, |app| app.model_switch.is_none());
    assert_eq!(crate::last_thinking::last(PROVIDER, "a").as_deref(), Some("medium"));
    assert_eq!(crate::last_thinking::last(PROVIDER, "b"), None);

    // A level the model no longer has is left to pi.
    cx.update(|_, cx| {
        app.update(cx, |app, _| app.available_models[0].thinking_levels = vec!["high".into()]);
    });
    switch("a", "high", cx);
}
