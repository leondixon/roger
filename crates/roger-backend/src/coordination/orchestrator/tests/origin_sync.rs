use super::fixtures::{git_sync, init_temp_git_repo, spawn_test_server};
use crate::app::AppState;
use crate::coordination::orchestrator::nodes::{
    worker_token_secret_key, NodePlacement, WorkerNodeManager,
};
use crate::coordination::orchestrator::store::{self, CreateOrchTaskParams, UpdateOrchTaskParams};
use crate::models::{CreateProjectReq, NodeRoutingMode};
use crate::worker::protocol::{
    WorkerCapabilities, WorkerNodeRecord, WorkerNodeStatus, WorkerRefsResponse, WorkerRepoSyncReq,
    WorkerRepoSyncResp, WorkerSeedOriginReq, WorkerTelemetry,
};
use axum::body::Bytes;
use axum::extract::{Path as AxumPath, State as AxumState};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use roger_protocol::{BaseSyncOutcome, OriginSync, ProjectOriginStatus};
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
        name: "Mock Worker".to_string(),
        tailscale_url: url.to_string(),
        token_secret_key: secret_key,
        enabled: true,
        auto_sync_configs: false,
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
            color: "#1884fc".to_string(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(false),
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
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

    let statuses = crate::coordination::orchestrator::origin_sync::list_origin_statuses(&state).await;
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
    let (base_url, state, tmp) = spawn_test_server().await;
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
            color: "#1884fc".to_string(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(false),
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: Some("node_1".to_string()),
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

    let status_resp: Vec<ProjectOriginStatus> = reqwest::Client::new()
        .get(format!("{base_url}/api/projects/origin-status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let entry = status_resp
        .iter()
        .find(|s| s.project_id == project.id)
        .expect("origin status present in HTTP response");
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

    let cached = crate::coordination::orchestrator::origin_sync::list_origin_statuses(&state).await;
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
            color: "#1884fc".to_string(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(false),
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: Some("node_export".to_string()),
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
