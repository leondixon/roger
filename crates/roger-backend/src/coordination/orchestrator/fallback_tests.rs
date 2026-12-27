use super::bus::{
    infer_model_tier_for_task, resolve_model_for_tier, resolve_orchestrator_agent_and_model,
    resolve_orchestrator_build_agent_and_model, resolve_orchestrator_dispatcher_agent_and_model,
    resolve_orchestrator_sub_agent_and_model,
};
use super::fallback::*;
use super::runner::spawn_task_turn;
use super::store::{self, CreateOrchTaskParams, UpdateOrchTaskParams};
use super::types::{OrchTask, OrchTaskStatus};
use crate::db::Database;
use crate::app::AppState;
use crate::models::{
    AppSettings, PatchSettingsReq, TierFallbackProfile, TierModelChoice, UpsertAgentReq,
};
use crate::runtime::acp_manager::{AcpStreamEvent, AcpTurnRequest};
use crate::runtime::agent_registry::{resolve_mock_acp_binary, AgentRegistry};
use crate::runtime::provider_limits::{self, ExceededWindow, LimitObservation, LimitProvider};
use chrono::Utc;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

const LIMIT_TEXT: &str = "You've hit your limit";

fn engine(id: &str, models: &[&str], orchestrator: Option<&str>) -> FallbackEngine {
    FallbackEngine {
        id: id.into(),
        builtin: true,
        default_model: models.first().copied().unwrap_or_default().into(),
        models: models.iter().map(|m| m.to_string()).collect(),
        orchestrator_model: orchestrator.map(str::to_string),
    }
}

fn claude_engine() -> FallbackEngine {
    engine("claude", &["sonnet-high"], None)
}

fn agy_engine() -> FallbackEngine {
    engine(
        "agy",
        &[
            "gemini-4-neon-high",
            "gemini-pro-orchestrator-neon",
            "gemini-helium-medium",
            "gemini-helium-high",
        ],
        Some("gemini-pro-orchestrator-neon"),
    )
}

fn ready_db(engines: Vec<FallbackEngine>) -> Database {
    let db = Database::open_in_memory().unwrap();
    save_ready_engines(&db, engines).unwrap();
    db
}

fn exhaust(db: &Database, provider: LimitProvider) {
    let obs = LimitObservation {
        exceeded: vec![ExceededWindow {
            id: "five_hour".into(),
            resets_at: Some((Utc::now() + chrono::Duration::hours(1)).to_rfc3339()),
            in_credit_usage: false,
        }],
        ..Default::default()
    };
    provider_limits::apply(db, provider, &obs).unwrap();
}

fn clear(db: &Database, provider: LimitProvider) {
    let obs = LimitObservation {
        cleared: vec!["five_hour".into(), "gemini-5h".into()],
        ..Default::default()
    };
    provider_limits::apply(db, provider, &obs).unwrap();
}

fn pick(agent: &str, model: &str) -> TierModelChoice {
    TierModelChoice {
        agent: agent.into(),
        model: model.into(),
    }
}

fn pair(agent: &str, model: &str) -> (String, String) {
    (agent.to_string(), model.to_string())
}

fn save_with(db: &Database, change: impl FnOnce(&mut AppSettings)) {
    let mut settings = db.get_settings().unwrap();
    change(&mut settings);
    db.save_settings(&settings).unwrap();
}

#[test]
fn claude_limit_switches_to_gemini_smart_defaults_without_saving_settings() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    let saved = serde_json::to_value(db.get_settings().unwrap()).unwrap();
    exhaust(&db, LimitProvider::Claude);

    assert_eq!(
        resolve_orchestrator_dispatcher_agent_and_model(&db),
        pair("agy", "gemini-helium-medium")
    );
    assert_eq!(
        resolve_orchestrator_agent_and_model(&db),
        pair("agy", "gemini-4-neon-high")
    );
    assert_eq!(
        resolve_orchestrator_build_agent_and_model(&db),
        pair("agy", "gemini-pro-orchestrator-neon")
    );
    assert_eq!(
        resolve_orchestrator_sub_agent_and_model(&db),
        pair("agy", "gemini-helium-high")
    );
    assert_eq!(
        serde_json::to_value(db.get_settings().unwrap()).unwrap(),
        saved
    );
    let now = status(&db);
    assert_eq!(now.active_profile, "claude_limit");
    assert!(!now.all_exhausted);
    assert!(now.defaults.antigravity_limit.is_some());

    assert_eq!(
        infer_model_tier_for_task(&db, "opus-high", None).as_deref(),
        Some("main")
    );
    assert_eq!(
        infer_model_tier_for_task(&db, "gemini-4-neon-high", None).as_deref(),
        Some("main")
    );
}

#[test]
fn antigravity_fallback_defaults_to_claude_and_downgrades_direct_builds() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    save_with(&db, |s| {
        s.orchestration_main_agent = "agy".into();
        s.orchestration_main_model = "gemini-4-neon-high".into();
    });
    exhaust(&db, LimitProvider::Antigravity);

    let effective = status(&db).effective;
    assert_eq!(effective.build, pick("claude", "opus-orchestrator-high"));
    assert_eq!(effective.sub, pick("claude", "sonnet-medium"));
    assert_eq!(
        resolve_orchestrator_build_agent_and_model(&db),
        pair("claude", "sonnet-high")
    );
}

#[test]
fn mixed_setup_switches_all_four_tiers() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    save_with(&db, |s| {
        s.orchestration_sub_agent = "agy".into();
        s.orchestration_sub_model = "gemini-helium-high".into();
    });
    exhaust(&db, LimitProvider::Antigravity);

    let effective = status(&db).effective;
    for tier in [
        effective.dispatcher,
        effective.main,
        effective.build,
        effective.sub,
    ] {
        assert_eq!(tier.agent, "claude");
    }
}

#[test]
fn overrides_win_unless_their_engine_is_unready_or_out() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    save_with(&db, |s| {
        s.fallback_on_claude_limit = TierFallbackProfile {
            dispatcher: Some(pick("agy", "picked")),
            main: Some(pick("codex", "unready")),
            build: None,
            sub: Some(pick("claude", "excluded")),
            chat: Some(pick("agy", "written")),
            modeling_3d: Some(pick("agy", "sculpted")),
        };
    });
    exhaust(&db, LimitProvider::Claude);

    let (_, choices) = active_fallback(&db).unwrap();
    assert_eq!(choices.dispatcher, pick("agy", "picked"));
    assert_eq!(choices.main, pick("agy", "gemini-4-neon-high"));
    assert_eq!(choices.sub, pick("agy", "gemini-helium-high"));
    assert_eq!(choices.chat, pick("agy", "written"));
    assert_eq!(choices.modeling_3d, pick("agy", "sculpted"));
}

#[test]
fn toggle_off_keeps_the_saved_models() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    save_with(&db, |s| s.auto_switch_on_provider_limit = false);
    exhaust(&db, LimitProvider::Claude);

    assert!(active_fallback(&db).is_none());
    assert_eq!(turn_target(&db, "claude", "opus-high", None), None);
    assert_eq!(
        resolve_orchestrator_agent_and_model(&db),
        pair("claude", "opus-high")
    );
    let now = status(&db);
    assert!(now.claude.exhausted && !now.all_exhausted);
    assert_eq!(now.active_profile, "all");
}

#[test]
fn both_providers_out_needs_a_third_engine() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    exhaust(&db, LimitProvider::Claude);
    exhaust(&db, LimitProvider::Antigravity);
    assert!(active_fallback(&db).is_none());
    assert!(status(&db).all_exhausted);

    save_ready_engines(
        &db,
        vec![claude_engine(), agy_engine(), engine("codex", &["gpt"], None)],
    )
    .unwrap();
    assert_eq!(
        resolve_orchestrator_agent_and_model(&db),
        pair("codex", "gpt")
    );
    assert!(!status(&db).all_exhausted);
}

#[test]
fn turn_targets_follow_the_threads_tier() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    exhaust(&db, LimitProvider::Claude);
    let target = |model: &str, tier: Option<&str>| turn_target(&db, "claude", model, tier).unwrap().1;

    assert_eq!(target("opus-high", None), "gemini-4-neon-high");
    assert_eq!(target("sonnet-medium", None), "gemini-helium-high");
    assert_eq!(
        target("opus-orchestrator-high", Some("orchestrator_neon")),
        "gemini-pro-orchestrator-neon"
    );
    assert_eq!(
        target("opus-orchestrator-high", None),
        "gemini-pro-orchestrator-neon"
    );
    assert_eq!(
        target("opus-orchestrator-high", Some("main")),
        "gemini-4-neon-high"
    );
    assert_eq!(turn_target(&db, "codex", "gpt", None), None);
}

#[test]
fn a_plain_build_thread_never_moves_to_the_opus_orchestrator() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    exhaust(&db, LimitProvider::Antigravity);
    assert_eq!(
        turn_target(&db, "agy", "gemini-4-neon-high", Some("orchestrator_neon")),
        Some(pair("claude", "sonnet-high"))
    );
    assert_eq!(
        turn_target(&db, "agy", "gemini-pro-orchestrator-neon", None),
        Some(pair("claude", "opus-orchestrator-high"))
    );
}

#[test]
fn approved_stand_in_build_model_is_stored_as_the_saved_one() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    let approve = |model: &str| approved_build_choice(&db, "agy".into(), model);
    assert_eq!(
        approve("gemini-pro-orchestrator-neon"),
        pair("agy", "gemini-pro-orchestrator-neon")
    );
    exhaust(&db, LimitProvider::Claude);
    assert_eq!(
        approve("gemini-pro-orchestrator-neon"),
        pair("claude", "opus-orchestrator-high")
    );
    assert_eq!(
        approve("gemini-4-neon-high"),
        pair("agy", "gemini-4-neon-high")
    );
}

#[test]
fn a_mixed_team_switches_when_either_engine_runs_out() {
    let team = "orchestrator:opus-high+gemini-helium-high";
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    save_with(&db, |s| {
        s.orchestration_build_agent = "claude".into();
        s.orchestration_build_model = team.into();
        s.fallback_on_antigravity_limit.build = Some(pick("claude", team));
        s.fallback_on_claude_limit.build = Some(pick("claude", team));
    });
    assert_eq!(turn_target(&db, "claude", team, None), None);

    exhaust(&db, LimitProvider::Antigravity);
    let stand_in = pick("claude", "opus-orchestrator-high");
    assert_eq!(effective_choices(&db).build, stand_in);
    assert_eq!(
        turn_target(&db, "claude", team, None),
        Some(pair("claude", "opus-orchestrator-high"))
    );
    assert_eq!(
        turn_target(&db, "agy", "gemini-helium-high", Some("orchestrator_neon")),
        Some(pair("claude", "sonnet-high"))
    );
    assert_eq!(
        approved_build_choice(&db, "claude".into(), &stand_in.model),
        pair("claude", team)
    );

    clear(&db, LimitProvider::Antigravity);
    assert_eq!(effective_choices(&db).build, pick("claude", team));
    exhaust(&db, LimitProvider::Claude);
    assert_eq!(
        effective_choices(&db).build,
        pick("agy", "gemini-pro-orchestrator-neon")
    );
}

#[test]
fn a_direct_build_on_a_stand_in_team_goes_to_that_teams_writer() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    let team = "orchestrator:gemini-4-neon-high+gemini-helium-high";
    save_with(&db, |s| {
        s.fallback_on_claude_limit.build = Some(pick("agy", team));
    });
    exhaust(&db, LimitProvider::Claude);
    assert_eq!(
        turn_target(&db, "claude", "sonnet-high", Some("orchestrator_neon")),
        Some(pair("agy", "gemini-helium-high"))
    );
    assert_eq!(
        turn_target(&db, "claude", "opus-orchestrator-high", None),
        Some(pair("agy", team))
    );
}

#[test]
fn chat_threads_fall_back_to_the_chat_stand_in() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    save_with(&db, |s| {
        s.fallback_on_antigravity_limit.main = Some(pick("claude", "main-stand-in"));
        s.fallback_on_antigravity_limit.chat = Some(pick("claude", "chat-stand-in"));
    });
    assert_eq!(
        resolve_model_for_tier(&db, Some("chat")).unwrap(),
        pair("agy", "gemini-4-helium-high")
    );
    exhaust(&db, LimitProvider::Antigravity);

    assert_eq!(status(&db).active_profile, "antigravity_limit");
    assert_eq!(
        resolve_model_for_tier(&db, Some("chat")).unwrap(),
        pair("claude", "chat-stand-in")
    );
    assert_eq!(
        turn_target(&db, "agy", "gemini-4-helium-high", Some("chat")),
        Some(pair("claude", "chat-stand-in"))
    );
    assert_eq!(
        primary_for_new_thread(&db, "claude", "chat-stand-in", Some("chat")),
        Some(pick("agy", "gemini-4-helium-high"))
    );
    assert_eq!(
        primary_for_new_thread(&db, "claude", "chat-stand-in", None),
        Some(pick("agy", "gemini-4-helium-high"))
    );
}

#[test]
fn a_model_shared_by_sub_and_chat_stays_sub_without_a_stored_tier() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    save_with(&db, |s| {
        s.orchestration_sub_agent = "agy".into();
        s.orchestration_sub_model = "gemini-4-helium-high".into();
        s.fallback_on_antigravity_limit.sub = Some(pick("claude", "sub-stand-in"));
        s.fallback_on_antigravity_limit.chat = Some(pick("claude", "chat-stand-in"));
    });
    let tier = |stored: Option<&str>| infer_model_tier_for_task(&db, "gemini-4-helium-high", stored);
    assert_eq!(tier(None).as_deref(), Some("sub"));
    assert_eq!(tier(Some("chat")).as_deref(), Some("chat"));

    exhaust(&db, LimitProvider::Antigravity);
    assert_eq!(tier(None).as_deref(), Some("sub"));
    assert_eq!(
        turn_target(&db, "agy", "gemini-4-helium-high", None),
        Some(pair("claude", "sub-stand-in"))
    );
}

#[test]
fn a_legacy_thread_is_never_relabelled_as_chat_from_its_model() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    assert_eq!(
        infer_model_tier_for_task(&db, "gemini-4-helium-high", None).as_deref(),
        Some("sub")
    );
}

#[test]
fn modeling_3d_threads_fall_back_across_providers_and_honor_overrides() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    assert_eq!(
        resolve_model_for_tier(&db, Some("modeling_3d")).unwrap(),
        pair("claude", "opus-medium")
    );
    assert_eq!(
        infer_model_tier_for_task(&db, "opus-medium", None).as_deref(),
        Some("modeling_3d")
    );

    exhaust(&db, LimitProvider::Claude);
    assert_eq!(
        resolve_model_for_tier(&db, Some("modeling_3d")).unwrap(),
        pair("agy", "gemini-4-neon-high")
    );
    assert_eq!(
        turn_target(&db, "claude", "opus-medium", Some("modeling_3d")),
        Some(pair("agy", "gemini-4-neon-high"))
    );
    assert_eq!(
        turn_target(&db, "claude", "opus-medium", None),
        Some(pair("agy", "gemini-4-neon-high"))
    );
    assert_eq!(
        primary_for_new_thread(&db, "agy", "gemini-4-neon-high", Some("modeling_3d")),
        Some(pick("claude", "opus-medium"))
    );

    clear(&db, LimitProvider::Claude);
    save_with(&db, |s| {
        s.orchestration_modeling_3d_agent = "agy".into();
        s.orchestration_modeling_3d_model = "gemini-4-neon-high".into();
        s.fallback_on_antigravity_limit.modeling_3d = Some(pick("claude", "opus-medium"));
    });
    exhaust(&db, LimitProvider::Antigravity);
    assert_eq!(
        resolve_model_for_tier(&db, Some("modeling_3d")).unwrap(),
        pair("claude", "opus-medium")
    );
    assert_eq!(
        turn_target(&db, "agy", "gemini-4-neon-high", Some("modeling_3d")),
        Some(pair("claude", "opus-medium"))
    );
}

fn new_thread(db: &Database, agent: &str, model: &str) -> OrchTask {
    store::create_task(
        db,
        CreateOrchTaskParams {
            title: "Thread".into(),
            goal: "Work".into(),
            agent_id: agent.into(),
            model: model.into(),
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn a_thread_created_on_a_stand_in_returns_to_the_saved_model() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    exhaust(&db, LimitProvider::Claude);
    let task = new_thread(&db, "agy", "gemini-4-neon-high");
    assert_eq!(task.preferred_agent_id.as_deref(), Some("claude"));
    assert_eq!(task.preferred_model.as_deref(), Some("opus-high"));
    assert_eq!(thread_target(&db, &task).model, "gemini-4-neon-high");

    clear(&db, LimitProvider::Claude);
    let back = thread_target(&db, &task);
    assert_eq!((back.agent_id.as_str(), back.model.as_str()), ("claude", "opus-high"));
    assert!(back.preferred.is_none());
}

#[test]
fn picking_a_model_clears_the_remembered_one() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    exhaust(&db, LimitProvider::Claude);
    let task = new_thread(&db, "agy", "gemini-4-neon-high");
    let update = |patch| store::update_task(&db, &task.id, patch).unwrap().unwrap();

    let untouched = update(UpdateOrchTaskParams {
        status: Some(OrchTaskStatus::Paused),
        ..Default::default()
    });
    assert!(untouched.preferred_model.is_some());
    let picked = update(UpdateOrchTaskParams {
        model: Some("gemini-helium-high".into()),
        ..Default::default()
    });
    assert_eq!(picked.preferred_agent_id, None);
    assert_eq!(picked.preferred_model, None);
}

#[test]
fn patched_profiles_replace_the_whole_profile_and_drop_blank_entries() {
    let db = Database::open_in_memory().unwrap();
    assert!(db.get_settings().unwrap().auto_switch_on_provider_limit);
    let patch = |profile: Value| {
        let req: PatchSettingsReq =
            serde_json::from_value(json!({ "fallback_on_claude_limit": profile })).unwrap();
        db.patch_settings(req).unwrap().fallback_on_claude_limit
    };
    patch(json!({ "sub": { "agent": "agy", "model": "a" } }));
    let next = patch(json!({
        "main": { "agent": " agy ", "model": " neon " },
        "build": { "agent": "agy", "model": " " }
    }));
    assert_eq!(
        next,
        TierFallbackProfile {
            main: Some(pick("agy", "neon")),
            ..Default::default()
        }
    );
}

struct Harness {
    state: AppState,
    dir: PathBuf,
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Harness {
    fn new(claude_refuses: bool, agy_refuses: bool) -> Self {
        let dir = std::env::temp_dir().join(format!("clankers-limit-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open_in_memory().unwrap();
        let agents = AgentRegistry::open_in_temp().unwrap();
        let state = AppState::new(db, agents, 0);
        save_with(&state.db, |s| {
            s.execution_mode = "Off".into();
            s.antigravity_working_dir = dir.to_string_lossy().to_string();
        });
        let harness = Self { state, dir };
        harness.register("claude", claude_refuses);
        harness.register("agy", agy_refuses);
        save_ready_engines(
            &harness.state.db,
            vec![
                engine("claude", &["mock-default"], None),
                engine("agy", &["mock-default"], None),
            ],
        )
        .unwrap();
        harness
    }

    fn register(&self, id: &str, refuses: bool) {
        let mock = resolve_mock_acp_binary().expect("run `cargo build --bin clankers-mock-acp`");
        self.state
            .agents
            .upsert(UpsertAgentReq {
                id: id.into(),
                name: id.into(),
                description: String::new(),
                transport: "acp".into(),
                command: mock.to_string_lossy().to_string(),
                args: refuses
                    .then(|| "--quota-exceeded".to_string())
                    .into_iter()
                    .collect(),
                env: [("MOCK_ACP_FAST".to_string(), "1".to_string())].into(),
                default_model: "mock-default".into(),
                enabled: true,
            })
            .unwrap();
    }

    async fn run_thread(&self, id: &str, prompt: &str) -> OrchTask {
        spawn_task_turn(self.state.clone(), id.to_string(), prompt.to_string())
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let task = store::get_task(&self.state.db, id).unwrap().unwrap();
                if task.status != OrchTaskStatus::Running
                    && !self.state.orchestrator.is_task_active(id).await
                {
                    return task;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("thread turn did not finish")
    }

    fn answers(&self, task_id: &str) -> Vec<String> {
        store::list_task_messages(&self.state.db, task_id)
            .unwrap()
            .into_iter()
            .filter(|m| m.role == "assistant")
            .map(|m| m.content)
            .collect()
    }

    fn request(&self, chat_id: &str) -> AcpTurnRequest {
        AcpTurnRequest {
            chat_id: chat_id.into(),
            agent_id: "claude".into(),
            model: Some("mock-default".into()),
            project: None,
            workspace_override: Some(self.dir.clone()),
            branch: None,
            history: Vec::new(),
            context_block: String::new(),
            settings: self.state.db.get_settings().unwrap(),
            attachments_dir: self.state.db.attachments_dir.clone(),
        }
    }
}

#[tokio::test]
async fn refused_thread_turn_is_retried_on_the_stand_in_and_later_returns() {
    let harness = Harness::new(true, false);
    let task = new_thread(&harness.state.db, "claude", "sonnet-high");

    let done = harness.run_thread(&task.id, "Do the work").await;
    assert_eq!(done.error, None);
    assert_eq!(done.agent_id, "agy");
    assert_eq!(done.model, "mock-default");
    assert_eq!(done.preferred_agent_id.as_deref(), Some("claude"));
    assert_eq!(done.preferred_model.as_deref(), Some("sonnet-high"));
    let answers = harness.answers(&task.id);
    assert_eq!(answers.len(), 1, "{answers:?}");
    assert!(!answers[0].contains(LIMIT_TEXT), "{answers:?}");
    let limit = provider_limits::limit_state(&harness.state.db, LimitProvider::Claude);
    assert!(limit.exhausted && limit.resets_at.is_some());

    let next = harness.run_thread(&task.id, "More work").await;
    assert_eq!(next.agent_id, "agy");

    clear(&harness.state.db, LimitProvider::Claude);
    harness.register("claude", false);
    let back = harness.run_thread(&task.id, "Carry on").await;
    assert_eq!(back.error, None);
    assert_eq!(back.agent_id, "claude");
    assert_eq!(back.model, "sonnet-high");
    assert_eq!(back.preferred_model, None);
}

#[tokio::test]
async fn refused_gemini_turn_reads_quota_and_retries_on_claude() {
    use std::os::unix::fs::PermissionsExt;
    let harness = Harness::new(false, true);
    let resets = (Utc::now() + chrono::Duration::hours(2)).to_rfc3339();
    let usage = json!({ "status": "SUCCESS", "command": { "data": { "groups": [{
        "name": "Gemini Models",
        "buckets": [{ "id": "gemini-5h", "remaining_fraction": 0.005, "reset_time": resets }]
    }] } } });
    let script = harness.dir.join("agy-usage");
    std::fs::write(&script, format!("#!/bin/sh\necho '{usage}'\n")).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    save_with(&harness.state.db, |s| {
        s.antigravity_cli_path = script.to_string_lossy().to_string();
    });
    let task = new_thread(&harness.state.db, "agy", "gemini-4-neon-high");

    let done = harness.run_thread(&task.id, "Do the work").await;
    assert_eq!(done.error, None);
    assert_eq!(done.agent_id, "claude");
    assert_eq!(done.preferred_agent_id.as_deref(), Some("agy"));
    let limit = provider_limits::limit_state(&harness.state.db, LimitProvider::Antigravity);
    assert_eq!(limit.resets_at.as_deref(), Some(resets.as_str()));
}

#[tokio::test]
async fn refused_dispatcher_turn_is_retried_on_the_stand_in() {
    let harness = Harness::new(true, false);
    let db = &harness.state.db;
    let chat = db.create_orchestrator_chat("claude", "sonnet-low").unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://{}/api/chats/{}/messages",
        listener.local_addr().unwrap(),
        chat.id
    );
    let router = crate::http::build_router(harness.state.clone());
    tokio::spawn(async move { axum::serve(listener, router).await });
    let sent = reqwest::Client::new()
        .post(url)
        .json(&json!({ "content": "Hello" }))
        .send()
        .await
        .unwrap();
    assert_eq!(sent.status(), 202);
    tokio::time::timeout(Duration::from_secs(30), async {
        while harness
            .state
            .active_streams
            .lock()
            .await
            .contains_key(&chat.id)
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("dispatcher turn did not finish");

    let replies: Vec<_> = db
        .list_messages(&chat.id)
        .unwrap()
        .into_iter()
        .filter(|m| m.role == "assistant")
        .collect();
    assert_eq!(replies.len(), 1);
    assert!(!replies[0].content.contains(LIMIT_TEXT));
    assert_eq!(replies[0].model.as_deref(), Some("mock-default"));
    assert_eq!(db.get_chat(&chat.id).unwrap().unwrap().agent_id, "agy");
}

#[tokio::test]
async fn refusal_with_no_stand_in_shows_the_limit_text() {
    let harness = Harness::new(true, false);
    save_with(&harness.state.db, |s| s.auto_switch_on_provider_limit = false);
    let task = new_thread(&harness.state.db, "claude", "sonnet-high");

    let done = harness.run_thread(&task.id, "Do the work").await;
    assert_eq!(done.status, OrchTaskStatus::Failed);
    assert_eq!(done.agent_id, "claude");
    assert!(harness.answers(&task.id)[0].contains(LIMIT_TEXT));
}

#[tokio::test]
async fn cancelling_stops_the_turn_and_never_retries() {
    let harness = Harness::new(false, false);
    let retried = Arc::new(AtomicBool::new(false));
    let retarget = || {
        let retried = retried.clone();
        move || async move {
            retried.store(true, Ordering::SeqCst);
            None
        }
    };

    let mut request = harness.request("chat-cancel");
    request.context_block = "waitcancel".into();
    let (tx, mut rx) = mpsc::channel(64);
    let (cancel_tx, cancel_rx) = oneshot::channel();
    let turn = tokio::spawn(run_turn_with_fallback(
        harness.state.clone(),
        request,
        tx,
        cancel_rx,
        retarget(),
    ));
    tokio::time::timeout(Duration::from_secs(15), async {
        while !matches!(rx.recv().await, Some(AcpStreamEvent::Delta(_))) {}
    })
    .await
    .unwrap();
    cancel_tx.send(()).unwrap();
    let outcome = tokio::time::timeout(Duration::from_secs(15), turn)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(outcome.result, Ok(()));

    harness.register("claude", true);
    let (tx, _rx) = mpsc::channel(64);
    let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
    drop(cancel_tx);
    run_turn_with_fallback(
        harness.state.clone(),
        harness.request("chat-dropped"),
        tx,
        cancel_rx,
        retarget(),
    )
    .await;
    assert!(!retried.load(Ordering::SeqCst));
}

#[tokio::test]
async fn status_endpoints_follow_the_contract_and_publish_changes() {
    let harness = Harness::new(false, false);
    let app = crate::server::build_app(harness.state.clone(), Arc::new(String::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/api", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let client = reqwest::Client::new();
    let body = |response: reqwest::Response| async { response.json::<Value>().await.unwrap() };

    exhaust(&harness.state.db, LimitProvider::Claude);
    let now = body(client.get(format!("{base}/provider-limits")).send().await.unwrap()).await;
    assert_eq!(now["auto_switch"], true);
    assert_eq!(now["claude"]["exhausted"], true);
    assert_eq!(now["claude"]["reason"], "Claude hit its plan limit");
    assert_eq!(now["antigravity"]["resets_at"], Value::Null);
    assert_eq!(now["active_profile"], "claude_limit");
    assert_eq!(now["all_exhausted"], false);
    assert_eq!(now["effective"]["build"]["agent"], "agy");
    assert_eq!(now["defaults"]["claude_limit"]["sub"]["model"], "mock-default");
    assert_eq!(
        now["defaults"]["antigravity_limit"]["build"]["model"],
        "opus-orchestrator-high"
    );

    let mut events = harness.state.events.subscribe();
    client
        .patch(format!("{base}/settings"))
        .json(&json!({ "auto_switch_on_provider_limit": false }))
        .send()
        .await
        .unwrap();
    let published = serde_json::to_value(events.recv().await.unwrap()).unwrap();
    assert_eq!(published["type"], "provider_limits:updated");
    assert_eq!(published["payload"]["active_profile"], "all");

    let checked = body(
        client
            .post(format!("{base}/provider-limits/check"))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(checked["claude"]["exhausted"], true);
}
