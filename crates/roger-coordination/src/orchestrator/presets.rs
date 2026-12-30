use super::bus::{infer_slot_for_task, resolve_model_for_slot};
use super::fallback::{self, FallbackEngine, TierChoices};
use super::types::OrchTask;
use crate::db::Database;
use crate::models::{AppSettings, ModelPreset, TierModelChoice};
use roger_protocol::{builtin_preset_binding, RoutingPick, RoutingSlot};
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

fn match_engine_model(
    engine: &FallbackEngine,
    family_word: &str,
    effort: Option<&str>,
    default_model: &str,
    require_gemini_prefix: bool,
) -> String {
    let Some(effort) = effort else {
        return default_model.to_string();
    };
    let suffix = format!("-{effort}");
    engine
        .models
        .iter()
        .find(|id| {
            let lower = id.to_ascii_lowercase();
            (!require_gemini_prefix || lower.starts_with("gemini"))
                && !lower.contains("orchestrator")
                && lower.contains(family_word)
                && lower.ends_with(&suffix)
        })
        .cloned()
        .unwrap_or_else(|| default_model.to_string())
}

fn build_choices(
    preset_id: &str,
    claude: Option<&FallbackEngine>,
    agy: Option<&FallbackEngine>,
) -> TierChoices {
    let resolve = |slot: RoutingSlot| {
        let binding = builtin_preset_binding(preset_id, slot);
        let model = match binding.agent {
            "claude" => match claude {
                Some(engine) => match_engine_model(
                    engine,
                    binding.family_word,
                    binding.effort,
                    binding.model,
                    false,
                ),
                None => binding.model.to_string(),
            },
            "agy" => match agy {
                Some(engine) => match_engine_model(
                    engine,
                    binding.family_word,
                    binding.effort,
                    binding.model,
                    true,
                ),
                None => binding.model.to_string(),
            },
            _ => binding.model.to_string(),
        };
        choice(binding.agent, &model)
    };
    TierChoices {
        dispatch: resolve(RoutingSlot::Dispatch),
        easy: resolve(RoutingSlot::Easy),
        medium: resolve(RoutingSlot::Medium),
        hard: resolve(RoutingSlot::Hard),
        hardest: resolve(RoutingSlot::Hardest),
        build_3d: resolve(RoutingSlot::Build3d),
        design_3d: resolve(RoutingSlot::Design3d),
        chat: resolve(RoutingSlot::Chat),
        chat_fast: resolve(RoutingSlot::ChatFast),
        define: resolve(RoutingSlot::Define),
    }
}

pub fn builtin_presets(engines: &[FallbackEngine]) -> Vec<ResolvedPreset> {
    if engines.is_empty() {
        return vec![
            ResolvedPreset {
                id: "builtin:claude".to_string(),
                name: "Claude".to_string(),
                builtin: true,
                choices: build_choices("builtin:claude", None, None),
            },
            ResolvedPreset {
                id: "builtin:gemini".to_string(),
                name: "Gemini".to_string(),
                builtin: true,
                choices: build_choices("builtin:gemini", None, None),
            },
            ResolvedPreset {
                id: "builtin:hybrid".to_string(),
                name: "Hybrid".to_string(),
                builtin: true,
                choices: build_choices("builtin:hybrid", None, None),
            },
        ];
    }

    let claude = engines.iter().find(|e| e.id == "claude");
    let agy = engines.iter().find(|e| e.id == "agy");
    let mut presets = Vec::new();

    if claude.is_some() {
        presets.push(ResolvedPreset {
            id: "builtin:claude".to_string(),
            name: "Claude".to_string(),
            builtin: true,
            choices: build_choices("builtin:claude", claude, agy),
        });
    }

    if agy.is_some() {
        presets.push(ResolvedPreset {
            id: "builtin:gemini".to_string(),
            name: "Gemini".to_string(),
            builtin: true,
            choices: build_choices("builtin:gemini", claude, agy),
        });
    }

    if claude.is_some() && agy.is_some() {
        presets.push(ResolvedPreset {
            id: "builtin:hybrid".to_string(),
            name: "Hybrid".to_string(),
            builtin: true,
            choices: build_choices("builtin:hybrid", claude, agy),
        });
    }

    presets
}

pub fn custom_presets(saved: &[ModelPreset]) -> Vec<ResolvedPreset> {
    saved
        .iter()
        .filter_map(|preset| {
            let normalized = preset.clone().normalized()?;
            Some(ResolvedPreset {
                id: normalized.id,
                name: normalized.name,
                builtin: false,
                choices: TierChoices {
                    dispatch: normalized.dispatch,
                    easy: normalized.easy,
                    medium: normalized.medium,
                    hard: normalized.hard,
                    hardest: normalized.hardest,
                    build_3d: normalized.build_3d,
                    design_3d: normalized.design_3d,
                    chat: normalized.chat,
                    chat_fast: normalized.chat_fast,
                    define: normalized.define,
                },
            })
        })
        .collect()
}

pub fn all_presets(db: &Database, settings: &AppSettings) -> Vec<ResolvedPreset> {
    let engines = fallback::ready_engines(db);
    let mut presets = builtin_presets(&engines);
    presets.extend(custom_presets(&settings.model_presets));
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

fn normalize_model(model: &str) -> String {
    model.trim().to_ascii_lowercase()
}

fn slot_choice_matches(a: &TierModelChoice, b: &TierModelChoice) -> bool {
    normalize_agent(&a.agent) == normalize_agent(&b.agent)
        && normalize_model(&a.model) == normalize_model(&b.model)
}

pub fn choices_match(a: &TierChoices, b: &TierChoices) -> bool {
    RoutingSlot::ALL
        .iter()
        .all(|&slot| slot_choice_matches(a.get(slot), b.get(slot)))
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedPick {
    pub agent_id: String,
    pub model: String,
    pub slot: RoutingSlot,
}

pub fn resolve_pick(
    db: &Database,
    task: &OrchTask,
    pick: &RoutingPick,
) -> Result<ResolvedPick, String> {
    let slot = pick
        .slot
        .or_else(|| infer_slot_for_task(db, &task.model, task.routing_slot))
        .unwrap_or_default();
    if !slot.is_worker_slot() {
        return Err(format!("A thread can't run at difficulty '{}'", slot.as_str()));
    }
    let Some(query) = pick.preset.as_deref().map(str::trim).filter(|p| !p.is_empty()) else {
        let (agent_id, model) = resolve_model_for_slot(db, slot);
        return Ok(ResolvedPick { agent_id, model, slot });
    };
    let mut presets = all_presets(db, &db.get_settings()?);
    for builtin in builtin_presets(&[]) {
        if !presets.iter().any(|known| known.id == builtin.id) {
            presets.push(builtin);
        }
    }
    let Some(preset) = find_preset_by_id_or_name(&presets, query) else {
        let names: Vec<&str> = presets.iter().map(|p| p.name.as_str()).collect();
        return Err(format!(
            "Unknown preset '{query}'. Use one of: {}",
            names.join(", ")
        ));
    };
    let choice = preset.choices.get(slot);
    Ok(ResolvedPick {
        agent_id: choice.agent.clone(),
        model: choice.model.clone(),
        slot,
    })
}

pub fn is_builtin_preset_name(presets: &[ResolvedPreset], name: &str) -> bool {
    let trimmed = name.trim();
    presets
        .iter()
        .any(|preset| preset.builtin && preset.name.trim().eq_ignore_ascii_case(trimmed))
}
