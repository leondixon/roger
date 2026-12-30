use super::lifecycle_fixture::{commit_file, fixture, within_deadline};
use super::store::{self, UpdateOrchTaskParams};
use super::types::{OrchQueuedMessage, OrchTask, OrchTaskStatus};
use crate::models::Attachment;
use serde_json::{json, Value};
use std::time::Duration;

fn sample_attachment(id: &str, name: &str) -> Attachment {
    Attachment {
        id: id.to_string(),
        filename: name.to_string(),
        original_name: name.to_string(),
        mime: "text/plain".to_string(),
        size: 12,
        url: format!("/api/attachments/{id}/{name}"),
        is_image: false,
        created_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

async fn wait_for_streaming(state: &crate::coordination::state::AppState, id: &str) {
    tokio::time::timeout(Duration::from_secs(15), async {
        while !state
            .orchestrator
            .get_live_transcript(id)
            .await
            .is_some_and(|t| t.accumulated.contains("Partial output"))
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("mock turn should be streaming");
}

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
async fn store_crud_hydration_attachments_and_ordering() {
    within_deadline(async {
        let f = fixture().await;
        let task = f.bare_thread("Queue CRUD", None);
        assert!(f.get(&task.id).queued_messages.is_empty());
        assert!(store::list_tasks(&f.state.db, None, None, None)
            .unwrap()
            .into_iter()
            .find(|t| t.id == task.id)
            .unwrap()
            .queued_messages
            .is_empty());

        let att = sample_attachment("att_1", "notes.txt");
        let first =
            store::enqueue_task_message(&f.state.db, &task.id, "First note", std::slice::from_ref(&att))
                .unwrap();
        let second =
            store::enqueue_task_message(&f.state.db, &task.id, "Second note", &[]).unwrap();
        assert!(first.id.starts_with("oqm_"));
        assert_eq!(first.attachments.len(), 1);
        assert_eq!(first.attachments[0].original_name, "notes.txt");

        let hydrated = f.get(&task.id);
        let ids: Vec<&str> = hydrated
            .queued_messages
            .iter()
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(ids, vec![first.id.as_str(), second.id.as_str()]);
        assert_eq!(hydrated.queued_messages[0].attachments.len(), 1);
        assert_eq!(hydrated.queued_messages[0].attachments[0].id, "att_1");

        let listed_task = store::list_tasks(&f.state.db, None, None, None)
            .unwrap()
            .into_iter()
            .find(|t| t.id == task.id)
            .unwrap();
        assert_eq!(listed_task.queued_messages.len(), 2);

        let updated =
            store::update_queued_message(&f.state.db, &task.id, &first.id, "Edited note", None)
                .unwrap()
                .unwrap();
        assert_eq!(updated.content, "Edited note");
        assert!(updated.updated_at >= first.updated_at);
        assert!(store::update_queued_message(&f.state.db, &task.id, "missing", "x", None)
            .unwrap()
            .is_none());

        let snapshot: Vec<OrchQueuedMessage> =
            store::list_queued_messages(&f.state.db, &task.id).unwrap();
        store::delete_queued_messages_by_ids(
            &f.state.db,
            &task.id,
            &[first.id.clone(), second.id.clone()],
        )
        .unwrap();
        assert!(f.get(&task.id).queued_messages.is_empty());

        store::restore_queued_messages(&f.state.db, &snapshot).unwrap();
        store::restore_queued_messages(&f.state.db, &snapshot).unwrap();
        let restored = f.get(&task.id).queued_messages;
        assert_eq!(restored.len(), 2);
        assert_eq!(restored[0].id, first.id);
        assert_eq!(restored[0].content, "Edited note");
        assert_eq!(restored[0].attachments.len(), 1);
        assert_eq!(restored[1].id, second.id);

        assert!(store::delete_queued_message(&f.state.db, &task.id, &first.id).unwrap());
        assert!(!store::delete_queued_message(&f.state.db, &task.id, &first.id).unwrap());
        assert_eq!(f.get(&task.id).queued_messages.len(), 1);

        store::clear_queued_messages(&f.state.db, &task.id).unwrap();
        assert!(f.get(&task.id).queued_messages.is_empty());
    })
    .await;
}

#[tokio::test]
async fn send_while_running_queues_and_combines_on_normal_finish() {
    within_deadline(async {
        let f = fixture().await;
        let task = f.bare_thread("Combine followups", None);
        let release = f.tmp.join("release-combine");

        super::runner::spawn_task_turn(
            f.state.clone(),
            task.id.clone(),
            format!("holdturn={}", release.display()),
        )
        .await
        .unwrap();
        wait_for_streaming(&f.state, &task.id).await;

        let att1 = sample_attachment("att_1", "a.txt");
        let (s1, b1) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/send", task.id),
                Some(json!({ "content": "First queued", "attachments": [att1] })),
            )
            .await;
        assert_eq!(s1, 200, "{b1}");
        let t1: OrchTask = serde_json::from_value(b1).unwrap();
        assert_eq!(t1.queued_messages.len(), 1);
        assert_eq!(t1.queued_messages[0].content, "First queued");

        let att2 = sample_attachment("att_2", "b.txt");
        let (s2, b2) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/send", task.id),
                Some(json!({ "content": "Second queued", "attachments": [att2] })),
            )
            .await;
        assert_eq!(s2, 200, "{b2}");
        let t2: OrchTask = serde_json::from_value(b2).unwrap();
        assert_eq!(t2.queued_messages.len(), 2);

        let mcp_res = mcp_call(
            &f.client,
            &f.base,
            "orchestrator",
            "task_send",
            json!({ "task_id": task.id, "content": "Third via MCP" }),
        )
        .await
        .unwrap();
        assert_eq!(mcp_res["started"], false);
        assert_eq!(mcp_res["queued"], true);
        assert_eq!(mcp_res["task"]["queued_messages"].as_array().unwrap().len(), 3);

        let user_msgs_before = store::list_task_messages(&f.state.db, &task.id)
            .unwrap()
            .into_iter()
            .filter(|m| m.role == "user")
            .count();
        assert_eq!(user_msgs_before, 1);

        std::fs::write(&release, "go").unwrap();

        let settled = f
            .wait_for(&task.id, "combined followup turn to finish", |t| {
                t.queued_messages.is_empty()
                    && store::list_task_messages(&f.state.db, &t.id)
                        .unwrap()
                        .iter()
                        .filter(|m| m.role == "user")
                        .count()
                        == 2
                    && t.status != OrchTaskStatus::Running
            })
            .await;
        assert!(settled.queued_messages.is_empty());

        let user_msgs_after: Vec<_> = store::list_task_messages(&f.state.db, &task.id)
            .unwrap()
            .into_iter()
            .filter(|m| m.role == "user")
            .collect();
        assert_eq!(user_msgs_after.len(), 2);
        assert_eq!(
            user_msgs_after[1].content,
            "First queued\n\nSecond queued\n\nThird via MCP"
        );
        let att_ids: Vec<&str> = user_msgs_after[1]
            .attachments
            .iter()
            .map(|a| a.id.as_str())
            .collect();
        assert_eq!(att_ids, vec!["att_1", "att_2"]);
    })
    .await;
}

#[tokio::test]
async fn drain_after_task_complete_clears_merge_queued_and_skips_auto_merge() {
    within_deadline(async {
        let f = fixture().await;
        let (task, wt) = f.thread("Complete with queued", None).await;
        commit_file(&wt, "queued_feature.txt", "feature\n");
        let release = f.tmp.join("release-complete");

        super::runner::spawn_task_turn(
            f.state.clone(),
            task.id.clone(),
            format!("holdturn={}", release.display()),
        )
        .await
        .unwrap();
        wait_for_streaming(&f.state, &task.id).await;

        let (status, body) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/send", task.id),
                Some(json!({ "content": "One more tweak before merging" })),
            )
            .await;
        assert_eq!(status, 200, "{body}");

        let completed = f.task_complete(&task.id).await;
        assert_eq!(completed["status"], "testing");
        f.patch(
            &task.id,
            UpdateOrchTaskParams {
                merge_queued: Some(true),
                merge_queued_strategy: Some(Some("default".into())),
                ..Default::default()
            },
        );

        std::fs::write(&release, "go").unwrap();

        let done = f
            .wait_for(&task.id, "followup turn after task_complete", |t| {
                t.queued_messages.is_empty()
                    && store::list_task_messages(&f.state.db, &t.id)
                        .unwrap()
                        .iter()
                        .filter(|m| m.role == "user")
                        .count()
                        == 2
                    && t.status != OrchTaskStatus::Running
            })
            .await;

        assert!(!done.merge_queued);
        assert!(done.merged_at.is_none());
        assert!(!f.on_main("queued_feature.txt"));
        let user_msgs: Vec<_> = store::list_task_messages(&f.state.db, &task.id)
            .unwrap()
            .into_iter()
            .filter(|m| m.role == "user")
            .collect();
        assert_eq!(user_msgs[1].content, "One more tweak before merging");
    })
    .await;
}

#[tokio::test]
async fn holds_queued_messages_on_needs_decision_paused_and_failed_and_manual_drain() {
    within_deadline(async {
        let f = fixture().await;

        let decision_task = f.bare_thread("Decision hold", None);
        let release_dec = f.tmp.join("release-dec");
        super::runner::spawn_task_turn(
            f.state.clone(),
            decision_task.id.clone(),
            format!("holdturn={}", release_dec.display()),
        )
        .await
        .unwrap();
        wait_for_streaming(&f.state, &decision_task.id).await;
        let (s, b) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/send", decision_task.id),
                Some(json!({ "content": "Follow up after decision" })),
            )
            .await;
        assert_eq!(s, 200, "{b}");
        mcp_call(
            &f.client,
            &f.base,
            "task-worker",
            "task_request_decision",
            json!({
                "task_id": decision_task.id,
                "kind": "decision",
                "title": "Pick approach",
                "question": "A or B?"
            }),
        )
        .await
        .unwrap();
        std::fs::write(&release_dec, "go").unwrap();
        let after_dec = f
            .wait_for(&decision_task.id, "decision turn end", |t| {
                t.status == OrchTaskStatus::NeedsDecision
            })
            .await;
        assert_eq!(after_dec.queued_messages.len(), 1);
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(f.get(&decision_task.id).queued_messages.len(), 1);

        let (ds, db) = f
            .post(
                &format!(
                    "/api/orchestrator/tasks/{}/queued-messages/drain",
                    decision_task.id
                ),
                None,
            )
            .await;
        assert_eq!(ds, 200, "{db}");
        let drained = f
            .wait_for(&decision_task.id, "manual drain on decision", |t| {
                t.queued_messages.is_empty() && t.status != OrchTaskStatus::Running
            })
            .await;
        assert!(drained.queued_messages.is_empty());
        assert_eq!(
            store::list_task_messages(&f.state.db, &decision_task.id)
                .unwrap()
                .iter()
                .filter(|m| m.role == "user")
                .count(),
            2
        );

        let paused_task = f.bare_thread("Pause hold", None);
        super::runner::spawn_task_turn(
            f.state.clone(),
            paused_task.id.clone(),
            "waitcancel".to_string(),
        )
        .await
        .unwrap();
        wait_for_streaming(&f.state, &paused_task.id).await;
        let (ps, pb) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/send", paused_task.id),
                Some(json!({ "content": "Send after stop" })),
            )
            .await;
        assert_eq!(ps, 200, "{pb}");
        let (ss, sb) = f
            .post(&format!("/api/orchestrator/tasks/{}/stop", paused_task.id), None)
            .await;
        assert_eq!(ss, 200, "{sb}");
        let paused = f
            .wait_for(&paused_task.id, "pause settle", |t| {
                t.status == OrchTaskStatus::Paused
            })
            .await;
        assert_eq!(paused.queued_messages.len(), 1);
        let (pds, pdb) = f
            .post(
                &format!(
                    "/api/orchestrator/tasks/{}/queued-messages/drain",
                    paused_task.id
                ),
                None,
            )
            .await;
        assert_eq!(pds, 200, "{pdb}");
        f.wait_for(&paused_task.id, "manual drain on pause", |t| {
            t.queued_messages.is_empty() && t.status != OrchTaskStatus::Running
        })
        .await;

        let failed_task = f.bare_thread("Fail hold", None);
        store::enqueue_task_message(&f.state.db, &failed_task.id, "Keep after failure", &[])
            .unwrap();
        super::runner::spawn_task_turn(
            f.state.clone(),
            failed_task.id.clone(),
            "trigger_transient_error".to_string(),
        )
        .await
        .unwrap();
        let failed = f
            .wait_for(&failed_task.id, "failure settle", |t| {
                t.status == OrchTaskStatus::Failed
            })
            .await;
        assert_eq!(failed.queued_messages.len(), 1);
        assert_eq!(failed.queued_messages[0].content, "Keep after failure");
        let (fds, fdb) = f
            .post(
                &format!(
                    "/api/orchestrator/tasks/{}/queued-messages/drain",
                    failed_task.id
                ),
                None,
            )
            .await;
        assert_eq!(fds, 200, "{fdb}");
        f.wait_for(&failed_task.id, "manual drain on failure", |t| {
            t.queued_messages.is_empty() && t.status != OrchTaskStatus::Running
        })
        .await;
    })
    .await;
}

#[tokio::test]
async fn edit_delete_and_cancel_clear_queued_messages() {
    within_deadline(async {
        let f = fixture().await;
        let task = f.bare_thread("Edit and cancel", None);

        super::runner::spawn_task_turn(
            f.state.clone(),
            task.id.clone(),
            "waitcancel".to_string(),
        )
        .await
        .unwrap();
        wait_for_streaming(&f.state, &task.id).await;

        let (s1, b1) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/send", task.id),
                Some(json!({ "content": "Original text" })),
            )
            .await;
        assert_eq!(s1, 200, "{b1}");
        let m1_id = b1["queued_messages"][0]["id"].as_str().unwrap().to_string();

        let att = sample_attachment("att_only", "shot.png");
        let (s2, b2) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/send", task.id),
                Some(json!({ "content": "With file", "attachments": [att] })),
            )
            .await;
        assert_eq!(s2, 200, "{b2}");
        let m2_id = b2["queued_messages"][1]["id"].as_str().unwrap().to_string();

        let bad_edit = f
            .client
            .patch(format!(
                "{}/api/orchestrator/tasks/{}/queued-messages/{m1_id}",
                f.base, task.id
            ))
            .json(&json!({ "content": "   " }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_edit.status().as_u16(), 400);

        let edit_ok = f
            .client
            .patch(format!(
                "{}/api/orchestrator/tasks/{}/queued-messages/{m1_id}",
                f.base, task.id
            ))
            .json(&json!({ "content": "Updated text" }))
            .send()
            .await
            .unwrap();
        assert_eq!(edit_ok.status().as_u16(), 200);
        let edited_body: Value = edit_ok.json().await.unwrap();
        assert_eq!(edited_body["queued_messages"][0]["content"], "Updated text");

        let edit_att_empty = f
            .client
            .patch(format!(
                "{}/api/orchestrator/tasks/{}/queued-messages/{m2_id}",
                f.base, task.id
            ))
            .json(&json!({ "content": "" }))
            .send()
            .await
            .unwrap();
        assert_eq!(edit_att_empty.status().as_u16(), 200);

        let missing_edit = f
            .client
            .patch(format!(
                "{}/api/orchestrator/tasks/{}/queued-messages/oqm_missing",
                f.base, task.id
            ))
            .json(&json!({ "content": "nope" }))
            .send()
            .await
            .unwrap();
        assert_eq!(missing_edit.status().as_u16(), 404);

        let del_ok = f
            .client
            .delete(format!(
                "{}/api/orchestrator/tasks/{}/queued-messages/{m2_id}",
                f.base, task.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(del_ok.status().as_u16(), 200);
        let del_body: Value = del_ok.json().await.unwrap();
        assert_eq!(del_body["queued_messages"].as_array().unwrap().len(), 1);

        let del_missing = f
            .client
            .delete(format!(
                "{}/api/orchestrator/tasks/{}/queued-messages/{m2_id}",
                f.base, task.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(del_missing.status().as_u16(), 404);

        let drain_busy = f
            .post(
                &format!("/api/orchestrator/tasks/{}/queued-messages/drain", task.id),
                None,
            )
            .await;
        assert_eq!(drain_busy.0, 409);

        let (cs, cb) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/cancel", task.id),
                None,
            )
            .await;
        assert_eq!(cs, 200, "{cb}");
        assert_eq!(cb["status"], "cancelled");
        assert_eq!(cb["queued_messages"].as_array().unwrap().len(), 0);
        assert!(store::list_queued_messages(&f.state.db, &task.id)
            .unwrap()
            .is_empty());
    })
    .await;
}

#[tokio::test]
async fn mcp_task_send_refuses_pending_plan_and_decision_pointing_to_task_decide() {
    within_deadline(async {
        let f = fixture().await;

        let plan_task = f.bare_thread("Pending plan thread", None);
        let plan_res = mcp_call(
            &f.client,
            &f.base,
            "task-worker",
            "task_request_decision",
            json!({
                "task_id": plan_task.id,
                "kind": "plan",
                "title": "Implementation plan",
                "question": "Approve plan?"
            }),
        )
        .await
        .unwrap();
        let plan_id = plan_res["decision"]["id"].as_str().unwrap().to_string();

        let err = mcp_call(
            &f.client,
            &f.base,
            "orchestrator",
            "task_send",
            json!({ "task_id": plan_task.id, "content": "Go ahead and build it" }),
        )
        .await
        .unwrap_err();
        assert!(err.contains("task_decide"), "{err}");
        assert!(err.contains(&plan_id), "{err}");
        assert!(err.contains("approve"), "{err}");
        assert_eq!(f.get(&plan_task.id).status, OrchTaskStatus::NeedsDecision);
        assert_eq!(
            store::get_decision(&f.state.db, &plan_id)
                .unwrap()
                .unwrap()
                .status,
            "pending"
        );
        assert!(store::list_task_messages(&f.state.db, &plan_task.id)
            .unwrap()
            .is_empty());

        let dec_task = f.bare_thread("Pending decision thread", None);
        let dec_res = mcp_call(
            &f.client,
            &f.base,
            "task-worker",
            "task_request_decision",
            json!({
                "task_id": dec_task.id,
                "kind": "decision",
                "title": "Choose strategy",
                "question": "A or B?"
            }),
        )
        .await
        .unwrap();
        let dec_id = dec_res["decision"]["id"].as_str().unwrap().to_string();

        let err = mcp_call(
            &f.client,
            &f.base,
            "orchestrator",
            "task_send",
            json!({ "task_id": dec_task.id, "content": "Pick A" }),
        )
        .await
        .unwrap_err();
        assert!(err.contains("task_decide"), "{err}");
        assert!(err.contains(&dec_id), "{err}");
        assert_eq!(f.get(&dec_task.id).status, OrchTaskStatus::NeedsDecision);
        assert_eq!(
            store::get_decision(&f.state.db, &dec_id)
                .unwrap()
                .unwrap()
                .status,
            "pending"
        );
        assert!(store::list_task_messages(&f.state.db, &dec_task.id)
            .unwrap()
            .is_empty());
    })
    .await;
}

#[tokio::test]
async fn start_turn_supersedes_pending_plan_and_decision_and_unblocks_merge_and_accept() {
    within_deadline(async {
        let f = fixture().await;

        let (plan_task, plan_wt) = f.thread("Supersede pending plan", None).await;
        let plan_res = mcp_call(
            &f.client,
            &f.base,
            "task-worker",
            "task_request_decision",
            json!({
                "task_id": plan_task.id,
                "kind": "plan",
                "title": "Plan card",
                "question": "Review plan"
            }),
        )
        .await
        .unwrap();
        let plan_id = plan_res["decision"]["id"].as_str().unwrap().to_string();

        let mut events = f.state.orchestrator.subscribe();
        let (status, body) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/send", plan_task.id),
                Some(json!({ "content": "Adjust step 2 in the plan" })),
            )
            .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["status"], "running");
        assert_eq!(body["work_stage"], "planning");

        let plan_after = store::get_decision(&f.state.db, &plan_id).unwrap().unwrap();
        assert_eq!(plan_after.status, "resolved");
        assert_eq!(plan_after.outcome.as_deref(), Some("revise"));
        assert_eq!(
            plan_after.answer.as_deref(),
            Some("Adjust step 2 in the plan")
        );
        assert_eq!(
            store::count_pending_decisions_for_task(&f.state.db, &plan_task.id).unwrap(),
            0
        );

        let mut saw_resolved = false;
        while let Ok(ev) = events.try_recv() {
            if let super::types::OrchEvent::DecisionResolved { decision, .. } = ev {
                if decision.id == plan_id {
                    saw_resolved = true;
                }
            }
        }
        assert!(saw_resolved, "expected DecisionResolved for superseded plan");

        f.wait_for(&plan_task.id, "plan followup turn end", |t| {
            t.status != OrchTaskStatus::Running
        })
        .await;
        commit_file(&plan_wt, "superseded_plan.txt", "ready\n");
        let (merge_status, merge_body) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/merge", plan_task.id),
                Some(json!({ "strategy": "default" })),
            )
            .await;
        assert_eq!(merge_status, 200, "{merge_body}");
        assert!(f.on_main("superseded_plan.txt"));

        let dec_task = f.bare_thread("Supersede pending decision", None);
        let dec_res = mcp_call(
            &f.client,
            &f.base,
            "task-worker",
            "task_request_decision",
            json!({
                "task_id": dec_task.id,
                "kind": "decision",
                "title": "Trade-off",
                "question": "Option A or B?"
            }),
        )
        .await
        .unwrap();
        let dec_id = dec_res["decision"]["id"].as_str().unwrap().to_string();

        let (dec_send_status, dec_send_body) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/send", dec_task.id),
                Some(json!({ "content": "Actually skip that and finish up" })),
            )
            .await;
        assert_eq!(dec_send_status, 200, "{dec_send_body}");
        assert_eq!(dec_send_body["status"], "running");

        let dec_after = store::get_decision(&f.state.db, &dec_id).unwrap().unwrap();
        assert_eq!(dec_after.status, "resolved");
        assert_eq!(
            dec_after.answer.as_deref(),
            Some("Actually skip that and finish up")
        );
        assert_eq!(
            store::count_pending_decisions_for_task(&f.state.db, &dec_task.id).unwrap(),
            0
        );

        f.wait_for(&dec_task.id, "decision followup turn end", |t| {
            t.status != OrchTaskStatus::Running
        })
        .await;
        let (accept_status, accept_body) = f
            .post(
                &format!("/api/orchestrator/tasks/{}/accept", dec_task.id),
                Some(json!({})),
            )
            .await;
        assert_eq!(accept_status, 200, "{accept_body}");
    })
    .await;
}
