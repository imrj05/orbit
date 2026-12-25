//! The sandbox switch: whether the agent's commands run confined.
//!
//! The bundled guard extension does the confining
//! (`contrib/orbit-guard-extension/sandbox-tool.js`); this module owns the
//! setting it reads fresh on every call, `~/.orbit-pi/sandbox.json`. macOS only
//! for now, and off until someone turns it on. Design:
//! `docs/superpowers/specs/2026-12-25-sandboxing-design.md`.

use std::path::{Path, PathBuf};

/// The `setStatus` key under which the guard says that a session's sandbox does
/// not work (`STATUS` in its `sandbox-tool.js`).
pub(crate) const STATUS_KEY: &str = "orbit-sandbox";

/// Whether this machine can confine commands at all.
pub(crate) fn supported() -> bool {
    cfg!(target_os = "macos") && Path::new("/usr/bin/sandbox-exec").exists()
}

/// Whether the sandbox is on.
pub(crate) fn enabled() -> bool {
    enabled_at(&store_path())
}

/// A file that cannot be understood reads as on, as `readSandboxEnabled` in the
/// extension has it: a damaged setting must not take a protection away, nor
/// this page claim it did.
fn enabled_at(path: &Path) -> bool {
    match std::fs::read(path) {
        Ok(raw) => serde_json::from_slice::<serde_json::Value>(&raw)
            .ok()
            .and_then(|value| value.get("enabled")?.as_bool())
            .unwrap_or(true),
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Save the switch. Live sessions follow it from their next message.
pub(crate) fn set_enabled(enabled: bool) -> Result<(), String> {
    set_enabled_at(&store_path(), enabled)
}

fn set_enabled_at(path: &Path, enabled: bool) -> Result<(), String> {
    let body = serde_json::json!({ "enabled": enabled }).to_string();
    crate::subagent_file::write_atomic(path, body.as_bytes())
}

/// What "Always allow" let sandboxed commands reach. The guard
/// (`approvals.js`) adds to it and reads it at each connection; Orbit lists and
/// removes.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Saved {
    pub sites: Vec<String>,
    pub folders: Vec<String>,
    /// The file cannot be understood, so nothing in it is allowed.
    pub damaged: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SavedKind {
    Site,
    Folder,
}

pub(crate) fn saved() -> Saved {
    saved_at(&saved_path())
}

fn saved_at(path: &Path) -> Saved {
    let damaged = Saved {
        damaged: true,
        ..Saved::default()
    };
    let raw = match std::fs::read(path) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Saved::default(),
        Err(_) => return damaged,
    };
    let Ok(serde_json::Value::Object(file)) = serde_json::from_slice(&raw) else {
        return damaged;
    };
    let list = |key: &str| match file.get(key) {
        None => Some(Vec::new()),
        Some(value) => serde_json::from_value::<Vec<String>>(value.clone()).ok(),
    };
    match (list("sites"), list("folders")) {
        (Some(sites), Some(folders)) => Saved {
            sites,
            folders,
            damaged: false,
        },
        _ => damaged,
    }
}

/// Take one back. Running commands notice at their next connection.
pub(crate) fn forget(kind: SavedKind, value: &str) -> Result<(), String> {
    forget_at(&saved_path(), kind, value)
}

fn forget_at(path: &Path, kind: SavedKind, value: &str) -> Result<(), String> {
    // Read again: a chat may have added one since the page was drawn.
    let mut saved = saved_at(path);
    if saved.damaged {
        return Err(tr!("sandbox.saved_damaged"));
    }
    match kind {
        SavedKind::Site => &mut saved.sites,
        SavedKind::Folder => &mut saved.folders,
    }
    .retain(|entry| entry != value);
    let body = serde_json::json!({ "sites": saved.sites, "folders": saved.folders }).to_string();
    crate::mcp::config::write_atomic_secure(path, &body).map_err(|error| error.to_string())
}

/// Take all of them back, a damaged file included. Returns how many there were.
pub(crate) fn forget_all() -> Result<usize, String> {
    forget_all_at(&saved_path())
}

fn forget_all_at(path: &Path) -> Result<usize, String> {
    let saved = saved_at(path);
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
        _ => Ok(saved.sites.len() + saved.folders.len()),
    }
}

fn saved_path() -> PathBuf {
    crate::platform::home_dir()
        .join(".orbit-pi")
        .join("sandbox-allow.json")
}

fn store_path() -> PathBuf {
    crate::platform::home_dir()
        .join(".orbit-pi")
        .join("sandbox.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_always_allowed_can_be_listed_and_taken_back() {
        let dir = std::env::temp_dir().join(format!("orbit-sandbox-saved-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sandbox-allow.json");
        assert_eq!(saved_at(&path), Saved::default());
        assert_eq!(forget_all_at(&path), Ok(0));
        std::fs::write(&path, r#"{"sites":["a.com","b.com"],"folders":["/x"]}"#).unwrap();
        forget_at(&path, SavedKind::Site, "a.com").unwrap();
        forget_at(&path, SavedKind::Folder, "b.com").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "stays readable only by its owner");
        }
        let left = saved_at(&path);
        assert_eq!((left.sites, left.folders), (vec!["b.com".into()], vec!["/x".into()]));
        assert_eq!(forget_all_at(&path), Ok(2));
        assert!(!path.exists());
        for text in ["{broken", "[]", r#"{"sites":"a.com"}"#, r#"{"sites":["a.com",7]}"#] {
            std::fs::write(&path, text).unwrap();
            let read = saved_at(&path);
            assert!(read.damaged && read.sites.is_empty(), "{text}");
            assert!(forget_at(&path, SavedKind::Site, "a.com").is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "kept for its owner");
        }
        assert_eq!(forget_all_at(&path), Ok(0));
        assert!(!path.exists(), "clearing is the way out of a damaged one");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_switch_is_kept_and_a_damaged_file_reads_as_on() {
        let dir = std::env::temp_dir().join(format!("orbit-sandbox-rs-{}", std::process::id()));
        let path = dir.join("sandbox.json");
        assert!(!enabled_at(&path), "off until turned on");
        set_enabled_at(&path, true).unwrap();
        assert!(enabled_at(&path));
        set_enabled_at(&path, false).unwrap();
        assert!(!enabled_at(&path));
        for damaged in ["{broken", "{}", r#"{"enabled":"no"}"#] {
            std::fs::write(&path, damaged).unwrap();
            assert!(enabled_at(&path), "{damaged}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
