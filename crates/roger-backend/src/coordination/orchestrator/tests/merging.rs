use super::fixtures::spawn_test_server;
use super::super::store::{self, CreateOrchDecisionParams, CreateOrchTaskParams};
use super::super::types::*;
use crate::coordination::state::AppState;
use crate::db::Database;
use crate::runtime::agent_registry::AgentRegistry;
use axum::http::StatusCode;
use serde_json::{json, Value};
use std::collections::HashSet;
use tokio::net::TcpListener;
use uuid::Uuid;

#[tokio::test]
async fn orchestrator_merge_blocker_recovery_strategies_and_safety_guards() {
    let tmp =
        std::env::temp_dir().join(format!("roger-orch-merge-recovery-{}", Uuid::new_v4()));
    let repo_dir = tmp.join("repo");
    let data_dir = tmp.join("data");
    std::fs::create_dir_all(&repo_dir).unwrap();
    std::fs::create_dir_all(&data_dir).unwrap();

    let git_sync = |dir: &std::path::Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("git must run");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).to_string()
    };

    git_sync(&repo_dir, &["init", "-b", "main"]);
    git_sync(&repo_dir, &["config", "user.email", "test@roger.local"]);
    git_sync(&repo_dir, &["config", "user.name", "Roger Test"]);
    std::fs::write(repo_dir.join("shared.txt"), "base line\n").unwrap();
    std::fs::write(repo_dir.join("local.txt"), "local original\n").unwrap();
    git_sync(&repo_dir, &["add", "."]);
    git_sync(&repo_dir, &["commit", "-m", "initial commit"]);

    let db = Database::open(&data_dir).unwrap();
    let agents = AgentRegistry::open(&data_dir).unwrap();
    let state = AppState::new_with_data_dir(db, agents, data_dir.clone(), 0);
    let proj = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "RecoveryRepo".into(),
            description: String::new(),
            path: Some(repo_dir.to_string_lossy().to_string()),
            github: None,
            color: "#888888".into(),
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

    let app = crate::build_app(state.clone(), std::sync::Arc::new(String::new()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();

    // --- 1. Dirty primary checkout -> structured dirty_primary blocker, then stash_and_merge ---
    let wt1 = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("stash merge"),
    )
    .await
    .unwrap();
    std::fs::write(wt1.path.join("feature1.txt"), "from wt1\n").unwrap();

    // Dirty primary with both modified tracked file + untracked file.
    std::fs::write(repo_dir.join("local.txt"), "local modified wip\n").unwrap();
    std::fs::write(repo_dir.join("untracked_wip.txt"), "wip notes\n").unwrap();

    let task1 = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Stash Merge Task".into(),
            goal: "Test stash_and_merge".into(),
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

    // Default merge returns structured dirty_primary blocker.
    let blocked = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task1.id))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), StatusCode::CONFLICT);
    let blocked_json: Value = blocked.json().await.unwrap();
    assert_eq!(blocked_json["blocker"]["code"], "dirty_primary");
    assert_eq!(blocked_json["blocker"]["primary_branch"], "main");
    assert_eq!(blocked_json["blocker"]["total_files"], 2);
    let strategies: Vec<&str> = blocked_json["blocker"]["suggested_strategies"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert!(strategies.contains(&"stash_and_merge"));
    assert!(strategies.contains(&"commit_wip_and_merge"));

    // Safety guard: repo_in_progress refuses even stash_and_merge.
    let fake_merge_head = repo_dir.join(".git").join("MERGE_HEAD");
    std::fs::write(&fake_merge_head, "0000000000000000000000000000000000000000\n").unwrap();
    let in_prog = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task1.id))
        .json(&json!({ "strategy": "stash_and_merge" }))
        .send()
        .await
        .unwrap();
    assert_eq!(in_prog.status(), StatusCode::CONFLICT);
    let in_prog_json: Value = in_prog.json().await.unwrap();
    assert_eq!(in_prog_json["blocker"]["code"], "repo_in_progress");
    assert_eq!(in_prog_json["blocker"]["in_progress_op"], "merge");
    std::fs::remove_file(&fake_merge_head).unwrap();

    // Now run stash_and_merge: merges feature1.txt AND restores both dirty files.
    let stash_res = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task1.id))
        .json(&json!({ "strategy": "stash_and_merge" }))
        .send()
        .await
        .unwrap();
    assert_eq!(stash_res.status(), StatusCode::OK);
    let stash_json: Value = stash_res.json().await.unwrap();
    assert_eq!(stash_json["merge"]["merged"], true);
    assert_eq!(stash_json["merge"]["stashed_primary"], true);
    assert_eq!(stash_json["merge"]["stash_restored"], true);
    assert!(stash_json["merge"]["warning"].is_null());
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("feature1.txt")).unwrap(),
        "from wt1\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("local.txt")).unwrap(),
        "local modified wip\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("untracked_wip.txt")).unwrap(),
        "wip notes\n"
    );

    // --- 2. commit_wip_and_merge commits primary WIP then merges cleanly ---
    let wt2 = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("commit wip"),
    )
    .await
    .unwrap();
    std::fs::write(wt2.path.join("feature2.txt"), "from wt2\n").unwrap();

    let task2 = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Commit WIP Task".into(),
            goal: "Test commit_wip_and_merge".into(),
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

    let wip_res = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task2.id))
        .json(&json!({ "strategy": "commit_wip_and_merge" }))
        .send()
        .await
        .unwrap();
    assert_eq!(wip_res.status(), StatusCode::OK);
    let wip_json: Value = wip_res.json().await.unwrap();
    assert_eq!(wip_json["merge"]["merged"], true);
    assert!(wip_json["merge"]["wip_commit"].as_str().is_some());
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("feature2.txt")).unwrap(),
        "from wt2\n"
    );
    // Primary tree should now be completely clean after WIP commit + merge.
    assert!(git_sync(&repo_dir, &["status", "--porcelain"]).trim().is_empty());

    // --- 3. stash_and_merge when stash pop conflicts preserves stash@{0} and reports warning ---
    let wt3 = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("stash conflict"),
    )
    .await
    .unwrap();
    std::fs::write(wt3.path.join("shared.txt"), "wt3 version of shared\n").unwrap();
    // Dirty same line in primary so stash pop will conflict with the freshly merged shared.txt.
    std::fs::write(repo_dir.join("shared.txt"), "primary dirty version of shared\n").unwrap();

    let task3 = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Stash Pop Conflict Task".into(),
            goal: "Ensure stash is never dropped on pop conflict".into(),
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

    let pop_conflict = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task3.id))
        .json(&json!({ "strategy": "stash_and_merge" }))
        .send()
        .await
        .unwrap();
    assert_eq!(pop_conflict.status(), StatusCode::OK);
    let pop_json: Value = pop_conflict.json().await.unwrap();
    assert_eq!(pop_json["merge"]["merged"], true);
    assert_eq!(pop_json["merge"]["stashed_primary"], true);
    assert_eq!(pop_json["merge"]["stash_restored"], false);
    assert_eq!(pop_json["merge"]["stash_ref"], "stash@{0}");
    assert!(pop_json["merge"]["warning"]
        .as_str()
        .unwrap_or("")
        .contains("stash@{0}"));
    // Verify stash entry is preserved in git!
    assert!(
        !git_sync(&repo_dir, &["stash", "list"]).trim().is_empty(),
        "stash must remain intact when stash pop conflicts"
    );

    // Clean repo after pop-conflict test before testing merge conflict + rollback.
    git_sync(&repo_dir, &["checkout", "--theirs", "shared.txt"]);
    git_sync(&repo_dir, &["add", "shared.txt"]);
    git_sync(&repo_dir, &["reset", "--hard", "HEAD"]);
    git_sync(&repo_dir, &["stash", "drop"]);

    // --- 4. Merge conflict with dirty primary + stash_and_merge rolls back stash & offers rebase_in_thread ---
    let wt4 = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("conflict rollback"),
    )
    .await
    .unwrap();
    std::fs::write(wt4.path.join("shared.txt"), "wt4 conflicting content\n").unwrap();
    // Diverge main on shared.txt and commit it.
    std::fs::write(repo_dir.join("shared.txt"), "main diverged content\n").unwrap();
    git_sync(&repo_dir, &["add", "shared.txt"]);
    git_sync(&repo_dir, &["commit", "-m", "main diverged"]);
    // Also leave an unrelated dirty edit on main to test stash rollback!
    std::fs::write(repo_dir.join("local.txt"), "keep me after conflict rollback\n").unwrap();

    let task4 = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Conflict Rebase Task".into(),
            goal: "Test merge_conflict blocker and rebase_in_thread".into(),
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

    let conf_res = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task4.id))
        .json(&json!({ "strategy": "stash_and_merge" }))
        .send()
        .await
        .unwrap();
    assert_eq!(conf_res.status(), StatusCode::CONFLICT);
    let conf_json: Value = conf_res.json().await.unwrap();
    assert_eq!(conf_json["blocker"]["code"], "merge_conflict");
    assert_eq!(conf_json["blocker"]["suggested_strategies"], json!(["rebase_in_thread"]));
    assert!(wt4.path.is_dir(), "worktree must stay intact on conflict");
    // Verify stash was rolled back cleanly so local.txt dirty edit is still present!
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("local.txt")).unwrap(),
        "keep me after conflict rollback\n"
    );
    assert!(
        git_sync(&repo_dir, &["stash", "list"]).trim().is_empty(),
        "auto-stash should have been popped back on merge conflict rollback"
    );

    // Now trigger rebase_in_thread strategy and confirm it resumes the task with a rebase prompt.
    let rebase_res = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task4.id))
        .json(&json!({
            "strategy": "rebase_in_thread",
            "conflict_files": ["shared.txt"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(rebase_res.status(), StatusCode::OK);
    let rebase_json: Value = rebase_res.json().await.unwrap();
    assert_eq!(rebase_json["rebased_in_thread"], true);
    assert!(rebase_json["merge"].is_null());

    let msgs = store::list_task_messages(&state.db, &task4.id).unwrap();
    assert!(
        msgs.iter()
            .any(|m| m.role == "user" && m.content.contains("git rebase main") && m.content.contains("shared.txt")),
        "expected rebase_in_thread to send conflict resolution prompt: {msgs:?}"
    );

    // Stop the mock worker turn & clean up temp directories.
    state.orchestrator.stop_active_task(&task4.id).await;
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
async fn queued_auto_merge_for_running_threads_cancel_serialization_and_conflict_recovery() {
    let tmp = std::env::temp_dir().join(format!("roger-orch-queued-merge-{}", Uuid::new_v4()));
    let repo_dir = tmp.join("repo");
    let data_dir = tmp.join("data");
    std::fs::create_dir_all(&repo_dir).unwrap();
    std::fs::create_dir_all(&data_dir).unwrap();

    let git_sync = |dir: &std::path::Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("git must run");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).to_string()
    };

    git_sync(&repo_dir, &["init", "-b", "main"]);
    git_sync(&repo_dir, &["config", "user.email", "test@roger.local"]);
    git_sync(&repo_dir, &["config", "user.name", "Roger Test"]);
    std::fs::write(repo_dir.join("shared.txt"), "base line\n").unwrap();
    git_sync(&repo_dir, &["add", "."]);
    git_sync(&repo_dir, &["commit", "-m", "initial commit"]);

    let db = Database::open(&data_dir).unwrap();
    let agents = AgentRegistry::open(&data_dir).unwrap();
    let state = AppState::new_with_data_dir(db, agents, data_dir.clone(), 0);
    let proj = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "QueuedMergeRepo".into(),
            description: String::new(),
            path: Some(repo_dir.to_string_lossy().to_string()),
            github: None,
            color: "#5e6ad2".into(),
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

    let app = crate::build_app(state.clone(), std::sync::Arc::new(String::new()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();
    let mut bus_rx = state.orchestrator.subscribe();

    // --- 1. Clicking merge while a task is actively running queues (202) and auto-merges on completion ---
    let wt1 = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("auto merge one"),
    )
    .await
    .unwrap();
    std::fs::write(wt1.path.join("auto1.txt"), "hello from auto1\n").unwrap();

    let task1 = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Auto Merge One".into(),
            goal: "Queue merge while running".into(),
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

    let (run_id1, _cancel_rx1) = state.orchestrator.register_active_task(&task1.id).await;
    store::update_task(
        &state.db,
        &task1.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Running),
            ..Default::default()
        },
    )
    .unwrap();

    let q1 = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task1.id))
        .send()
        .await
        .unwrap();
    assert_eq!(q1.status(), StatusCode::ACCEPTED);
    let q1_body: Value = q1.json().await.unwrap();
    assert_eq!(q1_body["queued"], true);
    assert_eq!(q1_body["task"]["merge_queued"], true);
    assert_eq!(q1_body["task"]["merge_queued_strategy"], "default");
    assert!(q1_body["merge"].is_null());

    // Simulate turn finishing cleanly (like runner.rs at end of turn).
    assert_eq!(
        state.orchestrator.finish_active_task(&task1.id, &run_id1).await,
        super::super::bus::FinishTaskOutcome::Normal
    );
    store::update_task(
        &state.db,
        &task1.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            ..Default::default()
        },
    )
    .unwrap();
    super::super::merging::maybe_run_queued_merge(state.clone(), task1.id.clone()).await;

    let merged1 = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            if let Ok(OrchEvent::TaskMergeCompleted { task_id, merge, .. }) =
                bus_rx.recv().await
            {
                if task_id == task1.id {
                    break merge;
                }
            }
        }
    })
    .await
    .expect("expected TaskMergeCompleted after running thread finished");
    assert!(merged1.merged);
    assert!(merged1.cleaned_worktree);
    assert!(!wt1.path.exists());
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("auto1.txt")).unwrap(),
        "hello from auto1\n"
    );
    let task1_after = store::get_task(&state.db, &task1.id).unwrap().unwrap();
    assert!(!task1_after.merge_queued);
    assert!(task1_after.worktree_path.is_none());

    // --- 2. Cancel queued merge via DELETE /merge and POST /merge { cancel: true } ---
    let wt2 = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("cancel queued"),
    )
    .await
    .unwrap();
    std::fs::write(wt2.path.join("cancel_me.txt"), "do not auto merge\n").unwrap();

    let task2 = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Cancel Queued Merge".into(),
            goal: "Test cancelling queued merge".into(),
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

    let (run_id2, _cancel_rx2) = state.orchestrator.register_active_task(&task2.id).await;
    store::update_task(
        &state.db,
        &task2.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Running),
            ..Default::default()
        },
    )
    .unwrap();

    let q2 = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task2.id))
        .json(&json!({ "strategy": "stash_and_merge" }))
        .send()
        .await
        .unwrap();
    assert_eq!(q2.status(), StatusCode::ACCEPTED);
    let q2_body: Value = q2.json().await.unwrap();
    assert_eq!(q2_body["task"]["merge_queued_strategy"], "stash_and_merge");

    let del2 = client
        .delete(format!("{base}/api/orchestrator/tasks/{}/merge", task2.id))
        .send()
        .await
        .unwrap();
    assert_eq!(del2.status(), StatusCode::OK);
    let del2_body: Value = del2.json().await.unwrap();
    assert_eq!(del2_body["cancelled"], true);
    assert_eq!(del2_body["queued"], false);
    assert_eq!(del2_body["task"]["merge_queued"], false);

    // Re-queue and cancel via POST { cancel: true }.
    let q2b = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task2.id))
        .send()
        .await
        .unwrap();
    assert_eq!(q2b.status(), StatusCode::ACCEPTED);

    let cancel2b = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task2.id))
        .json(&json!({ "cancel": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(cancel2b.status(), StatusCode::OK);
    let cancel2b_body: Value = cancel2b.json().await.unwrap();
    assert_eq!(cancel2b_body["cancelled"], true);
    assert_eq!(cancel2b_body["task"]["merge_queued"], false);

    // Finishing task2 now must NOT auto-merge wt2.
    assert_eq!(
        state.orchestrator.finish_active_task(&task2.id, &run_id2).await,
        super::super::bus::FinishTaskOutcome::Normal
    );
    store::update_task(
        &state.db,
        &task2.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            ..Default::default()
        },
    )
    .unwrap();
    super::super::merging::maybe_run_queued_merge(state.clone(), task2.id.clone()).await;
    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    assert!(wt2.path.is_dir(), "cancelled queued merge must leave worktree intact");
    assert!(!repo_dir.join("cancel_me.txt").exists());

    // --- 3. Per-repo serialization: two completed tasks queued behind an active repo merge run cleanly one after another ---
    let wt3 = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("serial three"),
    )
    .await
    .unwrap();
    std::fs::write(wt3.path.join("serial3.txt"), "from three\n").unwrap();
    let task3 = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Serial Merge Three".into(),
            goal: "Serialize per repo".into(),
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
            ..Default::default()
        },
    )
    .unwrap();

    let wt4 = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("serial four"),
    )
    .await
    .unwrap();
    std::fs::write(wt4.path.join("serial4.txt"), "from four\n").unwrap();
    let task4 = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Serial Merge Four".into(),
            goal: "Serialize per repo".into(),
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

    // Simulate another merge currently holding the repo lock.
    let canonical_repo = std::fs::canonicalize(&repo_dir)
        .unwrap()
        .to_string_lossy()
        .to_string();
    let repo_lock = state.orchestrator.repo_merge_lock_for(&canonical_repo).await;
    let held_guard = repo_lock.lock_owned().await;

    let q3 = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task3.id))
        .send()
        .await
        .unwrap();
    assert_eq!(q3.status(), StatusCode::ACCEPTED);
    let q4 = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task4.id))
        .send()
        .await
        .unwrap();
    assert_eq!(q4.status(), StatusCode::ACCEPTED);

    // Release the lock: both queued merges should run sequentially without git lock collisions.
    drop(held_guard);
    let mut completed_serial: HashSet<String> = HashSet::new();
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        while completed_serial.len() < 2 {
            if let Ok(OrchEvent::TaskMergeCompleted { task_id, merge, .. }) =
                bus_rx.recv().await
            {
                if task_id == task3.id || task_id == task4.id {
                    assert!(merge.merged);
                    completed_serial.insert(task_id);
                }
            }
        }
    })
    .await
    .expect("both serialized repo merges should complete cleanly");
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("serial3.txt")).unwrap(),
        "from three\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("serial4.txt")).unwrap(),
        "from four\n"
    );

    // --- 4. Conflict during queued auto-merge pauses, clears queue flag, and emits TaskMergeBlocked ---
    let wt5 = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("conflict queued"),
    )
    .await
    .unwrap();
    std::fs::write(wt5.path.join("shared.txt"), "branch 5 change\n").unwrap();
    git_sync(&wt5.path, &["add", "shared.txt"]);
    git_sync(&wt5.path, &["commit", "-m", "branch 5 edit"]);

    // Diverge main on the exact same line so auto-merge hits a conflict.
    std::fs::write(repo_dir.join("shared.txt"), "main divergent change\n").unwrap();
    git_sync(&repo_dir, &["add", "shared.txt"]);
    git_sync(&repo_dir, &["commit", "-m", "main divergent edit"]);

    let task5 = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Conflict Queued Merge".into(),
            goal: "Test conflict pauses cleanly".into(),
            project_id: Some(proj.id.clone()),
            branch: Some(wt5.branch.clone()),
            base_branch: Some("main".into()),
            worktree_path: Some(wt5.path.to_string_lossy().to_string()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();

    let (run_id5, _cancel_rx5) = state.orchestrator.register_active_task(&task5.id).await;
    store::update_task(
        &state.db,
        &task5.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Running),
            ..Default::default()
        },
    )
    .unwrap();

    let q5 = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task5.id))
        .send()
        .await
        .unwrap();
    assert_eq!(q5.status(), StatusCode::ACCEPTED);

    assert_eq!(
        state.orchestrator.finish_active_task(&task5.id, &run_id5).await,
        super::super::bus::FinishTaskOutcome::Normal
    );
    store::update_task(
        &state.db,
        &task5.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            ..Default::default()
        },
    )
    .unwrap();
    super::super::merging::maybe_run_queued_merge(state.clone(), task5.id.clone()).await;

    let blocked5 = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            if let Ok(OrchEvent::TaskMergeBlocked {
                task_id, blocker, ..
            }) = bus_rx.recv().await
            {
                if task_id == task5.id {
                    break blocker;
                }
            }
        }
    })
    .await
    .expect("expected TaskMergeBlocked on git conflict")
    .expect("expected structured MergeBlockerInfo");
    assert_eq!(
        blocked5.code,
        crate::workspace::git_diff::MergeBlockerCode::MergeConflict
    );
    assert!(blocked5
        .suggested_strategies
        .iter()
        .any(|s| s == "rebase_in_thread"));
    let task5_after = store::get_task(&state.db, &task5.id).unwrap().unwrap();
    assert!(!task5_after.merge_queued);
    assert!(wt5.path.is_dir(), "worktree must remain intact on conflict");
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("shared.txt")).unwrap(),
        "main divergent change\n"
    );

    // --- 5. Safety: pending decision blocks merge and cancelling a task clears merge_queued ---
    let _dec = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task5.id.clone(),
            title: "Confirm conflict strategy".into(),
            question: "How to proceed?".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let blocked_dec = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task5.id))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked_dec.status(), StatusCode::CONFLICT);

    // Cancel clears merge_queued.
    let (_run_id_c, _cancel_rx_c) = state.orchestrator.register_active_task(&task2.id).await;
    store::update_task(
        &state.db,
        &task2.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Running),
            merge_queued: Some(true),
            merge_queued_strategy: Some(Some("default".into())),
            ..Default::default()
        },
    )
    .unwrap();
    let cancelled = super::super::task_lifecycle::cancel_task_impl(&state, &task2.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cancelled.status, OrchTaskStatus::Cancelled);
    assert!(!cancelled.merge_queued);
    assert!(cancelled.merge_queued_strategy.is_none());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn detached_merge_survives_client_disconnect_and_persists_closure() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let repo_dir = tmp.join("repo-disconnect");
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
    std::fs::write(repo_dir.join("base.txt"), "base content\n").unwrap();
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

    let wt = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("disconnect safe merge"),
    )
    .await
    .unwrap();
    std::fs::write(wt.path.join("shipped.txt"), "survived reload!\n").unwrap();
    git_sync(&wt.path, &["add", "shipped.txt"]);
    git_sync(&wt.path, &["commit", "-m", "add shipped file"]);

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Disconnect-safe merge".into(),
            goal: "Ensure merge finishes when Vite reloads renderer".into(),
            project_id: Some(proj.id.clone()),
            branch: Some(wt.branch.clone()),
            base_branch: Some("main".into()),
            worktree_path: Some(wt.path.to_string_lossy().to_string()),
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
            status: Some(OrchTaskStatus::Completed),
            ..Default::default()
        },
    )
    .unwrap();

    let mut bus_rx = state.orchestrator.subscribe();

    // Send a raw HTTP POST /merge and immediately drop the TCP socket to simulate
    // Vite forcing a full page reload mid-request.
    let addr_str = base.trim_start_matches("http://");
    {
        use tokio::io::AsyncWriteExt;
        let mut stream = tokio::net::TcpStream::connect(addr_str).await.unwrap();
        let req = format!(
            "POST /api/orchestrator/tasks/{}/merge HTTP/1.1\r\nHost: {addr_str}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            task.id
        );
        stream.write_all(req.as_bytes()).await.unwrap();
        stream.flush().await.unwrap();
        // Brief yield so the server accepts and enters the handler, then drop immediately.
        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
        drop(stream);
    }

    // Detached merge task MUST complete: emit TaskMergeCompleted, land on main,
    // delete worktree & branch, and persist merged_at + acknowledged_at in SQLite.
    // Only catches a hang: the merge's many git calls take about 5s while the whole suite runs.
    let merge_ev = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            if let Ok(OrchEvent::TaskMergeCompleted { task_id, merge, .. }) =
                bus_rx.recv().await
            {
                if task_id == task.id {
                    break merge;
                }
            }
        }
    })
    .await
    .expect("detached merge should complete and emit TaskMergeCompleted despite client disconnect");

    assert!(merge_ev.merged);
    assert!(merge_ev.cleaned_worktree);
    assert!(!wt.path.exists(), "worktree should be removed");
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("shipped.txt")).unwrap(),
        "survived reload!\n"
    );

    let after = store::get_task(&state.db, &task.id).unwrap().unwrap();
    assert!(after.worktree_path.is_none());
    assert!(!after.merge_in_progress);
    assert!(after.merged_at.is_some());
    assert!(after.acknowledged_at.is_some());

    // Idempotent retry on an already-merged task returns 200 OK instead of an error.
    let retry = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task.id))
        .send()
        .await
        .unwrap();
    assert_eq!(retry.status(), StatusCode::OK);
    let retry_json: Value = retry.json().await.unwrap();
    assert_eq!(retry_json["merge"]["merged"], true);
    assert_eq!(retry_json["merge"]["noop"], true);

    // POST /accept persists acknowledged_at cleanly.
    let accept_task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Clean accept task".into(),
            goal: "Check acknowledged_at".into(),
            project_id: Some(proj.id.clone()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &accept_task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            ..Default::default()
        },
    )
    .unwrap();
    let acc_resp = client
        .post(format!("{base}/api/orchestrator/tasks/{}/accept", accept_task.id))
        .send()
        .await
        .unwrap();
    assert_eq!(acc_resp.status(), StatusCode::OK);
    let acc_after = store::get_task(&state.db, &accept_task.id).unwrap().unwrap();
    assert!(acc_after.acknowledged_at.is_some());

    // Sending a follow-up turn clears merged_at / acknowledged_at so the new result can be reviewed.
    let send_resp = client
        .post(format!("{base}/api/orchestrator/tasks/{}/send", task.id))
        .json(&json!({ "content": "One more small tweak" }))
        .send()
        .await
        .unwrap();
    assert_eq!(send_resp.status(), StatusCode::OK);
    let resumed: OrchTask = send_resp.json().await.unwrap();
    assert!(resumed.merged_at.is_none());
    assert!(resumed.acknowledged_at.is_none());

    // prepare_dev_reload waits for active merges to finish before returning.
    assert!(state.orchestrator.try_claim_active_merge("otask_active_merge").await);
    let state_release = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
        state_release
            .orchestrator
            .release_active_merge("otask_active_merge")
            .await;
    });
    let started = std::time::Instant::now();
    let prep_resp = client
        .post(format!("{base}/api/dev/prepare-reload"))
        .send()
        .await
        .unwrap();
    assert_eq!(prep_resp.status(), StatusCode::OK);
    assert!(
        started.elapsed() >= std::time::Duration::from_millis(100),
        "prepare_dev_reload should wait until active merge releases"
    );
    assert!(!state.orchestrator.has_active_merges().await);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn merge_syncs_and_pushes_to_origin_handles_divergence_and_retry() {
    use std::os::unix::fs::PermissionsExt;

    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let git_sync = |dir: &std::path::Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("git should run");
        assert!(
            out.status.success(),
            "git {:?} in {} failed: {}",
            args,
            dir.display(),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };

    let init_bare_and_clone = |name: &str| {
        let bare_dir = tmp.join(format!("{name}-origin.git"));
        let repo_dir = tmp.join(format!("{name}-repo"));
        let other_dir = tmp.join(format!("{name}-other"));
        std::fs::create_dir_all(&bare_dir).unwrap();
        std::fs::create_dir_all(&repo_dir).unwrap();
        git_sync(&bare_dir, &["init", "--bare", "-b", "main"]);
        git_sync(&repo_dir, &["init", "-b", "main"]);
        git_sync(&repo_dir, &["config", "user.name", "Test"]);
        git_sync(&repo_dir, &["config", "user.email", "test@example.com"]);
        git_sync(
            &repo_dir,
            &["remote", "add", "origin", &bare_dir.to_string_lossy()],
        );
        std::fs::write(repo_dir.join("base.txt"), "initial\n").unwrap();
        git_sync(&repo_dir, &["add", "."]);
        git_sync(&repo_dir, &["commit", "-m", "initial"]);
        git_sync(&repo_dir, &["push", "-u", "origin", "main"]);

        git_sync(
            &tmp,
            &[
                "clone",
                &bare_dir.to_string_lossy(),
                &other_dir.to_string_lossy(),
            ],
        );
        git_sync(&other_dir, &["config", "user.name", "Other"]);
        git_sync(&other_dir, &["config", "user.email", "other@example.com"]);
        (bare_dir, repo_dir, other_dir)
    };

    let create_completed_wt_task =
        |state: &AppState,
         proj: &crate::models::Project,
         repo_dir: &std::path::Path,
         title: &str,
         filename: &str,
         content: &str| {
            let state = state.clone();
            let proj_id = proj.id.clone();
            let proj_name = proj.name.clone();
            let repo_dir = repo_dir.to_path_buf();
            let title = title.to_string();
            let filename = filename.to_string();
            let content = content.to_string();
            async move {
                let wt = crate::workspace::git_diff::create_git_worktree(
                    &repo_dir,
                    &state.db.worktrees_dir,
                    &proj_name,
                    Some("main"),
                    Some(&title),
                )
                .await
                .unwrap();
                std::fs::write(wt.path.join(&filename), &content).unwrap();
                let add_out = std::process::Command::new("git")
                    .args(["add", &filename])
                    .current_dir(&wt.path)
                    .output()
                    .unwrap();
                assert!(add_out.status.success());
                let c_out = std::process::Command::new("git")
                    .args(["commit", "-m", &title])
                    .current_dir(&wt.path)
                    .output()
                    .unwrap();
                assert!(c_out.status.success());
                let task = store::create_task(
                    &state.db,
                    CreateOrchTaskParams {
                        title,
                        goal: "sync origin test".into(),
                        project_id: Some(proj_id),
                        branch: Some(wt.branch),
                        base_branch: Some("main".into()),
                        worktree_path: Some(wt.path.to_string_lossy().to_string()),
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
                        status: Some(OrchTaskStatus::Completed),
                        ..Default::default()
                    },
                )
                .unwrap()
                .unwrap()
            }
        };

    // 1. Happy path: merge updates both local main and origin/main.
    let (bare1, repo1, other1) = init_bare_and_clone("happy");
    let proj1 = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "happy-repo".into(),
            description: String::new(),
            path: Some(repo1.to_string_lossy().to_string()),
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
    assert!(proj1.auto_push_on_merge);
    let t1 =
        create_completed_wt_task(&state, &proj1, &repo1, "Happy feature", "happy.txt", "ok\n")
            .await;
    let r1 = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", t1.id))
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), StatusCode::OK);
    let j1: Value = r1.json().await.unwrap();
    assert_eq!(j1["merge"]["pushed_to_origin"], true);
    assert_eq!(j1["merge"]["remote_name"], "origin");
    assert!(j1["merge"]["push_error"].is_null());
    assert_eq!(
        git_sync(&repo1, &["rev-parse", "main"]),
        git_sync(&bare1, &["rev-parse", "main"])
    );
    let t1_after = store::get_task(&state.db, &t1.id).unwrap().unwrap();
    assert!(t1_after.merged_at.is_some());
    assert!(t1_after.acknowledged_at.is_some());
    assert!(t1_after.merge_push_error.is_none());

    // 2. Remote ahead before merge: fast-forwards local main cleanly, merges, and pushes.
    git_sync(&other1, &["pull", "--ff-only", "origin", "main"]);
    std::fs::write(other1.join("remote_ahead.txt"), "from origin\n").unwrap();
    git_sync(&other1, &["add", "remote_ahead.txt"]);
    git_sync(&other1, &["commit", "-m", "remote ahead commit"]);
    git_sync(&other1, &["push", "origin", "main"]);

    let t2 =
        create_completed_wt_task(&state, &proj1, &repo1, "After remote", "after.txt", "yay\n")
            .await;
    let r2 = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", t2.id))
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), StatusCode::OK);
    let j2: Value = r2.json().await.unwrap();
    assert_eq!(j2["merge"]["synced_from_origin"], true);
    assert_eq!(j2["merge"]["pushed_to_origin"], true);
    assert!(repo1.join("remote_ahead.txt").exists());
    assert!(repo1.join("after.txt").exists());
    assert_eq!(
        git_sync(&repo1, &["rev-parse", "main"]),
        git_sync(&bare1, &["rev-parse", "main"])
    );

    // 3. Diverged remote before merge: pauses with remote_diverged blocker and never force-pushes.
    let (bare3, repo3, other3) = init_bare_and_clone("diverged");
    let proj3 = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "diverged-repo".into(),
            description: String::new(),
            path: Some(repo3.to_string_lossy().to_string()),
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
    let t3 = create_completed_wt_task(
        &state,
        &proj3,
        &repo3,
        "Diverged task",
        "div_wt.txt",
        "wt\n",
    )
    .await;
    std::fs::write(repo3.join("local_only.txt"), "local\n").unwrap();
    git_sync(&repo3, &["add", "local_only.txt"]);
    git_sync(&repo3, &["commit", "-m", "local divergence"]);

    std::fs::write(other3.join("remote_only.txt"), "remote\n").unwrap();
    git_sync(&other3, &["add", "remote_only.txt"]);
    git_sync(&other3, &["commit", "-m", "remote divergence"]);
    git_sync(&other3, &["push", "origin", "main"]);
    let origin_before = git_sync(&bare3, &["rev-parse", "main"]);

    // Switch primary checkout to a side branch first to confirm it is restored on pause.
    git_sync(&repo3, &["checkout", "-b", "side-branch"]);
    let r3 = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", t3.id))
        .send()
        .await
        .unwrap();
    assert_eq!(r3.status(), StatusCode::CONFLICT);
    let j3: Value = r3.json().await.unwrap();
    assert_eq!(j3["blocker"]["code"], "remote_diverged");
    assert_eq!(git_sync(&bare3, &["rev-parse", "main"]), origin_before);
    assert_eq!(git_sync(&repo3, &["branch", "--show-current"]), "side-branch");
    let t3_after = store::get_task(&state.db, &t3.id).unwrap().unwrap();
    assert!(t3_after.worktree_path.is_some());

    // 4. Push failure via pre-receive hook -> keeps card open with merge_push_error,
    //    then Retry push succeeds cleanly; also verify POST /accept dismisses a push warning.
    let (bare4, repo4, _other4) = init_bare_and_clone("hook");
    let hook_path = bare4.join("hooks").join("pre-receive");
    std::fs::write(&hook_path, "#!/bin/sh\necho \"branch protected\" >&2\nexit 1\n").unwrap();
    let mut perms = std::fs::metadata(&hook_path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&hook_path, perms).unwrap();

    let proj4 = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "hook-repo".into(),
            description: String::new(),
            path: Some(repo4.to_string_lossy().to_string()),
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
    let t4 = create_completed_wt_task(
        &state,
        &proj4,
        &repo4,
        "Hook blocked",
        "hooked.txt",
        "local ok\n",
    )
    .await;
    let r4 = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", t4.id))
        .send()
        .await
        .unwrap();
    assert_eq!(r4.status(), StatusCode::OK);
    let j4: Value = r4.json().await.unwrap();
    assert_eq!(j4["merge"]["merged"], true);
    assert_eq!(j4["merge"]["pushed_to_origin"], false);
    assert!(j4["merge"]["push_error"]
        .as_str()
        .unwrap_or("")
        .contains("branch protected"));
    assert!(repo4.join("hooked.txt").exists());
    assert_ne!(
        git_sync(&repo4, &["rev-parse", "main"]),
        git_sync(&bare4, &["rev-parse", "main"])
    );
    let t4_failed = store::get_task(&state.db, &t4.id).unwrap().unwrap();
    assert!(t4_failed.merged_at.is_some());
    assert!(t4_failed.acknowledged_at.is_none());
    assert!(t4_failed
        .merge_push_error
        .as_deref()
        .unwrap_or("")
        .contains("branch protected"));

    // Remove hook and retry push -> pushes cleanly, clears error, sets acknowledged_at.
    std::fs::remove_file(&hook_path).unwrap();
    let r4_retry = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", t4.id))
        .json(&json!({ "strategy": "retry_push" }))
        .send()
        .await
        .unwrap();
    assert_eq!(r4_retry.status(), StatusCode::OK);
    let j4_retry: Value = r4_retry.json().await.unwrap();
    assert_eq!(j4_retry["merge"]["pushed_to_origin"], true);
    assert!(j4_retry["merge"]["push_error"].is_null());
    assert_eq!(
        git_sync(&repo4, &["rev-parse", "main"]),
        git_sync(&bare4, &["rev-parse", "main"])
    );
    let t4_done = store::get_task(&state.db, &t4.id).unwrap().unwrap();
    assert!(t4_done.merge_push_error.is_none());
    assert!(t4_done.acknowledged_at.is_some());

    // Dismiss via POST /accept clears merge_push_error and sets acknowledged_at.
    let t4_dismiss = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Dismiss push warning".into(),
            goal: "Check dismiss".into(),
            project_id: Some(proj4.id.clone()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &t4_dismiss.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            merged_at: Some(Some(store::now_rfc3339())),
            merge_push_error: Some(Some("previous push failed".into())),
            ..Default::default()
        },
    )
    .unwrap();
    let r_acc = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/accept",
            t4_dismiss.id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(r_acc.status(), StatusCode::OK);
    let t4_dismissed = store::get_task(&state.db, &t4_dismiss.id).unwrap().unwrap();
    assert!(t4_dismissed.merge_push_error.is_none());
    assert!(t4_dismissed.acknowledged_at.is_some());

    // 5. Local-only repo (no origin) and auto_push_on_merge=false both skip push cleanly.
    let local_repo = tmp.join("local-only-repo");
    std::fs::create_dir_all(&local_repo).unwrap();
    git_sync(&local_repo, &["init", "-b", "main"]);
    git_sync(&local_repo, &["config", "user.name", "Test"]);
    git_sync(&local_repo, &["config", "user.email", "test@example.com"]);
    std::fs::write(local_repo.join("base.txt"), "local\n").unwrap();
    git_sync(&local_repo, &["add", "."]);
    git_sync(&local_repo, &["commit", "-m", "init"]);
    let proj_local = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "local-only".into(),
            description: String::new(),
            path: Some(local_repo.to_string_lossy().to_string()),
            github: None,
            color: String::new(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(true),
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();
    let t5 = create_completed_wt_task(
        &state,
        &proj_local,
        &local_repo,
        "Local only change",
        "local.txt",
        "hi\n",
    )
    .await;
    let r5 = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", t5.id))
        .send()
        .await
        .unwrap();
    assert_eq!(r5.status(), StatusCode::OK);
    let j5: Value = r5.json().await.unwrap();
    assert_eq!(j5["merge"]["pushed_to_origin"], false);
    assert!(j5["merge"]["push_error"].is_null());

    let (bare6, repo6, _other6) = init_bare_and_clone("optout");
    let origin6_before = git_sync(&bare6, &["rev-parse", "main"]);
    let proj_optout = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "optout-repo".into(),
            description: String::new(),
            path: Some(repo6.to_string_lossy().to_string()),
            github: None,
            color: String::new(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(false),
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();
    let t6 = create_completed_wt_task(
        &state,
        &proj_optout,
        &repo6,
        "Opt out change",
        "optout.txt",
        "stay local\n",
    )
    .await;
    let r6 = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", t6.id))
        .send()
        .await
        .unwrap();
    assert_eq!(r6.status(), StatusCode::OK);
    let j6: Value = r6.json().await.unwrap();
    assert_eq!(j6["merge"]["merged"], true);
    assert_eq!(j6["merge"]["pushed_to_origin"], false);
    assert!(j6["merge"]["push_error"].is_null());
    assert_eq!(git_sync(&bare6, &["rev-parse", "main"]), origin6_before);
    assert!(repo6.join("optout.txt").exists());

    let _ = std::fs::remove_dir_all(&tmp);
}

