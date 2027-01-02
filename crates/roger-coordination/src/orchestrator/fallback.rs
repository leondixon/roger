use super::bus::{
    infer_slot_for_task, resolve_model_for_slot, sync_active_orchestrator_chat_model,
    DEFAULT_ORCHESTRATOR_3D_BUILD_AGENT, DEFAULT_ORCHESTRATOR_3D_BUILD_MODEL,
    DEFAULT_ORCHESTRATOR_3D_DESIGN_AGENT, DEFAULT_ORCHESTRATOR_3D_DESIGN_MODEL,
    DEFAULT_ORCHESTRATOR_CHAT_AGENT, DEFAULT_ORCHESTRATOR_CHAT_FAST_AGENT,
    DEFAULT_ORCHESTRATOR_CHAT_FAST_MODEL, DEFAULT_ORCHESTRATOR_CHAT_MODEL,
    DEFAULT_ORCHESTRATOR_DEFINE_AGENT, DEFAULT_ORCHESTRATOR_DEFINE_MODEL,
    DEFAULT_ORCHESTRATOR_DISPATCH_AGENT, DEFAULT_ORCHESTRATOR_DISPATCH_MODEL,
    DEFAULT_ORCHESTRATOR_EASY_AGENT, DEFAULT_ORCHESTRATOR_EASY_MODEL,
    DEFAULT_ORCHESTRATOR_HARDEST_AGENT, DEFAULT_ORCHESTRATOR_HARDEST_MODEL,
    DEFAULT_ORCHESTRATOR_HARD_AGENT, DEFAULT_ORCHESTRATOR_HARD_MODEL,
    DEFAULT_ORCHESTRATOR_MEDIUM_AGENT, DEFAULT_ORCHESTRATOR_MEDIUM_MODEL,
};
use super::types::{ModelChangeCause, ModelSource, OrchTask, RoutingSlot};
use crate::state::AppState;
use crate::db::Database;
use crate::events::ServerEvent;
use crate::models::{AppSettings, TierModelChoice};
use crate::runtime::acp_manager::{AcpSessionManager, AcpStreamEvent, AcpTurnRequest};
use crate::runtime::build_team::BuildTeam;
use crate::runtime::provider_limits::{self, LimitProvider, LimitWindow};
use crate::runtime::setup::{EngineState, SetupEngine};
use chrono::{DateTime, Duration, Utc};
use roger_protocol::builtin_preset_binding;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use tokio::sync::{mpsc, oneshot};

const ENGINES_KEY: &str = "ready_engines";
const ENGINES_MAX_AGE_MINUTES: i64 = 10;
const RESET_GRACE_SECS: i64 = 15;
const MIN_RECHECK_SECS: i64 = 60;
const UNDATED_RECHECK_MINUTES: i64 = 15;
// why: tokio timers stop while the machine sleeps, so due times are re-read against the wall clock.
const MAX_COORDINATOR_NAP: std::time::Duration = std::time::Duration::from_secs(60);
const LIMIT_TEXT_PREFIXES: [&str; 8] = [
    "You've hit your",
    "You've reached your",
    "You're out of usage credits",
    "Your org is out of usage",
    "Your seat type doesn't include",
    "Your usage allocation has been disabled",
    "Your group's usage limit is set to",
    "You're out of extra usage",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FallbackEngine {
    pub id: String,
    pub builtin: bool,
    pub default_model: String,
    pub models: Vec<String>,
    pub orchestrator_model: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct EngineSnapshot {
    engines: Vec<FallbackEngine>,
    saved_at: String,
}

pub use crate::models::{ProfileDefaults, ProviderLimitsStatus, TierChoices};

fn read_snapshot(db: &Database) -> Option<EngineSnapshot> {
    let read = db.with_conn(|conn| {
        Database::setting_value(conn, ENGINES_KEY)?
            .map(|raw| {
                serde_json::from_str(&raw).map_err(|e| format!("corrupt {ENGINES_KEY}: {e}"))
            })
            .transpose()
    });
    read.unwrap_or_else(|e| {
        eprintln!("[provider-limits] cannot read ready engines: {e}");
        None
    })
}

pub fn ready_engines(db: &Database) -> Vec<FallbackEngine> {
    read_snapshot(db).map(|s| s.engines).unwrap_or_default()
}

pub fn save_ready_engines(db: &Database, engines: Vec<FallbackEngine>) -> Result<bool, String> {
    let changed = read_snapshot(db).is_none_or(|held| held.engines != engines);
    let json = serde_json::to_string(&EngineSnapshot {
        engines,
        saved_at: Utc::now().to_rfc3339(),
    })
    .map_err(|e| e.to_string())?;
    db.with_conn(|conn| Database::save_setting_value(conn, ENGINES_KEY, &json))?;
    Ok(changed)
}

pub fn save_setup_engines(db: &Database, engines: &[SetupEngine]) -> Result<bool, String> {
    let ready = engines
        .iter()
        .filter(|e| e.state == EngineState::Ready)
        .map(|e| FallbackEngine {
            id: e.id.clone(),
            builtin: e.builtin,
            default_model: e.default_model.clone(),
            models: e.models.iter().map(|m| m.id.clone()).collect(),
            orchestrator_model: e.orchestrator_model.clone(),
        })
        .collect();
    save_ready_engines(db, ready)
}

pub async fn engine_is_ready(state: &AppState, agent_id: &str) -> bool {
    let builtin = LimitProvider::from_agent(agent_id).is_some();
    let Some(snapshot) = read_snapshot(&state.db).filter(|_| builtin) else {
        return true;
    };
    let listed = |engines: &[FallbackEngine]| engines.iter().any(|e| e.id == agent_id);
    let recent = provider_limits::parse_time(&snapshot.saved_at)
        .is_some_and(|saved| Utc::now() - saved < Duration::seconds(MIN_RECHECK_SECS));
    if listed(&snapshot.engines) || recent || !state.orchestrator.uses_real_engines() {
        return listed(&snapshot.engines);
    }
    let settings = state.db.get_settings().unwrap_or_default();
    let engines = crate::runtime::setup::check_engines(&settings, &state.agents, false).await;
    if let Err(e) = save_setup_engines(&state.db, &engines) {
        eprintln!("[provider-limits] cannot save ready engines: {e}");
    }
    listed(&ready_engines(&state.db))
}

pub fn mark_signed_out(db: &Database, agent_id: &str) -> Result<(), String> {
    let Some(snapshot) = read_snapshot(db) else {
        return Ok(());
    };
    let engines = snapshot.engines.into_iter().filter(|e| e.id != agent_id).collect();
    save_ready_engines(db, engines).map(|_| ())
}

/// why: probes only when the snapshot is missing or old, because a check spawns every engine.
pub async fn refresh_ready_engines(state: &AppState) {
    let fresh = read_snapshot(&state.db)
        .and_then(|s| provider_limits::parse_time(&s.saved_at))
        .is_some_and(|saved| Utc::now() - saved < Duration::minutes(ENGINES_MAX_AGE_MINUTES));
    if fresh || !state.orchestrator.uses_real_engines() {
        return;
    }
    let settings = state.db.get_settings().unwrap_or_default();
    let engines = crate::runtime::setup::check_engines(&settings, &state.agents, false).await;
    if let Err(e) = save_setup_engines(&state.db, &engines) {
        eprintln!("[provider-limits] cannot save ready engines: {e}");
    }
}

fn choice(agent: &str, model: &str, default_agent: &str, default_model: &str) -> TierModelChoice {
    let or_default = |value: &str, default: &str| {
        let value = value.trim();
        if value.is_empty() { default } else { value }.to_string()
    };
    TierModelChoice {
        agent: or_default(agent, default_agent),
        model: or_default(model, default_model),
    }
}

pub fn saved_choices(settings: &AppSettings) -> TierChoices {
    TierChoices {
        dispatch: choice(
            &settings.orchestration_dispatch_agent,
            &settings.orchestration_dispatch_model,
            DEFAULT_ORCHESTRATOR_DISPATCH_AGENT,
            DEFAULT_ORCHESTRATOR_DISPATCH_MODEL,
        ),
        easy: choice(
            &settings.orchestration_easy_agent,
            &settings.orchestration_easy_model,
            DEFAULT_ORCHESTRATOR_EASY_AGENT,
            DEFAULT_ORCHESTRATOR_EASY_MODEL,
        ),
        medium: choice(
            &settings.orchestration_medium_agent,
            &settings.orchestration_medium_model,
            DEFAULT_ORCHESTRATOR_MEDIUM_AGENT,
            DEFAULT_ORCHESTRATOR_MEDIUM_MODEL,
        ),
        hard: choice(
            &settings.orchestration_hard_agent,
            &settings.orchestration_hard_model,
            DEFAULT_ORCHESTRATOR_HARD_AGENT,
            DEFAULT_ORCHESTRATOR_HARD_MODEL,
        ),
        hardest: choice(
            &settings.orchestration_hardest_agent,
            &settings.orchestration_hardest_model,
            DEFAULT_ORCHESTRATOR_HARDEST_AGENT,
            DEFAULT_ORCHESTRATOR_HARDEST_MODEL,
        ),
        build_3d: choice(
            &settings.orchestration_3d_build_agent,
            &settings.orchestration_3d_build_model,
            DEFAULT_ORCHESTRATOR_3D_BUILD_AGENT,
            DEFAULT_ORCHESTRATOR_3D_BUILD_MODEL,
        ),
        design_3d: choice(
            &settings.orchestration_3d_design_agent,
            &settings.orchestration_3d_design_model,
            DEFAULT_ORCHESTRATOR_3D_DESIGN_AGENT,
            DEFAULT_ORCHESTRATOR_3D_DESIGN_MODEL,
        ),
        chat: choice(
            &settings.orchestration_chat_agent,
            &settings.orchestration_chat_model,
            DEFAULT_ORCHESTRATOR_CHAT_AGENT,
            DEFAULT_ORCHESTRATOR_CHAT_MODEL,
        ),
        chat_fast: choice(
            &settings.orchestration_chat_fast_agent,
            &settings.orchestration_chat_fast_model,
            DEFAULT_ORCHESTRATOR_CHAT_FAST_AGENT,
            DEFAULT_ORCHESTRATOR_CHAT_FAST_MODEL,
        ),
        define: choice(
            &settings.orchestration_define_agent,
            &settings.orchestration_define_model,
            DEFAULT_ORCHESTRATOR_DEFINE_AGENT,
            DEFAULT_ORCHESTRATOR_DEFINE_MODEL,
        ),
    }
}

fn smart_defaults(engine: &FallbackEngine) -> TierChoices {
    let any_model = || {
        Some(engine.default_model.clone())
            .filter(|m| !m.trim().is_empty())
            .or_else(|| engine.models.first().cloned())
            .unwrap_or_else(|| "default".to_string())
    };
    let match_model = |word: &str, effort: Option<&str>, fallback: &str, gemini: bool| {
        let Some(effort) = effort else {
            return fallback.to_string();
        };
        let suffix = format!("-{effort}");
        engine
            .models
            .iter()
            .find(|id| {
                let lower = id.to_ascii_lowercase();
                (!gemini || lower.starts_with("gemini"))
                    && !lower.contains("orchestrator")
                    && lower.contains(word)
                    && lower.ends_with(&suffix)
            })
            .cloned()
            .unwrap_or_else(|| fallback.to_string())
    };
    let resolve = |slot: RoutingSlot| {
        let model = match LimitProvider::from_agent(&engine.id) {
            Some(LimitProvider::Claude) => {
                let binding = builtin_preset_binding("builtin:claude", slot);
                match_model(binding.family_word, binding.effort, binding.model, false)
            }
            Some(LimitProvider::Antigravity) => {
                let binding = builtin_preset_binding("builtin:gemini", slot);
                match_model(binding.family_word, binding.effort, binding.model, true)
            }
            None => any_model(),
        };
        TierModelChoice {
            agent: engine.id.clone(),
            model,
        }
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

fn exhausted_providers(db: &Database) -> Vec<LimitProvider> {
    LimitProvider::ALL
        .into_iter()
        .filter(|p| provider_limits::is_exhausted(db, *p))
        .collect()
}

/// why: a build team also depends on its writer's engine, which can differ from the lead's.
fn agents_needed(agent_id: &str, model: &str) -> Vec<String> {
    let writer = BuildTeam::parse(model).map(|team| team.writer_agent().to_string());
    std::iter::once(agent_id.to_string()).chain(writer).collect()
}

fn exhausted_provider_of(db: &Database, agent_id: &str, model: &str) -> Option<LimitProvider> {
    agents_needed(agent_id, model)
        .iter()
        .filter_map(|agent| LimitProvider::from_agent(agent))
        .find(|p| provider_limits::is_exhausted(db, *p))
}

fn usable(agent_id: &str, excluded: &[LimitProvider]) -> bool {
    LimitProvider::from_agent(agent_id).is_none_or(|p| !excluded.contains(&p))
}

fn apply_overrides(
    overrides: &crate::models::TierFallbackProfile,
    defaults: TierChoices,
    engines: &[FallbackEngine],
    excluded: &[LimitProvider],
) -> TierChoices {
    let pick = |slot: RoutingSlot| {
        overrides
            .get(slot)
            .cloned()
            .filter(|c| {
                agents_needed(&c.agent, &c.model)
                    .iter()
                    .all(|a| usable(a, excluded) && engines.iter().any(|e| e.id == *a))
            })
            .unwrap_or_else(|| defaults.get(slot).clone())
    };
    TierChoices {
        dispatch: pick(RoutingSlot::Dispatch),
        easy: pick(RoutingSlot::Easy),
        medium: pick(RoutingSlot::Medium),
        hard: pick(RoutingSlot::Hard),
        hardest: pick(RoutingSlot::Hardest),
        build_3d: pick(RoutingSlot::Build3d),
        design_3d: pick(RoutingSlot::Design3d),
        chat: pick(RoutingSlot::Chat),
        chat_fast: pick(RoutingSlot::ChatFast),
        define: pick(RoutingSlot::Define),
    }
}

pub fn profile_for(db: &Database, provider: LimitProvider) -> Option<TierChoices> {
    let settings = db.get_settings().unwrap_or_default();
    let engines = ready_engines(db);
    let mut excluded = exhausted_providers(db);
    excluded.push(provider);
    let defaults = smart_defaults(engines.iter().find(|e| usable(&e.id, &excluded))?);
    let overrides = match provider {
        LimitProvider::Claude => settings.fallback_on_claude_limit,
        LimitProvider::Antigravity => settings.fallback_on_antigravity_limit,
    };
    Some(apply_overrides(&overrides, defaults, &engines, &excluded))
}

fn exhausted_saved_provider(db: &Database) -> Option<LimitProvider> {
    let exhausted = exhausted_providers(db);
    if exhausted.is_empty() {
        return None;
    }
    let settings = db.get_settings().unwrap_or_default();
    if !settings.auto_switch_on_provider_limit {
        return None;
    }
    let saved = saved_choices(&settings);
    exhausted.into_iter().find(|provider| {
        RoutingSlot::ALL
            .iter()
            .flat_map(|&slot| {
                let c = saved.get(slot);
                agents_needed(&c.agent, &c.model)
            })
            .any(|agent| LimitProvider::from_agent(&agent) == Some(*provider))
    })
}

fn effective_for_slot(
    db: &Database,
    saved: &TierModelChoice,
    slot: RoutingSlot,
    profiles: &mut HashMap<LimitProvider, Option<TierChoices>>,
) -> TierModelChoice {
    let Some(provider) = exhausted_provider_of(db, &saved.agent, &saved.model) else {
        return saved.clone();
    };
    let profile = profiles
        .entry(provider)
        .or_insert_with(|| profile_for(db, provider));
    profile
        .as_ref()
        .map(|p| p.get(slot).clone())
        .unwrap_or_else(|| saved.clone())
}

pub fn active_fallback(db: &Database) -> Option<(LimitProvider, TierChoices)> {
    let driver = exhausted_saved_provider(db)?;
    let driver_profile = profile_for(db, driver)?;
    let settings = db.get_settings().unwrap_or_default();
    let saved = saved_choices(&settings);
    let mut profiles: HashMap<LimitProvider, Option<TierChoices>> = HashMap::new();
    profiles.insert(driver, Some(driver_profile));
    let pick = |slot: RoutingSlot, profiles: &mut HashMap<LimitProvider, Option<TierChoices>>| {
        effective_for_slot(db, saved.get(slot), slot, profiles)
    };
    let choices = TierChoices {
        dispatch: pick(RoutingSlot::Dispatch, &mut profiles),
        easy: pick(RoutingSlot::Easy, &mut profiles),
        medium: pick(RoutingSlot::Medium, &mut profiles),
        hard: pick(RoutingSlot::Hard, &mut profiles),
        hardest: pick(RoutingSlot::Hardest, &mut profiles),
        build_3d: pick(RoutingSlot::Build3d, &mut profiles),
        design_3d: pick(RoutingSlot::Design3d, &mut profiles),
        chat: pick(RoutingSlot::Chat, &mut profiles),
        chat_fast: pick(RoutingSlot::ChatFast, &mut profiles),
        define: pick(RoutingSlot::Define, &mut profiles),
    };
    Some((driver, choices))
}

pub fn effective_choices(db: &Database) -> TierChoices {
    match active_fallback(db) {
        Some((_, choices)) => choices,
        None => saved_choices(&db.get_settings().unwrap_or_default()),
    }
}

pub fn follows_slot(db: &Database, task: &OrchTask) -> bool {
    let base_agent = task
        .preferred_agent_id
        .as_deref()
        .unwrap_or(&task.agent_id);
    if LimitProvider::from_agent(base_agent).is_none() {
        return false;
    }
    match task.model_source {
        Some(ModelSource::Explicit) => false,
        Some(ModelSource::Slot) => true,
        None => !super::model_changes::has_user_pick(db, &task.id).unwrap_or(false),
    }
}

pub fn turn_target(
    db: &Database,
    agent_id: &str,
    model: &str,
    slot: Option<RoutingSlot>,
) -> Option<(String, String)> {
    let settings = db.get_settings().unwrap_or_default();
    let provider = exhausted_provider_of(db, agent_id, model)
        .filter(|_| settings.auto_switch_on_provider_limit)?;
    let profile = profile_for(db, provider)?;
    let resolved_slot = infer_slot_for_task(db, model, slot).unwrap_or(RoutingSlot::Hard);
    let target = profile.get(resolved_slot);
    Some((target.agent.clone(), target.model.clone()))
}

pub struct ThreadTarget {
    pub agent_id: String,
    pub model: String,
    pub preferred: Option<(String, String)>,
    pub cause: ModelChangeCause,
}

pub fn thread_target(db: &Database, task: &OrchTask) -> ThreadTarget {
    let (agent_id, model) = if follows_slot(db, task) {
        if let Some(slot) = task.routing_slot {
            let settings = db.get_settings().unwrap_or_default();
            let choice = saved_choices(&settings).get(slot).clone();
            (choice.agent, choice.model)
        } else {
            match (&task.preferred_agent_id, &task.preferred_model) {
                (Some(agent), Some(model)) => (agent.clone(), model.clone()),
                _ => (task.agent_id.clone(), task.model.clone()),
            }
        }
    } else {
        match (&task.preferred_agent_id, &task.preferred_model) {
            (Some(agent), Some(model)) => (agent.clone(), model.clone()),
            _ => (task.agent_id.clone(), task.model.clone()),
        }
    };
    match turn_target(db, &agent_id, &model, task.routing_slot) {
        Some((stand_in_agent, stand_in_model)) => ThreadTarget {
            agent_id: stand_in_agent,
            model: stand_in_model,
            preferred: Some((agent_id, model)),
            cause: ModelChangeCause::ProviderLimit,
        },
        None => {
            let cause = if task.preferred_agent_id.is_some() || task.preferred_model.is_some() {
                ModelChangeCause::LimitCleared
            } else {
                ModelChangeCause::RoutingDefault
            };
            ThreadTarget {
                agent_id,
                model,
                preferred: None,
                cause,
            }
        }
    }
}

/// why: a thread created on a stand-in has to remember the saved choice to return to it.
pub fn primary_for_new_thread(
    db: &Database,
    agent_id: &str,
    model: &str,
    slot: Option<RoutingSlot>,
) -> Option<TierModelChoice> {
    active_fallback(db)?;
    let slots: Vec<RoutingSlot> = match slot {
        Some(slot) => vec![slot],
        None => RoutingSlot::WORKER_SLOTS.to_vec(),
    };
    let matched_slot = slots.into_iter().find(|&candidate| {
        let (agent, stand_in) = resolve_model_for_slot(db, candidate);
        agent == agent_id && stand_in == model
    })?;
    let saved = saved_choices(&db.get_settings().unwrap_or_default());
    let primary = saved.get(matched_slot).clone();
    exhausted_provider_of(db, &primary.agent, &primary.model)
        .is_some()
        .then_some(primary)
}

pub fn status(db: &Database) -> ProviderLimitsStatus {
    let settings = db.get_settings().unwrap_or_default();
    let engines = ready_engines(db);
    let defaults_without = |provider: LimitProvider| {
        engines
            .iter()
            .find(|e| usable(&e.id, &[provider]))
            .map(smart_defaults)
    };
    let driver = exhausted_saved_provider(db);
    let active = active_fallback(db);
    ProviderLimitsStatus {
        auto_switch: settings.auto_switch_on_provider_limit,
        claude: provider_limits::limit_state(db, LimitProvider::Claude),
        antigravity: provider_limits::limit_state(db, LimitProvider::Antigravity),
        active_profile: match active {
            Some((LimitProvider::Claude, _)) => "claude_limit",
            Some((LimitProvider::Antigravity, _)) => "antigravity_limit",
            None => "all",
        },
        all_exhausted: driver.is_some() && active.is_none(),
        effective: active
            .map(|(_, choices)| choices)
            .unwrap_or_else(|| saved_choices(&settings)),
        defaults: ProfileDefaults {
            claude_limit: defaults_without(LimitProvider::Claude),
            antigravity_limit: defaults_without(LimitProvider::Antigravity),
        },
    }
}

pub fn refresh_routing(state: &AppState) {
    sync_active_orchestrator_chat_model(state);
    super::work_types::refresh_pending_index_proposals(state);
    state
        .events
        .publish(ServerEvent::ProviderLimitsUpdated(status(&state.db)));
}

pub async fn recheck(state: &AppState, providers: &[LimitProvider]) {
    let settings = state.db.get_settings().unwrap_or_default();
    for provider in providers {
        match provider {
            LimitProvider::Claude => {
                state
                    .acp_manager
                    .fetch_claude_usage(&settings, true)
                    .await;
            }
            LimitProvider::Antigravity => {
                state
                    .acp_manager
                    .fetch_antigravity_usage(&settings, true)
                    .await;
            }
        }
        if let Err(e) = provider_limits::drop_expired(&state.db, *provider) {
            eprintln!("[provider-limits] cannot expire {provider:?} limits: {e}");
        }
    }
    if !exhausted_providers(&state.db).is_empty() {
        refresh_ready_engines(state).await;
    }
    refresh_routing(state);
}

pub async fn check_now(state: &AppState) -> ProviderLimitsStatus {
    let mut providers = exhausted_providers(&state.db);
    if providers.is_empty() {
        providers = LimitProvider::ALL.to_vec();
    }
    recheck(state, &providers).await;
    status(&state.db)
}

fn next_check(windows: &[LimitWindow], checked: Option<DateTime<Utc>>) -> Option<DateTime<Utc>> {
    windows
        .iter()
        .filter_map(|window| {
            match window
                .resets_at
                .as_deref()
                .and_then(provider_limits::parse_time)
            {
                Some(reset) => {
                    let due = reset + Duration::seconds(RESET_GRACE_SECS);
                    Some(checked.map_or(due, |at| {
                        due.max(at + Duration::seconds(MIN_RECHECK_SECS))
                    }))
                }
                None => checked
                    .into_iter()
                    .chain(provider_limits::parse_time(&window.detected_at))
                    .max()
                    .map(|at| at + Duration::minutes(UNDATED_RECHECK_MINUTES)),
            }
        })
        .min()
}

pub fn spawn_limit_coordinator(state: AppState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let changed = state.acp_manager.limits_changed();
        if read_snapshot(&state.db).is_none() {
            refresh_ready_engines(&state).await;
            refresh_routing(&state);
        }
        let mut checked: HashMap<LimitProvider, DateTime<Utc>> = HashMap::new();
        loop {
            let schedule: Vec<(LimitProvider, DateTime<Utc>)> = LimitProvider::ALL
                .into_iter()
                .filter_map(|p| {
                    let windows = provider_limits::windows(&state.db, p);
                    next_check(&windows, checked.get(&p).copied()).map(|at| (p, at))
                })
                .collect();
            let now = Utc::now();
            let due: Vec<LimitProvider> = schedule
                .iter()
                .filter(|(_, at)| *at <= now)
                .map(|(p, _)| *p)
                .collect();
            if !due.is_empty() {
                recheck(&state, &due).await;
                checked.extend(due.into_iter().map(|p| (p, Utc::now())));
                continue;
            }
            let nap = schedule
                .iter()
                .filter_map(|(_, at)| (*at - now).to_std().ok())
                .min()
                .map(|wait| wait.min(MAX_COORDINATOR_NAP));
            tokio::select! {
                _ = changed.notified() => {
                    refresh_ready_engines(&state).await;
                    refresh_routing(&state);
                }
                _ = tokio::time::sleep(nap.unwrap_or(MAX_COORDINATOR_NAP)), if nap.is_some() => {}
            }
        }
    })
}

pub struct Retarget {
    pub agent_id: String,
    pub model: String,
    pub context_block: String,
}

pub struct TurnOutcome {
    pub result: Result<(), String>,
    pub model: Option<String>,
}

#[derive(Default)]
struct Held {
    text: String,
    errors: Vec<String>,
}

impl Held {
    async fn flush_text(&mut self, tx: &mpsc::Sender<AcpStreamEvent>) {
        if !self.text.is_empty() {
            let text = std::mem::take(&mut self.text);
            let _ = tx.send(AcpStreamEvent::Delta(text)).await;
        }
    }

    async fn flush(mut self, tx: &mpsc::Sender<AcpStreamEvent>) {
        self.flush_text(tx).await;
        for error in self.errors {
            let _ = tx.send(AcpStreamEvent::Error(error)).await;
        }
    }
}

struct Attempt {
    result: Result<(), String>,
    forwarded: bool,
    held: Held,
}

fn may_be_limit_text(text: &str) -> bool {
    let text = text.trim_start().replace('\u{2019}', "'");
    LIMIT_TEXT_PREFIXES
        .iter()
        .any(|prefix| prefix.starts_with(&text) || text.starts_with(prefix))
}

async fn run_attempt(
    manager: AcpSessionManager,
    req: AcpTurnRequest,
    tx: &mpsc::Sender<AcpStreamEvent>,
    cancel_rx: &mut oneshot::Receiver<()>,
    cancelled: &mut bool,
) -> Attempt {
    let (inner_tx, mut inner_rx) = mpsc::channel(128);
    let (stop_tx, stop_rx) = oneshot::channel();
    let mut stop_tx = Some(stop_tx);
    let turn = tokio::spawn(async move { manager.stream_turn(req, inner_tx, stop_rx).await });
    let mut held = Held::default();
    let mut forwarded = false;
    loop {
        tokio::select! {
            _ = &mut *cancel_rx, if !*cancelled => {
                *cancelled = true;
                if let Some(stop) = stop_tx.take() {
                    let _ = stop.send(());
                }
            }
            event = inner_rx.recv() => match event {
                None => break,
                Some(AcpStreamEvent::Delta(text)) if !forwarded => {
                    held.text.push_str(&text);
                    if !may_be_limit_text(&held.text) {
                        held.flush_text(tx).await;
                        forwarded = true;
                    }
                }
                Some(AcpStreamEvent::Error(error)) if !forwarded => held.errors.push(error),
                Some(usage @ AcpStreamEvent::Usage(_)) => {
                    let _ = tx.send(usage).await;
                }
                Some(output) => {
                    held.flush_text(tx).await;
                    forwarded = true;
                    let _ = tx.send(output).await;
                }
            }
        }
    }
    let result = match turn.await {
        Ok(result) => result,
        Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
        Err(e) => Err(format!("Turn aborted unexpectedly: {e}")),
    };
    Attempt {
        result,
        forwarded,
        held,
    }
}

fn cancel_seen(cancel_rx: &mut oneshot::Receiver<()>, cancelled: &mut bool) -> bool {
    *cancelled |= !matches!(cancel_rx.try_recv(), Err(oneshot::error::TryRecvError::Empty));
    *cancelled
}

pub async fn run_turn_with_fallback<F, Fut>(
    state: AppState,
    req: AcpTurnRequest,
    tx: mpsc::Sender<AcpStreamEvent>,
    mut cancel_rx: oneshot::Receiver<()>,
    retarget: F,
) -> TurnOutcome
where
    F: FnOnce() -> Fut + Send,
    Fut: Future<Output = Option<Retarget>> + Send,
{
    let provider = LimitProvider::from_agent(&req.agent_id);
    let exhausted = |provider| provider_limits::is_exhausted(&state.db, provider);
    let was_exhausted = provider.is_some_and(exhausted);
    let model = req.model.clone();
    let mut cancelled = false;
    let mut retry = req.clone();
    let first = run_attempt(
        state.acp_manager.clone(),
        req,
        &tx,
        &mut cancel_rx,
        &mut cancelled,
    )
    .await;
    let refused = first.result.is_err()
        && !first.forwarded
        && !cancel_seen(&mut cancel_rx, &mut cancelled)
        && !was_exhausted
        && provider.is_some_and(exhausted);
    if refused {
        refresh_ready_engines(&state).await;
        if let Some(next) = retarget().await {
            if cancel_seen(&mut cancel_rx, &mut cancelled) {
                return TurnOutcome {
                    result: Ok(()),
                    model,
                };
            }
            retry.agent_id = next.agent_id;
            retry.model = Some(next.model.clone());
            retry.context_block = next.context_block;
            let second = run_attempt(
                state.acp_manager.clone(),
                retry,
                &tx,
                &mut cancel_rx,
                &mut cancelled,
            )
            .await;
            second.held.flush(&tx).await;
            return TurnOutcome {
                result: second.result,
                model: Some(next.model),
            };
        }
    }
    first.held.flush(&tx).await;
    TurnOutcome {
        result: first.result,
        model,
    }
}
