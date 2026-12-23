//! The thinking level a model's own maker recommends — what the thinking
//! picker's **Recommended** label reports.
//!
//! No provider sends this over its API and pi's catalog has no field for it, so
//! this is a hand-kept table of published advice, read in December 2026. A model
//! is listed only when its maker names a level to start on for general or agentic
//! work; a documented API *default* alone is not a recommendation. Everything
//! else gets no label. Sources:
//!
//! - Anthropic: <https://platform.claude.com/docs/en/build-with-claude/effort>
//! - OpenAI: <https://developers.openai.com/api/docs/guides/model-selection>
//! - Google: <https://ai.google.dev/gemini-api/docs/generate-content/thinking>
//! - DeepSeek: <https://api-docs.deepseek.com/updates/> (levels for V4)
//! - Z.ai: <https://docs.z.ai/guides/capabilities/thinking>

/// `(model, level)`, sorted by model. Models are spelled as [`canonical`]
/// returns them.
const RECOMMENDED: &[(&str, &str)] = &[
    ("claude-fable-5", "high"),
    ("claude-fable-5-1", "high"),
    ("claude-fable-5-2", "high"),
    ("claude-haiku-5-5", "medium"),
    ("claude-mythos-5", "high"),
    ("claude-mythos-5-1", "high"),
    ("claude-mythos-5-2", "high"),
    ("claude-opus-4-7", "xhigh"),
    ("claude-opus-4-8", "xhigh"),
    ("claude-opus-5", "high"),
    ("claude-opus-5-5", "medium"),
    ("claude-opus-5-6", "medium"),
    ("claude-sonnet-4-6", "medium"),
    ("claude-sonnet-5-6", "medium"),
    ("deepseek-v4-flash", "high"),
    ("deepseek-v4-pro", "high"),
    ("gemini-4-hydrogen", "high"),
    ("gemini-4-neon", "high"),
    ("gemini-helium", "high"),
    ("glm-5-2", "max"),
    ("glm-5-3", "max"),
    ("glm-5-3-flash", "max"),
    ("glm-5-4", "max"),
    ("gpt-6-2-sol", "medium"),
];

/// The level `model_id`'s maker recommends, whichever provider serves it.
pub(crate) fn recommended_level(model_id: &str) -> Option<&'static str> {
    let model = canonical(model_id);
    RECOMMENDED
        .binary_search_by_key(&model.as_str(), |(model, _)| model)
        .ok()
        .map(|ix| RECOMMENDED[ix].1)
}

/// One spelling for the ids providers give the same model: the vendor path
/// (`anthropic/`), a Bedrock prefix (`global.anthropic.`), a routing tag
/// (`:cloud`) and a speed or batch suffix go, and `5.6` reads as `5-6`. A dated
/// or otherwise different id stays different, so it is never labelled by guess.
fn canonical(model_id: &str) -> String {
    let id = model_id.rsplit('/').next().unwrap_or(model_id);
    let id = id.split(':').next().unwrap_or(id).to_ascii_lowercase();
    let id = ["anthropic.", "openai."]
        .iter()
        .find_map(|vendor| id.split_once(vendor).map(|(_, rest)| rest))
        .unwrap_or(&id);
    let id = ["-fast", "-batch", "-free"]
        .iter()
        .find_map(|suffix| id.strip_suffix(suffix))
        .unwrap_or(id);
    id.replace('.', "-")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_sorted_canonical_and_uses_real_levels() {
        assert!(RECOMMENDED.windows(2).all(|pair| pair[0].0 < pair[1].0));
        for (model, level) in RECOMMENDED {
            assert_eq!(canonical(model), *model);
            assert!(crate::app::THINKING_LEVELS.contains(level), "{model}: {level}");
        }
    }

    #[test]
    fn a_model_is_recognised_under_every_providers_id() {
        for id in [
            "claude-opus-5-5",
            "claude-opus-5.5",
            "anthropic/claude-opus-5.5",
            "anthropic/claude-opus-5.5-fast",
            "anthropic/claude-opus-5.5:batch",
            "global.anthropic.claude-opus-5-5",
        ] {
            assert_eq!(recommended_level(id), Some("medium"), "{id}");
        }
        assert_eq!(recommended_level("us.openai.gpt-6.2-sol"), Some("medium"));
        assert_eq!(recommended_level("zai-org/GLM-5.3"), Some("max"));
        assert_eq!(recommended_level("glm-5.3-flash:cloud"), Some("max"));
    }

    #[test]
    fn a_model_without_published_advice_gets_none() {
        for id in [
            "",
            "claude-sonnet-5-5",
            "deepseek-v4.1-flash",
            "deepseek-v4-pro-0813",
            "gpt-6.2-astra",
            "grok-4.7",
            "kimi-k3.1-pro",
        ] {
            assert_eq!(recommended_level(id), None, "{id}");
        }
    }
}
