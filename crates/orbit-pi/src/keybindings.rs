//! The person's changes to the default shortcuts, merged over
//! [`BINDINGS`](crate::commands::BINDINGS).
//!
//! Only the changes are kept, so a default added by an update still arrives.
//! The keymap and every label read the merged rows. Chords are compared as
//! keystrokes, never as text: `ctrl-j` and `secondary-j` are one key off macOS.

pub mod store;

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
#[cfg(not(test))]
use std::sync::RwLock;

use gpui::{App, Keystroke, OperatingSystem};
use serde::{Deserialize, Serialize};

use crate::commands::{CommandId, BINDINGS, COMMANDS};

/// What the person changed about one command.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Change {
    pub add: Vec<String>,
    pub remove: Vec<String>,
}

pub type Changes = BTreeMap<CommandId, Change>;

/// One key in force.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: CommandId,
    pub chord: String,
    /// `None` = global; otherwise the key context that owns it.
    pub context: Option<&'static str>,
    /// The person's key, not a default.
    pub added: bool,
}

/// An entry of the file that was skipped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// The command's name, as the file spells it.
    pub entry: String,
    pub kind: ProblemKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProblemKind {
    UnknownCommand,
    BadShape,
    BadKey(String),
    Fixed(String),
    NeedsModifier(String),
    Taken { chord: String, by: CommandId },
}

/// Whether a command may have a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Check {
    Ok,
    /// The command already has it.
    Same,
    /// Typing, or a key of Orbit's that cannot change.
    Reserved,
    NeedsModifier,
    UsedBy(Vec<CommandId>),
}

/// The keys in force, for the keymap and every label.
#[derive(Clone, Debug)]
pub struct Active {
    pub changes: Changes,
    pub rows: Vec<Row>,
    pub problems: Vec<Problem>,
    /// Why the file could not be read. Editing is off until it can.
    pub unreadable: Option<String>,
}

impl Default for Active {
    fn default() -> Self {
        Self {
            changes: Changes::new(),
            rows: BINDINGS
                .iter()
                .map(|binding| Row {
                    id: binding.id,
                    chord: binding.chord.to_string(),
                    context: binding.context,
                    added: false,
                })
                .collect(),
            problems: Vec::new(),
            unreadable: None,
        }
    }
}

#[cfg(not(test))]
static ACTIVE: RwLock<Option<Arc<Active>>> = RwLock::new(None);

// Each test has its own keys, whatever runs beside it.
#[cfg(test)]
thread_local! {
    static ACTIVE: std::cell::RefCell<Option<Arc<Active>>> =
        const { std::cell::RefCell::new(None) };
}

pub fn active() -> Arc<Active> {
    #[cfg(not(test))]
    {
        if let Some(active) = ACTIVE.read().ok().and_then(|active| active.clone()) {
            return active;
        }
        let active = Arc::<Active>::default();
        publish(active.clone());
        active
    }
    #[cfg(test)]
    ACTIVE.with_borrow_mut(|active| active.get_or_insert_default().clone())
}

fn publish(active: Arc<Active>) {
    #[cfg(not(test))]
    if let Ok(mut current) = ACTIVE.write() {
        *current = Some(active);
    }
    #[cfg(test)]
    ACTIVE.set(Some(active));
}

/// Read the file, before the first `bind_keys`.
pub fn init(cx: &App) {
    publish(Arc::new(match store::load(&store::path()) {
        store::Loaded::Ok { changes, problems } => merged(changes, problems, cx),
        store::Loaded::Unreadable(error) => {
            eprintln!("orbit: cannot read keybindings.json: {error}");
            Active {
                unreadable: Some(error),
                ..Active::default()
            }
        }
    }));
}

fn merged(changes: Changes, mut problems: Vec<Problem>, cx: &App) -> Active {
    let os = cx.platform_info().os;
    let (rows, found) = merge(&changes, &Reserved::new(cx), os);
    problems.extend(found);
    Active {
        changes,
        rows,
        problems,
        unreadable: None,
    }
}

/// Put these changes in force everywhere, now.
pub fn apply(changes: Changes, cx: &mut App) {
    // Entries the file holds that are no `Change` are still skipped, until the
    // person sets that command here.
    let skipped = active()
        .problems
        .iter()
        .filter(|problem| match problem.kind {
            ProblemKind::UnknownCommand => true,
            ProblemKind::BadShape => !changes
                .keys()
                .any(|id| format!("{id:?}") == problem.entry),
            _ => false,
        })
        .cloned()
        .collect();
    publish(Arc::new(merged(changes, skipped, cx)));
    rebind(cx);
}

/// Put the defaults in force, forgetting the file's problems with it.
pub fn clear(cx: &mut App) {
    publish(Arc::default());
    rebind(cx);
}

fn rebind(cx: &mut App) {
    // Later: the key being handled may still be reading the keymap.
    cx.defer(|cx| {
        cx.clear_key_bindings();
        crate::bind_keys(cx);
        // The menu bar copies its key equivalents from the keymap.
        crate::set_app_menus(cx);
        cx.refresh_windows();
    });
}

/// Commands whose keys cannot change.
const FIXED_COMMANDS: [CommandId; 3] = [
    CommandId::OpenSessionSlot,
    CommandId::Quit,
    CommandId::ReviewClose,
];

/// Keys no command can gain or lose.
const FIXED_KEYS: [&str; 3] = ["escape", "tab", "shift-tab"];

/// Named keys a shortcut may use, beside single characters and `f1`–`f24`.
/// These type nothing, so Alt is enough of a modifier for them.
const SILENT_KEYS: [&str; 10] = [
    "up", "down", "left", "right", "home", "end", "pageup", "pagedown", "insert", "delete",
];
const OTHER_NAMED_KEYS: [&str; 6] = ["enter", "escape", "tab", "space", "backspace", "menu"];

/// The keys typing needs, from the literal rows of `bind_keys`.
pub struct Reserved(HashSet<(String, Option<String>)>);

impl Reserved {
    pub fn new(cx: &App) -> Self {
        let os = cx.platform_info().os;
        Self(
            crate::literal_bindings(cx)
                .iter()
                .filter_map(|binding| {
                    let [keystroke] = binding.keystrokes() else {
                        return None;
                    };
                    let context = binding.predicate().map(|predicate| predicate.to_string());
                    Some((keystroke.inner().unparse(os), context))
                })
                .collect(),
        )
    }

    #[cfg(test)]
    fn from_rows(
        rows: impl IntoIterator<Item = (&'static str, Option<String>)>,
        os: OperatingSystem,
    ) -> Self {
        Self(
            rows.into_iter()
                .map(|(chord, context)| (key_text(chord, os).expect("a key"), context))
                .collect(),
        )
    }

    fn holds(&self, key: &str, contexts: &[Option<&'static str>]) -> bool {
        self.0.iter().any(|(taken, taken_in)| {
            taken == key
                && contexts
                    .iter()
                    .any(|context| overlaps(taken_in.as_deref(), *context))
        })
    }
}

/// The keystroke `chord` spells, when it is one Orbit can bind.
fn parse(chord: &str, os: OperatingSystem) -> Option<Keystroke> {
    let keystroke = Keystroke::parse_with_os(chord, os).ok()?;
    let key = keystroke.key.as_str();
    let mut chars = key.chars();
    let known = match (chars.next(), chars.next()) {
        (Some(only), None) => !only.is_whitespace() && !only.is_control(),
        _ => is_function_key(key) || SILENT_KEYS.contains(&key) || OTHER_NAMED_KEYS.contains(&key),
    };
    (known && keystroke.key_char.is_none()).then_some(keystroke)
}

fn is_function_key(key: &str) -> bool {
    key.strip_prefix('f')
        .and_then(|number| number.parse::<u8>().ok())
        .is_some_and(|number| (1..=24).contains(&number))
}

/// One spelling per key, for comparing.
fn key_text(chord: &str, os: OperatingSystem) -> Option<String> {
    Some(parse(chord, os)?.unparse(os))
}

/// Whether two spellings are one key.
pub fn same_key(one: &str, other: &str, os: OperatingSystem) -> bool {
    let key = key_text(one, os);
    key.is_some() && key == key_text(other, os)
}

/// How the file and the labels spell a pressed key, or `None` while only
/// modifiers are held.
pub fn chord_of(keystroke: &Keystroke, os: OperatingSystem) -> Option<String> {
    if keystroke.is_modifier_key() || keystroke.key.is_empty() {
        return None;
    }
    let modifiers = &keystroke.modifiers;
    let (main, other, other_name) = if os == OperatingSystem::Mac {
        (modifiers.platform, modifiers.control, "ctrl-")
    } else {
        (modifiers.control, modifiers.platform, "cmd-")
    };
    let mut chord = String::new();
    for (held, name) in [
        (main, "secondary-"),
        (other, other_name),
        (modifiers.alt, "alt-"),
        (modifiers.shift, "shift-"),
        (modifiers.function, "fn-"),
    ] {
        if held {
            chord.push_str(name);
        }
    }
    chord.push_str(&keystroke.key);
    // A key the parser would not read back cannot be saved.
    parse(&chord, os).is_some().then_some(chord)
}

/// Whether two contexts can be active at once.
fn overlaps(one: Option<&str>, other: Option<&str>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => {
            one == other || (one.starts_with("Review") && other.starts_with("Review"))
        }
        _ => true,
    }
}

/// Where a command's keys work: where its defaults do, else everywhere.
fn contexts_of(id: CommandId) -> Vec<Option<&'static str>> {
    let mut contexts = Vec::new();
    for binding in BINDINGS.iter().filter(|binding| binding.id == id) {
        if !contexts.contains(&binding.context) {
            contexts.push(binding.context);
        }
    }
    if contexts.is_empty() {
        contexts.push(None);
    }
    contexts
}

fn is_default(id: CommandId, key: &str, os: OperatingSystem) -> bool {
    BINDINGS
        .iter()
        .any(|binding| binding.id == id && key_text(binding.chord, os).as_deref() == Some(key))
}

pub fn is_fixed(id: CommandId, chord: &str) -> bool {
    FIXED_COMMANDS.contains(&id) || FIXED_KEYS.contains(&chord)
}

/// The reason a command may never have this key, whoever else has it.
fn refusal(
    id: CommandId,
    keystroke: &Keystroke,
    reserved: &Reserved,
    os: OperatingSystem,
) -> Option<Check> {
    let key = keystroke.unparse(os);
    let contexts = contexts_of(id);
    let slots = '1'..='9';
    let is = |chord: &str| key_text(chord, os).as_deref() == Some(key.as_str());
    let mut fixed = FIXED_COMMANDS.contains(&id)
        || FIXED_KEYS.iter().any(|chord| is(chord))
        || is(crate::platform::shortcuts::QUIT)
        || slots.into_iter().any(|slot| is(&format!("secondary-{slot}")))
        || reserved.holds(&key, &contexts);
    let modifiers = &keystroke.modifiers;
    if contexts.contains(&Some("Terminal")) {
        // The grid copies and pastes by itself, and on macOS every ⌃ key
        // belongs to the shell.
        fixed |= if os == OperatingSystem::Mac {
            is("cmd-c") || is("cmd-v") || (modifiers.control && !modifiers.platform)
        } else {
            is("ctrl-c") || is("ctrl-shift-c") || is("ctrl-shift-v")
        };
    }
    if fixed {
        return Some(Check::Reserved);
    }
    let name = keystroke.key.as_str();
    let safe = modifiers.platform
        || modifiers.control
        || is_function_key(name)
        || (modifiers.alt && SILENT_KEYS.contains(&name))
        || contexts
            .iter()
            .all(|context| context.is_some_and(|context| context.starts_with("Review")));
    (!safe).then_some(Check::NeedsModifier)
}

/// Commands other than `id` with this key where `id` would have it too.
fn users(
    id: CommandId,
    key: &str,
    rows: &[Row],
    added_only: bool,
    os: OperatingSystem,
) -> Vec<CommandId> {
    let contexts = contexts_of(id);
    let mut users = Vec::new();
    for row in rows {
        if row.id != id
            && (row.added || !added_only)
            && !users.contains(&row.id)
            && contexts.iter().any(|context| overlaps(*context, row.context))
            && key_text(&row.chord, os).as_deref() == Some(key)
        {
            users.push(row.id);
        }
    }
    users
}

/// Whether `id` may have `chord`, given the keys now in force.
pub fn check(
    id: CommandId,
    chord: &str,
    rows: &[Row],
    reserved: &Reserved,
    os: OperatingSystem,
) -> Check {
    let Some(keystroke) = parse(chord, os) else {
        return Check::Reserved;
    };
    let key = keystroke.unparse(os);
    if rows
        .iter()
        .any(|row| row.id == id && key_text(&row.chord, os).as_deref() == Some(&key))
    {
        return Check::Same;
    }
    // A default the person removed can always come back; two defaults that
    // share a key were never in conflict.
    let default = is_default(id, &key, os);
    if !default {
        if let Some(refusal) = refusal(id, &keystroke, reserved, os) {
            return refusal;
        }
    }
    let users = users(id, &key, rows, default, os);
    if users.is_empty() {
        Check::Ok
    } else {
        Check::UsedBy(users)
    }
}

/// Commands the person gave one of `id`'s defaults to.
pub fn reset_conflicts(id: CommandId, rows: &[Row], os: OperatingSystem) -> Vec<CommandId> {
    let mut conflicts = Vec::new();
    for binding in BINDINGS.iter().filter(|binding| binding.id == id) {
        let Some(key) = key_text(binding.chord, os) else {
            continue;
        };
        for user in users(id, &key, rows, true, os) {
            if !conflicts.contains(&user) {
                conflicts.push(user);
            }
        }
    }
    conflicts
}

/// The keys in force: the person's, then the defaults they leave standing.
/// Rows keep the registry's order, each command's own keys after its defaults.
pub fn merge(
    changes: &Changes,
    reserved: &Reserved,
    os: OperatingSystem,
) -> (Vec<Row>, Vec<Problem>) {
    let mut added: Vec<Row> = Vec::new();
    let mut removed: HashSet<(CommandId, String)> = HashSet::new();
    let mut problems = Vec::new();
    for spec in COMMANDS {
        let id = spec.id;
        let Some(change) = changes.get(&id) else {
            continue;
        };
        let mut skip = |kind| {
            problems.push(Problem {
                entry: format!("{id:?}"),
                kind,
            })
        };
        for chord in &change.remove {
            match key_text(chord, os) {
                None => skip(ProblemKind::BadKey(chord.clone())),
                Some(key) => {
                    let fixed = FIXED_COMMANDS.contains(&id)
                        || FIXED_KEYS
                            .iter()
                            .any(|fixed| key_text(fixed, os).as_deref() == Some(&key));
                    if fixed {
                        skip(ProblemKind::Fixed(chord.clone()));
                    } else {
                        removed.insert((id, key));
                    }
                }
            }
        }
        for chord in &change.add {
            let Some(keystroke) = parse(chord, os) else {
                skip(ProblemKind::BadKey(chord.clone()));
                continue;
            };
            let key = keystroke.unparse(os);
            if is_default(id, &key, os) {
                continue;
            }
            match refusal(id, &keystroke, reserved, os) {
                Some(Check::NeedsModifier) => {
                    skip(ProblemKind::NeedsModifier(chord.clone()));
                    continue;
                }
                Some(_) => {
                    skip(ProblemKind::Fixed(chord.clone()));
                    continue;
                }
                None => {}
            }
            if let Some(by) = users(id, &key, &added, true, os).first() {
                skip(ProblemKind::Taken {
                    chord: chord.clone(),
                    by: *by,
                });
                continue;
            }
            let Some(chord) = chord_of(&keystroke, os) else {
                continue;
            };
            if added.iter().any(|row| row.id == id && row.chord == chord) {
                continue;
            }
            added.extend(contexts_of(id).into_iter().map(|context| Row {
                id,
                chord: chord.clone(),
                context,
                added: true,
            }));
        }
    }

    let mut rows = Vec::with_capacity(BINDINGS.len() + added.len());
    for (ix, binding) in BINDINGS.iter().enumerate() {
        let key = key_text(binding.chord, os).unwrap_or_default();
        let taken = added.iter().any(|row| {
            row.id != binding.id
                && overlaps(row.context, binding.context)
                && key_text(&row.chord, os).as_deref() == Some(&key)
        });
        if !taken && !removed.contains(&(binding.id, key)) {
            rows.push(Row {
                id: binding.id,
                chord: binding.chord.to_string(),
                context: binding.context,
                added: false,
            });
        }
        if !BINDINGS[ix + 1..].iter().any(|later| later.id == binding.id) {
            // Copied, not moved: the defaults still to come are checked
            // against every added key.
            rows.extend(added.iter().filter(|row| row.id == binding.id).cloned());
        }
    }
    // Commands with no default keys.
    rows.extend(
        added
            .into_iter()
            .filter(|row| BINDINGS.iter().all(|binding| binding.id != row.id)),
    );
    (rows, problems)
}

/// Give `id` a key, taking it from the commands in `take_from`.
pub fn add(
    changes: &mut Changes,
    id: CommandId,
    chord: &str,
    take_from: &[CommandId],
    os: OperatingSystem,
) {
    for other in take_from {
        remove(changes, *other, chord, os);
    }
    let Some(key) = key_text(chord, os) else {
        return;
    };
    let change = changes.entry(id).or_default();
    if is_default(id, &key, os) {
        change
            .remove
            .retain(|removed| key_text(removed, os).as_deref() != Some(&key));
    } else if !change
        .add
        .iter()
        .any(|added| key_text(added, os).as_deref() == Some(&key))
    {
        change.add.push(chord.to_string());
    }
    drop_empty(changes, id);
}

/// Take a key from `id`.
pub fn remove(changes: &mut Changes, id: CommandId, chord: &str, os: OperatingSystem) {
    let Some(key) = key_text(chord, os) else {
        return;
    };
    let same = |other: &String| key_text(other, os).as_deref() == Some(key.as_str());
    let change = changes.entry(id).or_default();
    change.add.retain(|added| !same(added));
    if is_default(id, &key, os) && !change.remove.iter().any(same) {
        change.remove.push(chord.to_string());
    }
    drop_empty(changes, id);
}

/// Give `id` its defaults back, taking them from the commands in `take_from`.
pub fn reset(
    changes: &mut Changes,
    id: CommandId,
    take_from: &[CommandId],
    os: OperatingSystem,
) {
    for binding in BINDINGS.iter().filter(|binding| binding.id == id) {
        for other in take_from {
            remove(changes, *other, binding.chord, os);
        }
    }
    changes.remove(&id);
}

fn drop_empty(changes: &mut Changes, id: CommandId) {
    if changes.get(&id) == Some(&Change::default()) {
        changes.remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::OperatingSystem::{Linux, Mac};

    fn change(add: &[&str], remove: &[&str]) -> Change {
        Change {
            add: add.iter().map(|chord| chord.to_string()).collect(),
            remove: remove.iter().map(|chord| chord.to_string()).collect(),
        }
    }

    /// The literal keys that matter here, spelled as `main.rs` spells them.
    fn reserved(os: OperatingSystem) -> Reserved {
        Reserved::from_rows(
            [
                ("secondary-c", Some("Composer")),
                ("secondary-z", Some("Composer")),
                ("secondary-x", Some("Composer")),
                ("secondary-enter", Some("Composer")),
                ("tab", None),
                ("escape", Some("Terminal")),
            ]
            .map(|(chord, context)| (chord, context.map(str::to_string))),
            os,
        )
    }

    fn merged(changes: &Changes, os: OperatingSystem) -> (Vec<Row>, Vec<Problem>) {
        merge(changes, &reserved(os), os)
    }

    fn chords(rows: &[Row], id: CommandId) -> Vec<&str> {
        rows.iter()
            .filter(|row| row.id == id)
            .map(|row| row.chord.as_str())
            .collect()
    }

    #[test]
    fn no_changes_give_exactly_the_default_rows() {
        let (rows, problems) = merged(&Changes::new(), Mac);
        assert_eq!(problems, []);
        assert_eq!(rows.len(), BINDINGS.len());
        for (row, default) in rows.iter().zip(BINDINGS) {
            assert_eq!(
                (row.id, row.chord.as_str(), row.context, row.added),
                (default.id, default.chord, default.context, false)
            );
        }
    }

    #[test]
    fn an_added_key_keeps_the_defaults_and_a_removed_one_goes() {
        let mut changes = Changes::new();
        add(&mut changes, CommandId::ToggleTerminal, "secondary-shift-j", &[], Mac);
        let (rows, _) = merged(&changes, Mac);
        assert_eq!(
            chords(&rows, CommandId::ToggleTerminal),
            ["secondary-j", "secondary-shift-j"]
        );

        remove(&mut changes, CommandId::ToggleTerminal, "secondary-j", Mac);
        let (rows, problems) = merged(&changes, Mac);
        assert_eq!(chords(&rows, CommandId::ToggleTerminal), ["secondary-shift-j"]);
        assert_eq!(problems, []);

        // Putting both back leaves nothing to save.
        remove(&mut changes, CommandId::ToggleTerminal, "secondary-shift-j", Mac);
        add(&mut changes, CommandId::ToggleTerminal, "secondary-j", &[], Mac);
        assert_eq!(changes, Changes::new());
    }

    #[test]
    fn replacing_takes_the_key_from_a_default_and_from_an_added_key() {
        let os = Mac;
        let mut changes = Changes::new();
        let (rows, _) = merged(&changes, os);
        assert_eq!(
            check(CommandId::OpenWorktrees, "secondary-j", &rows, &reserved(os), os),
            Check::UsedBy(vec![CommandId::ToggleTerminal])
        );
        add(&mut changes, CommandId::OpenWorktrees, "secondary-j", &[CommandId::ToggleTerminal], os);
        let (rows, problems) = merged(&changes, os);
        assert_eq!(chords(&rows, CommandId::OpenWorktrees), ["secondary-j"]);
        assert_eq!(chords(&rows, CommandId::ToggleTerminal), [""; 0]);
        assert_eq!(problems, []);

        add(&mut changes, CommandId::RenameSession, "secondary-j", &[CommandId::OpenWorktrees], os);
        let (rows, _) = merged(&changes, os);
        assert_eq!(chords(&rows, CommandId::RenameSession), ["secondary-j"]);
        assert_eq!(chords(&rows, CommandId::OpenWorktrees), [""; 0]);
    }

    /// The file can be written by hand, with nothing removed from the command
    /// that has the key by default, wherever the two sit in the registry.
    #[test]
    fn an_added_key_beats_a_default_that_comes_before_or_after_it() {
        let place = |id| BINDINGS.iter().position(|row| row.id == id);
        let terminal = CommandId::ToggleTerminal;
        assert!(place(CommandId::NewSession) < place(terminal));
        for (id, key, loser) in [
            (CommandId::NewSession, "secondary-j", terminal),
            (terminal, "secondary-n", CommandId::NewSession),
        ] {
            let changes = Changes::from([(id, change(&[key], &[]))]);
            let (rows, problems) = merged(&changes, Mac);
            assert!(chords(&rows, id).contains(&key));
            assert!(!chords(&rows, loser).contains(&key), "{loser:?} kept {key}");
            assert_eq!(problems, []);
        }
    }

    #[test]
    fn resetting_asks_when_another_command_now_has_the_default() {
        let os = Mac;
        let mut changes = Changes::new();
        add(&mut changes, CommandId::OpenWorktrees, "secondary-j", &[CommandId::ToggleTerminal], os);
        let (rows, _) = merged(&changes, os);
        assert_eq!(
            reset_conflicts(CommandId::ToggleTerminal, &rows, os),
            [CommandId::OpenWorktrees]
        );
        // Escape is a default of both; that is no conflict.
        assert_eq!(reset_conflicts(CommandId::AbortRun, &rows, os), []);

        reset(&mut changes, CommandId::ToggleTerminal, &[CommandId::OpenWorktrees], os);
        assert_eq!(changes, Changes::new());
    }

    #[test]
    fn an_added_key_is_bound_in_every_context_of_its_command() {
        let changes = Changes::from([(CommandId::ReviewTreeNext, change(&["j"], &[]))]);
        let (rows, _) = merged(&changes, Mac);
        let contexts: Vec<_> = rows
            .iter()
            .filter(|row| row.id == CommandId::ReviewTreeNext && row.added)
            .map(|row| row.context)
            .collect();
        assert_eq!(contexts, [Some("ReviewDiffTree"), Some("ReviewThread")]);
    }

    #[test]
    fn terminal_and_review_can_share_a_key_but_global_cannot() {
        let os = Mac;
        let changes =
            Changes::from([(CommandId::NewTerminalTab, change(&["secondary-shift-y"], &[]))]);
        let (rows, _) = merged(&changes, os);
        let ask = |id| check(id, "secondary-shift-y", &rows, &reserved(os), os);
        assert_eq!(ask(CommandId::ReviewFileNext), Check::Ok);
        assert_eq!(
            ask(CommandId::OpenWorktrees),
            Check::UsedBy(vec![CommandId::NewTerminalTab])
        );
        assert_eq!(ask(CommandId::NewTerminalTab), Check::Same);
    }

    #[test]
    fn the_same_key_spelled_two_ways_conflicts() {
        let (rows, _) = merged(&Changes::new(), Linux);
        let ask = |os| check(CommandId::OpenWorktrees, "ctrl-j", &rows, &reserved(os), os);
        assert_eq!(ask(Linux), Check::UsedBy(vec![CommandId::ToggleTerminal]));
        assert_eq!(ask(Mac), Check::Ok);
    }

    #[test]
    fn fixed_and_text_editing_keys_are_reserved() {
        let (rows, _) = merged(&Changes::new(), Mac);
        for chord in [
            "escape",
            "tab",
            "shift-tab",
            "secondary-1",
            "secondary-9",
            "secondary-q",
            "secondary-c",
            "secondary-z",
            "secondary-enter",
        ] {
            assert_eq!(
                check(CommandId::OpenWorktrees, chord, &rows, &reserved(Mac), Mac),
                Check::Reserved,
                "{chord}"
            );
        }
        // The terminal copies and pastes by itself, and ⌃C belongs to the shell.
        for chord in ["secondary-c", "secondary-v", "ctrl-c", "ctrl-shift-y"] {
            assert_eq!(
                check(CommandId::NewTerminalTab, chord, &rows, &reserved(Mac), Mac),
                Check::Reserved,
                "{chord}"
            );
        }
        assert_eq!(
            check(CommandId::NewTerminalTab, "ctrl-shift-c", &rows, &reserved(Linux), Linux),
            Check::Reserved
        );
        for (id, chord) in [
            (CommandId::Quit, "secondary-q"),
            (CommandId::OpenSessionSlot, "secondary-4"),
            (CommandId::ReviewClose, "escape"),
            (CommandId::AbortRun, "escape"),
        ] {
            assert!(is_fixed(id, chord), "{id:?} {chord}");
        }
        assert!(!is_fixed(CommandId::AbortRun, "secondary-."));
    }

    #[test]
    fn a_plain_letter_needs_a_modifier_except_in_review() {
        let (rows, _) = merged(&Changes::new(), Mac);
        let ask = |id, chord| check(id, chord, &rows, &reserved(Mac), Mac);
        for chord in ["x", "alt-p", "shift-x", "alt-space", "home", "shift-f5x"] {
            assert_ne!(ask(CommandId::OpenWorktrees, chord), Check::Ok, "{chord}");
        }
        assert_eq!(ask(CommandId::OpenWorktrees, "alt-p"), Check::NeedsModifier);
        for chord in ["f5", "shift-f5", "alt-home", "ctrl-x", "secondary--"] {
            assert_eq!(ask(CommandId::OpenWorktrees, chord), Check::Ok, "{chord}");
        }
        assert_eq!(ask(CommandId::ReviewFileNext, "x"), Check::Ok);
    }

    #[test]
    fn two_added_keys_that_clash_keep_the_first_and_report_the_second() {
        let changes = Changes::from([
            (CommandId::OpenWorktrees, change(&["f5"], &[])),
            (CommandId::RenameSession, change(&["f5"], &[])),
        ]);
        let (rows, problems) = merged(&changes, Mac);
        // RenameSession comes first in the registry.
        assert_eq!(chords(&rows, CommandId::RenameSession), ["f5"]);
        assert_eq!(chords(&rows, CommandId::OpenWorktrees), [""; 0]);
        assert_eq!(
            problems,
            [Problem {
                entry: "OpenWorktrees".into(),
                kind: ProblemKind::Taken { chord: "f5".into(), by: CommandId::RenameSession },
            }]
        );
    }

    #[test]
    fn a_new_default_gives_way_to_the_persons_key() {
        // As if ⌘J had become the terminal's key after the person gave it away.
        let changes = Changes::from([(CommandId::OpenWorktrees, change(&["secondary-j"], &[]))]);
        let (rows, problems) = merged(&changes, Mac);
        assert_eq!(chords(&rows, CommandId::OpenWorktrees), ["secondary-j"]);
        assert_eq!(chords(&rows, CommandId::ToggleTerminal), [""; 0]);
        assert_eq!(problems, []);
    }

    #[test]
    fn bad_keys_in_the_file_are_named_and_skipped() {
        let changes = Changes::from([
            (CommandId::OpenWorktrees, change(&["secondary-k s", "ctrl-", "wat-j", "x", "f6"], &[])),
            (CommandId::Quit, change(&["f7"], &["secondary-q"])),
            (CommandId::AbortRun, change(&[], &["escape"])),
        ]);
        let (rows, problems) = merged(&changes, Mac);
        assert_eq!(chords(&rows, CommandId::OpenWorktrees), ["f6"]);
        assert_eq!(chords(&rows, CommandId::Quit), ["secondary-q"]);
        assert_eq!(chords(&rows, CommandId::AbortRun), ["escape", "secondary-."]);
        let kinds: Vec<_> = problems.iter().map(|problem| &problem.kind).collect();
        assert!(kinds.contains(&&ProblemKind::BadKey("secondary-k s".into())));
        assert!(kinds.contains(&&ProblemKind::BadKey("wat-j".into())));
        assert!(kinds.contains(&&ProblemKind::NeedsModifier("x".into())));
        assert!(kinds.contains(&&ProblemKind::Fixed("f7".into())));
        assert!(kinds.contains(&&ProblemKind::Fixed("escape".into())));
    }

    #[test]
    fn a_pressed_key_is_written_with_the_main_modifier() {
        let press = |source: &str, os| {
            chord_of(&gpui::Keystroke::parse_with_os(source, os).expect("a key"), os)
        };
        assert_eq!(press("cmd-shift-j", Mac).as_deref(), Some("secondary-shift-j"));
        assert_eq!(press("ctrl-j", Mac).as_deref(), Some("ctrl-j"));
        assert_eq!(press("ctrl-j", Linux).as_deref(), Some("secondary-j"));
        assert_eq!(press("super-j", Linux).as_deref(), Some("cmd-j"));
        assert_eq!(press("cmd--", Mac).as_deref(), Some("secondary--"));
        assert_eq!(press("shift", Mac), None);
    }

    #[gpui::test]
    fn the_apps_own_typing_keys_are_reserved(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let os = cx.platform_info().os;
            let reserved = Reserved::new(cx);
            let (rows, _) = merge(&Changes::new(), &reserved, os);
            for chord in ["secondary-v", "secondary-a", "secondary-enter", "secondary-w", "alt-up"] {
                assert_eq!(
                    check(CommandId::OpenWorktrees, chord, &rows, &reserved, os),
                    Check::Reserved,
                    "{chord}"
                );
            }
        });
    }
}
