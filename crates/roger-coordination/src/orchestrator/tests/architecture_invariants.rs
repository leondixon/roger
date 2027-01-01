use super::fixtures::{post_json, spawn_test_server};
use crate::orchestrator::bus::{reconcile_pending_gates, WakeupQueue};
use crate::orchestrator::store::{
    self, CreateOrchDecisionParams, CreateOrchTaskParams, TransitionError, UpdateOrchTaskParams,
};
use crate::orchestrator::subthreads;
use crate::orchestrator::task_lifecycle::{cancel_task_impl, reconcile_stale_runtime_tasks};
use crate::orchestrator::types::{OrchEvent, OrchTaskStatus};
use crate::orchestrator::waits;
use axum::http::StatusCode;
use serde_json::json;
use std::time::Duration;

fn create_sample_task(db: &crate::db::Database, title: &str) -> crate::orchestrator::types::OrchTask {
    store::create_task(
        db,
        CreateOrchTaskParams {
            title: title.to_string(),
            goal: format!("Goal for {title}"),
            agent_id: "claude".to_string(),
            model: "sonnet-medium".to_string(),
            ..Default::default()
        },
    )
    .unwrap()
}

#[tokio::test]
async fn transition_task_rejects_clobbering_cancelled_and_completed() {
    let (_base, state, _tmp) = spawn_test_server().await;
    let task = create_sample_task(&state.db, "CAS Guard");

    let running = store::transition_task(
        &state.db,
        &task.id,
        &[OrchTaskStatus::Queued],
        OrchTaskStatus::Running,
        UpdateOrchTaskParams::default(),
    )
    .unwrap();
    assert_eq!(running.status, OrchTaskStatus::Running);

    let cancelled = store::transition_task(
        &state.db,
        &task.id,
        &[OrchTaskStatus::Running],
        OrchTaskStatus::Cancelled,
        UpdateOrchTaskParams::default(),
    )
    .unwrap();
    assert_eq!(cancelled.status, OrchTaskStatus::Cancelled);

    let err = store::transition_task(
        &state.db,
        &task.id,
        &[OrchTaskStatus::Running, OrchTaskStatus::NeedsApproval],
        OrchTaskStatus::Failed,
        UpdateOrchTaskParams {
            error: Some(Some("late drop".to_string())),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert_eq!(
        err,
        TransitionError::Conflict {
            current: OrchTaskStatus::Cancelled,
            attempted: OrchTaskStatus::Failed,
        }
    );

    let fresh = store::get_task(&state.db, &task.id).unwrap().unwrap();
    assert_eq!(fresh.status, OrchTaskStatus::Cancelled);
}

#[tokio::test]
async fn cancel_and_delete_blocked_while_merge_active_and_raii_guard_releases_on_drop() {
    let (_base, state, _tmp) = spawn_test_server().await;
    let task = create_sample_task(&state.db, "Merge Guard");

    let guard = state
        .orchestrator
        .claim_active_merge(&task.id)
        .expect("first merge claim succeeds");
    assert!(state.orchestrator.is_merge_active(&task.id).await);
    assert!(state.orchestrator.claim_active_merge(&task.id).is_none());

    let cancel_err = cancel_task_impl(&state, &task.id).await.unwrap_err();
    assert!(cancel_err.to_ascii_lowercase().contains("merg"), "got: {cancel_err}");

    let delete_err = subthreads::delete_with_subthreads(&state, &task.id)
        .await
        .unwrap_err();
    assert!(delete_err.to_ascii_lowercase().contains("merg"), "got: {delete_err}");

    drop(guard);
    assert!(!state.orchestrator.is_merge_active(&task.id).await);

    let cancelled = cancel_task_impl(&state, &task.id).await.unwrap().unwrap();
    assert_eq!(cancelled.status, OrchTaskStatus::Cancelled);
}

#[tokio::test]
async fn decision_resolution_reopens_card_when_turn_start_fails() {
    let (base, state, _tmp) = spawn_test_server().await;
    let task = create_sample_task(&state.db, "Decision Reopen");
    store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::NeedsDecision),
            ..Default::default()
        },
    )
    .unwrap();
    let decision = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            kind: Some("decision".to_string()),
            title: "Choose option".to_string(),
            summary: "Summary".to_string(),
            question: "Which way?".to_string(),
            options: Vec::new(),
            questions: Vec::new(),
        },
    )
    .unwrap();

    let _merge_guard = state
        .orchestrator
        .claim_active_merge(&task.id)
        .expect("claim merge to block continue_task_turn");

    let (status, _body) = post_json(
        format!("{base}/api/orchestrator/decisions/{}/resolve", decision.id),
        json!({
            "outcome": "custom",
            "answer": "Go with Option A",
            "resume": true
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    let reopened = store::get_decision(&state.db, &decision.id)
        .unwrap()
        .unwrap();
    assert_eq!(reopened.status, "pending");

    let fresh_task = store::get_task(&state.db, &task.id).unwrap().unwrap();
    assert_eq!(fresh_task.status, OrchTaskStatus::NeedsDecision);
}

#[tokio::test]
async fn watchdog_repairs_orphaned_needs_decision_and_stale_merge_in_progress() {
    let (_base, state, _tmp) = spawn_test_server().await;
    let orphaned = create_sample_task(&state.db, "Orphaned Decision");
    store::update_task(
        &state.db,
        &orphaned.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::NeedsDecision),
            ..Default::default()
        },
    )
    .unwrap();

    let stale_merge = create_sample_task(&state.db, "Stale Merge Flag");
    store::update_task(
        &state.db,
        &stale_merge.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            merge_in_progress: Some(true),
            ..Default::default()
        },
    )
    .unwrap();

    let reconciled = reconcile_stale_runtime_tasks(&state, Duration::ZERO).await;
    assert!(reconciled >= 2);

    let fresh_orphaned = store::get_task(&state.db, &orphaned.id).unwrap().unwrap();
    assert_eq!(fresh_orphaned.status, OrchTaskStatus::Paused);

    let fresh_stale = store::get_task(&state.db, &stale_merge.id).unwrap().unwrap();
    assert_eq!(fresh_stale.status, OrchTaskStatus::Completed);
    assert!(!fresh_stale.merge_in_progress);
}

#[tokio::test]
async fn clank_advance_guard_tracks_dirty_flag_and_cancel_cleans_clank_slices() {
    let (_base, state, _tmp) = spawn_test_server().await;
    let lead = create_sample_task(&state.db, "Clank Lead");

    let guard = state
        .orchestrator
        .try_claim_clank_advance(&lead.id)
        .expect("first clank advance claim succeeds");
    assert!(state.orchestrator.try_claim_clank_advance(&lead.id).is_none());
    assert!(guard.take_dirty_or_release());
    assert!(!guard.take_dirty_or_release());
    drop(guard);
    assert!(state.orchestrator.try_claim_clank_advance(&lead.id).is_some());

    let now = store::now_rfc3339();
    state
        .db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO orch_clank_slices (
                    lead_task_id, key, position, title, prompt, work_type, owns_json, state, slot, created_at, updated_at
                ) VALUES (?1, 'slice-1', 0, 'Slice 1', 'Do thing', 'feature_spec', '[]', 'waiting', 'easy', ?2, ?2)",
                rusqlite::params![&lead.id, &now],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
        })
        .unwrap();

    let _ = subthreads::cancel_with_subthreads(&state, &lead.id)
        .await
        .unwrap();
    let active_count: i64 = state
        .db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM orch_clank_slices WHERE lead_task_id = ?1 AND state IN ('waiting', 'running', 'merging')",
                rusqlite::params![&lead.id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
    assert_eq!(active_count, 0);

    assert!(store::delete_task(&state.db, &lead.id).unwrap());
    let total_count: i64 = state
        .db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM orch_clank_slices WHERE lead_task_id = ?1",
                rusqlite::params![&lead.id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
    assert_eq!(total_count, 0);
}

#[tokio::test]
async fn wakeup_queue_coalesces_by_task_id_and_requeues_failed_batch() {
    let mut queue = WakeupQueue::default();
    queue.push_bounded(OrchEvent::TaskTurnFinished {
        task_id: "otask_1".to_string(),
        title: "First".to_string(),
        summary: "turn 1".to_string(),
        assistant_message: "m1".to_string(),
    });
    queue.push_bounded(OrchEvent::TaskFailed {
        task_id: "otask_2".to_string(),
        title: "Second".to_string(),
        error: "boom".to_string(),
    });
    queue.push_bounded(OrchEvent::TaskCompleted {
        task_id: "otask_1".to_string(),
        title: "First".to_string(),
        summary: "done".to_string(),
        artifacts: Vec::new(),
    });

    assert_eq!(queue.events.len(), 2);
    assert!(matches!(
        &queue.events[0],
        OrchEvent::TaskCompleted { task_id, .. } if task_id == "otask_1"
    ));

    let failed_batch = std::mem::take(&mut queue.events);
    queue.push_bounded(OrchEvent::TaskCompleted {
        task_id: "otask_2".to_string(),
        title: "Second".to_string(),
        summary: "recovered".to_string(),
        artifacts: Vec::new(),
    });
    queue.requeue_failed_batch(failed_batch);

    assert_eq!(queue.events.len(), 2);
    assert!(queue.events.iter().any(|ev| matches!(
        ev,
        OrchEvent::TaskCompleted { task_id, summary, .. } if task_id == "otask_2" && summary == "recovered"
    )));
    assert!(queue.events.iter().any(|ev| matches!(
        ev,
        OrchEvent::TaskCompleted { task_id, .. } if task_id == "otask_1"
    )));
}

#[tokio::test]
async fn reconcile_pending_gates_recovers_needs_approval_after_lag() {
    let (_base, state, _tmp) = spawn_test_server().await;
    let task = create_sample_task(&state.db, "Lag Gate Recovery");
    let _turn = state.orchestrator.register_active_task(&task.id).await;
    store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Running),
            ..Default::default()
        },
    )
    .unwrap();

    let gate = state.approval_gate.clone();
    let db = state.db.clone();
    let events = state.events.clone();
    let tid = task.id.clone();
    let waiter = tokio::spawn(async move {
        let _ = gate
            .request_approval(
                &db,
                &events,
                Some(tid),
                "linear",
                "linear.comment",
                "Post comment".to_string(),
                json!({"body": "hi"}),
            )
            .await;
    });

    tokio::time::sleep(Duration::from_millis(40)).await;
    reconcile_pending_gates(&state).await;

    let gated = store::get_task(&state.db, &task.id).unwrap().unwrap();
    assert_eq!(gated.status, OrchTaskStatus::NeedsApproval);

    let pending = state.approval_gate.list_pending().await;
    assert_eq!(pending.len(), 1);
    state
        .approval_gate
        .resolve(
            &pending[0].id,
            crate::models::ApprovalDecisionReq {
                decision: "reject".to_string(),
                edited_payload: None,
                reason: Some("test".to_string()),
            },
        )
        .await
        .unwrap();
    let _ = waiter.await;

    reconcile_pending_gates(&state).await;
    let recovered = store::get_task(&state.db, &task.id).unwrap().unwrap();
    assert_eq!(recovered.status, OrchTaskStatus::Running);
}

#[tokio::test]
async fn held_subthread_direct_completion_clears_held_flag_for_parent() {
    let (_base, state, _tmp) = spawn_test_server().await;
    let parent = create_sample_task(&state.db, "Parent");
    let child = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Child".to_string(),
            goal: "Subtask".to_string(),
            agent_id: "claude".to_string(),
            model: "sonnet-medium".to_string(),
            parent_task_id: Some(parent.id.clone()),
            ..Default::default()
        },
    )
    .unwrap();

    waits::add_waits(
        &state.db,
        &parent.id,
        std::slice::from_ref(&child.id),
        waits::WaitRule::Finished,
    )
    .unwrap();
    waits::set_held(&state.db, &parent.id, waits::WaitRule::Finished, true).unwrap();
    assert!(store::get_task(&state.db, &parent.id)
        .unwrap()
        .unwrap()
        .waits_held);

    assert!(
        waits::clear_held_for(&state.db, &parent.id, &child.id, waits::WaitRule::Finished)
            .unwrap()
    );
    assert!(!store::get_task(&state.db, &parent.id)
        .unwrap()
        .unwrap()
        .waits_held);
}
