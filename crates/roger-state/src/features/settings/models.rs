use crate::logic::integrations::engine_setup::{
    build_writer_picker, engine_catalog, exclude_agent_from_catalog, fallback_tier_choices,
    pick_tier_effort, pick_tier_model, pick_writer_effort, pick_writer_model, provider_catalog,
    remember_build_writer, saved_tier_choices, tier_settings_patch, BuildWriters, TierCatalog,
    TierId,
};
use crate::logic::integrations::model_presets::{
    builtin_model_presets, create_custom_preset, custom_model_presets, preset_settings_patch,
    update_custom_preset, ResolvedPreset,
};
use crate::logic::integrations::models::{
    build_model_families_for_agent, build_unified_model_families, find_family_for_model,
    resolve_effort_for_model, resolve_model_for_effort, EffortLevel, ModelFamily,
};
use crate::{AppState, BackendEffect};
use roger_core::{FallbackProfile, TierPick};
use roger_protocol::{AppSettings, TierChoice, TierChoices, TierFallbackProfile};
use serde_json::{json, Map, Value};

use super::field;

pub struct ProviderModel {
    pub families: Vec<ModelFamily>,
    pub saved: String,
    pub family: Option<usize>,
    pub effort: Option<EffortLevel>,
}

fn model_key(agent: &str) -> &'static str {
    match agent {
        "claude" => "claude_model",
        _ => "antigravity_model",
    }
}

fn saved_model<'a>(settings: &'a AppSettings, agent: &str) -> &'a str {
    match agent {
        "claude" => settings.claude_model.trim(),
        _ => settings.antigravity_model.trim(),
    }
}

fn effort_named(name: &str) -> Option<EffortLevel> {
    EffortLevel::ALL.into_iter().find(|e| e.as_str() == name)
}

fn tier_named(name: &str) -> Option<TierId> {
    TierId::ALL.into_iter().find(|t| t.as_str() == name)
}

pub fn fallback_key(profile: FallbackProfile) -> Option<&'static str> {
    match profile {
        FallbackProfile::All => None,
        FallbackProfile::ClaudeLimit => Some("fallback_on_claude_limit"),
        FallbackProfile::AntigravityLimit => Some("fallback_on_antigravity_limit"),
    }
}

fn fallback_of(settings: &AppSettings, profile: FallbackProfile) -> Option<&TierFallbackProfile> {
    match profile {
        FallbackProfile::All => None,
        FallbackProfile::ClaudeLimit => Some(&settings.fallback_on_claude_limit),
        FallbackProfile::AntigravityLimit => Some(&settings.fallback_on_antigravity_limit),
    }
}

pub(crate) fn picked(
    pick: &TierPick,
    choices: &TierChoices,
    catalog: &TierCatalog,
    saved_writers: &BuildWriters,
    remembers: bool,
) -> Option<(TierId, TierChoice, Option<BuildWriters>)> {
    let remember = |choice: &TierChoice, from: &BuildWriters| {
        remember_build_writer(choice, from, Some(catalog))
    };
    match pick {
        TierPick::Model { tier, option } => {
            let tier = tier_named(tier)?;
            let current = tier.choice(choices);
            let building = tier == TierId::Build;
            let before = (building && remembers).then(|| remember(current, saved_writers));
            let writers = building.then(|| before.as_ref().unwrap_or(saved_writers));
            let next = pick_tier_model(tier, current, option, catalog, writers)?;
            let after = before.map(|before| remember(&next, &before));
            Some((tier, next, after))
        }
        TierPick::Effort { tier, effort } => {
            let tier = tier_named(tier)?;
            let effort = effort_named(effort)?;
            let next = pick_tier_effort(tier, tier.choice(choices), effort, catalog)?;
            Some((tier, next, None))
        }
        TierPick::WriterModel(option) => {
            let next = pick_writer_model(&choices.build, option, catalog)?;
            let writers = remembers.then(|| remember(&next, saved_writers));
            Some((TierId::Build, next, writers))
        }
        TierPick::WriterEffort(effort) => {
            build_writer_picker(&choices.build, catalog)?;
            let next = pick_writer_effort(&choices.build, effort_named(effort)?, catalog)?;
            let writers = remembers.then(|| remember(&next, saved_writers));
            Some((TierId::Build, next, writers))
        }
    }
}

impl AppState {
    pub fn tier_catalog(&self) -> TierCatalog {
        match &self.features.setup.status {
            Some(status) => engine_catalog(&status.engines),
            None => provider_catalog(&build_unified_model_families(
                self.features.settings.models.as_ref(),
                &self.agents,
                self.features.settings.integrations.as_ref(),
            )),
        }
    }

    pub fn profile_tiers(&self, profile: FallbackProfile) -> (TierCatalog, Option<TierChoices>) {
        let catalog = self.tier_catalog();
        let Some(settings) = &self.settings else {
            return (catalog, None);
        };
        let Some(saved) = fallback_of(settings, profile) else {
            return (catalog, Some(saved_tier_choices(settings)));
        };
        let defaults = self.features.settings.provider_limits.as_ref();
        let (limited, defaults) = match profile {
            FallbackProfile::ClaudeLimit => (
                "claude",
                defaults.and_then(|l| l.defaults.claude_limit.as_ref()),
            ),
            _ => (
                "agy",
                defaults.and_then(|l| l.defaults.antigravity_limit.as_ref()),
            ),
        };
        let catalog = exclude_agent_from_catalog(&catalog, limited);
        let choices = fallback_tier_choices(saved, defaults, catalog.engines.as_deref());
        (catalog, choices)
    }

    pub fn fallback_customized(&self, profile: FallbackProfile) -> bool {
        let settings = self.settings.as_ref();
        let saved = settings.and_then(|s| fallback_of(s, profile));
        saved.is_some_and(|saved| *saved != TierFallbackProfile::default())
    }

    pub fn model_presets(&self, chat: &TierChoice, modeling: &TierChoice) -> Vec<ResolvedPreset> {
        let engines = self.features.setup.status.as_ref();
        let engines = engines.map(|status| status.engines.as_slice());
        let models = self.features.settings.models.as_ref();
        let mut presets = builtin_model_presets(engines, models);
        if let Some(settings) = &self.settings {
            presets.extend(custom_model_presets(
                &settings.model_presets,
                chat,
                modeling,
                models,
            ));
        }
        presets
    }

    pub fn provider_model(&self, agent: &str) -> ProviderModel {
        let families = build_model_families_for_agent(
            agent,
            self.features.settings.models.as_ref(),
            &self.agents,
        );
        let saved = self
            .settings
            .as_ref()
            .map_or("", |s| saved_model(s, agent))
            .to_string();
        let found = find_family_for_model(&saved, &families, Some(agent));
        let effort = resolve_effort_for_model(&saved, found, EffortLevel::Medium).map(|v| v.id);
        let family = found.and_then(|found| families.iter().position(|f| f.key == found.key));
        ProviderModel {
            families,
            saved,
            family,
            effort,
        }
    }

    fn patch_model(&mut self, agent: &str, model: String) -> Option<BackendEffect> {
        let settings = self.settings.as_ref()?;
        if saved_model(settings, agent) == model {
            return None;
        }
        let patch = Map::from_iter([(model_key(agent).to_string(), Value::from(model))]);
        self.patch_settings(Value::Object(patch))
    }

    pub(super) fn pick_model_family(&mut self, agent: &str, key: &str) -> Option<BackendEffect> {
        let current = self.provider_model(agent);
        let family = current.families.iter().find(|f| f.key == key)?;
        let model = resolve_model_for_effort(family, current.effort.unwrap_or_default());
        self.patch_model(agent, model)
    }

    pub(super) fn pick_model_effort(&mut self, agent: &str, effort: &str) -> Option<BackendEffect> {
        let current = self.provider_model(agent);
        let family = current.families.get(current.family?)?;
        let model = resolve_model_for_effort(family, effort_named(effort)?);
        self.patch_model(agent, model)
    }

    pub(super) fn pick_tier(
        &mut self,
        profile: FallbackProfile,
        pick: &TierPick,
    ) -> Option<BackendEffect> {
        let (catalog, choices) = self.profile_tiers(profile);
        let choices = choices?;
        let settings = self.settings.as_ref()?;
        let remembers = profile == FallbackProfile::All;
        let writers = &settings.orchestration_build_writers;
        let (tier, next, writers) = picked(pick, &choices, &catalog, writers, remembers)?;
        let patch = match fallback_key(profile) {
            None => {
                let mut patch = tier_settings_patch(tier, &next);
                if let Some(writers) = writers {
                    patch.insert("orchestration_build_writers".to_string(), json!(writers));
                }
                patch
            }
            Some(key) => {
                if next == *tier.choice(&choices) {
                    return None;
                }
                let mut saved = json!(fallback_of(settings, profile)?);
                saved[tier.as_str()] = json!(next);
                Map::from_iter([(key.to_string(), saved)])
            }
        };
        self.patch_settings(Value::Object(patch))
    }

    pub(super) fn reset_fallback(&mut self, profile: FallbackProfile) -> Option<BackendEffect> {
        let key = fallback_key(profile)?;
        let patch = Map::from_iter([(key.to_string(), json!({}))]);
        self.patch_settings(Value::Object(patch))
    }

    pub(super) fn apply_preset(&mut self, id: &str) -> Option<BackendEffect> {
        let catalog = self.tier_catalog();
        let settings = self.settings.as_ref()?;
        let saved = saved_tier_choices(settings);
        let presets = self.model_presets(&saved.chat, &saved.modeling_3d);
        let preset = presets.into_iter().find(|p| p.id == id)?;
        let writers = &settings.orchestration_build_writers;
        let patch = preset_settings_patch(&preset.choices, writers, Some(&catalog));
        self.features.settings.draft.selected_preset = (!preset.builtin).then_some(preset.id);
        self.patch_settings(Value::Object(patch))
    }

    fn preset_choices(&self) -> Option<TierChoices> {
        if self.setup_open {
            return self.setup_choices();
        }
        self.settings.as_ref().map(saved_tier_choices)
    }

    pub(super) fn save_preset(&mut self) -> Option<BackendEffect> {
        let choices = self.preset_choices()?;
        let settings = self.settings.as_ref()?;
        let preset = create_custom_preset(
            &settings.model_presets,
            self.field_text(field::PRESET_NAME),
            &choices,
            u64::try_from(self.now_ms).unwrap_or_default(),
        )?;
        let mut presets = settings.model_presets.clone();
        self.features.settings.draft.selected_preset = Some(preset.id.clone());
        self.features.settings.draft.naming_preset = false;
        presets.push(preset);
        self.clear_field(field::PRESET_NAME);
        self.patch_settings(json!({ "model_presets": presets }))
    }

    pub(super) fn update_preset(&mut self, id: &str) -> Option<BackendEffect> {
        let choices = self.preset_choices()?;
        let settings = self.settings.as_ref()?;
        let presets = update_custom_preset(&settings.model_presets, id, &choices);
        self.patch_settings(json!({ "model_presets": presets }))
    }
}
