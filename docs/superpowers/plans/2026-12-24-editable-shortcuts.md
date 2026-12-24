# Editable Shortcuts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let a person record, remove and reset Orbit's shortcuts in Settings → Shortcuts, applied without a restart.

**Architecture:** `commands.rs` keeps the defaults (`BINDINGS`). A new `keybindings` module merges the person's changes from `~/.orbit-pi/keybindings.json` over them into one process-wide map, which both the GPUI keymap and every label read. The editor records keys with a GPUI keystroke interceptor, which runs before shortcuts do.

**Tech Stack:** Rust 1.100.1, GPUI 0.3.0, serde_json. No new dependencies.

**Spec:** `docs/superpowers/specs/2026-12-24-editable-shortcuts-design.md`

## Global Constraints

- Follow `AGENTS.md`. Read `.agents/skills/orbit-design/SKILL.md` before Tasks 4 and 5.
- `src/` means `crates/orbit-pi/src/` and `locales/` means `crates/orbit-pi/locales/`; other paths are from the repo root. One Cargo job at a time; no warnings.
- Work on a new branch. `main` had uncommitted edits to `CHANGELOG.md`, `src/app/view.rs` and `src/app/new_task_layout_tests.rs` on 2026-12-24 that belong to other work: do not stage, revert or commit them.
- File: `~/.orbit-pi/keybindings.json`, a map from `CommandId` name to `{ "add": [], "remove": [] }`. Chords are written with `secondary`.
- Fixed commands: `OpenSessionSlot`, `Quit`, `ReviewClose`. `escape`, `tab` and `shift-tab` are fixed on every command.
- Visible text goes through `tr!`; `locales/en.yml` owns the keys.
- Commit messages end with the attribution lines the session gives.

## Review Focus

1. **`-` as a key (`⌘-`):** labels split chords on `-`; it must read `⌘-`, not lose its key → Task 1.
2. **`ctrl-j` and `secondary-j` are the same key off macOS:** they must count as one in conflicts → Task 1.
3. **A file broken by a hand edit:** pressing × in the app must not overwrite it → Task 2.
4. **`⌃C` added on macOS:** the shell must still get it → Task 3.
5. **Recording a key that is already a shortcut, or the menu bar's (`⌘N`):** nothing else may happen → Task 4.

## File Structure

| File | Responsibility |
|---|---|
| `src/keybindings.rs` | Changes, merge, conflict checks, chord text; no UI |
| `src/keybindings/store.rs` | Reading and writing the file |
| `src/commands.rs` | Defaults; labels and GPUI bindings from the merged map |
| `src/app/shortcuts_ui.rs` | The page, recorder and conflict prompt (moves `shortcut_rows` and its helpers out of `settings.rs`) |
| `src/app/shortcuts_ui_tests.rs` | Page and recorder tests |

---

### Task 1: Merge changes over the defaults

**Files:**
- Create: `src/keybindings.rs`
- Modify: `src/main.rs` (`mod keybindings;`, `bind_keys`), `src/platform.rs` (`shortcuts`), `src/ui/kbd.rs`, `src/palette_recents.rs`, `src/commands.rs`
- Test: in `src/keybindings.rs` and `src/platform.rs`

**Interfaces — Produces:**

```rust
// commands.rs (moved from palette_recents.rs)
pub(crate) fn command_named(name: &str) -> Option<CommandId>;
// main.rs: the literal rows of bind_keys, in their current order
pub(crate) fn literal_bindings(cx: &App) -> Vec<KeyBinding>;
// platform::shortcuts
pub fn parts(chord: &str) -> Vec<&str>;          // "secondary--" → ["secondary", "-"]

// keybindings.rs
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change { pub add: Vec<String>, pub remove: Vec<String> }
pub type Changes = BTreeMap<CommandId, Change>;  // derive Ord on CommandId
#[derive(Clone, Debug, PartialEq)]
pub struct Row { pub id: CommandId, pub chord: String, pub context: Option<&'static str>, pub added: bool }
#[derive(Clone, Debug, PartialEq)]
pub struct Problem { pub entry: String, pub kind: ProblemKind }
pub enum ProblemKind { UnknownCommand, BadShape, BadKey(String), Fixed(String), NeedsModifier(String), Taken { chord: String, by: CommandId } }
pub enum Check { Ok, Same, Reserved, NeedsModifier, UsedBy(Vec<CommandId>) }

pub struct Reserved(/* normalized chord, context name */);
impl Reserved { pub fn new(cx: &App) -> Self }   // from literal_bindings, plus the fixed keys
pub fn chord_of(keystroke: &Keystroke, os: OperatingSystem) -> Option<String>;
pub fn merge(changes: &Changes, reserved: &Reserved, os: OperatingSystem) -> (Vec<Row>, Vec<Problem>);
pub fn check(id: CommandId, chord: &str, rows: &[Row], reserved: &Reserved, os: OperatingSystem) -> Check;
pub fn is_fixed(id: CommandId, chord: &str) -> bool;
// Each edits `changes`; an empty Change is dropped from the map.
pub fn add(changes: &mut Changes, id: CommandId, chord: &str, take_from: &[CommandId]);
pub fn remove(changes: &mut Changes, id: CommandId, chord: &str);
pub fn reset(changes: &mut Changes, id: CommandId, take_from: &[CommandId]);
```

**Rules these encode:**

- Compare chords after `Keystroke::parse_with_os(..).unparse(os)`, never as text.
- A command's added chord gets one row per distinct context its defaults use (`ReviewTreeNext` has two). A command with no default row is global.
- Contexts overlap when they are equal, when either is global, or when both start with `Review`.
- `check` order: own default or current key (`Same` if already on, `Ok` if a removed default) → `Reserved` → `NeedsModifier` → `UsedBy`. For a removed default, still return `UsedBy` when someone else now has it.
- `Reserved`: the fixed keys, `secondary-1`…`9`, `secondary-q`, and any `literal_bindings` row whose context overlaps the command's. For a global command that is every literal row. Terminal commands also reserve `secondary-c`/`secondary-v` on macOS and `ctrl-shift-c`/`ctrl-shift-v` elsewhere, which `terminal.rs` handles itself.
- `NeedsModifier` applies outside Review contexts. Accept `platform` or `control`, `f1`–`f24` bare, or `alt` with a key that types nothing (arrows, `home`, `end`, `pageup`, `pagedown`, `insert`, `delete`).
- `merge` places adds first, walking `COMMANDS` in order (a later clash becomes `Taken`), then the defaults, dropping removed ones and any that clash with an add. Two defaults that already overlap both stay. Row order is `BINDINGS` order, with adds after their command's defaults.
- `chord_of` returns `None` for a bare modifier. It writes `secondary`, `ctrl`, `cmd`, `alt`, `shift`, `fn`, then the key, using `secondary` for this platform's main modifier.

- [ ] **Step 1: Write the failing tests** in `keybindings.rs`:

```rust
no_changes_give_exactly_the_default_rows            // chords, contexts and order equal BINDINGS; no problems
an_added_key_keeps_the_defaults_and_a_removed_one_goes
replacing_takes_the_key_from_a_default_and_from_an_added_key
resetting_asks_when_another_command_now_has_the_default
an_added_key_is_bound_in_every_context_of_its_command   // ReviewTreeNext: 2 rows
terminal_and_review_can_share_a_key_but_global_cannot
the_same_key_spelled_two_ways_conflicts             // os = Linux: "ctrl-j" vs "secondary-j"
fixed_and_text_editing_keys_are_reserved            // escape, tab, secondary-1, secondary-q, secondary-c, secondary-z
a_plain_letter_needs_a_modifier_except_in_review    // "x", "alt-p", "shift-x" refused; "f5", "alt-home", "ctrl-x" accepted
two_added_keys_that_clash_keep_the_first_and_report_the_second
a_new_default_gives_way_to_the_persons_key
```

In `platform.rs`: `labels_keep_a_minus_key` asserts `parts("secondary--") == ["secondary", "-"]` and a label of `⌘-` / `Ctrl+-`; `the_super_key_is_not_called_ctrl` (off macOS, `super-j` reads `Win+J` on Windows and `Super+J` on Linux).

For `ctrl-x` in the modifier test, use macOS as `os`, where it is not Cut.

- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi keybindings`. Expected: FAIL to compile, module missing.
- [ ] **Step 3: Implement.** Make `label`, `kbd_shortcut` and `shortcut_text` use `parts`. Have `bind_keys` register the debug-only frame-time chords first, then the commands, then `literal_bindings(cx)`, so a person's key beats the debug ones and typing beats both.
- [ ] **Step 4: Run** the same filter, then `… shortcuts` and `… startup_registers`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(shortcuts): merge changes over the default keys`.

### Task 2: Read and save the file

**Files:**
- Create: `src/keybindings/store.rs`
- Modify: `src/keybindings.rs`, `src/small_store.rs`

**Interfaces — Consumes:** `Changes`, `Change`, `Problem`, `command_named`. **Produces:**

```rust
// small_store.rs: like `update`, but Err when the file exists and does not parse; writes nothing then
pub(crate) fn update_strict<T: Serialize + DeserializeOwned + Default>(path: &Path, edit: impl FnOnce(&mut T) -> bool) -> Result<T, String>;

// keybindings/store.rs
pub enum Loaded { Ok { changes: Changes, problems: Vec<Problem> }, Unreadable(String) }
pub fn path() -> PathBuf;                                   // ~/.orbit-pi/keybindings.json
pub fn load(path: &Path) -> Loaded;                         // missing file = no changes
pub fn save(path: &Path, id_changes: Vec<(CommandId, Option<Change>)>) -> Result<(), String>;
pub fn reset_all(path: &Path) -> Result<(), String>;        // rename to keybindings.json.bak, replacing an older one
```

Read as `BTreeMap<String, serde_json::Value>` and parse each entry alone, so one bad entry cannot reject the file. `save` edits only the named commands.

- [ ] **Step 1: Write the failing tests** in `store.rs`, each in its own `tempfile::tempdir()`:

```rust
a_missing_file_is_no_changes
changes_survive_a_round_trip
one_bad_entry_is_reported_and_the_rest_load     // unknown command, "add": 5, an unparsable key
saving_keeps_entries_orbit_does_not_understand
a_file_that_is_not_json_is_never_overwritten    // load = Unreadable; save = Err; bytes unchanged
reset_all_keeps_the_old_file_as_a_backup
```

- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi keybindings::store`. Expected: FAIL.
- [ ] **Step 3: Implement** the functions above.
- [ ] **Step 4: Run** the same filter and `… small_store`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(shortcuts): keep shortcut changes in keybindings.json`.

### Task 3: Bind and label from the merged map

**Files:**
- Modify: `src/keybindings.rs`, `src/commands.rs`, `src/main.rs`, `src/app/pickers.rs`, `src/command_palette.rs`, `src/app/{view,sidebar,settings}.rs`, `src/model_selector.rs`, `src/transcript_view.rs`, `src/git_panel/mod.rs`, `locales/*.yml`

**Interfaces — Produces:**

```rust
// keybindings.rs: process-wide; thread-local under cfg(test), like layout.rs
pub struct Active { pub changes: Changes, pub rows: Vec<Row>, pub problems: Vec<Problem>, pub unreadable: Option<String> }
pub fn active() -> Arc<Active>;
pub fn init(cx: &App);                               // load + merge, before the first bind_keys
pub fn apply(changes: Changes, cx: &mut App);        // merge, publish, rebind, set_app_menus
// commands.rs
pub fn chords(id: CommandId) -> Vec<String>;         // every key in force, for the editor
pub fn primary_chord(id: CommandId) -> Option<String>;
// main.rs
pub struct RunAppCommand { pub id: CommandId }       // #[action(namespace = orbit_keys, no_json)]
// pickers.rs
fn palette_snapshot(&self, cx: &App) -> PaletteSnapshot;
fn on_run_app_command(&mut self, action: &RunAppCommand, window: &mut Window, cx: &mut Context<Self>);
```

- [ ] **Step 1: Write the failing tests.** In `commands.rs`: `an_unchanged_command_advertises_what_it_did_before` (every spec's `shortcuts()` equals its `chord` + `alt_chord` labels); `a_changed_command_advertises_its_new_key`; `a_command_with_no_key_has_a_bare_tooltip`. In a new `src/app/shortcuts_ui_tests.rs`, with an app opened as in `focus_return_tests::open_app`:

```rust
a_changed_key_works_at_once_and_the_old_one_stops   // apply(), then simulate both chords
a_palette_only_command_runs_from_its_key            // OpenWorktrees
a_key_does_nothing_when_its_command_is_unavailable  // DeleteSession with no open session
a_global_key_works_with_nothing_focused
typing_keys_still_win_in_the_message_box
a_ctrl_key_added_on_macos_stays_with_the_terminal   // cfg(macos): no action with "Terminal" focused; fires elsewhere
```

- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi shortcuts_ui` and `… commands`. Expected: FAIL.
- [ ] **Step 3: Implement the bindings.** `key_bindings` maps `active().rows` through `action_binding`, whose palette-only arm now returns `RunAppCommand { id }`. Rows with `added`, no context, `ctrl` and no `cmd` on macOS bind with `!Terminal`. GPUI never matches a predicate against an empty context stack, so give the app's root element `.key_context("Workbench")`. `apply` runs inside `cx.defer`: it calls `clear_key_bindings`, `bind_keys`, `set_app_menus`, then `refresh_windows`.
- [ ] **Step 4: Implement the command gate.** Move the snapshot built in `on_toggle_command_palette` into `palette_snapshot`; `on_run_app_command` returns unless `command_enabled(id, &snapshot)`, then calls `run_command`.
- [ ] **Step 5: Implement the labels.** `CommandSpec::shortcuts` keeps the advertised keys for an unchanged command and uses `chords(id)` for a changed one. Replace each direct constant with `primary_chord`, and draw nothing when it is `None`:

| Site | Command |
|---|---|
| `app/view.rs` new-session row (`shortcut_text(… NEW_SESSION`) | `NewSession` |
| `app/sidebar.rs` `sidebar-palette-shortcut` | `ToggleCommandPalette` |
| `model_selector.rs` *Manage models*; `command_palette.rs` General settings row | `OpenSettings` |
| `app/settings.rs` *Show sidebar* description | `ToggleSidebar` |
| `transcript_view.rs` rail hint (⌘↑ ⌘↓ typed in the text) | `PrevTurn`, `NextTurn` |
| `git_panel/mod.rs` `reauth_copied` (⌘J typed in the text) | `ToggleTerminal` |

Give the last two strings a `%{keys}` placeholder in all ten locales. Add a no-key variant of the last three rows' strings: `settings.show_the_sessions_sidebar`, `transcript_view.click_a_line`, `git_panel.reauth_copied_no_key`. When only one of the two turn keys is set, use the no-key rail hint.

- [ ] **Step 6: Run** the Step 2 filters, `… i18n`, `… command_palette`, `… focus_return`, and `python3 scripts/check_i18n.py`. Expected: PASS.
- [ ] **Step 7: Commit** `feat(shortcuts): bind and label the merged keys`.

### Task 4: Record, replace, remove and reset on the page

**Files:**
- Create: `src/app/shortcuts_ui.rs`
- Modify: `src/app.rs` (module, field, interceptor), `src/app/settings.rs` (remove the moved functions), `src/app/confirm_ui.rs` (`PendingConfirm::ResetShortcuts`), `locales/en.yml`
- Test: `src/app/shortcuts_ui_tests.rs`

**Interfaces — Consumes:** Tasks 1–3. **Produces:**

```rust
pub(super) enum RecordTarget { Command(CommandId), Filter }
pub(super) enum Pending { Add { id: CommandId, chord: String, used_by: Vec<CommandId> }, Reset { id: CommandId, used_by: Vec<CommandId> } }
pub(super) struct ShortcutEditor {
    pub recording: Option<RecordTarget>,
    pub pending: Option<Pending>,
    pub refused: Option<(CommandId, String)>,     // the reason, already translated
    pub saves: Vec<Receiver<Result<(), String>>>, // small_store::ask, drained on the heartbeat
}
impl OrbitApp {
    pub(super) fn start_recording(&mut self, target: RecordTarget, window: &mut Window, cx: &mut Context<Self>);
    pub(super) fn stop_recording(&mut self, cx: &mut Context<Self>);
    fn record_keystroke(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>);
    fn change_shortcuts(&mut self, edit: impl FnOnce(&mut Changes), cx: &mut Context<Self>); // apply now, save in order
}
```

**Copy (en.yml, exact):**

| Key | Text |
|---|---|
| `shortcut.add` | Add shortcut |
| `shortcut.add_for` | Add a shortcut for %{command} |
| `shortcut.remove` | Remove %{keys} from %{command} |
| `shortcut.recording` | Press the keys, or Esc to cancel |
| `shortcut.used_by` | %{keys} is already used by %{commands}. |
| `shortcut.replace` | Replace |
| `shortcut.reserved` | %{keys} is used for typing or by Orbit and can’t be changed. |
| `shortcut.needs_modifier` | Add %{modifier} or Ctrl, or use a function key. |
| `shortcut.changed` | Changed |
| `shortcut.reset` | Reset |
| `shortcut.reset_all` | Reset all |
| `shortcut.reset_all_title` | Reset all shortcuts? |
| `shortcut.reset_all_body` | Every shortcut goes back to its default. Your current file is kept as keybindings.json.bak. |
| `shortcut.not_saved` | Shortcut changed, but not saved: %{error} |
| `shortcut.unreadable` | keybindings.json can’t be read, so the default shortcuts are in use. Fix the file and restart Orbit, or reset all. |
| `shortcut.skipped` | %{count} entries in keybindings.json were skipped: %{entries} |

- [ ] **Step 1: Write the failing tests:**

```rust
recording_a_key_adds_it_and_shows_it_in_the_palette
recording_an_existing_shortcut_does_not_run_it      // secondary-n starts no session
recording_a_used_key_asks_first_and_replace_moves_it
cancelling_a_replace_changes_nothing
escape_cancels_recording_and_keeps_settings_open
recording_stops_on_a_click_elsewhere_leaving_the_page_closing_settings_and_losing_the_window
holding_a_modifier_keeps_recording
a_refused_key_says_why_and_keeps_recording
removing_the_last_key_leaves_add_shortcut
reset_shows_only_on_a_changed_command
fixed_keys_have_no_controls                         // Quit, ⌘1–⌘9, Esc on Stop
every_command_is_listed_once                        // all of COMMANDS, including palette-only
an_unreadable_file_turns_editing_off_until_reset_all
a_failed_save_keeps_the_key_and_says_so
```

- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi shortcuts_ui`. Expected: FAIL.
- [ ] **Step 3: Implement the recorder.** Install its `intercept_keystrokes` ahead of the two in `OrbitApp::new`. While recording, call `cx.stop_propagation()` for every key, and make the copy and → interceptors return early. GPUI still calls the first key-down listener after an interceptor stops a key, so move focus to the recording row first; release of Enter or Space must not press its button again. The mouse and scrolling stay live.
- [ ] **Step 4: Implement the page.** Build rows on `setting_row`, `chord_keycap`, `IconButton` and `Button`. × and **+** are always drawn, not hover-only, with the names from the copy table. Put the conflict line under its row, not in a dialog. Keep the composer section as it is.
- [ ] **Step 5: Run** the Step 2 filter. Expected: PASS.
- [ ] **Step 6: Commit** `feat(settings): edit shortcuts`.

### Task 5: Search by name or by keys

**Files:**
- Modify: `src/app/shortcuts_ui.rs`, `src/app.rs` (a `shortcut_filter: Entity<ComposerInput>` beside `settings_filter`), `locales/en.yml`
- Test: `src/app/shortcuts_ui_tests.rs`

**Interfaces — Consumes:** `RecordTarget::Filter`. **Produces:** `ShortcutEditor::key_filter: Option<String>` (a chord; clears the text filter, and typing clears it).

**Copy:** `shortcut.search` "Search commands", `shortcut.search_by_keys` "Search by pressing keys", `shortcut.no_match` "No matching shortcuts".

- [ ] **Step 1: Write the failing tests:** `search_matches_the_translated_name_and_the_keywords`; `pressing_keys_lists_every_command_that_uses_them`; `a_key_search_finds_reserved_and_plain_keys` (`escape` cannot be searched, it cancels; `n` lists the Review command); `an_empty_result_says_so`; `clearing_the_search_brings_every_group_back`.
- [ ] **Step 2: Run** `cargo test -p orbit-pi --bin orbit-pi shortcuts_ui`. Expected: FAIL.
- [ ] **Step 3: Implement** with `search_field`, the keyboard icon button (`icons/keyboard.svg`) at its trailing end, and the recorded chord shown as a keycap with ×. Hide groups with no match.
- [ ] **Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit** `feat(settings): search shortcuts by name or keys`.

### Task 6: Languages, accessibility, docs and the full check

**Files:**
- Modify: `locales/*.yml`, `src/app/a11y_tests.rs`, `INTENT.md`, `README.md`, `CHANGELOG.md`, `docs/agent-reference.md`

- [ ] **Step 1: Add accessibility tests:** `broken_controls()` is empty with the page idle, recording, and showing a conflict; the recording prompt, a refusal and a conflict are announced.
- [ ] **Step 2: Translate.** Run `python3 scripts/check_i18n.py --sync`, then write the new lines in all nine languages.
- [ ] **Step 3: Update the docs:** extend INTENT **D13** with the layer described in the spec's *Decision to record*, and *Implementation status*; README *Native*; CHANGELOG `[Unreleased]`; in `docs/agent-reference.md`, the new files and a line above *Keybindings (current)* saying these are defaults.
- [ ] **Step 4: Run everything**, each expected to pass with no warnings:

```bash
python3 scripts/check_i18n.py && python3 scripts/check_a11y.py && python3 scripts/check_states.py
cargo clippy -p orbit-pi --all-targets -- -D warnings
cargo test -p orbit-pi --bin orbit-pi
git diff --check
```

- [ ] **Step 5: Exercise it** with `bacon run`: record a new key, replace one, reset it, restart and see it kept. On macOS, record `⌘N` and `⌘,` and confirm the menu bar does not act, then confirm the menu shows a changed key. With `⌃C` added to a command, confirm it still interrupts a program in the terminal.
- [ ] **Step 6: Commit** `docs(shortcuts): describe editable shortcuts`.
- [ ] **Step 7: Report what was not checked:** Windows and Linux key delivery (including the Super key), non-US keyboard layouts, and any step above that was not done by hand. Do not claim them from tests.
