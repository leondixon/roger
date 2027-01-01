use super::fallback_fixture::Harness;
use super::decisions::{auto_resolve_pending_decisions_for_task, resolve_decision_with_attachments};
use super::model_changes;
use super::runner::{continue_task_turn, spawn_task_turn};
use super::safeguard;
use super::store::{self, CreateOrchTaskParams, UpdateOrchTaskParams};
use super::task_lifecycle::reconcile_interrupted_tasks;
use super::types::{
    AutonomyMode, LoopMode, LoopPhase, ModelChangeCause, ModelSource, OrchLoopConfig,
    OrchLoopState, OrchTask, OrchTaskStatus, RoutingSlot, SAFEGUARD_REWRITE_OPTION_ID,
    SAFEGUARD_STOP_OPTION_ID, SAFEGUARD_SWITCH_OPTION_ID,
};
use std::time::Duration;

fn new_slot_thread(harness: &Harness, agent: &str, model: &str, slot: RoutingSlot) -> OrchTask {
    store::create_task(
        &harness.state.db,
        CreateOrchTaskParams {
            title: "Safeguard & Routing Test".into(),
            goal: "Initial goal".into(),
            branch: Some("roger/test-branch".into()),
            agent_id: agent.into(),
            model: model.into(),
            model_source: Some(ModelSource::Slot),
            routing_slot: Some(slot),
            base_routing_slot: Some(slot),
            ..Default::default()
        },
    )
    .unwrap()
}

async fn wait_settled(harness: &Harness, id: &str) -> OrchTask {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let task = store::get_task(&harness.state.db, id).unwrap().unwrap();
            if task.status != OrchTaskStatus::Running
                && !harness.state.orchestrator.is_task_active(id).await
            {
                return task;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("turn did not settle")
}

#[tokio::test]
async fn preset_change_updates_slot_thread_on_followup_and_resume() {
    let harness = Harness::new(false, false);
    let task = new_slot_thread(&harness, "claude", "sonnet-high", RoutingSlot::Medium);

    let mut settings = harness.state.db.get_settings().unwrap();
    settings.orchestration_medium_agent = "agy".into();
    settings.orchestration_medium_model = "gemini-4-neon-medium".into();
    harness.state.db.save_settings(&settings).unwrap();

    continue_task_turn(
        harness.state.clone(),
        task.id.clone(),
        "Follow up after preset change".into(),
        Vec::new(),
    )
    .await
    .unwrap();
    let after_followup = wait_settled(&harness, &task.id).await;
    assert_eq!(after_followup.agent_id, "agy");
    assert_eq!(after_followup.model, "gemini-4-neon-medium");
    let changes = model_changes::list(&harness.state.db, &task.id).unwrap();
    assert!(changes
        .iter()
        .any(|c| c.cause == ModelChangeCause::RoutingDefault
            && c.to_agent_id == "agy"
            && c.to_model == "gemini-4-neon-medium"));

    settings.orchestration_medium_agent = "claude".into();
    settings.orchestration_medium_model = "opus-medium".into();
    harness.state.db.save_settings(&settings).unwrap();

    spawn_task_turn(
        harness.state.clone(),
        task.id.clone(),
        "Resume after second preset change".into(),
    )
    .await
    .unwrap();
    let after_resume = wait_settled(&harness, &task.id).await;
    assert_eq!(after_resume.agent_id, "claude");
    assert_eq!(after_resume.model, "opus-medium");
}

#[tokio::test]
async fn explicit_model_survives_preset_change() {
    let harness = Harness::new(false, false);
    let task = store::create_task(
        &harness.state.db,
        CreateOrchTaskParams {
            title: "Explicit Model".into(),
            goal: "Keep my model".into(),
            agent_id: "claude".into(),
            model: "sonnet-high".into(),
            model_source: Some(ModelSource::Explicit),
            routing_slot: Some(RoutingSlot::Medium),
            base_routing_slot: Some(RoutingSlot::Medium),
            ..Default::default()
        },
    )
    .unwrap();

    let mut settings = harness.state.db.get_settings().unwrap();
    settings.orchestration_medium_agent = "agy".into();
    settings.orchestration_medium_model = "gemini-4-neon-medium".into();
    harness.state.db.save_settings(&settings).unwrap();

    continue_task_turn(
        harness.state.clone(),
        task.id.clone(),
        "Run turn".into(),
        Vec::new(),
    )
    .await
    .unwrap();
    let after = wait_settled(&harness, &task.id).await;
    assert_eq!(after.agent_id, "claude");
    assert_eq!(after.model, "sonnet-high");
}

#[tokio::test]
async fn refused_turn_opens_safeguard_card_holds_queue_stops_loop_and_survives_restart() {
    let harness = Harness::new(false, false);
    let task = new_slot_thread(&harness, "claude", "sonnet-high", RoutingSlot::Medium);

    store::update_task(
        &harness.state.db,
        &task.id,
        UpdateOrchTaskParams {
            loop_config: Some(Some(OrchLoopConfig {
                mode: LoopMode::ShellCheck,
                max_iterations: 5,
                verify_command: Some("true".into()),
                ..Default::default()
            })),
            loop_state: Some(Some(OrchLoopState::initial_running())),
            ..Default::default()
        },
    )
    .unwrap();
    store::enqueue_task_message(&harness.state.db, &task.id, "Queued follow-up", &[])
        .unwrap();

    continue_task_turn(
        harness.state.clone(),
        task.id.clone(),
        "trigger_refusal\nrefuse_reason: Policy blocked this prompt.".into(),
        Vec::new(),
    )
    .await
    .unwrap();

    let blocked = wait_settled(&harness, &task.id).await;
    assert_eq!(blocked.status, OrchTaskStatus::NeedsDecision);
    let info = blocked
        .safeguard_block
        .as_ref()
        .expect("safeguard_block should be persisted");
    assert_eq!(info.agent_id, "claude");
    assert_eq!(info.model, blocked.model);
    assert_eq!(info.reason, "Policy blocked this prompt.");
    assert!(info.message_id.is_some());
    assert!(!harness
        .state
        .db
        .has_acp_session(&task.id, "claude")
        .unwrap());
    assert_eq!(blocked.queued_messages.len(), 1);
    assert_eq!(
        blocked.loop_state.as_ref().map(|s| s.phase),
        Some(LoopPhase::Stopped)
    );

    let decisions = store::list_decisions(&harness.state.db, Some(&task.id)).unwrap();
    assert_eq!(decisions.len(), 1);
    let card = &decisions[0];
    assert_eq!(card.status, "pending");
    assert!(card.is_safeguard_block());
    assert_eq!(card.title, "Blocked by Claude's safeguards");
    assert_eq!(card.question, "Policy blocked this prompt.");
    assert!(card.options.iter().any(|o| o.id == SAFEGUARD_SWITCH_OPTION_ID));
    assert!(card.options.iter().any(|o| o.id == SAFEGUARD_REWRITE_OPTION_ID));
    assert!(card.options.iter().any(|o| o.id == SAFEGUARD_STOP_OPTION_ID));

    reconcile_interrupted_tasks(&harness.state, &std::collections::HashSet::new()).await;
    let after_restart = store::get_task(&harness.state.db, &task.id).unwrap().unwrap();
    assert_eq!(after_restart.status, OrchTaskStatus::NeedsDecision);
    assert!(after_restart.safeguard_block.is_some());
}

#[tokio::test]
async fn safeguard_switch_resends_request_in_new_session() {
    let harness = Harness::new(false, false);
    let task = new_slot_thread(&harness, "claude", "sonnet-high", RoutingSlot::Medium);

    continue_task_turn(
        harness.state.clone(),
        task.id.clone(),
        "Please help with this task\ntrigger_refusal".into(),
        Vec::new(),
    )
    .await
    .unwrap();
    let blocked = wait_settled(&harness, &task.id).await;
    assert_eq!(blocked.status, OrchTaskStatus::NeedsDecision);

    let card = store::list_decisions(&harness.state.db, Some(&task.id))
        .unwrap()
        .into_iter()
        .next()
        .unwrap();

    resolve_decision_with_attachments(
        &harness.state,
        &card.id,
        "Switch to Gemini · medium",
        Some(SAFEGUARD_SWITCH_OPTION_ID),
        None,
        true,
        Vec::new(),
        None,
        None,
        None,
    )
    .await
    .unwrap();

    let after = wait_settled(&harness, &task.id).await;
    assert_eq!(after.agent_id, "agy");
    assert_eq!(after.model_source, Some(ModelSource::Explicit));
    assert_eq!(after.status, OrchTaskStatus::NeedsDecision);
    assert!(after.safeguard_block.is_some());
    assert_eq!(after.safeguard_block.as_ref().unwrap().agent_id, "agy");
}

#[tokio::test]
async fn safeguard_rewrite_excludes_blocked_text_from_next_session() {
    let harness = Harness::new(false, false);
    let task = new_slot_thread(&harness, "claude", "sonnet-high", RoutingSlot::Medium);

    continue_task_turn(
        harness.state.clone(),
        task.id.clone(),
        "SECRET_BLOCKED_PHRASE trigger_refusal".into(),
        Vec::new(),
    )
    .await
    .unwrap();
    let blocked = wait_settled(&harness, &task.id).await;
    assert_eq!(blocked.status, OrchTaskStatus::NeedsDecision);

    let card = store::list_decisions(&harness.state.db, Some(&task.id))
        .unwrap()
        .into_iter()
        .next()
        .unwrap();

    resolve_decision_with_attachments(
        &harness.state,
        &card.id,
        "Safe rewritten request",
        Some(SAFEGUARD_REWRITE_OPTION_ID),
        None,
        true,
        Vec::new(),
        None,
        None,
        None,
    )
    .await
    .unwrap();

    let after = wait_settled(&harness, &task.id).await;
    assert_eq!(after.status, OrchTaskStatus::Completed);
    assert!(after.safeguard_block.is_none());

    let all_messages = store::list_task_messages(&harness.state.db, &task.id).unwrap();
    assert!(all_messages
        .iter()
        .any(|m| m.content.contains("SECRET_BLOCKED_PHRASE")));
    let history_messages =
        safeguard::filter_messages_for_history(&harness.state.db, &task.id, all_messages);
    assert!(!history_messages
        .iter()
        .any(|m| m.content.contains("SECRET_BLOCKED_PHRASE")));
    assert!(history_messages
        .iter()
        .any(|m| m.content.contains("Safe rewritten request")));
}

#[tokio::test]
async fn safeguard_stop_cancels_thread_and_keeps_branch() {
    let harness = Harness::new(false, false);
    let task = new_slot_thread(&harness, "claude", "sonnet-high", RoutingSlot::Medium);

    continue_task_turn(
        harness.state.clone(),
        task.id.clone(),
        "trigger_refusal_empty".into(),
        Vec::new(),
    )
    .await
    .unwrap();
    let blocked = wait_settled(&harness, &task.id).await;
    assert_eq!(blocked.status, OrchTaskStatus::NeedsDecision);
    assert_eq!(
        blocked.safeguard_block.as_ref().unwrap().reason,
        "No reason was given."
    );

    let card = store::list_decisions(&harness.state.db, Some(&task.id))
        .unwrap()
        .into_iter()
        .next()
        .unwrap();

    resolve_decision_with_attachments(
        &harness.state,
        &card.id,
        "Stop this thread",
        Some(SAFEGUARD_STOP_OPTION_ID),
        None,
        true,
        Vec::new(),
        None,
        None,
        None,
    )
    .await
    .unwrap();

    let stopped = store::get_task(&harness.state.db, &task.id).unwrap().unwrap();
    assert_eq!(stopped.status, OrchTaskStatus::Cancelled);
    assert!(stopped.safeguard_block.is_none());
    assert_eq!(stopped.branch.as_deref(), Some("roger/test-branch"));
}

#[tokio::test]
async fn autonomous_thread_pauses_on_safeguard_card() {
    let harness = Harness::new(false, false);
    let task = new_slot_thread(&harness, "claude", "sonnet-high", RoutingSlot::Medium);
    store::update_task(
        &harness.state.db,
        &task.id,
        UpdateOrchTaskParams {
            autonomy_mode: Some(AutonomyMode::Full),
            ..Default::default()
        },
    )
    .unwrap();

    continue_task_turn(
        harness.state.clone(),
        task.id.clone(),
        "trigger_refusal".into(),
        Vec::new(),
    )
    .await
    .unwrap();
    let blocked = wait_settled(&harness, &task.id).await;
    assert_eq!(blocked.status, OrchTaskStatus::NeedsDecision);
    assert!(blocked.safeguard_block.is_some());

    let (after, resolved_ids) =
        auto_resolve_pending_decisions_for_task(&harness.state, &blocked)
            .await
            .unwrap();
    assert!(resolved_ids.is_empty());
    assert_eq!(after.status, OrchTaskStatus::NeedsDecision);
    assert!(after.safeguard_block.is_some());
}

#[tokio::test]
async fn safeguard_card_creation_failure_marks_thread_failed() {
    let harness = Harness::new(false, false);
    let task = new_slot_thread(&harness, "claude", "sonnet-medium", RoutingSlot::Medium);

    harness
        .state
        .db
        .with_conn(|conn| {
            conn.execute_batch(
                "CREATE TRIGGER fail_decision_insert BEFORE INSERT ON orch_decisions
                 BEGIN SELECT RAISE(ABORT, 'card store unavailable'); END;",
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();

    continue_task_turn(
        harness.state.clone(),
        task.id.clone(),
        "trigger_refusal".into(),
        Vec::new(),
    )
    .await
    .unwrap();

    let after = wait_settled(&harness, &task.id).await;
    assert_eq!(after.status, OrchTaskStatus::Failed);
    assert!(after.error.is_some());
}
