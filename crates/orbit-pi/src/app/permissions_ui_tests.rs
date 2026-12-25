//! Settings → Permissions surface coverage.
//!
//! The store's parsing/writing is unit-tested in `crate::permissions`, and the
//! enforcement is `node --test`-covered in
//! `contrib/orbit-guard-extension/`. These tests cover the glue those cannot
//! see: the page paints at the minimum window size with rows, children and the
//! inline pattern form mounted, the scope chips switch what the page edits, and
//! the form rejects an empty pattern without persisting anything.
//!
//! The one-click persistence path (`set_family_action` → `Rules::save`) is a
//! thin wrapper over code covered in `crate::permissions::tests`; it is not
//! exercised here because a test that ran it would rewrite the real
//! `~/.orbit-pi/access-rules.json`.

use super::*;
use crate::permissions::{Action, Rules, Scope, Target};
use crate::theme::{Theme, ThemeId};

/// `debug_bounds` takes `&'static str`; these tests name rows by index.
fn name(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn open_page(cx: &mut gpui::TestAppContext) -> gpui::Entity<OrbitApp> {
    let app_ctx = cx;
    app_ctx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let cx = app_ctx.add_empty_window();
    let app = cx.update(|_, cx| cx.new(OrbitApp::new));
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.settings_open = true;
            // The mode is read from the machine's own store at launch; pin it
            // so "inherits" has one known meaning.
            app.access_mode = AccessMode::Supervised;
            // Opening the page re-reads the store and the agent files, so the
            // fixture is applied after it — the order a user sees when the page
            // is opened over an existing file.
            app.set_settings_section(SettingsSection::Permissions, cx);
            app.permission_rules = Rules::from_json(
                r#"{"version":1,"rules":[
                    {"scope":"any","target":"exec","pattern":"rm *","action":"deny"},
                    {"scope":"agent:worker","target":"exec","pattern":"","action":"allow"}
                ]}"#,
            );
            app.permission_agents = vec!["scout".to_string(), "worker".to_string()];
            cx.notify();
        });
    });
    app
}

#[gpui::test]
fn the_permissions_page_renders_the_scope_chips_rows_children_and_form(
    cx: &mut gpui::TestAppContext,
) {
    let cx = cx.add_empty_window();
    let app = open_page(cx);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| app.open_pattern_editor(Target::Edit, cx));
    });
    let viewport = gpui::size(px(960.), px(640.));
    cx.draw(point(px(0.), px(0.)), viewport, |_, _| app.clone().into_element());

    let title = cx
        .debug_bounds("settings-page-title")
        .expect("the Permissions header rendered");
    assert!(title.size.width > px(0.), "{title:?}");
    // The scope chips are the page's one navigation control.
    let chip = cx
        .debug_bounds("permissions-scope-0")
        .expect("the first scope chip rendered");
    assert!(chip.size.width > px(0.), "{chip:?}");
    // Every family has a four-state control; segment 0 is `Inherit`.
    let segment = cx
        .debug_bounds("permissions-family-exec-0-segment")
        .expect("the Commands control rendered");
    assert!(segment.size.width > px(0.), "{segment:?}");
    // The stored `rm *` child renders its own three-state control.
    let child = cx
        .debug_bounds("permissions-pattern-rm *-0-segment")
        .expect("the pattern rule's control rendered");
    assert!(child.size.width > px(0.), "{child:?}");
}

#[gpui::test]
fn the_scope_chips_switch_which_scope_the_page_edits(cx: &mut gpui::TestAppContext) {
    let cx = cx.add_empty_window();
    let app = open_page(cx);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            assert_eq!(
                app.scope_choices(),
                vec![
                    Scope::Any,
                    Scope::Session,
                    Scope::Agent("scout".into()),
                    Scope::Agent("worker".into()),
                ]
            );
            // The worker's own rule makes Commands Allow there; a main session
            // inherits the mode (Ask). That is what the row's `→ …` shows.
            app.set_permission_scope(Scope::Agent("worker".into()), cx);
            assert_eq!(
                app.permission_rules.effective_action(
                    &app.permission_scope,
                    Target::Exec,
                    app.access_mode
                ),
                Action::Allow
            );
            app.set_permission_scope(Scope::Session, cx);
            assert_eq!(
                app.permission_rules.effective_action(
                    &app.permission_scope,
                    Target::Exec,
                    app.access_mode
                ),
                Action::Ask
            );
            // A pattern form belongs to the scope it was opened in.
            app.open_pattern_editor(Target::Exec, cx);
            app.set_permission_scope(Scope::Any, cx);
            assert!(app.pattern_editor.is_none());
        });
    });
}

#[gpui::test]
fn an_empty_pattern_is_rejected_and_the_form_stays_open(cx: &mut gpui::TestAppContext) {
    let cx = cx.add_empty_window();
    let app = open_page(cx);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.set_permission_scope(Scope::Agent("scout".into()), cx);
            app.open_pattern_editor(Target::Exec, cx);
            assert_eq!(
                app.pattern_editor.as_ref().map(|editor| editor.target),
                Some(Target::Exec)
            );
            // "Every call" is the family row above this form, not a pattern, so
            // submitting nothing stores nothing and keeps the form open.
            app.add_pattern(cx);
            assert_eq!(
                app.permission_rules
                    .pattern_rules(&Scope::Agent("scout".into()), Target::Exec)
                    .len(),
                0
            );
            assert!(app.pattern_editor.is_some());

            // The form's action is editable before anything is added.
            app.set_pattern_action(Action::Allow, cx);
            assert_eq!(
                app.pattern_editor.as_ref().map(|editor| editor.action),
                Some(Action::Allow)
            );
            app.cancel_pattern_editor(cx);
            assert!(app.pattern_editor.is_none());
        });
    });
}

/// Geometry the paint test cannot see: a row is two lines tall, and the
/// four-state control sits inside the row at both the minimum window and a
/// roomy one. This is the class of bug a screenshot would catch (a collapsed
/// row, a control clipped past the board's edge), so it is asserted directly.
#[gpui::test]
fn every_row_is_two_lines_and_its_control_stays_inside(cx: &mut gpui::TestAppContext) {
    let cx = cx.add_empty_window();
    let app = open_page(cx);
    for viewport in [
        gpui::size(px(960.), px(640.)),
        gpui::size(px(1440.), px(900.)),
    ] {
        cx.draw(point(px(0.), px(0.)), viewport, |_, _| app.clone().into_element());
        let row = cx
            .debug_bounds("permissions-family-exec")
            .expect("the Commands row rendered");
        assert!(
            row.size.height > px(40.),
            "a family row is label + control: {row:?}"
        );
        let right = row.origin.x + row.size.width + px(1.);
        for index in 0..4 {
            let segment = cx
                .debug_bounds(name(format!("permissions-family-exec-{index}-segment")))
                .expect("every state has a segment");
            assert!(segment.size.width > px(0.), "{segment:?}");
            assert!(segment.origin.x >= row.origin.x - px(1.), "{segment:?}");
            assert!(
                segment.origin.x + segment.size.width <= right,
                "segment {index} escapes its row at {viewport:?}: {segment:?} vs {row:?}"
            );
        }
    }
}

/// Many agents must wrap the chips, not widen the page.
#[gpui::test]
fn the_scope_chips_wrap_inside_the_page(cx: &mut gpui::TestAppContext) {
    let cx = cx.add_empty_window();
    let app = open_page(cx);
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            app.permission_agents = (0..8)
                .map(|index| format!("agent-{index}"))
                .collect::<Vec<_>>();
        });
    });
    let viewport = gpui::size(px(960.), px(640.));
    cx.draw(point(px(0.), px(0.)), viewport, |_, _| app.clone().into_element());
    let first = cx
        .debug_bounds("permissions-scope-0")
        .expect("the scope row rendered");
    let last = cx
        .debug_bounds(name("permissions-scope-9".to_string()))
        .expect("the last agent chip rendered");
    assert!(
        last.origin.y > first.origin.y,
        "ten chips cannot fit one line at 960px: {first:?} {last:?}"
    );
    for index in 0..10 {
        let chip = cx
            .debug_bounds(name(format!("permissions-scope-{index}")))
            .expect("chip");
        assert!(chip.origin.x >= px(0.), "{chip:?}");
        assert!(
            chip.origin.x + chip.size.width <= viewport.width,
            "chip {index} is clipped: {chip:?}"
        );
    }
}

/// Render policy and grant reports separately. No helper runs, no OS prompt
/// opens, and the fixture never writes the user's real policy.
#[gpui::test]
fn computer_use_controls_distinguish_policy_installation_and_os_grants(
    cx: &mut gpui::TestAppContext,
) {
    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    struct SectionProbe(Entity<OrbitApp>, bool);
    impl Render for SectionProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.0
                .read(cx)
                .computer_use_section(*theme::get(cx), self.0.clone(), self.1)
        }
    }
    let app = cx.update(|cx| cx.new(OrbitApp::new));
    for (enabled, installed, ax, block_buttons) in [
        (None, true, None, false),        // an unreadable policy isn't off
        (Some(false), false, None, false), // setup guidance only
        (Some(true), false, None, false), // even a removed helper can be disabled
        (Some(false), true, None, false), // old helper failed its enabling probe
        (Some(true), true, None, false),  // unreadable status is not a grant
        (Some(true), true, Some(false), true), // no need to request Accessibility
        (Some(true), true, Some(false), false),
        (Some(true), true, Some(true), false),
    ] {
        // Debug selectors live on a window frame; don't reuse an earlier fixture's bounds.
        let cx = cx.add_empty_window();
        cx.update(|_, cx| {
            app.update(cx, |view, _| {
                view.computer_permissions = Some(match enabled {
                    Some(enabled) => Ok(serde_json::from_value(serde_json::json!({
                        "enabled": enabled, "blocked": if block_buttons { vec!["buttons", "press"] } else { vec![] }
                    }))
                    .unwrap()),
                    None => Err("fixture: invalid policy".into()),
                });
                view.computer_grants.report = Some(match ax {
                    Some(accessibility) => Ok(crate::computer_permissions::DevicePermissions {
                        screen: true,
                        accessibility,
                        input_monitoring: None,
                        clipboard: None,
                        post_events: None,
                        clipboard_asks: None,
                    }),
                    None => Err("unsupported command".into()),
                });
            });
        });
        cx.draw(
            point(px(0.), px(0.)),
            gpui::size(px(620.), px(960.)),
            |_, cx| cx.new(|_| SectionProbe(app.clone(), installed)).into_element(),
        );
        let active = enabled == Some(true) && installed;
        assert_eq!(
            cx.debug_bounds("computer-use-master").is_some(),
            enabled == Some(true) || (enabled.is_some() && installed)
        );
        // Request permissions is always beside Check again; it is only
        // enabled when something it can ask for is missing.
        assert_eq!(cx.debug_bounds("computer-use-request").is_some(), active);
        assert_eq!(
            cx.debug_bounds("computer-use-request-enabled").is_some(),
            active && ax == Some(false) && !block_buttons
        );
        assert_eq!(cx.debug_bounds("computer-use-check").is_some(), active);
        for op in ["snapshot", "buttons", "press", "record"] {
            assert_eq!(
                cx.debug_bounds(name(format!("computer-permission-{op}")))
                    .is_some(),
                active,
                "{op} is only relevant when the installed feature is enabled"
            );
        }
    }
}

/// Full access is answered before the rule table, so the page states what the
/// mode does instead of rendering rows whose settings cannot take effect.
#[gpui::test]
fn full_access_replaces_the_rule_board_with_a_statement(cx: &mut gpui::TestAppContext) {
    let cx = cx.add_empty_window();
    let app = open_page(cx);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.access_mode = AccessMode::FullAccess;
            cx.notify();
        });
    });
    let viewport = gpui::size(px(960.), px(640.));
    cx.draw(point(px(0.), px(0.)), viewport, |_, _| app.clone().into_element());
    assert!(
        cx.debug_bounds("permissions-family-exec").is_none(),
        "no family rows under Full access"
    );
    assert!(
        cx.debug_bounds("permissions-scope-0").is_none(),
        "no scope chips under Full access"
    );
    // The baseline row is still there, so the mode can be changed back.
    assert!(cx.debug_bounds("settings-page-title").is_some());
}

/// The full-screen and clipboard switches ask for a policy edit of their own
/// capability (recorded, never written to the real file, in tests).
#[cfg(target_os = "macos")]
#[gpui::test]
fn the_full_screen_and_clipboard_switches_ask_for_their_capability(
    cx: &mut gpui::TestAppContext,
) {
    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    struct SectionProbe(Entity<OrbitApp>);
    impl Render for SectionProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.0
                .read(cx)
                .computer_use_section(*theme::get(cx), self.0.clone(), true)
        }
    }
    let app = cx.update(|cx| cx.new(OrbitApp::new));
    cx.update(|cx| {
        app.update(cx, |view, _| {
            view.computer_permissions_busy = false;
            view.computer_permissions = Some(Ok(serde_json::from_value(serde_json::json!({
                "version": 2, "enabled": true, "blocked": [], "autonomous": ["clipboard"]
            }))
            .unwrap()));
        });
    });
    // The probe is the window's root, so a click hit-tests the section.
    let (_, cx) = cx.add_window_view(|_, _| SectionProbe(app.clone()));
    cx.run_until_parked();
    for id in ["computer-use-full-screen", "computer-use-clipboard"] {
        let bounds = cx.debug_bounds(id).expect("the switch");
        cx.simulate_click(bounds.center(), gpui::Modifiers::none());
    }
    cx.update(|_, cx| {
        assert_eq!(
            app.read(cx).computer_changes,
            vec![
                super::permissions_ui::ComputerChange::Autonomous("screen", true),
                super::permissions_ui::ComputerChange::Autonomous("clipboard", false),
            ]
        );
    });
}

/// Accessibility can read granted while posting clicks and keys is not yet
/// allowed: only then, and only while app or full-screen control is on, does
/// the page say so under the status rows, with Request permissions beside it.
#[gpui::test]
fn post_events_missing_shows_its_note(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    struct SectionProbe(Entity<OrbitApp>);
    impl Render for SectionProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.0
                .read(cx)
                .computer_use_section(*theme::get(cx), self.0.clone(), true)
        }
    }
    let app = cx.update(|cx| cx.new(OrbitApp::new));
    for (autonomous, accessibility, post_events, shown) in [
        (serde_json::json!(["app"]), true, Some(false), true),
        (serde_json::json!(["screen"]), true, Some(false), true),
        (serde_json::json!(["app"]), true, Some(true), false),
        (serde_json::json!(["app"]), true, None, false), // an older helper doesn't report it
        (serde_json::json!(["app"]), false, Some(false), false), // Accessibility's own row says it
        (serde_json::json!([]), true, Some(false), false), // nothing posts events
        (serde_json::json!(["clipboard"]), true, Some(false), false),
    ] {
        let cx = cx.add_empty_window();
        cx.update(|_, cx| {
            app.update(cx, |view, _| {
                view.computer_permissions = Some(Ok(serde_json::from_value(serde_json::json!({
                    "version": 2, "enabled": true, "blocked": [], "autonomous": autonomous
                }))
                .unwrap()));
                view.computer_grants.report = Some(Ok(crate::computer_permissions::DevicePermissions {
                    screen: true,
                    accessibility,
                    input_monitoring: Some(true),
                    clipboard: Some(true),
                    post_events,
                    clipboard_asks: None,
                }));
            });
        });
        cx.draw(
            point(px(0.), px(0.)),
            gpui::size(px(620.), px(1400.)),
            |_, cx| cx.new(|_| SectionProbe(app.clone())).into_element(),
        );
        let what = format!("{autonomous}, accessibility {accessibility}, post_events {post_events:?}");
        assert_eq!(cx.debug_bounds("computer-post-events-off").is_some(), shown, "{what}");
        if shown {
            assert!(cx.debug_bounds("computer-use-request-enabled").is_some(), "Request permissions: {what}");
        } else if accessibility {
            assert!(cx.debug_bounds("computer-use-request-disabled").is_some(), "nothing to ask: {what}");
        }
    }
}

/// Saving a switch, a check in flight and the first check on page open must
/// not move anything: no busy text beside the switches, no "Checking…" row
/// inserted, the status rows there before the first report, and both buttons
/// always present (disabled while busy).
#[gpui::test]
fn computer_use_section_keeps_its_layout_while_busy_or_checking(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    struct SectionProbe(Entity<OrbitApp>);
    impl Render for SectionProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.0
                .read(cx)
                .computer_use_section(*theme::get(cx), self.0.clone(), true)
        }
    }
    let app = cx.update(|cx| cx.new(OrbitApp::new));
    let granted = crate::computer_permissions::DevicePermissions {
        screen: true,
        accessibility: true,
        input_monitoring: None,
        clipboard: None,
        post_events: None,
        clipboard_asks: None,
    };
    let mut layout = None;
    // (busy saving, check pending, report in hand, Check again enabled)
    for (busy, pending, reported, check) in [
        (false, false, true, true),
        (true, false, true, false),
        (false, true, true, false),
        (false, true, false, false),
        (true, false, false, false),
    ] {
        let cx = cx.add_empty_window();
        cx.update(|_, cx| {
            app.update(cx, |view, _| {
                view.computer_permissions = Some(Ok(serde_json::from_value(serde_json::json!({
                    "version": 2, "enabled": true, "blocked": [], "autonomous": []
                }))
                .unwrap()));
                view.computer_permissions_busy = busy;
                view.computer_grants.pending = pending;
                view.computer_grants.report = reported.then_some(Ok(granted));
            });
        });
        cx.draw(
            point(px(0.), px(0.)),
            gpui::size(px(620.), px(1400.)),
            |_, cx| cx.new(|_| SectionProbe(app.clone())).into_element(),
        );
        let what = format!("busy {busy}, pending {pending}, reported {reported}");
        for id in ["computer-status-screen", "computer-status-accessibility"] {
            assert!(cx.debug_bounds(id).is_some(), "{id}: {what}");
        }
        assert!(cx.debug_bounds("computer-use-request-disabled").is_some(), "{what}");
        let check = if check { "computer-use-check-enabled" } else { "computer-use-check-disabled" };
        assert!(cx.debug_bounds(check).is_some(), "{check}: {what}");
        let bounds: Vec<_> = [
            "computer-use-master",
            "computer-use-app-control",
            "computer-status-accessibility",
            "computer-use-request",
            "computer-use-check",
            "computer-permission-snapshot",
            "computer-permission-record",
        ]
        .into_iter()
        .map(|id| cx.debug_bounds(id).unwrap_or_else(|| panic!("{id}: {what}")))
        .collect();
        match &layout {
            None => layout = Some(bounds),
            Some(first) => assert_eq!(first, &bounds, "the section moved: {what}"),
        }
    }
}

#[gpui::test]
fn the_sandbox_switch_is_saved_and_named_wherever_the_mode_is(cx: &mut gpui::TestAppContext) {
    if !crate::sandbox::supported() {
        return;
    }
    let cx = cx.add_empty_window();
    let app = open_page(cx);
    let viewport = gpui::size(px(960.), px(2400.));
    cx.draw(point(px(0.), px(0.)), viewport, |_, _| app.clone().into_element());
    assert!(cx.debug_bounds("sandbox-row").is_some());

    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            assert!(!app.session_sandboxed(), "off until turned on");
            app.set_sandbox(true, cx);
            assert!(crate::sandbox::enabled());
            assert!(app.session_sandboxed());
            let working = app.access_label();
            app.execution.sandbox_failed = true;
            assert_ne!(app.access_label(), working, "it does not claim to work");
            assert_ne!(app.access_label(), app.access_mode.label());
            app.execution.sandbox_failed = false;
            assert_ne!(
                AccessMode::FullAccess.description_in(true),
                AccessMode::FullAccess.description_in(false),
                "Full access no longer promises to never ask"
            );
            app.remote = Some(crate::remote_hosts::RemoteHost {
                name: "vps".into(),
                ssh: "vps.example".into(),
                user: None,
                port: None,
                dir: "/srv/app".into(),
                enabled: true,
                local_dir: None,
            });
            assert!(!app.session_sandboxed(), "a host has none yet");
            app.remote = None;
            app.refresh_sandbox_saved(cx);
        });
    });
    let draw = |cx: &mut gpui::VisualTestContext| {
        cx.draw(point(px(0.), px(0.)), viewport, |_, _| app.clone().into_element());
    };
    draw(cx);
    assert!(cx.debug_bounds("sandbox-saved-none").is_some());
    let file = crate::platform::home_dir().join(".orbit-pi/sandbox-allow.json");
    std::fs::write(&file, r#"{"sites":["a.com"],"folders":["/x/y"]}"#).unwrap();
    cx.update(|_, cx| app.update(cx, |app, cx| app.refresh_permissions(cx)));
    draw(cx);
    assert!(cx.debug_bounds("sandbox-saved-none").is_none());
    assert!(cx.debug_bounds("sandbox-saved-1").is_some());
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            assert_eq!(crate::access::remembered_approvals(), ["a.com", "/x/y"], "Privacy counts them");
            app.forget_sandbox_saved(crate::sandbox::SavedKind::Site, "a.com", cx);
            assert_eq!(app.sandbox_saved.len(), 1);
            assert!(crate::sandbox::saved().sites.is_empty());
            app.clear_remembered_approvals(cx);
            assert_eq!(crate::sandbox::saved(), crate::sandbox::Saved::default());
        });
    });
    std::fs::write(&file, "{broken").unwrap();
    cx.update(|_, cx| app.update(cx, |app, cx| app.refresh_permissions(cx)));
    draw(cx);
    assert!(cx.debug_bounds("sandbox-saved-damaged").is_some());
    std::fs::remove_file(&file).unwrap();
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.set_sandbox(false, cx);
            assert!(!crate::sandbox::enabled());
            assert!(!app.session_sandboxed());
        });
    });
}
