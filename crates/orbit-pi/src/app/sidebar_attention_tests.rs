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
