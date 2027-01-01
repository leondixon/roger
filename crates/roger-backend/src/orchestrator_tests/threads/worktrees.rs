use super::fixtures::{spawn_test_server, git_sync, init_temp_git_repo, post_json};
use super::super::*;
use super::super::store::{self, CreateOrchArtifactParams, CreateOrchDecisionParams, CreateOrchTaskParams};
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
async fn worktree_diff_isolation_merge_conflict_guard_and_discard_cleanup() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let repo_dir = tmp.join("repo");
    init_temp_git_repo(&repo_dir);

    let proj = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "demo-repo".into(),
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

    // 1. Create a worktree task and make BOTH a committed change and an untracked file.
    let wt1 = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("feature one"),
    )
    .await
    .unwrap();

    std::fs::write(wt1.path.join("shared.txt"), "base line\ncommitted from wt1\n").unwrap();
    git_sync(&wt1.path, &["add", "shared.txt"]);
    git_sync(&wt1.path, &["commit", "-m", "wt1 committed edit"]);
    std::fs::write(wt1.path.join("notes_wt1.txt"), "untracked line\n").unwrap();

    // Dirty main with an unrelated file to verify worktree diff stays 100% isolated.
    std::fs::write(repo_dir.join("dirty_on_main.txt"), "unrelated\n").unwrap();

    let task1 = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Feature One".into(),
            goal: "Ship feature one".into(),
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

    // Diff endpoint must show BOTH committed shared.txt and untracked notes_wt1.txt,
    // and must NOT include dirty_on_main.txt.
    let diff1: crate::models::GitDiffResponse = client
        .get(format!("{base}/api/orchestrator/tasks/{}/diff", task1.id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(diff1.available);
    let paths: HashSet<&str> = diff1.files.iter().map(|f| f.path.as_str()).collect();
    assert!(paths.contains("shared.txt"), "expected committed file in diff: {paths:?}");
    assert!(paths.contains("notes_wt1.txt"), "expected untracked file in diff: {paths:?}");
    assert!(!paths.contains("dirty_on_main.txt"), "dirty main leaked into worktree diff");
    assert!(diff1.raw_diff.contains("committed from wt1"));
    assert!(diff1.raw_diff.contains("untracked line"));

    // Merge must fail with 409 Conflict while main is dirty, keeping worktree intact.
    let dirty_merge = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task1.id))
        .send()
        .await
        .unwrap();
    assert_eq!(dirty_merge.status(), StatusCode::CONFLICT);
    assert!(wt1.path.is_dir(), "worktree should remain intact on dirty-main conflict");

    // Clean main and retry merge: should auto-commit notes_wt1.txt, merge into main, and remove worktree.
    std::fs::remove_file(repo_dir.join("dirty_on_main.txt")).unwrap();
    let merge_ok = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task1.id))
        .send()
        .await
        .unwrap();
    assert_eq!(merge_ok.status(), StatusCode::OK);
    let merge_body: Value = merge_ok.json().await.unwrap();
    assert_eq!(merge_body["merge"]["merged"], true);
    assert_eq!(merge_body["merge"]["auto_committed"], true);
    assert_eq!(merge_body["merge"]["cleaned_worktree"], true);
    assert!(merge_body["task"]["worktree_path"].is_null());
    assert!(!wt1.path.exists(), "worktree directory should be removed after merge");
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("notes_wt1.txt")).unwrap(),
        "untracked line\n"
    );
    assert!(std::fs::read_to_string(repo_dir.join("shared.txt"))
        .unwrap()
        .contains("committed from wt1"));

    // 2. Conflicting merge must abort cleanly (leaving main pristine) and keep worktree intact.
    let wt2 = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("conflicting edit"),
    )
    .await
    .unwrap();
    std::fs::write(wt2.path.join("shared.txt"), "wt2 conflict version\n").unwrap();
    std::fs::write(repo_dir.join("shared.txt"), "main conflicting version\n").unwrap();
    git_sync(&repo_dir, &["add", "shared.txt"]);
    git_sync(&repo_dir, &["commit", "-m", "main divergent edit"]);

    let task2 = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Conflicting Task".into(),
            goal: "Test conflict handling".into(),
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

    let conflict_resp = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task2.id))
        .send()
        .await
        .unwrap();
    assert_eq!(conflict_resp.status(), StatusCode::CONFLICT);
    let conflict_json: Value = conflict_resp.json().await.unwrap();
    assert!(
        conflict_json["error"]
            .as_str()
            .unwrap_or("")
            .contains("shared.txt"),
        "conflict error should list conflicting file: {conflict_json}"
    );
    assert!(wt2.path.is_dir(), "worktree must be kept on merge conflict");
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("shared.txt")).unwrap(),
        "main conflicting version\n"
    );

    let del_resp: Value = client
        .delete(format!("{base}/api/orchestrator/tasks/{}", task2.id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(del_resp["deleted"], true);
    assert_eq!(del_resp["cleaned_worktree"], true);
    assert!(!wt2.path.exists(), "worktree directory should be deleted on Discard");

    let branch_check = std::process::Command::new("git")
        .args(["show-ref", "--verify", "--quiet", &format!("refs/heads/{}", wt2.branch)])
        .current_dir(&repo_dir)
        .status()
        .unwrap();
    assert!(!branch_check.success(), "roger/* branch should be deleted on Discard");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn no_diff_worktree_accept_cleans_worktree_even_with_dirty_main_and_rejects_modified_worktree() {
    let tmp = std::env::temp_dir().join(format!("roger-orch-nodiff-{}", Uuid::new_v4()));
    let repo_dir = tmp.join("repo");
    std::fs::create_dir_all(&repo_dir).unwrap();

    let git_sync = |dir: &std::path::Path, args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .expect("git command should execute");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };

    git_sync(&repo_dir, &["init", "-b", "main"]);
    git_sync(&repo_dir, &["config", "user.email", "test@roger.dev"]);
    git_sync(&repo_dir, &["config", "user.name", "Roger Test"]);
    std::fs::write(repo_dir.join("README.md"), "# Base\n").unwrap();
    git_sync(&repo_dir, &["add", "."]);
    git_sync(&repo_dir, &["commit", "-m", "init"]);

    let db = Database::open(&tmp).unwrap();
    let agents = AgentRegistry::open(&tmp).unwrap();
    let state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);
    let app = crate::test_app::build_app(state.clone(), std::sync::Arc::new(String::new()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();

    let proj = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "Test Repo".into(),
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

    // Dirty main checkout with local WIP changes to prove Accept/no-op cleanup never touches it.
    std::fs::write(repo_dir.join("local_wip.txt"), "keep my local work\n").unwrap();

    // 1. Clean untouched worktree task + artifact (like a staging test run).
    let wt_clean = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("connext test email"),
    )
    .await
    .unwrap();

    let clean_task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Run Connext test email".into(),
            goal: "Submit staging test email".into(),
            project_id: Some(proj.id.clone()),
            branch: Some(wt_clean.branch.clone()),
            base_branch: Some("main".into()),
            worktree_path: Some(wt_clean.path.to_string_lossy().to_string()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &clean_task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            latest_summary: Some("Submitted test email with HTTP 200.".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let log_art = store::create_artifact(
        &state.db,
        CreateOrchArtifactParams {
            task_id: clean_task.id.clone(),
            decision_id: None,
            kind: "doc".into(),
            title: "Response Log".into(),
            path: None,
            content: Some("HTTP 200 OK".into()),
            metadata: None,
        },
    )
    .unwrap();

    let clean_diff: crate::models::GitDiffResponse = client
        .get(format!("{base}/api/orchestrator/tasks/{}/diff", clean_task.id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(clean_diff.available);
    assert!(clean_diff.files.is_empty());
    assert_eq!(clean_diff.commits_ahead, 0);

    let accept_resp = client
        .post(format!("{base}/api/orchestrator/tasks/{}/accept", clean_task.id))
        .send()
        .await
        .unwrap();
    assert_eq!(accept_resp.status(), StatusCode::OK);
    let accept_json: Value = accept_resp.json().await.unwrap();
    assert_eq!(accept_json["cleaned_worktree"], true);
    assert!(accept_json["task"]["worktree_path"].is_null());
    assert_eq!(accept_json["task"]["status"], "completed");
    assert!(!wt_clean.path.exists(), "empty worktree should be removed on Accept");

    // Task and its artifact remain preserved for History, and primary checkout WIP is untouched.
    assert!(store::get_task(&state.db, &clean_task.id).unwrap().is_some());
    assert!(store::get_artifact(&state.db, &log_art.id).unwrap().is_some());
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("local_wip.txt")).unwrap(),
        "keep my local work\n"
    );

    // 2. Modified worktree must be rejected by Accept with 409 Conflict, keeping worktree intact.
    let wt_dirty = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("dirty edit"),
    )
    .await
    .unwrap();
    std::fs::write(wt_dirty.path.join("draft.txt"), "new edit\n").unwrap();
    let dirty_task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Dirty Task".into(),
            goal: "Has uncommitted edits".into(),
            project_id: Some(proj.id.clone()),
            branch: Some(wt_dirty.branch.clone()),
            base_branch: Some("main".into()),
            worktree_path: Some(wt_dirty.path.to_string_lossy().to_string()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let reject_dirty = client
        .post(format!("{base}/api/orchestrator/tasks/{}/accept", dirty_task.id))
        .send()
        .await
        .unwrap();
    assert_eq!(reject_dirty.status(), StatusCode::CONFLICT);
    assert!(wt_dirty.path.is_dir(), "worktree with edits must never be deleted by Accept");

    // 3. Worktree with an empty commit ahead of main reports commits_ahead=1 and is rejected by Accept.
    let wt_empty_commit = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("empty commit"),
    )
    .await
    .unwrap();
    git_sync(&wt_empty_commit.path, &["commit", "--allow-empty", "-m", "empty marker"]);
    let empty_commit_task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Empty Commit Task".into(),
            goal: "Has empty commit".into(),
            project_id: Some(proj.id.clone()),
            branch: Some(wt_empty_commit.branch.clone()),
            base_branch: Some("main".into()),
            worktree_path: Some(wt_empty_commit.path.to_string_lossy().to_string()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let empty_commit_diff: crate::models::GitDiffResponse = client
        .get(format!("{base}/api/orchestrator/tasks/{}/diff", empty_commit_task.id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(empty_commit_diff.available);
    assert!(empty_commit_diff.files.is_empty());
    assert_eq!(empty_commit_diff.commits_ahead, 1);

    let reject_empty_commit = client
        .post(format!("{base}/api/orchestrator/tasks/{}/accept", empty_commit_task.id))
        .send()
        .await
        .unwrap();
    assert_eq!(reject_empty_commit.status(), StatusCode::CONFLICT);
    assert!(wt_empty_commit.path.is_dir());

    // 4. Merge fast-path on a clean untouched worktree succeeds as noop even while main is dirty.
    let wt_noop = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("noop merge"),
    )
    .await
    .unwrap();
    let noop_task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Noop Merge Task".into(),
            goal: "Verify dirty main does not block noop cleanup".into(),
            project_id: Some(proj.id.clone()),
            branch: Some(wt_noop.branch.clone()),
            base_branch: Some("main".into()),
            worktree_path: Some(wt_noop.path.to_string_lossy().to_string()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let noop_merge = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", noop_task.id))
        .send()
        .await
        .unwrap();
    assert_eq!(noop_merge.status(), StatusCode::OK);
    let noop_json: Value = noop_merge.json().await.unwrap();
    assert_eq!(noop_json["merge"]["noop"], true);
    assert_eq!(noop_json["merge"]["cleaned_worktree"], true);
    assert!(!wt_noop.path.exists());
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("local_wip.txt")).unwrap(),
        "keep my local work\n"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn promote_task_worktree_in_place_is_idempotent_emits_event_and_errors_cleanly() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let repo_dir = tmp.join("repo");
    init_temp_git_repo(&repo_dir);

    let proj = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "avatar-repo".into(),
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

    // 1. Non-worktree task promotes in-place, persists fields, and emits TaskUpdated.
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Roger Avatar Prototype".into(),
            goal: "Prototype then build avatar".into(),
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
    assert!(task.worktree_path.is_none());

    let mut bus_rx = state.orchestrator.subscribe();
    let promoted = super::super::runner::promote_task_worktree(
        &state,
        &task.id,
        None,
        Some("roger avatar factory"),
    )
    .await
    .expect("promote non-worktree task");

    assert!(promoted.promoted);
    assert_eq!(promoted.task.id, task.id);
    let wt_path = promoted
        .task
        .worktree_path
        .as_deref()
        .expect("worktree_path should be set");
    assert!(std::path::Path::new(wt_path).is_dir());
    let wt_branch = promoted
        .task
        .branch
        .as_deref()
        .expect("branch should be set");
    assert!(
        wt_branch.starts_with("roger/roger-avatar-factory-"),
        "unexpected branch: {wt_branch}"
    );
    assert_eq!(promoted.task.base_branch.as_deref(), Some("main"));

    // Verify persisted in SQLite.
    let reloaded = store::get_task(&state.db, &task.id).unwrap().unwrap();
    assert_eq!(reloaded.worktree_path.as_deref(), Some(wt_path));
    assert_eq!(reloaded.branch.as_deref(), Some(wt_branch));
    assert_eq!(reloaded.base_branch.as_deref(), Some("main"));

    // Verify TaskUpdated event was emitted.
    let saw_update = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while let Ok(ev) = bus_rx.recv().await {
            if let OrchEvent::TaskUpdated { task: updated } = ev {
                if updated.id == task.id && updated.worktree_path.as_deref() == Some(wt_path) {
                    return true;
                }
            }
        }
        false
    })
    .await
    .unwrap_or(false);
    assert!(saw_update, "expected TaskUpdated event on worktree promotion");

    // Context block now reflects `worktree: yes` for the promoted task.
    let ctx_block = build_orchestrator_context_block(&state).await;
    assert!(ctx_block.contains("worktree: `yes`"));

    // 2. Second promotion on the same task is idempotent and preserves existing worktree.
    let again = super::super::runner::promote_task_worktree(
        &state,
        &task.id,
        Some("main"),
        Some("different-hint"),
    )
    .await
    .expect("idempotent re-promotion");
    assert!(!again.promoted);
    assert_eq!(again.task.worktree_path.as_deref(), Some(wt_path));
    assert_eq!(again.task.branch.as_deref(), Some(wt_branch));
    assert_eq!(again.task.base_branch.as_deref(), Some("main"));

    // 3. MCP tool `task_promote_worktree` works end-to-end on another non-worktree task.
    let task2 = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Spec Thread".into(),
            goal: "Write spec then implement".into(),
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

    let mcp_resp: Value = client
        .post(format!("{base}/mcp/orchestrator?role=orchestrator"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "task_promote_worktree",
                "arguments": {
                    "task_id": task2.id,
                    "branch": "main",
                    "worktree_hint": "spec-impl"
                }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mcp_text = mcp_resp["result"]["content"][0]["text"]
        .as_str()
        .expect("mcp tool json text");
    let mcp_data: Value = serde_json::from_str(mcp_text).unwrap();
    assert_eq!(mcp_data["promoted"], true);
    assert!(mcp_data["task"]["worktree_path"].as_str().is_some());
    assert!(mcp_data["task"]["branch"]
        .as_str()
        .unwrap()
        .starts_with("roger/spec-impl-"));
    assert_eq!(mcp_data["task"]["base_branch"], "main");

    // 4. Clean error cases: missing task, non-git repo, missing project, cancelled task.
    let missing_err =
        super::super::runner::promote_task_worktree(&state, "otask_does_not_exist", None, None)
            .await
            .unwrap_err();
    assert!(
        missing_err.to_ascii_lowercase().contains("not found"),
        "unexpected missing err: {missing_err}"
    );

    let non_git_dir = tmp.join("plain-folder");
    std::fs::create_dir_all(&non_git_dir).unwrap();
    let non_git_proj = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "plain".into(),
            description: String::new(),
            path: Some(non_git_dir.to_string_lossy().to_string()),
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
    let non_git_task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Plain Folder Task".into(),
            goal: "Try promoting non-git folder".into(),
            project_id: Some(non_git_proj.id.clone()),
            branch: None,
            base_branch: None,
            worktree_path: None,
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let non_git_err =
        super::super::runner::promote_task_worktree(&state, &non_git_task.id, None, None)
            .await
            .unwrap_err();
    assert!(
        non_git_err.to_ascii_lowercase().contains("not a git repository"),
        "unexpected non-git err: {non_git_err}"
    );

    let no_proj_task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "No Project Task".into(),
            goal: "No project attached".into(),
            project_id: None,
            branch: None,
            base_branch: None,
            worktree_path: None,
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let no_proj_err =
        super::super::runner::promote_task_worktree(&state, &no_proj_task.id, None, None)
            .await
            .unwrap_err();
    assert!(
        no_proj_err
            .to_ascii_lowercase()
            .contains("no associated project"),
        "unexpected no-project err: {no_proj_err}"
    );

    let cancelled_task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Cancelled Task".into(),
            goal: "Already cancelled".into(),
            project_id: Some(proj.id.clone()),
            branch: None,
            base_branch: None,
            worktree_path: None,
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &cancelled_task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Cancelled),
            ..Default::default()
        },
    )
    .unwrap();
    let cancelled_err =
        super::super::runner::promote_task_worktree(&state, &cancelled_task.id, None, None)
            .await
            .unwrap_err();
    assert!(
        cancelled_err.to_ascii_lowercase().contains("cancelled"),
        "unexpected cancelled err: {cancelled_err}"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn task_spawn_defaults_to_worktree_unless_repo_disabled_and_plan_approval_respects_repo_setting() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let repo_dir = tmp.join("wt-policy-repo");
    init_temp_git_repo(&repo_dir);

    let proj = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "wt-policy-repo".into(),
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
    assert!(proj.default_use_worktree);

    // 1. Omitting `use_worktree` defaults to an isolated worktree when repo has default_use_worktree=true.
    let default_spawn_resp: Value = client
        .post(format!("{base}/mcp/orchestrator?role=orchestrator"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "task_spawn",
                "arguments": {
                    "title": "Direct edit default worktree",
                    "project_id": proj.id,
                    "start": false
                }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let default_spawn: Value = serde_json::from_str(
        default_spawn_resp["result"]["content"][0]["text"]
            .as_str()
            .expect("default spawn json text"),
    )
    .unwrap();
    let spawned_wt_path = default_spawn["task"]["worktree_path"]
        .as_str()
        .expect("omitting use_worktree should create a worktree by default")
        .to_string();
    let spawned_branch = default_spawn["task"]["branch"]
        .as_str()
        .expect("worktree branch")
        .to_string();
    assert!(std::path::Path::new(&spawned_wt_path).is_dir());
    assert!(spawned_branch.starts_with("roger/"));

    // 2. Explicit `use_worktree: false` is ignored: threads never run on the primary checkout.
    let stage1_resp: Value = client
        .post(format!("{base}/mcp/orchestrator?role=orchestrator"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "task_spawn",
                "arguments": {
                    "title": "Stage 1 Plan",
                    "project_id": proj.id,
                    "use_worktree": false,
                    "start": false
                }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let stage1: Value = serde_json::from_str(
        stage1_resp["result"]["content"][0]["text"]
            .as_str()
            .expect("stage1 json text"),
    )
    .unwrap();
    let stage1_wt_path = stage1["task"]["worktree_path"]
        .as_str()
        .expect("use_worktree=false must still create a worktree");
    assert!(std::path::Path::new(stage1_wt_path).is_dir());

    // 3. Disabling `default_use_worktree` per repo disables both default task_spawn worktrees
    //    and Plan approval auto-promotion for that repo.
    state
        .db
        .update_project(
            &proj.id,
            crate::models::UpdateProjectReq {
                default_use_worktree: Some(false),
                ..Default::default()
            },
        )
        .unwrap();

    let opt_out_spawn_resp: Value = client
        .post(format!("{base}/mcp/orchestrator?role=orchestrator"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "task_spawn",
                "arguments": {
                    "title": "In-place edit repo",
                    "project_id": proj.id,
                    "start": false
                }
            }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let opt_out_spawn: Value = serde_json::from_str(
        opt_out_spawn_resp["result"]["content"][0]["text"]
            .as_str()
            .expect("opt-out spawn json text"),
    )
    .unwrap();
    assert!(
        opt_out_spawn["task"]["worktree_path"].is_null(),
        "repo with default_use_worktree=false must not create a worktree when use_worktree is omitted"
    );

    let opt_out_task_id = opt_out_spawn["task"]["id"].as_str().unwrap().to_string();
    let plan_dec = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: opt_out_task_id.clone(),
            kind: Some("plan".into()),
            title: "In-place Plan".into(),
            question: String::new(),
            summary: "Plan for in-place repo".into(),
            options: vec![],
            questions: vec![],
        },
    )
    .unwrap();

    let app_resp = client
        .post(format!(
            "{base}/api/orchestrator/decisions/{}/resolve",
            plan_dec.id
        ))
        .json(&json!({
            "action": "approve",
            "answer": "Approved",
            "resume": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(app_resp.status(), StatusCode::OK);

    let after_approve = store::get_task(&state.db, &opt_out_task_id)
        .unwrap()
        .unwrap();
    assert!(
        after_approve.worktree_path.is_none(),
        "approving a plan on a repo with default_use_worktree=false must stay in primary checkout"
    );

    let _ = crate::workspace::git_diff::remove_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        std::path::Path::new(&spawned_wt_path),
        Some(&spawned_branch),
    )
    .await;
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A project on a real git repo whose saved folder has since been renamed, and where it went.
fn create_moved_project(
    state: &AppState,
    tmp: &std::path::Path,
    name: &str,
) -> (crate::models::Project, std::path::PathBuf) {
    let saved = tmp.join(name);
    init_temp_git_repo(&saved);
    let proj = create_folder_project(state, name, &saved.to_string_lossy());
    let moved = tmp.join(format!("{name}-moved"));
    std::fs::rename(&saved, &moved).unwrap();
    (proj, moved)
}

fn create_folder_project(state: &AppState, name: &str, path: &str) -> crate::models::Project {
    state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: name.into(),
            description: String::new(),
            path: Some(path.into()),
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
        .unwrap()
}

fn point_project_at(state: &AppState, project_id: &str, folder: &std::path::Path) {
    state
        .db
        .update_project(
            project_id,
            crate::models::UpdateProjectReq {
                path: Some(folder.to_string_lossy().to_string()),
                ..Default::default()
            },
        )
        .unwrap();
}

fn create_project_thread(state: &AppState, project_id: &str, title: &str) -> OrchTask {
    store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: title.into(),
            goal: title.into(),
            project_id: Some(project_id.into()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap()
}

fn missing_folder_message(proj: &crate::models::Project) -> String {
    format!(
        "Project folder not found: {}. Update the folder for \"{}\", then try again.",
        proj.path, proj.name
    )
}

/// Returns whether the tool refused, and its text.
async fn call_task_spawn(base: &str, mut arguments: Value) -> (bool, String) {
    arguments["agent_id"] = json!("mock");
    arguments["model"] = json!("mock-default");
    let (status, body) = post_json(
        format!("{base}/mcp/orchestrator?role=orchestrator"),
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "task_spawn", "arguments": arguments }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (
        body["result"]["isError"].as_bool().unwrap_or(false),
        body["result"]["content"][0]["text"].as_str().unwrap().to_string(),
    )
}

fn task_count(state: &AppState) -> usize {
    store::list_tasks(&state.db, None, None, None).unwrap().len()
}

#[tokio::test]
async fn missing_project_folder_refuses_new_threads_without_leaving_a_card() {
    let (base, state, tmp) = spawn_test_server().await;
    let (proj, moved) = create_moved_project(&state, &tmp, "gone-repo");
    let source = create_project_thread(&state, &proj.id, "Audit");
    let blocker = create_project_thread(&state, &proj.id, "Blocker");
    let before = task_count(&state);

    let spawn = json!({ "title": "New work", "project_id": proj.id });
    for extra in [
        json!({}),
        json!({ "start": false }),
        json!({ "use_worktree": true }),
        json!({ "blocked_by": [blocker.id] }),
    ] {
        let mut args = spawn.clone();
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let (refused, text) = call_task_spawn(&base, args).await;
        assert!(refused, "{extra}: {text}");
        assert_eq!(text, missing_folder_message(&proj), "{extra}");
        assert_eq!(task_count(&state), before, "{extra} left a card behind");
    }

    let followup = format!("{base}/api/orchestrator/tasks/{}/spawn-followup", source.id);
    let (status, body) = post_json(followup, json!({ "prompt": "Carry on" })).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], missing_folder_message(&proj));
    assert_eq!(task_count(&state), before);

    point_project_at(&state, &proj.id, &moved);
    let (refused, text) = call_task_spawn(&base, spawn).await;
    assert!(!refused, "{text}");
    let spawned: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(spawned["started"], true, "{text}");
    assert!(std::path::Path::new(spawned["task"]["worktree_path"].as_str().unwrap()).is_dir());

    state
        .orchestrator
        .stop_active_task(spawned["task"]["id"].as_str().unwrap())
        .await;
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn missing_project_folder_refuses_replies_and_plan_approval_until_the_path_is_fixed() {
    let (base, state, tmp) = spawn_test_server().await;
    let (proj, moved) = create_moved_project(&state, &tmp, "gone-repo");
    let replied = create_project_thread(&state, &proj.id, "Reply thread");
    let planned = create_project_thread(&state, &proj.id, "Plan thread");
    let plan = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: planned.id.clone(),
            kind: Some("plan".into()),
            title: "Plan".into(),
            question: String::new(),
            summary: "Plan".into(),
            options: vec![],
            questions: vec![],
        },
    )
    .unwrap();

    let send = format!("{base}/api/orchestrator/tasks/{}/send", replied.id);
    let resolve = format!("{base}/api/orchestrator/decisions/{}/resolve", plan.id);
    let approval = json!({ "action": "approve", "answer": "Approved", "resume": true });

    let resume = format!("{base}/api/orchestrator/tasks/{}/resume", replied.id);
    for (url, request) in [
        (send.clone(), json!({ "content": "Carry on" })),
        (resume, json!({})),
    ] {
        let (status, body) = post_json(url, request).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"], missing_folder_message(&proj));
    }
    assert!(store::list_task_messages(&state.db, &replied.id).unwrap().is_empty());
    assert!(!state.orchestrator.is_task_busy(&replied.id).await);
    let after_reply = store::get_task(&state.db, &replied.id).unwrap().unwrap();
    assert_eq!(after_reply.status, replied.status);

    let (status, body) = post_json(resolve.clone(), approval.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"], missing_folder_message(&proj));
    let pending = store::get_decision(&state.db, &plan.id).unwrap().unwrap();
    assert_eq!(pending.status, "pending");
    assert_eq!(pending.outcome, None);
    assert!(store::list_task_messages(&state.db, &planned.id).unwrap().is_empty());

    point_project_at(&state, &proj.id, &moved);
    for (url, request, thread) in [
        (resolve, approval, &planned),
        (send, json!({ "content": "Carry on" }), &replied),
    ] {
        let (status, body) = post_json(url, request).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let task = store::get_task(&state.db, &thread.id).unwrap().unwrap();
        assert!(std::path::Path::new(task.worktree_path.as_deref().unwrap()).is_dir());
        state.orchestrator.stop_active_task(&thread.id).await;
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn missing_project_folder_only_stops_threads_that_would_run_from_it() {
    let (base, state, tmp) = spawn_test_server().await;

    let (in_place, _) = create_moved_project(&state, &tmp, "in-place-repo");
    state
        .db
        .update_project(
            &in_place.id,
            crate::models::UpdateProjectReq {
                default_use_worktree: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
    let thread = create_project_thread(&state, &in_place.id, "In place");
    let send = format!("{base}/api/orchestrator/tasks/{}/send", thread.id);
    let (status, body) = post_json(send, json!({ "content": "Carry on" })).await;
    assert!(!status.is_success(), "{body}");
    assert_eq!(body["error"], missing_folder_message(&in_place));
    let (refused, text) =
        call_task_spawn(&base, json!({ "title": "New", "project_id": in_place.id })).await;
    assert!(refused, "{text}");
    assert_eq!(text, missing_folder_message(&in_place));

    let saved = tmp.join("kept-repo");
    init_temp_git_repo(&saved);
    let kept = create_folder_project(&state, "kept-repo", &saved.to_string_lossy());
    let worktree = crate::workspace::git_diff::create_git_worktree(
        &saved,
        &state.db.worktrees_dir,
        &kept.name,
        Some("main"),
        Some("own worktree"),
    )
    .await
    .unwrap();
    let thread = create_project_thread(&state, &kept.id, "Has worktree");
    store::update_task(
        &state.db,
        &thread.id,
        store::UpdateOrchTaskParams {
            worktree_path: Some(Some(worktree.path.to_string_lossy().to_string())),
            ..Default::default()
        },
    )
    .unwrap();
    std::fs::rename(&saved, tmp.join("kept-repo-moved")).unwrap();
    let send = format!("{base}/api/orchestrator/tasks/{}/send", thread.id);
    let (status, body) = post_json(send, json!({ "content": "Carry on" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    state.orchestrator.stop_active_task(&thread.id).await;

    let plain = tmp.join("plain-folder");
    std::fs::create_dir_all(&plain).unwrap();
    for proj in [
        create_folder_project(&state, "no-folder", ""),
        create_folder_project(&state, "not-a-repo", &plain.to_string_lossy()),
    ] {
        let (refused, text) =
            call_task_spawn(&base, json!({ "title": "New", "project_id": proj.id })).await;
        assert!(!refused, "{}: {text}", proj.name);
        let spawned: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(spawned["started"], true, "{}: {text}", proj.name);
        state
            .orchestrator
            .stop_active_task(spawned["task"]["id"].as_str().unwrap())
            .await;
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn branch_without_worktree_path_diffs_blocks_accept_and_merges_cleanly() {
    let (base, state, tmp) = spawn_test_server().await;
    let repo_dir = tmp.join("branch-only-repo");
    init_temp_git_repo(&repo_dir);

    let proj = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "branch-only-repo".into(),
            description: String::new(),
            path: Some(repo_dir.to_string_lossy().to_string()),
            github: None,
            color: String::new(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(false),
            auto_merge_base: None,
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
        Some("plan mcp harness"),
    )
    .await
    .unwrap();

    std::fs::write(wt.path.join("harness.rs"), "pub fn drive() {}\n").unwrap();
    git_sync(&wt.path, &["add", "harness.rs"]);
    git_sync(&wt.path, &["commit", "-m", "Add MCP harness"]);
    let branch = wt.branch.clone();

    git_sync(
        &repo_dir,
        &["worktree", "remove", "--force", &wt.path.to_string_lossy()],
    );
    assert!(!wt.path.exists());

    std::fs::write(repo_dir.join("dirty_on_main.txt"), "unrelated\n").unwrap();

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Plan: MCP harness".into(),
            goal: "Build MCP harness".into(),
            project_id: Some(proj.id.clone()),
            branch: Some(branch.clone()),
            base_branch: Some("main".into()),
            worktree_path: None,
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

    let client = reqwest::Client::new();

    let diff: crate::models::GitDiffResponse = client
        .get(format!("{base}/api/orchestrator/tasks/{}/diff", task.id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(diff.available);
    assert_eq!(diff.commits_ahead, 1);
    let paths: HashSet<&str> = diff.files.iter().map(|f| f.path.as_str()).collect();
    assert!(
        paths.contains("harness.rs"),
        "expected branch file in diff: {paths:?}"
    );
    assert!(
        !paths.contains("dirty_on_main.txt"),
        "dirty main leaked into branch diff"
    );

    let accept_resp = client
        .post(format!("{base}/api/orchestrator/tasks/{}/accept", task.id))
        .send()
        .await
        .unwrap();
    assert_eq!(accept_resp.status(), StatusCode::CONFLICT);

    std::fs::remove_file(repo_dir.join("dirty_on_main.txt")).unwrap();

    let merge_resp = client
        .post(format!("{base}/api/orchestrator/tasks/{}/merge", task.id))
        .send()
        .await
        .unwrap();
    assert_eq!(merge_resp.status(), StatusCode::OK);
    let merge_body: Value = merge_resp.json().await.unwrap();
    assert_eq!(merge_body["merge"]["merged"], true);
    assert!(merge_body["task"]["merged_at"].is_string());
    assert!(merge_body["task"]["worktree_path"].is_null());
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("harness.rs")).unwrap(),
        "pub fn drive() {}\n"
    );
    assert!(
        !crate::workspace::git_diff::local_branch_exists(&repo_dir, &branch).await,
        "merged thread branch should be cleaned up"
    );

    let wt_conflict = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("conflicting branch"),
    )
    .await
    .unwrap();
    std::fs::write(
        wt_conflict.path.join("harness.rs"),
        "pub fn branch_version() {}\n",
    )
    .unwrap();
    git_sync(&wt_conflict.path, &["add", "harness.rs"]);
    git_sync(&wt_conflict.path, &["commit", "-m", "Branch change"]);
    let conflict_branch = wt_conflict.branch.clone();
    git_sync(
        &repo_dir,
        &[
            "worktree",
            "remove",
            "--force",
            &wt_conflict.path.to_string_lossy(),
        ],
    );
    std::fs::write(repo_dir.join("harness.rs"), "pub fn main_version() {}\n").unwrap();
    git_sync(&repo_dir, &["add", "harness.rs"]);
    git_sync(&repo_dir, &["commit", "-m", "Main change"]);

    let conflict_task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Conflicting branch-only".into(),
            goal: "Test conflict check".into(),
            project_id: Some(proj.id.clone()),
            branch: Some(conflict_branch),
            base_branch: Some("main".into()),
            worktree_path: None,
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &conflict_task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            ..Default::default()
        },
    )
    .unwrap();

    let check_resp = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/merge-check",
            conflict_task.id
        ))
        .json(&json!({ "recheck": false }))
        .send()
        .await
        .unwrap();
    assert_eq!(check_resp.status(), StatusCode::OK);
    let check_body: Value = check_resp.json().await.unwrap();
    assert_eq!(check_body["task"]["merge_blocker"]["code"], "merge_conflict");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn merge_check_and_merge_recover_when_recorded_base_branch_was_deleted() {
    let (base, state, tmp) = spawn_test_server().await;
    let client = reqwest::Client::new();

    let repo_dir = tmp.join("repo-deleted-base");
    init_temp_git_repo(&repo_dir);

    let proj = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "deleted-base-repo".into(),
            description: String::new(),
            path: Some(repo_dir.to_string_lossy().to_string()),
            github: None,
            color: String::new(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(false),
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();

    let stale_base = "roger/plan-multi-difficulty-work-types-otask83a";
    git_sync(&repo_dir, &["checkout", "-b", stale_base]);
    std::fs::write(repo_dir.join("wip.txt"), "temporary wip\n").unwrap();
    git_sync(&repo_dir, &["add", "wip.txt"]);
    git_sync(&repo_dir, &["commit", "-m", "Stale WIP base"]);
    git_sync(&repo_dir, &["checkout", "main"]);

    let wt_clean = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("clean rebased feature"),
    )
    .await
    .unwrap();
    std::fs::write(wt_clean.path.join("feature.rs"), "pub fn shipped() {}\n").unwrap();
    git_sync(&wt_clean.path, &["add", "feature.rs"]);
    git_sync(&wt_clean.path, &["commit", "-m", "Feature commit"]);

    let wt_conflict = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("conflicting feature"),
    )
    .await
    .unwrap();
    std::fs::write(wt_conflict.path.join("shared.txt"), "from conflict wt\n").unwrap();
    git_sync(&wt_conflict.path, &["add", "shared.txt"]);
    git_sync(&wt_conflict.path, &["commit", "-m", "Conflict branch edit"]);

    let wt_empty = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("unchanged feature"),
    )
    .await
    .unwrap();

    std::fs::write(repo_dir.join("shared.txt"), "from main\n").unwrap();
    git_sync(&repo_dir, &["add", "shared.txt"]);
    git_sync(&repo_dir, &["commit", "-m", "Main edit"]);

    git_sync(&repo_dir, &["branch", "-D", stale_base]);
    assert!(!crate::workspace::git_diff::local_branch_exists(&repo_dir, stale_base).await);

    let clean_task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Clean rebased task".into(),
            goal: "Ship clean feature".into(),
            project_id: Some(proj.id.clone()),
            branch: Some(wt_clean.branch.clone()),
            base_branch: Some(stale_base.into()),
            worktree_path: Some(wt_clean.path.to_string_lossy().to_string()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let clean_task = store::update_task(
        &state.db,
        &clean_task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::ReadyToShip),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();

    let check_resp = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/merge-check",
            clean_task.id
        ))
        .json(&json!({ "recheck": false }))
        .send()
        .await
        .unwrap();
    assert_eq!(check_resp.status(), StatusCode::OK);
    let check_body: Value = check_resp.json().await.unwrap();
    assert_eq!(check_body["task"]["base_branch"], "main");
    assert!(check_body["task"]["merge_blocker"].is_null());
    assert_eq!(
        check_body["task"]["updated_at"].as_str(),
        Some(clean_task.updated_at.as_str())
    );

    let conflict_task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Conflicting stale-base task".into(),
            goal: "Detect conflict against fallback main".into(),
            project_id: Some(proj.id.clone()),
            branch: Some(wt_conflict.branch.clone()),
            base_branch: Some(stale_base.into()),
            worktree_path: Some(wt_conflict.path.to_string_lossy().to_string()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &conflict_task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::ReadyToShip),
            ..Default::default()
        },
    )
    .unwrap();

    let conflict_resp = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/merge-check",
            conflict_task.id
        ))
        .json(&json!({ "recheck": false }))
        .send()
        .await
        .unwrap();
    assert_eq!(conflict_resp.status(), StatusCode::OK);
    let conflict_body: Value = conflict_resp.json().await.unwrap();
    assert_eq!(conflict_body["task"]["base_branch"], "main");
    assert_eq!(
        conflict_body["task"]["merge_blocker"]["code"],
        "merge_conflict"
    );
    assert_eq!(conflict_body["task"]["merge_blocker"]["base_branch"], "main");

    let empty_task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Clean worktree with deleted base".into(),
            goal: "Accept cleanly without failing on deleted base".into(),
            project_id: Some(proj.id.clone()),
            branch: Some(wt_empty.branch.clone()),
            base_branch: Some(stale_base.into()),
            worktree_path: Some(wt_empty.path.to_string_lossy().to_string()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &empty_task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::ReadyToShip),
            ..Default::default()
        },
    )
    .unwrap();

    let accept_resp = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/accept",
            empty_task.id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(accept_resp.status(), StatusCode::OK);

    let wt_direct_merge = crate::workspace::git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &proj.name,
        Some("main"),
        Some("direct merge deleted base"),
    )
    .await
    .unwrap();
    std::fs::write(wt_direct_merge.path.join("direct.rs"), "pub fn ok() {}\n").unwrap();
    git_sync(&wt_direct_merge.path, &["add", "direct.rs"]);
    git_sync(&wt_direct_merge.path, &["commit", "-m", "Direct merge edit"]);

    let direct_task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Direct merge with deleted base".into(),
            goal: "Merge without prior merge-check".into(),
            project_id: Some(proj.id.clone()),
            branch: Some(wt_direct_merge.branch.clone()),
            base_branch: Some(stale_base.into()),
            worktree_path: Some(wt_direct_merge.path.to_string_lossy().to_string()),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &state.db,
        &direct_task.id,
        store::UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::ReadyToShip),
            ..Default::default()
        },
    )
    .unwrap();

    let merge_resp = client
        .post(format!(
            "{base}/api/orchestrator/tasks/{}/merge",
            direct_task.id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(merge_resp.status(), StatusCode::OK);
    let merge_body: Value = merge_resp.json().await.unwrap();
    assert_eq!(merge_body["merge"]["merged"], true);
    assert_eq!(merge_body["merge"]["base_branch"], "main");
    assert_eq!(merge_body["task"]["base_branch"], "main");
    assert_eq!(
        std::fs::read_to_string(repo_dir.join("direct.rs")).unwrap(),
        "pub fn ok() {}\n"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn spawn_task_ignores_checked_out_thread_branch_when_resolving_base() {
    let (_base, state, tmp) = spawn_test_server().await;

    let repo_dir = tmp.join("repo-thread-checked-out");
    init_temp_git_repo(&repo_dir);
    let main_sha = crate::workspace::git_diff::resolve_commit(&repo_dir, "main")
        .await
        .unwrap();

    let checked_out_thread_branch = "roger/plan-multi-difficulty-work-types-otask83a";
    git_sync(&repo_dir, &["checkout", "-b", checked_out_thread_branch]);
    std::fs::write(repo_dir.join("wip_only.txt"), "do not inherit\n").unwrap();
    git_sync(&repo_dir, &["add", "wip_only.txt"]);
    git_sync(&repo_dir, &["commit", "-m", "WIP on thread branch"]);

    let proj = state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "thread-branch-repo".into(),
            description: String::new(),
            path: Some(repo_dir.to_string_lossy().to_string()),
            github: None,
            color: String::new(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(false),
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();

    let outcome = super::super::spawn::spawn_orchestrator_task(
        &state,
        super::super::spawn::SpawnTaskRequest {
            title: "New feature while thread branch is checked out".into(),
            goal: Some("Do not branch off checked-out thread branch".into()),
            project_id: Some(proj.id.clone()),
            explicit_use_worktree: Some(true),
            start: false,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(outcome.task.base_branch.as_deref(), Some("main"));
    let wt_path = std::path::PathBuf::from(outcome.task.worktree_path.as_deref().unwrap());
    assert_eq!(
        crate::workspace::git_diff::resolve_commit(&wt_path, "HEAD")
            .await
            .unwrap(),
        main_sha
    );
    assert!(!wt_path.join("wip_only.txt").exists());

    let _ = std::fs::remove_dir_all(&tmp);
}

