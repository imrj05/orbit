//! Regression test: the top bar's dirty-tree `+N −N` chip opens the Git page's
//! Changes tab, so the counts reveal the files they name instead of opening
//! Review. The clean panel glyph remains the Review toggle.

use super::*;
use crate::theme::{Theme, ThemeId};

fn test_app(cx: &mut gpui::TestAppContext) -> Entity<OrbitApp> {
    cx.update(|cx| {
        cx.set_global(Theme::for_id(ThemeId::Orbit));
        cx.new(OrbitApp::new)
    })
}

#[gpui::test]
fn dirty_counts_open_the_git_changes_tab(cx: &mut gpui::TestAppContext) {
    let app = test_app(cx);
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            app.open_git_changes(cx);

            assert!(app.git_open, "the Git page must open");
            assert_eq!(
                app.git_panel.read(cx).active_tab_index(),
                0,
                "the counts open Changes, not another tab",
            );
            assert!(
                !app.sidepane.read(cx).is_open(),
                "Review must close when the Git page takes the window",
            );
        });
    });
}

/// The chip follows git, so committing clears it whatever the session edited.
#[gpui::test]
fn the_chip_shows_only_while_git_reports_changes(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let cx = cx.add_empty_window();
    let app = cx.update(|_, cx| cx.new(OrbitApp::new));
    let viewport = cx.update(|window, _| window.viewport_size());
    for changes in [2, 0] {
        app.update(cx, |app, cx| {
            for dependency in &mut app.deps {
                dependency.installed = true;
            }
            app.transcript.append_user_message("hello", Vec::new());
            app.git_activity.changes = changes;
            cx.notify();
        });
        let _ = cx.draw(gpui::point(px(0.), px(0.)), viewport, |_, _| app.clone().into_element());
        assert_eq!(cx.debug_bounds("header-changes").is_some(), changes > 0, "{changes}");
    }
}
