use super::fixtures::{git_sync, init_temp_git_repo, spawn_test_server};
use crate::state::AppState;
use crate::orchestrator::nodes::{
    worker_token_secret_key, NodePlacement, WorkerNodeManager,
};
use crate::orchestrator::store::{self, CreateOrchTaskParams, UpdateOrchTaskParams};
use crate::models::{CreateProjectReq, NodeRoutingMode};
use crate::worker::protocol::{
    WorkerCapabilities, WorkerNodeRecord, WorkerNodeStatus, WorkerRefsResponse, WorkerRepoSyncReq,
    WorkerRepoSyncResp, WorkerSeedOriginReq, WorkerTelemetry,
};
use axum::body::Bytes;
use axum::extract::{Path as AxumPath, Query, State as AxumState};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use roger_protocol::{BaseSyncOutcome, OriginSync};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};

fn git_stdout(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn insert_online_worker(state: &AppState, id: &str, url: &str) {
    let secret_key = worker_token_secret_key(id);
    state
        .mcp
        .secrets()
        .set(&secret_key, "test-worker-token")
        .unwrap();
    let rec = WorkerNodeRecord {
        id: id.to_string(),
        worker_id: None,
        moved_to_hub: None,
        name: "Mock Worker".to_string(),
        tailscale_url: url.to_string(),
        token_secret_key: secret_key,
        enabled: true,
        auto_sync_configs: false,
        no_project_work: false,
        routing_priority: 100,
        max_slots_override: Some(4),
        status: WorkerNodeStatus::Online,
        capabilities: WorkerCapabilities {
            build_id: None,
            agents: Vec::new(),
            max_concurrent_tasks: 4,
            max_heavy_commands: 2,
            cached_project_ids: Vec::new(),
            supports_browser_capture: false,
            supports_projectless_tasks: true,
            supports_turbo_leads: true,
            worker_version: Some("0.1.0".to_string()),
            hostname: Some("mock-worker".to_string()),
            os: Some("macos".to_string()),
            arch: Some("arm64".to_string()),
            target: None,
            commit: None,
            build_profile: None,
            commit_epoch: None,
            built_at_epoch: None,
            git_dirty: None,
            protocol_version: None,
            can_self_update: None,
            can_git_update: None,
            ..Default::default()
        },
        telemetry: WorkerTelemetry {
            cpu_pct: 5.0,
            gpu_pct: None,
            ram_pct: 10.0,
            ram_total_gb: 32.0,
            cpu_cores: 8,
            throttled_metrics: Vec::new(),
            active_slots: 0,
            max_slots: 4,
            active_task_ids: Vec::new(),
            ..Default::default()
        },
        synced_config_hash: None,
        synced_config_at: None,
        last_seen_at: Some("2026-01-01T00:00:00Z".to_string()),
        last_error: None,
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    };
    state.db.insert_worker_node(&rec).unwrap();
}

#[tokio::test]
async fn missing_origin_auto_stays_local_and_pinned_remote_fails_dispatch() {
    let (_base_url, state, tmp) = spawn_test_server().await;
    let repo_dir = tmp.join("no-origin-repo");
    init_temp_git_repo(&repo_dir);

    let mut settings = state.db.get_settings().unwrap();
    settings.node_routing_mode = NodeRoutingMode::PreferWorkers;
    state.db.save_settings(&settings).unwrap();

    insert_online_worker(&state, "node_mock", "http://127.0.0.1:1");

    let project = state
        .db
        .create_project(CreateProjectReq {
            name: "LocalOnly".to_string(),
            description: String::new(),
            path: Some(repo_dir.to_string_lossy().to_string()),
            github: None,
            color: "#1884fc".to_string(),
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

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Auto placement check".to_string(),
            goal: "Stay local without origin".to_string(),
            project_id: Some(project.id.clone()),
            agent_id: "claude".to_string(),
            model: "sonnet".to_string(),
            ..Default::default()
        },
    )
    .unwrap();

    let placement = WorkerNodeManager::select_node_for_task(&state, &task, Some(&project), None);
    assert_eq!(placement, NodePlacement::Local);

    let (acp_tx, _acp_rx) = mpsc::channel(8);
    let (_cancel_tx, cancel_rx) = oneshot::channel();
    let err = state
        .workers
        .execute_remote_turn(
            state.clone(),
            task.clone(),
            "run_1".to_string(),
            "node_mock".to_string(),
            "do work".to_string(),
            String::new(),
            acp_tx,
            cancel_rx,
        )
        .await
        .unwrap_err();
    assert_eq!(
        err,
        "Project has no origin remote configured; add an origin remote to run on a paired machine."
    );

    let statuses = crate::orchestrator::origin_sync::list_origin_statuses(&state).await;
    let found = statuses
        .into_iter()
        .find(|s| s.project_id == project.id)
        .expect("project origin status recorded");
    assert_eq!(found.origin_url, None);
    assert_eq!(found.hub, BaseSyncOutcome::NoOrigin);

    let bare_dir = tmp.join("origin.git");
    std::fs::create_dir_all(&bare_dir).unwrap();
    git_sync(&bare_dir, &["init", "--bare"]);
    git_sync(
        &repo_dir,
        &["remote", "add", "origin", bare_dir.to_str().unwrap()],
    );

    let placement_with_origin =
        WorkerNodeManager::select_node_for_task(&state, &task, Some(&project), None);
    assert_eq!(
        placement_with_origin,
        NodePlacement::Remote("node_mock".to_string())
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[derive(Clone)]
struct MockWorkerState {
    sync_origin_hits: Arc<AtomicUsize>,
    seed_origin_hits: Arc<AtomicUsize>,
    bundle_hits: Arc<AtomicUsize>,
    last_sync_req: Arc<Mutex<Option<WorkerRepoSyncReq>>>,
    sync_origin_mode: Arc<Mutex<MockSyncMode>>,
}

#[derive(Clone)]
enum MockSyncMode {
    Success {
        refs: BTreeMap<String, String>,
        origin: OriginSync,
    },
    NotFound,
}

async fn mock_sync_origin(
    AxumState(st): AxumState<MockWorkerState>,
    AxumPath(project_id): AxumPath<String>,
    Json(req): Json<WorkerRepoSyncReq>,
) -> impl IntoResponse {
    st.sync_origin_hits.fetch_add(1, Ordering::SeqCst);
    *st.last_sync_req.lock().unwrap() = Some(req);
    let mode = st.sync_origin_mode.lock().unwrap().clone();
    match mode {
        MockSyncMode::Success { refs, origin } => (
            StatusCode::OK,
            Json(WorkerRepoSyncResp {
                refs: WorkerRefsResponse {
                    project_id,
                    has_repo: !refs.is_empty(),
                    refs,
                },
                origin,
            }),
        )
            .into_response(),
        MockSyncMode::NotFound => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn mock_get_refs(
    AxumState(_st): AxumState<MockWorkerState>,
    AxumPath(project_id): AxumPath<String>,
) -> impl IntoResponse {
    Json(WorkerRefsResponse {
        project_id,
        has_repo: false,
        refs: BTreeMap::new(),
    })
}

async fn mock_seed_origin(
    AxumState(st): AxumState<MockWorkerState>,
    AxumPath(project_id): AxumPath<String>,
    Json(_req): Json<WorkerSeedOriginReq>,
) -> impl IntoResponse {
    st.seed_origin_hits.fetch_add(1, Ordering::SeqCst);
    Json(WorkerRefsResponse {
        project_id,
        has_repo: true,
        refs: BTreeMap::new(),
    })
}

async fn mock_upload_bundle(
    AxumState(st): AxumState<MockWorkerState>,
    AxumPath(project_id): AxumPath<String>,
    _body: Bytes,
) -> impl IntoResponse {
    st.bundle_hits.fetch_add(1, Ordering::SeqCst);
    Json(WorkerRefsResponse {
        project_id,
        has_repo: true,
        refs: BTreeMap::new(),
    })
}

#[tokio::test]
async fn sync_project_to_worker_uses_sync_origin_and_falls_back_on_404_and_mismatch() {
    let (_, state, tmp) = spawn_test_server().await;
    let bare_dir = tmp.join("origin.git");
    std::fs::create_dir_all(&bare_dir).unwrap();
    git_sync(&bare_dir, &["init", "--bare"]);

    let repo_dir = tmp.join("hub-repo");
    init_temp_git_repo(&repo_dir);
    let origin_url = bare_dir.to_string_lossy().to_string();
    git_sync(&repo_dir, &["remote", "add", "origin", &origin_url]);
    git_sync(&repo_dir, &["push", "-u", "origin", "main"]);
    let base_sha = git_stdout(&repo_dir, &["rev-parse", "refs/heads/main"]);

    let mock_state = MockWorkerState {
        sync_origin_hits: Arc::new(AtomicUsize::new(0)),
        seed_origin_hits: Arc::new(AtomicUsize::new(0)),
        bundle_hits: Arc::new(AtomicUsize::new(0)),
        last_sync_req: Arc::new(Mutex::new(None)),
        sync_origin_mode: Arc::new(Mutex::new(MockSyncMode::Success {
            refs: BTreeMap::from([("refs/heads/main".to_string(), base_sha.clone())]),
            origin: OriginSync::FastForwarded {
                from: "0000000".to_string(),
                to: base_sha.clone(),
            },
        })),
    };

    let worker_app = Router::new()
        .route("/worker/repos/{id}/sync-origin", post(mock_sync_origin))
        .route("/worker/repos/{id}/refs", get(mock_get_refs))
        .route("/worker/repos/{id}/seed-origin", post(mock_seed_origin))
        .route("/worker/repos/{id}/bundle", post(mock_upload_bundle))
        .with_state(mock_state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let worker_addr = listener.local_addr().unwrap();
    let worker_handle = tokio::spawn(async move {
        axum::serve(listener, worker_app).await.unwrap();
    });

    insert_online_worker(&state, "node_1", &format!("http://{worker_addr}"));

    let project = state
        .db
        .create_project(CreateProjectReq {
            name: "Synced".to_string(),
            description: String::new(),
            path: Some(repo_dir.to_string_lossy().to_string()),
            github: None,
            color: "#1884fc".to_string(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(false),
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: Some("node_1".to_string()),
            ..Default::default()
        })
        .unwrap();

    let returned_sha = state
        .workers
        .sync_project_to_worker(&state, "node_1", &project, "main")
        .await
        .unwrap();
    assert_eq!(returned_sha, base_sha);
    assert_eq!(mock_state.sync_origin_hits.load(Ordering::SeqCst), 1);
    assert_eq!(mock_state.seed_origin_hits.load(Ordering::SeqCst), 0);
    assert_eq!(mock_state.bundle_hits.load(Ordering::SeqCst), 0);
    let sent_req = mock_state.last_sync_req.lock().unwrap().clone().unwrap();
    assert_eq!(sent_req.origin_url, origin_url);
    assert_eq!(sent_req.base_branch, "main");

    let status_resp = crate::orchestrator::origin_sync::list_origin_statuses(&state).await;
    let entry = status_resp
        .iter()
        .find(|s| s.project_id == project.id)
        .expect("origin status is listed");
    assert_eq!(entry.origin_url.as_deref(), Some(origin_url.as_str()));
    assert_eq!(
        entry.workers,
        vec![(
            "node_1".to_string(),
            OriginSync::FastForwarded {
                from: "0000000".to_string(),
                to: base_sha.clone(),
            }
        )]
    );

    *mock_state.sync_origin_mode.lock().unwrap() = MockSyncMode::Success {
        refs: BTreeMap::new(),
        origin: OriginSync::AuthFailed {
            error: "permission denied".to_string(),
        },
    };
    state
        .workers
        .sync_project_to_worker(&state, "node_1", &project, "main")
        .await
        .unwrap();
    assert_eq!(mock_state.sync_origin_hits.load(Ordering::SeqCst), 2);
    assert_eq!(mock_state.bundle_hits.load(Ordering::SeqCst), 1);

    let cached = crate::orchestrator::origin_sync::list_origin_statuses(&state).await;
    let entry = cached.iter().find(|s| s.project_id == project.id).unwrap();
    assert_eq!(
        entry.workers,
        vec![(
            "node_1".to_string(),
            OriginSync::AuthFailed {
                error: "permission denied".to_string(),
            }
        )]
    );

    *mock_state.sync_origin_mode.lock().unwrap() = MockSyncMode::NotFound;
    state
        .workers
        .sync_project_to_worker(&state, "node_1", &project, "main")
        .await
        .unwrap();
    assert_eq!(mock_state.sync_origin_hits.load(Ordering::SeqCst), 3);
    assert_eq!(mock_state.seed_origin_hits.load(Ordering::SeqCst), 1);
    assert_eq!(mock_state.bundle_hits.load(Ordering::SeqCst), 2);

    worker_handle.abort();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[derive(Clone)]
struct MockExportState {
    export_hits: Arc<AtomicUsize>,
    bundle_bytes: Arc<Mutex<Vec<u8>>>,
    head_sha: Arc<Mutex<String>>,
}

async fn mock_export_bundle(
    AxumState(st): AxumState<MockExportState>,
    AxumPath(_task_id): AxumPath<String>,
) -> impl IntoResponse {
    st.export_hits.fetch_add(1, Ordering::SeqCst);
    let bytes = st.bundle_bytes.lock().unwrap().clone();
    let sha = st.head_sha.lock().unwrap().clone();
    if bytes.is_empty() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    (
        StatusCode::OK,
        [
            ("x-roger-head-sha", sha),
            ("x-roger-has-changes", "true".to_string()),
        ],
        bytes,
    )
        .into_response()
}

#[tokio::test]
async fn bring_home_fetches_from_origin_first_and_falls_back_to_export_bundle() {
    let (_base_url, state, tmp) = spawn_test_server().await;
    let bare_dir = tmp.join("origin.git");
    std::fs::create_dir_all(&bare_dir).unwrap();
    git_sync(&bare_dir, &["init", "--bare"]);

    let hub_repo = tmp.join("hub-repo");
    init_temp_git_repo(&hub_repo);
    git_sync(
        &hub_repo,
        &["remote", "add", "origin", bare_dir.to_str().unwrap()],
    );
    git_sync(&hub_repo, &["push", "-u", "origin", "main"]);

    let worker_clone = tmp.join("worker-clone");
    git_sync(
        &tmp,
        &[
            "clone",
            bare_dir.to_str().unwrap(),
            worker_clone.to_str().unwrap(),
        ],
    );
    git_sync(&worker_clone, &["config", "user.name", "Worker"]);
    git_sync(&worker_clone, &["config", "user.email", "worker@example.com"]);
    git_sync(&worker_clone, &["checkout", "-b", "roger/from-origin"]);
    std::fs::write(worker_clone.join("origin_file.txt"), "via origin\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "-m", "worker commit via origin"]);
    git_sync(&worker_clone, &["push", "origin", "roger/from-origin"]);
    let origin_branch_sha = git_stdout(&worker_clone, &["rev-parse", "HEAD"]);

    git_sync(&worker_clone, &["checkout", "-b", "roger/fallback-branch", "main"]);
    std::fs::write(worker_clone.join("bundle_file.txt"), "via bundle\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "-m", "worker commit via bundle"]);
    let bundle_branch_sha = git_stdout(&worker_clone, &["rev-parse", "HEAD"]);
    let bundle_path = tmp.join("fallback.bundle");
    git_sync(
        &worker_clone,
        &[
            "bundle",
            "create",
            bundle_path.to_str().unwrap(),
            "refs/heads/roger/fallback-branch",
        ],
    );
    let bundle_bytes = std::fs::read(&bundle_path).unwrap();

    let export_state = MockExportState {
        export_hits: Arc::new(AtomicUsize::new(0)),
        bundle_bytes: Arc::new(Mutex::new(Vec::new())),
        head_sha: Arc::new(Mutex::new(String::new())),
    };
    let worker_app = Router::new()
        .route("/worker/tasks/{id}/export-bundle", post(mock_export_bundle))
        .with_state(export_state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let worker_addr = listener.local_addr().unwrap();
    let worker_handle = tokio::spawn(async move {
        axum::serve(listener, worker_app).await.unwrap();
    });

    insert_online_worker(&state, "node_export", &format!("http://{worker_addr}"));

    let project = state
        .db
        .create_project(CreateProjectReq {
            name: "BringHome".to_string(),
            description: String::new(),
            path: Some(hub_repo.to_string_lossy().to_string()),
            github: None,
            color: "#1884fc".to_string(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(false),
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: Some("node_export".to_string()),
            ..Default::default()
        })
        .unwrap();

    let task_origin = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Via origin".to_string(),
            goal: "Fetch from origin".to_string(),
            project_id: Some(project.id.clone()),
            branch: Some("roger/from-origin".to_string()),
            base_branch: Some("main".to_string()),
            agent_id: "claude".to_string(),
            model: "sonnet".to_string(),
            ..Default::default()
        },
    )
    .unwrap();
    let task_origin = store::update_task(
        &state.db,
        &task_origin.id,
        UpdateOrchTaskParams {
            node_id: Some(Some("node_export".to_string())),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();

    let changed = state
        .workers
        .export_remote_branch_to_hub(&state, &task_origin, &project)
        .await
        .unwrap();
    assert!(changed);
    assert_eq!(export_state.export_hits.load(Ordering::SeqCst), 0);
    assert_eq!(
        git_stdout(&hub_repo, &["rev-parse", "refs/heads/roger/from-origin"]),
        origin_branch_sha
    );
    assert_eq!(
        git_stdout(&hub_repo, &["show", "roger/from-origin:origin_file.txt"]),
        "via origin"
    );

    *export_state.bundle_bytes.lock().unwrap() = bundle_bytes;
    *export_state.head_sha.lock().unwrap() = bundle_branch_sha.clone();

    let task_fallback = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Via bundle".to_string(),
            goal: "Fallback to export-bundle".to_string(),
            project_id: Some(project.id.clone()),
            branch: Some("roger/fallback-branch".to_string()),
            base_branch: Some("main".to_string()),
            agent_id: "claude".to_string(),
            model: "sonnet".to_string(),
            ..Default::default()
        },
    )
    .unwrap();
    let task_fallback = store::update_task(
        &state.db,
        &task_fallback.id,
        UpdateOrchTaskParams {
            node_id: Some(Some("node_export".to_string())),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();

    let changed_fallback = state
        .workers
        .export_remote_branch_to_hub(&state, &task_fallback, &project)
        .await
        .unwrap();
    assert!(changed_fallback);
    assert_eq!(export_state.export_hits.load(Ordering::SeqCst), 1);
    assert_eq!(
        git_stdout(&hub_repo, &["rev-parse", "refs/heads/roger/fallback-branch"]),
        bundle_branch_sha
    );
    assert_eq!(
        git_stdout(&hub_repo, &["show", "roger/fallback-branch:bundle_file.txt"]),
        "via bundle"
    );

    worker_handle.abort();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn bring_home_recovers_from_stale_remote_merge_worktree_and_other_checked_out_worktree() {
    let (_base_url, state, tmp) = spawn_test_server().await;
    let bare_dir = tmp.join("origin.git");
    std::fs::create_dir_all(&bare_dir).unwrap();
    git_sync(&bare_dir, &["init", "--bare"]);

    let hub_repo = tmp.join("hub-repo");
    init_temp_git_repo(&hub_repo);
    git_sync(
        &hub_repo,
        &["remote", "add", "origin", bare_dir.to_str().unwrap()],
    );
    git_sync(&hub_repo, &["push", "-u", "origin", "main"]);

    let worker_clone = tmp.join("worker-clone");
    git_sync(
        &tmp,
        &[
            "clone",
            bare_dir.to_str().unwrap(),
            worker_clone.to_str().unwrap(),
        ],
    );
    git_sync(&worker_clone, &["config", "user.name", "Worker"]);
    git_sync(&worker_clone, &["config", "user.email", "worker@example.com"]);

    let export_state = MockExportState {
        export_hits: Arc::new(AtomicUsize::new(0)),
        bundle_bytes: Arc::new(Mutex::new(Vec::new())),
        head_sha: Arc::new(Mutex::new(String::new())),
    };
    let worker_app = Router::new()
        .route("/worker/tasks/{id}/export-bundle", post(mock_export_bundle))
        .with_state(export_state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let worker_addr = listener.local_addr().unwrap();
    let worker_handle = tokio::spawn(async move {
        axum::serve(listener, worker_app).await.unwrap();
    });

    insert_online_worker(&state, "node_stale", &format!("http://{worker_addr}"));

    let project = state
        .db
        .create_project(CreateProjectReq {
            name: "StaleRemoteMerge".to_string(),
            description: String::new(),
            path: Some(hub_repo.to_string_lossy().to_string()),
            github: None,
            color: "#1884fc".to_string(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(false),
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: Some("node_stale".to_string()),
            ..Default::default()
        })
        .unwrap();

    git_sync(&worker_clone, &["checkout", "-b", "roger/stale-origin", "main"]);
    std::fs::write(worker_clone.join("stale_origin.txt"), "v1\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "-m", "v1"]);
    git_sync(&worker_clone, &["push", "origin", "roger/stale-origin"]);

    let task_origin = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Stale origin worktree".to_string(),
            goal: "Recover from stale remote-merge worktree via origin".to_string(),
            project_id: Some(project.id.clone()),
            branch: Some("roger/stale-origin".to_string()),
            base_branch: Some("main".to_string()),
            agent_id: "claude".to_string(),
            model: "sonnet".to_string(),
            ..Default::default()
        },
    )
    .unwrap();
    let task_origin = store::update_task(
        &state.db,
        &task_origin.id,
        UpdateOrchTaskParams {
            node_id: Some(Some("node_stale".to_string())),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();

    state
        .workers
        .export_remote_branch_to_hub(&state, &task_origin, &project)
        .await
        .unwrap();
    let stale_origin_wt = state
        .db
        .worktrees_dir
        .join(format!("remote-merge-{}", task_origin.id));
    std::fs::create_dir_all(&state.db.worktrees_dir).unwrap();
    git_sync(
        &hub_repo,
        &[
            "worktree",
            "add",
            stale_origin_wt.to_str().unwrap(),
            "roger/stale-origin",
        ],
    );
    assert!(stale_origin_wt.is_dir());

    std::fs::write(worker_clone.join("stale_origin.txt"), "v2 rebased\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "--amend", "-m", "v2 amended"]);
    git_sync(
        &worker_clone,
        &["push", "--force", "origin", "roger/stale-origin"],
    );
    let expected_origin_sha = git_stdout(&worker_clone, &["rev-parse", "HEAD"]);

    let changed = state
        .workers
        .export_remote_branch_to_hub(&state, &task_origin, &project)
        .await
        .unwrap();
    assert!(changed);
    assert!(!stale_origin_wt.exists());
    assert_eq!(export_state.export_hits.load(Ordering::SeqCst), 0);
    assert_eq!(
        git_stdout(&hub_repo, &["rev-parse", "refs/heads/roger/stale-origin"]),
        expected_origin_sha
    );
    assert_eq!(
        git_stdout(&hub_repo, &["show", "roger/stale-origin:stale_origin.txt"]),
        "v2 rebased"
    );

    git_sync(&worker_clone, &["checkout", "-b", "roger/stale-bundle", "main"]);
    std::fs::write(worker_clone.join("stale_bundle.txt"), "bundle v1\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "-m", "bundle v1"]);
    let bundle_v1 = tmp.join("stale-v1.bundle");
    git_sync(
        &worker_clone,
        &[
            "bundle",
            "create",
            bundle_v1.to_str().unwrap(),
            "refs/heads/roger/stale-bundle",
        ],
    );
    *export_state.bundle_bytes.lock().unwrap() = std::fs::read(&bundle_v1).unwrap();
    *export_state.head_sha.lock().unwrap() = git_stdout(&worker_clone, &["rev-parse", "HEAD"]);

    let task_bundle = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Stale bundle worktree".to_string(),
            goal: "Recover from stale remote-merge worktree via bundle".to_string(),
            project_id: Some(project.id.clone()),
            branch: Some("roger/stale-bundle".to_string()),
            base_branch: Some("main".to_string()),
            agent_id: "claude".to_string(),
            model: "sonnet".to_string(),
            ..Default::default()
        },
    )
    .unwrap();
    let task_bundle = store::update_task(
        &state.db,
        &task_bundle.id,
        UpdateOrchTaskParams {
            node_id: Some(Some("node_stale".to_string())),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();

    state
        .workers
        .export_remote_branch_to_hub(&state, &task_bundle, &project)
        .await
        .unwrap();
    let stale_bundle_wt = state
        .db
        .worktrees_dir
        .join(format!("remote-merge-{}", task_bundle.id));
    git_sync(
        &hub_repo,
        &[
            "worktree",
            "add",
            stale_bundle_wt.to_str().unwrap(),
            "roger/stale-bundle",
        ],
    );
    assert!(stale_bundle_wt.is_dir());

    std::fs::write(worker_clone.join("stale_bundle.txt"), "bundle v2 rebased\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "--amend", "-m", "bundle v2"]);
    let expected_bundle_sha = git_stdout(&worker_clone, &["rev-parse", "HEAD"]);
    let bundle_v2 = tmp.join("stale-v2.bundle");
    git_sync(
        &worker_clone,
        &[
            "bundle",
            "create",
            bundle_v2.to_str().unwrap(),
            "refs/heads/roger/stale-bundle",
        ],
    );
    *export_state.bundle_bytes.lock().unwrap() = std::fs::read(&bundle_v2).unwrap();
    *export_state.head_sha.lock().unwrap() = expected_bundle_sha.clone();

    let changed_bundle = state
        .workers
        .export_remote_branch_to_hub(&state, &task_bundle, &project)
        .await
        .unwrap();
    assert!(changed_bundle);
    assert!(!stale_bundle_wt.exists());
    assert_eq!(
        git_stdout(&hub_repo, &["rev-parse", "refs/heads/roger/stale-bundle"]),
        expected_bundle_sha
    );
    assert_eq!(
        git_stdout(&hub_repo, &["show", "roger/stale-bundle:stale_bundle.txt"]),
        "bundle v2 rebased"
    );

    git_sync(&worker_clone, &["checkout", "-b", "roger/other-wt", "main"]);
    std::fs::write(worker_clone.join("other.txt"), "step 1\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "-m", "step 1"]);
    git_sync(&worker_clone, &["push", "origin", "roger/other-wt"]);

    let task_other = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Other attached worktree".to_string(),
            goal: "Fast-forward when checked out outside task.worktree_path".to_string(),
            project_id: Some(project.id.clone()),
            branch: Some("roger/other-wt".to_string()),
            base_branch: Some("main".to_string()),
            agent_id: "claude".to_string(),
            model: "sonnet".to_string(),
            ..Default::default()
        },
    )
    .unwrap();
    let task_other = store::update_task(
        &state.db,
        &task_other.id,
        UpdateOrchTaskParams {
            node_id: Some(Some("node_stale".to_string())),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();

    state
        .workers
        .export_remote_branch_to_hub(&state, &task_other, &project)
        .await
        .unwrap();
    let real_wt = tmp.join("real-other-wt");
    git_sync(
        &hub_repo,
        &["worktree", "add", real_wt.to_str().unwrap(), "roger/other-wt"],
    );

    std::fs::write(worker_clone.join("other.txt"), "step 2\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "-m", "step 2"]);
    git_sync(&worker_clone, &["push", "origin", "roger/other-wt"]);
    let expected_other_sha = git_stdout(&worker_clone, &["rev-parse", "HEAD"]);

    let changed_other = state
        .workers
        .export_remote_branch_to_hub(&state, &task_other, &project)
        .await
        .unwrap();
    assert!(changed_other);
    assert!(real_wt.is_dir());
    assert_eq!(
        git_stdout(&real_wt, &["rev-parse", "HEAD"]),
        expected_other_sha
    );
    assert_eq!(
        std::fs::read_to_string(real_wt.join("other.txt")).unwrap(),
        "step 2\n"
    );

    worker_handle.abort();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn remote_merge_conflict_then_rebase_and_merge_leaves_no_remote_merge_worktree() {
    let (_base_url, state, tmp) = spawn_test_server().await;
    let bare_dir = tmp.join("origin.git");
    std::fs::create_dir_all(&bare_dir).unwrap();
    git_sync(&bare_dir, &["init", "--bare"]);

    let hub_repo = tmp.join("hub-repo");
    init_temp_git_repo(&hub_repo);
    std::fs::write(hub_repo.join("shared.txt"), "base\n").unwrap();
    git_sync(&hub_repo, &["add", "-A"]);
    git_sync(&hub_repo, &["commit", "-m", "add shared"]);
    git_sync(
        &hub_repo,
        &["remote", "add", "origin", bare_dir.to_str().unwrap()],
    );
    git_sync(&hub_repo, &["push", "-u", "origin", "main"]);

    let worker_clone = tmp.join("worker-clone");
    git_sync(
        &tmp,
        &[
            "clone",
            bare_dir.to_str().unwrap(),
            worker_clone.to_str().unwrap(),
        ],
    );
    git_sync(&worker_clone, &["config", "user.name", "Worker"]);
    git_sync(&worker_clone, &["config", "user.email", "worker@example.com"]);
    git_sync(&worker_clone, &["checkout", "-b", "roger/conflict-remote"]);
    std::fs::write(worker_clone.join("shared.txt"), "worker version\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "-m", "worker edit"]);
    git_sync(&worker_clone, &["push", "origin", "roger/conflict-remote"]);

    std::fs::write(hub_repo.join("shared.txt"), "main version\n").unwrap();
    git_sync(&hub_repo, &["add", "-A"]);
    git_sync(&hub_repo, &["commit", "-m", "main edit"]);
    git_sync(&hub_repo, &["push", "origin", "main"]);

    insert_online_worker(&state, "node_merge", "http://127.0.0.1:1");

    let project = state
        .db
        .create_project(CreateProjectReq {
            name: "RemoteMergeFlow".to_string(),
            description: String::new(),
            path: Some(hub_repo.to_string_lossy().to_string()),
            github: None,
            color: "#1884fc".to_string(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(false),
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: Some("node_merge".to_string()),
            ..Default::default()
        })
        .unwrap();

    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Remote conflict task".to_string(),
            goal: "Resolve conflict on worker then merge".to_string(),
            project_id: Some(project.id.clone()),
            branch: Some("roger/conflict-remote".to_string()),
            base_branch: Some("main".to_string()),
            agent_id: "claude".to_string(),
            model: "sonnet".to_string(),
            ..Default::default()
        },
    )
    .unwrap();
    let task = store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            node_id: Some(Some("node_merge".to_string())),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();

    let merge_wt = crate::orchestrator::merging::prepare_merge_worktree(
        &state,
        &task,
        &hub_repo,
        "",
        "roger/conflict-remote",
    )
    .await
    .unwrap();
    assert!(merge_wt.as_os_str().is_empty());

    let err = crate::workspace::git_diff::merge_worktree_to_base_with_options(
        &hub_repo,
        &state.db.worktrees_dir,
        &merge_wt,
        "roger/conflict-remote",
        Some("main"),
        &task.title,
        crate::workspace::git_diff::MergeWorktreeOptions::default(),
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        crate::workspace::git_diff::MergeWorktreeError::Conflict { .. }
    ));
    assert!(!state
        .db
        .worktrees_dir
        .join(format!("remote-merge-{}", task.id))
        .exists());

    git_sync(&worker_clone, &["fetch", "origin", "main"]);
    git_sync(&worker_clone, &["reset", "--hard", "origin/main"]);
    std::fs::write(
        worker_clone.join("shared.txt"),
        "main version + worker version\n",
    )
    .unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "-m", "resolved on worker"]);
    git_sync(
        &worker_clone,
        &["push", "--force", "origin", "roger/conflict-remote"],
    );

    let changed = state
        .workers
        .export_remote_branch_to_hub(&state, &task, &project)
        .await
        .unwrap();
    assert!(changed);

    let merge_wt = crate::orchestrator::merging::prepare_merge_worktree(
        &state,
        &task,
        &hub_repo,
        "",
        "roger/conflict-remote",
    )
    .await
    .unwrap();
    let merged = crate::workspace::git_diff::merge_worktree_to_base_with_options(
        &hub_repo,
        &state.db.worktrees_dir,
        &merge_wt,
        "roger/conflict-remote",
        Some("main"),
        &task.title,
        crate::workspace::git_diff::MergeWorktreeOptions::default(),
    )
    .await
    .unwrap();
    assert!(merged.merged);
    assert_eq!(
        std::fs::read_to_string(hub_repo.join("shared.txt")).unwrap(),
        "main version + worker version\n"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn spawn_origin_sync_poller_is_deduplicated_and_respects_active_gate() {
    let (_base_url, state, tmp) = spawn_test_server().await;
    let bare_dir = tmp.join("origin.git");
    std::fs::create_dir_all(&bare_dir).unwrap();
    git_sync(&bare_dir, &["init", "--bare"]);

    let repo_dir = tmp.join("hub-repo");
    init_temp_git_repo(&repo_dir);
    let origin_url = bare_dir.to_string_lossy().to_string();
    git_sync(&repo_dir, &["remote", "add", "origin", &origin_url]);
    git_sync(&repo_dir, &["push", "-u", "origin", "main"]);

    let peer_dir = tmp.join("peer-repo");
    git_sync(
        &tmp,
        &["clone", &origin_url, peer_dir.to_str().unwrap()],
    );
    git_sync(&peer_dir, &["config", "user.name", "Peer"]);
    git_sync(&peer_dir, &["config", "user.email", "peer@example.com"]);
    std::fs::write(peer_dir.join("polled.txt"), "from peer\n").unwrap();
    git_sync(&peer_dir, &["add", "-A"]);
    git_sync(&peer_dir, &["commit", "-m", "peer commit"]);
    git_sync(&peer_dir, &["push", "origin", "main"]);
    let expected_sha = git_stdout(&peer_dir, &["rev-parse", "HEAD"]);

    let project = state
        .db
        .create_project(CreateProjectReq {
            name: "Polled".to_string(),
            description: String::new(),
            path: Some(repo_dir.to_string_lossy().to_string()),
            github: None,
            color: "#1884fc".to_string(),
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

    assert!(!crate::orchestrator::origin_sync::should_poll_origin(&state));
    assert!(
        crate::orchestrator::origin_sync::spawn_origin_sync_poller_with_interval(
            state.clone(),
            std::time::Duration::from_millis(50),
        )
    );
    assert!(
        !crate::orchestrator::origin_sync::spawn_origin_sync_poller(state.clone())
    );
    assert!(
        !crate::orchestrator::origin_sync::spawn_origin_sync_poller_with_interval(
            state.clone(),
            std::time::Duration::from_millis(50),
        )
    );

    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
    assert_ne!(
        git_stdout(&repo_dir, &["rev-parse", "HEAD"]),
        expected_sha
    );

    insert_online_worker(&state, "node_poller", "http://127.0.0.1:1");
    assert!(crate::orchestrator::origin_sync::should_poll_origin(&state));

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if git_stdout(&repo_dir, &["rev-parse", "HEAD"]) == expected_sha {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(git_stdout(&repo_dir, &["rev-parse", "HEAD"]), expected_sha);

    let cached = crate::orchestrator::origin_sync::list_origin_statuses(&state).await;
    let entry = cached.iter().find(|s| s.project_id == project.id).unwrap();
    assert!(matches!(
        entry.hub,
        BaseSyncOutcome::FastForwarded { .. } | BaseSyncOutcome::UpToDate
    ));

    let _ = std::fs::remove_dir_all(&tmp);
}

async fn mock_worker_ws(
    ws: axum::extract::WebSocketUpgrade,
) -> impl IntoResponse {
    ws.on_upgrade(|mut socket| async move {
        while let Some(Ok(_)) = futures_util::StreamExt::next(&mut socket).await {}
    })
}

#[tokio::test]
async fn worker_reconnect_triggers_immediate_repo_sync_and_surfaces_auth_failed() {
    let (_base_url, state, tmp) = spawn_test_server().await;
    let bare_dir = tmp.join("origin.git");
    std::fs::create_dir_all(&bare_dir).unwrap();
    git_sync(&bare_dir, &["init", "--bare"]);

    let repo_dir = tmp.join("hub-repo");
    init_temp_git_repo(&repo_dir);
    let origin_url = bare_dir.to_string_lossy().to_string();
    git_sync(&repo_dir, &["remote", "add", "origin", &origin_url]);
    git_sync(&repo_dir, &["push", "-u", "origin", "main"]);
    let base_sha = git_stdout(&repo_dir, &["rev-parse", "refs/heads/main"]);

    let mock_state = MockWorkerState {
        sync_origin_hits: Arc::new(AtomicUsize::new(0)),
        seed_origin_hits: Arc::new(AtomicUsize::new(0)),
        bundle_hits: Arc::new(AtomicUsize::new(0)),
        last_sync_req: Arc::new(Mutex::new(None)),
        sync_origin_mode: Arc::new(Mutex::new(MockSyncMode::Success {
            refs: BTreeMap::from([("refs/heads/main".to_string(), base_sha.clone())]),
            origin: OriginSync::FastForwarded {
                from: "0000000".to_string(),
                to: base_sha.clone(),
            },
        })),
    };

    let worker_app = Router::new()
        .route("/worker/session", get(mock_worker_ws))
        .route("/worker/repos/{id}/sync-origin", post(mock_sync_origin))
        .with_state(mock_state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let worker_addr = listener.local_addr().unwrap();
    let worker_handle = tokio::spawn(async move {
        axum::serve(listener, worker_app).await.unwrap();
    });

    insert_online_worker(&state, "node_reconn", &format!("http://{worker_addr}"));

    let project = state
        .db
        .create_project(CreateProjectReq {
            name: "ReconnectSync".to_string(),
            description: String::new(),
            path: Some(repo_dir.to_string_lossy().to_string()),
            github: None,
            color: "#1884fc".to_string(),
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

    let mut events_rx = state.events.subscribe();
    state
        .workers
        .ensure_connection(state.clone(), "node_reconn".to_string())
        .await;

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if mock_state.sync_origin_hits.load(Ordering::SeqCst) >= 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(mock_state.sync_origin_hits.load(Ordering::SeqCst), 1);

    let mut saw_fast_forwarded = false;
    while let Ok(Ok(ev)) =
        tokio::time::timeout(std::time::Duration::from_millis(500), events_rx.recv()).await
    {
        if let crate::events::ServerEvent::OrchestratorEvent(
            crate::orchestrator::OrchEvent::ProjectOriginStatus {
                project_id,
                workers,
                ..
            },
        ) = ev
        {
            if project_id == project.id
                && workers.iter().any(|(id, o)| {
                    id == "node_reconn" && matches!(o, OriginSync::FastForwarded { .. })
                })
            {
                saw_fast_forwarded = true;
                break;
            }
        }
    }
    assert!(saw_fast_forwarded);

    *mock_state.sync_origin_mode.lock().unwrap() = MockSyncMode::Success {
        refs: BTreeMap::new(),
        origin: OriginSync::AuthFailed {
            error: "ssh key rejected".to_string(),
        },
    };
    state.workers.disconnect_node("node_reconn").await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    state
        .workers
        .ensure_connection(state.clone(), "node_reconn".to_string())
        .await;

    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        if mock_state.sync_origin_hits.load(Ordering::SeqCst) >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    assert_eq!(mock_state.sync_origin_hits.load(Ordering::SeqCst), 2);

    let mut saw_auth_failed = false;
    while let Ok(Ok(ev)) =
        tokio::time::timeout(std::time::Duration::from_millis(500), events_rx.recv()).await
    {
        if let crate::events::ServerEvent::OrchestratorEvent(
            crate::orchestrator::OrchEvent::ProjectOriginStatus {
                project_id,
                workers,
                ..
            },
        ) = ev
        {
            if project_id == project.id
                && workers.iter().any(|(id, o)| {
                    id == "node_reconn"
                        && matches!(o, OriginSync::AuthFailed { error } if error == "ssh key rejected")
                })
            {
                saw_auth_failed = true;
                break;
            }
        }
    }
    assert!(saw_auth_failed);

    state.workers.disconnect_node("node_reconn").await;
    worker_handle.abort();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn bring_home_recovers_from_locked_rebasing_and_bisecting_remote_merge_worktrees() {
    let (_base_url, state, tmp) = spawn_test_server().await;
    let bare_dir = tmp.join("origin.git");
    std::fs::create_dir_all(&bare_dir).unwrap();
    git_sync(&bare_dir, &["init", "--bare"]);

    let hub_repo = tmp.join("hub-repo");
    init_temp_git_repo(&hub_repo);
    std::fs::write(hub_repo.join("shared.txt"), "base\n").unwrap();
    git_sync(&hub_repo, &["add", "-A"]);
    git_sync(&hub_repo, &["commit", "-m", "base shared"]);
    git_sync(
        &hub_repo,
        &["remote", "add", "origin", bare_dir.to_str().unwrap()],
    );
    git_sync(&hub_repo, &["push", "-u", "origin", "main"]);

    let worker_clone = tmp.join("worker-clone");
    git_sync(
        &tmp,
        &[
            "clone",
            bare_dir.to_str().unwrap(),
            worker_clone.to_str().unwrap(),
        ],
    );
    git_sync(&worker_clone, &["config", "user.name", "Worker"]);
    git_sync(&worker_clone, &["config", "user.email", "worker@example.com"]);

    let export_state = MockExportState {
        export_hits: Arc::new(AtomicUsize::new(0)),
        bundle_bytes: Arc::new(Mutex::new(Vec::new())),
        head_sha: Arc::new(Mutex::new(String::new())),
    };
    let worker_app = Router::new()
        .route("/worker/tasks/{id}/export-bundle", post(mock_export_bundle))
        .with_state(export_state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let worker_addr = listener.local_addr().unwrap();
    let worker_handle = tokio::spawn(async move {
        axum::serve(listener, worker_app).await.unwrap();
    });

    insert_online_worker(&state, "node_edge", &format!("http://{worker_addr}"));

    let project = state
        .db
        .create_project(CreateProjectReq {
            name: "RemoteMergeEdgeCases".to_string(),
            description: String::new(),
            path: Some(hub_repo.to_string_lossy().to_string()),
            github: None,
            color: "#1884fc".to_string(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(false),
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: Some("node_edge".to_string()),
            ..Default::default()
        })
        .unwrap();

    let push_bundle = |branch: &str, name: &str| -> String {
        let sha = git_stdout(&worker_clone, &["rev-parse", "HEAD"]);
        let bundle = tmp.join(name);
        git_sync(
            &worker_clone,
            &[
                "bundle",
                "create",
                bundle.to_str().unwrap(),
                &format!("refs/heads/{branch}"),
            ],
        );
        *export_state.bundle_bytes.lock().unwrap() = std::fs::read(&bundle).unwrap();
        *export_state.head_sha.lock().unwrap() = sha.clone();
        sha
    };

    std::fs::write(hub_repo.join("shared.txt"), "main diverged\n").unwrap();
    git_sync(&hub_repo, &["add", "-A"]);
    git_sync(&hub_repo, &["commit", "-m", "main diverged"]);

    git_sync(&worker_clone, &["checkout", "-b", "roger/rebasing-wt", "main"]);
    std::fs::write(worker_clone.join("shared.txt"), "worker v1\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "-m", "worker v1"]);
    push_bundle("roger/rebasing-wt", "rebase-v1.bundle");

    let task_rebase = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Mid-rebase remote merge wt".to_string(),
            goal: "Recover from detached mid-rebase remote-merge worktree".to_string(),
            project_id: Some(project.id.clone()),
            branch: Some("roger/rebasing-wt".to_string()),
            base_branch: Some("main".to_string()),
            agent_id: "claude".to_string(),
            model: "sonnet".to_string(),
            ..Default::default()
        },
    )
    .unwrap();
    let task_rebase = store::update_task(
        &state.db,
        &task_rebase.id,
        UpdateOrchTaskParams {
            node_id: Some(Some("node_edge".to_string())),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();

    state
        .workers
        .export_remote_branch_to_hub(&state, &task_rebase, &project)
        .await
        .unwrap();
    let rebase_wt = state
        .db
        .worktrees_dir
        .join(format!("remote-merge-{}", task_rebase.id));
    std::fs::create_dir_all(&state.db.worktrees_dir).unwrap();
    git_sync(
        &hub_repo,
        &[
            "worktree",
            "add",
            rebase_wt.to_str().unwrap(),
            "roger/rebasing-wt",
        ],
    );
    let rebase_out = std::process::Command::new("git")
        .arg("-C")
        .arg(&rebase_wt)
        .args(["rebase", "main"])
        .output()
        .unwrap();
    assert!(!rebase_out.status.success());

    std::fs::write(worker_clone.join("shared.txt"), "worker v2\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "--amend", "-m", "worker v2"]);
    let expected_rebase_sha = push_bundle("roger/rebasing-wt", "rebase-v2.bundle");

    let changed_rebase = state
        .workers
        .export_remote_branch_to_hub(&state, &task_rebase, &project)
        .await
        .unwrap();
    assert!(changed_rebase);
    assert!(!rebase_wt.exists());
    assert_eq!(
        git_stdout(&hub_repo, &["rev-parse", "refs/heads/roger/rebasing-wt"]),
        expected_rebase_sha
    );

    git_sync(&worker_clone, &["checkout", "-b", "roger/locked-wt", "main"]);
    std::fs::write(worker_clone.join("locked.txt"), "locked v1\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "-m", "locked v1"]);
    push_bundle("roger/locked-wt", "locked-v1.bundle");

    let task_locked = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Locked remote merge wt".to_string(),
            goal: "Recover from locked and missing-locked remote-merge worktree".to_string(),
            project_id: Some(project.id.clone()),
            branch: Some("roger/locked-wt".to_string()),
            base_branch: Some("main".to_string()),
            agent_id: "claude".to_string(),
            model: "sonnet".to_string(),
            ..Default::default()
        },
    )
    .unwrap();
    let task_locked = store::update_task(
        &state.db,
        &task_locked.id,
        UpdateOrchTaskParams {
            node_id: Some(Some("node_edge".to_string())),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();

    state
        .workers
        .export_remote_branch_to_hub(&state, &task_locked, &project)
        .await
        .unwrap();
    let locked_wt = state
        .db
        .worktrees_dir
        .join(format!("remote-merge-{}", task_locked.id));
    git_sync(
        &hub_repo,
        &[
            "worktree",
            "add",
            locked_wt.to_str().unwrap(),
            "roger/locked-wt",
        ],
    );
    git_sync(
        &hub_repo,
        &["worktree", "lock", "--reason", "stale", locked_wt.to_str().unwrap()],
    );

    std::fs::write(worker_clone.join("locked.txt"), "locked v2\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "--amend", "-m", "locked v2"]);
    let expected_locked_sha = push_bundle("roger/locked-wt", "locked-v2.bundle");

    let changed_locked = state
        .workers
        .export_remote_branch_to_hub(&state, &task_locked, &project)
        .await
        .unwrap();
    assert!(changed_locked);
    assert!(!locked_wt.exists());
    assert_eq!(
        git_stdout(&hub_repo, &["rev-parse", "refs/heads/roger/locked-wt"]),
        expected_locked_sha
    );

    git_sync(
        &hub_repo,
        &[
            "worktree",
            "add",
            locked_wt.to_str().unwrap(),
            "roger/locked-wt",
        ],
    );
    git_sync(&hub_repo, &["worktree", "lock", locked_wt.to_str().unwrap()]);
    std::fs::remove_dir_all(&locked_wt).unwrap();

    std::fs::write(worker_clone.join("locked.txt"), "locked v3\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "--amend", "-m", "locked v3"]);
    let expected_locked_v3 = push_bundle("roger/locked-wt", "locked-v3.bundle");

    let changed_locked_missing = state
        .workers
        .export_remote_branch_to_hub(&state, &task_locked, &project)
        .await
        .unwrap();
    assert!(changed_locked_missing);
    assert_eq!(
        git_stdout(&hub_repo, &["rev-parse", "refs/heads/roger/locked-wt"]),
        expected_locked_v3
    );

    git_sync(&worker_clone, &["checkout", "-b", "roger/bisect-wt", "main"]);
    for step in 1..=3 {
        std::fs::write(worker_clone.join("bisect.txt"), format!("step {step}\n")).unwrap();
        git_sync(&worker_clone, &["add", "-A"]);
        git_sync(&worker_clone, &["commit", "-m", &format!("bisect {step}")]);
    }
    push_bundle("roger/bisect-wt", "bisect-v1.bundle");

    let task_bisect = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Mid-bisect remote merge wt".to_string(),
            goal: "Recover from detached mid-bisect remote-merge worktree".to_string(),
            project_id: Some(project.id.clone()),
            branch: Some("roger/bisect-wt".to_string()),
            base_branch: Some("main".to_string()),
            agent_id: "claude".to_string(),
            model: "sonnet".to_string(),
            ..Default::default()
        },
    )
    .unwrap();
    let task_bisect = store::update_task(
        &state.db,
        &task_bisect.id,
        UpdateOrchTaskParams {
            node_id: Some(Some("node_edge".to_string())),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();

    state
        .workers
        .export_remote_branch_to_hub(&state, &task_bisect, &project)
        .await
        .unwrap();
    let bisect_wt = state
        .db
        .worktrees_dir
        .join(format!("remote-merge-{}", task_bisect.id));
    git_sync(
        &hub_repo,
        &[
            "worktree",
            "add",
            bisect_wt.to_str().unwrap(),
            "roger/bisect-wt",
        ],
    );
    git_sync(&bisect_wt, &["bisect", "start", "HEAD", "HEAD~2"]);

    std::fs::write(worker_clone.join("bisect.txt"), "step 4\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "--amend", "-m", "bisect 4"]);
    let expected_bisect_sha = push_bundle("roger/bisect-wt", "bisect-v2.bundle");

    let changed_bisect = state
        .workers
        .export_remote_branch_to_hub(&state, &task_bisect, &project)
        .await
        .unwrap();
    assert!(changed_bisect);
    assert!(!bisect_wt.exists());
    assert_eq!(
        git_stdout(&hub_repo, &["rev-parse", "refs/heads/roger/bisect-wt"]),
        expected_bisect_sha
    );

    worker_handle.abort();
    let _ = std::fs::remove_dir_all(&tmp);
}

const BROKEN_TRACKING_REF_BODY: &str = r#"{"error":"fatal: git show-ref: bad ref refs/remotes/origin/roger/broken (0000000000000000000000000000000000000000)"}"#;

#[tokio::test]
async fn sync_project_to_worker_gets_past_a_broken_tracking_ref_on_an_older_worker() {
    let (_base_url, state, tmp) = spawn_test_server().await;
    let origin_dir = tmp.join("origin-broken.git");
    std::fs::create_dir_all(&origin_dir).unwrap();
    git_sync(&origin_dir, &["init", "--bare"]);
    let repo_dir = tmp.join("hub-repo-broken");
    init_temp_git_repo(&repo_dir);
    let origin_url = origin_dir.to_string_lossy().to_string();
    git_sync(&repo_dir, &["remote", "add", "origin", &origin_url]);
    git_sync(&repo_dir, &["push", "-u", "origin", "main"]);
    let base_sha = git_stdout(&repo_dir, &["rev-parse", "refs/heads/main"]);

    let worker_data = tmp.join("older-worker");
    let mirror = worker_data.join("repos").join("mirror.git");
    std::fs::create_dir_all(&mirror).unwrap();
    git_sync(&mirror, &["init", "--bare"]);
    let broken_ref = mirror.join("refs/remotes/origin/roger/broken");
    std::fs::create_dir_all(broken_ref.parent().unwrap()).unwrap();
    std::fs::write(&broken_ref, "").unwrap();

    let sync_body = Arc::new(Mutex::new(BROKEN_TRACKING_REF_BODY.to_string()));
    let sync_body_route = sync_body.clone();
    let uploads = Arc::new(Mutex::new(Vec::<usize>::new()));
    let uploads_route = uploads.clone();
    let worker_app = Router::new()
        .route(
            "/worker/repos/{id}/sync-origin",
            post(move || {
                let body = sync_body_route.lock().unwrap().clone();
                async move { (StatusCode::INTERNAL_SERVER_ERROR, body) }
            }),
        )
        .route(
            "/worker/repos/{id}/bundle",
            post(
                move |Query(q): Query<BTreeMap<String, String>>, body: Bytes| {
                    let worker_data = worker_data.clone();
                    let uploads = uploads_route.clone();
                    async move {
                        uploads.lock().unwrap().push(body.len());
                        let err = crate::worker::git_sync::apply_bundle(
                            &worker_data,
                            "mirror",
                            &body,
                            q.get("base_branch").map(String::as_str),
                            q.get("base_sha").map(String::as_str),
                        )
                        .await
                        .expect_err("the broken ref keeps this worker from listing refs");
                        (
                            StatusCode::INTERNAL_SERVER_ERROR,
                            Json(serde_json::json!({ "error": err })),
                        )
                    }
                },
            ),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let worker_addr = listener.local_addr().unwrap();
    let worker_handle = tokio::spawn(async move {
        axum::serve(listener, worker_app).await.unwrap();
    });
    insert_online_worker(&state, "node_broken", &format!("http://{worker_addr}"));
    let project = state
        .db
        .create_project(CreateProjectReq {
            name: "BrokenRef".to_string(),
            description: String::new(),
            path: Some(repo_dir.to_string_lossy().to_string()),
            github: None,
            color: "#1884fc".to_string(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(false),
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: Some("node_broken".to_string()),
            ..Default::default()
        })
        .unwrap();

    for _ in 0..2 {
        let synced = state
            .workers
            .sync_project_to_worker(&state, "node_broken", &project, "main")
            .await
            .unwrap();
        assert_eq!(synced, base_sha);
        assert_eq!(git_stdout(&mirror, &["rev-parse", "refs/heads/main"]), base_sha);
    }
    let sizes = uploads.lock().unwrap().clone();
    assert_eq!(sizes.len(), 3, "{sizes:?}");
    assert_eq!(sizes[0], 0);
    assert!(sizes[1] > 0);
    assert_eq!(sizes[2], 0, "a commit the worker holds is not sent again");

    *sync_body.lock().unwrap() =
        BROKEN_TRACKING_REF_BODY.replace("refs/remotes/origin/", "refs/heads/");
    let err = state
        .workers
        .sync_project_to_worker(&state, "node_broken", &project, "main")
        .await
        .unwrap_err();
    assert!(err.contains("bad ref refs/heads/roger/broken"), "{err}");
    assert_eq!(uploads.lock().unwrap().len(), 3);

    worker_handle.abort();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn sync_project_to_worker_recovers_from_sync_origin_timeout_and_transient_drop() {
    let (_base_url, state, tmp) = spawn_test_server().await;
    state.workers.set_git_sync_timings_for_test(
        std::time::Duration::from_millis(120),
        std::time::Duration::from_millis(10),
    );

    let bare_dir = tmp.join("origin-timeout.git");
    std::fs::create_dir_all(&bare_dir).unwrap();
    git_sync(&bare_dir, &["init", "--bare"]);

    let repo_dir = tmp.join("hub-repo-timeout");
    init_temp_git_repo(&repo_dir);
    let origin_url = bare_dir.to_string_lossy().to_string();
    git_sync(&repo_dir, &["remote", "add", "origin", &origin_url]);
    git_sync(&repo_dir, &["push", "-u", "origin", "main"]);
    let base_sha = git_stdout(&repo_dir, &["rev-parse", "refs/heads/main"]);

    let timeout_hits = Arc::new(AtomicUsize::new(0));
    let timeout_state = MockWorkerState {
        sync_origin_hits: timeout_hits.clone(),
        seed_origin_hits: Arc::new(AtomicUsize::new(0)),
        bundle_hits: Arc::new(AtomicUsize::new(0)),
        last_sync_req: Arc::new(Mutex::new(None)),
        sync_origin_mode: Arc::new(Mutex::new(MockSyncMode::NotFound)),
    };

    let slow_sync_origin = {
        let hits = timeout_hits.clone();
        move |AxumPath(_id): AxumPath<String>, Json(_req): Json<WorkerRepoSyncReq>| {
            let hits = hits.clone();
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_millis(450)).await;
                StatusCode::OK
            }
        }
    };

    let worker_app = Router::new()
        .route("/worker/repos/{id}/sync-origin", post(slow_sync_origin))
        .route("/worker/repos/{id}/refs", get(mock_get_refs))
        .route("/worker/repos/{id}/seed-origin", post(mock_seed_origin))
        .route("/worker/repos/{id}/bundle", post(mock_upload_bundle))
        .with_state(timeout_state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let worker_addr = listener.local_addr().unwrap();
    let worker_handle = tokio::spawn(async move {
        axum::serve(listener, worker_app).await.unwrap();
    });

    insert_online_worker(&state, "node_timeout", &format!("http://{worker_addr}"));
    let project = state
        .db
        .create_project(CreateProjectReq {
            name: "TimeoutRecover".to_string(),
            description: String::new(),
            path: Some(repo_dir.to_string_lossy().to_string()),
            github: None,
            color: "#1884fc".to_string(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(false),
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: Some("node_timeout".to_string()),
            ..Default::default()
        })
        .unwrap();

    let returned_sha = state
        .workers
        .sync_project_to_worker(&state, "node_timeout", &project, "main")
        .await
        .unwrap();
    assert_eq!(returned_sha, base_sha);
    assert_eq!(timeout_hits.load(Ordering::SeqCst), 1);
    assert_eq!(timeout_state.seed_origin_hits.load(Ordering::SeqCst), 0);
    assert_eq!(timeout_state.bundle_hits.load(Ordering::SeqCst), 1);

    let statuses = crate::orchestrator::origin_sync::list_origin_statuses(&state).await;
    let entry = statuses.iter().find(|s| s.project_id == project.id).unwrap();
    assert!(matches!(
        entry.workers.as_slice(),
        [(id, OriginSync::Unreachable { error })]
            if id == "node_timeout" && error.to_ascii_lowercase().contains("timed out")
    ));
    worker_handle.abort();

    let drop_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let drop_addr = drop_listener.local_addr().unwrap();
    let drop_attempts = Arc::new(AtomicUsize::new(0));
    let drop_attempts_srv = drop_attempts.clone();
    let drop_project_id = project.id.clone();
    let drop_base_sha = base_sha.clone();
    let drop_handle = tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        loop {
            let Ok((mut sock, _)) = drop_listener.accept().await else {
                break;
            };
            let attempt = drop_attempts_srv.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            if attempt == 0 {
                drop(sock);
                continue;
            }
            let body = serde_json::to_string(&WorkerRepoSyncResp {
                refs: WorkerRefsResponse {
                    project_id: drop_project_id.clone(),
                    has_repo: true,
                    refs: BTreeMap::from([("refs/heads/main".to_string(), drop_base_sha.clone())]),
                },
                origin: OriginSync::UpToDate {
                    sha: drop_base_sha.clone(),
                },
            })
            .unwrap();
            let resp = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            let _ = sock.shutdown().await;
        }
    });

    insert_online_worker(&state, "node_drop", &format!("http://{drop_addr}"));
    let retried_sha = state
        .workers
        .sync_project_to_worker(&state, "node_drop", &project, "main")
        .await
        .unwrap();
    assert_eq!(retried_sha, base_sha);
    assert_eq!(drop_attempts.load(Ordering::SeqCst), 2);

    drop_handle.abort();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn execute_remote_turn_marks_worker_offline_when_sync_origin_unreachable() {
    let (_base_url, state, tmp) = spawn_test_server().await;
    state.workers.set_git_sync_timings_for_test(
        std::time::Duration::from_millis(150),
        std::time::Duration::from_millis(10),
    );

    let bare_dir = tmp.join("origin-offline.git");
    std::fs::create_dir_all(&bare_dir).unwrap();
    git_sync(&bare_dir, &["init", "--bare"]);

    let repo_dir = tmp.join("hub-repo-offline");
    init_temp_git_repo(&repo_dir);
    let origin_url = bare_dir.to_string_lossy().to_string();
    git_sync(&repo_dir, &["remote", "add", "origin", &origin_url]);
    git_sync(&repo_dir, &["push", "-u", "origin", "main"]);

    let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed_addr = unused.local_addr().unwrap();
    drop(unused);

    insert_online_worker(&state, "node_down", &format!("http://{closed_addr}"));
    let project = state
        .db
        .create_project(CreateProjectReq {
            name: "OfflineCheck".to_string(),
            description: String::new(),
            path: Some(repo_dir.to_string_lossy().to_string()),
            github: None,
            color: "#1884fc".to_string(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(false),
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: Some("node_down".to_string()),
            ..Default::default()
        })
        .unwrap();
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Offline worker dispatch".to_string(),
            goal: "Queue instead of failing when worker drops".to_string(),
            project_id: Some(project.id.clone()),
            agent_id: "claude".to_string(),
            model: "sonnet".to_string(),
            ..Default::default()
        },
    )
    .unwrap();

    let (acp_tx, _acp_rx) = mpsc::channel(8);
    let (_cancel_tx, cancel_rx) = oneshot::channel();
    let err = state
        .workers
        .execute_remote_turn(
            state.clone(),
            task,
            "run_offline".to_string(),
            "node_down".to_string(),
            "do work".to_string(),
            String::new(),
            acp_tx,
            cancel_rx,
        )
        .await
        .unwrap_err();
    assert!(
        crate::orchestrator::nodes::is_worker_offline_error(&err),
        "expected WORKER_OFFLINE error, got: {err}"
    );
    let node = state.db.get_worker_node("node_down").unwrap().unwrap();
    assert_eq!(node.status, WorkerNodeStatus::Offline);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn export_remote_branch_resets_clean_managed_worktree_on_rebase_and_preserves_dirty_or_external_worktree()
{
    let (_base_url, state, tmp) = spawn_test_server().await;
    let bare_dir = tmp.join("origin.git");
    std::fs::create_dir_all(&bare_dir).unwrap();
    git_sync(&bare_dir, &["init", "--bare"]);

    let hub_repo = tmp.join("hub-repo");
    init_temp_git_repo(&hub_repo);
    let origin_url = bare_dir.to_string_lossy().to_string();
    git_sync(&hub_repo, &["remote", "add", "origin", &origin_url]);
    git_sync(&hub_repo, &["push", "-u", "origin", "main"]);

    let worker_clone = tmp.join("worker-clone");
    git_sync(
        &tmp,
        &["clone", &origin_url, worker_clone.to_str().unwrap()],
    );
    git_sync(&worker_clone, &["config", "user.name", "Worker"]);
    git_sync(&worker_clone, &["config", "user.email", "worker@example.com"]);

    #[derive(Clone, Default)]
    struct ExportState {
        bundle_bytes: Arc<Mutex<Vec<u8>>>,
        head_sha: Arc<Mutex<String>>,
    }
    let export_state = ExportState::default();
    let app = Router::new()
        .route(
            "/worker/tasks/{task_id}/export-bundle",
            post(|axum::extract::State(st): axum::extract::State<ExportState>| async move {
                let bytes = st.bundle_bytes.lock().unwrap().clone();
                let sha = st.head_sha.lock().unwrap().clone();
                (
                    axum::http::StatusCode::OK,
                    [
                        ("x-roger-head-sha", sha),
                        ("x-roger-has-changes", "true".to_string()),
                    ],
                    bytes,
                )
            }),
        )
        .with_state(export_state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let worker_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    insert_online_worker(&state, "node_rebase", &format!("http://{addr}"));
    let project = state
        .db
        .create_project(CreateProjectReq {
            name: "RebaseFetch".to_string(),
            description: String::new(),
            path: Some(hub_repo.to_string_lossy().to_string()),
            github: None,
            color: "#1884fc".to_string(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(false),
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: Some("node_rebase".to_string()),
            ..Default::default()
        })
        .unwrap();

    git_sync(&worker_clone, &["checkout", "-b", "roger/managed-rebase", "main"]);
    std::fs::write(worker_clone.join("note.txt"), "v1\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "-m", "v1"]);
    git_sync(&worker_clone, &["push", "origin", "roger/managed-rebase"]);

    let managed_wt = state
        .db
        .worktrees_dir
        .join("RebaseFetch")
        .join("managed-rebase");
    std::fs::create_dir_all(managed_wt.parent().unwrap()).unwrap();
    let task_managed = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Managed worktree rebase".to_string(),
            goal: "Reset clean Roger-managed worktree when worker amends".to_string(),
            project_id: Some(project.id.clone()),
            branch: Some("roger/managed-rebase".to_string()),
            base_branch: Some("main".to_string()),
            worktree_path: Some(managed_wt.to_string_lossy().to_string()),
            agent_id: "claude".to_string(),
            model: "sonnet".to_string(),
            ..Default::default()
        },
    )
    .unwrap();
    let task_managed = store::update_task(
        &state.db,
        &task_managed.id,
        UpdateOrchTaskParams {
            node_id: Some(Some("node_rebase".to_string())),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();

    state
        .workers
        .export_remote_branch_to_hub(&state, &task_managed, &project)
        .await
        .unwrap();
    git_sync(
        &hub_repo,
        &[
            "worktree",
            "add",
            managed_wt.to_str().unwrap(),
            "roger/managed-rebase",
        ],
    );

    std::fs::write(worker_clone.join("note.txt"), "v2 amended\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "--amend", "-m", "v2 amended"]);
    git_sync(
        &worker_clone,
        &["push", "--force", "origin", "roger/managed-rebase"],
    );
    let expected_v2 = git_stdout(&worker_clone, &["rev-parse", "HEAD"]);

    let changed = state
        .workers
        .export_remote_branch_to_hub(&state, &task_managed, &project)
        .await
        .unwrap();
    assert!(changed);
    assert_eq!(git_stdout(&managed_wt, &["rev-parse", "HEAD"]), expected_v2);
    assert_eq!(
        std::fs::read_to_string(managed_wt.join("note.txt")).unwrap(),
        "v2 amended\n"
    );

    std::fs::write(managed_wt.join("dirty.txt"), "keep local edit\n").unwrap();
    std::fs::write(worker_clone.join("note.txt"), "v3 amended\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "--amend", "-m", "v3 amended"]);
    git_sync(
        &worker_clone,
        &["push", "--force", "origin", "roger/managed-rebase"],
    );
    let bundle_v3 = tmp.join("v3.bundle");
    git_sync(
        &worker_clone,
        &[
            "bundle",
            "create",
            bundle_v3.to_str().unwrap(),
            "refs/heads/roger/managed-rebase",
        ],
    );
    *export_state.bundle_bytes.lock().unwrap() = std::fs::read(&bundle_v3).unwrap();
    *export_state.head_sha.lock().unwrap() = git_stdout(&worker_clone, &["rev-parse", "HEAD"]);

    let dirty_err = state
        .workers
        .export_remote_branch_to_hub(&state, &task_managed, &project)
        .await
        .unwrap_err();
    assert!(
        dirty_err.contains("cannot fast-forward"),
        "expected refusal on dirty managed worktree, got: {dirty_err}"
    );
    assert_eq!(
        std::fs::read_to_string(managed_wt.join("dirty.txt")).unwrap(),
        "keep local edit\n"
    );
    assert_eq!(git_stdout(&managed_wt, &["rev-parse", "HEAD"]), expected_v2);

    git_sync(&worker_clone, &["checkout", "-b", "roger/ext-rebase", "main"]);
    std::fs::write(worker_clone.join("ext.txt"), "ext v1\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "-m", "ext v1"]);
    git_sync(&worker_clone, &["push", "origin", "roger/ext-rebase"]);

    let task_ext = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "External worktree rebase".to_string(),
            goal: "Never reset an external user worktree on divergence".to_string(),
            project_id: Some(project.id.clone()),
            branch: Some("roger/ext-rebase".to_string()),
            base_branch: Some("main".to_string()),
            agent_id: "claude".to_string(),
            model: "sonnet".to_string(),
            ..Default::default()
        },
    )
    .unwrap();
    let task_ext = store::update_task(
        &state.db,
        &task_ext.id,
        UpdateOrchTaskParams {
            node_id: Some(Some("node_rebase".to_string())),
            ..Default::default()
        },
    )
    .unwrap()
    .unwrap();
    state
        .workers
        .export_remote_branch_to_hub(&state, &task_ext, &project)
        .await
        .unwrap();
    let ext_wt = tmp.join("user-external-wt");
    git_sync(
        &hub_repo,
        &[
            "worktree",
            "add",
            ext_wt.to_str().unwrap(),
            "roger/ext-rebase",
        ],
    );
    let ext_v1_sha = git_stdout(&ext_wt, &["rev-parse", "HEAD"]);

    std::fs::write(worker_clone.join("ext.txt"), "ext v2 amended\n").unwrap();
    git_sync(&worker_clone, &["add", "-A"]);
    git_sync(&worker_clone, &["commit", "--amend", "-m", "ext v2"]);
    git_sync(
        &worker_clone,
        &["push", "--force", "origin", "roger/ext-rebase"],
    );
    let ext_bundle = tmp.join("ext-v2.bundle");
    git_sync(
        &worker_clone,
        &[
            "bundle",
            "create",
            ext_bundle.to_str().unwrap(),
            "refs/heads/roger/ext-rebase",
        ],
    );
    *export_state.bundle_bytes.lock().unwrap() = std::fs::read(&ext_bundle).unwrap();
    *export_state.head_sha.lock().unwrap() = git_stdout(&worker_clone, &["rev-parse", "HEAD"]);

    let ext_err = state
        .workers
        .export_remote_branch_to_hub(&state, &task_ext, &project)
        .await
        .unwrap_err();
    assert!(
        ext_err.contains("cannot fast-forward"),
        "expected refusal on external worktree, got: {ext_err}"
    );
    assert_eq!(git_stdout(&ext_wt, &["rev-parse", "HEAD"]), ext_v1_sha);

    worker_handle.abort();
    let _ = std::fs::remove_dir_all(&tmp);
}
