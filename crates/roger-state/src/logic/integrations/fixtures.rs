use super::engine_setup::tier_choices;
use roger_protocol::{ProviderModelOption, SetupEngine, SetupEngineState, TierChoice, TierChoices};

pub fn models(provider: &str, ids: &[(&str, &str)]) -> Vec<ProviderModelOption> {
    ids.iter()
        .map(|(id, name)| ProviderModelOption {
            id: id.to_string(),
            name: name.to_string(),
            provider: provider.to_string(),
            is_default: false,
        })
        .collect()
}

pub fn engine(id: &str) -> SetupEngine {
    SetupEngine {
        id: id.to_string(),
        name: id.to_string(),
        builtin: id == "claude" || id == "agy",
        ..SetupEngine::default()
    }
}

pub fn engine_in(id: &str, state: SetupEngineState) -> SetupEngine {
    SetupEngine {
        state,
        ..engine(id)
    }
}

pub fn claude() -> SetupEngine {
    SetupEngine {
        name: "Claude Code".to_string(),
        default_model: "sonnet".to_string(),
        models: models(
            "claude",
            &[
                ("opus", "Claude Opus 5.6"),
                ("sonnet", "Claude Sonnet 5.6"),
                ("haiku", "Claude Haiku 5.5"),
            ],
        ),
        ..engine("claude")
    }
}

pub fn agy_with(ids: &[(&str, &str)]) -> SetupEngine {
    SetupEngine {
        name: "Gemini".to_string(),
        default_model: "gemini-neon-high".to_string(),
        orchestrator_model: Some("gemini-pro-orchestrator-neon".to_string()),
        models: models("antigravity", ids),
        ..engine("agy")
    }
}

pub fn agy() -> SetupEngine {
    agy_with(&[
        ("gemini-neon-high", "Gemini 4 Neon (High)"),
        ("gemini-neon-low", "Gemini 4 Neon (Low)"),
        ("gemini-helium-medium", "Gemini 4 Helium (Medium)"),
        ("gemini-helium-high", "Gemini 4 Helium (High)"),
        ("claude-sonnet-5-6-high", "Claude Sonnet 5.6 (High)"),
        ("gemini-pro-orchestrator-neon", "Orchestrator (Neon)"),
    ])
}

pub fn codex() -> SetupEngine {
    SetupEngine {
        name: "Codex".to_string(),
        default_model: "gpt-5-codex".to_string(),
        ..engine("codex")
    }
}

pub fn choice(agent: &str, model: &str) -> TierChoice {
    TierChoice {
        agent: agent.to_string(),
        model: model.to_string(),
    }
}

/// Choices in tier order, each written as `agent:model`.
pub fn choices(tiers: [&str; 6]) -> TierChoices {
    tier_choices(|tier| {
        let (agent, model) = tiers[tier as usize].split_once(':').unwrap();
        choice(agent, model)
    })
}
