use super::build_team::{ANTIGRAVITY_AGENT, CLAUDE_AGENT};
use super::models::{
    build_model_families_for_agent, find_family_for_model, format_task_model_label,
    group_options_into_families, is_claude_family, parse_model_effort, resolve_effort_for_model,
    resolve_model_for_effort, EffortLevel, ModelFamily,
};
use super::text::{contains_any_word, non_empty};
use roger_protocol::{
    builtin_preset_binding, AppSettings, IntegrationsModelsResponse, ProviderModelOption,
    ProviderModelsGroup, RoutingSlot, SetupEngine, SetupEngineState, SetupStatus, TierChoice,
    TierChoices, TierFallbackProfile,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TierId {
    Dispatch,
    Easy,
    Medium,
    Hard,
    Hardest,
    #[serde(rename = "3d_build")]
    Build3d,
    #[serde(rename = "3d_design")]
    Design3d,
    Chat,
    ChatFast,
    Define,
}

struct TierDefaults {
    agent: &'static str,
    model: &'static str,
    effort: EffortLevel,
}

fn effort_from_str(raw: Option<&str>) -> EffortLevel {
    match raw {
        Some("minimal") => EffortLevel::Minimal,
        Some("low") => EffortLevel::Low,
        Some("medium") => EffortLevel::Medium,
        Some("high") => EffortLevel::High,
        Some("xhigh") => EffortLevel::Xhigh,
        Some("max") => EffortLevel::Max,
        _ => EffortLevel::Medium,
    }
}

impl TierId {
    pub const ALL: [Self; 10] = [
        Self::Dispatch,
        Self::Easy,
        Self::Medium,
        Self::Hard,
        Self::Hardest,
        Self::Build3d,
        Self::Design3d,
        Self::Chat,
        Self::ChatFast,
        Self::Define,
    ];

    pub fn as_str(self) -> &'static str {
        self.to_routing_slot().as_str()
    }

    pub fn label(self) -> &'static str {
        self.to_routing_slot().label()
    }

    pub fn to_routing_slot(self) -> RoutingSlot {
        match self {
            Self::Dispatch => RoutingSlot::Dispatch,
            Self::Easy => RoutingSlot::Easy,
            Self::Medium => RoutingSlot::Medium,
            Self::Hard => RoutingSlot::Hard,
            Self::Hardest => RoutingSlot::Hardest,
            Self::Build3d => RoutingSlot::Build3d,
            Self::Design3d => RoutingSlot::Design3d,
            Self::Chat => RoutingSlot::Chat,
            Self::ChatFast => RoutingSlot::ChatFast,
            Self::Define => RoutingSlot::Define,
        }
    }

    pub fn from_routing_slot(slot: RoutingSlot) -> Self {
        match slot {
            RoutingSlot::Dispatch => Self::Dispatch,
            RoutingSlot::Easy => Self::Easy,
            RoutingSlot::Medium => Self::Medium,
            RoutingSlot::Hard => Self::Hard,
            RoutingSlot::Hardest => Self::Hardest,
            RoutingSlot::Build3d => Self::Build3d,
            RoutingSlot::Design3d => Self::Design3d,
            RoutingSlot::Chat => Self::Chat,
            RoutingSlot::ChatFast => Self::ChatFast,
            RoutingSlot::Define => Self::Define,
        }
    }

    fn defaults(self) -> TierDefaults {
        let binding = builtin_preset_binding("builtin:hybrid", self.to_routing_slot());
        TierDefaults {
            agent: binding.agent,
            model: binding.model,
            effort: effort_from_str(binding.effort),
        }
    }

    pub fn choice(self, choices: &TierChoices) -> &TierChoice {
        match self {
            Self::Dispatch => &choices.dispatch,
            Self::Easy => &choices.easy,
            Self::Medium => &choices.medium,
            Self::Hard => &choices.hard,
            Self::Hardest => &choices.hardest,
            Self::Build3d => &choices.build_3d,
            Self::Design3d => &choices.design_3d,
            Self::Chat => &choices.chat,
            Self::ChatFast => &choices.chat_fast,
            Self::Define => &choices.define,
        }
    }

    fn fallback(self, profile: &TierFallbackProfile) -> Option<&TierChoice> {
        match self {
            Self::Dispatch => &profile.dispatch,
            Self::Easy => &profile.easy,
            Self::Medium => &profile.medium,
            Self::Hard => &profile.hard,
            Self::Hardest => &profile.hardest,
            Self::Build3d => &profile.build_3d,
            Self::Design3d => &profile.design_3d,
            Self::Chat => &profile.chat,
            Self::ChatFast => &profile.chat_fast,
            Self::Define => &profile.define,
        }
        .as_ref()
    }

    fn saved(self, settings: &AppSettings) -> (&str, &str) {
        match self {
            Self::Dispatch => (
                &settings.orchestration_dispatch_agent,
                &settings.orchestration_dispatch_model,
            ),
            Self::Easy => (
                &settings.orchestration_easy_agent,
                &settings.orchestration_easy_model,
            ),
            Self::Medium => (
                &settings.orchestration_medium_agent,
                &settings.orchestration_medium_model,
            ),
            Self::Hard => (
                &settings.orchestration_hard_agent,
                &settings.orchestration_hard_model,
            ),
            Self::Hardest => (
                &settings.orchestration_hardest_agent,
                &settings.orchestration_hardest_model,
            ),
            Self::Build3d => (
                &settings.orchestration_3d_build_agent,
                &settings.orchestration_3d_build_model,
            ),
            Self::Design3d => (
                &settings.orchestration_3d_design_agent,
                &settings.orchestration_3d_design_model,
            ),
            Self::Chat => (
                &settings.orchestration_chat_agent,
                &settings.orchestration_chat_model,
            ),
            Self::ChatFast => (
                &settings.orchestration_chat_fast_agent,
                &settings.orchestration_chat_fast_model,
            ),
            Self::Define => (
                &settings.orchestration_define_agent,
                &settings.orchestration_define_model,
            ),
        }
    }
}

pub fn tier_choices(mut pick: impl FnMut(TierId) -> TierChoice) -> TierChoices {
    TierChoices {
        dispatch: pick(TierId::Dispatch),
        easy: pick(TierId::Easy),
        medium: pick(TierId::Medium),
        hard: pick(TierId::Hard),
        hardest: pick(TierId::Hardest),
        build_3d: pick(TierId::Build3d),
        design_3d: pick(TierId::Design3d),
        chat: pick(TierId::Chat),
        chat_fast: pick(TierId::ChatFast),
        define: pick(TierId::Define),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PerTier<T>([T; 10]);

impl<T> PerTier<T> {
    pub fn new(pick: impl FnMut(TierId) -> T) -> Self {
        Self(TierId::ALL.map(pick))
    }

    pub fn get(&self, tier: TierId) -> &T {
        &self.0[tier as usize]
    }

    pub fn iter(&self) -> impl Iterator<Item = (TierId, &T)> {
        TierId::ALL.into_iter().zip(&self.0)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TierSelection {
    pub choice: TierChoice,
    pub changed: bool,
}

pub type TierSelections = PerTier<TierSelection>;

fn tier_choice(agent: impl Into<String>, model: impl Into<String>) -> TierChoice {
    TierChoice {
        agent: agent.into(),
        model: model.into(),
    }
}

pub fn needs_setup(error_text: &str) -> bool {
    error_text.trim().ends_with(roger_protocol::OPEN_SETUP_SUFFIX)
}

pub fn saved_tier_choices(settings: &AppSettings) -> TierChoices {
    tier_choices(|tier| {
        let (agent, model) = tier.saved(settings);
        let defaults = tier.defaults();
        tier_choice(
            non_empty(agent).unwrap_or(defaults.agent),
            non_empty(model).unwrap_or(defaults.model),
        )
    })
}

pub fn tier_settings_patch(tier: TierId, choice: &TierChoice) -> Map<String, Value> {
    let key = |field: &str| format!("orchestration_{}_{field}", tier.as_str());
    Map::from_iter([
        (key("agent"), Value::from(choice.agent.as_str())),
        (key("model"), Value::from(choice.model.as_str())),
    ])
}

fn is_ready(engine: &SetupEngine) -> bool {
    engine.state == SetupEngineState::Ready
}

pub fn ready_engines(engines: &[SetupEngine]) -> Vec<&SetupEngine> {
    let mut ready: Vec<_> = engines.iter().filter(|engine| is_ready(engine)).collect();
    ready.sort_by_key(|engine| match engine.id.as_str() {
        CLAUDE_AGENT => 0,
        ANTIGRAVITY_AGENT => 1,
        _ => 2,
    });
    ready
}

fn is_ready_agent(agent: &str, engines: &[SetupEngine]) -> bool {
    engines
        .iter()
        .any(|engine| engine.id == agent && is_ready(engine))
}

pub fn missing_agent<'a>(
    _tier: TierId,
    choice: &'a TierChoice,
    engines: &[SetupEngine],
) -> Option<&'a str> {
    (!is_ready_agent(&choice.agent, engines)).then_some(&choice.agent)
}

fn engine_families(engine: &SetupEngine) -> Vec<ModelFamily> {
    if engine.id == CLAUDE_AGENT || engine.id == ANTIGRAVITY_AGENT {
        let group = ProviderModelsGroup {
            available: true,
            models: engine.models.clone(),
            ..ProviderModelsGroup::default()
        };
        let live = IntegrationsModelsResponse {
            antigravity: group.clone(),
            claude_code: group,
            ..IntegrationsModelsResponse::default()
        };
        let mut families = build_model_families_for_agent(&engine.id, Some(&live), &[]);
        if engine.id == ANTIGRAVITY_AGENT {
            families.retain(|family| !is_claude_family(family));
        }
        return families;
    }
    let live = group_options_into_families(&engine.models, Some(&engine.id));
    if !live.is_empty() {
        return live;
    }
    let default_model = non_empty(&engine.default_model);
    group_options_into_families(
        &[ProviderModelOption {
            id: default_model.unwrap_or("default").to_string(),
            name: default_model
                .map_or_else(|| format!("{} default model", engine.name), str::to_string),
            provider: engine.id.clone(),
            is_default: false,
        }],
        Some(&engine.id),
    )
}

pub fn build_engine_families(engines: &[SetupEngine]) -> Vec<ModelFamily> {
    ready_engines(engines)
        .into_iter()
        .flat_map(engine_families)
        .collect()
}

pub fn tier_options(engines: &[SetupEngine]) -> PerTier<Vec<ModelFamily>> {
    let all = build_engine_families(engines);
    PerTier::new(|_| all.clone())
}

pub fn default_model_for_engine(engine: &SetupEngine, effort: EffortLevel) -> String {
    let default_model = non_empty(&engine.default_model);
    if let (false, Some(model)) = (engine.builtin, default_model) {
        return model.to_string();
    }
    let families = engine_families(engine);
    default_model
        .and_then(|model| find_family_for_model(model, &families, None))
        .or_else(|| families.iter().find(|family| family.is_default))
        .or(families.first())
        .map_or_else(
            || engine.default_model.clone(),
            |family| resolve_model_for_effort(family, effort),
        )
}

fn is_named(family: &ModelFamily, words: &[&str]) -> bool {
    contains_any_word(
        &format!("{} {}", family.label, family.fallback_model_id),
        words,
    )
}

pub fn match_live_model_for_binding(
    preset_id: &str,
    tier: TierId,
    engine: &SetupEngine,
) -> String {
    let binding = builtin_preset_binding(preset_id, tier.to_routing_slot());
    let fallback_effort = effort_from_str(binding.effort);
    if engine.id != CLAUDE_AGENT && engine.id != ANTIGRAVITY_AGENT {
        return default_model_for_engine(engine, fallback_effort);
    }
    let families = engine_families(engine);
    if let Some(family) = families
        .iter()
        .find(|family| is_named(family, &[binding.family_word]))
    {
        return match binding.effort {
            Some(effort_str) => resolve_model_for_effort(family, effort_from_str(Some(effort_str))),
            None => binding.model.to_string(),
        };
    }
    if binding.effort.is_none() && engine.id == CLAUDE_AGENT {
        return binding.model.to_string();
    }
    default_model_for_engine(engine, fallback_effort)
}

pub fn recommended_model(tier: TierId, engine: &SetupEngine) -> String {
    let preset_id = if engine.id == CLAUDE_AGENT {
        "builtin:claude"
    } else {
        "builtin:gemini"
    };
    match_live_model_for_binding(preset_id, tier, engine)
}

pub fn recommended_selections(
    saved: &TierChoices,
    engines: &[SetupEngine],
) -> Option<TierSelections> {
    let ready = ready_engines(engines);
    let preferred = *ready.first()?;
    let claude = ready.iter().find(|engine| engine.id == CLAUDE_AGENT).copied();
    let agy = ready
        .iter()
        .find(|engine| engine.id == ANTIGRAVITY_AGENT)
        .copied();
    Some(PerTier::new(|tier| {
        let choice = if let (Some(claude), Some(agy)) = (claude, agy) {
            let binding = builtin_preset_binding("builtin:hybrid", tier.to_routing_slot());
            let engine = if binding.agent == CLAUDE_AGENT {
                claude
            } else {
                agy
            };
            tier_choice(
                engine.id.as_str(),
                match_live_model_for_binding("builtin:hybrid", tier, engine),
            )
        } else {
            tier_choice(preferred.id.as_str(), recommended_model(tier, preferred))
        };
        TierSelection {
            changed: tier.choice(saved) != &choice,
            choice,
        }
    }))
}

pub fn initial_selections(
    saved: &TierChoices,
    engines: &[SetupEngine],
    draft: Option<&TierSelections>,
) -> Option<TierSelections> {
    let recommended = recommended_selections(saved, engines)?;
    Some(PerTier::new(|tier| {
        let runs = |choice: &TierChoice| missing_agent(tier, choice, engines).is_none();
        if let Some(row) = draft.map(|d| d.get(tier)).filter(|row| runs(&row.choice)) {
            return row.clone();
        }
        let saved = tier.choice(saved);
        if runs(saved) {
            return TierSelection {
                choice: saved.clone(),
                changed: false,
            };
        }
        recommended.get(tier).clone()
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupLaunchAction {
    None,
    Complete,
    Open,
}

pub struct SetupLaunchInput<'a> {
    pub completed_at: &'a str,
    pub seen_flag: bool,
    pub has_history: bool,
    pub status: Option<&'a SetupStatus>,
    pub saved: &'a TierChoices,
}

pub fn decide_setup_launch(input: &SetupLaunchInput) -> SetupLaunchAction {
    if !input.completed_at.is_empty() {
        return SetupLaunchAction::None;
    }
    let existing_user = input.seen_flag || input.has_history;
    let runnable = input.status.is_some_and(|status| {
        status.ready
            && TierId::ALL.iter().all(|&tier| {
                missing_agent(tier, tier.choice(input.saved), &status.engines).is_none()
            })
    });
    if existing_user && runnable {
        SetupLaunchAction::Complete
    } else {
        SetupLaunchAction::Open
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TierCatalog {
    pub options: PerTier<Vec<ModelFamily>>,
    pub engines: Option<Vec<SetupEngine>>,
}

pub fn engine_catalog(engines: &[SetupEngine]) -> TierCatalog {
    TierCatalog {
        options: tier_options(engines),
        engines: Some(engines.to_vec()),
    }
}

pub fn provider_catalog(families: &[ModelFamily]) -> TierCatalog {
    TierCatalog {
        options: PerTier::new(|_| families.to_vec()),
        engines: None,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PickerOption {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}

impl PickerOption {
    fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            description: None,
        }
    }

    fn described(self, description: impl Into<String>) -> Self {
        Self {
            description: Some(description.into()),
            ..self
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TierPicker {
    pub options: Vec<PickerOption>,
    pub value: String,
    pub efforts: Vec<EffortLevel>,
    pub effort: Option<EffortLevel>,
    pub ready: bool,
}

fn family_agent(family: &ModelFamily) -> &str {
    family.agent_id.as_deref().unwrap_or(ANTIGRAVITY_AGENT)
}

fn family_id(family: &ModelFamily) -> String {
    format!("{}:{}", family_agent(family), family.key)
}

fn find_exact_family<'a>(
    model: &str,
    families: impl IntoIterator<Item = &'a ModelFamily>,
) -> Option<&'a ModelFamily> {
    find_family_for_model(model, families, None).filter(|family| {
        let name = parse_model_effort(model).base_name;
        family.fallback_model_id == model
            || family.supported_efforts.iter().any(|v| v.model_id == model)
            || !name.bytes().any(|b| b.is_ascii_digit())
            || name == family.label
    })
}

fn choice_family<'a>(
    tier: TierId,
    choice: &TierChoice,
    catalog: &'a TierCatalog,
) -> Option<&'a ModelFamily> {
    let options = catalog.options.get(tier);
    let Some(engines) = &catalog.engines else {
        return find_family_for_model(&choice.model, options, Some(&choice.agent))
            .or(options.first());
    };
    if !is_ready_agent(&choice.agent, engines) {
        return None;
    }
    find_exact_family(
        &choice.model,
        options
            .iter()
            .filter(|family| family.agent_id.as_deref() == Some(choice.agent.as_str())),
    )
}

fn effort_ids(family: &ModelFamily) -> Vec<EffortLevel> {
    family.supported_efforts.iter().map(|v| v.id).collect()
}

fn saved_option(agent: &str, model: &str) -> PickerOption {
    let label = format_task_model_label(model, None);
    PickerOption::new(
        format!("saved:{agent}:{model}"),
        non_empty(&label).unwrap_or(model),
    )
}

pub fn build_tier_picker(tier: TierId, choice: &TierChoice, catalog: &TierCatalog) -> TierPicker {
    let engines = catalog.engines.as_deref();
    let family = choice_family(tier, choice, catalog);
    let mut options: Vec<PickerOption> = catalog
        .options
        .get(tier)
        .iter()
        .map(|family| {
            let option = PickerOption::new(family_id(family), family.label.as_str());
            let added = engines
                .and_then(|engines| {
                    engines
                        .iter()
                        .find(|engine| Some(&engine.id) == family.agent_id.as_ref())
                })
                .filter(|engine| !engine.builtin);
            match added {
                Some(engine) => option.described(engine.name.as_str()),
                None => option,
            }
        })
        .collect();
    let value = match family {
        Some(family) => family_id(family),
        None => {
            options.insert(0, saved_option(&choice.agent, &choice.model));
            options[0].id.clone()
        }
    };
    let effort = resolve_effort_for_model(&choice.model, family, tier.defaults().effort);
    TierPicker {
        options,
        value,
        efforts: family
            .filter(|_| effort.is_some())
            .map(effort_ids)
            .unwrap_or_default(),
        effort: effort.map(|variant| variant.id),
        ready: engines.is_none_or(|engines| missing_agent(tier, choice, engines).is_none()),
    }
}

pub fn pick_tier_model(
    tier: TierId,
    choice: &TierChoice,
    option_id: &str,
    catalog: &TierCatalog,
) -> Option<TierChoice> {
    let family = catalog
        .options
        .get(tier)
        .iter()
        .find(|family| family_id(family) == option_id)?;
    let previous = choice_family(tier, choice, catalog);
    let effort = resolve_effort_for_model(&choice.model, previous, tier.defaults().effort)
        .map(|variant| variant.id)
        .or_else(|| parse_model_effort(&choice.model).effort)
        .unwrap_or(tier.defaults().effort);
    Some(tier_choice(
        family_agent(family),
        resolve_model_for_effort(family, effort),
    ))
}

pub fn pick_tier_effort(
    tier: TierId,
    choice: &TierChoice,
    effort: EffortLevel,
    catalog: &TierCatalog,
) -> Option<TierChoice> {
    let family = choice_family(tier, choice, catalog)?;
    let variant = family.supported_efforts.iter().find(|v| v.id == effort)?;
    Some(tier_choice(family_agent(family), variant.model_id.as_str()))
}

pub fn exclude_agent_from_catalog(catalog: &TierCatalog, agent_id: &str) -> TierCatalog {
    TierCatalog {
        options: PerTier::new(|tier| {
            catalog
                .options
                .get(tier)
                .iter()
                .filter(|family| family_agent(family) != agent_id)
                .cloned()
                .collect()
        }),
        engines: catalog.engines.as_ref().map(|engines| {
            engines
                .iter()
                .filter(|engine| engine.id != agent_id)
                .cloned()
                .collect()
        }),
    }
}

pub fn fallback_tier_choices(
    profile: &TierFallbackProfile,
    defaults: Option<&TierChoices>,
    engines: Option<&[SetupEngine]>,
) -> Option<TierChoices> {
    let defaults = defaults?;
    Some(tier_choices(|tier| {
        tier.fallback(profile)
            .filter(|choice| {
                engines.is_none_or(|engines| missing_agent(tier, choice, engines).is_none())
            })
            .unwrap_or(tier.choice(defaults))
            .clone()
    }))
}
