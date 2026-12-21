//! The sidebar's attention filter, through the real render path.
//!
//! The pure queue rules live in `attention.rs`. This file pins the part a pure
//! test cannot see: the list the frame paints and the list the cursor walks are
//! the same narrowed list. The first build painted every session under a
//! "Needs review" header because the render built its own session snapshot.

use super::*;
use std::path::PathBuf;
use std::time::SystemTime;

fn session(id: &str) -> SessionInfo {
    SessionInfo {
        path: PathBuf::from(format!("/sessions/{id}.jsonl")),
        id: id.to_string(),
        cwd: PathBuf::from("/work/attention-test"),
        title: format!("Session {id}"),
        first_message: String::new(),
        modified: SystemTime::UNIX_EPOCH,
    }
}

#[gpui::test]
fn a_queue_narrows_the_painted_list_and_navigation_alike(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};

    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let (app, cx) = cx.add_window_view(|_, cx| OrbitApp::new(cx));
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            for dependency in &mut app.deps {
                dependency.installed = true;
            }
            app.setup_open = false;
            app.settings_open = false;
            app.sidebar_visible = true;
            app.workspaces = vec![PathBuf::from("/work/attention-test")];
            app.sessions = vec![session("read"), session("unread"), session("quiet")];
            app.current_session_path = None;
            app.sidebar_archived_filter = SidebarArchivedFilter::Show;
            app.awaiting_review
                .insert(PathBuf::from("/sessions/unread.jsonl"), ReviewMark::Done);
        });
    });
    let draw = |cx: &mut gpui::VisualTestContext| {
        let _ = cx.draw(
            point(px(0.), px(0.)),
            gpui::size(px(1200.), px(820.)),
            |_, _| app.clone().into_element(),
        );
    };
    draw(cx);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            assert_eq!(
                app.attention_counts()
                    .get(attention::AttentionQueue::Review),
                1
            );
            app.set_sidebar_attention(Some(attention::AttentionQueue::Review), cx);
        });
    });
    draw(cx);
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            assert_eq!(
                app.sidebar_list.item_count(),
                1,
                "the painted list holds the queue's one session, not every session"
            );
            let navigable: Vec<String> =
                app.navigable_sessions().into_iter().map(|s| s.id).collect();
            assert_eq!(navigable, ["unread"], "the cursor walks the same list");
        });
    });
    // A second click on the active queue gives the full list back.
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            let next =
                attention::toggle_filter(app.sidebar_attention, attention::AttentionQueue::Review);
            app.set_sidebar_attention(next, cx);
        });
    });
    draw(cx);
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            assert_eq!(app.sidebar_attention, None);
            // Every session is listed again. (Whether a project group shows
            // its rows is the grouped list's own collapse rule, not ours.)
            assert_eq!(app.sidebar_sessions_filtered().len(), 3);
        });
    });
}

/// The search row, the section row and the session rows share the rail's two
/// edges: labels start on one column, and the keycap, the sort glyph and the
/// rows' ages end on one.
#[gpui::test]
fn the_rail_rows_share_their_leading_and_trailing_edges(cx: &mut gpui::TestAppContext) {
    use crate::theme::{tokens::ButtonSize, Theme, ThemeId};

    let theme = Theme::for_id(ThemeId::Orbit);
    cx.update(|cx| cx.set_global(theme));
    let (app, cx) = cx.add_window_view(|_, cx| {
        let mut app = OrbitApp::new(cx);
        // Not the arrangement another test saved.
        app.layout_restored = true;
        app
    });
    cx.simulate_resize(gpui::size(px(1200.), px(800.)));
    cx.run_until_parked();
    app.update(cx, |app, cx| {
        for dependency in &mut app.deps {
            dependency.installed = true;
        }
        app.setup_open = false;
        app.settings_open = false;
        app.sidebar_visible = true;
        app.sidebar_group_by = SidebarGroupBy::OneList;
        app.workspaces = vec![PathBuf::from("/work/attention-test")];
        app.sessions = vec![session("one")];
        app.sidebar_archived_filter = SidebarArchivedFilter::Show;
        app.sidebar_show_updated = true;
        crate::motion::panel::settle(crate::motion::panel::SIDEBAR, true);
        cx.notify();
    });
    cx.run_until_parked();

    let mut bounds = |id: &'static str| cx.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
    let close = |a: gpui::Pixels, b: gpui::Pixels| (a - b).abs() <= px(1.);

    let age = bounds("session-status-text").right();
    let keycap = bounds("sidebar-palette-shortcut").right();
    // The glyph is centred in its button, so its edge is in from the frame's.
    let slack = (ButtonSize::Default.height(&theme)
        - ButtonSize::Default.icon_size().px(&theme))
        / 2.;
    let sort = bounds("sidebar-options").right() - slack;
    assert!(close(keycap, age), "the keycap ends on the ages' edge");
    // One px past the edge: the drawing's own side bearing.
    assert!(close(sort, age + px(1.)), "the sort glyph ends on the ages' edge");

    let label = bounds("sidebar-section-label").left();
    let title = bounds("session-title").left();
    let tile = bounds("sidebar-new-session-tile");
    let query = bounds("sidebar-search-query").left();
    assert!(
        close(label, tile.left()),
        "the section label starts on the tile's edge"
    );
    assert!(
        close(label, title),
        "the section label starts on the titles' edge"
    );
    let text = tile.right() + sidebar::sidebar_tile_gap(&theme);
    assert!(
        close(query, text),
        "the search text starts on the labels' column"
    );

    // Down the column, every line is one even step from the last, whatever
    // kind of row the list starts with.
    for (group, first) in [
        (SidebarGroupBy::OneList, "session-title"),
        (SidebarGroupBy::Workspace, "sidebar-project-chevron"),
    ] {
        app.update(cx, |app, cx| {
            app.sidebar_group_by = group;
            cx.notify();
        });
        cx.run_until_parked();
        let lines = [
            "sidebar-new-session-tile",
            "sidebar-search-query",
            "sidebar-section-label",
            first,
        ]
        .map(|id| cx.debug_bounds(id).unwrap_or_else(|| panic!("{id}")).center().y);
        let steps = [1, 2, 3].map(|ix| lines[ix] - lines[ix - 1]);
        for step in steps {
            assert!((step - steps[0]).abs() <= px(1.5), "{first}: {steps:?}");
        }
    }
}

/// The section comes and goes as runs start and settle. It must not move the
/// session list when it does: a row that slides under the pointer between a
/// look and a click opens the wrong session (seen three times in the first
/// live test). So the section docks below the list, and the list's head stays
/// put whether the section is there or not.
#[gpui::test]
fn the_section_appearing_does_not_move_the_session_list(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};

    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let (app, cx) = cx.add_window_view(|_, cx| OrbitApp::new(cx));
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            for dependency in &mut app.deps {
                dependency.installed = true;
            }
            app.setup_open = false;
            app.settings_open = false;
            app.sidebar_visible = true;
            app.workspaces = vec![PathBuf::from("/work/attention-test")];
            app.sessions = vec![session("a"), session("b")];
            app.current_session_path = None;
            app.sidebar_archived_filter = SidebarArchivedFilter::Show;
        });
    });
    let draw = |cx: &mut gpui::VisualTestContext| {
        let _ = cx.draw(
            point(px(0.), px(0.)),
            gpui::size(px(1200.), px(820.)),
            |_, _| app.clone().into_element(),
        );
    };
    draw(cx);
    assert!(
        cx.debug_bounds("sidebar-attention").is_none(),
        "nothing waits, so no section"
    );
    let before = cx
        .debug_bounds("sidebar-session-count")
        .expect("the list header is painted");

    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            app.awaiting_review
                .insert(PathBuf::from("/sessions/b.jsonl"), ReviewMark::Done);
        });
    });
    draw(cx);
    let section = cx
        .debug_bounds("sidebar-attention")
        .expect("an unread result brings the section in");
    let after = cx
        .debug_bounds("sidebar-session-count")
        .expect("the list header is still painted");
    assert_eq!(
        before.origin, after.origin,
        "the list's head must not move when the section appears"
    );
    assert!(
        section.origin.y > after.origin.y,
        "the section sits below the list, not above it"
    );
}

/// The footer shows today's spend without Usage ever being opened, and never
/// in place of an offline pi's status.
#[cfg(unix)]
#[gpui::test]
fn the_footer_shows_todays_spend_without_opening_usage(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().unwrap();
    let sessions = dir.path().join("sessions");
    std::fs::create_dir_all(sessions.join("--tmp--")).unwrap();
    let now = chrono::Utc::now().to_rfc3339();
    std::fs::write(
        sessions.join("--tmp--/a.jsonl"),
        format!(
            r#"{{"type":"message","timestamp":"{now}","message":{{"role":"assistant","usage":{{"input":10,"output":5,"totalTokens":15,"cost":{{"total":0.5}}}},"stopReason":"stop"}}}}"#
        ) + "\n",
    )
    .unwrap();
    let pi = dir.path().join("pi");
    std::fs::write(&pi, "#!/bin/sh\ncat > /dev/null\n").unwrap();
    std::fs::set_permissions(&pi, std::fs::Permissions::from_mode(0o755)).unwrap();

    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let (app, cx) = cx.add_window_view(|_, cx| {
        let mut app = OrbitApp::new(cx);
        for dependency in &mut app.deps {
            dependency.installed = true;
        }
        app.setup_open = false;
        app.settings_open = false;
        app.sidebar_visible = true;
        app.client = None;
        app.today_spend = crate::usage::today::TodaySpend::new(Some(sessions));
        app
    });
    cx.simulate_resize(gpui::size(px(1200.), px(800.)));
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.update(cx, |app, cx| {
        app.today_spend.tick(true);
        cx.notify();
        app.today_spend.current().is_none()
    }) {
        assert!(Instant::now() < deadline, "today's spend never loaded");
        std::thread::sleep(Duration::from_millis(5));
    }
    cx.run_until_parked();
    assert!(cx.debug_bounds("sidebar-today-spend").is_none(), "pi is offline");

    app.update(cx, |app, cx| {
        let client = PiClient::spawn_with_bin(pi.to_str().unwrap(), dir.path(), None).unwrap();
        app.adopt_client(client);
        cx.notify();
    });
    cx.run_until_parked();
    let line = cx.debug_bounds("sidebar-today-spend").expect("spend line");
    let footer = cx.debug_bounds("sidebar-footer").expect("footer");
    assert!(line.left() >= footer.left() - px(4.) && line.right() < footer.right());
    assert!(line.top() >= footer.top() && line.bottom() <= footer.bottom());
    assert_eq!(
        app.read_with(cx, |app, cx| app.usage.read(cx).scan_requests()),
        0,
        "the footer must not start the full scan"
    );
}
