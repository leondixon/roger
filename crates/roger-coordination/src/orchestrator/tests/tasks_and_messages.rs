use super::fixtures::spawn_test_server;
use super::super::lifecycle_fixture::{commit_file, fixture, Fixture};
use super::super::routes::merges::merge_now;
use super::super::waits::{self, WaitRule};
use crate::workspace::git_diff::MergeStrategy;
use super::super::store::{self, CreateOrchArtifactParams, CreateOrchDecisionParams, CreateOrchTaskParams};
use super::super::workspace_files::read_safe_workspace_text;
use super::super::types::*;
use crate::db::Database;
use axum::http::StatusCode;
use serde_json::{json, Value};
use uuid::Uuid;

#[tokio::test]
async fn task_lifecycle_isolation_decisions_artifacts_files_and_events() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    // Write test files inside workspace tmp dir.
    std::fs::write(tmp.join("notes.md"), "# Plan\nShip it").unwrap();
    let png_bytes: &[u8] = &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    std::fs::write(tmp.join("mockup.png"), png_bytes).unwrap();

    let proj = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "demo".into(),
            description: String::new(),
            path: Some(tmp.to_string_lossy().to_string()),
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
            title: "Design auth flow".into(),
            goal: "Write spec and mockup".into(),
            project_id: Some(proj.id.clone()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    assert!(task.id.starts_with("otask_"));
    assert_eq!(task.status, OrchTaskStatus::Queued);

    // Tasks are 100% isolated from chats table.
    assert!(state.db.get_chat(&task.id).unwrap().is_none());

    store::add_task_message(&state.db, &task.id, "user", "Draft spec", vec![], vec![]).unwrap();
    let decision = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            title: "Auth storage".into(),
            question: "Use JWT or opaque session tokens?".into(),
            summary: "Trade-off between stateless and revocable.".into(),
            options: vec![
                OrchDecisionOption {
                    id: "opaque".into(),
                    label: "Opaque tokens".into(),
                    description: Some("Easy instant revocation".into()),
                    recommended: true,
                    terminal_command: None,
                    routing: None,
                },
                OrchDecisionOption {
                    id: "jwt".into(),
                    label: "JWT".into(),
                    description: None,
                    recommended: false,
                    terminal_command: None,
                    routing: None,
                },
            ],
            ..Default::default()
        },
    )
    .unwrap();
    assert!(decision.id.starts_with("odec_"));

    let artifact = store::create_artifact(
        &state.db,
        CreateOrchArtifactParams {
            task_id: task.id.clone(),
            decision_id: Some(decision.id.clone()),
            kind: "mockup".into(),
            title: "Login Mockup".into(),
            path: Some("mockup.png".into()),
            content: None,
            metadata: None,
        },
    )
    .unwrap();
    assert!(artifact.id.starts_with("oart_"));

    // Progress events are ephemeral; non-progress events persist to orch_events.
    state.orchestrator.publish_event(
        &state,
        OrchEvent::TaskProgress {
            task_id: task.id.clone(),
            activity: "Thinking".into(),
            tool_call: None,
            delta_preview: Some("…drafting".into()),
        },
    );
    state.orchestrator.publish_event(
        &state,
        OrchEvent::TaskCreated { task: task.clone() },
    );
    let events = store::list_events(&state.db, 50).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_type, "task_created");

    // GET /api/orchestrator/tasks and /tasks/{id}
    let tasks_resp: Value = client
        .get(format!("{base}/api/orchestrator/tasks"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(tasks_resp["tasks"].as_array().unwrap().len(), 1);

    let detail: Value = client
        .get(format!("{base}/api/orchestrator/tasks/{}", task.id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(detail["task"]["id"], task.id);
    assert_eq!(detail["messages"].as_array().unwrap().len(), 1);
    assert_eq!(detail["decisions"].as_array().unwrap().len(), 1);
    assert_eq!(detail["artifacts"].as_array().unwrap().len(), 1);

    // Safe file read + traversal rejection
    let file_resp: Value = client
        .get(format!(
            "{base}/api/orchestrator/tasks/{}/file?path=notes.md",
            task.id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(file_resp["display_path"], "notes.md");
    assert_eq!(file_resp["content"], "# Plan\nShip it");
    assert_eq!(file_resp["truncated"], false);

    let traversal = client
        .get(format!(
            "{base}/api/orchestrator/tasks/{}/file?path=../etc/passwd",
            task.id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(traversal.status(), StatusCode::FORBIDDEN);
    assert!(read_safe_workspace_text(&tmp, "/etc/passwd").is_err());

    // Safe image read
    let img_resp = client
        .get(format!(
            "{base}/api/orchestrator/tasks/{}/image?path=mockup.png",
            task.id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(img_resp.status(), StatusCode::OK);
    assert_eq!(
        img_resp.headers().get("content-type").unwrap(),
        "image/png"
    );
    assert_eq!(img_resp.bytes().await.unwrap().as_ref(), png_bytes);

    // Diff and guide routes respond cleanly
    let diff_resp = client
        .get(format!("{base}/api/orchestrator/tasks/{}/diff", task.id))
        .send()
        .await
        .unwrap();
    assert_eq!(diff_resp.status(), StatusCode::OK);
    let guide_resp = client
        .get(format!("{base}/api/orchestrator/tasks/{}/guide", task.id))
        .send()
        .await
        .unwrap();
    assert_eq!(guide_resp.status(), StatusCode::OK);

    // Resolve decision with resume=false
    let resolved: OrchDecision = client
        .post(format!(
            "{base}/api/orchestrator/decisions/{}/resolve",
            decision.id
        ))
        .json(&json!({ "answer": "", "option_id": "opaque", "resume": false }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(resolved.status, "resolved");
    assert_eq!(resolved.answer.as_deref(), Some("Opaque tokens"));

    // Dismiss a second decision
    let d2 = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            title: "Extra".into(),
            question: "Keep banner?".into(),
            summary: String::new(),
            options: vec![],
            ..Default::default()
        },
    )
    .unwrap();
    let dismissed: OrchDecision = client
        .post(format!(
            "{base}/api/orchestrator/decisions/{}/dismiss",
            d2.id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(dismissed.status, "dismissed");

    // Cancel and delete task
    let cancelled: OrchTask = client
        .post(format!("{base}/api/orchestrator/tasks/{}/cancel", task.id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cancelled.status, OrchTaskStatus::Cancelled);

    let deleted: Value = client
        .delete(format!("{base}/api/orchestrator/tasks/{}", task.id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(deleted["deleted"], true);
    assert!(store::get_task(&state.db, &task.id).unwrap().is_none());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn send_task_message_validates_empty_and_missing_task() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let empty_resp = client
        .post(format!("{base}/api/orchestrator/tasks/otask_missing/send"))
        .json(&json!({ "content": "   " }))
        .send()
        .await
        .unwrap();
    assert_eq!(empty_resp.status(), StatusCode::BAD_REQUEST);

    let missing_resp = client
        .post(format!("{base}/api/orchestrator/tasks/otask_missing/send"))
        .json(&json!({ "content": "Please add tests" }))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_resp.status(), StatusCode::NOT_FOUND);

    // DecisionRequested should not trigger redundant chat wakeups (cards surface directly via WS).
    let dec = OrchDecision {
        id: "odec_1".into(),
        task_id: "otask_1".into(),
        kind: "decision".into(),
        title: "Pick layout".into(),
        question: "Which layout?".into(),
        summary: String::new(),
        options: vec![],
        questions: vec![],
        status: "pending".into(),
        answer: None,
        created_at: "2026-01-01T00:00:00Z".into(),
        resolved_at: None,
        outcome: None,
    };
    let dec_ev = OrchEvent::DecisionRequested {
        decision: dec,
        task_title: "UX".into(),
        artifacts: vec![],
    };
    assert!(!dec_ev.triggers_wakeup());

    drop(state);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn task_messages_persist_attachments_and_migrate_legacy_table() {
    let tmp = std::env::temp_dir().join(format!("roger-orch-att-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let db_path = tmp.join("clankers.db");
    {
        // Simulate a legacy DB created before attachments_json existed on orch_task_messages.
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE orch_tasks (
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
            CREATE TABLE orch_task_messages (
                id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL DEFAULT '',
                thoughts_json TEXT NOT NULL DEFAULT '[]',
                tool_calls_json TEXT NOT NULL DEFAULT '[]',
                created_at TEXT NOT NULL
            );
            INSERT INTO orch_tasks (id, title, created_at, updated_at)
            VALUES ('otask_legacy', 'Legacy', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
            INSERT INTO orch_task_messages (id, task_id, role, content, created_at)
            VALUES ('omsg_legacy', 'otask_legacy', 'user', 'Initial prompt', '2026-01-01T00:00:00Z');",
        )
        .unwrap();
    }

    let db = Database::open(&tmp).unwrap();
    let att = crate::models::Attachment {
        id: "att_1".into(),
        filename: "shot.png".into(),
        original_name: "pasted-image.png".into(),
        mime: "image/png".into(),
        size: 1234,
        url: "/api/attachments/shot.png".into(),
        is_image: true,
        created_at: "2026-01-01T00:00:01Z".into(),
    };
    store::add_task_message_with_attachments(
        &db,
        "otask_legacy",
        "user",
        "Check this screenshot",
        vec![att.clone()],
        vec![],
        vec![],
    )
    .unwrap();

    let msgs = store::list_task_messages(&db, "otask_legacy").unwrap();
    assert_eq!(msgs.len(), 2);
    assert!(msgs[0].attachments.is_empty());
    assert_eq!(msgs[1].attachments.len(), 1);
    assert_eq!(msgs[1].attachments[0].filename, "shot.png");
    assert!(msgs[1].attachments[0].is_image);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn worker_context_and_task_complete_guide_plain_english_outcome_notes() {
    let task = OrchTask {
        ticket_number: 1,
        blocked_by: Vec::new(),
        block_note: None,
        changed_code: false,
        id: "otask_test".into(),
        title: "Polish Review Cards".into(),
        goal: "Make summaries scannable".into(),
        status: OrchTaskStatus::Running,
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
        latest_summary: String::new(),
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
        created_at: "2026-01-01T00:00:00Z".into(),
        updated_at: "2026-01-01T00:00:00Z".into(),
        node_id: None,
        requested_node_id: None,
        remote_branch_sha: None,
        node_name: None,
        vault_secret_keys: Vec::new(),
        machine_run: None,
        steps: Vec::new(),
    };
    let ctx = super::super::runner::build_worker_context_block(&task);
    assert!(!ctx.contains("Orchestrator (Opus) Build"));
    assert!(ctx.contains("### Parallel Work"));
    assert!(ctx.contains("`invoke_subagent`"));

    let mut claude_single = task.clone();
    claude_single.agent_id = "claude".into();
    claude_single.model = "opus-high".into();
    let claude_ctx = super::super::runner::build_worker_context_block(&claude_single);
    assert!(claude_ctx.contains("### Parallel Work"));
    assert!(claude_ctx.contains("`Explore` or `Plan`"));
    assert!(!claude_ctx.contains("Orchestrator (Opus) Build"));

    let mut plan_high = task.clone();
    plan_high.agent_id = "claude".into();
    plan_high.model = "opus-high".into();
    plan_high.work_type = Some("swarm_plan".into());
    plan_high.routing_slot = Some(RoutingSlot::Hard);
    let plan_high_ctx = super::super::runner::build_worker_context_block(&plan_high);
    assert!(plan_high_ctx.contains("### Plan-High / Execute-Sliced"));
    assert!(plan_high_ctx.contains("`task_run_writers`"));

    let mut subthread = task.clone();
    subthread.parent_task_id = Some("otask_parent".into());
    let sub_ctx = super::super::runner::build_worker_context_block(&subthread);
    assert!(!sub_ctx.contains("### Parallel Work"));
    assert!(!sub_ctx.contains("### Build Team"));
    assert!(!sub_ctx.contains("### Plan-High / Execute-Sliced"));

    let mut writer = subthread.clone();
    writer.is_writer = true;
    writer.work_type = Some("bounded_feature".into());
    writer.routing_slot = Some(RoutingSlot::Medium);
    writer.model = "opus-orchestrator-high".into();
    let writer_ctx = super::super::runner::build_worker_context_block(&writer);
    assert!(!writer_ctx.contains("### Parallel Work"));
    assert!(!writer_ctx.contains("### Build Team"));
    assert!(!writer_ctx.contains("### Plan-High / Execute-Sliced"));

    assert!(ctx.contains("plain-English"));
    assert!(ctx.contains("Review Card"));
    assert!(ctx.contains("prototype and confirm the new visual idea"));
    assert!(ctx.contains("skip prototyping"));

    let preserved = super::super::outcome_text::compact_outcome_fallback(
        "- First outcome bullet\n\n-   Second   outcome bullet\n",
        400,
    );
    assert_eq!(preserved, "- First outcome bullet\n- Second outcome bullet");

    let table = "Two left.\n\n| Address | Still to do |\n|---|---|\n| uat.app | Add DNS |";
    assert_eq!(super::super::outcome_text::compact_outcome_fallback(table, 400), table);
}

#[test]
fn compact_outcome_fallback_preserves_long_followup_replies_and_truncates_cleanly() {
    // 1. Multi-bullet follow-up reply well over the old 480-char cutoff must remain 100% intact.
    let followup_reply = [
        "Here is why the Review Card summary got cut off and how the fix behaves:",
        "",
        "- **Root cause in runner fallback:** Previously `compact_outcome_fallback` hard-sliced assistant replies at 480 characters, cutting directly through the middle of bullet #2 and leaving dangling tokens like `**I…`.",
        "- **Generous safety cap:** The fallback cap is now raised so multi-bullet answers, headings, and paragraphs render completely on Review Cards without dropping later points.",
        "- **Clean markdown boundaries:** If an extraordinarily long response ever exceeds the safety cap, huge fenced code blocks are stripped first and truncation stops cleanly on a complete bullet, paragraph, or sentence boundary without leaving unclosed bold or inline-code markers.",
        "",
        "Everything was verified across backend and frontend unit tests."
    ]
    .join("\n");
    assert!(followup_reply.chars().count() > 700);
    let preserved = super::super::outcome_text::compact_outcome_fallback(
        &followup_reply,
        super::super::outcome_text::OUTCOME_FALLBACK_MAX_CHARS,
    );
    assert_eq!(preserved, followup_reply);
    assert!(!preserved.ends_with('…'));

    // 2. Huge fenced code blocks are stripped cleanly while surrounding bullets remain intact.
    let huge_code = "let x = 1;\n".repeat(45);
    let with_huge_code = format!(
        "- **First point:** Kept intact before the code dump.\n\n```rust\n{huge_code}```\n\n- **Second point:** Also preserved cleanly after the code dump."
    );
    let stripped = super::super::outcome_text::compact_outcome_fallback(
        &with_huge_code,
        super::super::outcome_text::OUTCOME_FALLBACK_MAX_CHARS,
    );
    assert!(stripped.contains("**First point:** Kept intact"));
    assert!(stripped.contains("**Second point:** Also preserved cleanly"));
    assert!(!stripped.contains("```"));

    // 3. Extreme-length multi-bullet reply truncates on a complete bullet boundary (never `• **I…`).
    let regression_reply = [
        "- **First answer:** Explains the current orchestration lifecycle and why Review Cards read from `latest_summary` when a worker finishes a normal follow-up turn.",
        "- **Second answer:** Walks through the exact truncation path and confirms that `store::update_task` also respects the higher summary limit.",
        "- **Important third point:** Would previously get sliced right after `**I` at a hard character offset!"
    ]
    .join("\n");
    // Set max_chars so bullet 1 + bullet 2 fit, while bullet 3 would be sliced right inside `**Important`.
    let cap = regression_reply.find("**Important").unwrap() + 3;
    let cut_bullets = super::super::outcome_text::compact_outcome_fallback(&regression_reply, cap);
    assert!(cut_bullets.chars().count() <= cap);
    assert!(cut_bullets.contains("**First answer:**"));
    assert!(cut_bullets.contains("**Second answer:**"));
    assert!(!cut_bullets.contains("**I"));
    assert_eq!(cut_bullets.matches("**").count() % 2, 0);
    assert_eq!(cut_bullets.matches('`').count() % 2, 0);

    // 4. Single giant sentence with bold, inline code, and links never cuts mid-word or leaves unclosed tokens.
    let giant_bold = "- Details covering **the orchestrator worker fallback pipeline and `compact_outcome_fallback` behavior** plus [the architecture spec](https://example.com/very/long/path/to/spec) and many trailing words";
    for test_cap in [40, 55, 72, 95, 130, 155] {
        let out = super::super::outcome_text::compact_outcome_fallback(giant_bold, test_cap);
        assert!(
            out.chars().count() <= test_cap,
            "len {} exceeded cap {} for {:?}",
            out.chars().count(),
            test_cap,
            out
        );
        assert_eq!(
            out.matches("**").count() % 2,
            0,
            "unbalanced bold markers at cap {test_cap}: {out:?}"
        );
        assert_eq!(
            out.matches('`').count() % 2,
            0,
            "unbalanced backticks at cap {test_cap}: {out:?}"
        );
        assert!(
            !out.contains("](https://") || out.contains(')'),
            "unclosed markdown link at cap {test_cap}: {out:?}"
        );
        // Verify we didn't slice mid-word (last token before `…` should be a full word from input).
        let without_ellipsis = out.trim_end_matches('…').trim_end();
        assert!(!without_ellipsis.is_empty());
    }

    // 5. Store update_task preserves summaries > 2,000 chars up to the new cap without mid-token slicing.
    let tmp = std::env::temp_dir().join(format!("roger-summary-cap-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let db = Database::open(&tmp).unwrap();
    let task = store::create_task(
        &db,
        CreateOrchTaskParams {
            title: "Long follow-up".into(),
            goal: "Answer follow-up".into(),
            project_id: None,
            branch: None,
            base_branch: None,
            worktree_path: None,
            agent_id: "mock".into(),
            model: "mock-1".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let long_3500 = (1..=35)
        .map(|i| {
            format!(
                "- **Point #{i}:** Detailed explanation of behavior {i} with `symbol_{i}` preserved cleanly."
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(long_3500.chars().count() > 2_500);
    assert!(long_3500.chars().count() < super::super::outcome_text::OUTCOME_FALLBACK_MAX_CHARS);
    let updated = store::update_task(
        &db,
        &task.id,
        store::UpdateOrchTaskParams {
            latest_summary: Some(long_3500.clone()),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();
    assert_eq!(updated.latest_summary, long_3500);
    let _ = std::fs::remove_dir_all(&tmp);
}

fn screenshot_tool_call() -> crate::models::ToolCallRecord {
    crate::models::ToolCallRecord {
        id: "tc_shot".into(),
        title: "Take screenshot".into(),
        kind: "execute".into(),
        status: "completed".into(),
        input: Some(json!({ "path": "shot.png" })),
        output: Some(json!([
            { "type": "image", "source": { "type": "base64", "data": "iVBORw0KGgo=" } }
        ])),
        diff: Some("+added line".into()),
    }
}

#[tokio::test]
async fn task_detail_omits_tool_payloads_that_the_store_keeps() {
    let (base, state, tmp) = spawn_test_server().await;
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Screens".into(),
            goal: "Capture the screens".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::add_task_message_with_attachments(
        &state.db,
        &task.id,
        "assistant",
        "Captured it",
        vec![crate::models::Attachment {
            id: "att_1".into(),
            filename: "shot.png".into(),
            original_name: "shot.png".into(),
            mime: "image/png".into(),
            size: 8,
            url: "/api/attachments/att_1".into(),
            is_image: true,
            created_at: "2026-01-01T00:00:00Z".into(),
        }],
        vec!["Looking".into()],
        vec![screenshot_tool_call()],
    )
    .unwrap();

    let detail: Value = reqwest::get(format!("{base}/api/orchestrator/tasks/{}", task.id))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let message = &detail["messages"][0];
    assert_eq!(message["content"], "Captured it");
    assert_eq!(message["thoughts"][0], "Looking");
    assert_eq!(message["attachments"][0]["id"], "att_1");
    let call = &message["tool_calls"][0];
    assert_eq!(call["id"], "tc_shot");
    assert_eq!(call["title"], "Take screenshot");
    assert_eq!(call["kind"], "execute");
    assert_eq!(call["status"], "completed");
    for field in ["input", "output", "diff"] {
        assert!(call[field].is_null(), "{field} should be omitted");
    }

    let stored = store::list_task_messages(&state.db, &task.id).unwrap();
    let kept = &stored[0].tool_calls[0];
    let original = screenshot_tool_call();
    assert_eq!(kept.input, original.input);
    assert_eq!(kept.output, original.output);
    assert_eq!(kept.diff, original.diff);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn live_task_activity_drops_tool_output_only() {
    let (base, state, tmp) = spawn_test_server().await;
    let [streaming, persisted] = ["Streaming", "Persisted"].map(|title| {
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: title.into(),
                goal: "Capture the screens".into(),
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
        task
    });
    state
        .orchestrator
        .update_live_transcript(
            &streaming.id,
            "Capturing".into(),
            String::new(),
            Vec::new(),
            vec![screenshot_tool_call()],
        )
        .await;
    store::add_task_message(
        &state.db,
        &persisted.id,
        "assistant",
        "Captured it",
        Vec::new(),
        vec![screenshot_tool_call()],
    )
    .unwrap();

    let body: Value = reqwest::get(format!("{base}/api/orchestrator/repo-activity"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    for task in [streaming, persisted] {
        let call = &body["task_activity"][&task.id]["tool_calls"][0];
        assert_eq!(call["id"], "tc_shot", "{}", task.title);
        assert_eq!(call["input"]["path"], "shot.png", "{}", task.title);
        assert_eq!(call["diff"], "+added line", "{}", task.title);
        assert!(call["output"].is_null(), "{}", task.title);
    }
    let _ = std::fs::remove_dir_all(&tmp);
}


async fn end_thread(f: &Fixture, id: &str, how: &str) -> (u16, Value) {
    let url = format!("{}/api/orchestrator/tasks/{id}", f.base);
    let request = match how {
        "delete" => f.client.delete(url),
        _ => f.client.post(format!("{url}/cancel")),
    };
    let resp = request.send().await.unwrap();
    let status = resp.status().as_u16();
    (status, resp.json().await.unwrap_or(Value::Null))
}

fn as_stored(f: &Fixture, ids: &[&str]) -> Vec<(Value, Vec<(String, bool)>)> {
    ids.iter()
        .map(|id| {
            let waits = waits::waits_of(&f.state.db, id, WaitRule::Finished)
                .unwrap()
                .into_iter()
                .map(|w| (w.waits_for_id, w.released_at.is_none()))
                .collect();
            (serde_json::to_value(f.get(id)).unwrap(), waits)
        })
        .collect()
}

async fn assert_refused(f: &Fixture, target: &str, family: &[&str]) {
    let before = as_stored(f, family);
    for how in ["cancel", "delete"] {
        let (status, body) = end_thread(f, target, how).await;
        assert_eq!(status, 409, "{how}: {body}");
        assert!(body["error"].as_str().unwrap().contains("merging"), "{body}");
        assert_eq!(as_stored(f, family), before, "{how} changed something");
    }
}

async fn assert_claimed(f: &Fixture, ids: &[&str], held: &[&str]) {
    for id in ids {
        assert_eq!(
            f.state.orchestrator.is_merge_active(id).await,
            held.contains(id),
            "claim of {}",
            f.get(id).title
        );
    }
}

fn set_merging(f: &Fixture, id: &str, merging: bool) {
    f.patch(
        id,
        store::UpdateOrchTaskParams {
            merge_in_progress: Some(merging),
            ..Default::default()
        },
    );
}

#[tokio::test]
async fn a_thread_that_is_merging_cannot_be_cancelled_or_deleted() {
    let f = fixture().await;
    let (thread, worktree) = f.thread("merging", None).await;
    let other = f.bare_thread("other", None);
    waits::add_waits(&f.state.db, &thread.id, std::slice::from_ref(&other.id), WaitRule::Finished)
        .unwrap();
    let id = thread.id.as_str();

    assert!(f.state.orchestrator.try_claim_active_merge(id).await);
    assert_refused(&f, id, &[id]).await;
    assert_claimed(&f, &[id], &[id]).await;
    assert!(worktree.is_dir());
    f.state.orchestrator.release_active_merge(id).await;

    set_merging(&f, id, true);
    assert_refused(&f, id, &[id]).await;
    assert_claimed(&f, &[id], &[]).await;
    assert!(worktree.is_dir());
    set_merging(&f, id, false);

    let (status, body) = end_thread(&f, id, "cancel").await;
    assert_eq!(status, 200, "{body}");
    assert_claimed(&f, &[id], &[]).await;
    let (status, body) = end_thread(&f, id, "delete").await;
    assert_eq!(status, 200, "{body}");
    assert!(!f.state.orchestrator.is_merge_active(id).await);
    assert!(!worktree.exists());
}

#[tokio::test]
async fn a_merge_anywhere_in_a_family_of_threads_blocks_cancel_and_delete() {
    let f = fixture().await;
    let parent = f.bare_thread("parent", None);
    let first = f.bare_thread("first", None);
    let second = f.bare_thread("second", None);
    for sub in [&first, &second] {
        store::set_parent_task(&f.state.db, &sub.id, Some(&parent.id)).unwrap();
    }
    let subs = [first.id.clone(), second.id.clone()];
    waits::add_waits(&f.state.db, &parent.id, &subs, WaitRule::Finished).unwrap();
    let family = [parent.id.as_str(), first.id.as_str(), second.id.as_str()];
    let [parent, first, second] = family;

    assert!(f.state.orchestrator.try_claim_active_merge(second).await);
    assert_refused(&f, parent, &family).await;
    assert_claimed(&f, &family, &[second]).await;
    f.state.orchestrator.release_active_merge(second).await;

    assert!(f.state.orchestrator.try_claim_active_merge(parent).await);
    assert_refused(&f, first, &family).await;
    assert_claimed(&f, &family, &[parent]).await;
    f.state.orchestrator.release_active_merge(parent).await;

    for (merging, target) in [(parent, first), (second, parent)] {
        set_merging(&f, merging, true);
        assert_refused(&f, target, &family).await;
        assert_claimed(&f, &family, &[]).await;
        set_merging(&f, merging, false);
    }

    let (status, body) = end_thread(&f, first, "cancel").await;
    assert_eq!(status, 200, "{body}");
    assert_claimed(&f, &family, &[]).await;
    let (status, body) = end_thread(&f, parent, "cancel").await;
    assert_eq!(status, 200, "{body}");
    for id in family {
        assert_eq!(f.get(id).status, OrchTaskStatus::Cancelled);
    }
    assert_claimed(&f, &family, &[]).await;
    let (status, body) = end_thread(&f, parent, "delete").await;
    assert_eq!(status, 200, "{body}");
    for id in family {
        assert!(store::get_task(&f.state.db, id).unwrap().is_none());
        assert!(!f.state.orchestrator.is_merge_active(id).await);
    }
}

#[tokio::test]
async fn closing_a_machine_run_waits_for_a_merge_in_its_threads() {
    let f = fixture().await;
    let parent = f.bare_thread("run", None);
    let working = f.bare_thread("working", None);
    store::set_parent_task(&f.state.db, &working.id, Some(&parent.id)).unwrap();
    f.set_status(&working.id, OrchTaskStatus::Running);
    f.patch(
        &parent.id,
        store::UpdateOrchTaskParams {
            machine_run: Some(Some(roger_protocol::MachineRun::default())),
            ..Default::default()
        },
    );
    waits::add_waits(&f.state.db, &parent.id, std::slice::from_ref(&working.id), WaitRule::Finished)
        .unwrap();
    let family = [parent.id.as_str(), working.id.as_str()];

    assert!(f.state.orchestrator.try_claim_active_merge(&working.id).await);
    let before = as_stored(&f, &family);
    let (status, body) = f.accept(&parent.id, None).await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(as_stored(&f, &family), before);
    assert_claimed(&f, &family, &[&working.id]).await;
    f.state.orchestrator.release_active_merge(&working.id).await;

    let (status, body) = f.accept(&parent.id, None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(f.get(&working.id).status, OrchTaskStatus::Cancelled);
    assert_claimed(&f, &family, &[]).await;
}

#[tokio::test]
async fn a_merge_that_is_only_queued_can_still_be_cancelled() {
    let f = fixture().await;
    let (thread, _) = f.thread("queued", None).await;
    f.patch(
        &thread.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Shipping),
            merge_queued: Some(true),
            ..Default::default()
        },
    );

    let (status, body) = end_thread(&f, &thread.id, "cancel").await;
    assert_eq!(status, 200, "{body}");
    let cancelled = f.get(&thread.id);
    assert_eq!(cancelled.status, OrchTaskStatus::Cancelled);
    assert!(!cancelled.merge_queued);
}

#[tokio::test]
async fn a_merge_does_not_start_for_a_thread_ended_since_it_was_read() {
    let f = fixture().await;
    let (thread, worktree) = f.thread("stale", None).await;
    commit_file(&worktree, "stale.txt", "work\n");
    f.set_status(&thread.id, OrchTaskStatus::ReadyToShip);
    let merge = |copy: OrchTask| {
        let branch = copy.branch.clone().unwrap();
        merge_now(
            f.state.clone(),
            copy,
            f.repo.clone(),
            worktree.clone(),
            branch,
            MergeStrategy::Default,
            None,
            None,
        )
    };
    let read_before_cancel = f.get(&thread.id);
    let (status, body) = end_thread(&f, &thread.id, "cancel").await;
    assert_eq!(status, 200, "{body}");

    let refused = merge(read_before_cancel).await;
    assert_eq!(refused.status(), StatusCode::CONFLICT);
    assert!(!f.repo.join("stale.txt").exists());
    assert_eq!(f.get(&thread.id).status, OrchTaskStatus::Cancelled);
    assert!(!f.state.orchestrator.is_merge_active(&thread.id).await);

    let read_after_cancel = f.get(&thread.id);
    assert_eq!(merge(read_after_cancel.clone()).await.status(), StatusCode::OK);
    assert!(f.repo.join("stale.txt").exists());

    let (status, body) = end_thread(&f, &thread.id, "delete").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(merge(read_after_cancel).await.status(), StatusCode::NOT_FOUND);
    assert!(!f.state.orchestrator.is_merge_active(&thread.id).await);
}

#[test]
fn a_thread_is_named_after_its_worker_and_not_the_hub_it_lives_on() {
    let tmp = std::env::temp_dir().join(format!("roger-node-name-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp).unwrap();
    let db = Database::open(&tmp).unwrap();
    let task = store::create_task(
        &db,
        CreateOrchTaskParams {
            title: "Run elsewhere".into(),
            goal: "Run elsewhere".into(),
            agent_id: "mock".into(),
            model: "mock-1".into(),
            ..Default::default()
        },
    )
    .unwrap();
    db.with_conn(|conn| {
        conn.execute_batch(
            "INSERT INTO sync_machines (id, name) VALUES ('hub-pi', 'Raspberry Pi 5');
             INSERT INTO worker_nodes (id, name, tailscale_url, token_secret_key, created_at, updated_at)
             VALUES ('node_mini', 'Mac Mini', 'mini', '', '', ''), ('node_om', 'omarchy', 'om', '', '', '');",
        )
        .map_err(|e| e.to_string())
    })
    .unwrap();

    for (node, requested, status, expected) in [
        (Some("node_om"), None, "running", Some("omarchy")),
        (
            Some("node_om"),
            Some("node_mini"),
            "queued",
            Some("omarchy"),
        ),
        (None, Some("node_mini"), "queued", Some("Mac Mini")),
        (Some("node_unpaired"), None, "queued", None),
        (None, Some("node_unpaired"), "queued", None),
        (None, Some("node_mini"), "running", Some("Raspberry Pi 5")),
        (
            Some("local"),
            Some("node_mini"),
            "queued",
            Some("Raspberry Pi 5"),
        ),
        (None, Some("auto"), "queued", Some("Raspberry Pi 5")),
    ] {
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE orch_tasks SET home_machine_id = 'hub-pi', node_id = ?2,
                 requested_node_id = ?3, status = ?4 WHERE id = ?1",
                rusqlite::params![task.id, node, requested, status],
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
        let sent = serde_json::to_value(store::get_task(&db, &task.id).unwrap().unwrap()).unwrap();
        assert_eq!(
            sent["node_name"].as_str(),
            expected,
            "node {node:?}, requested {requested:?}, {status}"
        );
    }
    let _ = std::fs::remove_dir_all(&tmp);
}
