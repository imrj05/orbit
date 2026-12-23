//! The thinking level a new session starts on, per model — what the thinking
//! picker's **Default** label reports.
//!
//! pi resolves it from its own settings and does not expose the answer over
//! RPC, so this repeats pi's order (`agent-session.js`
//! `_getThinkingLevelForModelSwitch`, `sdk.js`): the model's entry in
//! `modelThinkingLevels`, then `defaultThinkingLevel`, then `medium`, moved to a
//! level the model supports the way pi-ai's `clampThinkingLevel` does. Orbit's
//! own session default (`session_defaults`) comes first, for its one model.
//!
//! The files are read once, when the picker opens.

use std::path::Path;

use serde_json::Value;

use crate::app::THINKING_LEVELS;

/// pi's `DEFAULT_THINKING_LEVEL`.
const PI_BUILT_IN: &str = "medium";

/// Everything that decides a model's default level.
#[derive(Clone, Debug, Default)]
pub(crate) struct ThinkingDefaults {
    /// Orbit's session default: `(provider, model id, level)`.
    orbit: Option<(String, String, String)>,
    /// `None` when this machine's settings are not the ones pi reads.
    pi: Option<PiSettings>,
}

/// The parts of pi's `settings.json` that pick a level.
#[derive(Clone, Debug, Default)]
struct PiSettings {
    default_level: Option<String>,
    /// Keyed `provider/model id`.
    per_model: Vec<(String, String)>,
}

impl PiSettings {
    /// Lay another settings file over this one, key by key as pi merges them. A
    /// missing or malformed file changes nothing.
    fn overlay(&mut self, path: &Path) {
        let Some(settings) = std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        else {
            return;
        };
        if let Some(level) = settings["defaultThinkingLevel"].as_str() {
            self.default_level = Some(level.to_string());
        }
        for (model, level) in settings["modelThinkingLevels"].as_object().into_iter().flatten() {
            if let Some(level) = level.as_str() {
                self.per_model.retain(|(existing, _)| existing != model);
                self.per_model.push((model.clone(), level.to_string()));
            }
        }
    }

    fn level(&self, provider: &str, model_id: &str) -> &str {
        let key = format!("{provider}/{model_id}");
        self.per_model
            .iter()
            .find(|(model, _)| *model == key)
            .map(|(_, level)| level)
            .or(self.default_level.as_ref())
            .map_or(PI_BUILT_IN, String::as_str)
    }
}

impl ThinkingDefaults {
    /// Orbit's own default alone: what is known when pi runs on another machine
    /// and reads that machine's settings.
    pub(crate) fn orbit_only(orbit: Option<(String, String, String)>) -> Self {
        Self { orbit, pi: None }
    }

    /// Orbit's default over pi's user settings and, for a trusted project, the
    /// project's: pi ignores an untrusted project's settings.
    pub(crate) fn read(
        orbit: Option<(String, String, String)>,
        agent_dir: &Path,
        trusted_project: Option<&Path>,
    ) -> Self {
        let mut pi = PiSettings::default();
        pi.overlay(&agent_dir.join("settings.json"));
        if let Some(project) = trusted_project {
            pi.overlay(&project.join(".pi/settings.json"));
        }
        Self { orbit, pi: Some(pi) }
    }

    /// The level a new session on this model starts at, out of the `levels` it
    /// supports. `None` when that is not known.
    pub(crate) fn level<'a>(
        &self,
        provider: &str,
        model_id: &str,
        levels: &'a [String],
    ) -> Option<&'a str> {
        let orbit = self
            .orbit
            .as_ref()
            .filter(|(p, id, _)| p == provider && id == model_id)
            .and_then(|(_, _, level)| levels.iter().find(|candidate| *candidate == level));
        if let Some(level) = orbit {
            return Some(level);
        }
        clamp(self.pi.as_ref()?.level(provider, model_id), levels)
    }
}

/// pi-ai's `clampThinkingLevel`: the level itself, else the next deeper one the
/// model supports, else the next shallower.
fn clamp<'a>(level: &str, levels: &'a [String]) -> Option<&'a str> {
    let supported = |level: &str| levels.iter().find(|candidate| *candidate == level);
    let Some(ix) = THINKING_LEVELS.iter().position(|known| *known == level) else {
        return levels.first().map(String::as_str);
    };
    THINKING_LEVELS[ix..]
        .iter()
        .chain(THINKING_LEVELS[..ix].iter().rev())
        .find_map(|level| supported(level))
        .or(levels.first())
        .map(String::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn levels(levels: &[&str]) -> Vec<String> {
        levels.iter().map(|level| level.to_string()).collect()
    }

    /// An agent folder and a project folder holding the given settings.
    fn folders(tag: &str, user: &str, project: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "orbit-thinking-defaults-{tag}-{}",
            std::process::id()
        ));
        let (agent, workspace) = (root.join("agent"), root.join("project"));
        std::fs::create_dir_all(&agent).unwrap();
        std::fs::create_dir_all(workspace.join(".pi")).unwrap();
        std::fs::write(agent.join("settings.json"), user).unwrap();
        std::fs::write(workspace.join(".pi/settings.json"), project).unwrap();
        (agent, workspace)
    }

    #[test]
    fn pi_settings_resolve_in_pis_order() {
        let (agent, project) = folders(
            "order",
            r#"{"defaultThinkingLevel":"high","modelThinkingLevels":{"a/one":"low","a/two":"low"}}"#,
            r#"{"modelThinkingLevels":{"a/two":"max"}}"#,
        );
        let all = levels(&THINKING_LEVELS);

        let trusted = ThinkingDefaults::read(None, &agent, Some(&project));
        assert_eq!(trusted.level("a", "one", &all), Some("low"));
        assert_eq!(trusted.level("a", "two", &all), Some("max"), "the project wins");
        assert_eq!(trusted.level("b", "one", &all), Some("high"), "another provider");

        let untrusted = ThinkingDefaults::read(None, &agent, None);
        assert_eq!(untrusted.level("a", "two", &all), Some("low"));
    }

    #[test]
    fn without_readable_settings_pi_starts_on_medium() {
        let (agent, project) = folders("malformed", "{ not json", "[]");
        let defaults = ThinkingDefaults::read(None, &agent, Some(&project));
        assert_eq!(
            defaults.level("a", "one", &levels(&THINKING_LEVELS)),
            Some("medium")
        );
    }

    #[test]
    fn orbits_default_wins_for_its_model_when_the_model_supports_it() {
        let (agent, _) = folders("orbit", r#"{"defaultThinkingLevel":"high"}"#, "{}");
        let orbit = Some(("a".to_string(), "one".to_string(), "low".to_string()));
        let defaults = ThinkingDefaults::read(orbit.clone(), &agent, None);
        let all = levels(&THINKING_LEVELS);
        assert_eq!(defaults.level("a", "one", &all), Some("low"));
        assert_eq!(defaults.level("a", "two", &all), Some("high"));
        assert_eq!(
            defaults.level("a", "one", &levels(&["high", "max"])),
            Some("high"),
            "an unsupported level is never pushed"
        );

        // On another machine only Orbit's own choice is known.
        let remote = ThinkingDefaults::orbit_only(orbit);
        assert_eq!(remote.level("a", "one", &all), Some("low"));
        assert_eq!(remote.level("a", "two", &all), None);
    }

    #[test]
    fn an_unsupported_level_moves_deeper_first_then_shallower() {
        assert_eq!(clamp("medium", &levels(&["low", "high", "max"])), Some("high"));
        assert_eq!(clamp("max", &levels(&["off", "low", "medium"])), Some("medium"));
        assert_eq!(clamp("nonsense", &levels(&["low", "high"])), Some("low"));
        assert_eq!(clamp("medium", &[]), None);
    }
}
