//! Remote (SSH) sessions in the app: the picker rows, and the local-disk
//! surfaces staying closed while the agent runs on another machine.

use super::*;
use crate::remote_hosts::RemoteHost;
use crate::theme::{Theme, ThemeId};

fn test_app(cx: &mut gpui::TestAppContext) -> Entity<OrbitApp> {
    cx.update(|cx| {
        cx.set_global(Theme::for_id(ThemeId::Orbit));
        cx.new(OrbitApp::new)
    })
}

fn host(name: &str) -> RemoteHost {
    RemoteHost {
        name: name.into(),
        ssh: format!("{name}.example"),
        user: None,
        port: None,
        dir: "/srv/app".into(),
        enabled: true,
        local_dir: None,
    }
}

fn saved_run(host: &RemoteHost) -> remote_ui::SupervisedRun {
    remote_ui::SupervisedRun {
        run_id: "run-42".into(),
        account: host.account_key(),
        workspace: host.dir.clone().into(),
        trust: false,
        path: Some("/sessions/current.jsonl".into()),
        session_id: Some("current".into()),
    }
}

#[gpui::test]
fn remote_recovery_restores_the_live_turn_queue_and_one_approval(cx: &mut gpui::TestAppContext) {
    let app = test_app(cx);
    cx.update(|cx| app.update(cx, |app, cx| {
        let host = host("vps");
        app.client = None;
        app.remote = Some(host.clone());
        app.remote_hosts = vec![host.clone()];
        app.supervised_run = Some(saved_run(&host));
        app.current_session_path = Some("/sessions/current.jsonl".into());
        app.default_model_armed = true;
        let recovered = orbit_rpc::client::RecoveredSession {
            state: serde_json::json!({"sessionFile":"/sessions/current.jsonl","sessionId":"current","isStreaming":false}),
            messages: serde_json::json!({"messages":[{"role":"user","content":"hello"}]}),
            turn: serde_json::json!({
                "active":true,"partial":{"role":"assistant","content":[{"type":"text","text":"partial"}]},
                "queue":{"steering":["now"],"followUp":["later"]},
                "requests":[{"method":"select","id":"decision","title":"[orbit-guard] edit","options":["Allow once","Deny"]}]
            }),
        };
        app.restore_remote_turn(recovered, cx);
        assert_eq!(app.transcript.message_count(), 2);
        assert!(app.transcript.is_streaming());
        assert!(app.busy && !app.default_model_armed);
        assert_eq!(app.queue.steering, ["now"]);
        assert_eq!(app.queue.follow_up, ["later"]);
        assert_eq!(app.approval.as_ref().unwrap().id, "decision");
        assert_eq!(app.execution.pending_request.as_ref().unwrap().id, "decision");
        assert!(app.remote_recovery.requests.is_empty());
        let stored = serde_json::to_string(&app.remote_recovery.runs).unwrap();
        assert!(stored.contains("run-42") && !stored.contains("hello") && !stored.contains("decision"));
        app.clear_remote_interactions();
        assert!(app.approval.is_none());
        app.forget_exited_run(cx);
        assert!(app.remote_recovery.runs.is_empty());
    }));
}

#[gpui::test]
fn remote_recovery_cancel_and_identity_change_never_launch_a_new_run(
    cx: &mut gpui::TestAppContext,
) {
    let first = test_app(cx);
    let path = workspace_store_dir().join("remote-runs.json");
    first.update(cx, |app, cx| {
        let host = host("vps");
        app.remote_hosts = vec![host.clone()];
        app.remote = Some(host.clone());
        let mut run = saved_run(&host);
        run.trust = app.project_trust_for(&run.workspace).is_trusted();
        app.current_session_path = run.path.clone();
        app.supervised_run = Some(run);
        app.remember_remote_run(
            &serde_json::json!({"sessionFile":"/sessions/current.jsonl","sessionId":"current"}),
            cx,
        );
    });
    cx.run_until_parked();
    drop(first);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let app = test_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            let host = host("vps");
            app.remote_hosts = vec![host.clone()];
            app.client = None;
            app.remote_recovery.runs = remote_recovery::load_runs(&path).unwrap();
            let run = app.remote_recovery.runs[0].clone();
            app.resume_remote_session_on(host, "/sessions/current.jsonl".into(), cx);
            assert!(app.remote_recovery.retrying());
            app.cancel_remote_reconnect(cx);
            assert!(!app.remote_recovery.retrying());
            assert!(app.remote_detached());
            app.supervised_run.as_mut().unwrap().trust = !run.trust;
            app.runtime_restart(cx);
            assert!(!app.remote_recovery.retrying());
            assert!(app.remote_detached());
            app.update_remote_session_hosts(vec![], cx);
            assert!(app.remote_recovery.runs.is_empty());
            app.runtime_start(cx);
            assert!(app.remote_detached() && !app.remote_recovery.retrying());
        })
    });
    cx.run_until_parked();
    assert!(!path.exists());
}

/// Hosts are a *where*, so they live in the Work in picker only; the
/// new-task folder picker lists folders and nothing else.
#[gpui::test]
fn hosts_are_offered_by_work_in_not_by_the_folder_picker(cx: &mut gpui::TestAppContext) {
    let app = test_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, _cx| {
            app.work_in_hosts = vec![host("a"), host("b")];
            app.sessions = vec![];
            app.workspaces = vec![];
            let folder = std::env::temp_dir();
            app.current_workspace = Some(folder.clone());
            let entries = app.workspace_entries();
            assert!(
                entries.iter().all(|entry| entry.path.is_dir()),
                "every folder-picker row is a local folder"
            );
            assert_eq!(entries.len(), 1, "no host rows among the folders");
        });
    });
}

#[gpui::test]
fn leaving_a_remote_session_clears_it_instead_of_parking(cx: &mut gpui::TestAppContext) {
    let app = test_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, _cx| {
            app.client = None;
            app.remote = Some(host("vps"));
            app.park_active_session();
            assert!(
                app.remote.is_none(),
                "remote state must not outlive the session"
            );
        });
    });
}

#[gpui::test]
fn remote_review_and_explorer_share_one_dock(cx: &mut gpui::TestAppContext) {
    let app = test_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.remote = Some(host("vps"));
            app.toggle_project_panel(cx);
            assert!(app.project_panel.read(cx).is_open());
            assert_eq!(
                app.project_panel.read(cx).remote_host(),
                app.remote.as_ref()
            );
            app.open_review(cx);
        });
    });
    // Review closes Explorer in its observer, after the update has returned.
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            assert!(app.sidepane.read(cx).is_open());
            assert!(!app.project_panel.read(cx).is_open());
            app.toggle_project_panel(cx);
            assert!(!app.sidepane.read(cx).is_open());
        });
    });
}

#[gpui::test]
fn remote_mentions_never_return_cached_local_paths(cx: &mut gpui::TestAppContext) {
    let app = test_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.current_workspace = std::env::current_dir().ok();
            app.mention_index = Some(std::sync::Arc::new(
                crate::mentions::MentionIndex::from_paths(vec!["local-only.rs".into()]),
            ));
            app.remote = Some(host("vps"));
            app.sync_explorer_target(cx);
            assert!(
                app.at_paths("", cx).is_empty(),
                "local paths are not on the host"
            );
        });
    });
}

#[gpui::test]
fn remote_completion_keeps_the_host_path_together(cx: &mut gpui::TestAppContext) {
    let app = test_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.remote = Some(host("vps"));
            for (path, expected) in [
                ("src/host.rs", "@src/host.rs "),
                ("src/Orbit's file.rs", "`src/Orbit's file.rs` "),
            ] {
                app.input.update(cx, |input, cx| input.set_text("@src", cx));
                app.commit_entry(AcEntry::File { path: path.into() }, cx);
                assert_eq!(app.input.read(cx).text(), expected);
            }
        });
    });
}

fn attached(name: &str) -> AttachedFile {
    AttachedFile {
        path: PathBuf::from("/Users/me/project").join(name),
        name: name.into(),
        size: 12,
        remote: None,
    }
}

/// A remote file is held for a destination/size confirmation; cancelling drops
/// it without uploading, and a prompt never folds an unuploaded local path.
#[gpui::test]
fn remote_file_attachments_are_confirmed_and_only_host_paths_are_sent(
    cx: &mut gpui::TestAppContext,
) {
    use super::confirm_ui::PendingConfirm;
    let app = test_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            let saved = host("vps");
            app.remote = Some(saved.clone());
            app.remote_hosts = vec![saved.clone()];
            app.push_file(attached("notes.md"), cx);
            assert_eq!(app.files.len(), 1);
            assert!(matches!(
                app.files[0].remote,
                Some(RemoteFileAttachment {
                    state: RemoteFileState::AwaitingConfirmation,
                    ..
                })
            ));
            let Some(PendingConfirm::UploadRemoteFiles {
                host,
                token,
                files,
                total,
            }) = &app.pending_confirm
            else {
                panic!("the destination and size are shown before transfer");
            };
            assert_eq!(host.name, "vps");
            assert!(token.starts_with("session-"));
            assert_eq!(files.len(), 1);
            assert_eq!(*total, 12);
            app.push_file(attached("other.txt"), cx);
            assert_eq!(app.files.len(), 2);
            let Some(PendingConfirm::UploadRemoteFiles { files, total, .. }) =
                &app.pending_confirm
            else {
                panic!("the batch grows in the same confirmation");
            };
            assert_eq!(files.len(), 2);
            assert_eq!(*total, 24);
            app.cancel_confirm(cx);
            assert!(app.files.is_empty(), "cancel leaves nothing queued");
            assert!(app.remote_upload_cancels.is_empty());

            // A local path that slipped into the tray cannot be folded while
            // the session is remote.
            app.files.push(attached("local.txt"));
            app.submit_as("read this".into(), SendMode::FollowUp, cx);
            assert_eq!(app.files.len(), 1, "the file stays in the tray");
            assert!(app.toasts.items().iter().any(|toast| {
                toast.title == tr!("remote_attachments.not_uploaded")
            }));

            // Only a completed upload contributes its host path to the prompt.
            app.files[0].remote = Some(RemoteFileAttachment {
                host: saved.clone(),
                upload_id: 1,
                token: "session-a".into(),
                host_path: Some("/home/u/.orbit-pi/attachments/session-a/notes.md".into()),
                state: RemoteFileState::Uploaded,
            });
            assert!(app.remote_files_block_reason().is_none());
            let folded = OrbitApp::fold_attached_files("read", &app.files, None);
            assert!(
                folded.contains("@/home/u/.orbit-pi/attachments/session-a/notes.md"),
                "{folded}"
            );
            assert!(!folded.contains("/Users/me/project"));

            app.files[0].remote = Some(RemoteFileAttachment {
                host: saved,
                upload_id: 1,
                token: "session-a".into(),
                host_path: None,
                state: RemoteFileState::Uploading,
            });
            assert!(app.remote_files_block_reason().is_some());
            let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            app.remote_upload_cancels.insert(1, cancel.clone());
            app.remove_attached_file(0, cx);
            assert!(cancel.load(std::sync::atomic::Ordering::Acquire));
            assert!(app.files.is_empty());
            assert!(app.remote_upload_cancels.is_empty());
        });
    });
}

/// The host is pinned to Supervised whatever this Mac's mode is, so the
/// menu that would change this Mac's mode stays shut while remote.
#[gpui::test]
fn the_access_menu_stays_shut_for_a_remote_session(cx: &mut gpui::TestAppContext) {
    let app = test_app(cx);
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.remote = Some(host("vps"));
            app.toggle_access_menu(window, cx);
            assert!(!app.access_menu_open, "remote: no mode menu");

            app.remote = None;
            app.toggle_access_menu(window, cx);
            assert!(app.access_menu_open, "local: the menu opens");
        });
    });
}

/// A remote pi starts in the New Task choice, keeps the live mode when an
/// existing session respawns, and otherwise starts in Build.
#[gpui::test]
fn a_remote_launch_carries_the_right_workflow_mode(cx: &mut gpui::TestAppContext) {
    let app = test_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, _| {
            app.remote = Some(host("vps"));
            app.session_id = None;
            app.workflow_pending = None;
            app.workflow_mode = WorkflowMode::Plan;
            assert_eq!(
                app.remote_launch_workflow(),
                Some(WorkflowMode::Build),
                "a new session never inherits the last session's mode"
            );
            app.workflow_pending = Some(WorkflowMode::Ask);
            assert_eq!(app.remote_launch_workflow(), Some(WorkflowMode::Ask));
            app.workflow_pending = None;
            app.session_id = Some("remote-1".into());
            assert_eq!(
                app.remote_launch_workflow(),
                None,
                "missing store evidence falls through to the session branch"
            );
        });
    });
}

// ── Settings → Remote hosts ───────────────────────────────────────────────
// These never save: `remote_hosts::upsert` writes the real config file, and
// its writes are covered against temp files in `remote_hosts`' own tests.

fn settings_app(cx: &mut gpui::TestAppContext) -> Entity<OrbitApp> {
    let app = test_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            for dependency in &mut app.deps {
                dependency.installed = true;
            }
            app.setup_open = false;
            app.settings_open = true;
            app.set_settings_section(SettingsSection::RemoteHosts, cx);
        });
    });
    app
}

/// The app as the window's root, so a click is hit-tested against the real
/// frame (an empty window repaints its empty root before dispatching).
struct Root(Entity<OrbitApp>);
impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}

fn draw(cx: &mut gpui::VisualTestContext, app: &Entity<OrbitApp>) {
    let _ = cx.draw(
        point(px(0.), px(0.)),
        gpui::size(px(1100.), px(760.)),
        |_, _| app.clone().into_element(),
    );
}

#[gpui::test]
fn the_page_lists_each_host_with_its_actions(cx: &mut gpui::TestAppContext) {
    let app = settings_app(cx);
    let cx = cx.add_empty_window();
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            app.remote_hosts = vec![host("alpha"), host("beta")];
            app.remote_hosts_skipped.clear();
        })
    });
    draw(cx, &app);
    assert!(
        cx.debug_bounds("remote-host-add").is_some(),
        "the toolbar offers Add host"
    );
    let alpha = cx.debug_bounds("remote-host-row-alpha").expect("alpha row");
    let beta = cx.debug_bounds("remote-host-row-beta").expect("beta row");
    assert!(alpha.bottom() <= beta.top() + px(1.), "rows stack in order");
}

#[gpui::test]
fn the_form_reports_a_problem_instead_of_saving(cx: &mut gpui::TestAppContext) {
    let app = settings_app(cx);
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.remote_host_add(window, cx);
            let editor = app.remote_host_editor.as_ref().expect("form open");
            editor
                .ssh
                .update(cx, |input, cx| input.set_text("vps".to_string(), cx));
            // No directory: validation stops before anything is written.
            app.remote_host_editor_save(cx);
            let editor = app.remote_host_editor.as_ref().expect("form stays open");
            assert_eq!(
                editor.error.as_deref(),
                Some(tr!("remote_hosts.error_dir_required").as_str())
            );
        })
    });
    draw(cx, &app);
    assert!(
        cx.debug_bounds("remote-host-editor").is_some(),
        "the modal laid out"
    );
}

#[gpui::test]
fn picking_an_alias_fills_the_host_and_an_empty_name(cx: &mut gpui::TestAppContext) {
    let app = settings_app(cx);
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.remote_host_add(window, cx);
            let editor = app.remote_host_editor.as_mut().expect("form open");
            editor.aliases = vec!["devbox".into(), "prod".into()];
            app.remote_host_pick_alias("devbox".into(), cx);
            let editor = app.remote_host_editor.as_ref().expect("form open");
            assert_eq!(editor.ssh.read(cx).text().to_string(), "devbox");
            assert_eq!(editor.name.read(cx).text().to_string(), "devbox");

            // A name the user typed is theirs: picking again leaves it.
            editor
                .name
                .update(cx, |input, cx| input.set_text("Work box".to_string(), cx));
            app.remote_host_pick_alias("prod".into(), cx);
            let editor = app.remote_host_editor.as_ref().expect("form open");
            assert_eq!(editor.ssh.read(cx).text().to_string(), "prod");
            assert_eq!(editor.name.read(cx).text().to_string(), "Work box");
        })
    });
}

#[gpui::test]
fn leaving_the_section_discards_the_form(cx: &mut gpui::TestAppContext) {
    let app = settings_app(cx);
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.remote_host_add(window, cx);
            app.set_settings_section(SettingsSection::General, cx);
            assert!(app.remote_host_editor.is_none());
        })
    });
}

// ── SSH password flow ─────────────────────────────────────────────────────
// Driven from probe outcomes: no test here starts an ssh process.

use super::remote_hosts_ui::HostCheck;
use super::ssh_auth_ui::AuthThen;
use crate::remote_hosts::ProbeFailure;

/// An app with one saved host whose row is mid-check, so a result for it
/// still has somewhere to land.
fn checking_row(cx: &mut gpui::TestAppContext) -> (Entity<OrbitApp>, RemoteHost) {
    let app = test_app(cx);
    let saved = host("vps");
    cx.update(|cx| {
        app.update(cx, |app, _| {
            app.remote_hosts = vec![saved.clone()];
            app.remote_host_checks
                .insert(saved.name.clone(), HostCheck::Checking);
        })
    });
    (app, saved)
}

#[gpui::test]
fn a_refused_key_asks_for_a_password_and_cancel_reports_it(cx: &mut gpui::TestAppContext) {
    let (app, saved) = checking_row(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.finish_remote_probe(
                saved.clone(),
                AuthThen::RowTest(saved.name.clone()),
                0,
                Err(ProbeFailure::NeedsPassword { offered: true }),
                cx,
            );
            let prompt = app.remote_password_prompt.as_ref().expect("password asked");
            assert_eq!(prompt.attempt, 0);
            assert!(prompt.error.is_none());
            assert!(app.remote_password_focus_pending, "the field takes focus");

            // An empty password is refused in place, not sent.
            app.remote_password_submit(cx);
            let prompt = app.remote_password_prompt.as_ref().expect("still open");
            assert_eq!(
                prompt.error.as_deref(),
                Some(tr!("remote_hosts.password_required").as_str())
            );
            assert!(app.remote_host_secrets.is_empty(), "nothing remembered");

            app.remote_password_cancel(cx);
            assert!(app.remote_password_prompt.is_none());
            assert_eq!(
                app.remote_host_checks.get(&saved.name),
                Some(&HostCheck::Failed(tr!("remote_hosts.password_cancelled")))
            );
        })
    });
}

#[gpui::test]
fn a_wrong_password_is_forgotten_and_asked_again_until_the_limit(cx: &mut gpui::TestAppContext) {
    let (app, saved) = checking_row(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.remote_host_secrets
                .insert(saved.account_key(), "wrong".into());
            app.finish_remote_probe(
                saved.clone(),
                AuthThen::RowTest(saved.name.clone()),
                1,
                Err(ProbeFailure::WrongPassword),
                cx,
            );
            assert!(
                app.remote_host_secrets.is_empty(),
                "a refused password is dropped"
            );
            let prompt = app.remote_password_prompt.take().expect("asked again");
            assert_eq!(
                prompt.error.as_deref(),
                Some(tr!("remote_hosts.wrong_password").as_str())
            );

            // The last try: report instead of asking a fourth time.
            app.finish_remote_probe(
                saved.clone(),
                AuthThen::RowTest(saved.name.clone()),
                3,
                Err(ProbeFailure::WrongPassword),
                cx,
            );
            assert!(app.remote_password_prompt.is_none());
            assert_eq!(
                app.remote_host_checks.get(&saved.name),
                Some(&HostCheck::Failed(tr!("remote_hosts.wrong_password")))
            );
        })
    });
}

#[gpui::test]
fn keys_only_servers_and_an_unreadable_host_key_fall_back_to_guidance(
    cx: &mut gpui::TestAppContext,
) {
    let (app, saved) = checking_row(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.finish_remote_probe(
                saved.clone(),
                AuthThen::RowTest(saved.name.clone()),
                0,
                Err(ProbeFailure::NeedsPassword { offered: false }),
                cx,
            );
            assert!(app.remote_password_prompt.is_none());
            assert_eq!(
                app.remote_host_checks.get(&saved.name),
                Some(&HostCheck::Failed(tr!("remote_hosts.keys_only")))
            );

            app.finish_remote_probe(
                saved.clone(),
                AuthThen::RowTest(saved.name.clone()),
                0,
                Err(ProbeFailure::HostKey(
                    orbit_rpc::remote::HostKeyProblem::Unknown,
                )),
                cx,
            );
            assert!(
                app.remote_password_prompt.is_none(),
                "an unreadable host key never opens the password prompt"
            );
            let Some(HostCheck::Failed(message)) = app.remote_host_checks.get(&saved.name) else {
                panic!("a failure is shown");
            };
            assert!(
                message.contains("ssh vps.example"),
                "names the command: {message}"
            );
        })
    });
}

#[gpui::test]
fn a_result_for_an_older_form_or_a_failed_start_changes_nothing(cx: &mut gpui::TestAppContext) {
    let app = settings_app(cx);
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.remote_host_add(window, cx);
            app.remote_host_editor.as_mut().expect("form").check_gen = 6;
            app.finish_remote_probe(
                host("vps"),
                AuthThen::EditorTest(5),
                0,
                Ok("pi 1.0".into()),
                cx,
            );
            assert!(
                app.remote_host_editor
                    .as_ref()
                    .expect("form")
                    .check
                    .is_none(),
                "a stale result is dropped"
            );

            app.finish_remote_probe(
                host("vps"),
                AuthThen::StartTask,
                0,
                Err(ProbeFailure::Other("orbit: pi is not on the PATH".into())),
                cx,
            );
            assert!(app.remote.is_none(), "no session starts on a failed check");
        })
    });
}

#[gpui::test]
fn a_cloud_root_guard_offers_the_account_it_asks_for(cx: &mut gpui::TestAppContext) {
    let (app, saved) = checking_row(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.finish_remote_probe(
                saved.clone(),
                AuthThen::RowTest(saved.name.clone()),
                0,
                Err(ProbeFailure::LoginRefused {
                    suggested: Some("opc".into()),
                    message: "Please login as the user \"opc\" rather than the user \"root\"."
                        .into(),
                }),
                cx,
            );
            assert!(
                app.remote_password_prompt.is_none(),
                "no password can fix this"
            );
            let Some(HostCheck::WrongUser { user, message }) =
                app.remote_host_checks.get(&saved.name)
            else {
                panic!("the row offers a fix");
            };
            assert_eq!(user, "opc");
            assert!(
                message.contains("opc") && message.contains("root"),
                "{message}"
            );
        })
    });
}

#[gpui::test]
fn a_missing_pi_offers_the_installer_command(cx: &mut gpui::TestAppContext) {
    let (app, saved) = checking_row(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.finish_remote_probe(
                saved.clone(),
                AuthThen::RowTest(saved.name.clone()),
                0,
                Err(ProbeFailure::PiMissing),
                cx,
            );
            let Some(HostCheck::PiMissing { command }) = app.remote_host_checks.get(&saved.name)
            else {
                panic!("the row says pi is missing");
            };
            assert_eq!(command, &saved.install_command());
            assert!(command.contains("https://pi.dev/install.sh"));
        })
    });
}

// ── Remote hosts cards ────────────────────────────────────────────────────

#[gpui::test]
fn the_card_menu_opens_closes_and_leaves_with_the_section(cx: &mut gpui::TestAppContext) {
    let app = settings_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.toggle_remote_host_menu("vps".into(), cx);
            assert_eq!(app.remote_host_menu.as_deref(), Some("vps"));
            app.toggle_remote_host_menu("vps".into(), cx);
            assert!(app.remote_host_menu.is_none(), "a second press closes it");
            app.toggle_remote_host_menu("vps".into(), cx);
            // Pressing ⋯ while its menu is open: mouse-down dismisses it as an
            // outside click, and that press's mouse-up must not re-open it.
            app.remote_host_menu = None;
            app.menu_dismissed_at.arm();
            app.toggle_remote_host_menu("vps".into(), cx);
            assert!(
                app.remote_host_menu.is_none(),
                "the click that dismissed the menu does not re-open it"
            );
            app.toggle_remote_host_menu("vps".into(), cx);
            assert_eq!(
                app.remote_host_menu.as_deref(),
                Some("vps"),
                "the next press opens it"
            );
            app.set_settings_section(SettingsSection::General, cx);
            assert!(app.remote_host_menu.is_none(), "leaving the page closes it");
        })
    });
}

#[gpui::test]
fn a_failed_install_lands_on_the_row(cx: &mut gpui::TestAppContext) {
    let (app, saved) = checking_row(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.remote_host_checks
                .insert(saved.name.clone(), HostCheck::Installing);
            app.finish_remote_install(
                saved.clone(),
                super::ssh_auth_ui::InstallTarget::Row(saved.name.clone()),
                0,
                Err(ProbeFailure::Other("orbit: curl is required".into())),
                cx,
            );
            assert_eq!(
                app.remote_host_checks.get(&saved.name),
                Some(&HostCheck::Failed(tr!(
                    "remote_hosts.install_failed",
                    error = "orbit: curl is required"
                )))
            );
        })
    });
}

#[gpui::test]
fn a_missing_pi_card_offers_install_with_buttons_at_their_own_width(cx: &mut gpui::TestAppContext) {
    let app = settings_app(cx);
    let cx = cx.add_empty_window();
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            let saved = host("vps");
            app.remote_host_checks.insert(
                saved.name.clone(),
                HostCheck::PiMissing {
                    command: saved.install_command(),
                },
            );
            app.remote_hosts = vec![saved];
            app.remote_hosts_skipped.clear();
        })
    });
    draw(cx, &app);
    let card = cx
        .debug_bounds("remote-host-row-vps")
        .expect("the card laid out");
    let actions = cx
        .debug_bounds("remote-host-install-actions-vps")
        .expect("Install pi and Copy command laid out");
    assert!(
        card.contains(&actions.origin),
        "the actions sit inside the card"
    );
    assert!(
        actions.size.height < px(60.),
        "two buttons on one line, not stacked full-width: {actions:?}"
    );
}

/// Settings → Providers says which machine its controls act on during a
/// remote session, and says nothing otherwise.
#[gpui::test]
fn the_providers_page_names_the_host_only_while_remote(cx: &mut gpui::TestAppContext) {
    let app = settings_app(cx);
    let cx = cx.add_empty_window();
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.set_settings_section(SettingsSection::Providers, cx);
        })
    });
    draw(cx, &app);
    assert!(cx.debug_bounds("providers-remote-notice").is_none());

    cx.update(|_, cx| app.update(cx, |app, _| app.remote = Some(host("vps"))));
    draw(cx, &app);
    assert!(
        cx.debug_bounds("providers-remote-notice").is_some(),
        "a remote session names its host on the Providers page"
    );
}

// ── Providers & models per machine ────────────────────────────────────────
// State is set directly: selecting a machine through the UI would run
// `pi --list-models` over ssh.

use super::remote_providers_ui::RemoteModels;
use crate::remote_hosts::ListedModel;

fn listed(provider: &str, id: &str) -> ListedModel {
    ListedModel {
        provider: provider.into(),
        id: id.into(),
        context: "200K".into(),
        max_output: "64K".into(),
        thinking: true,
        images: true,
    }
}

fn providers_app(cx: &mut gpui::TestAppContext) -> Entity<OrbitApp> {
    let app = settings_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.settings_section = SettingsSection::Providers;
            app.remote_hosts = vec![host("vps")];
            app.remote_hosts_skipped.clear();
            app.providers_machine = None;
            cx.notify();
        })
    });
    app
}

#[gpui::test]
fn the_machine_selector_appears_only_with_an_enabled_host(cx: &mut gpui::TestAppContext) {
    let app = providers_app(cx);
    let cx = cx.add_empty_window();
    draw(cx, &app);
    assert!(
        cx.debug_bounds("providers-machine").is_some(),
        "a host to choose"
    );

    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            app.remote_hosts[0].enabled = false;
        })
    });
    draw(cx, &app);
    assert!(
        cx.debug_bounds("providers-machine").is_none(),
        "a switched-off host is not a choice"
    );
}

/// The menu hangs just under its button, on the side the button sits, and the
/// button's second click closes it. That click's press is outside the menu and
/// closes it first, so its release must not open it again.
#[gpui::test]
fn the_machine_menu_hangs_under_its_button_which_toggles_it(cx: &mut gpui::TestAppContext) {
    let app = providers_app(cx);
    // The menu's resting place, without the travel of its entrance.
    cx.update(|cx| {
        let mut theme = *theme::get(cx);
        theme.ui.motion = crate::theme::MotionPreference::Reduced;
        cx.set_global(theme);
    });
    let (_, cx) = cx.add_window_view(|_, _| Root(app.clone()));
    for (section, button, menu, at_end) in [
        (SettingsSection::Providers, "providers-machine", "providers-machine-menu", false),
        (SettingsSection::Mcp, "settings-machine", "settings-machine-menu", true),
    ] {
        cx.update(|_, cx| {
            app.update(cx, |app, cx| {
                app.settings_section = section;
                cx.notify();
            })
        });
        cx.run_until_parked();
        let trigger = cx.debug_bounds(button).expect("the machine button");
        assert!(cx.debug_bounds(menu).is_none());

        cx.simulate_click(trigger.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        let shown = cx.debug_bounds(menu).expect("the first click opens it");
        let gap = shown.top() - trigger.bottom();
        let wanted = crate::theme::tokens::popover::MENU_OFFSET;
        assert!((gap - wanted).abs() < px(1.), "{button}: the menu is not just under it");
        let off = if at_end {
            shown.right() - trigger.right()
        } else {
            shown.left() - trigger.left()
        };
        assert!(off.abs() < px(1.), "{button}: the menu is not on its side");

        cx.simulate_click(trigger.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds(menu).is_none(), "{button}: the second click closes it");
        cx.simulate_click(trigger.center(), gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds(menu).is_some(), "{button}: the third opens it again");
        cx.simulate_click(trigger.center(), gpui::Modifiers::none());
        cx.run_until_parked();
    }
}

#[gpui::test]
fn a_selected_host_shows_its_own_signed_in_providers(cx: &mut gpui::TestAppContext) {
    let app = providers_app(cx);
    let cx = cx.add_empty_window();
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            app.providers_machine = Some("vps".into());
            app.remote_model_lists.insert(
                "vps".into(),
                RemoteModels::Loaded(vec![
                    listed("anthropic", "claude-a"),
                    listed("anthropic", "claude-b"),
                    listed("openai", "gpt-a"),
                ]),
            );
        })
    });
    draw(cx, &app);
    assert!(cx.debug_bounds("providers-remote-anthropic").is_some());
    assert!(cx.debug_bounds("providers-remote-openai").is_some());
    assert!(cx.debug_bounds("providers-remote-empty").is_none());

    // Nothing signed in there: the empty state offers Sign in instead.
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            app.remote_model_lists
                .insert("vps".into(), RemoteModels::Loaded(Vec::new()));
        })
    });
    draw(cx, &app);
    assert!(cx.debug_bounds("providers-remote-empty").is_some());
    assert!(cx.debug_bounds("providers-remote-anthropic").is_none());
}

#[gpui::test]
fn a_host_listing_routes_each_outcome(cx: &mut gpui::TestAppContext) {
    let app = providers_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.remote_model_lists
                .insert("vps".into(), RemoteModels::Loading);
            app.finish_remote_model_list(host("vps"), 0, Ok(vec![listed("openai", "gpt-a")]), cx);
            assert!(matches!(
                app.remote_model_lists.get("vps"),
                Some(RemoteModels::Loaded(models)) if models.len() == 1
            ));

            app.finish_remote_model_list(host("vps"), 0, Err(ProbeFailure::PiMissing), cx);
            assert_eq!(
                app.remote_model_lists.get("vps"),
                Some(&RemoteModels::PiMissing)
            );

            app.finish_remote_model_list(
                host("vps"),
                0,
                Err(ProbeFailure::Other("orbit: timed out".into())),
                cx,
            );
            assert_eq!(
                app.remote_model_lists.get("vps"),
                Some(&RemoteModels::Failed("orbit: timed out".into()))
            );
        })
    });
}

#[cfg(unix)]
#[gpui::test]
fn a_host_listing_that_wants_a_password_asks_for_it(cx: &mut gpui::TestAppContext) {
    let app = providers_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.remote_model_lists
                .insert("vps".into(), RemoteModels::Loading);
            app.finish_remote_model_list(
                host("vps"),
                0,
                Err(ProbeFailure::NeedsPassword { offered: true }),
                cx,
            );
            let prompt = app.remote_password_prompt.as_ref().expect("password asked");
            assert_eq!(prompt.then, AuthThen::ProviderList("vps".into()));
        })
    });
}

// ── Add API key on a host ─────────────────────────────────────────────────

#[gpui::test]
fn the_key_dialog_refuses_until_a_provider_and_key_are_given(cx: &mut gpui::TestAppContext) {
    let app = providers_app(cx);
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.open_remote_key_editor(host("vps"), window, cx);
            // No provider chosen.
            app.save_remote_key(false, cx);
            let editor = app.remote_key_editor.as_ref().expect("dialog open");
            assert_eq!(
                editor.error.as_deref(),
                Some(tr!("providers_remote.key_pick_provider").as_str())
            );
            assert!(!editor.saving, "nothing was sent");

            // A provider, but no key.
            app.remote_key_editor.as_mut().unwrap().provider = Some("openrouter");
            app.save_remote_key(false, cx);
            let editor = app.remote_key_editor.as_ref().expect("dialog open");
            assert_eq!(
                editor.error.as_deref(),
                Some(tr!("providers.api_key_required").as_str())
            );
            assert!(!editor.saving);
        })
    });
    draw(cx, &app);
    assert!(
        cx.debug_bounds("remote-key-dialog").is_some(),
        "the dialog laid out"
    );
}

#[gpui::test]
fn a_failed_key_save_explains_itself_in_the_dialog(cx: &mut gpui::TestAppContext) {
    let app = providers_app(cx);
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.open_remote_key_editor(host("vps"), window, cx);
            app.remote_key_editor.as_mut().unwrap().saving = true;
            app.finish_remote_key(
                host("vps"),
                "openrouter",
                Err(ProbeFailure::Other(
                    "orbit: auth.json on the server is not valid JSON; fix it by hand first".into(),
                )),
                cx,
            );
            let editor = app.remote_key_editor.as_ref().expect("dialog stays open");
            assert!(!editor.saving);
            assert!(editor
                .error
                .as_deref()
                .unwrap_or_default()
                .contains("not valid JSON"));
        })
    });
}

#[gpui::test]
fn leaving_the_section_closes_the_key_dialog(cx: &mut gpui::TestAppContext) {
    let app = providers_app(cx);
    let cx = cx.add_empty_window();
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.open_remote_key_editor(host("vps"), window, cx);
            app.set_settings_section(SettingsSection::General, cx);
            assert!(app.remote_key_editor.is_none());
        })
    });
}

/// The card menu is as wide as its longest label, so "Add a project from this
/// Mac…" is not cut off, and it still hangs from the ⋯ button's right edge.
#[gpui::test]
fn the_card_menu_fits_its_longest_label(cx: &mut gpui::TestAppContext) {
    let app = settings_app(cx);
    let cx = cx.add_empty_window();
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            app.remote_hosts = vec![host("vps")];
            app.remote_hosts_skipped.clear();
            app.remote_host_menu = Some("vps".into());
        })
    });
    draw(cx, &app);
    let menu = cx.debug_bounds("remote-host-menu-vps").expect("menu open");
    let more = cx.debug_bounds("remote-host-more-vps").expect("⋯ button");
    let theme = cx.update(|_, cx| *cx.global::<crate::theme::Theme>());
    let label = cx.update(|window, _| {
        crate::ui::style::text::text_width(
            window,
            &tr!("server_clone.menu_item"),
            crate::theme::tokens::context_menu::TEXT.px(&theme),
        )
    });
    let icon = crate::theme::tokens::context_menu::ICON.px(&theme);
    assert!(
        menu.size.width >= label + icon * 2.,
        "menu {:?} is narrower than its label {label:?} plus its icon",
        menu.size.width
    );
    assert!(
        (menu.right() - more.right()).abs() <= px(1.),
        "the menu stays aligned to the ⋯ button's right edge"
    );
}

/// A real press on ⋯ toggles its menu both ways. The press on an open menu's
/// button is an outside click to the menu (mouse-down dismisses it), and the
/// same press's mouse-up must not re-open it.
#[gpui::test]
fn pressing_the_more_button_toggles_the_card_menu(cx: &mut gpui::TestAppContext) {
    let app = settings_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, _| {
            app.remote_hosts = vec![host("vps")];
            app.remote_hosts_skipped.clear();
        })
    });
    let root = app.clone();
    let (_, cx) = cx.add_window_view(|_, _| Root(root));
    cx.run_until_parked();
    let menu_open = |cx: &mut gpui::VisualTestContext| {
        cx.update(|_, cx| app.read(cx).remote_host_menu.is_some())
    };
    let more = cx
        .debug_bounds("remote-host-more-vps")
        .expect("⋯ button")
        .center();

    cx.simulate_click(more, gpui::Modifiers::none());
    assert!(menu_open(cx), "the first press opens the menu");
    cx.run_until_parked();
    cx.simulate_click(more, gpui::Modifiers::none());
    assert!(!menu_open(cx), "a second press on ⋯ closes it");
    cx.run_until_parked();
    cx.simulate_click(more, gpui::Modifiers::none());
    assert!(menu_open(cx), "and the next press opens it again");
}

#[gpui::test]
fn a_first_use_host_key_waits_for_approval_and_cancel_changes_nothing(
    cx: &mut gpui::TestAppContext,
) {
    use super::ssh_auth_ui::HostTrust;
    use crate::app::confirm_ui::PendingConfirm;
    let (app, saved) = checking_row(cx);
    let target = saved.target().unwrap();
    let key = orbit_rpc::remote::HostKeyFingerprint::new(
        "ssh-ed25519",
        format!("SHA256:{}", "A".repeat(43)),
        &target,
    )
    .unwrap();
    let trust = HostTrust::new(saved.clone(), key, AuthThen::RowTest(saved.name.clone()), 0);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.request_confirm(PendingConfirm::TrustHost(Box::new(trust)), cx);
            let mut moved = saved.clone();
            moved.ssh = "elsewhere.example".into();
            app.remote_hosts = vec![moved];
            assert!(
                !app.trust_target_alive(
                    match app.pending_confirm.as_ref() {
                        Some(PendingConfirm::TrustHost(trust)) => trust,
                        _ => unreachable!("the prompt is open"),
                    },
                    cx
                ),
                "approval never follows a host that was retargeted"
            );
            app.remote_hosts = vec![saved.clone()];
            assert!(matches!(
                app.pending_confirm,
                Some(PendingConfirm::TrustHost(_))
            ));
            app.cancel_confirm(cx);
            assert!(app.pending_confirm.is_none());
            assert_eq!(
                app.remote_host_checks.get(&saved.name),
                Some(&HostCheck::Failed(tr!("status.cancelled")))
            );
        })
    });
}

#[gpui::test]
fn remote_history_actions_stay_on_the_host_and_block_a_live_delete(cx: &mut gpui::TestAppContext) {
    use super::confirm_ui::PendingConfirm;
    use super::remote_sessions_ui::RemoteSessionMenu;
    let app = test_app(cx);
    let saved = host("vps");
    let account = saved.account_key();
    let session = crate::remote_sessions::RemoteSession {
        path: "/srv/app/.pi/sessions/s.jsonl".into(),
        id: "s".into(),
        cwd: "/srv/app".into(),
        title: "remote".into(),
        first_message: "hello".into(),
        modified: std::time::SystemTime::UNIX_EPOCH,
    };
    let menu = |deletable| SessionMenu {
        path: PathBuf::from(&session.path),
        title: session.title.clone(),
        deletable,
        at: None,
        reorderable: false,
        can_move_up: false,
        can_move_down: false,
        controlling: false,
        remote: Some(RemoteSessionMenu {
            host: saved.clone(),
            session: session.clone(),
        }),
        cursor: Default::default(),
    };
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.session_menu = Some(menu(true));
            app.sync_session_menu(cx);
            assert!(
                app.session_menu.is_some(),
                "a host path is never stat'ed on this Mac"
            );
            app.on_menu_toggle_pin(cx);
            assert!(
                crate::remote_session_meta::lookup(&account, &session.path)
                    .is_some_and(|entry| entry.pinned)
            );
            app.session_menu = Some(menu(true));
            app.on_menu_toggle_archive(cx);
            assert!(
                crate::remote_session_meta::lookup(&account, &session.path)
                    .is_some_and(|entry| entry.archived)
            );
            app.session_menu = Some(menu(false));
            app.on_menu_delete_request(cx);
            assert!(
                app.pending_confirm.is_none(),
                "a live or unknown remote run blocks history deletion"
            );
            app.session_menu = Some(menu(true));
            app.on_menu_delete_request(cx);
            assert!(matches!(
                app.pending_confirm,
                Some(PendingConfirm::DeleteRemoteSession { .. })
            ));
            app.cancel_confirm(cx);

            // A detached run restored for this file (state Unknown) blocks
            // Delete even when the row itself looked deletable.
            let mut detached = saved_run(&saved);
            detached.path = Some(PathBuf::from(&session.path));
            app.remote_recovery.runs.push(detached.clone());
            app.session_menu = Some(menu(true));
            app.on_menu_delete_request(cx);
            assert!(app.pending_confirm.is_none(), "an unknown run blocks deletion");
            assert!(
                app.remote_session_delete_blocked(&saved, &session.path),
                "the confirmed delete runs the same check before reaching the host"
            );
            // Once seen stopped, it no longer blocks.
            app.remote_recovery.runs.clear();
            app.remote_recovery.stopped.push(detached);
            assert!(!app.remote_session_delete_blocked(&saved, &session.path));
            app.remote_recovery.stopped.clear();

            // The remote session open in this window cannot be deleted.
            app.remote = Some(saved.clone());
            app.current_session_path = Some(PathBuf::from(&session.path));
            assert!(app.remote_session_delete_blocked(&saved, &session.path));
            app.remote = None;
            app.current_session_path = None;
            crate::remote_session_meta::remove(&account, &session.path);
        })
    });
}

#[gpui::test]
fn detached_agent_states_are_never_invented(cx: &mut gpui::TestAppContext) {
    use super::remote_recovery::RemoteAgentState;
    let app = test_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            let host = host("vps");
            let run = saved_run(&host);
            app.remote_hosts = vec![host.clone()];
            app.remote = Some(host.clone());
            app.supervised_run = Some(run.clone());
            app.client = None;
            app.runtime.exited = false;
            assert_eq!(app.remote_agent_state(&run), RemoteAgentState::Disconnected);
            assert_eq!(app.remote_runs_for(&host), vec![run.clone()]);

            let mut other = run.clone();
            other.run_id = "run-other".into();
            assert_eq!(app.remote_agent_state(&other), RemoteAgentState::Unknown);

            app.remote_recovery.stopped.push(run.clone());
            assert_eq!(app.remote_agent_state(&run), RemoteAgentState::Stopped);
            assert_eq!(app.remote_runs_for(&host).len(), 1);

            // Disconnecting without a bridge changes nothing.
            app.disconnect_remote_agent(&run, cx);
            assert!(app.supervised_run.is_some());
        })
    });
}

#[gpui::test]
fn a_detached_agent_is_listed_with_its_state_and_actions(cx: &mut gpui::TestAppContext) {
    let app = settings_app(cx);
    let cx = cx.add_empty_window();
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            let saved = host("vps");
            app.remote = Some(saved.clone());
            app.supervised_run = Some(saved_run(&saved));
            app.remote_hosts = vec![saved];
            app.remote_hosts_skipped.clear();
            app.client = None;
        })
    });
    draw(cx, &app);
    let row = cx
        .debug_bounds("remote-agent-row-run-42")
        .expect("the detached run is listed");
    assert!(row.size.height > px(20.), "state and actions laid out");
    assert!(
        cx.debug_bounds("remote-agent-disconnect-run-42").is_none(),
        "there is no bridge to disconnect"
    );
}

fn machine_inventory() -> crate::remote_machine::RemoteInventory {
    crate::remote_machine::RemoteInventory {
        rules: Some(serde_json::json!({
            "version": 1,
            "rules": [{"scope":"any","target":"exec","pattern":"rm *","action":"deny"}]
        })),
        rules_invalid: false,
        rules_revision: Some("absent".into()),
        skills: vec![crate::remote_machine::RemoteSkill {
            name: "remote-notes".into(),
            path: "/srv/app/.pi/skills/remote-notes".into(),
            scope: "project".into(),
        }],
        packages: vec![crate::remote_machine::RemotePackage {
            source: "npm:remote-tool".into(),
            scope: "user".into(),
            enabled: true,
        }],
        mcp: vec![crate::remote_machine::RemoteMcpServer {
            name: "remote-docs".into(),
            scope: "user".into(),
        }],
        warnings: Vec::new(),
    }
}

#[gpui::test]
fn each_machine_page_names_the_host_and_never_paints_local_rows(cx: &mut gpui::TestAppContext) {
    let app = settings_app(cx);
    let cx = cx.add_empty_window();
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            let saved = host("vps");
            app.remote = Some(saved.clone());
            app.remote_hosts = vec![saved.clone()];
            app.remote_hosts_skipped.clear();
            app.settings_machine = Some(saved.name.clone());
            app.remote_machine = Some(super::remote_machine_ui::RemoteMachineState {
                host: saved.name,
                inventory: Some(machine_inventory()),
                error: None,
            });
        })
    });
    for (section, page) in [
        (
            SettingsSection::Permissions,
            "remote-machine-page-permissions",
        ),
        (SettingsSection::Skills, "remote-machine-page-skills"),
        (SettingsSection::Plugins, "remote-machine-page-plugins"),
        (SettingsSection::Mcp, "remote-machine-page-mcp"),
    ] {
        cx.update(|_, cx| {
            app.update(cx, |app, _| app.settings_section = section);
        });
        draw(cx, &app);
        assert!(
            cx.debug_bounds("settings-machine").is_some(),
            "{page} names the machine"
        );
        assert!(cx.debug_bounds(page).is_some(), "{page} paints host state");
        assert!(
            cx.debug_bounds("permissions-access-mode").is_none(),
            "{page} never paints this Mac's controls"
        );
    }
}

#[gpui::test]
fn importing_permissions_previews_the_merge_without_writing(cx: &mut gpui::TestAppContext) {
    use super::confirm_ui::PendingConfirm;
    let app = settings_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            let saved = host("vps");
            app.remote_hosts = vec![saved.clone()];
            app.settings_machine = Some(saved.name.clone());
            app.remote_machine = Some(super::remote_machine_ui::RemoteMachineState {
                host: saved.name.clone(),
                inventory: Some(machine_inventory()),
                error: None,
            });
            app.permission_rules = crate::permissions::Rules::from_json(
                r#"{"version":1,"rules":[
                    {"scope":"any","target":"exec","pattern":"rm *","action":"deny"},
                    {"scope":"any","target":"read","pattern":"","action":"allow"}
                ]}"#,
            );
            app.import_permissions_from_local(saved, cx);
            let Some(PendingConfirm::ImportPermissions {
                added,
                skipped,
                host_rules,
                merged_rules,
                ..
            }) = app.pending_confirm
            else {
                panic!("the import is previewed before any write");
            };
            assert_eq!((added, skipped, host_rules, merged_rules), (1, 1, 1, 2));
            app.cancel_confirm(cx);
        })
    });
}

#[gpui::test]
fn a_removed_machine_never_falls_back_to_this_macs_pages(cx: &mut gpui::TestAppContext) {
    let app = settings_app(cx);
    let cx = cx.add_empty_window();
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            app.settings_section = SettingsSection::Permissions;
            app.settings_machine = Some("gone".into());
            app.remote_hosts.clear();
        })
    });
    draw(cx, &app);
    assert!(cx.debug_bounds("remote-machine-unavailable").is_some());
    assert!(cx.debug_bounds("permissions-access-mode").is_none());
}

#[gpui::test]
fn a_detected_port_is_only_an_offer_until_confirmed(cx: &mut gpui::TestAppContext) {
    use super::confirm_ui::PendingConfirm;
    let app = test_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            let saved = host("vps");
            app.remote = Some(saved.clone());
            app.remote_hosts = vec![saved.clone()];
            app.observe_remote_tool_end(
                &serde_json::json!({
                    "toolName": "bash",
                    "result": {"content": [{"type": "text", "text": "  Local: http://localhost:5173/\n  Network: http://192.168.1.2:5173/"}]}
                }),
                cx,
            );
            assert_eq!(
                app.detected_ports,
                vec![super::remote_forwards_ui::DetectedPort {
                    host: saved.name.clone(),
                    port: 5173
                }]
            );
            assert!(app.remote_forwards.is_empty(), "detection never starts a forward");
            assert!(app.pending_confirm.is_none(), "detection never prompts or opens");
            assert!(app.current_remote_port_offer().is_some());

            app.request_port_preview(saved.clone(), 5173, cx);
            assert!(matches!(
                app.pending_confirm,
                Some(PendingConfirm::PreviewPort {
                    remote_port: 5173,
                    local_port: 5173,
                    ..
                })
            ));
            app.cancel_confirm(cx);
            assert!(app.remote_forwards.is_empty());

            // Non-loopback URLs are never offered.
            app.observe_remote_tool_end(
                &serde_json::json!({
                    "toolName": "bash",
                    "result": {"content": [{"type": "text", "text": "https://example.com:9999/"}]}
                }),
                cx,
            );
            assert_eq!(app.detected_ports.len(), 1);
        })
    });
}

#[gpui::test]
fn a_busy_local_port_is_reported_and_closing_clears_the_forward(
    cx: &mut gpui::TestAppContext,
) {
    use super::remote_forwards_ui::{ForwardRequest, RemoteForwardStatus};
    let app = test_app(cx);
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            let saved = host("vps");
            app.remote_hosts = vec![saved.clone()];
            app.detected_ports.push(super::remote_forwards_ui::DetectedPort {
                host: saved.name.clone(),
                port: 3000,
            });
            app.start_remote_forward(
                ForwardRequest {
                    host: saved.clone(),
                    remote_port: 3000,
                    local_port: port,
                    preview: true,
                },
                cx,
            );
            assert!(matches!(
                app.remote_forwards[0].status,
                RemoteForwardStatus::Conflict(_)
            ));
            assert!(app.detected_ports.is_empty(), "the offer left the list");
            let id = app.remote_forwards[0].id;
            app.close_remote_forward(id, cx);
            assert!(app.remote_forwards.is_empty());
        })
    });
    drop(listener);
}

#[gpui::test]
fn a_detected_port_is_offered_in_the_host_card(cx: &mut gpui::TestAppContext) {
    let app = settings_app(cx);
    let cx = cx.add_empty_window();
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            let saved = host("vps");
            app.remote_hosts = vec![saved.clone()];
            app.remote_hosts_skipped.clear();
            app.detected_ports
                .push(super::remote_forwards_ui::DetectedPort {
                    host: saved.name,
                    port: 5173,
                });
        })
    });
    draw(cx, &app);
    assert!(cx.debug_bounds("remote-ports-section-vps").is_some());
    assert!(cx.debug_bounds("remote-port-offer-5173").is_some());
}

#[gpui::test]
fn disabling_or_removing_a_host_prunes_its_forwards_and_offers(
    cx: &mut gpui::TestAppContext,
) {
    use super::remote_forwards_ui::ForwardRequest;
    let app = test_app(cx);
    let first = host("first");
    let second = host("second");
    let listener_a = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let listener_b = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port_a = listener_a.local_addr().unwrap().port();
    let port_b = listener_b.local_addr().unwrap().port();
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.update_remote_session_hosts(vec![first.clone(), second.clone()], cx);
            app.detected_ports
                .push(super::remote_forwards_ui::DetectedPort {
                    host: first.name.clone(),
                    port: 3000,
                });
            app.detected_ports
                .push(super::remote_forwards_ui::DetectedPort {
                    host: second.name.clone(),
                    port: 4000,
                });
            app.start_remote_forward(
                ForwardRequest {
                    host: first.clone(),
                    remote_port: 3000,
                    local_port: port_a,
                    preview: false,
                },
                cx,
            );
            app.start_remote_forward(
                ForwardRequest {
                    host: second.clone(),
                    remote_port: 4000,
                    local_port: port_b,
                    preview: false,
                },
                cx,
            );
            assert_eq!(app.remote_forwards.len(), 2);

            let mut disabled_first = first.clone();
            disabled_first.enabled = false;
            app.update_remote_session_hosts(vec![disabled_first.clone(), second.clone()], cx);
            assert_eq!(app.remote_forwards.len(), 1);
            assert_eq!(app.remote_forwards[0].host.name, second.name);
            assert!(app.detected_ports.iter().all(|port| port.host == second.name));

            // Removed entirely, not merely disabled.
            app.update_remote_session_hosts(vec![second.clone()], cx);
            assert_eq!(app.remote_forwards.len(), 1);
            assert_eq!(app.remote_forwards[0].host.name, second.name);

            app.update_remote_session_hosts(vec![], cx);
            assert!(app.remote_forwards.is_empty());
            assert!(app.detected_ports.is_empty());
        })
    });
    drop(listener_a);
    drop(listener_b);
}

#[gpui::test]
fn a_transfer_preview_shows_branch_commits_and_selected_files(cx: &mut gpui::TestAppContext) {
    use crate::transfer::{
        LocalTransfer, TransferCommit, TransferFile, TransferFileKind, TransferPlan,
    };
    let app = settings_app(cx);
    let cx = cx.add_empty_window();
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            let saved = host("vps");
            app.remote_hosts = vec![saved.clone()];
            app.remote_hosts_skipped.clear();
            let local = LocalTransfer {
                root: PathBuf::from("/Users/me/project"),
                workspace: PathBuf::from("/Users/me/project"),
                branch: "main".into(),
                head: Some("abc".into()),
                origin: None,
                subdir: String::new(),
                files: vec![
                    TransferFile {
                        path: "src/main.rs".into(),
                        size: 120,
                        kind: TransferFileKind::Tracked,
                        secret: false,
                        selected: true,
                        too_large: false,
                    },
                    TransferFile {
                        path: ".env".into(),
                        size: 20,
                        kind: TransferFileKind::Ignored,
                        secret: true,
                        selected: false,
                        too_large: false,
                    },
                ],
                truncated: false,
            };
            let plan = TransferPlan {
                local,
                fresh: false,
                expected_head: Some("abcdef123456".into()),
                clone_url: None,
                bundle_needed: true,
                commits: vec![TransferCommit {
                    hash: "123".into(),
                    short: "123".into(),
                    subject: "local commit".into(),
                }],
                blocked: None,
            };
            app.server_transfer = Some(super::server_transfer_ui::ServerTransferDialog::test_ready(
                saved.clone(),
                saved.dir.clone(),
                PathBuf::from("/Users/me/project"),
                plan,
            ));
        })
    });
    draw(cx, &app);
    assert!(cx.debug_bounds("server-transfer-dialog").is_some());
    assert!(cx.debug_bounds("transfer-file-0").is_some());
    assert!(cx.debug_bounds("transfer-file-1").is_some());
}
