use super::build_team::{encode_build_team, parse_build_team, ANTIGRAVITY_AGENT, CLAUDE_AGENT};
use super::engine_setup::{
    build_engine_families, recommended_model, remember_build_writer, tier_choices,
    tier_settings_patch, BuildWriters, TierCatalog, TierId,
};
use super::models::{
    format_compact_task_model_label, format_task_model_label, resolve_model_for_effort,
    EffortLevel, STAGE2_ORCHESTRATOR_NEON_MODEL,
};
use super::text::{contains_word, starts_with_ignore_case};
use roger_protocol::{
    IntegrationsModelsResponse, ModelPreset, SetupEngine, SetupEngineState, TierChoice, TierChoices,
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

const SUMMARY_ORDER: [TierId; 6] = [
    TierId::Main,
    TierId::Build,
    TierId::Dispatcher,
    TierId::Sub,
    TierId::Chat,
    TierId::Modeling3d,
];

fn fallback_claude(tier: TierId) -> TierChoice {
    let model = match tier {
        TierId::Dispatcher => "sonnet-low",
        TierId::Main | TierId::Modeling3d => "opus-medium",
        TierId::Build => "opus-orchestrator-medium",
        TierId::Sub | TierId::Chat => "sonnet-medium",
    };
    choice(CLAUDE_AGENT, model)
}

fn fallback_gemini(tier: TierId) -> TierChoice {
    let model = match tier {
        TierId::Dispatcher => "helium-medium",
        TierId::Main | TierId::Modeling3d => "neon-high",
        TierId::Build => STAGE2_ORCHESTRATOR_NEON_MODEL,
        TierId::Sub | TierId::Chat => "helium-high",
    };
    choice(ANTIGRAVITY_AGENT, model)
}

fn is_hybrid_claude_tier(tier: TierId) -> bool {
    matches!(tier, TierId::Main | TierId::Modeling3d)
}

fn choice(agent: &str, model: impl Into<String>) -> TierChoice {
    TierChoice {
        agent: agent.to_string(),
        model: model.into(),
    }
}

fn claude_opus_medium(engine: &SetupEngine) -> Option<String> {
    build_engine_families(std::slice::from_ref(engine))
        .iter()
        .find(|f| contains_word(&f.label, "opus") || contains_word(&f.fallback_model_id, "opus"))
        .map(|opus| resolve_model_for_effort(opus, EffortLevel::Medium))
}

fn claude_preset_model(tier: TierId, engine: &SetupEngine) -> String {
    let base = recommended_model(tier, engine);
    if is_hybrid_claude_tier(tier) {
        return claude_opus_medium(engine).unwrap_or(base);
    }
    if tier == TierId::Build {
        if let (Some(opus), Some(team)) = (claude_opus_medium(engine), parse_build_team(&base)) {
            if contains_word(&team.lead, "opus") {
                return encode_build_team(&opus, &team.writer);
            }
        }
    }
    base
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
    let mut push = |seen: &mut HashSet<String>, model_id: &str| {
        let label = short_preset_model_label(model_id, provider_models);
        if !label.is_empty() && seen.insert(label.to_lowercase()) {
            labels.push(label);
        }
    };
    for tier in SUMMARY_ORDER {
        let model = &tier.choice(choices).model;
        if tier == TierId::Build {
            if let Some(team) = parse_build_team(model) {
                push(&mut seen, &team.lead);
                push(&mut seen, &team.writer);
                continue;
            }
            if model
                .trim()
                .eq_ignore_ascii_case(STAGE2_ORCHESTRATOR_NEON_MODEL)
                && seen.contains("neon")
            {
                continue;
            }
        }
        push(&mut seen, model);
    }
    labels.join(" · ")
}

pub fn builtin_model_presets(
    engines: Option<&[SetupEngine]>,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> Vec<ResolvedPreset> {
    let (claude, gemini, hybrid) = match engines {
        Some(engines) => {
            let ready = |id: &str| {
                engines
                    .iter()
                    .find(|e| e.id == id && e.state == SetupEngineState::Ready)
            };
            let claude = ready(CLAUDE_AGENT);
            let agy = ready(ANTIGRAVITY_AGENT);
            let claude_choice =
                |tier, engine| choice(CLAUDE_AGENT, claude_preset_model(tier, engine));
            let agy_choice =
                |tier, engine| choice(ANTIGRAVITY_AGENT, recommended_model(tier, engine));
            (
                claude.map(|engine| tier_choices(|tier| claude_choice(tier, engine))),
                agy.map(|engine| tier_choices(|tier| agy_choice(tier, engine))),
                claude.zip(agy).map(|(claude, agy)| {
                    tier_choices(|tier| {
                        if is_hybrid_claude_tier(tier) {
                            claude_choice(tier, claude)
                        } else {
                            agy_choice(tier, agy)
                        }
                    })
                }),
            )
        }
        None => {
            let has_claude = provider_models.is_none_or(|m| m.claude_code.available);
            let has_agy = provider_models.is_none_or(|m| m.antigravity.available);
            (
                has_claude.then(|| tier_choices(fallback_claude)),
                has_agy.then(|| tier_choices(fallback_gemini)),
                (has_claude && has_agy).then(|| {
                    tier_choices(|tier| {
                        if is_hybrid_claude_tier(tier) {
                            fallback_claude(tier)
                        } else {
                            fallback_gemini(tier)
                        }
                    })
                }),
            )
        }
    };
    [
        ("builtin:claude", "Claude", claude),
        ("builtin:gemini", "Gemini", gemini),
        ("builtin:hybrid", "Hybrid", hybrid),
    ]
    .into_iter()
    .filter_map(|(id, name, choices)| Some(resolved(id, name, true, choices?, provider_models)))
    .collect()
}

// why: the wire type fills a tier the backend left out with an empty choice.
fn is_missing(choice: &TierChoice) -> bool {
    choice.agent.is_empty() && choice.model.is_empty()
}

pub fn custom_model_presets(
    saved: &[ModelPreset],
    current_chat: &TierChoice,
    current_modeling_3d: &TierChoice,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> Vec<ResolvedPreset> {
    saved
        .iter()
        .filter(|preset| {
            !preset.id.trim().is_empty()
                && !preset.name.trim().is_empty()
                && ![&preset.dispatcher, &preset.main, &preset.build, &preset.sub]
                    .into_iter()
                    .any(is_missing)
        })
        .map(|preset| {
            let choices = TierChoices {
                dispatcher: preset.dispatcher.clone(),
                main: preset.main.clone(),
                build: preset.build.clone(),
                sub: preset.sub.clone(),
                chat: preset.chat.as_ref().unwrap_or(current_chat).clone(),
                modeling_3d: preset
                    .modeling_3d
                    .as_ref()
                    .unwrap_or(current_modeling_3d)
                    .clone(),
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

fn normalize_model(tier: TierId, model: &str) -> String {
    let lower = model.trim().to_lowercase();
    if tier == TierId::Build {
        if let Some(team) = parse_build_team(&lower) {
            return encode_build_team(&team.lead, &team.writer);
        }
    }
    lower
}

pub fn choices_match(a: &TierChoices, b: &TierChoices) -> bool {
    TierId::ALL.into_iter().all(|tier| {
        let (a, b) = (tier.choice(a), tier.choice(b));
        normalize_agent(&a.agent) == normalize_agent(&b.agent)
            && normalize_model(tier, &a.model) == normalize_model(tier, &b.model)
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

/// why: keys have to match how `AppSettings` serializes.
pub fn preset_settings_patch(
    choices: &TierChoices,
    remembered_writers: &BuildWriters,
    catalog: Option<&TierCatalog>,
) -> Map<String, Value> {
    let mut patch = Map::new();
    for tier in TierId::ALL {
        patch.extend(tier_settings_patch(tier, tier.choice(choices)));
    }
    let writers = remember_build_writer(&choices.build, remembered_writers, catalog);
    patch.insert(
        "orchestration_build_writers".to_string(),
        writers
            .into_iter()
            .map(|(lead, writer)| (lead, Value::String(writer)))
            .collect::<Map<_, _>>()
            .into(),
    );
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
        dispatcher: choices.dispatcher.clone(),
        main: choices.main.clone(),
        build: choices.build.clone(),
        sub: choices.sub.clone(),
        chat: Some(choices.chat.clone()),
        modeling_3d: Some(choices.modeling_3d.clone()),
    }
}

/// why: `seed` goes into the new preset's id, so it should differ between calls.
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
