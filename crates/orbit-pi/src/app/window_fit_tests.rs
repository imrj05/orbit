//! The window's steps on the real view: what floats, what hides, and that
//! nothing the window did is mistaken for the reader's choice.

use super::window_fit::Step;
use super::*;
use crate::theme::{MotionPreference, Theme, ThemeId};

fn open(cx: &mut gpui::TestAppContext) -> (Entity<OrbitApp>, &mut gpui::VisualTestContext) {
    let mut theme = Theme::for_id(ThemeId::Orbit);
    theme.ui.motion = MotionPreference::Reduced;
    cx.update(|cx| {
        cx.set_global(theme);
        cx.set_global(crate::theme::AppearancePrefs::default());
        crate::bind_keys(cx);
    });
    let (app, cx) = cx.add_window_view(|window, cx| {
        let mut app = OrbitApp::new(cx);
        for dependency in &mut app.deps {
            dependency.installed = true;
        }
        app.setup_open = false;
        app.settings_open = false;
        // Not the arrangement another test saved.
        app.layout_restored = true;
        app.sidebar_visible = true;
        app.sidebar_width = px(284.);
        app.transcript.append_user_message("hello", Vec::new());
        app.input.read(cx).focus_handle(cx).focus(window, cx);
        app
    });
    crate::motion::panel::settle(crate::motion::panel::SIDEBAR, true);
    crate::motion::panel::settle(crate::motion::panel::RIGHT_DOCK, false);
    (app, cx)
}

fn resize(cx: &mut gpui::VisualTestContext, w: f32, h: f32) {
    cx.simulate_resize(gpui::size(px(w), px(h)));
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

#[gpui::test]
fn a_right_dock_floats_below_the_wide_step(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open(cx);
    app.update(cx, |app, cx| {
        app.sidepane.update(cx, |pane, cx| {
            pane.toggle(cx);
            pane.set_width(px(420.), cx);
        });
    });
    resize(cx, 1280., 800.);
    let beside = cx.debug_bounds("side-pane").expect("Review");
    let composer = cx.debug_bounds("composer-box").expect("composer");
    assert!(composer.right() <= beside.left());
    assert!(!cx.update(|_, cx| app.read(cx).dock_floats(cx)));

    resize(cx, 1200., 800.);
    assert_eq!(cx.update(|_, cx| app.read(cx).window_step), Step::Medium);
    let main = cx.update(|window, cx| app.read(cx).main_area_width(window, cx));
    assert_eq!(main, px(1200. - 284.), "a floating dock takes nothing from the page");
    let dock = cx.debug_bounds("floating-dock").expect("the dock floats");
    let slot = cx.debug_bounds("transcript-slot").expect("the conversation");
    assert!(slot.right() > dock.left(), "the conversation runs under the dock");
    let composer = cx.debug_bounds("composer-box").expect("composer");
    assert!(
        composer.right() <= dock.left(),
        "the composer moves clear: {composer:?} {dock:?}"
    );
    assert_eq!(cx.update(|_, cx| app.read(cx).covered_draft.clone()), None);
}

#[gpui::test]
fn typing_closes_a_dock_that_covers_the_composer(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open(cx);
    app.update(cx, |app, cx| app.toggle_side_pane(cx));
    resize(cx, 960., 700.);
    assert!(cx.update(|_, cx| app.read(cx).covered_draft.is_some()));
    cx.simulate_input("x");
    cx.run_until_parked();
    cx.update(|_, cx| {
        let app = app.read(cx);
        assert!(!app.sidepane.read(cx).is_open(), "the caret is in sight");
        assert_eq!(app.input.read(cx).text(), "x", "and the key is not lost");
    });
}

#[gpui::test]
fn escape_closes_a_floating_dock_and_returns_to_the_composer(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open(cx);
    app.update(cx, |app, cx| {
        app.toggle_side_pane(cx);
        app.busy = true;
    });
    resize(cx, 1100., 700.);
    cx.simulate_keystrokes("escape");
    cx.update(|window, cx| {
        let app = app.read(cx);
        assert!(!app.sidepane.read(cx).is_open());
        assert!(app.input.read(cx).focus_handle(cx).is_focused(window));
        assert!(!app.is_stopping(), "the run goes on");
    });
}

#[gpui::test]
fn a_narrow_window_opens_the_sidebar_over_the_page(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open(cx);
    resize(cx, 960., 700.);
    let beside = cx.debug_bounds("composer-box").expect("composer");
    assert!(beside.left() >= px(284.));

    resize(cx, 720., 700.);
    let composer = cx.debug_bounds("composer-box").expect("composer");
    assert!(composer.left() < px(284.), "the page takes the room: {composer:?}");
    assert!(composer.right() <= px(720.));
    cx.update(|_, cx| {
        let app = app.read(cx);
        assert!(app.sidebar_visible, "the reader's own choice stands");
        assert!(!app.active_sidebar_visible());
    });

    // Its toggle opens it over the page, which does not move.
    cx.update(|window, cx| app.update(cx, |app, cx| app.toggle_sidebar(window, cx)));
    resize(cx, 720., 700.);
    assert_eq!(cx.debug_bounds("sidebar-over").expect("over").size.width, px(284.));
    assert_eq!(cx.debug_bounds("composer-box"), Some(composer));
    cx.simulate_keystrokes("escape");
    assert!(!cx.update(|_, cx| app.read(cx).active_sidebar_visible()));

    // A click on the page closes it too.
    cx.update(|window, cx| app.update(cx, |app, cx| app.toggle_sidebar(window, cx)));
    resize(cx, 720., 700.);
    cx.simulate_click(gpui::point(px(650.), px(300.)), gpui::Modifiers::none());
    assert!(!cx.update(|_, cx| app.read(cx).active_sidebar_visible()));

    // Widening brings back what the reader had.
    resize(cx, 1300., 700.);
    assert!(cx.update(|_, cx| app.read(cx).active_sidebar_visible()));
    assert!(cx.debug_bounds("composer-box").expect("composer").left() >= px(284.));
}

#[gpui::test]
fn the_terminal_shortens_with_the_window_and_comes_back(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open(cx);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.terminal_panel.update(cx, |panel, cx| {
                panel.new_tab(window, cx);
                panel.set_height(px(400.), cx);
            });
        });
    });
    resize(cx, 1300., 900.);
    assert_eq!(cx.debug_bounds("terminal-panel").expect("strip").size.height, px(400.));
    resize(cx, 1300., 640.);
    let short = cx.debug_bounds("terminal-panel").expect("strip");
    let composer = cx.debug_bounds("composer-box").expect("composer");
    assert!(short.size.height < px(400.));
    assert!(composer.bottom() <= short.top() + px(1.), "{composer:?} {short:?}");
    resize(cx, 1300., 900.);
    assert_eq!(cx.debug_bounds("terminal-panel").expect("strip").size.height, px(400.));
}

/// A compact window has no room for Settings' list and detail side by side, so
/// it shows one at a time and nothing is clipped.
#[gpui::test]
fn settings_columns_take_turns_in_a_compact_window(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open(cx);
    app.update(cx, |app, _| {
        app.settings_open = true;
        app.settings_section = SettingsSection::Subagents;
        app.subagents = crate::subagent_file::builtin_agents();
    });
    resize(cx, 720., 640.);
    assert!(cx.debug_bounds("settings-detail").is_none(), "the list comes first");

    app.update(cx, |app, cx| {
        app.apply_subagent_action(subagents_ui::SubagentAction::Select("scout".into()), cx)
    });
    cx.run_until_parked();
    let detail = cx.debug_bounds("settings-detail").expect("the picked agent");
    assert!(detail.size.width >= px(400.) && detail.right() <= px(720.), "{detail:?}");

    let back = cx.debug_bounds("settings-detail-back").expect("a way back");
    cx.simulate_click(back.center(), gpui::Modifiers::none());
    cx.run_until_parked();
    assert!(cx.debug_bounds("settings-detail").is_none());

    // With room again, both show and there is nothing to go back to.
    resize(cx, 1200., 800.);
    assert!(cx.debug_bounds("settings-detail").is_some());
    assert!(cx.debug_bounds("settings-detail-back").is_none());
}

/// Usage shows in the top bar and nowhere else, on a new task and in a
/// conversation, with MCP servers configured or not.
#[gpui::test]
fn the_quota_shows_only_in_the_top_bar(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open(cx);
    let home = std::env::temp_dir().join(format!("orbit-quota-pill-{}", std::process::id()));
    std::fs::create_dir_all(home.join(".pi/agent")).unwrap();
    std::fs::write(
        home.join(".pi/agent/mcp.json"),
        r#"{"mcpServers":{"echo":{"command":"node","args":["--version"]}}}"#,
    )
    .unwrap();
    app.update(cx, |app, _| {
        app.mcp = crate::mcp::McpManager::load_in(&home, None);
        app.model_provider = "anthropic".into();
        app.quota.on_response(
            true,
            Some(&serde_json::json!({"providers": [{
                "provider": "anthropic", "kind": "subscription",
                "windows": [{"id": "session", "label": "5-hour session", "usedPercent": 90.0}]
            }]})),
            None,
        );
    });
    for (width, empty) in [(1300., false), (1301., true)] {
        app.update(cx, |app, _| {
            if empty {
                app.transcript = crate::transcript::Transcript::new();
            }
        });
        resize(cx, width, 800.);
        let pill = cx.debug_bounds("top-quota").expect("the pill");
        // The mark is the quota's own, so the pill is not showing MCP.
        let mark = cx.debug_bounds("status-quota-provider").expect("the provider");
        assert!(pill.contains(&mark.center()), "empty={empty}: {mark:?} {pill:?}");
        let row = cx.debug_bounds("composer-context-row").expect("the context row");
        assert!(!row.contains(&mark.center()));
    }
    app.update(cx, |app, cx| app.toggle_quota_popup(cx));
    assert!(cx.update(|_, cx| app.read(cx).quota_popup_tab == mcp_ui::QuotaPopupTab::Providers));
    let _ = std::fs::remove_dir_all(&home);
}
