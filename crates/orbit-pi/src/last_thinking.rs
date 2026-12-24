//! The thinking level last used on each model.
//!
//! pi keeps no such record: whenever the model changes it starts the new one at
//! the level in its settings. Orbit notes the level a person picks or sends a
//! message at, and puts it back when they return to that model.
//!
//! `~/.orbit-pi/last-thinking.json`, provider → model id → level. A copy is kept
//! in memory, so neither a pick nor a send waits for the disk; it is read again
//! when a picker opens, so another Orbit window's choices count too.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use crate::small_store;

type Levels = BTreeMap<String, BTreeMap<String, String>>;

/// The file as last read, and the levels noted here that it may not hold yet.
struct Known {
    saved: Levels,
    noted: Levels,
}

static KNOWN: Mutex<Known> = Mutex::new(Known {
    saved: Levels::new(),
    noted: Levels::new(),
});

fn known() -> MutexGuard<'static, Known> {
    KNOWN.lock().unwrap_or_else(|error| error.into_inner())
}

fn store_path() -> PathBuf {
    crate::platform::home_dir()
        .join(".orbit-pi")
        .join("last-thinking.json")
}

/// Read the file again, off the UI thread.
pub(crate) fn refresh() {
    small_store::run(|| {
        let saved = small_store::read(&store_path());
        known().saved = saved;
    });
}

pub(crate) fn last(provider: &str, model_id: &str) -> Option<String> {
    let known = known();
    let of = |levels: &Levels| levels.get(provider)?.get(model_id).cloned();
    of(&known.noted).or_else(|| of(&known.saved))
}

/// A write that fails is dropped: after a restart the model then starts at pi's
/// level again, which the thinking chip shows.
pub(crate) fn note(provider: &str, model_id: &str, level: &str) {
    if provider.is_empty() || model_id.is_empty() || level.is_empty() {
        return;
    }
    let [provider, model_id, level] = [provider, model_id, level].map(str::to_string);
    set(&mut known().noted, &provider, &model_id, &level);
    small_store::run(move || {
        let Ok(saved) = save_at(&store_path(), &provider, &model_id, &level) else {
            return;
        };
        let mut known = known();
        known.saved = saved;
        // Unless it was changed again since, the file has it now.
        if let Some(models) = known.noted.get_mut(&provider) {
            if models.get(&model_id) == Some(&level) {
                models.remove(&model_id);
            }
        }
    });
}

/// Whether that changed anything.
fn set(levels: &mut Levels, provider: &str, model_id: &str, level: &str) -> bool {
    levels
        .entry(provider.to_string())
        .or_default()
        .insert(model_id.to_string(), level.to_string())
        .as_deref()
        != Some(level)
}

fn save_at(path: &Path, provider: &str, model_id: &str, level: &str) -> Result<Levels, String> {
    small_store::update(path, |levels| set(levels, provider, model_id, level))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_model_keeps_its_own_level() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("last-thinking.json");
        let level = |provider: &str, model: &str| {
            small_store::read::<Levels>(&path).get(provider)?.get(model).cloned()
        };
        assert_eq!(level("openai", "a"), None);

        save_at(&path, "openai", "a", "low").expect("saves");
        save_at(&path, "openai~work", "a", "high").expect("saves");
        let saved = save_at(&path, "openai", "a", "medium").expect("saves");
        assert_eq!(saved, small_store::read(&path), "what the file now holds");
        assert_eq!(level("openai", "a").as_deref(), Some("medium"));
        assert_eq!(level("openai~work", "a").as_deref(), Some("high"));
        assert_eq!(level("openai", "b"), None);

        std::fs::write(&path, "{").expect("damages the store");
        assert_eq!(level("openai", "a"), None);
    }

    #[test]
    fn a_noted_level_is_known_at_once_and_one_noted_elsewhere_after_a_refresh() {
        const PROVIDER: &str = "last-thinking-test";
        // Before pi has named the model there is nothing to note.
        note("", "", "high");
        assert_eq!(last("", ""), None);
        note(PROVIDER, "a", "low");
        assert_eq!(last(PROVIDER, "a").as_deref(), Some("low"));
        // Another window.
        save_at(&store_path(), PROVIDER, "a", "high").expect("saves");
        refresh();
        assert_eq!(last(PROVIDER, "a").as_deref(), Some("high"));
    }
}
