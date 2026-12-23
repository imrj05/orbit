//! Fast mode: OpenAI's quicker, dearer service tier, per session.
//!
//! The bundled extension (`contrib/orbit-fast-mode-extension/`) puts the tier
//! on the request; pi has no setting for it. The two share the model list, which
//! is embedded here from the extension's own `models.json`, and the store,
//! `~/.orbit-pi/fast-mode.json`, which the extension reads on every request:
//!
//! ```json
//! { "0192…-uuid": true }
//! ```
//!
//! Only sessions that turned it on are listed. It costs more, so everything
//! else, including a store that cannot be read, is the standard speed.
//!
//! Entries are not swept with the session list, as workflow modes are: a task
//! not sent yet is on no list but its own window's, so a second Orbit would drop
//! it and leave that window's switch showing on.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::provider_accounts::split_alias;

pub(crate) const MODELS_JSON: &str =
    include_str!("../../../contrib/orbit-fast-mode-extension/models.json");

/// Provider → model id → how many times the standard usage it takes.
static MODELS: LazyLock<HashMap<String, HashMap<String, f32>>> =
    LazyLock::new(|| serde_json::from_str(MODELS_JSON).unwrap_or_default());

/// What fast mode costs on one model.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FastRate {
    times: f32,
    /// Signed in with ChatGPT, where it draws on the plan's usage. An API key
    /// pays by the token instead.
    plan: bool,
}

impl FastRate {
    /// `None` for a model with no fast rate.
    pub(crate) fn of(provider: &str, model_id: &str) -> Option<Self> {
        let provider = split_alias(provider).map_or(provider, |(base, _)| base);
        let times = *MODELS.get(provider)?.get(model_id)?;
        Some(Self {
            times,
            plan: provider == "openai-codex",
        })
    }

    /// `2×`, `2.5×`.
    fn times(self) -> String {
        format!("{}×", self.times)
    }

    /// The switch's label, which names the cost before it is turned on.
    pub(crate) fn label(self) -> String {
        tr!("fast_mode.label", rate = self.times())
    }

    pub(crate) fn tip(self) -> String {
        if self.plan {
            tr!("fast_mode.tip_plan", rate = self.times())
        } else {
            tr!("fast_mode.tip_api", rate = self.times())
        }
    }
}

type Sessions = BTreeMap<String, bool>;

fn store_path() -> PathBuf {
    crate::platform::home_dir()
        .join(".orbit-pi")
        .join("fast-mode.json")
}

fn read(path: &Path) -> Sessions {
    std::fs::read(path)
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}

fn write(path: &Path, sessions: &Sessions) -> Result<(), String> {
    serde_json::to_vec(sessions)
        .map_err(|error| error.to_string())
        .and_then(|body| crate::subagent_file::write_atomic(path, &body))
        .map_err(|error| {
            tr!(
                "errors.could_not_write",
                path = path.display().to_string(),
                error = error
            )
        })
}

pub(crate) fn load_for(session_id: &str) -> bool {
    read(&store_path()).get(session_id) == Some(&true)
}

/// Turn it on or off for a session. The error is the caller's to show: a write
/// that failed leaves the session at the speed it had.
pub(crate) fn persist_for(session_id: &str, on: bool) -> Result<(), String> {
    persist_at(&store_path(), session_id, on)
}

fn persist_at(path: &Path, session_id: &str, on: bool) -> Result<(), String> {
    let mut sessions = read(path);
    let changed = if on {
        sessions.insert(session_id.to_string(), true) != Some(true)
    } else {
        sessions.remove(session_id).is_some()
    };
    if changed {
        write(path, &sessions)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rate_depends_on_how_the_user_pays() {
        let plan = FastRate::of("openai-codex", "gpt-6.1-sol").expect("plan rate");
        let api = FastRate::of("openai", "gpt-6.1-sol").expect("API rate");
        assert_eq!((plan.times(), plan.plan), ("2.5×".to_string(), true));
        assert_eq!((api.times(), api.plan), ("2×".to_string(), false));
        assert_ne!(plan.tip(), api.tip());
        assert!(plan.label().contains("2.5×"));
        assert!(plan.tip().contains("2.5×"));
    }

    #[test]
    fn an_extra_account_has_its_providers_rate() {
        assert_eq!(
            FastRate::of("openai-codex~work", "gpt-6.2-sol"),
            FastRate::of("openai-codex", "gpt-6.2-sol"),
        );
    }

    #[test]
    fn other_models_have_none() {
        assert_eq!(FastRate::of("openai-codex", "gpt-5.6-sol"), None);
        assert_eq!(FastRate::of("openrouter", "gpt-6.2-sol"), None);
        assert_eq!(FastRate::of("claude-code", "claude-opus-5-6"), None);
        assert_eq!(FastRate::of("", ""), None);
    }

    #[test]
    fn every_listed_rate_costs_more_than_standard() {
        assert_eq!(MODELS.len(), 2);
        for times in MODELS.values().flat_map(HashMap::values) {
            assert!(*times > 1.);
        }
    }

    #[test]
    fn the_store_lists_only_the_sessions_that_turned_it_on() {
        let dir = std::env::temp_dir().join(format!("orbit-fast-mode-{}", std::process::id()));
        let path = dir.join("fast-mode.json");
        assert_eq!(persist_at(&path, "one", false), Ok(()));
        assert!(!path.exists(), "off is the default, so nothing is written");

        persist_at(&path, "one", true).expect("writes");
        persist_at(&path, "two", true).expect("writes");
        assert_eq!(
            std::fs::read_to_string(&path).expect("store"),
            r#"{"one":true,"two":true}"#
        );
        persist_at(&path, "one", false).expect("writes");
        assert_eq!(read(&path).into_keys().collect::<Vec<_>>(), ["two"]);

        std::fs::write(&path, "{").expect("damages the store");
        assert!(read(&path).is_empty());
        std::fs::remove_dir_all(&dir).expect("cleans up");

        // A folder where the file should be: the failure is reported.
        std::fs::create_dir_all(&path).expect("blocks the store");
        assert!(persist_at(&path, "one", true).is_err());
        std::fs::remove_dir_all(&dir).expect("cleans up");
    }
}
