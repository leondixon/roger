use super::fixtures::spawn_test_server;
use super::super::*;
use super::super::store::{self, CreateOrchDecisionParams, CreateOrchTaskParams};
use super::super::types::*;
use axum::http::StatusCode;
use serde_json::{json, Value};
use std::collections::HashSet;

#[tokio::test]
async fn zombie_half_deleted_worktree_guard_and_startup_reconciliation() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let repo_dir = tmp.join("repo-zombie");
    std::fs::create_dir_all(&repo_dir).unwrap();
    let git_sync = |dir: &std::path::Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("git should run");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git_sync(&repo_dir, &["init", "-b", "main"]);
    git_sync(&repo_dir, &["config", "user.name", "Test"]);
    git_sync(&repo_dir, &["config", "user.email", "test@example.com"]);
    std::fs::write(repo_dir.join("keep_a.txt"), "important file A\n").unwrap();
    std::fs::write(repo_dir.join("keep_b.txt"), "important file B\n").unwrap();
    git_sync(&repo_dir, &["add", "."]);
    git_sync(&repo_dir, &["commit", "-m", "initial"]);

    let proj = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "roger".into(),
            description: String::new(),
            path: Some(repo_dir.to_string_lossy().to_string()),
            github: None,
            color: String::new(),
            default_use_worktree: Some(true),
            auto_push_on_merge: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();

    // --- 1. Direct POST /merge guard against half-deleted zombie worktree ---
    let wt1 = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("zombie merge click"),
    )
    .await
    .unwrap();
    std::fs::write(wt1.path.join("feature1.txt"), "feature 1\n").unwrap();
    git_sync(&wt1.path, &["add", "feature1.txt"]);
    git_sync(&wt1.path, &["commit", "-m", "add feature1"]);
    // Simulate git merge having already landed on main, followed by SIGKILL mid-worktree-remove.
    let merge_msg1 = format!("Merge 'Zombie Click Test' ({})", wt1.branch);
    git_sync(
        &repo_dir,
        &["merge", "--no-ff", "-m", &merge_msg1, &wt1.branch],
    );
    std::fs::remove_file(wt1.path.join("keep_a.txt")).unwrap();
    std::fs::remove_file(wt1.path.join("keep_b.txt")).unwrap();

    let task1 = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Zombie Click Test".into(),
            goal: "Must never commit deleted zombie files onto main".into(),
            project_id: Some(proj.id.clone()),
            branch: Some(wt1.branch.clone()),
            base_branch: Some("main".into()),
            worktree_path: Some(wt1.path.to_string_lossy().to_string()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &task1.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            ..Default::default()
        },
    )
    .unwrap();

    let z_resp = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task1.id))
        .send()
        .await
        .unwrap();
    assert_eq!(z_resp.status(), StatusCode::OK);
    let z_json: Value = z_resp.json().await.unwrap();
    assert_eq!(z_json["merge"]["merged"], true);
    assert_eq!(z_json["merge"]["auto_committed"], false);
    assert_eq!(z_json["merge"]["cleaned_worktree"], true);
    assert!(!wt1.path.exists(), "zombie worktree should be removed");
    // Critical: keep_a.txt and keep_b.txt MUST still exist untouched on main!
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("keep_a.txt")).unwrap(),
        "important file A\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("keep_b.txt")).unwrap(),
        "important file B\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("feature1.txt")).unwrap(),
        "feature 1\n"
    );
    let task1_after = store::get_task(&state.db, &task1.id).unwrap().unwrap();
    assert!(task1_after.worktree_path.is_none());
    assert!(task1_after.merged_at.is_some());
    assert!(task1_after.acknowledged_at.is_some());

    // --- 2. Startup reconciliation: pre-fix zombie, unlanded in-progress, and safety guard ---
    // 2a. Pre-fix half-deleted zombie (merge_in_progress = false, status = Completed)
    let wt2 = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("prefixed zombie"),
    )
    .await
    .unwrap();
    std::fs::write(wt2.path.join("feature2.txt"), "feature 2\n").unwrap();
    git_sync(&wt2.path, &["add", "feature2.txt"]);
    git_sync(&wt2.path, &["commit", "-m", "add feature2"]);
    let merge_msg2 = format!("Merge 'Pre-fix Zombie' ({})", wt2.branch);
    git_sync(
        &repo_dir,
        &["merge", "--no-ff", "-m", &merge_msg2, &wt2.branch],
    );
    std::fs::remove_file(wt2.path.join("keep_a.txt")).unwrap();

    let task2 = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Pre-fix Zombie".into(),
            goal: "Auto-cleaned on startup".into(),
            project_id: Some(proj.id.clone()),
            branch: Some(wt2.branch.clone()),
            base_branch: Some("main".into()),
            worktree_path: Some(wt2.path.to_string_lossy().to_string()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &task2.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            ..Default::default()
        },
    )
    .unwrap();

    // 2b. Interrupted merge where backend died BEFORE git merge landed
    let wt3 = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("unlanded merge"),
    )
    .await
    .unwrap();
    std::fs::write(wt3.path.join("unlanded.txt"), "not merged yet\n").unwrap();

    let task3 = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Unlanded Merge".into(),
            goal: "Should reset merge_in_progress cleanly".into(),
            project_id: Some(proj.id.clone()),
            branch: Some(wt3.branch.clone()),
            base_branch: Some("main".into()),
            worktree_path: Some(wt3.path.to_string_lossy().to_string()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &task3.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            merge_in_progress: Some(true),
            ..Default::default()
        },
    )
    .unwrap();

    // 2c. Already-merged worktree that has NEW untracked edits must NOT be auto-deleted
    let wt4 = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("extra edits"),
    )
    .await
    .unwrap();
    std::fs::write(wt4.path.join("feature4.txt"), "feature 4\n").unwrap();
    git_sync(&wt4.path, &["add", "feature4.txt"]);
    git_sync(&wt4.path, &["commit", "-m", "add feature4"]);
    let merge_msg4 = format!("Merge 'Extra Edits' ({})", wt4.branch);
    git_sync(
        &repo_dir,
        &["merge", "--no-ff", "-m", &merge_msg4, &wt4.branch],
    );
    std::fs::write(wt4.path.join("brand_new_untracked.txt"), "keep me\n").unwrap();

    let task4 = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Extra Edits".into(),
            goal: "Must not auto-delete untracked edits".into(),
            project_id: Some(proj.id.clone()),
            branch: Some(wt4.branch.clone()),
            base_branch: Some("main".into()),
            worktree_path: Some(wt4.path.to_string_lossy().to_string()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &task4.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            ..Default::default()
        },
    )
    .unwrap();

    let reconciled_count = reconcile_interrupted_merges(state.clone()).await;
    assert_eq!(reconciled_count, 2, "expected task2 + task3 reconciled");

    // task2 was auto-cleaned & closed
    let t2 = store::get_task(&state.db, &task2.id).unwrap().unwrap();
    assert!(t2.worktree_path.is_none());
    assert!(t2.merged_at.is_some());
    assert!(t2.acknowledged_at.is_some());
    assert!(!wt2.path.exists());
    assert!(repo_dir.join("keep_a.txt").exists());

    // task3 had merge_in_progress reset, keeping worktree intact for retry
    let t3 = store::get_task(&state.db, &task3.id).unwrap().unwrap();
    assert!(!t3.merge_in_progress);
    assert!(t3.merged_at.is_none());
    assert!(t3.acknowledged_at.is_none());
    assert!(t3.worktree_path.is_some());
    assert!(wt3.path.join("unlanded.txt").exists());

    // task4 with brand-new untracked file was left untouched
    let t4 = store::get_task(&state.db, &task4.id).unwrap().unwrap();
    assert!(t4.merged_at.is_none());
    assert!(t4.worktree_path.is_some());
    assert!(wt4.path.join("brand_new_untracked.txt").exists());

    let _ = crate::workspace::git_diff::remove_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &wt3.path,
        Some(&wt3.branch),
    )
    .await;
    let _ = crate::workspace::git_diff::remove_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &wt4.path,
        Some(&wt4.branch),
    )
    .await;
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn reconcile_interrupted_and_stale_tasks_unstick_orphans_and_dismissed_ghosts() {
    let (_base, state, tmp) = spawn_test_server().await;

    let make_task = |title: &str, status: OrchTaskStatus, activity: Option<&str>| {
        let t = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: title.into(),
                goal: title.into(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &t.id,
            store::UpdateOrchTaskParams {
                status: Some(status),
                current_activity: Some(activity.map(str::to_string)),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap()
    };

    // 1. Orphaned running -> paused
    let t_running = make_task("Orphan running", OrchTaskStatus::Running, Some("Editing file"));
    // 2. Orphaned needs_approval -> paused
    let t_approval = make_task("Orphan approval", OrchTaskStatus::NeedsApproval, Some("Waiting"));
    // 3. Handed-off running task (in skip_task_ids) -> untouched
    let t_handoff = make_task("Reload handoff", OrchTaskStatus::Running, Some("Reloading backend…"));
    // 4. Stale queued with dismissed decision -> cancelled
    let t_dismissed_queued = make_task("Dismissed queued ghost", OrchTaskStatus::Queued, None);
    let d_dismiss = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: t_dismissed_queued.id.clone(),
            title: "Pick style".into(),
            question: "Which style?".into(),
            summary: String::new(),
            ..Default::default()
        },
    )
    .unwrap();
    store::resolve_decision(&state.db, &d_dismiss.id, "dismissed", None).unwrap();
    // 5. Stale queued with no dismissed decision -> paused
    let t_plain_queued = make_task("Plain queued", OrchTaskStatus::Queued, None);
    // 6. needs_decision with 0 pending (latest dismissed) -> cancelled
    let t_nd_dismissed = make_task("ND dismissed", OrchTaskStatus::NeedsDecision, None);
    let d_nd = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: t_nd_dismissed.id.clone(),
            title: "Old plan".into(),
            question: "Approve?".into(),
            summary: String::new(),
            ..Default::default()
        },
    )
    .unwrap();
    store::resolve_decision(&state.db, &d_nd.id, "dismissed", None).unwrap();
    // 7. needs_decision with 0 pending (not dismissed) -> paused
    let t_nd_empty = make_task("ND empty", OrchTaskStatus::NeedsDecision, None);
    // 8. needs_decision WITH active pending decision -> untouched
    let t_nd_active = make_task("ND active", OrchTaskStatus::NeedsDecision, None);
    store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: t_nd_active.id.clone(),
            title: "Active card".into(),
            question: "Continue?".into(),
            summary: String::new(),
            ..Default::default()
        },
    )
    .unwrap();

    let mut skip = HashSet::new();
    skip.insert(t_handoff.id.clone());
    let count = reconcile_interrupted_tasks(&state, &skip).await;
    assert_eq!(count, 6);

    let r = store::get_task(&state.db, &t_running.id).unwrap().unwrap();
    assert_eq!(r.status, OrchTaskStatus::Paused);
    assert_eq!(r.current_activity.as_deref(), Some("Interrupted by backend restart"));

    let a = store::get_task(&state.db, &t_approval.id).unwrap().unwrap();
    assert_eq!(a.status, OrchTaskStatus::Paused);
    assert_eq!(
        a.current_activity.as_deref(),
        Some("Interrupted while waiting for approval")
    );

    let h = store::get_task(&state.db, &t_handoff.id).unwrap().unwrap();
    assert_eq!(h.status, OrchTaskStatus::Running);

    let dq = store::get_task(&state.db, &t_dismissed_queued.id).unwrap().unwrap();
    assert_eq!(dq.status, OrchTaskStatus::Cancelled);

    let pq = store::get_task(&state.db, &t_plain_queued.id).unwrap().unwrap();
    assert_eq!(pq.status, OrchTaskStatus::Paused);

    let ndd = store::get_task(&state.db, &t_nd_dismissed.id).unwrap().unwrap();
    assert_eq!(ndd.status, OrchTaskStatus::Cancelled);

    let nde = store::get_task(&state.db, &t_nd_empty.id).unwrap().unwrap();
    assert_eq!(nde.status, OrchTaskStatus::Paused);

    let nda = store::get_task(&state.db, &t_nd_active.id).unwrap().unwrap();
    assert_eq!(nda.status, OrchTaskStatus::NeedsDecision);

    // Now verify runtime stale watchdog respects min_stale_age and active tasks.
    let t_fresh_orphan = make_task("Fresh orphan", OrchTaskStatus::Running, Some("Just started"));
    let t_active_orphan = make_task("Active worker", OrchTaskStatus::Running, Some("Working"));
    let (_run_id, _cancel_rx) = state
        .orchestrator
        .register_active_task(&t_active_orphan.id)
        .await;
    // Backdate t_handoff updated_at by 60 seconds so it exceeds min_stale_age.
    let old_ts = (chrono::Utc::now() - chrono::Duration::seconds(60)).to_rfc3339();
    state
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE orch_tasks SET updated_at = ?1 WHERE id = ?2",
                rusqlite::params![old_ts, t_handoff.id],
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();

    let watchdog_count =
        reconcile_stale_runtime_tasks(&state, std::time::Duration::from_secs(15)).await;
    assert_eq!(watchdog_count, 1);
    assert_eq!(
        store::get_task(&state.db, &t_handoff.id).unwrap().unwrap().status,
        OrchTaskStatus::Paused
    );
    assert_eq!(
        store::get_task(&state.db, &t_fresh_orphan.id)
            .unwrap()
            .unwrap()
            .status,
        OrchTaskStatus::Running
    );
    assert_eq!(
        store::get_task(&state.db, &t_active_orphan.id)
            .unwrap()
            .unwrap()
            .status,
        OrchTaskStatus::Running
    );

    state.orchestrator.stop_active_task(&t_active_orphan.id).await;
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn superseding_only_releases_turns_that_handed_back() {
    let orch = super::super::bus::OrchestratorCoordinator::new();
    let timeout = std::time::Duration::from_millis(50);

    let (busy_run, mut busy_cancel) = orch.register_active_task("otask_busy").await;
    orch.supersede_handed_back_turn("otask_busy", timeout).await;
    assert!(orch.is_task_busy("otask_busy").await);
    assert!(orch.is_current_run("otask_busy", &busy_run).await);
    assert!(busy_cancel.try_recv().is_err(), "a busy turn must not be cancelled");

    // A handed-back turn that ignores cancellation still cannot hold the task forever.
    let (_stuck_run, mut stuck_cancel) = orch.register_active_task("otask_stuck").await;
    orch.mark_turn_handed_back("otask_stuck").await;
    assert!(orch.is_task_active("otask_stuck").await);
    orch.supersede_handed_back_turn("otask_stuck", timeout).await;
    assert!(stuck_cancel.try_recv().is_ok());
    assert!(orch.try_register_active_task("otask_stuck").await.is_some());
    assert!(orch.is_task_busy("otask_stuck").await);
}

#[tokio::test]
async fn resolve_turn_join_error_and_task_run_guard_mark_panicked_worker_failed() {
    // 1. Panicked turn JoinHandle produces an error message instead of None.
    let panic_join = tokio::spawn(async {
        panic!("boom in acp turn");
        #[expect(unreachable_code, reason = "intentional panic to test JoinError handling")]
        Ok::<(), String>(())
    })
    .await;
    let err = super::super::runner::resolve_turn_join_error(panic_join, None);
    assert_eq!(err.as_deref(), Some("Worker turn panicked unexpectedly"));

    // Existing stream error is preserved.
    let preserved = super::super::runner::resolve_turn_join_error(
        Ok(Err("secondary".into())),
        Some("primary".into()),
    );
    assert_eq!(preserved.as_deref(), Some("primary"));

    // 2. TaskRunGuard cleans up active_tasks and marks SQLite row Failed on outer panic.
    let (_base, state, tmp) = spawn_test_server().await;
    let mut rx = state.orchestrator.subscribe();
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Panic worker".into(),
            goal: "Test guard".into(),
            agent_id: "mock".into(),
            model: "mock-default".into(),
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
    let (run_id, _cancel_rx) = state.orchestrator.register_active_task(&task.id).await;
    let guard_state = state.clone();
    let guard_task_id = task.id.clone();
    let jh = tokio::spawn(async move {
        let _guard = super::super::runner::TaskRunGuard {
            state: guard_state,
            task_id: guard_task_id,
            run_id,
            disarmed: false,
        };
        panic!("outer worker panic");
    });
    assert!(jh.await.is_err());

    let saw_failed = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while let Ok(ev) = rx.recv().await {
            if let OrchEvent::TaskFailed { task_id, error, .. } = ev {
                if task_id == task.id {
                    assert_eq!(error, "Worker task terminated unexpectedly");
                    return true;
                }
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    assert!(saw_failed, "expected TaskFailed event from TaskRunGuard");
    assert!(!state.orchestrator.is_task_active(&task.id).await);
    let after = store::get_task(&state.db, &task.id).unwrap().unwrap();
    assert_eq!(after.status, OrchTaskStatus::Failed);
    assert_eq!(after.error.as_deref(), Some("Worker task terminated unexpectedly"));

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn task_stop_mcp_pauses_orphaned_running_task() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Orphaned stop".into(),
            goal: "Stop me".into(),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Running),
            current_activity: Some(Some("Stale activity".into())),
            ..Default::default()
        },
    )
    .unwrap();

    let resp: Value = client
        .post(format!("{base}/mcp/orchestrator?role=orchestrator"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "task_stop",
                "arguments": { "task_id": task.id }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let text = resp["result"]["content"][0]["text"].as_str().unwrap();
    let parsed: Value = serde_json::from_str(text).unwrap();
    assert_eq!(parsed["stopped"], false);
    assert_eq!(parsed["task"]["status"], "paused");
    assert_eq!(parsed["task"]["current_activity"], "Stopped");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn stop_route_interrupts_live_turn_and_leaves_task_paused() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Live stop".into(),
            goal: "Stop me".into(),
            agent_id: "mock".into(),
            model: "mock-default".into(),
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
    let (_run_id, mut cancel_rx) = state.orchestrator.register_active_task(&task.id).await;

    let resp = client
        .post(format!("{base}/api/orchestrator/tasks/{}/stop", task.id))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let stopped: Value = resp.json().await.unwrap();
    assert_eq!(stopped["status"], "paused");
    assert_eq!(stopped["current_activity"], "Stopped");
    assert!(cancel_rx.try_recv().is_ok());
    assert!(!state.orchestrator.is_task_active(&task.id).await);

    let missing = client
        .post(format!("{base}/api/orchestrator/tasks/nope/stop"))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);

    let _ = std::fs::remove_dir_all(&tmp);
}

