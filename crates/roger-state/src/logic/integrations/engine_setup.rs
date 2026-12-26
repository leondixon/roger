use super::build_team::{
    agent_for_model, encode_build_team, parse_build_team, ANTIGRAVITY_AGENT, CLAUDE_AGENT,
};
use super::models::{
    build_model_families_for_agent, find_family_for_model, format_task_model_label,
    group_options_into_families, is_claude_family, is_orchestrator_capable_family,
    parse_model_effort, resolve_effort_for_model, resolve_model_for_effort, EffortLevel,
    ModelFamily, DEFAULT_STAGE2_BUILD_AGENT, DEFAULT_STAGE2_BUILD_MODEL,
    STAGE2_ORCHESTRATOR_NEON_MODEL,
};
use super::text::{contains_any_word, contains_between_letters, contains_word, non_empty, slugify};
use roger_protocol::{
    AppSettings, IntegrationsModelsResponse, ProviderModelOption, ProviderModelsGroup, SetupEngine,
    SetupEngineState, SetupStatus, TierChoice, TierChoices, TierFallbackProfile,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};

pub type BuildWriters = BTreeMap<String, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TierId {
    Dispatcher,
    Main,
    Build,
    Sub,
    Chat,
    #[serde(rename = "modeling_3d")]
    Modeling3d,
}

struct TierDefaults {
    agent: &'static str,
    model: &'static str,
    effort: EffortLevel,
}

impl TierId {
    pub const ALL: [Self; 6] = [
        Self::Dispatcher,
        Self::Main,
        Self::Build,
        Self::Sub,
        Self::Chat,
        Self::Modeling3d,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dispatcher => "dispatcher",
            Self::Main => "main",
            Self::Build => "build",
            Self::Sub => "sub",
            Self::Chat => "chat",
            Self::Modeling3d => "modeling_3d",
        }
    }

    fn defaults(self) -> TierDefaults {
        let (agent, model, effort) = match self {
            Self::Dispatcher => (CLAUDE_AGENT, "sonnet-low", EffortLevel::Low),
            Self::Main => (CLAUDE_AGENT, "opus-high", EffortLevel::High),
            Self::Build => (
                DEFAULT_STAGE2_BUILD_AGENT,
                DEFAULT_STAGE2_BUILD_MODEL,
                EffortLevel::High,
            ),
            Self::Sub => (CLAUDE_AGENT, "sonnet-medium", EffortLevel::Medium),
            Self::Chat => (ANTIGRAVITY_AGENT, "gemini-4-helium-high", EffortLevel::High),
            Self::Modeling3d => (CLAUDE_AGENT, "opus-medium", EffortLevel::Medium),
        };
        TierDefaults {
            agent,
            model,
            effort,
        }
    }

    pub fn choice(self, choices: &TierChoices) -> &TierChoice {
        match self {
            Self::Dispatcher => &choices.dispatcher,
            Self::Main => &choices.main,
            Self::Build => &choices.build,
            Self::Sub => &choices.sub,
            Self::Chat => &choices.chat,
            Self::Modeling3d => &choices.modeling_3d,
        }
    }

    fn fallback(self, profile: &TierFallbackProfile) -> Option<&TierChoice> {
        match self {
            Self::Dispatcher => &profile.dispatcher,
            Self::Main => &profile.main,
            Self::Build => &profile.build,
            Self::Sub => &profile.sub,
            Self::Chat => &profile.chat,
            Self::Modeling3d => &profile.modeling_3d,
        }
        .as_ref()
    }

    fn saved(self, settings: &AppSettings) -> (&str, &str) {
        match self {
            Self::Dispatcher => (
                &settings.orchestration_dispatcher_agent,
                &settings.orchestration_dispatcher_model,
            ),
            Self::Main => (
                &settings.orchestration_main_agent,
                &settings.orchestration_main_model,
            ),
            Self::Build => (
                &settings.orchestration_build_agent,
                &settings.orchestration_build_model,
            ),
            Self::Sub => (
                &settings.orchestration_sub_agent,
                &settings.orchestration_sub_model,
            ),
            Self::Chat => (
                &settings.orchestration_chat_agent,
                &settings.orchestration_chat_model,
            ),
            Self::Modeling3d => (
                &settings.orchestration_modeling_3d_agent,
                &settings.orchestration_modeling_3d_model,
            ),
        }
    }
}

pub fn tier_choices(mut pick: impl FnMut(TierId) -> TierChoice) -> TierChoices {
    TierChoices {
        dispatcher: pick(TierId::Dispatcher),
        main: pick(TierId::Main),
        build: pick(TierId::Build),
        sub: pick(TierId::Sub),
        chat: pick(TierId::Chat),
        modeling_3d: pick(TierId::Modeling3d),
    }
}

/// One value for each tier, in `TierId::ALL` order.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PerTier<T>([T; 6]);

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
    /// Roger replaced the saved choice for this tier.
    pub changed: bool,
}

pub type TierSelections = PerTier<TierSelection>;

fn tier_choice(agent: impl Into<String>, model: impl Into<String>) -> TierChoice {
    TierChoice {
        agent: agent.into(),
        model: model.into(),
    }
}

/// Engine failures that the setup window can fix all end with the same sentence.
pub fn needs_setup(error_text: &str) -> bool {
    error_text.trim().ends_with("Open setup to fix it.")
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

/// Ready engines, preferred first: Claude, then Gemini, then added agents as listed.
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

fn team_writer(choice: &TierChoice) -> Option<String> {
    parse_build_team(&choice.model).map(|team| team.writer)
}

pub fn missing_agent<'a>(
    tier: TierId,
    choice: &'a TierChoice,
    engines: &[SetupEngine],
) -> Option<&'a str> {
    if !is_ready_agent(&choice.agent, engines) {
        return Some(&choice.agent);
    }
    if tier != TierId::Build {
        return None;
    }
    let agent = agent_for_model(&team_writer(choice)?);
    (!is_ready_agent(agent, engines)).then_some(agent)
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
        // why: Model switching sends every Claude model to Claude Code, so Gemini's copies can't be picked.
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

const NEON_FAMILY_KEY: &str = "orchestrator-neon";

fn neon_orchestrator_family(model_id: &str) -> ModelFamily {
    ModelFamily {
        key: NEON_FAMILY_KEY.to_string(),
        label: "Orchestrator (Neon)".to_string(),
        agent_id: Some(ANTIGRAVITY_AGENT.to_string()),
        fallback_model_id: model_id.to_string(),
        ..ModelFamily::default()
    }
}

pub fn tier_options(engines: &[SetupEngine]) -> PerTier<Vec<ModelFamily>> {
    let ready = ready_engines(engines);
    let all = build_engine_families(engines);
    let added: HashSet<&str> = ready
        .iter()
        .filter(|engine| !engine.builtin)
        .map(|engine| engine.id.as_str())
        .collect();
    let neon = ready
        .iter()
        .find(|engine| engine.id == ANTIGRAVITY_AGENT)
        .and_then(|engine| engine.orchestrator_model.as_deref())
        .and_then(non_empty);
    PerTier::new(|tier| match tier {
        TierId::Main => all
            .iter()
            .filter(|family| {
                is_orchestrator_capable_family(family)
                    || added.contains(family.agent_id.as_deref().unwrap_or_default())
            })
            .cloned()
            .collect(),
        TierId::Build => neon
            .map(neon_orchestrator_family)
            .into_iter()
            .chain(all.iter().cloned())
            .collect(),
        _ => all.clone(),
    })
}

/// The model a ready engine starts with on its own, at the wanted effort where it has effort levels.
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

fn recommendation(is_claude: bool, tier: TierId) -> (&'static str, EffortLevel) {
    use EffortLevel::{High, Low, Medium};
    match (is_claude, tier) {
        (true, TierId::Dispatcher) => ("sonnet", Low),
        (true, TierId::Main | TierId::Build) => ("opus", High),
        (true, TierId::Sub | TierId::Chat) => ("sonnet", Medium),
        (true, TierId::Modeling3d) => ("opus", Medium),
        (false, TierId::Dispatcher) => ("helium", Medium),
        (false, TierId::Main | TierId::Build | TierId::Modeling3d) => ("neon", High),
        (false, TierId::Sub | TierId::Chat) => ("helium", High),
    }
}

fn is_named(family: &ModelFamily, words: &[&str]) -> bool {
    contains_any_word(
        &format!("{} {}", family.label, family.fallback_model_id),
        words,
    )
}

pub fn recommended_model(tier: TierId, engine: &SetupEngine) -> String {
    let fallback_effort = tier.defaults().effort;
    let is_claude = engine.id == CLAUDE_AGENT;
    if !is_claude && engine.id != ANTIGRAVITY_AGENT {
        return default_model_for_engine(engine, fallback_effort);
    }
    if tier == TierId::Build {
        if !is_claude {
            return engine
                .orchestrator_model
                .as_deref()
                .and_then(non_empty)
                .map_or_else(
                    || default_model_for_engine(engine, fallback_effort),
                    str::to_string,
                );
        }
        let families = engine_families(engine);
        let Some(opus) = families.iter().find(|f| contains_word(&f.label, "opus")) else {
            return default_model_for_engine(engine, fallback_effort);
        };
        let effort = parse_model_effort(&resolve_model_for_effort(opus, fallback_effort))
            .effort
            .unwrap_or(fallback_effort);
        return encode_build_team(&format!("opus-{}", effort.as_str()), "sonnet-high");
    }
    let (word, effort) = recommendation(is_claude, tier);
    engine_families(engine)
        .iter()
        .find(|family| is_named(family, &[word]))
        .map_or_else(
            || default_model_for_engine(engine, effort),
            |family| resolve_model_for_effort(family, effort),
        )
}

/// Recommended choices from the preferred ready engine, or `None` when none is ready.
pub fn recommended_selections(
    saved: &TierChoices,
    engines: &[SetupEngine],
) -> Option<TierSelections> {
    let ready = ready_engines(engines);
    let preferred = *ready.first()?;
    let writing_engine = ready
        .iter()
        .find(|engine| engine.id == ANTIGRAVITY_AGENT)
        .copied()
        .unwrap_or(preferred);
    Some(PerTier::new(|tier| {
        let engine = if tier == TierId::Chat {
            writing_engine
        } else {
            preferred
        };
        let choice = tier_choice(engine.id.as_str(), recommended_model(tier, engine));
        TierSelection {
            changed: tier.choice(saved) != &choice,
            choice,
        }
    }))
}

/// What the model step shows: a draft row while its engine stays ready, otherwise the saved choice
/// if it can run, otherwise the recommendation.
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
    /// `None` until engine status has loaded: every agent counts as ready and an unmatched model
    /// shows the first option.
    pub engines: Option<Vec<SetupEngine>>,
}

impl TierCatalog {
    fn runs(&self, agent: &str) -> bool {
        self.engines
            .as_deref()
            .is_none_or(|engines| is_ready_agent(agent, engines))
    }
}

pub fn engine_catalog(engines: &[SetupEngine]) -> TierCatalog {
    TierCatalog {
        options: tier_options(engines),
        engines: Some(engines.to_vec()),
    }
}

pub fn provider_catalog(families: &[ModelFamily]) -> TierCatalog {
    TierCatalog {
        options: PerTier::new(|tier| match tier {
            TierId::Main => families
                .iter()
                .filter(|family| is_orchestrator_capable_family(family))
                .cloned()
                .collect(),
            TierId::Build => families
                .iter()
                .cloned()
                .chain([neon_orchestrator_family(STAGE2_ORCHESTRATOR_NEON_MODEL)])
                .collect(),
            _ => families.to_vec(),
        }),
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
    /// Empty when the model has no effort levels to choose between.
    pub efforts: Vec<EffortLevel>,
    pub effort: Option<EffortLevel>,
    /// False when the saved engine can't run right now.
    pub ready: bool,
}

fn family_agent(family: &ModelFamily) -> &str {
    family.agent_id.as_deref().unwrap_or(ANTIGRAVITY_AGENT)
}

fn family_id(family: &ModelFamily) -> String {
    format!("{}:{}", family_agent(family), family.key)
}

/// Stricter than `find_family_for_model`, which would show a different version under a newer label.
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

fn lead_choice(tier: TierId, choice: &TierChoice) -> TierChoice {
    match parse_build_team(&choice.model).filter(|_| tier == TierId::Build) {
        Some(team) => tier_choice(choice.agent.as_str(), team.lead),
        None => choice.clone(),
    }
}

fn with_writer(lead: TierChoice, writer: Option<&str>) -> TierChoice {
    match writer.and_then(non_empty) {
        Some(writer) => TierChoice {
            model: encode_build_team(&lead.model, writer),
            agent: lead.agent,
        },
        None => lead,
    }
}

fn effort_ids(family: &ModelFamily) -> Vec<EffortLevel> {
    family.supported_efforts.iter().map(|v| v.id).collect()
}

// why: Prefixed so an unmatched model can never collide with a listed family's id.
fn saved_option(agent: &str, model: &str) -> PickerOption {
    let label = format_task_model_label(model, None);
    PickerOption::new(
        format!("saved:{agent}:{model}"),
        non_empty(&label).unwrap_or(model),
    )
}

pub fn build_tier_picker(tier: TierId, choice: &TierChoice, catalog: &TierCatalog) -> TierPicker {
    let engines = catalog.engines.as_deref();
    let lead = lead_choice(tier, choice);
    let family = choice_family(tier, &lead, catalog);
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
            options.insert(0, saved_option(&lead.agent, &lead.model));
            options[0].id.clone()
        }
    };
    let effort = resolve_effort_for_model(&lead.model, family, tier.defaults().effort);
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

/// The choice after picking a model, keeping the current effort. `None` if the option isn't listed.
pub fn pick_tier_model(
    tier: TierId,
    choice: &TierChoice,
    option_id: &str,
    catalog: &TierCatalog,
    remembered: Option<&BuildWriters>,
) -> Option<TierChoice> {
    let family = catalog
        .options
        .get(tier)
        .iter()
        .find(|family| family_id(family) == option_id)?;
    let lead = lead_choice(tier, choice);
    let previous = choice_family(tier, &lead, catalog);
    let effort = resolve_effort_for_model(&lead.model, previous, tier.defaults().effort)
        .map(|variant| variant.id)
        .or_else(|| parse_model_effort(&lead.model).effort)
        .unwrap_or(tier.defaults().effort);
    let next = tier_choice(
        family_agent(family),
        resolve_model_for_effort(family, effort),
    );
    let next_engine = builtin_engine(Some(&next.agent));
    if tier != TierId::Build || next_engine.is_none() {
        return Some(next);
    }

    let next_key = build_lead_key(&next);
    let saved = next_key
        .filter(|key| build_lead_key(choice).as_ref() != Some(key))
        .and_then(|key| remembered?.get(&key))
        .map(String::as_str);
    let saved_writer = saved
        .and_then(non_empty)
        .filter(|writer| *writer != BUILTIN_WRITER && is_writer_usable(writer, catalog));

    if family.key == NEON_FAMILY_KEY {
        if saved == Some(NO_WRITER) || saved_writer.is_some() {
            let lead = tier_choice(ANTIGRAVITY_AGENT, neon_lead_model(catalog));
            return Some(with_writer(lead, saved_writer.filter(|w| *w != NO_WRITER)));
        }
        return Some(next);
    }

    let writer = team_writer(choice);
    if previous.is_some_and(|previous| family_id(previous) == option_id) {
        return Some(with_writer(next, writer.as_deref()));
    }
    if saved == Some(NO_WRITER) {
        return Some(next);
    }
    if saved_writer.is_some() {
        return Some(with_writer(next, saved_writer));
    }
    let writer = writer
        .filter(|_| builtin_engine(Some(&choice.agent)) == next_engine)
        .or_else(|| suggested_writer(family, catalog));
    Some(with_writer(next, writer.as_deref()))
}

pub fn pick_tier_effort(
    tier: TierId,
    choice: &TierChoice,
    effort: EffortLevel,
    catalog: &TierCatalog,
) -> Option<TierChoice> {
    let family = choice_family(tier, &lead_choice(tier, choice), catalog)?;
    let variant = family.supported_efforts.iter().find(|v| v.id == effort)?;
    let writer = team_writer(choice).filter(|_| tier == TierId::Build);
    Some(with_writer(
        tier_choice(family_agent(family), variant.model_id.as_str()),
        writer.as_deref(),
    ))
}

pub const NO_WRITER: &str = "none";
pub const BUILTIN_WRITER: &str = "built-in";
const WRITER_EFFORT: EffortLevel = EffortLevel::High;
const LEAD_TIERS: [&str; 8] = [
    "fable", "opus", "sonnet", "haiku", "carbon", "neon", "helium", "hydrogen",
];

// why: Added agents can neither lead a team nor write for one.
fn builtin_engine(agent: Option<&str>) -> Option<&'static str> {
    match agent {
        Some(CLAUDE_AGENT | "claude-cli") => Some(CLAUDE_AGENT),
        None | Some(ANTIGRAVITY_AGENT) => Some(ANTIGRAVITY_AGENT),
        Some(_) => None,
    }
}

fn family_engine(family: &ModelFamily) -> Option<&'static str> {
    builtin_engine(family.agent_id.as_deref())
}

fn is_builtin_neon_choice(choice: &TierChoice, catalog: Option<&TierCatalog>) -> bool {
    choice
        .model
        .trim()
        .eq_ignore_ascii_case(STAGE2_ORCHESTRATOR_NEON_MODEL)
        || catalog
            .and_then(|catalog| choice_family(TierId::Build, choice, catalog))
            .is_some_and(|family| family.key == NEON_FAMILY_KEY)
}

fn neon_orchestrator_model(catalog: &TierCatalog) -> Option<&str> {
    catalog
        .options
        .get(TierId::Build)
        .iter()
        .find(|family| family.key == NEON_FAMILY_KEY)
        .map(|family| family.fallback_model_id.as_str())
}

fn neon_lead_model(catalog: &TierCatalog) -> String {
    writer_families(catalog)
        .find(|family| {
            family_engine(family) == Some(ANTIGRAVITY_AGENT) && is_named(family, &["neon"])
        })
        .map_or_else(
            || "neon".to_string(),
            |family| resolve_model_for_effort(family, TierId::Build.defaults().effort),
        )
}

/// Identifies a build lead across efforts and versions, e.g. `claude:opus`.
pub fn build_lead_key(choice: &TierChoice) -> Option<String> {
    let engine = builtin_engine(Some(&choice.agent))?;
    if is_builtin_neon_choice(choice, None) {
        return Some("agy:neon".to_string());
    }
    let lead = lead_choice(TierId::Build, choice).model;
    if let Some(tier) = LEAD_TIERS
        .iter()
        .find(|tier| contains_between_letters(&lead, tier))
    {
        return Some(format!("{engine}:{tier}"));
    }
    let slug = slugify(&parse_model_effort(&lead).base_name);
    let name = non_empty(&slug).map_or_else(|| lead.to_lowercase(), str::to_string);
    Some(format!("{engine}:{name}"))
}

pub fn remember_build_writer(
    choice: &TierChoice,
    remembered: &BuildWriters,
    catalog: Option<&TierCatalog>,
) -> BuildWriters {
    let mut next = remembered.clone();
    if let Some(key) = build_lead_key(choice) {
        let writer = if is_builtin_neon_choice(choice, catalog) {
            BUILTIN_WRITER.to_string()
        } else {
            team_writer(choice).unwrap_or_else(|| NO_WRITER.to_string())
        };
        next.insert(key, writer);
    }
    next
}

fn is_writer_usable(writer: &str, catalog: &TierCatalog) -> bool {
    let agent = agent_for_model(writer);
    writer_families(catalog).any(|family| family_engine(family) == Some(agent))
        && catalog.runs(agent)
}

fn writer_families(catalog: &TierCatalog) -> impl Iterator<Item = &ModelFamily> {
    catalog
        .options
        .get(TierId::Build)
        .iter()
        .filter(|family| family_engine(family).is_some() && family.key != NEON_FAMILY_KEY)
}

fn writer_family<'a>(writer: &str, catalog: &'a TierCatalog) -> Option<&'a ModelFamily> {
    let agent = agent_for_model(writer);
    let families = writer_families(catalog).filter(|family| family_engine(family) == Some(agent));
    if catalog.engines.is_some() {
        find_exact_family(writer, families)
    } else {
        find_family_for_model(writer, families, None)
    }
}

fn suggested_writer(lead: &ModelFamily, catalog: &TierCatalog) -> Option<String> {
    let word = if is_named(lead, &["opus", "fable"]) {
        "sonnet"
    } else if is_named(lead, &["neon", "carbon"]) {
        "helium"
    } else {
        return None;
    };
    writer_families(catalog)
        .find(|family| family_engine(family) == family_engine(lead) && is_named(family, &[word]))
        .map(|family| resolve_model_for_effort(family, WRITER_EFFORT))
}

pub fn build_writer_picker(choice: &TierChoice, catalog: &TierCatalog) -> Option<TierPicker> {
    let lead_engine = builtin_engine(Some(&choice.agent))?;
    let builtin_pair = is_builtin_neon_choice(choice, Some(catalog));
    let has_builtin_neon = builtin_pair
        || (build_lead_key(choice).as_deref() == Some("agy:neon")
            && neon_orchestrator_model(catalog).is_some());

    let (own, other): (Vec<_>, Vec<_>) =
        writer_families(catalog).partition(|family| family_engine(family) == Some(lead_engine));
    let option = |family: &ModelFamily| PickerOption::new(family_id(family), family.label.as_str());
    let mut options: Vec<PickerOption> = own.into_iter().map(option).collect();
    options.extend(
        other
            .into_iter()
            .map(|family| option(family).described("Runs in its own thread")),
    );
    if has_builtin_neon {
        options.push(
            PickerOption::new(BUILTIN_WRITER, "Helium (built in)")
                .described("Antigravity's built-in orchestrator"),
        );
    }
    options.push(PickerOption::new(NO_WRITER, "None, lead writes it"));

    if builtin_pair {
        return Some(TierPicker {
            options,
            value: BUILTIN_WRITER.to_string(),
            ready: catalog.runs(ANTIGRAVITY_AGENT),
            ..TierPicker::default()
        });
    }
    let Some(writer) = team_writer(choice) else {
        return Some(TierPicker {
            options,
            value: NO_WRITER.to_string(),
            ready: true,
            ..TierPicker::default()
        });
    };

    let agent = agent_for_model(&writer);
    let family = writer_family(&writer, catalog);
    let value = match family {
        Some(family) => family_id(family),
        None => {
            options.insert(0, saved_option(agent, &writer));
            options[0].id.clone()
        }
    };
    let effort = resolve_effort_for_model(&writer, family, WRITER_EFFORT);
    Some(TierPicker {
        options,
        value,
        efforts: family
            .filter(|_| effort.is_some())
            .map(effort_ids)
            .unwrap_or_default(),
        effort: effort.map(|variant| variant.id),
        ready: catalog.runs(agent),
    })
}

pub fn pick_writer_model(
    choice: &TierChoice,
    option_id: &str,
    catalog: &TierCatalog,
) -> Option<TierChoice> {
    let is_builtin_pair = is_builtin_neon_choice(choice, Some(catalog));
    if option_id == BUILTIN_WRITER {
        return neon_orchestrator_model(catalog)
            .or(is_builtin_pair.then_some(choice.model.as_str()))
            .map(|model| tier_choice(ANTIGRAVITY_AGENT, model));
    }
    let lead = if is_builtin_pair {
        tier_choice(ANTIGRAVITY_AGENT, neon_lead_model(catalog))
    } else {
        lead_choice(TierId::Build, choice)
    };
    if option_id == NO_WRITER {
        return Some(lead);
    }
    let family = writer_families(catalog).find(|family| family_id(family) == option_id)?;
    let effort = team_writer(choice).and_then(|writer| {
        resolve_effort_for_model(&writer, writer_family(&writer, catalog), WRITER_EFFORT)
            .map(|variant| variant.id)
            .or_else(|| parse_model_effort(&writer).effort)
    });
    let writer = resolve_model_for_effort(family, effort.unwrap_or(WRITER_EFFORT));
    Some(with_writer(lead, Some(&writer)))
}

pub fn pick_writer_effort(
    choice: &TierChoice,
    effort: EffortLevel,
    catalog: &TierCatalog,
) -> Option<TierChoice> {
    let family = writer_family(&team_writer(choice)?, catalog)?;
    let variant = family.supported_efforts.iter().find(|v| v.id == effort)?;
    Some(with_writer(
        lead_choice(TierId::Build, choice),
        Some(&variant.model_id),
    ))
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

#[cfg(test)]
mod tests {
    use super::super::fixtures::{
        agy, agy_with, choice, choices, claude, codex, engine, engine_in, models,
    };
    use super::super::models::build_unified_model_families;
    use super::*;
    use serde_json::json;
    use SetupEngineState::{Error, NeedsSignIn, NotInstalled};

    const NEON_TEAM: &str = "orchestrator:gemini-neon-high+gemini-helium-high";
    const MIXED_TEAM: &str = "orchestrator:gemini-neon-high+sonnet-high";
    const NEON_BUILTIN: &str = "gemini-pro-orchestrator-neon";

    fn claude_defaults() -> TierChoices {
        choices([
            "claude:sonnet-low",
            "claude:opus-high",
            "claude:opus-orchestrator-high",
            "claude:sonnet-medium",
            "claude:sonnet-medium",
            "claude:opus-medium",
        ])
    }

    fn summary(selections: &TierSelections) -> [String; 6] {
        TierId::ALL.map(|tier| {
            let choice = &selections.get(tier).choice;
            format!("{}:{}", choice.agent, choice.model)
        })
    }

    fn recommended(engines: &[SetupEngine]) -> [String; 6] {
        summary(&recommended_selections(&claude_defaults(), engines).unwrap())
    }

    fn changed_tiers(selections: &TierSelections) -> Vec<TierId> {
        selections
            .iter()
            .filter(|(_, row)| row.changed)
            .map(|(tier, _)| tier)
            .collect()
    }

    fn labels<'a>(families: impl IntoIterator<Item = &'a ModelFamily>) -> Vec<&'a str> {
        families.into_iter().map(|f| f.label.as_str()).collect()
    }

    fn option_names(picker: &TierPicker) -> Vec<&str> {
        picker.options.iter().map(|o| o.name.as_str()).collect()
    }

    #[test]
    fn claude_only_recommends_its_six_tiers() {
        let engines = [claude(), engine_in("agy", NotInstalled)];
        assert_eq!(
            recommended(&engines),
            [
                "claude:sonnet-low",
                "claude:opus-high",
                "claude:opus-orchestrator-high",
                "claude:sonnet-medium",
                "claude:sonnet-medium",
                "claude:opus-medium",
            ]
        );
        assert_eq!(
            labels(&build_engine_families(&engines)),
            ["Claude Opus 5.6", "Claude Sonnet 5.6", "Claude Haiku 5.5"]
        );
    }

    #[test]
    fn gemini_only_uses_live_ids_and_leaves_out_its_claude_models() {
        let engines = [engine_in("claude", NeedsSignIn), agy()];
        assert_eq!(
            recommended(&engines),
            [
                "agy:gemini-helium-medium",
                "agy:gemini-neon-high",
                "agy:gemini-pro-orchestrator-neon",
                "agy:gemini-helium-high",
                "agy:gemini-helium-high",
                "agy:gemini-neon-high",
            ]
        );
        assert_eq!(
            labels(&build_engine_families(&engines)),
            ["Gemini 4 Neon", "Gemini 4 Helium"]
        );
        assert_eq!(
            tier_options(&engines).get(TierId::Build)[0].label,
            "Orchestrator (Neon)"
        );
    }

    #[test]
    fn with_both_claude_leads_and_gemini_takes_chat() {
        let engines = [agy(), claude()];
        let selections = recommended_selections(&claude_defaults(), &engines).unwrap();
        assert_eq!(selections.get(TierId::Main).choice.agent, "claude");
        assert_eq!(selections.get(TierId::Chat).choice.agent, "agy");
        assert_eq!(
            labels(&tier_options(&engines).get(TierId::Build)[..2]),
            ["Orchestrator (Neon)", "Claude Opus 5.6"]
        );
    }

    #[test]
    fn with_no_ready_engine_there_is_nothing_to_select() {
        let engines = [engine_in("claude", NotInstalled)];
        assert_eq!(recommended_selections(&claude_defaults(), &engines), None);
        assert_eq!(initial_selections(&claude_defaults(), &engines, None), None);
        assert!(build_engine_families(&engines).is_empty());
    }

    #[test]
    fn an_added_agent_alone_fills_every_tier_with_its_default_model() {
        let engines = [engine_in("claude", NotInstalled), codex()];
        assert_eq!(recommended(&engines), ["codex:gpt-5-codex"; 6]);
        assert_eq!(tier_options(&engines).get(TierId::Main).len(), 1);
    }

    #[test]
    fn every_live_model_of_an_added_agent_can_lead_planning() {
        let live = SetupEngine {
            models: models("codex", &[("gpt-mini", "GPT Mini"), ("gpt-max", "GPT Max")]),
            ..engine("codex")
        };
        assert_eq!(
            labels(tier_options(&[live]).get(TierId::Main)),
            ["GPT Mini", "GPT Max"]
        );
    }

    #[test]
    fn a_missing_effort_level_uses_the_nearest_one() {
        let low_only = SetupEngine {
            models: models(
                "antigravity",
                &[
                    ("gemini-helium-low", "Gemini 4 Helium (Low)"),
                    ("gemini-neon-medium", "Gemini 4 Neon (Medium)"),
                ],
            ),
            ..engine("agy")
        };
        let summary = recommended(&[low_only]);
        assert_eq!(
            summary[..2],
            ["agy:gemini-helium-low", "agy:gemini-neon-medium"]
        );
    }

    #[test]
    fn a_missing_model_uses_the_engines_default() {
        let no_opus = SetupEngine {
            default_model: "haiku".to_string(),
            models: models("claude", &[("haiku", "Claude Haiku 5.5")]),
            ..engine("claude")
        };
        let summary = recommended(&[no_opus]);
        assert_eq!(summary[1..3], ["claude:haiku-high", "claude:haiku-high"]);
        assert_eq!(
            default_model_for_engine(&codex(), EffortLevel::High),
            "gpt-5-codex"
        );
    }

    #[test]
    fn runnable_saved_choices_are_kept_exactly() {
        let saved = TierChoices {
            main: choice("claude", "claude-opus-4-1"),
            ..claude_defaults()
        };
        let selections = initial_selections(&saved, &[claude(), agy()], None).unwrap();
        assert_eq!(
            selections.get(TierId::Main),
            &TierSelection {
                choice: choice("claude", "claude-opus-4-1"),
                changed: false
            }
        );
        assert!(changed_tiers(&selections).is_empty());
    }

    #[test]
    fn only_rows_whose_engine_cannot_run_change() {
        let saved = TierChoices {
            sub: choice("codex", "gpt-5-codex"),
            ..claude_defaults()
        };
        let engines = [engine_in("claude", Error), agy(), codex()];
        let selections = initial_selections(&saved, &engines, None).unwrap();
        assert_eq!(
            changed_tiers(&selections),
            [
                TierId::Dispatcher,
                TierId::Main,
                TierId::Build,
                TierId::Chat,
                TierId::Modeling3d
            ]
        );
        assert_eq!(selections.get(TierId::Sub).choice, saved.sub);
    }

    #[test]
    fn draft_rows_survive_until_their_engine_stops_being_ready() {
        let saved = claude_defaults();
        let draft = recommended_selections(&saved, &[agy()]).unwrap();
        let kept = initial_selections(&saved, &[claude(), agy()], Some(&draft)).unwrap();
        assert_eq!(summary(&kept), summary(&draft));
        let engines = [claude(), engine_in("agy", NeedsSignIn)];
        let dropped = initial_selections(&saved, &engines, Some(&draft)).unwrap();
        assert_eq!(
            dropped.get(TierId::Main),
            &TierSelection {
                choice: choice("claude", "opus-high"),
                changed: false
            }
        );
    }

    fn status(ready: bool, engines: &[SetupEngine]) -> SetupStatus {
        SetupStatus {
            ready,
            homebrew: true,
            tools: Vec::new(),
            engines: engines.to_vec(),
        }
    }

    fn launch(
        completed_at: &str,
        (seen_flag, has_history): (bool, bool),
        status: Option<&SetupStatus>,
        saved: &TierChoices,
    ) -> SetupLaunchAction {
        decide_setup_launch(&SetupLaunchInput {
            completed_at,
            seen_flag,
            has_history,
            status,
            saved,
        })
    }

    #[test]
    fn setup_launch_depends_on_history_and_runnable_tiers() {
        let saved = claude_defaults();
        let ready = status(true, &[claude()]);
        assert_eq!(
            launch("2026-01-01T00:00:00Z", (false, false), None, &saved),
            SetupLaunchAction::None
        );
        assert_eq!(
            launch("", (false, false), Some(&ready), &saved),
            SetupLaunchAction::Open
        );
        for existing in [(true, false), (false, true)] {
            assert_eq!(
                launch("", existing, Some(&ready), &saved),
                SetupLaunchAction::Complete
            );
        }
        let not_ready = status(false, &[claude()]);
        let no_claude = status(true, &[agy()]);
        for status in [Some(&not_ready), Some(&no_claude), None] {
            assert_eq!(
                launch("", (false, true), status, &saved),
                SetupLaunchAction::Open
            );
        }
    }

    #[test]
    fn a_saved_engine_that_cannot_run_keeps_its_model_selected() {
        let catalog = engine_catalog(&[claude(), engine_in("agy", NeedsSignIn)]);
        let picker = build_tier_picker(TierId::Sub, &choice("agy", "gemini-helium-high"), &catalog);
        assert!(!picker.ready);
        assert_eq!(picker.value, "saved:agy:gemini-helium-high");
        assert_eq!(
            picker.options[0],
            PickerOption::new("saved:agy:gemini-helium-high", "Gemini Helium (High)")
        );
        assert!(picker.efforts.is_empty());
    }

    #[test]
    fn a_model_that_is_not_listed_is_its_own_option() {
        let picker = build_tier_picker(
            TierId::Main,
            &choice("claude", "claude-opus-4-1"),
            &engine_catalog(&[claude()]),
        );
        assert!(picker.ready);
        assert_eq!(picker.value, "saved:claude:claude-opus-4-1");
    }

    #[test]
    fn option_ids_stay_unique_when_a_model_reads_like_a_family_id() {
        let picker = build_tier_picker(
            TierId::Main,
            &choice("agy", "gemini-4-neon"),
            &engine_catalog(&[agy()]),
        );
        let ids: HashSet<_> = picker.options.iter().map(|o| &o.id).collect();
        assert_eq!(ids.len(), picker.options.len());
    }

    #[test]
    fn agent_and_model_follow_a_new_model_or_effort() {
        let catalog = engine_catalog(&[claude(), agy()]);
        let saved = choice("claude", "sonnet-low");
        assert_eq!(
            build_tier_picker(TierId::Dispatcher, &saved, &catalog).effort,
            Some(EffortLevel::Low)
        );
        assert_eq!(
            pick_tier_model(
                TierId::Dispatcher,
                &saved,
                "agy:gemini-4-neon",
                &catalog,
                None
            ),
            Some(choice("agy", "gemini-neon-low"))
        );
        assert_eq!(
            pick_tier_effort(TierId::Dispatcher, &saved, EffortLevel::High, &catalog),
            Some(choice("claude", "sonnet-high"))
        );
    }

    fn gemini_defaults() -> TierChoices {
        choices([
            "agy:gemini-helium-medium",
            "agy:gemini-neon-high",
            "agy:gemini-pro-orchestrator-neon",
            "agy:gemini-helium-high",
            "agy:gemini-helium-high",
            "agy:gemini-neon-high",
        ])
    }

    #[test]
    fn excluding_a_limited_agent_leaves_none_of_its_models() {
        let catalog = exclude_agent_from_catalog(&engine_catalog(&[claude(), agy()]), "claude");
        let engines = catalog.engines.as_ref().unwrap();
        assert_eq!(engines.iter().map(|e| &e.id).collect::<Vec<_>>(), ["agy"]);
        for (_, options) in catalog.options.iter() {
            assert!(!options.is_empty());
            assert!(options.iter().all(|f| f.agent_id.as_deref() == Some("agy")));
        }
    }

    #[test]
    fn fallback_profiles_override_only_runnable_tiers() {
        let defaults = gemini_defaults();
        let pick = |profile: TierFallbackProfile, engines: Option<&[SetupEngine]>| {
            fallback_tier_choices(&profile, Some(&defaults), engines).unwrap()
        };
        assert_eq!(pick(TierFallbackProfile::default(), None), defaults);

        let main = TierFallbackProfile {
            main: Some(choice("codex", "gpt-5-codex")),
            ..TierFallbackProfile::default()
        };
        assert_eq!(
            pick(main.clone(), Some(&[agy(), codex()])),
            TierChoices {
                main: choice("codex", "gpt-5-codex"),
                ..defaults.clone()
            }
        );
        assert_eq!(
            pick(main, Some(&[agy(), engine_in("codex", NeedsSignIn)])),
            defaults
        );

        let team = TierFallbackProfile {
            build: Some(choice("agy", "orchestrator:gemini-4-neon-high+haiku-low")),
            ..TierFallbackProfile::default()
        };
        assert_eq!(pick(team, Some(&[agy()])), defaults);
        assert_eq!(
            fallback_tier_choices(&TierFallbackProfile::default(), None, None),
            None
        );
    }

    #[test]
    fn only_setup_errors_need_setup() {
        assert!(needs_setup("Gemini is signed out. Open setup to fix it."));
        assert!(!needs_setup("The model is overloaded."));
        assert!(!needs_setup(""));
    }

    #[test]
    fn saved_choices_fall_back_per_field_and_patch_back() {
        let settings = AppSettings {
            orchestration_main_model: "sonnet-high".to_string(),
            ..AppSettings::default()
        };
        let saved = saved_tier_choices(&settings);
        assert_eq!(saved.main, choice("claude", "sonnet-high"));
        assert_eq!(saved.chat, choice("agy", "gemini-4-helium-high"));
        assert_eq!(
            Value::from(tier_settings_patch(TierId::Modeling3d, &saved.modeling_3d)),
            json!({
                "orchestration_modeling_3d_agent": "claude",
                "orchestration_modeling_3d_model": "opus-medium"
            })
        );
    }

    fn team_agy() -> SetupEngine {
        agy_with(&[
            ("gemini-neon-high", "Gemini 4 Neon (High)"),
            ("gemini-neon-low", "Gemini 4 Neon (Low)"),
            ("gemini-carbon-high", "Gemini 4 Carbon (High)"),
            ("gemini-helium-low", "Gemini 4 Helium (Low)"),
            ("gemini-helium-high", "Gemini 4 Helium (High)"),
        ])
    }

    fn team_catalog() -> TierCatalog {
        engine_catalog(&[claude(), team_agy(), codex()])
    }

    fn opus_pick() -> TierChoice {
        choice("claude", "opus-orchestrator-high")
    }

    fn id_named(picker: &TierPicker, name: &str) -> String {
        let option = picker.options.iter().find(|o| o.name == name);
        option.unwrap().id.clone()
    }

    fn pick_lead_with(
        from: &TierChoice,
        name: &str,
        remembered: Option<&BuildWriters>,
    ) -> TierChoice {
        let catalog = team_catalog();
        let id = id_named(&build_tier_picker(TierId::Build, from, &catalog), name);
        pick_tier_model(TierId::Build, from, &id, &catalog, remembered).unwrap()
    }

    fn pick_lead(from: &TierChoice, name: &str) -> TierChoice {
        pick_lead_with(from, name, None)
    }

    fn pick_writer(from: &TierChoice, name: &str) -> TierChoice {
        let catalog = team_catalog();
        let id = id_named(&build_writer_picker(from, &catalog).unwrap(), name);
        pick_writer_model(from, &id, &catalog).unwrap()
    }

    #[test]
    fn shows_the_lead_and_writer_of_a_saved_opus_orchestrator() {
        let catalog = team_catalog();
        let lead = build_tier_picker(TierId::Build, &opus_pick(), &catalog);
        assert_eq!(lead.value, "claude:claude-opus-5-6");
        assert_eq!(lead.effort, Some(EffortLevel::High));
        assert!(lead.ready);
        let writer = build_writer_picker(&opus_pick(), &catalog).unwrap();
        assert_eq!(writer.value, "claude:claude-sonnet-5-6");
        assert_eq!(writer.effort, Some(EffortLevel::High));
        let own_thread = Some("Runs in its own thread");
        let options: Vec<_> = writer
            .options
            .iter()
            .map(|o| (o.name.as_str(), o.description.as_deref()))
            .collect();
        assert_eq!(
            options,
            [
                ("Claude Opus 5.6", None),
                ("Claude Sonnet 5.6", None),
                ("Claude Haiku 5.5", None),
                ("Gemini 4 Carbon", own_thread),
                ("Gemini 4 Neon", own_thread),
                ("Gemini 4 Helium", own_thread),
                ("None, lead writes it", None),
            ]
        );
    }

    #[test]
    fn lists_a_gemini_leads_own_models_first() {
        let writer = build_writer_picker(&choice("agy", NEON_TEAM), &team_catalog()).unwrap();
        assert_eq!(writer.options[0].name, "Gemini 4 Carbon");
        assert_eq!(writer.options[3].name, "Claude Opus 5.6");
        assert_eq!(
            writer.options[3].description.as_deref(),
            Some("Runs in its own thread")
        );
        assert_eq!(writer.value, "agy:gemini-4-helium");
    }

    #[test]
    fn offers_neither_the_opus_orchestrator_nor_added_agents_as_a_writer() {
        let catalog = team_catalog();
        let lead = build_tier_picker(TierId::Build, &opus_pick(), &catalog);
        assert!(!option_names(&lead).contains(&"Orchestrator (Opus)"));
        assert!(option_names(&lead).contains(&"Orchestrator (Neon)"));
        let writer = build_writer_picker(&opus_pick(), &catalog).unwrap();
        assert!(!option_names(&writer).contains(&"gpt-5-codex"));
        assert!(!option_names(&writer).contains(&"Orchestrator (Neon)"));
    }

    #[test]
    fn describes_added_agents_by_engine_name() {
        let lead = build_tier_picker(TierId::Build, &opus_pick(), &team_catalog());
        let added = lead.options.iter().find(|o| o.name == "gpt-5-codex");
        assert_eq!(added.unwrap().description.as_deref(), Some("Codex"));
    }

    #[test]
    fn changing_the_leads_effort_keeps_the_writer() {
        let catalog = team_catalog();
        assert_eq!(
            pick_tier_effort(TierId::Build, &opus_pick(), EffortLevel::Medium, &catalog),
            Some(choice("claude", "opus-orchestrator-medium"))
        );
        assert_eq!(
            pick_tier_effort(
                TierId::Build,
                &choice("agy", MIXED_TEAM),
                EffortLevel::Low,
                &catalog
            ),
            Some(choice("agy", "orchestrator:gemini-neon-low+sonnet-high"))
        );
    }

    #[test]
    fn changes_the_writer_and_its_effort_or_drops_it() {
        let catalog = team_catalog();
        let haiku = pick_writer(&opus_pick(), "Claude Haiku 5.5");
        assert_eq!(haiku, choice("claude", "orchestrator:opus-high+haiku-high"));
        assert_eq!(
            pick_writer_effort(&haiku, EffortLevel::Low, &catalog),
            Some(choice("claude", "orchestrator:opus-high+haiku-low"))
        );
        assert_eq!(
            pick_writer(&opus_pick(), "Gemini 4 Helium"),
            choice("claude", "orchestrator:opus-high+gemini-helium-high")
        );
        let solo = pick_writer(&opus_pick(), "None, lead writes it");
        assert_eq!(solo, choice("claude", "opus-high"));
        let picker = build_writer_picker(&solo, &catalog).unwrap();
        assert_eq!(picker.value, NO_WRITER);
        assert!(picker.efforts.is_empty());
        assert_eq!(pick_writer(&solo, "Claude Sonnet 5.6"), opus_pick());
    }

    #[test]
    fn suggests_a_writer_when_the_engine_changes_or_there_was_none() {
        let neon = choice("agy", NEON_TEAM);
        assert_eq!(pick_lead(&opus_pick(), "Gemini 4 Neon"), neon);
        assert_eq!(
            pick_lead(&opus_pick(), "Gemini 4 Carbon").model,
            "orchestrator:gemini-carbon-high+gemini-helium-high"
        );
        assert_eq!(pick_lead(&neon, "Claude Opus 5.6"), opus_pick());
        assert_eq!(
            pick_lead(&choice("claude", "sonnet-high"), "Claude Opus 5.6"),
            opus_pick()
        );
        assert_eq!(
            pick_lead(&opus_pick(), "Gemini 4 Helium"),
            choice("agy", "gemini-helium-high")
        );
        assert_eq!(
            pick_lead(&neon, "Claude Haiku 5.5"),
            choice("claude", "haiku-high")
        );
    }

    #[test]
    fn keeps_the_writer_while_the_lead_stays_on_the_same_engine() {
        assert_eq!(
            pick_lead(&opus_pick(), "Claude Haiku 5.5").model,
            "orchestrator:haiku-high+sonnet-high"
        );
        assert_eq!(
            pick_lead(&choice("agy", MIXED_TEAM), "Gemini 4 Carbon").model,
            "orchestrator:gemini-carbon-high+sonnet-high"
        );
        let solo = choice("claude", "opus-high");
        assert_eq!(pick_lead(&solo, "Claude Opus 5.6"), solo);
    }

    #[test]
    fn suggests_nothing_when_the_suggested_writer_is_missing() {
        let neon_only = SetupEngine {
            models: models(
                "antigravity",
                &[("gemini-neon-high", "Gemini 4 Neon (High)")],
            ),
            ..engine("agy")
        };
        let catalog = engine_catalog(&[claude(), neon_only]);
        assert_eq!(
            pick_tier_model(
                TierId::Build,
                &opus_pick(),
                "agy:gemini-4-neon",
                &catalog,
                None
            ),
            Some(choice("agy", "gemini-neon-high"))
        );
    }

    #[test]
    fn neon_orchestrator_can_take_another_writer_and_return_to_the_built_in_one() {
        let builtin = choice("agy", NEON_BUILTIN);
        let picker = build_writer_picker(&builtin, &team_catalog()).unwrap();
        assert_eq!(picker.value, BUILTIN_WRITER);
        assert!(picker.efforts.is_empty());
        for name in ["Helium (built in)", "Claude Sonnet 5.6", "Gemini 4 Carbon"] {
            assert!(option_names(&picker).contains(&name), "{name}");
        }

        let neon_sonnet = pick_writer(&builtin, "Claude Sonnet 5.6");
        assert_eq!(neon_sonnet, choice("agy", MIXED_TEAM));
        assert_eq!(
            pick_writer(&builtin, "Gemini 4 Carbon"),
            choice("agy", "orchestrator:gemini-neon-high+gemini-carbon-high")
        );
        assert_eq!(
            pick_writer(&builtin, "None, lead writes it"),
            choice("agy", "gemini-neon-high")
        );
        assert_eq!(pick_writer(&neon_sonnet, "Helium (built in)"), builtin);
        assert_eq!(pick_lead(&opus_pick(), "Orchestrator (Neon)"), builtin);
        assert_eq!(
            pick_lead(&builtin, "Gemini 4 Neon"),
            choice("agy", NEON_TEAM)
        );
    }

    #[test]
    fn remembers_a_writer_for_each_lead_and_falls_back_if_unavailable() {
        let catalog = team_catalog();
        let builtin = choice("agy", NEON_BUILTIN);
        let opus_haiku = choice("claude", "orchestrator:opus-high+haiku-low");
        let neon_sonnet = choice("agy", MIXED_TEAM);
        assert_eq!(build_lead_key(&opus_haiku).as_deref(), Some("claude:opus"));
        assert_eq!(build_lead_key(&builtin).as_deref(), Some("agy:neon"));
        assert_eq!(build_lead_key(&neon_sonnet).as_deref(), Some("agy:neon"));

        let remembered = remember_build_writer(&opus_haiku, &BuildWriters::new(), Some(&catalog));
        let remembered = remember_build_writer(&neon_sonnet, &remembered, Some(&catalog));
        assert_eq!(
            json!(remembered),
            json!({ "claude:opus": "haiku-low", "agy:neon": "sonnet-high" })
        );

        let pick = |from: &TierChoice, name: &str| pick_lead_with(from, name, Some(&remembered));
        assert_eq!(pick(&neon_sonnet, "Claude Opus 5.6"), opus_haiku);
        assert_eq!(pick(&opus_haiku, "Orchestrator (Neon)"), neon_sonnet);
        assert_eq!(pick(&opus_haiku, "Gemini 4 Neon"), neon_sonnet);
        assert_eq!(pick(&neon_sonnet, "Orchestrator (Neon)"), builtin);

        let no_claude = exclude_agent_from_catalog(&catalog, "claude");
        assert_eq!(
            pick_tier_model(
                TierId::Build,
                &opus_haiku,
                "agy:orchestrator-neon",
                &no_claude,
                Some(&remembered)
            ),
            Some(builtin)
        );

        let solo = choice("claude", "opus-high");
        let solo_opus = remember_build_writer(&solo, &remembered, Some(&catalog));
        assert_eq!(solo_opus["claude:opus"], NO_WRITER);
        assert_eq!(
            pick_lead_with(&neon_sonnet, "Claude Opus 5.6", Some(&solo_opus)),
            solo
        );
    }

    #[test]
    fn an_added_agent_has_no_writer() {
        let added = choice("codex", "gpt-5-codex");
        assert_eq!(build_writer_picker(&added, &team_catalog()), None);
        assert_eq!(pick_lead(&opus_pick(), "gpt-5-codex"), added);
    }

    #[test]
    fn keeps_a_saved_writer_that_is_not_listed() {
        let saved = choice("claude", "orchestrator:opus-high+claude-opus-4-1");
        let writer = build_writer_picker(&saved, &team_catalog()).unwrap();
        assert_eq!(writer.value, "saved:claude:claude-opus-4-1");
        assert_eq!(writer.options[0].id, writer.value);
    }

    #[test]
    fn drops_a_writer_engine_that_the_catalog_leaves_out() {
        let writer = build_writer_picker(&opus_pick(), &engine_catalog(&[claude()])).unwrap();
        assert!(!option_names(&writer).contains(&"Gemini 4 Helium"));
    }

    #[test]
    fn works_from_provider_models_before_engine_status_loads() {
        let catalog = provider_catalog(&build_unified_model_families(None, &[], None));
        let saved = choice("agy", "orchestrator:neon+helium");
        assert_eq!(
            build_tier_picker(TierId::Build, &saved, &catalog).value,
            "agy:gemini-4-neon"
        );
        assert_eq!(
            build_writer_picker(&saved, &catalog).unwrap().value,
            "agy:gemini-4-helium"
        );
    }

    #[test]
    fn a_build_needs_the_writers_engine_as_well_as_the_leads() {
        let engines = [claude(), engine_in("agy", NeedsSignIn)];
        let mixed = choice("claude", "orchestrator:opus-high+gemini-helium-high");
        let saved = TierChoices {
            build: mixed.clone(),
            ..claude_defaults()
        };
        assert_eq!(missing_agent(TierId::Build, &mixed, &engines), Some("agy"));
        assert_eq!(
            missing_agent(TierId::Build, &mixed, &[claude(), team_agy()]),
            None
        );
        let catalog = engine_catalog(&engines);
        assert!(!build_tier_picker(TierId::Build, &mixed, &catalog).ready);
        let writer = build_writer_picker(&mixed, &catalog).unwrap();
        assert_eq!(writer.value, "saved:agy:gemini-helium-high");
        assert!(!writer.ready);
        assert_eq!(
            initial_selections(&saved, &engines, None)
                .unwrap()
                .get(TierId::Build),
            &TierSelection {
                choice: opus_pick(),
                changed: true
            }
        );
        let signed_out = status(true, &engines);
        let ready = status(true, &[claude(), team_agy()]);
        assert_eq!(
            launch("", (true, false), Some(&signed_out), &saved),
            SetupLaunchAction::Open
        );
        assert_eq!(
            launch("", (true, false), Some(&ready), &saved),
            SetupLaunchAction::Complete
        );
    }
}
