//! The session-details chip in the top bar: it toggles a panel in the right
//! dock (not a popover), and that dock is shared one at a time with Review and
//! the Explorer.

use super::*;
use gpui::{Modifiers, MouseButton, MouseUpEvent};

fn mouse_up() -> MouseUpEvent {
    MouseUpEvent {
        button: MouseButton::Left,
        position: point(px(0.), px(0.)),
        modifiers: Modifiers::none(),
        click_count: 1,
    }
}

fn new_app(cx: &mut gpui::TestAppContext) -> (Entity<OrbitApp>, &mut gpui::VisualTestContext) {
    use crate::theme::{Theme, ThemeId};

    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let cx = cx.add_empty_window();
    let app = cx.update(|_, cx| cx.new(OrbitApp::new));
    // A session with a conversation: the new-task page has no details to show.
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            app.transcript.append_user_message("hello", Vec::new());
        });
    });
    (app, cx)
}

/// The `ⓘ` chip opens the panel and the same chip closes it again. A panel is
/// not dismissed by outside clicks, so a click that also closed a top-bar
/// popover (arming `menu_dismissed_at`) still toggles it.
#[gpui::test]
fn the_details_chip_toggles_the_panel(cx: &mut gpui::TestAppContext) {
    let (app, cx) = new_app(cx);

    cx.update(|window, cx| {
        let event = mouse_up();
        app.update(cx, |app, cx| {
            app.on_session_details_click(&event, window, cx)
        });
    });
    assert!(
        cx.update(|_, cx| app.read(cx).session_details_open),
        "the chip opens the panel"
    );
    assert!(
        cx.update(|_, cx| app.read(cx).session_details_visible(cx)),
        "with no other dock open, the panel takes the right edge"
    );

    cx.update(|window, cx| {
        let event = mouse_up();
        app.update(cx, |app, cx| {
            app.on_session_details_click(&event, window, cx)
        });
    });
    assert!(
        !cx.update(|_, cx| app.read(cx).session_details_open),
        "the same chip closes it"
    );

    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            app.menu_dismissed_at.arm();
        });
    });
    cx.update(|window, cx| {
        let event = mouse_up();
        app.update(cx, |app, cx| {
            app.on_session_details_click(&event, window, cx)
        });
    });
    assert!(
        cx.update(|_, cx| app.read(cx).session_details_open),
        "a click that closed a popover still opens the panel"
    );
}

/// The panel takes width from the chat column while it shows, and gives it
/// back when it closes.
#[gpui::test]
fn the_panel_takes_its_width_from_the_main_area(cx: &mut gpui::TestAppContext) {
    let (app, cx) = new_app(cx);

    let before = cx.update(|window, cx| app.read(cx).main_area_width(window, cx));
    cx.update(|_, cx| app.update(cx, |app, cx| app.open_session_details(cx)));
    let during = cx.update(|window, cx| app.read(cx).main_area_width(window, cx));
    let dock = cx.update(|_, cx| app.read(cx).session_details_extent(crate::theme::get(cx)));
    assert_eq!(
        during,
        (before - dock).max(px(0.)),
        "the open panel narrows the chat by its card and gutter"
    );

    cx.update(|_, cx| app.update(cx, |app, cx| app.close_session_details(cx)));
    let after = cx.update(|window, cx| app.read(cx).main_area_width(window, cx));
    assert_eq!(after, before, "closing it gives the width back");
}

/// Review and the details panel share the right dock: opening either closes
/// the other.
#[gpui::test]
fn review_and_the_details_panel_exclude_each_other(cx: &mut gpui::TestAppContext) {
    let (app, cx) = new_app(cx);

    cx.update(|_, cx| app.update(cx, |app, cx| app.toggle_side_pane(cx)));
    assert!(cx.update(|_, cx| app.read(cx).sidepane.read(cx).is_open()));

    cx.update(|_, cx| app.update(cx, |app, cx| app.open_session_details(cx)));
    assert!(cx.update(|_, cx| app.read(cx).session_details_visible(cx)));
    assert!(
        !cx.update(|_, cx| app.read(cx).sidepane.read(cx).is_open()),
        "opening the details panel closes Review"
    );

    cx.update(|_, cx| app.update(cx, |app, cx| app.toggle_side_pane(cx)));
    assert!(
        !cx.update(|_, cx| app.read(cx).session_details_open),
        "opening Review closes the details panel"
    );
}

/// The Explorer is the dock's third tenant, under the same rule.
#[gpui::test]
fn the_explorer_and_the_details_panel_exclude_each_other(cx: &mut gpui::TestAppContext) {
    let (app, cx) = new_app(cx);

    cx.update(|_, cx| app.update(cx, |app, cx| app.toggle_project_panel(cx)));
    assert!(cx.update(|_, cx| app.read(cx).project_panel.read(cx).is_open()));

    cx.update(|_, cx| app.update(cx, |app, cx| app.open_session_details(cx)));
    assert!(
        !cx.update(|_, cx| app.read(cx).project_panel.read(cx).is_open()),
        "opening the details panel closes the Explorer"
    );

    cx.update(|_, cx| app.update(cx, |app, cx| app.toggle_project_panel(cx)));
    assert!(
        !cx.update(|_, cx| app.read(cx).session_details_open),
        "opening the Explorer closes the details panel"
    );
}

/// The quota popover floats over the bar; opening it leaves the docked panel
/// where it is, and opening the panel closes a popover that was showing.
#[gpui::test]
fn the_quota_popover_leaves_the_panel_docked(cx: &mut gpui::TestAppContext) {
    let (app, cx) = new_app(cx);

    cx.update(|_, cx| app.update(cx, |app, cx| app.open_session_details(cx)));
    cx.update(|_, cx| app.update(cx, |app, cx| app.toggle_quota_popup(cx)));
    assert!(cx.update(|_, cx| app.read(cx).quota_popup_open));
    assert!(
        cx.update(|_, cx| app.read(cx).session_details_open),
        "the quota popover does not close the panel"
    );

    cx.update(|_, cx| app.update(cx, |app, cx| app.close_session_details(cx)));
    cx.update(|window, cx| {
        let event = mouse_up();
        app.update(cx, |app, cx| {
            app.on_session_details_click(&event, window, cx)
        });
    });
    assert!(!cx.update(|_, cx| app.read(cx).quota_popup_open));
}

/// Drawn for real: the chip's panel is laid out as a dock on the window's
/// right edge at its card width plus gutter, not as a floating popover.
#[gpui::test]
fn the_panel_draws_on_the_right_edge(cx: &mut gpui::TestAppContext) {
    let (app, cx) = new_app(cx);
    let viewport = cx.update(|window, _| window.viewport_size());

    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            // The test host is not asked to have pi installed to lay out.
            for dependency in &mut app.deps {
                dependency.installed = true;
            }
            app.open_session_details(cx);
        });
    });
    let _ = cx.draw(gpui::point(px(0.), px(0.)), viewport, |_, _| app.clone().into_element());
    let bounds = cx
        .debug_bounds("session-details-panel")
        .expect("the details panel is on screen");

    let dock = cx.update(|_, cx| app.read(cx).session_details_extent(crate::theme::get(cx)));
    assert_eq!(bounds.size.width, dock, "card plus gutter: {bounds:?}");
    // The dock is flush with the inside of the card's 1px outline, and the
    // card sits its own gutter inside the window (D31).
    let gap = cx.update(|_, cx| {
        crate::theme::tokens::DynamicSpacing::Base08.px(crate::theme::get(cx))
    }) + crate::theme::tokens::BORDER_WIDTH;
    assert!(
        (bounds.origin.x + bounds.size.width - (viewport.width - gap)).abs() < px(1.),
        "docked flush with the card's right edge: {bounds:?} in {viewport:?}"
    );
    assert!(
        bounds.size.height > viewport.height * 0.5,
        "a full-height dock, not a popover: {bounds:?}"
    );

    cx.update(|_, cx| app.update(cx, |app, cx| app.close_session_details(cx)));
    let _ = cx.draw(gpui::point(px(0.), px(0.)), viewport, |_, _| app.clone().into_element());
    assert!(
        cx.debug_bounds("session-details-panel").is_some(),
        "the dock slides out on `Motion::Layout`, so it is still mounted on the \
         first frame after the close"
    );
    // Run the frames the slide asked for — this test has no clock of its own —
    // then ask the render itself what the slot mounts. `debug_bounds` reports
    // the last frame the test host swapped in, which does not follow every
    // `draw` here; the mount rule is asserted exactly, and headless, in
    // `motion::panel::tests`.
    crate::motion::panel::settle(crate::motion::panel::RIGHT_DOCK, false);
    let mounted = cx.update(|window, cx| {
        let theme = *crate::theme::get(cx);
        app.update(cx, |app, cx| app.right_dock_slide(theme, &*window, cx))
    });
    assert!(
        mounted.is_none(),
        "the slot mounts no dock once it has slid shut"
    );
}

/// The slot remembers which dock held it. By the time a close is animating,
/// every `*_visible` flag is already false, so without that memory the slide
/// would be moving an empty frame instead of the card being dismissed.
#[gpui::test]
fn a_closing_dock_keeps_painting_its_own_card(cx: &mut gpui::TestAppContext) {
    let (app, cx) = new_app(cx);

    let slide = |cx: &mut gpui::VisualTestContext| {
        cx.update(|window, cx| {
            let theme = *crate::theme::get(cx);
            app.update(cx, |app, cx| app.right_dock_slide(theme, &*window, cx))
        })
    };

    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            // The test host is not asked to have pi installed to lay out.
            for dependency in &mut app.deps {
                dependency.installed = true;
            }
            app.open_session_details(cx);
        });
    });
    assert!(slide(cx).is_some(), "an open dock mounts its card");
    assert_eq!(
        cx.update(|_, cx| app.read(cx).right_dock_slot),
        RightDock::Details
    );

    cx.update(|_, cx| app.update(cx, |app, cx| app.close_session_details(cx)));
    assert!(slide(cx).is_some(), "the card stays mounted for the slide");
    assert_eq!(
        cx.update(|_, cx| app.read(cx).right_dock_slot),
        RightDock::Details,
        "the slot still knows which card is on its way out"
    );
}

/// The Changes section offers only what is left to do: Review and Commit for
/// uncommitted edits, Push for unpushed commits, and nothing once the pull
/// request has it all.
#[gpui::test]
fn the_changes_section_offers_only_what_is_left_to_do(cx: &mut gpui::TestAppContext) {
    let (app, cx) = new_app(cx);
    let viewport = cx.update(|window, _| window.viewport_size());
    let pull: crate::gh::GhPull = serde_json::from_value(serde_json::json!({
        "number": 7, "title": "Fix login", "state": "OPEN", "author": {"login": "octo"},
    }))
    .unwrap();
    app.update(cx, |app, cx| {
        for dependency in &mut app.deps {
            dependency.installed = true;
        }
        app.open_session_details(cx);
    });
    // (changed files, ahead/behind, pull request) → the buttons on show.
    let both: &[&str] = &["sess-review", "sess-commit"];
    let push: &[&str] = &["sess-push"];
    let none: &[&str] = &[];
    let cases = [
        (0, Some((0, 0)), true, none),
        (0, Some((0, 0)), false, none),
        (0, Some((2, 0)), true, push),
        (0, None, false, push),
        (0, None, true, none),
        (3, Some((0, 0)), true, both),
        (3, Some((2, 0)), false, both),
    ];
    for (changes, ahead_behind, found, shown) in cases {
        app.update(cx, |app, cx| {
            app.git_activity.changes = changes;
            app.branch = Some(BranchStatus {
                name: "feature".into(),
                ahead_behind,
            });
            let pull = found.then(|| pull.clone());
            app.git_panel
                .update(cx, |panel, cx| panel.show_branch_pull_for_test("feature", pull, cx));
            cx.notify();
        });
        let _ = cx.draw(gpui::point(px(0.), px(0.)), viewport, |_, _| app.clone().into_element());
        for id in ["sess-review", "sess-commit", "sess-push"] {
            assert_eq!(
                cx.debug_bounds(id).is_some(),
                shown.contains(&id),
                "{id}: {changes} changed, {ahead_behind:?}, pull request {found}"
            );
        }
    }
}

/// Opening the rename dialog doesn't replace the details row or lose the
/// title draft to a background title update.
#[gpui::test]
fn session_rename_dialog_preserves_the_details_and_the_draft(cx: &mut gpui::TestAppContext) {
    let (app, cx) = new_app(cx);
    let viewport = cx.update(|window, _| window.viewport_size());

    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            for dependency in &mut app.deps {
                dependency.installed = true;
            }
            app.session_id = Some("abc".into());
            app.session_name = Some("Fix the sidebar".into());
            app.open_session_details(cx);
        });
    });
    let _ = cx.draw(gpui::point(px(0.), px(0.)), viewport, |_, _| app.clone().into_element());
    assert!(
        cx.debug_bounds("sess-title").is_some(),
        "at rest: the title as text"
    );
    assert!(
        cx.debug_bounds("sess-edit-title").is_some(),
        "with an edit button"
    );
    assert!(
        cx.debug_bounds("session-rename-card").is_none(),
        "and no rename dialog"
    );

    cx.update(|window, cx| {
        app.update(cx, |app, cx| app.begin_session_rename(window, cx));
    });
    let _ = cx.draw(gpui::point(px(0.), px(0.)), viewport, |_, _| app.clone().into_element());
    assert!(cx.update(|_, cx| app.read(cx).session_name_editing));
    assert!(cx.debug_bounds("session-rename-card").is_some());
    assert!(cx.debug_bounds("session-rename-field").is_some());
    assert!(cx.debug_bounds("session-rename-actions").is_some());
    assert!(cx.debug_bounds("session-rename-generate-title").is_none());
    assert!(cx.update(|_, cx| app.read(cx).session_details_open));
    assert_eq!(
        cx.update(|_, cx| app.read(cx).session_name_input.read(cx).text().to_string()),
        "Fix the sidebar",
        "the field starts from the live title"
    );

    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.session_name_input
                .update(cx, |field, cx| field.set_text("Draft", cx));
            app.session_name = Some("New live title".into());
            app.seed_session_name_input(cx);
            assert_eq!(app.session_name_input.read(cx).text(), "Draft");
            app.cancel_session_name_edit(cx);
            assert_eq!(app.session_name_input.read(cx).text(), "New live title");
            assert!(!app.session_name_editing);
        });
    });
}

#[gpui::test]
fn palette_rename_focusses_the_dialog_without_opening_the_dock(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        cx.set_global(Theme::for_id(theme::ThemeId::Orbit));
        crate::bind_keys(cx);
    });
    let (app, cx) = cx.add_window_view(|_, cx| {
        let mut app = OrbitApp::new(cx);
        app.session_id = Some("abc".into());
        app.session_name = Some("Original title".into());
        app
    });
    cx.run_until_parked();
    app.update_in(cx, |app, window, cx| {
        window.focus(&app.input.read(cx).focus_handle(cx), cx);
        app.begin_session_rename(window, cx);
    });
    cx.run_until_parked();
    cx.update(|window, cx| {
        let app = app.read(cx);
        assert!(!app.session_details_open);
        assert!(app
            .session_name_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window));
    });
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    assert!(cx.update(|window, cx| app.read(cx).modal_cancel_focus.is_focused(window)));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    cx.update(|window, cx| {
        let app = app.read(cx);
        assert!(!app.session_name_editing);
        assert_eq!(app.session_name.as_deref(), Some("Original title"));
        assert!(app.input.read(cx).focus_handle(cx).is_focused(window));
    });

    app.update_in(cx, |app, window, cx| {
        app.slash_commands.push(SlashCommand {
            name: "generate-title".into(),
            description: String::new(),
            scope: crate::mentions::CommandScope::Orbit,
        });
        app.begin_session_rename(window, cx);
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("session-rename-generate-title").is_some());
    cx.simulate_keystrokes("tab");
    cx.run_until_parked();
    assert!(cx.update(|window, cx| app.read(cx).rename_generate_focus.is_focused(window)));
    cx.simulate_keystrokes("shift-tab shift-tab");
    cx.run_until_parked();
    assert!(cx.update(|window, cx| app.read(cx).rename_close_focus.is_focused(window)));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(!cx.update(|_, cx| app.read(cx).session_name_editing));
}

#[gpui::test]
fn session_rename_generation_refreshes_only_the_unchanged_draft(cx: &mut gpui::TestAppContext) {
    let (app, cx) = new_app(cx);
    cx.update(|window, cx| {
        app.update(cx, |app, cx| {
            app.session_id = Some("abc".into());
            app.session_name = Some("Original".into());
            app.begin_session_rename(window, cx);
            app.title_generation = Some(TitleGeneration {
                request_id: "title-request".into(),
                rename_draft: Some("Original".into()),
            });
            app.apply_title_to_rename_draft("Generated title", cx);
            assert_eq!(app.session_name_input.read(cx).text(), "Generated title");

            app.title_generation.as_mut().unwrap().rename_draft = Some("Generated title".into());
            app.session_name_input
                .update(cx, |input, cx| input.set_text("New draft", cx));
            app.apply_title_to_rename_draft("Another generated title", cx);
            assert_eq!(app.session_name_input.read(cx).text(), "New draft");

            let mut refresh = false;
            app.on_response("prompt", true, None, None, "other-prompt", &mut refresh, cx);
            assert!(app.title_generation.is_some());
            app.on_response(
                "prompt",
                true,
                None,
                None,
                "title-request",
                &mut refresh,
                cx,
            );
            assert!(app.title_generation.is_none());
        });
    });
}

/// #199: the card hugs its content. A short name left a band of empty card
/// below the footer, because the card grew past what it holds.
#[gpui::test]
fn project_rename_dialog_ends_at_its_footer(cx: &mut gpui::TestAppContext) {
    for density in [100, 110] {
        let (app, cx) = new_app(cx);
        cx.update(|window, cx| {
            let mut theme = *theme::get(cx);
            theme.ui.spacing_density = density;
            theme.ui.motion = theme::MotionPreference::Reduced;
            cx.set_global(theme);
            app.update(cx, |app, cx| {
                app.workspace_menu = Some(WorkspaceMenu {
                    cwd: PathBuf::from("/work/pi"),
                    label: "pi".into(),
                    at: None,
                    picker: false,
                    can_move_up: false,
                    can_move_down: false,
                    cursor: Default::default(),
                });
                app.on_workspace_rename(window, cx);
            });
        });
        let _ = cx.draw(
            gpui::point(px(0.), px(0.)),
            gpui::size(px(916.), px(632.)),
            |_, _| app.clone().into_element(),
        );
        let card = cx.debug_bounds("project-rename-card").unwrap();
        let footer = cx.debug_bounds("project-rename-actions").unwrap();
        assert!(
            (card.bottom() - footer.bottom()).abs() <= px(2.),
            "density {density}: footer {footer:?} ends short of card {card:?}"
        );
    }
}

#[gpui::test]
fn project_rename_dialog_fits_a_long_folder_name_at_max_ui_size(cx: &mut gpui::TestAppContext) {
    let (app, cx) = new_app(cx);
    cx.update(|window, cx| {
        let mut theme = *theme::get(cx);
        theme.ui.ui_font_size = *theme::FONT_SIZES.last().unwrap();
        theme.ui.spacing_density = *theme::SPACING_DENSITIES.last().unwrap();
        theme.ui.motion = theme::MotionPreference::Reduced;
        cx.set_global(theme);
        app.update(cx, |app, cx| {
            let label = "A long original project folder name ".repeat(6);
            app.workspace_menu = Some(WorkspaceMenu {
                cwd: PathBuf::from(&label),
                label: label.clone(),
                at: None,
                picker: false,
                can_move_up: false,
                can_move_down: false,
                cursor: Default::default(),
            });
            app.on_workspace_rename(window, cx);
            assert_eq!(
                app.project_rename.as_ref().unwrap().input.read(cx).text(),
                label
            );
        });
    });
    let _ = cx.draw(
        gpui::point(px(0.), px(0.)),
        gpui::size(px(960.), px(640.)),
        |_, _| app.clone().into_element(),
    );
    let card = cx.debug_bounds("project-rename-card").unwrap();
    let header = cx.debug_bounds("project-rename-header").unwrap();
    let field = cx.debug_bounds("project-rename-field").unwrap();
    let footer = cx.debug_bounds("project-rename-actions").unwrap();
    assert!(header.bottom() <= field.top() + px(1.));
    assert!(field.bottom() <= footer.top() + px(1.));
    assert!(
        footer.bottom() <= card.bottom() + px(1.),
        "footer {footer:?} vs card {card:?}, header {header:?}, field {field:?}"
    );
    assert!(
        card.top() >= px(0.) && card.bottom() <= px(640.),
        "{card:?}"
    );
}

/// A new task has nothing to describe: the chip is hidden and a panel left
/// open stays out of the dock until the first message arrives.
#[gpui::test]
fn a_new_task_hides_the_details_until_the_first_message(cx: &mut gpui::TestAppContext) {
    use crate::theme::{Theme, ThemeId};

    cx.update(|cx| cx.set_global(Theme::for_id(ThemeId::Orbit)));
    let cx = cx.add_empty_window();
    let app = cx.update(|_, cx| cx.new(OrbitApp::new));
    let viewport = cx.update(|window, _| window.viewport_size());

    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            for dependency in &mut app.deps {
                dependency.installed = true;
            }
            app.open_session_details(cx);
        });
    });
    assert!(!cx.update(|_, cx| app.read(cx).session_has_details()));
    assert!(
        !cx.update(|_, cx| app.read(cx).session_details_visible(cx)),
        "the new-task page keeps the dock empty"
    );
    let before = cx.update(|window, cx| app.read(cx).main_area_width(window, cx));
    let _ = cx.draw(gpui::point(px(0.), px(0.)), viewport, |_, _| app.clone().into_element());
    assert!(
        cx.debug_bounds("session-details-panel").is_none(),
        "no panel on the new-task page"
    );

    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.transcript.append_user_message("hello", Vec::new());
            cx.notify();
        });
    });
    assert!(
        cx.update(|_, cx| app.read(cx).session_details_visible(cx)),
        "the first message brings the panel back"
    );
    let after = cx.update(|window, cx| app.read(cx).main_area_width(window, cx));
    assert!(after < before, "and it takes its width again");
}

/// The Explorer has its own top-bar button (no "…" menu in between): it is
/// drawn in the bar and toggles the project panel, which then takes the dock.
#[gpui::test]
fn the_explorer_has_its_own_top_bar_button(cx: &mut gpui::TestAppContext) {
    let (app, cx) = new_app(cx);
    let viewport = cx.update(|window, _| window.viewport_size());
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            for dependency in &mut app.deps {
                dependency.installed = true;
            }
        });
    });
    let _ = cx.draw(gpui::point(px(0.), px(0.)), viewport, |_, _| app.clone().into_element());
    assert!(
        cx.debug_bounds("header-explorer").is_some(),
        "the Explorer button sits in the top bar"
    );

    cx.update(|_, cx| app.update(cx, |app, cx| app.toggle_project_panel(cx)));
    assert!(cx.update(|_, cx| app.read(cx).project_panel.read(cx).is_open()));
    cx.update(|_, cx| app.update(cx, |app, cx| app.toggle_project_panel(cx)));
    assert!(!cx.update(|_, cx| app.read(cx).project_panel.read(cx).is_open()));
}

/// Opening file after file must not push the Explorer off the window: the
/// Files page shrinks (its tab strip scrolls) and the dock keeps its width
/// flush with the right edge.
#[gpui::test]
fn many_open_files_keep_the_explorer_inside_the_window(cx: &mut gpui::TestAppContext) {
    let root = std::env::temp_dir().join("orbit-explorer-many-tabs");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let names: Vec<String> = (0..14)
        .map(|i| format!("a-rather-long-file-name-number-{i}.toml"))
        .collect();
    for name in &names {
        std::fs::write(root.join(name), "x = 1\n").unwrap();
    }

    let (app, cx) = new_app(cx);
    let viewport = cx.update(|window, _| window.viewport_size());
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            for dependency in &mut app.deps {
                dependency.installed = true;
            }
            app.current_workspace = Some(root.clone());
            app.toggle_project_panel(cx);
            // A roomy dock, independent of the width saved on this machine.
            app.project_panel
                .update(cx, |panel, cx| panel.set_width(px(300.), cx));
            for name in &names {
                app.open_file_in_viewer(root.join(name), name.clone(), cx);
            }
        });
    });
    cx.run_until_parked();
    assert!(cx.update(|_, cx| app.read(cx).file_viewer.read(cx).is_open()));

    let _ = cx.draw(gpui::point(px(0.), px(0.)), viewport, |_, _| app.clone().into_element());
    let panel = cx
        .debug_bounds("project-panel")
        .expect("the Explorer is on screen");
    let width = cx.update(|_, cx| app.read(cx).project_panel.read(cx).width());
    assert_eq!(
        panel.size.width, width,
        "the dock keeps its width: {panel:?}"
    );
    assert!(
        panel.origin.x + panel.size.width <= viewport.width + px(0.5),
        "the dock ends at the window's right edge, not past it: {panel:?} in {viewport:?}"
    );
}

fn open_drawn(app: &Entity<OrbitApp>, cx: &mut gpui::VisualTestContext) {
    let viewport = cx.update(|window, _| window.viewport_size());
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            for dependency in &mut app.deps {
                dependency.installed = true;
            }
            app.open_session_details(cx);
        });
    });
    let app = app.clone();
    let _ = cx.draw(gpui::point(px(0.), px(0.)), viewport, move |_, _| app.into_element());
}

/// Activity counts what the transcript holds, and Usage shows pi's own
/// session totals — only the buckets pi reported: no cache rows when nothing
/// was cached, and no Cost row for a model without a cost table.
#[gpui::test]
fn activity_and_usage_show_only_reported_figures(cx: &mut gpui::TestAppContext) {
    let (app, cx) = new_app(cx);
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            app.session_usage = Some(SessionUsage {
                input: 12_000,
                output: 3_400,
                cache_read: 0,
                cache_write: 0,
                total: 15_400,
                cost: None,
            });
        });
    });
    open_drawn(&app, cx);

    for id in ["sess-sent", "sess-received", "sess-tool-calls"] {
        assert!(cx.debug_bounds(id).is_some(), "{id} is on screen");
    }
    for id in ["sess-usage-input", "sess-usage-output"] {
        assert!(cx.debug_bounds(id).is_some(), "{id} is on screen");
    }
    for id in [
        "sess-usage-cache-read",
        "sess-usage-cache-write",
        "sess-usage-cost",
    ] {
        assert!(cx.debug_bounds(id).is_none(), "{id} has nothing to report");
    }
}

/// A long session file path wraps inside the card in full instead of
/// losing its tail (the file name) to an ellipsis.
#[gpui::test]
fn a_long_identifier_wraps_inside_the_panel(cx: &mut gpui::TestAppContext) {
    let (app, cx) = new_app(cx);
    cx.update(|_, cx| {
        app.update(cx, |app, _| {
            app.session_id = Some("019a6c2e-5b1f-7d33-a0c4-2f8e9b6d1c55".into());
            app.current_session_path = Some(PathBuf::from(
                "/Users/someone/.pi/agent/sessions/--Users-someone-Projects-a-rather-long-workspace-name--/2026-11-20T09-41-12-019a6c2e-5b1f-7d33-a0c4-2f8e9b6d1c55.jsonl",
            ));
        });
    });
    open_drawn(&app, cx);

    let panel = cx
        .debug_bounds("session-details-panel")
        .expect("the details panel is on screen");
    let value = cx
        .debug_bounds("sess-detail-value-1")
        .expect("the session file value is on screen");
    assert!(
        value.origin.x + value.size.width <= panel.origin.x + panel.size.width,
        "the path stays inside the card: {value:?} in {panel:?}"
    );
    assert!(
        value.size.height > px(30.),
        "the path wraps onto more lines rather than truncating: {value:?}"
    );
}

/// The pull request and access read above the model and usage figures, and a
/// lookup that found nothing to say leaves no empty section.
#[gpui::test]
fn the_pull_request_and_access_are_shown(cx: &mut gpui::TestAppContext) {
    let (app, cx) = new_app(cx);
    let viewport = cx.update(|window, _| window.viewport_size());
    let draw = |cx: &mut gpui::VisualTestContext| {
        let _ = cx.draw(gpui::point(px(0.), px(0.)), viewport, |_, _| app.clone().into_element());
    };

    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            for dependency in &mut app.deps {
                dependency.installed = true;
            }
            app.branch = Some(BranchStatus {
                name: "feature".into(),
                ahead_behind: Some((0, 0)),
            });
            app.git_activity.changes = 1;
            app.open_session_details(cx);
        });
    });
    draw(cx);
    assert!(cx.debug_bounds("sess-access").is_some());
    assert!(cx.debug_bounds("sess-pull").is_none(), "not known to be on GitHub");

    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.git_panel.update(cx, |panel, cx| {
                panel.show_branch_pull_for_test("feature", None, cx)
            });
            cx.notify();
        });
    });
    draw(cx);
    assert!(cx.debug_bounds("sess-pull-create").is_some(), "a pushed branch without one");

    let pull = serde_json::from_value(serde_json::json!({
        "number": 7, "title": "Fix login", "state": "OPEN", "author": {"login": "octo"},
        "reviewDecision": "REVIEW_REQUIRED", "mergeStateStatus": "BLOCKED",
        "statusCheckRollup": [{"name": "ci", "status": "COMPLETED", "conclusion": "SUCCESS"}],
    }))
    .unwrap();
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.git_panel.update(cx, |panel, cx| {
                panel.show_branch_pull_for_test("feature", Some(pull), cx)
            });
            cx.notify();
        });
    });
    draw(cx);
    assert!(cx.debug_bounds("sess-pull-checks").is_some());
    assert!(cx.debug_bounds("sess-pull-blocker").is_none(), "nothing for the reader to fix");
    let access = cx.debug_bounds("sess-access").unwrap();
    let section = cx.debug_bounds("sess-pull").unwrap();
    let review = cx.debug_bounds("sess-review").unwrap();
    assert!(access.bottom() <= section.top() && section.bottom() <= review.top());
}

/// A read put off by the throttle asks `refresh_details_pull(false)` again when
/// it is due: by then the reader may have closed the panel or turned background
/// checks off.
#[gpui::test]
fn a_background_pull_read_follows_the_panel_and_the_setting(cx: &mut gpui::TestAppContext) {
    let (app, cx) = new_app(cx);
    app.update(cx, |app, cx| {
        app.branch = Some(BranchStatus {
            name: "feature".into(),
            ahead_behind: Some((0, 0)),
        });
        // Just read, so whatever is allowed next is put off.
        app.git_panel
            .update(cx, |panel, cx| panel.refresh_branch_pull("feature".into(), true, cx));
        for (open, checks) in [(true, true), (false, true), (true, false), (false, false)] {
            app.details_pull_timer = None;
            app.session_details_open = open;
            app.git_activity_store.github_checks = checks;
            app.refresh_details_pull(false, cx);
            assert_eq!(app.details_pull_timer.is_some(), open && checks, "{open} {checks}");
        }
        app.session_details_open = true;
        app.refresh_details_pull(true, cx);
        assert!(app.details_pull_timer.is_none(), "opening it queues nothing with checks off");
    });
}

/// A remote session is pinned to Supervised by its launch script, so the row
/// must not repeat this Mac's mode.
#[gpui::test]
fn a_remote_session_reads_as_supervised(cx: &mut gpui::TestAppContext) {
    let (app, cx) = new_app(cx);
    cx.update(|_, cx| {
        app.update(cx, |app, cx| {
            app.access_mode = AccessMode::FullAccess;
            assert_eq!(app.session_access_mode(), AccessMode::FullAccess);
            let theme = crate::theme::Theme::for_id(crate::theme::ThemeId::Orbit);
            let workspace = std::path::PathBuf::from("/work/app");
            app.current_workspace = Some(workspace.clone());
            app.details_instructions = session_env_ui::DetailsInstructions {
                files: vec![workspace.join("AGENTS.md")],
                workspace,
            };
            assert!(app.instructions_row(theme, cx).is_some());
            app.remote = Some(crate::remote_hosts::RemoteHost {
                name: "vps".into(),
                ssh: "vps.example".into(),
                user: None,
                port: None,
                dir: "/srv/app".into(),
                enabled: true,
                local_dir: None,
            });
            assert_eq!(app.session_access_mode(), AccessMode::Supervised);
            assert!(app.instructions_row(theme, cx).is_none(), "this Mac's files");
        });
    });
}

/// The dock is as wide as the reader dragged it, never wider than the window
/// can give, and the held width does not replace their own.
#[gpui::test]
fn the_panel_width_is_the_readers_within_what_the_window_allows(cx: &mut gpui::TestAppContext) {
    let (app, cx) = new_app(cx);
    cx.update(|_, cx| {
        let mut theme = *crate::theme::get(cx);
        app.update(cx, |app, cx| {
            let normal = app.session_details_extent(&theme);
            theme.ui.ui_font_size *= 1.5;
            assert_eq!(app.session_details_extent(&theme), normal * 1.5, "grows with the font");

            app.set_session_details_w(px(500.), cx);
            assert_eq!(app.session_details_extent(&theme), px(500.));
            app.session_details_ceiling = px(300.);
            assert_eq!(app.session_details_extent(&theme), px(300.));
            app.session_details_ceiling = px(900.);
            assert_eq!(app.session_details_extent(&theme), px(500.), "comes back");

            app.set_session_details_w(px(5000.), cx);
            assert_eq!(app.session_details_extent(&theme), px(720.));
            app.set_session_details_w(px(5.), cx);
            assert_eq!(app.session_details_extent(&theme), px(280.));
        });
    });
}

/// Five servers fold to three, the one that failed first among them; the fold
/// opens. The nearest instruction file opens in the Files page.
#[gpui::test]
fn servers_fold_and_instructions_open(cx: &mut gpui::TestAppContext) {
    use crate::mcp::manager::{McpProbe, McpProbeServer};
    use crate::mcp::{McpManager, McpServerStatus};

    let home = tempfile::tempdir().unwrap();
    let repo = home.path().join("repo");
    std::fs::create_dir_all(home.path().join(".pi/agent")).unwrap();
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join("AGENTS.md"), "Be brief.").unwrap();
    std::fs::write(
        home.path().join(".pi/agent/mcp.json"),
        r#"{"mcpServers": {"a": {"command": "x"}, "b": {"command": "x"}, "c": {"command": "x"},
            "d": {"command": "x"}, "e": {"command": "x"}, "off": {"command": "x", "enabled": false}}}"#,
    )
    .unwrap();

    let mut theme = crate::theme::Theme::for_id(crate::theme::ThemeId::Orbit);
    theme.ui.motion = crate::theme::MotionPreference::Reduced;
    cx.update(|cx| {
        cx.set_global(theme);
        cx.set_global(crate::theme::AppearancePrefs::default());
    });
    // The app is the window's own view, so a click repaints it.
    let (app, cx) = cx.add_window_view(|_, cx| OrbitApp::new(cx));
    cx.simulate_resize(gpui::size(px(1400.), px(1400.)));
    let draw = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    };
    app.update(cx, |app, cx| {
        for dependency in &mut app.deps {
            dependency.installed = true;
        }
        app.setup_open = false;
        app.transcript.append_user_message("hello", Vec::new());
        app.current_workspace = Some(repo.clone());
        app.mcp = McpManager::load_in(home.path(), Some(&repo));
        app.mcp.apply_probe(McpProbe {
            servers: vec![McpProbeServer {
                name: "e".into(),
                state: McpServerStatus::Failed,
                tools: Vec::new(),
                tool_exposure: Default::default(),
                resources: 0,
                resource_templates: 0,
                error: None,
            }],
            errors: Vec::new(),
            note: None,
            fatal: None,
        });
        app.open_session_details(cx);
    });
    draw(cx);
    let failed = cx.debug_bounds("sess-server-e").expect("a failed server is never folded away");
    assert!(failed.top() < cx.debug_bounds("sess-server-a").unwrap().top());
    assert!(cx.debug_bounds("sess-server-c").is_none());
    assert!(cx.debug_bounds("sess-server-off").is_none(), "a disabled server is not in reach");

    let more = cx.debug_bounds("sess-servers-more").unwrap();
    cx.simulate_click(more.center(), gpui::Modifiers::none());
    draw(cx);
    assert!(cx.debug_bounds("sess-server-d").is_some());

    let row = cx.debug_bounds("sess-instructions").unwrap();
    cx.simulate_click(row.center(), gpui::Modifiers::none());
    cx.read(|cx| assert!(app.read(cx).file_viewer.read(cx).is_open()));
}

/// The "…" button opens the pull request's menu under itself and leaves the
/// page alone; the row itself opens the pull request on the Git page.
#[gpui::test]
fn the_pull_request_row_and_its_menu_do_different_things(cx: &mut gpui::TestAppContext) {
    let mut theme = crate::theme::Theme::for_id(crate::theme::ThemeId::Orbit);
    theme.ui.motion = crate::theme::MotionPreference::Reduced;
    cx.update(|cx| {
        cx.set_global(theme);
        cx.set_global(crate::theme::AppearancePrefs::default());
    });
    let (app, cx) = cx.add_window_view(|_, cx| OrbitApp::new(cx));
    cx.simulate_resize(gpui::size(px(1400.), px(1200.)));
    let draw = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
    };
    let pull = serde_json::from_value(serde_json::json!({
        "number": 7, "title": "Fix login", "state": "OPEN", "author": {"login": "octo"},
        "url": "https://github.com/o/r/pull/7", "mergeable": "CONFLICTING",
    }))
    .unwrap();
    app.update(cx, |app, cx| {
        for dependency in &mut app.deps {
            dependency.installed = true;
        }
        app.setup_open = false;
        app.transcript.append_user_message("hello", Vec::new());
        app.branch = Some(BranchStatus {
            name: "feature".into(),
            ahead_behind: Some((0, 0)),
        });
        app.open_session_details(cx);
        app.git_panel.update(cx, |panel, cx| {
            panel.show_branch_pull_for_test("feature", Some(pull), cx)
        });
    });
    draw(cx);
    // The branch read of the test's own checkout may have landed since.
    app.update(cx, |app, cx| {
        app.branch = Some(BranchStatus {
            name: "feature".into(),
            ahead_behind: Some((0, 0)),
        });
        cx.notify();
    });
    draw(cx);
    assert!(cx.debug_bounds("sess-pull-blocker").is_some(), "conflicts need the reader");

    let more = cx.debug_bounds("sess-pull-more").unwrap();
    cx.simulate_click(more.center(), gpui::Modifiers::none());
    draw(cx);
    let menu = cx.debug_bounds("sess-pull-menu").expect("the menu opened");
    assert!(menu.top() >= more.bottom());
    cx.read(|cx| assert!(!app.read(cx).git_open, "the button is not the row"));

    let copy = cx.debug_bounds("sess-pull-copy").unwrap();
    cx.simulate_click(copy.center(), gpui::Modifiers::none());
    draw(cx);
    assert!(cx.debug_bounds("sess-pull-menu").is_none());
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some("https://github.com/o/r/pull/7"));
    cx.read(|cx| assert!(!app.read(cx).git_open));

    let row = cx.debug_bounds("sess-pull-row").unwrap();
    cx.simulate_click(row.center(), gpui::Modifiers::none());
    cx.read(|cx| assert!(app.read(cx).git_open));
}
