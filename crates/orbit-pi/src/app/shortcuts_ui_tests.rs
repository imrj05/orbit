//! Changed shortcuts, from the keymap to Settings → Shortcuts.

use super::focus_return_tests::open_app;
use super::*;
use crate::commands::CommandId;
use crate::keybindings::{Change, Changes};

fn changes(entries: &[(CommandId, &[&str], &[&str])]) -> Changes {
    let owned = |chords: &[&str]| chords.iter().map(|chord| chord.to_string()).collect();
    entries
        .iter()
        .map(|(id, add, remove)| {
            let change = Change {
                add: owned(add),
                remove: owned(remove),
            };
            (*id, change)
        })
        .collect()
}

fn apply(cx: &mut gpui::VisualTestContext, entries: &[(CommandId, &[&str], &[&str])]) {
    cx.update(|_, cx| crate::keybindings::apply(changes(entries), cx));
    cx.run_until_parked();
}

/// The command a key runs with `contexts` focused, outermost first.
#[cfg(target_os = "macos")]
fn runs(cx: &mut gpui::VisualTestContext, chord: &str, contexts: &[&str]) -> Option<CommandId> {
    cx.update(|_, cx| {
        let keystroke =
            gpui::Keystroke::parse_with_os(chord, cx.platform_info().os).expect("a key");
        let contexts: Vec<_> = contexts
            .iter()
            .map(|context| gpui::KeyContext::parse(context).expect("a context"))
            .collect();
        let keymap = cx.key_bindings();
        let keymap = keymap.borrow();
        let (bindings, _) = keymap.bindings_for_input(&[keystroke], &contexts);
        bindings
            .first()?
            .action()
            .as_any()
            .downcast_ref::<crate::RunAppCommand>()
            .map(|action| action.id)
    })
}

#[gpui::test]
fn a_changed_key_works_at_once_and_the_old_one_stops(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_app(cx);
    apply(cx, &[(CommandId::OpenSettings, &["f6"], &["secondary-,"])]);

    cx.simulate_keystrokes("secondary-,");
    assert!(!cx.read(|cx| app.read(cx).settings_open));
    cx.simulate_keystrokes("f6");
    assert!(cx.read(|cx| app.read(cx).settings_open));
}

#[gpui::test]
fn a_palette_only_command_runs_from_its_key(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_app(cx);
    apply(cx, &[(CommandId::OpenWorktrees, &["secondary-shift-y"], &[])]);
    cx.simulate_keystrokes("secondary-shift-y");
    assert!(cx.read(|cx| app.read(cx).worktrees_open));
}

#[gpui::test]
fn a_key_does_nothing_when_its_command_is_unavailable(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_app(cx);
    apply(
        cx,
        &[
            (CommandId::DeleteSession, &["f6"], &[]),
            (CommandId::OpenWorktrees, &["f7"], &[]),
        ],
    );
    cx.simulate_keystrokes("secondary-p");
    // No session is open, so the palette does not offer Delete Session.
    cx.simulate_keystrokes("f6");
    cx.read(|cx| assert!(app.read(cx).command_palette.is_some()));
    // One that is available runs, and closes the palette like a chosen row.
    cx.simulate_keystrokes("f7");
    cx.read(|cx| {
        assert!(app.read(cx).command_palette.is_none());
        assert!(app.read(cx).worktrees_open);
    });
}

#[gpui::test]
fn a_global_key_works_with_nothing_focused(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_app(cx);
    // On macOS a ⌃ key carries a context rule, which no context would fail.
    apply(cx, &[(CommandId::OpenWorktrees, &["ctrl-alt-y"], &[])]);
    cx.update(|window, cx| window.blur(cx));
    cx.simulate_keystrokes("ctrl-alt-y");
    assert!(cx.read(|cx| app.read(cx).worktrees_open));
}

#[gpui::test]
fn typing_keys_still_win_in_the_message_box(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_app(cx);
    // The editor refuses these; a file written by hand can still ask.
    apply(cx, &[(CommandId::OpenWorktrees, &["secondary-a", "x"], &[])]);
    cx.simulate_keystrokes("x secondary-a");
    cx.read(|cx| {
        assert!(!app.read(cx).worktrees_open);
        assert_eq!(app.read(cx).input.read(cx).text(), "x");
    });
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn a_ctrl_key_added_on_macos_stays_with_the_terminal(cx: &mut gpui::TestAppContext) {
    let (_app, cx) = open_app(cx);
    apply(
        cx,
        &[(CommandId::OpenWorktrees, &["ctrl-c", "secondary-shift-y"], &[])],
    );
    let worktrees = Some(CommandId::OpenWorktrees);
    assert_eq!(runs(cx, "ctrl-c", &["Workbench", "Terminal"]), None);
    // pi's own screens take control keys as a terminal does.
    assert_eq!(runs(cx, "ctrl-c", &["Workbench", "CustomUi"]), None);
    assert_eq!(runs(cx, "ctrl-c", &["Workbench", "Composer"]), worktrees);
    // ⌘ never reaches the shell, so it works there too.
    assert_eq!(
        runs(cx, "secondary-shift-y", &["Workbench", "Terminal"]),
        worktrees
    );
}

/// Settings → Shortcuts, in a window tall enough to draw every row.
fn open_page(
    cx: &mut gpui::TestAppContext,
) -> (Entity<OrbitApp>, &mut gpui::VisualTestContext) {
    let (app, cx) = open_app(cx);
    cx.simulate_resize(gpui::size(px(1000.), px(12000.)));
    show_page(&app, cx);
    (app, cx)
}

fn show_page(app: &Entity<OrbitApp>, cx: &mut gpui::VisualTestContext) {
    app.update(cx, |app, cx| {
        app.settings_open = true;
        app.set_settings_section(SettingsSection::Shortcuts, cx);
        cx.notify();
    });
    cx.run_until_parked();
}

fn drawn(cx: &mut gpui::VisualTestContext, selector: &str) -> Option<gpui::Bounds<gpui::Pixels>> {
    cx.debug_bounds(selector.to_string().leak())
}

fn click(cx: &mut gpui::VisualTestContext, selector: &str) {
    let bounds = drawn(cx, selector).unwrap_or_else(|| panic!("{selector} is not on the page"));
    cx.simulate_click(bounds.center(), gpui::Modifiers::none());
}

fn release(cx: &mut gpui::VisualTestContext, chord: &str) {
    let os = cx.read(|cx| cx.platform_info().os);
    let keystroke = gpui::Keystroke::parse_with_os(chord, os).expect("a key");
    cx.simulate_event(gpui::KeyUpEvent { keystroke });
}

fn press(cx: &mut gpui::VisualTestContext, chord: &str) {
    cx.simulate_keystrokes(chord);
    release(cx, chord);
}

fn chords(id: CommandId) -> Vec<String> {
    crate::commands::chords(id)
}

fn recording(app: &Entity<OrbitApp>, cx: &mut gpui::VisualTestContext) -> bool {
    cx.read(|cx| app.read(cx).shortcut_editor.recording.is_some())
}

fn saved() -> serde_json::Value {
    let raw = std::fs::read(crate::keybindings::store::path()).unwrap_or_else(|_| b"{}".to_vec());
    serde_json::from_slice(&raw).expect("JSON")
}

#[gpui::test]
fn recording_a_key_adds_it_and_shows_it_in_the_palette(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_page(cx);
    click(cx, "shortcut-add-OpenWorktrees");
    assert!(recording(&app, cx));
    press(cx, "secondary-shift-y");
    assert!(!recording(&app, cx));

    let label = crate::platform::shortcuts::label("secondary-shift-y");
    assert_eq!(chords(CommandId::OpenWorktrees), ["secondary-shift-y"]);
    assert_eq!(
        crate::commands::spec(CommandId::OpenWorktrees).shortcut(),
        Some(label)
    );
    assert!(drawn(cx, "shortcut-remove-OpenWorktrees-0").is_some());
    assert_eq!(
        saved(),
        serde_json::json!({ "OpenWorktrees": { "add": ["secondary-shift-y"], "remove": [] } })
    );
    press(cx, "secondary-shift-y");
    assert!(cx.read(|cx| app.read(cx).worktrees_open));
}

#[gpui::test]
fn a_held_key_does_not_run_its_new_command(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_page(cx);
    click(cx, "shortcut-add-OpenWorktrees");
    // The system repeats a key that stays down.
    cx.simulate_keystrokes("secondary-shift-y secondary-shift-y secondary-shift-y");
    assert!(!cx.read(|cx| app.read(cx).worktrees_open));
    // Releasing the modifier is all macOS reports for a ⌘ key.
    cx.simulate_modifiers_change(gpui::Modifiers::none());
    cx.simulate_keystrokes("secondary-shift-y");
    assert!(cx.read(|cx| app.read(cx).worktrees_open));
}

#[gpui::test]
fn adding_a_shortcut_works_from_the_keyboard(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_page(cx);
    click(cx, "shortcut-add-OpenWorktrees");
    press(cx, "escape");
    // The row keeps the focus, so Tab goes on from it.
    press(cx, "tab");
    press(cx, "enter");
    assert!(recording(&app, cx));
    press(cx, "f6");
    assert!(!recording(&app, cx));
    assert_eq!(chords(CommandId::OpenWorktrees), ["f6"]);
}

#[gpui::test]
fn recording_an_existing_shortcut_does_not_run_it(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_page(cx);
    click(cx, "shortcut-add-OpenWorktrees");
    press(cx, "secondary-n");
    cx.read(|cx| {
        let app = app.read(cx);
        // A new session closes Settings.
        assert!(app.settings_open);
        assert!(app.shortcut_editor.pending.is_some());
    });
}

#[gpui::test]
fn recording_the_copy_key_does_not_copy(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_page(cx);
    cx.write_to_clipboard(ClipboardItem::new_string("mine".into()));
    click(cx, "shortcut-add-OpenWorktrees");
    press(cx, "secondary-c");
    // Copying is typing's own key, so it is refused and nothing is copied.
    cx.read(|cx| assert!(app.read(cx).shortcut_editor.refused.is_some()));
    assert_eq!(
        cx.read_from_clipboard().and_then(|item| item.text()).as_deref(),
        Some("mine")
    );
}

#[gpui::test]
fn recording_a_used_key_asks_first_and_replace_moves_it(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_page(cx);
    click(cx, "shortcut-add-OpenWorktrees");
    press(cx, "secondary-j");
    assert_eq!(chords(CommandId::ToggleTerminal), ["secondary-j"]);
    assert!(chords(CommandId::OpenWorktrees).is_empty());

    click(cx, "shortcut-replace-OpenWorktrees");
    assert!(chords(CommandId::ToggleTerminal).is_empty());
    assert_eq!(chords(CommandId::OpenWorktrees), ["secondary-j"]);
    cx.read(|cx| assert!(app.read(cx).shortcut_editor.pending.is_none()));
}

#[gpui::test]
fn cancelling_a_replace_changes_nothing(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_page(cx);
    for by_key in [false, true] {
        click(cx, "shortcut-add-OpenWorktrees");
        press(cx, "secondary-j");
        if by_key {
            press(cx, "escape");
        } else {
            click(cx, "shortcut-cancel-OpenWorktrees");
        }
        cx.read(|cx| {
            assert!(app.read(cx).shortcut_editor.pending.is_none());
            assert!(app.read(cx).settings_open);
        });
        assert_eq!(chords(CommandId::ToggleTerminal), ["secondary-j"]);
        assert!(chords(CommandId::OpenWorktrees).is_empty());
    }
}

#[gpui::test]
fn escape_cancels_recording_and_keeps_settings_open(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_page(cx);
    click(cx, "shortcut-add-OpenWorktrees");
    // Held a moment too long, it still closes nothing.
    cx.simulate_keystrokes("escape escape");
    assert!(!recording(&app, cx));
    assert!(cx.read(|cx| app.read(cx).settings_open));
    release(cx, "escape");
    press(cx, "escape");
    assert!(!cx.read(|cx| app.read(cx).settings_open));
}

#[gpui::test]
fn recording_stops_on_a_click_elsewhere_leaving_the_page_closing_settings_and_losing_the_window(
    cx: &mut gpui::TestAppContext,
) {
    let (app, cx) = open_page(cx);
    type Leave = fn(&Entity<OrbitApp>, &mut gpui::VisualTestContext);
    let ways: [(&str, Leave); 4] = [
        ("a click elsewhere", |_, cx| {
            let row = drawn(cx, "shortcut-row-Quit").expect("a row");
            cx.simulate_click(row.center(), gpui::Modifiers::none());
        }),
        ("another page", |app, cx| {
            app.update(cx, |app, cx| {
                app.set_settings_section(SettingsSection::General, cx)
            });
        }),
        ("closing Settings", |app, cx| {
            app.update(cx, |app, cx| {
                app.settings_open = false;
                cx.notify();
            });
        }),
        ("losing the window", |_, cx| cx.deactivate_window()),
    ];
    // Only an active window can lose that.
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    for (name, leave) in ways {
        show_page(&app, cx);
        click(cx, "shortcut-add-OpenWorktrees");
        assert!(recording(&app, cx), "{name}");
        leave(&app, cx);
        cx.run_until_parked();
        press(cx, "f6");
        assert!(!recording(&app, cx), "{name}");
        assert!(chords(CommandId::OpenWorktrees).is_empty(), "{name}");
    }
}

#[gpui::test]
fn holding_a_modifier_keeps_recording(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_page(cx);
    click(cx, "shortcut-add-OpenWorktrees");
    let held = cx.read(gpui::Modifiers::secondary_key);
    cx.simulate_modifiers_change(held);
    assert!(recording(&app, cx));
    cx.simulate_modifiers_change(gpui::Modifiers::none());
    assert!(recording(&app, cx));
    press(cx, "f6");
    assert_eq!(chords(CommandId::OpenWorktrees), ["f6"]);
}

#[gpui::test]
fn a_refused_key_says_why_and_keeps_recording(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_page(cx);
    click(cx, "shortcut-add-OpenWorktrees");
    let reason = |cx: &mut gpui::VisualTestContext| {
        cx.read(|cx| app.read(cx).shortcut_editor.refused.clone())
    };
    press(cx, "y");
    let modifier = crate::platform::shortcuts::label("cmd");
    assert_eq!(
        reason(cx),
        Some(tr!("shortcut.needs_modifier", modifier = modifier).to_string())
    );
    press(cx, "secondary-a");
    let keys = crate::platform::shortcuts::label("secondary-a");
    assert_eq!(
        reason(cx),
        Some(tr!("shortcut.reserved", keys = keys).to_string())
    );
    assert!(drawn(cx, "shortcut-line-OpenWorktrees").is_some());
    assert!(recording(&app, cx));
    press(cx, "f6");
    assert_eq!(reason(cx), None);
    assert_eq!(chords(CommandId::OpenWorktrees), ["f6"]);
}

#[gpui::test]
fn removing_the_last_key_leaves_add_shortcut(cx: &mut gpui::TestAppContext) {
    let (_app, cx) = open_page(cx);
    click(cx, "shortcut-remove-ToggleTerminal-0");
    assert!(chords(CommandId::ToggleTerminal).is_empty());
    assert!(drawn(cx, "shortcut-remove-ToggleTerminal-0").is_none());
    assert!(drawn(cx, "shortcut-add-ToggleTerminal").is_some());
}

#[gpui::test]
fn reset_shows_only_on_a_changed_command(cx: &mut gpui::TestAppContext) {
    let (_app, cx) = open_page(cx);
    assert!(drawn(cx, "shortcut-reset-ToggleTerminal").is_none());
    assert!(drawn(cx, "shortcuts-reset-all").is_none());
    click(cx, "shortcut-remove-ToggleTerminal-0");
    assert!(drawn(cx, "shortcuts-reset-all").is_some());
    click(cx, "shortcut-reset-ToggleTerminal");
    assert_eq!(chords(CommandId::ToggleTerminal), ["secondary-j"]);
    assert!(drawn(cx, "shortcut-reset-ToggleTerminal").is_none());
    assert_eq!(saved(), serde_json::json!({}));
}

#[gpui::test]
fn reset_asks_when_another_command_has_the_default(cx: &mut gpui::TestAppContext) {
    let (_app, cx) = open_page(cx);
    click(cx, "shortcut-add-OpenWorktrees");
    press(cx, "secondary-j");
    click(cx, "shortcut-replace-OpenWorktrees");
    click(cx, "shortcut-reset-ToggleTerminal");
    assert!(chords(CommandId::ToggleTerminal).is_empty());
    click(cx, "shortcut-replace-ToggleTerminal");
    assert_eq!(chords(CommandId::ToggleTerminal), ["secondary-j"]);
    assert!(chords(CommandId::OpenWorktrees).is_empty());
}

#[gpui::test]
fn fixed_keys_have_no_controls(cx: &mut gpui::TestAppContext) {
    let (_app, cx) = open_page(cx);
    for id in ["Quit", "OpenSessionSlot"] {
        assert!(drawn(cx, &format!("shortcut-row-{id}")).is_some());
        assert!(drawn(cx, &format!("shortcut-add-{id}")).is_none());
        assert!(drawn(cx, &format!("shortcut-remove-{id}-0")).is_none());
    }
    // Stop has Esc, which stays, and one more key, which need not.
    assert_eq!(chords(CommandId::AbortRun)[0], "escape");
    assert!(drawn(cx, "shortcut-remove-AbortRun-0").is_none());
    assert!(drawn(cx, "shortcut-remove-AbortRun-1").is_some());
    assert!(drawn(cx, "shortcut-add-AbortRun").is_some());
}

#[gpui::test]
fn every_command_is_listed_once(cx: &mut gpui::TestAppContext) {
    let (_app, cx) = open_page(cx);
    let mut tops = std::collections::BTreeSet::new();
    for spec in crate::commands::COMMANDS {
        let row = drawn(cx, &format!("shortcut-row-{:?}", spec.id));
        let row = row.unwrap_or_else(|| panic!("{:?} is not listed", spec.id));
        tops.insert(f32::from(row.top()) as i32);
    }
    assert_eq!(tops.len(), crate::commands::COMMANDS.len());
}

#[gpui::test]
fn an_unreadable_file_turns_editing_off_until_reset_all(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_app(cx);
    cx.simulate_resize(gpui::size(px(1000.), px(12000.)));
    let path = crate::keybindings::store::path();
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
    std::fs::write(&path, "{ not JSON").expect("write");
    cx.update(|_, cx| crate::keybindings::init(cx));
    show_page(&app, cx);

    assert!(drawn(cx, "shortcuts-unreadable").is_some());
    assert!(drawn(cx, "shortcut-add-OpenWorktrees").is_none());
    assert!(drawn(cx, "shortcut-remove-ToggleTerminal-0").is_none());
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "{ not JSON");

    click(cx, "shortcuts-reset-all");
    cx.read(|cx| {
        assert!(matches!(
            app.read(cx).pending_confirm,
            Some(confirm_ui::PendingConfirm::ResetShortcuts)
        ));
    });
    cx.update(|window, cx| app.update(cx, |app, cx| app.run_pending_confirm(window, cx)));
    cx.run_until_parked();
    assert!(drawn(cx, "shortcuts-unreadable").is_none());
    assert!(drawn(cx, "shortcut-add-OpenWorktrees").is_some());
    let kept = path.with_extension("json.bak");
    assert_eq!(std::fs::read_to_string(kept).expect("read"), "{ not JSON");
}

#[gpui::test]
fn a_skipped_entry_is_named_on_the_page(cx: &mut gpui::TestAppContext) {
    let (_app, cx) = open_page(cx);
    assert!(drawn(cx, "shortcuts-skipped").is_none());
    apply(cx, &[(CommandId::OpenWorktrees, &["y"], &[])]);
    assert!(drawn(cx, "shortcuts-skipped").is_some());
}

#[gpui::test]
fn a_failed_save_keeps_the_key_and_says_so(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_page(cx);
    let path = crate::keybindings::store::path();
    std::fs::create_dir_all(path.parent().expect("a folder")).expect("folder");
    // Broken by hand after Orbit read it.
    std::fs::write(&path, "{ not JSON").expect("write");
    click(cx, "shortcut-add-OpenWorktrees");
    press(cx, "f6");
    app.update(cx, |app, cx| app.tick_shortcut_saves(cx));

    assert_eq!(chords(CommandId::OpenWorktrees), ["f6"]);
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "{ not JSON");
    let said = tr!("shortcut.not_saved", error = "");
    cx.read(|cx| {
        let app = app.read(cx);
        assert!(app
            .toasts
            .items()
            .iter()
            .any(|toast| toast.title.starts_with(&*said)));
    });
}

fn search(app: &Entity<OrbitApp>, cx: &mut gpui::VisualTestContext, text: &str) {
    app.update(cx, |app, cx| {
        app.shortcut_filter
            .update(cx, |input, cx| input.set_text(text, cx))
    });
    cx.run_until_parked();
}

/// The commands on the page, in its order.
fn listed(cx: &mut gpui::VisualTestContext) -> Vec<CommandId> {
    crate::commands::COMMANDS
        .iter()
        .map(|spec| spec.id)
        .filter(|id| drawn(cx, &format!("shortcut-row-{id:?}")).is_some())
        .collect()
}

#[gpui::test]
fn search_matches_the_translated_name_and_the_keywords(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_page(cx);
    let name = crate::commands::title(CommandId::ToggleTerminal, false);
    search(&app, cx, &format!(" {} ", name.to_uppercase()));
    assert_eq!(listed(cx), [CommandId::ToggleTerminal]);
    // "conversation" is only in New Session's keywords.
    search(&app, cx, "conversation start");
    assert_eq!(listed(cx), [CommandId::NewSession]);
}

#[gpui::test]
fn pressing_keys_lists_every_command_that_uses_them(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_page(cx);
    // Terminal and Review are never active together, so they may share one.
    let shared = [CommandId::CloseTerminalTab, CommandId::ReviewFileNext];
    apply(cx, &shared.map(|id| (id, &["f6"] as &[&str], &[] as &[&str])));
    search(&app, cx, "session");
    click(cx, "shortcuts-search-keys");
    press(cx, "f6");
    let mut found = listed(cx);
    found.sort();
    let mut expected = shared.to_vec();
    expected.sort();
    assert_eq!(found, expected);
    cx.read(|cx| {
        let app = app.read(cx);
        assert!(app.settings_open);
        // One search at a time.
        assert_eq!(app.shortcut_filter.read(cx).text(), "");
    });
    search(&app, cx, "session");
    assert!(!listed(cx).contains(&CommandId::ReviewFileNext));
    assert!(cx.read(|cx| app.read(cx).shortcut_editor.key_filter.is_none()));
}

#[gpui::test]
fn a_key_search_finds_reserved_and_plain_keys(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_page(cx);
    for (chord, id) in [
        ("n", CommandId::ReviewFileNext),
        ("secondary-q", CommandId::Quit),
        ("secondary-3", CommandId::OpenSessionSlot),
    ] {
        click(cx, "shortcuts-search-keys");
        press(cx, chord);
        assert_eq!(listed(cx), [id], "{chord}");
    }
    click(cx, "shortcuts-search-keys");
    press(cx, "escape");
    assert!(!recording(&app, cx));
    assert_eq!(listed(cx), [CommandId::OpenSessionSlot]);
}

#[gpui::test]
fn an_empty_result_says_so(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_page(cx);
    assert!(drawn(cx, "shortcuts-none").is_none());
    search(&app, cx, "zzzz");
    assert!(listed(cx).is_empty());
    assert!(drawn(cx, "shortcuts-none").is_some());
}

#[gpui::test]
fn clearing_the_search_brings_every_group_back(cx: &mut gpui::TestAppContext) {
    let (app, cx) = open_page(cx);
    let all = crate::commands::COMMANDS.len();
    search(&app, cx, "terminal");
    assert!(listed(cx).len() < all);
    search(&app, cx, "");
    assert_eq!(listed(cx).len(), all);
    click(cx, "shortcuts-search-keys");
    press(cx, "secondary-j");
    assert_eq!(listed(cx).len(), 1);
    click(cx, "shortcuts-clear-keys");
    assert_eq!(listed(cx).len(), all);
}
