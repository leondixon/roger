use roger_db::{Database, PersistedAcpSession};
use roger_backend_models::events::{CoreEvent, CoreEventHub};
use roger_protocol::ToolId;
use roger_mcp::registry::McpRegistry;
use roger_backend_models::models::{ChatMessage, GitDiffResponse, PermissionDecisionReq, Project};
use roger_runtime::acp_manager::{
    AcpSessionManager, AcpStreamEvent, AcpTurnRequest, SessionTokenStore,
};
use roger_runtime::agent_registry::AgentRegistry;
use roger_runtime::compute_monitor::{
    ComputeMonitor, RawComputeSample, WorkerLoadSnapshot, STARVATION_RAM_SAFETY_CAP_PCT,
};
use roger_runtime::process_tree::ProcessSnapshot;
use roger_runtime::providers;
use crate::config_sync;
use crate::exec::{self, ExecStore};
use crate::git_sync;
use crate::github_tokens;
use crate::mcp_proxy::{ProxiedHttpResponse, WorkerMcpProxy};
use crate::outbox::{self, Outbox, TurnTranscript};
use crate::protocol::{
    validate_runtime_env_name, CatchUp, CheckoutState, FinishedTurn, HubToWorkerFrame, LoadStage,
    OriginSync, RemoteTurnDispatch, ReturnReport, TurnRef, WorkerAgentCapability, WorkerCapabilities, WorkerCheckoutReq,
    WorkerCheckoutResp, WorkerConfigSyncBundle, WorkerCreateTerminalReq, WorkerHeartbeat,
    WorkerNodeStatus, WorkerProbeResponse, WorkerPushBranchReq, WorkerRepoSyncReq,
    WorkerSeedOriginReq, WorkerSetProjectsRootReq, WorkerSetRepoPathReq, WorkerSetRuntimeEnvReq,
    WorkerSetRuntimeEnvResp, WorkerTelemetry, WorkerToHubFrame, WorkerUpdateFromGitReq,
    WorkerUpdateFromGitResp, TURN_OUTCOME_PAUSED_FOR_LOAD, TURN_OUTCOME_SAFEGUARD_BLOCKED,
    MAX_SESSION_FRAME_BYTES, WORKER_PROTOCOL_VERSION,
};
use crate::terminals::WorkerTerminalManager;
use roger_workspace::git_diff::{capture_worktree_diff, empty_worktree_trash};
use axum::{
    body::Bytes,
    extract::{
        ws::{close_code, CloseFrame, Message, WebSocket, WebSocketUpgrade},
        DefaultBodyLimit, Path as AxumPath, Query, State,
    },
    http::{header, HeaderValue, Method, Request, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
    Json, Router,
};
use crate::boot_guard;
use crate::self_update::{self, UpdateTarget};
use base64::Engine;
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use roger_backend_models::worker_types::AgentProblem;
use roger_workspace::checkout::{
    ensure_checkout, expand_projects_root, validate_and_prepare_projects_root, CheckoutFailure,
    CheckoutProgressCallback, CheckoutRequest, DEFAULT_WORKER_PROJECTS_ROOT,
};
use roger_workspace::github::github_owner;
use rusqlite::OptionalExtension;
use serde::Deserialize;
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, watch, Mutex, Notify};

const MAX_BUNDLE_BODY_BYTES: usize = 256 * 1024 * 1024;
const MAX_PULL_MEDIA_BYTES: u64 = 512 * 1024 * 1024;
const HEARTBEAT_INTERVAL_SECS: u64 = 3;
const LOAD_SAMPLE_INTERVAL_SECS: u64 = 3;
const DELTA_FLUSH_MS: u64 = 200;
const AGENT_CAPS_CACHE_TTL_SECS: u64 = 60;
const WORKER_SAFETY_CAP_TURNS: u32 = 32;
const TURN_PAUSE_COOLDOWN: Duration = Duration::from_secs(30);

#[derive(Debug, Clone)]
enum TurnCancelReason {
    UserCancel,
    PausedForLoad(String),
}

struct ActiveTurn {
    started_at: Instant,
    may_pause: bool,
    cancel_tx: Option<oneshot::Sender<()>>,
    cancel_reason: Arc<std::sync::Mutex<Option<TurnCancelReason>>>,
    pre_cancel_processes: Arc<Mutex<Option<ProcessSnapshot>>>,
}

#[derive(Clone)]
pub struct WorkerServerConfig {
    pub node_id: String,
    pub worker_name: String,
    pub bind_ip: IpAddr,
    pub port: u16,
    pub data_dir: PathBuf,
    pub token: String,
    pub max_concurrent_tasks: u32,
    pub max_heavy_commands: u32,
    pub register_mock_agent: bool,
    pub update_target: Option<UpdateTarget>,
    pub source_dir: Option<PathBuf>,
    pub allow_terminals: bool,
    pub config_path: Option<PathBuf>,
    pub projects_root: Option<String>,
}

const MERGED_REMOVAL_INTERVAL: Duration = Duration::from_secs(60 * 60);

type TaskWorktreeEntry = (String, String, String, PathBuf);

struct RunningTurn {
    run_id: String,
    cancelled: Arc<AtomicBool>,
}

#[derive(Default)]
struct AgentCapsCache {
    caps: Option<Vec<WorkerAgentCapability>>,
    missing_tools: Vec<ToolId>,
    captured_at: Option<Instant>,
    refreshing: bool,
    needs_reprobe: bool,
}

impl AgentCapsCache {
    fn note_missing_tools(&mut self, missing: Vec<ToolId>) {
        if !missing.is_empty() && missing != self.missing_tools {
            let names: Vec<_> = missing.iter().map(|tool| tool.name()).collect();
            eprintln!(
                "[worker] missing tools: {}. Install them with `roger-backend tools install`.",
                names.join(", ")
            );
        }
        self.missing_tools = missing;
    }
}

async fn find_missing_tools() -> Vec<ToolId> {
    match tokio::task::spawn_blocking(roger_runtime::toolchain::missing_tools).await {
        Ok(missing) => missing,
        Err(e) => {
            eprintln!("[worker] the check for missing tools stopped: {e}");
            Vec::new()
        }
    }
}

struct AgentCapsRefreshGuard {
    cache: Arc<std::sync::Mutex<AgentCapsCache>>,
    disarmed: bool,
}

impl Drop for AgentCapsRefreshGuard {
    fn drop(&mut self) {
        if !self.disarmed {
            let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            guard.refreshing = false;
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
type TestAgentCapsProbe = Arc<
    dyn Fn() -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Vec<WorkerAgentCapability>> + Send>,
        > + Send
        + Sync,
>;

#[derive(Clone)]
pub struct WorkerServerState {
    pub node_id: String,
    pub worker_token: Arc<String>,
    pub data_dir: PathBuf,
    pub db: Database,
    pub agents: AgentRegistry,
    pub mcp: McpRegistry,
    pub acp_manager: AcpSessionManager,
    pub session_tokens: SessionTokenStore,
    pub events: CoreEventHub,
    pub compute: Arc<ComputeMonitor>,
    pub mcp_proxy: WorkerMcpProxy,
    pub proxy_port: u16,
    pub allow_terminals: bool,
    pub terminals: WorkerTerminalManager,
    update_target: Option<UpdateTarget>,
    source_dir: Option<PathBuf>,
    config_path: Option<PathBuf>,
    projects_root: Arc<RwLock<PathBuf>>,
    can_git_update: bool,
    git_update_lock: Arc<Mutex<()>>,
    #[cfg(test)]
    pub(crate) toolchain_override: Arc<std::sync::Mutex<Option<crate::git_build::Toolchain>>>,
    active_tasks: Arc<Mutex<HashMap<String, ActiveTurn>>>,
    last_turn_pause_at: Arc<Mutex<Option<Instant>>>,
    turn_locks: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
    /// why: git cannot create or change one repository from two turns at once.
    repo_writes: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
    task_worktrees: Arc<Mutex<HashMap<String, TaskWorktreeEntry>>>,
    ws_outbound: Arc<RwLock<Option<mpsc::UnboundedSender<WorkerToHubFrame>>>>,
    /// why: every dispatched turn, including one still preparing its worktree.
    running_turns: Arc<std::sync::Mutex<HashMap<String, RunningTurn>>>,
    outbox: Outbox,
    pub execs: ExecStore,
    ws_shutdown: watch::Sender<Option<String>>,
    ws_session_closed: Arc<Notify>,
    cached_agent_caps: Arc<std::sync::Mutex<AgentCapsCache>>,
    #[cfg(any(test, feature = "test-support"))]
    agent_caps_probe_override: Arc<std::sync::Mutex<Option<TestAgentCapsProbe>>>,
}

const AGENT_PROBLEM_DETAIL_CHARS: usize = 300;

fn agent_capability(id: &str, check: roger_backend_models::models::IntegrationCheck) -> WorkerAgentCapability {
    WorkerAgentCapability {
        id: id.to_string(),
        available: check.available,
        version: check.version,
        logged_in: check.available,
        problem: check.problem.map(|kind| AgentProblem {
            kind,
            detail: check.detail.chars().take(AGENT_PROBLEM_DETAIL_CHARS).collect(),
        }),
    }
}

impl WorkerServerState {
    pub async fn new(cfg: WorkerServerConfig) -> Result<(Self, tokio::task::JoinHandle<()>), String> {
        git_sync::cleanup_stale_temp_bundles(&cfg.data_dir);
        let db = Database::open(&cfg.data_dir)?;
        let task_worktrees = load_task_worktrees(&db)?;
        db.with_conn(|conn| {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS repo_checkouts (
                    repo_id TEXT PRIMARY KEY,
                    path TEXT NOT NULL,
                    reused INTEGER NOT NULL,
                    created_at TEXT NOT NULL
                );",
            )
            .map_err(|e| format!("init repo_checkouts table: {e}"))
        })?;
        let resolved_projects_root = cfg
            .projects_root
            .as_deref()
            .and_then(|raw| expand_projects_root(raw).ok())
            .or_else(|| expand_projects_root(DEFAULT_WORKER_PROJECTS_ROOT).ok())
            .unwrap_or_else(|| PathBuf::from(DEFAULT_WORKER_PROJECTS_ROOT));
        let agents = AgentRegistry::open(&cfg.data_dir)?;
        if cfg.register_mock_agent {
            register_mock_agent(&agents)?;
        }
        let mcp = McpRegistry::open(&cfg.data_dir)?;
        let initial_settings = db.get_settings().unwrap_or_default();
        roger_runtime::build_slots::install(&cfg.data_dir, &initial_settings);
        roger_mcp::vault::drops::DropFileStore::new(&cfg.data_dir).shred_leftover_handovers();
        let session_tokens = SessionTokenStore::new();
        let events = CoreEventHub::new();
        let compute = Arc::new(ComputeMonitor::new());
        let mcp_proxy = WorkerMcpProxy::with_data_dir(session_tokens.clone(), cfg.data_dir.clone());
        let (proxy_port, proxy_handle) = mcp_proxy.spawn().await?;
        let acp_manager = AcpSessionManager::new(
            db.clone(),
            agents.clone(),
            Arc::new(mcp.clone()),
            session_tokens.clone(),
            Arc::new(events.clone()),
            proxy_port,
        );

        let _ = (cfg.max_concurrent_tasks, cfg.max_heavy_commands);
        let can_git_update = cfg.update_target.is_some() && self_update::has_git_and_cargo();
        let state = Self {
            node_id: cfg.node_id,
            worker_token: Arc::new(cfg.token),
            data_dir: cfg.data_dir.clone(),
            db,
            agents,
            mcp,
            acp_manager,
            session_tokens,
            events,
            compute,
            mcp_proxy,
            proxy_port,
            allow_terminals: cfg.allow_terminals,
            terminals: WorkerTerminalManager::new().in_data_dir(cfg.data_dir.clone()),
            update_target: cfg.update_target,
            source_dir: cfg.source_dir,
            config_path: cfg.config_path,
            projects_root: Arc::new(RwLock::new(resolved_projects_root)),
            can_git_update,
            git_update_lock: Arc::new(Mutex::new(())),
            #[cfg(test)]
            toolchain_override: Arc::default(),
            active_tasks: Arc::new(Mutex::new(HashMap::new())),
            last_turn_pause_at: Arc::new(Mutex::new(None)),
            turn_locks: Arc::new(Mutex::new(HashMap::new())),
            repo_writes: Arc::new(Mutex::new(HashMap::new())),
            task_worktrees: Arc::new(Mutex::new(task_worktrees)),
            ws_outbound: Arc::new(RwLock::new(None)),
            running_turns: Arc::default(),
            outbox: Outbox::new(&cfg.data_dir),
            execs: ExecStore::new(&cfg.data_dir),
            ws_shutdown: watch::channel(None).0,
            ws_session_closed: Arc::new(Notify::new()),
            cached_agent_caps: Arc::new(std::sync::Mutex::new(AgentCapsCache::default())),
            #[cfg(any(test, feature = "test-support"))]
            agent_caps_probe_override: Arc::new(std::sync::Mutex::new(None)),
        };
        Ok((state, proxy_handle))
    }

    fn toolchain(&self) -> crate::git_build::Toolchain {
        #[cfg(test)]
        if let Some(tools) = self
            .toolchain_override
            .lock()
            .ok()
            .and_then(|tools| tools.clone())
        {
            return tools;
        }
        crate::git_build::Toolchain::system()
    }

    fn hostname() -> String {
        std::env::var("HOSTNAME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(sysinfo::System::host_name)
            .unwrap_or_else(|| "roger-worker".to_string())
    }

    pub async fn repo_write_lock(&self, key: &str) -> Arc<Mutex<()>> {
        let mut guard = self.repo_writes.lock().await;
        guard
            .entry(key.to_string())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    fn projects_root_path(&self) -> PathBuf {
        self.projects_root
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|e| e.into_inner().clone())
    }

    fn projects_root_string(&self) -> String {
        self.projects_root_path().to_string_lossy().to_string()
    }

    fn send_ws_frame(&self, frame: WorkerToHubFrame) {
        if let Some(tx) = self.ws_outbound.read().ok().and_then(|guard| guard.clone()) {
            let _ = tx.send(frame);
        }
    }

    fn upsert_repo_checkout(
        &self,
        repo_id: &str,
        path: &str,
        reused: bool,
    ) -> Result<(), String> {
        let now = Utc::now().to_rfc3339();
        let reused_int: i64 = if reused { 1 } else { 0 };
        self.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO repo_checkouts (repo_id, path, reused, created_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(repo_id) DO UPDATE SET
                   path = excluded.path,
                   reused = excluded.reused",
                rusqlite::params![repo_id, path, reused_int, now],
            )
            .map_err(|e| format!("save repo_checkout: {e}"))?;
            Ok(())
        })
    }

    fn get_repo_checkout(&self, repo_id: &str) -> Result<Option<(String, bool)>, String> {
        self.db.with_conn(|conn| {
            let mut stmt = conn
                .prepare("SELECT path, reused FROM repo_checkouts WHERE repo_id = ?1")
                .map_err(|e| format!("query repo_checkout: {e}"))?;
            let mut rows = stmt
                .query(rusqlite::params![repo_id])
                .map_err(|e| format!("query repo_checkout: {e}"))?;
            if let Some(row) = rows
                .next()
                .map_err(|e| format!("read repo_checkout: {e}"))?
            {
                let path: String = row.get(0).map_err(|e| format!("read path: {e}"))?;
                let reused: i64 = row.get(1).map_err(|e| format!("read reused: {e}"))?;
                Ok(Some((path, reused != 0)))
            } else {
                Ok(None)
            }
        })
    }

    fn list_repo_checkouts(&self) -> BTreeMap<String, String> {
        self.db
            .with_conn(|conn| {
                let mut stmt = conn
                    .prepare("SELECT repo_id, path FROM repo_checkouts ORDER BY repo_id")
                    .map_err(|e| format!("list repo_checkouts: {e}"))?;
                let rows = stmt
                    .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
                    .map_err(|e| format!("list repo_checkouts: {e}"))?;
                let mut map = BTreeMap::new();
                for pair in rows.flatten() {
                    map.insert(pair.0, pair.1);
                }
                Ok(map)
            })
            .unwrap_or_default()
    }

    pub fn resolve_checkout_path_for_keys(&self, keys: &[&str]) -> Option<PathBuf> {
        for key in keys {
            let trimmed = key.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(Some((path, _))) = self.get_repo_checkout(trimmed) {
                let p = PathBuf::from(path);
                if p.is_dir() {
                    return Some(p);
                }
            }
        }
        None
    }

    fn running_turns(&self) -> std::sync::MutexGuard<'_, HashMap<String, RunningTurn>> {
        self.running_turns.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn deliver_turn_result(
        &self,
        dispatched_on: &mpsc::UnboundedSender<WorkerToHubFrame>,
        turn: FinishedTurn,
    ) {
        let turn = outbox::fit_in_frame(turn);
        // why: held until the turn leaves the running list, so a new session's report, built
        // under the write lock, lists every turn exactly once.
        let session = self.ws_outbound.read().unwrap_or_else(|e| e.into_inner());
        // why: a session never comes back, so still being current means the hub saw it all.
        let steady = session
            .as_ref()
            .is_some_and(|tx| tx.same_channel(dispatched_on) && !tx.is_closed());
        if let Err(e) = self.outbox.save(&turn) {
            eprintln!(
                "[worker] failed to keep the result of run '{}': {e}",
                turn.run_id
            );
        }
        let mut running = self.running_turns();
        if running
            .get(&turn.task_id)
            .is_some_and(|r| r.run_id == turn.run_id)
        {
            running.remove(&turn.task_id);
        }
        drop(running);
        if let Some(tx) = session.as_ref() {
            let frame = if steady {
                WorkerToHubFrame::TaskTurnFinished {
                    task_id: turn.task_id,
                    run_id: turn.run_id,
                    outcome: turn.outcome,
                    acp_session_id: turn.acp_session_id,
                    head_sha: turn.head_sha,
                    dirty: turn.dirty,
                    error: turn.error,
                }
            } else {
                WorkerToHubFrame::TurnRecovered(Box::new(turn))
            };
            let _ = tx.send(frame);
        }
    }

    async fn open_session(&self, tx: &mpsc::UnboundedSender<WorkerToHubFrame>) {
        let worktrees: Vec<String> = self
            .task_worktrees
            .lock()
            .await
            .iter()
            .filter(|(_, (_, _, _, path))| path.is_dir())
            .map(|(task_id, _)| task_id.clone())
            .collect();
        let mut session = self.ws_outbound.write().unwrap_or_else(|e| e.into_inner());
        let running = self
            .running_turns()
            .iter()
            .map(|(task_id, turn)| TurnRef {
                task_id: task_id.clone(),
                run_id: turn.run_id.clone(),
            })
            .collect();
        // why: results go first and one by one, as an older hub reruns what the report leaves out.
        for turn in self.outbox.load() {
            let turn = Box::new(outbox::fit_in_frame(turn));
            let _ = tx.send(WorkerToHubFrame::TurnRecovered(turn));
        }
        let _ = tx.send(WorkerToHubFrame::ReturnReport(Box::new(ReturnReport {
            running,
            finished: Vec::new(),
            worktrees,
        })));
        *session = Some(tx.clone());
    }

    async fn pending_turn_permissions(&self) -> Vec<WorkerToHubFrame> {
        let pending = self.acp_manager.list_pending_permissions().await;
        let running = self.running_turns();
        pending
            .into_iter()
            .filter(|ev| running.contains_key(&ev.chat_id))
            .map(|ev| WorkerToHubFrame::TaskPermissionRequested {
                task_id: ev.chat_id.clone(),
                request_id: ev.id.clone(),
                event: ev,
            })
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn db_for_test(&self) -> &Database {
        &self.db
    }

    async fn remember_task_worktree(&self, task_id: &str, entry: TaskWorktreeEntry) {
        let (project_id, repo_slug, branch, path) = &entry;
        let saved = self.db.with_conn(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO task_worktrees (task_id, project_id, repo_slug, branch, path)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![task_id, project_id, repo_slug, branch, path.to_string_lossy()],
            )
            .map_err(|e| format!("save task worktree: {e}"))
        });
        if let Err(e) = saved {
            eprintln!("[worker] {e}");
        }
        self.task_worktrees
            .lock()
            .await
            .insert(task_id.to_string(), entry);
    }

    async fn forget_task_worktree(&self, task_id: &str) -> Option<TaskWorktreeEntry> {
        let deleted = self.db.with_conn(|conn| {
            conn.execute(
                "DELETE FROM task_worktrees WHERE task_id = ?1",
                rusqlite::params![task_id],
            )
            .map_err(|e| format!("forget task worktree: {e}"))
        });
        if let Err(e) = deleted {
            eprintln!("[worker] {e}");
        }
        self.task_worktrees.lock().await.remove(task_id)
    }

    async fn cleanup_task(&self, task_id: &str) -> Result<(), String> {
        self.cancel_active_turn(task_id).await;
        let _ = self.acp_manager.evict_chat_sessions(task_id).await;
        self.forget_task_worktree(task_id).await;
        self.turn_locks.lock().await.remove(task_id);
        self.mcp_proxy.clear_task_token(task_id);
        self.session_tokens.revoke_for_chat(task_id);
        roger_mcp::vault::drops::DropFileStore::new(&self.data_dir).shred_task_drops(task_id);
        let ro_res =
            cleanup_readonly_worktrees_for_task(&self.data_dir.join("worktrees"), task_id).await;
        let scratch_res = git_sync::cleanup_task_scratch_dir(&self.data_dir, task_id);
        ro_res.and(scratch_res)
    }

    async fn cleanup_branch_worktree(&self, project_id: &str, branch: &str) -> Result<(), String> {
        let checkout_path = self.resolve_checkout_path_for_keys(&[project_id]);
        let lock_key = match checkout_path {
            Some(ref path) => format!("checkout:{}", path.display()),
            None => format!("bare:{project_id}"),
        };
        let lock = self.repo_write_lock(&lock_key).await;
        let _writing = lock.lock().await;
        match checkout_path {
            Some(checkout_path) => {
                git_sync::cleanup_worktree_in_repo(&self.data_dir, &checkout_path, branch).await
            }
            None => git_sync::cleanup_worktree(&self.data_dir, project_id, branch).await,
        }
    }

    async fn remove_task_worktree(&self, task_id: &str) -> Result<(), String> {
        self.cancel_active_turn(task_id).await;
        let turn_lock = self.turn_locks.lock().await.get(task_id).cloned();
        let _ended = match turn_lock.as_ref() {
            Some(lock) => Some(lock.lock().await),
            None => None,
        };
        if self.running_turns().contains_key(task_id) {
            return Ok(());
        }
        let entry = self.task_worktrees.lock().await.get(task_id).cloned();
        if let Some((project_id, _, branch, path)) = entry {
            let shared = self
                .task_worktrees
                .lock()
                .await
                .iter()
                .any(|(other, (_, _, _, p))| other != task_id && *p == path);
            if !project_id.is_empty() && !shared {
                self.cleanup_branch_worktree(&project_id, &branch).await?;
            }
        }
        self.cleanup_task(task_id).await
    }

    async fn note_exported(&self, task_id: &str, head_sha: &str) {
        let saved = self.db.with_conn(|conn| {
            conn.execute(
                "UPDATE task_worktrees SET exported_sha = ?2 WHERE task_id = ?1",
                rusqlite::params![task_id, head_sha],
            )
            .map_err(|e| format!("save exported commit: {e}"))
        });
        if let Err(e) = saved {
            eprintln!("[worker] {e}");
        }
    }

    async fn request_merged_removal(&self, task_id: &str) -> Result<(), String> {
        self.db.with_conn(|conn| {
            conn.execute(
                "UPDATE task_worktrees SET removal_requested_at = ?2 WHERE task_id = ?1",
                rusqlite::params![task_id, Utc::now().to_rfc3339()],
            )
            .map_err(|e| format!("save worktree removal request: {e}"))
        })?;
        self.remove_merged_worktree(task_id).await
    }

    async fn request_merged_branch_removal(
        &self,
        project_id: &str,
        branch: &str,
    ) -> Result<(), String> {
        let task_ids: Vec<String> = self
            .task_worktrees
            .lock()
            .await
            .iter()
            .filter(|(_, (p, _, b, _))| p == project_id && b == branch)
            .map(|(id, _)| id.clone())
            .collect();
        if task_ids.is_empty() && git_sync::find_thread_worktree(&self.data_dir, branch).is_some() {
            return Err("the worker has no record of this thread".to_string());
        }
        for task_id in task_ids {
            self.request_merged_removal(&task_id).await?;
        }
        Ok(())
    }

    /// why: the turn lock is held throughout, so a new turn waits and then gets a fresh worktree.
    async fn remove_merged_worktree(&self, task_id: &str) -> Result<(), String> {
        let turn_lock = self
            .turn_locks
            .lock()
            .await
            .entry(task_id.to_string())
            .or_default()
            .clone();
        let Ok(_no_turn) = turn_lock.try_lock() else {
            return Err("a turn is running".to_string());
        };
        if self.running_turns().contains_key(task_id) {
            return Err("a turn is running".to_string());
        }
        let exported_sha = self.db.with_conn(|conn| {
            conn.query_row(
                "SELECT exported_sha FROM task_worktrees
                 WHERE task_id = ?1 AND removal_requested_at IS NOT NULL",
                rusqlite::params![task_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .map_err(|e| format!("read exported commit: {e}"))
        })?;
        let Some(exported_sha) = exported_sha else {
            return Ok(());
        };
        let (entry, shared) = {
            let worktrees = self.task_worktrees.lock().await;
            let Some(entry) = worktrees.get(task_id).cloned() else {
                return Ok(());
            };
            let shared = worktrees
                .iter()
                .any(|(other, (_, _, _, path))| other != task_id && *path == entry.3);
            (entry, shared)
        };
        let (project_id, _, branch, path) = entry;
        if project_id.is_empty() {
            return Err("it has no project, so this is the only copy".to_string());
        }
        if shared {
            return Err("another thread uses it".to_string());
        }
        if path.exists() {
            git_sync::check_hub_has_worktree(&path, exported_sha.as_deref()).await?;
            git_sync::trash_worktree(&self.data_dir, &path)?;
        }
        self.cleanup_branch_worktree(&project_id, &branch).await?;
        let _ = self.acp_manager.evict_chat_sessions(task_id).await;
        self.forget_removed_task(task_id).await;
        cleanup_readonly_worktrees_for_task(&self.data_dir.join("worktrees"), task_id).await
    }

    async fn forget_removed_task(&self, task_id: &str) {
        self.forget_task_worktree(task_id).await;
        self.mcp_proxy.clear_task_token(task_id);
        self.session_tokens.revoke_for_chat(task_id);
        roger_mcp::vault::drops::DropFileStore::new(&self.data_dir).shred_task_drops(task_id);
    }

    pub(crate) async fn retry_merged_removals(&self) {
        empty_worktree_trash(&self.data_dir.join("worktrees")).await;
        let pending = self.db.with_conn(|conn| {
            let mut stmt = conn
                .prepare("SELECT task_id FROM task_worktrees WHERE removal_requested_at IS NOT NULL")
                .map_err(|e| format!("list worktree removals: {e}"))?;
            let rows = stmt
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(|e| format!("list worktree removals: {e}"))?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("read worktree removals: {e}"))
        });
        match pending {
            Ok(task_ids) => {
                for task_id in task_ids {
                    if let Err(e) = self.remove_merged_worktree(&task_id).await {
                        eprintln!("[worker] kept the worktree of merged task '{task_id}': {e}");
                    }
                }
            }
            Err(e) => eprintln!("[worker] {e}"),
        }
    }

    fn spawn_removal_loop(&self) -> tokio::task::JoinHandle<()> {
        let state = self.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(MERGED_REMOVAL_INTERVAL);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticker.tick().await;
                state.retry_merged_removals().await;
            }
        })
    }

    /// why: the removals are spawned, but a turn dispatched right after must not be cancelled.
    async fn apply_catch_up(&self, catch_up: CatchUp) {
        for run_id in &catch_up.accepted {
            self.outbox.remove(run_id);
        }
        for id in &catch_up.cancel {
            // why: older hubs send run ids here, though the field was read as task ids.
            let task_id = self
                .running_turns()
                .iter()
                .find(|(task_id, turn)| turn.run_id == *id || *task_id == id)
                .map(|(task_id, _)| task_id.clone());
            if let Some(task_id) = task_id {
                self.cancel_active_turn(&task_id).await;
            }
        }
        let state = self.clone();
        tokio::spawn(async move {
            for task_id in &catch_up.remove_if_exported {
                if let Err(e) = state.request_merged_removal(task_id).await {
                    eprintln!("[worker] kept the worktree of merged task '{task_id}': {e}");
                }
            }
            for task_id in &catch_up.remove_worktrees {
                if let Err(e) = state.remove_task_worktree(task_id).await {
                    eprintln!("[worker] failed to remove the worktree of task '{task_id}': {e}");
                }
            }
        });
    }

    fn invalidate_agent_caps_cache(&self) {
        {
            let mut guard = self
                .cached_agent_caps
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            guard.captured_at = None;
            if guard.refreshing {
                guard.needs_reprobe = true;
                return;
            }
        }
        self.trigger_agent_caps_refresh();
    }

    fn quick_agent_capabilities(
        &self,
        settings: &roger_backend_models::models::AppSettings,
    ) -> Vec<WorkerAgentCapability> {
        let mut agent_caps = Vec::new();
        if let Some(mock) = self.agents.get("mock") {
            let resolved = AgentRegistry::resolve_command(&mock, settings);
            let available = mock.enabled && resolved.is_some();
            agent_caps.push(WorkerAgentCapability {
                id: "mock".to_string(),
                available,
                version: available.then(|| "test".to_string()),
                logged_in: available,
                problem: None,
            });
        }
        agent_caps
    }

    async fn probe_agent_capabilities(
        &self,
        settings: &roger_backend_models::models::AppSettings,
    ) -> Vec<WorkerAgentCapability> {
        #[cfg(any(test, feature = "test-support"))]
        {
            let probe = self
                .agent_caps_probe_override
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if let Some(probe) = probe {
                return probe().await;
            }
        }
        let checks = providers::check_all_integrations(settings).await;
        let mut agent_caps = vec![
            agent_capability("agy", checks.antigravity),
            agent_capability("claude", checks.claude_code),
        ];
        agent_caps.extend(self.quick_agent_capabilities(settings));
        agent_caps
    }

    fn trigger_agent_caps_refresh(&self) {
        {
            let mut guard = self
                .cached_agent_caps
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if guard.refreshing {
                return;
            }
            guard.refreshing = true;
        }
        let state = self.clone();
        tokio::spawn(async move {
            let mut refresh_guard = AgentCapsRefreshGuard {
                cache: state.cached_agent_caps.clone(),
                disarmed: false,
            };
            loop {
                let settings = state.db.get_settings().unwrap_or_default();
                let (caps, missing) = tokio::join!(
                    state.probe_agent_capabilities(&settings),
                    find_missing_tools()
                );
                let run_again = {
                    let mut guard = state
                        .cached_agent_caps
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    guard.caps = Some(caps);
                    guard.note_missing_tools(missing);
                    if guard.needs_reprobe {
                        guard.needs_reprobe = false;
                        guard.captured_at = None;
                        true
                    } else {
                        guard.captured_at = Some(Instant::now());
                        guard.refreshing = false;
                        false
                    }
                };
                if !run_again {
                    refresh_guard.disarmed = true;
                }
                state.push_heartbeat_if_connected().await;
                if !run_again {
                    break;
                }
            }
        });
    }

    fn reapply_build_slot_throttle(&self) {
        let settings = self.db.get_settings().unwrap_or_default();
        let throttled = self.compute.latest_worker_load(&settings).load.stage != LoadStage::Open;
        roger_runtime::build_slots::apply_throttled_limit(&self.data_dir, &settings, throttled);
    }

    fn evaluate_turn_admission(&self, active_turns: usize, ram_pct: f32) -> Result<(), String> {
        if active_turns == 0 {
            if ram_pct >= STARVATION_RAM_SAFETY_CAP_PCT {
                return Err(format!("RAM {ram_pct:.0}% >= 92% safety cap"));
            }
            return Ok(());
        }
        if active_turns >= WORKER_SAFETY_CAP_TURNS as usize {
            return Err(format!(
                "Worker safety cap reached ({active_turns}/{WORKER_SAFETY_CAP_TURNS} active turns)"
            ));
        }
        Ok(())
    }

    /// why: a cancel can arrive after the thread has moved on to a newer turn.
    async fn cancel_run(&self, task_id: &str, run_id: &str) {
        let current = self
            .running_turns()
            .get(task_id)
            .is_some_and(|turn| turn.run_id == run_id);
        if current {
            self.cancel_active_turn(task_id).await;
        }
    }

    async fn cancel_active_turn(&self, task_id: &str) {
        if let Some(turn) = self.running_turns().get(task_id) {
            turn.cancelled.store(true, Ordering::SeqCst);
        }
        let removed = self.active_tasks.lock().await.remove(task_id);
        if let Some(mut turn) = removed {
            if let Ok(mut guard) = turn.cancel_reason.lock() {
                if guard.is_none() {
                    *guard = Some(TurnCancelReason::UserCancel);
                }
            }
            if let Some(cancel) = turn.cancel_tx.take() {
                let _ = cancel.send(());
            }
        }
    }

    pub async fn sleep_idle_sessions(
        &self,
        settings: &roger_backend_models::models::AppSettings,
        ram_throttled: bool,
        now: Instant,
    ) -> Vec<String> {
        let idle_for = if ram_throttled {
            Duration::ZERO
        } else if settings.compute_sleep_idle_minutes > 0 {
            Duration::from_secs(u64::from(settings.compute_sleep_idle_minutes) * 60)
        } else {
            return Vec::new();
        };

        let candidates = self
            .acp_manager
            .lock_sessions()
            .await
            .idle_chats(idle_for, now);
        let mut slept = Vec::new();
        for chat_id in candidates {
            if self.active_tasks.lock().await.contains_key(&chat_id) {
                continue;
            }
            let leftovers = self.acp_manager.snapshot_chat_processes(&chat_id).await;
            let detached = {
                let active = self.active_tasks.lock().await;
                if active.contains_key(&chat_id) {
                    None
                } else {
                    let mut sessions = self.acp_manager.lock_sessions().await;
                    sessions.detach_if_idle(&chat_id, idle_for, now)
                }
            };
            if let Some(detached) = detached {
                self.acp_manager
                    .terminate_detached(detached, leftovers)
                    .await;
                slept.push(chat_id);
            }
        }
        slept
    }

    async fn maybe_pause_for_load(
        &self,
        snap: &WorkerLoadSnapshot,
        now: Instant,
    ) -> Option<String> {
        if snap.load.stage != LoadStage::Pausing {
            return None;
        }
        {
            let last = self.last_turn_pause_at.lock().await;
            if last.is_some_and(|t| now.saturating_duration_since(t) < TURN_PAUSE_COOLDOWN) {
                return None;
            }
        }

        let victim_id = {
            let guard = self.active_tasks.lock().await;
            let active_count = guard.len();
            if active_count == 0 {
                return None;
            }
            if active_count <= 1 && snap.ram_pct < STARVATION_RAM_SAFETY_CAP_PCT {
                return None;
            }
            guard
                .iter()
                .filter(|(_, turn)| turn.may_pause && turn.cancel_tx.is_some())
                .max_by_key(|(_, turn)| turn.started_at)
                .map(|(id, _)| id.clone())?
        };

        let pre_cancel = self.acp_manager.snapshot_chat_processes(&victim_id).await;
        let reason = snap
            .load
            .reason
            .clone()
            .unwrap_or_else(|| "Worker overloaded".to_string());

        let cancel_tx = {
            let mut guard = self.active_tasks.lock().await;
            let turn = guard.get_mut(&victim_id)?;
            if !turn.may_pause || turn.cancel_tx.is_none() {
                return None;
            }
            if let Ok(mut r) = turn.cancel_reason.lock() {
                *r = Some(TurnCancelReason::PausedForLoad(reason));
            }
            *turn.pre_cancel_processes.lock().await = Some(pre_cancel);
            turn.cancel_tx.take()
        };

        if let Some(cancel) = cancel_tx {
            *self.last_turn_pause_at.lock().await = Some(now);
            let _ = cancel.send(());
            return Some(victim_id);
        }
        None
    }

    pub async fn process_load_sample(
        &self,
        sample: RawComputeSample,
        now: Instant,
    ) -> WorkerLoadSnapshot {
        let settings = self.db.get_settings().unwrap_or_default();
        let active_turns = self.active_tasks.lock().await.len();
        let snap = self
            .compute
            .ingest_worker_sample_at(sample, &settings, active_turns, now);
        let throttled = snap.load.stage != LoadStage::Open;
        roger_runtime::build_slots::apply_throttled_limit(&self.data_dir, &settings, throttled);
        self.sleep_idle_sessions(&settings, snap.ram_throttled, now)
            .await;
        if snap.load.stage == LoadStage::Pausing {
            let _ = self.maybe_pause_for_load(&snap, now).await;
        }
        snap
    }

    pub fn spawn_load_loop(&self) -> tokio::task::JoinHandle<()> {
        let state = self.clone();
        tokio::spawn(async move {
            let mut ticker =
                tokio::time::interval(Duration::from_secs(LOAD_SAMPLE_INTERVAL_SECS));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticker.tick().await;
                let raw = state.compute.sample_raw().await;
                state.process_load_sample(raw, Instant::now()).await;
            }
        })
    }

    async fn resolve_task_workspace_root(&self, task_id: &str) -> Option<PathBuf> {
        if let Some(path) = self
            .task_worktrees
            .lock()
            .await
            .get(task_id)
            .map(|(_, _, _, p)| p.clone())
        {
            return Some(path);
        }
        git_sync::task_scratch_dir_if_exists(&self.data_dir, task_id)
    }

    async fn resolve_agent_capabilities(
        &self,
        settings: &roger_backend_models::models::AppSettings,
        force_refresh: bool,
    ) -> Vec<WorkerAgentCapability> {
        if force_refresh {
            let (agent_caps, missing) =
                tokio::join!(self.probe_agent_capabilities(settings), find_missing_tools());
            let mut guard = self
                .cached_agent_caps
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            guard.caps = Some(agent_caps.clone());
            guard.note_missing_tools(missing);
            guard.captured_at = Some(Instant::now());
            guard.needs_reprobe = false;
            return agent_caps;
        }
        let (cached, needs_refresh) = {
            let guard = self
                .cached_agent_caps
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let fresh = guard
                .captured_at
                .is_some_and(|at| at.elapsed() < Duration::from_secs(AGENT_CAPS_CACHE_TTL_SECS));
            (guard.caps.clone(), !fresh && !guard.refreshing)
        };
        if needs_refresh {
            self.trigger_agent_caps_refresh();
        }
        cached.unwrap_or_else(|| self.quick_agent_capabilities(settings))
    }

    async fn collect_capabilities_and_telemetry(
        &self,
        force_refresh_agents: bool,
    ) -> (WorkerCapabilities, WorkerTelemetry, Option<String>, Option<String>) {
        let settings = self.db.get_settings().unwrap_or_default();
        let (active_slots, active_task_ids) = {
            let guard = self.active_tasks.lock().await;
            let mut ids: Vec<String> = guard.keys().cloned().collect();
            ids.sort();
            (ids.len(), ids)
        };
        let snap = if self.compute.has_sample() {
            self.compute.latest_worker_load(&settings)
        } else {
            let raw = self.compute.sample_raw().await;
            self.process_load_sample(raw, Instant::now()).await
        };

        let agent_caps = self
            .resolve_agent_capabilities(&settings, force_refresh_agents)
            .await;

        let cached_project_ids = git_sync::list_cached_project_ids(&self.data_dir);
        let hostname = Self::hostname();
        let hw = roger_runtime::compute_monitor::local_hardware_profile();
        let capabilities = WorkerCapabilities {
            agents: agent_caps,
            max_concurrent_tasks: WORKER_SAFETY_CAP_TURNS,
            max_heavy_commands: settings.compute_max_heavy_commands.max(1),
            cached_project_ids,
            supports_browser_capture: roger_integrations::external::is_browser_capture_available(),
            supports_projectless_tasks: true,
            supports_turbo_leads: true,
            supports_terminal: self.allow_terminals,
            worker_version: Some(env!("CARGO_PKG_VERSION").to_string()),
            hostname: Some(hostname),
            os: Some(std::env::consts::OS.to_string()),
            arch: Some(std::env::consts::ARCH.to_string()),
            target: Some(crate::builds::current_target_triple().to_string()),
            build_id: self_update::build_id().map(str::to_string),
            commit: self_update::build_commit(),
            build_profile: self_update::build_profile(),
            commit_epoch: self_update::build_commit_epoch(),
            built_at_epoch: self_update::built_at_epoch(),
            git_dirty: self_update::build_git_dirty(),
            protocol_version: Some(WORKER_PROTOCOL_VERSION),
            can_self_update: Some(self.update_target.is_some()),
            can_git_update: Some(self.can_git_update),
            cpu_model: hw.cpu_model.clone(),
            gpu_model: hw.gpu_model.clone(),
            gpu_vram_mb: hw.gpu_vram_mb,
            projects_root: Some(self.projects_root_string()),
            repo_paths: self.list_repo_checkouts(),
            supports_block_run: self.allow_terminals,
            supports_tool_install: self.allow_terminals,
            missing_tools: self
                .cached_agent_caps
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .missing_tools
                .clone(),
        };

        let mut throttled_metrics = Vec::new();
        if snap.load.stage != LoadStage::Open {
            if let Some(reason) = snap.load.reason.clone() {
                throttled_metrics.push(reason);
            }
        }
        let cpu_cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);

        let telemetry = WorkerTelemetry {
            cpu_pct: snap.cpu_pct,
            gpu_pct: snap.gpu_pct,
            ram_pct: snap.ram_pct,
            ram_used_gb: snap.ram_used_gb,
            ram_total_gb: snap.ram_total_gb,
            gpu_mem_used_mb: snap.gpu_memory_used_mb,
            gpu_mem_total_mb: snap.gpu_memory_total_mb,
            cpu_cores,
            throttled_metrics,
            active_slots,
            max_slots: WORKER_SAFETY_CAP_TURNS,
            active_task_ids,
            open_terminals: self.terminals.open_count(),
            running_execs: self.execs.running_count(),
            load: Some(snap.load),
        };

        let marker = config_sync::load_synced_marker(&self.data_dir);
        let (synced_hash, synced_at) = match marker {
            Some(m) => (Some(m.config_hash), Some(m.synced_at)),
            None => (None, None),
        };
        (capabilities, telemetry, synced_hash, synced_at)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn has_active_task(&self, task_id: &str) -> bool {
        self.active_tasks.lock().await.contains_key(task_id)
    }

    pub(crate) async fn push_heartbeat_if_connected(&self) {
        let tx = self.ws_outbound.read().ok().and_then(|guard| guard.clone());
        let Some(tx) = tx else {
            return;
        };
        let hb = self.build_heartbeat().await;
        let _ = tx.send(WorkerToHubFrame::WorkerHeartbeat(Box::new(hb)));
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn push_heartbeat_now(&self) {
        self.push_heartbeat_if_connected().await;
    }

    async fn build_heartbeat(&self) -> WorkerHeartbeat {
        let (capabilities, telemetry, synced_config_hash, synced_config_at) =
            self.collect_capabilities_and_telemetry(false).await;
        let status = if telemetry.throttled_metrics.is_empty() {
            WorkerNodeStatus::Online
        } else {
            WorkerNodeStatus::Degraded
        };
        WorkerHeartbeat {
            node_id: self.node_id.clone(),
            worker_version: env!("CARGO_PKG_VERSION").to_string(),
            protocol_version: WORKER_PROTOCOL_VERSION,
            hostname: Self::hostname(),
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            target: Some(crate::builds::current_target_triple().to_string()),
            build_id: self_update::build_id().map(str::to_string),
            commit: self_update::build_commit(),
            can_self_update: Some(self.update_target.is_some()),
            can_git_update: Some(self.can_git_update),
            status,
            capabilities,
            telemetry,
            synced_config_hash,
            synced_config_at,
            timestamp: Utc::now().to_rfc3339(),
        }
    }
}

fn load_task_worktrees(db: &Database) -> Result<HashMap<String, TaskWorktreeEntry>, String> {
    db.with_conn(|conn| {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS task_worktrees (
                task_id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL,
                repo_slug TEXT NOT NULL,
                branch TEXT NOT NULL,
                path TEXT NOT NULL,
                exported_sha TEXT,
                removal_requested_at TEXT
            );",
        )
        .map_err(|e| format!("init task_worktrees table: {e}"))?;
        for column in ["exported_sha", "removal_requested_at"] {
            let exists = conn
                .prepare("SELECT 1 FROM pragma_table_info('task_worktrees') WHERE name = ?1")
                .and_then(|mut stmt| stmt.exists([column]))
                .map_err(|e| format!("read task_worktrees columns: {e}"))?;
            if !exists {
                conn.execute_batch(&format!("ALTER TABLE task_worktrees ADD COLUMN {column} TEXT"))
                    .map_err(|e| format!("add task_worktrees.{column}: {e}"))?;
            }
        }
        let mut stmt = conn
            .prepare("SELECT task_id, project_id, repo_slug, branch, path FROM task_worktrees")
            .map_err(|e| format!("list task worktrees: {e}"))?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    (
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        PathBuf::from(row.get::<_, String>(4)?),
                    ),
                ))
            })
            .map_err(|e| format!("list task worktrees: {e}"))?;
        rows.collect::<Result<_, _>>()
            .map_err(|e| format!("read task worktrees: {e}"))
    })
}

fn register_mock_agent(agents: &AgentRegistry) -> Result<(), String> {
    if agents.get("mock").is_some() {
        return Ok(());
    }
    let mut env = HashMap::new();
    env.insert("MOCK_ACP_FAST".to_string(), "1".to_string());
    agents.upsert(roger_backend_models::models::UpsertAgentReq {
        id: "mock".to_string(),
        name: "Mock ACP Agent".to_string(),
        description: "Test ACP agent".to_string(),
        transport: "acp".to_string(),
        command: "roger-mock-acp".to_string(),
        args: vec![],
        env,
        default_model: "mock-default".to_string(),
        enabled: true,
    })?;
    Ok(())
}

async fn worker_auth_middleware(
    State(state): State<WorkerServerState>,
    req: Request<axum::body::Body>,
    next: Next,
) -> Response {
    if req.method() == Method::GET && req.uri().path() == "/worker/health" {
        return next.run(req).await;
    }
    let auth_header = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    if let Some(bearer) = crate::bearer::extract_bearer(auth_header) {
        if crate::bearer::constant_time_eq(bearer.as_bytes(), state.worker_token.as_bytes()) {
            return next.run(req).await;
        }
    }
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "Unauthorized" })),
    )
        .into_response()
}

/// why: hub setup sits above the worker, so the program hands its routes in.
pub type ExtraRoutes = fn(Arc<RwLock<PathBuf>>) -> Router;

pub fn no_extra_routes(_projects_root: Arc<RwLock<PathBuf>>) -> Router {
    Router::new()
}

pub fn build_worker_router(state: WorkerServerState, extra: ExtraRoutes) -> Router {
    let extra_routes = extra(state.projects_root.clone());
    Router::new()
        .route("/worker/health", get(health_handler))
        .route("/worker/probe", get(probe_handler))
        .route("/worker/session", get(session_ws_handler))
        .route("/worker/projects-root", put(set_projects_root_handler))
        .route("/worker/repos/{repo_id}/path", put(set_repo_path_handler))
        .route(
            "/worker/repos/{repo_id}/checkout",
            post(repo_checkout_handler),
        )
        .route("/worker/repos/{project_id}/refs", get(repo_refs_handler))
        .route(
            "/worker/repos/{project_id}/seed-origin",
            post(repo_seed_origin_handler),
        )
        .route(
            "/worker/repos/{project_id}/sync-origin",
            post(repo_sync_origin_handler),
        )
        .route(
            "/worker/repos/{project_id}/bundle",
            post(repo_bundle_handler).layer(DefaultBodyLimit::max(MAX_BUNDLE_BODY_BYTES)),
        )
        .route(
            "/worker/tasks/{task_id}/export-bundle",
            post(export_bundle_handler),
        )
        .route(
            "/worker/tasks/{task_id}/push-branch",
            post(push_branch_handler),
        )
        .route("/worker/tasks/{task_id}/media", get(task_media_handler))
        .route("/worker/config/sync", post(config_sync_handler))
        .route("/worker/terminals", post(create_terminal_handler))
        .route(
            "/worker/terminals/{id}/stream",
            get(terminal_stream_ws_handler),
        )
        .route("/worker/terminals/{id}", delete(delete_terminal_handler))
        .route("/worker/env", post(set_runtime_env_handler))
        .route(
            "/worker/update",
            post(update_handler).layer(DefaultBodyLimit::max(self_update::MAX_BUILD_BYTES)),
        )
        .route("/worker/update/from-git", post(update_from_git_handler))
        .route(
            "/worker/exec",
            post(exec::start_handler).layer(DefaultBodyLimit::max(MAX_BUNDLE_BODY_BYTES)),
        )
        .route(
            "/worker/exec/{exec_id}",
            get(exec::status_handler).delete(exec::delete_handler),
        )
        .with_state(state.clone())
        .merge(extra_routes)
        .layer(middleware::from_fn_with_state(state, worker_auth_middleware))
}

async fn health_handler(State(state): State<WorkerServerState>) -> impl IntoResponse {
    Json(json!({
        "ok": true,
        "node_id": state.node_id,
        "protocol_version": WORKER_PROTOCOL_VERSION,
        "worker_version": env!("CARGO_PKG_VERSION"),
        "build_id": self_update::build_id(),
        "commit": self_update::build_commit(),
        "can_self_update": state.update_target.is_some(),
        "can_git_update": state.can_git_update,
    }))
}

async fn probe_handler(State(state): State<WorkerServerState>) -> impl IntoResponse {
    let (capabilities, telemetry, synced_config_hash, synced_config_at) =
        state.collect_capabilities_and_telemetry(true).await;
    Json(WorkerProbeResponse {
        ok: true,
        node_id: state.node_id.clone(),
        worker_version: env!("CARGO_PKG_VERSION").to_string(),
        protocol_version: WORKER_PROTOCOL_VERSION,
        hostname: WorkerServerState::hostname(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        target: Some(crate::builds::current_target_triple().to_string()),
        build_id: self_update::build_id().map(str::to_string),
        commit: self_update::build_commit(),
        can_self_update: Some(state.update_target.is_some()),
        can_git_update: Some(state.can_git_update),
        capabilities,
        telemetry,
        synced_config_hash,
        synced_config_at,
    })
}

#[derive(Default, serde::Deserialize)]
struct UpdateQuery {
    #[serde(default)]
    force: bool,
}

fn spawn_restart(state: &WorkerServerState, target: UpdateTarget, force: bool) {
    let active_tasks = state.active_tasks.clone();
    let terminals = state.terminals.clone();
    let execs = state.execs.clone();
    let ws_outbound = state.ws_outbound.clone();
    let ws_shutdown = state.ws_shutdown.clone();
    let ws_session_closed = state.ws_session_closed.clone();
    tokio::spawn(async move {
        // why: the reply has to leave first, and a thread may have started during the update.
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let running = active_tasks.lock().await;
            if force
                || (running.is_empty() && !terminals.has_open_terminals() && !execs.has_running())
            {
                let notified = ws_session_closed.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                let had_ws = ws_outbound.read().is_ok_and(|g| g.is_some());
                let _ = ws_shutdown.send(Some("Worker restarting".to_string()));
                if had_ws {
                    let _ = tokio::time::timeout(Duration::from_millis(500), notified).await;
                }
                (target.restart)();
                return;
            }
        }
    });
}

async fn create_terminal_handler(
    State(state): State<WorkerServerState>,
    Json(req): Json<WorkerCreateTerminalReq>,
) -> Response {
    if !state.allow_terminals {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "Interactive terminals are disabled on this worker." })),
        )
            .into_response();
    }
    let installs = req.install.is_some();
    match state.terminals.create_session(req).await {
        Ok(resp) => {
            if installs {
                let id = resp.id.clone();
                tokio::spawn(async move {
                    while state.terminals.is_running(&id) {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                    state.invalidate_agent_caps_cache();
                });
            }
            Json(resp).into_response()
        }
        Err(err) => (
            err.status_code(),
            Json(json!({ "error": err.message() })),
        )
            .into_response(),
    }
}

async fn terminal_stream_ws_handler(
    State(state): State<WorkerServerState>,
    AxumPath(id): AxumPath<String>,
    ws: WebSocketUpgrade,
) -> Response {
    if !state.allow_terminals {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "Interactive terminals are disabled on this worker." })),
        )
            .into_response();
    }
    if !state.terminals.exists(&id) {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Terminal session not found." })),
        )
            .into_response();
    }
    ws.on_upgrade(move |socket| async move {
        state.terminals.handle_ws_stream(id, socket).await;
    })
}

async fn delete_terminal_handler(
    State(state): State<WorkerServerState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    if !state.allow_terminals {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "Interactive terminals are disabled on this worker." })),
        )
            .into_response();
    }
    if state.terminals.delete_session(&id).await {
        Json(json!({ "ok": true })).into_response()
    } else {
        (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "Terminal session not found." })),
        )
            .into_response()
    }
}

async fn set_runtime_env_handler(
    State(state): State<WorkerServerState>,
    Json(req): Json<WorkerSetRuntimeEnvReq>,
) -> Response {
    if !state.allow_terminals {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "Interactive terminals are disabled on this worker." })),
        )
            .into_response();
    }
    let name = match validate_runtime_env_name(&req.name) {
        Ok(n) => n,
        Err(err) => {
            return (StatusCode::BAD_REQUEST, Json(json!({ "error": err }))).into_response();
        }
    };
    state.acp_manager.set_runtime_env(name.clone(), req.value);
    Json(WorkerSetRuntimeEnvResp { ok: true, name }).into_response()
}

async fn update_handler(
    State(state): State<WorkerServerState>,
    Query(query): Query<UpdateQuery>,
    headers: axum::http::HeaderMap,
    body: axum::body::Body,
) -> Response {
    let refuse = |status: StatusCode, error: String| {
        (status, Json(json!({ "error": error }))).into_response()
    };
    let Some(target) = state.update_target.clone() else {
        return refuse(
            StatusCode::NOT_IMPLEMENTED,
            "This worker cannot update itself.".into(),
        );
    };
    if !query.force && !state.active_tasks.lock().await.is_empty() {
        return refuse(
            StatusCode::CONFLICT,
            "A thread is running on this worker.".into(),
        );
    }
    if !query.force && state.execs.has_running() {
        return refuse(
            StatusCode::CONFLICT,
            "A check is running on this worker.".into(),
        );
    }
    if !query.force && state.terminals.has_open_terminals() {
        return refuse(
            StatusCode::CONFLICT,
            "An interactive terminal is open on this worker.".into(),
        );
    }
    let body = match axum::body::to_bytes(body, self_update::MAX_BUILD_BYTES).await {
        Ok(bytes) => bytes,
        Err(e) => {
            return refuse(
                StatusCode::BAD_REQUEST,
                format!("Could not read the update payload: {e}"),
            );
        }
    };
    let build = headers
        .get(self_update::BUILD_HEADER)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let running = self_update::build_commit();
    let replacing = self_update::Replacing {
        data_dir: &state.data_dir,
        from_commit: running.as_deref(),
        to_commit: None,
    };
    if let Err(e) =
        self_update::install_guarded(&target.exe, &body, build, Some(replacing)).await
    {
        return refuse(StatusCode::BAD_REQUEST, e);
    }
    spawn_restart(&state, target, query.force);
    Json(json!({ "ok": true })).into_response()
}

async fn update_from_git_handler(
    State(state): State<WorkerServerState>,
    Query(query): Query<UpdateQuery>,
    req: Option<Json<WorkerUpdateFromGitReq>>,
) -> Response {
    let refuse = |status: StatusCode, error: String| {
        (status, Json(json!({ "error": error }))).into_response()
    };
    let Some(target) = state.update_target.clone() else {
        return refuse(
            StatusCode::NOT_IMPLEMENTED,
            "This worker cannot update itself.".into(),
        );
    };
    if !state.can_git_update {
        return refuse(
            StatusCode::NOT_IMPLEMENTED,
            "This worker does not have git and cargo available for source self-updates.".into(),
        );
    }
    let Ok(_update_guard) = state.git_update_lock.try_lock() else {
        return refuse(
            StatusCode::CONFLICT,
            "A git self-update build is already running on this worker.".into(),
        );
    };
    if !query.force && !state.active_tasks.lock().await.is_empty() {
        return refuse(
            StatusCode::CONFLICT,
            "A thread is running on this worker.".into(),
        );
    }
    if !query.force && state.execs.has_running() {
        return refuse(
            StatusCode::CONFLICT,
            "A check is running on this worker.".into(),
        );
    }
    if !query.force && state.terminals.has_open_terminals() {
        return refuse(
            StatusCode::CONFLICT,
            "An interactive terminal is open on this worker.".into(),
        );
    }
    let payload = req.map(|Json(v)| v).unwrap_or_default();
    let running = self_update::build_commit();
    let request = self_update::RebuildRequest {
        exe: &target.exe,
        data_dir: &state.data_dir,
        configured_source_dir: state.source_dir.as_deref(),
        branch: payload.branch.as_deref(),
        repo_url: payload.repo_url.as_deref(),
        target_commit: payload.target_commit.as_deref(),
        running_commit: running.as_deref(),
        running_dirty: self_update::build_git_dirty(),
    };
    match self_update::rebuild_with(&state.toolchain(), request).await {
        Ok(self_update::GitUpdateOutcome::Updated(res)) => {
            spawn_restart(&state, target, query.force);
            Json(WorkerUpdateFromGitResp {
                ok: true,
                already_up_to_date: false,
                build_id: Some(res.build_id),
                commit: Some(res.commit),
                branch: None,
            })
            .into_response()
        }
        Ok(self_update::GitUpdateOutcome::AlreadyUpToDate { branch, commit }) => {
            Json(WorkerUpdateFromGitResp {
                ok: true,
                already_up_to_date: true,
                build_id: self_update::build_id().map(str::to_string),
                commit: Some(commit),
                branch: Some(branch),
            })
            .into_response()
        }
        Err(e) => refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn repo_refs_handler(
    State(state): State<WorkerServerState>,
    AxumPath(project_id): AxumPath<String>,
) -> Response {
    match git_sync::list_project_refs(&state.data_dir, &project_id).await {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

async fn set_projects_root_handler(
    State(state): State<WorkerServerState>,
    Json(req): Json<WorkerSetProjectsRootReq>,
) -> Response {
    let prepared = match validate_and_prepare_projects_root(&req.projects_root) {
        Ok(p) => p,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    };
    let resolved_str = prepared.to_string_lossy().to_string();
    if let Some(ref config_path) = state.config_path {
        if let Err(e) = crate::cli::update_config_projects_root(config_path, &resolved_str)
        {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e })),
            )
                .into_response();
        }
    }
    {
        let mut guard = state
            .projects_root
            .write()
            .unwrap_or_else(|e| e.into_inner());
        *guard = prepared;
    }
    state.push_heartbeat_if_connected().await;
    Json(json!({ "projects_root": resolved_str })).into_response()
}

async fn set_repo_path_handler(
    State(state): State<WorkerServerState>,
    AxumPath(repo_id): AxumPath<String>,
    Json(req): Json<WorkerSetRepoPathReq>,
) -> Response {
    let trimmed_id = repo_id.trim();
    if trimmed_id.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "repo_id is required" })),
        )
            .into_response();
    }
    let expanded = match expand_projects_root(&req.path) {
        Ok(p) => p,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    };
    if !expanded.is_dir() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": format!("Directory '{}' does not exist", expanded.display())
            })),
        )
            .into_response();
    }
    let path_str = expanded.to_string_lossy().to_string();
    if let Err(e) = state.upsert_repo_checkout(trimmed_id, &path_str, true) {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e })),
        )
            .into_response();
    }
    state.push_heartbeat_if_connected().await;
    Json(json!({ "repo_id": trimmed_id, "path": path_str })).into_response()
}

fn lookup_owner_token(data_dir: &Path, github_repo: &str) -> Result<Option<String>, String> {
    let Some(owner) = github_owner(github_repo) else {
        return Ok(None);
    };
    let creds = github_tokens::collect_worker_git_credentials(data_dir)?;
    Ok(creds
        .get(owner)
        .or_else(|| {
            creds
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(owner))
                .map(|(_, v)| v)
        })
        .cloned())
}

async fn repo_checkout_handler(
    State(state): State<WorkerServerState>,
    AxumPath(repo_id): AxumPath<String>,
    Json(req): Json<WorkerCheckoutReq>,
) -> Response {
    let trimmed_id = repo_id.trim().to_string();
    if trimmed_id.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "repo_id is required" })),
        )
            .into_response();
    }

    let existing = state.get_repo_checkout(&trimmed_id).ok().flatten();
    if let Some((ref existing_path, reused)) = existing {
        let p = Path::new(existing_path);
        if p.is_dir() && p.join(".git").exists() {
            let ready = CheckoutState::Ready {
                path: existing_path.clone(),
                reused,
            };
            return (StatusCode::OK, Json(WorkerCheckoutResp { state: ready })).into_response();
        }
    }

    let saved_path = req
        .saved_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| existing.map(|(p, _)| PathBuf::from(p)));

    let github_token = match lookup_owner_token(&state.data_dir, &req.github_repo) {
        Ok(token) => token,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": e })),
            )
                .into_response()
        }
    };
    let checkout_req = CheckoutRequest {
        repo_id: trimmed_id.clone(),
        github_repo: req.github_repo,
        remote_url: req.remote_url,
        base_branch: req.base_branch,
        projects_root: state.projects_root_path(),
        saved_path,
        github_token,
        allow_reclone_missing_saved: false,
    };

    let initial_state = CheckoutState::Cloning {
        phase: "Starting clone".to_string(),
        percent: Some(0),
    };
    let bg_state = state.clone();
    let bg_repo_id = trimmed_id.clone();
    tokio::spawn(async move {
        let cb_state = bg_state.clone();
        let cb_repo_id = bg_repo_id.clone();
        let on_progress: CheckoutProgressCallback = Arc::new(move |st| {
            cb_state.send_ws_frame(WorkerToHubFrame::CheckoutUpdated {
                repo_id: cb_repo_id.clone(),
                state: st,
            });
        });
        match ensure_checkout(checkout_req, Some(on_progress)).await {
            Ok(final_state) => {
                if let CheckoutState::Ready { ref path, reused } = final_state {
                    let _ = bg_state.upsert_repo_checkout(&bg_repo_id, path, reused);
                    bg_state.push_heartbeat_if_connected().await;
                }
                bg_state.send_ws_frame(WorkerToHubFrame::CheckoutUpdated {
                    repo_id: bg_repo_id,
                    state: final_state,
                });
            }
            Err(message) => {
                bg_state.send_ws_frame(WorkerToHubFrame::CheckoutUpdated {
                    repo_id: bg_repo_id,
                    state: CheckoutState::Failed {
                        reason: CheckoutFailure::Unknown,
                        message,
                    },
                });
            }
        }
    });

    (
        StatusCode::ACCEPTED,
        Json(WorkerCheckoutResp {
            state: initial_state,
        }),
    )
        .into_response()
}

fn git_sync_error_status(err: &str) -> StatusCode {
    let lower = err.to_ascii_lowercase();
    if lower.contains("no space left on device")
        || lower.contains("os error 28")
        || lower.contains("enospc")
    {
        StatusCode::INSUFFICIENT_STORAGE
    } else if err.starts_with("Invalid ")
        || err.starts_with("Base commit ")
        || err.starts_with("Unknown task worktree")
        || lower.contains("does not look like a v2 or v3 bundle")
        || lower.contains("lacks these prerequisite commits")
    {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

async fn repo_seed_origin_handler(
    State(state): State<WorkerServerState>,
    AxumPath(project_id): AxumPath<String>,
    Json(req): Json<WorkerSeedOriginReq>,
) -> Response {
    let lock = state.repo_write_lock(&format!("bare:{project_id}")).await;
    let _writing = lock.lock().await;
    match git_sync::seed_from_origin(&state.data_dir, &project_id, req).await {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => (git_sync_error_status(&e), Json(json!({ "error": e }))).into_response(),
    }
}

async fn repo_sync_origin_handler(
    State(state): State<WorkerServerState>,
    AxumPath(project_id): AxumPath<String>,
    Json(req): Json<WorkerRepoSyncReq>,
) -> Response {
    let lock = state.repo_write_lock(&format!("bare:{project_id}")).await;
    let _writing = lock.lock().await;
    match git_sync::sync_origin(&state.data_dir, &project_id, req).await {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => (git_sync_error_status(&e), Json(json!({ "error": e }))).into_response(),
    }
}

async fn push_branch_handler(
    State(state): State<WorkerServerState>,
    AxumPath(task_id): AxumPath<String>,
    Json(req): Json<WorkerPushBranchReq>,
) -> Response {
    let checkout_path = state.resolve_checkout_path_for_keys(&[&req.project_id]);
    let lock_key = match checkout_path {
        Some(ref path) => format!("checkout:{}", path.display()),
        None => format!("bare:{}", req.project_id),
    };
    let lock = state.repo_write_lock(&lock_key).await;
    let _writing = lock.lock().await;
    let wt_path = state
        .task_worktrees
        .lock()
        .await
        .get(&task_id)
        .filter(|(project_id, _, _, path)| !project_id.is_empty() && path.is_dir())
        .map(|(_, _, _, path)| path.clone())
        // why: the map is empty after a restart, and checkouts are keyed by a repo id the hub does not send.
        .or_else(|| git_sync::find_thread_worktree(&state.data_dir, &req.branch));
    let push_res = if let Some(wt_path) = wt_path {
        if let Err(e) = git_sync::commit_dirty_worktree(&wt_path).await {
            return (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response();
        }
        let pushed = git_sync::push_branch_to_origin_in_repo(&wt_path, &req.branch).await;
        if pushed.is_ok() {
            if let (Some(head), _) = git_sync::worktree_head_and_dirty(&wt_path).await {
                state.note_exported(&task_id, &head).await;
            }
        }
        pushed
    } else if let Some(checkout_path) = checkout_path {
        git_sync::push_branch_to_origin_in_repo(&checkout_path, &req.branch).await
    } else {
        git_sync::push_branch_to_origin(&state.data_dir, &req.project_id, &req.branch).await
    };
    match push_res {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response(),
    }
}

#[derive(Debug, Deserialize, Default)]
struct BundleUploadQuery {
    base_branch: Option<String>,
    base_sha: Option<String>,
}

async fn repo_bundle_handler(
    State(state): State<WorkerServerState>,
    AxumPath(project_id): AxumPath<String>,
    Query(q): Query<BundleUploadQuery>,
    body: Bytes,
) -> Response {
    let lock = state.repo_write_lock(&format!("bare:{project_id}")).await;
    let _writing = lock.lock().await;
    match git_sync::apply_bundle(
        &state.data_dir,
        &project_id,
        &body,
        q.base_branch.as_deref(),
        q.base_sha.as_deref(),
    )
    .await
    {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => (git_sync_error_status(&e), Json(json!({ "error": e }))).into_response(),
    }
}

#[derive(Debug, Deserialize, Default)]
struct ExportBundleReq {
    project_id: Option<String>,
    repo_slug: Option<String>,
    branch: Option<String>,
    base_sha: Option<String>,
    #[serde(default)]
    known_shas: Vec<String>,
}

async fn export_bundle_handler(
    State(state): State<WorkerServerState>,
    AxumPath(task_id): AxumPath<String>,
    body: Bytes,
) -> Response {
    let req: ExportBundleReq = if body.is_empty() {
        ExportBundleReq::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(parsed) => parsed,
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "error": format!("Invalid export request JSON: {e}") })),
                )
                    .into_response();
            }
        }
    };

    let known = state.task_worktrees.lock().await.get(&task_id).cloned();
    let project_id = req.project_id.or_else(|| {
        known
            .as_ref()
            .map(|(kp, _, _, _)| kp.clone())
            .filter(|s| !s.is_empty())
    });
    let branch = req.branch.or_else(|| {
        known
            .as_ref()
            .map(|(_, _, kb, _)| kb.clone())
            .filter(|s| !s.is_empty())
    });
    let repo_slug = req.repo_slug.or_else(|| {
        known
            .as_ref()
            .map(|(_, kr, _, _)| kr.clone())
            .filter(|s| !s.is_empty())
    });

    let outcome_res = match (project_id, branch) {
        (Some(p), Some(b)) => {
            let known_path = known
                .as_ref()
                .map(|(_, _, _, path)| path)
                .filter(|path| path.is_dir())
                .cloned();
            let wt_path = if let Some(path) = known_path {
                Some(path)
            } else if let Some(path) =
                git_sync::find_worktree_for_branch(&state.data_dir, &p, &b).await
            {
                Some(path)
            } else {
                repo_slug
                    .as_deref()
                    .and_then(|r| git_sync::worktree_path(&state.data_dir, r, &b).ok())
                    .filter(|path| path.is_dir())
            };
            match wt_path {
                Some(path) => {
                    git_sync::export_task_bundle_at_path(
                        &path,
                        &b,
                        req.base_sha.as_deref(),
                        &req.known_shas,
                    )
                    .await
                }
                None => Err(format!("Unknown task worktree for '{task_id}'")),
            }
        }
        _ => Err(format!("Unknown task worktree for '{task_id}'")),
    };

    match outcome_res {
        Ok(outcome) => {
            state.note_exported(&task_id, &outcome.head_sha).await;
            let mut resp = if !outcome.has_changes && outcome.bundle_bytes.is_empty() {
                StatusCode::NO_CONTENT.into_response()
            } else {
                let mut r = (StatusCode::OK, outcome.bundle_bytes).into_response();
                r.headers_mut().insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("application/octet-stream"),
                );
                r
            };
            let headers = resp.headers_mut();
            if let Ok(sha_val) = HeaderValue::from_str(&outcome.head_sha) {
                headers.insert("x-roger-head-sha", sha_val);
            }
            headers.insert(
                "x-roger-has-changes",
                HeaderValue::from_static(if outcome.has_changes { "true" } else { "false" }),
            );
            resp
        }
        Err(e) => (git_sync_error_status(&e), Json(json!({ "error": e }))).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct TaskMediaQuery {
    path: String,
}

async fn task_media_handler(
    State(state): State<WorkerServerState>,
    AxumPath(task_id): AxumPath<String>,
    Query(q): Query<TaskMediaQuery>,
) -> Response {
    let raw_path = q.path.trim();
    if raw_path.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "Missing path query parameter" })),
        )
            .into_response();
    }

    let canon_path = match tokio::fs::canonicalize(raw_path).await {
        Ok(p) => p,
        Err(_) => {
            let status = if raw_path.contains("..") {
                StatusCode::FORBIDDEN
            } else {
                StatusCode::NOT_FOUND
            };
            return (
                status,
                Json(json!({ "error": "Requested media file not accessible" })),
            )
                .into_response();
        }
    };

    let mut allowed_roots = Vec::new();
    if let Ok(wt_root) = tokio::fs::canonicalize(state.data_dir.join("worktrees")).await {
        allowed_roots.push(wt_root);
    }
    if let Some((_, _, _, task_wt)) = state.task_worktrees.lock().await.get(&task_id).cloned() {
        if let Ok(canon_wt) = tokio::fs::canonicalize(task_wt).await {
            allowed_roots.push(canon_wt);
        }
    }
    if let Ok(tmp_root) = tokio::fs::canonicalize(std::env::temp_dir()).await {
        allowed_roots.push(tmp_root);
    }

    if !allowed_roots.iter().any(|root| canon_path.starts_with(root))
        && !state.mcp_proxy.is_staged(&task_id, &canon_path)
    {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "Path is outside allowed worker directories" })),
        )
            .into_response();
    }

    let meta = match tokio::fs::metadata(&canon_path).await {
        Ok(m) if m.is_file() => m,
        _ => {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "Requested path is not a regular file" })),
            )
                .into_response();
        }
    };

    if meta.len() > MAX_PULL_MEDIA_BYTES {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({ "error": "Requested media file exceeds 512 MiB limit" })),
        )
            .into_response();
    }

    let file = match tokio::fs::File::open(&canon_path).await {
        Ok(f) => f,
        Err(e) => {
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": format!("Failed to open media file: {e}") })),
            )
                .into_response();
        }
    };

    let stream = futures_util::stream::try_unfold(file, |mut file| async move {
        use tokio::io::AsyncReadExt;
        let mut buf = vec![0u8; 64 * 1024];
        let n = file.read(&mut buf).await?;
        if n == 0 {
            Ok::<_, std::io::Error>(None)
        } else {
            buf.truncate(n);
            Ok(Some((Bytes::from(buf), file)))
        }
    });

    let mut resp = Response::new(axum::body::Body::from_stream(stream));
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    if let Ok(len_val) = HeaderValue::from_str(&meta.len().to_string()) {
        headers.insert(header::CONTENT_LENGTH, len_val);
    }
    resp
}

async fn config_sync_handler(
    State(state): State<WorkerServerState>,
    Json(bundle): Json<WorkerConfigSyncBundle>,
) -> Response {
    match config_sync::apply_config_bundle(
        &state.db,
        &state.mcp,
        &state.agents,
        &state.data_dir,
        &bundle,
    ) {
        Ok(res) => {
            state.reapply_build_slot_throttle();
            state.invalidate_agent_caps_cache();
            Json(res).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({ "error": e }))).into_response(),
    }
}

async fn session_ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<WorkerServerState>,
) -> impl IntoResponse {
    ws.max_message_size(MAX_SESSION_FRAME_BYTES)
        .max_frame_size(MAX_SESSION_FRAME_BYTES)
        .on_upgrade(move |socket| handle_worker_session(socket, state))
}

async fn handle_worker_session(socket: WebSocket, state: WorkerServerState) {
    let (mut sender, mut receiver) = socket.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<WorkerToHubFrame>();
    let mut shutdown_rx = state.ws_shutdown.subscribe();

    state.open_session(&tx).await;
    state.mcp_proxy.open_session(&tx);

    let (close_tx, mut close_rx) = oneshot::channel::<Option<CloseFrame>>();
    let writer = tokio::spawn(async move {
        let close_frame = loop {
            tokio::select! {
                biased;
                res = &mut close_rx => break res.ok(),
                frame = rx.recv() => match frame {
                    Some(frame) => {
                        if let Ok(text) = serde_json::to_string(&frame) {
                            if sender.send(Message::Text(text.into())).await.is_err() {
                                return;
                            }
                        }
                    }
                    None => break None,
                }
            }
        };
        if let Some(frame) = close_frame {
            let _ = sender.send(Message::Close(frame)).await;
            let _ = sender.close().await;
        }
    });

    let hb_state = state.clone();
    let hb_tx = tx.clone();
    let heartbeat = tokio::spawn(async move {
        loop {
            let hb = hb_state.build_heartbeat().await;
            if hb_tx.send(WorkerToHubFrame::WorkerHeartbeat(Box::new(hb))).is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_secs(HEARTBEAT_INTERVAL_SECS)).await;
        }
    });

    let mut ev_rx = state.events.subscribe();
    for frame in state.pending_turn_permissions().await {
        let _ = tx.send(frame);
    }
    let perm_tx = tx.clone();
    let perm_forwarder = tokio::spawn(async move {
        loop {
            match ev_rx.recv().await {
                Ok(CoreEvent::PermissionRequested(ev)) => {
                    let frame = WorkerToHubFrame::TaskPermissionRequested {
                        task_id: ev.chat_id.clone(),
                        request_id: ev.id.clone(),
                        event: ev,
                    };
                    if perm_tx.send(frame).is_err() {
                        break;
                    }
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    let mut close_reason = shutdown_rx.borrow().clone();
    if close_reason.is_none() {
        loop {
            tokio::select! {
                biased;
                changed = shutdown_rx.changed() => {
                    if changed.is_ok() {
                        close_reason = shutdown_rx.borrow().clone();
                    }
                    break;
                }
                incoming = receiver.next() => match incoming {
                    Some(Ok(Message::Text(text))) => {
                        if let Ok(frame) = serde_json::from_str::<HubToWorkerFrame>(&text) {
                            handle_hub_frame(state.clone(), tx.clone(), frame).await;
                        }
                    }
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    Some(Ok(_)) => {}
                }
            }
        }
    }

    heartbeat.abort();
    perm_forwarder.abort();
    let frame = close_reason.map(|reason| CloseFrame {
        code: close_code::AWAY,
        reason: reason.into(),
    });
    let _ = close_tx.send(frame);
    let mut writer = writer;
    tokio::select! {
        _ = &mut writer => {}
        _ = tokio::time::sleep(Duration::from_millis(500)) => {
            writer.abort();
        }
    }
    state.mcp_proxy.close_session(&tx);
    drop(tx);

    if let Ok(mut guard) = state.ws_outbound.write() {
        if guard.as_ref().is_some_and(|cur| cur.is_closed()) {
            *guard = None;
        }
    }
    state.ws_session_closed.notify_waiters();
}

async fn handle_hub_frame(
    state: WorkerServerState,
    tx: mpsc::UnboundedSender<WorkerToHubFrame>,
    frame: HubToWorkerFrame,
) {
    match frame {
        HubToWorkerFrame::CatchUp(catch_up) => {
            state.apply_catch_up(catch_up).await;
        }
        HubToWorkerFrame::TaskStartTurn { dispatch, .. } => {
            tokio::spawn(run_remote_turn(state, tx, dispatch));
        }
        HubToWorkerFrame::TaskCancel { task_id, run_id, .. } => {
            state.cancel_run(&task_id, &run_id).await;
        }
        HubToWorkerFrame::TaskPermissionRespond {
            request_id,
            option_id,
            ..
        } => {
            let outcome = if option_id.trim().is_empty() {
                "cancelled".to_string()
            } else {
                "selected".to_string()
            };
            let opt = (!option_id.trim().is_empty()).then_some(option_id);
            let _ = state
                .acp_manager
                .resolve_permission(&request_id, PermissionDecisionReq { outcome, option_id: opt })
                .await;
        }
        HubToWorkerFrame::TaskDiffRequest {
            req_id,
            task_id,
            base_branch,
        } => {
            let entry = state.task_worktrees.lock().await.get(&task_id).cloned();
            let frame = match entry {
                Some((project_id, _, _, _)) if project_id.is_empty() => {
                    WorkerToHubFrame::TaskDiffResponse {
                        req_id,
                        diff: Some(GitDiffResponse {
                            available: false,
                            repo_root: None,
                            branch: None,
                            files: Vec::new(),
                            raw_diff: String::new(),
                            truncated: false,
                            summary: "Not a git repository".to_string(),
                            error: None,
                            commits_ahead: 0,
                        }),
                        error: None,
                    }
                }
                Some((_, _, _, path)) => {
                    let diff = capture_worktree_diff(&path, base_branch.as_deref()).await;
                    WorkerToHubFrame::TaskDiffResponse {
                        req_id,
                        diff: Some(diff),
                        error: None,
                    }
                }
                None => WorkerToHubFrame::TaskDiffResponse {
                    req_id,
                    diff: None,
                    error: Some(format!("No worktree found for task '{task_id}'")),
                },
            };
            let _ = tx.send(frame);
        }
        HubToWorkerFrame::TaskFileRequest {
            req_id,
            task_id,
            rel_path,
        } => {
            let wt = state.resolve_task_workspace_root(&task_id).await;
            let frame = match wt {
                Some(path) => match git_sync::read_worktree_file(&path, &rel_path) {
                    Ok(content) => WorkerToHubFrame::TaskFileResponse {
                        req_id,
                        content: Some(content),
                        error: None,
                    },
                    Err(e) => WorkerToHubFrame::TaskFileResponse {
                        req_id,
                        content: None,
                        error: Some(e),
                    },
                },
                None => WorkerToHubFrame::TaskFileResponse {
                    req_id,
                    content: None,
                    error: Some(format!("No worktree found for task '{task_id}'")),
                },
            };
            let _ = tx.send(frame);
        }
        HubToWorkerFrame::TaskImageRequest {
            req_id,
            task_id,
            rel_path,
        } => {
            let wt = state.resolve_task_workspace_root(&task_id).await;
            let frame = match wt {
                Some(path) => match git_sync::read_worktree_image(&path, &rel_path) {
                    Ok((mime, bytes)) => {
                        let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
                        WorkerToHubFrame::TaskImageResponse {
                            req_id,
                            mime: Some(mime),
                            content_b64: Some(encoded),
                            error: None,
                        }
                    }
                    Err(e) => WorkerToHubFrame::TaskImageResponse {
                        req_id,
                        mime: None,
                        content_b64: None,
                        error: Some(e),
                    },
                },
                None => WorkerToHubFrame::TaskImageResponse {
                    req_id,
                    mime: None,
                    content_b64: None,
                    error: Some(format!("No worktree found for task '{task_id}'")),
                },
            };
            let _ = tx.send(frame);
        }
        HubToWorkerFrame::TaskCleanup { req_id, task_id } => {
            tokio::spawn(async move {
                let res = state.cleanup_task(&task_id).await;
                let _ = tx.send(WorkerToHubFrame::TaskCleanupResponse {
                    req_id,
                    ok: res.is_ok(),
                    error: res.err(),
                });
            });
        }
        HubToWorkerFrame::WorktreeCleanup {
            req_id,
            project_id,
            branch,
            only_if_exported,
        } => {
            tokio::spawn(async move {
                let res = if only_if_exported {
                    state.request_merged_branch_removal(&project_id, &branch).await
                } else {
                    state.cleanup_branch_worktree(&project_id, &branch).await
                };
                if res.is_ok() && !only_if_exported {
                    let removed_ids: Vec<String> = state
                        .task_worktrees
                        .lock()
                        .await
                        .iter()
                        .filter(|(_, (p, _, b, _))| p == &project_id && b == &branch)
                        .map(|(id, _)| id.clone())
                        .collect();
                    for id in removed_ids {
                        state.forget_removed_task(&id).await;
                    }
                }
                let frame = match res {
                    Ok(()) => WorkerToHubFrame::WorktreeCleanupResponse {
                        req_id,
                        ok: true,
                        error: None,
                    },
                    Err(e) => WorkerToHubFrame::WorktreeCleanupResponse {
                        req_id,
                        ok: false,
                        error: Some(e),
                    },
                };
                let _ = tx.send(frame);
            });
        }
        HubToWorkerFrame::ConfigSync { req_id, bundle } => {
            let frame = match config_sync::apply_config_bundle(
                &state.db,
                &state.mcp,
                &state.agents,
                &state.data_dir,
                &bundle,
            ) {
                Ok(result) => {
                    state.reapply_build_slot_throttle();
                    state.invalidate_agent_caps_cache();
                    WorkerToHubFrame::ConfigSyncResponse {
                        req_id,
                        result: Some(result),
                        error: None,
                    }
                }
                Err(e) => WorkerToHubFrame::ConfigSyncResponse {
                    req_id,
                    result: None,
                    error: Some(e),
                },
            };
            let _ = tx.send(frame);
        }
        HubToWorkerFrame::McpHttpResponse {
            req_id,
            status,
            headers,
            body,
        } => {
            state
                .mcp_proxy
                .resolve_response(
                    &req_id,
                    ProxiedHttpResponse {
                        status,
                        headers,
                        body,
                    },
                );
        }
        HubToWorkerFrame::RepoSync {
            project_id,
            origin_url,
            base_branch,
        } => {
            tokio::spawn(async move {
                let lock = state.repo_write_lock(&format!("bare:{project_id}")).await;
                let _writing = lock.lock().await;
                let req = WorkerRepoSyncReq {
                    origin_url,
                    base_branch,
                };
                match git_sync::sync_origin(&state.data_dir, &project_id, req).await {
                    Ok(resp) => match resp.origin {
                        OriginSync::UpToDate { .. } | OriginSync::FastForwarded { .. } => {}
                        OriginSync::Diverged {
                            local_ahead,
                            remote_ahead,
                        } => {
                            eprintln!(
                                "[worker] repo sync for '{project_id}' diverged (local_ahead={local_ahead}, remote_ahead={remote_ahead})"
                            );
                        }
                        OriginSync::Unreachable { error } => {
                            eprintln!(
                                "[worker] repo sync for '{project_id}' unreachable: {error}"
                            );
                        }
                        OriginSync::AuthFailed { error } => {
                            eprintln!(
                                "[worker] repo sync for '{project_id}' auth failed: {error}"
                            );
                        }
                    },
                    Err(err) => {
                        eprintln!("[worker] repo sync for '{project_id}' failed: {err}");
                    }
                }
            });
        }
        HubToWorkerFrame::VaultPrepareDrop {
            req_id,
            task_id,
            drop_id,
        } => {
            let store = roger_mcp::vault::drops::DropFileStore::new(&state.data_dir);
            let frame = match store.prepare_drop(&task_id, Some(&drop_id)) {
                Ok(prepared) => WorkerToHubFrame::VaultPrepareDropResponse {
                    req_id,
                    path: Some(prepared.path),
                    error: None,
                },
                Err(e) => WorkerToHubFrame::VaultPrepareDropResponse {
                    req_id,
                    path: None,
                    error: Some(e),
                },
            };
            let _ = tx.send(frame);
        }
        HubToWorkerFrame::VaultInspectDrop {
            req_id,
            task_id,
            drop_id,
            explicit_key,
        } => {
            let store = roger_mcp::vault::drops::DropFileStore::new(&state.data_dir);
            let frame = match store.inspect_drop(&task_id, &drop_id, explicit_key.as_deref()) {
                Ok(inspected) => WorkerToHubFrame::VaultInspectDropResponse {
                    req_id,
                    key: Some(inspected.key),
                    byte_len: Some(inspected.byte_len),
                    sha256_prefix: Some(inspected.sha256_prefix),
                    error: None,
                },
                Err(e) => WorkerToHubFrame::VaultInspectDropResponse {
                    req_id,
                    key: None,
                    byte_len: None,
                    sha256_prefix: None,
                    error: Some(e),
                },
            };
            let _ = tx.send(frame);
        }
        HubToWorkerFrame::VaultReadDrop {
            req_id,
            task_id,
            drop_id,
            explicit_key,
        } => {
            let store = roger_mcp::vault::drops::DropFileStore::new(&state.data_dir);
            let frame = match store.read_drop(&task_id, &drop_id, explicit_key.as_deref()) {
                Ok(contents) => WorkerToHubFrame::VaultReadDropResponse {
                    req_id,
                    key: Some(contents.key),
                    value: Some(contents.value),
                    byte_len: Some(contents.byte_len),
                    sha256_prefix: Some(contents.sha256_prefix),
                    error: None,
                },
                Err(e) => WorkerToHubFrame::VaultReadDropResponse {
                    req_id,
                    key: None,
                    value: None,
                    byte_len: None,
                    sha256_prefix: None,
                    error: Some(e),
                },
            };
            let _ = tx.send(frame);
        }
        HubToWorkerFrame::VaultShredDrop {
            req_id,
            task_id,
            drop_id,
        } => {
            let store = roger_mcp::vault::drops::DropFileStore::new(&state.data_dir);
            let frame = match store.shred_drop(&task_id, &drop_id) {
                Ok(deleted) => WorkerToHubFrame::VaultShredDropResponse {
                    req_id,
                    deleted,
                    error: None,
                },
                Err(e) => WorkerToHubFrame::VaultShredDropResponse {
                    req_id,
                    deleted: false,
                    error: Some(e),
                },
            };
            let _ = tx.send(frame);
        }
    }
}

async fn take_merged_work(
    state: &WorkerServerState,
    dispatch: &RemoteTurnDispatch,
    wt_path: &Path,
) -> Result<(), String> {
    let mirror = git_sync::repo_dir(&state.data_dir, &dispatch.project_id)?;
    for branch in &dispatch.unmerged {
        git_sync::take_branch(wt_path, &mirror, &branch.branch, &branch.sha).await?;
    }
    match dispatch.branch_sha.as_deref() {
        Some(sha) => git_sync::catch_up_worktree(wt_path, &mirror, sha).await,
        None => Ok(()),
    }
}

async fn run_remote_turn(
    state: WorkerServerState,
    tx: mpsc::UnboundedSender<WorkerToHubFrame>,
    dispatch: RemoteTurnDispatch,
) {
    let task_id = dispatch.task_id.clone();
    let run_id = dispatch.run_id.clone();
    // why: a hub that lost the connection sends the turn again while the old one may still run,
    // and two agents must never share a worktree.
    let turn_lock = state
        .turn_locks
        .lock()
        .await
        .entry(task_id.clone())
        .or_default()
        .clone();
    state.cancel_active_turn(&task_id).await;
    let cancelled = Arc::new(AtomicBool::new(false));
    state.running_turns().insert(
        task_id.clone(),
        RunningTurn {
            run_id: run_id.clone(),
            cancelled: cancelled.clone(),
        },
    );
    let _one_turn = turn_lock.lock().await;
    state.outbox.remove_task(&task_id);
    let failed = |error: String, acp_session_id: Option<String>| FinishedTurn {
        task_id: task_id.clone(),
        run_id: run_id.clone(),
        outcome: "failed".to_string(),
        acp_session_id,
        error: Some(error),
        ..Default::default()
    };

    let current_settings = state.db.get_settings().unwrap_or_default();
    let ram_pct = if state.compute.has_sample() {
        state.compute.latest_worker_load(&current_settings).ram_pct
    } else {
        0.0
    };
    let active_count = state.active_tasks.lock().await.len();
    if let Err(err) = state.evaluate_turn_admission(active_count, ram_pct) {
        state.deliver_turn_result(&tx, failed(err, dispatch.acp_session_id));
        return;
    }
    let is_repoless = dispatch.project_id.trim().is_empty();
    let branch = if is_repoless {
        String::new()
    } else if dispatch.use_worktree {
        dispatch.branch.clone()
    } else {
        dispatch.base_branch.clone()
    };

    state
        .mcp_proxy
        .register_task_token(&task_id, &dispatch.session_token);

    let made = if is_repoless {
        git_sync::ensure_task_scratch_dir(&state.data_dir, &task_id)
    } else {
        let lookup_keys: Vec<&str> = dispatch
            .repo_id
            .as_deref()
            .into_iter()
            .chain(std::iter::once(dispatch.project_id.as_str()))
            .collect();
        let checkout_path = state.resolve_checkout_path_for_keys(&lookup_keys);
        let lock_key = match checkout_path {
            Some(ref path) => format!("checkout:{}", path.display()),
            None => format!("bare:{}", dispatch.project_id),
        };
        let lock = state.repo_write_lock(&lock_key).await;
        let _writing = lock.lock().await;
        let made = if let Some(checkout_path) = checkout_path {
            git_sync::ensure_task_worktree_from_checkout(
                &state.data_dir,
                &checkout_path,
                &dispatch.repo_slug,
                &branch,
                Some(&dispatch.base_branch),
                &dispatch.base_sha,
                None,
            )
            .await
        } else {
            git_sync::ensure_task_worktree(
                &state.data_dir,
                &dispatch.project_id,
                &dispatch.repo_slug,
                &branch,
                &dispatch.base_sha,
            )
            .await
        };
        match made {
            Ok(wt_path) => match take_merged_work(&state, &dispatch, &wt_path).await {
                Ok(()) => {
                    if dispatch.auto_merge_base && !dispatch.base_sha.trim().is_empty() {
                        if let Ok(source_repo_dir) =
                            git_sync::repo_dir(&state.data_dir, &dispatch.project_id)
                        {
                            if let Err(err) = git_sync::merge_base_into_worktree(
                                &wt_path,
                                &source_repo_dir,
                                &dispatch.base_sha,
                            )
                            .await
                            {
                                eprintln!(
                                    "[worker] auto-merge base into {} failed: {err}",
                                    wt_path.display()
                                );
                            }
                        }
                    }
                    Ok(wt_path)
                }
                Err(err) => Err(err),
            },
            failed => failed,
        }
    };
    let wt_path = match made {
        Ok(p) => p,
        Err(e) => {
            state.deliver_turn_result(&tx, failed(e, dispatch.acp_session_id));
            return;
        }
    };

    state
        .remember_task_worktree(
            &task_id,
            (
                dispatch.project_id.clone(),
                dispatch.repo_slug.clone(),
                branch.clone(),
                wt_path.clone(),
            ),
        )
        .await;

    let cwd_str = wt_path.to_string_lossy().to_string();
    if let Some(sid) = dispatch
        .acp_session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let existing = state
            .db
            .get_acp_session(&task_id, &dispatch.agent_id, &cwd_str)
            .ok()
            .flatten();
        if existing.is_none() {
            let _ = state.db.upsert_acp_session(&PersistedAcpSession {
                chat_id: task_id.clone(),
                agent_id: dispatch.agent_id.clone(),
                cwd: cwd_str.clone(),
                session_id: sid.to_string(),
                sent_message_ids: Vec::new(),
                model: dispatch.model.clone().unwrap_or_default(),
                last_context_size: None,
            });
        }
    }

    let mut settings = state.db.get_settings().unwrap_or_default();
    if dispatch.skip_permission_prompts {
        settings.skip_permission_prompts();
    }
    let now = Utc::now().to_rfc3339();
    let project = (!is_repoless).then(|| Project {
        id: dispatch.project_id.clone(),
        name: dispatch.repo_slug.clone(),
        description: String::new(),
        path: cwd_str.clone(),
        color: "#6b7280".to_string(),
        ticket_prefix: String::new(),
        default_branch: Some(dispatch.base_branch.clone()),
        default_use_worktree: dispatch.use_worktree,
        auto_push_on_merge: false,
        auto_merge_base: true,
        linear_team_keys: Vec::new(),
        linear_project_ids: Vec::new(),
        run_commands: Vec::new(),
        default_node_id: None,
        repos: Vec::new(),
        vault_secret_keys: Vec::new(),
        vault_project_id: None,
        created_at: now.clone(),
        updated_at: now.clone(),
    });
    let history = vec![ChatMessage {
        id: run_id.clone(),
        chat_id: task_id.clone(),
        role: "user".to_string(),
        content: dispatch.prompt.clone(),
        model: dispatch.model.clone(),
        attachments: Vec::new(),
        thoughts: Vec::new(),
        tool_calls: Vec::new(),
        plan: Vec::new(),
        context_items: Vec::new(),
        hidden: false,
        created_at: now,
    }];
    let worker_worktrees_dir = state.data_dir.join("worktrees");
    let mut readonly_companions = Vec::new();
    for extra in &dispatch.extra_repos {
        let Some(checkout_path) = state.resolve_checkout_path_for_keys(&[&extra.repo_id]) else {
            continue;
        };
        match ensure_readonly_worktree(
            &checkout_path,
            &worker_worktrees_dir,
            &task_id,
            &extra.repo_id,
            extra.base_branch.as_deref(),
            extra.base_sha.as_deref(),
        )
        .await
        {
            Ok(ro_path) => {
                let name = extra
                    .github_repo
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        checkout_path
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                    })
                    .unwrap_or_else(|| extra.repo_id.clone());
                readonly_companions.push(ReadonlyWorktree {
                    name,
                    path: ro_path,
                });
            }
            Err(e) => {
                eprintln!(
                    "[worker] failed to prepare readonly worktree for '{}' ({}): {e}",
                    extra.repo_id, task_id
                );
            }
        }
    }
    let extra_dirs: Vec<String> = readonly_companions
        .iter()
        .map(|c| c.path.to_string_lossy().to_string())
        .collect();
    let mut context_block = dispatch.context_block.clone();
    if let Some(ro_note) = format_readonly_repos_context_note(&readonly_companions) {
        if !context_block.trim().is_empty() {
            context_block.push_str("\n\n");
        }
        context_block.push_str(&ro_note);
    }

    let env_overrides: BTreeMap<String, String> = dispatch.env_overrides.into_iter().collect();
    let req = AcpTurnRequest {
        chat_id: task_id.clone(),
        agent_id: dispatch.agent_id.clone(),
        model: dispatch.model.clone(),
        project,
        workspace_override: Some(wt_path.clone()),
        branch: (!is_repoless).then(|| branch.clone()),
        extra_dirs,
        history,
        context_block,
        settings,
        attachments_dir: state.data_dir.join("attachments"),
        env_overrides,
    };

    let (cancel_tx, cancel_rx) = oneshot::channel();
    let cancel_reason = Arc::new(std::sync::Mutex::new(None));
    let pre_cancel_processes = Arc::new(Mutex::new(None));
    state.active_tasks.lock().await.insert(
        task_id.clone(),
        ActiveTurn {
            started_at: Instant::now(),
            may_pause: dispatch.may_pause,
            cancel_tx: Some(cancel_tx),
            cancel_reason: cancel_reason.clone(),
            pre_cancel_processes: pre_cancel_processes.clone(),
        },
    );
    // why: a cancel that came while the worktree was being made found no turn to stop.
    if cancelled.load(Ordering::SeqCst) {
        state.cancel_active_turn(&task_id).await;
    }

    let (ev_tx, mut ev_rx) = mpsc::channel::<AcpStreamEvent>(128);
    let fwd_state = state.clone();
    let fwd_task_id = task_id.clone();
    let fwd_run_id = run_id.clone();
    let forwarder = tokio::spawn(async move {
        let mut delta_buf = String::new();
        let mut last_flush = Instant::now();
        let flush_interval = Duration::from_millis(DELTA_FLUSH_MS);
        let mut last_error: Option<String> = None;
        let mut transcript = TurnTranscript::default();

        let mut ticker = tokio::time::interval(flush_interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                maybe_ev = ev_rx.recv() => {
                    match maybe_ev {
                        Some(AcpStreamEvent::Delta(chunk)) => {
                            transcript.content.push_str(&chunk);
                            delta_buf.push_str(&chunk);
                            if last_flush.elapsed() >= flush_interval {
                                let out = std::mem::take(&mut delta_buf);
                                last_flush = Instant::now();
                                fwd_state.send_ws_frame(WorkerToHubFrame::TaskProgress {
                                    task_id: fwd_task_id.clone(),
                                    run_id: fwd_run_id.clone(),
                                    delta: Some(out),
                                    thought: None,
                                    tool_call: None,
                                    files_changed: false,
                                });
                            }
                        }
                        Some(AcpStreamEvent::Thought(thought)) => {
                            transcript.thought.push_str(&thought);
                            let pending_delta = (!delta_buf.is_empty()).then(|| {
                                last_flush = Instant::now();
                                std::mem::take(&mut delta_buf)
                            });
                            fwd_state.send_ws_frame(WorkerToHubFrame::TaskProgress {
                                task_id: fwd_task_id.clone(),
                                run_id: fwd_run_id.clone(),
                                delta: pending_delta,
                                thought: Some(thought),
                                tool_call: None,
                                files_changed: false,
                            });
                        }
                        Some(AcpStreamEvent::ToolCall(tc)) => {
                            transcript.record_tool_call(&tc);
                            let files_changed = !is_repoless
                                && matches!(
                                    tc.kind.as_str(),
                                    "edit" | "write" | "delete" | "execute"
                                );
                            let pending_delta = (!delta_buf.is_empty()).then(|| {
                                last_flush = Instant::now();
                                std::mem::take(&mut delta_buf)
                            });
                            fwd_state.send_ws_frame(WorkerToHubFrame::TaskProgress {
                                task_id: fwd_task_id.clone(),
                                run_id: fwd_run_id.clone(),
                                delta: pending_delta,
                                thought: None,
                                tool_call: Some(tc),
                                files_changed,
                            });
                        }
                        Some(AcpStreamEvent::Error(e)) => {
                            last_error = Some(e);
                        }
                        Some(AcpStreamEvent::Plan(entries)) => {
                            fwd_state.send_ws_frame(WorkerToHubFrame::TaskPlan {
                                task_id: fwd_task_id.clone(),
                                run_id: fwd_run_id.clone(),
                                entries,
                            });
                        }
                        Some(AcpStreamEvent::Usage(_)) => {}
                        None => break,
                    }
                }
                _ = ticker.tick() => {
                    if !delta_buf.is_empty() {
                        let out = std::mem::take(&mut delta_buf);
                        last_flush = Instant::now();
                        fwd_state.send_ws_frame(WorkerToHubFrame::TaskProgress {
                            task_id: fwd_task_id.clone(),
                            run_id: fwd_run_id.clone(),
                            delta: Some(out),
                            thought: None,
                            tool_call: None,
                            files_changed: false,
                        });
                    }
                }
            }
        }

        if !delta_buf.is_empty() {
            fwd_state.send_ws_frame(WorkerToHubFrame::TaskProgress {
                task_id: fwd_task_id,
                run_id: fwd_run_id,
                delta: Some(delta_buf),
                thought: None,
                tool_call: None,
                files_changed: false,
            });
        }
        (last_error, transcript)
    });

    let turn_res = state
        .acp_manager
        .stream_turn_with_recap(req, dispatch.recap.clone(), ev_tx, cancel_rx)
        .await;
    let (stream_err, mut transcript) = forwarder.await.unwrap_or_default();
    state.active_tasks.lock().await.remove(&task_id);

    let recorded_cancel = cancel_reason
        .lock()
        .ok()
        .and_then(|g| g.clone());

    if matches!(recorded_cancel, Some(TurnCancelReason::PausedForLoad(_))) {
        let leftovers = state.acp_manager.snapshot_chat_processes(&task_id).await;
        state
            .acp_manager
            .terminate_chat_processes(&task_id, leftovers)
            .await;
        if let Some(pre) = pre_cancel_processes.lock().await.take() {
            pre.terminate().await;
        }
    }

    let dirty_readonly = check_and_reset_readonly_worktrees(&readonly_companions).await;
    if let Some(note) = format_dirty_readonly_note(&dirty_readonly) {
        let delta = format!("\n\n{note}");
        transcript.content.push_str(&delta);
        state.send_ws_frame(WorkerToHubFrame::TaskProgress {
            task_id: task_id.clone(),
            run_id: run_id.clone(),
            delta: Some(delta),
            thought: None,
            tool_call: None,
            files_changed: false,
        });
    }

    let (head_sha, dirty) = if is_repoless {
        (None, false)
    } else {
        git_sync::worktree_head_and_dirty(&wt_path).await
    };

    let (outcome, error, clear_acp_session) = match recorded_cancel {
        Some(TurnCancelReason::PausedForLoad(reason)) => (
            TURN_OUTCOME_PAUSED_FOR_LOAD.to_string(),
            Some(reason),
            false,
        ),
        Some(TurnCancelReason::UserCancel) => (
            "cancelled".to_string(),
            turn_res.err().or(stream_err),
            false,
        ),
        None => match turn_res {
            Ok(()) => ("completed".to_string(), stream_err, false),
            Err(e) => match roger_runtime::engine_errors::parse_safeguard_blocked_error(&e) {
                Some(explanation) => (
                    TURN_OUTCOME_SAFEGUARD_BLOCKED.to_string(),
                    explanation,
                    true,
                ),
                None if e.to_ascii_lowercase().contains("cancel") => {
                    ("cancelled".to_string(), Some(e), false)
                }
                None => ("failed".to_string(), Some(e), false),
            },
        },
    };

    let acp_session_id = if clear_acp_session {
        None
    } else {
        state
            .db
            .get_acp_session(&task_id, &dispatch.agent_id, &cwd_str)
            .ok()
            .flatten()
            .map(|s| s.session_id)
            .or(dispatch.acp_session_id)
    };

    state.deliver_turn_result(
        &tx,
        FinishedTurn {
            task_id,
            run_id,
            outcome,
            acp_session_id,
            head_sha,
            dirty,
            error,
            content: transcript.content,
            thought: transcript.thought,
            tool_calls: transcript.tool_calls,
        },
    );
}

pub const READONLY_WORKTREES_DIR: &str = "readonly";
const READONLY_GIT_TIMEOUT_SECS: u64 = 30;

#[derive(Debug, Clone)]
pub struct ReadonlyWorktree {
    pub name: String,
    pub path: PathBuf,
}

fn valid_readonly_segment(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if matches!(trimmed, "" | "." | "..")
        || trimmed.contains("..")
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(format!("Invalid readonly worktree segment '{raw}'"));
    }
    Ok(trimmed.to_string())
}

pub fn readonly_task_dir(worktrees_dir: &Path, task_id: &str) -> Result<PathBuf, String> {
    let tid = valid_readonly_segment(task_id)?;
    Ok(worktrees_dir.join(READONLY_WORKTREES_DIR).join(tid))
}

pub fn readonly_worktree_path(
    worktrees_dir: &Path,
    task_id: &str,
    repo_id: &str,
) -> Result<PathBuf, String> {
    let rid = valid_readonly_segment(repo_id)?;
    Ok(readonly_task_dir(worktrees_dir, task_id)?.join(rid))
}

async fn resolve_readonly_commit(
    repo_path: &Path,
    base_branch: Option<&str>,
    base_sha: Option<&str>,
) -> Result<String, String> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(sha) = base_sha.map(str::trim).filter(|s| !s.is_empty()) {
        candidates.push(format!("{sha}^{{commit}}"));
    }
    if let Some(branch) = base_branch.map(str::trim).filter(|s| !s.is_empty()) {
        candidates.push(format!("refs/remotes/origin/{branch}^{{commit}}"));
        candidates.push(format!("refs/heads/{branch}^{{commit}}"));
    }
    candidates.push("refs/remotes/origin/HEAD^{commit}".to_string());
    candidates.push("HEAD^{commit}".to_string());

    for spec in candidates {
        if let Ok(out) = roger_workspace::git_diff::run_git_with_timeout(
            repo_path,
            &["rev-parse", "--verify", "--quiet", &spec],
            READONLY_GIT_TIMEOUT_SECS,
        )
        .await
        {
            let sha = out.trim();
            if !sha.is_empty() {
                return Ok(sha.to_string());
            }
        }
    }
    Err(format!(
        "Could not resolve base commit for '{}'",
        repo_path.display()
    ))
}

pub async fn ensure_readonly_worktree(
    repo_path: &Path,
    worktrees_dir: &Path,
    task_id: &str,
    repo_id: &str,
    base_branch: Option<&str>,
    base_sha: Option<&str>,
) -> Result<PathBuf, String> {
    if !repo_path.is_dir() || !repo_path.join(".git").exists() {
        return Err(format!(
            "Repository path '{}' is not a git checkout",
            repo_path.display()
        ));
    }
    let ro_path = readonly_worktree_path(worktrees_dir, task_id, repo_id)?;
    if ro_path.join(".git").exists() {
        return Ok(ro_path);
    }
    if ro_path.exists() {
        let _ = std::fs::remove_dir_all(&ro_path);
    }
    if let Some(parent) = ro_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    let commit = resolve_readonly_commit(repo_path, base_branch, base_sha).await?;
    let ro_str = ro_path.to_string_lossy().to_string();
    roger_workspace::git_diff::run_git_with_timeout(
        repo_path,
        &["worktree", "add", "--detach", &ro_str, &commit],
        READONLY_GIT_TIMEOUT_SECS,
    )
    .await?;
    Ok(ro_path)
}

pub fn format_readonly_repos_context_note(
    companions: &[ReadonlyWorktree],
) -> Option<String> {
    if companions.is_empty() {
        return None;
    }
    let mut out = String::from(
        "### Companion workspace repositories (read-only)\n\
         The following companion repositories in this workspace are mounted as detached read-only worktrees for reference. Do not edit them; any changes made there are not kept:",
    );
    for c in companions {
        out.push_str(&format!("\n- `{}`: `{}`", c.name, c.path.display()));
    }
    Some(out)
}

pub async fn check_and_reset_readonly_worktrees(
    companions: &[ReadonlyWorktree],
) -> Vec<String> {
    let mut dirty_repos = Vec::new();
    for companion in companions {
        if !companion.path.is_dir() {
            continue;
        }
        let Ok(status) = roger_workspace::git_diff::run_git_with_timeout(
            &companion.path,
            &["status", "--porcelain"],
            READONLY_GIT_TIMEOUT_SECS,
        )
        .await
        else {
            continue;
        };
        if !status.trim().is_empty() {
            dirty_repos.push(companion.name.clone());
            let _ = roger_workspace::git_diff::run_git_with_timeout(
                &companion.path,
                &["reset", "--hard"],
                READONLY_GIT_TIMEOUT_SECS,
            )
            .await;
            let _ = roger_workspace::git_diff::run_git_with_timeout(
                &companion.path,
                &["clean", "-fd"],
                READONLY_GIT_TIMEOUT_SECS,
            )
            .await;
        }
    }
    dirty_repos
}

pub fn format_dirty_readonly_note(dirty_repos: &[String]) -> Option<String> {
    if dirty_repos.is_empty() {
        return None;
    }
    Some(format!(
        "Note: Edits in read-only companion repo(s) ({}) were not kept.",
        dirty_repos.join(", ")
    ))
}

fn readonly_worktree_parent_repo(worktree: &Path) -> Option<PathBuf> {
    let gitlink = worktree.join(".git");
    let link = std::fs::read_to_string(&gitlink).ok()?;
    let admin = std::fs::canonicalize(
        worktree.join(link.trim().strip_prefix("gitdir:")?.trim()),
    )
    .ok()?;
    let admins = admin.parent()?;
    let common = admins.parent()?;
    if admins.file_name()? != "worktrees" || common.file_name()? != ".git" {
        return None;
    }
    Some(common.parent()?.to_path_buf())
}

pub async fn cleanup_readonly_worktrees_for_task(
    worktrees_dir: &Path,
    task_id: &str,
) -> Result<(), String> {
    let task_dir = readonly_task_dir(worktrees_dir, task_id)?;
    if !task_dir.exists() {
        return Ok(());
    }
    let entries = std::fs::read_dir(&task_dir)
        .map_err(|e| format!("read {}: {e}", task_dir.display()))?;
    for entry in entries.flatten() {
        let ro_path = entry.path();
        if !ro_path.is_dir() {
            continue;
        }
        let parent_repo = readonly_worktree_parent_repo(&ro_path);
        if let Some(repo) = parent_repo.as_deref() {
            let ro_str = ro_path.to_string_lossy().to_string();
            let removed = roger_workspace::git_diff::run_git_with_timeout(
                repo,
                &["worktree", "remove", "--force", &ro_str],
                READONLY_GIT_TIMEOUT_SECS,
            )
            .await;
            if removed.is_err() {
                let _ = std::fs::remove_dir_all(&ro_path);
                let _ = roger_workspace::git_diff::run_git_with_timeout(
                    repo,
                    &["worktree", "prune"],
                    READONLY_GIT_TIMEOUT_SECS,
                )
                .await;
            }
        } else {
            let _ = std::fs::remove_dir_all(&ro_path);
        }
    }
    if task_dir.exists() {
        std::fs::remove_dir_all(&task_dir)
            .map_err(|e| format!("remove {}: {e}", task_dir.display()))?;
    }
    let ro_root = worktrees_dir.join(READONLY_WORKTREES_DIR);
    if ro_root.is_dir()
        && std::fs::read_dir(&ro_root).is_ok_and(|mut it| it.next().is_none())
    {
        let _ = std::fs::remove_dir(&ro_root);
    }
    Ok(())
}

async fn worker_shutdown_signal() {
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(_) => {
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate => {}
    }
}

const CONFIRM_UPDATE_AFTER: Duration = Duration::from_secs(60);

pub async fn serve_worker(
    cfg: WorkerServerConfig,
    extra: ExtraRoutes,
    update_watch: Option<boot_guard::Watch>,
) -> Result<(), String> {
    let bind_addr = SocketAddr::from((cfg.bind_ip, cfg.port));
    let worker_name = cfg.worker_name.clone();
    let (state, proxy_handle) = WorkerServerState::new(cfg).await?;
    let load_handle = state.spawn_load_loop();
    let removal_handle = state.spawn_removal_loop();
    state.trigger_agent_caps_refresh();
    let proxy_port = state.proxy_port;
    let active_tasks = state.active_tasks.clone();
    let terminals = state.terminals.clone();
    // why: a held lock means a task is starting or ending right now.
    let awake_execs = state.execs.clone();
    let _keep_awake = roger_runtime::keep_awake::spawn_keep_awake(move || {
        active_tasks.try_lock().map_or(true, |tasks| !tasks.is_empty())
            || terminals.has_open_terminals()
            || awake_execs.has_running()
    });
    let ws_shutdown = state.ws_shutdown.clone();
    let execs = state.execs.clone();
    let app = build_worker_router(state, extra);
    let listener = tokio::net::TcpListener::bind(bind_addr)
        .await
        .map_err(|e| format!("Failed to bind worker on {bind_addr}: {e}"))?;
    println!("roger-worker '{worker_name}' listening on http://{bind_addr} (mcp-proxy :{proxy_port})");
    let confirm_update = update_watch.map(|watch| {
        tokio::spawn(async move {
            tokio::time::sleep(CONFIRM_UPDATE_AFTER).await;
            watch.confirm();
        })
    });
    let service = app.into_make_service_with_connect_info::<SocketAddr>();
    let res = axum::serve(listener, service)
        .with_graceful_shutdown(async move {
            worker_shutdown_signal().await;
            let _ = ws_shutdown.send(Some("Worker shutting down".to_string()));
        })
        .await
        .map_err(|e| format!("Worker server error: {e}"));
    if let Some(confirm) = confirm_update {
        confirm.abort();
    }
    execs.shutdown().await;
    load_handle.abort();
    removal_handle.abort();
    proxy_handle.abort();
    res
}

#[cfg(any(test, feature = "test-support"))]
pub async fn spawn_worker_with_state_for_test(
    data_dir: PathBuf,
    token: String,
    register_mock_agent: bool,
) -> Result<(SocketAddr, WorkerServerState, tokio::task::JoinHandle<()>), String> {
    let cfg = WorkerServerConfig {
        node_id: "wkr_test".to_string(),
        worker_name: "Test Worker".to_string(),
        bind_ip: IpAddr::from([127, 0, 0, 1]),
        port: 0,
        data_dir,
        token,
        max_concurrent_tasks: 2,
        max_heavy_commands: 2,
        register_mock_agent,
        update_target: None,
        source_dir: None,
        allow_terminals: true,
        config_path: None,
        projects_root: None,
    };
    let (state, proxy_handle) = WorkerServerState::new(cfg).await?;
    let app = build_worker_router(state.clone(), no_extra_routes);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("bind test worker: {e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("test worker addr: {e}"))?;
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
        proxy_handle.abort();
    });
    Ok((addr, state, handle))
}

#[cfg(any(test, feature = "test-support"))]
pub async fn spawn_worker_server_for_test(
    data_dir: PathBuf,
    token: String,
    register_mock_agent: bool,
) -> Result<(SocketAddr, tokio::task::JoinHandle<()>), String> {
    spawn_updatable_worker_for_test(data_dir, token, register_mock_agent, None).await
}

#[cfg(any(test, feature = "test-support"))]
pub async fn spawn_updatable_worker_for_test(
    data_dir: PathBuf,
    token: String,
    register_mock_agent: bool,
    update_target: Option<UpdateTarget>,
) -> Result<(SocketAddr, tokio::task::JoinHandle<()>), String> {
    let cfg = WorkerServerConfig {
        node_id: "wkr_test".to_string(),
        worker_name: "Test Worker".to_string(),
        bind_ip: IpAddr::from([127, 0, 0, 1]),
        port: 0,
        data_dir,
        token,
        max_concurrent_tasks: 2,
        max_heavy_commands: 2,
        register_mock_agent,
        update_target,
        source_dir: None,
        allow_terminals: true,
        config_path: None,
        projects_root: None,
    };
    let (state, proxy_handle) = WorkerServerState::new(cfg).await?;
    let app = build_worker_router(state, no_extra_routes);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("bind test worker: {e}"))?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("test worker addr: {e}"))?;
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
        proxy_handle.abort();
    });
    Ok((addr, handle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{WorkerConfigSyncBundle, WorkerSyncedSettings};
    use std::collections::BTreeMap;

    #[tokio::test]
    async fn health_probe_auth_and_config_sync_endpoints() {
        let dir = std::env::temp_dir().join(format!("roger-worker-srv-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let token = "rgw_test_secret_token".to_string();
        let (addr, handle) = spawn_worker_server_for_test(dir.clone(), token.clone(), false)
            .await
            .unwrap();
        let client = reqwest::Client::new();
        let base = format!("http://{addr}");

        let health = client.get(format!("{base}/worker/health")).send().await.unwrap();
        assert_eq!(health.status(), StatusCode::OK);
        let h_json: serde_json::Value = health.json().await.unwrap();
        assert_eq!(h_json["ok"], true);
        assert_eq!(h_json["node_id"], "wkr_test");

        let unauth = client.get(format!("{base}/worker/probe")).send().await.unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        let wrong = client
            .get(format!("{base}/worker/probe"))
            .bearer_auth("wrong")
            .send()
            .await
            .unwrap();
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

        let probe = client
            .get(format!("{base}/worker/probe"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(probe.status(), StatusCode::OK);
        let p: WorkerProbeResponse = probe.json().await.unwrap();
        assert!(p.ok);
        assert_eq!(p.node_id, "wkr_test");
        assert_eq!(p.protocol_version, WORKER_PROTOCOL_VERSION);
        assert_eq!(p.synced_config_hash, None);

        let refs = client
            .get(format!("{base}/worker/repos/proj1/refs"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(refs.status(), StatusCode::OK);
        let refs_json: crate::protocol::WorkerRefsResponse = refs.json().await.unwrap();
        assert!(!refs_json.has_repo);

        let bundle = WorkerConfigSyncBundle {
            config_hash: "deadbeef".to_string(),
            synced_at: "2026-12-26T00:00:00Z".to_string(),
            mcp_servers: vec![],
            mcp_secrets: BTreeMap::new(),
            git_credentials: std::collections::BTreeMap::new(),
            agents: vec![],
            settings: WorkerSyncedSettings::from_app_settings(&roger_backend_models::models::AppSettings::default()),
        };
        let sync = client
            .post(format!("{base}/worker/config/sync"))
            .bearer_auth(&token)
            .json(&bundle)
            .send()
            .await
            .unwrap();
        assert_eq!(sync.status(), StatusCode::OK);

        let probe2: WorkerProbeResponse = client
            .get(format!("{base}/worker/probe"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(probe2.synced_config_hash.as_deref(), Some("deadbeef"));

        handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn worker_update_closes_websocket_cleanly_before_restart() {
        use std::sync::atomic::{AtomicBool, Ordering};
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
        use tokio_tungstenite::tungstenite::Message as WsMessage;

        let dir = std::env::temp_dir().join(format!("roger-worker-ws-close-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe_path = dir.join("roger-worker-bin");
        let restarted = Arc::new(AtomicBool::new(false));
        let restarted_flag = restarted.clone();
        let (restarted_tx, restarted_rx) = oneshot::channel();
        let restarted_tx = Arc::new(std::sync::Mutex::new(Some(restarted_tx)));

        let token = "rgw_ws_close_test".to_string();
        let (addr, handle) = spawn_updatable_worker_for_test(
            dir.clone(),
            token.clone(),
            false,
            Some(UpdateTarget {
                exe: exe_path,
                restart: Arc::new(move || {
                    restarted_flag.store(true, Ordering::SeqCst);
                    if let Some(tx) = restarted_tx.lock().unwrap().take() {
                        let _ = tx.send(());
                    }
                }),
            }),
        )
        .await
        .unwrap();

        let mut req = format!("ws://{addr}/worker/session")
            .into_client_request()
            .unwrap();
        req.headers_mut().insert(
            "authorization",
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
        let (mut ws_stream, _) = tokio_tungstenite::connect_async(req).await.unwrap();

        let first = tokio::time::timeout(Duration::from_secs(5), ws_stream.next())
            .await
            .expect("initial heartbeat")
            .expect("ws frame")
            .expect("ok frame");
        assert!(matches!(first, WsMessage::Text(_)));

        let fake_bin = b"#!/bin/sh\nexit 0\n".to_vec();
        let build_hash = self_update::fingerprint(&fake_bin);
        let resp = reqwest::Client::new()
            .post(format!("http://{addr}/worker/update"))
            .bearer_auth(&token)
            .header(self_update::BUILD_HEADER, &build_hash)
            .body(fake_bin)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let close_frame = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(item) = ws_stream.next().await {
                match item {
                    Ok(WsMessage::Close(frame)) => return Ok(frame),
                    Ok(_) => {}
                    Err(err) => return Err(err),
                }
            }
            panic!("ws closed without Close frame");
        })
        .await
        .expect("timed out waiting for close frame")
        .expect("expected clean close frame instead of WS error");

        let frame = close_frame.expect("close frame payload");
        assert_eq!(frame.code, CloseCode::Away);
        assert_eq!(frame.reason.as_str(), "Worker restarting");

        tokio::time::timeout(Duration::from_secs(5), restarted_rx)
            .await
            .expect("restart callback did not run")
            .unwrap();
        assert!(restarted.load(Ordering::SeqCst));

        handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn test_worker_cfg(data_dir: PathBuf) -> WorkerServerConfig {
        WorkerServerConfig {
            node_id: "wkr_load_test".to_string(),
            worker_name: "Load Test Worker".to_string(),
            bind_ip: IpAddr::from([127, 0, 0, 1]),
            port: 0,
            data_dir,
            token: "rgw_load_token".to_string(),
            max_concurrent_tasks: 4,
            max_heavy_commands: 2,
            register_mock_agent: false,
            update_target: None,
            source_dir: None,
            allow_terminals: true,
            config_path: None,
            projects_root: None,
        }
    }

    fn sample(cpu: f32, gpu: Option<f32>, ram: f32) -> RawComputeSample {
        RawComputeSample {
            cpu_pct: cpu,
            gpu_pct: gpu,
            gpu_memory_used_mb: None,
            gpu_memory_total_mb: None,
            ram_pct: ram,
            ram_used_gb: ram * 0.32,
            ram_total_gb: 32.0,
        }
    }

    #[tokio::test]
    async fn build_slots_initialize_at_startup_and_throttle_on_load() {
        let dir = std::env::temp_dir().join(format!("roger-worker-slots-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        {
            let db = Database::open(&dir).unwrap();
            let mut settings = db.get_settings().unwrap();
            settings.compute_caps_enabled = true;
            settings.compute_max_heavy_commands = 3;
            settings.compute_max_ram_pct = 85;
            db.save_settings(&settings).unwrap();
        }

        let (state, proxy_handle) = WorkerServerState::new(test_worker_cfg(dir.clone()))
            .await
            .unwrap();
        assert_eq!(roger_runtime::build_slots::read_current_limit(&dir), Some(3));

        let t0 = Instant::now();
        let holding = state.process_load_sample(sample(20.0, None, 88.0), t0).await;
        assert_eq!(holding.load.stage, LoadStage::Holding);
        assert_eq!(roger_runtime::build_slots::read_current_limit(&dir), Some(1));

        let cool1 = state
            .process_load_sample(sample(20.0, None, 74.0), t0 + Duration::from_secs(3))
            .await;
        assert_eq!(cool1.load.stage, LoadStage::Holding);
        assert_eq!(roger_runtime::build_slots::read_current_limit(&dir), Some(1));

        let open = state
            .process_load_sample(sample(20.0, None, 72.0), t0 + Duration::from_secs(6))
            .await;
        assert_eq!(open.load.stage, LoadStage::Open);
        assert_eq!(roger_runtime::build_slots::read_current_limit(&dir), Some(3));

        let (_, telemetry, _, _) = state.collect_capabilities_and_telemetry(false).await;
        assert_eq!(telemetry.max_slots, WORKER_SAFETY_CAP_TURNS);
        assert_eq!(telemetry.load.as_ref().map(|l| l.stage), Some(LoadStage::Open));

        proxy_handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn turn_admission_uses_safety_cap_32_and_ram_92_guard() {
        let dir = std::env::temp_dir().join(format!("roger-worker-adm-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (state, proxy_handle) = WorkerServerState::new(test_worker_cfg(dir.clone()))
            .await
            .unwrap();

        assert!(state.evaluate_turn_admission(0, 91.9).is_ok());
        assert!(state.evaluate_turn_admission(0, 92.0).is_err());
        assert!(state.evaluate_turn_admission(4, 50.0).is_ok());
        assert!(state.evaluate_turn_admission(31, 50.0).is_ok());
        assert!(state.evaluate_turn_admission(32, 50.0).is_err());

        proxy_handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn pausing_picks_newest_pausable_respects_cooldown_and_keeps_last_until_ram_92() {
        let dir = std::env::temp_dir().join(format!("roger-worker-pause-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (state, proxy_handle) = WorkerServerState::new(test_worker_cfg(dir.clone()))
            .await
            .unwrap();

        let mut settings = state.db.get_settings().unwrap();
        settings.compute_caps_enabled = true;
        settings.compute_auto_pause_enabled = true;
        settings.compute_max_ram_pct = 85;
        state.db.save_settings(&settings).unwrap();

        let t0 = Instant::now();
        let (tx_old, mut rx_old) = oneshot::channel();
        let (tx_new, mut rx_new) = oneshot::channel();
        let (tx_prot, mut rx_prot) = oneshot::channel();
        {
            let mut active = state.active_tasks.lock().await;
            active.insert(
                "task_old".to_string(),
                ActiveTurn {
                    started_at: t0,
                    may_pause: true,
                    cancel_tx: Some(tx_old),
                    cancel_reason: Arc::new(std::sync::Mutex::new(None)),
                    pre_cancel_processes: Arc::new(Mutex::new(None)),
                },
            );
            active.insert(
                "task_new".to_string(),
                ActiveTurn {
                    started_at: t0 + Duration::from_secs(5),
                    may_pause: true,
                    cancel_tx: Some(tx_new),
                    cancel_reason: Arc::new(std::sync::Mutex::new(None)),
                    pre_cancel_processes: Arc::new(Mutex::new(None)),
                },
            );
            active.insert(
                "task_protected".to_string(),
                ActiveTurn {
                    started_at: t0 + Duration::from_secs(10),
                    may_pause: false,
                    cancel_tx: Some(tx_prot),
                    cancel_reason: Arc::new(std::sync::Mutex::new(None)),
                    pre_cancel_processes: Arc::new(Mutex::new(None)),
                },
            );
        }

        let _ = state.process_load_sample(sample(20.0, None, 88.0), t0).await;
        let p1 = state
            .process_load_sample(sample(20.0, None, 88.0), t0 + Duration::from_secs(15))
            .await;
        assert_eq!(p1.load.stage, LoadStage::Pausing);
        assert!(rx_new.try_recv().is_ok());
        assert!(rx_old.try_recv().is_err());
        assert!(rx_prot.try_recv().is_err());

        state.active_tasks.lock().await.remove("task_new");
        let _ = state
            .process_load_sample(sample(20.0, None, 88.0), t0 + Duration::from_secs(30))
            .await;
        assert!(rx_old.try_recv().is_err());

        state.active_tasks.lock().await.remove("task_protected");
        let _ = state
            .process_load_sample(sample(20.0, None, 88.0), t0 + Duration::from_secs(46))
            .await;
        assert!(rx_old.try_recv().is_err());

        let _ = state
            .process_load_sample(sample(20.0, None, 96.0), t0 + Duration::from_secs(49))
            .await;
        let _ = state
            .process_load_sample(sample(20.0, None, 96.0), t0 + Duration::from_secs(52))
            .await;
        let _ = state
            .process_load_sample(sample(20.0, None, 96.0), t0 + Duration::from_secs(55))
            .await;
        assert!(rx_old.try_recv().is_ok());

        proxy_handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn recap_included_only_when_saved_session_reopen_fails() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("roger-worker-recap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        let script_path = dir.join("recap-agent.py");
        let script = r#"#!/usr/bin/env python3
import json, sys

GOOD_SID = "good-session-id"
sid = GOOD_SID

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    mid = msg.get("id")
    method = msg.get("method")
    params = msg.get("params") or {}
    if method == "initialize":
        result = {"protocolVersion": 1, "agentCapabilities": {"loadSession": True}}
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": result}), flush=True)
    elif method == "session/load":
        req_sid = params.get("sessionId")
        if req_sid == GOOD_SID:
            sid = GOOD_SID
            print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": sid}}), flush=True)
        else:
            print(json.dumps({"jsonrpc": "2.0", "id": mid, "error": {"code": -32001, "message": "not found"}}), flush=True)
    elif method == "session/new":
        sid = "fresh-session-id"
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": sid}}), flush=True)
    elif method == "session/prompt":
        prompt_parts = params.get("prompt") or []
        text = " ".join(p.get("text", "") for p in prompt_parts if isinstance(p, dict))
        print(json.dumps({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": sid,
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": {"type": "text", "text": "ECHO:" + text}
                }
            }
        }), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}}), flush=True)
    elif mid is not None:
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {}}), flush=True)
"#;
        std::fs::write(&script_path, script).unwrap();
        std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755)).unwrap();

        let (state, proxy_handle) = WorkerServerState::new(test_worker_cfg(dir.clone()))
            .await
            .unwrap();
        state
            .agents
            .upsert(roger_backend_models::models::UpsertAgentReq {
                id: "recap-test".to_string(),
                name: "Recap Test".to_string(),
                description: String::new(),
                transport: "acp".to_string(),
                command: script_path.to_string_lossy().to_string(),
                args: vec![],
                env: HashMap::new(),
                default_model: "default".to_string(),
                enabled: true,
            })
            .unwrap();

        let run_case = |task_id: &str, saved_sid: &str| {
            let state = state.clone();
            let task_id = task_id.to_string();
            let saved_sid = saved_sid.to_string();
            async move {
                let (tx, mut rx) = mpsc::unbounded_channel();
                *state.ws_outbound.write().unwrap() = Some(tx.clone());
                let dispatch = RemoteTurnDispatch {
                    task_id: task_id.clone(),
                    run_id: format!("run_{task_id}"),
                    project_id: String::new(),
                    repo_id: None,
                    extra_repos: Vec::new(),
                    repo_slug: String::new(),
                    branch: String::new(),
                    base_branch: String::new(),
                    base_sha: String::new(),
                    branch_sha: None,
                    unmerged: Vec::new(),
                    use_worktree: false,
                    agent_id: "recap-test".to_string(),
                    model: None,
                    effort: None,
                    prompt: "continue work".to_string(),
                    context_block: String::new(),
                    session_token: "tok".to_string(),
                    acp_session_id: Some(saved_sid),
                    env_overrides: HashMap::new(),
                    skip_permission_prompts: true,
                    may_pause: false,
                    auto_merge_base: false,
                    recap: Some("RECAP_MARKER_12345".to_string()),
                };
                run_remote_turn(state, tx, dispatch).await;
                let mut deltas = String::new();
                let mut outcome = None;
                while let Ok(frame) = rx.try_recv() {
                    match frame {
                        WorkerToHubFrame::TaskProgress { delta: Some(d), .. } => deltas.push_str(&d),
                        WorkerToHubFrame::TaskTurnFinished { outcome: o, .. } => outcome = Some(o),
                        _ => {}
                    }
                }
                (outcome, deltas)
            }
        };

        let (ok_outcome, ok_deltas) = run_case("task_reopen_ok", "good-session-id").await;
        assert_eq!(ok_outcome.as_deref(), Some("completed"));
        assert!(!ok_deltas.contains("RECAP_MARKER_12345"), "deltas={ok_deltas}");

        let (fb_outcome, fb_deltas) = run_case("task_reopen_fail", "stale-session-id").await;
        assert_eq!(fb_outcome.as_deref(), Some("completed"));
        assert!(fb_deltas.contains("RECAP_MARKER_12345"), "deltas={fb_deltas}");

        let _ = state.acp_manager.evict_chat_sessions("task_reopen_ok").await;
        let _ = state.acp_manager.evict_chat_sessions("task_reopen_fail").await;
        proxy_handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn safeguard_refusal_reports_blocked_and_clears_session() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("roger-worker-refuse-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();

        let script_path = dir.join("refuse-agent.py");
        let script = r#"#!/usr/bin/env python3
import json, sys

sid = "sess-1"
for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    mid = msg.get("id")
    method = msg.get("method")
    params = msg.get("params") or {}
    if method == "initialize":
        result = {"protocolVersion": 1, "agentCapabilities": {"loadSession": True}}
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": result}), flush=True)
    elif method == "session/load":
        sid = params.get("sessionId") or "sess-loaded"
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": sid}}), flush=True)
    elif method == "session/new":
        sid = "sess-new"
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": sid}}), flush=True)
    elif method == "session/prompt":
        prompt_parts = params.get("prompt") or []
        text = " ".join(p.get("text", "") for p in prompt_parts if isinstance(p, dict))
        if "EMPTY_REFUSAL" not in text:
            print(json.dumps({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": sid,
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": "Safety policy blocked this request."}
                    }
                }
            }), flush=True)
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "refusal"}}), flush=True)
    elif mid is not None:
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {}}), flush=True)
"#;
        std::fs::write(&script_path, script).unwrap();
        std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755)).unwrap();

        let (state, proxy_handle) = WorkerServerState::new(test_worker_cfg(dir.clone()))
            .await
            .unwrap();
        state
            .agents
            .upsert(roger_backend_models::models::UpsertAgentReq {
                id: "refuse-test".to_string(),
                name: "Refuse Test".to_string(),
                description: String::new(),
                transport: "acp".to_string(),
                command: script_path.to_string_lossy().to_string(),
                args: vec![],
                env: HashMap::new(),
                default_model: "default".to_string(),
                enabled: true,
            })
            .unwrap();

        let run_case = |task_id: &str, prompt: &str| {
            let state = state.clone();
            let task_id = task_id.to_string();
            let prompt = prompt.to_string();
            async move {
                let (tx, mut rx) = mpsc::unbounded_channel();
                *state.ws_outbound.write().unwrap() = Some(tx.clone());
                let dispatch = RemoteTurnDispatch {
                    task_id: task_id.clone(),
                    run_id: format!("run_{task_id}"),
                    project_id: String::new(),
                    repo_id: None,
                    extra_repos: Vec::new(),
                    repo_slug: String::new(),
                    branch: String::new(),
                    base_branch: String::new(),
                    base_sha: String::new(),
                    branch_sha: None,
                    unmerged: Vec::new(),
                    use_worktree: false,
                    agent_id: "refuse-test".to_string(),
                    model: None,
                    effort: None,
                    prompt,
                    context_block: String::new(),
                    session_token: "tok".to_string(),
                    acp_session_id: Some("prior-session-id".to_string()),
                    env_overrides: HashMap::new(),
                    skip_permission_prompts: true,
                    may_pause: false,
                    auto_merge_base: false,
                    recap: None,
                };
                run_remote_turn(state.clone(), tx, dispatch).await;
                let mut finished = None;
                while let Ok(frame) = rx.try_recv() {
                    if let WorkerToHubFrame::TaskTurnFinished {
                        outcome,
                        error,
                        acp_session_id,
                        ..
                    } = frame
                    {
                        finished = Some((outcome, error, acp_session_id));
                    }
                }
                let has_db_session = state
                    .db
                    .has_acp_session(&task_id, "refuse-test")
                    .unwrap_or(true);
                (finished, has_db_session)
            }
        };

        let (explained, has_db_1) = run_case("task_refuse_explained", "do work").await;
        assert_eq!(
            explained,
            Some((
                TURN_OUTCOME_SAFEGUARD_BLOCKED.to_string(),
                Some("Safety policy blocked this request.".to_string()),
                None,
            ))
        );
        assert!(!has_db_1);

        let (empty, has_db_2) = run_case("task_refuse_empty", "EMPTY_REFUSAL").await;
        assert_eq!(
            empty,
            Some((TURN_OUTCOME_SAFEGUARD_BLOCKED.to_string(), None, None))
        );
        assert!(!has_db_2);

        proxy_handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn heartbeat_does_not_block_on_slow_agent_capability_probe() {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        use tokio_tungstenite::tungstenite::Message as WsMessage;

        let dir = std::env::temp_dir().join(format!("roger-worker-hb-probe-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let token = "rgw_hb_probe_test".to_string();
        let (addr, state, handle) =
            spawn_worker_with_state_for_test(dir.clone(), token.clone(), false)
                .await
                .unwrap();

        let probe_started = Arc::new(Notify::new());
        let release_probe = Arc::new(Notify::new());
        let started_clone = probe_started.clone();
        let release_clone = release_probe.clone();
        *state
            .agent_caps_probe_override
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(move || {
            let started = started_clone.clone();
            let release = release_clone.clone();
            Box::pin(async move {
                started.notify_one();
                release.notified().await;
                vec![WorkerAgentCapability {
                    id: "agy".to_string(),
                    available: true,
                    version: Some("1.0.0".to_string()),
                    logged_in: true,
                    problem: None,
                }]
            })
        }));

        let mut req = format!("ws://{addr}/worker/session")
            .into_client_request()
            .unwrap();
        req.headers_mut().insert(
            "authorization",
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
        let (mut ws_stream, _) = tokio_tungstenite::connect_async(req).await.unwrap();

        let report = ws_stream.next().await.expect("ws frame").expect("ok frame");
        assert!(report.to_text().unwrap().contains("worker:return_report"));

        let first_frame = tokio::time::timeout(Duration::from_secs(2), ws_stream.next())
            .await
            .expect("initial heartbeat must not block on slow agent probe")
            .expect("ws frame")
            .expect("ok frame");
        let WsMessage::Text(first_text) = first_frame else {
            panic!("expected text heartbeat frame, got {first_frame:?}");
        };
        let first_hb: WorkerToHubFrame = serde_json::from_str(&first_text).unwrap();
        assert!(matches!(first_hb, WorkerToHubFrame::WorkerHeartbeat(_)));

        tokio::time::timeout(Duration::from_secs(2), probe_started.notified())
            .await
            .expect("background capability probe should start");
        release_probe.notify_one();

        let updated = tokio::time::timeout(Duration::from_secs(3), async {
            while let Some(Ok(WsMessage::Text(text))) = ws_stream.next().await {
                if let Ok(WorkerToHubFrame::WorkerHeartbeat(hb)) =
                    serde_json::from_str::<WorkerToHubFrame>(&text)
                {
                    if hb
                        .capabilities
                        .agents
                        .iter()
                        .any(|a| a.id == "agy" && a.available)
                    {
                        return hb;
                    }
                }
            }
            panic!("ws closed before probed capabilities arrived");
        })
        .await
        .expect("probed capabilities should be pushed in a follow-up heartbeat");
        assert!(updated
            .capabilities
            .agents
            .iter()
            .any(|a| a.id == "agy" && a.available));

        handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn worker_projects_root_repo_path_and_checkout_routes_work_end_to_end() {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        use tokio_tungstenite::tungstenite::Message as WsMessage;

        let root = std::env::temp_dir().join(format!("roger-worker-co-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let projects_root = root.join("projects");
        let manual_dir = root.join("manual-repo");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&manual_dir).unwrap();

        let origin_bare = root.join("origin.git");
        let origin_str = origin_bare.to_string_lossy().to_string();
        let src_dir = root.join("src");
        std::fs::create_dir_all(&src_dir).unwrap();
        let run_git = |cwd: Option<&Path>, args: &[&str]| {
            let mut cmd = std::process::Command::new("git");
            cmd.args(args);
            if let Some(d) = cwd {
                cmd.current_dir(d);
            }
            let out = cmd.output().unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run_git(None, &["init", "--bare", "-b", "main", &origin_str]);
        run_git(Some(&src_dir), &["init", "-b", "main"]);
        run_git(Some(&src_dir), &["config", "user.name", "Test"]);
        run_git(Some(&src_dir), &["config", "user.email", "test@example.com"]);
        std::fs::write(src_dir.join("README.md"), "hello\n").unwrap();
        run_git(Some(&src_dir), &["add", "-A"]);
        run_git(Some(&src_dir), &["commit", "-m", "init"]);
        run_git(Some(&src_dir), &["remote", "add", "origin", &origin_str]);
        run_git(Some(&src_dir), &["push", "-u", "origin", "main"]);

        let token = "rgw_checkout_test_token".to_string();
        let (addr, handle) = spawn_worker_server_for_test(data_dir.clone(), token.clone(), false)
            .await
            .unwrap();
        let client = reqwest::Client::new();
        let base = format!("http://{addr}");

        let set_root = client
            .put(format!("{base}/worker/projects-root"))
            .bearer_auth(&token)
            .json(&WorkerSetProjectsRootReq {
                projects_root: projects_root.to_string_lossy().to_string(),
            })
            .send()
            .await
            .unwrap();
        assert_eq!(set_root.status(), StatusCode::OK);
        assert!(projects_root.is_dir());

        let set_path = client
            .put(format!("{base}/worker/repos/gh-manual/path"))
            .bearer_auth(&token)
            .json(&WorkerSetRepoPathReq {
                path: manual_dir.to_string_lossy().to_string(),
            })
            .send()
            .await
            .unwrap();
        assert_eq!(set_path.status(), StatusCode::OK);

        let probe: WorkerProbeResponse = client
            .get(format!("{base}/worker/probe"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            probe.capabilities.projects_root.as_deref(),
            Some(projects_root.to_string_lossy().as_ref())
        );
        assert_eq!(
            probe.capabilities.repo_paths.get("gh-manual").map(String::as_str),
            Some(manual_dir.to_string_lossy().as_ref())
        );

        let mut ws_req = format!("ws://{addr}/worker/session")
            .into_client_request()
            .unwrap();
        ws_req.headers_mut().insert(
            "authorization",
            HeaderValue::from_str(&format!("Bearer {token}")).unwrap(),
        );
        let (mut ws_stream, _) = tokio_tungstenite::connect_async(ws_req).await.unwrap();

        let checkout_resp = client
            .post(format!("{base}/worker/repos/gh-demo/checkout"))
            .bearer_auth(&token)
            .json(&WorkerCheckoutReq {
                github_repo: "acme/demo".to_string(),
                remote_url: origin_str.clone(),
                base_branch: Some("main".to_string()),
                saved_path: None,
            })
            .send()
            .await
            .unwrap();
        assert_eq!(checkout_resp.status(), StatusCode::ACCEPTED);

        let ready_path = tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(Ok(WsMessage::Text(text))) = ws_stream.next().await {
                if let Ok(WorkerToHubFrame::CheckoutUpdated {
                    repo_id,
                    state: CheckoutState::Ready { path, .. },
                }) = serde_json::from_str::<WorkerToHubFrame>(&text)
                {
                    if repo_id == "gh-demo" {
                        return path;
                    }
                }
            }
            panic!("ws closed before checkout became ready");
        })
        .await
        .expect("timed out waiting for CheckoutUpdated::Ready");
        assert_eq!(
            ready_path,
            projects_root.join("demo").to_string_lossy().to_string()
        );
        assert!(Path::new(&ready_path).join("README.md").is_file());

        let second_resp = client
            .post(format!("{base}/worker/repos/gh-demo/checkout"))
            .bearer_auth(&token)
            .json(&WorkerCheckoutReq {
                github_repo: "acme/demo".to_string(),
                remote_url: origin_str,
                base_branch: Some("main".to_string()),
                saved_path: None,
            })
            .send()
            .await
            .unwrap();
        assert_eq!(second_resp.status(), StatusCode::OK);
        let second_body: WorkerCheckoutResp = second_resp.json().await.unwrap();
        assert!(matches!(second_body.state, CheckoutState::Ready { .. }));

        handle.abort();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn restarted_worker_brings_back_branch_from_checkout_linked_by_repo_id() {
        let root = std::env::temp_dir().join(format!("roger-worker-push-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let checkout = root.join("checkout");
        let origin = root.join("origin.git");
        for dir in [&data_dir, &checkout, &origin] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let git = |cwd: &Path, args: &[&str]| -> String {
            let out = std::process::Command::new("git")
                .current_dir(cwd)
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        git(&origin, &["init", "--bare", "-b", "main"]);
        git(&checkout, &["init", "-b", "main"]);
        std::fs::write(checkout.join("README.md"), "hello\n").unwrap();
        git(&checkout, &["add", "-A"]);
        git(&checkout, &["commit", "-m", "init"]);
        git(&checkout, &["remote", "add", "origin", &origin.to_string_lossy()]);
        git(&checkout, &["push", "origin", "main"]);
        let base_sha = git(&checkout, &["rev-parse", "HEAD"]);
        let bare = git_sync::repo_dir(&data_dir, "proj1").unwrap();
        git(&root, &["clone", "--bare", &origin.to_string_lossy(), &bare.to_string_lossy()]);

        let branch = "roger/linked-otask123";
        let worktree = git_sync::ensure_task_worktree_from_checkout(
            &data_dir, &checkout, "demo", branch, Some("main"), &base_sha, None,
        )
        .await
        .unwrap();
        std::fs::write(worktree.join("worker.txt"), "from worker\n").unwrap();

        let token = "rgw_push_after_restart".to_string();
        let (addr, handle) = spawn_worker_server_for_test(data_dir.clone(), token.clone(), false)
            .await
            .unwrap();
        let client = reqwest::Client::new();
        let base = format!("http://{addr}/worker");
        let linked = client
            .put(format!("{base}/repos/gh-demo/path"))
            .bearer_auth(&token)
            .json(&WorkerSetRepoPathReq {
                path: checkout.to_string_lossy().to_string(),
            })
            .send()
            .await
            .unwrap();
        assert_eq!(linked.status(), StatusCode::OK);

        let export = client
            .post(format!("{base}/tasks/otask_123/export-bundle"))
            .bearer_auth(&token)
            .json(&json!({
                "project_id": "proj1",
                "repo_slug": "demo",
                "branch": branch,
                "base_sha": base_sha,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(export.status(), StatusCode::OK);
        assert!(!export.bytes().await.unwrap().is_empty());

        std::fs::write(worktree.join("worker.txt"), "edited later\n").unwrap();
        let push = client
            .post(format!("{base}/tasks/otask_123/push-branch"))
            .bearer_auth(&token)
            .json(&WorkerPushBranchReq {
                project_id: "proj1".to_string(),
                branch: branch.to_string(),
            })
            .send()
            .await
            .unwrap();
        let status = push.status();
        let body = push.text().await.unwrap();
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(
            git(&origin, &["show", &format!("{branch}:worker.txt")]),
            "edited later"
        );

        handle.abort();
        let _ = std::fs::remove_dir_all(&root);
    }
}
