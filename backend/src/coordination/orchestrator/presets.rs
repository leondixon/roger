use super::bus::STAGE2_BUILD_ORCHESTRATOR_MODEL;
use super::fallback::{self, FallbackEngine, TierChoices};
use crate::db::Database;
use crate::models::{AppSettings, ModelPreset, TierModelChoice};
use crate::runtime::build_team::BuildTeam;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedPreset {
    pub id: String,
    pub name: String,
    pub builtin: bool,
    pub choices: TierChoices,
}

fn choice(agent: &str, model: &str) -> TierModelChoice {
    TierModelChoice {
        agent: agent.to_string(),
        model: model.to_string(),
    }
}

fn fallback_claude_choices() -> TierChoices {
    TierChoices {
        dispatcher: choice("claude", "sonnet-low"),
        main: choice("claude", "opus-medium"),
        build: choice("claude", "opus-orchestrator-medium"),
        sub: choice("claude", "sonnet-medium"),
        chat: choice("claude", "sonnet-medium"),
        modeling_3d: choice("claude", "opus-medium"),
    }
}

fn fallback_gemini_choices() -> TierChoices {
    TierChoices {
        dispatcher: choice("agy", "helium-medium"),
        main: choice("agy", "neon-high"),
        build: choice("agy", STAGE2_BUILD_ORCHESTRATOR_MODEL),
        sub: choice("agy", "helium-high"),
        chat: choice("agy", "helium-high"),
        modeling_3d: choice("agy", "neon-high"),
    }
}

fn fallback_hybrid_choices() -> TierChoices {
    TierChoices {
        dispatcher: choice("agy", "helium-medium"),
        main: choice("claude", "opus-medium"),
        build: choice("agy", STAGE2_BUILD_ORCHESTRATOR_MODEL),
        sub: choice("agy", "helium-high"),
        chat: choice("agy", "helium-high"),
        modeling_3d: choice("claude", "opus-medium"),
    }
}

fn claude_model(engine: &FallbackEngine, word: &str, effort: &str, default: &str) -> String {
    let suffix = format!("-{effort}");
    engine
        .models
        .iter()
        .find(|id| {
            let lower = id.to_ascii_lowercase();
            !lower.contains("orchestrator") && lower.contains(word) && lower.ends_with(&suffix)
        })
        .cloned()
        .unwrap_or_else(|| default.to_string())
}

fn claude_opus_medium(engine: &FallbackEngine) -> String {
    claude_model(engine, "opus", "medium", "opus-medium")
}

fn gemini_model(engine: &FallbackEngine, word: &str, effort: &str, default: &str) -> String {
    let suffix = format!("-{effort}");
    engine
        .models
        .iter()
        .find(|id| {
            let lower = id.to_ascii_lowercase();
            lower.starts_with("gemini")
                && !lower.contains("orchestrator")
                && lower.contains(word)
                && lower.ends_with(&suffix)
        })
        .cloned()
        .unwrap_or_else(|| default.to_string())
}

fn gemini_build_model(engine: &FallbackEngine) -> String {
    engine
        .orchestrator_model
        .clone()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| STAGE2_BUILD_ORCHESTRATOR_MODEL.to_string())
}

pub fn builtin_presets(engines: &[FallbackEngine]) -> Vec<ResolvedPreset> {
    if engines.is_empty() {
        return vec![
            ResolvedPreset {
                id: "builtin:claude".to_string(),
                name: "Claude".to_string(),
                builtin: true,
                choices: fallback_claude_choices(),
            },
            ResolvedPreset {
                id: "builtin:gemini".to_string(),
                name: "Gemini".to_string(),
                builtin: true,
                choices: fallback_gemini_choices(),
            },
            ResolvedPreset {
                id: "builtin:hybrid".to_string(),
                name: "Hybrid".to_string(),
                builtin: true,
                choices: fallback_hybrid_choices(),
            },
        ];
    }

    let claude = engines.iter().find(|e| e.id == "claude");
    let agy = engines.iter().find(|e| e.id == "agy");
    let mut presets = Vec::new();

    if let Some(engine) = claude {
        let opus_medium = claude_opus_medium(engine);
        let writer = claude_model(engine, "sonnet", "high", "sonnet-high");
        presets.push(ResolvedPreset {
            id: "builtin:claude".to_string(),
            name: "Claude".to_string(),
            builtin: true,
            choices: TierChoices {
                dispatcher: choice("claude", &claude_model(engine, "sonnet", "low", "sonnet-low")),
                main: choice("claude", &opus_medium),
                build: choice("claude", &format!("orchestrator:{opus_medium}+{writer}")),
                sub: choice(
                    "claude",
                    &claude_model(engine, "sonnet", "medium", "sonnet-medium"),
                ),
                chat: choice(
                    "claude",
                    &claude_model(engine, "sonnet", "medium", "sonnet-medium"),
                ),
                modeling_3d: choice("claude", &opus_medium),
            },
        });
    }

    if let Some(engine) = agy {
        let neon_high = gemini_model(engine, "neon", "high", "neon-high");
        let helium_high = gemini_model(engine, "helium", "high", "helium-high");
        presets.push(ResolvedPreset {
            id: "builtin:gemini".to_string(),
            name: "Gemini".to_string(),
            builtin: true,
            choices: TierChoices {
                dispatcher: choice("agy", &gemini_model(engine, "helium", "medium", "helium-medium")),
                main: choice("agy", &neon_high),
                build: choice("agy", &gemini_build_model(engine)),
                sub: choice("agy", &helium_high),
                chat: choice("agy", &helium_high),
                modeling_3d: choice("agy", &neon_high),
            },
        });
    }

    if let (Some(claude_engine), Some(agy_engine)) = (claude, agy) {
        let opus_medium = claude_opus_medium(claude_engine);
        let helium_high = gemini_model(agy_engine, "helium", "high", "helium-high");
        presets.push(ResolvedPreset {
            id: "builtin:hybrid".to_string(),
            name: "Hybrid".to_string(),
            builtin: true,
            choices: TierChoices {
                dispatcher: choice(
                    "agy",
                    &gemini_model(agy_engine, "helium", "medium", "helium-medium"),
                ),
                main: choice("claude", &opus_medium),
                build: choice("agy", &gemini_build_model(agy_engine)),
                sub: choice("agy", &helium_high),
                chat: choice("agy", &helium_high),
                modeling_3d: choice("claude", &opus_medium),
            },
        });
    }

    presets
}

pub fn custom_presets(saved: &[ModelPreset], current: &TierChoices) -> Vec<ResolvedPreset> {
    saved
        .iter()
        .filter_map(|preset| {
            let normalized = preset.clone().normalized()?;
            Some(ResolvedPreset {
                id: normalized.id,
                name: normalized.name,
                builtin: false,
                choices: TierChoices {
                    dispatcher: normalized.dispatcher,
                    main: normalized.main,
                    build: normalized.build,
                    sub: normalized.sub,
                    chat: normalized.chat.unwrap_or_else(|| current.chat.clone()),
                    modeling_3d: normalized
                        .modeling_3d
                        .unwrap_or_else(|| current.modeling_3d.clone()),
                },
            })
        })
        .collect()
}

pub fn all_presets(db: &Database, settings: &AppSettings) -> Vec<ResolvedPreset> {
    let engines = fallback::ready_engines(db);
    let current = fallback::saved_choices(settings);
    let mut presets = builtin_presets(&engines);
    presets.extend(custom_presets(&settings.model_presets, &current));
    presets
}

fn normalize_agent(agent: &str) -> String {
    let lower = agent.trim().to_ascii_lowercase();
    if lower == "claude-cli" {
        "claude".to_string()
    } else {
        lower
    }
}

fn normalize_model(is_build: bool, model: &str) -> String {
    let lower = model.trim().to_ascii_lowercase();
    if is_build {
        if let Some(team) = BuildTeam::parse(&lower) {
            return format!(
                "orchestrator:{}+{}",
                team.lead.to_ascii_lowercase(),
                team.writer.to_ascii_lowercase()
            );
        }
    }
    lower
}

fn tier_choice_matches(a: &TierModelChoice, b: &TierModelChoice, is_build: bool) -> bool {
    normalize_agent(&a.agent) == normalize_agent(&b.agent)
        && normalize_model(is_build, &a.model) == normalize_model(is_build, &b.model)
}

pub fn choices_match(a: &TierChoices, b: &TierChoices) -> bool {
    tier_choice_matches(&a.dispatcher, &b.dispatcher, false)
        && tier_choice_matches(&a.main, &b.main, false)
        && tier_choice_matches(&a.build, &b.build, true)
        && tier_choice_matches(&a.sub, &b.sub, false)
        && tier_choice_matches(&a.chat, &b.chat, false)
        && tier_choice_matches(&a.modeling_3d, &b.modeling_3d, false)
}

pub fn find_matching_preset(choices: &TierChoices, presets: &[ResolvedPreset]) -> Option<String> {
    presets
        .iter()
        .find(|preset| choices_match(choices, &preset.choices))
        .map(|preset| preset.id.clone())
}

pub fn find_preset_by_id_or_name<'a>(
    presets: &'a [ResolvedPreset],
    query: &str,
) -> Option<&'a ResolvedPreset> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(exact) = presets.iter().find(|preset| preset.id == trimmed) {
        return Some(exact);
    }
    presets
        .iter()
        .find(|preset| preset.name.trim().eq_ignore_ascii_case(trimmed))
}

pub fn is_builtin_preset_name(presets: &[ResolvedPreset], name: &str) -> bool {
    let trimmed = name.trim();
    presets
        .iter()
        .any(|preset| preset.builtin && preset.name.trim().eq_ignore_ascii_case(trimmed))
}
