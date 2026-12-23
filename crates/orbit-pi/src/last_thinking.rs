//! The thinking level last used on each model.
//!
//! pi keeps no such record: whenever the model changes it starts the new one at
//! the level in its settings. Orbit notes the level a person picks or sends a
//! message at, and puts it back when they return to that model.
//!
//! `~/.orbit-pi/last-thinking.json`, provider → model id → level. Read and
//! written only on a pick or a send, so it is not kept in memory, and another
//! Orbit window's choices count too.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

type Levels = BTreeMap<String, BTreeMap<String, String>>;

fn store_path() -> PathBuf {
    crate::platform::home_dir()
        .join(".orbit-pi")
        .join("last-thinking.json")
}

fn read(path: &Path) -> Levels {
    std::fs::read(path)
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}

pub(crate) fn last(provider: &str, model_id: &str) -> Option<String> {
    last_at(&store_path(), provider, model_id)
}

fn last_at(path: &Path, provider: &str, model_id: &str) -> Option<String> {
    read(path).get(provider)?.get(model_id).cloned()
}

/// A write that fails is dropped: the model then starts at pi's level again,
/// which the thinking chip shows.
pub(crate) fn note(provider: &str, model_id: &str, level: &str) {
    note_at(&store_path(), provider, model_id, level);
}

fn note_at(path: &Path, provider: &str, model_id: &str, level: &str) {
    if provider.is_empty() || model_id.is_empty() || level.is_empty() {
        return;
    }
    let mut levels = read(path);
    let known = levels
        .entry(provider.to_string())
        .or_default()
        .insert(model_id.to_string(), level.to_string());
    if known.as_deref() == Some(level) {
        return;
    }
    if let Ok(body) = serde_json::to_vec(&levels) {
        let _ = crate::subagent_file::write_atomic(path, &body);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_model_keeps_its_own_level() {
        let dir = std::env::temp_dir().join(format!("orbit-last-thinking-{}", std::process::id()));
        let path = dir.join("last-thinking.json");
        assert_eq!(last_at(&path, "openai", "a"), None);

        note_at(&path, "openai", "a", "low");
        note_at(&path, "openai~work", "a", "high");
        note_at(&path, "openai", "a", "medium");
        assert_eq!(last_at(&path, "openai", "a").as_deref(), Some("medium"));
        assert_eq!(last_at(&path, "openai~work", "a").as_deref(), Some("high"));
        assert_eq!(last_at(&path, "openai", "b"), None);

        // Before pi has named the model there is nothing to note.
        note_at(&path, "", "", "high");
        assert_eq!(read(&path).len(), 2);

        std::fs::write(&path, "{").expect("damages the store");
        assert_eq!(last_at(&path, "openai", "a"), None);
        std::fs::remove_dir_all(&dir).expect("cleans up");
    }
}
