use super::build_team::{parse_build_team, ANTIGRAVITY_AGENT, CLAUDE_AGENT};
use super::text::{
    capitalize, contains_any_word, contains_between_letters, contains_ignore_case, contains_word,
    ends_with_ignore_case, non_empty, slugify,
};
use roger_protocol::{
    AgentStatusView, IntegrationsModelsResponse, IntegrationsStatusResponse, ProviderModelOption,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const DEFAULT_STAGE2_BUILD_AGENT: &str = "claude";
pub const DEFAULT_STAGE2_BUILD_MODEL: &str = "opus-orchestrator-high";
pub const STAGE2_ORCHESTRATOR_NEON_MODEL: &str = "gemini-pro-orchestrator-neon";

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum EffortLevel {
    Minimal,
    Low,
    #[default]
    Medium,
    High,
    Xhigh,
    Max,
}

impl EffortLevel {
    pub const ALL: [Self; 6] = [
        Self::Minimal,
        Self::Low,
        Self::Medium,
        Self::High,
        Self::Xhigh,
        Self::Max,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Minimal => "Minimal",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::Xhigh => "Extra High",
            Self::Max => "Maximum",
        }
    }

    fn distance(self, other: Self) -> u8 {
        (self as u8).abs_diff(other as u8)
    }
}

const DEFAULT_CLAUDE_EFFORTS: [EffortLevel; 5] = [
    EffortLevel::Low,
    EffortLevel::Medium,
    EffortLevel::High,
    EffortLevel::Xhigh,
    EffortLevel::Max,
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EffortVariant {
    pub id: EffortLevel,
    pub model_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelFamily {
    pub key: String,
    pub label: String,
    pub agent_id: Option<String>,
    pub is_default: bool,
    pub supported_efforts: Vec<EffortVariant>,
    pub fallback_model_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelBrand {
    Gemini,
    Claude,
    Grok,
    #[default]
    Default,
}

const CLAUDE_TIERS: [&str; 4] = ["fable", "opus", "sonnet", "haiku"];

pub fn model_brand(model_id_or_label: &str) -> ModelBrand {
    let has = |word: &&str| contains_ignore_case(model_id_or_label, word);
    if has(&"claude") || CLAUDE_TIERS.iter().any(has) {
        return ModelBrand::Claude;
    }
    if has(&"gemini")
        || contains_any_word(
            model_id_or_label,
            &["neon", "carbon", "helium", "hydrogen", "argon"],
        )
    {
        return ModelBrand::Gemini;
    }
    if has(&"grok") {
        return ModelBrand::Grok;
    }
    ModelBrand::Default
}

pub fn is_orchestrator_model(model: &ProviderModelOption) -> bool {
    contains_ignore_case(&model.id, "orchestrator")
        || contains_ignore_case(&model.name, "orchestrator")
}

/// Retired models are hidden from pickers but still parsed and displayed for older chats.
pub fn is_retired_model(model: &ProviderModelOption) -> bool {
    contains_word(&model.id, "hydrogen") || contains_word(&model.name, "hydrogen")
}

impl ModelFamily {
    fn names(&self) -> String {
        format!("{} {} {}", self.label, self.key, self.fallback_model_id)
    }

    fn agent_is(&self, lower: &str) -> bool {
        self.agent_id
            .as_deref()
            .is_some_and(|id| id.to_lowercase() == lower)
    }
}

/// Families strong enough to lead planning in Orchestration mode.
pub fn is_orchestrator_capable_family(family: &ModelFamily) -> bool {
    contains_any_word(
        &family.names(),
        &["neon", "carbon", "fable", "opus", "sonnet"],
    )
}

pub fn is_claude_family(family: &ModelFamily) -> bool {
    contains_any_word(
        &family.names(),
        &["claude", "fable", "opus", "sonnet", "haiku"],
    )
}

fn alias_label(name: &str) -> Option<&'static str> {
    Some(match name.to_lowercase().as_str() {
        "carbon" => "Gemini 4 Carbon",
        "neon" => "Gemini 4 Neon",
        "helium" => "Gemini 4 Helium",
        "hydrogen" => "Gemini 4 Hydrogen",
        "fable" => "Claude Fable",
        "opus" => "Claude Opus",
        "sonnet" => "Claude Sonnet",
        "haiku" => "Claude Haiku",
        "gemini-pro-orchestrator-neon" => "Orchestrator (Neon)",
        "mock-default" => "Mock ACP Agent",
        "mock-fast" => "Mock Fast",
        _ => return None,
    })
}

const POWER_ORDER: [&str; 10] = [
    "carbon", "neon", "helium", "hydrogen", "gemini", "fable", "opus", "sonnet", "haiku", "claude",
];

fn power_rank(family: &ModelFamily) -> usize {
    let names = family.names();
    POWER_ORDER
        .iter()
        .position(|word| contains_word(&names, word))
        .unwrap_or(POWER_ORDER.len())
}

pub fn sort_families_by_power(families: &mut [ModelFamily]) {
    families.sort_by_cached_key(power_rank);
}

fn claude_effort_variants(alias: &str) -> Vec<EffortVariant> {
    DEFAULT_CLAUDE_EFFORTS
        .iter()
        .map(|&id| EffortVariant {
            id,
            model_id: format!("{alias}-{}", id.as_str()),
        })
        .collect()
}

fn claude_fallback_model(alias: &str) -> String {
    let effort = if alias == "sonnet" { "high" } else { "medium" };
    format!("{alias}-{effort}")
}

fn static_claude_family(alias: &str, label: &str, agent_id: &str) -> ModelFamily {
    ModelFamily {
        key: slugify(label),
        label: label.to_string(),
        agent_id: Some(agent_id.to_string()),
        is_default: alias == "sonnet",
        supported_efforts: claude_effort_variants(alias),
        fallback_model_id: claude_fallback_model(alias),
    }
}

fn single_model_family(agent_id: &str, label: &str, model: &str, is_default: bool) -> ModelFamily {
    ModelFamily {
        key: slugify(label),
        label: label.to_string(),
        agent_id: Some(agent_id.to_string()),
        is_default,
        supported_efforts: Vec::new(),
        fallback_model_id: model.to_string(),
    }
}

fn effort_from_token(token: &str) -> Option<EffortLevel> {
    let compact: String = token
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '_')
        .flat_map(char::to_lowercase)
        .collect();
    Some(match compact.as_str() {
        "minimal" | "min" => EffortLevel::Minimal,
        "low" => EffortLevel::Low,
        "medium" | "med" => EffortLevel::Medium,
        "high" => EffortLevel::High,
        "xhigh" | "extrahigh" | "veryhigh" => EffortLevel::Xhigh,
        "max" | "maximum" | "thinking" => EffortLevel::Max,
        _ => return None,
    })
}

const PLAIN_EFFORT_TOKENS: [&str; 9] = [
    "minimal", "min", "low", "medium", "med", "high", "xhigh", "max", "maximum",
];

fn is_effort_token(token: &str, is_separator: impl Fn(char) -> bool) -> bool {
    let lower = token.to_ascii_lowercase();
    if PLAIN_EFFORT_TOKENS.contains(&lower.as_str()) {
        return true;
    }
    ["extra", "very"].iter().any(|prefix| {
        lower.strip_prefix(prefix).is_some_and(|rest| {
            rest == "high"
                || rest
                    .strip_prefix(&is_separator)
                    .is_some_and(|rest| rest == "high")
        })
    })
}

fn split_parenthesised_effort(name: &str) -> Option<(&str, EffortLevel)> {
    let (base, token) = name.strip_suffix(')')?.rsplit_once('(')?;
    let known = token.eq_ignore_ascii_case("thinking")
        || is_effort_token(token, |c| c.is_whitespace() || c == '-');
    let base = base.trim();
    (known && !base.is_empty())
        .then(|| effort_from_token(token))
        .flatten()
        .map(|effort| (base, effort))
}

fn split_suffixed_effort(name: &str) -> Option<(&str, EffortLevel)> {
    let is_separator = |c: char| c == '-' || c == '_';
    name.char_indices()
        .filter(|&(at, c)| at > 0 && is_separator(c))
        .map(|(at, _)| (&name[..at], &name[at + 1..]))
        .find(|(_, token)| is_effort_token(token, is_separator))
        .and_then(|(base, token)| Some((base.trim(), effort_from_token(token)?)))
}

fn is_version(token: &str) -> bool {
    token
        .split('.')
        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

fn prettify_model_base(base: &str) -> String {
    if let Some(alias) = alias_label(base) {
        return alias.to_string();
    }
    let mut words: Vec<String> = Vec::new();
    for token in base.split(['-', '_']).filter(|token| !token.is_empty()) {
        let numeric = token.bytes().all(|b| b.is_ascii_digit());
        match words.last_mut() {
            Some(last) if numeric && is_version(last) => {
                last.push('.');
                last.push_str(token);
            }
            _ => words.push(capitalize(token)),
        }
    }
    words.join(" ")
}

fn is_versioned_claude_id(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    let Some((name, version)) = lower
        .strip_prefix("claude-")
        .and_then(|rest| rest.split_once('-'))
    else {
        return false;
    };
    !name.is_empty()
        && name.bytes().all(|b| b.is_ascii_lowercase())
        && version
            .split('-')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedModel {
    pub base_name: String,
    pub effort: Option<EffortLevel>,
}

impl ParsedModel {
    fn new(base_name: impl Into<String>, effort: Option<EffortLevel>) -> Self {
        Self {
            base_name: base_name.into(),
            effort,
        }
    }
}

pub fn parse_model_effort(raw: &str) -> ParsedModel {
    let name = raw.trim();
    if name.is_empty() {
        return ParsedModel::new("Claude Sonnet 5.6", None);
    }
    if let Some(team) = parse_build_team(name) {
        let pair = format!(
            "{} + {}",
            short_model_name(&team.lead),
            short_model_name(&team.writer)
        );
        return ParsedModel::new(pair, None);
    }
    if let Some(alias) = alias_label(name) {
        return ParsedModel::new(alias, None);
    }
    if let Some((base, effort)) = split_parenthesised_effort(name) {
        return ParsedModel::new(alias_label(base).unwrap_or(base), Some(effort));
    }
    if let Some((base, effort)) = split_suffixed_effort(name) {
        return ParsedModel::new(prettify_model_base(base), Some(effort));
    }
    let base = if ends_with_ignore_case(name, "(latest)") {
        name[..name.len() - "(latest)".len()].trim()
    } else {
        name
    };
    if let Some(alias) = alias_label(base) {
        return ParsedModel::new(alias, None);
    }
    if is_versioned_claude_id(base) {
        return ParsedModel::new(prettify_model_base(base), None);
    }
    ParsedModel::new(base, None)
}

pub fn group_options_into_families(
    options: &[ProviderModelOption],
    agent_id: Option<&str>,
) -> Vec<ModelFamily> {
    let mut families: Vec<ModelFamily> = Vec::new();
    for option in options {
        let id = option.id.trim();
        if id.is_empty() || is_orchestrator_model(option) || is_retired_model(option) {
            continue;
        }
        let by_name = parse_model_effort(non_empty(&option.name).unwrap_or(id));
        let by_id = parse_model_effort(id);
        let label = [by_name.base_name, by_id.base_name]
            .into_iter()
            .find(|label| !label.is_empty())
            .unwrap_or_else(|| id.to_string());
        let effort = by_name.effort.or(by_id.effort);
        let key = slugify(&label);

        let index = match families.iter().position(|family| family.key == key) {
            Some(index) => index,
            None => {
                families.push(ModelFamily {
                    key,
                    label,
                    agent_id: agent_id.map(str::to_string),
                    fallback_model_id: id.to_string(),
                    ..ModelFamily::default()
                });
                families.len() - 1
            }
        };
        let family = &mut families[index];
        family.is_default |= option.is_default;

        let Some(effort) = effort else {
            family.fallback_model_id = id.to_string();
            continue;
        };
        if option.is_default || (effort == EffortLevel::Medium && !family.is_default) {
            family.fallback_model_id = id.to_string();
        }
        match family
            .supported_efforts
            .binary_search_by_key(&effort, |variant| variant.id)
        {
            Ok(at) => family.supported_efforts[at].model_id = id.to_string(),
            Err(at) => family.supported_efforts.insert(
                at,
                EffortVariant {
                    id: effort,
                    model_id: id.to_string(),
                },
            ),
        }
    }
    families
}

fn ensure_default(families: &mut [ModelFamily], preferred: &str) {
    if families.iter().any(|family| family.is_default) {
        return;
    }
    let index = families
        .iter()
        .position(|family| contains_ignore_case(&family.label, preferred))
        .unwrap_or(0);
    if let Some(family) = families.get_mut(index) {
        family.is_default = true;
    }
}

// why: a static or legacy list returns bare Claude ids, which must still offer effort stops.
fn with_claude_efforts(family: ModelFamily) -> ModelFamily {
    if family.supported_efforts.len() >= 2 {
        return family;
    }
    let base = parse_model_effort(&family.fallback_model_id)
        .base_name
        .to_lowercase();
    let Some(alias) = CLAUDE_TIERS
        .iter()
        .find(|tier| base.contains(**tier) || family.fallback_model_id.eq_ignore_ascii_case(tier))
    else {
        return family;
    };
    ModelFamily {
        supported_efforts: claude_effort_variants(alias),
        fallback_model_id: claude_fallback_model(alias),
        ..family
    }
}

fn is_claude_agent_id(lower: &str) -> bool {
    lower == CLAUDE_AGENT || lower == "claude-cli"
}

pub fn build_model_families_for_agent(
    agent_id: &str,
    provider_models: Option<&IntegrationsModelsResponse>,
    agents: &[AgentStatusView],
) -> Vec<ModelFamily> {
    let id = non_empty(agent_id)
        .unwrap_or(ANTIGRAVITY_AGENT)
        .trim()
        .to_lowercase();

    if id == "mock" {
        return vec![
            single_model_family("mock", "Mock ACP Agent", "mock-default", true),
            single_model_family("mock", "Mock Fast", "mock-fast", false),
        ];
    }

    if is_claude_agent_id(&id) {
        let live = provider_models.map_or(&[][..], |p| &p.claude_code.models);
        if live.is_empty() {
            return vec![
                static_claude_family("fable", "Claude Fable 5.2", &id),
                static_claude_family("opus", "Claude Opus 5.6", &id),
                static_claude_family("sonnet", "Claude Sonnet 5.6", &id),
                static_claude_family("haiku", "Claude Haiku 5.5", &id),
            ];
        }
        let mut families = group_options_into_families(live, Some(&id));
        sort_families_by_power(&mut families);
        let mut families: Vec<_> = families.into_iter().map(with_claude_efforts).collect();
        ensure_default(&mut families, "sonnet");
        return families;
    }

    if id == ANTIGRAVITY_AGENT {
        let live = provider_models.map_or(&[][..], |p| &p.antigravity.models);
        if live.is_empty() {
            return vec![
                single_model_family(ANTIGRAVITY_AGENT, "Gemini 4 Carbon", "carbon", false),
                single_model_family(ANTIGRAVITY_AGENT, "Gemini 4 Neon", "neon", true),
                single_model_family(ANTIGRAVITY_AGENT, "Gemini 4 Helium", "helium", false),
            ];
        }
        let mut families = group_options_into_families(live, Some(ANTIGRAVITY_AGENT));
        sort_families_by_power(&mut families);
        ensure_default(&mut families, "neon");
        return families;
    }

    let model = agents
        .iter()
        .find(|agent| agent.id == agent_id)
        .and_then(|agent| non_empty(agent.default_model.trim()))
        .unwrap_or("default");
    let parsed = parse_model_effort(model).base_name;
    let label = non_empty(&parsed).unwrap_or(model);
    vec![single_model_family(agent_id, label, model, true)]
}

pub fn is_antigravity_detected(
    provider_models: Option<&IntegrationsModelsResponse>,
    agents: &[AgentStatusView],
    integrations: Option<&IntegrationsStatusResponse>,
) -> bool {
    let agent = agents
        .iter()
        .find(|agent| agent.id.trim().eq_ignore_ascii_case(ANTIGRAVITY_AGENT));
    if agent.is_some_and(|agent| !agent.enabled) {
        return false;
    }
    provider_models
        .map(|p| p.antigravity.available)
        .or(integrations.map(|i| i.antigravity.available))
        .or(agent.map(|agent| agent.available))
        .unwrap_or(true)
}

fn is_claude_agent(agent: &AgentStatusView) -> bool {
    is_claude_agent_id(&agent.id.trim().to_lowercase())
}

pub fn is_claude_detected(
    provider_models: Option<&IntegrationsModelsResponse>,
    agents: &[AgentStatusView],
    integrations: Option<&IntegrationsStatusResponse>,
) -> bool {
    if agents
        .iter()
        .find(|agent| is_claude_agent(agent))
        .is_some_and(|agent| !agent.enabled)
    {
        return false;
    }
    provider_models
        .map(|p| p.claude_code.available)
        .or(integrations.map(|i| i.claude_code.available))
        .unwrap_or(false)
}

pub fn resolve_claude_agent_id(agents: &[AgentStatusView]) -> &str {
    agents
        .iter()
        .find(|agent| is_claude_agent(agent) && agent.enabled)
        .map_or(CLAUDE_AGENT, |agent| &agent.id)
}

/// Models across every detected provider. With both detected, Claude models come from Claude Code
/// and Antigravity adds only its own; enabled custom agents are appended.
pub fn build_unified_model_families(
    provider_models: Option<&IntegrationsModelsResponse>,
    agents: &[AgentStatusView],
    integrations: Option<&IntegrationsStatusResponse>,
) -> Vec<ModelFamily> {
    let agy = is_antigravity_detected(provider_models, agents, integrations);
    let claude = is_claude_detected(provider_models, agents, integrations);
    let families_for = |id: &str| build_model_families_for_agent(id, provider_models, agents);
    let without_default = |family: ModelFamily| ModelFamily {
        is_default: false,
        ..family
    };

    let mut combined = Vec::new();
    if claude {
        combined.extend(families_for(resolve_claude_agent_id(agents)));
        if agy {
            combined.extend(
                families_for(ANTIGRAVITY_AGENT)
                    .into_iter()
                    .filter(|family| !is_claude_family(family))
                    .map(without_default),
            );
        }
    } else if agy {
        combined.extend(families_for(ANTIGRAVITY_AGENT));
    }

    for agent in agents.iter().filter(|a| a.enabled && a.available) {
        let is_builtin =
            is_claude_agent(agent) || agent.id.trim().eq_ignore_ascii_case(ANTIGRAVITY_AGENT);
        if !is_builtin {
            combined.extend(families_for(&agent.id).into_iter().map(without_default));
        }
    }

    if combined.is_empty() {
        combined = families_for(ANTIGRAVITY_AGENT);
    }

    let mut seen_default = false;
    for family in &mut combined {
        family.is_default &= !seen_default;
        seen_default |= family.is_default;
    }
    combined
}

// why: Only planned builds run as a pair; a build without a plan goes straight to the writer.
pub fn resolve_direct_build_model(build_model: &str) -> String {
    parse_build_team(build_model).map_or_else(|| build_model.to_string(), |team| team.writer)
}

fn closest_variant(supported: &[EffortVariant], desired: EffortLevel) -> Option<&EffortVariant> {
    supported
        .iter()
        .min_by_key(|variant| variant.id.distance(desired))
}

pub fn resolve_model_for_effort(family: &ModelFamily, effort: EffortLevel) -> String {
    closest_variant(&family.supported_efforts, effort)
        .map_or(&family.fallback_model_id, |variant| &variant.model_id)
        .clone()
}

pub fn resolve_effort_for_model<'a>(
    model_id: &str,
    family: Option<&'a ModelFamily>,
    fallback: EffortLevel,
) -> Option<&'a EffortVariant> {
    let supported = &family?.supported_efforts;
    if supported.len() < 2 {
        return None;
    }
    let id = model_id.trim();
    supported
        .iter()
        .find(|variant| variant.model_id.eq_ignore_ascii_case(id))
        .or_else(|| {
            let effort = parse_model_effort(model_id).effort.unwrap_or(fallback);
            closest_variant(supported, effort)
        })
}

pub fn find_family_for_model<'a>(
    model_id: &str,
    families: impl IntoIterator<Item = &'a ModelFamily>,
    preferred_agent_id: Option<&str>,
) -> Option<&'a ModelFamily> {
    let mut ordered: Vec<&ModelFamily> = families.into_iter().collect();
    let target = model_id.trim();
    if target.is_empty() {
        return ordered
            .iter()
            .find(|family| family.is_default)
            .or(ordered.first())
            .copied();
    }
    let preferred = preferred_agent_id.map(|id| id.trim().to_lowercase());
    if let Some(preferred) = preferred.as_deref().and_then(non_empty) {
        ordered.sort_by_key(|family| !family.agent_is(preferred));
    }

    let listed = ordered.iter().find(|family| {
        family.fallback_model_id.eq_ignore_ascii_case(target)
            || family
                .supported_efforts
                .iter()
                .any(|variant| variant.model_id.eq_ignore_ascii_case(target))
    });
    if listed.is_some() {
        return listed.copied();
    }

    let lower = target.to_lowercase();
    let base = parse_model_effort(target).base_name;
    let key = slugify(&base);
    let named = ordered.iter().find(|family| family.key == key).or_else(|| {
        ordered.iter().find(|family| {
            family.label.to_lowercase().contains(&lower) || lower.contains(&family.key)
        })
    });
    if named.is_some() {
        return named.copied();
    }

    // why: "claude-opus-5-5-high" from another provider still belongs to the listed Claude Opus.
    CLAUDE_TIERS
        .iter()
        .filter(|tier| contains_ignore_case(&base, tier))
        .find_map(|tier| {
            ordered
                .iter()
                .find(|family| contains_ignore_case(&family.label, tier))
        })
        .copied()
}

fn format_model_name(raw: &str) -> String {
    let parsed = parse_model_effort(raw);
    match parsed.effort {
        Some(effort) => format!("{} ({})", parsed.base_name, effort.label()),
        None => parsed.base_name,
    }
}

/// `gemini-4-helium-xhigh` reads as `Gemini 4 Helium (Extra High)`; an empty id stays empty.
pub fn format_task_model_label(
    model_id: &str,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> String {
    let id = model_id.trim();
    if id.is_empty() {
        return String::new();
    }
    let live_name = provider_models
        .and_then(|p| {
            p.antigravity
                .models
                .iter()
                .chain(&p.claude_code.models)
                .find(|model| model.id.eq_ignore_ascii_case(id))
        })
        .and_then(|model| non_empty(model.name.trim()));
    format_model_name(live_name.unwrap_or(id))
}

const MODEL_TIER_NAMES: [&str; 10] = [
    "fable", "opus", "sonnet", "haiku", "carbon", "neon", "helium", "hydrogen", "argon", "grok",
];

/// `claude-opus-5-5` reads as `Opus`; unrecognised ids are shown verbatim.
pub fn short_model_name(model: &str) -> String {
    MODEL_TIER_NAMES
        .iter()
        .find(|tier| contains_between_letters(model, tier))
        .map_or_else(|| model.to_string(), |tier| capitalize(tier))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskModelDisplay {
    pub label: String,
    pub full_label: String,
    pub brand: ModelBrand,
}

pub fn format_compact_task_model_label(
    model_id: &str,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> Option<TaskModelDisplay> {
    let id = model_id.trim();
    if id.is_empty() {
        return None;
    }
    if let Some(team) = parse_build_team(id) {
        return Some(TaskModelDisplay {
            label: format_task_model_label(id, None),
            full_label: format!(
                "{} leads, {} writes",
                format_task_model_label(&team.lead, provider_models),
                format_task_model_label(&team.writer, provider_models)
            ),
            brand: model_brand(&team.lead),
        });
    }
    let label = format_task_model_label(id, provider_models);
    if label.is_empty() {
        return None;
    }
    Some(TaskModelDisplay {
        brand: model_brand(&format!("{label} {id}")),
        full_label: label.clone(),
        label,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelOptionGroup {
    Presets,
    Claude,
    Gemini,
    Other,
}

impl ModelOptionGroup {
    pub fn label(self) -> &'static str {
        match self {
            Self::Presets => "Presets",
            Self::Claude => "Claude",
            Self::Gemini => "Gemini",
            Self::Other => "Other models",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideChatModelOption {
    pub value: String,
    pub label: String,
    pub subtitle: Option<String>,
    pub group: ModelOptionGroup,
    pub brand: ModelBrand,
}

fn model_part(value: &str) -> &str {
    value.split_once("::").map_or(value, |(_, id)| id.trim())
}

fn unlisted_model_label(
    value: &str,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> (String, ModelBrand) {
    let part = model_part(value);
    let formatted = format_task_model_label(part, provider_models);
    let label = non_empty(&formatted).unwrap_or(value).to_string();
    let brand = model_brand(&format!("{label} {part}"));
    (label, brand)
}

pub fn build_side_chat_model_options(
    families: &[ModelFamily],
    task_model_label: &str,
    fast_model_label: &str,
    has_fast_model: bool,
    current_value: &str,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> Vec<SideChatModelOption> {
    let mut options = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |option: SideChatModelOption| {
        if seen.insert(option.value.to_lowercase()) {
            options.push(option);
        }
    };
    let preset = |value: &str, label: &str, model_label: &str| SideChatModelOption {
        value: value.to_string(),
        label: label.to_string(),
        subtitle: non_empty(model_label).map(str::to_string),
        group: ModelOptionGroup::Presets,
        brand: model_brand(model_label),
    };

    add(preset("", "Default", task_model_label));
    if has_fast_model || current_value.eq_ignore_ascii_case("fast") {
        add(preset("fast", "Fast", fast_model_label));
    }

    for family in families {
        let agent_id = family
            .agent_id
            .as_deref()
            .and_then(non_empty)
            .unwrap_or(ANTIGRAVITY_AGENT);
        let brand = model_brand(&family.names());
        let group = match brand {
            ModelBrand::Claude => ModelOptionGroup::Claude,
            ModelBrand::Gemini => ModelOptionGroup::Gemini,
            ModelBrand::Grok | ModelBrand::Default => ModelOptionGroup::Other,
        };
        let option = |model_id: &str, label: String| SideChatModelOption {
            value: format!("{agent_id}::{model_id}"),
            label,
            subtitle: None,
            group,
            brand,
        };
        for variant in &family.supported_efforts {
            let label = format!("{} ({})", family.label, variant.id.label());
            add(option(&variant.model_id, label));
        }
        if family.supported_efforts.is_empty() {
            add(option(&family.fallback_model_id, family.label.clone()));
        }
    }

    let current = current_value.trim();
    if !current.is_empty() {
        let (label, brand) = unlisted_model_label(current, provider_models);
        add(SideChatModelOption {
            value: current.to_string(),
            label,
            subtitle: None,
            group: ModelOptionGroup::Other,
            brand,
        });
    }
    options
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideChatModelDisplay {
    pub label: String,
    pub tag: Option<&'static str>,
    pub brand: ModelBrand,
    pub title: String,
}

pub fn resolve_side_chat_model_display(
    model_value: &str,
    options: &[SideChatModelOption],
    task_model_label: &str,
    fast_model_label: &str,
    provider_models: Option<&IntegrationsModelsResponse>,
) -> SideChatModelDisplay {
    let value = model_value.trim();
    if value.is_empty() {
        let label = non_empty(task_model_label).unwrap_or("Default");
        return SideChatModelDisplay {
            label: label.to_string(),
            tag: (label != "Default").then_some("Default"),
            brand: model_brand(task_model_label),
            title: format!("Model: Default ({label})"),
        };
    }
    if value.eq_ignore_ascii_case("fast") {
        let label = non_empty(fast_model_label).unwrap_or("Fast");
        return SideChatModelDisplay {
            label: label.to_string(),
            tag: (label != "Fast" && label != "Sub model").then_some("Fast"),
            brand: model_brand(fast_model_label),
            title: format!("Model: Fast ({label})"),
        };
    }
    let (label, brand) = options
        .iter()
        .find(|option| option.value.eq_ignore_ascii_case(value))
        .map(|option| (option.label.clone(), option.brand))
        .unwrap_or_else(|| unlisted_model_label(value, provider_models));
    SideChatModelDisplay {
        title: format!("Model: {label}"),
        label,
        tag: None,
        brand,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_protocol::ProviderModelsGroup;

    fn group(models: &[(&str, &str)], default_id: &str) -> ProviderModelsGroup {
        ProviderModelsGroup {
            available: true,
            models: models
                .iter()
                .map(|(id, name)| ProviderModelOption {
                    id: id.to_string(),
                    name: name.to_string(),
                    is_default: *id == default_id,
                    ..ProviderModelOption::default()
                })
                .collect(),
            ..ProviderModelsGroup::default()
        }
    }

    fn live_agy() -> IntegrationsModelsResponse {
        IntegrationsModelsResponse {
            antigravity: group(
                &[
                    ("gemini-4-neon-high", "Gemini 4 Neon (High)"),
                    ("gemini-4-neon-xhigh", "Gemini 4 Neon (XHigh)"),
                    ("gemini-4-neon-medium", "Gemini 4 Neon (Medium)"),
                    ("gemini-4-neon-low", "Gemini 4 Neon (Low)"),
                    ("gemini-4-carbon-medium", "Gemini 4 Carbon (Medium)"),
                    ("gemini-4-carbon-high", "Gemini 4 Carbon (High)"),
                    ("gemini-4-carbon-low", "Gemini 4 Carbon (Low)"),
                    ("gemini-4-helium-high", "Gemini 4 Helium (High)"),
                    ("gemini-4-helium-xhigh", "Gemini 4 Helium (XHigh)"),
                    ("gemini-4-helium-medium", "Gemini 4 Helium (Medium)"),
                    ("gemini-4-helium-low", "Gemini 4 Helium (Low)"),
                    ("gemini-4-hydrogen-high", "Gemini 4 Hydrogen (High)"),
                    ("gemini-4-hydrogen-xhigh", "Gemini 4 Hydrogen (XHigh)"),
                    ("gemini-4-hydrogen-medium", "Gemini 4 Hydrogen (Medium)"),
                    ("gemini-4-hydrogen-low", "Gemini 4 Hydrogen (Low)"),
                    ("gemini-pro-orchestrator-neon", "Orchestrator (Neon)"),
                    ("gemini-pro-orchestrator", "Orchestrator (Carbon)"),
                    ("gemini-pro-orchestrator-argon", "Orchestrator (Argon)"),
                    ("claude-opus-5-5-low", "Claude Opus 5.5 (Low)"),
                    ("claude-opus-5-5-medium", "Claude Opus 5.5 (Medium)"),
                    ("claude-opus-5-5-high", "Claude Opus 5.5 (High)"),
                    ("claude-sonnet-5-5-low", "Claude Sonnet 5.5 (Low)"),
                    ("claude-sonnet-5-5-medium", "Claude Sonnet 5.5 (Medium)"),
                    ("claude-sonnet-5-5-high", "Claude Sonnet 5.5 (High)"),
                ],
                "gemini-4-neon-high",
            ),
            claude_code: group(&[], ""),
            fetched_at: String::new(),
        }
    }

    fn agy_families() -> Vec<ModelFamily> {
        build_model_families_for_agent("agy", Some(&live_agy()), &[])
    }

    fn labelled<'a>(families: &'a [ModelFamily], label: &str) -> &'a ModelFamily {
        families.iter().find(|f| f.label == label).unwrap()
    }

    fn efforts(family: &ModelFamily) -> Vec<&'static str> {
        family
            .supported_efforts
            .iter()
            .map(|v| v.id.as_str())
            .collect()
    }

    fn routes(families: &[ModelFamily]) -> Vec<(&str, &str)> {
        families
            .iter()
            .map(|f| (f.label.as_str(), f.agent_id.as_deref().unwrap()))
            .collect()
    }

    fn defaults(families: &[ModelFamily]) -> Vec<&str> {
        families
            .iter()
            .filter(|f| f.is_default)
            .map(|f| f.label.as_str())
            .collect()
    }

    #[test]
    fn deduplicates_effort_suffixes_and_lists_supported_efforts_per_model() {
        let families = agy_families();
        let labels: Vec<_> = families.iter().map(|f| f.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Gemini 4 Carbon",
                "Gemini 4 Neon",
                "Gemini 4 Helium",
                "Claude Opus 5.5",
                "Claude Sonnet 5.5"
            ]
        );
        assert!(families.iter().all(|f| {
            !contains_ignore_case(&f.names(), "orchestrator")
                && !contains_ignore_case(&f.names(), "hydrogen")
        }));

        let neon = labelled(&families, "Gemini 4 Neon");
        assert!(neon.is_default);
        assert_eq!(efforts(neon), ["low", "medium", "high", "xhigh"]);
        assert_eq!(
            efforts(labelled(&families, "Gemini 4 Carbon")),
            ["low", "medium", "high"]
        );
        assert_eq!(
            efforts(labelled(&families, "Gemini 4 Helium")),
            ["low", "medium", "high", "xhigh"]
        );
        assert_eq!(
            efforts(labelled(&families, "Claude Opus 5.5")),
            ["low", "medium", "high"]
        );

        let capable: Vec<_> = families
            .iter()
            .filter(|f| is_orchestrator_capable_family(f))
            .map(|f| f.label.as_str())
            .collect();
        assert_eq!(
            capable,
            [
                "Gemini 4 Carbon",
                "Gemini 4 Neon",
                "Claude Opus 5.5",
                "Claude Sonnet 5.5"
            ]
        );
    }

    #[test]
    fn clamps_an_unsupported_effort_to_the_nearest_one() {
        let families = agy_families();
        let carbon = labelled(&families, "Gemini 4 Carbon");
        assert_eq!(
            resolve_model_for_effort(carbon, EffortLevel::Xhigh),
            "gemini-4-carbon-high"
        );
        assert_eq!(
            resolve_model_for_effort(carbon, EffortLevel::Low),
            "gemini-4-carbon-low"
        );
    }

    #[test]
    fn formats_and_parses_effort_names_in_full_english() {
        assert_eq!(
            EffortLevel::ALL.map(EffortLevel::label),
            ["Minimal", "Low", "Medium", "High", "Extra High", "Maximum"]
        );
        let families = agy_families();
        let neon = labelled(&families, "Gemini 4 Neon");
        let labels: Vec<_> = neon
            .supported_efforts
            .iter()
            .map(|v| v.id.label())
            .collect();
        assert_eq!(labels, ["Low", "Medium", "High", "Extra High"]);
        let resolved =
            resolve_effort_for_model("gemini-4-neon-xhigh", Some(neon), EffortLevel::Medium);
        assert_eq!(resolved.unwrap().id.label(), "Extra High");

        for (raw, base, effort) in [
            (
                "Gemini 4 Neon (Extra High)",
                "Gemini 4 Neon",
                Some(EffortLevel::Xhigh),
            ),
            (
                "Claude Opus 5.5 (Maximum)",
                "Claude Opus 5.5",
                Some(EffortLevel::Max),
            ),
            (
                "gemini-4-neon-maximum",
                "Gemini 4 Neon",
                Some(EffortLevel::Max),
            ),
            (
                "claude-opus-5-6-high",
                "Claude Opus 5.6",
                Some(EffortLevel::High),
            ),
            ("claude-sonnet-5-6", "Claude Sonnet 5.6", None),
            (
                "gemini-4-neon-extra-high",
                "Gemini 4 Neon",
                Some(EffortLevel::Xhigh),
            ),
            ("Claude Opus (latest)", "Claude Opus", None),
            ("モデル-high", "モデル", Some(EffortLevel::High)),
            ("", "Claude Sonnet 5.6", None),
        ] {
            assert_eq!(
                parse_model_effort(raw),
                ParsedModel::new(base, effort),
                "{raw}"
            );
        }
    }

    #[test]
    fn only_antigravity_routes_claude_models_through_its_membership() {
        let mut models = live_agy();
        models.claude_code.available = false;
        let families = build_unified_model_families(Some(&models), &[], None);
        assert_eq!(
            routes(&families),
            [
                ("Gemini 4 Carbon", "agy"),
                ("Gemini 4 Neon", "agy"),
                ("Gemini 4 Helium", "agy"),
                ("Claude Opus 5.5", "agy"),
                ("Claude Sonnet 5.5", "agy"),
            ]
        );
        assert_eq!(defaults(&families), ["Gemini 4 Neon"]);
    }

    #[test]
    fn with_both_detected_claude_code_comes_first_with_sonnet_default() {
        let models = IntegrationsModelsResponse {
            claude_code: group(
                &[
                    ("sonnet-medium", "Claude Sonnet 5.6 (Medium)"),
                    ("sonnet-high", "Claude Sonnet 5.6 (High)"),
                    ("opus-low", "Claude Opus 5.6 (Low)"),
                    ("opus-medium", "Claude Opus 5.6 (Medium)"),
                    ("opus-high", "Claude Opus 5.6 (High)"),
                    ("opus-xhigh", "Claude Opus 5.6 (Extra High)"),
                    ("opus-max", "Claude Opus 5.6 (Maximum)"),
                    ("fable-low", "Claude Fable 5.2 (Low)"),
                    ("fable-high", "Claude Fable 5.2 (High)"),
                    ("haiku-low", "Claude Haiku 5.5 (Low)"),
                    ("haiku-high", "Claude Haiku 5.5 (High)"),
                ],
                "sonnet-high",
            ),
            ..live_agy()
        };
        let families = build_unified_model_families(Some(&models), &[], None);
        assert_eq!(
            routes(&families),
            [
                ("Claude Fable 5.2", "claude"),
                ("Claude Opus 5.6", "claude"),
                ("Claude Sonnet 5.6", "claude"),
                ("Claude Haiku 5.5", "claude"),
                ("Gemini 4 Carbon", "agy"),
                ("Gemini 4 Neon", "agy"),
                ("Gemini 4 Helium", "agy"),
            ]
        );
        assert_eq!(defaults(&families), ["Claude Sonnet 5.6"]);

        let opus = labelled(&families, "Claude Opus 5.6");
        assert_eq!(efforts(opus), ["low", "medium", "high", "xhigh", "max"]);
        assert_eq!(
            resolve_model_for_effort(opus, EffortLevel::Xhigh),
            "opus-xhigh"
        );

        let matched = find_family_for_model("claude-opus-5-5-high", &families, Some("claude"));
        assert_eq!(matched, Some(opus));
    }

    #[test]
    fn bare_claude_aliases_still_get_effort_stops_in_power_order() {
        let mut models = live_agy();
        models.antigravity = ProviderModelsGroup::default();
        models.claude_code = group(
            &[
                ("sonnet", "Claude Sonnet (latest)"),
                ("opus", "Claude Opus (latest)"),
                ("fable", "Claude Fable (latest)"),
                ("haiku", "Claude Haiku (latest)"),
            ],
            "sonnet",
        );
        let families = build_unified_model_families(Some(&models), &[], None);
        assert_eq!(
            routes(&families),
            [
                ("Claude Fable", "claude"),
                ("Claude Opus", "claude"),
                ("Claude Sonnet", "claude"),
                ("Claude Haiku", "claude"),
            ]
        );
        assert_eq!(defaults(&families), ["Claude Sonnet"]);
        for family in &families {
            assert_eq!(efforts(family), ["low", "medium", "high", "xhigh", "max"]);
        }
    }

    #[test]
    fn a_build_without_a_plan_goes_straight_to_the_team_writer() {
        assert_eq!(
            resolve_direct_build_model("opus-orchestrator-max"),
            "sonnet-high"
        );
        assert_eq!(
            resolve_direct_build_model("orchestrator:gemini-neon-high+gemini-helium-low"),
            "gemini-helium-low"
        );
        assert_eq!(resolve_direct_build_model("opus-high"), "opus-high");
    }

    fn named_models() -> IntegrationsModelsResponse {
        IntegrationsModelsResponse {
            antigravity: group(
                &[
                    ("gemini-pro-orchestrator-neon", "Orchestrator (Neon)"),
                    (
                        "gemini-pro-orchestrator-carbon",
                        "Gemini Pro Orchestrator (Carbon)",
                    ),
                    ("gemini-4-neon-high", "Gemini 4 Neon (High)"),
                    ("gemini-4-helium-xhigh", "Gemini 4 Helium (XHigh)"),
                    ("gemini-4-helium-medium", "Gemini 4 Helium (Medium)"),
                    ("gemini-4-carbon-high", "Gemini 4 Carbon (High)"),
                ],
                "",
            ),
            claude_code: group(
                &[
                    ("claude-opus-5-5-high", "Claude Opus 5.5 (High)"),
                    ("claude-opus-5-5-max", "Claude Opus 5.5 (Max)"),
                ],
                "",
            ),
            fetched_at: String::new(),
        }
    }

    #[test]
    fn formats_task_models_with_full_effort_labels() {
        let live = named_models();
        for (id, live, label) in [
            (
                "gemini-pro-orchestrator-neon",
                Some(&live),
                "Orchestrator (Neon)",
            ),
            ("gemini-pro-orchestrator-neon", None, "Orchestrator (Neon)"),
            ("gemini-4-neon-high", None, "Gemini 4 Neon (High)"),
            (
                "gemini-4-helium-xhigh",
                Some(&live),
                "Gemini 4 Helium (Extra High)",
            ),
            (
                "gemini-4-helium-xhigh",
                None,
                "Gemini 4 Helium (Extra High)",
            ),
            (
                "claude-opus-5-5-max",
                Some(&live),
                "Claude Opus 5.5 (Maximum)",
            ),
            ("gemini-4-helium-minimal", None, "Gemini 4 Helium (Minimal)"),
            ("gemini-4-helium-medium", None, "Gemini 4 Helium (Medium)"),
            (
                "orchestrator:gemini-neon-high+gemini-helium-high",
                None,
                "Neon + Helium",
            ),
            ("opus-orchestrator-max", None, "Opus + Sonnet"),
            ("", None, ""),
        ] {
            assert_eq!(format_task_model_label(id, live), label, "{id}");
        }
    }

    #[test]
    fn formats_unabbreviated_labels_and_brands_for_the_threads_dock() {
        use ModelBrand::{Claude, Default, Gemini};
        let live = named_models();
        for (id, live, label, brand) in [
            (
                "gemini-4-neon-high",
                Some(&live),
                "Gemini 4 Neon (High)",
                Gemini,
            ),
            (
                "gemini-4-helium-xhigh",
                Some(&live),
                "Gemini 4 Helium (Extra High)",
                Gemini,
            ),
            (
                "gemini-4-helium-medium",
                Some(&live),
                "Gemini 4 Helium (Medium)",
                Gemini,
            ),
            (
                "gemini-4-carbon-high",
                Some(&live),
                "Gemini 4 Carbon (High)",
                Gemini,
            ),
            (
                "gemini-pro-orchestrator-neon",
                Some(&live),
                "Orchestrator (Neon)",
                Gemini,
            ),
            (
                "gemini-pro-orchestrator-neon",
                None,
                "Orchestrator (Neon)",
                Gemini,
            ),
            (
                "gemini-pro-orchestrator-carbon",
                Some(&live),
                "Gemini Pro Orchestrator (Carbon)",
                Gemini,
            ),
            (
                "claude-opus-5-5-high",
                Some(&live),
                "Claude Opus 5.5 (High)",
                Claude,
            ),
            (
                "claude-opus-5-6-high",
                None,
                "Claude Opus 5.6 (High)",
                Claude,
            ),
            (
                "claude-sonnet-5-6-medium",
                None,
                "Claude Sonnet 5.6 (Medium)",
                Claude,
            ),
            ("sonnet", None, "Claude Sonnet", Claude),
            ("claude-sonnet", None, "claude-sonnet", Claude),
            ("custom-agent-v2", None, "custom-agent-v2", Default),
        ] {
            assert_eq!(
                format_compact_task_model_label(id, live),
                Some(TaskModelDisplay {
                    label: label.to_string(),
                    full_label: label.to_string(),
                    brand
                }),
                "{id}"
            );
        }
        assert_eq!(format_compact_task_model_label("", Some(&live)), None);

        for id in [
            "gemini-4-helium-xhigh",
            "gemini-4-neon-xhigh",
            "gemini-4-helium-medium",
            "gemini-4-helium-minimal",
            "claude-opus-5-5-max",
            "gemini-pro-orchestrator-neon",
        ] {
            let shown = format_compact_task_model_label(id, Some(&live)).unwrap();
            let abbreviations = ["XHigh", "Orch", "Med", "Min", "Max"];
            assert!(!contains_any_word(&shown.label, &abbreviations), "{id}");
            assert!(
                !contains_any_word(&shown.full_label, &abbreviations),
                "{id}"
            );
        }
    }

    #[test]
    fn labels_teams_by_their_pair_tinted_by_the_lead() {
        assert_eq!(
            format_compact_task_model_label("orchestrator:gemini-neon-high+sonnet-high", None),
            Some(TaskModelDisplay {
                label: "Neon + Sonnet".into(),
                full_label: "Gemini Neon (High) leads, Claude Sonnet (High) writes".into(),
                brand: ModelBrand::Gemini
            })
        );
        assert_eq!(
            format_compact_task_model_label("opus-orchestrator-high", None),
            Some(TaskModelDisplay {
                label: "Opus + Sonnet".into(),
                full_label: "Claude Opus (High) leads, Claude Sonnet (High) writes".into(),
                brand: ModelBrand::Claude
            })
        );
    }

    fn picker_families() -> [ModelFamily; 2] {
        let variant = |id: EffortLevel, model_id: &str| EffortVariant {
            id,
            model_id: model_id.to_string(),
        };
        [
            ModelFamily {
                key: "claude-sonnet-5-6".into(),
                label: "Claude Sonnet 5.6".into(),
                agent_id: Some("claude".into()),
                is_default: true,
                supported_efforts: vec![
                    variant(EffortLevel::Medium, "sonnet-medium"),
                    variant(EffortLevel::High, "sonnet-high"),
                ],
                fallback_model_id: "sonnet-high".into(),
            },
            single_model_family("agy", "Gemini 4 Neon", "neon", false),
        ]
    }

    #[test]
    fn side_chat_options_list_presets_then_exact_models_by_provider() {
        let options = build_side_chat_model_options(
            &picker_families(),
            "Claude Sonnet 5.6 (High)",
            "Claude Haiku 5.5 (Low)",
            true,
            "",
            None,
        );
        let values: Vec<_> = options.iter().map(|o| o.value.as_str()).collect();
        assert_eq!(
            values,
            [
                "",
                "fast",
                "claude::sonnet-medium",
                "claude::sonnet-high",
                "agy::neon"
            ]
        );
        assert_eq!(options[2].group, ModelOptionGroup::Claude);
        assert_eq!(options[4].group, ModelOptionGroup::Gemini);
    }

    #[test]
    fn side_chat_keeps_unknown_overrides_and_omits_an_unconfigured_fast() {
        let value = "custom-agent::my-model-high";
        let options = build_side_chat_model_options(
            &picker_families(),
            "Gemini 4 Neon",
            "Fast",
            false,
            value,
            None,
        );
        assert!(options.iter().all(|o| o.value != "fast"));
        let custom = options.iter().find(|o| o.value == value).unwrap();
        assert_eq!(custom.label, "My Model (High)");

        let display = |value: &str| {
            resolve_side_chat_model_display(value, &options, "Gemini 4 Neon", "Fast", None)
        };
        let default = display("");
        assert_eq!(default.label, "Gemini 4 Neon");
        assert_eq!(default.tag, Some("Default"));
        assert_eq!(default.brand, ModelBrand::Gemini);
        let exact = display("claude::sonnet-high");
        assert_eq!(exact.label, "Claude Sonnet 5.6 (High)");
        assert_eq!(exact.tag, None);
        assert_eq!(exact.brand, ModelBrand::Claude);
    }
}
