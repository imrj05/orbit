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

fn store_path() -> PathBuf {
    crate::platform::home_dir()
        .join(".orbit-pi")
        .join("sandbox.json")
}

#[cfg(test)]
mod tests {
    use super::*;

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
