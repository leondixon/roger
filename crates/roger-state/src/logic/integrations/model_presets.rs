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

/// `engines` is `None` until the setup status has loaded.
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

/// Settings fields to send, keyed as `AppSettings` serializes them.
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

/// The new preset, to append to `existing`; `seed` should differ between calls.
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

#[cfg(test)]
mod tests {
    use super::super::engine_setup::engine_catalog;
    use super::super::fixtures::{agy, choice, choices, claude, engine_in};
    use super::*;
    use roger_protocol::ProviderModelsGroup;
    use serde_json::json;

    fn provider_models(claude_available: bool, agy_available: bool) -> IntegrationsModelsResponse {
        let group = |available, engine: SetupEngine| ProviderModelsGroup {
            available,
            models: engine.models,
            ..ProviderModelsGroup::default()
        };
        IntegrationsModelsResponse {
            claude_code: group(claude_available, claude()),
            antigravity: group(agy_available, agy()),
            fetched_at: String::new(),
        }
    }

    fn claude_choices() -> TierChoices {
        choices([
            "claude:sonnet-low",
            "claude:opus-medium",
            "claude:opus-orchestrator-medium",
            "claude:sonnet-medium",
            "claude:sonnet-medium",
            "claude:opus-medium",
        ])
    }

    fn gemini_choices() -> TierChoices {
        choices([
            "agy:helium-medium",
            "agy:neon-high",
            "agy:gemini-pro-orchestrator-neon",
            "agy:helium-high",
            "agy:helium-high",
            "agy:neon-high",
        ])
    }

    fn hybrid_choices() -> TierChoices {
        TierChoices {
            main: choice("claude", "opus-medium"),
            modeling_3d: choice("claude", "opus-medium"),
            ..gemini_choices()
        }
    }

    fn live_gemini_choices() -> TierChoices {
        choices([
            "agy:gemini-helium-medium",
            "agy:gemini-neon-high",
            "agy:gemini-pro-orchestrator-neon",
            "agy:gemini-helium-high",
            "agy:gemini-helium-high",
            "agy:gemini-neon-high",
        ])
    }

    fn saved(id: &str, name: &str, choices: &TierChoices) -> ModelPreset {
        preset(id.to_string(), name.to_string(), choices)
    }

    fn ids(presets: &[ResolvedPreset]) -> Vec<&str> {
        presets.iter().map(|p| p.id.as_str()).collect()
    }

    #[test]
    fn only_claude_when_only_claude_is_ready() {
        let presets = builtin_model_presets(
            Some(&[claude(), engine_in("agy", SetupEngineState::NotInstalled)]),
            None,
        );
        assert_eq!(ids(&presets), ["builtin:claude"]);
        assert_eq!(presets[0].name, "Claude");
        assert!(presets[0].builtin);
        assert_eq!(presets[0].choices, claude_choices());
        assert_eq!(presets[0].summary, "Opus · Sonnet");
    }

    #[test]
    fn only_gemini_when_only_gemini_is_ready() {
        let presets = builtin_model_presets(
            Some(&[engine_in("claude", SetupEngineState::NeedsSignIn), agy()]),
            None,
        );
        assert_eq!(ids(&presets), ["builtin:gemini"]);
        assert_eq!(presets[0].name, "Gemini");
        assert_eq!(presets[0].choices, live_gemini_choices());
        assert_eq!(presets[0].summary, "Neon · Helium");
    }

    #[test]
    fn all_three_when_both_are_ready() {
        let presets = builtin_model_presets(Some(&[claude(), agy()]), None);
        assert_eq!(
            ids(&presets),
            ["builtin:claude", "builtin:gemini", "builtin:hybrid"]
        );
        assert_eq!(presets[2].name, "Hybrid");
        assert_eq!(
            presets[2].choices,
            TierChoices {
                main: choice("claude", "opus-medium"),
                modeling_3d: choice("claude", "opus-medium"),
                ..live_gemini_choices()
            }
        );
        assert_eq!(presets[2].summary, "Opus · Orchestrator (Neon) · Helium");
    }

    #[test]
    fn nothing_when_no_builtin_engine_is_ready() {
        assert!(builtin_model_presets(
            Some(&[
                engine_in("claude", SetupEngineState::NotInstalled),
                engine_in("agy", SetupEngineState::NeedsSignIn),
            ]),
            None,
        )
        .is_empty());
    }

    #[test]
    fn default_choices_before_engines_load() {
        let all = builtin_model_presets(None, None);
        assert_eq!(
            ids(&all),
            ["builtin:claude", "builtin:gemini", "builtin:hybrid"]
        );
        assert_eq!(all[0].choices, claude_choices());
        assert_eq!(all[1].choices, gemini_choices());
        assert_eq!(all[2].choices, hybrid_choices());

        let with = |claude, agy| builtin_model_presets(None, Some(&provider_models(claude, agy)));
        assert_eq!(ids(&with(true, false)), ["builtin:claude"]);
        assert_eq!(ids(&with(false, true)), ["builtin:gemini"]);
        assert!(with(false, false).is_empty());
    }

    #[test]
    fn legacy_and_encoded_teams_are_equal() {
        let encoded = TierChoices {
            build: choice("claude", "orchestrator:opus-medium+sonnet-high"),
            ..claude_choices()
        };
        assert!(choices_match(&claude_choices(), &encoded));
        assert!(choices_match(&encoded, &claude_choices()));
    }

    #[test]
    fn matching_ignores_casing_and_the_cli_agent() {
        let normalized = choices([
            "claude-cli:SONNET-LOW",
            "CLAUDE-CLI:Opus-Medium",
            "claude-cli:ORCHESTRATOR:Opus-Medium+Sonnet-High",
            "claude-cli:sonnet-medium",
            "claude-cli:Sonnet-Medium",
            "CLAUDE-CLI:Opus-Medium",
        ]);
        assert!(choices_match(&claude_choices(), &normalized));
    }

    #[test]
    fn a_differing_tier_is_a_mismatch() {
        let different = TierChoices {
            sub: choice("claude", "haiku-low"),
            ..claude_choices()
        };
        assert!(!choices_match(&claude_choices(), &different));
    }

    #[test]
    fn the_preferred_id_wins_between_identical_presets() {
        let current = claude_choices();
        let mut all = builtin_model_presets(Some(&[claude(), agy()]), None);
        let gemini = all[1].choices.clone();
        all.extend(custom_model_presets(
            &[saved("preset_dup12345", "My Claude Copy", &current)],
            &current.chat,
            &current.modeling_3d,
            None,
        ));
        let find = |choices: &TierChoices, preferred| {
            find_matching_preset(choices, &all, preferred).map(|p| p.id.as_str())
        };
        assert_eq!(find(&current, None), Some("builtin:claude"));
        assert_eq!(
            find(&current, Some("preset_dup12345")),
            Some("preset_dup12345")
        );
        assert_eq!(find(&current, Some("missing-id")), Some("builtin:claude"));
        assert_eq!(
            find(&gemini, Some("preset_dup12345")),
            Some("builtin:gemini")
        );
        let unmatched = TierChoices {
            dispatcher: choice("claude", "haiku-low"),
            ..current.clone()
        };
        assert_eq!(find(&unmatched, None), None);
    }

    #[test]
    fn summaries_drop_efforts_and_provider_prefixes() {
        assert_eq!(
            summarize_preset_choices(&claude_choices(), None),
            "Opus · Sonnet"
        );
        assert_eq!(
            summarize_preset_choices(&gemini_choices(), None),
            "Neon · Helium"
        );
        assert_eq!(
            summarize_preset_choices(&hybrid_choices(), None),
            "Opus · Orchestrator (Neon) · Helium"
        );
        let custom = choices([
            "claude:haiku-low",
            "claude:opus-xhigh",
            "claude:orchestrator:opus-high+helium-high",
            "agy:gemini-4-neon-max",
            "claude:haiku-low",
            "claude:opus-medium",
        ]);
        assert_eq!(
            summarize_preset_choices(&custom, Some(&provider_models(true, true))),
            "Opus · Helium · Haiku · Neon"
        );
    }

    #[test]
    fn invalid_saved_presets_are_ignored() {
        let current = claude_choices();
        let missing_tier = ModelPreset {
            id: "preset_bad".to_string(),
            name: "Bad".to_string(),
            main: hybrid_choices().main,
            ..ModelPreset::default()
        };
        let presets = custom_model_presets(
            &[
                saved("preset_valid123", "Valid", &hybrid_choices()),
                saved("", "Broken", &hybrid_choices()),
                missing_tier,
            ],
            &current.chat,
            &current.modeling_3d,
            None,
        );
        assert_eq!(ids(&presets), ["preset_valid123"]);
        assert_eq!(presets[0].name, "Valid");
        assert!(!presets[0].builtin);
        assert_eq!(presets[0].summary, "Opus · Orchestrator (Neon) · Helium");
    }

    #[test]
    fn presets_from_before_the_chat_tier_use_the_current_chat_model() {
        let older = ModelPreset {
            chat: None,
            ..saved("preset_older123", "Older", &hybrid_choices())
        };
        let presets = custom_model_presets(
            &[older],
            &claude_choices().chat,
            &gemini_choices().modeling_3d,
            None,
        );
        assert_eq!(
            presets[0].choices,
            TierChoices {
                chat: claude_choices().chat,
                ..hybrid_choices()
            }
        );
    }

    #[test]
    fn presets_from_before_the_3d_tier_keep_the_current_choice() {
        let older = ModelPreset {
            modeling_3d: None,
            ..saved("preset_legacy3d", "Legacy", &hybrid_choices())
        };
        let presets = custom_model_presets(
            &[older],
            &claude_choices().chat,
            &gemini_choices().modeling_3d,
            None,
        );
        assert_eq!(
            presets[0].choices,
            TierChoices {
                modeling_3d: gemini_choices().modeling_3d,
                ..hybrid_choices()
            }
        );
    }

    #[test]
    fn creating_trims_names_and_picks_unused_ids() {
        assert_eq!(create_custom_preset(&[], "   ", &claude_choices(), 1), None);
        let first = create_custom_preset(&[], "  Daily Driver  ", &claude_choices(), 1).unwrap();
        let suffix = first.id.strip_prefix("preset_").unwrap();
        assert_eq!(suffix.len(), 8);
        assert!(suffix
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()));
        assert_eq!(first.name, "Daily Driver");

        let second = create_custom_preset(
            std::slice::from_ref(&first),
            "Fast Gemini",
            &gemini_choices(),
            1,
        )
        .unwrap();
        assert_ne!(second.id, first.id);
        assert_eq!(second.main.model, "neon-high");
    }

    #[test]
    fn updating_keeps_the_id_and_name() {
        let initial = [
            saved("preset_11111111", "One", &claude_choices()),
            saved("preset_22222222", "Two", &gemini_choices()),
        ];
        let updated = update_custom_preset(&initial, "preset_11111111", &hybrid_choices());
        assert_eq!(
            updated,
            [
                saved("preset_11111111", "One", &hybrid_choices()),
                initial[1].clone()
            ]
        );
    }

    #[test]
    fn deleting_removes_only_the_matching_preset() {
        let initial = [
            saved("preset_11111111", "One", &claude_choices()),
            saved("preset_22222222", "Two", &gemini_choices()),
        ];
        assert_eq!(
            delete_custom_preset(&initial, "preset_11111111"),
            [initial[1].clone()]
        );
        assert_eq!(delete_custom_preset(&initial, "preset_missing"), initial);
    }

    #[test]
    fn the_settings_patch_covers_every_tier_and_the_writers() {
        let catalog = engine_catalog(&[claude(), agy()]);
        let patch = preset_settings_patch(
            &TierChoices {
                build: choice("claude", "orchestrator:opus-high+helium-high"),
                ..claude_choices()
            },
            &BuildWriters::from([("agy:neon".to_string(), "built-in".to_string())]),
            Some(&catalog),
        );
        assert_eq!(
            Value::Object(patch),
            json!({
                "orchestration_dispatcher_agent": "claude",
                "orchestration_dispatcher_model": "sonnet-low",
                "orchestration_main_agent": "claude",
                "orchestration_main_model": "opus-medium",
                "orchestration_build_agent": "claude",
                "orchestration_build_model": "orchestrator:opus-high+helium-high",
                "orchestration_sub_agent": "claude",
                "orchestration_sub_model": "sonnet-medium",
                "orchestration_chat_agent": "claude",
                "orchestration_chat_model": "sonnet-medium",
                "orchestration_modeling_3d_agent": "claude",
                "orchestration_modeling_3d_model": "opus-medium",
                "orchestration_build_writers": {
                    "agy:neon": "built-in",
                    "claude:opus": "helium-high"
                }
            })
        );
    }
}
