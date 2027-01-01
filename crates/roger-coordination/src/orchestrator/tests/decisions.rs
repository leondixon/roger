use super::fixtures::{init_temp_git_repo, post_json, spawn_test_server};
use super::super::*;
use super::super::store::{self, CreateOrchDecisionParams, CreateOrchTaskParams};
use super::super::types::*;
use crate::db::Database;
use crate::state::AppState;
use axum::http::StatusCode;
use serde_json::{json, Value};
use uuid::Uuid;

#[test]
fn plan_decisions_migrate_legacy_table_and_persist_questions() {
    let tmp = std::env::temp_dir().join(format!("roger-orch-plan-mig-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let db_path = tmp.join("clankers.db");
    {
        // Simulate a legacy DB before kind and questions_json existed on orch_decisions.
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "
            CREATE TABLE orch_tasks (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                goal TEXT NOT NULL DEFAULT '',
                status TEXT NOT NULL DEFAULT 'queued',
                project_id TEXT,
                branch TEXT,
                worktree_path TEXT,
                agent_id TEXT NOT NULL DEFAULT 'agy',
                model TEXT NOT NULL DEFAULT 'gemini-4-neon-high',
                latest_summary TEXT NOT NULL DEFAULT '',
                current_activity TEXT,
                error TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE orch_decisions (
                id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                title TEXT NOT NULL,
                question TEXT NOT NULL,
                summary TEXT NOT NULL DEFAULT '',
                options_json TEXT NOT NULL DEFAULT '[]',
                status TEXT NOT NULL DEFAULT 'pending',
                answer TEXT,
                created_at TEXT NOT NULL,
                resolved_at TEXT
            );
            INSERT INTO orch_tasks (id, title, created_at, updated_at)
            VALUES ('otask_legacy', 'Legacy Task', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
            INSERT INTO orch_decisions (id, task_id, title, question, summary, options_json, status, created_at)
            VALUES ('odec_legacy', 'otask_legacy', 'Old choice', 'Pick one?', '', '[]', 'pending', '2026-01-01T00:00:00Z');
            ",
        )
        .unwrap();
    }

    let db = Database::open(&tmp).unwrap();
    let legacy = store::get_decision(&db, "odec_legacy").unwrap().unwrap();
    assert_eq!(legacy.kind, "decision");
    assert!(legacy.questions.is_empty());

    let plan = store::create_decision(
        &db,
        CreateOrchDecisionParams {
            task_id: "otask_legacy".into(),
            kind: Some("plan".into()),
            title: "Workflow Plan".into(),
            question: String::new(), // Plan kind defaults question when omitted
            summary: "Three-stage workflow".into(),
            options: vec![],
            questions: vec![
                OrchDecisionQuestion {
                    id: "skip".into(),
                    prompt: "Skip Plan Card for 1-file fixes?".into(),
                    section_heading: Some("1. Scope Rules".into()),
                    options: vec![
                        OrchDecisionOption {
                            id: "yes".into(),
                            label: "Skip trivial".into(),
                            description: Some("Fast path".into()),
                            recommended: true,
                            terminal_command: None,
                            routing: None,
                        },
                        OrchDecisionOption {
                            id: "no".into(),
                            label: "Always plan".into(),
                            description: None,
                            recommended: false,
                            terminal_command: None,
                            routing: None,
                        },
                    ],
                    allow_custom: true,
                },
                OrchDecisionQuestion {
                    id: String::new(), // auto-generates id
                    prompt: "Distinct badge?".into(),
                    section_heading: None,
                    options: vec![],
                    allow_custom: true,
                },
            ],
        },
    )
    .unwrap();

    assert_eq!(plan.kind, "plan");
    assert!(!plan.question.is_empty());
    assert_eq!(plan.questions.len(), 2);
    assert_eq!(plan.questions[0].id, "skip");
    assert_eq!(plan.questions[0].options.len(), 2);
    assert!(plan.questions[1].id.starts_with("q_"));

    let reloaded = store::get_decision(&db, &plan.id).unwrap().unwrap();
    assert_eq!(reloaded.kind, "plan");
    assert_eq!(reloaded.questions, plan.questions);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn resolving_a_decision_with_resume_moves_thread_into_worktree_before_the_turn() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let repo_dir = tmp.join("plan-repo");
    init_temp_git_repo(&repo_dir);

    let proj = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "plan-repo".into(),
            description: String::new(),
            path: Some(repo_dir.to_string_lossy().to_string()),
            github: None,
            color: String::new(),
            default_use_worktree: None,
            auto_push_on_merge: None,
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Stacked Plan Flow".into(),
            goal: "Build stacked plan cards".into(),
            project_id: Some(proj.id.clone()),
            branch: Some("main".into()),
            base_branch: None,
            worktree_path: None,
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();

    // 1. Resolving without resuming starts no turn, so no worktree is needed yet.
    let plan_v1 = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            kind: Some("plan".into()),
            title: "Plan v1".into(),
            question: String::new(),
            summary: "Initial draft".into(),
            options: vec![],
            questions: vec![],
        },
    )
    .unwrap();

    let rev_resp = client
        .post(format!(
            "{base}/api/orchestrator/decisions/{}/resolve",
            plan_v1.id
        ))
        .json(&json!({
            "action": "revise",
            "answer": "Please split open questions into sub-decisions.",
            "resume": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(rev_resp.status(), StatusCode::OK);

    let after_revise = store::get_task(&state.db, &task.id).unwrap().unwrap();
    assert!(
        after_revise.worktree_path.is_none(),
        "resolving without resume must not create a worktree"
    );

    // 2. Resuming runs a turn, which must happen inside a worktree.
    let plan_v2 = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            kind: Some("plan".into()),
            title: "Plan v2".into(),
            question: String::new(),
            summary: "Updated stacked plan".into(),
            options: vec![],
            questions: vec![],
        },
    )
    .unwrap();

    let app_resp = client
        .post(format!(
            "{base}/api/orchestrator/decisions/{}/resolve",
            plan_v2.id
        ))
        .json(&json!({
            "action": "approve",
            "answer": "Q1: Skip trivial\nQ2: Stacked sub-decisions",
            "resume": true
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(app_resp.status(), StatusCode::OK);
    let resolved: OrchDecision = app_resp.json().await.unwrap();
    assert_eq!(resolved.kind, "plan");
    assert_eq!(resolved.status, "resolved");

    let after_approve = store::get_task(&state.db, &task.id).unwrap().unwrap();
    let wt_path = after_approve
        .worktree_path
        .as_deref()
        .expect("resuming a thread must move it into a git worktree first");
    assert!(std::path::Path::new(wt_path).is_dir());
    assert!(after_approve
        .branch
        .as_deref()
        .is_some_and(|b| b.starts_with("roger/")));

    // Clean up temp worktree cleanly before removing temp dir.
    let _ = crate::workspace::git_diff::remove_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        std::path::Path::new(wt_path),
        after_approve.branch.as_deref(),
    )
    .await;
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn dismiss_decision_cancels_thread_when_last_pending_and_resume_restarts_paused() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();
    let mut rx = state.orchestrator.subscribe();

    // Task with two pending decisions: dismissing the first must NOT cancel yet.
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Two decisions".into(),
            goal: "Test dismiss".into(),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let d1 = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            title: "D1".into(),
            question: "First?".into(),
            summary: String::new(),
            ..Default::default()
        },
    )
    .unwrap();
    let d2 = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            title: "D2".into(),
            question: "Second?".into(),
            summary: String::new(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::NeedsDecision),
            ..Default::default()
        },
    )
    .unwrap();

    let r1 = client
        .post(format!("{base}/api/orchestrator/decisions/{}/dismiss", d1.id))
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::OK);
    assert_eq!(
        store::get_task(&state.db, &task.id).unwrap().unwrap().status,
        OrchTaskStatus::NeedsDecision
    );

    // Resume while pending decision remains -> 409 Conflict
    let resume_blocked = client
        .post(format!("{base}/api/orchestrator/tasks/{}/resume", task.id))
        .send()
        .await
        .unwrap();
    assert_eq!(resume_blocked.status(), StatusCode::CONFLICT);

    // Dismissing the last pending decision cancels the task and emits TaskCancelled.
    let r2 = client
        .post(format!("{base}/api/orchestrator/decisions/{}/dismiss", d2.id))
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::OK);
    let after_d2 = store::get_task(&state.db, &task.id).unwrap().unwrap();
    assert_eq!(after_d2.status, OrchTaskStatus::Cancelled);
    assert!(after_d2.current_activity.is_none());

    let saw_cancelled = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while let Ok(ev) = rx.recv().await {
            if let OrchEvent::TaskCancelled { task_id, .. } = ev {
                if task_id == task.id {
                    return true;
                }
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    assert!(saw_cancelled, "expected TaskCancelled event on dismiss");

    // Resume conflict while already active
    let paused = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Paused task".into(),
            goal: "Continue".into(),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &paused.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Paused),
            current_activity: Some(Some("Interrupted".into())),
            ..Default::default()
        },
    )
    .unwrap();
    let (_rid, _crx) = state.orchestrator.register_active_task(&paused.id).await;
    let active_conflict = client
        .post(format!("{base}/api/orchestrator/tasks/{}/resume", paused.id))
        .send()
        .await
        .unwrap();
    assert_eq!(active_conflict.status(), StatusCode::CONFLICT);
    state.orchestrator.stop_active_task(&paused.id).await;

    // Resuming a genuinely paused task transitions it to Running.
    let resumed_resp = client
        .post(format!("{base}/api/orchestrator/tasks/{}/resume", paused.id))
        .send()
        .await
        .unwrap();
    assert_eq!(resumed_resp.status(), StatusCode::OK);
    let resumed: OrchTask = resumed_resp.json().await.unwrap();
    assert_eq!(resumed.status, OrchTaskStatus::Running);
    state.orchestrator.stop_active_task(&paused.id).await;

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn decision_chat_session_id_and_context_block() {
    let root_sid = decision_chat::decision_chat_session_id("odec_abc", "");
    assert_eq!(root_sid, "dchat_odec_abc__root");
    let q1_sid = decision_chat::decision_chat_session_id("odec_abc", "auth_scope");
    assert_eq!(q1_sid, "dchat_odec_abc__auth_scope");

    let colon = decision_chat::decision_chat_session_id("odec_abc", "sec:one");
    let under = decision_chat::decision_chat_session_id("odec_abc", "sec_one");
    assert_ne!(colon, under);
    assert!(colon.starts_with("dchat_odec_abc__"));

    let task = OrchTask {
        ticket_number: 1,
        blocked_by: Vec::new(),
        block_note: None,
        changed_code: false,
        id: "otask_1".into(),
        title: "AWS Alerts".into(),
        goal: "Add lightweight tripwires".into(),
        status: OrchTaskStatus::NeedsDecision,
        project_id: None,
        repo_id: None,
        branch: None,
        base_branch: None,
        worktree_path: None,
        agent_id: "agy".into(),
        model: "gemini-4-neon-high".into(),
        model_source: None,
        preferred_agent_id: None,
        preferred_model: None,
        work_type: None,
        routing_slot: None,
        base_routing_slot: None,
        slot_escalation_reason: None,
        verification_failures_on_slot: 0,
        is_writer: false,
        work_key: None,
        latest_summary: "Found existing SNS topic.".into(),
        current_activity: None,
        queue_reason: None,
        compute_paused_at: None,
        error: None,
        safeguard_block: None,
        suggested_actions: vec![],
        run_targets: vec![],
        merge_queued: false,
        merge_queued_strategy: None,
        merge_in_progress: false,
        merged_at: None,
        acknowledged_at: None,
        merge_push_error: None,
        auto_resumed_at: None,
        auto_resume_count: 0,
        merge_blocker: None,
        merge_check: None,
        conflict_resolution: None,
        work_stage: "building".into(),
        parent_task_id: None,
        source_task_ids: vec![],
        autofix_link: None,
        unfinished_subthreads: 0,
        waits_held: false,
        queued_messages: vec![],
        clank_mode: Default::default(),
        clank: None,
        autonomy_mode: AutonomyMode::Off,
        loop_config: None,
        loop_state: None,
        created_at: String::new(),
        updated_at: String::new(),
        node_id: None,
        requested_node_id: None,
        remote_branch_sha: None,
        node_name: None,
        vault_secret_keys: Vec::new(),
        machine_run: None,
        steps: Vec::new(),
    };
    let decision = OrchDecision {
        id: "odec_1".into(),
        task_id: task.id.clone(),
        kind: "plan".into(),
        title: "Alerts Plan".into(),
        question: "Review open questions.".into(),
        summary: String::new(),
        options: vec![],
        questions: vec![OrchDecisionQuestion {
            id: "q_alarms".into(),
            prompt: "Should we add 4 AWS alarms?".into(),
            section_heading: Some("Open questions".into()),
            options: vec![
                OrchDecisionOption {
                    id: "keep".into(),
                    label: "Keep alarms".into(),
                    description: Some("Attach to existing topic.".into()),
                    recommended: true,
                    terminal_command: None,
                    routing: None,
                },
                OrchDecisionOption {
                    id: "skip".into(),
                    label: "Skip alarms".into(),
                    description: None,
                    recommended: false,
                    terminal_command: None,
                    routing: None,
                },
            ],
            allow_custom: true,
        }],
        status: "pending".into(),
        answer: None,
        created_at: String::new(),
        resolved_at: None,
        outcome: None,
    };

    let ctx = decision_chat::build_decision_chat_context_block(
        &task,
        &decision,
        "q_alarms",
        Some("keep"),
        Some("Skip the 14d warning"),
        Some("Open questions"),
        Some("Details about SNS topic wiring."),
        Some("# Plan\n\n## Open questions\nAlarm thresholds."),
    );
    assert!(ctx.contains("STRICTLY read-only"));
    assert!(ctx.contains("Should we add 4 AWS alarms?"));
    assert!(ctx.contains("`keep`: Keep alarms (Recommended)"));
    assert!(ctx.contains("Current user selection: Keep alarms (`keep`)"));
    assert!(ctx.contains("Current user note/draft: Skip the 14d warning"));
    assert!(ctx.contains("Details about SNS topic wiring."));
    assert!(ctx.contains("<decision-outcome>"));
    assert!(ctx.contains("Alarm thresholds."));
}

#[tokio::test]
async fn decision_chat_routes_persistence_validation_and_cascade() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Chat decision test".into(),
            goal: "Verify inline decision chat routes".into(),
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            ..Default::default()
        },
    )
    .unwrap();

    let decision = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            kind: Some("plan".into()),
            title: "Plan card".into(),
            question: "Pick options".into(),
            summary: String::new(),
            options: vec![],
            questions: vec![
                OrchDecisionQuestion {
                    id: "q1".into(),
                    prompt: "First question?".into(),
                    section_heading: None,
                    options: vec![],
                    allow_custom: true,
                },
                OrchDecisionQuestion {
                    id: "q2".into(),
                    prompt: "Second question?".into(),
                    section_heading: None,
                    options: vec![],
                    allow_custom: true,
                },
            ],
        },
    )
    .unwrap();

    // 404 on unknown decision
    let r_missing = client
        .get(format!("{base}/api/orchestrator/decisions/odec_missing/chat"))
        .send()
        .await
        .unwrap();
    assert_eq!(r_missing.status(), StatusCode::NOT_FOUND);

    // POST validation: missing decision, empty prompt, unknown question_id
    let r_post_missing = client
        .post(format!("{base}/api/orchestrator/decisions/odec_missing/chat"))
        .json(&json!({ "content": "hi" }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_post_missing.status(), StatusCode::NOT_FOUND);

    let r_empty = client
        .post(format!("{base}/api/orchestrator/decisions/{}/chat", decision.id))
        .json(&json!({ "question_id": "q1", "content": "   " }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_empty.status(), StatusCode::BAD_REQUEST);

    let r_bad_q = client
        .post(format!("{base}/api/orchestrator/decisions/{}/chat", decision.id))
        .json(&json!({ "question_id": "does_not_exist", "content": "hello" }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_bad_q.status(), StatusCode::BAD_REQUEST);

    // Seed messages in two question scopes + a synthetic acp_sessions row
    store::add_decision_chat_message(
        &state.db,
        &decision.id,
        "q1",
        "user",
        "Question for q1",
        vec![],
        vec![],
        vec![],
    )
    .unwrap();
    store::add_decision_chat_message(
        &state.db,
        &decision.id,
        "q1",
        "assistant",
        "Answer for q1",
        vec![],
        vec![],
        vec![],
    )
    .unwrap();
    store::add_decision_chat_message(
        &state.db,
        &decision.id,
        "q2",
        "user",
        "Question for q2",
        vec![],
        vec![],
        vec![],
    )
    .unwrap();

    let sid_q1 = decision_chat::decision_chat_session_id(&decision.id, "q1");
    state
        .db
        .upsert_acp_session(&crate::db::PersistedAcpSession {
            chat_id: sid_q1.clone(),
            agent_id: "agy".into(),
            cwd: tmp.to_string_lossy().to_string(),
            session_id: "sess-1".into(),
            sent_message_ids: vec![],
            model: "gemini-4-neon-high".into(),
            last_context_size: None,
        })
        .unwrap();

    // GET unfiltered returns all scopes; filtered returns only requested scope
    let all_res: Value = client
        .get(format!("{base}/api/orchestrator/decisions/{}/chat", decision.id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(all_res["messages"].as_array().unwrap().len(), 3);

    let q1_res: Value = client
        .get(format!(
            "{base}/api/orchestrator/decisions/{}/chat?question_id=q1",
            decision.id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(q1_res["messages"].as_array().unwrap().len(), 2);

    // DELETE scoped clears only q1 and evicts its ACP session
    let del_q1: Value = client
        .delete(format!(
            "{base}/api/orchestrator/decisions/{}/chat?question_id=q1",
            decision.id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(del_q1["cleared"], true);
    assert_eq!(del_q1["deleted"], 2);
    assert!(state
        .db
        .get_acp_session(&sid_q1, "agy", &tmp.to_string_lossy())
        .unwrap()
        .is_none());

    let rem = store::list_decision_chat_messages(&state.db, &decision.id, None).unwrap();
    assert_eq!(rem.len(), 1);
    assert_eq!(rem[0].question_id, "q2");

    // Resolved decision rejects POST chat with 409 Conflict
    store::resolve_decision(&state.db, &decision.id, "resolved", Some("Done")).unwrap();
    let r_resolved = client
        .post(format!("{base}/api/orchestrator/decisions/{}/chat", decision.id))
        .json(&json!({ "question_id": "q2", "content": "One more thing" }))
        .send()
        .await
        .unwrap();
    assert_eq!(r_resolved.status(), StatusCode::CONFLICT);

    // Deleting task cascades decision chat messages and dchat_ acp_sessions
    let sid_q2 = decision_chat::decision_chat_session_id(&decision.id, "q2");
    state
        .db
        .upsert_acp_session(&crate::db::PersistedAcpSession {
            chat_id: sid_q2.clone(),
            agent_id: "agy".into(),
            cwd: tmp.to_string_lossy().to_string(),
            session_id: "sess-2".into(),
            sent_message_ids: vec![],
            model: "gemini-4-neon-high".into(),
            last_context_size: None,
        })
        .unwrap();
    assert!(store::delete_task(&state.db, &task.id).unwrap());
    assert!(store::list_decision_chat_messages(&state.db, &decision.id, None)
        .unwrap()
        .is_empty());
    assert!(state
        .db
        .get_acp_session(&sid_q2, "agy", &tmp.to_string_lossy())
        .unwrap()
        .is_none());

    let _ = std::fs::remove_dir_all(&tmp);
}


fn seed_card(state: &AppState, tmp: &std::path::Path, kind: &str) -> (OrchTask, OrchDecision) {
    // why: Without a registered mock, turns for a "mock" task fall back to the real `agy` CLI.
    assert!(
        crate::runtime::agent_registry::resolve_mock_acp_binary().is_some(),
        "run `cargo build --bin roger-mock-acp` first"
    );
    state
        .agents
        .upsert(crate::models::UpsertAgentReq {
            id: "mock".into(),
            name: "Mock ACP Agent".into(),
            description: String::new(),
            transport: "acp".into(),
            command: "roger-mock-acp".into(),
            args: vec![],
            env: Default::default(),
            default_model: "mock-default".into(),
            enabled: true,
        })
        .unwrap();
    let mut settings = state.db.get_settings().unwrap();
    settings.antigravity_working_dir = tmp.to_string_lossy().to_string();
    state.db.save_settings(&settings).unwrap();
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Unsent answer".into(),
            goal: "Keep the answer when it can't be sent".into(),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let decision = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            kind: Some(kind.into()),
            title: "Card".into(),
            question: "Which way?".into(),
            ..Default::default()
        },
    )
    .unwrap();
    (task, decision)
}

fn exclude_this_machine(state: &AppState, excluded: bool) {
    let mut settings = state.db.get_settings().unwrap();
    settings.node_routing_excluded_nodes = excluded.then(|| "local".to_string()).into_iter().collect();
    state.db.save_settings(&settings).unwrap();
}

fn sent_prompts(state: &AppState, task_id: &str) -> Vec<String> {
    store::list_task_messages(&state.db, task_id)
        .unwrap()
        .into_iter()
        .filter(|m| m.role == "user")
        .map(|m| m.content)
        .collect()
}

fn assert_card_still_open(state: &AppState, task_id: &str, decision_id: &str) {
    let card = store::get_decision(&state.db, decision_id).unwrap().unwrap();
    assert_eq!(card.status, "pending");
    assert_eq!(card.answer, None);
    assert_eq!(card.outcome, None);
    assert_eq!(card.resolved_at, None);
    assert!(sent_prompts(state, task_id).is_empty());
}

#[tokio::test]
async fn plan_approval_that_cannot_be_sent_reopens_the_card_and_keeps_comments_open() {
    let (base, state, tmp) = spawn_test_server().await;
    let (task, decision) = seed_card(&state, &tmp, "plan");
    let spec = store::create_artifact(
        &state.db,
        store::CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id: Some(decision.id.clone()),
            kind: "spec".into(),
            title: "Plan".into(),
            path: None,
            content: Some("## Overview\nDo the thing.".into()),
            metadata: None,
        },
    )
    .unwrap();
    let comment = store::create_artifact_annotation(
        &state.db,
        store::CreateOrchAnnotationParams {
            artifact_id: spec.id.clone(),
            task_id: task.id.clone(),
            body: "Cover the retry path too".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let url = format!("{base}/api/orchestrator/decisions/{}/resolve", decision.id);
    let comment_status = || {
        store::get_artifact_annotation(&state.db, &comment.id)
            .unwrap()
            .unwrap()
            .status
    };

    exclude_this_machine(&state, true);
    let (status, body) = post_json(url.clone(), json!({ "action": "approve" })).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(
        body["error"]
            .as_str()
            .is_some_and(|e| e.starts_with("Could not send your answer to the thread: ")),
        "{body}"
    );
    assert_card_still_open(&state, &task.id, &decision.id);
    assert_eq!(comment_status(), "open");

    exclude_this_machine(&state, false);
    let (status, body) = post_json(url, json!({ "action": "approve" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "resolved");
    assert_eq!(comment_status(), "sent");
    let prompts = sent_prompts(&state, &task.id);
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].contains("Cover the retry path too"));

    state.orchestrator.stop_active_task(&task.id).await;
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn decision_answer_that_cannot_be_sent_reopens_the_card() {
    let (base, state, tmp) = spawn_test_server().await;
    let (task, decision) = seed_card(&state, &tmp, "decision");
    let url = format!("{base}/api/orchestrator/decisions/{}/resolve", decision.id);
    let answer = json!({ "answer": "Take the left fork" });

    exclude_this_machine(&state, true);
    let (status, body) = post_json(url.clone(), answer.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(
        body["error"]
            .as_str()
            .is_some_and(|e| e.starts_with("Could not send your answer to the thread: ")),
        "{body}"
    );
    assert_card_still_open(&state, &task.id, &decision.id);

    exclude_this_machine(&state, false);
    let (status, body) = post_json(url, answer).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "resolved");
    let prompts = sent_prompts(&state, &task.id);
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].contains("Take the left fork"));

    state.orchestrator.stop_active_task(&task.id).await;
    let _ = std::fs::remove_dir_all(&tmp);
}
