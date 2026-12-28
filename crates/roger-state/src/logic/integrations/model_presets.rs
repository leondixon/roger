use super::build_team::{ANTIGRAVITY_AGENT, CLAUDE_AGENT};
use super::engine_setup::{
    match_live_model_for_binding, tier_choices, tier_settings_patch, TierId,
};
use super::models::{format_compact_task_model_label, format_task_model_label};
use super::text::starts_with_ignore_case;
use roger_protocol::{
    builtin_preset_binding, IntegrationsModelsResponse, ModelPreset, SetupEngine, SetupEngineState,
    TierChoice, TierChoices,
};
use serde_json::{Map, Value};
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedPreset {
    pub id: String,
    pub name: String,
    pub builtin: bool,
    pub choices: TierChoices,
    pub summary: String,
}

const EFFORT_SUFFIXES: [&str; 8] = [
    "minimal",
    "low",
    "medium",
    "high",
    "extra high",
    "xhigh",
    "maximum",
    "max",
];

const SUMMARY_ORDER: [TierId; 10] = [
    TierId::Hardest,
    TierId::Hard,
    TierId::Medium,
    TierId::Easy,
    TierId::Dispatch,
    TierId::Build3d,
    TierId::Design3d,
    TierId::Chat,
    TierId::ChatFast,
    TierId::Define,
];

fn fallback_choice(preset_id: &str, tier: TierId) -> TierChoice {
    let binding = builtin_preset_binding(preset_id, tier.to_routing_slot());
    TierChoice {
        agent: binding.agent.to_string(),
        model: binding.model.to_string(),
    }
}

fn resolved(
    id: &str,
    name: &str,
    builtin: bool,
    choices: TierChoices,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> ResolvedPreset {
    ResolvedPreset {
        id: id.to_string(),
        name: name.to_string(),
        builtin,
        summary: summarize_preset_choices(&choices, provider_models),
        choices,
    }
}

fn strip_effort_suffix(label: &str) -> &str {
    let trimmed = label.trim_end();
    let Some(open) = trimmed.strip_suffix(')').and_then(|t| t.rfind('(')) else {
        return label;
    };
    let effort: Vec<&str> = trimmed[open + 1..trimmed.len() - 1]
        .split_whitespace()
        .collect();
    let is_effort = EFFORT_SUFFIXES
        .iter()
        .any(|known| known.split(' ').eq(effort.iter().map(|w| w.to_lowercase())));
    if is_effort {
        trimmed[..open].trim_end()
    } else {
        label
    }
}

fn strip_provider_prefix(label: &str) -> &str {
    if starts_with_ignore_case(label, "claude ") {
        return label["claude ".len()..].trim_start();
    }
    if !starts_with_ignore_case(label, "gemini ") {
        return label;
    }
    let rest = label["gemini ".len()..].trim_start();
    match rest.split_once(char::is_whitespace) {
        Some((version, name))
            if version
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())) =>
        {
            name.trim_start()
        }
        _ => rest,
    }
}

fn short_preset_model_label(
    model_id: &str,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> String {
    let raw = format_compact_task_model_label(model_id, provider_models)
        .map(|display| display.label)
        .filter(|label| !label.is_empty())
        .or_else(|| {
            Some(format_task_model_label(model_id, provider_models)).filter(|l| !l.is_empty())
        })
        .unwrap_or_else(|| model_id.to_string());
    strip_provider_prefix(strip_effort_suffix(raw.trim()))
        .trim()
        .to_string()
}

pub fn summarize_preset_choices(
    choices: &TierChoices,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> String {
    let mut labels: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for tier in SUMMARY_ORDER {
        let model = &tier.choice(choices).model;
        let label = short_preset_model_label(model, provider_models);
        if !label.is_empty() && seen.insert(label.to_lowercase()) {
            labels.push(label);
        }
    }
    labels.join(" · ")
}

pub fn builtin_model_presets(
    engines: Option<&[SetupEngine]>,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> Vec<ResolvedPreset> {
    let (gemini, claude, hybrid) = match engines {
        Some(engines) => {
            let ready = |id: &str| {
                engines
                    .iter()
                    .find(|e| e.id == id && e.state == SetupEngineState::Ready)
            };
            let claude = ready(CLAUDE_AGENT);
            let agy = ready(ANTIGRAVITY_AGENT);
            (
                agy.map(|engine| {
                    tier_choices(|tier| TierChoice {
                        agent: ANTIGRAVITY_AGENT.to_string(),
                        model: match_live_model_for_binding("builtin:gemini", tier, engine),
                    })
                }),
                claude.map(|engine| {
                    tier_choices(|tier| TierChoice {
                        agent: CLAUDE_AGENT.to_string(),
                        model: match_live_model_for_binding("builtin:claude", tier, engine),
                    })
                }),
                claude.zip(agy).map(|(claude, agy)| {
                    tier_choices(|tier| {
                        let binding = builtin_preset_binding("builtin:hybrid", tier.to_routing_slot());
                        let engine = if binding.agent == CLAUDE_AGENT {
                            claude
                        } else {
                            agy
                        };
                        TierChoice {
                            agent: engine.id.clone(),
                            model: match_live_model_for_binding("builtin:hybrid", tier, engine),
                        }
                    })
                }),
            )
        }
        None => {
            let has_claude = provider_models.is_none_or(|m| m.claude_code.available);
            let has_agy = provider_models.is_none_or(|m| m.antigravity.available);
            (
                has_agy.then(|| tier_choices(|tier| fallback_choice("builtin:gemini", tier))),
                has_claude.then(|| tier_choices(|tier| fallback_choice("builtin:claude", tier))),
                (has_claude && has_agy)
                    .then(|| tier_choices(|tier| fallback_choice("builtin:hybrid", tier))),
            )
        }
    };
    [
        ("builtin:hybrid", "Hybrid", hybrid),
        ("builtin:gemini", "Gemini", gemini),
        ("builtin:claude", "Claude", claude),
    ]
    .into_iter()
    .filter_map(|(id, name, choices)| Some(resolved(id, name, true, choices?, provider_models)))
    .collect()
}

fn is_missing(choice: &TierChoice) -> bool {
    choice.agent.is_empty() && choice.model.is_empty()
}

pub fn custom_model_presets(
    saved: &[ModelPreset],
    provider_models: Option<&IntegrationsModelsResponse>,
) -> Vec<ResolvedPreset> {
    saved
        .iter()
        .filter(|preset| {
            !preset.id.trim().is_empty()
                && !preset.name.trim().is_empty()
                && ![
                    &preset.dispatch,
                    &preset.easy,
                    &preset.medium,
                    &preset.hard,
                    &preset.hardest,
                    &preset.build_3d,
                    &preset.design_3d,
                ]
                .into_iter()
                .any(is_missing)
        })
        .map(|preset| {
            let chat = if is_missing(&preset.chat) {
                preset.hard.clone()
            } else {
                preset.chat.clone()
            };
            let chat_fast = if is_missing(&preset.chat_fast) {
                preset.easy.clone()
            } else {
                preset.chat_fast.clone()
            };
            let define = if is_missing(&preset.define) {
                chat_fast.clone()
            } else {
                preset.define.clone()
            };
            let choices = TierChoices {
                dispatch: preset.dispatch.clone(),
                easy: preset.easy.clone(),
                medium: preset.medium.clone(),
                hard: preset.hard.clone(),
                hardest: preset.hardest.clone(),
                build_3d: preset.build_3d.clone(),
                design_3d: preset.design_3d.clone(),
                chat,
                chat_fast,
                define,
            };
            resolved(&preset.id, &preset.name, false, choices, provider_models)
        })
        .collect()
}

fn normalize_agent(agent: &str) -> String {
    let lower = agent.trim().to_lowercase();
    if lower == "claude-cli" {
        CLAUDE_AGENT.to_string()
    } else {
        lower
    }
}

pub fn choices_match(a: &TierChoices, b: &TierChoices) -> bool {
    TierId::ALL.into_iter().all(|tier| {
        let (a, b) = (tier.choice(a), tier.choice(b));
        normalize_agent(&a.agent) == normalize_agent(&b.agent)
            && a.model.trim().to_lowercase() == b.model.trim().to_lowercase()
    })
}

pub fn find_matching_preset<'a>(
    choices: &TierChoices,
    presets: &'a [ResolvedPreset],
    preferred_id: Option<&str>,
) -> Option<&'a ResolvedPreset> {
    preferred_id
        .and_then(|id| presets.iter().find(|p| p.id == id))
        .filter(|p| choices_match(choices, &p.choices))
        .or_else(|| presets.iter().find(|p| choices_match(choices, &p.choices)))
}

pub fn active_preset_name(
    choices: &TierChoices,
    presets: &[ResolvedPreset],
    preferred_id: Option<&str>,
) -> String {
    find_matching_preset(choices, presets, preferred_id)
        .map_or_else(|| "Custom".to_string(), |preset| preset.name.clone())
}

pub fn preset_settings_patch(choices: &TierChoices) -> Map<String, Value> {
    let mut patch = Map::new();
    for tier in TierId::ALL {
        patch.extend(tier_settings_patch(tier, tier.choice(choices)));
    }
    patch
}

fn preset_id(existing: &[ModelPreset], seed: u64) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut state = seed;
    loop {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        let mut id = "preset_".to_string();
        for _ in 0..8 {
            id.push(DIGITS[(z % 36) as usize] as char);
            z /= 36;
        }
        if existing.iter().all(|p| p.id != id) {
            return id;
        }
    }
}

fn preset(id: String, name: String, choices: &TierChoices) -> ModelPreset {
    ModelPreset {
        id,
        name,
        dispatch: choices.dispatch.clone(),
        easy: choices.easy.clone(),
        medium: choices.medium.clone(),
        hard: choices.hard.clone(),
        hardest: choices.hardest.clone(),
        build_3d: choices.build_3d.clone(),
        design_3d: choices.design_3d.clone(),
        chat: choices.chat.clone(),
        chat_fast: choices.chat_fast.clone(),
        define: choices.define.clone(),
    }
}

pub fn create_custom_preset(
    existing: &[ModelPreset],
    name: &str,
    choices: &TierChoices,
    seed: u64,
) -> Option<ModelPreset> {
    let name = name.trim();
    (!name.is_empty()).then(|| preset(preset_id(existing, seed), name.to_string(), choices))
}

pub fn update_custom_preset(
    existing: &[ModelPreset],
    id: &str,
    choices: &TierChoices,
) -> Vec<ModelPreset> {
    existing
        .iter()
        .map(|p| {
            if p.id == id {
                preset(p.id.clone(), p.name.clone(), choices)
            } else {
                p.clone()
            }
        })
        .collect()
}

pub fn delete_custom_preset(existing: &[ModelPreset], id: &str) -> Vec<ModelPreset> {
    existing.iter().filter(|p| p.id != id).cloned().collect()
}
