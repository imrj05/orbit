//! The model pi recommends for each provider — what the model picker's
//! **Recommended** label reports.
//!
//! pi keeps this list in `defaultModelPerProvider`
//! (`packages/coding-agent/src/core/model-resolver.ts`) and starts on that model
//! when a provider has no saved choice. The RPC protocol does not expose it, so
//! this is a copy, taken from pi 1.11.0; refresh it when pi's list changes. A
//! provider pi has no recommendation for (a custom endpoint, a provider an
//! extension adds) gets no label, and an id missing from the live catalog simply
//! labels nothing.

/// `(provider, model id)`, sorted by provider.
const RECOMMENDED: &[(&str, &str)] = &[
    ("amazon-bedrock", "us.anthropic.claude-opus-5-5"),
    ("ant-ling", "Ling-3.1-flash"),
    ("anthropic", "claude-opus-5-5"),
    ("azure", "gpt-6.2-sol"),
    ("baseten", "zai-org/GLM-5.3"),
    ("cerebras", "gpt-oss-120b"),
    ("cloudflare-ai-gateway", "workers-ai/@cf/zai-org/glm-5.3"),
    ("cloudflare-workers-ai", "@cf/zai-org/glm-5.3"),
    ("deepseek", "deepseek-v4-pro"),
    ("fireworks", "accounts/fireworks/models/kimi-k3"),
    ("github-copilot", "gpt-6.1-sol"),
    ("google", "gemini-4-argon"),
    ("google-ai-ultra", "gemini-helium"),
    ("google-vertex", "gemini-4-argon"),
    ("groq", "openai/gpt-oss-120b"),
    ("huggingface", "moonshotai/Kimi-K2.7-Code"),
    ("kimi-coding", "kimi-for-coding"),
    ("meta", "muse-spark-1.3"),
    ("minimax", "MiniMax-M3"),
    ("minimax-cn", "MiniMax-M3"),
    ("mistral", "mistral-medium-latest"),
    ("moonshotai", "kimi-k2.7-code"),
    ("moonshotai-cn", "kimi-k2.7-code"),
    ("nvidia", "nvidia/nemotron-3.5-super-vl-120b-a12b"),
    ("openai", "gpt-6.2-sol"),
    ("openai-codex", "gpt-6.2-sol"),
    ("opencode", "kimi-k3.1-pro"),
    ("opencode-go", "kimi-k3.1-pro"),
    ("openrouter", "moonshotai/kimi-k2.7-code"),
    ("qwen-token-plan", "qwen3.8-max"),
    ("qwen-token-plan-cn", "qwen3.8-max"),
    ("qwen-token-plan-individual", "qwen3.8-max"),
    ("qwen-token-plan-individual-cn", "qwen3.8-max"),
    ("radius", "deepseek-v4.1-flash"),
    ("together", "moonshotai/Kimi-K3"),
    ("vercel-ai-gateway", "zai/glm-5.3"),
    ("xai", "grok-4.7"),
    ("xiaomi", "mimo-v2.6-pro"),
    ("xiaomi-token-plan-ams", "mimo-v2.6-pro"),
    ("xiaomi-token-plan-cn", "mimo-v2.6-pro"),
    ("xiaomi-token-plan-sgp", "mimo-v2.6-pro"),
    ("zai", "glm-5.3"),
    ("zai-coding-cn", "glm-5.3"),
];

/// Whether pi recommends `id` for `provider`. An extra account
/// (`openai-codex~work`) follows the provider it is an account of.
pub(crate) fn is_recommended(provider: &str, id: &str) -> bool {
    let base = crate::provider_accounts::split_alias(provider).map_or(provider, |(base, _)| base);
    RECOMMENDED
        .binary_search_by_key(&base, |(provider, _)| provider)
        .is_ok_and(|ix| RECOMMENDED[ix].1 == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_sorted_with_one_model_per_provider() {
        assert!(RECOMMENDED.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }

    #[test]
    fn a_recommendation_is_matched_by_provider_and_id() {
        for (provider, id) in RECOMMENDED {
            assert!(is_recommended(provider, id), "{provider}/{id}");
        }
        assert!(!is_recommended("anthropic", "gpt-6.2-sol"));
        assert!(!is_recommended("my-endpoint", "claude-opus-5-5"));
    }

    #[test]
    fn an_extra_account_follows_its_provider() {
        assert!(is_recommended("openai-codex~work", "gpt-6.2-sol"));
        assert!(!is_recommended("openai-codex~work", "gpt-6-sol"));
    }
}
