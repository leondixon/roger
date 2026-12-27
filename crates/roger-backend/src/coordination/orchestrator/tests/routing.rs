use super::fixtures::spawn_test_server;
use super::super::*;
use super::super::store::{self, CreateOrchTaskParams};
use super::super::types::*;
use crate::models::PatchSettingsReq;
use axum::http::StatusCode;
use serde_json::{json, Value};

#[tokio::test]
async fn per_stage_model_routing_plan_approval_switches_and_persists_while_revise_keeps_stage1()
{
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    // 1. Create a read-only Stage-1 Plan task on Neon High
    let task_a = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Stage-1 Plan Task A".into(),
            goal: "Design routing".into(),
            project_id: None,
            branch: Some("main".into()),
            base_branch: Some("main".into()),
            worktree_path: None,
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            ..Default::default()
        },
    )
    .unwrap();

    let dec_revise = store::create_decision(
        &state.db,
        store::CreateOrchDecisionParams {
            task_id: task_a.id.clone(),
            kind: Some("plan".into()),
            title: "Plan v1".into(),
            question: "Approve plan v1?".into(),
            summary: "Draft plan".into(),
            options: vec![],
            questions: vec![],
        },
    )
    .unwrap();

    // Revising a Plan must NEVER switch the model even if `model` is sent
    let rev_resp = client
        .post(format!(
            "{base}/api/orchestrator/decisions/{}/resolve",
            dec_revise.id
        ))
        .json(&json!({
            "answer": "Please clarify error handling.",
            "action": "revise",
            "resume": false,
            "model": "gemini-pro-orchestrator-neon"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(rev_resp.status(), StatusCode::OK);
    let after_revise = store::get_task(&state.db, &task_a.id).unwrap().unwrap();
    assert_eq!(after_revise.model, "gemini-4-neon-high");

    // Approving a Plan WITHOUT opting in keeps the Stage-1 model by default
    let dec_default = store::create_decision(
        &state.db,
        store::CreateOrchDecisionParams {
            task_id: task_a.id.clone(),
            kind: Some("plan".into()),
            title: "Plan v2".into(),
            question: "Approve plan v2?".into(),
            summary: "Revised plan".into(),
            options: vec![],
            questions: vec![],
        },
    )
    .unwrap();
    let default_resp = client
        .post(format!(
            "{base}/api/orchestrator/decisions/{}/resolve",
            dec_default.id
        ))
        .json(&json!({
            "answer": "Approved.",
            "action": "approve",
            "resume": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(default_resp.status(), StatusCode::OK);
    let after_default_approve = store::get_task(&state.db, &task_a.id).unwrap().unwrap();
    assert_eq!(after_default_approve.model, "gemini-4-neon-high");

    // 2. Opting into Orchestrator (Neon) on Plan approval switches & persists across follow-up turns
    let task_b = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Stage-1 Plan Task B".into(),
            goal: "Implement feature".into(),
            project_id: None,
            branch: Some("main".into()),
            base_branch: Some("main".into()),
            worktree_path: None,
            agent_id: "claude".into(),
            model: "claude-opus-5-5-high".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let dec_optin = store::create_decision(
        &state.db,
        store::CreateOrchDecisionParams {
            task_id: task_b.id.clone(),
            kind: Some("plan".into()),
            title: "Plan B".into(),
            question: "Approve Plan B?".into(),
            summary: "Ready for build".into(),
            options: vec![],
            questions: vec![],
        },
    )
    .unwrap();

    let mut bus_rx = state.orchestrator.subscribe();
    let optin_resp = client
        .post(format!(
            "{base}/api/orchestrator/decisions/{}/resolve",
            dec_optin.id
        ))
        .json(&json!({
            "answer": "Approved — use Orchestrator (Neon).",
            "action": "approve",
            "resume": false,
            "model": "gemini-pro-orchestrator-neon"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(optin_resp.status(), StatusCode::OK);

    let after_optin = store::get_task(&state.db, &task_b.id).unwrap().unwrap();
    assert_eq!(after_optin.model, "gemini-pro-orchestrator-neon");
    assert_eq!(after_optin.agent_id, "agy");

    // Confirm TaskUpdated event carried the switched model
    let mut saw_model_update = false;
    while let Ok(ev) = bus_rx.try_recv() {
        if let super::super::types::OrchEvent::TaskUpdated { task } = ev {
            if task.id == task_b.id && task.model == "gemini-pro-orchestrator-neon" {
                saw_model_update = true;
            }
        }
    }
    assert!(saw_model_update, "expected TaskUpdated with switched model");

    // Follow-up turn on the same thread keeps the persisted Orchestrator (Neon) model
    let send_resp = client
        .post(format!("{base}/api/orchestrator/tasks/{}/send", task_b.id))
        .json(&json!({ "content": "Also add edge-case handling." }))
        .send()
        .await
        .unwrap();
    assert_eq!(send_resp.status(), StatusCode::OK);
    let after_followup: OrchTask = send_resp.json().await.unwrap();
    assert_eq!(after_followup.model, "gemini-pro-orchestrator-neon");
    assert_eq!(after_followup.agent_id, "agy");

    state.orchestrator.stop_active_task(&task_b.id).await;
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn smart_followup_routing_uses_sub_model_for_research_and_main_model_for_plan() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    state
        .db
        .patch_settings(crate::models::PatchSettingsReq {
            orchestration_main_agent: Some("agy".into()),
            orchestration_main_model: Some("gemini-4-neon-high".into()),
            orchestration_sub_agent: Some("agy".into()),
            orchestration_sub_model: Some("gemini-4-helium-xhigh".into()),
            ..Default::default()
        })
        .unwrap();

    // Source audit thread ran on the Sub-agent model (Helium XHigh)
    let audit_task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Audit: Routing Gap".into(),
            goal: "Inspect routing".into(),
            project_id: None,
            branch: Some("main".into()),
            base_branch: Some("main".into()),
            worktree_path: None,
            agent_id: "agy".into(),
            model: "gemini-4-helium-xhigh".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &audit_task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            suggested_actions: Some(vec![
                super::super::types::OrchSuggestedAction {
                    id: "act_plan".into(),
                    label: "Plan routing implementation".into(),
                    description: None,
                    prompt: "Design and implement routing.".into(),
                    kind: "plan".into(),
                    work_key: None,
                    project_id: None,
                },
                super::super::types::OrchSuggestedAction {
                    id: "act_research".into(),
                    label: "Scout remaining call sites".into(),
                    description: None,
                    prompt: "Audit remaining callers.".into(),
                    kind: "research".into(),
                    work_key: None,
                    project_id: None,
                },
            ]),
            ..Default::default()
        },
    )
    .unwrap();

    // 1. "plan" follow-up upgrades from sub-agent audit back to Main model (Neon High)
    let plan_resp = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/spawn-followup",
            audit_task.id
        ))
        .json(&json!({ "action_id": "act_plan" }))
        .send()
        .await
        .unwrap();
    assert_eq!(plan_resp.status(), StatusCode::OK);
    let plan_task: OrchTask = plan_resp.json().await.unwrap();
    assert_eq!(plan_task.model, "gemini-4-neon-high");
    assert_eq!(plan_task.agent_id, "agy");
    state.orchestrator.stop_active_task(&plan_task.id).await;

    // 2. "research" follow-up routes to Sub-agent model (Helium XHigh)
    let research_resp = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/spawn-followup",
            audit_task.id
        ))
        .json(&json!({ "action_id": "act_research" }))
        .send()
        .await
        .unwrap();
    assert_eq!(research_resp.status(), StatusCode::OK);
    let research_task: OrchTask = research_resp.json().await.unwrap();
    assert_eq!(research_task.model, "gemini-4-helium-xhigh");
    assert_eq!(research_task.agent_id, "agy");
    state.orchestrator.stop_active_task(&research_task.id).await;

    // 3. Explicit model_tier override works & invalid model_tier returns 400
    let tier_resp = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/spawn-followup",
            audit_task.id
        ))
        .json(&json!({
            "prompt": "Direct build",
            "model_tier": "orchestrator_neon"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(tier_resp.status(), StatusCode::OK);
    let tier_task: OrchTask = tier_resp.json().await.unwrap();
    assert_eq!(tier_task.agent_id, "claude");
    assert_eq!(tier_task.model, "sonnet-high");
    state.orchestrator.stop_active_task(&tier_task.id).await;

    let bad_tier = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/spawn-followup",
            audit_task.id
        ))
        .json(&json!({
            "prompt": "Bad tier",
            "model_tier": "bogus"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_tier.status(), StatusCode::BAD_REQUEST);

    // 4. Context block surfaces configured model tiers, dispatcher model, and live task models
    let ctx = super::super::bus::build_orchestrator_context_block(&state).await;
    assert!(ctx.contains("task_class"));
    assert!(ctx.contains("model_tier"));
    assert!(ctx.contains("sonnet-low"));
    assert!(ctx.contains("gemini-4-neon-high"));
    assert!(ctx.contains("gemini-4-helium-xhigh"));
    assert!(ctx.contains("sonnet-high"));
    assert!(ctx.contains("model: `gemini-4-helium-xhigh`"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn dispatcher_model_defaults_to_sonnet_low_and_syncs_live_on_settings_patch() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    // Default settings use Claude 5.6 across dispatcher, main, build, and sub
    let s0 = state.db.get_settings().unwrap();
    assert_eq!(s0.orchestration_dispatcher_agent, "claude");
    assert_eq!(s0.orchestration_dispatcher_model, "sonnet-low");
    assert_eq!(s0.orchestration_sub_agent, "claude");
    assert_eq!(s0.orchestration_sub_model, "sonnet-medium");
    assert_eq!(s0.orchestration_build_agent, "claude");
    assert_eq!(s0.orchestration_build_model, "opus-orchestrator-high");
    // Direct builds skip the Opus lead; planned builds keep the Build tier when recognised later.
    assert_eq!(
        super::super::bus::resolve_model_for_tier(&state.db, Some("build")).unwrap(),
        ("claude".to_string(), "sonnet-high".to_string())
    );
    assert_eq!(
        super::super::bus::infer_model_tier_for_task(&state.db, "opus-orchestrator-high", None),
        Some("orchestrator_neon".to_string())
    );
    assert_eq!(
        super::super::bus::resolve_agent_for_model_switch("agy", None, "opus-orchestrator-high"),
        "claude"
    );
    assert_eq!(s0.orchestration_main_agent, "claude");
    assert_eq!(s0.orchestration_main_model, "opus-high");

    // Cross-provider switching resolves the matching agent explicitly
    assert_eq!(
        super::super::bus::resolve_agent_for_model_switch("claude", None, "gemini-pro-orchestrator-neon"),
        "agy"
    );
    assert_eq!(
        super::super::bus::resolve_agent_for_model_switch("claude", None, "gemini-4-neon-high"),
        "agy"
    );
    assert_eq!(
        super::super::bus::resolve_agent_for_model_switch("agy", None, "opus-medium"),
        "claude"
    );
    assert_eq!(
        super::super::bus::resolve_agent_for_model_switch("agy", None, "sonnet-high"),
        "claude"
    );
    assert_eq!(
        super::super::bus::resolve_agent_for_model_switch("agy", None, "claude-sonnet-5-6-high"),
        "claude"
    );

    // Initial orchestrator chat picks up the fast dispatcher model, not Opus High
    let r1: Value = client
        .get(format!("{base}/api/orchestrator"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let orch_id = r1["chat"]["id"].as_str().unwrap().to_string();
    assert_eq!(r1["chat"]["agent_id"], "claude");
    assert_eq!(r1["chat"]["model"], "sonnet-low");

    // Patching dispatcher settings via HTTP immediately updates the live orchestrator chat
    let patched: Value = client
        .patch(format!("{base}/api/settings"))
        .json(&json!({
            "orchestration_dispatcher_agent": "agy",
            "orchestration_dispatcher_model": "gemini-4-helium-low"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(patched["orchestration_dispatcher_model"], "gemini-4-helium-low");

    let synced = state.db.get_chat(&orch_id).unwrap().unwrap();
    assert_eq!(synced.model, "gemini-4-helium-low");

    // Resetting the orchestrator chat also uses the configured dispatcher model
    let reset: Value = client
        .post(format!("{base}/api/orchestrator/reset"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reset["chat"]["model"], "gemini-4-helium-low");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn routing_feedback_crud_dispatcher_injection_and_active_switch() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    state
        .db
        .patch_settings(PatchSettingsReq {
            orchestration_main_agent: Some("agy".to_string()),
            orchestration_main_model: Some("gemini-4-neon-high".to_string()),
            orchestration_sub_agent: Some("agy".to_string()),
            orchestration_sub_model: Some("gemini-4-helium-xhigh".to_string()),
            ..Default::default()
        })
        .unwrap();

    let proj = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "roger".into(),
            description: String::new(),
            path: Some(tmp.to_string_lossy().to_string()),
            color: String::new(),
            default_use_worktree: None,
                        auto_push_on_merge: None,
                        linear_team_keys: None,
                        linear_project_ids: None,
                        ticket_prefix: None,
                        run_commands: None,
                        default_node_id: None,
        })
        .unwrap();

    let t_paused = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Pull next Linear issue".into(),
            goal: "Pull the next highest-priority Linear issue in roger".into(),
            project_id: Some(proj.id.clone()),
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            task_class: Some("spec".into()),
            model_tier: Some("main".into()),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &t_paused.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::NeedsDecision),
            ..Default::default()
        },
    )
    .unwrap();

    // Validation: missing target & invalid tier rejected with 400
    let bad_empty = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            t_paused.id
        ))
        .json(&json!({ "reason": "wrong" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_empty.status(), StatusCode::BAD_REQUEST);

    let bad_tier = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            t_paused.id
        ))
        .json(&json!({ "expected_tier": "ultra_mega" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_tier.status(), StatusCode::BAD_REQUEST);

    // 1. Flag with expected_tier = "sub" without switching
    let res1: Value = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            t_paused.id
        ))
        .json(&json!({
            "expected_tier": "sub",
            "reason": "Simple Linear lookup — should use fast sub tier",
            "switch_active_thread": false
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(res1["switched"], false);
    assert_eq!(res1["feedback"]["actual_tier"], "main");
    assert_eq!(res1["feedback"]["actual_task_class"], "spec");
    assert_eq!(res1["feedback"]["expected_tier"], "sub");
    assert_eq!(res1["feedback"]["expected_model"], "gemini-4-helium-xhigh");
    assert_eq!(res1["feedback"]["project_name"], "roger");
    let fb1_id = res1["feedback"]["id"].as_str().unwrap().to_string();
    assert!(fb1_id.starts_with("rfb_"));

    // Dispatcher context block immediately includes the correction
    let ctx_block = build_orchestrator_context_block(&state).await;
    assert!(ctx_block.contains("### User Model Routing Corrections (Prioritize These)"));
    assert!(ctx_block.contains("[project: `roger`]"));
    assert!(ctx_block.contains("Pull the next highest-priority Linear issue in roger"));
    assert!(ctx_block.contains("`model_tier: \"sub\"` (`gemini-4-helium-xhigh`)"));
    assert!(ctx_block.contains("`model_tier: \"chat\"` (`gemini-4-helium-high`)"));
    assert!(ctx_block.contains("Simple Linear lookup — should use fast sub tier"));

    // 2. Flag paused thread with explicit specific model override + switch_active_thread = true
    let res2: Value = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            t_paused.id
        ))
        .json(&json!({
            "expected_model": "gemini-4-carbon-high",
            "reason": "Needs deepest debugging model",
            "switch_active_thread": true
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(res2["switched"], true);
    assert_eq!(res2["task"]["model"], "gemini-4-carbon-high");
    assert_eq!(res2["task"]["agent_id"], "agy");
    let refreshed_paused = store::get_task(&state.db, &t_paused.id).unwrap().unwrap();
    assert_eq!(refreshed_paused.model, "gemini-4-carbon-high");

    // 3. Flag a completed thread with switch_active_thread = true -> feedback saved, thread untouched
    let t_done = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Completed check".into(),
            goal: "Check CI status".into(),
            project_id: Some(proj.id.clone()),
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &t_done.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            ..Default::default()
        },
    )
    .unwrap();
    let res3: Value = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            t_done.id
        ))
        .json(&json!({
            "expected_tier": "sub",
            "reason": "CI check is fast query",
            "switch_active_thread": true
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(res3["switched"], false);
    assert_eq!(res3["feedback"]["actual_tier"], "main");
    assert_eq!(
        store::get_task(&state.db, &t_done.id)
            .unwrap()
            .unwrap()
            .model,
        "gemini-4-neon-high"
    );

    // 4. Deleting the thread preserves its routing feedback
    let del_task = client
        .delete(format!("{base}/api/orchestrator/tasks/{}", t_paused.id))
        .send()
        .await
        .unwrap();
    assert_eq!(del_task.status(), StatusCode::OK);
    let listed: Value = client
        .get(format!("{base}/api/orchestrator/routing-feedback"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["items"].as_array().unwrap().len(), 3);

    // 5. Delete a single entry
    let del_one = client
        .delete(format!("{base}/api/orchestrator/routing-feedback/{fb1_id}"))
        .send()
        .await
        .unwrap();
    assert_eq!(del_one.status(), StatusCode::OK);
    let listed_after_one: Value = client
        .get(format!("{base}/api/orchestrator/routing-feedback"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed_after_one["items"].as_array().unwrap().len(), 2);

    // 6. Clear all entries removes section from dispatcher context
    let cleared: Value = client
        .delete(format!("{base}/api/orchestrator/routing-feedback"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cleared["cleared"], true);
    assert_eq!(cleared["deleted"], 2);

    let ctx_after_clear = build_orchestrator_context_block(&state).await;
    assert!(!ctx_after_clear.contains("### User Model Routing Corrections"));

    // 7. Dispatcher context caps injected entries at 15 most recent
    for i in 0..20 {
        store::create_routing_feedback(
            &state.db,
            store::CreateOrchRoutingFeedbackParams {
                task_id: None,
                task_title: format!("Sample {i}"),
                prompt_snippet: format!("Prompt example #{i:02}"),
                project_id: None,
                project_name: None,
                actual_agent_id: "agy".into(),
                actual_model: "gemini-4-neon-high".into(),
                actual_tier: Some("main".into()),
                actual_task_class: None,
                expected_agent_id: Some("agy".into()),
                expected_model: Some("gemini-4-helium-xhigh".into()),
                expected_tier: Some("sub".into()),
                reason: String::new(),
            },
        )
        .unwrap();
    }
    let ctx_capped = build_orchestrator_context_block(&state).await;
    assert!(ctx_capped.contains("Prompt example #19"));
    assert!(ctx_capped.contains("Prompt example #05"));
    assert!(!ctx_capped.contains("Prompt example #00"));

    let _ = std::fs::remove_dir_all(&tmp);
}

