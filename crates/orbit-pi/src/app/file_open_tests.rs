//! Where a file named in the transcript opens.

use super::file_menu::inspect;
use super::*;
use crate::theme::{MotionPreference, Theme, ThemeId};
use crate::transcript_view::FileAction;
use serde_json::json;

/// A project with `src/main.rs`, and a file beside it that is not part of it.
fn project() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("work");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(root.join("tool"), b"\x7fELF\0\0").unwrap();
    std::fs::write(dir.path().join("outside.txt"), "no").unwrap();
    (dir, root)
}

#[test]
fn only_a_file_inside_the_project_counts_as_the_projects() {
    let (dir, root) = project();
    let main = inspect(&root.join("src/main.rs"), &root).unwrap();
    assert_eq!(main.in_project.as_deref(), Some("src/main.rs"));
    assert!(main.viewable && !main.is_dir);

    // `..` does not smuggle an outside file in.
    let outside = inspect(&root.join("../outside.txt"), &root).unwrap();
    assert_eq!(outside.in_project, None);

    assert!(inspect(&root.join("src"), &root).unwrap().is_dir);
    assert!(!inspect(&root.join("tool"), &root).unwrap().viewable);
    assert!(inspect(&root.join("gone.rs"), &root).is_none());

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.path().join("outside.txt"), root.join("link")).unwrap();
        assert_eq!(inspect(&root.join("link"), &root).unwrap().in_project, None);
    }
    let _ = dir;
}

/// The app on a chat that read and wrote `src/main.rs`, with its index built.
fn chat<'a>(
    root: &Path,
    cx: &'a mut gpui::TestAppContext,
) -> (Entity<OrbitApp>, &'a mut gpui::VisualTestContext) {
    let mut theme = Theme::for_id(ThemeId::Orbit);
    theme.ui.motion = MotionPreference::Reduced;
    cx.update(|cx| {
        cx.set_global(theme);
        cx.set_global(crate::theme::AppearancePrefs::default());
        crate::bind_keys(cx);
    });
    let root = root.to_path_buf();
    let (app, cx) = cx.add_window_view(|_, cx| {
        let mut app = OrbitApp::new(cx);
        for dependency in &mut app.deps {
            dependency.installed = true;
        }
        app.setup_open = false;
        app.current_workspace = Some(root.clone());
        app.current_session_path = Some(root.join("chat.jsonl"));
        app.transcript.load_from(&json!({"messages":[
            {"role":"user","content":[{"type":"text","text":"fix it"}]},
            {"role":"assistant","content":[
                {"type":"toolCall","id":"w","name":"write","arguments":{"path":"src/main.rs","content":"a"}}]},
            {"role":"toolResult","toolCallId":"w","content":[{"type":"text","text":"ok"}]},
            {"role":"assistant","content":[{"type":"text","text":"Fixed `main.rs`."}]}
        ]}));
        app.transcript
            .set_review_card_scope(Some(0), Some(&root), false);
        app.transcript
            .set_review_card_worktree_files(0, vec![("src/main.rs".into(), 1, 0)]);
        app
    });
    cx.simulate_resize(gpui::size(px(1200.), px(800.)));
    settle(cx);
    settle(cx);
    (app, cx)
}

fn settle(cx: &mut gpui::VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
}

fn viewed(app: &Entity<OrbitApp>, cx: &mut gpui::VisualTestContext) -> Option<String> {
    cx.read(|cx| {
        let viewer = app.read(cx).file_viewer.read(cx);
        viewer.is_open().then(|| viewer.active_display()).flatten()
    })
}

#[gpui::test]
fn a_changed_file_opens_in_the_viewer(cx: &mut gpui::TestAppContext) {
    cx.executor().allow_parking();
    let (_dir, root) = project();
    let (app, cx) = chat(&root, cx);
    let row = painted("changed-file", cx).expect("the changed file is a link");
    cx.simulate_click(row.center(), gpui::Modifiers::none());
    settle(cx);
    assert_eq!(viewed(&app, cx).as_deref(), Some("src/main.rs"));
}

/// The path in a tool row opens the file; the rest of the row still folds it.
#[gpui::test]
fn a_tool_rows_path_opens_without_unfolding_the_row(cx: &mut gpui::TestAppContext) {
    cx.executor().allow_parking();
    let (_dir, root) = project();
    let (app, cx) = chat(&root, cx);
    // Open the settled run, then its group of calls.
    for fold in ["turn-fold", "activity-toggle-keys"] {
        if painted("tool-card", cx).is_some() {
            break;
        }
        let fold = (0..4)
            .find_map(|ix| cx.debug_bounds(format!("{fold}-{ix}").leak()))
            .or_else(|| painted(fold, cx))
            .unwrap_or_else(|| panic!("{fold}"));
        let start = gpui::point(fold.left() + px(12.), fold.center().y);
        cx.simulate_click(start, gpui::Modifiers::none());
        settle(cx);
    }
    let height = painted("tool-card", cx).expect("tool row").size.height;
    let path = painted("tool-file", cx).expect("its path is a link");
    cx.simulate_click(path.center(), gpui::Modifiers::none());
    settle(cx);
    assert_eq!(viewed(&app, cx).as_deref(), Some("src/main.rs"));

    // Back on the chat, the row is as it was.
    app.update(cx, |app, cx| {
        app.file_viewer.update(cx, |viewer, cx| viewer.close_tab(0, cx))
    });
    settle(cx);
    assert_eq!(painted("tool-card", cx).unwrap().size.height, height);
}

/// The first element painted as `{name}-{message}-{item}`.
fn painted(name: &str, cx: &mut gpui::VisualTestContext) -> Option<gpui::Bounds<Pixels>> {
    (0..4).flat_map(|ix| (0..4).map(move |item| (ix, item))).find_map(|(ix, item)| {
        let selector: &'static str = format!("{name}-{ix}-{item}").leak();
        cx.debug_bounds(selector)
    })
}

#[gpui::test]
fn both_a_click_and_the_menus_open_use_the_viewer(cx: &mut gpui::TestAppContext) {
    cx.executor().allow_parking();
    let (_dir, root) = project();
    for (action, written) in [
        (FileAction::View, "main.rs"),
        (FileAction::Open, "src/main.rs:3"),
        // Never handed to the system by a plain click, even though the viewer
        // can only say that it is binary.
        (FileAction::View, "./tool"),
    ] {
        let mut cx = cx.clone();
        let (app, cx) = chat(&root, &mut cx);
        app.update(cx, |app, cx| app.run_file_action(written.into(), action, cx));
        settle(cx);
        let shown = viewed(&app, cx);
        let expected = if written == "./tool" { "tool" } else { "src/main.rs" };
        assert_eq!(shown.as_deref(), Some(expected), "{written}");
    }
}

#[gpui::test]
fn a_missing_file_says_so_and_opens_nothing(cx: &mut gpui::TestAppContext) {
    cx.executor().allow_parking();
    let (_dir, root) = project();
    let (app, cx) = chat(&root, cx);
    app.update(cx, |app, cx| {
        app.run_file_action("src/gone.rs".into(), FileAction::View, cx)
    });
    settle(cx);
    assert_eq!(viewed(&app, cx), None);
}

/// Markdown opens as a preview; the toolbar's two views are both named, and
/// each one is a press away.
#[gpui::test]
fn markdown_switches_between_preview_and_edit(cx: &mut gpui::TestAppContext) {
    cx.executor().allow_parking();
    let (_dir, root) = project();
    std::fs::write(root.join("notes.md"), "# Notes\n").unwrap();
    let (app, cx) = chat(&root, cx);
    app.update(cx, |app, cx| {
        app.open_file_in_viewer(root.join("notes.md"), "notes.md".into(), cx)
    });
    settle(cx);
    // The editor paints only in the edit view.
    let editing = |cx: &mut gpui::VisualTestContext| {
        cx.read(|cx| app.read(cx).file_viewer.read(cx).editing())
    };
    assert!(!editing(cx));
    for (button, edits) in [("viewer-md-edit", true), ("viewer-md-preview", false)] {
        let at = cx.debug_bounds(button).expect(button).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        settle(cx);
        assert_eq!(editing(cx), edits, "{button}");
    }
}

/// At the smallest window the toolbar's controls stay inside the page.
#[gpui::test]
fn the_viewers_toolbar_fits_the_smallest_window(cx: &mut gpui::TestAppContext) {
    cx.executor().allow_parking();
    let (_dir, root) = project();
    let deep = "src/a-long-folder-name/another-long-folder-name/a-long-file-name-of-notes.md";
    std::fs::create_dir_all(root.join(deep).parent().unwrap()).unwrap();
    std::fs::write(root.join(deep), "# Notes\n").unwrap();
    let (app, cx) = chat(&root, cx);
    cx.simulate_resize(gpui::size(px(720.), px(640.)));
    app.update(cx, |app, cx| app.open_file_in_viewer(root.join(deep), deep.into(), cx));
    settle(cx);
    let bar = cx.debug_bounds("viewer-toolbar").unwrap();
    for control in ["viewer-facts", "viewer-md-edit"] {
        let control = cx.debug_bounds(control).expect(control);
        assert!(control.left() > bar.left() && control.right() < bar.right(), "{control:?}");
    }
}
