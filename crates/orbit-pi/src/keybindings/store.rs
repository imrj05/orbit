//! `~/.orbit-pi/keybindings.json`: the changes, by command name.
//!
//! People edit this file by hand, so an entry Orbit cannot use costs only
//! itself, and a file that is not JSON is never written over.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::{Change, Changes, Problem, ProblemKind};
use crate::commands::{command_named, CommandId};

/// The file as written: values stay raw, so one bad entry cannot take the
/// others with it and an unknown one is written back untouched.
type Entries = BTreeMap<String, Value>;

#[derive(Debug, PartialEq)]
pub enum Loaded {
    Ok {
        changes: Changes,
        problems: Vec<Problem>,
    },
    /// Not JSON, or not readable: the reason.
    Unreadable(String),
}

pub fn path() -> PathBuf {
    let home = crate::platform::home_dir();
    // Tests share a home, but each has its own keys.
    #[cfg(test)]
    let home = home.join(format!("{:?}", std::thread::current().id()));
    home.join(".orbit-pi").join("keybindings.json")
}

pub fn load(path: &Path) -> Loaded {
    let raw = match std::fs::read(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == ErrorKind::NotFound => b"{}".to_vec(),
        Err(error) => return Loaded::Unreadable(error.to_string()),
    };
    let entries: Entries = match serde_json::from_slice(&raw) {
        Ok(entries) => entries,
        Err(error) => return Loaded::Unreadable(error.to_string()),
    };
    let mut changes = Changes::new();
    let mut problems = Vec::new();
    for (entry, value) in entries {
        let kind = match (
            command_named(&entry),
            serde_json::from_value::<Change>(value),
        ) {
            (Some(id), Ok(change)) => {
                changes.insert(id, change);
                continue;
            }
            (Some(_), Err(_)) => ProblemKind::BadShape,
            (None, _) => ProblemKind::UnknownCommand,
        };
        problems.push(Problem { entry, kind });
    }
    Loaded::Ok { changes, problems }
}

/// Write these commands' changes, `None` for a command back on its defaults.
pub fn save(path: &Path, id_changes: Vec<(CommandId, Option<Change>)>) -> Result<(), String> {
    crate::small_store::update_strict::<Entries>(path, |entries| {
        let mut changed = false;
        for (id, change) in id_changes {
            let name = format!("{id:?}");
            changed |= match change.and_then(|change| serde_json::to_value(change).ok()) {
                Some(value) => entries.insert(name, value.clone()) != Some(value),
                None => entries.remove(&name).is_some(),
            };
        }
        changed
    })
    .map(|_| ())
}

/// Start again with no changes, keeping the old file beside the new one.
pub fn reset_all(path: &Path) -> Result<(), String> {
    match std::fs::rename(path, path.with_extension("json.bak")) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error.to_string()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(dir: &tempfile::TempDir, contents: &str) -> PathBuf {
        let path = dir.path().join("keybindings.json");
        std::fs::write(&path, contents).expect("writes");
        path
    }

    fn change(add: &[&str], remove: &[&str]) -> Change {
        Change {
            add: add.iter().map(|chord| chord.to_string()).collect(),
            remove: remove.iter().map(|chord| chord.to_string()).collect(),
        }
    }

    #[test]
    fn a_missing_file_is_no_changes() {
        let dir = tempfile::tempdir().expect("dir");
        assert_eq!(
            load(&dir.path().join("keybindings.json")),
            Loaded::Ok { changes: Changes::new(), problems: vec![] }
        );
    }

    #[test]
    fn changes_survive_a_round_trip() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("keybindings.json");
        let terminal = change(&["secondary-shift-j"], &["secondary-j"]);
        save(
            &path,
            vec![
                (CommandId::ToggleTerminal, Some(terminal.clone())),
                (CommandId::OpenWorktrees, Some(change(&["f5"], &[]))),
            ],
        )
        .expect("saves");
        save(&path, vec![(CommandId::OpenWorktrees, None)]).expect("saves");
        assert_eq!(
            load(&path),
            Loaded::Ok {
                changes: Changes::from([(CommandId::ToggleTerminal, terminal)]),
                problems: vec![],
            }
        );
    }

    #[test]
    fn one_bad_entry_is_reported_and_the_rest_load() {
        let dir = tempfile::tempdir().expect("dir");
        let path = file(
            &dir,
            r#"{
                "OpenWorktrees": { "add": ["f5"] },
                "OpenTheSesame": { "add": ["f6"] },
                "ToggleTerminal": { "add": 5 },
                "NewSession": { "added": ["f7"] }
            }"#,
        );
        let Loaded::Ok { changes, problems } = load(&path) else {
            panic!("the file is JSON");
        };
        assert_eq!(
            changes,
            Changes::from([(CommandId::OpenWorktrees, change(&["f5"], &[]))])
        );
        let mut named: Vec<_> = problems
            .into_iter()
            .map(|problem| (problem.entry, problem.kind))
            .collect();
        named.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            named,
            [
                ("NewSession".to_string(), ProblemKind::BadShape),
                ("OpenTheSesame".to_string(), ProblemKind::UnknownCommand),
                ("ToggleTerminal".to_string(), ProblemKind::BadShape),
            ]
        );
    }

    #[test]
    fn saving_keeps_entries_orbit_does_not_understand() {
        let dir = tempfile::tempdir().expect("dir");
        let path = file(
            &dir,
            r#"{ "FromTheFuture": { "add": ["f6"], "when": "x" }, "NewSession": 5 }"#,
        );
        save(&path, vec![(CommandId::OpenWorktrees, Some(change(&["f5"], &[])))]).expect("saves");
        let saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).expect("reads")).expect("JSON");
        assert_eq!(
            saved,
            serde_json::json!({
                "FromTheFuture": { "add": ["f6"], "when": "x" },
                "NewSession": 5,
                "OpenWorktrees": { "add": ["f5"], "remove": [] },
            })
        );
    }

    #[test]
    fn a_file_that_is_not_json_is_never_overwritten() {
        let dir = tempfile::tempdir().expect("dir");
        let broken = r#"{ "OpenWorktrees": { "add": ["f5"], } }"#;
        let path = file(&dir, broken);
        assert!(matches!(load(&path), Loaded::Unreadable(_)));
        save(&path, vec![(CommandId::OpenWorktrees, None)]).expect_err("refuses");
        assert_eq!(std::fs::read_to_string(&path).expect("reads"), broken);
    }

    #[test]
    fn reset_all_keeps_the_old_file_as_a_backup() {
        let dir = tempfile::tempdir().expect("dir");
        let path = file(&dir, "first");
        reset_all(&path).expect("resets");
        std::fs::write(&path, "second").expect("writes");
        reset_all(&path).expect("resets");
        assert!(!path.exists());
        let backup = dir.path().join("keybindings.json.bak");
        assert_eq!(std::fs::read_to_string(backup).expect("reads"), "second");
        reset_all(&path).expect("a missing file is already reset");
    }
}
