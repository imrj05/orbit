//! The MCP editor's drawer: where it sits, and that closing it is never an
//! accident.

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
    let (app, cx) = cx.add_window_view(|_, cx| {
        let mut app = OrbitApp::new(cx);
        for dependency in &mut app.deps {
            dependency.installed = true;
        }
        app.setup_open = false;
        app.settings_open = true;
        app.settings_section = SettingsSection::Mcp;
        app
    });
    cx.simulate_resize(gpui::size(px(1200.), px(800.)));
    cx.update(|window, cx| app.update(cx, |app, cx| app.mcp_add(window, cx)));
    settle(cx);
    (app, cx)
}

fn settle(cx: &mut gpui::VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn is_open(app: &Entity<OrbitApp>, cx: &mut gpui::VisualTestContext) -> bool {
    cx.read(|cx| app.read(cx).mcp_editor.is_some())
}

#[gpui::test]
fn the_drawer_sits_on_the_right_edge_and_leaves_the_page_in_sight(cx: &mut gpui::TestAppContext) {
    let (_app, cx) = open(cx);
    let drawer = cx.debug_bounds("mcp-editor-drawer").expect("drawer");
    assert_eq!(drawer.right(), px(1200. - 8.));
    assert_eq!(drawer.size.width, px(400.));
    assert_eq!(drawer.bottom(), px(800. - 8.));

    // The smallest window still shows a strip of the page beside it.
    cx.simulate_resize(gpui::size(px(720.), px(640.)));
    settle(cx);
    let drawer = cx.debug_bounds("mcp-editor-drawer").expect("drawer");
    assert!(drawer.left() >= px(48.) && drawer.right() <= px(720.), "{drawer:?}");
    assert!(drawer.bottom() <= px(640.), "{drawer:?}");
}

#[gpui::test]
fn a_click_on_the_page_closes_only_an_unedited_form(cx: &mut gpui::TestAppContext) {
    let page = gpui::point(px(500.), px(400.));
    let (app, cx) = open(cx);
    cx.simulate_click(page, gpui::Modifiers::none());
    assert!(!is_open(&app, cx), "nothing typed, nothing to lose");

    cx.update(|window, cx| app.update(cx, |app, cx| app.mcp_add(window, cx)));
    settle(cx);
    cx.simulate_input("github");
    cx.simulate_click(page, gpui::Modifiers::none());
    assert!(is_open(&app, cx), "a typed name survives a stray click");

    // A deliberate close still closes it.
    app.update(cx, |app, cx| app.mcp_editor_close(cx));
    assert!(!is_open(&app, cx));
}

#[gpui::test]
fn escape_closes_the_drawer(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open(cx);
    cx.simulate_input("github");
    cx.simulate_keystrokes("escape");
    settle(cx);
    assert!(!is_open(&app, cx));
    assert!(cx.read(|cx| app.read(cx).settings_open), "and only the drawer");
}
