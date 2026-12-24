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
    assert_eq!(runs(cx, "ctrl-c", &["Workbench", "Composer"]), worktrees);
    // ⌘ never reaches the shell, so it works there too.
    assert_eq!(
        runs(cx, "secondary-shift-y", &["Workbench", "Terminal"]),
        worktrees
    );
}
