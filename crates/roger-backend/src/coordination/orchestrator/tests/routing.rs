use super::fixtures::spawn_test_server;
use super::super::*;
use super::super::store::{self, CreateOrchTaskParams};
use super::super::types::*;
use crate::models::PatchSettingsReq;
use axum::http::StatusCode;
use roger_protocol::{builtin_work_types, lookup_work_type, WorkTypeIndexOverrides};
use serde_json::{json, Value};

#[tokio::test]
async fn per_stage_model_routing_plan_approval_switches_and_persists_while_revise_keeps_stage1()
{
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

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

    let mut saw_model_update = false;
    while let Ok(ev) = bus_rx.try_recv() {
        if let super::super::types::OrchEvent::TaskUpdated { task } = ev {
            if task.id == task_b.id && task.model == "gemini-pro-orchestrator-neon" {
                saw_model_update = true;
            }
        }
    }
    assert!(saw_model_update, "expected TaskUpdated with switched model");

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
async fn smart_followup_routing_uses_work_type_slots_and_validates_overrides() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    state
        .db
        .patch_settings(PatchSettingsReq {
            orchestration_easy_agent: Some("agy".into()),
            orchestration_easy_model: Some("gemini-helium-medium".into()),
            orchestration_medium_agent: Some("agy".into()),
            orchestration_medium_model: Some("gemini-4-neon-medium".into()),
            orchestration_hard_agent: Some("agy".into()),
            orchestration_hard_model: Some("gemini-4-neon-high".into()),
            orchestration_hardest_agent: Some("claude".into()),
            orchestration_hardest_model: Some("opus-high".into()),
            ..Default::default()
        })
        .unwrap();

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
            model: "gemini-4-neon-medium".into(),
            work_type: Some("codebase_research".into()),
            routing_slot: Some(RoutingSlot::Medium),
            base_routing_slot: Some(RoutingSlot::Medium),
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
    assert_eq!(plan_task.work_type.as_deref(), Some("feature_spec"));
    assert_eq!(plan_task.routing_slot, Some(RoutingSlot::Hard));
    assert_eq!(plan_task.model, "gemini-4-neon-high");
    assert_eq!(plan_task.agent_id, "agy");
    state.orchestrator.stop_active_task(&plan_task.id).await;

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
    assert_eq!(research_task.work_type.as_deref(), Some("codebase_research"));
    assert_eq!(research_task.routing_slot, Some(RoutingSlot::Medium));
    assert_eq!(research_task.model, "gemini-4-neon-medium");
    assert_eq!(research_task.agent_id, "agy");
    state.orchestrator.stop_active_task(&research_task.id).await;

    let slot_resp = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/spawn-followup",
            audit_task.id
        ))
        .json(&json!({
            "prompt": "Deep root cause",
            "routing_slot": "hardest"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(slot_resp.status(), StatusCode::OK);
    let slot_task: OrchTask = slot_resp.json().await.unwrap();
    assert_eq!(slot_task.agent_id, "claude");
    assert_eq!(slot_task.model, "opus-high");
    assert_eq!(slot_task.routing_slot, Some(RoutingSlot::Hardest));
    state.orchestrator.stop_active_task(&slot_task.id).await;

    let bad_slot = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/spawn-followup",
            audit_task.id
        ))
        .json(&json!({
            "prompt": "Bad slot",
            "routing_slot": "bogus"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_slot.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let bad_wt = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/spawn-followup",
            audit_task.id
        ))
        .json(&json!({
            "prompt": "Bad work type",
            "work_type": "no_such_slug"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_wt.status(), StatusCode::BAD_REQUEST);

    let ctx = super::super::bus::build_orchestrator_context_block(&state).await;
    assert!(ctx.contains("work_type"));
    assert!(ctx.contains("one_way_door"));
    assert!(ctx.contains("Active Model Routing Slots"));
    assert!(ctx.contains("haiku"));
    assert!(ctx.contains("gemini-helium-medium"));
    assert!(ctx.contains("gemini-4-neon-medium"));
    assert!(ctx.contains("gemini-4-neon-high"));
    assert!(ctx.contains("opus-high"));
    assert!(ctx.contains("slot: `medium`"));
    assert!(ctx.contains("work_type: `codebase_research`"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn dispatcher_model_defaults_to_seven_slot_claude_and_syncs_live_on_settings_patch() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let s0 = state.db.get_settings().unwrap();
    assert_eq!(s0.orchestration_dispatch_agent, "claude");
    assert_eq!(s0.orchestration_dispatch_model, "haiku");
    assert_eq!(s0.orchestration_easy_agent, "claude");
    assert_eq!(s0.orchestration_easy_model, "sonnet-low");
    assert_eq!(s0.orchestration_medium_agent, "claude");
    assert_eq!(s0.orchestration_medium_model, "sonnet-medium");
    assert_eq!(s0.orchestration_hard_agent, "claude");
    assert_eq!(s0.orchestration_hard_model, "opus-medium");
    assert_eq!(s0.orchestration_hardest_agent, "claude");
    assert_eq!(s0.orchestration_hardest_model, "opus-high");
    assert_eq!(s0.orchestration_3d_build_agent, "claude");
    assert_eq!(s0.orchestration_3d_build_model, "opus-medium");
    assert_eq!(s0.orchestration_3d_design_agent, "claude");
    assert_eq!(s0.orchestration_3d_design_model, "opus-high");

    assert_eq!(
        super::super::bus::resolve_model_for_slot(&state.db, RoutingSlot::Medium),
        ("claude".to_string(), "sonnet-medium".to_string())
    );
    assert_eq!(
        super::super::bus::infer_slot_for_task(&state.db, "opus-high", None),
        Some(RoutingSlot::Hardest)
    );
    assert_eq!(
        super::super::bus::resolve_agent_for_model_switch("agy", None, "opus-orchestrator-high"),
        "claude"
    );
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
    assert_eq!(r1["chat"]["model"], "haiku");

    let patched: Value = client
        .patch(format!("{base}/api/settings"))
        .json(&json!({
            "orchestration_dispatch_agent": "agy",
            "orchestration_dispatch_model": "gemini-helium-low"
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(patched["orchestration_dispatch_model"], "gemini-helium-low");

    let synced = state.db.get_chat(&orch_id).unwrap().unwrap();
    assert_eq!(synced.model, "gemini-helium-low");

    let reset: Value = client
        .post(format!("{base}/api/orchestrator/reset"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reset["chat"]["model"], "gemini-helium-low");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn routing_feedback_crud_dispatcher_injection_and_active_switch() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    state
        .db
        .patch_settings(PatchSettingsReq {
            orchestration_easy_agent: Some("agy".to_string()),
            orchestration_easy_model: Some("gemini-helium-medium".to_string()),
            orchestration_hard_agent: Some("agy".to_string()),
            orchestration_hard_model: Some("gemini-4-neon-high".to_string()),
            ..Default::default()
        })
        .unwrap();

    let proj = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "roger".into(),
            description: String::new(),
            path: Some(tmp.to_string_lossy().to_string()),
            github: None,
            color: String::new(),
            default_use_worktree: None,
            auto_push_on_merge: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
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
            work_type: Some("feature_spec".into()),
            routing_slot: Some(RoutingSlot::Hard),
            base_routing_slot: Some(RoutingSlot::Hard),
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

    let bad_slot = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            t_paused.id
        ))
        .json(&json!({ "expected_slot": "ultra_mega" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_slot.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let res1: Value = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            t_paused.id
        ))
        .json(&json!({
            "expected_slot": "easy",
            "expected_work_type": "lookup",
            "reason": "Simple Linear lookup — should use easy slot",
            "switch_active_thread": false
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(res1["switched"], false);
    assert_eq!(res1["feedback"]["actual_slot"], "hard");
    assert_eq!(res1["feedback"]["actual_work_type"], "feature_spec");
    assert_eq!(res1["feedback"]["expected_slot"], "easy");
    assert_eq!(res1["feedback"]["expected_work_type"], "lookup");
    assert_eq!(res1["feedback"]["expected_model"], "gemini-helium-medium");
    assert_eq!(res1["feedback"]["project_name"], "roger");
    let fb1_id = res1["feedback"]["id"].as_str().unwrap().to_string();
    assert!(fb1_id.starts_with("rfb_"));

    let ctx_block = build_orchestrator_context_block(&state).await;
    assert!(ctx_block.contains("### User Model Routing Corrections (Prioritize These)"));
    assert!(ctx_block.contains("[project: `roger`]"));
    assert!(ctx_block.contains("Pull the next highest-priority Linear issue in roger"));
    assert!(ctx_block.contains("prefer work_type: \"lookup\", routing_slot: \"easy\" (`gemini-helium-medium`)"));
    assert!(ctx_block.contains("Simple Linear lookup — should use easy slot"));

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
            "expected_slot": "easy",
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
    assert_eq!(res3["feedback"]["actual_slot"], "hard");
    assert_eq!(
        store::get_task(&state.db, &t_done.id)
            .unwrap()
            .unwrap()
            .model,
        "gemini-4-neon-high"
    );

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
                actual_slot: Some(RoutingSlot::Hard),
                actual_base_slot: Some(RoutingSlot::Hard),
                actual_work_type: None,
                expected_agent_id: Some("agy".into()),
                expected_model: Some("gemini-helium-medium".into()),
                expected_slot: Some(RoutingSlot::Easy),
                expected_work_type: Some("lookup".into()),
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

#[test]
fn all_43_builtin_work_types_match_exact_spec_table() {
    let expected: Vec<(&str, RoutingSlot)> = vec![
        ("lookup", RoutingSlot::Easy),
        ("ops_status", RoutingSlot::Easy),
        ("mechanical_edit", RoutingSlot::Easy),
        ("small_fix", RoutingSlot::Easy),
        ("arch_visual", RoutingSlot::Easy),
        ("git_ship", RoutingSlot::Easy),
        ("ticket_admin", RoutingSlot::Easy),
        ("doc_update", RoutingSlot::Easy),
        ("log_triage", RoutingSlot::Easy),
        ("bounded_feature", RoutingSlot::Medium),
        ("contained_bug", RoutingSlot::Medium),
        ("tests_and_qa", RoutingSlot::Medium),
        ("local_refactor", RoutingSlot::Medium),
        ("build_lint_chore", RoutingSlot::Medium),
        ("ui_tweak", RoutingSlot::Medium),
        ("standard_review", RoutingSlot::Medium),
        ("codebase_research", RoutingSlot::Medium),
        ("api_or_tool_wiring", RoutingSlot::Medium),
        ("browser_e2e_verify", RoutingSlot::Medium),
        ("script_or_fixture", RoutingSlot::Medium),
        ("skill_or_prompt_edit", RoutingSlot::Medium),
        ("human_comms", RoutingSlot::Hard),
        ("feature_spec", RoutingSlot::Hard),
        ("stateful_bug", RoutingSlot::Hard),
        ("module_refactor", RoutingSlot::Hard),
        ("high_risk_review", RoutingSlot::Hard),
        ("swarm_plan", RoutingSlot::Hard),
        ("ui_ux_design", RoutingSlot::Hard),
        ("perf_optimization", RoutingSlot::Hard),
        ("shader_or_graphics", RoutingSlot::Hard),
        ("domain_modeling", RoutingSlot::Hard),
        ("security_or_auth", RoutingSlot::Hard),
        ("plan_redteam", RoutingSlot::Hard),
        ("repo_rearchitecture", RoutingSlot::Hardest),
        ("core_engine_design", RoutingSlot::Hardest),
        ("schema_or_contract_overhaul", RoutingSlot::Hardest),
        ("cross_repo_migration", RoutingSlot::Hardest),
        ("deep_root_cause", RoutingSlot::Hardest),
        ("greenfield_system", RoutingSlot::Hardest),
        ("coordination_protocol", RoutingSlot::Hardest),
        ("breaking_data_migration", RoutingSlot::Hardest),
        ("3d_build", RoutingSlot::Build3d),
        ("3d_design", RoutingSlot::Design3d),
    ];

    assert_eq!(expected.len(), 43);
    let actual = builtin_work_types();
    assert_eq!(actual.len(), 43);

    for (slug, slot) in expected {
        let entry = lookup_work_type(slug, &WorkTypeIndexOverrides::default())
            .unwrap_or_else(|| panic!("missing builtin work_type {slug}"));
        assert_eq!(entry.default_slot, slot, "wrong slot for {slug}");
        assert!(entry.builtin, "{slug} must be marked builtin");
    }
}

#[test]
fn all_three_builtin_presets_bind_all_seven_slots_exactly() {
    let presets = super::super::presets::builtin_presets(&[]);
    let by_id = |id: &str| presets.iter().find(|p| p.id == id).unwrap().choices.clone();

    let gemini = by_id("builtin:gemini");
    assert_eq!((gemini.dispatch.agent.as_str(), gemini.dispatch.model.as_str()), ("agy", "gemini-helium-low"));
    assert_eq!((gemini.easy.agent.as_str(), gemini.easy.model.as_str()), ("agy", "gemini-helium-medium"));
    assert_eq!((gemini.medium.agent.as_str(), gemini.medium.model.as_str()), ("agy", "gemini-4-neon-medium"));
    assert_eq!((gemini.hard.agent.as_str(), gemini.hard.model.as_str()), ("agy", "gemini-4-neon-high"));
    assert_eq!((gemini.hardest.agent.as_str(), gemini.hardest.model.as_str()), ("agy", "gemini-4-neon-xhigh"));
    assert_eq!((gemini.build_3d.agent.as_str(), gemini.build_3d.model.as_str()), ("agy", "gemini-4-neon-medium"));
    assert_eq!((gemini.design_3d.agent.as_str(), gemini.design_3d.model.as_str()), ("agy", "gemini-4-neon-high"));
    assert_eq!((gemini.define.agent.as_str(), gemini.define.model.as_str()), ("agy", "gemini-helium-high"));

    let claude = by_id("builtin:claude");
    assert_eq!((claude.dispatch.agent.as_str(), claude.dispatch.model.as_str()), ("claude", "haiku"));
    assert_eq!((claude.easy.agent.as_str(), claude.easy.model.as_str()), ("claude", "sonnet-low"));
    assert_eq!((claude.medium.agent.as_str(), claude.medium.model.as_str()), ("claude", "sonnet-medium"));
    assert_eq!((claude.hard.agent.as_str(), claude.hard.model.as_str()), ("claude", "opus-medium"));
    assert_eq!((claude.hardest.agent.as_str(), claude.hardest.model.as_str()), ("claude", "opus-high"));
    assert_eq!((claude.build_3d.agent.as_str(), claude.build_3d.model.as_str()), ("claude", "opus-medium"));
    assert_eq!((claude.design_3d.agent.as_str(), claude.design_3d.model.as_str()), ("claude", "opus-high"));
    assert_eq!((claude.define.agent.as_str(), claude.define.model.as_str()), ("claude", "sonnet-medium"));

    let hybrid = by_id("builtin:hybrid");
    assert_eq!((hybrid.dispatch.agent.as_str(), hybrid.dispatch.model.as_str()), ("agy", "gemini-helium-low"));
    assert_eq!((hybrid.easy.agent.as_str(), hybrid.easy.model.as_str()), ("agy", "gemini-helium-medium"));
    assert_eq!((hybrid.medium.agent.as_str(), hybrid.medium.model.as_str()), ("agy", "gemini-4-neon-medium"));
    assert_eq!((hybrid.hard.agent.as_str(), hybrid.hard.model.as_str()), ("agy", "gemini-4-neon-high"));
    assert_eq!((hybrid.hardest.agent.as_str(), hybrid.hardest.model.as_str()), ("claude", "opus-high"));
    assert_eq!((hybrid.build_3d.agent.as_str(), hybrid.build_3d.model.as_str()), ("claude", "opus-medium"));
    assert_eq!((hybrid.design_3d.agent.as_str(), hybrid.design_3d.model.as_str()), ("claude", "opus-high"));
    assert_eq!((hybrid.define.agent.as_str(), hybrid.define.model.as_str()), ("agy", "gemini-helium-high"));
}

#[tokio::test]
async fn one_way_door_bumps_slot_by_one_and_caps_at_top() {
    let (_base, state, tmp) = spawn_test_server().await;

    let cases = [
        ("lookup", RoutingSlot::Easy, RoutingSlot::Medium, Some("one_way_door")),
        ("bounded_feature", RoutingSlot::Medium, RoutingSlot::Hard, Some("one_way_door")),
        ("stateful_bug", RoutingSlot::Hard, RoutingSlot::Hardest, Some("one_way_door")),
        ("repo_rearchitecture", RoutingSlot::Hardest, RoutingSlot::Hardest, None),
        ("3d_build", RoutingSlot::Build3d, RoutingSlot::Design3d, Some("one_way_door")),
        ("3d_design", RoutingSlot::Design3d, RoutingSlot::Design3d, None),
    ];

    for (wt, expected_base, expected_slot, expected_reason) in cases {
        let plain = super::super::work_types::resolve_work_type_routing(
            &state.db,
            Some(wt),
            false,
            None,
            None,
            None,
            None,
            "bounded_feature",
        )
        .unwrap();
        assert_eq!(plain.base_slot, expected_base, "{wt}");
        assert_eq!(plain.slot, expected_base, "{wt}");
        assert_eq!(plain.escalation_reason, None, "{wt}");

        let bumped = super::super::work_types::resolve_work_type_routing(
            &state.db,
            Some(wt),
            true,
            None,
            None,
            None,
            None,
            "bounded_feature",
        )
        .unwrap();
        assert_eq!(bumped.base_slot, expected_base, "{wt}");
        assert_eq!(bumped.slot, expected_slot, "{wt}");
        assert_eq!(bumped.escalation_reason.as_deref(), expected_reason, "{wt}");
    }

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn two_verification_failures_auto_escalate_slot_and_reset_clears_counter() {
    let (_base, state, tmp) = spawn_test_server().await;

    state
        .db
        .patch_settings(PatchSettingsReq {
            orchestration_medium_agent: Some("agy".into()),
            orchestration_medium_model: Some("gemini-4-neon-medium".into()),
            orchestration_hard_agent: Some("claude".into()),
            orchestration_hard_model: Some("opus-medium".into()),
            orchestration_hardest_agent: Some("claude".into()),
            orchestration_hardest_model: Some("opus-high".into()),
            ..Default::default()
        })
        .unwrap();

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Retry escalation".into(),
            goal: "Verify escalation".into(),
            agent_id: "agy".into(),
            model: "gemini-4-neon-medium".into(),
            work_type: Some("bounded_feature".into()),
            routing_slot: Some(RoutingSlot::Medium),
            base_routing_slot: Some(RoutingSlot::Medium),
            ..Default::default()
        },
    )
    .unwrap();

    let first = super::super::work_types::record_verification_failure_and_maybe_escalate(
        &state,
        &task.id,
    )
    .await
    .unwrap();
    assert!(first.is_none());
    assert_eq!(
        store::get_task(&state.db, &task.id)
            .unwrap()
            .unwrap()
            .verification_failures_on_slot,
        1
    );

    super::super::work_types::reset_verification_failures(&state.db, &task.id).unwrap();
    assert_eq!(
        store::get_task(&state.db, &task.id)
            .unwrap()
            .unwrap()
            .verification_failures_on_slot,
        0
    );

    assert!(
        super::super::work_types::record_verification_failure_and_maybe_escalate(&state, &task.id)
            .await
            .unwrap()
            .is_none()
    );
    let escalated =
        super::super::work_types::record_verification_failure_and_maybe_escalate(&state, &task.id)
            .await
            .unwrap()
            .expect("second consecutive failure must escalate");
    assert_eq!(
        escalated,
        (
            RoutingSlot::Medium,
            RoutingSlot::Hard,
            "claude".to_string(),
            "opus-medium".to_string()
        )
    );

    let after = store::get_task(&state.db, &task.id).unwrap().unwrap();
    assert_eq!(after.routing_slot, Some(RoutingSlot::Hard));
    assert_eq!(after.base_routing_slot, Some(RoutingSlot::Medium));
    assert_eq!(
        after.slot_escalation_reason.as_deref(),
        Some("verification_retries")
    );
    assert_eq!(after.verification_failures_on_slot, 0);
    assert_eq!(after.agent_id, "claude");
    assert_eq!(after.model, "opus-medium");

    assert!(
        super::super::work_types::record_verification_failure_and_maybe_escalate(&state, &task.id)
            .await
            .unwrap()
            .is_none()
    );
    let second_esc =
        super::super::work_types::record_verification_failure_and_maybe_escalate(&state, &task.id)
            .await
            .unwrap()
            .expect("second failure on hard escalates to hardest");
    assert_eq!(second_esc.0, RoutingSlot::Hard);
    assert_eq!(second_esc.1, RoutingSlot::Hardest);

    assert!(
        super::super::work_types::record_verification_failure_and_maybe_escalate(&state, &task.id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        super::super::work_types::record_verification_failure_and_maybe_escalate(&state, &task.id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        store::get_task(&state.db, &task.id)
            .unwrap()
            .unwrap()
            .routing_slot,
        Some(RoutingSlot::Hardest)
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn plan_high_parent_slices_default_to_medium_and_never_inherit_hard_or_hardest() {
    let (_base, state, tmp) = spawn_test_server().await;

    state
        .db
        .patch_settings(PatchSettingsReq {
            orchestration_easy_agent: Some("agy".into()),
            orchestration_easy_model: Some("gemini-helium-medium".into()),
            orchestration_medium_agent: Some("agy".into()),
            orchestration_medium_model: Some("gemini-4-neon-medium".into()),
            orchestration_hard_agent: Some("claude".into()),
            orchestration_hard_model: Some("opus-medium".into()),
            orchestration_hardest_agent: Some("claude".into()),
            orchestration_hardest_model: Some("opus-high".into()),
            ..Default::default()
        })
        .unwrap();

    for (wt, slot) in [
        ("swarm_plan", RoutingSlot::Hard),
        ("repo_rearchitecture", RoutingSlot::Hardest),
    ] {
        let parent = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: format!("Parent {wt}"),
                goal: "Coordinate slices".into(),
                agent_id: "claude".into(),
                model: "opus-high".into(),
                work_type: Some(wt.into()),
                routing_slot: Some(slot),
                base_routing_slot: Some(slot),
                ..Default::default()
            },
        )
        .unwrap();

        let guidance = super::super::build_teams::parallel_guidance(
            &parent.agent_id,
            &parent.model,
            parent.work_type.as_deref(),
            parent.routing_slot,
        );
        assert!(guidance.contains("Plan-High / Execute-Sliced"), "{wt}");

        let subs = super::super::build_teams::run_writers(
            &state,
            &parent.id,
            vec![
                super::super::build_teams::Slice {
                    title: "Default slice".into(),
                    prompt: "Implement slice A".into(),
                    work_type: None,
                    routing_slot: None,
                },
                super::super::build_teams::Slice {
                    title: "Easy slice".into(),
                    prompt: "Update docs".into(),
                    work_type: Some("doc_update".into()),
                    routing_slot: None,
                },
            ],
        )
        .await
        .unwrap();

        assert_eq!(subs.len(), 2);
        assert_eq!(subs[0].work_type.as_deref(), Some("bounded_feature"));
        assert_eq!(subs[0].routing_slot, Some(RoutingSlot::Medium));
        assert_eq!(subs[0].model, "gemini-4-neon-medium");
        assert!(subs[0].is_writer);

        assert_eq!(subs[1].work_type.as_deref(), Some("doc_update"));
        assert_eq!(subs[1].routing_slot, Some(RoutingSlot::Easy));
        assert_eq!(subs[1].model, "gemini-helium-medium");
        assert!(subs[1].is_writer);

        for sub in subs {
            state.orchestrator.stop_active_task(&sub.id).await;
        }
    }

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn unclassified_routing_and_evolution_decision_lifecycle() {
    let (_base, state, tmp) = spawn_test_server().await;

    let proposal_add = super::super::work_types::UnclassifiedProposal {
        fallback_slot: RoutingSlot::Hard,
        suggested_slug: "billing-audit".into(),
        reason: "Audit recurring billing invoices".into(),
    };
    let routed = super::super::work_types::resolve_work_type_routing(
        &state.db,
        Some("unclassified"),
        false,
        Some(&proposal_add),
        None,
        None,
        None,
        "bounded_feature",
    )
    .unwrap();
    assert_eq!(routed.work_type, "unclassified:billing_audit");
    assert_eq!(routed.slot, RoutingSlot::Hard);
    assert_eq!(routed.base_slot, RoutingSlot::Hard);

    let evo_task = super::super::work_types::maybe_spawn_evolution_thread(
        &state,
        &proposal_add,
        "Please audit recurring billing invoices across tiers",
    )
    .await
    .expect("first proposal spawns evolution thread");
    assert_eq!(evo_task.status, OrchTaskStatus::NeedsDecision);
    assert_eq!(
        evo_task.work_key.as_deref(),
        Some("work-type-evolve/billing_audit")
    );

    let duplicate = super::super::work_types::maybe_spawn_evolution_thread(
        &state,
        &proposal_add,
        "Duplicate audit request",
    )
    .await;
    assert!(duplicate.is_none());

    let evo_dec = store::list_decisions(&state.db, Some(&evo_task.id))
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    let handled = super::super::work_types::handle_evolution_decision_resolved(
        &state,
        &evo_task,
        &evo_dec,
        Some("add_work_type"),
        "Audit billing and invoice reconciliation.",
    )
    .unwrap();
    assert!(handled);

    let s_after_add = state.db.get_settings().unwrap();
    let added_entry = lookup_work_type("billing_audit", &s_after_add.work_type_index_overrides)
        .expect("billing_audit should now exist in overrides");
    assert_eq!(added_entry.default_slot, RoutingSlot::Hard);
    assert!(!added_entry.builtin);
    assert_eq!(
        added_entry.description,
        "Audit billing and invoice reconciliation."
    );

    let proposal_sharpen = super::super::work_types::UnclassifiedProposal {
        fallback_slot: RoutingSlot::Medium,
        suggested_slug: "webhook-glue".into(),
        reason: "Wire Stripe webhooks".into(),
    };
    let sharpen_task = super::super::work_types::maybe_spawn_evolution_thread(
        &state,
        &proposal_sharpen,
        "Wire Stripe webhooks into billing handler",
    )
    .await
    .unwrap();
    let sharpen_dec = store::list_decisions(&state.db, Some(&sharpen_task.id))
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    super::super::work_types::handle_evolution_decision_resolved(
        &state,
        &sharpen_task,
        &sharpen_dec,
        Some("sharpen:api_or_tool_wiring"),
        "Webhook endpoints and event handlers.",
    )
    .unwrap();
    let s_after_sharpen = state.db.get_settings().unwrap();
    let sharpened = lookup_work_type("api_or_tool_wiring", &s_after_sharpen.work_type_index_overrides)
        .unwrap();
    assert!(sharpened
        .description
        .contains("Includes: Webhook endpoints and event handlers."));

    let proposal_dismiss = super::super::work_types::UnclassifiedProposal {
        fallback_slot: RoutingSlot::Easy,
        suggested_slug: "one-off-thing".into(),
        reason: "Unusual one-time request".into(),
    };
    let dismiss_task = super::super::work_types::maybe_spawn_evolution_thread(
        &state,
        &proposal_dismiss,
        "Do a very unusual one-time thing",
    )
    .await
    .unwrap();
    let dismiss_dec = store::list_decisions(&state.db, Some(&dismiss_task.id))
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    super::super::work_types::handle_evolution_decision_resolved(
        &state,
        &dismiss_task,
        &dismiss_dec,
        Some("dismiss"),
        "dismiss",
    )
    .unwrap();

    let s_after_dismiss = state.db.get_settings().unwrap();
    assert!(s_after_dismiss
        .work_type_index_overrides
        .dismissed_slugs
        .contains_key("one_off_thing"));

    let suppressed = super::super::work_types::maybe_spawn_evolution_thread(
        &state,
        &proposal_dismiss,
        "Repeat within cooldown",
    )
    .await;
    assert!(suppressed.is_none());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn routing_correction_updates_classification_atomically_and_broadcasts_event() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    state
        .db
        .patch_settings(PatchSettingsReq {
            orchestration_easy_agent: Some("agy".into()),
            orchestration_easy_model: Some("gemini-helium-medium".into()),
            orchestration_hard_agent: Some("claude".into()),
            orchestration_hard_model: Some("opus-medium".into()),
            ..Default::default()
        })
        .unwrap();

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Atomic classification update".into(),
            goal: "Look up latest release tag".into(),
            agent_id: "claude".into(),
            model: "opus-medium".into(),
            work_type: Some("feature_spec".into()),
            routing_slot: Some(RoutingSlot::Hard),
            base_routing_slot: Some(RoutingSlot::Medium),
            slot_escalation_reason: Some("one_way_door".into()),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &task.id,
        store::UpdateOrchTaskParams {
            verification_failures_on_slot: Some(1),
            preferred_agent_id: Some(Some("claude".into())),
            preferred_model: Some(Some("opus-high".into())),
            ..Default::default()
        },
    )
    .unwrap();

    let mut bus_rx = state.orchestrator.subscribe();

    let resp = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            task.id
        ))
        .json(&json!({
            "expected_work_type": "lookup",
            "reason": "Simple tag lookup",
            "switch_active_thread": true
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["switched"], true);

    let after = store::get_task(&state.db, &task.id).unwrap().unwrap();
    assert_eq!(after.work_type.as_deref(), Some("lookup"));
    assert_eq!(after.routing_slot, Some(RoutingSlot::Easy));
    assert_eq!(after.base_routing_slot, Some(RoutingSlot::Easy));
    assert_eq!(after.slot_escalation_reason, None);
    assert_eq!(after.verification_failures_on_slot, 0);
    assert_eq!(after.preferred_agent_id, None);
    assert_eq!(after.preferred_model, None);
    assert_eq!(after.agent_id, "agy");
    assert_eq!(after.model, "gemini-helium-medium");

    let fb_id = body["feedback"]["id"].as_str().unwrap().to_string();
    let mut saw_corrected = false;
    while let Ok(ev) = bus_rx.try_recv() {
        if let OrchEvent::RoutingCorrected {
            feedback,
            task: ev_task,
            switched,
        } = ev
        {
            if feedback.id == fb_id && ev_task.id == task.id && switched {
                saw_corrected = true;
            }
        }
    }
    assert!(saw_corrected, "expected OrchEvent::RoutingCorrected");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn routing_feedback_rejects_unknown_work_type_even_when_expected_slot_is_sent() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Strict work_type validation".into(),
            goal: "Check validation".into(),
            agent_id: "claude".into(),
            model: "opus-medium".into(),
            work_type: Some("feature_spec".into()),
            routing_slot: Some(RoutingSlot::Hard),
            base_routing_slot: Some(RoutingSlot::Hard),
            ..Default::default()
        },
    )
    .unwrap();

    let resp = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            task.id
        ))
        .json(&json!({
            "expected_work_type": "totally_nonexistent_slug",
            "expected_slot": "easy",
            "reason": "Should fail strict validation"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn both_classifier_prompts_deduplicate_by_task_id_and_standalone_includes_descriptions() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Update release notes".into(),
            goal: "Update CHANGELOG.md for v1.2".into(),
            agent_id: "claude".into(),
            model: "opus-medium".into(),
            work_type: Some("feature_spec".into()),
            routing_slot: Some(RoutingSlot::Hard),
            base_routing_slot: Some(RoutingSlot::Hard),
            ..Default::default()
        },
    )
    .unwrap();

    let r1 = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            task.id
        ))
        .json(&json!({
            "expected_work_type": "lookup",
            "reason": "FIRST_CORRECTION_SHOULD_BE_DEDUPED",
            "switch_active_thread": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::OK);

    let r2 = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            task.id
        ))
        .json(&json!({
            "expected_work_type": "doc_update",
            "reason": "SECOND_CORRECTION_IS_LATEST",
            "switch_active_thread": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::OK);

    let bus_ctx = super::super::bus::build_orchestrator_context_block(&state).await;
    assert!(bus_ctx.contains("SECOND_CORRECTION_IS_LATEST"));
    assert!(!bus_ctx.contains("FIRST_CORRECTION_SHOULD_BE_DEDUPED"));

    let chat = store::create_standalone_chat(
        &state.db,
        store::CreateOrchStandaloneChatParams {
            project_id: None,
            title: "Classifier prompt test",
            model_override: None,
            context_items: &[],
        },
    )
    .unwrap();
    let standalone_ctx =
        super::super::standalone_chat::build_standalone_context_block(&state, &chat, &[]).await;
    assert!(standalone_ctx.contains("SECOND_CORRECTION_IS_LATEST"));
    assert!(!standalone_ctx.contains("FIRST_CORRECTION_SHOULD_BE_DEDUPED"));

    let lookup_entry = lookup_work_type("lookup", &WorkTypeIndexOverrides::default()).unwrap();
    assert!(standalone_ctx.contains(&lookup_entry.description));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn routing_feedback_index_proposal_lifecycle_apply_rewrite_dismiss_slot_and_model_only() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    state
        .db
        .patch_settings(PatchSettingsReq {
            orchestration_easy_agent: Some("agy".into()),
            orchestration_easy_model: Some("gemini-helium-medium".into()),
            orchestration_medium_agent: Some("agy".into()),
            orchestration_medium_model: Some("gemini-4-neon-medium".into()),
            orchestration_hard_agent: Some("claude".into()),
            orchestration_hard_model: Some("opus-medium".into()),
            ..Default::default()
        })
        .unwrap();

    let t1 = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Triage Linear inbox".into(),
            goal: "List top Linear issues".into(),
            agent_id: "claude".into(),
            model: "opus-medium".into(),
            work_type: Some("feature_spec".into()),
            routing_slot: Some(RoutingSlot::Hard),
            base_routing_slot: Some(RoutingSlot::Hard),
            ..Default::default()
        },
    )
    .unwrap();

    let res1: Value = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            t1.id
        ))
        .json(&json!({
            "expected_work_type": "lookup",
            "reason": "Triage Linear inbox",
            "switch_active_thread": false
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let fb1_id = res1["feedback"]["id"].as_str().unwrap().to_string();
    let dec1_id = res1["feedback"]["index_decision_id"]
        .as_str()
        .expect("work-type change must propose decision")
        .to_string();
    assert_eq!(res1["feedback"]["index_outcome"], "proposed");

    let dec1 = store::get_decision(&state.db, &dec1_id).unwrap().unwrap();
    assert!(dec1.summary.contains("Includes: Triage Linear inbox"));
    assert!(dec1.summary.contains("Not for: Triage Linear inbox"));
    assert!(dec1.options.iter().any(|o| o.id == "apply_index_change" && o.recommended));
    assert!(dec1.options.iter().any(|o| o.id == "edit_index_change"));
    assert!(dec1.options.iter().any(|o| o.id == "dismiss"));

    let apply1 = client
        .post(format!(
            "{base}/api/orchestrator/decisions/{dec1_id}/resolve"
        ))
        .json(&json!({
            "option_id": "apply_index_change",
            "answer": "",
            "resume": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(apply1.status(), StatusCode::OK);

    let s1 = state.db.get_settings().unwrap();
    let lookup1 = lookup_work_type("lookup", &s1.work_type_index_overrides).unwrap();
    let spec1 = lookup_work_type("feature_spec", &s1.work_type_index_overrides).unwrap();
    assert!(lookup1.description.contains("Includes: Triage Linear inbox"));
    assert!(spec1.description.contains("Not for: Triage Linear inbox"));
    let fb1_after = store::list_routing_feedback(&state.db, Some(20))
        .unwrap()
        .into_iter()
        .find(|f| f.id == fb1_id)
        .unwrap();
    assert_eq!(fb1_after.index_outcome.as_deref(), Some("applied"));

    let res2: Value = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            t1.id
        ))
        .json(&json!({
            "expected_work_type": "lookup",
            "reason": "Check Slack channel status",
            "switch_active_thread": false
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let dec2_id = res2["feedback"]["index_decision_id"]
        .as_str()
        .unwrap()
        .to_string();
    let apply2 = client
        .post(format!(
            "{base}/api/orchestrator/decisions/{dec2_id}/resolve"
        ))
        .json(&json!({
            "option_id": "apply_index_change",
            "answer": "",
            "resume": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(apply2.status(), StatusCode::OK);

    let s2 = state.db.get_settings().unwrap();
    let lookup2 = lookup_work_type("lookup", &s2.work_type_index_overrides).unwrap();
    let spec2 = lookup_work_type("feature_spec", &s2.work_type_index_overrides).unwrap();
    assert!(lookup2
        .description
        .contains("Includes: Check Slack channel status"));
    assert!(!lookup2.description.contains("Triage Linear inbox"));
    assert_eq!(lookup2.description.matches("Includes:").count(), 1);
    assert!(spec2
        .description
        .contains("Not for: Check Slack channel status"));
    assert!(!spec2.description.contains("Triage Linear inbox"));
    assert_eq!(spec2.description.matches("Not for:").count(), 1);

    let res3: Value = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            t1.id
        ))
        .json(&json!({
            "expected_work_type": "doc_update",
            "reason": "One-off docs note",
            "switch_active_thread": false
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let fb3_id = res3["feedback"]["id"].as_str().unwrap().to_string();
    let dec3_id = res3["feedback"]["index_decision_id"]
        .as_str()
        .unwrap()
        .to_string();
    let dismiss3 = client
        .post(format!(
            "{base}/api/orchestrator/decisions/{dec3_id}/resolve"
        ))
        .json(&json!({
            "option_id": "dismiss",
            "answer": "",
            "resume": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(dismiss3.status(), StatusCode::OK);
    let fb3_after = store::list_routing_feedback(&state.db, Some(20))
        .unwrap()
        .into_iter()
        .find(|f| f.id == fb3_id)
        .unwrap();
    assert_eq!(fb3_after.index_outcome.as_deref(), Some("dismissed"));
    let s3 = state.db.get_settings().unwrap();
    assert!(!s3
        .work_type_index_overrides
        .description_overrides
        .contains_key("doc_update"));

    for idx in 1..=2 {
        let t_slot = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: format!("Small fix needs medium #{idx}"),
                goal: "Fix small edge case".into(),
                agent_id: "agy".into(),
                model: "gemini-helium-medium".into(),
                work_type: Some("small_fix".into()),
                routing_slot: Some(RoutingSlot::Easy),
                base_routing_slot: Some(RoutingSlot::Easy),
                ..Default::default()
            },
        )
        .unwrap();
        let res_early: Value = client
            .post(format!(
                "{base}/api/orchestrator/tasks/{}/routing-feedback",
                t_slot.id
            ))
            .json(&json!({
                "expected_slot": "medium",
                "reason": "small_fix usually needs medium",
                "switch_active_thread": false
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(res_early["feedback"]["index_decision_id"].is_null());
    }

    let t_slot = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Small fix needs medium #3".into(),
            goal: "Fix small edge case".into(),
            agent_id: "agy".into(),
            model: "gemini-helium-medium".into(),
            work_type: Some("small_fix".into()),
            routing_slot: Some(RoutingSlot::Easy),
            base_routing_slot: Some(RoutingSlot::Easy),
            ..Default::default()
        },
    )
    .unwrap();
    let res_slot: Value = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            t_slot.id
        ))
        .json(&json!({
            "expected_slot": "medium",
            "reason": "small_fix usually needs medium",
            "switch_active_thread": false
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let dec_slot_id = res_slot["feedback"]["index_decision_id"]
        .as_str()
        .expect("3rd unbumped in-range slot correction must propose default change decision")
        .to_string();
    let apply_slot = client
        .post(format!(
            "{base}/api/orchestrator/decisions/{dec_slot_id}/resolve"
        ))
        .json(&json!({
            "option_id": "apply_index_change",
            "answer": "",
            "resume": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(apply_slot.status(), StatusCode::OK);
    let s_slot = state.db.get_settings().unwrap();
    assert_eq!(
        s_slot
            .work_type_index_overrides
            .slot_overrides
            .get("small_fix"),
        Some(&RoutingSlot::Medium)
    );
    assert_eq!(
        lookup_work_type("small_fix", &s_slot.work_type_index_overrides)
            .unwrap()
            .default_slot,
        RoutingSlot::Medium
    );

    let t_model = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Model-only swap".into(),
            goal: "Try alternate model".into(),
            agent_id: "agy".into(),
            model: "gemini-4-neon-medium".into(),
            work_type: None,
            routing_slot: Some(RoutingSlot::Medium),
            base_routing_slot: Some(RoutingSlot::Medium),
            ..Default::default()
        },
    )
    .unwrap();
    let res_model: Value = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            t_model.id
        ))
        .json(&json!({
            "expected_model": "gemini-4-carbon-high",
            "reason": "Prefer alternate model only",
            "switch_active_thread": false
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(res_model["feedback"]["index_decision_id"].is_null());
    assert!(res_model["feedback"]["index_outcome"].is_null());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn routing_feedback_state_specific_reroute_behavior() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    state
        .db
        .patch_settings(PatchSettingsReq {
            orchestration_easy_agent: Some("agy".into()),
            orchestration_easy_model: Some("gemini-helium-medium".into()),
            orchestration_hard_agent: Some("claude".into()),
            orchestration_hard_model: Some("opus-medium".into()),
            ..Default::default()
        })
        .unwrap();

    let t_queued = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Queued task".into(),
            goal: "Queued work".into(),
            agent_id: "claude".into(),
            model: "opus-medium".into(),
            work_type: Some("feature_spec".into()),
            routing_slot: Some(RoutingSlot::Hard),
            base_routing_slot: Some(RoutingSlot::Hard),
            ..Default::default()
        },
    )
    .unwrap();
    let res_queued: Value = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            t_queued.id
        ))
        .json(&json!({
            "expected_work_type": "lookup",
            "switch_active_thread": true
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(res_queued["switched"], true);
    assert_eq!(res_queued["task"]["work_type"], "lookup");
    assert_eq!(res_queued["task"]["model"], "gemini-helium-medium");

    let t_running = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Running task".into(),
            goal: "Running work".into(),
            agent_id: "agy".into(),
            model: "gemini-helium-medium".into(),
            work_type: Some("lookup".into()),
            routing_slot: Some(RoutingSlot::Easy),
            base_routing_slot: Some(RoutingSlot::Easy),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &t_running.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Running),
            current_activity: Some(Some("Reading files".into())),
            ..Default::default()
        },
    )
    .unwrap();
    let (_run_id, _cancel_rx) = state.orchestrator.register_active_task(&t_running.id).await;

    let res_noop: Value = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            t_running.id
        ))
        .json(&json!({
            "expected_work_type": "lookup",
            "switch_active_thread": true
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(res_noop["switched"], false);
    assert!(state.orchestrator.is_task_active(&t_running.id).await);
    assert_eq!(
        store::get_task(&state.db, &t_running.id)
            .unwrap()
            .unwrap()
            .status,
        OrchTaskStatus::Running
    );

    let res_relabel: Value = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            t_running.id
        ))
        .json(&json!({
            "expected_work_type": "doc_update",
            "switch_active_thread": true
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(res_relabel["switched"], true);
    assert!(state.orchestrator.is_task_active(&t_running.id).await);
    let after_relabel = store::get_task(&state.db, &t_running.id).unwrap().unwrap();
    assert_eq!(after_relabel.work_type.as_deref(), Some("doc_update"));
    assert_eq!(after_relabel.status, OrchTaskStatus::Running);
    assert_eq!(after_relabel.current_activity.as_deref(), Some("Reading files"));

    let res_no_restart: Value = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            t_running.id
        ))
        .json(&json!({
            "expected_work_type": "feature_spec",
            "switch_active_thread": false
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(res_no_restart["switched"], true);
    assert!(state.orchestrator.is_task_active(&t_running.id).await);
    let after_no_restart = store::get_task(&state.db, &t_running.id).unwrap().unwrap();
    assert_eq!(after_no_restart.work_type.as_deref(), Some("feature_spec"));
    assert_eq!(after_no_restart.routing_slot, Some(RoutingSlot::Hard));
    assert_eq!(after_no_restart.model, "opus-medium");
    assert_eq!(after_no_restart.status, OrchTaskStatus::Running);
    assert_eq!(
        after_no_restart.current_activity.as_deref(),
        Some("Reading files")
    );
    state.orchestrator.stop_active_task(&t_running.id).await;

    let t_done = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Finished task".into(),
            goal: "Already finished".into(),
            agent_id: "claude".into(),
            model: "opus-medium".into(),
            work_type: Some("feature_spec".into()),
            routing_slot: Some(RoutingSlot::Hard),
            base_routing_slot: Some(RoutingSlot::Hard),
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
    let res_done: Value = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            t_done.id
        ))
        .json(&json!({
            "expected_work_type": "lookup",
            "switch_active_thread": true
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(res_done["switched"], false);
    let after_done = store::get_task(&state.db, &t_done.id).unwrap().unwrap();
    assert_eq!(after_done.work_type.as_deref(), Some("feature_spec"));
    assert_eq!(after_done.model, "opus-medium");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn multi_difficulty_slot_resolution_ranges_user_override_one_way_door_and_fallback_bugfix() {
    let (_base, state, tmp) = spawn_test_server().await;

    state
        .db
        .patch_settings(PatchSettingsReq {
            orchestration_easy_agent: Some("agy".into()),
            orchestration_easy_model: Some("easy-model".into()),
            orchestration_medium_agent: Some("agy".into()),
            orchestration_medium_model: Some("medium-model".into()),
            orchestration_hard_agent: Some("claude".into()),
            orchestration_hard_model: Some("hard-model".into()),
            orchestration_hardest_agent: Some("claude".into()),
            orchestration_hardest_model: Some("hardest-model".into()),
            orchestration_3d_build_agent: Some("claude".into()),
            orchestration_3d_build_model: Some("3d-build-model".into()),
            orchestration_3d_design_agent: Some("claude".into()),
            orchestration_3d_design_model: Some("3d-design-model".into()),
            ..Default::default()
        })
        .unwrap();

    for (pick, expected_model) in [
        (RoutingSlot::Medium, "medium-model"),
        (RoutingSlot::Hard, "hard-model"),
        (RoutingSlot::Hardest, "hardest-model"),
    ] {
        let routed = super::super::work_types::resolve_work_type_routing_with_caller(
            &state.db,
            Some("feature_spec"),
            false,
            None,
            Some(pick),
            false,
            None,
            None,
            "bounded_feature",
        )
        .unwrap();
        assert_eq!(routed.work_type, "feature_spec");
        assert_eq!(routed.base_slot, pick);
        assert_eq!(routed.slot, pick);
        assert_eq!(routed.model, expected_model);
    }

    let builtins = roger_protocol::builtin_work_types();
    assert_eq!(builtins.len(), 43);
    for entry in &builtins {
        let routed = super::super::work_types::resolve_work_type_routing_with_caller(
            &state.db,
            Some(&entry.slug),
            false,
            None,
            None,
            false,
            None,
            None,
            "bounded_feature",
        )
        .unwrap();
        assert_eq!(routed.work_type, entry.slug);
        assert_eq!(routed.base_slot, entry.default_slot);
        assert_eq!(routed.slot, entry.default_slot);
    }

    let agent_refused = super::super::work_types::resolve_work_type_routing_with_caller(
        &state.db,
        Some("feature_spec"),
        false,
        None,
        Some(RoutingSlot::Easy),
        false,
        None,
        None,
        "bounded_feature",
    );
    let err = agent_refused.expect_err("agent out-of-range pick must be refused");
    assert!(err.contains("feature_spec"));
    assert!(err.contains("medium to hardest"));

    let user_allowed = super::super::work_types::resolve_work_type_routing_with_caller(
        &state.db,
        Some("feature_spec"),
        false,
        None,
        Some(RoutingSlot::Easy),
        true,
        None,
        None,
        "bounded_feature",
    )
    .expect("user out-of-range pick must be accepted");
    assert_eq!(user_allowed.base_slot, RoutingSlot::Easy);
    assert_eq!(user_allowed.slot, RoutingSlot::Easy);
    assert_eq!(user_allowed.model, "easy-model");

    let bumped_from_pick = super::super::work_types::resolve_work_type_routing_with_caller(
        &state.db,
        Some("feature_spec"),
        true,
        None,
        Some(RoutingSlot::Medium),
        false,
        None,
        None,
        "bounded_feature",
    )
    .unwrap();
    assert_eq!(bumped_from_pick.base_slot, RoutingSlot::Medium);
    assert_eq!(bumped_from_pick.slot, RoutingSlot::Hard);
    assert_eq!(
        bumped_from_pick.escalation_reason.as_deref(),
        Some("one_way_door")
    );

    let bumped_at_top = super::super::work_types::resolve_work_type_routing_with_caller(
        &state.db,
        Some("feature_spec"),
        true,
        None,
        Some(RoutingSlot::Hardest),
        false,
        None,
        None,
        "bounded_feature",
    )
    .unwrap();
    assert_eq!(bumped_at_top.base_slot, RoutingSlot::Hardest);
    assert_eq!(bumped_at_top.slot, RoutingSlot::Hardest);
    assert_eq!(bumped_at_top.escalation_reason, None);

    let with_fallback = super::super::spawn::spawn_orchestrator_task(
        &state,
        super::super::spawn::SpawnTaskRequest {
            title: "Valid work type with fallback slot".into(),
            work_type: Some("feature_spec".into()),
            fallback_slot: Some(RoutingSlot::Easy),
            start: false,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(with_fallback.task.work_type.as_deref(), Some("feature_spec"));
    assert_eq!(with_fallback.task.routing_slot, Some(RoutingSlot::Hard));
    assert_eq!(with_fallback.task.base_routing_slot, Some(RoutingSlot::Hard));

    let prompt_index = super::super::work_types::format_work_type_index_prompt(&state.db);
    assert!(prompt_index.contains("easy     the answer or edit is obvious"));
    assert!(prompt_index.contains("high real-world blast radius/stakes"));
    assert!(prompt_index.contains("`feature_spec` (default hard; medium to hardest):"));
    assert!(prompt_index.contains("`breaking_data_migration` (default hardest; hardest only):"));

    let ctx = super::super::bus::build_orchestrator_context_block(&state).await;
    assert!(ctx.contains("real-world blast radius/project stakes"));
    assert!(ctx.contains("unreleased/local app"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn multi_difficulty_feedback_threshold_bumped_exclusion_and_range_widening() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    for idx in 1..=2 {
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: format!("Spec unbumped #{idx}"),
                goal: "Draft spec".into(),
                agent_id: "claude".into(),
                model: "opus-medium".into(),
                work_type: Some("feature_spec".into()),
                routing_slot: Some(RoutingSlot::Hard),
                base_routing_slot: Some(RoutingSlot::Hard),
                ..Default::default()
            },
        )
        .unwrap();
        let res: Value = client
            .post(format!(
                "{base}/api/orchestrator/tasks/{}/routing-feedback",
                task.id
            ))
            .json(&json!({
                "expected_slot": "medium",
                "reason": "Simple spec",
                "switch_active_thread": false
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(res["feedback"]["index_decision_id"].is_null());
        assert_eq!(res["feedback"]["actual_base_slot"], "hard");
    }

    let bumped_task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Spec bumped by one_way_door".into(),
            goal: "Draft spec with bump".into(),
            agent_id: "claude".into(),
            model: "opus-high".into(),
            work_type: Some("feature_spec".into()),
            routing_slot: Some(RoutingSlot::Hardest),
            base_routing_slot: Some(RoutingSlot::Hard),
            slot_escalation_reason: Some("one_way_door".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let res_bumped: Value = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            bumped_task.id
        ))
        .json(&json!({
            "expected_slot": "medium",
            "reason": "Bumped thread should not count toward 3",
            "switch_active_thread": false
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(res_bumped["feedback"]["index_decision_id"].is_null());
    assert_eq!(res_bumped["feedback"]["actual_base_slot"], "hard");

    let feedback_prompt =
        super::super::work_types::format_routing_feedback_prompt(&state.db, 10).unwrap();
    assert!(feedback_prompt.contains("prefer work_type: \"feature_spec\", routing_slot: \"medium\""));

    let third_unbumped = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Spec unbumped #3".into(),
            goal: "Draft spec #3".into(),
            agent_id: "claude".into(),
            model: "opus-medium".into(),
            work_type: Some("feature_spec".into()),
            routing_slot: Some(RoutingSlot::Hard),
            base_routing_slot: Some(RoutingSlot::Hard),
            ..Default::default()
        },
    )
    .unwrap();
    let res_third: Value = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            third_unbumped.id
        ))
        .json(&json!({
            "expected_slot": "medium",
            "reason": "Third unbumped correction",
            "switch_active_thread": false
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let default_dec_id = res_third["feedback"]["index_decision_id"]
        .as_str()
        .expect("3rd unbumped in-range correction must open default-change decision")
        .to_string();
    let apply_default = client
        .post(format!(
            "{base}/api/orchestrator/decisions/{default_dec_id}/resolve"
        ))
        .json(&json!({
            "option_id": "apply_index_change",
            "answer": "",
            "resume": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(apply_default.status(), StatusCode::OK);
    let settings_after_default = state.db.get_settings().unwrap();
    assert_eq!(
        lookup_work_type("feature_spec", &settings_after_default.work_type_index_overrides)
            .unwrap()
            .default_slot,
        RoutingSlot::Medium
    );

    let widen_task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Spec needs easy".into(),
            goal: "Tiny spec".into(),
            agent_id: "claude".into(),
            model: "opus-medium".into(),
            work_type: Some("feature_spec".into()),
            routing_slot: Some(RoutingSlot::Medium),
            base_routing_slot: Some(RoutingSlot::Medium),
            ..Default::default()
        },
    )
    .unwrap();
    let res_widen: Value = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/routing-feedback",
            widen_task.id
        ))
        .json(&json!({
            "expected_slot": "easy",
            "reason": "Tiny spec should allow easy",
            "switch_active_thread": false
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let widen_dec_id = res_widen["feedback"]["index_decision_id"]
        .as_str()
        .expect("out-of-range slot correction must open range-widening decision")
        .to_string();
    let apply_widen = client
        .post(format!(
            "{base}/api/orchestrator/decisions/{widen_dec_id}/resolve"
        ))
        .json(&json!({
            "option_id": "apply_index_change",
            "answer": "",
            "resume": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(apply_widen.status(), StatusCode::OK);

    let settings_after_widen = state.db.get_settings().unwrap();
    let widened_entry =
        lookup_work_type("feature_spec", &settings_after_widen.work_type_index_overrides).unwrap();
    assert!(widened_entry.allows_slot(RoutingSlot::Easy));
    assert_eq!(
        settings_after_widen
            .work_type_index_overrides
            .allowed_overrides
            .get("feature_spec"),
        Some(&vec![
            RoutingSlot::Easy,
            RoutingSlot::Medium,
            RoutingSlot::Hard,
            RoutingSlot::Hardest
        ])
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
