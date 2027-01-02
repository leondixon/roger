use super::autonomy::AUTO_RESOLVED_PREFIX;
use super::lifecycle_fixture::{fixture, within_deadline};
use super::runner::build_worker_context_block;
use super::store::{
    self, CreateOrchDecisionParams, CreateOrchTaskParams,
    UpdateOrchTaskParams,
};
use super::types::{
    AutonomyMode, OrchDecisionOption, OrchDecisionQuestion, OrchEvent, OrchTaskStatus,
};
use crate::events::ServerEvent;
use reqwest::StatusCode;
use serde_json::{json, Value};
use std::time::Duration;

async fn mcp_call(
    client: &reqwest::Client,
    base: &str,
    role: &str,
    name: &str,
    args: Value,
) -> Result<Value, String> {
    let resp: Value = client
        .post(format!("{base}/mcp/orchestrator?role={role}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": args }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let text = resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_string();
    if resp["result"]["isError"] == true {
        return Err(text);
    }
    Ok(serde_json::from_str(&text).unwrap())
}

#[tokio::test]
async fn autonomy_mode_persistence_and_migration_idempotency() {
    within_deadline(async {
        let f = fixture().await;

        f.state.db.with_conn(crate::db::init_orchestrator_tables).unwrap();
        f.state.db.with_conn(crate::db::init_orchestrator_tables).unwrap();

        let task = store::create_task(
            &f.state.db,
            CreateOrchTaskParams {
                title: "Autonomy Persist".into(),
                goal: "Verify column persistence".into(),
                project_id: Some(f.project_id.clone()),
                repo_id: None,
                branch: None,
                base_branch: None,
                worktree_path: None,
                agent_id: "mock".into(),
                model: "mock-model".into(),
                model_source: None,
                work_type: None,
                routing_slot: None,
                base_routing_slot: None,
                slot_escalation_reason: None,
                is_writer: false,
                work_key: None,
                allow_duplicate_work_key: false,
                parent_task_id: None,
                source_task_ids: Vec::new(),
                requested_node_id: None,
            },
        )
        .unwrap();

        assert_eq!(task.autonomy_mode, AutonomyMode::Off);
        assert_eq!(
            store::get_task(&f.state.db, &task.id)
                .unwrap()
                .unwrap()
                .autonomy_mode,
            AutonomyMode::Off
        );

        let updated = store::update_task(
            &f.state.db,
            &task.id,
            UpdateOrchTaskParams {
                autonomy_mode: Some(AutonomyMode::Full),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(updated.autonomy_mode, AutonomyMode::Full);

        f.state.db.with_conn(crate::db::init_orchestrator_tables).unwrap();
        assert_eq!(
            store::get_task(&f.state.db, &task.id)
                .unwrap()
                .unwrap()
                .autonomy_mode,
            AutonomyMode::Full
        );

        let back_off = store::update_task(
            &f.state.db,
            &task.id,
            UpdateOrchTaskParams {
                autonomy_mode: Some(AutonomyMode::Off),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(back_off.autonomy_mode, AutonomyMode::Off);
    })
    .await;
}

#[tokio::test]
async fn set_task_autonomy_validates_persists_and_auto_resolves_plan() {
    within_deadline(async {
        let f = fixture().await;

        let bad_mode = f
            .client
            .post(format!("{}/api/orchestrator/tasks/missing/autonomy", f.base))
            .json(&json!({ "autonomy_mode": "yolo" }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_mode.status(), StatusCode::BAD_REQUEST);

        let missing_task = f
            .client
            .post(format!("{}/api/orchestrator/tasks/missing/autonomy", f.base))
            .json(&json!({ "autonomy_mode": "full" }))
            .send()
            .await
            .unwrap();
        assert_eq!(missing_task.status(), StatusCode::NOT_FOUND);

        let task = f.bare_thread("Toggle Plan Auto-Resolve", None);
        let decision = store::create_decision(
            &f.state.db,
            CreateOrchDecisionParams {
                task_id: task.id.clone(),
                kind: Some("plan".into()),
                title: "Build Plan".into(),
                question: "Approve the plan?".into(),
                summary: "Summary".into(),
                options: vec![],
                questions: vec![OrchDecisionQuestion {
                    id: "q1".into(),
                    prompt: "Mode?".into(),
                    section_heading: None,
                    options: vec![
                        OrchDecisionOption {
                            id: "a".into(),
                            label: "Manual".into(),
                            description: None,
                            recommended: false,
                            terminal_command: None,
                            routing: None,
                        },
                        OrchDecisionOption {
                            id: "b".into(),
                            label: "Autonomous".into(),
                            description: None,
                            recommended: true,
                            terminal_command: None,
                            routing: None,
                        },
                    ],
                    allow_custom: true,
                }],
            },
        )
        .unwrap();
        store::update_task(
            &f.state.db,
            &task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::NeedsDecision),
                ..Default::default()
            },
        )
        .unwrap();

        let mut rx = f.state.events.subscribe();

        let resp = f
            .client
            .post(format!(
                "{}/api/orchestrator/tasks/{}/autonomy",
                f.base, task.id
            ))
            .json(&json!({ "autonomy_mode": "full" }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body: Value = resp.json().await.unwrap();
        assert_eq!(body["task"]["autonomy_mode"], "full");
        assert_eq!(
            body["auto_resolved_decision_ids"],
            json!([decision.id])
        );

        let resolved = store::get_decision(&f.state.db, &decision.id)
            .unwrap()
            .unwrap();
        assert_eq!(resolved.status, "resolved");
        assert_eq!(resolved.outcome.as_deref(), Some("approve"));
        let answer = resolved.answer.unwrap_or_default();
        assert!(answer.starts_with(AUTO_RESOLVED_PREFIX));
        assert!(answer.contains("- Mode?: Autonomous"));

        let mut saw_task_updated = false;
        let mut saw_decision_resolved = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while tokio::time::Instant::now() < deadline && (!saw_task_updated || !saw_decision_resolved)
        {
            match tokio::time::timeout(Duration::from_millis(100), rx.recv()).await {
                Ok(Ok(ServerEvent::OrchestratorEvent(OrchEvent::TaskUpdated { task: t })))
                    if t.id == task.id =>
                {
                    saw_task_updated = true;
                }
                Ok(Ok(ServerEvent::OrchestratorEvent(OrchEvent::DecisionResolved {
                    decision: d,
                    ..
                }))) if d.id == decision.id => {
                    saw_decision_resolved = true;
                }
                Ok(Ok(_)) | Ok(Err(_)) => {}
                Err(_) => break,
            }
        }
        assert!(saw_task_updated);
        assert!(saw_decision_resolved);

        let off_resp = f
            .client
            .post(format!(
                "{}/api/orchestrator/tasks/{}/autonomy",
                f.base, task.id
            ))
            .json(&json!({ "autonomy_mode": "off" }))
            .send()
            .await
            .unwrap();
        assert_eq!(off_resp.status(), StatusCode::OK);
        let off_body: Value = off_resp.json().await.unwrap();
        assert_eq!(off_body["task"]["autonomy_mode"], "off");
        assert_eq!(off_body["auto_resolved_decision_ids"], json!([]));
    })
    .await;
}

#[tokio::test]
async fn execute_decision_request_respects_autonomy_mode() {
    within_deadline(async {
        let f = fixture().await;

        let auto_task = f.bare_thread("Autonomous Worker", None);
        store::update_task(
            &f.state.db,
            &auto_task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Running),
                autonomy_mode: Some(AutonomyMode::Full),
                ..Default::default()
            },
        )
        .unwrap();

        let auto_out = mcp_call(
            &f.client,
            &f.base,
            "task-worker",
            "task_request_decision",
            json!({
                "task_id": auto_task.id,
                "kind": "plan",
                "title": "Auto Plan",
                "summary": "Spec summary",
                "questions": [{
                    "id": "q1",
                    "prompt": "Pick approach?",
                    "options": [
                        { "id": "a", "label": "Fast", "recommended": true },
                        { "id": "b", "label": "Slow", "recommended": false }
                    ]
                }],
                "artifacts": [{
                    "kind": "spec",
                    "title": "Plan Spec",
                    "content": "## Overview\nAutonomous plan."
                }]
            }),
        )
        .await
        .unwrap();

        assert_eq!(auto_out["auto_resolved"], true);
        assert_eq!(auto_out["autonomy_mode"], "full");
        assert_eq!(auto_out["decision"]["status"], "resolved");
        assert_eq!(auto_out["decision"]["outcome"], "approve");
        assert!(auto_out["decision"]["answer"]
            .as_str()
            .unwrap()
            .contains("- Pick approach?: Fast"));
        assert_eq!(auto_out["artifacts"].as_array().unwrap().len(), 1);
        assert_eq!(
            store::get_task(&f.state.db, &auto_task.id)
                .unwrap()
                .unwrap()
                .status,
            OrchTaskStatus::Running
        );

        let off_task = f.bare_thread("Manual Worker", None);
        store::update_task(
            &f.state.db,
            &off_task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Running),
                autonomy_mode: Some(AutonomyMode::Off),
                ..Default::default()
            },
        )
        .unwrap();

        let off_out = mcp_call(
            &f.client,
            &f.base,
            "task-worker",
            "task_request_decision",
            json!({
                "task_id": off_task.id,
                "kind": "plan",
                "title": "Manual Plan",
                "summary": "Needs user"
            }),
        )
        .await
        .unwrap();

        assert!(off_out.get("auto_resolved").is_none());
        assert_eq!(off_out["decision"]["status"], "pending");
        assert_eq!(
            store::get_task(&f.state.db, &off_task.id)
                .unwrap()
                .unwrap()
                .status,
            OrchTaskStatus::NeedsDecision
        );

        let parent_task = f.bare_thread("Results Parent", None);
        store::update_task(
            &f.state.db,
            &parent_task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Running),
                autonomy_mode: Some(AutonomyMode::Full),
                ..Default::default()
            },
        )
        .unwrap();
        let child = store::create_task(
            &f.state.db,
            CreateOrchTaskParams {
                title: "Option 1".into(),
                goal: "Variant".into(),
                project_id: Some(f.project_id.clone()),
                repo_id: None,
                branch: None,
                base_branch: None,
                worktree_path: None,
                agent_id: "mock".into(),
                model: "mock-model".into(),
                model_source: None,
                work_type: None,
                routing_slot: None,
                base_routing_slot: None,
                slot_escalation_reason: None,
                is_writer: false,
                work_key: None,
                allow_duplicate_work_key: false,
                parent_task_id: Some(parent_task.id.clone()),
                source_task_ids: Vec::new(),
                requested_node_id: None,
            },
        )
        .unwrap();
        store::update_task(
            &f.state.db,
            &child.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::ReadyToShip),
                ..Default::default()
            },
        )
        .unwrap();

        let results_out = mcp_call(
            &f.client,
            &f.base,
            "task-worker",
            "task_request_decision",
            json!({
                "task_id": parent_task.id,
                "kind": "results",
                "summary": "Compare options",
                "options": [{ "id": child.id, "description": "Good", "recommended": true }]
            }),
        )
        .await
        .unwrap();

        assert!(results_out.get("auto_resolved").is_none());
        assert_eq!(results_out["decision"]["status"], "pending");
        assert_eq!(
            store::get_task(&f.state.db, &parent_task.id)
                .unwrap()
                .unwrap()
                .status,
            OrchTaskStatus::NeedsDecision
        );
    })
    .await;
}

#[tokio::test]
async fn worker_context_includes_autonomy_section_only_when_full() {
    within_deadline(async {
        let f = fixture().await;
        let off_task = f.bare_thread("Off Context", None);
        let off_ctx = build_worker_context_block(&off_task);
        assert!(!off_ctx.contains("## Autonomous Mode (Active)"));

        let full_task = store::update_task(
            &f.state.db,
            &off_task.id,
            UpdateOrchTaskParams {
                autonomy_mode: Some(AutonomyMode::Full),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        let full_ctx = build_worker_context_block(&full_task);
        assert!(full_ctx.contains("## Autonomous Mode (Active)"));
    })
    .await;
}

#[tokio::test]
async fn set_task_node_endpoint_updates_requested_node_and_rejects_cancelled() {
    within_deadline(async {
        let f = fixture().await;

        let missing = f
            .client
            .post(format!("{}/api/orchestrator/tasks/missing/node", f.base))
            .json(&json!({ "requested_node_id": "local" }))
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::NOT_FOUND);

        let task = f.bare_thread("Node Switchable", None);
        store::update_task(
            &f.state.db,
            &task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::NeedsDecision),
                node_id: Some(Some("worker_old".to_string())),
                ..Default::default()
            },
        )
        .unwrap();

        let worker_resp = f
            .client
            .post(format!("{}/api/orchestrator/tasks/{}/node", f.base, task.id))
            .json(&json!({ "requested_node_id": "worker_omarchy" }))
            .send()
            .await
            .unwrap();
        assert_eq!(worker_resp.status(), StatusCode::OK);
        let worker_body: Value = worker_resp.json().await.unwrap();
        assert_eq!(worker_body["task"]["requested_node_id"], "worker_omarchy");
        assert!(worker_body["task"]["node_id"].is_null());

        let local_resp = f
            .client
            .post(format!("{}/api/orchestrator/tasks/{}/node", f.base, task.id))
            .json(&json!({ "requested_node_id": "LOCAL" }))
            .send()
            .await
            .unwrap();
        assert_eq!(local_resp.status(), StatusCode::OK);
        let local_body: Value = local_resp.json().await.unwrap();
        assert_eq!(local_body["task"]["requested_node_id"], "local");

        let auto_resp = f
            .client
            .post(format!("{}/api/orchestrator/tasks/{}/node", f.base, task.id))
            .json(&json!({ "requested_node_id": "auto" }))
            .send()
            .await
            .unwrap();
        assert_eq!(auto_resp.status(), StatusCode::OK);
        let auto_body: Value = auto_resp.json().await.unwrap();
        assert!(auto_body["task"]["requested_node_id"].is_null());

        store::update_task(
            &f.state.db,
            &task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Cancelled),
                ..Default::default()
            },
        )
        .unwrap();
        let cancelled = f
            .client
            .post(format!("{}/api/orchestrator/tasks/{}/node", f.base, task.id))
            .json(&json!({ "requested_node_id": "local" }))
            .send()
            .await
            .unwrap();
        assert_eq!(cancelled.status(), StatusCode::CONFLICT);
    })
    .await;
}
