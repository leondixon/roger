use super::fixtures::spawn_test_server;
use super::super::store::{self, CreateOrchDecisionParams, CreateOrchTaskParams};
use super::super::types::*;
use crate::events::ServerEvent;
use crate::models::PatchSettingsReq;
use axum::http::StatusCode;
use serde_json::json;

#[test]
fn activity_summary_parses_helium_json_and_strips_fences() {
    let running_task = OrchTask {
        ticket_number: 1,
        blocked_by: Vec::new(),
        block_note: None,
        changed_code: false,
        id: "otask_test".into(),
        title: "Improve thread view".into(),
        goal: "Show activity first".into(),
        status: OrchTaskStatus::Running,
        project_id: None,
        repo_id: None,
        branch: None,
        base_branch: None,
        worktree_path: None,
        agent_id: "agy".into(),
        model: "gemini-4-neon-high".into(),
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
        current_activity: Some("Running tests".into()),
        queue_reason: None,
        compute_paused_at: None,
        error: None,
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
        created_at: "2026-12-20T00:00:00Z".into(),
        updated_at: "2026-12-20T00:00:00Z".into(),
        node_id: None,
        requested_node_id: None,
        remote_branch_sha: None,
        node_name: None,
        vault_secret_keys: Vec::new(),
    };

    let raw = r#"```json
{
  "headline": "Mapped out thread clicks and wired Helium-backed activity summaries.",
  "current_focus": "Verifying backend caching and fallback behavior",
  "steps": [
{ "phase": "Explored", "summary": "Reviewed how the threads dock and inspector route clicks.", "status": "done" },
{ "phase": "Built", "summary": "Added a cached activity-summary endpoint powered by Helium.", "status": "done" },
{ "phase": "Verifying", "summary": "Running backend unit tests to confirm caching works.", "status": "in_progress" }
  ]
}
```"#;

    let parsed = super::super::activity_summary::parse_ai_activity_json(
        raw,
        &running_task,
        "helium",
        Some("Gemini 4 Helium".into()),
        "fp123".into(),
        3,
        12,
    )
    .expect("should parse fenced Helium JSON");

    assert_eq!(parsed.source, "helium");
    assert_eq!(parsed.model.as_deref(), Some("Gemini 4 Helium"));
    assert_eq!(
        parsed.current_focus.as_deref(),
        Some("Verifying backend caching and fallback behavior")
    );
    assert_eq!(parsed.steps.len(), 3);
    assert_eq!(parsed.steps[2].status, "in_progress");
    assert_eq!(parsed.tool_call_count, 12);

    // Completed tasks drop current_focus and coerce in_progress steps to done.
    let mut done_task = running_task;
    done_task.status = OrchTaskStatus::Completed;
    let parsed_done = super::super::activity_summary::parse_ai_activity_json(
        raw,
        &done_task,
        "helium",
        Some("Gemini 4 Helium".into()),
        "fp124".into(),
        3,
        12,
    )
    .expect("should parse completed task JSON");
    assert!(parsed_done.current_focus.is_none());
    assert_eq!(parsed_done.steps[2].status, "done");
}

#[test]
fn activity_summary_deterministic_fallback_groups_raw_tools_and_includes_live_state() {
    let task = OrchTask {
        ticket_number: 1,
        blocked_by: Vec::new(),
        block_note: None,
        changed_code: false,
        id: "otask_det".into(),
        title: "Wire activity summary".into(),
        goal: "Make clicking a thread open clean activity".into(),
        status: OrchTaskStatus::Running,
        project_id: None,
        repo_id: None,
        branch: None,
        base_branch: None,
        worktree_path: None,
        agent_id: "agy".into(),
        model: "gemini-4-neon-high".into(),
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
        current_activity: Some("Editing inspector component".into()),
        queue_reason: None,
        compute_paused_at: None,
        error: None,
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
        created_at: "2026-12-20T00:00:00Z".into(),
        updated_at: "2026-12-20T00:00:00Z".into(),
        node_id: None,
        requested_node_id: None,
        remote_branch_sha: None,
        node_name: None,
        vault_secret_keys: Vec::new(),
    };

    let make_tc = |id: &str, kind: &str, title: &str| crate::models::ToolCallRecord {
        id: id.into(),
        title: title.into(),
        kind: kind.into(),
        status: "completed".into(),
        input: None,
        output: None,
        diff: None,
    };

    let messages = vec![
        OrchTaskMessage {
            id: "m1".into(),
            task_id: task.id.clone(),
            role: "user".into(),
            content: "Build activity summaries".into(),
            attachments: vec![],
            thoughts: vec![],
            tool_calls: vec![],
            created_at: "2026-12-20T00:00:01Z".into(),
        },
        OrchTaskMessage {
            id: "m2".into(),
            task_id: task.id.clone(),
            role: "assistant".into(),
            content: "Implemented the backend endpoint and verified SQLite caching.".into(),
            attachments: vec![],
            thoughts: vec!["Checking how routes.rs wires orchestrator endpoints".into()],
            tool_calls: vec![
                make_tc("tc1", "read", "read_file src/routes.rs"),
                make_tc("tc2", "search", "grep helium backend/src"),
                make_tc("tc3", "edit", "edit_file backend/src/routes.rs"),
                make_tc("tc4", "command", "cargo test orchestrator"),
            ],
            created_at: "2026-12-20T00:00:02Z".into(),
        },
    ];

    let live = super::super::bus::LiveTaskTranscript {
        activity: "Polishing the timeline UI".into(),
        accumulated: "Updating the inspector component now.".into(),
        thoughts: vec!["Making sure raw tool calls stay collapsed by default".into()],
        tool_calls: vec![make_tc("tc5", "edit", "edit_file OrchestratorInspector.svelte")],
    };

    let fp_without_live = super::super::activity_summary::compute_activity_fingerprint(
        &task,
        &messages,
        &[],
        &[],
        None,
    );
    let fp_with_live = super::super::activity_summary::compute_activity_fingerprint(
        &task,
        &messages,
        &[],
        &[],
        Some(&live),
    );
    assert_ne!(fp_without_live, fp_with_live);

    let (_sys, prompt) = super::super::activity_summary::build_summarizer_prompts(
        &task,
        &messages,
        &[],
        &[],
        Some(&live),
    );
    assert!(prompt.contains("Currently active in-progress turn"));
    assert!(prompt.contains("2 read/search ops"));

    let fallback = super::super::activity_summary::build_deterministic_summary(
        &task,
        &messages,
        &[],
        &[],
        Some(&live),
        fp_with_live,
        3,
        5,
    );
    assert_eq!(fallback.source, "deterministic");
    assert_eq!(fallback.tool_call_count, 5);
    assert_eq!(
        fallback.current_focus.as_deref(),
        Some("Polishing the timeline UI")
    );
    let phases: Vec<&str> = fallback.steps.iter().map(|s| s.phase.as_str()).collect();
    assert!(phases.contains(&"Explored"));
    assert!(phases.contains(&"Built"));
    assert!(phases.contains(&"Verified"));
    // Deterministic fallback must not dump raw tool function names.
    for step in &fallback.steps {
        assert!(!step.summary.contains("read_file"));
        assert!(!step.summary.contains("edit_file"));
    }
}

#[tokio::test]
async fn orchestrator_activity_summary_endpoint_caches_refreshes_and_falls_back() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    // Point both CLIs to a fast-failing script so tests never spawn external host CLIs.
    let fail_script = tmp.join("fail-cli.sh");
    std::fs::write(&fail_script, "#!/bin/sh\nexit 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fail_script, std::fs::Permissions::from_mode(0o755))
            .unwrap();
    }
    let fail_path = fail_script.to_string_lossy().to_string();
    state
        .db
        .patch_settings(PatchSettingsReq {
            antigravity_cli_path: Some(fail_path.clone()),
            claude_cli_path: Some(fail_path),
            ..Default::default()
        })
        .unwrap();

    // 404 on unknown task
    let missing = client
        .get(format!("{base}/api/orchestrator/tasks/otask_missing/activity-summary"))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Refactor notifications".into(),
            goal: "Deduplicate toast notifications across threads".into(),
            project_id: None,
            branch: None,
            base_branch: None,
            worktree_path: None,
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            ..Default::default()
        },
    )
    .unwrap();

    store::add_task_message(
        &state.db,
        &task.id,
        "user",
        "Please deduplicate thread notifications",
        vec![],
        vec![],
    )
    .unwrap();
    store::add_task_message(
        &state.db,
        &task.id,
        "assistant",
        "Audited the notification store and added a key-based dedupe guard.",
        vec!["Checking how toasts are triggered on task completion".into()],
        vec![
            crate::models::ToolCallRecord {
                id: "t1".into(),
                title: "Read toast store".into(),
                kind: "read".into(),
                status: "completed".into(),
                input: None,
                output: None,
                diff: None,
            },
            crate::models::ToolCallRecord {
                id: "t2".into(),
                title: "Edit notification dedupe".into(),
                kind: "edit".into(),
                status: "completed".into(),
                input: None,
                output: None,
                diff: None,
            },
        ],
    )
    .unwrap();

    // First call computes summary and stores it in SQLite cache.
    let r1: OrchActivitySummary = client
        .get(format!(
            "{base}/api/orchestrator/tasks/{}/activity-summary",
            task.id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r1.task_id, task.id);
    assert_eq!(r1.source, "deterministic");
    assert!(!r1.cached);
    assert_eq!(r1.message_count, 2);
    assert_eq!(r1.tool_call_count, 2);
    assert!(!r1.steps.is_empty());

    // Second call hits the SQLite cache immediately.
    let r2: OrchActivitySummary = client
        .get(format!(
            "{base}/api/orchestrator/tasks/{}/activity-summary",
            task.id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(r2.cached);
    assert_eq!(r2.fingerprint, r1.fingerprint);
    assert_eq!(r2.headline, r1.headline);
    assert_eq!(r2.steps, r1.steps);

    // Explicit ?refresh=true bypasses cache.
    let r3: OrchActivitySummary = client
        .get(format!(
            "{base}/api/orchestrator/tasks/{}/activity-summary?refresh=true",
            task.id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!r3.cached);
    assert_eq!(r3.fingerprint, r1.fingerprint);

    // Adding a new turn invalidates the fingerprint and produces a fresh summary.
    store::add_task_message(
        &state.db,
        &task.id,
        "assistant",
        "Ran the full test suite and confirmed zero duplicate toasts.",
        vec![],
        vec![crate::models::ToolCallRecord {
            id: "t3".into(),
            title: "bun test".into(),
            kind: "command".into(),
            status: "completed".into(),
            input: None,
            output: None,
            diff: None,
        }],
    )
    .unwrap();

    let r4: OrchActivitySummary = client
        .get(format!(
            "{base}/api/orchestrator/tasks/{}/activity-summary",
            task.id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!r4.cached);
    assert_ne!(r4.fingerprint, r1.fingerprint);
    assert_eq!(r4.message_count, 3);
    assert_eq!(r4.tool_call_count, 3);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn background_activity_summary_warms_on_settle_and_serves_instant_cache_hit() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let calls = Arc::new(AtomicUsize::new(0));
    let calls_hook = calls.clone();
    state
        .orchestrator
        .set_summary_test_hook(Some(Arc::new(move |task, _sys, _user| {
            let n = calls_hook.fetch_add(1, Ordering::SeqCst) + 1;
            Box::pin(async move {
                let payload = json!({
                    "headline": format!("Summary #{n} for {} ({})", task.title, task.status.as_str()),
                    "current_focus": if matches!(task.status, OrchTaskStatus::NeedsDecision) {
                        Some("Waiting on your decision")
                    } else {
                        None
                    },
                    "steps": [
                        {
                            "phase": "Completed",
                            "summary": format!("Pre-warmed background summary pass {n}."),
                            "status": if task.status == OrchTaskStatus::Failed { "failed" } else { "done" }
                        }
                    ]
                })
                .to_string();
                Some((payload, "helium", "Gemini 4 Helium".to_string()))
            })
        })))
        .await;

    let mut bus_rx = state.orchestrator.subscribe();

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Pre-warm summaries".into(),
            goal: "Warm activity summary on settle".into(),
            project_id: None,
            branch: None,
            base_branch: None,
            worktree_path: None,
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::add_task_message(
        &state.db,
        &task.id,
        "assistant",
        "Implemented proactive background summarization.",
        vec![],
        vec![],
    )
    .unwrap();

    // 1. Settle via TaskCompleted -> triggers immediate background Helium summary & WS push.
    let completed = store::update_task(
        &state.db,
        &task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            latest_summary: Some("Background summaries are now pre-warmed.".into()),
            current_activity: Some(None),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();
    state.orchestrator.publish_event(
        &state,
        OrchEvent::TaskCompleted {
            task_id: completed.id.clone(),
            title: completed.title.clone(),
            summary: completed.latest_summary.clone(),
            artifacts: vec![],
        },
    );

    let pushed = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if let Ok(OrchEvent::TaskActivitySummaryUpdated { summary }) = bus_rx.recv().await {
                if summary.task_id == task.id {
                    break summary;
                }
            }
        }
    })
    .await
    .expect("expected live TaskActivitySummaryUpdated event after TaskCompleted");

    assert_eq!(pushed.source, "helium");
    assert_eq!(pushed.model.as_deref(), Some("Gemini 4 Helium"));
    assert!(pushed.headline.contains("Summary #1"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Verify WS serialization uses snake_case and event is ephemeral (not persisted to orch_events).
    let ws_json = serde_json::to_value(ServerEvent::OrchestratorEvent(
        OrchEvent::TaskActivitySummaryUpdated {
            summary: pushed.clone(),
        },
    ))
    .unwrap();
    assert_eq!(ws_json["payload"]["kind"], "task_activity_summary_updated");
    assert_eq!(ws_json["payload"]["summary"]["task_id"], task.id);
    let persisted_events = store::list_events(&state.db, 50).unwrap();
    assert!(
        !persisted_events
            .iter()
            .any(|e| e.event_type == "task_activity_summary_updated"),
        "TaskActivitySummaryUpdated must be ephemeral"
    );

    // GET /activity-summary must hit the pre-warmed SQLite cache immediately with 0 extra calls!
    let cached_resp: OrchActivitySummary = client
        .get(format!(
            "{base}/api/orchestrator/tasks/{}/activity-summary",
            task.id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(cached_resp.cached, "expected instant SQLite cache hit");
    assert_eq!(cached_resp.fingerprint, pushed.fingerprint);
    assert_eq!(cached_resp.headline, pushed.headline);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // 2. DecisionRequested (`needs_decision`) -> immediately pre-warms updated summary.
    let decision = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            title: "Confirm rollout".into(),
            question: "Enable for all threads?".into(),
            summary: "Cheap Helium summaries".into(),
            options: vec![],
            kind: None,
            questions: vec![],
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
    state.orchestrator.publish_event(
        &state,
        OrchEvent::DecisionRequested {
            decision,
            task_title: task.title.clone(),
            artifacts: vec![],
        },
    );

    let pushed_dec = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if let Ok(OrchEvent::TaskActivitySummaryUpdated { summary }) = bus_rx.recv().await {
                if summary.task_id == task.id && summary.headline.contains("Summary #2") {
                    break summary;
                }
            }
        }
    })
    .await
    .expect("expected TaskActivitySummaryUpdated after DecisionRequested");
    assert_eq!(
        pushed_dec.current_focus.as_deref(),
        Some("Waiting on your decision")
    );

    let cached_dec: OrchActivitySummary = client
        .get(format!(
            "{base}/api/orchestrator/tasks/{}/activity-summary",
            task.id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(cached_dec.cached);
    assert_eq!(cached_dec.fingerprint, pushed_dec.fingerprint);
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // 3. TaskFailed -> immediately pre-warms failure summary.
    store::update_task(
        &state.db,
        &task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Failed),
            error: Some(Some("Build failed".into())),
            ..Default::default()
        },
    )
    .unwrap();
    state.orchestrator.publish_event(
        &state,
        OrchEvent::TaskFailed {
            task_id: task.id.clone(),
            title: task.title.clone(),
            error: "Build failed".into(),
        },
    );

    let pushed_fail = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            if let Ok(OrchEvent::TaskActivitySummaryUpdated { summary }) = bus_rx.recv().await {
                if summary.task_id == task.id && summary.headline.contains("Summary #3") {
                    break summary;
                }
            }
        }
    })
    .await
    .expect("expected TaskActivitySummaryUpdated after TaskFailed");

    let cached_fail: OrchActivitySummary = client
        .get(format!(
            "{base}/api/orchestrator/tasks/{}/activity-summary",
            task.id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(cached_fail.cached);
    assert_eq!(cached_fail.fingerprint, pushed_fail.fingerprint);
    assert_eq!(calls.load(Ordering::SeqCst), 3);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn background_activity_summary_deduplicates_inflight_and_skips_unchanged_fingerprint() {
    use super::super::activity_summary::{
        schedule_background_refresh, ActivitySummarySchedulerConfig, SummaryRefreshPriority,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use tokio::sync::Notify;

    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    state
        .orchestrator
        .set_summary_scheduler_config(ActivitySummarySchedulerConfig {
            milestone_cooldown: std::time::Duration::from_millis(60),
            milestone_debounce: std::time::Duration::from_millis(20),
        })
        .await;

    let calls = Arc::new(AtomicUsize::new(0));
    let started_notify = Arc::new(Notify::new());
    let release_notify = Arc::new(Notify::new());

    let calls_h = calls.clone();
    let started_h = started_notify.clone();
    let release_h = release_notify.clone();

    state
        .orchestrator
        .set_summary_test_hook(Some(Arc::new(move |task, _sys, _user| {
            let n = calls_h.fetch_add(1, Ordering::SeqCst) + 1;
            let started = started_h.clone();
            let release = release_h.clone();
            Box::pin(async move {
                started.notify_one();
                release.notified().await;
                let payload = json!({
                    "headline": format!("Pass #{n} ({})", task.status.as_str()),
                    "current_focus": null,
                    "steps": [{ "phase": "Progress", "summary": format!("Step {n}."), "status": "done" }]
                })
                .to_string();
                Some((payload, "helium", "Gemini 4 Helium".to_string()))
            })
        })))
        .await;

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Dedupe test".into(),
            goal: "Avoid redundant summarizer runs".into(),
            project_id: None,
            branch: None,
            base_branch: None,
            worktree_path: None,
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Running),
            ..Default::default()
        },
    )
    .unwrap();
    state
        .orchestrator
        .update_live_transcript(
            &task.id,
            "Running tests".into(),
            "Working through the implementation cleanly.".into(),
            vec!["Inspecting routes".into(), "Checking cache".into()],
            vec![
                crate::models::ToolCallRecord {
                    id: "tc1".into(),
                    title: "Read bus.rs".into(),
                    kind: "read".into(),
                    status: "completed".into(),
                    input: None,
                    output: None,
                    diff: None,
                },
                crate::models::ToolCallRecord {
                    id: "tc2".into(),
                    title: "Edit runner.rs".into(),
                    kind: "edit".into(),
                    status: "completed".into(),
                    input: None,
                    output: None,
                    diff: None,
                },
            ],
        )
        .await;

    // Burst of 6 milestone triggers must coalesce into a single in-flight summarizer call.
    for _ in 0..6 {
        schedule_background_refresh(&state, &task.id, SummaryRefreshPriority::Milestone);
    }

    tokio::time::timeout(std::time::Duration::from_secs(2), started_notify.notified())
        .await
        .expect("expected first milestone refresh to start");
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Fire 4 more triggers while call #1 is still in-flight (with no fingerprint change).
    for _ in 0..4 {
        schedule_background_refresh(&state, &task.id, SummaryRefreshPriority::Milestone);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Release call #1 and wait past cooldown + debounce.
    release_notify.notify_one();
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "unchanged fingerprint must not re-run summarizer"
    );

    // Even an Immediate trigger with unchanged fingerprint must skip without calling summarizer.
    schedule_background_refresh(&state, &task.id, SummaryRefreshPriority::Immediate);
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let (runs, skips) = state.orchestrator.summary_schedule_stats(&task.id).await;
    assert_eq!(runs, 1);
    assert!(skips >= 1, "expected at least 1 fingerprint-matched skip");

    // Now simulate mid-turn task_complete followed by turn-end (clearing live transcript + saving message)
    // while call #2 is still in-flight -> must coalesce into call #3 for the final resting state!
    store::update_task(
        &state.db,
        &task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            latest_summary: Some("Done".into()),
            ..Default::default()
        },
    )
    .unwrap();
    schedule_background_refresh(&state, &task.id, SummaryRefreshPriority::Immediate);
    tokio::time::timeout(std::time::Duration::from_secs(2), started_notify.notified())
        .await
        .expect("expected call #2 to start");
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    // While call #2 is blocked, simulate turn end: clear live transcript and persist final message.
    state.orchestrator.clear_live_transcript(&task.id).await;
    store::add_task_message(
        &state.db,
        &task.id,
        "assistant",
        "All changes implemented and tests pass.",
        vec![],
        vec![],
    )
    .unwrap();
    schedule_background_refresh(&state, &task.id, SummaryRefreshPriority::Immediate);
    schedule_background_refresh(&state, &task.id, SummaryRefreshPriority::Immediate);

    // Release call #2 -> scheduler must automatically kick off coalesced call #3.
    release_notify.notify_one();
    tokio::time::timeout(std::time::Duration::from_secs(2), started_notify.notified())
        .await
        .expect("expected coalesced call #3 for final resting fingerprint");
    assert_eq!(calls.load(Ordering::SeqCst), 3);

    let mut bus_rx = state.orchestrator.subscribe();
    release_notify.notify_one();
    let final_summary = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if let Ok(OrchEvent::TaskActivitySummaryUpdated { summary }) = bus_rx.recv().await {
                if summary.task_id == task.id && summary.headline.contains("Pass #3") {
                    break summary;
                }
            }
        }
    })
    .await
    .expect("expected final summary broadcast for Pass #3");

    // Final GET must hit SQLite cache immediately with 0 additional summarizer calls.
    let resp: OrchActivitySummary = client
        .get(format!(
            "{base}/api/orchestrator/tasks/{}/activity-summary",
            task.id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(resp.cached);
    assert_eq!(resp.fingerprint, final_summary.fingerprint);
    assert_eq!(resp.headline, "Pass #3 (completed)");
    assert_eq!(calls.load(Ordering::SeqCst), 3);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn background_activity_summary_respects_milestone_threshold_cooldown_and_immediate_preemption()
{
    use super::super::activity_summary::{
        schedule_background_refresh, ActivitySummarySchedulerConfig, SummaryRefreshPriority,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    // Long 60s milestone cooldown so we can verify throttling AND immediate preemption on settle.
    state
        .orchestrator
        .set_summary_scheduler_config(ActivitySummarySchedulerConfig {
            milestone_cooldown: std::time::Duration::from_secs(60),
            milestone_debounce: std::time::Duration::from_millis(15),
        })
        .await;

    let calls = Arc::new(AtomicUsize::new(0));
    let calls_h = calls.clone();
    state
        .orchestrator
        .set_summary_test_hook(Some(Arc::new(move |task, _sys, _user| {
            let n = calls_h.fetch_add(1, Ordering::SeqCst) + 1;
            Box::pin(async move {
                let payload = json!({
                    "headline": format!("Milestone #{n} ({})", task.status.as_str()),
                    "current_focus": None::<String>,
                    "steps": [{ "phase": "Built", "summary": format!("Update {n}."), "status": "done" }]
                })
                .to_string();
                Some((payload, "helium", "Gemini 4 Helium".to_string()))
            })
        })))
        .await;

    let mut bus_rx = state.orchestrator.subscribe();

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Cooldown test".into(),
            goal: "Test milestone throttling and preemption".into(),
            project_id: None,
            branch: None,
            base_branch: None,
            worktree_path: None,
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Running),
            ..Default::default()
        },
    )
    .unwrap();

    // 1. Only a single running tool call (below milestone threshold) -> skipped without burning cooldown.
    state
        .orchestrator
        .update_live_transcript(
            &task.id,
            "Reading file".into(),
            String::new(),
            vec![],
            vec![crate::models::ToolCallRecord {
                id: "t1".into(),
                title: "Read file".into(),
                kind: "read".into(),
                status: "running".into(),
                input: None,
                output: None,
                diff: None,
            }],
        )
        .await;
    schedule_background_refresh(&state, &task.id, SummaryRefreshPriority::Milestone);
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let (_, skips_before) = state.orchestrator.summary_schedule_stats(&task.id).await;
    assert!(skips_before >= 1);

    // 2. Complete the tool call & add a 2nd -> crosses threshold and runs promptly!
    state
        .orchestrator
        .update_live_transcript(
            &task.id,
            "Editing code".into(),
            String::new(),
            vec![],
            vec![
                crate::models::ToolCallRecord {
                    id: "t1".into(),
                    title: "Read file".into(),
                    kind: "read".into(),
                    status: "completed".into(),
                    input: None,
                    output: None,
                    diff: None,
                },
                crate::models::ToolCallRecord {
                    id: "t2".into(),
                    title: "Edit file".into(),
                    kind: "edit".into(),
                    status: "completed".into(),
                    input: None,
                    output: None,
                    diff: None,
                },
            ],
        )
        .await;
    schedule_background_refresh(&state, &task.id, SummaryRefreshPriority::Milestone);
    let m1 = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if let Ok(OrchEvent::TaskActivitySummaryUpdated { summary }) = bus_rx.recv().await {
                if summary.task_id == task.id {
                    break summary;
                }
            }
        }
    })
    .await
    .expect("expected first milestone summary to run");
    assert_eq!(m1.headline, "Milestone #1 (running)");
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // 3. More tool calls within the 60s cooldown -> throttled (no immediate second call).
    state
        .orchestrator
        .update_live_transcript(
            &task.id,
            "Running tests".into(),
            "Running full verification now.".into(),
            vec!["t1".into(), "t2".into()],
            vec![
                crate::models::ToolCallRecord {
                    id: "t1".into(),
                    title: "Read file".into(),
                    kind: "read".into(),
                    status: "completed".into(),
                    input: None,
                    output: None,
                    diff: None,
                },
                crate::models::ToolCallRecord {
                    id: "t2".into(),
                    title: "Edit file".into(),
                    kind: "edit".into(),
                    status: "completed".into(),
                    input: None,
                    output: None,
                    diff: None,
                },
                crate::models::ToolCallRecord {
                    id: "t3".into(),
                    title: "Run tests".into(),
                    kind: "command".into(),
                    status: "completed".into(),
                    input: None,
                    output: None,
                    diff: None,
                },
                crate::models::ToolCallRecord {
                    id: "t4".into(),
                    title: "Check lint".into(),
                    kind: "command".into(),
                    status: "completed".into(),
                    input: None,
                    output: None,
                    diff: None,
                },
            ],
        )
        .await;
    schedule_background_refresh(&state, &task.id, SummaryRefreshPriority::Milestone);
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "milestone within 60s cooldown must wait rather than spam"
    );

    // 4. Turn settles -> Immediate preempts the 60s sleeping timer immediately!
    state.orchestrator.clear_live_transcript(&task.id).await;
    store::add_task_message(
        &state.db,
        &task.id,
        "assistant",
        "Finished and verified.",
        vec![],
        vec![],
    )
    .unwrap();
    store::update_task(
        &state.db,
        &task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            latest_summary: Some("All done.".into()),
            ..Default::default()
        },
    )
    .unwrap();
    state.orchestrator.publish_event(
        &state,
        OrchEvent::TaskTurnFinished {
            task_id: task.id.clone(),
            title: task.title.clone(),
            summary: "All done.".into(),
            assistant_message: "Finished and verified.".into(),
        },
    );

    let m2 = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if let Ok(OrchEvent::TaskActivitySummaryUpdated { summary }) = bus_rx.recv().await {
                if summary.task_id == task.id && summary.headline.contains("Milestone #2") {
                    break summary;
                }
            }
        }
    })
    .await
    .expect("expected Immediate settle to preempt sleeping 60s milestone timer");
    assert_eq!(m2.headline, "Milestone #2 (completed)");
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    let resp: OrchActivitySummary = client
        .get(format!(
            "{base}/api/orchestrator/tasks/{}/activity-summary",
            task.id
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(resp.cached);
    assert_eq!(resp.fingerprint, m2.fingerprint);
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    let _ = std::fs::remove_dir_all(&tmp);
}

