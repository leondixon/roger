use super::bus::{
    infer_slot_for_task, resolve_model_for_slot, resolve_orchestrator_agent_and_model,
    resolve_orchestrator_dispatcher_agent_and_model, resolve_orchestrator_sub_agent_and_model,
};
use super::fallback::*;
use super::fallback_fixture::{engine, exhaust, save_with, Harness, LIMIT_TEXT};
use super::runner::spawn_task_turn;
use super::store::{self, CreateOrchTaskParams, UpdateOrchTaskParams};
use super::types::{ModelChange, ModelChangeCause, ModelSource, OrchTask, OrchTaskStatus, RoutingSlot};
use super::work_types::resolve_work_type_routing;
use crate::db::Database;
use crate::models::{
    PatchSettingsReq, TierFallbackProfile, TierModelChoice,
};
use crate::runtime::acp_manager::{AcpStreamEvent, AcpTurnRequest};
use crate::runtime::provider_limits::{self, LimitObservation, LimitProvider};
use chrono::Utc;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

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

#[test]
fn claude_limit_switches_to_gemini_smart_defaults_without_saving_settings() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    let saved = serde_json::to_value(db.get_settings().unwrap()).unwrap();
    exhaust(&db, LimitProvider::Claude);

    assert_eq!(
        resolve_orchestrator_dispatcher_agent_and_model(&db),
        pair("agy", "gemini-helium-low")
    );
    assert_eq!(
        resolve_orchestrator_sub_agent_and_model(&db),
        pair("agy", "gemini-helium-medium")
    );
    assert_eq!(
        resolve_model_for_slot(&db, RoutingSlot::Medium),
        pair("agy", "gemini-4-neon-medium")
    );
    assert_eq!(
        resolve_orchestrator_agent_and_model(&db),
        pair("agy", "gemini-4-neon-high")
    );
    assert_eq!(
        resolve_model_for_slot(&db, RoutingSlot::Hardest),
        pair("agy", "gemini-4-neon-xhigh")
    );
    assert_eq!(
        resolve_model_for_slot(&db, RoutingSlot::Build3d),
        pair("agy", "gemini-4-neon-medium")
    );
    assert_eq!(
        resolve_model_for_slot(&db, RoutingSlot::Design3d),
        pair("agy", "gemini-4-neon-high")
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
        infer_slot_for_task(&db, "opus-high", None),
        Some(RoutingSlot::Hardest)
    );
    assert_eq!(
        infer_slot_for_task(&db, "gemini-4-neon-high", None),
        Some(RoutingSlot::Hard)
    );
}

#[test]
fn antigravity_fallback_defaults_to_claude_seven_slots() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    save_with(&db, |s| {
        s.orchestration_hard_agent = "agy".into();
        s.orchestration_hard_model = "gemini-4-neon-high".into();
    });
    exhaust(&db, LimitProvider::Antigravity);

    let effective = status(&db).effective;
    assert_eq!(effective.dispatch, pick("claude", "haiku"));
    assert_eq!(effective.easy, pick("claude", "sonnet-low"));
    assert_eq!(effective.medium, pick("claude", "sonnet-medium"));
    assert_eq!(effective.hard, pick("claude", "opus-medium"));
    assert_eq!(effective.hardest, pick("claude", "opus-high"));
    assert_eq!(effective.build_3d, pick("claude", "opus-medium"));
    assert_eq!(effective.design_3d, pick("claude", "opus-high"));
    assert_eq!(effective.define, pick("claude", "sonnet-medium"));
}

#[test]
fn mixed_setup_switches_all_seven_slots() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    save_with(&db, |s| {
        s.orchestration_easy_agent = "agy".into();
        s.orchestration_easy_model = "gemini-helium-medium".into();
    });
    exhaust(&db, LimitProvider::Antigravity);

    let effective = status(&db).effective;
    for slot in RoutingSlot::ALL {
        assert_eq!(effective.get(slot).agent, "claude");
    }
}

#[test]
fn overrides_win_unless_their_engine_is_unready_or_out() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    save_with(&db, |s| {
        s.fallback_on_claude_limit = TierFallbackProfile {
            dispatch: Some(pick("agy", "picked")),
            easy: Some(pick("claude", "excluded")),
            medium: None,
            hard: Some(pick("codex", "unready")),
            hardest: Some(pick("agy", "deep")),
            build_3d: Some(pick("agy", "sculpted")),
            design_3d: Some(pick("agy", "rigged")),
            chat: Some(pick("agy", "chatted")),
            chat_fast: Some(pick("agy", "quick-chat")),
            define: Some(pick("agy", "defined")),
        };
    });
    exhaust(&db, LimitProvider::Claude);

    let (_, choices) = active_fallback(&db).unwrap();
    assert_eq!(choices.dispatch, pick("agy", "picked"));
    assert_eq!(choices.easy, pick("agy", "gemini-helium-medium"));
    assert_eq!(choices.medium, pick("agy", "gemini-4-neon-medium"));
    assert_eq!(choices.hard, pick("agy", "gemini-4-neon-high"));
    assert_eq!(choices.hardest, pick("agy", "deep"));
    assert_eq!(choices.build_3d, pick("agy", "sculpted"));
    assert_eq!(choices.design_3d, pick("agy", "rigged"));
    assert_eq!(choices.chat, pick("agy", "chatted"));
    assert_eq!(choices.chat_fast, pick("agy", "quick-chat"));
    assert_eq!(choices.define, pick("agy", "defined"));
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
        pair("claude", "opus-medium")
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
fn turn_targets_follow_the_threads_slot() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    exhaust(&db, LimitProvider::Claude);
    let target = |model: &str, slot: Option<RoutingSlot>| {
        turn_target(&db, "claude", model, slot).unwrap().1
    };

    assert_eq!(target("sonnet-low", None), "gemini-helium-medium");
    assert_eq!(target("sonnet-medium", None), "gemini-4-neon-medium");
    assert_eq!(target("opus-medium", None), "gemini-4-neon-high");
    assert_eq!(target("opus-high", None), "gemini-4-neon-xhigh");
    assert_eq!(
        target("opus-medium", Some(RoutingSlot::Build3d)),
        "gemini-4-neon-medium"
    );
    assert_eq!(
        target("opus-high", Some(RoutingSlot::Design3d)),
        "gemini-4-neon-high"
    );
    assert_eq!(turn_target(&db, "codex", "gpt", None), None);
}

#[test]
fn a_mixed_team_switches_when_either_engine_runs_out() {
    let team = "orchestrator:opus-high+gemini-helium-high";
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    save_with(&db, |s| {
        s.orchestration_medium_agent = "claude".into();
        s.orchestration_medium_model = team.into();
        s.fallback_on_antigravity_limit.medium = Some(pick("claude", team));
        s.fallback_on_claude_limit.medium = Some(pick("claude", team));
    });
    assert_eq!(turn_target(&db, "claude", team, None), None);

    exhaust(&db, LimitProvider::Antigravity);
    assert_eq!(effective_choices(&db).medium, pick("claude", "sonnet-medium"));
    assert_eq!(
        turn_target(&db, "claude", team, None),
        Some(pair("claude", "sonnet-medium"))
    );

    clear(&db, LimitProvider::Antigravity);
    assert_eq!(effective_choices(&db).medium, pick("claude", team));
    exhaust(&db, LimitProvider::Claude);
    assert_eq!(
        effective_choices(&db).medium,
        pick("agy", "gemini-4-neon-medium")
    );
}

#[test]
fn a_model_shared_by_easy_and_hard_stays_easy_without_a_stored_slot() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    save_with(&db, |s| {
        s.orchestration_easy_agent = "agy".into();
        s.orchestration_easy_model = "gemini-4-helium-high".into();
        s.orchestration_hard_agent = "agy".into();
        s.orchestration_hard_model = "gemini-4-helium-high".into();
        s.fallback_on_antigravity_limit.easy = Some(pick("claude", "easy-stand-in"));
        s.fallback_on_antigravity_limit.hard = Some(pick("claude", "hard-stand-in"));
    });
    let slot = |stored: Option<RoutingSlot>| {
        infer_slot_for_task(&db, "gemini-4-helium-high", stored)
    };
    assert_eq!(slot(None), Some(RoutingSlot::Easy));
    assert_eq!(slot(Some(RoutingSlot::Hard)), Some(RoutingSlot::Hard));

    exhaust(&db, LimitProvider::Antigravity);
    assert_eq!(slot(None), Some(RoutingSlot::Easy));
    assert_eq!(
        turn_target(&db, "agy", "gemini-4-helium-high", None),
        Some(pair("claude", "easy-stand-in"))
    );
}

#[test]
fn three_d_slots_fall_back_across_providers_and_honor_overrides() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    assert_eq!(
        resolve_model_for_slot(&db, RoutingSlot::Build3d),
        pair("claude", "opus-medium")
    );
    assert_eq!(
        resolve_model_for_slot(&db, RoutingSlot::Design3d),
        pair("claude", "opus-high")
    );

    exhaust(&db, LimitProvider::Claude);
    assert_eq!(
        resolve_model_for_slot(&db, RoutingSlot::Build3d),
        pair("agy", "gemini-4-neon-medium")
    );
    assert_eq!(
        resolve_model_for_slot(&db, RoutingSlot::Design3d),
        pair("agy", "gemini-4-neon-high")
    );
    assert_eq!(
        turn_target(&db, "claude", "opus-medium", Some(RoutingSlot::Build3d)),
        Some(pair("agy", "gemini-4-neon-medium"))
    );
    assert_eq!(
        primary_for_new_thread(&db, "agy", "gemini-4-neon-medium", Some(RoutingSlot::Build3d)),
        Some(pick("claude", "opus-medium"))
    );

    clear(&db, LimitProvider::Claude);
    save_with(&db, |s| {
        s.orchestration_3d_build_agent = "agy".into();
        s.orchestration_3d_build_model = "gemini-4-neon-medium".into();
        s.fallback_on_antigravity_limit.build_3d = Some(pick("claude", "opus-medium"));
    });
    exhaust(&db, LimitProvider::Antigravity);
    assert_eq!(
        resolve_model_for_slot(&db, RoutingSlot::Build3d),
        pair("claude", "opus-medium")
    );
    assert_eq!(
        turn_target(&db, "agy", "gemini-4-neon-medium", Some(RoutingSlot::Build3d)),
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
    assert_eq!(task.preferred_model.as_deref(), Some("opus-medium"));
    assert_eq!(thread_target(&db, &task).model, "gemini-4-neon-high");

    clear(&db, LimitProvider::Claude);
    let back = thread_target(&db, &task);
    assert_eq!(
        (back.agent_id.as_str(), back.model.as_str()),
        ("claude", "opus-medium")
    );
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
    patch(json!({ "easy": { "agent": "agy", "model": "a" } }));
    let next = patch(json!({
        "hard": { "agent": " agy ", "model": " neon " },
        "medium": { "agent": "agy", "model": " " }
    }));
    assert_eq!(
        next,
        TierFallbackProfile {
            hard: Some(pick("agy", "neon")),
            ..Default::default()
        }
    );
}

impl Harness {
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
            extra_dirs: Vec::new(),
            history: Vec::new(),
            context_block: String::new(),
            settings: self.state.db.get_settings().unwrap(),
            attachments_dir: self.state.db.attachments_dir.clone(),
            env_overrides: Default::default(),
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
    assert_eq!(done.model, "gemini-4-neon-high");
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

#[test]
fn claude_limit_only_replaces_claude_slots_and_keeps_gemini_slots_intact() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    save_with(&db, |s| {
        s.orchestration_hard_agent = "agy".into();
        s.orchestration_hard_model = "gemini-4-neon-xhigh".into();
        s.orchestration_medium_agent = "agy".into();
        s.orchestration_medium_model = "gemini-helium-high".into();
        s.orchestration_hardest_agent = "claude".into();
        s.orchestration_hardest_model = "opus-high".into();
    });
    exhaust(&db, LimitProvider::Claude);

    let effective = effective_choices(&db);
    assert_eq!(effective.hard, pick("agy", "gemini-4-neon-xhigh"));
    assert_eq!(effective.medium, pick("agy", "gemini-helium-high"));
    assert_eq!(effective.hardest, pick("agy", "gemini-4-neon-xhigh"));
    assert_eq!(
        resolve_model_for_slot(&db, RoutingSlot::Hard),
        pair("agy", "gemini-4-neon-xhigh")
    );
    assert_eq!(
        resolve_model_for_slot(&db, RoutingSlot::Medium),
        pair("agy", "gemini-helium-high")
    );
    assert_eq!(
        primary_for_new_thread(&db, "agy", "gemini-4-neon-xhigh", Some(RoutingSlot::Hard)),
        None
    );
    assert_eq!(
        primary_for_new_thread(&db, "agy", "gemini-4-neon-xhigh", Some(RoutingSlot::Hardest)),
        Some(pick("claude", "opus-high"))
    );
}

#[test]
fn slot_following_thread_tracks_current_settings_while_explicit_and_custom_keep_theirs() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    let slot_task = store::create_task(
        &db,
        CreateOrchTaskParams {
            title: "Slot thread".into(),
            goal: "Work".into(),
            agent_id: "claude".into(),
            model: "opus-medium".into(),
            model_source: Some(ModelSource::Slot),
            routing_slot: Some(RoutingSlot::Hard),
            ..Default::default()
        },
    )
    .unwrap();
    let explicit_task = store::create_task(
        &db,
        CreateOrchTaskParams {
            title: "Explicit thread".into(),
            goal: "Work".into(),
            agent_id: "claude".into(),
            model: "opus-high".into(),
            model_source: Some(ModelSource::Explicit),
            routing_slot: Some(RoutingSlot::Hard),
            ..Default::default()
        },
    )
    .unwrap();
    let custom_task = store::create_task(
        &db,
        CreateOrchTaskParams {
            title: "Custom agent thread".into(),
            goal: "Work".into(),
            agent_id: "codex".into(),
            model: "gpt".into(),
            model_source: Some(ModelSource::Slot),
            routing_slot: Some(RoutingSlot::Hard),
            ..Default::default()
        },
    )
    .unwrap();

    save_with(&db, |s| {
        s.orchestration_hard_agent = "agy".into();
        s.orchestration_hard_model = "gemini-4-neon-high".into();
    });

    let slot_target = thread_target(&db, &slot_task);
    assert_eq!(slot_target.agent_id, "agy");
    assert_eq!(slot_target.model, "gemini-4-neon-high");
    assert_eq!(slot_target.preferred, None);
    assert_eq!(slot_target.cause, ModelChangeCause::RoutingDefault);

    let explicit_target = thread_target(&db, &explicit_task);
    assert_eq!(explicit_target.agent_id, "claude");
    assert_eq!(explicit_target.model, "opus-high");
    assert_eq!(explicit_target.preferred, None);

    let custom_target = thread_target(&db, &custom_task);
    assert_eq!(custom_target.agent_id, "codex");
    assert_eq!(custom_target.model, "gpt");
    assert_eq!(custom_target.preferred, None);
}

#[test]
fn older_threads_without_model_source_follow_slot_unless_history_has_user_pick() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    let legacy_slot = store::create_task(
        &db,
        CreateOrchTaskParams {
            title: "Legacy slot".into(),
            goal: "Work".into(),
            agent_id: "claude".into(),
            model: "opus-medium".into(),
            model_source: None,
            routing_slot: Some(RoutingSlot::Hard),
            ..Default::default()
        },
    )
    .unwrap();
    let legacy_picked = store::create_task(
        &db,
        CreateOrchTaskParams {
            title: "Legacy picked".into(),
            goal: "Work".into(),
            agent_id: "claude".into(),
            model: "opus-high".into(),
            model_source: None,
            routing_slot: Some(RoutingSlot::Hard),
            ..Default::default()
        },
    )
    .unwrap();
    store::record_event(
        &db,
        "model_changed",
        Some(&legacy_picked.id),
        &json!({
            "task_id": legacy_picked.id,
            "change": ModelChange {
                id: "omch_1".into(),
                from_agent_id: "claude".into(),
                from_model: "opus-medium".into(),
                to_agent_id: "claude".into(),
                to_model: "opus-high".into(),
                cause: ModelChangeCause::PlanApproval,
                applied: true,
                created_at: store::now_rfc3339(),
            },
        }),
    )
    .unwrap();

    save_with(&db, |s| {
        s.orchestration_hard_agent = "agy".into();
        s.orchestration_hard_model = "gemini-4-neon-high".into();
    });

    assert!(follows_slot(&db, &legacy_slot));
    let t1 = thread_target(&db, &legacy_slot);
    assert_eq!(pair(&t1.agent_id, &t1.model), pair("agy", "gemini-4-neon-high"));
    assert_eq!(t1.cause, ModelChangeCause::RoutingDefault);

    assert!(!follows_slot(&db, &legacy_picked));
    let t2 = thread_target(&db, &legacy_picked);
    assert_eq!(pair(&t2.agent_id, &t2.model), pair("claude", "opus-high"));
}

#[test]
fn returning_from_provider_limit_reresolves_current_slot_instead_of_stale_preferred() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    exhaust(&db, LimitProvider::Claude);
    let task = store::create_task(
        &db,
        CreateOrchTaskParams {
            title: "Stand-in slot thread".into(),
            goal: "Work".into(),
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            model_source: Some(ModelSource::Slot),
            routing_slot: Some(RoutingSlot::Hard),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(task.preferred_agent_id.as_deref(), Some("claude"));
    assert_eq!(task.preferred_model.as_deref(), Some("opus-medium"));

    save_with(&db, |s| {
        s.orchestration_hard_agent = "claude".into();
        s.orchestration_hard_model = "opus-high".into();
    });
    clear(&db, LimitProvider::Claude);

    let back = thread_target(&db, &task);
    assert_eq!(pair(&back.agent_id, &back.model), pair("claude", "opus-high"));
    assert_eq!(back.preferred, None);
    assert_eq!(back.cause, ModelChangeCause::LimitCleared);
}

#[test]
fn resolve_work_type_routing_sets_model_source() {
    let db = ready_db(vec![claude_engine(), agy_engine()]);
    let slot_resolved =
        resolve_work_type_routing(&db, Some("bounded_feature"), false, None, None, None, None, "bounded_feature")
            .unwrap();
    assert_eq!(slot_resolved.model_source, ModelSource::Slot);

    let explicit_model = resolve_work_type_routing(
        &db,
        Some("bounded_feature"),
        false,
        None,
        None,
        None,
        Some("opus-high"),
        "bounded_feature",
    )
    .unwrap();
    assert_eq!(explicit_model.model_source, ModelSource::Explicit);

    let explicit_agent = resolve_work_type_routing(
        &db,
        Some("bounded_feature"),
        false,
        None,
        None,
        Some("codex"),
        None,
        "bounded_feature",
    )
    .unwrap();
    assert_eq!(explicit_agent.model_source, ModelSource::Explicit);
}
