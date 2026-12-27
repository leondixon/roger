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
    pub changed: bool,
}

pub type TierSelections = PerTier<TierSelection>;

fn tier_choice(agent: impl Into<String>, model: impl Into<String>) -> TierChoice {
    TierChoice {
        agent: agent.into(),
        model: model.into(),
    }
}

/// why: matches the sentence that ends every engine failure the setup window can fix.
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
    /// why: `None` until engine status loads; meanwhile every agent counts as ready.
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

/// why: `find_family_for_model` would show a different version under a newer label.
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
