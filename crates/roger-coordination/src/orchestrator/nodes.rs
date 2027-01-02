use super::checkout_queue::{
    resolve_task_repo, resolve_task_repo_default_branch, resolve_task_repo_name,
    resolve_task_repo_path,
};
use super::spawn::is_hub_node;
use super::store::{self, UpdateOrchTaskParams};
use super::ticket_manager;
use super::update_hold::worker_update_wait_reason;
use super::vault_cards;
use super::types::{compact_single_line, OrchEvent, OrchTask, OrchTaskMessage, OrchTaskStatus};
use crate::events::ServerEvent;
use crate::state::{AppState, AuthContext};
use crate::ports::McpCall;
use crate::models::{
    excluded_node_refusal, is_node_excluded, GitDiffResponse, NodeRoutingMode, Project,
    ToolCallRecord,
};
use crate::integrations::approval_gate::Caller;
use crate::runtime::acp_manager::{session_token_hash, AcpStreamEvent, SessionTokenInfo};
use crate::worker::protocol::PatchWorkerReq;
use crate::worker::protocol::{
    compute_config_hash, normalize_tailscale_url, Admission, CatchUp, CheckoutState, FinishedTurn,
    HubToWorkerFrame, ReturnReport,
    LoadCaps, LoadStage, RemoteBranch, RemoteExtraRepo, RemoteTurnDispatch, StagedMediaFile,
    WorkerCapabilities, WorkerCheckoutReq, WorkerCheckoutResp, WorkerConfigSyncBundle,
    WorkerConfigSyncResult, WorkerHeartbeat, WorkerHubBuildInfo, WorkerMismatchKind,
    WorkerNodeRecord, WorkerNodeStatus, WorkerNodeView, WorkerPairReq, WorkerProbeResponse,
    WorkerPushBranchReq, WorkerPushBranchResp, WorkerRefsResponse, WorkerRepoSyncReq,
    WorkerRepoSyncResp, WorkerSeedOriginReq, WorkerSetProjectsRootReq, WorkerSyncedSettings,
    WorkerTelemetry, WorkerToHubFrame, WorkerUpdateFromGitReq, WorkerUpdateFromGitResp,
    WorkerUpdateState,
    WorkerUpdateStatus, MAX_SESSION_FRAME_BYTES, TURN_OUTCOME_PAUSED_FOR_LOAD,
    WORKER_PROTOCOL_VERSION,
};
use crate::worker::self_update;
use crate::workspace::git_diff;
use roger_protocol::{
    AdoptReply, BaseSyncOutcome, CatchUpState, CheckoutFailure, OriginSync, ProjectOriginStatus,
    WorkerAdoptReq, WorkerCatchUp,
};
use axum::body::{to_bytes, Bytes};
use axum::http::StatusCode;
use base64::Engine;
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::{broadcast, mpsc, oneshot, watch, Mutex, RwLock};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

const SUPERVISOR_INTERVAL: Duration = Duration::from_secs(3);
const HEARTBEAT_STALE_TIMEOUT: Duration = Duration::from_secs(15);
const WS_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const RPC_TIMEOUT: Duration = Duration::from_secs(30);
const PROTOCOL_WITH_MCP_CANCEL: u32 = 3;
/// why: workers before protocol 3 give up on a call after 300 seconds without telling the hub.
const OLD_WORKER_APPROVAL_WAIT: Duration = Duration::from_secs(290);
const UPDATE_TIMEOUT: Duration = Duration::from_secs(600);
const GIT_UPDATE_TIMEOUT: Duration = Duration::from_secs(65 * 60);
const UPDATE_RETRY_BASE_BACKOFF: Duration = Duration::from_secs(15);
const UPDATE_RETRY_MAX_BACKOFF: Duration = Duration::from_secs(300);
const UPDATE_MAX_AUTO_ATTEMPTS: u32 = 5;
const UPDATE_RESTART_CONFIRM_TIMEOUT: Duration = Duration::from_secs(90);
const RECONNECT_MIN_BACKOFF: Duration = Duration::from_secs(2);
const RECONNECT_MAX_BACKOFF: Duration = Duration::from_secs(30);
const MAX_TUNNELED_MCP_BODY_BYTES: usize = 16 * 1024 * 1024;
const WORKER_HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const WORKER_HTTP_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const WORKER_HTTP_TCP_KEEPALIVE: Duration = Duration::from_secs(30);
const WORKER_GIT_SYNC_TIMEOUT: Duration = Duration::from_secs(300);
const WORKER_HTTP_RETRY_DELAY: Duration = Duration::from_millis(250);
const WORKER_OFFLINE_ERR_PREFIX: &str = "WORKER_OFFLINE:";
const WORKER_BUSY_ERR_PREFIX: &str = "WORKER_BUSY:";
const WORKER_PAUSED_FOR_LOAD_ERR_PREFIX: &str = "WORKER_PAUSED_FOR_LOAD:";
const WORKER_AUTO_SAFETY_CAP: usize = 32;
const WORKER_IDLE_RAM_SAFETY_CAP_PCT: f32 = 92.0;
const DISPATCH_ALLOWANCE_WINDOW: Duration = Duration::from_secs(60);
const EXPORT_UNREACHABLE: &str = "Failed to export remote branch bundle";
const WORKER_SECRET_PREFIX: &str = "worker/";
const MCP_SECRET_PREFIX: &str = "mcp/";
const B64_STANDARD: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

pub const PROJECT_WORKER_MIN_RAM_GB: f32 = 15.0;

pub fn defaults_to_no_project_work(telemetry: &WorkerTelemetry) -> bool {
    telemetry.ram_total_gb > 0.0 && telemetry.ram_total_gb < PROJECT_WORKER_MIN_RAM_GB
}

pub fn is_worker_offline_error(err: &str) -> bool {
    err.starts_with(WORKER_OFFLINE_ERR_PREFIX)
}

pub fn worker_offline_reason(err: &str) -> Option<&str> {
    err.strip_prefix(WORKER_OFFLINE_ERR_PREFIX)
}

pub fn worker_update_conflict_reason(err: &str) -> Option<&str> {
    err.strip_prefix(WORKER_OFFLINE_ERR_PREFIX)
        .or_else(|| err.strip_prefix(WORKER_BUSY_ERR_PREFIX))
}

fn offline_update_reason(name: &str) -> String {
    format!("{name} is offline. Update it when it reconnects.")
}

fn is_sync_transport_error(err: &str) -> bool {
    err.starts_with("Failed to reach worker ")
        || err.starts_with("Failed to fetch worker repo refs:")
        || err.starts_with("Failed to upload git bundle to worker:")
}

pub(super) fn format_reqwest_error(err: &reqwest::Error) -> String {
    use std::error::Error as _;
    let mut cause = None;
    let mut src = err.source();
    while let Some(next) = src {
        cause = Some(next.to_string());
        src = next.source();
    }
    match cause {
        Some(detail) if !detail.is_empty() && !err.to_string().contains(&detail) => {
            format!("{err}: {detail}")
        }
        _ if err.is_timeout() => format!("{err}: request timed out"),
        _ => err.to_string(),
    }
}

pub fn parse_worker_paused_for_load_error(err: &str) -> Option<&str> {
    err.strip_prefix(WORKER_PAUSED_FOR_LOAD_ERR_PREFIX)
}

fn format_ws_connect_error(err: &tokio_tungstenite::tungstenite::Error) -> String {
    use std::io::ErrorKind;
    use tokio_tungstenite::tungstenite::Error;
    match err {
        Error::Io(io_err) => match io_err.kind() {
            ErrorKind::TimedOut => "Worker unreachable (connection timed out)".to_string(),
            ErrorKind::ConnectionRefused => "Worker offline (connection refused)".to_string(),
            ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::UnexpectedEof => "Worker unreachable (connection closed)".to_string(),
            ErrorKind::HostUnreachable
            | ErrorKind::NetworkUnreachable
            | ErrorKind::AddrNotAvailable => "Worker unreachable".to_string(),
            _ => format!("Worker connection failed: {io_err}"),
        },
        Error::Http(resp) => format!("Worker rejected connection (HTTP {})", resp.status()),
        other => format!("Worker WS connect failed: {other}"),
    }
}

fn format_ws_disconnect_reason(err: &tokio_tungstenite::tungstenite::Error) -> String {
    use tokio_tungstenite::tungstenite::error::ProtocolError;
    use tokio_tungstenite::tungstenite::Error;
    match err {
        Error::ConnectionClosed
        | Error::AlreadyClosed
        | Error::Protocol(ProtocolError::ResetWithoutClosingHandshake) => {
            "Worker disconnected".to_string()
        }
        Error::Io(io_err)
            if matches!(
                io_err.kind(),
                std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::UnexpectedEof
            ) =>
        {
            "Worker disconnected".to_string()
        }
        other => format!("Worker WS error: {other}"),
    }
}

pub fn worker_token_secret_key(node_id: &str) -> String {
    format!("{WORKER_SECRET_PREFIX}{node_id}/token")
}

const DEFAULT_MAX_CPU_PCT: u8 = 90;
const DEFAULT_MAX_RAM_PCT: u8 = 85;
const DEFAULT_MAX_GPU_PCT: u8 = 85;
pub const HUB_NO_PROJECT_WORK: &str =
    "This hub is set to no project work. Pick a worker or Auto.";
pub(super) const HUB_WAITS_FOR_WORKER: &str = "Waiting for a worker. Pick the hub to run it there.";
const LOCAL_HEADROOM_BIAS: f32 = 0.10;
const WARM_REPO_BONUS: f32 = 0.05;
const SCORE_TIE_EPSILON: f32 = 0.005;

#[derive(Debug, Clone)]
pub struct LocalNodeState {
    pub active_slots: usize,
    pub max_slots: usize,
    pub cpu_pct: f32,
    pub ram_pct: f32,
    pub gpu_pct: Option<f32>,
    pub max_cpu_pct: u8,
    pub max_ram_pct: u8,
    pub max_gpu_pct: u8,
    pub metric_throttled: bool,
    pub admission_err: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodePlacement {
    Local,
    Remote(String),
    WaitForNode { node_id: String, reason: String },
}

pub enum RemoteTurnEvent {
    Delta(String),
    Thought(String),
    ToolCall(ToolCallRecord),
    Plan(Vec<crate::models::PlanEntry>),
    FilesChanged,
    Finished {
        outcome: String,
        acp_session_id: Option<String>,
        head_sha: Option<String>,
        dirty: bool,
        error: Option<String>,
    },
    Recovered(Box<FinishedTurn>),
    Disconnected(String),
    Awaited(String),
}

pub(super) struct ReattachedRun {
    pub node_id: String,
    pub run_id: String,
    pub base_sha: String,
    pub progress_rx: mpsc::Receiver<RemoteTurnEvent>,
}

struct RemoteTurnCtx {
    task: OrchTask,
    project: Option<Project>,
    repo_dir: Option<PathBuf>,
    branch: String,
    base_sha: String,
    session_cwd: String,
    node_id: String,
    run_id: String,
    reattached: bool,
}

struct PendingReturn {
    away_secs: u64,
    sync: tokio::task::JoinHandle<Result<bool, String>>,
}

const WORKER_AWAITED_ERR_PREFIX: &str = "worker-awaited: ";
const PREVIOUS_TURN_RELEASE_WAIT: Duration = Duration::from_secs(5);
const RESTART_RELEASE_WAIT: Duration = Duration::from_secs(5);
const HUB_RESTARTING: &str = "This hub is restarting";

pub fn is_worker_awaited_error(err: &str) -> bool {
    err.starts_with(WORKER_AWAITED_ERR_PREFIX)
}

pub(super) fn worker_name(state: &AppState, node_id: &str) -> String {
    state
        .db
        .get_worker_node(node_id)
        .ok()
        .flatten()
        .map(|n| n.name)
        .unwrap_or_else(|| node_id.to_string())
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

enum ObsoleteWorktree {
    Merged,
    Discard,
}

enum PendingRpc {
    Diff(oneshot::Sender<Result<GitDiffResponse, String>>),
    File(oneshot::Sender<Result<String, String>>),
    Image(oneshot::Sender<Result<(String, Vec<u8>), String>>),
    TaskCleanup(oneshot::Sender<Result<(), String>>),
    Cleanup(oneshot::Sender<Result<(), String>>),
    ConfigSync(oneshot::Sender<Result<WorkerConfigSyncResult, String>>),
    VaultPrepareDrop {
        drop_id: String,
        tx: oneshot::Sender<Result<crate::vault::drops::PreparedDrop, String>>,
    },
    VaultInspectDrop {
        drop_id: String,
        tx: oneshot::Sender<Result<crate::vault::drops::InspectedDrop, String>>,
    },
    VaultReadDrop {
        drop_id: String,
        tx: oneshot::Sender<Result<crate::vault::drops::DropContents, String>>,
    },
    VaultShredDrop(oneshot::Sender<Result<bool, String>>),
}

struct ActiveRemoteRun {
    node_id: String,
    run_id: String,
    token_hash: Option<String>,
    progress_tx: mpsc::Sender<RemoteTurnEvent>,
}

struct TunneledCall {
    caller: Caller,
    task: tokio::task::AbortHandle,
}

#[derive(PartialEq, Eq)]
enum TurnReceipt {
    Applying,
    BeingSaved,
    NotNeeded,
}

type LoopCounts = Arc<std::sync::Mutex<HashMap<String, usize>>>;

/// why: a connection leaves the map as soon as it is told to stop, while its loop may still send.
struct RunningLoop {
    counts: LoopCounts,
    node_id: String,
}

impl RunningLoop {
    fn enter(counts: &LoopCounts, node_id: &str) -> Self {
        *counts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(node_id.to_string())
            .or_default() += 1;
        Self {
            counts: counts.clone(),
            node_id: node_id.to_string(),
        }
    }
}

impl Drop for RunningLoop {
    fn drop(&mut self) {
        let mut counts = self.counts.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(count) = counts.get_mut(&self.node_id) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.node_id);
            }
        }
    }
}

pub(super) struct RemoteExecGuard {
    counts: LoopCounts,
    node_id: String,
    state: AppState,
}

impl Drop for RemoteExecGuard {
    fn drop(&mut self) {
        let became_idle = {
            let mut counts = self.counts.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(count) = counts.get_mut(&self.node_id) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    counts.remove(&self.node_id);
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if became_idle {
            self.state.workers.publish_views(&self.state);
        }
    }
}

struct LiveConnection {
    id: Uuid,
    tx: mpsc::UnboundedSender<HubToWorkerFrame>,
    last_heartbeat_at: Instant,
    stop_tx: watch::Sender<bool>,
    connected: bool,
}

struct RemotePermissionEntry {
    node_id: String,
    task_id: String,
}

#[derive(Debug, Clone)]
struct NodeUpdateTracker {
    queued_by_user: bool,
    state: WorkerUpdateState,
    target_build_id: Option<String>,
    error: Option<String>,
    attempts: u32,
    busy_conflicts: u32,
    next_retry_at: Option<Instant>,
    next_retry_at_iso: Option<String>,
    restarting_since: Option<Instant>,
    saw_disconnect_while_restarting: bool,
    permanent_unsupported: bool,
    git_up_to_date: bool,
    lost_contact: bool,
    updated_at: String,
}

impl NodeUpdateTracker {
    fn new(target_build_id: Option<String>) -> Self {
        Self {
            queued_by_user: false,
            state: WorkerUpdateState::Idle,
            target_build_id,
            error: None,
            attempts: 0,
            busy_conflicts: 0,
            next_retry_at: None,
            next_retry_at_iso: None,
            restarting_since: None,
            saw_disconnect_while_restarting: false,
            permanent_unsupported: false,
            git_up_to_date: false,
            lost_contact: false,
            updated_at: Utc::now().to_rfc3339(),
        }
    }

    fn reset_for_build(&mut self, target_build_id: Option<String>) {
        self.state = WorkerUpdateState::Idle;
        self.target_build_id = target_build_id;
        self.error = None;
        self.attempts = 0;
        self.busy_conflicts = 0;
        self.next_retry_at = None;
        self.next_retry_at_iso = None;
        self.restarting_since = None;
        self.saw_disconnect_while_restarting = false;
        self.permanent_unsupported = false;
        self.git_up_to_date = false;
        self.lost_contact = false;
        self.updated_at = Utc::now().to_rfc3339();
    }

    fn to_status(&self) -> WorkerUpdateStatus {
        WorkerUpdateStatus {
            state: self.state,
            target_build_id: self.target_build_id.clone(),
            error: self.error.clone(),
            attempts: self.attempts,
            next_retry_at: self.next_retry_at_iso.clone(),
            updated_at: Some(self.updated_at.clone()),
        }
    }
}

#[cfg(test)]
type TestBuildReader = Arc<dyn Fn() -> Result<(Vec<u8>, String), String> + Send + Sync>;

type RecentDispatchesMap = Arc<std::sync::Mutex<HashMap<String, Vec<(Instant, String)>>>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerCheckoutOutcome {
    State(CheckoutState),
    EndpointNotSupported,
}

pub struct WorkerNodeManager {
    /// why: true while the current connection has sent a return report, false once it dropped.
    reporters: std::sync::Mutex<HashMap<String, bool>>,
    returning: std::sync::Mutex<HashMap<String, PendingReturn>>,
    catch_ups: std::sync::Mutex<HashMap<String, WorkerCatchUp>>,
    connections: Arc<Mutex<HashMap<String, LiveConnection>>>,
    pending_rpcs: Arc<Mutex<HashMap<String, PendingRpc>>>,
    active_runs: Arc<Mutex<HashMap<String, ActiveRemoteRun>>>,
    /// why: the worker drops its copy once told, so a run stays here until its reply is stored.
    saving_runs: std::sync::Mutex<HashSet<String>>,
    early_results: std::sync::Mutex<HashMap<String, u32>>,
    tunneled_calls: std::sync::Mutex<HashMap<(String, String), TunneledCall>>,
    remote_permissions: Arc<Mutex<HashMap<String, RemotePermissionEntry>>>,
    pending_launcher_node: Arc<std::sync::Mutex<Option<String>>>,
    pending_launcher_repo: Arc<std::sync::Mutex<Option<String>>>,
    checkout_updates: broadcast::Sender<(String, String, CheckoutState)>,
    checkout_unsupported_nodes: Arc<std::sync::Mutex<HashMap<String, Option<String>>>>,
    http: reqwest::Client,
    supervisor_started: Arc<AtomicBool>,
    running_loops: LoopCounts,
    active_execs: LoopCounts,
    origin_sync_poller_started: Arc<AtomicBool>,
    update_trackers: Arc<std::sync::Mutex<HashMap<String, NodeUpdateTracker>>>,
    updates_held: AtomicBool,
    restarting: watch::Sender<bool>,
    retry_base_backoff: Duration,
    restart_confirm_timeout: Duration,
    ws_connect_timeout: Duration,
    git_sync_timeout_ms: std::sync::atomic::AtomicU64,
    http_retry_delay_ms: std::sync::atomic::AtomicU64,
    origin_statuses: Arc<RwLock<HashMap<String, ProjectOriginStatus>>>,
    recent_dispatches: RecentDispatchesMap,
    #[cfg(test)]
    test_build_reader: Arc<std::sync::Mutex<Option<TestBuildReader>>>,
}

impl Default for WorkerNodeManager {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkerNodeManager {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(WORKER_HTTP_CONNECT_TIMEOUT)
            .pool_idle_timeout(WORKER_HTTP_POOL_IDLE_TIMEOUT)
            .tcp_keepalive(WORKER_HTTP_TCP_KEEPALIVE)
            .timeout(Duration::from_secs(60))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let (checkout_updates, _) = broadcast::channel(128);
        Self {
            reporters: Default::default(),
            returning: Default::default(),
            catch_ups: Default::default(),
            connections: Arc::new(Mutex::new(HashMap::new())),
            pending_rpcs: Arc::new(Mutex::new(HashMap::new())),
            active_runs: Arc::new(Mutex::new(HashMap::new())),
            saving_runs: std::sync::Mutex::default(),
            early_results: std::sync::Mutex::default(),
            tunneled_calls: std::sync::Mutex::default(),
            remote_permissions: Arc::new(Mutex::new(HashMap::new())),
            pending_launcher_node: Arc::new(std::sync::Mutex::new(None)),
            pending_launcher_repo: Arc::new(std::sync::Mutex::new(None)),
            checkout_updates,
            checkout_unsupported_nodes: Arc::new(std::sync::Mutex::new(HashMap::new())),
            http,
            supervisor_started: Arc::new(AtomicBool::new(false)),
            running_loops: LoopCounts::default(),
            active_execs: LoopCounts::default(),
            origin_sync_poller_started: Arc::new(AtomicBool::new(false)),
            update_trackers: Arc::new(std::sync::Mutex::new(HashMap::new())),
            updates_held: AtomicBool::new(false),
            restarting: watch::channel(false).0,
            retry_base_backoff: UPDATE_RETRY_BASE_BACKOFF,
            restart_confirm_timeout: UPDATE_RESTART_CONFIRM_TIMEOUT,
            ws_connect_timeout: WS_CONNECT_TIMEOUT,
            git_sync_timeout_ms: std::sync::atomic::AtomicU64::new(
                WORKER_GIT_SYNC_TIMEOUT.as_millis() as u64,
            ),
            http_retry_delay_ms: std::sync::atomic::AtomicU64::new(
                WORKER_HTTP_RETRY_DELAY.as_millis() as u64,
            ),
            origin_statuses: Arc::new(RwLock::new(HashMap::new())),
            recent_dispatches: Arc::new(std::sync::Mutex::new(HashMap::new())),
            #[cfg(test)]
            test_build_reader: Arc::new(std::sync::Mutex::new(None)),
        }
    }

    pub fn record_dispatch(&self, node_id: &str, task_id: &str) {
        let now = Instant::now();
        let mut guard = self
            .recent_dispatches
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let entries = guard.entry(node_id.to_string()).or_default();
        entries.retain(|(ts, tid)| {
            now.saturating_duration_since(*ts) < DISPATCH_ALLOWANCE_WINDOW && tid != task_id
        });
        entries.push((now, task_id.to_string()));
    }

    pub fn clear_dispatch(&self, node_id: &str, task_id: &str) {
        let mut guard = self
            .recent_dispatches
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(entries) = guard.get_mut(node_id) {
            entries.retain(|(_, tid)| tid != task_id);
            if entries.is_empty() {
                guard.remove(node_id);
            }
        }
    }

    pub fn pending_dispatch_counts(&self, node: &WorkerNodeRecord) -> (usize, usize) {
        let now = Instant::now();
        let mut guard = self
            .recent_dispatches
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(entries) = guard.get_mut(&node.id) else {
            return (0, 0);
        };
        entries.retain(|(ts, _)| now.saturating_duration_since(*ts) < DISPATCH_ALLOWANCE_WINDOW);
        let allowance = entries.len();
        let unseen = entries
            .iter()
            .filter(|(_, tid)| !node.telemetry.active_task_ids.iter().any(|a| a == tid))
            .count();
        if entries.is_empty() {
            guard.remove(&node.id);
        }
        (allowance, unseen)
    }

    #[cfg(test)]
    fn new_with_update_timings(
        retry_base_backoff: Duration,
        restart_confirm_timeout: Duration,
    ) -> Self {
        let mut mgr = Self::new();
        mgr.retry_base_backoff = retry_base_backoff;
        mgr.restart_confirm_timeout = restart_confirm_timeout;
        mgr
    }

    #[cfg(test)]
    fn with_ws_connect_timeout(mut self, timeout: Duration) -> Self {
        self.ws_connect_timeout = timeout;
        self
    }

    #[cfg(test)]
    fn set_test_build_reader(&self, reader: Option<TestBuildReader>) {
        *self
            .test_build_reader
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = reader;
    }

    pub(super) fn claim_origin_sync_poller(&self) -> bool {
        self.origin_sync_poller_started
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    pub async fn record_origin_status(&self, status: ProjectOriginStatus) {
        self.origin_statuses
            .write()
            .await
            .insert(status.project_id.clone(), status);
    }

    pub async fn list_cached_origin_statuses(&self) -> HashMap<String, ProjectOriginStatus> {
        self.origin_statuses.read().await.clone()
    }

    pub(super) fn http_client(&self) -> &reqwest::Client {
        &self.http
    }

    pub(super) fn git_sync_timeout(&self) -> Duration {
        Duration::from_millis(self.git_sync_timeout_ms.load(Ordering::Relaxed))
    }

    fn http_retry_delay(&self) -> Duration {
        Duration::from_millis(self.http_retry_delay_ms.load(Ordering::Relaxed))
    }

    #[cfg(test)]
    pub(crate) fn set_git_sync_timings_for_test(&self, timeout: Duration, retry_delay: Duration) {
        self.git_sync_timeout_ms
            .store(timeout.as_millis() as u64, Ordering::Relaxed);
        self.http_retry_delay_ms
            .store(retry_delay.as_millis() as u64, Ordering::Relaxed);
    }

    pub async fn notify_workers_repo_sync(
        &self,
        state: &AppState,
        project_id: &str,
        origin_url: &str,
        base_branch: &str,
    ) {
        if !state.server.owns_workers() {
            return;
        }
        let enabled_ids: std::collections::HashSet<String> = state
            .db
            .list_worker_nodes()
            .unwrap_or_default()
            .into_iter()
            .filter(|n| n.enabled && n.moved_to_hub.is_none() && !n.no_project_work)
            .map(|n| n.id)
            .collect();
        let senders: Vec<mpsc::UnboundedSender<HubToWorkerFrame>> = {
            let guard = self.connections.lock().await;
            guard
                .iter()
                .filter(|(id, conn)| conn.connected && enabled_ids.contains(*id))
                .map(|(_, conn)| conn.tx.clone())
                .collect()
        };
        let frame = HubToWorkerFrame::RepoSync {
            project_id: project_id.to_string(),
            origin_url: origin_url.to_string(),
            base_branch: base_branch.to_string(),
        };
        for tx in senders {
            let _ = tx.send(frame.clone());
        }
    }

    pub fn set_pending_launcher_node(&self, node_id: Option<String>) {
        if let Ok(mut guard) = self.pending_launcher_node.lock() {
            *guard = node_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
    }

    pub fn take_pending_launcher_node(&self) -> Option<String> {
        self.pending_launcher_node
            .lock()
            .ok()
            .and_then(|mut guard| guard.take())
    }

    pub fn set_pending_launcher_repo(&self, repo_id: Option<String>) {
        if let Ok(mut guard) = self.pending_launcher_repo.lock() {
            *guard = repo_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
    }

    pub fn take_pending_launcher_repo(&self) -> Option<String> {
        self.pending_launcher_repo
            .lock()
            .ok()
            .and_then(|mut guard| guard.take())
    }

    fn record_worker_repo_path(&self, state: &AppState, node_id: &str, repo_id: &str, path: &str) {
        if let Ok(Some(mut node)) = state.db.get_worker_node(node_id) {
            if node.capabilities.repo_paths.get(repo_id).map(String::as_str) != Some(path) {
                node.capabilities
                    .repo_paths
                    .insert(repo_id.to_string(), path.to_string());
                let _ = state.db.update_worker_node_runtime(
                    node_id,
                    node.status,
                    Some(&node.capabilities),
                    None,
                    None,
                    None,
                    None,
                    None,
                );
                self.publish_views(state);
            }
        }
    }

    pub fn is_checkout_endpoint_unsupported(&self, node: &WorkerNodeRecord) -> bool {
        if node.capabilities.projects_root.is_some() {
            return false;
        }
        let guard = self
            .checkout_unsupported_nodes
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard
            .get(&node.id)
            .is_some_and(|recorded_build| recorded_build == &node.capabilities.build_id)
    }

    fn mark_checkout_endpoint_unsupported(&self, node: &WorkerNodeRecord) {
        self.checkout_unsupported_nodes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(node.id.clone(), node.capabilities.build_id.clone());
    }

    fn clear_checkout_endpoint_unsupported(&self, node_id: &str) {
        self.checkout_unsupported_nodes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(node_id);
    }

    pub async fn ensure_worker_repo_checkout(
        &self,
        state: &AppState,
        node_id: &str,
        repo_id: &str,
        github_repo: &str,
        remote_url: &str,
        base_branch: Option<&str>,
    ) -> WorkerCheckoutOutcome {
        let node = match state.db.get_worker_node(node_id) {
            Ok(Some(n)) => n,
            Ok(None) => {
                return WorkerCheckoutOutcome::State(CheckoutState::Failed {
                    reason: CheckoutFailure::Unreachable,
                    message: format!("Worker '{node_id}' not found"),
                });
            }
            Err(err) => {
                return WorkerCheckoutOutcome::State(CheckoutState::Failed {
                    reason: CheckoutFailure::Unknown,
                    message: err,
                });
            }
        };
        let token = match self.load_node_token(state, &node) {
            Ok(t) => t,
            Err(err) => {
                return WorkerCheckoutOutcome::State(CheckoutState::Failed {
                    reason: CheckoutFailure::NoAccess,
                    message: err,
                });
            }
        };

        let mut rx = self.checkout_updates.subscribe();
        let url = format!(
            "{}/worker/repos/{}/checkout",
            node.tailscale_url.trim_end_matches('/'),
            repo_id
        );
        let req = WorkerCheckoutReq {
            github_repo: github_repo.to_string(),
            remote_url: remote_url.to_string(),
            base_branch: base_branch.map(str::to_string),
            saved_path: None,
        };
        let resp = match self
            .http
            .post(&url)
            .bearer_auth(&token)
            .json(&req)
            .send()
            .await
        {
            Ok(r) => r,
            Err(err) => {
                return WorkerCheckoutOutcome::State(CheckoutState::Failed {
                    reason: CheckoutFailure::Unreachable,
                    message: format!("Failed to reach worker checkout endpoint: {err}"),
                });
            }
        };

        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            self.mark_checkout_endpoint_unsupported(&node);
            return WorkerCheckoutOutcome::EndpointNotSupported;
        }
        if status == reqwest::StatusCode::OK {
            self.clear_checkout_endpoint_unsupported(node_id);
            return WorkerCheckoutOutcome::State(match resp.json::<WorkerCheckoutResp>().await {
                Ok(parsed) => {
                    if let CheckoutState::Ready { ref path, .. } = parsed.state {
                        self.record_worker_repo_path(state, node_id, repo_id, path);
                    }
                    state.orchestrator.publish_event(
                        state,
                        OrchEvent::RepoCheckoutUpdated {
                            repo_id: repo_id.to_string(),
                            node_id: node_id.to_string(),
                            state: parsed.state.clone(),
                        },
                    );
                    parsed.state
                }
                Err(err) => CheckoutState::Failed {
                    reason: CheckoutFailure::Unknown,
                    message: format!("Invalid worker checkout response: {err}"),
                },
            });
        }

        if status != reqwest::StatusCode::ACCEPTED {
            let body = resp.text().await.unwrap_or_default();
            let trimmed = body.trim();
            let message = if trimmed.is_empty() {
                format!("Worker checkout request failed ({status})")
            } else {
                format!("Worker checkout request failed ({status}): {trimmed}")
            };
            return WorkerCheckoutOutcome::State(CheckoutState::Failed {
                reason: CheckoutFailure::Unreachable,
                message,
            });
        }

        self.clear_checkout_endpoint_unsupported(node_id);

        let wait_fut = async {
            loop {
                match rx.recv().await {
                    Ok((nid, rid, co_state)) if nid == node_id && rid == repo_id => match co_state
                    {
                        CheckoutState::Ready { .. } | CheckoutState::Failed { .. } => {
                            return co_state;
                        }
                        CheckoutState::Cloning { .. }
                        | CheckoutState::Missing
                        | CheckoutState::Unknown => {}
                    },
                    Ok(_) => {}
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => {
                        return CheckoutState::Failed {
                            reason: CheckoutFailure::Unreachable,
                            message: "Worker checkout notification channel closed".to_string(),
                        };
                    }
                }
            }
        };

        let dropped = async {
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let gone = lock(&self.reporters).get(node_id) == Some(&false);
                if gone {
                    return CheckoutState::Failed {
                        reason: CheckoutFailure::Unreachable,
                        message: format!("Lost the worker while it cloned {github_repo}"),
                    };
                }
            }
        };
        let finished = async {
            tokio::select! {
                state = wait_fut => state,
                state = dropped => state,
            }
        };

        WorkerCheckoutOutcome::State(
            match tokio::time::timeout(Duration::from_secs(900), finished).await {
                Ok(final_state) => final_state,
                Err(_) => CheckoutState::Failed {
                    reason: CheckoutFailure::Unreachable,
                    message: format!("Timed out waiting for worker to clone {github_repo}"),
                },
            },
        )
    }

    pub fn on_hub_config_changed(self: &Arc<Self>, state: AppState) {
        if !state.server.owns_workers() {
            return;
        }
        self.publish_views(&state);
        super::origin_sync::spawn_origin_sync_poller(state.clone());
        let manager = self.clone();
        tokio::spawn(async move {
            let nodes = state.db.list_worker_nodes().unwrap_or_default();
            for node in nodes {
                if node.enabled
                    && node.moved_to_hub.is_none()
                    && node.auto_sync_configs
                    && matches!(node.status, WorkerNodeStatus::Online | WorkerNodeStatus::Degraded)
                {
                    let _ = manager.sync_config_to_node(&state, &node.id, true).await;
                }
            }
        });
    }

    pub fn spawn_supervisor(self: &Arc<Self>, state: AppState) {
        if self
            .supervisor_started
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        super::origin_sync::spawn_origin_sync_poller(state.clone());
        let manager = self.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(SUPERVISOR_INTERVAL);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                manager.reconcile_connections(&state).await;
                manager.check_stale_heartbeats(&state).await;
                manager.check_restarting_timeouts(&state);
            }
        });
    }

    async fn reconcile_connections(self: &Arc<Self>, state: &AppState) {
        let nodes = match state.db.list_worker_nodes() {
            Ok(list) => list,
            Err(_) => return,
        };
        let owns_workers = state.server.owns_workers();
        let unfinished = if owns_workers {
            HashMap::new()
        } else {
            store::unfinished_by_node(&state.db).unwrap_or_default()
        };
        let should_connect = |n: &WorkerNodeRecord| {
            n.enabled
                && n.moved_to_hub.is_none()
                && (owns_workers || unfinished.get(&n.id).copied().unwrap_or(0) > 0)
        };
        let enabled_ids: std::collections::HashSet<String> = nodes
            .iter()
            .filter(|n| should_connect(n))
            .map(|n| n.id.clone())
            .collect();

        let to_disconnect: Vec<String> = {
            let guard = self.connections.lock().await;
            guard
                .keys()
                .filter(|id| !enabled_ids.contains(*id))
                .cloned()
                .collect()
        };
        for id in to_disconnect {
            self.disconnect_node(&id).await;
        }

        for node in nodes {
            if should_connect(&node) {
                self.ensure_connection(state.clone(), node.id).await;
            }
        }
    }

    pub async fn ensure_connection(self: &Arc<Self>, state: AppState, node_id: String) {
        if *self.restarting.borrow() {
            return;
        }
        let already_running = {
            let guard = self.connections.lock().await;
            guard.contains_key(&node_id)
        };
        if already_running {
            return;
        }
        let (stop_tx, stop_rx) = watch::channel(false);
        let (frame_tx, _frame_rx) = mpsc::unbounded_channel();
        let conn_id = Uuid::new_v4();
        {
            let mut guard = self.connections.lock().await;
            if guard.contains_key(&node_id) {
                return;
            }
            guard.insert(
                node_id.clone(),
                LiveConnection {
                    id: conn_id,
                    tx: frame_tx,
                    last_heartbeat_at: Instant::now(),
                    stop_tx,
                    connected: false,
                },
            );
        }

        super::origin_sync::spawn_origin_sync_poller(state.clone());
        let manager = self.clone();
        let running = RunningLoop::enter(&self.running_loops, &node_id);
        tokio::spawn(async move {
            let _running = running;
            manager.connection_loop(state, node_id, conn_id, stop_rx).await;
        });
    }

    pub async fn disconnect_node(&self, node_id: &str) {
        self.clear_checkout_endpoint_unsupported(node_id);
        let removed = {
            let mut guard = self.connections.lock().await;
            guard.remove(node_id)
        };
        if let Some(conn) = removed {
            let _ = conn.stop_tx.send(true);
        }
    }

    /// why: returns only once nothing is left that could send this worker a frame.
    pub async fn stop_connection(&self, node_id: &str, within: Duration) -> Result<(), String> {
        let deadline = Instant::now() + within;
        loop {
            self.disconnect_node(node_id).await;
            let running = self
                .running_loops
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(node_id);
            if !running {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(format!("The connection to worker '{node_id}' did not stop."));
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// why: a turn must outlive this process, so its connection drops without a cancel first.
    pub async fn release_turns_for_restart(&self, state: &AppState) -> usize {
        self.restarting.send_replace(true);
        let deadline = Instant::now() + RESTART_RELEASE_WAIT;
        let cannot_await: HashSet<String> = {
            let runs = self.active_runs.lock().await;
            let reporters = lock(&self.reporters);
            runs.values()
                .filter(|run| reporters.get(&run.node_id) != Some(&true))
                .map(|run| run.node_id.clone())
                .collect()
        };
        let reporting = lock(&self.reporters).clone();
        let connected: Vec<String> = self.connections.lock().await.keys().cloned().collect();
        for node_id in connected.iter().filter(|id| !cannot_await.contains(*id)) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if let Err(e) = self.stop_connection(node_id, remaining).await {
                eprintln!("[worker] {e}");
            }
        }

        let released: Vec<(String, ActiveRemoteRun)> = {
            let mut runs = self.active_runs.lock().await;
            runs.extract_if(|task_id, run| {
                reporting.get(&run.node_id) == Some(&true)
                    && store::get_remote_run(&state.db, task_id, &run.run_id)
                        .ok()
                        .flatten()
                        .is_some_and(|row| store::is_run_awaited(&state.db, &row).unwrap_or(false))
            })
            .collect()
        };
        for (task_id, run) in &released {
            let event = RemoteTurnEvent::Awaited(HUB_RESTARTING.to_string());
            if run.progress_tx.send(event).await.is_err() {
                eprintln!("[worker] the turn of {task_id} ended while it was being released");
            }
        }
        for (task_id, _) in &released {
            while state.orchestrator.is_task_active(task_id).await && Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        while self.results_being_saved() > 0 && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        released.len()
    }

    pub fn results_being_saved(&self) -> usize {
        lock(&self.saving_runs).len()
    }

    /// why: an unsaved result stays with its worker, which sends it again on the next connection.
    pub(super) fn leave_result_with_worker(&self, run_id: &str) {
        lock(&self.saving_runs).remove(run_id);
    }

    pub(super) async fn accept_saved_result(&self, state: &AppState, task_id: &str, run_id: &str) {
        if !lock(&self.saving_runs).contains(run_id) {
            return;
        }
        let settled = store::get_remote_run(&state.db, task_id, run_id).and_then(|row| {
            store::set_remote_run_state(
                &state.db,
                task_id,
                run_id,
                store::RemoteRunState::Settled,
            )?;
            Ok(row)
        });
        lock(&self.saving_runs).remove(run_id);
        match settled {
            Ok(Some(row)) => self.accept_result(&row.node_id, run_id).await,
            Ok(None) => {}
            Err(e) => eprintln!("[orchestrator] cannot settle the run of {task_id}: {e}"),
        }
    }

    async fn accept_result(&self, node_id: &str, run_id: &str) {
        let catch_up = CatchUp {
            accepted: vec![run_id.to_string()],
            ..Default::default()
        };
        // why: a worker that is away offers the result again, and is told then.
        let _ = self.send_frame(node_id, HubToWorkerFrame::CatchUp(catch_up)).await;
    }

    /// why: a restart that was called off has to get its workers back.
    pub fn reconnect_workers(&self) {
        self.restarting.send_replace(false);
    }

    pub fn set_worker_updates_held(&self, held: bool) {
        self.updates_held.store(held, Ordering::SeqCst);
    }

    pub(super) fn update_wait(&self, node: &WorkerNodeRecord) -> Option<String> {
        if node.status == WorkerNodeStatus::Offline {
            return None;
        }
        let held = self.updates_held.load(Ordering::SeqCst);
        let trackers = lock(&self.update_trackers);
        let tracker = trackers.get(&node.id)?;
        let wanted = tracker.queued_by_user || node.auto_sync_configs;
        let closed = match tracker.state {
            WorkerUpdateState::WaitingForIdle => {
                tracker.queued_by_user || (node.auto_sync_configs && !held)
            }
            WorkerUpdateState::Uploading | WorkerUpdateState::Building => {
                wanted && !tracker.lost_contact
            }
            WorkerUpdateState::Restarting => true,
            _ => false,
        };
        closed.then(|| worker_update_wait_reason(&node.name))
    }

    pub(super) fn update_wait_reason_for(&self, state: &AppState, node_id: &str) -> Option<String> {
        let node = state.db.get_worker_node(node_id).ok().flatten()?;
        self.update_wait(&node)
    }

    fn waiting_updates(&self, nodes: &[WorkerNodeRecord]) -> Vec<(String, String)> {
        nodes
            .iter()
            .filter_map(|node| Some((node.id.clone(), self.update_wait(node)?)))
            .collect()
    }

    async fn connection_loop(
        self: Arc<Self>,
        state: AppState,
        node_id: String,
        conn_id: Uuid,
        mut stop_rx: watch::Receiver<bool>,
    ) {
        let mut backoff = RECONNECT_MIN_BACKOFF;
        loop {
            if *stop_rx.borrow() {
                break;
            }
            let Ok(Some(node)) = state.db.get_worker_node(&node_id) else {
                break;
            };
            if !node.enabled || node.moved_to_hub.is_some() {
                break;
            }
            if !state.server.owns_workers()
                && store::unfinished_on_node(&state.db, &node_id).unwrap_or(0) == 0
            {
                break;
            }
            let token = match state.mcp.secrets().get(&node.token_secret_key) {
                Ok(Some(t)) if !t.trim().is_empty() => t,
                Ok(_) => {
                    let _ = state.db.update_worker_node_runtime(
                        &node_id,
                        WorkerNodeStatus::Offline,
                        None,
                        None,
                        None,
                        None,
                        None,
                        Some(Some("Missing worker pairing token")),
                    );
                    self.publish_views(&state);
                    break;
                }
                Err(err) => {
                    let _ = state.db.update_worker_node_runtime(
                        &node_id,
                        WorkerNodeStatus::Offline,
                        None,
                        None,
                        None,
                        None,
                        None,
                        Some(Some(&err)),
                    );
                    self.publish_views(&state);
                    tokio::select! {
                        _ = tokio::time::sleep(backoff) => {}
                        _ = stop_rx.changed() => break,
                    }
                    backoff = (backoff * 2).min(RECONNECT_MAX_BACKOFF);
                    continue;
                }
            };

            let ws_url = match http_to_ws_session_url(&node.tailscale_url) {
                Ok(u) => u,
                Err(err) => {
                    let _ = state.db.update_worker_node_runtime(
                        &node_id,
                        WorkerNodeStatus::Offline,
                        None,
                        None,
                        None,
                        None,
                        None,
                        Some(Some(&err)),
                    );
                    self.publish_views(&state);
                    break;
                }
            };

            let mut req = match ws_url.into_client_request() {
                Ok(r) => r,
                Err(err) => {
                    let msg = format!("Invalid worker WS request: {err}");
                    let _ = state.db.update_worker_node_runtime(
                        &node_id,
                        WorkerNodeStatus::Offline,
                        None,
                        None,
                        None,
                        None,
                        None,
                        Some(Some(&msg)),
                    );
                    self.publish_views(&state);
                    break;
                }
            };
            let auth_header = match HeaderValue::from_str(&format!("Bearer {token}")) {
                Ok(v) => v,
                Err(err) => {
                    let msg = format!("Invalid bearer header: {err}");
                    let _ = state.db.update_worker_node_runtime(
                        &node_id,
                        WorkerNodeStatus::Offline,
                        None,
                        None,
                        None,
                        None,
                        None,
                        Some(Some(&msg)),
                    );
                    self.publish_views(&state);
                    break;
                }
            };
            req.headers_mut().insert("authorization", auth_header);

            let config = WebSocketConfig::default()
                .max_message_size(Some(MAX_SESSION_FRAME_BYTES))
                .max_frame_size(Some(MAX_SESSION_FRAME_BYTES));
            let connect = tokio_tungstenite::connect_async_with_config(req, Some(config), false);
            let connect_res = tokio::select! {
                res = tokio::time::timeout(self.ws_connect_timeout, connect) => res,
                _ = stop_rx.changed() => break,
            };

            let (ws_stream, _) = match connect_res {
                Ok(Ok(pair)) => {
                    backoff = RECONNECT_MIN_BACKOFF;
                    pair
                }
                Ok(Err(err)) => {
                    let msg = format_ws_connect_error(&err);
                    self.mark_node_offline(&state, &node_id, &msg).await;
                    tokio::select! {
                        _ = tokio::time::sleep(backoff) => {}
                        _ = stop_rx.changed() => break,
                    }
                    backoff = (backoff * 2).min(RECONNECT_MAX_BACKOFF);
                    continue;
                }
                Err(_) => {
                    self.mark_node_offline(
                        &state,
                        &node_id,
                        "Worker unreachable (connection timed out)",
                    )
                    .await;
                    tokio::select! {
                        _ = tokio::time::sleep(backoff) => {}
                        _ = stop_rx.changed() => break,
                    }
                    backoff = (backoff * 2).min(RECONNECT_MAX_BACKOFF);
                    continue;
                }
            };

            self.on_worker_reconnected(&state, &node_id);
            if let Some(reported) = lock(&self.reporters).get_mut(&node_id) {
                *reported = false;
            }
            let away_secs = (node.status == WorkerNodeStatus::Offline)
                .then_some(node.last_seen_at.as_deref())
                .flatten()
                .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
                .map(|at| Utc::now().signed_duration_since(at).num_seconds().max(0) as u64);

            let (mut ws_sink, mut ws_source) = ws_stream.split();
            let (frame_tx, mut frame_rx) = mpsc::unbounded_channel::<HubToWorkerFrame>();
            {
                let mut guard = self.connections.lock().await;
                if let Some(entry) = guard.get_mut(&node_id).filter(|e| e.id == conn_id) {
                    entry.tx = frame_tx;
                    entry.last_heartbeat_at = Instant::now();
                    entry.connected = true;
                } else {
                    break;
                }
            }

            let writer_task = tokio::spawn(async move {
                while let Some(frame) = frame_rx.recv().await {
                    let Ok(text) = serde_json::to_string(&frame) else {
                        continue;
                    };
                    if ws_sink.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                let _ = ws_sink.close().await;
            });

            let config_stale = node.auto_sync_configs
                && node.synced_config_hash.as_deref()
                    != Some(Self::hub_config_hash_for_node(&state, &node).as_str());
            let config_sync = config_stale.then(|| {
                let mgr = self.clone();
                let st = state.clone();
                let nid = node_id.clone();
                tokio::spawn(async move { mgr.sync_config_to_node(&st, &nid, true).await })
            });
            let origin_sync = {
                let st = state.clone();
                let nid = node_id.clone();
                tokio::spawn(async move {
                    super::origin_sync::sync_worker_projects_origin(&st, &nid).await;
                })
            };
            if let Some(away_secs) = away_secs {
                let sync = tokio::spawn(async move {
                    let updated = match config_sync {
                        Some(task) => {
                            task.await.map_err(|e| e.to_string())??;
                            true
                        }
                        None => false,
                    };
                    origin_sync.await.map_err(|e| e.to_string())?;
                    Ok(updated)
                });
                lock(&self.returning).insert(node_id.clone(), PendingReturn { away_secs, sync });
            }

            let disconnect_reason = loop {
                tokio::select! {
                    _ = stop_rx.changed() => break None,
                    incoming = ws_source.next() => {
                        match incoming {
                            Some(Ok(Message::Text(text))) => {
                                if let Ok(frame) = serde_json::from_str::<WorkerToHubFrame>(&text) {
                                    self.handle_worker_frame(&state, &node_id, frame).await;
                                }
                            }
                            Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) => {}
                            Some(Ok(Message::Close(reason))) => {
                                let msg = reason
                                    .map(|r| r.reason.to_string())
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or_else(|| "Worker closed connection".to_string());
                                break Some(msg);
                            }
                            Some(Ok(_)) => {}
                            Some(Err(err)) => break Some(format_ws_disconnect_reason(&err)),
                            None => break Some("Worker disconnected".to_string()),
                        }
                    }
                }
            };

            self.withdraw_calls_of(&state, &node_id);

            if *stop_rx.borrow() {
                let mut writer_task = writer_task;
                tokio::select! {
                    _ = &mut writer_task => {}
                    _ = tokio::time::sleep(Duration::from_millis(200)) => {
                        writer_task.abort();
                        let _ = writer_task.await;
                    }
                }
                break;
            }
            writer_task.abort();
            let _ = writer_task.await;
            {
                let mut guard = self.connections.lock().await;
                if let Some(entry) = guard.get_mut(&node_id).filter(|e| e.id == conn_id) {
                    entry.connected = false;
                }
            }
            if let Some(reason) = disconnect_reason {
                self.mark_node_offline(&state, &node_id, &reason).await;
            }
            tokio::select! {
                _ = tokio::time::sleep(backoff) => {}
                _ = stop_rx.changed() => break,
            }
            backoff = (backoff * 2).min(RECONNECT_MAX_BACKOFF);
        }

        let mut guard = self.connections.lock().await;
        if guard.get(&node_id).is_some_and(|e| e.id == conn_id) {
            guard.remove(&node_id);
        }
    }

    async fn check_stale_heartbeats(self: &Arc<Self>, state: &AppState) {
        let stale_ids: Vec<String> = {
            let guard = self.connections.lock().await;
            let now = Instant::now();
            guard
                .iter()
                .filter(|(_, conn)| {
                    conn.connected
                        && now.saturating_duration_since(conn.last_heartbeat_at)
                            > HEARTBEAT_STALE_TIMEOUT
                })
                .map(|(id, _)| id.clone())
                .collect()
        };
        for node_id in stale_ids {
            self.mark_node_offline(state, &node_id, "Worker heartbeat timed out")
                .await;
            self.disconnect_node(&node_id).await;
        }
    }

    /// why: a machine that drops while being sent work leaves the thread waiting, not failed.
    async fn offline_if_unreachable(
        &self,
        state: &AppState,
        node_id: &str,
        error: String,
    ) -> String {
        let Ok(Some(node)) = state.db.get_worker_node(node_id) else {
            return error;
        };
        let Ok(token) = self.load_node_token(state, &node) else {
            return error;
        };
        if self.probe_node(&node.tailscale_url, &token).await.is_ok() {
            return error;
        }
        self.mark_node_offline(state, node_id, &error).await;
        format!("{WORKER_OFFLINE_ERR_PREFIX}{error}")
    }

    async fn mark_node_offline(&self, state: &AppState, node_id: &str, reason: &str) {
        let reported = lock(&self.reporters)
            .get_mut(node_id)
            .is_some_and(std::mem::take);
        lock(&self.returning).remove(node_id);
        lock(&self.catch_ups).remove(node_id);
        lock(&self.early_results).remove(node_id);
        let was_online = state
            .db
            .get_worker_node(node_id)
            .ok()
            .flatten()
            .is_some_and(|n| n.status != WorkerNodeStatus::Offline);
        let is_restarting = {
            let mut guard = self
                .update_trackers
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(tracker) = guard.get_mut(node_id) {
                match tracker.state {
                    WorkerUpdateState::Restarting => {
                        tracker.saw_disconnect_while_restarting = true;
                        tracker.updated_at = Utc::now().to_rfc3339();
                        true
                    }
                    WorkerUpdateState::WaitingForIdle => {
                        tracker.state = WorkerUpdateState::Idle;
                        tracker.error = None;
                        tracker.updated_at = Utc::now().to_rfc3339();
                        false
                    }
                    WorkerUpdateState::Uploading | WorkerUpdateState::Building => {
                        tracker.lost_contact = true;
                        false
                    }
                    _ => false,
                }
            } else {
                false
            }
        };
        let persisted_error = if is_restarting {
            Some(None)
        } else {
            Some(Some(reason))
        };
        let _ = state.db.update_worker_node_runtime(
            node_id,
            WorkerNodeStatus::Offline,
            None,
            None,
            None,
            None,
            None,
            persisted_error,
        );
        self.publish_views(state);

        let affected_runs: Vec<(String, ActiveRemoteRun)> = {
            let mut guard = self.active_runs.lock().await;
            let keys: Vec<String> = guard
                .iter()
                .filter(|(_, run)| run.node_id == node_id)
                .map(|(tid, _)| tid.clone())
                .collect();
            let mut senders = Vec::with_capacity(keys.len());
            for key in keys {
                if let Some(run) = guard.remove(&key) {
                    senders.push((key, run));
                }
            }
            senders
        };
        for (task_id, run) in affected_runs {
            let awaited = reported
                && store::get_remote_run(&state.db, &task_id, &run.run_id)
                    .ok()
                    .flatten()
                    .is_some_and(|row| store::is_run_awaited(&state.db, &row).unwrap_or(false));
            let event = if awaited {
                RemoteTurnEvent::Awaited(reason.to_string())
            } else {
                RemoteTurnEvent::Disconnected(reason.to_string())
            };
            let _ = run.progress_tx.send(event).await;
        }

        if let Ok(tasks) = store::list_tasks_here(&state.db) {
            for task in tasks {
                let awaited = store::awaited_run_for_task(&state.db, &task.id)
                    .ok()
                    .flatten()
                    .is_some_and(|run| run.node_id == node_id);
                if awaited {
                    if was_online
                        && task.status == OrchTaskStatus::Queued
                        && !state.orchestrator.is_task_active(&task.id).await
                    {
                        ticket_manager::maybe_spawn_offline_fallback(state, &task.id, node_id);
                    }
                    continue;
                }
                if task.status != OrchTaskStatus::Running {
                    continue;
                }
                if task.node_id.as_deref() == Some(node_id)
                    && !state.orchestrator.is_task_active(&task.id).await {
                        let _ = store::set_queue_reason(&state.db, &task.id, Some("Worker offline"));
                        if let Ok(Some(updated)) = store::update_task(
                            &state.db,
                            &task.id,
                            UpdateOrchTaskParams {
                                status: Some(OrchTaskStatus::Queued),
                                current_activity: Some(None),
                                ..Default::default()
                            },
                        ) {
                            state
                                .orchestrator
                                .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                        }
                    }
            }
        }
    }

    async fn handle_worker_frame(
        self: &Arc<Self>,
        state: &AppState,
        node_id: &str,
        frame: WorkerToHubFrame,
    ) {
        match frame {
            WorkerToHubFrame::ReturnReport(report) => {
                self.handle_return_report(state, node_id, *report).await;
            }
            WorkerToHubFrame::TurnRecovered(turn) => {
                let run_id = turn.run_id.clone();
                let before_report = lock(&self.reporters).get(node_id) != Some(&true);
                if before_report {
                    super::node_routing::dismiss_pending_offline_fallbacks_for_node(state, node_id)
                        .await;
                }
                match self.apply_finished_turn(state, node_id, *turn).await {
                    TurnReceipt::Applying if before_report => {
                        *lock(&self.early_results).entry(node_id.to_string()).or_default() += 1;
                    }
                    TurnReceipt::Applying | TurnReceipt::BeingSaved => {}
                    TurnReceipt::NotNeeded => self.accept_result(node_id, &run_id).await,
                }
            }
            WorkerToHubFrame::WorkerHeartbeat(hb) => {
                self.forget_runs_of_legacy_worker(state, node_id).await;
                self.handle_heartbeat(state, node_id, *hb).await;
            }
            WorkerToHubFrame::TaskProgress {
                task_id,
                run_id,
                delta,
                thought,
                tool_call,
                files_changed,
            } => {
                let tx = {
                    let guard = self.active_runs.lock().await;
                    guard
                        .get(&task_id)
                        .filter(|r| r.run_id == run_id)
                        .map(|r| r.progress_tx.clone())
                };
                if let Some(tx) = tx {
                    if let Some(d) = delta {
                        let _ = tx.send(RemoteTurnEvent::Delta(d)).await;
                    }
                    if let Some(t) = thought {
                        let _ = tx.send(RemoteTurnEvent::Thought(t)).await;
                    }
                    if let Some(tc) = tool_call {
                        let _ = tx.send(RemoteTurnEvent::ToolCall(tc)).await;
                    }
                    if files_changed {
                        let _ = tx.send(RemoteTurnEvent::FilesChanged).await;
                    }
                }
            }
            WorkerToHubFrame::TaskPlan {
                task_id,
                run_id,
                entries,
            } => {
                let tx = {
                    let guard = self.active_runs.lock().await;
                    guard
                        .get(&task_id)
                        .filter(|r| r.run_id == run_id)
                        .map(|r| r.progress_tx.clone())
                };
                if let Some(tx) = tx {
                    let _ = tx.send(RemoteTurnEvent::Plan(entries)).await;
                }
            }
            WorkerToHubFrame::TaskPermissionRequested {
                task_id,
                request_id,
                event,
            } => {
                self.remote_permissions.lock().await.insert(
                    request_id.clone(),
                    RemotePermissionEntry {
                        node_id: node_id.to_string(),
                        task_id,
                    },
                );
                let event_options = event.options.clone();
                let rx = state.acp_manager.hold_demo_permission(event).await;
                let manager = self.clone();
                let req_id_clone = request_id.clone();
                let nid = node_id.to_string();
                tokio::spawn(async move {
                    if let Ok(decision) = rx.await {
                        let option_id = if decision.outcome == "cancelled" {
                            String::new()
                        } else {
                            decision.option_id.unwrap_or_default()
                        };
                        let allow_always = event_options
                            .iter()
                            .any(|o| o.option_id == option_id && o.kind == "allow_always");
                        let _ = manager
                            .resolve_remote_permission(&req_id_clone, option_id, allow_always)
                            .await;
                    } else {
                        manager.remote_permissions.lock().await.remove(&req_id_clone);
                        let _ = manager
                            .send_frame(
                                &nid,
                                HubToWorkerFrame::TaskPermissionRespond {
                                    request_id: req_id_clone,
                                    option_id: String::new(),
                                    allow_always: false,
                                },
                            )
                            .await;
                    }
                });
            }
            WorkerToHubFrame::TaskTurnFinished {
                task_id,
                run_id,
                outcome,
                acp_session_id,
                head_sha,
                dirty,
                error,
            } => {
                let tx = {
                    let mut guard = self.active_runs.lock().await;
                    if guard.get(&task_id).is_some_and(|r| r.run_id == run_id) {
                        lock(&self.saving_runs).insert(run_id.clone());
                        guard.remove(&task_id).map(|r| r.progress_tx)
                    } else {
                        None
                    }
                };
                if tx.is_none() && !self.still_wants_result(state, &task_id, &run_id) {
                    self.accept_result(node_id, &run_id).await;
                }
                if let Some(tx) = tx {
                    let _ = tx
                        .send(RemoteTurnEvent::Finished {
                            outcome,
                            acp_session_id,
                            head_sha,
                            dirty,
                            error,
                        })
                        .await;
                }
            }
            WorkerToHubFrame::TaskDiffResponse { req_id, diff, error } => {
                if let Some(PendingRpc::Diff(tx)) = self.pending_rpcs.lock().await.remove(&req_id) {
                    let res = match (diff, error) {
                        (Some(d), _) => Ok(d),
                        (None, Some(e)) => Err(e),
                        (None, None) => Err("Empty diff response from worker".to_string()),
                    };
                    let _ = tx.send(res);
                }
            }
            WorkerToHubFrame::TaskFileResponse {
                req_id,
                content,
                error,
            } => {
                if let Some(PendingRpc::File(tx)) = self.pending_rpcs.lock().await.remove(&req_id) {
                    let res = match (content, error) {
                        (Some(c), _) => Ok(c),
                        (None, Some(e)) => Err(e),
                        (None, None) => Err("Empty file response from worker".to_string()),
                    };
                    let _ = tx.send(res);
                }
            }
            WorkerToHubFrame::TaskImageResponse {
                req_id,
                mime,
                content_b64,
                error,
            } => {
                if let Some(PendingRpc::Image(tx)) = self.pending_rpcs.lock().await.remove(&req_id) {
                    let res = match (mime, content_b64, error) {
                        (Some(m), Some(b64), _) => B64_STANDARD
                            .decode(b64.trim())
                            .map(|bytes| (m, bytes))
                            .map_err(|e| format!("Invalid base64 image payload from worker: {e}")),
                        (_, _, Some(e)) => Err(e),
                        _ => Err("Empty image response from worker".to_string()),
                    };
                    let _ = tx.send(res);
                }
            }
            WorkerToHubFrame::TaskCleanupResponse { req_id, ok, error } => {
                if let Some(PendingRpc::TaskCleanup(tx)) =
                    self.pending_rpcs.lock().await.remove(&req_id)
                {
                    let res = if ok {
                        Ok(())
                    } else {
                        Err(error.unwrap_or_else(|| "Remote task cleanup failed".to_string()))
                    };
                    let _ = tx.send(res);
                }
            }
            WorkerToHubFrame::WorktreeCleanupResponse { req_id, ok, error } => {
                if let Some(PendingRpc::Cleanup(tx)) = self.pending_rpcs.lock().await.remove(&req_id)
                {
                    let res = if ok {
                        Ok(())
                    } else {
                        Err(error.unwrap_or_else(|| "Remote worktree cleanup failed".to_string()))
                    };
                    let _ = tx.send(res);
                }
            }
            WorkerToHubFrame::ConfigSyncResponse {
                req_id,
                result,
                error,
            } => {
                if let Some(PendingRpc::ConfigSync(tx)) =
                    self.pending_rpcs.lock().await.remove(&req_id)
                {
                    let res = match (result, error) {
                        (Some(r), _) => Ok(r),
                        (None, Some(e)) => Err(e),
                        (None, None) => Err("Empty config sync response from worker".to_string()),
                    };
                    let _ = tx.send(res);
                }
            }
            WorkerToHubFrame::McpHttpRequest {
                req_id,
                method,
                path_and_query,
                bearer_token,
                body,
                staged_files,
            } => {
                let manager = self.clone();
                let st = state.clone();
                let nid = node_id.to_string();
                let key = (nid.clone(), req_id.clone());
                let caller = Caller::default();
                let called_by = caller.clone();
                let gives_up = state
                    .db
                    .get_worker_node(node_id)
                    .ok()
                    .flatten()
                    .and_then(|node| node.capabilities.protocol_version)
                    .is_none_or(|version| version < PROTOCOL_WITH_MCP_CANCEL);
                let mut calls = lock(&self.tunneled_calls);
                let ended = key.clone();
                let task = tokio::spawn(async move {
                    let gate = st.approval_gate.clone();
                    let call = called_by.run(manager.handle_tunneled_mcp_request(
                        st,
                        nid,
                        req_id,
                        method,
                        path_and_query,
                        bearer_token,
                        body,
                        staged_files,
                    ));
                    let mut call = std::pin::pin!(call);
                    tokio::select! {
                        () = &mut call => {}
                        () = tokio::time::sleep(OLD_WORKER_APPROVAL_WAIT), if gives_up => {
                            gate.withdraw(&called_by, "No answer came before the worker gave up");
                            call.await;
                        }
                    }
                    lock(&manager.tunneled_calls).remove(&ended);
                });
                let task = task.abort_handle();
                calls.insert(key, TunneledCall { caller, task });
            }
            WorkerToHubFrame::McpHttpCancel { req_id } => {
                let call = lock(&self.tunneled_calls).remove(&(node_id.to_string(), req_id));
                if let Some(call) = call {
                    call.task.abort();
                }
            }
            WorkerToHubFrame::CheckoutUpdated {
                repo_id,
                state: checkout_state,
            } => {
                if let CheckoutState::Ready { ref path, .. } = checkout_state {
                    self.record_worker_repo_path(state, node_id, &repo_id, path);
                }
                state.orchestrator.publish_event(
                    state,
                    OrchEvent::RepoCheckoutUpdated {
                        repo_id: repo_id.clone(),
                        node_id: node_id.to_string(),
                        state: checkout_state.clone(),
                    },
                );
                let _ = self
                    .checkout_updates
                    .send((node_id.to_string(), repo_id, checkout_state));
            }
            WorkerToHubFrame::VaultPrepareDropResponse {
                req_id,
                path,
                error,
            } => {
                if let Some(PendingRpc::VaultPrepareDrop { drop_id, tx }) =
                    self.pending_rpcs.lock().await.remove(&req_id)
                {
                    let res = match (path, error) {
                        (Some(path), _) => Ok(crate::vault::drops::PreparedDrop { drop_id, path }),
                        (None, Some(e)) => Err(e),
                        (None, None) => {
                            Err("Empty vault prepare drop response from worker".to_string())
                        }
                    };
                    let _ = tx.send(res);
                }
            }
            WorkerToHubFrame::VaultInspectDropResponse {
                req_id,
                key,
                byte_len,
                sha256_prefix,
                error,
            } => {
                if let Some(PendingRpc::VaultInspectDrop { drop_id, tx }) =
                    self.pending_rpcs.lock().await.remove(&req_id)
                {
                    let res = match (key, byte_len, sha256_prefix, error) {
                        (Some(key), Some(byte_len), Some(sha256_prefix), _) => {
                            Ok(crate::vault::drops::InspectedDrop {
                                drop_id,
                                key,
                                byte_len,
                                sha256_prefix,
                            })
                        }
                        (_, _, _, Some(e)) => Err(e),
                        _ => Err("Empty vault inspect drop response from worker".to_string()),
                    };
                    let _ = tx.send(res);
                }
            }
            WorkerToHubFrame::VaultReadDropResponse {
                req_id,
                key,
                value,
                byte_len,
                sha256_prefix,
                error,
            } => {
                if let Some(PendingRpc::VaultReadDrop { drop_id, tx }) =
                    self.pending_rpcs.lock().await.remove(&req_id)
                {
                    let res = match (key, value, byte_len, sha256_prefix, error) {
                        (Some(key), Some(value), Some(byte_len), Some(sha256_prefix), _) => {
                            Ok(crate::vault::drops::DropContents {
                                drop_id,
                                key,
                                value,
                                byte_len,
                                sha256_prefix,
                            })
                        }
                        (_, _, _, _, Some(e)) => Err(e),
                        _ => Err("Empty vault read drop response from worker".to_string()),
                    };
                    let _ = tx.send(res);
                }
            }
            WorkerToHubFrame::VaultShredDropResponse {
                req_id,
                deleted,
                error,
            } => {
                if let Some(PendingRpc::VaultShredDrop(tx)) =
                    self.pending_rpcs.lock().await.remove(&req_id)
                {
                    let res = match error {
                        Some(e) => Err(e),
                        None => Ok(deleted),
                    };
                    let _ = tx.send(res);
                }
            }
        }
    }

    async fn handle_return_report(
        self: &Arc<Self>,
        state: &AppState,
        node_id: &str,
        report: ReturnReport,
    ) {
        lock(&self.reporters).insert(node_id.to_string(), true);
        let pending = lock(&self.returning).remove(node_id);
        if let Some(ref pending) = pending {
            self.set_catch_up(
                state,
                node_id,
                WorkerCatchUp {
                    away_secs: pending.away_secs,
                    ..Default::default()
                },
            );
        }
        let live: Vec<(String, String, Option<String>)> = self
            .active_runs
            .lock()
            .await
            .iter()
            .filter(|(_, run)| run.node_id == node_id)
            .map(|(task_id, run)| (task_id.clone(), run.run_id.clone(), run.token_hash.clone()))
            .collect();
        for (task_id, run_id, token_hash) in &live {
            let recorded = store::record_remote_run(
                &state.db,
                task_id,
                run_id,
                node_id,
                "",
                token_hash.as_deref(),
            );
            if let Err(e) = recorded {
                eprintln!("[orchestrator] cannot remember the run of {task_id}: {e}");
            }
        }
        super::node_routing::dismiss_pending_offline_fallbacks_for_node(state, node_id).await;

        let mut catch_up = CatchUp::default();
        let mut turns_received = lock(&self.early_results).remove(node_id).unwrap_or(0);
        let mut reported: HashSet<String> = HashSet::new();
        for turn in report.finished {
            let run_id = turn.run_id.clone();
            reported.insert(run_id.clone());
            match self.apply_finished_turn(state, node_id, turn).await {
                TurnReceipt::Applying => turns_received += 1,
                TurnReceipt::BeingSaved => {}
                TurnReceipt::NotNeeded => catch_up.accepted.push(run_id),
            }
        }
        for turn in report.running {
            reported.insert(turn.run_id.clone());
            let row = store::get_remote_run(&state.db, &turn.task_id, &turn.run_id)
                .ok()
                .flatten()
                .filter(|row| row.node_id == node_id);
            let resumed = match row {
                Some(row) if store::is_run_awaited(&state.db, &row).unwrap_or(false) => {
                    self.reattach_run(state, &row).await
                }
                _ => false,
            };
            // why: workers before protocol 3 read `CatchUp.cancel` as task ids, so it stays empty.
            if !resumed {
                self.cancel_remote_turn(node_id, &turn.task_id, &turn.run_id, "no longer awaited")
                    .await;
            }
        }

        self.requeue_lost_runs(state, node_id, &reported).await;

        for task_id in report.worktrees {
            match self.obsolete_worktree(state, node_id, &task_id) {
                Some(ObsoleteWorktree::Merged) => catch_up.remove_if_exported.push(task_id),
                Some(ObsoleteWorktree::Discard) => catch_up.remove_worktrees.push(task_id),
                None => {}
            }
        }
        if let Err(e) = self
            .send_frame(node_id, HubToWorkerFrame::CatchUp(catch_up))
            .await
        {
            eprintln!("[orchestrator] cannot send catch-up to {node_id}: {e}");
        }

        if let Some(PendingReturn { away_secs, sync }) = pending {
            let manager = self.clone();
            let state = state.clone();
            let node_id = node_id.to_string();
            tokio::spawn(async move {
                let synced = sync.await.map_err(|e| e.to_string()).and_then(|r| r);
                if !lock(&manager.catch_ups).contains_key(&node_id) {
                    return;
                }
                let (status, config_updated, problem) = match synced {
                    Ok(updated) => (CatchUpState::Done, updated, None),
                    Err(e) => (CatchUpState::Failed, false, Some(e)),
                };
                manager.set_catch_up(
                    &state,
                    &node_id,
                    WorkerCatchUp {
                        state: status,
                        away_secs,
                        turns_received,
                        config_updated,
                        problem,
                    },
                );
            });
        }
    }

    /// why: active runs are read first, as a finished one joins the saving ones before it leaves.
    async fn runs_in_hand(&self) -> HashSet<String> {
        let mut runs: HashSet<String> = self
            .active_runs
            .lock()
            .await
            .values()
            .map(|run| run.run_id.clone())
            .collect();
        runs.extend(lock(&self.saving_runs).iter().cloned());
        runs
    }

    fn still_wants_result(&self, state: &AppState, task_id: &str, run_id: &str) -> bool {
        lock(&self.saving_runs).contains(run_id)
            || store::get_remote_run(&state.db, task_id, run_id)
                .and_then(|row| row.map_or(Ok(false), |row| store::is_run_awaited(&state.db, &row)))
                .unwrap_or(true)
    }

    /// why: no answer can reach these calls now, so an approval must not send anything.
    fn withdraw_calls_of(&self, state: &AppState, node_id: &str) {
        let calls = lock(&self.tunneled_calls);
        for ((node, _), call) in calls.iter() {
            if node == node_id {
                state
                    .approval_gate
                    .withdraw(&call.caller, "The connection to the worker was lost");
            }
        }
    }

    fn catch_up_for(&self, node_id: &str) -> Option<WorkerCatchUp> {
        lock(&self.catch_ups).get(node_id).cloned()
    }

    fn set_catch_up(&self, state: &AppState, node_id: &str, catch_up: WorkerCatchUp) {
        lock(&self.catch_ups).insert(node_id.to_string(), catch_up);
        self.publish_views(state);
    }

    fn obsolete_worktree(
        &self,
        state: &AppState,
        node_id: &str,
        task_id: &str,
    ) -> Option<ObsoleteWorktree> {
        let awaited = store::awaited_run_for_task(&state.db, task_id);
        if !matches!(awaited, Ok(None)) {
            return None;
        }
        let task = match store::get_task(&state.db, task_id) {
            Ok(Some(task)) => task,
            Ok(None) => return Some(ObsoleteWorktree::Discard),
            Err(_) => return None,
        };
        let has_project = task
            .project_id
            .as_deref()
            .is_some_and(|id| !id.trim().is_empty());
        let here = task.node_id.as_deref() == Some(node_id);
        let cancelled = task.status == OrchTaskStatus::Cancelled;
        if has_project && here && !cancelled && task.merged_at.is_some() {
            return Some(ObsoleteWorktree::Merged);
        }
        // why: without a project, the worker's folder is the only copy of the thread's files.
        let discard = cancelled
            || task.node_id.is_none()
            || (has_project && (task.status == OrchTaskStatus::Completed || !here));
        discard.then_some(ObsoleteWorktree::Discard)
    }

    /// why: a live turn settles the thread as usual, so a waiting run is registered as one again.
    async fn reattach_run(self: &Arc<Self>, state: &AppState, row: &store::RemoteRun) -> bool {
        if self
            .active_runs
            .lock()
            .await
            .get(&row.task_id)
            .is_some_and(|r| r.run_id == row.run_id)
        {
            return true;
        }
        let released = tokio::time::timeout(PREVIOUS_TURN_RELEASE_WAIT, async {
            while state.orchestrator.is_task_busy(&row.task_id).await {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        if released.is_err() {
            return false;
        }
        let (progress_tx, progress_rx) = mpsc::channel::<RemoteTurnEvent>(128);
        self.active_runs.lock().await.insert(
            row.task_id.clone(),
            ActiveRemoteRun {
                node_id: row.node_id.clone(),
                run_id: row.run_id.clone(),
                token_hash: row.session_token_hash.clone(),
                progress_tx,
            },
        );
        let run = ReattachedRun {
            node_id: row.node_id.clone(),
            run_id: row.run_id.clone(),
            base_sha: row.base_sha.clone(),
            progress_rx,
        };
        match super::runner::reattach_remote_turn(state.clone(), &row.task_id, run).await {
            Ok(()) => true,
            Err(e) => {
                eprintln!("[orchestrator] cannot pick {} back up: {e}", row.task_id);
                self.active_runs.lock().await.remove(&row.task_id);
                false
            }
        }
    }

    async fn apply_finished_turn(
        self: &Arc<Self>,
        state: &AppState,
        node_id: &str,
        turn: FinishedTurn,
    ) -> TurnReceipt {
        if lock(&self.saving_runs).contains(&turn.run_id) {
            return TurnReceipt::BeingSaved;
        }
        let Some(row) = store::get_remote_run(&state.db, &turn.task_id, &turn.run_id)
            .ok()
            .flatten()
            .filter(|row| row.node_id == node_id)
        else {
            return TurnReceipt::NotNeeded;
        };
        if row.state == store::RemoteRunState::Settled {
            return TurnReceipt::NotNeeded;
        }
        let applied = store::is_run_awaited(&state.db, &row).unwrap_or(false)
            && self.reattach_run(state, &row).await;
        let run = if applied {
            let mut runs = self.active_runs.lock().await;
            let run = runs
                .get(&row.task_id)
                .is_some_and(|run| run.run_id == row.run_id)
                .then(|| runs.remove(&row.task_id))
                .flatten();
            if run.is_some() {
                lock(&self.saving_runs).insert(row.run_id.clone());
            }
            run
        } else {
            None
        };
        if let Some(run) = run {
            let _ = run
                .progress_tx
                .send(RemoteTurnEvent::Recovered(Box::new(turn)))
                .await;
            return TurnReceipt::Applying;
        }
        if let Err(e) = store::set_remote_run_state(
            &state.db,
            &row.task_id,
            &row.run_id,
            store::RemoteRunState::Settled,
        ) {
            eprintln!("[orchestrator] cannot settle the run of {}: {e}", row.task_id);
        }
        if !applied {
            self.note_unapplied_turn(state, node_id, &turn);
        }
        TurnReceipt::NotNeeded
    }

    fn note_unapplied_turn(&self, state: &AppState, node_id: &str, turn: &FinishedTurn) {
        let Ok(Some(task)) = store::get_task(&state.db, &turn.task_id) else {
            return;
        };
        let detail = turn
            .error
            .as_deref()
            .map(|e| format!(": {e}"))
            .unwrap_or_default();
        let note = format!(
            "{} came back with the result of an earlier run of this thread. It was not applied, as that run was no longer awaited. It ended with `{}`{detail}.",
            worker_name(state, node_id),
            turn.outcome
        );
        match store::add_task_message(&state.db, &task.id, "assistant", &note, Vec::new(), Vec::new())
        {
            Ok(_) => state
                .orchestrator
                .publish_event(state, OrchEvent::TaskUpdated { task }),
            Err(e) => eprintln!("[orchestrator] cannot note a late result on {}: {e}", task.id),
        }
    }

    /// why: the rows are read first, as a turn is in hand before its row is written. The other way
    /// round, a turn sent in between looked lost and its reply was thrown away.
    async fn requeue_lost_runs(&self, state: &AppState, node_id: &str, reported: &HashSet<String>) {
        let rows = store::unsettled_remote_runs_on(&state.db, node_id).unwrap_or_default();
        let in_hand = self.runs_in_hand().await;
        for row in rows {
            if !reported.contains(&row.run_id) && !in_hand.contains(&row.run_id) {
                self.requeue_lost_run(state, &row);
            }
        }
    }

    /// why: the worker restarted and lost the turn, so it runs again from the held resume prompt.
    fn requeue_lost_run(&self, state: &AppState, row: &store::RemoteRun) {
        let awaited = store::is_run_awaited(&state.db, row).unwrap_or(false);
        if let Err(e) = store::set_remote_run_state(
            &state.db,
            &row.task_id,
            &row.run_id,
            store::RemoteRunState::Settled,
        ) {
            eprintln!("[orchestrator] cannot settle the run of {}: {e}", row.task_id);
            return;
        }
        let Ok(Some(task)) = store::get_task(&state.db, &row.task_id) else {
            return;
        };
        if !awaited || task.status != OrchTaskStatus::Queued {
            return;
        }
        let reason = format!("Resuming on {}", worker_name(state, &row.node_id));
        let _ = store::set_queue_reason(&state.db, &task.id, Some(&reason));
        if let Ok(Some(updated)) = store::update_task(
            &state.db,
            &task.id,
            UpdateOrchTaskParams {
                current_activity: Some(None),
                ..Default::default()
            },
        ) {
            state
                .orchestrator
                .publish_event(state, OrchEvent::TaskUpdated { task: updated });
        }
    }

    /// why: a heartbeat with no report before it is an older build, which kept nothing.
    async fn forget_runs_of_legacy_worker(&self, state: &AppState, node_id: &str) {
        if lock(&self.reporters).get(node_id) == Some(&true) {
            return;
        }
        lock(&self.reporters).remove(node_id);
        lock(&self.returning).remove(node_id);
        self.requeue_lost_runs(state, node_id, &HashSet::new()).await;
    }

    /// why: a clone cut off by a drop is retried on return, unlike one the worker itself refused.
    pub(super) async fn lost_contact_with(&self, state: &AppState, node_id: &str, error: &str) -> bool {
        if !lock(&self.reporters).contains_key(node_id) {
            return false;
        }
        let offline = state
            .db
            .get_worker_node(node_id)
            .ok()
            .flatten()
            .is_some_and(|n| n.status == WorkerNodeStatus::Offline);
        offline
            || is_worker_offline_error(
                &self
                    .offline_if_unreachable(state, node_id, error.to_string())
                    .await,
            )
    }

    async fn handle_heartbeat(self: &Arc<Self>, state: &AppState, node_id: &str, hb: WorkerHeartbeat) {
        {
            let mut guard = self.connections.lock().await;
            if let Some(conn) = guard.get_mut(node_id) {
                conn.last_heartbeat_at = Instant::now();
            }
        }

        let prev = state.db.get_worker_node(node_id).ok().flatten();
        let prev_open = prev.as_ref().is_some_and(|p| {
            let (allowance, unseen) = self.pending_dispatch_counts(p);
            self.update_wait(p).is_none() && matches!(
                evaluate_worker_admission_inner(
                    p,
                    allowance,
                    unseen,
                    false,
                    default_fallback_caps(),
                ),
                Admission::Open { .. }
            )
        });
        let prev_active_slots = prev
            .as_ref()
            .map(|p| p.telemetry.active_slots)
            .unwrap_or(0);
        let prev_proto_mismatch = prev
            .as_ref()
            .is_some_and(|p| protocol_mismatch_version(p).is_some());
        let effective_status = match prev.as_ref().map(|n| n.status) {
            Some(WorkerNodeStatus::Draining) if hb.status != WorkerNodeStatus::Offline => {
                WorkerNodeStatus::Draining
            }
            _ => hb.status,
        };
        let normalized_caps = hb.normalized_capabilities();
        if normalized_caps.projects_root.is_some() {
            self.clear_checkout_endpoint_unsupported(node_id);
        }
        if !hb.node_id.trim().is_empty()
            && prev.as_ref().and_then(|p| p.worker_id.as_deref()) != Some(hb.node_id.trim())
        {
            let _ = state.db.set_worker_node_worker_id(node_id, &hb.node_id);
        }
        let now = Utc::now().to_rfc3339();
        let updated = state.db.update_worker_node_runtime(
            node_id,
            effective_status,
            Some(&normalized_caps),
            Some(&hb.telemetry),
            hb.synced_config_hash.as_deref().map(Some),
            hb.synced_config_at.as_deref().map(Some),
            Some(&now),
            Some(None),
        );

        if let Ok(Some(rec)) = updated {
            let hub_build = self_update::hub_build_info();
            let published = if let Some(mismatch) =
                self_update::classify_mismatch(&rec.capabilities, &hub_build)
            {
                self.reconcile_auto_update(state, &rec, &hub_build, mismatch)
                    .await
            } else {
                let removed = self
                    .update_trackers
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(node_id)
                    .is_some();
                if removed {
                    self.publish_views(state);
                    true
                } else {
                    false
                }
            };
            if !published {
                self.publish_views(state);
            }
            let dismissed_fallbacks = if rec.enabled
                && rec.status == WorkerNodeStatus::Online
                && protocol_mismatch_version(&rec).is_none()
            {
                super::node_routing::dismiss_pending_offline_fallbacks_for_node(state, node_id)
                    .await
            } else {
                0
            };
            let (allowance, unseen) = self.pending_dispatch_counts(&rec);
            let now_open = self.update_wait(&rec).is_none() && matches!(
                evaluate_worker_admission_inner(
                    &rec,
                    allowance,
                    unseen,
                    false,
                    default_fallback_caps(),
                ),
                Admission::Open { .. }
            );
            if now_open
                && (dismissed_fallbacks > 0
                    || !prev_open
                    || rec.telemetry.active_slots < prev_active_slots
                    || prev_proto_mismatch
                    || prev.as_ref().is_some_and(|p| p.status == WorkerNodeStatus::Offline))
            {
                let st = state.clone();
                tokio::spawn(async move {
                    ticket_manager::release_next_compute_queued(&st).await;
                    ticket_manager::release_next_cap_queued(&st).await;
                });
            }
        } else {
            self.publish_views(state);
        }
    }

    async fn pull_staged_media_file(
        &self,
        state: &AppState,
        node_id: &str,
        task_id: &str,
        worker_path: &str,
        expected_sha256: &str,
        dest: &Path,
    ) -> Result<(), String> {
        const MAX_PULL_MEDIA_BYTES: u64 = 512 * 1024 * 1024;
        let node = state
            .db
            .get_worker_node(node_id)?
            .ok_or_else(|| format!("Unknown worker node '{node_id}'"))?;
        let token = self.load_node_token(state, &node)?;
        let mut url = reqwest::Url::parse(&format!(
            "{}/worker/tasks/{task_id}/media",
            node.tailscale_url
        ))
        .map_err(|e| format!("Invalid worker media URL: {e}"))?;
        url.query_pairs_mut().append_pair("path", worker_path);

        let resp = self
            .http
            .get(url)
            .bearer_auth(&token)
            .timeout(Duration::from_secs(300))
            .send()
            .await
            .map_err(|e| format!("Failed to pull staged media from worker: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("Worker media pull returned HTTP {}", resp.status()));
        }

        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| format!("Failed to create artifact media directory: {e}"))?;
        }
        let mut out_file = tokio::fs::File::create(dest)
            .await
            .map_err(|e| format!("Failed to create staged media file: {e}"))?;

        let mut stream = resp.bytes_stream();
        let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
        let mut written: u64 = 0;

        while let Some(chunk_res) = stream.next().await {
            let chunk = match chunk_res {
                Ok(c) => c,
                Err(e) => {
                    drop(out_file);
                    let _ = tokio::fs::remove_file(dest).await;
                    return Err(format!("Error streaming media from worker: {e}"));
                }
            };
            written = written.saturating_add(chunk.len() as u64);
            if written > MAX_PULL_MEDIA_BYTES {
                drop(out_file);
                let _ = tokio::fs::remove_file(dest).await;
                return Err("Worker media file exceeds 512 MiB limit".to_string());
            }
            ctx.update(&chunk);
            if let Err(e) = out_file.write_all(&chunk).await {
                drop(out_file);
                let _ = tokio::fs::remove_file(dest).await;
                return Err(format!("Failed writing staged media file: {e}"));
            }
        }
        if let Err(e) = out_file.flush().await {
            drop(out_file);
            let _ = tokio::fs::remove_file(dest).await;
            return Err(format!("Failed flushing staged media file: {e}"));
        }
        drop(out_file);

        let digest = ctx.finish();
        let mut actual_sha = String::with_capacity(digest.as_ref().len() * 2);
        for b in digest.as_ref() {
            use std::fmt::Write;
            let _ = write!(&mut actual_sha, "{b:02x}");
        }
        if !actual_sha.eq_ignore_ascii_case(expected_sha256.trim()) {
            let _ = tokio::fs::remove_file(dest).await;
            return Err(format!(
                "SHA-256 mismatch for staged media '{worker_path}': expected {expected_sha256}, got {actual_sha}"
            ));
        }
        Ok(())
    }

    /// why: a restarted hub has only the hash, so the first call of each waiting turn restores it.
    async fn restore_session_token(
        &self,
        state: &AppState,
        node_id: &str,
        token: &str,
    ) -> Option<SessionTokenInfo> {
        let hash = session_token_hash(token);
        // why: held throughout, as a turn leaves this list before its tokens are revoked.
        let runs = self.active_runs.lock().await;
        let (task_id, run) = runs.iter().find(|(_, run)| {
            run.node_id == node_id && run.token_hash.as_deref() == Some(hash.as_str())
        })?;
        let row = store::get_remote_run(&state.db, task_id, &run.run_id).ok()??;
        if !store::is_run_awaited(&state.db, &row).ok()? {
            return None;
        }
        let task = store::get_task(&state.db, task_id).ok()??;
        let project = match task.project_id.as_deref().filter(|id| !id.trim().is_empty()) {
            Some(id) => state.db.get_project(id).ok()?,
            None => None,
        };
        let info = SessionTokenInfo {
            token: token.trim().to_string(),
            chat_id: task.id.clone(),
            provider_id: task.agent_id.clone(),
            workspace_dir: remote_session_cwd(&task, project.as_ref()),
        };
        state.session_tokens.restore(info.clone());
        Some(info)
    }

    #[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
    async fn handle_tunneled_mcp_request(
        &self,
        state: AppState,
        node_id: String,
        req_id: String,
        method: String,
        path_and_query: String,
        bearer_token: String,
        body: String,
        staged_files: Vec<StagedMediaFile>,
    ) {
        let known = match state.session_tokens.lookup(&bearer_token) {
            Some(info) => Some(info),
            None => self.restore_session_token(&state, &node_id, &bearer_token).await,
        };
        let Some(token_info) = known else {
            let _ = self
                .send_frame(
                    &node_id,
                    HubToWorkerFrame::McpHttpResponse {
                        req_id,
                        status: StatusCode::UNAUTHORIZED.as_u16(),
                        headers: json_content_type_headers(),
                        body: serde_json::json!({ "error": "Unauthorized: invalid session token" })
                            .to_string(),
                    },
                )
                .await;
            return;
        };

        let rewritten_body = if staged_files.is_empty() {
            body
        } else {
            let mut replacements = HashMap::new();
            for file in staged_files {
                let sanitized = sanitize_staged_filename(&file.filename);
                let dest = state
                    .db
                    .artifact_media_dir
                    .join(format!("worker-{}-{sanitized}", Uuid::new_v4()));
                if !file.content_b64.trim().is_empty() {
                    if let Ok(bytes) = B64_STANDARD.decode(file.content_b64.trim()) {
                        if std::fs::write(&dest, bytes).is_ok() {
                            replacements
                                .insert(file.worker_path, dest.to_string_lossy().to_string());
                        }
                    }
                } else if let Some(expected_sha) =
                    file.sha256.as_deref().filter(|s| !s.trim().is_empty())
                {
                    let pull_task_id = file.task_id.as_deref().unwrap_or(&token_info.chat_id);
                    if let Err(err) = self
                        .pull_staged_media_file(
                            &state,
                            &node_id,
                            pull_task_id,
                            &file.worker_path,
                            expected_sha,
                            &dest,
                        )
                        .await
                    {
                        let _ = self
                            .send_frame(
                                &node_id,
                                HubToWorkerFrame::McpHttpResponse {
                                    req_id,
                                    status: StatusCode::BAD_GATEWAY.as_u16(),
                                    headers: json_content_type_headers(),
                                    body: serde_json::json!({ "error": err }).to_string(),
                                },
                            )
                            .await;
                        return;
                    }
                    replacements.insert(file.worker_path, dest.to_string_lossy().to_string());
                }
            }
            rewrite_json_paths(&body, &replacements)
        };

        let (path, query) = match path_and_query.split_once('?') {
            Some((p, q)) => (p, q),
            None => (path_and_query.as_str(), ""),
        };
        let is_external_relay = path.starts_with("/mcp/external/");
        if !is_external_relay && !method.eq_ignore_ascii_case("POST") {
            let _ = self
                .send_frame(
                    &node_id,
                    HubToWorkerFrame::McpHttpResponse {
                        req_id,
                        status: StatusCode::METHOD_NOT_ALLOWED.as_u16(),
                        headers: json_content_type_headers(),
                        body: serde_json::json!({ "error": "Method not allowed" }).to_string(),
                    },
                )
                .await;
            return;
        }

        let auth = AuthContext::AgentSession(token_info);
        let call = McpCall {
            path: path.to_string(),
            role: parse_query_param(query, "role"),
            method: axum::http::Method::from_bytes(method.as_bytes())
                .unwrap_or(axum::http::Method::POST),
            auth,
            body: Bytes::from(rewritten_body),
        };
        let Some(resp) = state.server.tunnel_mcp(call).await else {
            let _ = self
                .send_frame(
                    &node_id,
                    HubToWorkerFrame::McpHttpResponse {
                        req_id,
                        status: StatusCode::NOT_FOUND.as_u16(),
                        headers: json_content_type_headers(),
                        body: serde_json::json!({ "error": format!("Unknown MCP path: {path}") })
                            .to_string(),
                    },
                )
                .await;
            return;
        };

        let status = resp.status().as_u16();
        let mut headers = HashMap::new();
        for (name, val) in resp.headers() {
            if let Ok(v) = val.to_str() {
                headers.insert(name.as_str().to_ascii_lowercase(), v.to_string());
            }
        }
        let body_bytes = to_bytes(resp.into_body(), MAX_TUNNELED_MCP_BODY_BYTES)
            .await
            .unwrap_or_default();
        let body_text = String::from_utf8_lossy(&body_bytes).to_string();
        let _ = self
            .send_frame(
                &node_id,
                HubToWorkerFrame::McpHttpResponse {
                    req_id,
                    status,
                    headers,
                    body: body_text,
                },
            )
            .await;
    }

    async fn send_frame(&self, node_id: &str, frame: HubToWorkerFrame) -> Result<(), String> {
        let tx = {
            let guard = self.connections.lock().await;
            guard
                .get(node_id)
                .filter(|c| c.connected)
                .map(|c| c.tx.clone())
        };
        let Some(tx) = tx else {
            return Err("Worker is not connected".to_string());
        };
        tx.send(frame)
            .map_err(|_| "Worker connection channel closed".to_string())
    }

    #[cfg(test)]
    pub fn build_hub_config_bundle(
        state: &AppState,
        include_mcp_secrets: bool,
    ) -> Result<WorkerConfigSyncBundle, String> {
        Self::build_hub_config_bundle_with_options(state, include_mcp_secrets, None, false)
    }

    #[cfg(test)]
    pub fn build_hub_config_bundle_for_worker(
        state: &AppState,
        include_mcp_secrets: bool,
        worker_os: Option<&str>,
    ) -> Result<WorkerConfigSyncBundle, String> {
        Self::build_hub_config_bundle_with_options(state, include_mcp_secrets, worker_os, false)
    }

    pub fn build_hub_config_bundle_for_node(
        state: &AppState,
        include_mcp_secrets: bool,
        node: &WorkerNodeRecord,
    ) -> Result<WorkerConfigSyncBundle, String> {
        let include_git_credentials = node.auto_sync_configs
            && crate::worker::github_tokens::is_safe_worker_credential_url(&node.tailscale_url);
        Self::build_hub_config_bundle_with_options(
            state,
            include_mcp_secrets,
            node.capabilities.os.as_deref(),
            include_git_credentials,
        )
    }

    fn build_hub_config_bundle_with_options(
        state: &AppState,
        include_mcp_secrets: bool,
        worker_os: Option<&str>,
        include_git_credentials: bool,
    ) -> Result<WorkerConfigSyncBundle, String> {
        let mcp_servers = state.mcp.list();
        let mcp_secrets = if include_mcp_secrets {
            state.mcp.secrets().export_prefix(MCP_SECRET_PREFIX)?
        } else {
            BTreeMap::new()
        };
        let agents = state.agents.list();
        let app_settings = state.db.get_settings().unwrap_or_default();
        let mut settings = WorkerSyncedSettings::from_app_settings(&app_settings);
        if is_cross_os(worker_os) {
            settings.claude_cli_path.clear();
            settings.antigravity_cli_path.clear();
        }
        let git_credentials = if include_git_credentials {
            crate::worker::github_tokens::collect_worker_git_credentials(&state.data_dir)?
        } else {
            std::collections::BTreeMap::new()
        };
        let config_hash = compute_config_hash(
            &mcp_servers,
            &mcp_secrets,
            &git_credentials,
            &agents,
            &settings,
        );
        Ok(WorkerConfigSyncBundle {
            config_hash,
            synced_at: Utc::now().to_rfc3339(),
            mcp_servers,
            mcp_secrets,
            git_credentials,
            agents,
            settings,
        })
    }

    pub fn hub_config_hash_for_node(state: &AppState, node: &WorkerNodeRecord) -> String {
        Self::build_hub_config_bundle_for_node(state, true, node)
            .map(|b| b.config_hash)
            .unwrap_or_default()
    }

    pub fn view_for_record(&self, state: &AppState, rec: WorkerNodeRecord) -> WorkerNodeView {
        let hub_hash = Self::hub_config_hash_for_node(state, &rec);
        let hub_hash_opt = (!hub_hash.is_empty()).then_some(hub_hash);
        self.view_for_record_with_hash(rec, hub_hash_opt)
    }

    fn view_for_record_with_hash(
        &self,
        mut rec: WorkerNodeRecord,
        hub_hash_opt: Option<String>,
    ) -> WorkerNodeView {
        rec.telemetry.running_execs = rec
            .telemetry
            .running_execs
            .max(self.active_exec_count(&rec.id));
        let update_status = self
            .update_trackers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&rec.id)
            .map(NodeUpdateTracker::to_status)
            .unwrap_or_default();
        let catch_up = self.catch_up_for(&rec.id);
        WorkerNodeView {
            catch_up,
            ..WorkerNodeView::from_record_with_update(rec, hub_hash_opt, update_status)
        }
    }

    pub(super) fn track_remote_exec(&self, state: &AppState, node_id: &str) -> RemoteExecGuard {
        let became_busy = {
            let mut counts = self.active_execs.lock().unwrap_or_else(|e| e.into_inner());
            let entry = counts.entry(node_id.to_string()).or_default();
            *entry += 1;
            *entry == 1
        };
        if became_busy {
            self.publish_views(state);
        }
        RemoteExecGuard {
            counts: self.active_execs.clone(),
            node_id: node_id.to_string(),
            state: state.clone(),
        }
    }

    fn active_exec_count(&self, node_id: &str) -> u32 {
        self.active_execs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(node_id)
            .copied()
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0)
    }

    pub fn list_views(&self, state: &AppState) -> Result<Vec<WorkerNodeView>, String> {
        let records = state.db.list_worker_nodes()?;
        Ok(records
            .into_iter()
            .filter(|r| r.moved_to_hub.is_none())
            .map(|r| {
                let hash = Self::hub_config_hash_for_node(state, &r);
                let hash_opt = (!hash.is_empty()).then_some(hash);
                self.view_for_record_with_hash(r, hash_opt)
            })
            .collect())
    }

    pub fn lookup_worker_for_terminal(
        &self,
        state: &AppState,
        id_or_name: &str,
    ) -> Result<(String, String, WorkerNodeView), String> {
        let needle = id_or_name.trim();
        if needle.is_empty() {
            return Err("Worker identifier is required.".to_string());
        }
        let nodes = state.db.list_worker_nodes()?;
        let rec = nodes
            .iter()
            .find(|n| n.id == needle)
            .or_else(|| nodes.iter().find(|n| n.name.eq_ignore_ascii_case(needle)))
            .cloned()
            .ok_or_else(|| format!("Worker '{needle}' not found."))?;
        let token = state
            .mcp
            .secrets()
            .get(&rec.token_secret_key)?
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .ok_or_else(|| format!("Missing pairing token for worker '{}'.", rec.name))?;
        let url = rec.tailscale_url.clone();
        let view = self.view_for_record(state, rec);
        Ok((url, token, view))
    }

    pub fn publish_views(&self, state: &AppState) {
        if !state.server.owns_workers() {
            return;
        }
        if let Ok(views) = self.list_views(state) {
            state.events.publish(ServerEvent::WorkersUpdated(views));
        }
        if let Ok(roster) = self.roster(state) {
            state.events.publish(ServerEvent::HubWorkersUpdated(roster));
        }
    }

    pub fn roster(&self, state: &AppState) -> Result<roger_protocol::HubWorkersResponse, String> {
        let workers = state
            .db
            .list_worker_nodes()?
            .into_iter()
            .filter(|rec| rec.moved_to_hub.is_none())
            .map(|rec| roger_protocol::HubWorkerView {
                status: match rec.status {
                    WorkerNodeStatus::Online => roger_protocol::WorkerNodeStatus::Online,
                    WorkerNodeStatus::Degraded => roger_protocol::WorkerNodeStatus::Degraded,
                    WorkerNodeStatus::Draining => roger_protocol::WorkerNodeStatus::Draining,
                    WorkerNodeStatus::Offline => roger_protocol::WorkerNodeStatus::Offline,
                },
                max_slots: effective_max_slots(&rec),
                active_slots: u32::try_from(rec.telemetry.active_slots).unwrap_or(u32::MAX),
                providers: rec
                    .capabilities
                    .agents
                    .iter()
                    .filter(|agent| agent.available)
                    .map(|agent| agent.id.clone())
                    .collect(),
                id: rec.id,
                name: rec.name,
                enabled: rec.enabled,
                no_project_work: rec.no_project_work,
                last_seen_at: rec.last_seen_at,
            })
            .collect();
        Ok(roger_protocol::HubWorkersResponse {
            hub_name: state
                .server
                .machine_name()
                .ok_or("Roger is still starting")?,
            reachable: true,
            as_of: Some(chrono::Utc::now().to_rfc3339()),
            workers,
            held: Vec::new(),
        })
    }

    pub(crate) fn classify_capabilities_mismatch(
        &self,
        capabilities: &WorkerCapabilities,
    ) -> Option<WorkerMismatchKind> {
        let hub_build = self_update::hub_build_info();
        self_update::classify_mismatch(capabilities, &hub_build)
    }

    pub async fn probe_node(
        &self,
        base_url: &str,
        token: &str,
    ) -> Result<WorkerProbeResponse, String> {
        let url = format!("{}/worker/probe", base_url.trim_end_matches('/'));
        let resp = self
            .http
            .get(&url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| format!("Failed to reach worker probe endpoint: {e}"))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("Worker probe failed ({status}): {text}"));
        }
        resp.json::<WorkerProbeResponse>()
            .await
            .map_err(|e| format!("Invalid worker probe response: {e}"))
    }

    pub async fn pair_node(
        self: &Arc<Self>,
        state: &AppState,
        req: WorkerPairReq,
    ) -> Result<WorkerNodeView, String> {
        if let Some(err) = state.server.worker_ownership_error() {
            return Err(err);
        }
        let name = req.name.trim().to_string();
        if name.is_empty() {
            return Err("Worker name is required".to_string());
        }
        let token = req.pairing_token.trim().to_string();
        if token.is_empty() {
            return Err("Pairing token is required".to_string());
        }
        let normalized_url = normalize_tailscale_url(&req.tailscale_url)?;
        let probe = self.probe_node(&normalized_url, &token).await?;

        let node_id = format!("node_{}", Uuid::new_v4().simple());
        let secret_key = worker_token_secret_key(&node_id);
        state.mcp.secrets().set(&secret_key, &token)?;

        let mut normalized_caps = probe.normalized_capabilities();
        if let Some(root) = req
            .projects_root
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let root_url = format!(
                "{}/worker/projects-root",
                normalized_url.trim_end_matches('/')
            );
            let root_req = WorkerSetProjectsRootReq {
                projects_root: root.to_string(),
            };
            match self
                .http
                .put(&root_url)
                .bearer_auth(&token)
                .json(&root_req)
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    if let Ok(parsed) = resp.json::<serde_json::Value>().await {
                        if let Some(resolved) = parsed
                            .get("projects_root")
                            .and_then(|v| v.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            normalized_caps.projects_root = Some(resolved.to_string());
                        }
                    }
                }
                Ok(resp) if resp.status() == reqwest::StatusCode::NOT_FOUND => {}
                Ok(resp) => {
                    let status = resp.status();
                    let body = resp.text().await.unwrap_or_default();
                    let _ = state.mcp.secrets().remove(&secret_key);
                    return Err(format!(
                        "Failed to set worker projects folder ({status}): {body}"
                    ));
                }
                Err(err) => {
                    let _ = state.mcp.secrets().remove(&secret_key);
                    return Err(format!("Failed to set worker projects folder: {err}"));
                }
            }
        }
        let no_project_work = req
            .no_project_work
            .unwrap_or_else(|| defaults_to_no_project_work(&probe.telemetry));
        let now = Utc::now().to_rfc3339();
        let rec = WorkerNodeRecord {
            id: node_id.clone(),
            worker_id: (!probe.node_id.trim().is_empty()).then_some(probe.node_id.clone()),
            moved_to_hub: None,
            name,
            tailscale_url: normalized_url,
            token_secret_key: secret_key.clone(),
            enabled: true,
            no_project_work,
            auto_sync_configs: req.auto_sync_configs,
            routing_priority: req.routing_priority.unwrap_or(100),
            max_slots_override: req.max_slots_override.map(|v| v.clamp(1, 32)),
            status: WorkerNodeStatus::Online,
            capabilities: normalized_caps,
            telemetry: probe.telemetry,
            synced_config_hash: probe.synced_config_hash,
            synced_config_at: probe.synced_config_at,
            last_seen_at: Some(now.clone()),
            last_error: None,
            created_at: now.clone(),
            updated_at: now,
        };
        if let Err(err) = state.db.insert_worker_node(&rec) {
            let _ = state.mcp.secrets().remove(&secret_key);
            return Err(err);
        }

        if req.auto_sync_configs {
            let _ = self.sync_config_to_node(state, &node_id, true).await;
        }
        self.ensure_connection(state.clone(), node_id.clone()).await;
        self.publish_views(state);

        let updated = state
            .db
            .get_worker_node(&node_id)?
            .unwrap_or(rec);
        super::node_routing::spawn_stack_routing_evaluation(
            state.clone(),
            format!("pair:{}", updated.name),
        );
        Ok(self.view_for_record(state, updated))
    }

    pub async fn adopt_node(
        self: &Arc<Self>,
        state: &AppState,
        hub_machine_id: &str,
        req: WorkerAdoptReq,
    ) -> Result<AdoptReply, String> {
        if let Some(err) = state.server.worker_ownership_error() {
            return Err(err);
        }
        let token = req.pairing_token.trim().to_string();
        if token.is_empty() {
            return Err("Pairing token is required".to_string());
        }
        let normalized_url = normalize_tailscale_url(&req.tailscale_url)?;
        let hub_id = hub_machine_id.trim();

        let mut worker_id = req
            .worker_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        if worker_id.as_deref().is_some_and(|id| !hub_id.is_empty() && id == hub_id) {
            return Ok(AdoptReply {
                worker: roger_protocol::WorkerNodeView::default(),
                already_registered: true,
            });
        }

        let probe = self.probe_node(&normalized_url, &token).await.ok();
        if worker_id.is_none() {
            if let Some(ref probed) = probe {
                let id = probed.node_id.trim();
                if !id.is_empty() {
                    worker_id = Some(id.to_string());
                }
            }
        }
        if worker_id.as_deref().is_some_and(|id| !hub_id.is_empty() && id == hub_id) {
            return Ok(AdoptReply {
                worker: roger_protocol::WorkerNodeView::default(),
                already_registered: true,
            });
        }

        let owned: Vec<WorkerNodeRecord> = state
            .db
            .list_worker_nodes()?
            .into_iter()
            .filter(|n| n.moved_to_hub.is_none())
            .collect();

        let existing = worker_id
            .as_deref()
            .and_then(|wid| {
                owned
                    .iter()
                    .find(|n| n.worker_id.as_deref().map(str::trim) == Some(wid))
            })
            .or_else(|| {
                owned.iter().find(|n| {
                    normalize_tailscale_url(&n.tailscale_url)
                        .unwrap_or_else(|_| n.tailscale_url.trim().trim_end_matches('/').to_string())
                        == normalized_url
                })
            })
            .cloned();

        if let Some(mut existing) = existing {
            if existing.worker_id.is_none() {
                if let Some(ref wid) = worker_id {
                    let _ = state.db.set_worker_node_worker_id(&existing.id, wid);
                    existing.worker_id = Some(wid.clone());
                }
            }
            let view = self.view_for_record(state, existing);
            let proto_view: roger_protocol::WorkerNodeView = serde_json::to_value(&view)
                .and_then(serde_json::from_value)
                .map_err(|e| format!("Convert worker view: {e}"))?;
            return Ok(AdoptReply {
                worker: proto_view,
                already_registered: true,
            });
        }

        let name = {
            let trimmed = req.name.trim();
            if trimmed.is_empty() {
                normalized_url.clone()
            } else {
                trimmed.to_string()
            }
        };
        let node_id = format!("node_{}", Uuid::new_v4().simple());
        let secret_key = worker_token_secret_key(&node_id);
        state.mcp.secrets().set(&secret_key, &token)?;

        let now = Utc::now().to_rfc3339();
        let (status, mut capabilities, telemetry, synced_config_hash, synced_config_at, last_seen_at) =
            if let Some(probed) = probe {
                (
                    WorkerNodeStatus::Online,
                    probed.normalized_capabilities(),
                    probed.telemetry,
                    probed.synced_config_hash,
                    probed.synced_config_at,
                    Some(now.clone()),
                )
            } else {
                (
                    WorkerNodeStatus::Offline,
                    WorkerCapabilities::default(),
                    WorkerTelemetry::default(),
                    None,
                    None,
                    None,
                )
            };
        if capabilities.projects_root.is_none() {
            capabilities.projects_root = req
                .projects_root
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }

        let rec = WorkerNodeRecord {
            id: node_id.clone(),
            worker_id,
            moved_to_hub: None,
            name,
            tailscale_url: normalized_url,
            token_secret_key: secret_key.clone(),
            enabled: req.enabled,
            no_project_work: req.no_project_work,
            auto_sync_configs: req.auto_sync_configs,
            routing_priority: req.routing_priority.unwrap_or(100),
            max_slots_override: req.max_slots_override.map(|v| v.clamp(1, 32)),
            status,
            capabilities,
            telemetry,
            synced_config_hash,
            synced_config_at,
            last_seen_at,
            last_error: None,
            created_at: now.clone(),
            updated_at: now,
        };
        if let Err(err) = state.db.insert_worker_node(&rec) {
            let _ = state.mcp.secrets().remove(&secret_key);
            return Err(err);
        }
        if rec.enabled {
            self.ensure_connection(state.clone(), node_id.clone()).await;
        }
        self.publish_views(state);
        let saved = state.db.get_worker_node(&node_id)?.unwrap_or(rec);
        let view = self.view_for_record(state, saved);
        let proto_view: roger_protocol::WorkerNodeView = serde_json::to_value(&view)
            .and_then(serde_json::from_value)
            .map_err(|e| format!("Convert worker view: {e}"))?;
        Ok(AdoptReply {
            worker: proto_view,
            already_registered: false,
        })
    }

    pub(crate) async fn update_existing_node_verified(
        self: &Arc<Self>,
        state: &AppState,
        node_id: &str,
        name: &str,
        url: &str,
        token: &str,
        auto_sync_configs: bool,
    ) -> Result<WorkerNodeView, String> {
        if let Some(err) = state.server.worker_ownership_error() {
            return Err(err);
        }
        let probe = self.probe_node(url, token).await?;
        let _ = state.db.set_worker_node_worker_id(node_id, &probe.node_id);
        self.update_node_token(state, node_id, token).await?;
        let updated = state
            .db
            .update_worker_node(
                node_id,
                &PatchWorkerReq {
                    name: Some(name.to_string()),
                    enabled: Some(true),
                    auto_sync_configs: Some(auto_sync_configs),
                    ..Default::default()
                },
            )?
            .ok_or_else(|| format!("Worker '{node_id}' not found"))?;

        let normalized_caps = probe.normalized_capabilities();
        let now = Utc::now().to_rfc3339();
        let next_status = if updated.status == WorkerNodeStatus::Draining {
            WorkerNodeStatus::Draining
        } else {
            WorkerNodeStatus::Online
        };
        let _ = state.db.update_worker_node_runtime(
            node_id,
            next_status,
            Some(&normalized_caps),
            Some(&probe.telemetry),
            probe.synced_config_hash.as_deref().map(Some),
            probe.synced_config_at.as_deref().map(Some),
            Some(&now),
            Some(None),
        );

        self.disconnect_node(node_id).await;
        if auto_sync_configs {
            let _ = self.sync_config_to_node(state, node_id, true).await;
        }
        self.ensure_connection(state.clone(), node_id.to_string())
            .await;
        self.publish_views(state);

        let refreshed = state.db.get_worker_node(node_id)?.unwrap_or(updated);
        super::node_routing::spawn_stack_routing_evaluation(
            state.clone(),
            format!("pair:{}", refreshed.name),
        );
        Ok(self.view_for_record(state, refreshed))
    }

    pub async fn test_node(&self, state: &AppState, node_id: &str) -> Result<WorkerNodeView, String> {
        let node = state
            .db
            .get_worker_node(node_id)?
            .ok_or_else(|| format!("Worker '{node_id}' not found"))?;
        let token = self.load_node_token(state, &node)?;
        match self.probe_node(&node.tailscale_url, &token).await {
            Ok(probe) => {
                let _ = state.db.set_worker_node_worker_id(node_id, &probe.node_id);
                let normalized_caps = probe.normalized_capabilities();
                let now = Utc::now().to_rfc3339();
                let next_status = if node.status == WorkerNodeStatus::Draining {
                    WorkerNodeStatus::Draining
                } else {
                    WorkerNodeStatus::Online
                };
                let updated = state
                    .db
                    .update_worker_node_runtime(
                        node_id,
                        next_status,
                        Some(&normalized_caps),
                        Some(&probe.telemetry),
                        probe.synced_config_hash.as_deref().map(Some),
                        probe.synced_config_at.as_deref().map(Some),
                        Some(&now),
                        Some(None),
                    )?
                    .unwrap_or(node);
                self.publish_views(state);
                Ok(self.view_for_record(state, updated))
            }
            Err(err) => {
                let updated = state.db.update_worker_node_runtime(
                    node_id,
                    WorkerNodeStatus::Offline,
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(Some(&err)),
                );
                self.publish_views(state);
                // why: a machine that is asleep or off is a test result, not a hub failure.
                if is_sync_transport_error(&err) {
                    return Ok(self.view_for_record(state, updated?.unwrap_or(node)));
                }
                Err(err)
            }
        }
    }

    fn retry_backoff_for_attempt(&self, attempts: u32) -> Duration {
        let shift = attempts.saturating_sub(1).min(10);
        let factor = 1u32 << shift;
        self.retry_base_backoff
            .saturating_mul(factor)
            .min(UPDATE_RETRY_MAX_BACKOFF)
    }

    fn mark_tracker_failed(
        &self,
        tracker: &mut NodeUpdateTracker,
        err: String,
        schedule_retry: bool,
    ) {
        tracker.state = WorkerUpdateState::Failed;
        tracker.error = Some(err);
        tracker.restarting_since = None;
        tracker.saw_disconnect_while_restarting = false;
        tracker.updated_at = Utc::now().to_rfc3339();
        if schedule_retry {
            tracker.attempts = tracker.attempts.saturating_add(1);
            if tracker.attempts < UPDATE_MAX_AUTO_ATTEMPTS {
                let delay = self.retry_backoff_for_attempt(tracker.attempts);
                tracker.next_retry_at = Some(Instant::now() + delay);
                let chrono_delay = chrono::Duration::from_std(delay)
                    .unwrap_or_else(|_| chrono::Duration::seconds(300));
                tracker.next_retry_at_iso = Some((Utc::now() + chrono_delay).to_rfc3339());
            } else {
                tracker.next_retry_at = None;
                tracker.next_retry_at_iso = None;
            }
        } else {
            tracker.attempts = UPDATE_MAX_AUTO_ATTEMPTS;
            tracker.next_retry_at = None;
            tracker.next_retry_at_iso = None;
        }
    }

    fn record_update_failure(
        &self,
        state: &AppState,
        node_id: &str,
        target_build: Option<&str>,
        err: String,
        schedule_retry: bool,
    ) {
        {
            let mut guard = self
                .update_trackers
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let (tracker, _) = ensure_tracker_for_build(&mut guard, node_id, target_build);
            self.mark_tracker_failed(tracker, err, schedule_retry);
        }
        self.publish_views(state);
        state.compute.notify_change();
    }

    fn record_git_already_up_to_date(
        &self,
        state: &AppState,
        node_id: &str,
        target_build: Option<&str>,
        note: String,
    ) {
        {
            let mut guard = self
                .update_trackers
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let (tracker, _) = ensure_tracker_for_build(&mut guard, node_id, target_build);
            tracker.queued_by_user = false;
            tracker.state = WorkerUpdateState::Idle;
            tracker.target_build_id = target_build.map(str::to_string);
            tracker.error = Some(note);
            tracker.attempts = 0;
            tracker.next_retry_at = None;
            tracker.next_retry_at_iso = None;
            tracker.restarting_since = None;
            tracker.saw_disconnect_while_restarting = false;
            tracker.git_up_to_date = true;
            tracker.updated_at = Utc::now().to_rfc3339();
        }
        self.publish_views(state);
    }

    fn record_permanent_unsupported(
        &self,
        state: &AppState,
        node_id: &str,
        target_build: Option<&str>,
        err: String,
    ) {
        {
            let mut guard = self
                .update_trackers
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let (tracker, _) = ensure_tracker_for_build(&mut guard, node_id, target_build);
            tracker.state = WorkerUpdateState::Unsupported;
            tracker.permanent_unsupported = true;
            tracker.error = Some(err);
            tracker.next_retry_at = None;
            tracker.next_retry_at_iso = None;
            tracker.restarting_since = None;
            tracker.saw_disconnect_while_restarting = false;
            tracker.updated_at = Utc::now().to_rfc3339();
        }
        self.publish_views(state);
        state.compute.notify_change();
    }

    fn record_waiting_for_idle(
        &self,
        state: &AppState,
        node_id: &str,
        target_build: Option<&str>,
        auto_sync_configs: bool,
    ) {
        {
            let mut guard = self
                .update_trackers
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let (tracker, _) = ensure_tracker_for_build(&mut guard, node_id, target_build);
            let wait = auto_sync_configs || tracker.queued_by_user;
            tracker.state = if wait {
                WorkerUpdateState::WaitingForIdle
            } else {
                WorkerUpdateState::Idle
            };
            tracker.error = None;
            tracker.busy_conflicts = 0;
            tracker.next_retry_at = None;
            tracker.next_retry_at_iso = None;
            tracker.restarting_since = None;
            tracker.saw_disconnect_while_restarting = false;
            tracker.updated_at = Utc::now().to_rfc3339();
        }
        self.publish_views(state);
    }

    fn record_busy_conflict(
        &self,
        state: &AppState,
        node_id: &str,
        target_build: Option<&str>,
        auto_sync_configs: bool,
    ) {
        {
            let mut guard = self
                .update_trackers
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let (tracker, _) = ensure_tracker_for_build(&mut guard, node_id, target_build);
            let wait = auto_sync_configs || tracker.queued_by_user;
            tracker.state = if wait {
                WorkerUpdateState::WaitingForIdle
            } else {
                WorkerUpdateState::Idle
            };
            tracker.error = None;
            if wait {
                tracker.busy_conflicts = tracker.busy_conflicts.saturating_add(1);
                let delay = self.retry_backoff_for_attempt(tracker.busy_conflicts);
                tracker.next_retry_at = Some(Instant::now() + delay);
                let chrono_delay = chrono::Duration::from_std(delay)
                    .unwrap_or_else(|_| chrono::Duration::seconds(15));
                tracker.next_retry_at_iso = Some((Utc::now() + chrono_delay).to_rfc3339());
            } else {
                tracker.busy_conflicts = 0;
                tracker.next_retry_at = None;
                tracker.next_retry_at_iso = None;
            }
            tracker.restarting_since = None;
            tracker.saw_disconnect_while_restarting = false;
            tracker.updated_at = Utc::now().to_rfc3339();
        }
        self.publish_views(state);
    }

    fn on_worker_reconnected(&self, state: &AppState, node_id: &str) {
        let changed = {
            let mut guard = self
                .update_trackers
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(tracker) = guard.get_mut(node_id) {
                if matches!(
                    tracker.state,
                    WorkerUpdateState::Failed
                        | WorkerUpdateState::WaitingForIdle
                        | WorkerUpdateState::Unsupported
                ) {
                    let target = tracker.target_build_id.clone();
                    tracker.reset_for_build(target);
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if changed {
            self.publish_views(state);
        }
    }

    fn check_restarting_timeouts(&self, state: &AppState) {
        let mut any_changed = false;
        {
            let mut guard = self
                .update_trackers
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for tracker in guard.values_mut() {
                if tracker.state == WorkerUpdateState::Restarting
                    && tracker
                        .restarting_since
                        .is_some_and(|t| t.elapsed() >= self.restart_confirm_timeout)
                {
                    let err = if tracker.saw_disconnect_while_restarting {
                        "Worker disconnected to restart and did not reconnect with the new build."
                            .to_string()
                    } else {
                        "Worker did not confirm the new build after restarting.".to_string()
                    };
                    self.mark_tracker_failed(tracker, err, true);
                    any_changed = true;
                }
            }
        }
        if any_changed {
            self.publish_views(state);
            state.compute.notify_change();
        }
    }

    async fn reconcile_auto_update(
        self: &Arc<Self>,
        state: &AppState,
        rec: &WorkerNodeRecord,
        hub_build: &WorkerHubBuildInfo,
        mismatch: WorkerMismatchKind,
    ) -> bool {
        let plan = self_update::plan_worker_update(&rec.capabilities, hub_build);
        let target_build = plan.as_ref().map(self_update::WorkerUpdatePlan::target_id);
        let is_busy = self.is_busy(rec).await;

        enum Action {
            None { publish: bool },
            SpawnUpdate,
        }

        let action = {
            let mut guard = self
                .update_trackers
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let (tracker, mut changed) =
                ensure_tracker_for_build(&mut guard, &rec.id, target_build);

            if tracker.state == WorkerUpdateState::Restarting {
                let timed_out = tracker
                    .restarting_since
                    .is_some_and(|t| t.elapsed() >= self.restart_confirm_timeout);
                if tracker.saw_disconnect_while_restarting || timed_out {
                    let err = if tracker.saw_disconnect_while_restarting {
                        "Worker restarted but is still running the previous build.".to_string()
                    } else {
                        "Worker did not confirm the new build after restarting.".to_string()
                    };
                    self.mark_tracker_failed(tracker, err, true);
                    changed = true;
                }
                Action::None { publish: changed }
            } else if matches!(
                tracker.state,
                WorkerUpdateState::Uploading | WorkerUpdateState::Building
            ) || tracker.git_up_to_date
            {
                Action::None { publish: changed }
            } else if mismatch.is_protected_manual_build() {
                if tracker.state != WorkerUpdateState::Idle
                    || tracker.error.is_some()
                    || tracker.next_retry_at.is_some()
                {
                    tracker.reset_for_build(target_build.map(str::to_string));
                    changed = true;
                }
                Action::None { publish: changed }
            } else if plan.is_none() {
                let reason = unsupported_reason(&rec.capabilities, hub_build);
                if tracker.state != WorkerUpdateState::Unsupported
                    || tracker.error.as_deref() != Some(reason.as_str())
                {
                    tracker.state = WorkerUpdateState::Unsupported;
                    tracker.error = Some(reason);
                    tracker.next_retry_at = None;
                    tracker.next_retry_at_iso = None;
                    tracker.restarting_since = None;
                    tracker.saw_disconnect_while_restarting = false;
                    tracker.updated_at = Utc::now().to_rfc3339();
                    changed = true;
                }
                Action::None { publish: changed }
            } else if tracker.permanent_unsupported {
                if tracker.state != WorkerUpdateState::Unsupported {
                    tracker.state = WorkerUpdateState::Unsupported;
                    tracker.updated_at = Utc::now().to_rfc3339();
                    changed = true;
                }
                Action::None { publish: changed }
            } else if !tracker.queued_by_user
                && (!rec.auto_sync_configs || self.updates_held.load(Ordering::SeqCst))
            {
                if tracker.state == WorkerUpdateState::WaitingForIdle {
                    tracker.state = WorkerUpdateState::Idle;
                    tracker.error = None;
                    tracker.updated_at = Utc::now().to_rfc3339();
                    changed = true;
                }
                Action::None { publish: changed }
            } else if is_busy {
                let backoff_ready = tracker.state == WorkerUpdateState::Failed
                    && tracker.attempts < UPDATE_MAX_AUTO_ATTEMPTS
                    && tracker.next_retry_at.is_none_or(|t| Instant::now() >= t);
                if tracker.state == WorkerUpdateState::Idle || backoff_ready {
                    tracker.state = WorkerUpdateState::WaitingForIdle;
                    tracker.error = None;
                    tracker.next_retry_at = None;
                    tracker.next_retry_at_iso = None;
                    tracker.updated_at = Utc::now().to_rfc3339();
                    changed = true;
                } else if tracker.state == WorkerUpdateState::WaitingForIdle
                    && (tracker.next_retry_at.is_some() || tracker.busy_conflicts > 0)
                {
                    tracker.busy_conflicts = 0;
                    tracker.next_retry_at = None;
                    tracker.next_retry_at_iso = None;
                    tracker.updated_at = Utc::now().to_rfc3339();
                    changed = true;
                }
                Action::None { publish: changed }
            } else if (tracker.state == WorkerUpdateState::WaitingForIdle
                && tracker.next_retry_at.is_some_and(|t| Instant::now() < t))
                || (tracker.state == WorkerUpdateState::Failed
                    && (tracker.attempts >= UPDATE_MAX_AUTO_ATTEMPTS
                        || tracker.next_retry_at.is_some_and(|t| Instant::now() < t)))
            {
                Action::None { publish: changed }
            } else {
                tracker.state = match &plan {
                    Some(self_update::WorkerUpdatePlan::RebuildFromGit { .. }) => {
                        WorkerUpdateState::Building
                    }
                    _ => WorkerUpdateState::Uploading,
                };
                tracker.error = None;
                tracker.next_retry_at = None;
                tracker.next_retry_at_iso = None;
                tracker.target_build_id = target_build.map(str::to_string);
                tracker.restarting_since = None;
                tracker.saw_disconnect_while_restarting = false;
                tracker.lost_contact = false;
                tracker.updated_at = Utc::now().to_rfc3339();
                Action::SpawnUpdate
            }
        };

        match action {
            Action::None { publish } => {
                if publish {
                    self.publish_views(state);
                }
                publish
            }
            Action::SpawnUpdate => {
                self.publish_views(state);
                let manager = self.clone();
                let st = state.clone();
                let nid = rec.id.clone();
                let target_for_spawn = target_build.map(str::to_string);
                tokio::spawn(async move {
                    if let Err(e) = manager.perform_update(&st, &nid, false, false).await {
                        let still_active = {
                            let guard = manager
                                .update_trackers
                                .lock()
                                .unwrap_or_else(|err| err.into_inner());
                            guard.get(&nid).is_some_and(|tracker| {
                                matches!(
                                    tracker.state,
                                    WorkerUpdateState::Uploading | WorkerUpdateState::Building
                                )
                            })
                        };
                        let msg = worker_update_conflict_reason(&e).unwrap_or(&e);
                        if still_active {
                            manager.record_update_failure(
                                &st,
                                &nid,
                                target_for_spawn.as_deref(),
                                msg.to_string(),
                                true,
                            );
                        }
                        eprintln!("[worker] could not update {nid}: {msg}");
                    }
                });
                true
            }
        }
    }

    async fn read_build_for_update(
        &self,
        caps: &WorkerCapabilities,
    ) -> Result<(Vec<u8>, String), String> {
        #[cfg(test)]
        {
            if let Some(reader) = self
                .test_build_reader
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
            {
                return reader();
            }
        }
        let caps = caps.clone();
        tokio::task::spawn_blocking(move || self_update::read_build_for_worker(&caps))
            .await
            .map_err(|e| format!("Reading this build failed: {e}"))?
    }

    async fn busy_update_reason(&self, node: &WorkerNodeRecord) -> Option<String> {
        let has_active_run = self
            .active_runs
            .lock()
            .await
            .values()
            .any(|run| run.node_id == node.id);
        if node.telemetry.active_slots > 0 || has_active_run {
            return Some(format!(
                "A thread is running on {}. Update it when the thread stops.",
                node.name
            ));
        }
        if node.telemetry.running_execs > 0 || self.active_exec_count(&node.id) > 0 {
            return Some(format!(
                "A check is running on {}. Update it when the check finishes.",
                node.name
            ));
        }
        if node.telemetry.open_terminals > 0 {
            return Some(format!(
                "An interactive terminal is open on {}. Update it when the terminal closes.",
                node.name
            ));
        }
        None
    }

    async fn is_busy(&self, node: &WorkerNodeRecord) -> bool {
        self.busy_update_reason(node).await.is_some()
    }

    pub async fn update_node(
        &self,
        state: &AppState,
        node_id: &str,
    ) -> Result<WorkerNodeView, String> {
        self.perform_update(state, node_id, true, false).await
    }

    pub async fn force_update_node(
        &self,
        state: &AppState,
        node_id: &str,
    ) -> Result<WorkerNodeView, String> {
        self.perform_update(state, node_id, true, true).await
    }

    pub async fn update_node_when_idle(
        &self,
        state: &AppState,
        node_id: &str,
    ) -> Result<WorkerNodeView, String> {
        let node = state
            .db
            .get_worker_node(node_id)?
            .ok_or_else(|| format!("Worker '{node_id}' not found"))?;
        if !self.is_busy(&node).await {
            match self.update_node(state, node_id).await {
                Ok(view) => return Ok(view),
                Err(e) if e.starts_with(WORKER_BUSY_ERR_PREFIX) => {
                    let already_running = {
                        let guard = self
                            .update_trackers
                            .lock()
                            .unwrap_or_else(|err| err.into_inner());
                        guard.get(node_id).is_some_and(|tracker| {
                            matches!(
                                tracker.state,
                                WorkerUpdateState::Uploading | WorkerUpdateState::Building
                            )
                        })
                    };
                    if already_running {
                        return Err(e);
                    }
                    let hub_build = self_update::hub_build_info();
                    let plan = self_update::plan_worker_update(&node.capabilities, &hub_build);
                    let target_build =
                        plan.as_ref().map(self_update::WorkerUpdatePlan::target_id);
                    {
                        let mut guard = self
                            .update_trackers
                            .lock()
                            .unwrap_or_else(|err| err.into_inner());
                        let (tracker, _) =
                            ensure_tracker_for_build(&mut guard, node_id, target_build);
                        tracker.queued_by_user = true;
                    }
                    self.record_busy_conflict(state, node_id, target_build, true);
                    return Ok(self.view_for_record(state, node));
                }
                Err(e) => return Err(e),
            }
        }
        let hub_build = self_update::hub_build_info();
        let plan = self_update::plan_worker_update(&node.capabilities, &hub_build);
        let target_build = plan.as_ref().map(self_update::WorkerUpdatePlan::target_id);
        {
            let mut guard = self
                .update_trackers
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let (tracker, _) = ensure_tracker_for_build(&mut guard, node_id, target_build);
            tracker.queued_by_user = true;
        }
        self.record_waiting_for_idle(state, node_id, target_build, true);
        Ok(self.view_for_record(state, node))
    }

    async fn perform_update(
        &self,
        state: &AppState,
        node_id: &str,
        manual: bool,
        force: bool,
    ) -> Result<WorkerNodeView, String> {
        let node = state
            .db
            .get_worker_node(node_id)?
            .ok_or_else(|| format!("Worker '{node_id}' not found"))?;
        let hub_build = self_update::hub_build_info();
        let plan = self_update::plan_worker_update(&node.capabilities, &hub_build);
        let target_build = plan.as_ref().map(self_update::WorkerUpdatePlan::target_id);

        if manual {
            if node.status == WorkerNodeStatus::Offline {
                return Err(format!(
                    "{WORKER_OFFLINE_ERR_PREFIX}{}",
                    offline_update_reason(&node.name)
                ));
            }
            {
                let mut guard = self
                    .update_trackers
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let (tracker, _) =
                    ensure_tracker_for_build(&mut guard, node_id, target_build);
                if matches!(
                    tracker.state,
                    WorkerUpdateState::Uploading | WorkerUpdateState::Building
                ) {
                    return Err(format!(
                        "{WORKER_BUSY_ERR_PREFIX}An update is already in progress on {}.",
                        node.name
                    ));
                }
                tracker.attempts = 0;
                tracker.busy_conflicts = 0;
                tracker.next_retry_at = None;
                tracker.next_retry_at_iso = None;
                tracker.permanent_unsupported = false;
                tracker.git_up_to_date = false;
                tracker.error = None;
                tracker.updated_at = Utc::now().to_rfc3339();
            }

            if plan.is_none() {
                let reason = unsupported_reason(&node.capabilities, &hub_build);
                {
                    let mut guard = self
                        .update_trackers
                        .lock()
                        .unwrap_or_else(|e| e.into_inner());
                    let (tracker, _) = ensure_tracker_for_build(&mut guard, node_id, target_build);
                    tracker.state = WorkerUpdateState::Unsupported;
                    tracker.error = Some(reason.clone());
                    tracker.restarting_since = None;
                    tracker.saw_disconnect_while_restarting = false;
                    tracker.updated_at = Utc::now().to_rfc3339();
                }
                self.publish_views(state);
                return Err(reason);
            }

            if !force {
                if let Some(reason) = self.busy_update_reason(&node).await {
                    self.record_waiting_for_idle(
                        state,
                        node_id,
                        target_build,
                        node.auto_sync_configs,
                    );
                    return Err(format!("{WORKER_BUSY_ERR_PREFIX}{reason}"));
                }
            }

            {
                let mut guard = self
                    .update_trackers
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let (tracker, _) = ensure_tracker_for_build(&mut guard, node_id, target_build);
                if matches!(
                    tracker.state,
                    WorkerUpdateState::Uploading | WorkerUpdateState::Building
                ) {
                    return Err(format!(
                        "{WORKER_BUSY_ERR_PREFIX}An update is already in progress on {}.",
                        node.name
                    ));
                }
                tracker.state = match &plan {
                    Some(self_update::WorkerUpdatePlan::RebuildFromGit { .. }) => {
                        WorkerUpdateState::Building
                    }
                    _ => WorkerUpdateState::Uploading,
                };
                tracker.error = None;
                tracker.next_retry_at = None;
                tracker.next_retry_at_iso = None;
                tracker.target_build_id = target_build.map(str::to_string);
                tracker.restarting_since = None;
                tracker.saw_disconnect_while_restarting = false;
                tracker.lost_contact = false;
                tracker.updated_at = Utc::now().to_rfc3339();
            }
            self.publish_views(state);
        }

        match plan {
            Some(self_update::WorkerUpdatePlan::PushBinary { .. }) => {
                let (bytes, build) = match self.read_build_for_update(&node.capabilities).await {
                    Ok(pair) => pair,
                    Err(err) => {
                        let schedule_retry = err != self_update::HUB_REBUILT_ERR;
                        self.record_update_failure(
                            state,
                            node_id,
                            target_build,
                            err.clone(),
                            schedule_retry,
                        );
                        return Err(err);
                    }
                };
                self.send_build(state, node_id, bytes, &build, force).await
            }
            Some(self_update::WorkerUpdatePlan::RebuildFromGit {
                target_commit,
                target_key,
            }) => {
                self.send_git_update(state, node_id, target_commit, &target_key, force)
                    .await
            }
            None => {
                let reason = unsupported_reason(&node.capabilities, &hub_build);
                self.record_permanent_unsupported(state, node_id, target_build, reason.clone());
                Err(reason)
            }
        }
    }

    async fn send_git_update(
        &self,
        state: &AppState,
        node_id: &str,
        target_commit: Option<String>,
        target_key: &str,
        force: bool,
    ) -> Result<WorkerNodeView, String> {
        let node = state
            .db
            .get_worker_node(node_id)?
            .ok_or_else(|| format!("Worker '{node_id}' not found"))?;
        if !force {
            if let Some(reason) = self.busy_update_reason(&node).await {
                self.record_waiting_for_idle(
                    state,
                    node_id,
                    Some(target_key),
                    node.auto_sync_configs,
                );
                return Err(format!("{WORKER_BUSY_ERR_PREFIX}{reason}"));
            }
        }
        let token = match self.load_node_token(state, &node) {
            Ok(t) => t,
            Err(err) => {
                self.record_update_failure(state, node_id, Some(target_key), err.clone(), true);
                return Err(err);
            }
        };
        let url = format!(
            "{}/worker/update/from-git?force={force}",
            node.tailscale_url.trim_end_matches('/')
        );
        let payload = WorkerUpdateFromGitReq {
            target_commit,
            branch: Some("main".to_string()),
            repo_url: None,
        };
        let resp = match self
            .http
            .post(&url)
            .timeout(GIT_UPDATE_TIMEOUT)
            .bearer_auth(&token)
            .json(&payload)
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) if e.is_connect() => {
                let reason = offline_update_reason(&node.name);
                self.record_update_failure(state, node_id, Some(target_key), reason.clone(), true);
                return Err(format!("{WORKER_OFFLINE_ERR_PREFIX}{reason}"));
            }
            Err(e) => {
                let err = format!("Could not trigger git self-update on {}: {e}", node.name);
                self.record_update_failure(state, node_id, Some(target_key), err.clone(), true);
                return Err(err);
            }
        };
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            let reason = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| v["error"].as_str().map(str::to_string))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(body);
            match status {
                reqwest::StatusCode::NOT_FOUND => {
                    let err = format!(
                        "{} does not support git self-update (HTTP 404). Update this worker manually once.",
                        node.name
                    );
                    self.record_permanent_unsupported(
                        state,
                        node_id,
                        Some(target_key),
                        err.clone(),
                    );
                    return Err(err);
                }
                reqwest::StatusCode::NOT_IMPLEMENTED => {
                    let detail = if reason.trim().is_empty() {
                        "worker git self-update is disabled".to_string()
                    } else {
                        reason
                    };
                    let err = format!(
                        "{} has git self-update disabled (HTTP 501): {detail}",
                        node.name
                    );
                    self.record_permanent_unsupported(
                        state,
                        node_id,
                        Some(target_key),
                        err.clone(),
                    );
                    return Err(err);
                }
                reqwest::StatusCode::CONFLICT => {
                    self.record_busy_conflict(
                        state,
                        node_id,
                        Some(target_key),
                        node.auto_sync_configs,
                    );
                    let detail = if reason.trim().is_empty() {
                        "worker is busy".to_string()
                    } else {
                        reason
                    };
                    return Err(format!(
                        "{WORKER_BUSY_ERR_PREFIX}{} is busy (HTTP 409): {detail}",
                        node.name
                    ));
                }
                _ if is_legacy_git_already_up_to_date(status, &reason) => {
                    let note = format_legacy_git_up_to_date_note(&node.name, &reason);
                    self.record_git_already_up_to_date(state, node_id, Some(target_key), note);
                    return Ok(self.view_for_record(state, node));
                }
                _ => {
                    let err = if reason.trim().is_empty() {
                        format!(
                            "{} git self-update failed (HTTP {})",
                            node.name,
                            status.as_u16()
                        )
                    } else {
                        format!(
                            "{} git self-update failed (HTTP {}): {reason}",
                            node.name,
                            status.as_u16()
                        )
                    };
                    self.record_update_failure(state, node_id, Some(target_key), err.clone(), true);
                    return Err(err);
                }
            }
        }
        let body = resp.text().await.unwrap_or_default();
        if let Ok(parsed) = serde_json::from_str::<WorkerUpdateFromGitResp>(&body) {
            if parsed.already_up_to_date {
                let branch = parsed
                    .branch
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("main");
                let note = match parsed
                    .commit
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(sha) => format!("{} is already running origin/{branch} ({sha}).", node.name),
                    None => format!(
                        "{} is already running the latest origin/{branch}.",
                        node.name
                    ),
                };
                self.record_git_already_up_to_date(state, node_id, Some(target_key), note);
                return Ok(self.view_for_record(state, node));
            }
        }
        {
            let mut guard = self
                .update_trackers
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let (tracker, _) = ensure_tracker_for_build(&mut guard, node_id, Some(target_key));
            tracker.queued_by_user = false;
            tracker.busy_conflicts = 0;
            tracker.state = WorkerUpdateState::Restarting;
            tracker.target_build_id = Some(target_key.to_string());
            tracker.error = None;
            tracker.next_retry_at = None;
            tracker.next_retry_at_iso = None;
            tracker.restarting_since = Some(Instant::now());
            tracker.saw_disconnect_while_restarting = false;
            tracker.git_up_to_date = false;
            tracker.updated_at = Utc::now().to_rfc3339();
        }
        self.publish_views(state);
        Ok(self.view_for_record(state, node))
    }

    async fn send_build(
        &self,
        state: &AppState,
        node_id: &str,
        bytes: Vec<u8>,
        build: &str,
        force: bool,
    ) -> Result<WorkerNodeView, String> {
        let node = state
            .db
            .get_worker_node(node_id)?
            .ok_or_else(|| format!("Worker '{node_id}' not found"))?;
        if !force {
            if let Some(reason) = self.busy_update_reason(&node).await {
                self.record_waiting_for_idle(state, node_id, Some(build), node.auto_sync_configs);
                return Err(format!("{WORKER_BUSY_ERR_PREFIX}{reason}"));
            }
        }
        let token = match self.load_node_token(state, &node) {
            Ok(t) => t,
            Err(err) => {
                self.record_update_failure(state, node_id, Some(build), err.clone(), true);
                return Err(err);
            }
        };
        let url = format!(
            "{}/worker/update?force={force}",
            node.tailscale_url.trim_end_matches('/')
        );
        let resp = match self
            .http
            .post(&url)
            .timeout(UPDATE_TIMEOUT)
            .bearer_auth(&token)
            .header(self_update::BUILD_HEADER, build)
            .body(bytes)
            .send()
            .await
        {
            Ok(r) => r,
            Err(e) if e.is_connect() => {
                let reason = offline_update_reason(&node.name);
                self.record_update_failure(state, node_id, Some(build), reason.clone(), true);
                return Err(format!("{WORKER_OFFLINE_ERR_PREFIX}{reason}"));
            }
            Err(e) => {
                let err = format!(
                    "Could not send the update to {}: {}",
                    node.name,
                    format_reqwest_error(&e)
                );
                self.record_update_failure(state, node_id, Some(build), err.clone(), true);
                return Err(err);
            }
        };
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            let reason = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| v["error"].as_str().map(str::to_string))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(body);
            match status {
                reqwest::StatusCode::NOT_FOUND => {
                    let err = format!(
                        "{} does not support self-update (HTTP 404). Update this worker manually.",
                        node.name
                    );
                    self.record_permanent_unsupported(state, node_id, Some(build), err.clone());
                    return Err(err);
                }
                reqwest::StatusCode::NOT_IMPLEMENTED => {
                    let detail = if reason.trim().is_empty() {
                        "worker self-update is disabled".to_string()
                    } else {
                        reason
                    };
                    let err = format!(
                        "{} has self-update disabled (HTTP 501): {detail}",
                        node.name
                    );
                    self.record_permanent_unsupported(state, node_id, Some(build), err.clone());
                    return Err(err);
                }
                reqwest::StatusCode::CONFLICT => {
                    self.record_busy_conflict(
                        state,
                        node_id,
                        Some(build),
                        node.auto_sync_configs,
                    );
                    let detail = if reason.trim().is_empty() {
                        "worker is busy".to_string()
                    } else {
                        reason
                    };
                    return Err(format!(
                        "{WORKER_BUSY_ERR_PREFIX}{} is busy (HTTP 409): {detail}",
                        node.name
                    ));
                }
                _ => {
                    let err = if reason.trim().is_empty() {
                        format!("{} did not update (HTTP {})", node.name, status.as_u16())
                    } else {
                        format!(
                            "{} did not update (HTTP {}): {reason}",
                            node.name,
                            status.as_u16()
                        )
                    };
                    self.record_update_failure(state, node_id, Some(build), err.clone(), true);
                    return Err(err);
                }
            }
        }
        {
            let mut guard = self
                .update_trackers
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let (tracker, _) = ensure_tracker_for_build(&mut guard, node_id, Some(build));
            tracker.queued_by_user = false;
            tracker.busy_conflicts = 0;
            tracker.state = WorkerUpdateState::Restarting;
            tracker.target_build_id = Some(build.to_string());
            tracker.error = None;
            tracker.next_retry_at = None;
            tracker.next_retry_at_iso = None;
            tracker.restarting_since = Some(Instant::now());
            tracker.saw_disconnect_while_restarting = false;
            tracker.updated_at = Utc::now().to_rfc3339();
        }
        self.publish_views(state);
        Ok(self.view_for_record(state, node))
    }

    pub async fn delete_node(&self, state: &AppState, node_id: &str) -> Result<bool, String> {
        self.disconnect_node(node_id).await;
        self.update_trackers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(node_id);
        let removed = state.db.delete_worker_node(node_id)?;
        if let Some(rec) = removed {
            let _ = state.mcp.secrets().remove(&rec.token_secret_key);
            self.publish_views(state);
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub async fn toggle_drain(&self, state: &AppState, node_id: &str) -> Result<WorkerNodeView, String> {
        let node = state
            .db
            .get_worker_node(node_id)?
            .ok_or_else(|| format!("Worker '{node_id}' not found"))?;
        let next = if node.status == WorkerNodeStatus::Draining {
            if self
                .connections
                .lock()
                .await
                .get(node_id)
                .is_some_and(|c| c.connected)
            {
                WorkerNodeStatus::Online
            } else {
                WorkerNodeStatus::Offline
            }
        } else {
            WorkerNodeStatus::Draining
        };
        let updated = state
            .db
            .update_worker_node_runtime(node_id, next, None, None, None, None, None, None)?
            .unwrap_or(node);
        self.publish_views(state);
        Ok(self.view_for_record(state, updated))
    }

    pub async fn update_node_token(
        &self,
        state: &AppState,
        node_id: &str,
        token: &str,
    ) -> Result<(), String> {
        let node = state
            .db
            .get_worker_node(node_id)?
            .ok_or_else(|| format!("Worker '{node_id}' not found"))?;
        let trimmed = token.trim();
        if trimmed.is_empty() {
            return Err("Pairing token cannot be empty".to_string());
        }
        state.mcp.secrets().set(&node.token_secret_key, trimmed)?;
        Ok(())
    }

    pub async fn sync_config_to_node(
        &self,
        state: &AppState,
        node_id: &str,
        include_mcp_secrets: bool,
    ) -> Result<WorkerConfigSyncResult, String> {
        let node = state
            .db
            .get_worker_node(node_id)?
            .ok_or_else(|| format!("Worker '{node_id}' not found"))?;
        let bundle =
            Self::build_hub_config_bundle_for_node(state, include_mcp_secrets, &node)?;
        let ws_result = self.sync_config_via_ws(node_id, bundle.clone()).await;
        let result = match ws_result {
            Ok(res) => res,
            Err(_) => {
                let token = self.load_node_token(state, &node)?;
                let url = format!(
                    "{}/worker/config/sync",
                    node.tailscale_url.trim_end_matches('/')
                );
                let resp = self
                    .http
                    .post(&url)
                    .bearer_auth(&token)
                    .json(&bundle)
                    .send()
                    .await
                    .map_err(|e| format!("Failed to sync config to worker: {e}"))?;
                if !resp.status().is_success() {
                    let status = resp.status();
                    let body = resp.text().await.unwrap_or_default();
                    return Err(format!("Worker config sync failed ({status}): {body}"));
                }
                resp.json::<WorkerConfigSyncResult>()
                    .await
                    .map_err(|e| format!("Invalid config sync response: {e}"))?
            }
        };

        let _ = state.db.update_worker_node_runtime(
            node_id,
            node.status,
            None,
            None,
            Some(Some(&result.config_hash)),
            Some(Some(&result.synced_at)),
            None,
            Some(None),
        );
        self.publish_views(state);
        Ok(result)
    }

    async fn sync_config_via_ws(
        &self,
        node_id: &str,
        bundle: WorkerConfigSyncBundle,
    ) -> Result<WorkerConfigSyncResult, String> {
        let req_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending_rpcs
            .lock()
            .await
            .insert(req_id.clone(), PendingRpc::ConfigSync(tx));
        if let Err(err) = self
            .send_frame(
                node_id,
                HubToWorkerFrame::ConfigSync {
                    req_id: req_id.clone(),
                    bundle,
                },
            )
            .await
        {
            self.pending_rpcs.lock().await.remove(&req_id);
            return Err(err);
        }
        match tokio::time::timeout(RPC_TIMEOUT, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err("Config sync RPC channel dropped".to_string()),
            Err(_) => {
                self.pending_rpcs.lock().await.remove(&req_id);
                Err("Config sync RPC timed out".to_string())
            }
        }
    }

    pub async fn sync_config_to_all_enabled(
        &self,
        state: &AppState,
        include_mcp_secrets: bool,
    ) -> Vec<(String, Result<WorkerConfigSyncResult, String>)> {
        if !state.server.owns_workers() {
            return Vec::new();
        }
        let nodes = state.db.list_worker_nodes().unwrap_or_default();
        let mut results = Vec::new();
        for node in nodes {
            if !node.enabled || node.moved_to_hub.is_some() {
                continue;
            }
            let res = self
                .sync_config_to_node(state, &node.id, include_mcp_secrets)
                .await;
            results.push((node.id, res));
        }
        results
    }

    pub fn has_eligible_capacity(&self, state: &AppState) -> bool {
        let nodes = loaded_worker_nodes(state);
        let settings = state.db.get_settings().unwrap_or_default();
        let fallback_caps = LoadCaps {
            cpu_pct: settings.compute_max_cpu_pct,
            gpu_pct: settings.compute_max_gpu_pct,
            ram_pct: settings.compute_max_ram_pct,
        };
        nodes.iter().any(|n| {
            let (allowance, unseen) = self.pending_dispatch_counts(n);
            self.update_wait(n).is_none() && matches!(
                evaluate_worker_admission_inner(n, allowance, unseen, false, fallback_caps),
                Admission::Open { .. }
            )
        })
    }

    pub fn select_node_for_task(
        state: &AppState,
        task: &OrchTask,
        project: Option<&Project>,
        local_admission_err: Option<&str>,
    ) -> NodePlacement {
        let mut nodes = loaded_worker_nodes(state);
        if !state.server.owns_workers() {
            if let Some(assigned) = task
                .node_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if let Ok(Some(rec)) = state.db.get_worker_node(assigned) {
                    if rec.moved_to_hub.is_none() {
                        nodes.push(rec);
                    }
                }
            }
        }
        let effective_project: Option<Project> = project.map(|p| {
            let mut cloned = p.clone();
            if let Some(default_id) = cloned
                .default_node_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let is_non_local = !default_id.eq_ignore_ascii_case("auto")
                    && !default_id.eq_ignore_ascii_case("local");
                let is_held_or_moved = is_non_local
                    && (!state.server.owns_workers()
                        || state
                            .db
                            .get_worker_node(default_id)
                            .ok()
                            .flatten()
                            .is_some_and(|n| n.moved_to_hub.is_some()));
                if is_held_or_moved {
                    cloned.default_node_id = None;
                }
            }
            cloned
        });
        let project = effective_project.as_ref();
        let settings = state.db.get_settings().unwrap_or_default();
        let excluded_nodes = &settings.node_routing_excluded_nodes;
        let has_project = task
            .project_id
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        let local_blocked_for_project = has_project && settings.local_no_project_work;
        let hub = hub_rule(state, task);
        // why: an action on every machine has no repository, and the user confirmed the hub for it by name.
        if hub == HubRule::Picked
            && task.node_id.is_none()
            && settings.local_no_project_work
            && !super::machine_runs::is_fixed_to_machine(&state.db, &task.id).unwrap_or(false)
        {
            return NodePlacement::WaitForNode {
                node_id: "local".to_string(),
                reason: HUB_NO_PROJECT_WORK.to_string(),
            };
        }
        let local_only = || {
            local_only_placement(
                excluded_nodes,
                local_blocked_for_project,
                hub == HubRule::KeepsOff,
            )
        };
        if leads_here(task, hub) {
            return local_only();
        }
        let target = placement_target(task, project, excluded_nodes, hub != HubRule::NotHub);
        if target.eq_ignore_ascii_case("auto")
            && (hub == HubRule::RanHere
                || project.is_some_and(|p| repo_stays_here(p, task.repo_id.as_deref())))
        {
            return local_only();
        }
        let running_here = super::turbo::running_here(state);
        let snap = state.compute.latest_snapshot(&settings, running_here, 0, 0);
        let local = LocalNodeState {
            active_slots: running_here,
            max_slots: settings.compute_max_concurrent_tasks.max(1) as usize,
            cpu_pct: snap.cpu_pct,
            ram_pct: snap.ram_pct,
            gpu_pct: snap.gpu_pct,
            max_cpu_pct: settings.compute_max_cpu_pct,
            max_ram_pct: settings.compute_max_ram_pct,
            max_gpu_pct: settings.compute_max_gpu_pct,
            metric_throttled: state.compute.is_metric_throttled(&settings),
            admission_err: local_admission_err.map(str::to_string),
        };
        let is_turbo_slice = super::turbo::leads(&state.db, task);
        let pending_by_node: HashMap<String, (usize, usize)> = nodes
            .iter()
            .map(|n| (n.id.clone(), state.workers.pending_dispatch_counts(n)))
            .collect();
        let updating = state.workers.waiting_updates(&nodes);
        select_node_from_list_with_pending(
            &nodes,
            &pending_by_node,
            task,
            project,
            &local,
            AutoRoutingPolicy {
                mode: settings.node_routing_mode,
                excluded_nodes: &settings.node_routing_excluded_nodes,
                local_no_project_work: settings.local_no_project_work,
                hub,
                updating: &updating,
            },
            is_turbo_slice,
        )
    }

    #[cfg(test)]
    pub async fn sync_project_to_worker(
        &self,
        state: &AppState,
        node_id: &str,
        project: &Project,
        base_branch: &str,
    ) -> Result<String, String> {
        self.sync_repo_to_worker(state, node_id, project, None, base_branch)
            .await
    }

    pub async fn sync_repo_to_worker(
        &self,
        state: &AppState,
        node_id: &str,
        project: &Project,
        repo_id: Option<&str>,
        base_branch: &str,
    ) -> Result<String, String> {
        let node = state
            .db
            .get_worker_node(node_id)?
            .ok_or_else(|| format!("Worker '{node_id}' not found"))?;
        let token = self.load_node_token(state, &node)?;
        let repo_dir = Path::new(resolve_task_repo_path(project, repo_id));
        if !repo_dir.is_dir() {
            return Err(format!("Project folder not found: {}", repo_dir.display()));
        }

        let hub_outcome = git_diff::sync_primary_base_with_origin(repo_dir, base_branch).await;
        let base_sha = resolve_local_base_sha(repo_dir, base_branch).await?;
        let origin_url = git_diff::get_origin_url(repo_dir).await;

        let git_timeout = self.git_sync_timeout();
        let mut refs_opt: Option<WorkerRefsResponse> = None;
        let mut skip_seed_origin = false;
        let mut refs_unlistable = false;
        if let Some(ref url) = origin_url {
            let sync_url = format!(
                "{}/worker/repos/{}/sync-origin",
                node.tailscale_url.trim_end_matches('/'),
                project.id
            );
            let sync_req = WorkerRepoSyncReq {
                origin_url: url.clone(),
                base_branch: base_branch.to_string(),
            };
            let send_sync_origin = || {
                self.http
                    .post(&sync_url)
                    .bearer_auth(&token)
                    .timeout(git_timeout)
                    .json(&sync_req)
                    .send()
            };
            let resp_res = match send_sync_origin().await {
                Err(e) if !e.is_timeout() => {
                    tokio::time::sleep(self.http_retry_delay()).await;
                    send_sync_origin().await
                }
                other => other,
            };
            match resp_res {
                Ok(resp) if resp.status() == reqwest::StatusCode::NOT_FOUND => {}
                Ok(resp) if resp.status().is_success() => {
                    let parsed: WorkerRepoSyncResp = resp
                        .json()
                        .await
                        .map_err(|e| format!("Invalid worker sync-origin response: {e}"))?;
                    super::origin_sync::record_and_emit_status(
                        state,
                        ProjectOriginStatus {
                            project_id: project.id.clone(),
                            origin_url: Some(url.clone()),
                            hub: hub_outcome.clone(),
                            workers: vec![(node_id.to_string(), parsed.origin)],
                        },
                    )
                    .await;
                    refs_opt = Some(parsed.refs);
                }
                Ok(resp) => {
                    let status = resp.status();
                    let body = resp.text().await.unwrap_or_default();
                    let err = if is_out_of_space(status, &body) {
                        format!(
                            "Worker '{}' has no space left on device while syncing with origin ({status}): {body}",
                            node.name
                        )
                    } else {
                        format!("Worker sync-origin failed ({status}): {body}")
                    };
                    super::origin_sync::record_and_emit_status(
                        state,
                        ProjectOriginStatus {
                            project_id: project.id.clone(),
                            origin_url: Some(url.clone()),
                            hub: hub_outcome.clone(),
                            workers: vec![(
                                node_id.to_string(),
                                OriginSync::Unreachable { error: err.clone() },
                            )],
                        },
                    )
                    .await;
                    if !is_broken_tracking_ref_error(&body) {
                        return Err(err);
                    }
                    // why: workers on a build that cannot repair a broken tracking ref only fail to
                    // list refs; they still accept the base commit from a bundle.
                    refs_unlistable = true;
                    refs_opt = Some(WorkerRefsResponse {
                        project_id: project.id.clone(),
                        has_repo: true,
                        refs: BTreeMap::new(),
                    });
                }
                Err(e) => {
                    let detail = format_reqwest_error(&e);
                    let err = format!("Failed to reach worker sync-origin endpoint: {detail}");
                    super::origin_sync::record_and_emit_status(
                        state,
                        ProjectOriginStatus {
                            project_id: project.id.clone(),
                            origin_url: Some(url.clone()),
                            hub: hub_outcome.clone(),
                            workers: vec![(
                                node_id.to_string(),
                                OriginSync::Unreachable { error: err.clone() },
                            )],
                        },
                    )
                    .await;
                    if e.is_connect() {
                        return Err(err);
                    }
                    // why: origin sync is an optimization; fall back to hub bundle upload if the worker stays reachable.
                    skip_seed_origin = true;
                }
            }
        }

        let refs = match refs_opt {
            Some(r) => r,
            None => {
                let refs_url = format!(
                    "{}/worker/repos/{}/refs",
                    node.tailscale_url.trim_end_matches('/'),
                    project.id
                );
                let mut refs: WorkerRefsResponse = self
                    .http
                    .get(&refs_url)
                    .bearer_auth(&token)
                    .send()
                    .await
                    .map_err(|e| {
                        format!(
                            "Failed to fetch worker repo refs: {}",
                            format_reqwest_error(&e)
                        )
                    })?
                    .error_for_status()
                    .map_err(|e| format!("Worker repo refs returned error: {e}"))?
                    .json()
                    .await
                    .map_err(|e| format!("Invalid worker repo refs JSON: {e}"))?;

                if !refs.has_repo && !skip_seed_origin {
                    if let Some(ref url) = origin_url {
                        let seed_url = format!(
                            "{}/worker/repos/{}/seed-origin",
                            node.tailscale_url.trim_end_matches('/'),
                            project.id
                        );
                        let seed_req = WorkerSeedOriginReq {
                            origin_url: url.clone(),
                            branch: Some(base_branch.to_string()),
                        };
                        if let Ok(resp) = self
                            .http
                            .post(&seed_url)
                            .bearer_auth(&token)
                            .timeout(git_timeout)
                            .json(&seed_req)
                            .send()
                            .await
                        {
                            if resp.status().is_success() {
                                if let Ok(seeded) = resp.json::<WorkerRefsResponse>().await {
                                    refs = seeded;
                                }
                            }
                        }
                    }
                }
                refs
            }
        };

        let base_ref_key = format!("refs/heads/{base_branch}");
        let already_has_sha = refs
            .refs
            .get(&base_ref_key)
            .is_some_and(|s| s == &base_sha);
        if !already_has_sha {
            // why: with no ref list, first ask whether the worker already holds the base commit; it
            // answers "not found" when it does not, and the full bundle follows.
            let known_shas = if refs_unlistable {
                vec![base_sha.clone()]
            } else {
                find_common_known_shas(repo_dir, &refs.refs, base_branch).await
            };
            let bytes =
                create_git_bundle_bytes(repo_dir, base_branch, &base_sha, &known_shas).await?;

            let bundle_url = format!(
                "{}/worker/repos/{}/bundle",
                node.tailscale_url.trim_end_matches('/'),
                project.id
            );
            let mut resp = self
                .http
                .post(&bundle_url)
                .bearer_auth(&token)
                .timeout(git_timeout)
                .query(&[("base_branch", base_branch), ("base_sha", base_sha.as_str())])
                .header("content-type", "application/octet-stream")
                .body(bytes.clone())
                .send()
                .await
                .map_err(|e| {
                    format!(
                        "Failed to upload git bundle to worker: {}",
                        format_reqwest_error(&e)
                    )
                })?;
            if !resp.status().is_success() {
                let mut status = resp.status();
                let mut body = resp.text().await.unwrap_or_default();
                if bytes.is_empty() && body.contains("not found in bare repo after applying bundle")
                {
                    let full_bytes =
                        create_git_bundle_bytes(repo_dir, base_branch, &base_sha, &[]).await?;
                    resp = self
                        .http
                        .post(&bundle_url)
                        .bearer_auth(&token)
                        .timeout(git_timeout)
                        .query(&[("base_branch", base_branch), ("base_sha", base_sha.as_str())])
                        .header("content-type", "application/octet-stream")
                        .body(full_bytes)
                        .send()
                        .await
                        .map_err(|e| {
                            format!(
                                "Failed to upload git bundle to worker: {}",
                                format_reqwest_error(&e)
                            )
                        })?;
                    if resp.status().is_success() {
                        return Ok(base_sha);
                    }
                    status = resp.status();
                    body = resp.text().await.unwrap_or_default();
                }
                // why: the worker lists refs only after the bundle and base branch are written.
                if is_broken_tracking_ref_error(&body) {
                    return Ok(base_sha);
                }
                if is_out_of_space(status, &body) {
                    return Err(format!(
                        "Worker '{}' has no space left on device while syncing git bundle ({status}): {body}",
                        node.name
                    ));
                }
                return Err(format!("Worker rejected git bundle ({status}): {body}"));
            }
        }

        Ok(base_sha)
    }

    pub async fn push_remote_branch(
        &self,
        state: &AppState,
        node_id: &str,
        task_id: &str,
        project_id: &str,
        branch: &str,
    ) -> Result<String, String> {
        let node = state
            .db
            .get_worker_node(node_id)?
            .ok_or_else(|| format!("Worker '{node_id}' not found"))?;
        let token = self.load_node_token(state, &node)?;
        let url = format!(
            "{}/worker/tasks/{task_id}/push-branch",
            node.tailscale_url.trim_end_matches('/')
        );
        let req = WorkerPushBranchReq {
            project_id: project_id.to_string(),
            branch: branch.to_string(),
        };
        let resp = self
            .http
            .post(&url)
            .bearer_auth(&token)
            .timeout(self.git_sync_timeout())
            .json(&req)
            .send()
            .await
            .map_err(|e| {
                format!(
                    "Failed to reach worker push-branch endpoint: {}",
                    format_reqwest_error(&e)
                )
            })?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("Worker push-branch failed ({status}): {text}"));
        }
        let parsed: WorkerPushBranchResp = resp
            .json()
            .await
            .map_err(|e| format!("Invalid worker push-branch response: {e}"))?;
        Ok(parsed.pushed_sha)
    }

    pub async fn export_remote_branch_to_hub(
        &self,
        state: &AppState,
        task: &OrchTask,
        project: &Project,
    ) -> Result<bool, String> {
        self.export_remote_branch_to_hub_with_base(state, task, project, None)
            .await
    }

    async fn export_remote_branch_to_hub_with_base(
        &self,
        state: &AppState,
        task: &OrchTask,
        project: &Project,
        synced_base_sha: Option<&str>,
    ) -> Result<bool, String> {
        let node_id = task
            .node_id
            .as_deref()
            .ok_or_else(|| "Task is not assigned to a remote worker".to_string())?;
        let branch = task
            .branch
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Remote task has no branch name".to_string())?;
        let repo_dir = Path::new(resolve_task_repo_path(project, task.repo_id.as_deref()));
        if !repo_dir.is_dir() {
            return Err(format!("Project folder not found: {}", repo_dir.display()));
        }

        // why: the worker sends what comes after a commit this Mac already has.
        let held = match run_git_capture(repo_dir, &["rev-parse", &format!("refs/heads/{branch}")])
            .await
        {
            Ok(sha) => Some(sha.trim().to_string()),
            Err(_) => None,
        };

        if git_diff::get_origin_url(repo_dir).await.is_some() {
            match fetch_branch_from_source(
                repo_dir,
                &state.db.worktrees_dir,
                task,
                branch,
                "origin",
            )
            .await
            {
                Ok(()) => {
                    let new_sha =
                        run_git_capture(repo_dir, &["rev-parse", &format!("refs/heads/{branch}")])
                            .await
                            .ok()
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                    if let Some(ref sha) = new_sha {
                        let _ = store::update_task(
                            &state.db,
                            &task.id,
                            UpdateOrchTaskParams {
                                remote_branch_sha: Some(Some(sha.clone())),
                                ..Default::default()
                            },
                        );
                    }
                    return Ok(held.as_deref() != new_sha.as_deref());
                }
                Err(err) => {
                    eprintln!(
                        "[orchestrator] git fetch origin failed for branch {branch} on task {}: {err}; falling back to export-bundle",
                        task.id
                    );
                }
            }
        }

        let node = state
            .db
            .get_worker_node(node_id)?
            .ok_or_else(|| format!("Worker '{node_id}' not found"))?;
        let token = self.load_node_token(state, &node)?;

        // why: a fresh remote thread has no local branch ref yet, so fall back to commits this Mac
        // already holds on the base branch instead of packing the entire repository history.
        let known_shas =
            collect_hub_known_shas(repo_dir, task, project, branch, synced_base_sha).await;
        let held = known_shas.first().cloned();
        let url = format!(
            "{}/worker/tasks/{}/export-bundle",
            node.tailscale_url.trim_end_matches('/'),
            task.id
        );
        let payload = serde_json::json!({
            "project_id": project.id,
            "repo_slug": slugify_branch_hint(resolve_task_repo_name(project, task.repo_id.as_deref())),
            "branch": branch,
            "base_sha": held,
            "known_shas": known_shas,
        });
        let resp = self
            .http
            .post(&url)
            .bearer_auth(&token)
            .timeout(self.git_sync_timeout())
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("{EXPORT_UNREACHABLE}: {}", format_reqwest_error(&e)))?;
        if resp.status() == reqwest::StatusCode::NO_CONTENT {
            return Ok(false);
        }
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(format!("Worker export-bundle failed ({status}): {text}"));
        }

        let head_sha = resp
            .headers()
            .get("x-roger-head-sha")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let has_changes = resp
            .headers()
            .get("x-roger-has-changes")
            .and_then(|v| v.to_str().ok())
            .map(|v| v.eq_ignore_ascii_case("true") || v == "1")
            .unwrap_or(true);
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("Failed to read exported bundle bytes: {e}"))?;
        if bytes.is_empty() {
            return Ok(false);
        }

        let bundle_path = std::env::temp_dir().join(format!(
            "roger-export-{}-{}.bundle",
            task.id,
            Uuid::new_v4().simple()
        ));
        std::fs::write(&bundle_path, &bytes)
            .map_err(|e| format!("Failed to write temp bundle: {e}"))?;
        let fetch_res =
            fetch_branch(repo_dir, &state.db.worktrees_dir, task, branch, &bundle_path).await;
        let _ = std::fs::remove_file(&bundle_path);
        fetch_res?;

        if let Some(sha) = head_sha {
            let _ = store::update_task(
                &state.db,
                &task.id,
                UpdateOrchTaskParams {
                    remote_branch_sha: Some(Some(sha)),
                    ..Default::default()
                },
            );
        }
        Ok(has_changes)
    }

    pub async fn fetch_remote_diff(
        &self,
        node_id: &str,
        task_id: &str,
        base_branch: Option<String>,
    ) -> Result<GitDiffResponse, String> {
        let req_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending_rpcs
            .lock()
            .await
            .insert(req_id.clone(), PendingRpc::Diff(tx));
        if let Err(err) = self
            .send_frame(
                node_id,
                HubToWorkerFrame::TaskDiffRequest {
                    req_id: req_id.clone(),
                    task_id: task_id.to_string(),
                    base_branch,
                },
            )
            .await
        {
            self.pending_rpcs.lock().await.remove(&req_id);
            return Err(err);
        }
        match tokio::time::timeout(RPC_TIMEOUT, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err("Remote diff RPC channel dropped".to_string()),
            Err(_) => {
                self.pending_rpcs.lock().await.remove(&req_id);
                Err("Remote diff RPC timed out".to_string())
            }
        }
    }

    pub async fn fetch_remote_file(
        &self,
        node_id: &str,
        task_id: &str,
        rel_path: String,
    ) -> Result<String, String> {
        let req_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending_rpcs
            .lock()
            .await
            .insert(req_id.clone(), PendingRpc::File(tx));
        if let Err(err) = self
            .send_frame(
                node_id,
                HubToWorkerFrame::TaskFileRequest {
                    req_id: req_id.clone(),
                    task_id: task_id.to_string(),
                    rel_path,
                },
            )
            .await
        {
            self.pending_rpcs.lock().await.remove(&req_id);
            return Err(err);
        }
        match tokio::time::timeout(RPC_TIMEOUT, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err("Remote file RPC channel dropped".to_string()),
            Err(_) => {
                self.pending_rpcs.lock().await.remove(&req_id);
                Err("Remote file RPC timed out".to_string())
            }
        }
    }

    pub async fn fetch_remote_image(
        &self,
        state: &AppState,
        node_id: &str,
        task_id: &str,
        rel_path: String,
    ) -> Result<(String, Vec<u8>), String> {
        if let Some(node) = state.db.get_worker_node(node_id)? {
            if !node.capabilities.supports_projectless_tasks {
                return Err(
                    "This paired worker needs to be updated before it can serve remote workspace images."
                        .to_string(),
                );
            }
        }
        let req_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending_rpcs
            .lock()
            .await
            .insert(req_id.clone(), PendingRpc::Image(tx));
        if let Err(err) = self
            .send_frame(
                node_id,
                HubToWorkerFrame::TaskImageRequest {
                    req_id: req_id.clone(),
                    task_id: task_id.to_string(),
                    rel_path,
                },
            )
            .await
        {
            self.pending_rpcs.lock().await.remove(&req_id);
            return Err(err);
        }
        match tokio::time::timeout(RPC_TIMEOUT, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err("Remote image RPC channel dropped".to_string()),
            Err(_) => {
                self.pending_rpcs.lock().await.remove(&req_id);
                Err("Remote image RPC timed out".to_string())
            }
        }
    }

    pub async fn cleanup_remote_task(
        &self,
        state: &AppState,
        node_id: &str,
        task_id: &str,
    ) -> Result<(), String> {
        let Some(node) = state.db.get_worker_node(node_id)? else {
            return Ok(());
        };
        if !node.capabilities.supports_projectless_tasks {
            return Ok(());
        }
        let req_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending_rpcs
            .lock()
            .await
            .insert(req_id.clone(), PendingRpc::TaskCleanup(tx));
        if let Err(err) = self
            .send_frame(
                node_id,
                HubToWorkerFrame::TaskCleanup {
                    req_id: req_id.clone(),
                    task_id: task_id.to_string(),
                },
            )
            .await
        {
            self.pending_rpcs.lock().await.remove(&req_id);
            return Err(err);
        }
        match tokio::time::timeout(RPC_TIMEOUT, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err("Remote task cleanup RPC channel dropped".to_string()),
            Err(_) => {
                self.pending_rpcs.lock().await.remove(&req_id);
                Err("Remote task cleanup RPC timed out".to_string())
            }
        }
    }

    pub async fn cleanup_remote_worktree(
        &self,
        node_id: &str,
        project_id: &str,
        branch: &str,
    ) -> Result<(), String> {
        self.send_worktree_cleanup(node_id, project_id, branch, false)
            .await
    }

    pub async fn cleanup_merged_remote_worktree(
        &self,
        node_id: &str,
        project_id: &str,
        branch: &str,
    ) -> Result<(), String> {
        self.send_worktree_cleanup(node_id, project_id, branch, true)
            .await
    }

    async fn send_worktree_cleanup(
        &self,
        node_id: &str,
        project_id: &str,
        branch: &str,
        only_if_exported: bool,
    ) -> Result<(), String> {
        let req_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending_rpcs
            .lock()
            .await
            .insert(req_id.clone(), PendingRpc::Cleanup(tx));
        if let Err(err) = self
            .send_frame(
                node_id,
                HubToWorkerFrame::WorktreeCleanup {
                    req_id: req_id.clone(),
                    project_id: project_id.to_string(),
                    branch: branch.to_string(),
                    only_if_exported,
                },
            )
            .await
        {
            self.pending_rpcs.lock().await.remove(&req_id);
            return Err(err);
        }
        match tokio::time::timeout(RPC_TIMEOUT, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err("Remote cleanup RPC channel dropped".to_string()),
            Err(_) => {
                self.pending_rpcs.lock().await.remove(&req_id);
                Err("Remote cleanup RPC timed out".to_string())
            }
        }
    }

    pub async fn vault_prepare_drop(
        &self,
        node_id: &str,
        task_id: &str,
        drop_id: &str,
    ) -> Result<crate::vault::drops::PreparedDrop, String> {
        let req_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending_rpcs.lock().await.insert(
            req_id.clone(),
            PendingRpc::VaultPrepareDrop {
                drop_id: drop_id.to_string(),
                tx,
            },
        );
        if let Err(err) = self
            .send_frame(
                node_id,
                HubToWorkerFrame::VaultPrepareDrop {
                    req_id: req_id.clone(),
                    task_id: task_id.to_string(),
                    drop_id: drop_id.to_string(),
                },
            )
            .await
        {
            self.pending_rpcs.lock().await.remove(&req_id);
            return Err(err);
        }
        match tokio::time::timeout(RPC_TIMEOUT, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err("Remote vault prepare drop RPC channel dropped".to_string()),
            Err(_) => {
                self.pending_rpcs.lock().await.remove(&req_id);
                Err("Remote vault prepare drop RPC timed out".to_string())
            }
        }
    }

    pub async fn vault_inspect_drop(
        &self,
        node_id: &str,
        task_id: &str,
        drop_id: &str,
        explicit_key: Option<&str>,
    ) -> Result<crate::vault::drops::InspectedDrop, String> {
        let req_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending_rpcs.lock().await.insert(
            req_id.clone(),
            PendingRpc::VaultInspectDrop {
                drop_id: drop_id.to_string(),
                tx,
            },
        );
        if let Err(err) = self
            .send_frame(
                node_id,
                HubToWorkerFrame::VaultInspectDrop {
                    req_id: req_id.clone(),
                    task_id: task_id.to_string(),
                    drop_id: drop_id.to_string(),
                    explicit_key: explicit_key.map(str::to_string),
                },
            )
            .await
        {
            self.pending_rpcs.lock().await.remove(&req_id);
            return Err(err);
        }
        match tokio::time::timeout(RPC_TIMEOUT, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err("Remote vault inspect drop RPC channel dropped".to_string()),
            Err(_) => {
                self.pending_rpcs.lock().await.remove(&req_id);
                Err("Remote vault inspect drop RPC timed out".to_string())
            }
        }
    }

    pub async fn vault_read_drop(
        &self,
        node_id: &str,
        task_id: &str,
        drop_id: &str,
        explicit_key: Option<&str>,
    ) -> Result<crate::vault::drops::DropContents, String> {
        let req_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending_rpcs.lock().await.insert(
            req_id.clone(),
            PendingRpc::VaultReadDrop {
                drop_id: drop_id.to_string(),
                tx,
            },
        );
        if let Err(err) = self
            .send_frame(
                node_id,
                HubToWorkerFrame::VaultReadDrop {
                    req_id: req_id.clone(),
                    task_id: task_id.to_string(),
                    drop_id: drop_id.to_string(),
                    explicit_key: explicit_key.map(str::to_string),
                },
            )
            .await
        {
            self.pending_rpcs.lock().await.remove(&req_id);
            return Err(err);
        }
        match tokio::time::timeout(RPC_TIMEOUT, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err("Remote vault read drop RPC channel dropped".to_string()),
            Err(_) => {
                self.pending_rpcs.lock().await.remove(&req_id);
                Err("Remote vault read drop RPC timed out".to_string())
            }
        }
    }

    pub async fn vault_shred_drop(
        &self,
        node_id: &str,
        task_id: &str,
        drop_id: &str,
    ) -> Result<bool, String> {
        let req_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel();
        self.pending_rpcs
            .lock()
            .await
            .insert(req_id.clone(), PendingRpc::VaultShredDrop(tx));
        if let Err(err) = self
            .send_frame(
                node_id,
                HubToWorkerFrame::VaultShredDrop {
                    req_id: req_id.clone(),
                    task_id: task_id.to_string(),
                    drop_id: drop_id.to_string(),
                },
            )
            .await
        {
            self.pending_rpcs.lock().await.remove(&req_id);
            return Err(err);
        }
        match tokio::time::timeout(RPC_TIMEOUT, rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err("Remote vault shred drop RPC channel dropped".to_string()),
            Err(_) => {
                self.pending_rpcs.lock().await.remove(&req_id);
                Err("Remote vault shred drop RPC timed out".to_string())
            }
        }
    }

    pub async fn cancel_remote_turn(
        &self,
        node_id: &str,
        task_id: &str,
        run_id: &str,
        reason: &str,
    ) {
        let _ = self
            .send_frame(
                node_id,
                HubToWorkerFrame::TaskCancel {
                    task_id: task_id.to_string(),
                    run_id: run_id.to_string(),
                    reason: reason.to_string(),
                },
            )
            .await;
    }

    pub async fn resolve_remote_permission(
        &self,
        request_id: &str,
        option_id: String,
        allow_always: bool,
    ) -> bool {
        let Some(entry) = self.remote_permissions.lock().await.remove(request_id) else {
            return false;
        };
        let _ = entry.task_id;
        self.send_frame(
            &entry.node_id,
            HubToWorkerFrame::TaskPermissionRespond {
                request_id: request_id.to_string(),
                option_id,
                allow_always,
            },
        )
        .await
        .is_ok()
    }

    #[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
    pub async fn execute_remote_turn(
        &self,
        state: AppState,
        task: OrchTask,
        run_id: String,
        node_id: String,
        prompt: String,
        mut context_block: String,
        acp_tx: mpsc::Sender<AcpStreamEvent>,
        mut cancel_rx: oneshot::Receiver<()>,
    ) -> Result<(), String> {
        let project = match task
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(pid) => Some(
                state
                    .db
                    .get_project(pid)?
                    .ok_or_else(|| format!("Project '{pid}' not found"))?,
            ),
            None => None,
        };

        let (vault_env, missing_note) = Box::pin(vault_cards::resolve_turn_secrets(
            &state,
            &task,
            project.as_ref(),
        ))
        .await;
        if !vault_env.is_empty() {
            vault_cards::require_secret_safe_worker(&state, &node_id)?;
        }
        if let Some(note) = missing_note {
            context_block.push_str("\n\n");
            context_block.push_str(&note);
        }

        let (repo_dir, base_branch, branch, base_sha, session_cwd) = if let Some(ref project) =
            project
        {
            let resolved_path = resolve_task_repo_path(project, task.repo_id.as_deref());
            let repo_dir = PathBuf::from(resolved_path);
            if git_diff::get_origin_url(&repo_dir).await.is_none() {
                super::origin_sync::record_and_emit_status(
                    &state,
                    ProjectOriginStatus {
                        project_id: project.id.clone(),
                        origin_url: None,
                        hub: BaseSyncOutcome::NoOrigin,
                        workers: Vec::new(),
                    },
                )
                .await;
                return Err(
                    "Project has no origin remote configured; add an origin remote to run on a paired machine."
                        .to_string(),
                );
            }
            let base_branch = task
                .base_branch
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| {
                    resolve_task_repo_default_branch(project, task.repo_id.as_deref())
                        .map(str::to_string)
                })
                .or(git_diff::default_base_branch(&repo_dir).await)
                .or(git_diff::current_git_branch(&repo_dir)
                    .await
                    .filter(|b| !git_diff::is_thread_branch(b)))
                .unwrap_or_else(|| "main".to_string());

            let branch = match task.branch.as_deref().map(str::trim) {
                Some(b)
                    if !b.is_empty()
                        && git_diff::is_thread_branch(b)
                        && b != base_branch =>
                {
                    b.to_string()
                }
                _ => {
                    let slug = slugify_branch_hint(&task.title);
                    let short_id: String = task
                        .id
                        .chars()
                        .filter(|c| c.is_ascii_alphanumeric())
                        .take(8)
                        .collect();
                    format!("roger/{slug}-{short_id}")
                }
            };

            let base_sha = match self
                .sync_repo_to_worker(
                    &state,
                    &node_id,
                    project,
                    task.repo_id.as_deref(),
                    &base_branch,
                )
                .await
            {
                Ok(sha) => sha,
                Err(e) => {
                    let checked = self.offline_if_unreachable(&state, &node_id, e).await;
                    if is_worker_offline_error(&checked) || !is_sync_transport_error(&checked) {
                        return Err(checked);
                    }
                    // why: a worker that restarted mid-sync can pass probe right after, so retry once before failing.
                    match self
                        .sync_repo_to_worker(
                            &state,
                            &node_id,
                            project,
                            task.repo_id.as_deref(),
                            &base_branch,
                        )
                        .await
                    {
                        Ok(sha) => sha,
                        Err(retry_err) => {
                            return Err(self
                                .offline_if_unreachable(&state, &node_id, retry_err)
                                .await);
                        }
                    }
                }
            };

            let _ = store::update_task(
                &state.db,
                &task.id,
                UpdateOrchTaskParams {
                    node_id: Some(Some(node_id.clone())),
                    branch: Some(Some(branch.clone())),
                    base_branch: Some(Some(base_branch.clone())),
                    ..Default::default()
                },
            );

            (
                Some(repo_dir),
                base_branch,
                branch,
                base_sha,
                resolved_path.to_string(),
            )
        } else {
            if let Some(node) = state.db.get_worker_node(&node_id)? {
                if !node.capabilities.supports_projectless_tasks {
                    return Err(format!(
                        "{} needs to be updated before it can run tasks without a project.",
                        node.name
                    ));
                }
            }
            let _ = store::update_task(
                &state.db,
                &task.id,
                UpdateOrchTaskParams {
                    node_id: Some(Some(node_id.clone())),
                    ..Default::default()
                },
            );
            let scratch_cwd = format!("remote-scratch:{}", task.id);
            (
                None,
                String::new(),
                String::new(),
                String::new(),
                scratch_cwd,
            )
        };

        let minted = state
            .session_tokens
            .mint(&task.id, &task.agent_id, &session_cwd);
        let token_hash = session_token_hash(&minted.token);
        let acp_session_id = state
            .db
            .get_acp_session(&task.id, &task.agent_id, &session_cwd)
            .ok()
            .flatten()
            .map(|s| s.session_id);

        let (progress_tx, progress_rx) = mpsc::channel::<RemoteTurnEvent>(128);
        self.active_runs.lock().await.insert(
            task.id.clone(),
            ActiveRemoteRun {
                node_id: node_id.clone(),
                run_id: run_id.clone(),
                token_hash: Some(token_hash.clone()),
                progress_tx,
            },
        );

        let messages = store::list_task_messages(&state.db, &task.id).unwrap_or_default();
        let recap = build_remote_recap(&task, &messages, acp_session_id.is_some());
        let may_pause = !state.orchestrator.is_task_compute_pinned(&task.id).await;

        let resolved_repo_id = project
            .as_ref()
            .and_then(|p| resolve_task_repo(p, task.repo_id.as_deref()))
            .map(|r| r.repo_id.clone())
            .or_else(|| task.repo_id.clone());
        let extra_repos = project
            .as_ref()
            .map(|p| {
                p.repos
                    .iter()
                    .filter(|r| Some(r.repo_id.as_str()) != resolved_repo_id.as_deref())
                    .map(|r| RemoteExtraRepo {
                        repo_id: r.repo_id.clone(),
                        github_repo: r.github_repo.clone(),
                        remote_url: r.remote_url.clone(),
                        base_branch: r.default_branch.clone(),
                        base_sha: None,
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        let (branch_sha, unmerged) = match (project.as_ref(), repo_dir.as_ref()) {
            (Some(project), Some(repo_dir)) => {
                self.send_merged_work(&state, &task, &node_id, project, repo_dir, &branch, &base_sha)
                    .await?
            }
            _ => (None, Vec::new()),
        };

        let auto_merge_eligible = project.as_ref().is_some_and(|p| p.auto_merge_base)
            && task.conflict_resolution.is_none()
            && !task.is_blocked()
            && !matches!(task.work_stage.as_str(), "planning" | "research")
            && git_diff::is_thread_branch(&branch)
            && !git_diff::is_thread_branch(&base_branch);

        let auto_merge_base = if auto_merge_eligible && !base_sha.is_empty() {
            if let Some(repo_dir) = repo_dir.as_ref() {
                if git_diff::local_branch_exists(repo_dir, &branch).await
                    && !git_diff::is_ancestor(repo_dir, &base_sha, &branch).await
                {
                    match git_diff::find_merge_conflicts(repo_dir, &base_sha, &branch).await {
                        Ok(files) if !files.is_empty() => {
                            let file_list = files
                                .iter()
                                .map(|f| format!("- `{f}`"))
                                .collect::<Vec<_>>()
                                .join("\n");
                            if !context_block.is_empty() {
                                context_block.push_str("\n\n");
                            }
                            context_block.push_str(&format!(
                                "## Updated `{base_branch}` needs merging\n\n\
                                 `{base_branch}` has new commits that conflict with `{branch}` in:\n\
                                 {file_list}\n\n\
                                 Before continuing your task:\n\
                                 1. Commit any work-in-progress changes.\n\
                                 2. Run `git merge {base_branch}` and resolve the conflicts.\n\
                                 3. Run the relevant checks/tests to verify the merge, then continue."
                            ));
                            false
                        }
                        Ok(_) => true,
                        Err(_) => false,
                    }
                } else {
                    false
                }
            } else {
                false
            }
        } else {
            false
        };

        let dispatch = RemoteTurnDispatch {
            task_id: task.id.clone(),
            run_id: run_id.clone(),
            project_id: project.as_ref().map(|p| p.id.clone()).unwrap_or_default(),
            repo_id: resolved_repo_id,
            extra_repos,
            repo_slug: project
                .as_ref()
                .map(|p| slugify_branch_hint(resolve_task_repo_name(p, task.repo_id.as_deref())))
                .unwrap_or_default(),
            branch: branch.clone(),
            base_branch,
            base_sha: base_sha.clone(),
            branch_sha,
            unmerged,
            use_worktree: project.as_ref().is_some_and(|p| p.default_use_worktree),
            agent_id: task.agent_id.clone(),
            model: Some(task.model.clone()),
            effort: None,
            prompt,
            context_block,
            session_token: minted.token,
            acp_session_id,
            env_overrides: vault_env.into_iter().collect(),
            skip_permission_prompts: super::turbo::is_unattended(&state.db, &task),
            may_pause,
            auto_merge_base,
            recap,
        };

        let mut restarting = self.restarting.subscribe();
        tokio::select! {
            biased;
            () = async {
                let _ = restarting.wait_for(|restarting| !restarting).await;
            } => {}
            // why: nothing can be sent now, and the shutdown hand-off resumes a turn it cancels.
            _ = &mut cancel_rx => {
                self.active_runs.lock().await.remove(&task.id);
                state.session_tokens.revoke_for_chat(&task.id);
                return Ok(());
            }
        }

        self.record_dispatch(&node_id, &task.id);
        if lock(&self.reporters).contains_key(&node_id) {
            store::record_remote_run(
                &state.db,
                &task.id,
                &run_id,
                &node_id,
                &base_sha,
                Some(&token_hash),
            )?;
        }
        let start_req_id = Uuid::new_v4().to_string();
        if let Err(err) = self
            .send_frame(
                &node_id,
                HubToWorkerFrame::TaskStartTurn {
                    req_id: start_req_id,
                    dispatch,
                },
            )
            .await
        {
            self.clear_dispatch(&node_id, &task.id);
            self.active_runs.lock().await.remove(&task.id);
            state.session_tokens.revoke_for_chat(&task.id);
            store::set_remote_run_state(
                &state.db,
                &task.id,
                &run_id,
                store::RemoteRunState::Settled,
            )?;
            return Err(format!("{WORKER_OFFLINE_ERR_PREFIX}{err}"));
        }

        let ctx = RemoteTurnCtx {
            task,
            project,
            repo_dir,
            branch,
            base_sha,
            session_cwd,
            node_id,
            run_id,
            reattached: false,
        };
        self.follow_remote_turn(state, ctx, progress_rx, acp_tx, cancel_rx)
            .await
    }

    /// why: writers are merged on the machine holding the thread, and its worker has none of that yet.
    #[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
    async fn send_merged_work(
        &self,
        state: &AppState,
        task: &OrchTask,
        node_id: &str,
        project: &Project,
        repo_dir: &Path,
        branch: &str,
        base_sha: &str,
    ) -> Result<(Option<String>, Vec<RemoteBranch>), String> {
        let merges_here = task
            .worktree_path
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty() && Path::new(p).is_dir());
        let supported = state
            .db
            .get_worker_node(node_id)?
            .is_some_and(|n| n.capabilities.supports_turbo_leads);
        if !merges_here || !supported || !git_diff::local_branch_exists(repo_dir, branch).await {
            return Ok((None, Vec::new()));
        }
        let repo_id = task.repo_id.as_deref();
        let head = resolve_local_base_sha(repo_dir, branch).await?;
        let known = task.remote_branch_sha.as_deref() == Some(head.as_str())
            || is_ancestor(repo_dir, &head, base_sha).await;
        if !known {
            self.sync_repo_to_worker(state, node_id, project, repo_id, branch)
                .await?;
        }
        let mut unmerged = Vec::new();
        for writer in store::list_subthreads(&state.db, &task.id)? {
            let Some(name) = writer.branch.as_deref().filter(|b| writer.is_writer && *b != branch)
            else {
                continue;
            };
            if writer.acknowledged_at.is_none()
                || !git_diff::local_branch_exists(repo_dir, name).await
                || is_ancestor(repo_dir, name, &head).await
            {
                continue;
            }
            let sha = self
                .sync_repo_to_worker(state, node_id, project, repo_id, name)
                .await?;
            unmerged.push(RemoteBranch {
                branch: name.to_string(),
                sha,
            });
        }
        Ok(((!known).then_some(head), unmerged))
    }

    pub(super) async fn follow_reattached_turn(
        &self,
        state: AppState,
        task: OrchTask,
        run: ReattachedRun,
        acp_tx: mpsc::Sender<AcpStreamEvent>,
        cancel_rx: oneshot::Receiver<()>,
    ) -> Result<(), String> {
        let project = match task.project_id.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(pid) => state.db.get_project(pid)?,
            None => None,
        };
        let repo_path = project
            .as_ref()
            .map(|p| resolve_task_repo_path(p, task.repo_id.as_deref()).to_string());
        let ctx = RemoteTurnCtx {
            repo_dir: repo_path.map(PathBuf::from),
            session_cwd: remote_session_cwd(&task, project.as_ref()),
            branch: task.branch.clone().unwrap_or_default(),
            base_sha: run.base_sha,
            node_id: run.node_id,
            run_id: run.run_id,
            reattached: true,
            project,
            task,
        };
        self.follow_remote_turn(state, ctx, run.progress_rx, acp_tx, cancel_rx)
            .await
    }

    async fn follow_remote_turn(
        &self,
        state: AppState,
        ctx: RemoteTurnCtx,
        mut progress_rx: mpsc::Receiver<RemoteTurnEvent>,
        acp_tx: mpsc::Sender<AcpStreamEvent>,
        mut cancel_rx: oneshot::Receiver<()>,
    ) -> Result<(), String> {
        let RemoteTurnCtx {
            task,
            project,
            repo_dir,
            branch,
            base_sha,
            session_cwd,
            node_id,
            run_id,
            reattached,
        } = ctx;
        let mut held_back: Vec<AcpStreamEvent> = Vec::new();
        let mut awaited = false;
        let mut outcome_res = Ok(());
        let mut worker_finished = false;
        let mut worker_head_sha: Option<String> = None;
        loop {
            tokio::select! {
                _ = &mut cancel_rx => {
                    self.cancel_remote_turn(&node_id, &task.id, &run_id, "cancelled").await;
                    if let Err(e) = store::set_remote_run_state(&state.db, &task.id, &run_id, store::RemoteRunState::Settled) {
                        eprintln!("[orchestrator] cannot settle the run of {}: {e}", task.id);
                    }
                    break;
                }
                ev = progress_rx.recv() => {
                    let ev = match ev {
                        // why: the full turn replaces whatever was streamed before and after the drop.
                        Some(RemoteTurnEvent::Recovered(turn)) => {
                            let turn = *turn;
                            if reattached {
                                held_back.clear();
                                let has_payload = !turn.content.is_empty()
                                    || !turn.thought.is_empty()
                                    || !turn.tool_calls.is_empty();
                                if has_payload {
                                    if let Ok(Some(row)) = store::get_remote_run(&state.db, &task.id, &run_id) {
                                        for id in row.partial_message_ids {
                                            if let Err(e) = store::delete_task_message(&state.db, &id) {
                                                eprintln!("[orchestrator] cannot replace the partial reply of {}: {e}", task.id);
                                            }
                                        }
                                    }
                                }
                                if !turn.thought.is_empty() {
                                    let _ = acp_tx.send(AcpStreamEvent::Thought(turn.thought)).await;
                                }
                                for tc in turn.tool_calls {
                                    let _ = acp_tx.send(AcpStreamEvent::ToolCall(tc)).await;
                                }
                                if !turn.content.is_empty() {
                                    let _ = acp_tx.send(AcpStreamEvent::Delta(turn.content)).await;
                                }
                            }
                            Some(RemoteTurnEvent::Finished {
                                outcome: turn.outcome,
                                acp_session_id: turn.acp_session_id,
                                head_sha: turn.head_sha,
                                dirty: turn.dirty,
                                error: turn.error,
                            })
                        }
                        other => other,
                    };
                    match ev {
                        Some(RemoteTurnEvent::Delta(d)) => {
                            let event = AcpStreamEvent::Delta(d);
                            if reattached {
                                held_back.push(event);
                            } else {
                                let _ = acp_tx.send(event).await;
                            }
                        }
                        Some(RemoteTurnEvent::Thought(t)) => {
                            let event = AcpStreamEvent::Thought(t);
                            if reattached {
                                held_back.push(event);
                            } else {
                                let _ = acp_tx.send(event).await;
                            }
                        }
                        Some(RemoteTurnEvent::ToolCall(tc)) => {
                            let _ = acp_tx.send(AcpStreamEvent::ToolCall(tc)).await;
                        }
                        Some(RemoteTurnEvent::Plan(entries)) => {
                            let _ = acp_tx.send(AcpStreamEvent::Plan(entries)).await;
                        }
                        Some(RemoteTurnEvent::FilesChanged) => {
                            if project.is_some() {
                                if let Ok(true) = store::mark_files_changed(&state.db, &task.id) {
                                    if let Ok(Some(updated)) = store::get_task(&state.db, &task.id) {
                                        state.orchestrator.publish_event(&state, OrchEvent::TaskUpdated { task: updated });
                                    }
                                }
                            }
                        }
                        Some(RemoteTurnEvent::Finished {
                            outcome,
                            acp_session_id,
                            head_sha,
                            dirty,
                            error,
                        }) => {
                            worker_finished = true;
                            for event in held_back.drain(..) {
                                let _ = acp_tx.send(event).await;
                            }
                            if let Some(sid) = acp_session_id.filter(|s| !s.trim().is_empty()) {
                                let _ = state.db.upsert_acp_session(&crate::db::PersistedAcpSession {
                                    chat_id: task.id.clone(),
                                    agent_id: task.agent_id.clone(),
                                    cwd: session_cwd.clone(),
                                    session_id: sid,
                                    sent_message_ids: Vec::new(),
                                    model: task.model.clone(),
                                    last_context_size: None,
                                });
                            }
                            if project.is_some() {
                                let clean_head_sha = head_sha.filter(|s| !s.trim().is_empty());
                                if dirty || clean_head_sha.as_deref().is_some_and(|s| s != base_sha) {
                                    if let Ok(true) = store::mark_files_changed(&state.db, &task.id) {
                                        if let Ok(Some(updated)) = store::get_task(&state.db, &task.id) {
                                            state.orchestrator.publish_event(&state, OrchEvent::TaskUpdated { task: updated });
                                        }
                                    }
                                }
                                if let Some(sha) = clean_head_sha {
                                    worker_head_sha = Some(sha.clone());
                                    let _ = store::update_task(
                                        &state.db,
                                        &task.id,
                                        UpdateOrchTaskParams {
                                            remote_branch_sha: Some(Some(sha)),
                                            ..Default::default()
                                        },
                                    );
                                }
                            }
                            if outcome == roger_worker::protocol::TURN_OUTCOME_SAFEGUARD_BLOCKED {
                                outcome_res = Err(
                                    roger_runtime::engine_errors::safeguard_blocked_error(
                                        error.as_deref(),
                                    ),
                                );
                            } else if outcome == TURN_OUTCOME_PAUSED_FOR_LOAD {
                                let worker_name = state
                                    .db
                                    .get_worker_node(&node_id)
                                    .ok()
                                    .flatten()
                                    .map(|n| n.name)
                                    .unwrap_or_else(|| node_id.clone());
                                let metric = error
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or("high compute load");
                                outcome_res = Err(format!(
                                    "{WORKER_PAUSED_FOR_LOAD_ERR_PREFIX}Paused on {worker_name}: {metric}"
                                ));
                            } else if let Some(err) = error {
                                outcome_res = if project.is_none() && err.contains("Invalid project id") {
                                    Err(
                                        "This paired worker needs to be updated before it can run tasks without a project."
                                            .to_string(),
                                    )
                                } else {
                                    Err(err)
                                };
                            } else if outcome.eq_ignore_ascii_case("error")
                                || outcome.eq_ignore_ascii_case("failed")
                            {
                                outcome_res = Err("Remote worker turn failed".to_string());
                            }
                            break;
                        }
                        Some(RemoteTurnEvent::Awaited(reason)) => {
                            awaited = true;
                            outcome_res = Err(format!("{WORKER_AWAITED_ERR_PREFIX}{reason}"));
                            break;
                        }
                        Some(RemoteTurnEvent::Recovered(_)) => {}
                        Some(RemoteTurnEvent::Disconnected(reason)) => {
                            outcome_res = Err(format!("{WORKER_OFFLINE_ERR_PREFIX}{reason}"));
                            break;
                        }
                        None => {
                            outcome_res = Err(format!("{WORKER_OFFLINE_ERR_PREFIX}Worker turn channel closed"));
                            break;
                        }
                    }
                }
            }
        }

        // why: the runner stores the reply once this closes, and the branch work below can be slow.
        drop(acp_tx);
        self.clear_dispatch(&node_id, &task.id);
        self.active_runs.lock().await.remove(&task.id);
        // why: an awaited turn is still running over there and keeps calling tools with this token.
        if !awaited {
            state.session_tokens.revoke_for_chat(&task.id);
        }
        if let (Some(project), Some(repo_dir)) = (project.as_ref(), repo_dir.as_ref()) {
            if worker_finished
                && project.default_use_worktree
                && (outcome_res.is_ok() || worker_head_sha.is_some())
            {
                if git_diff::get_origin_url(repo_dir).await.is_some() {
                    if let Err(err) = self
                        .push_remote_branch(&state, &node_id, &task.id, &project.id, &branch)
                        .await
                    {
                        eprintln!(
                            "[orchestrator] remote branch push to origin failed for task {}: {err}",
                            task.id
                        );
                    }
                }
                if let Err(e) = self
                    .bring_branch_home(&state, &task.id, project, Some(&base_sha))
                    .await
                {
                    if outcome_res.is_ok() {
                        outcome_res = Err(e);
                    } else {
                        eprintln!(
                            "[worker] branch export failed after failed turn for {}: {e}",
                            task.id
                        );
                    }
                }
            }
        }
        outcome_res
    }

    /// why: merging, diffs and settling all read this Mac's copy of the branch.
    async fn bring_branch_home(
        &self,
        state: &AppState,
        task_id: &str,
        project: &Project,
        synced_base_sha: Option<&str>,
    ) -> Result<(), String> {
        let task = store::get_task(&state.db, task_id)?
            .ok_or_else(|| format!("Task '{task_id}' not found"))?;
        match self
            .export_remote_branch_to_hub_with_base(state, &task, project, synced_base_sha)
            .await
        {
            Ok(changed) => {
                if changed && store::mark_files_changed(&state.db, task_id)? {
                    if let Some(task) = store::get_task(&state.db, task_id)? {
                        state
                            .orchestrator
                            .publish_event(state, OrchEvent::TaskUpdated { task });
                    }
                }
                Ok(())
            }
            Err(e) if e.starts_with(EXPORT_UNREACHABLE) => {
                Err(format!("{WORKER_OFFLINE_ERR_PREFIX}{e}"))
            }
            Err(e) => Err(format!("The worker's branch could not be brought back: {e}")),
        }
    }

    pub(super) fn load_node_token(&self, state: &AppState, node: &WorkerNodeRecord) -> Result<String, String> {
        state
            .mcp
            .secrets()
            .get(&node.token_secret_key)?
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| format!("Missing pairing token for worker '{}'", node.name))
    }
}

fn remote_session_cwd(task: &OrchTask, project: Option<&Project>) -> String {
    project.map_or_else(
        || format!("remote-scratch:{}", task.id),
        |project| resolve_task_repo_path(project, task.repo_id.as_deref()).to_string(),
    )
}

pub fn protocol_mismatch_version(node: &WorkerNodeRecord) -> Option<u32> {
    node.capabilities
        .protocol_version
        .filter(|&v| v != WORKER_PROTOCOL_VERSION)
}

fn ensure_tracker_for_build<'a>(
    trackers: &'a mut HashMap<String, NodeUpdateTracker>,
    node_id: &str,
    target_build: Option<&str>,
) -> (&'a mut NodeUpdateTracker, bool) {
    let mut changed = false;
    let entry = trackers
        .entry(node_id.to_string())
        .or_insert_with(|| NodeUpdateTracker::new(target_build.map(str::to_string)));
    if let Some(target) = target_build {
        if entry.target_build_id.as_deref() != Some(target) {
            entry.reset_for_build(Some(target.to_string()));
            changed = true;
        }
    }
    (entry, changed)
}

fn is_legacy_git_already_up_to_date(status: reqwest::StatusCode, reason: &str) -> bool {
    let trimmed = reason.trim();
    status == reqwest::StatusCode::INTERNAL_SERVER_ERROR
        && trimmed.starts_with("origin/")
        && trimmed.contains("is already running on this worker")
}

fn format_legacy_git_up_to_date_note(node_name: &str, reason: &str) -> String {
    let trimmed = reason.trim();
    if let Some(ref_part) = trimmed
        .strip_suffix(" is already running on this worker.")
        .or_else(|| trimmed.strip_suffix(" is already running on this worker"))
    {
        format!("{node_name} is already running {ref_part}.")
    } else {
        format!("{node_name}: {trimmed}")
    }
}

fn is_cross_os(worker_os: Option<&str>) -> bool {
    worker_os
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some_and(|os| !os.eq_ignore_ascii_case(std::env::consts::OS))
}

fn unsupported_reason(caps: &WorkerCapabilities, hub: &WorkerHubBuildInfo) -> String {
    if let Some(msg) = self_update::missing_build_message(caps, hub) {
        return msg;
    }
    let worker_os = caps.os.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let worker_arch = caps
        .arch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match (worker_os, worker_arch) {
        (None, _) | (_, None) => {
            "Worker did not report its OS and architecture; update it manually.".to_string()
        }
        (Some(os), Some(arch)) if os != hub.os || arch != hub.arch => format!(
            "Cannot push binary across platforms (worker is {os}/{arch}, hub is {}/{}). Update the worker manually.",
            hub.os, hub.arch
        ),
        _ if caps.can_self_update == Some(false) => {
            "This worker has self-update disabled; update it manually on that machine.".to_string()
        }
        _ => "Hub build fingerprint is unavailable; restart Roger and retry.".to_string(),
    }
}

pub fn effective_max_slots(node: &WorkerNodeRecord) -> u32 {
    if let Some(ov) = node.max_slots_override {
        return ov.clamp(1, WORKER_AUTO_SAFETY_CAP as u32);
    }
    if node.telemetry.load.is_some() {
        return WORKER_AUTO_SAFETY_CAP as u32;
    }
    if node.telemetry.max_slots > 0 {
        return node.telemetry.max_slots;
    }
    node.capabilities.max_concurrent_tasks.max(1)
}

fn default_fallback_caps() -> LoadCaps {
    LoadCaps {
        cpu_pct: DEFAULT_MAX_CPU_PCT,
        gpu_pct: DEFAULT_MAX_GPU_PCT,
        ram_pct: DEFAULT_MAX_RAM_PCT,
    }
}

fn loaded_worker_nodes(state: &AppState) -> Vec<WorkerNodeRecord> {
    if !state.server.owns_workers() {
        return Vec::new();
    }
    let mut nodes: Vec<WorkerNodeRecord> = state
        .db
        .list_worker_nodes()
        .unwrap_or_default()
        .into_iter()
        .filter(|n| n.moved_to_hub.is_none())
        .collect();
    // why: a heartbeat lags behind the turns this machine has just sent.
    let sent = store::running_by_node(&state.db).unwrap_or_default();
    for node in &mut nodes {
        if node.telemetry.load.is_none() {
            let sent = sent.get(&node.id).copied().unwrap_or(0);
            node.telemetry.active_slots = node.telemetry.active_slots.max(sent);
        }
    }
    nodes
}

#[derive(Clone, Copy)]
struct NodeMetrics {
    active_slots: usize,
    max_slots: usize,
    cpu_pct: f32,
    ram_pct: f32,
    gpu_pct: Option<f32>,
}

fn legacy_headroom(metrics: NodeMetrics, caps: LoadCaps) -> f32 {
    let slot_ratio = metrics.active_slots as f32 / metrics.max_slots.max(1) as f32;
    let mut resource_pressure = (metrics.cpu_pct / caps.cpu_pct.max(1) as f32)
        .max(metrics.ram_pct / caps.ram_pct.max(1) as f32);
    if let Some(gpu) = metrics.gpu_pct {
        resource_pressure = resource_pressure.max(gpu / caps.gpu_pct.max(1) as f32);
    }
    let resource_pressure = resource_pressure.clamp(0.0, 1.5);
    (1.0 - (0.60 * slot_ratio + 0.40 * resource_pressure)).clamp(0.0, 1.0)
}

pub fn evaluate_worker_admission(
    node: &WorkerNodeRecord,
    pending_dispatches: usize,
) -> Admission {
    evaluate_worker_admission_inner(
        node,
        pending_dispatches,
        pending_dispatches,
        false,
        default_fallback_caps(),
    )
}

fn evaluate_worker_admission_inner(
    node: &WorkerNodeRecord,
    allowance_pending: usize,
    unseen_pending: usize,
    allow_draining: bool,
    fallback_caps: LoadCaps,
) -> Admission {
    if !node.enabled {
        return Admission::Hold {
            reason: format!("Waiting for {} (disabled)", node.name),
        };
    }
    if node.status == WorkerNodeStatus::Offline {
        return Admission::Hold {
            reason: format!("Waiting for {}", node.name),
        };
    }
    if let Some(worker_proto) = protocol_mismatch_version(node) {
        return Admission::Hold {
            reason: format!(
                "Waiting for {} (protocol v{worker_proto} != hub v{} — update required)",
                node.name, WORKER_PROTOCOL_VERSION
            ),
        };
    }
    if node.status == WorkerNodeStatus::Draining && !allow_draining {
        return Admission::Hold {
            reason: format!("Waiting for {} (draining)", node.name),
        };
    }

    let Some(load) = node.telemetry.load.as_ref() else {
        if !node.telemetry.throttled_metrics.is_empty() {
            return Admission::Hold {
                reason: format!("Waiting for {} (throttled)", node.name),
            };
        }
        let max_slots = effective_max_slots(node) as usize;
        if node.telemetry.active_slots >= max_slots {
            return Admission::Hold {
                reason: format!(
                    "Waiting for {} ({}/{} slots)",
                    node.name, node.telemetry.active_slots, max_slots
                ),
            };
        }
        let headroom = legacy_headroom(
            NodeMetrics {
                active_slots: node.telemetry.active_slots,
                max_slots,
                cpu_pct: node.telemetry.cpu_pct,
                ram_pct: node.telemetry.ram_pct,
                gpu_pct: node.telemetry.gpu_pct,
            },
            fallback_caps,
        );
        return Admission::Open { headroom };
    };

    let limit = node
        .max_slots_override
        .map(|v| v.clamp(1, WORKER_AUTO_SAFETY_CAP as u32) as usize)
        .unwrap_or(WORKER_AUTO_SAFETY_CAP);
    let in_flight = node.telemetry.active_slots.saturating_add(unseen_pending);
    if in_flight >= limit {
        return Admission::Hold {
            reason: format!("Waiting for {} ({in_flight}/{limit} threads)", node.name),
        };
    }

    let cpu_cap = if load.caps.cpu_pct > 0 {
        load.caps.cpu_pct
    } else {
        fallback_caps.cpu_pct
    }
    .max(1) as f32;
    let ram_cap = if load.caps.ram_pct > 0 {
        load.caps.ram_pct
    } else {
        fallback_caps.ram_pct
    }
    .max(1) as f32;
    let gpu_cap = if load.caps.gpu_pct > 0 {
        load.caps.gpu_pct
    } else {
        fallback_caps.gpu_pct
    }
    .max(1) as f32;

    let cpu_allowance = allowance_pending as f32 * (100.0 / node.telemetry.cpu_cores.max(1) as f32);
    let ram_allowance = allowance_pending as f32 * (100.0 / node.telemetry.ram_total_gb.max(1.0));
    let projected_cpu = node.telemetry.cpu_pct + cpu_allowance;
    let projected_ram = node.telemetry.ram_pct + ram_allowance;
    let projected_gpu = node.telemetry.gpu_pct;

    let compute_headroom = || {
        let mut h = ((cpu_cap - projected_cpu) / cpu_cap).clamp(0.0, 1.0);
        h = h.min(((ram_cap - projected_ram) / ram_cap).clamp(0.0, 1.0));
        if let Some(gpu) = projected_gpu {
            h = h.min(((gpu_cap - gpu) / gpu_cap).clamp(0.0, 1.0));
        }
        h
    };

    if in_flight == 0 {
        if node.telemetry.ram_pct >= WORKER_IDLE_RAM_SAFETY_CAP_PCT {
            return Admission::Hold {
                reason: format!(
                    "Waiting for {}: RAM {:.0}% >= {:.0}% safety cap",
                    node.name, node.telemetry.ram_pct, WORKER_IDLE_RAM_SAFETY_CAP_PCT
                ),
            };
        }
        return Admission::Open {
            headroom: compute_headroom(),
        };
    }

    if matches!(load.stage, LoadStage::Holding | LoadStage::Pausing) {
        let detail = load
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(match load.stage {
                LoadStage::Pausing => "high load (pausing)",
                _ => "high load",
            });
        return Admission::Hold {
            reason: format!("Waiting for {}: {detail}", node.name),
        };
    }

    if projected_cpu >= cpu_cap {
        return Admission::Hold {
            reason: format!(
                "Waiting for {}: CPU {:.0}% >= {:.0}% cap",
                node.name, projected_cpu, cpu_cap
            ),
        };
    }
    if projected_ram >= ram_cap {
        return Admission::Hold {
            reason: format!(
                "Waiting for {}: RAM {:.0}% >= {:.0}% cap",
                node.name, projected_ram, ram_cap
            ),
        };
    }
    if let Some(gpu) = projected_gpu {
        if gpu >= gpu_cap {
            return Admission::Hold {
                reason: format!(
                    "Waiting for {}: GPU {:.0}% >= {:.0}% cap",
                    node.name, gpu, gpu_cap
                ),
            };
        }
    }

    Admission::Open {
        headroom: compute_headroom(),
    }
}

fn build_remote_recap(
    task: &OrchTask,
    messages: &[OrchTaskMessage],
    has_acp_session: bool,
) -> Option<String> {
    if !has_acp_session && messages.len() <= 1 && task.compute_paused_at.is_none() {
        return None;
    }
    let mut sections = Vec::new();
    let title = task.title.trim();
    if !title.is_empty() {
        sections.push(format!("Task: {title}"));
    }
    let goal = task.goal.trim();
    if !goal.is_empty() {
        sections.push(format!("Goal: {}", compact_single_line(goal, 800)));
    }
    let prior_count = messages.len().saturating_sub(1);
    let prior = &messages[..prior_count];
    if !prior.is_empty() {
        let start = prior.len().saturating_sub(6);
        let mut history_lines = Vec::new();
        for msg in &prior[start..] {
            let text = compact_single_line(&msg.content, 500);
            if !text.is_empty() {
                history_lines.push(format!("- [{}]: {text}", msg.role));
            }
        }
        if !history_lines.is_empty() {
            sections.push(format!("Recent messages:\n{}", history_lines.join("\n")));
        }
    }
    if sections.is_empty() {
        None
    } else {
        Some(sections.join("\n"))
    }
}

struct ScoredCandidate<'a> {
    score: f32,
    free_slots: usize,
    is_local: bool,
    routing_priority: i32,
    name: &'a str,
    placement: NodePlacement,
}

fn pick_best_candidate<'a>(
    candidates: &'a [ScoredCandidate<'a>],
) -> Option<&'a ScoredCandidate<'a>> {
    let max_score = candidates
        .iter()
        .map(|c| c.score)
        .max_by(|a, b| a.total_cmp(b))?;
    candidates
        .iter()
        .filter(|c| (max_score - c.score).abs() <= SCORE_TIE_EPSILON)
        .min_by(|a, b| {
            b.free_slots
                .cmp(&a.free_slots)
                .then_with(|| b.is_local.cmp(&a.is_local))
                .then_with(|| a.routing_priority.cmp(&b.routing_priority))
                .then_with(|| a.name.cmp(b.name))
        })
}

fn worker_warm_bonus(node: &WorkerNodeRecord, project_id: Option<&str>) -> f32 {
    if project_id.is_some_and(|pid| node.capabilities.cached_project_ids.iter().any(|c| c == pid)) {
        WARM_REPO_BONUS
    } else {
        0.0
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum HubRule {
    #[default]
    NotHub,
    Picked,
    RanHere,
    KeepsOff,
}

pub(super) fn names_this_machine(node_id: &str) -> bool {
    node_id.trim().eq_ignore_ascii_case("local") || is_hub_node(node_id)
}

fn names_worker(node_id: &str) -> bool {
    let trimmed = node_id.trim();
    !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("auto") && !names_this_machine(trimmed)
}

fn hub_blocks_local_work(state: &AppState, task: &OrchTask) -> bool {
    state.db.get_settings().is_ok_and(|s| s.local_no_project_work)
        && !super::machine_runs::is_fixed_to_machine(&state.db, &task.id).unwrap_or(false)
}

fn hub_rule(state: &AppState, task: &OrchTask) -> HubRule {
    if !state.server.is_hub() {
        HubRule::NotHub
    } else if task.requested_node_id.as_deref().is_some_and(names_this_machine) {
        HubRule::Picked
    } else if task.requested_node_id.as_deref().is_some_and(names_worker)
        || hub_blocks_local_work(state, task)
    {
        HubRule::KeepsOff
    } else if ran_here(state, task) {
        HubRule::RanHere
    } else {
        HubRule::KeepsOff
    }
}

fn ran_here(state: &AppState, task: &OrchTask) -> bool {
    task.node_id.is_none()
        && (task.compute_paused_at.is_some()
            || store::queued_start(&state.db, &task.id)
                .is_ok_and(|start| start.is_some_and(|s| s.restart_resume))
            || store::has_run_here(&state.db, &task.id).unwrap_or(false))
}

/// why: a lead merges its slices where the thread is held, so off a hub it runs there too.
fn leads_here(task: &OrchTask, hub: HubRule) -> bool {
    task.is_turbo_lead() && task.node_id.is_none() && hub != HubRule::KeepsOff
}

pub(super) fn turbo_needs_update(name: &str) -> String {
    format!("{name} needs to be updated before it can lead a Turbo thread")
}

/// why: the hub only passes work on, so a thread nobody pinned there must not run there.
pub(super) fn hub_keeps_off(state: &AppState, task: &OrchTask) -> bool {
    hub_rule(state, task) == HubRule::KeepsOff
}

pub fn refuse_hub_pick(state: &AppState, node_id: Option<&str>) -> Result<(), String> {
    let picked = node_id.is_some_and(names_this_machine) && state.server.is_hub();
    if picked && state.db.get_settings()?.local_no_project_work {
        return Err(HUB_NO_PROJECT_WORK.to_string());
    }
    Ok(())
}

fn project_can_leave(has_project: bool, project: Option<&Project>) -> bool {
    !has_project || project.is_some_and(|p| p.default_use_worktree && !p.path.trim().is_empty())
}

fn repo_stays_here(project: &Project, repo_id: Option<&str>) -> bool {
    if resolve_task_repo(project, repo_id).is_some_and(|r| r.github_repo.is_some()) {
        return false;
    }
    let path = Path::new(resolve_task_repo_path(project, repo_id));
    !path.is_dir() || !has_origin_remote_sync(path)
}

/// why: whether to wait or refuse, so a busy or offline worker still counts.
pub(super) fn a_worker_could_take(
    state: &AppState,
    has_project: bool,
    project: Option<&Project>,
    repo_id: Option<&str>,
    agent_id: &str,
    turbo: bool,
) -> bool {
    if !project_can_leave(has_project, project)
        || project.is_some_and(|p| repo_stays_here(p, repo_id))
    {
        return false;
    }
    let excluded = state.db.get_settings().unwrap_or_default().node_routing_excluded_nodes;
    loaded_worker_nodes(state).iter().any(|node| {
        let supports_work = if has_project {
            !node.no_project_work
        } else {
            node.capabilities.supports_projectless_tasks
        };
        let agents = &node.capabilities.agents;
        node.enabled
            && !is_node_excluded(&excluded, &node.id)
            && supports_work
            && (!turbo || node.capabilities.supports_turbo_leads)
            && (agents.is_empty() || agents.iter().any(|a| a.id == agent_id && a.available))
    })
}

fn is_remote_eligible(task: &OrchTask, project: Option<&Project>, hub_keeps_off: bool) -> bool {
    if task.is_turbo_lead() && !hub_keeps_off {
        return false;
    }
    let has_project = task
        .project_id
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    if !project_can_leave(has_project, project) {
        return false;
    }
    if !hub_keeps_off && task.node_id.is_none() && task.compute_paused_at.is_some() {
        return false;
    }
    if !hub_keeps_off
        && task.node_id.is_none()
        && task.parent_task_id.is_none()
        && task
            .worktree_path
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty())
    {
        return false;
    }
    true
}

fn rank_overflow_candidates_with_pending(
    nodes: &[WorkerNodeRecord],
    pending_by_node: &HashMap<String, (usize, usize)>,
    agent_id: &str,
    project_id: Option<&str>,
    caps: LoadCaps,
) -> Vec<(WorkerNodeRecord, f32, usize)> {
    let is_projectless = project_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_none();
    let mut remaining: Vec<(f32, usize, WorkerNodeRecord)> = nodes
        .iter()
        .filter_map(|n| {
            if is_projectless && !n.capabilities.supports_projectless_tasks {
                return None;
            }
            if !is_projectless && n.no_project_work {
                return None;
            }
            if !n.capabilities.agents.is_empty()
                && !n
                    .capabilities
                    .agents
                    .iter()
                    .any(|a| a.id == agent_id && a.available)
            {
                return None;
            }
            let (allowance, unseen) = pending_by_node.get(&n.id).copied().unwrap_or((0, 0));
            let Admission::Open { headroom } =
                evaluate_worker_admission_inner(n, allowance, unseen, false, caps)
            else {
                return None;
            };
            let max_slots = effective_max_slots(n) as usize;
            let in_flight = if n.telemetry.load.is_some() {
                n.telemetry.active_slots.saturating_add(unseen)
            } else {
                n.telemetry.active_slots
            };
            let free = max_slots.saturating_sub(in_flight);
            let score = headroom + worker_warm_bonus(n, project_id);
            Some((score, free, n.clone()))
        })
        .collect();

    let mut ranked = Vec::with_capacity(remaining.len());
    while !remaining.is_empty() {
        let Some(max_score) = remaining
            .iter()
            .map(|(s, _, _)| *s)
            .max_by(|a, b| a.total_cmp(b))
        else {
            break;
        };
        let Some(best_idx) = remaining
            .iter()
            .enumerate()
            .filter(|(_, (s, _, _))| (max_score - *s).abs() <= SCORE_TIE_EPSILON)
            .min_by(|(_, (_, fa, a)), (_, (_, fb, b))| {
                fb.cmp(fa)
                    .then_with(|| a.routing_priority.cmp(&b.routing_priority))
                    .then_with(|| a.name.cmp(&b.name))
            })
            .map(|(idx, _)| idx)
        else {
            break;
        };
        let (score, free, node) = remaining.swap_remove(best_idx);
        ranked.push((node, score, free));
    }
    ranked
}

#[cfg(test)]
pub fn rank_overflow_candidates(
    nodes: &[WorkerNodeRecord],
    agent_id: &str,
    project_id: Option<&str>,
) -> Vec<WorkerNodeRecord> {
    rank_overflow_candidates_with_pending(
        nodes,
        &HashMap::new(),
        agent_id,
        project_id,
        default_fallback_caps(),
    )
    .into_iter()
    .map(|(n, _, _)| n)
    .collect()
}

fn placement_target<'a>(
    task: &'a OrchTask,
    project: Option<&'a Project>,
    excluded_nodes: &[String],
    on_hub: bool,
) -> &'a str {
    task.node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            task.requested_node_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|id| if on_hub && is_hub_node(id) { "local" } else { id })
        })
        .or_else(|| {
            project
                .and_then(|p| p.default_node_id.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .filter(|id| !is_node_excluded(excluded_nodes, id))
                .filter(|id| !(on_hub && names_this_machine(id)))
        })
        .unwrap_or("auto")
}

fn excluded_target_placement(nodes: &[WorkerNodeRecord], node_id: &str,
) -> NodePlacement {
    let name = if node_id.eq_ignore_ascii_case("local") {
        "This Mac"
    } else {
        nodes
            .iter()
            .find(|n| n.id == node_id)
            .map_or(node_id, |n| n.name.as_str())
    };
    NodePlacement::WaitForNode {
        node_id: node_id.to_string(),
        reason: excluded_node_refusal(name),
    }
}

fn local_only_placement(
    excluded_nodes: &[String],
    local_no_project_work: bool,
    hub_keeps_off: bool,
) -> NodePlacement {
    if hub_keeps_off {
        NodePlacement::WaitForNode {
            node_id: "auto".to_string(),
            reason: HUB_WAITS_FOR_WORKER.to_string(),
        }
    } else if local_no_project_work {
        NodePlacement::WaitForNode {
            node_id: "local".to_string(),
            reason: "This machine is set to machine actions only (no project work)".to_string(),
        }
    } else if is_node_excluded(excluded_nodes, "local") {
        NodePlacement::WaitForNode {
            node_id: "auto".to_string(),
            reason: "This Mac is excluded and this thread can only run there".to_string(),
        }
    } else {
        NodePlacement::Local
    }
}

#[derive(Clone, Copy, Default)]
struct AutoRoutingPolicy<'a> {
    mode: NodeRoutingMode,
    excluded_nodes: &'a [String],
    local_no_project_work: bool,
    hub: HubRule,
    updating: &'a [(String, String)],
}

#[cfg(test)]
pub fn select_node_from_list_with_policy(
    nodes: &[WorkerNodeRecord],
    task: &OrchTask,
    project: Option<&Project>,
    local: &LocalNodeState,
    routing_mode: NodeRoutingMode,
    is_turbo_slice: bool,
) -> NodePlacement {
    select_node_from_list_with_pending(
        nodes,
        &HashMap::new(),
        task,
        project,
        local,
        AutoRoutingPolicy {
            mode: routing_mode,
            excluded_nodes: &[],
            local_no_project_work: false,
            hub: HubRule::NotHub,
            updating: &[],
        },
        is_turbo_slice,
    )
}

fn select_node_from_list_with_pending(
    nodes: &[WorkerNodeRecord],
    pending_by_node: &HashMap<String, (usize, usize)>,
    task: &OrchTask,
    project: Option<&Project>,
    local: &LocalNodeState,
    policy: AutoRoutingPolicy<'_>,
    is_turbo_slice: bool,
) -> NodePlacement {
    let has_project = task
        .project_id
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let local_blocked_for_project = has_project && policy.local_no_project_work;
    let routing_mode = policy.mode;
    let excluded_nodes = policy.excluded_nodes;
    let keeps_off = policy.hub == HubRule::KeepsOff;
    if leads_here(task, policy.hub) {
        return local_only_placement(excluded_nodes, local_blocked_for_project, keeps_off);
    }

    let raw_target = placement_target(task, project, excluded_nodes, policy.hub != HubRule::NotHub);
    if is_node_excluded(excluded_nodes, raw_target) {
        return excluded_target_placement(nodes, raw_target);
    }
    if raw_target.eq_ignore_ascii_case("local") {
        if local_blocked_for_project {
            return NodePlacement::WaitForNode {
                node_id: "local".to_string(),
                reason: "This machine is set to machine actions only (no project work)".to_string(),
            };
        }
        return NodePlacement::Local;
    }

    let caps = LoadCaps {
        cpu_pct: local.max_cpu_pct,
        gpu_pct: local.max_gpu_pct,
        ram_pct: local.max_ram_pct,
    };

    if raw_target.eq_ignore_ascii_case("auto") {
        if !is_remote_eligible(task, project, keeps_off) {
            return local_only_placement(excluded_nodes, local_blocked_for_project, keeps_off);
        }
        let local_excluded = is_node_excluded(excluded_nodes, "local");
        let local_ineligible = local_excluded || local_blocked_for_project || keeps_off;
        let update_wait = |id: &str| {
            policy
                .updating
                .iter()
                .find(|(updating, _)| updating == id)
                .map(|(_, reason)| reason)
        };
        let allowed_nodes = nodes.iter().filter(|n| {
            !is_node_excluded(excluded_nodes, &n.id)
                && (!has_project || !n.no_project_work)
                && (!task.is_turbo_lead() || n.capabilities.supports_turbo_leads)
        });
        let auto_nodes: Vec<WorkerNodeRecord> = allowed_nodes
            .clone()
            .filter(|n| update_wait(&n.id).is_none())
            .cloned()
            .collect();
        let only_updating = auto_nodes
            .is_empty()
            .then(|| allowed_nodes.clone().find_map(|n| update_wait(&n.id)))
            .flatten();
        let eligible_workers = rank_overflow_candidates_with_pending(
            &auto_nodes,
            pending_by_node,
            &task.agent_id,
            task.project_id.as_deref(),
            caps,
        );
        let wait_when_local_ineligible = || NodePlacement::WaitForNode {
            node_id: "auto".to_string(),
            reason: if let Some(reason) = only_updating {
                reason.clone()
            } else if keeps_off {
                HUB_WAITS_FOR_WORKER.to_string()
            } else if local_blocked_for_project {
                if auto_nodes.is_empty() {
                    "No eligible project workers available (this machine is set to machine actions only)"
                        .to_string()
                } else {
                    "Waiting for an available project worker (this machine is set to machine actions only)"
                        .to_string()
                }
            } else if auto_nodes.is_empty() {
                "All machines are excluded".to_string()
            } else {
                "Waiting for an available non-excluded worker (This Mac is excluded)".to_string()
            },
        };

        return match routing_mode {
            NodeRoutingMode::PreferWorkers => eligible_workers
                .into_iter()
                .next()
                .map(|(n, _, _)| NodePlacement::Remote(n.id))
                .unwrap_or_else(|| {
                    if local_ineligible {
                        wait_when_local_ineligible()
                    } else {
                        NodePlacement::Local
                    }
                }),
            NodeRoutingMode::LocalFirst => {
                if !local_ineligible && local.admission_err.is_none() && !local.metric_throttled {
                    NodePlacement::Local
                } else {
                    eligible_workers
                        .into_iter()
                        .next()
                        .map(|(n, _, _)| NodePlacement::Remote(n.id))
                        .unwrap_or_else(|| {
                            if local_ineligible {
                                wait_when_local_ineligible()
                            } else {
                                NodePlacement::Local
                            }
                        })
                }
            }
            NodeRoutingMode::Balanced => {
                let local_ready_for_pool = !local_ineligible
                    && local.admission_err.is_none()
                    && !local.metric_throttled
                    && local.active_slots < local.max_slots;
                let mut candidates = Vec::with_capacity(eligible_workers.len() + 1);
                if local_ready_for_pool {
                    candidates.push(ScoredCandidate {
                        score: legacy_headroom(
                            NodeMetrics {
                                active_slots: local.active_slots,
                                max_slots: local.max_slots,
                                cpu_pct: local.cpu_pct,
                                ram_pct: local.ram_pct,
                                gpu_pct: local.gpu_pct,
                            },
                            caps,
                        ) - LOCAL_HEADROOM_BIAS,
                        free_slots: local.max_slots.saturating_sub(local.active_slots),
                        is_local: true,
                        routing_priority: 0,
                        name: "",
                        placement: NodePlacement::Local,
                    });
                }
                for (node, score, free_slots) in &eligible_workers {
                    candidates.push(ScoredCandidate {
                        score: *score,
                        free_slots: *free_slots,
                        is_local: false,
                        routing_priority: node.routing_priority,
                        name: node.name.as_str(),
                        placement: NodePlacement::Remote(node.id.clone()),
                    });
                }
                if let Some(best) = pick_best_candidate(&candidates) {
                    return best.placement.clone();
                }
                if local_ineligible {
                    return wait_when_local_ineligible();
                }
                if is_turbo_slice && local.admission_err.is_some() {
                    return NodePlacement::WaitForNode {
                        node_id: "auto".to_string(),
                        reason: "Waiting for a free slot on any machine".to_string(),
                    };
                }
                NodePlacement::Local
            }
        };
    }

    let target_id = raw_target.to_string();
    let Some(node) = nodes.iter().find(|n| n.id == target_id) else {
        return NodePlacement::WaitForNode {
            node_id: target_id,
            reason: "Waiting for worker (missing)".to_string(),
        };
    };
    if has_project && node.no_project_work {
        return NodePlacement::WaitForNode {
            node_id: node.id.clone(),
            reason: format!(
                "{} is set to machine actions only (no project work)",
                node.name
            ),
        };
    }
    if let Some((_, reason)) = policy.updating.iter().find(|(id, _)| *id == node.id) {
        return NodePlacement::WaitForNode {
            node_id: node.id.clone(),
            reason: reason.clone(),
        };
    }
    if task.is_turbo_lead() && !node.capabilities.supports_turbo_leads {
        return NodePlacement::WaitForNode {
            node_id: node.id.clone(),
            reason: turbo_needs_update(&node.name),
        };
    }
    let (allowance, unseen) = pending_by_node.get(&node.id).copied().unwrap_or((0, 0));
    match evaluate_worker_admission_inner(
        node,
        allowance,
        unseen,
        task.node_id.as_deref() == Some(&node.id),
        caps,
    ) {
        Admission::Open { .. } => NodePlacement::Remote(node.id.clone()),
        Admission::Hold { reason } => NodePlacement::WaitForNode {
            node_id: node.id.clone(),
            reason,
        },
    }
}

#[cfg(test)]
pub fn select_node_from_list(
    nodes: &[WorkerNodeRecord],
    task: &OrchTask,
    project: Option<&Project>,
    local_admission_err: Option<&str>,
) -> NodePlacement {
    let local = LocalNodeState {
        active_slots: 0,
        max_slots: 4,
        cpu_pct: 0.0,
        ram_pct: 0.0,
        gpu_pct: None,
        max_cpu_pct: DEFAULT_MAX_CPU_PCT,
        max_ram_pct: DEFAULT_MAX_RAM_PCT,
        max_gpu_pct: DEFAULT_MAX_GPU_PCT,
        metric_throttled: false,
        admission_err: local_admission_err.map(str::to_string),
    };
    select_node_from_list_with_policy(
        nodes,
        task,
        project,
        &local,
        NodeRoutingMode::Balanced,
        false,
    )
}

fn http_to_ws_session_url(http_url: &str) -> Result<String, String> {
    let mut parsed = reqwest::Url::parse(http_url)
        .map_err(|e| format!("Invalid worker URL '{http_url}': {e}"))?;
    let ws_scheme = match parsed.scheme() {
        "https" => "wss",
        "http" => "ws",
        other => return Err(format!("Unsupported worker URL scheme: {other}")),
    };
    parsed
        .set_scheme(ws_scheme)
        .map_err(|_| "Failed to switch worker URL scheme to WebSocket".to_string())?;
    parsed.set_path("/worker/session");
    parsed.set_query(None);
    Ok(parsed.to_string())
}

fn json_content_type_headers() -> HashMap<String, String> {
    let mut headers = HashMap::new();
    headers.insert("content-type".to_string(), "application/json".to_string());
    headers
}

fn parse_query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn sanitize_staged_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("media.bin");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('.').trim();
    if trimmed.is_empty() {
        "media.bin".to_string()
    } else {
        trimmed.to_string()
    }
}

fn rewrite_json_paths(body: &str, replacements: &HashMap<String, String>) -> String {
    if replacements.is_empty() {
        return body.to_string();
    }
    let Ok(mut value) = serde_json::from_str::<Value>(body) else {
        let mut out = body.to_string();
        for (from, to) in replacements {
            out = out.replace(from, to);
        }
        return out;
    };
    replace_paths_in_value(&mut value, replacements);
    serde_json::to_string(&value).unwrap_or_else(|_| body.to_string())
}

fn replace_paths_in_value(value: &mut Value, replacements: &HashMap<String, String>) {
    match value {
        Value::String(s) => {
            if let Some(hub_path) = replacements.get(s.as_str()) {
                *s = hub_path.clone();
            }
        }
        Value::Array(items) => {
            for item in items {
                replace_paths_in_value(item, replacements);
            }
        }
        Value::Object(map) => {
            for val in map.values_mut() {
                replace_paths_in_value(val, replacements);
            }
        }
        _ => {}
    }
}

pub(crate) fn slugify_branch_hint(raw: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 32 {
            break;
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "task".to_string()
    } else {
        trimmed.to_string()
    }
}

fn has_origin_remote_sync(repo_dir: &Path) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(repo_dir)
        .args(["remote", "get-url", "origin"])
        .output()
        .is_ok_and(|out| {
            out.status.success() && !String::from_utf8_lossy(&out.stdout).trim().is_empty()
        })
}

async fn fetch_branch(
    repo_dir: &Path,
    worktrees_dir: &Path,
    task: &OrchTask,
    branch: &str,
    bundle: &Path,
) -> Result<(), String> {
    let source = bundle.to_str().unwrap_or("");
    fetch_branch_from_source(repo_dir, worktrees_dir, task, branch, source).await
}

fn is_remote_merge_worktree(worktrees_dir: &Path, wt_path: &Path) -> bool {
    let Some(name) = wt_path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if !name.starts_with("remote-merge-") {
        return false;
    }
    let Some(parent) = wt_path.parent() else {
        return false;
    };
    paths_refer_to_same_dir(worktrees_dir, parent)
}

fn paths_refer_to_same_dir(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => match (a.parent(), b.parent(), a.file_name(), b.file_name()) {
            (Some(pa), Some(pb), Some(na), Some(nb)) if na == nb => {
                match (std::fs::canonicalize(pa), std::fs::canonicalize(pb)) {
                    (Ok(cpa), Ok(cpb)) => cpa == cpb,
                    _ => a == b,
                }
            }
            _ => a == b,
        },
    }
}

#[derive(Debug, Default)]
struct GitWorktreeEntry {
    path: PathBuf,
    branch: Option<String>,
    locked: bool,
}

fn parse_worktree_list_porcelain(out: &str) -> Vec<GitWorktreeEntry> {
    let mut entries = Vec::new();
    let mut current: Option<GitWorktreeEntry> = None;
    for line in out.lines() {
        if let Some(path) = line.strip_prefix("worktree ") {
            if let Some(prev) = current.take() {
                entries.push(prev);
            }
            current = Some(GitWorktreeEntry {
                path: PathBuf::from(path.trim()),
                ..Default::default()
            });
        } else if let Some(entry) = current.as_mut() {
            if let Some(b) = line.strip_prefix("branch ") {
                entry.branch = Some(b.trim().to_string());
            } else if line.trim() == "locked" || line.starts_with("locked ") {
                entry.locked = true;
            } else if line.trim().is_empty() {
                if let Some(done) = current.take() {
                    entries.push(done);
                }
            }
        }
    }
    if let Some(done) = current.take() {
        entries.push(done);
    }
    entries
}

async fn resolve_git_common_dir(repo_dir: &Path) -> Option<PathBuf> {
    let raw = run_git_capture(repo_dir, &["rev-parse", "--git-common-dir"])
        .await
        .ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed);
    Some(if path.is_absolute() {
        path
    } else {
        repo_dir.join(path)
    })
}

fn resolve_worktree_git_dir(git_common_dir: Option<&Path>, wt_path: &Path) -> Option<PathBuf> {
    let dot_git = wt_path.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
    if dot_git.is_file() {
        if let Ok(content) = std::fs::read_to_string(&dot_git) {
            if let Some(raw) = content.trim().strip_prefix("gitdir:") {
                let target = PathBuf::from(raw.trim());
                return Some(if target.is_absolute() {
                    target
                } else {
                    wt_path.join(target)
                });
            }
        }
    }
    let worktrees_admin = git_common_dir?.join("worktrees");
    let entries = std::fs::read_dir(worktrees_admin).ok()?;
    for entry in entries.flatten() {
        let admin_dir = entry.path();
        if !admin_dir.is_dir() {
            continue;
        }
        let Ok(recorded) = std::fs::read_to_string(admin_dir.join("gitdir")) else {
            continue;
        };
        let recorded_path = Path::new(recorded.trim());
        if let Some(recorded_wt) = recorded_path.parent() {
            if paths_refer_to_same_dir(recorded_wt, wt_path) {
                return Some(admin_dir);
            }
        }
    }
    None
}

fn git_dir_holds_head(wt_git_dir: &Path, head: &str) -> bool {
    let read_trimmed = |rel: &str| -> Option<String> {
        std::fs::read_to_string(wt_git_dir.join(rel))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    if read_trimmed("HEAD")
        .and_then(|h| h.strip_prefix("ref:").map(|r| r.trim().to_string()))
        .as_deref()
        == Some(head)
    {
        return true;
    }
    if read_trimmed("rebase-merge/head-name").as_deref() == Some(head)
        || read_trimmed("rebase-apply/head-name").as_deref() == Some(head)
    {
        return true;
    }
    if let Some(short_branch) = head.strip_prefix("refs/heads/") {
        if read_trimmed("BISECT_START").as_deref() == Some(short_branch) {
            return true;
        }
    }
    false
}

fn worktree_entry_holds_head(
    git_common_dir: Option<&Path>,
    entry: &GitWorktreeEntry,
    head: &str,
) -> bool {
    if entry.branch.as_deref() == Some(head) {
        return true;
    }
    resolve_worktree_git_dir(git_common_dir, &entry.path)
        .is_some_and(|wt_git_dir| git_dir_holds_head(&wt_git_dir, head))
}

fn parse_refused_fetch_worktree_path(err: &str, head: &str) -> Option<PathBuf> {
    let needle = format!("refusing to fetch into branch '{head}' checked out at '");
    for line in err.lines() {
        let Some(idx) = line.find(&needle) else {
            continue;
        };
        let rest = &line[idx + needle.len()..];
        let path_str = rest.strip_suffix('\'').unwrap_or(rest).trim();
        if !path_str.is_empty() {
            return Some(PathBuf::from(path_str));
        }
    }
    None
}

pub(super) async fn cleanup_remote_merge_worktree(
    repo_dir: &Path,
    worktrees_dir: &Path,
    wt_path: &Path,
) {
    if !is_remote_merge_worktree(worktrees_dir, wt_path) {
        return;
    }
    let wt_str = wt_path.to_string_lossy().to_string();
    let _ = run_git_capture(repo_dir, &["worktree", "unlock", &wt_str]).await;
    if wt_path.exists() {
        let _ = run_git_capture(
            repo_dir,
            &["worktree", "remove", "--force", "--force", &wt_str],
        )
        .await;
        if wt_path.exists() {
            let _ = tokio::fs::remove_dir_all(wt_path).await;
        }
    }
    let _ = run_git_capture(repo_dir, &["worktree", "prune", "--expire", "now"]).await;
    if wt_path.is_dir() {
        let _ = run_git_capture(wt_path, &["rebase", "--abort"]).await;
        let _ = run_git_capture(wt_path, &["bisect", "reset"]).await;
        let _ = run_git_capture(wt_path, &["checkout", "--detach", "--force"]).await;
    }
}

async fn find_checked_out_worktree_for_fetch(
    repo_dir: &Path,
    worktrees_dir: &Path,
    task: &OrchTask,
    head: &str,
) -> Option<PathBuf> {
    let task_wt = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(Path::new);
    let mut checked_out: Option<PathBuf> = None;
    let mut needs_prune = false;

    if let Ok(out) = run_git_capture(repo_dir, &["worktree", "list", "--porcelain"]).await {
        let git_common_dir = resolve_git_common_dir(repo_dir).await;
        for entry in parse_worktree_list_porcelain(&out) {
            if !worktree_entry_holds_head(git_common_dir.as_deref(), &entry, head) {
                continue;
            }
            let is_stale_remote_merge = is_remote_merge_worktree(worktrees_dir, &entry.path)
                && !task_wt.is_some_and(|tw| paths_refer_to_same_dir(tw, &entry.path));
            if is_stale_remote_merge {
                cleanup_remote_merge_worktree(repo_dir, worktrees_dir, &entry.path).await;
                if entry.path.is_dir()
                    && resolve_worktree_git_dir(git_common_dir.as_deref(), &entry.path)
                        .is_some_and(|wt_git_dir| git_dir_holds_head(&wt_git_dir, head))
                {
                    checked_out = Some(entry.path);
                }
            } else if !entry.path.is_dir() {
                if !entry.locked {
                    needs_prune = true;
                }
            } else {
                checked_out = Some(entry.path);
            }
        }
    }

    if needs_prune {
        let _ = run_git_capture(repo_dir, &["worktree", "prune", "--expire", "now"]).await;
    }

    if checked_out.is_none() {
        if let Some(dir) = task_wt.filter(|d| d.is_dir()) {
            if run_git_capture(dir, &["symbolic-ref", "HEAD"])
                .await
                .is_ok_and(|current| current.trim() == head)
            {
                checked_out = Some(dir.to_path_buf());
            }
        }
    }

    checked_out
}

fn is_managed_worktree(repo_dir: &Path, worktrees_dir: &Path, wt_path: &Path) -> bool {
    if paths_refer_to_same_dir(repo_dir, wt_path) {
        return false;
    }
    match (
        std::fs::canonicalize(worktrees_dir),
        std::fs::canonicalize(wt_path),
    ) {
        (Ok(root), Ok(wt)) => wt.starts_with(&root) && wt != root,
        _ => wt_path.starts_with(worktrees_dir) && wt_path != worktrees_dir,
    }
}

async fn is_worktree_clean_and_idle(repo_dir: &Path, wt_path: &Path) -> bool {
    let git_common_dir = resolve_git_common_dir(repo_dir).await;
    if let Some(wt_git_dir) = resolve_worktree_git_dir(git_common_dir.as_deref(), wt_path) {
        for marker in [
            "rebase-merge",
            "rebase-apply",
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "BISECT_START",
        ] {
            if wt_git_dir.join(marker).exists() {
                return false;
            }
        }
    }
    run_git_capture(wt_path, &["status", "--porcelain"])
        .await
        .is_ok_and(|out| out.trim().is_empty())
}

async fn fetch_branch_from_source(
    repo_dir: &Path,
    worktrees_dir: &Path,
    task: &OrchTask,
    branch: &str,
    source: &str,
) -> Result<(), String> {
    let head = format!("refs/heads/{branch}");
    let checked_out =
        find_checked_out_worktree_for_fetch(repo_dir, worktrees_dir, task, &head).await;
    // why: git refuses to fetch into a checked out branch; fast-forward first, and only reset a
    // clean Roger-managed worktree when the worker rebased or amended its branch.
    if let Some(worktree) = checked_out {
        run_git_capture(&worktree, &["fetch", source, &head]).await?;
        if let Err(err) = run_git_capture(&worktree, &["merge", "--ff-only", "FETCH_HEAD"]).await {
            if is_managed_worktree(repo_dir, worktrees_dir, &worktree)
                && is_worktree_clean_and_idle(repo_dir, &worktree).await
            {
                run_git_capture(&worktree, &["reset", "--hard", "FETCH_HEAD"]).await?;
                return Ok(());
            }
            return Err(format!(
                "branch '{branch}' is checked out at '{}' and cannot fast-forward: {err}",
                worktree.display()
            ));
        }
        return Ok(());
    }
    let refspec = format!("{head}:{head}");
    match run_git_capture(repo_dir, &["fetch", "--force", source, &refspec]).await {
        Ok(_) => Ok(()),
        Err(err) => {
            if let Some(blocking_wt) = parse_refused_fetch_worktree_path(&err, &head) {
                let task_wt = task
                    .worktree_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(Path::new);
                if is_remote_merge_worktree(worktrees_dir, &blocking_wt)
                    && !task_wt.is_some_and(|tw| paths_refer_to_same_dir(tw, &blocking_wt))
                {
                    cleanup_remote_merge_worktree(repo_dir, worktrees_dir, &blocking_wt).await;
                    run_git_capture(repo_dir, &["fetch", "--force", source, &refspec]).await?;
                    return Ok(());
                }
            }
            Err(err)
        }
    }
}

async fn run_git_bytes(repo_dir: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_dir)
        .args(args)
        .output()
        .await
        .map_err(|e| format!("git {:?} failed to start: {e}", args))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("git {:?} failed: {stderr}", args));
    }
    Ok(out.stdout)
}

async fn run_git_capture(repo_dir: &Path, args: &[&str]) -> Result<String, String> {
    let stdout = run_git_bytes(repo_dir, args).await?;
    Ok(String::from_utf8_lossy(&stdout).trim().to_string())
}

async fn collect_hub_known_shas(
    repo_dir: &Path,
    task: &OrchTask,
    project: &Project,
    branch: &str,
    synced_base_sha: Option<&str>,
) -> Vec<String> {
    let mut shas = Vec::new();
    let mut push_unique = |sha: &str| {
        let trimmed = sha.trim();
        if !trimmed.is_empty() && !shas.iter().any(|existing| existing == trimmed) {
            shas.push(trimmed.to_string());
        }
    };

    if let Ok(sha) = run_git_capture(
        repo_dir,
        &["rev-parse", "--verify", &format!("refs/heads/{branch}^{{commit}}")],
    )
    .await
    {
        push_unique(&sha);
    }

    if let Some(synced) = synced_base_sha.map(str::trim).filter(|s| !s.is_empty()) {
        if run_git_capture(repo_dir, &["cat-file", "-e", &format!("{synced}^{{commit}}")])
            .await
            .is_ok()
        {
            push_unique(synced);
        }
    }

    let base_candidates = [
        task.base_branch.as_deref(),
        project.default_branch.as_deref(),
        Some("HEAD"),
    ];
    for candidate in base_candidates
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let rev = if candidate == "HEAD" || candidate.starts_with("refs/") {
            candidate.to_string()
        } else {
            format!("refs/heads/{candidate}")
        };
        if let Ok(list) =
            run_git_capture(repo_dir, &["rev-list", "--first-parent", "-n", "64", &rev]).await
        {
            for line in list.lines() {
                push_unique(line);
            }
            break;
        }
    }

    if let Ok(head) = run_git_capture(repo_dir, &["rev-parse", "--verify", "HEAD^{commit}"]).await {
        push_unique(&head);
    }

    shas
}

async fn resolve_local_base_sha(repo_dir: &Path, base_branch: &str) -> Result<String, String> {
    let spec = format!("{base_branch}^{{commit}}");
    if let Ok(sha) = run_git_capture(repo_dir, &["rev-parse", "--verify", &spec]).await {
        if !sha.is_empty() {
            return Ok(sha);
        }
    }
    run_git_capture(repo_dir, &["rev-parse", "HEAD"]).await
}

async fn is_ancestor(repo_dir: &Path, older: &str, newer: &str) -> bool {
    run_git_capture(repo_dir, &["merge-base", "--is-ancestor", older, newer])
        .await
        .is_ok()
}

fn is_out_of_space(status: reqwest::StatusCode, body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    status == reqwest::StatusCode::INSUFFICIENT_STORAGE
        || lower.contains("no space left on device")
        || lower.contains("os error 28")
}

fn is_broken_tracking_ref_error(body: &str) -> bool {
    body.contains("show-ref: bad ref refs/remotes/")
}

async fn find_common_known_shas(
    repo_dir: &Path,
    worker_refs: &BTreeMap<String, String>,
    base_branch: &str,
) -> Vec<String> {
    const MAX_CANDIDATES: usize = 256;
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();
    let mut push_sha = |raw: &str| {
        if candidates.len() >= MAX_CANDIDATES {
            return;
        }
        let sha = raw.trim();
        if !sha.is_empty()
            && !sha.starts_with('-')
            && sha.len() <= 128
            && sha.chars().all(|c| c.is_ascii_hexdigit())
            && seen.insert(sha.to_string())
        {
            candidates.push(sha.to_string());
        }
    };

    let trimmed = base_branch.trim();
    if !trimmed.is_empty() {
        for key in [
            format!("refs/heads/{trimmed}"),
            format!("refs/remotes/origin/{trimmed}"),
        ] {
            if let Some(sha) = worker_refs.get(&key) {
                push_sha(sha);
            }
        }
    }
    for (name, sha) in worker_refs {
        if name.starts_with("refs/heads/") {
            push_sha(sha);
        }
    }
    for (name, sha) in worker_refs {
        if name.starts_with("refs/remotes/") {
            push_sha(sha);
        }
    }
    for sha in worker_refs.values() {
        push_sha(sha);
    }
    if candidates.is_empty() {
        return Vec::new();
    }

    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(repo_dir)
        .args(["cat-file", "--batch-check=%(objecttype)"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let Ok(mut child) = cmd.spawn() else {
        return Vec::new();
    };
    let mut input = String::new();
    for sha in &candidates {
        input.push_str(sha);
        input.push('\n');
    }
    let stdin_opt = child.stdin.take();
    let write_fut = async move {
        if let Some(mut stdin) = stdin_opt {
            let _ = stdin.write_all(input.as_bytes()).await;
            let _ = stdin.shutdown().await;
        }
    };
    let Ok((_, Ok(out))) = tokio::time::timeout(
        Duration::from_secs(30),
        async { tokio::join!(write_fut, child.wait_with_output()) },
    )
    .await
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    candidates
        .into_iter()
        .zip(stdout.lines())
        .filter(|(_, kind)| kind.trim() == "commit")
        .map(|(sha, _)| sha)
        .collect()
}

async fn create_git_bundle_bytes(
    repo_dir: &Path,
    base_branch: &str,
    base_sha: &str,
    known_shas: &[String],
) -> Result<Vec<u8>, String> {
    let trimmed = base_branch.trim();
    let ref_name = if trimmed.is_empty() {
        "HEAD".to_string()
    } else if trimmed.starts_with("refs/") {
        trimmed.to_string()
    } else {
        let mut resolved = None;
        for candidate in [
            format!("refs/heads/{trimmed}"),
            format!("refs/remotes/{trimmed}"),
            format!("refs/tags/{trimmed}"),
        ] {
            if run_git_capture(repo_dir, &["rev-parse", "--verify", &candidate])
                .await
                .is_ok()
            {
                resolved = Some(candidate);
                break;
            }
        }
        resolved.unwrap_or_else(|| "HEAD".to_string())
    };

    if !known_shas.is_empty() {
        if known_shas.iter().any(|sha| sha == base_sha) {
            return Ok(Vec::new());
        }
        let mut count_args: Vec<&str> = Vec::with_capacity(known_shas.len() + 4);
        count_args.extend(["rev-list", "--count", &ref_name, "--not"]);
        count_args.extend(known_shas.iter().map(String::as_str));
        if let Ok(ahead) = run_git_capture(repo_dir, &count_args).await {
            if ahead.trim() == "0" {
                return Ok(Vec::new());
            }
        }

        let mut bundle_args: Vec<&str> = Vec::with_capacity(known_shas.len() + 6);
        bundle_args.extend(["bundle", "create", "--quiet", "-", &ref_name, "--not"]);
        bundle_args.extend(known_shas.iter().map(String::as_str));
        match run_git_bytes(repo_dir, &bundle_args).await {
            Ok(bytes) => return Ok(bytes),
            Err(err) if err.to_ascii_lowercase().contains("empty bundle") => {
                return Ok(Vec::new());
            }
            Err(_) => {}
        }
    }

    run_git_bytes(repo_dir, &["bundle", "create", "--quiet", "-", &ref_name]).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::runtime::agent_registry::AgentRegistry;
    use crate::worker::protocol::{WorkerAgentCapability, WorkerCapabilities, WorkerTelemetry};

    #[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
    fn make_node(
        id: &str,
        name: &str,
        status: WorkerNodeStatus,
        active_slots: usize,
        max_slots: u32,
        cpu_pct: f32,
        ram_pct: f32,
        priority: i32,
        cached_projects: Vec<&str>,
        agents: Vec<&str>,
    ) -> WorkerNodeRecord {
        WorkerNodeRecord {
            id: id.to_string(),
            worker_id: None,
            moved_to_hub: None,
            name: name.to_string(),
            tailscale_url: "http://100.64.0.10:47822".to_string(),
            token_secret_key: worker_token_secret_key(id),
            enabled: true,
            no_project_work: false,
            auto_sync_configs: true,
            routing_priority: priority,
            max_slots_override: None,
            status,
            capabilities: WorkerCapabilities {
                build_id: None,
                commit: None,
                build_profile: None,
                commit_epoch: None,
                built_at_epoch: None,
                git_dirty: None,
                protocol_version: None,
                can_self_update: None,
                can_git_update: None,
                agents: agents
                    .into_iter()
                    .map(|a| WorkerAgentCapability {
                        id: a.to_string(),
                        available: true,
                        version: None,
                        logged_in: true,
                        problem: None,
                    })
                    .collect(),
                max_concurrent_tasks: max_slots,
                max_heavy_commands: 2,
                cached_project_ids: cached_projects.into_iter().map(str::to_string).collect(),
                supports_browser_capture: false,
                supports_projectless_tasks: true,
                supports_turbo_leads: true,
                worker_version: Some("0.1.0".to_string()),
                hostname: Some(name.to_string()),
                os: Some("macos".to_string()),
                arch: Some("arm64".to_string()),
                target: None,
                ..Default::default()
            },
            telemetry: WorkerTelemetry {
                cpu_pct,
                gpu_pct: None,
                ram_pct,
                ram_total_gb: 32.0,
                cpu_cores: 10,
                throttled_metrics: Vec::new(),
                active_slots,
                max_slots,
                active_task_ids: Vec::new(),
                ..Default::default()
            },
            synced_config_hash: None,
            synced_config_at: None,
            last_seen_at: None,
            last_error: None,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            updated_at: "2026-01-01T00:00:00Z".to_string(),
        }
    }

    fn make_task(project_id: Option<&str>) -> OrchTask {
        OrchTask {
            ticket_number: 1,
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: false,
            id: "otask_1".into(),
            title: "T".into(),
            goal: "G".into(),
            status: OrchTaskStatus::Queued,
            project_id: project_id.map(str::to_string),
            repo_id: None,
            branch: None,
            base_branch: None,
            worktree_path: None,
            agent_id: "claude".into(),
            model: "sonnet".into(),
            model_source: None,
            work_type: Some("bounded_feature".into()),
            routing_slot: Some(roger_protocol::RoutingSlot::Medium),
            base_routing_slot: Some(roger_protocol::RoutingSlot::Medium),
            slot_escalation_reason: None,
            verification_failures_on_slot: 0,
            is_writer: false,
            preferred_agent_id: None,
            preferred_model: None,
            latest_summary: String::new(),
            current_activity: None,
            error: None,
            safeguard_block: None,
            suggested_actions: Vec::new(),
            run_targets: Vec::new(),
            work_key: None,
            work_stage: "build".into(),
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
            autofix_link: None,
            queue_reason: None,
            compute_paused_at: None,
            parent_task_id: None,
            source_task_ids: Vec::new(),
            unfinished_subthreads: 0,
            waits_held: false,
            queued_messages: Vec::new(),
            clank_mode: Default::default(),
            clank: None,
            autonomy_mode: crate::orchestrator::types::AutonomyMode::Off,
            loop_config: None,
            loop_state: None,
            node_id: None,
            requested_node_id: None,
            remote_branch_sha: None,
            node_name: None,
            vault_secret_keys: Vec::new(),
            machine_run: None,
            steps: Vec::new(),
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
        }
    }

    fn make_project(id: &str, default_use_worktree: bool, path: &str) -> Project {
        Project {
            id: id.into(),
            name: id.into(),
            description: String::new(),
            path: path.into(),
            color: "#1884fc".into(),
            default_use_worktree,
            default_branch: None,
            auto_push_on_merge: false,
            auto_merge_base: true,
            linear_team_keys: Vec::new(),
            linear_project_ids: Vec::new(),
            ticket_prefix: String::new(),
            run_commands: Vec::new(),
            default_node_id: None,
            repos: Vec::new(),
            vault_secret_keys: Vec::new(),
            vault_project_id: None,
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
        }
    }

    fn make_local(active_slots: usize, max_slots: usize, cpu_pct: f32, ram_pct: f32) -> LocalNodeState {
        LocalNodeState {
            active_slots,
            max_slots,
            cpu_pct,
            ram_pct,
            gpu_pct: None,
            max_cpu_pct: 90,
            max_ram_pct: 85,
            max_gpu_pct: 85,
            metric_throttled: false,
            admission_err: None,
        }
    }

    #[test]
    fn burst_of_four_alternates_mini_and_local_for_warm_and_cold() {
        let project = make_project("proj_1", true, "/tmp/repo");
        let task = make_task(Some("proj_1"));

        for cached in [vec![], vec!["proj_1"]] {
            let mut local = make_local(0, 4, 0.0, 0.0);
            let mut nodes = vec![make_node(
                "n_mini",
                "Mini",
                WorkerNodeStatus::Online,
                0,
                4,
                0.0,
                0.0,
                100,
                cached,
                vec!["claude"],
            )];
            let mut picks = Vec::new();
            for _ in 0..4 {
                let placement = select_node_from_list_with_policy(
                    &nodes,
                    &task,
                    Some(&project),
                    &local,
                    NodeRoutingMode::Balanced,
                    false,
                );
                match &placement {
                    NodePlacement::Local => local.active_slots += 1,
                    NodePlacement::Remote(id) => {
                        let n = nodes.iter_mut().find(|n| &n.id == id).unwrap();
                        n.telemetry.active_slots += 1;
                    }
                    other @ NodePlacement::WaitForNode { .. } => panic!("unexpected placement {other:?}"),
                }
                picks.push(placement);
            }
            assert_eq!(
                picks,
                vec![
                    NodePlacement::Remote("n_mini".into()),
                    NodePlacement::Local,
                    NodePlacement::Remote("n_mini".into()),
                    NodePlacement::Local,
                ]
            );
        }
    }

    #[test]
    fn burst_of_six_distributes_proportionally_across_heterogeneous_cluster() {
        let project = make_project("proj_1", true, "/tmp/repo");
        let task = make_task(Some("proj_1"));
        let mut local = make_local(0, 4, 0.0, 0.0);
        let mut nodes = vec![
            make_node("n_studio", "Studio", WorkerNodeStatus::Online, 0, 8, 0.0, 0.0, 100, vec![], vec!["claude"]),
            make_node("n_mini", "Mini", WorkerNodeStatus::Online, 0, 2, 0.0, 0.0, 100, vec![], vec!["claude"]),
        ];
        for _ in 0..6 {
            match select_node_from_list_with_policy(
                &nodes,
                &task,
                Some(&project),
                &local,
                NodeRoutingMode::Balanced,
                false,
            ) {
                NodePlacement::Local => local.active_slots += 1,
                NodePlacement::Remote(id) => {
                    nodes
                        .iter_mut()
                        .find(|n| n.id == id)
                        .unwrap()
                        .telemetry
                        .active_slots += 1;
                }
                other @ NodePlacement::WaitForNode { .. } => panic!("unexpected placement {other:?}"),
            }
        }
        assert_eq!(nodes[0].telemetry.active_slots, 4);
        assert_eq!(nodes[1].telemetry.active_slots, 1);
        assert_eq!(local.active_slots, 1);
    }

    #[test]
    fn high_local_pressure_routes_first_auto_thread_to_idle_worker() {
        let project = make_project("proj_1", true, "/tmp/repo");
        let task = make_task(Some("proj_1"));
        let local = make_local(0, 4, 78.0, 82.0);
        let nodes = vec![make_node(
            "n_mini",
            "Mini",
            WorkerNodeStatus::Online,
            0,
            4,
            5.0,
            15.0,
            100,
            vec![],
            vec!["claude"],
        )];
        assert_eq!(
            select_node_from_list_with_policy(
                &nodes,
                &task,
                Some(&project),
                &local,
                NodeRoutingMode::Balanced,
                false,
            ),
            NodePlacement::Remote("n_mini".into())
        );

        let mut throttled_local = local.clone();
        throttled_local.metric_throttled = true;
        assert_eq!(
            select_node_from_list_with_policy(
                &[],
                &task,
                Some(&project),
                &throttled_local,
                NodeRoutingMode::Balanced,
                false,
            ),
            NodePlacement::Local
        );

        let mut capped_local = make_local(4, 4, 0.0, 0.0);
        capped_local.admission_err = Some("cap".into());
        assert!(matches!(
            select_node_from_list_with_policy(
                &[],
                &task,
                Some(&project),
                &capped_local,
                NodeRoutingMode::Balanced,
                true,
            ),
            NodePlacement::WaitForNode { node_id, .. } if node_id == "auto"
        ));
    }

    #[test]
    fn warm_repo_bonus_breaks_ties_but_busy_or_loaded_cached_never_beats_idle_cold() {
        let equal_load = vec![
            make_node("n_cold", "Alpha", WorkerNodeStatus::Online, 1, 4, 20.0, 20.0, 1, vec![], vec!["claude"]),
            make_node("n_warm", "Zeta", WorkerNodeStatus::Online, 1, 4, 20.0, 20.0, 99, vec!["proj_1"], vec!["claude"]),
        ];
        assert_eq!(rank_overflow_candidates(&equal_load, "claude", Some("proj_1"))[0].id, "n_warm");

        let busy_cached_vs_idle_cold = vec![
            make_node("n_warm_busy", "WarmBusy", WorkerNodeStatus::Online, 1, 4, 0.0, 0.0, 1, vec!["proj_1"], vec!["claude"]),
            make_node("n_cold_idle", "ColdIdle", WorkerNodeStatus::Online, 0, 4, 0.0, 0.0, 99, vec![], vec!["claude"]),
        ];
        assert_eq!(
            rank_overflow_candidates(&busy_cached_vs_idle_cold, "claude", Some("proj_1"))[0].id,
            "n_cold_idle"
        );

        let loaded_cached_vs_idle_cold = vec![
            make_node("n_warm_loaded", "WarmLoaded", WorkerNodeStatus::Online, 0, 4, 60.0, 0.0, 1, vec!["proj_1"], vec!["claude"]),
            make_node("n_cold_idle", "ColdIdle", WorkerNodeStatus::Online, 0, 4, 0.0, 0.0, 99, vec![], vec!["claude"]),
        ];
        assert_eq!(
            rank_overflow_candidates(&loaded_cached_vs_idle_cold, "claude", Some("proj_1"))[0].id,
            "n_cold_idle"
        );
    }

    #[test]
    fn routing_modes_prefer_workers_and_local_first() {
        let project = make_project("proj_1", true, "/tmp/repo");
        let task = make_task(Some("proj_1"));
        let idle_local = make_local(0, 4, 0.0, 0.0);
        let busy_worker = vec![make_node(
            "n_mini",
            "Mini",
            WorkerNodeStatus::Online,
            3,
            4,
            50.0,
            50.0,
            100,
            vec![],
            vec!["claude"],
        )];
        assert_eq!(
            select_node_from_list_with_policy(
                &busy_worker,
                &task,
                Some(&project),
                &idle_local,
                NodeRoutingMode::PreferWorkers,
                false,
            ),
            NodePlacement::Remote("n_mini".into())
        );
        assert_eq!(
            select_node_from_list_with_policy(
                &[],
                &task,
                Some(&project),
                &idle_local,
                NodeRoutingMode::PreferWorkers,
                false,
            ),
            NodePlacement::Local
        );

        let idle_worker = vec![make_node(
            "n_mini",
            "Mini",
            WorkerNodeStatus::Online,
            0,
            4,
            0.0,
            0.0,
            100,
            vec![],
            vec!["claude"],
        )];
        assert_eq!(
            select_node_from_list_with_policy(
                &idle_worker,
                &task,
                Some(&project),
                &idle_local,
                NodeRoutingMode::LocalFirst,
                false,
            ),
            NodePlacement::Local
        );

        let mut throttled = idle_local.clone();
        throttled.metric_throttled = true;
        assert_eq!(
            select_node_from_list_with_policy(
                &idle_worker,
                &task,
                Some(&project),
                &throttled,
                NodeRoutingMode::LocalFirst,
                false,
            ),
            NodePlacement::Remote("n_mini".into())
        );

        let mut capped = idle_local;
        capped.admission_err = Some("cap".into());
        assert_eq!(
            select_node_from_list_with_policy(
                &idle_worker,
                &task,
                Some(&project),
                &capped,
                NodeRoutingMode::LocalFirst,
                false,
            ),
            NodePlacement::Remote("n_mini".into())
        );
        assert_eq!(
            select_node_from_list_with_policy(
                &[],
                &task,
                Some(&project),
                &capped,
                NodeRoutingMode::LocalFirst,
                false,
            ),
            NodePlacement::Local
        );
    }

    #[test]
    fn eligibility_and_stickiness_guards_for_auto_placement() {
        let worktree_project = make_project("proj_1", true, "/tmp/repo");
        let no_wt_project = make_project("proj_1", false, "/tmp/repo");
        let empty_path_project = make_project("proj_1", true, "   ");
        let nodes = vec![make_node(
            "n_mini",
            "Mini",
            WorkerNodeStatus::Online,
            0,
            4,
            0.0,
            0.0,
            100,
            vec![],
            vec!["claude"],
        )];
        let local = make_local(0, 4, 0.0, 0.0);

        let repoless = make_task(None);
        assert_eq!(
            select_node_from_list_with_policy(
                &nodes,
                &repoless,
                None,
                &local,
                NodeRoutingMode::PreferWorkers,
                false,
            ),
            NodePlacement::Remote("n_mini".into())
        );

        let mut legacy_nodes = nodes.clone();
        legacy_nodes[0].capabilities.supports_projectless_tasks = false;
        assert_eq!(
            select_node_from_list_with_policy(
                &legacy_nodes,
                &repoless,
                None,
                &local,
                NodeRoutingMode::PreferWorkers,
                false,
            ),
            NodePlacement::Local
        );

        let base = make_task(Some("proj_1"));
        assert_eq!(
            select_node_from_list_with_policy(
                &nodes,
                &base,
                Some(&no_wt_project),
                &local,
                NodeRoutingMode::PreferWorkers,
                false,
            ),
            NodePlacement::Local
        );
        assert_eq!(
            select_node_from_list_with_policy(
                &nodes,
                &base,
                Some(&empty_path_project),
                &local,
                NodeRoutingMode::PreferWorkers,
                false,
            ),
            NodePlacement::Local
        );

        let mut turbo_lead = base.clone();
        turbo_lead.autonomy_mode = crate::orchestrator::types::AutonomyMode::Turbo;
        assert_eq!(
            select_node_from_list_with_policy(
                &nodes,
                &turbo_lead,
                Some(&worktree_project),
                &local,
                NodeRoutingMode::PreferWorkers,
                false,
            ),
            NodePlacement::Local
        );

        let mut compute_paused_local = base.clone();
        compute_paused_local.compute_paused_at = Some("2026-01-01T00:00:00Z".into());
        assert_eq!(
            select_node_from_list_with_policy(
                &nodes,
                &compute_paused_local,
                Some(&worktree_project),
                &local,
                NodeRoutingMode::PreferWorkers,
                false,
            ),
            NodePlacement::Local
        );

        let mut local_wt_task = base.clone();
        local_wt_task.worktree_path = Some("/tmp/wt/task-1".into());
        assert_eq!(
            select_node_from_list_with_policy(
                &nodes,
                &local_wt_task,
                Some(&worktree_project),
                &local,
                NodeRoutingMode::PreferWorkers,
                false,
            ),
            NodePlacement::Local
        );

        let mut subthread_with_wt = local_wt_task;
        subthread_with_wt.parent_task_id = Some("parent_1".into());
        assert_eq!(
            select_node_from_list_with_policy(
                &nodes,
                &subthread_with_wt,
                Some(&worktree_project),
                &local,
                NodeRoutingMode::PreferWorkers,
                false,
            ),
            NodePlacement::Remote("n_mini".into())
        );
    }

    #[test]
    fn overflow_ranking_uses_composite_score_and_tie_breakers() {
        let nodes = vec![
            make_node("n_prio", "Priority", WorkerNodeStatus::Online, 0, 4, 10.0, 20.0, 1, vec![], vec!["claude"]),
            make_node("n_cached_busy", "CachedBusy", WorkerNodeStatus::Online, 3, 4, 80.0, 80.0, 50, vec!["proj_1"], vec!["claude"]),
            make_node("n_cached_free", "CachedFree", WorkerNodeStatus::Online, 1, 4, 60.0, 60.0, 50, vec!["proj_1"], vec!["claude"]),
            make_node("n_offline", "Offline", WorkerNodeStatus::Offline, 0, 4, 0.0, 0.0, 0, vec!["proj_1"], vec!["claude"]),
            make_node("n_draining", "Draining", WorkerNodeStatus::Draining, 0, 4, 0.0, 0.0, 0, vec!["proj_1"], vec!["claude"]),
            make_node("n_full", "Full", WorkerNodeStatus::Online, 4, 4, 10.0, 10.0, 0, vec!["proj_1"], vec!["claude"]),
            make_node("n_wrong_agent", "WrongAgent", WorkerNodeStatus::Online, 0, 4, 10.0, 10.0, 0, vec!["proj_1"], vec!["codex"]),
        ];
        let ranked = rank_overflow_candidates(&nodes, "claude", Some("proj_1"));
        let ids: Vec<&str> = ranked.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, vec!["n_prio", "n_cached_free", "n_cached_busy"]);

        let load_tie = vec![
            make_node("n_heavy", "Heavy", WorkerNodeStatus::Online, 1, 4, 70.0, 30.0, 1, vec![], vec![]),
            make_node("n_light", "Light", WorkerNodeStatus::Online, 1, 4, 20.0, 25.0, 99, vec![], vec![]),
        ];
        let ranked_load = rank_overflow_candidates(&load_tie, "claude", None);
        assert_eq!(ranked_load[0].id, "n_light");

        let prio_tie = vec![
            make_node("n_p2", "P2", WorkerNodeStatus::Online, 1, 4, 30.0, 30.0, 20, vec![], vec![]),
            make_node("n_p1", "P1", WorkerNodeStatus::Online, 1, 4, 30.0, 30.0, 5, vec![], vec![]),
        ];
        let ranked_prio = rank_overflow_candidates(&prio_tie, "claude", None);
        assert_eq!(ranked_prio[0].id, "n_p1");
    }

    #[test]
    fn select_node_honors_sticky_requested_default_and_local_first() {
        let project = make_project("proj_1", true, "/tmp/repo");
        let nodes = vec![
            make_node("n1", "Mini", WorkerNodeStatus::Online, 0, 2, 10.0, 20.0, 10, vec![], vec!["claude"]),
            make_node("n2", "Studio", WorkerNodeStatus::Offline, 0, 4, 0.0, 0.0, 10, vec![], vec!["claude"]),
        ];
        let mut task = make_task(Some("proj_1"));

        assert_eq!(
            select_node_from_list(&nodes, &task, Some(&project), Some("cap")),
            NodePlacement::Remote("n1".into())
        );

        task.requested_node_id = Some("local".into());
        assert_eq!(
            select_node_from_list(&nodes, &task, Some(&project), Some("cap")),
            NodePlacement::Local
        );

        task.requested_node_id = Some("n2".into());
        match select_node_from_list(&nodes, &task, Some(&project), None) {
            NodePlacement::WaitForNode { node_id, reason } => {
                assert_eq!(node_id, "n2");
                assert!(reason.contains("Studio"));
            }
            other => panic!("expected WaitForNode, got {other:?}"),
        }

        task.node_id = Some("n1".into());
        assert_eq!(
            select_node_from_list(&nodes, &task, Some(&project), None),
            NodePlacement::Remote("n1".into())
        );
    }

    #[test]
    fn config_bundle_hashing_and_view_redaction() {
        let tmp = std::env::temp_dir().join(format!("roger-nodes-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Database::open(&tmp).unwrap();
        let agents = AgentRegistry::open(&tmp).unwrap();
        let state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);

        let b1 = WorkerNodeManager::build_hub_config_bundle(&state, false).unwrap();
        let b2 = WorkerNodeManager::build_hub_config_bundle(&state, false).unwrap();
        assert_eq!(b1.config_hash, b2.config_hash);
        assert_eq!(b1.config_hash.len(), 64);

        let rec = make_node("node_1", "Mini", WorkerNodeStatus::Online, 0, 2, 10.0, 20.0, 10, vec![], vec![]);
        let mut rec_with_hash = rec.clone();
        rec_with_hash.synced_config_hash = Some(b1.config_hash.clone());
        let view = WorkerNodeView::from_record(rec_with_hash, Some(b1.config_hash.clone()));
        assert!(view.config_in_sync);
        let serialized = serde_json::to_string(&view).unwrap();
        assert!(!serialized.contains("token_secret_key"));
        assert!(!serialized.contains(&rec.token_secret_key));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn the_hub_sends_its_build_to_an_idle_worker_and_the_worker_restarts() {
        let base = std::env::temp_dir().join(format!("roger-update-{}", Uuid::new_v4()));
        let (hub_dir, worker_dir) = (base.join("hub"), base.join("worker"));
        std::fs::create_dir_all(&hub_dir).unwrap();
        std::fs::create_dir_all(&worker_dir).unwrap();
        let exe = base.join("roger-backend");
        std::fs::write(&exe, "old").unwrap();
        let restarted = Arc::new(AtomicBool::new(false));
        let flag = restarted.clone();
        let target = self_update::UpdateTarget {
            exe: exe.clone(),
            restart: Arc::new(move || flag.store(true, Ordering::SeqCst)),
        };
        let token = "rgw_test_update_token_1234567890".to_string();
        let (addr, worker) = crate::worker::server::spawn_updatable_worker_for_test(
            worker_dir,
            token.clone(),
            false,
            Some(target),
        )
        .await
        .unwrap();
        let state = AppState::new_with_data_dir(
            Database::open(&hub_dir).unwrap(),
            AgentRegistry::open(&hub_dir).unwrap(),
            hub_dir.clone(),
            0,
        );
        let node = state
            .workers
            .pair_node(
                &state,
                WorkerPairReq {
                    name: "Mini".into(),
                    tailscale_url: format!("http://{addr}"),
                    pairing_token: token,
                    auto_sync_configs: false,
                    routing_priority: None,
                    max_slots_override: None,
                    projects_root: None,
                    no_project_work: None,
                },
            )
            .await
            .unwrap();
        assert!(!node.update_available);

        let build = b"#!/bin/sh\nexit 0\n".to_vec();
        let id = self_update::fingerprint(&build);
        let (progress_tx, _progress) = mpsc::channel(1);
        state.workers.active_runs.lock().await.insert(
            "otask_busy".into(),
            ActiveRemoteRun {
                node_id: node.id.clone(),
                run_id: "run".into(),
                token_hash: None,
                progress_tx,
            },
        );
        let busy = state
            .workers
            .send_build(&state, &node.id, build.clone(), &id, false)
            .await;
        assert!(busy.unwrap_err().contains("A thread is running on Mini"));
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "old");

        state.workers.active_runs.lock().await.clear();
        state
            .workers
            .send_build(&state, &node.id, build.clone(), &id, false)
            .await
            .unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), build);
        for _ in 0..100 {
            if restarted.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(restarted.load(Ordering::SeqCst));
        worker.abort();
        let _ = std::fs::remove_dir_all(base);
    }

    #[tokio::test]
    async fn end_to_end_hub_worker_pair_config_sync_and_git_roundtrip() {
        let base = std::env::temp_dir().join(format!("roger-e2e-dist-{}", Uuid::new_v4()));
        let hub_dir = base.join("hub");
        let worker_dir = base.join("worker");
        let repo_dir = base.join("repo");
        std::fs::create_dir_all(&hub_dir).unwrap();
        std::fs::create_dir_all(&worker_dir).unwrap();
        std::fs::create_dir_all(&repo_dir).unwrap();

        let run_git = |cwd: &Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(cwd)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        run_git(&repo_dir, &["init", "-b", "main"]);
        run_git(&repo_dir, &["config", "user.email", "test@roger.local"]);
        run_git(&repo_dir, &["config", "user.name", "Test User"]);
        std::fs::write(repo_dir.join("README.md"), "hello hub\n").unwrap();
        run_git(&repo_dir, &["add", "."]);
        run_git(&repo_dir, &["commit", "-m", "init"]);

        let token = "rgw_test_e2e_secret_token_123456".to_string();
        let (worker_addr, worker_handle) =
            crate::worker::server::spawn_worker_server_for_test(worker_dir.clone(), token.clone(), false)
                .await
                .unwrap();

        let hub_db = Database::open(&hub_dir).unwrap();
        let hub_agents = AgentRegistry::open(&hub_dir).unwrap();
        let state = AppState::new_with_data_dir(hub_db, hub_agents, hub_dir.clone(), 0);

        state
            .mcp
            .upsert(crate::mcp::registry::UpsertMcpServerReq {
                id: "local-notes".to_string(),
                name: "Local Notes".to_string(),
                description: "Test MCP".to_string(),
                transport: "stdio".to_string(),
                command: "echo".to_string(),
                args: vec!["ok".to_string()],
                env: HashMap::from([("NOTES_API_KEY".to_string(), "super-secret-42".to_string())]),
                url: String::new(),
                headers: HashMap::new(),
                enabled: true,
                agents: Vec::new(),
                repos: Vec::new(),
                oauth: false,
            })
            .unwrap();

        let paired = state
            .workers
            .pair_node(
                &state,
                WorkerPairReq {
                    name: "Mac Mini Test".to_string(),
                    tailscale_url: format!("http://{worker_addr}"),
                    pairing_token: token.clone(),
                    auto_sync_configs: true,
                    routing_priority: Some(50),
                    max_slots_override: Some(4),
                    projects_root: None,
                    no_project_work: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(paired.name, "Mac Mini Test");
        assert!(paired.config_in_sync);

        let worker_mcp = crate::mcp::registry::McpRegistry::open(&worker_dir).unwrap();
        assert!(worker_mcp.get("local-notes").is_some());
        assert_eq!(
            worker_mcp
                .secrets()
                .get("mcp/local-notes/env/NOTES_API_KEY")
                .unwrap()
                .as_deref(),
            Some("super-secret-42")
        );

        let project = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "Demo".to_string(),
                description: String::new(),
                path: Some(repo_dir.to_string_lossy().to_string()),
                github: None,
                color: "#1884fc".to_string(),
                default_use_worktree: Some(true),
                auto_push_on_merge: Some(false),
                auto_merge_base: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: Some("DEM".to_string()),
                run_commands: None,
                default_node_id: Some(paired.id.clone()),
                vault_secret_keys: None,
                vault_project_id: None,
            })
            .unwrap();

        let base_sha = state
            .workers
            .sync_project_to_worker(&state, &paired.id, &project, "main")
            .await
            .unwrap();
        assert!(!base_sha.is_empty());

        let wt_path = crate::worker::git_sync::ensure_task_worktree(
            &worker_dir,
            &project.id,
            "demo",
            "roger/remote-feature",
            &base_sha,
        )
        .await
        .unwrap();
        std::fs::write(wt_path.join("remote.txt"), "built on mac mini\n").unwrap();

        let task = store::create_task(
            &state.db,
            store::CreateOrchTaskParams {
                title: "Remote feature".to_string(),
                goal: "Test remote sync".to_string(),
                project_id: Some(project.id.clone()),
                branch: Some("roger/remote-feature".to_string()),
                base_branch: Some("main".to_string()),
                worktree_path: None,
                agent_id: "claude".to_string(),
                model: "sonnet-high".to_string(),
                work_key: None,
                allow_duplicate_work_key: true,
                parent_task_id: None,
                source_task_ids: Vec::new(),
                requested_node_id: Some(paired.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        let task = store::update_task(
            &state.db,
            &task.id,
            UpdateOrchTaskParams {
                node_id: Some(Some(paired.id.clone())),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();

        let exported = state
            .workers
            .export_remote_branch_to_hub(&state, &task, &project)
            .await
            .unwrap();
        assert!(exported);
        let hub_branch_file = run_git(&repo_dir, &["show", "roger/remote-feature:remote.txt"]);
        assert_eq!(hub_branch_file, "built on mac mini");

        worker_handle.abort();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn export_remote_branch_stays_incremental_when_hub_lacks_branch_and_main_advances() {
        let base = std::env::temp_dir().join(format!("roger-node-inc-{}", Uuid::new_v4()));
        let hub_dir = base.join("hub");
        let worker_dir = base.join("worker");
        let repo_dir = base.join("repo");
        std::fs::create_dir_all(&hub_dir).unwrap();
        std::fs::create_dir_all(&worker_dir).unwrap();
        std::fs::create_dir_all(&repo_dir).unwrap();

        let run_git = |dir: &Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };

        run_git(&repo_dir, &["init", "-b", "main"]);
        run_git(&repo_dir, &["config", "user.name", "Hub"]);
        run_git(&repo_dir, &["config", "user.email", "hub@example.com"]);
        let mut blob = vec![0u8; 512 * 1024];
        let mut x: u64 = 0x517c_c1b7_2722_0a95;
        for b in &mut blob {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *b = (x & 0xff) as u8;
        }
        std::fs::write(repo_dir.join("assets.bin"), &blob).unwrap();
        run_git(&repo_dir, &["add", "-A"]);
        run_git(&repo_dir, &["commit", "-m", "initial asset"]);

        let token = "rgw_inc_test_token_0123456789".to_string();
        let (worker_addr, worker_handle) =
            crate::worker::server::spawn_worker_server_for_test(worker_dir.clone(), token.clone(), false)
                .await
                .unwrap();

        let hub_db = Database::open(&hub_dir).unwrap();
        let hub_agents = AgentRegistry::open(&hub_dir).unwrap();
        let state = AppState::new_with_data_dir(hub_db, hub_agents, hub_dir.clone(), 0);

        let paired = state
            .workers
            .pair_node(
                &state,
                WorkerPairReq {
                    name: "Mac Mini Inc".to_string(),
                    tailscale_url: format!("http://{worker_addr}"),
                    pairing_token: token.clone(),
                    auto_sync_configs: false,
                    routing_priority: Some(50),
                    max_slots_override: Some(4),
                    projects_root: None,
                    no_project_work: None,
                },
            )
            .await
            .unwrap();

        let project = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "Assets".to_string(),
                description: String::new(),
                path: Some(repo_dir.to_string_lossy().to_string()),
                github: None,
                color: "#1884fc".to_string(),
                default_use_worktree: Some(true),
                auto_push_on_merge: Some(false),
                auto_merge_base: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: Some("AST".to_string()),
                run_commands: None,
                default_node_id: Some(paired.id.clone()),
                vault_secret_keys: None,
                vault_project_id: None,
            })
            .unwrap();

        let base_sha = state
            .workers
            .sync_project_to_worker(&state, &paired.id, &project, "main")
            .await
            .unwrap();

        let wt_path = crate::worker::git_sync::ensure_task_worktree(
            &worker_dir,
            &project.id,
            "assets",
            "roger/remote-delta",
            &base_sha,
        )
        .await
        .unwrap();
        std::fs::write(wt_path.join("delta.txt"), "small delta\n").unwrap();

        std::fs::write(repo_dir.join("main-1.txt"), "advance 1\n").unwrap();
        run_git(&repo_dir, &["add", "-A"]);
        run_git(&repo_dir, &["commit", "-m", "main advance 1"]);
        std::fs::write(repo_dir.join("main-2.txt"), "advance 2\n").unwrap();
        run_git(&repo_dir, &["add", "-A"]);
        run_git(&repo_dir, &["commit", "-m", "main advance 2"]);

        let task = store::create_task(
            &state.db,
            store::CreateOrchTaskParams {
                title: "Remote delta".to_string(),
                goal: "Test incremental export".to_string(),
                project_id: Some(project.id.clone()),
                branch: Some("roger/remote-delta".to_string()),
                base_branch: Some("main".to_string()),
                worktree_path: None,
                agent_id: "claude".to_string(),
                model: "sonnet-high".to_string(),
                work_key: None,
                allow_duplicate_work_key: true,
                parent_task_id: None,
                source_task_ids: Vec::new(),
                requested_node_id: Some(paired.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        let task = store::update_task(
            &state.db,
            &task.id,
            UpdateOrchTaskParams {
                node_id: Some(Some(paired.id.clone())),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();

        let known_shas =
            collect_hub_known_shas(&repo_dir, &task, &project, "roger/remote-delta", None).await;
        assert!(known_shas.contains(&base_sha));

        let resp = state
            .workers
            .http
            .post(format!(
                "http://{worker_addr}/worker/tasks/{}/export-bundle",
                task.id
            ))
            .bearer_auth(&token)
            .json(&serde_json::json!({
                "project_id": project.id,
                "branch": "roger/remote-delta",
                "base_sha": known_shas.first(),
                "known_shas": known_shas,
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), reqwest::StatusCode::OK);
        let raw_bundle = resp.bytes().await.unwrap();
        assert!(
            raw_bundle.len() < 32 * 1024,
            "expected incremental HTTP bundle, got {} bytes",
            raw_bundle.len()
        );

        assert!(!worker_dir.join("tmp").exists());
        let exported = state
            .workers
            .export_remote_branch_to_hub(&state, &task, &project)
            .await
            .unwrap();
        assert!(exported);
        assert!(!worker_dir.join("tmp").exists());
        let hub_branch_file = run_git(&repo_dir, &["show", "roger/remote-delta:delta.txt"]);
        assert_eq!(hub_branch_file, "small delta");

        worker_handle.abort();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn remote_turn_preserves_worktree_setup_error_instead_of_export_400() {
        let base = std::env::temp_dir().join(format!("roger-wt-err-{}", Uuid::new_v4()));
        let hub_dir = base.join("hub");
        let worker_dir = base.join("worker");
        let repo_dir = base.join("repo");
        let origin_dir = base.join("origin.git");
        std::fs::create_dir_all(&hub_dir).unwrap();
        std::fs::create_dir_all(&worker_dir).unwrap();
        std::fs::create_dir_all(&repo_dir).unwrap();
        std::fs::create_dir_all(&origin_dir).unwrap();

        let run_git = |cwd: &Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(cwd)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run_git(&origin_dir, &["init", "--bare", "-b", "main"]);
        run_git(&repo_dir, &["init", "-b", "main"]);
        run_git(&repo_dir, &["config", "user.email", "test@roger.local"]);
        run_git(&repo_dir, &["config", "user.name", "Test User"]);
        std::fs::write(repo_dir.join("README.md"), "hello\n").unwrap();
        run_git(&repo_dir, &["add", "."]);
        run_git(&repo_dir, &["commit", "-m", "init"]);
        let origin_str = origin_dir.to_string_lossy().to_string();
        run_git(&repo_dir, &["remote", "add", "origin", &origin_str]);
        run_git(&repo_dir, &["push", "-u", "origin", "main"]);

        let token = "rgw_test_wt_err_token_123456".to_string();
        let (worker_addr, worker_handle) =
            crate::worker::server::spawn_worker_server_for_test(worker_dir.clone(), token.clone(), false)
                .await
                .unwrap();
        std::fs::write(worker_dir.join("worktrees").join("demo"), "not-a-directory").unwrap();

        let hub_db = Database::open(&hub_dir).unwrap();
        let hub_agents = AgentRegistry::open(&hub_dir).unwrap();
        let state = AppState::new_with_data_dir(hub_db, hub_agents, hub_dir.clone(), 0);

        let paired = state
            .workers
            .pair_node(
                &state,
                WorkerPairReq {
                    name: "Mini Fail Test".to_string(),
                    tailscale_url: format!("http://{worker_addr}"),
                    pairing_token: token,
                    auto_sync_configs: false,
                    routing_priority: Some(50),
                    max_slots_override: Some(2),
                    projects_root: None,
                    no_project_work: None,
                },
            )
            .await
            .unwrap();

        let mut connected = false;
        for _ in 0..50 {
            if state
                .workers
                .send_frame(
                    &paired.id,
                    HubToWorkerFrame::TaskCancel {
                        task_id: "probe".to_string(),
                        run_id: "probe".to_string(),
                        reason: "probe".to_string(),
                    },
                )
                .await
                .is_ok()
            {
                connected = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(connected, "worker WS session did not connect");

        let project = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "Demo".to_string(),
                description: String::new(),
                path: Some(repo_dir.to_string_lossy().to_string()),
                github: None,
                color: "#1884fc".to_string(),
                default_use_worktree: Some(true),
                auto_push_on_merge: Some(false),
                auto_merge_base: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: Some("DEM".to_string()),
                run_commands: None,
                default_node_id: Some(paired.id.clone()),
                vault_secret_keys: None,
                vault_project_id: None,
            })
            .unwrap();

        let task = store::create_task(
            &state.db,
            store::CreateOrchTaskParams {
                title: "Plan: Cross-platform support".to_string(),
                goal: "Test worktree error preservation".to_string(),
                project_id: Some(project.id.clone()),
                branch: None,
                base_branch: Some("main".to_string()),
                worktree_path: None,
                agent_id: "claude".to_string(),
                model: "sonnet-high".to_string(),
                work_key: None,
                allow_duplicate_work_key: true,
                parent_task_id: None,
                source_task_ids: Vec::new(),
                requested_node_id: Some(paired.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();

        let (acp_tx, _acp_rx) = mpsc::channel(16);
        let (_cancel_tx, cancel_rx) = oneshot::channel();
        let err = state
            .workers
            .execute_remote_turn(
                state.clone(),
                task,
                "run_test_1".to_string(),
                paired.id.clone(),
                "plan something".to_string(),
                String::new(),
                acp_tx,
                cancel_rx,
            )
            .await
            .unwrap_err();

        assert!(
            !err.contains("Unknown task worktree"),
            "masked worktree error: {err}"
        );
        assert!(
            !err.contains("The worker's branch could not be brought back"),
            "masked branch export error: {err}"
        );
        assert!(
            err.contains("create "),
            "expected real ensure_task_worktree failure, got: {err}"
        );

        state.workers.disconnect_node(&paired.id).await;
        worker_handle.abort();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn linked_checkout_branch_is_pushed_and_exported_to_hub() {
        let base = std::env::temp_dir().join(format!("roger-linked-co-{}", Uuid::new_v4()));
        let hub_dir = base.join("hub");
        let worker_dir = base.join("worker");
        let repo_dir = base.join("repo");
        let origin_dir = base.join("origin.git");
        std::fs::create_dir_all(&hub_dir).unwrap();
        std::fs::create_dir_all(&worker_dir).unwrap();
        std::fs::create_dir_all(&repo_dir).unwrap();
        std::fs::create_dir_all(&origin_dir).unwrap();

        let run_git = |cwd: &Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(cwd)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        run_git(&origin_dir, &["init", "--bare", "-b", "main"]);
        run_git(&repo_dir, &["init", "-b", "main"]);
        run_git(&repo_dir, &["config", "user.email", "test@roger.local"]);
        run_git(&repo_dir, &["config", "user.name", "Test User"]);
        std::fs::write(repo_dir.join("README.md"), "hello\n").unwrap();
        run_git(&repo_dir, &["add", "."]);
        run_git(&repo_dir, &["commit", "-m", "init"]);
        let origin_str = origin_dir.to_string_lossy().to_string();
        run_git(&repo_dir, &["remote", "add", "origin", &origin_str]);
        run_git(&repo_dir, &["push", "-u", "origin", "main"]);
        let checkout_dir = base.join("checkout");
        let checkout_str = checkout_dir.to_string_lossy().to_string();
        run_git(&base, &["clone", &origin_str, &checkout_str]);

        let token = "rgw_test_linked_co_token_123456".to_string();
        let (worker_addr, worker_handle) =
            crate::worker::server::spawn_worker_server_for_test(worker_dir.clone(), token.clone(), true)
                .await
                .unwrap();

        let hub_db = Database::open(&hub_dir).unwrap();
        let hub_agents = AgentRegistry::open(&hub_dir).unwrap();
        let state = AppState::new_with_data_dir(hub_db, hub_agents, hub_dir.clone(), 0);

        let paired = state
            .workers
            .pair_node(
                &state,
                WorkerPairReq {
                    name: "Mini Linked Checkout".to_string(),
                    tailscale_url: format!("http://{worker_addr}"),
                    pairing_token: token.clone(),
                    auto_sync_configs: false,
                    routing_priority: Some(50),
                    max_slots_override: Some(2),
                    projects_root: None,
                    no_project_work: None,
                },
            )
            .await
            .unwrap();

        let mut connected = false;
        for _ in 0..50 {
            if state
                .workers
                .send_frame(
                    &paired.id,
                    HubToWorkerFrame::TaskCancel {
                        task_id: "probe".to_string(),
                        run_id: "probe".to_string(),
                        reason: "probe".to_string(),
                    },
                )
                .await
                .is_ok()
            {
                connected = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(connected, "worker WS session did not connect");

        let project = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "Demo".to_string(),
                description: String::new(),
                path: Some(repo_dir.to_string_lossy().to_string()),
                github: None,
                color: "#1884fc".to_string(),
                default_use_worktree: Some(true),
                auto_push_on_merge: Some(false),
                auto_merge_base: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: Some("DEM".to_string()),
                run_commands: None,
                default_node_id: Some(paired.id.clone()),
                ..Default::default()
            })
            .unwrap();

        let repo_id = project.main_repo().unwrap().repo_id.clone();
        assert_ne!(repo_id, project.id);
        let linked = state
            .workers
            .http
            .put(format!("http://{worker_addr}/worker/repos/{repo_id}/path"))
            .bearer_auth(&token)
            .json(&serde_json::json!({ "path": checkout_str }))
            .send()
            .await
            .unwrap();
        assert_eq!(linked.status(), reqwest::StatusCode::OK);

        let task = store::create_task(
            &state.db,
            store::CreateOrchTaskParams {
                title: "Linked checkout".to_string(),
                goal: "Bring back a branch made in a linked checkout".to_string(),
                project_id: Some(project.id.clone()),
                branch: None,
                base_branch: Some("main".to_string()),
                worktree_path: None,
                agent_id: "mock".to_string(),
                model: "mock-default".to_string(),
                work_key: None,
                allow_duplicate_work_key: true,
                parent_task_id: None,
                source_task_ids: Vec::new(),
                requested_node_id: Some(paired.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();

        let (acp_tx, _acp_rx) = mpsc::channel(16);
        let (_cancel_tx, cancel_rx) = oneshot::channel();
        state
            .workers
            .execute_remote_turn(
                state.clone(),
                task.clone(),
                "run_linked_1".to_string(),
                paired.id.clone(),
                "do something".to_string(),
                String::new(),
                acp_tx,
                cancel_rx,
            )
            .await
            .unwrap();

        let task = store::get_task(&state.db, &task.id).unwrap().unwrap();
        let branch = task.branch.clone().unwrap();
        let branch_ref = format!("refs/heads/{branch}");
        let wt_path =
            crate::worker::git_sync::worktree_path(&worker_dir, "demo", &branch).unwrap();
        run_git(&checkout_dir, &["rev-parse", "--verify", &branch_ref]);

        std::fs::write(wt_path.join("pushed.txt"), "pushed\n").unwrap();
        let pushed_sha = state
            .workers
            .push_remote_branch(&state, &paired.id, &task.id, &project.id, &branch)
            .await
            .unwrap();
        assert_eq!(run_git(&origin_dir, &["rev-parse", &branch_ref]), pushed_sha);

        run_git(&origin_dir, &["update-ref", "-d", &branch_ref]);
        std::fs::write(wt_path.join("exported.txt"), "exported\n").unwrap();
        let exported = state
            .workers
            .export_remote_branch_to_hub(&state, &task, &project)
            .await
            .unwrap();
        assert!(exported);
        assert_eq!(
            run_git(&repo_dir, &["show", &format!("{branch}:exported.txt")]),
            "exported"
        );

        state.workers.disconnect_node(&paired.id).await;
        worker_handle.abort();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn remote_sync_detached_head_and_export_detached_worktree() {
        let base = std::env::temp_dir().join(format!("roger-detached-sync-{}", Uuid::new_v4()));
        let hub_dir = base.join("hub");
        let worker_dir = base.join("worker");
        let repo_dir = base.join("repo");
        std::fs::create_dir_all(&hub_dir).unwrap();
        std::fs::create_dir_all(&worker_dir).unwrap();
        std::fs::create_dir_all(&repo_dir).unwrap();

        let run_git = |cwd: &Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(cwd)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        run_git(&repo_dir, &["init", "-b", "main"]);
        run_git(&repo_dir, &["config", "user.email", "test@roger.local"]);
        run_git(&repo_dir, &["config", "user.name", "Test User"]);
        std::fs::write(repo_dir.join("README.md"), "detached hub\n").unwrap();
        run_git(&repo_dir, &["add", "."]);
        run_git(&repo_dir, &["commit", "-m", "init"]);
        run_git(&repo_dir, &["checkout", "--detach", "HEAD"]);
        run_git(&repo_dir, &["branch", "-D", "main"]);

        let token = "rgw_test_detached_token_123456".to_string();
        let (worker_addr, worker_handle) =
            crate::worker::server::spawn_worker_server_for_test(worker_dir.clone(), token.clone(), false)
                .await
                .unwrap();

        let hub_db = Database::open(&hub_dir).unwrap();
        let hub_agents = AgentRegistry::open(&hub_dir).unwrap();
        let state = AppState::new_with_data_dir(hub_db, hub_agents, hub_dir.clone(), 0);

        let paired = state
            .workers
            .pair_node(
                &state,
                WorkerPairReq {
                    name: "Mini Detached Test".to_string(),
                    tailscale_url: format!("http://{worker_addr}"),
                    pairing_token: token,
                    auto_sync_configs: false,
                    routing_priority: Some(50),
                    max_slots_override: Some(2),
                    projects_root: None,
                    no_project_work: None,
                },
            )
            .await
            .unwrap();

        let project = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "Demo".to_string(),
                description: String::new(),
                path: Some(repo_dir.to_string_lossy().to_string()),
                github: None,
                color: "#1884fc".to_string(),
                default_use_worktree: Some(true),
                auto_push_on_merge: Some(false),
                auto_merge_base: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: Some("DEM".to_string()),
                run_commands: None,
                default_node_id: Some(paired.id.clone()),
                vault_secret_keys: None,
                vault_project_id: None,
            })
            .unwrap();

        let base_sha = state
            .workers
            .sync_project_to_worker(&state, &paired.id, &project, "main")
            .await
            .unwrap();

        let wt_path = crate::worker::git_sync::ensure_task_worktree(
            &worker_dir,
            &project.id,
            "demo",
            "roger/detached-export",
            &base_sha,
        )
        .await
        .unwrap();
        run_git(&wt_path, &["config", "user.email", "test@roger.local"]);
        run_git(&wt_path, &["config", "user.name", "Test User"]);
        std::fs::write(wt_path.join("plan.txt"), "saved before detach\n").unwrap();
        run_git(&wt_path, &["add", "."]);
        run_git(&wt_path, &["commit", "-m", "worker commit"]);
        run_git(&wt_path, &["checkout", "--detach", "HEAD"]);

        let task = store::create_task(
            &state.db,
            store::CreateOrchTaskParams {
                title: "Detached export".to_string(),
                goal: "Test export after detached worktree".to_string(),
                project_id: Some(project.id.clone()),
                branch: Some("roger/detached-export".to_string()),
                base_branch: Some("main".to_string()),
                worktree_path: None,
                agent_id: "claude".to_string(),
                model: "sonnet-high".to_string(),
                work_key: None,
                allow_duplicate_work_key: true,
                parent_task_id: None,
                source_task_ids: Vec::new(),
                requested_node_id: Some(paired.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        let task = store::update_task(
            &state.db,
            &task.id,
            UpdateOrchTaskParams {
                node_id: Some(Some(paired.id.clone())),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();

        let exported = state
            .workers
            .export_remote_branch_to_hub(&state, &task, &project)
            .await
            .unwrap();
        assert!(exported);
        let hub_file = run_git(&repo_dir, &["show", "roger/detached-export:plan.txt"]);
        assert_eq!(hub_file, "saved before detach");

        state.workers.disconnect_node(&paired.id).await;
        worker_handle.abort();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn remote_turn_runs_projectless_task_in_worker_scratch_dir() {
        let base = std::env::temp_dir().join(format!("roger-repoless-remote-{}", Uuid::new_v4()));
        let hub_dir = base.join("hub");
        let worker_dir = base.join("worker");
        std::fs::create_dir_all(&hub_dir).unwrap();
        std::fs::create_dir_all(&worker_dir).unwrap();

        let token = "rgw_test_repoless_token_123456".to_string();
        let (worker_addr, worker_handle) =
            crate::worker::server::spawn_worker_server_for_test(worker_dir.clone(), token.clone(), true)
                .await
                .unwrap();

        let hub_db = Database::open(&hub_dir).unwrap();
        let hub_agents = AgentRegistry::open(&hub_dir).unwrap();
        let state = AppState::new_with_data_dir(hub_db, hub_agents, hub_dir.clone(), 0);

        let paired = state
            .workers
            .pair_node(
                &state,
                WorkerPairReq {
                    name: "Mini Repoless Test".to_string(),
                    tailscale_url: format!("http://{worker_addr}"),
                    pairing_token: token,
                    auto_sync_configs: false,
                    routing_priority: Some(50),
                    max_slots_override: Some(2),
                    projects_root: None,
                    no_project_work: None,
                },
            )
            .await
            .unwrap();

        let mut connected = false;
        for _ in 0..50 {
            if state
                .workers
                .send_frame(
                    &paired.id,
                    HubToWorkerFrame::TaskCancel {
                        task_id: "probe".to_string(),
                        run_id: "probe".to_string(),
                        reason: "probe".to_string(),
                    },
                )
                .await
                .is_ok()
            {
                connected = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(connected, "worker WS session did not connect");

        let auto_task = store::create_task(
            &state.db,
            store::CreateOrchTaskParams {
                title: "Auto repoless check".to_string(),
                goal: "Verify auto routes project-less task to capable worker".to_string(),
                project_id: None,
                branch: None,
                base_branch: None,
                worktree_path: None,
                agent_id: "mock".to_string(),
                model: "mock-default".to_string(),
                work_key: None,
                allow_duplicate_work_key: true,
                parent_task_id: None,
                source_task_ids: Vec::new(),
                requested_node_id: None,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            WorkerNodeManager::select_node_for_task(&state, &auto_task, None, Some("local full")),
            NodePlacement::Remote(paired.id.clone())
        );
        let mut settings = state.db.get_settings().unwrap_or_default();
        settings.node_routing_mode = NodeRoutingMode::PreferWorkers;
        state.db.save_settings(&settings).unwrap();
        assert_eq!(
            WorkerNodeManager::select_node_for_task(&state, &auto_task, None, None),
            NodePlacement::Remote(paired.id.clone())
        );

        let task = store::create_task(
            &state.db,
            store::CreateOrchTaskParams {
                title: "Audit Mac Mini disk bloat".to_string(),
                goal: "Run without a project on remote worker".to_string(),
                project_id: None,
                branch: None,
                base_branch: None,
                worktree_path: None,
                agent_id: "mock".to_string(),
                model: "mock-default".to_string(),
                work_key: None,
                allow_duplicate_work_key: true,
                parent_task_id: None,
                source_task_ids: Vec::new(),
                requested_node_id: Some(paired.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            WorkerNodeManager::select_node_for_task(&state, &task, None, None),
            NodePlacement::Remote(paired.id.clone())
        );

        let (acp_tx, mut acp_rx) = mpsc::channel(64);
        let (_cancel_tx, cancel_rx) = oneshot::channel();
        state
            .workers
            .execute_remote_turn(
                state.clone(),
                task.clone(),
                "run_repoless_1".to_string(),
                paired.id.clone(),
                "Check disk usage on this machine".to_string(),
                String::new(),
                acp_tx,
                cancel_rx,
            )
            .await
            .unwrap();

        let mut output = String::new();
        while let Ok(ev) = acp_rx.try_recv() {
            if let AcpStreamEvent::Delta(chunk) = ev {
                output.push_str(&chunk);
            }
        }
        assert!(!output.trim().is_empty(), "expected streamed mock response");

        let scratch_dir = worker_dir.join("research-scratch").join(&task.id);
        assert!(scratch_dir.is_dir(), "expected scratch dir at {}", scratch_dir.display());
        assert!(
            !hub_dir.join("research-scratch").join(&task.id).exists(),
            "hub must not create local scratch dir for remote project-less task"
        );
        assert!(!worker_dir.join("repos").exists());
        assert!(
            std::fs::read_dir(worker_dir.join("worktrees"))
                .unwrap()
                .next()
                .is_none(),
            "expected no git worktrees to be created for project-less remote task"
        );

        let persisted = store::get_task(&state.db, &task.id).unwrap().unwrap();
        assert_eq!(persisted.node_id.as_deref(), Some(paired.id.as_str()));
        assert_eq!(persisted.branch, None);
        assert_eq!(persisted.base_branch, None);
        assert_eq!(persisted.remote_branch_sha, None);
        assert!(!persisted.changed_code);

        let hub_diff = super::super::merging::capture_task_git_diff(&state, &persisted).await;
        assert!(!hub_diff.available);
        assert_eq!(hub_diff.error, None);

        let worker_diff = state
            .workers
            .fetch_remote_diff(&paired.id, &task.id, None)
            .await
            .unwrap();
        assert!(!worker_diff.available);
        assert_eq!(worker_diff.error, None);

        std::fs::write(scratch_dir.join("report.txt"), "disk report\n").unwrap();
        let fetched = state
            .workers
            .fetch_remote_file(&paired.id, &task.id, "report.txt".to_string())
            .await
            .unwrap();
        assert_eq!(fetched, "disk report\n");

        let png_bytes = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        std::fs::write(scratch_dir.join("shot.png"), &png_bytes).unwrap();
        let (mime, fetched_img) = state
            .workers
            .fetch_remote_image(&state, &paired.id, &task.id, "shot.png".to_string())
            .await
            .unwrap();
        assert_eq!(mime, "image/png");
        assert_eq!(fetched_img, png_bytes);
        assert!(
            state
                .workers
                .fetch_remote_image(&state, &paired.id, &task.id, "../escape.png".to_string())
                .await
                .is_err()
        );

        state.workers.disconnect_node(&paired.id).await;
        worker_handle.abort();

        let token2 = "rgw_test_repoless_token_restart_456".to_string();
        let (worker_addr2, worker_handle2) =
            crate::worker::server::spawn_worker_server_for_test(worker_dir.clone(), token2.clone(), false)
                .await
                .unwrap();
        let restarted = state
            .workers
            .pair_node(
                &state,
                WorkerPairReq {
                    name: "Mini Repoless Restarted".to_string(),
                    tailscale_url: format!("http://{worker_addr2}"),
                    pairing_token: token2,
                    auto_sync_configs: false,
                    routing_priority: Some(50),
                    max_slots_override: Some(2),
                    projects_root: None,
                    no_project_work: None,
                },
            )
            .await
            .unwrap();
        let mut reconnected = false;
        for _ in 0..50 {
            if state
                .workers
                .send_frame(
                    &restarted.id,
                    HubToWorkerFrame::TaskCancel {
                        task_id: "probe".to_string(),
                        run_id: "probe".to_string(),
                        reason: "probe".to_string(),
                    },
                )
                .await
                .is_ok()
            {
                reconnected = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(reconnected, "restarted worker WS session did not connect");

        let fetched_after_restart = state
            .workers
            .fetch_remote_file(&restarted.id, &task.id, "report.txt".to_string())
            .await
            .unwrap();
        assert_eq!(fetched_after_restart, "disk report\n");

        let (mime_after_restart, img_after_restart) = state
            .workers
            .fetch_remote_image(&state, &restarted.id, &task.id, "shot.png".to_string())
            .await
            .unwrap();
        assert_eq!(mime_after_restart, "image/png");
        assert_eq!(img_after_restart, png_bytes);

        state
            .workers
            .cleanup_remote_task(&state, &restarted.id, &task.id)
            .await
            .unwrap();
        assert!(
            !scratch_dir.exists(),
            "expected worker scratch dir to be deleted by TaskCleanup"
        );

        let mut legacy = state.db.get_worker_node(&restarted.id).unwrap().unwrap();
        legacy.capabilities.supports_projectless_tasks = false;
        state
            .db
            .update_worker_node_runtime(
                &restarted.id,
                legacy.status,
                Some(&legacy.capabilities),
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        let (acp_tx2, _acp_rx2) = mpsc::channel(8);
        let (_cancel_tx2, cancel_rx2) = oneshot::channel();
        let fail_fast_err = state
            .workers
            .execute_remote_turn(
                state.clone(),
                task.clone(),
                "run_repoless_legacy".to_string(),
                restarted.id.clone(),
                "Should fail fast".to_string(),
                String::new(),
                acp_tx2,
                cancel_rx2,
            )
            .await
            .unwrap_err();
        assert!(
            fail_fast_err.contains("needs to be updated before it can run tasks without a project"),
            "unexpected fail-fast error: {fail_fast_err}"
        );

        state.workers.disconnect_node(&restarted.id).await;
        worker_handle2.abort();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn sync_project_to_worker_streams_incremental_and_empty_bundles_without_worker_tmp_files()
    {
        let base = std::env::temp_dir().join(format!("roger-sync-stream-{}", Uuid::new_v4()));
        let hub_dir = base.join("hub");
        let worker_dir = base.join("worker");
        let repo_dir = base.join("repo");
        std::fs::create_dir_all(&hub_dir).unwrap();
        std::fs::create_dir_all(&worker_dir).unwrap();
        std::fs::create_dir_all(&repo_dir).unwrap();

        let run_git = |cwd: &Path, args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(cwd)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };

        run_git(&repo_dir, &["init", "-b", "main"]);
        run_git(&repo_dir, &["config", "user.email", "test@roger.local"]);
        run_git(&repo_dir, &["config", "user.name", "Test User"]);
        std::fs::write(repo_dir.join("README.md"), "initial\n").unwrap();
        run_git(&repo_dir, &["add", "."]);
        run_git(&repo_dir, &["commit", "-m", "c0"]);
        let c0 = run_git(&repo_dir, &["rev-parse", "HEAD"]);
        run_git(&repo_dir, &["branch", "a-ancient", &c0]);

        let mut blob = vec![0u8; 512 * 1024];
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        for b in &mut blob {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *b = (x & 0xff) as u8;
        }
        std::fs::write(repo_dir.join("large.bin"), &blob).unwrap();
        run_git(&repo_dir, &["add", "."]);
        run_git(&repo_dir, &["commit", "-m", "c1 large"]);
        let c1 = run_git(&repo_dir, &["rev-parse", "HEAD"]);

        let token = "rgw_test_stream_bundle_token_123456".to_string();
        let (worker_addr, worker_handle) =
            crate::worker::server::spawn_worker_server_for_test(worker_dir.clone(), token.clone(), false)
                .await
                .unwrap();

        let hub_db = Database::open(&hub_dir).unwrap();
        let hub_agents = AgentRegistry::open(&hub_dir).unwrap();
        let state = AppState::new_with_data_dir(hub_db, hub_agents, hub_dir.clone(), 0);

        let paired = state
            .workers
            .pair_node(
                &state,
                WorkerPairReq {
                    name: "Mini Stream Test".to_string(),
                    tailscale_url: format!("http://{worker_addr}"),
                    pairing_token: token.clone(),
                    auto_sync_configs: false,
                    routing_priority: Some(50),
                    max_slots_override: Some(2),
                    projects_root: None,
                    no_project_work: None,
                },
            )
            .await
            .unwrap();

        let project = state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "StreamRepo".to_string(),
                description: String::new(),
                path: Some(repo_dir.to_string_lossy().to_string()),
                github: None,
                color: "#1884fc".to_string(),
                default_use_worktree: Some(true),
                auto_push_on_merge: Some(false),
                auto_merge_base: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: Some("STR".to_string()),
                run_commands: None,
                default_node_id: Some(paired.id.clone()),
                vault_secret_keys: None,
                vault_project_id: None,
            })
            .unwrap();

        let synced_c1 = state
            .workers
            .sync_project_to_worker(&state, &paired.id, &project, "main")
            .await
            .unwrap();
        assert_eq!(synced_c1, c1);
        assert!(!worker_dir.join("tmp").exists());

        let worker_bare = crate::worker::git_sync::repo_dir(&worker_dir, &project.id).unwrap();
        run_git(&worker_bare, &["update-ref", "refs/heads/a-ancient", &c0]);

        std::fs::write(repo_dir.join("small.txt"), "tiny delta\n").unwrap();
        run_git(&repo_dir, &["add", "."]);
        run_git(&repo_dir, &["commit", "-m", "c2 small"]);
        let c2 = run_git(&repo_dir, &["rev-parse", "HEAD"]);

        let worker_refs = crate::worker::git_sync::list_project_refs(&worker_dir, &project.id)
            .await
            .unwrap();
        let known_before_c2 = find_common_known_shas(&repo_dir, &worker_refs.refs, "main").await;
        let inc_bundle = create_git_bundle_bytes(&repo_dir, "main", &c2, &known_before_c2)
            .await
            .unwrap();
        assert!(
            !inc_bundle.is_empty() && inc_bundle.len() < 32 * 1024,
            "expected small incremental bundle despite a-ancient ref, got {} bytes",
            inc_bundle.len()
        );

        let synced_c2 = state
            .workers
            .sync_project_to_worker(&state, &paired.id, &project, "main")
            .await
            .unwrap();
        assert_eq!(synced_c2, c2);
        assert!(!worker_dir.join("tmp").exists());
        assert_eq!(
            run_git(&worker_bare, &["rev-parse", "refs/heads/main"]),
            c2
        );

        run_git(&repo_dir, &["reset", "--hard", &c1]);
        let worker_refs_ahead =
            crate::worker::git_sync::list_project_refs(&worker_dir, &project.id)
                .await
                .unwrap();
        let known_when_ahead =
            find_common_known_shas(&repo_dir, &worker_refs_ahead.refs, "main").await;
        let empty_bundle = create_git_bundle_bytes(&repo_dir, "main", &c1, &known_when_ahead)
            .await
            .unwrap();
        assert!(
            empty_bundle.is_empty(),
            "expected empty bundle when worker already has base commit, got {} bytes",
            empty_bundle.len()
        );

        let synced_back = state
            .workers
            .sync_project_to_worker(&state, &paired.id, &project, "main")
            .await
            .unwrap();
        assert_eq!(synced_back, c1);
        assert!(!worker_dir.join("tmp").exists());
        assert_eq!(
            run_git(&worker_bare, &["rev-parse", "refs/heads/main"]),
            c1
        );

        let bad_resp = state
            .workers
            .http
            .post(format!(
                "http://{worker_addr}/worker/repos/{}/bundle",
                project.id
            ))
            .bearer_auth(&token)
            .query(&[("base_branch", "main"), ("base_sha", c1.as_str())])
            .header("content-type", "application/octet-stream")
            .body(b"not-a-valid-bundle".to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(bad_resp.status(), reqwest::StatusCode::BAD_REQUEST);

        state.workers.disconnect_node(&paired.id).await;
        worker_handle.abort();
        let _ = std::fs::remove_dir_all(&base);
    }

    fn make_test_state_with_timings(
        retry_base_backoff: Duration,
        restart_confirm_timeout: Duration,
    ) -> (AppState, PathBuf) {
        let dir = std::env::temp_dir().join(format!("roger-autopatch-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();
        let mut state = AppState::new_with_data_dir(db, agents, dir.clone(), 0);
        state.workers = Arc::new(WorkerNodeManager::new_with_update_timings(
            retry_base_backoff,
            restart_confirm_timeout,
        ));
        (state, dir)
    }

    fn insert_worker_in_db(
        state: &AppState,
        id: &str,
        name: &str,
        url: &str,
        token: &str,
        auto_sync_configs: bool,
    ) -> WorkerNodeRecord {
        let secret_key = worker_token_secret_key(id);
        state.mcp.secrets().set(&secret_key, token).unwrap();
        let now = Utc::now().to_rfc3339();
        let rec = WorkerNodeRecord {
            id: id.to_string(),
            worker_id: None,
            moved_to_hub: None,
            name: name.to_string(),
            tailscale_url: url.to_string(),
            token_secret_key: secret_key,
            enabled: true,
            no_project_work: false,
            auto_sync_configs,
            routing_priority: 100,
            max_slots_override: None,
            status: WorkerNodeStatus::Online,
            capabilities: WorkerCapabilities {
                os: Some(std::env::consts::OS.to_string()),
                arch: Some(std::env::consts::ARCH.to_string()),
                protocol_version: Some(WORKER_PROTOCOL_VERSION),
                can_self_update: Some(true),
                max_concurrent_tasks: 2,
                ..Default::default()
            },
            telemetry: WorkerTelemetry {
                max_slots: 2,
                ..Default::default()
            },
            synced_config_hash: None,
            synced_config_at: None,
            last_seen_at: Some(now.clone()),
            last_error: None,
            created_at: now.clone(),
            updated_at: now,
        };
        state.db.insert_worker_node(&rec).unwrap();
        rec
    }

    const FOREIGN_LINUX_ARCH: &str = if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "x86_64"
    } else {
        "aarch64"
    };
    const FOREIGN_LINUX_TARGET: &str = if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "x86_64-unknown-linux-gnu"
    } else {
        "aarch64-unknown-linux-gnu"
    };

    fn make_test_heartbeat(
        node_id: &str,
        active_slots: usize,
        build_id: Option<&str>,
        protocol_version: u32,
        can_self_update: Option<bool>,
    ) -> WorkerHeartbeat {
        WorkerHeartbeat {
            node_id: node_id.to_string(),
            worker_version: "0.0.1".to_string(),
            protocol_version,
            hostname: "mini-host".to_string(),
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            target: Some(crate::worker::builds::current_target_triple().to_string()),
            build_id: build_id.map(str::to_string),
            commit: Some("abc1234".to_string()),
            can_self_update,
            can_git_update: None,
            status: WorkerNodeStatus::Online,
            capabilities: WorkerCapabilities {
                max_concurrent_tasks: 2,
                ..Default::default()
            },
            telemetry: WorkerTelemetry {
                active_slots,
                max_slots: 2,
                ..Default::default()
            },
            synced_config_hash: None,
            synced_config_at: None,
            timestamp: Utc::now().to_rfc3339(),
        }
    }

    fn stamp_hub_build() {
        self_update::install_build_stamp(self_update::BuildStamp {
            commit: Some("abcdef123456".to_string()),
            profile: Some("debug".to_string()),
            commit_epoch: Some(1_790_000_000),
            built_at_epoch: Some(1_790_000_000),
            git_dirty: Some(false),
            inputs: "",
        });
    }

    async fn spawn_mock_update_endpoint(
        status: Arc<std::sync::atomic::AtomicU16>,
        body_error: Arc<std::sync::Mutex<Option<String>>>,
        hits: Arc<std::sync::atomic::AtomicUsize>,
    ) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
        use axum::response::IntoResponse;
        use axum::routing::post;
        use axum::Router;

        let router = Router::new().route(
            "/worker/update",
            post({
                let status = status.clone();
                let body_error = body_error.clone();
                let hits = hits.clone();
                move || {
                    let status = status.clone();
                    let body_error = body_error.clone();
                    let hits = hits.clone();
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        let code = StatusCode::from_u16(status.load(Ordering::SeqCst))
                            .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
                        if code.is_success() {
                            (code, axum::Json(serde_json::json!({ "ok": true }))).into_response()
                        } else {
                            let err = body_error
                                .lock()
                                .unwrap()
                                .clone()
                                .unwrap_or_else(|| "mock error".to_string());
                            (code, axum::Json(serde_json::json!({ "error": err }))).into_response()
                        }
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        (addr, handle)
    }

    fn drain_worker_update_states(
        rx: &mut tokio::sync::broadcast::Receiver<ServerEvent>,
        node_id: &str,
    ) -> Vec<WorkerUpdateState> {
        let mut states = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if let ServerEvent::WorkersUpdated(views) = ev {
                if let Some(view) = views.into_iter().find(|v| v.id == node_id) {
                    states.push(view.update_status.state);
                }
            }
        }
        states
    }

    async fn wait_for_update_state(
        state: &AppState,
        node_id: &str,
        expected: WorkerUpdateState,
    ) -> WorkerNodeView {
        for _ in 0..100 {
            let rec = state.db.get_worker_node(node_id).unwrap().unwrap();
            let view = state.workers.view_for_record(state, rec);
            if view.update_status.state == expected {
                return view;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let rec = state.db.get_worker_node(node_id).unwrap().unwrap();
        let view = state.workers.view_for_record(state, rec);
        panic!(
            "timed out waiting for update state {:?}, got {:?}",
            expected, view.update_status
        );
    }

    #[tokio::test]
    async fn heartbeat_normalizes_identity_and_detects_missing_build_id() {
        let (state, dir) =
            make_test_state_with_timings(Duration::from_millis(20), Duration::from_millis(100));
        insert_worker_in_db(
            &state,
            "node_legacy",
            "Legacy Mini",
            "http://127.0.0.1:9",
            "tok",
            false,
        );

        let mut hb = make_test_heartbeat(
            "node_legacy",
            0,
            None,
            WORKER_PROTOCOL_VERSION,
            Some(true),
        );
        hb.worker_version = "0.9.1".to_string();
        state
            .workers
            .handle_heartbeat(&state, "node_legacy", hb)
            .await;

        let rec = state.db.get_worker_node("node_legacy").unwrap().unwrap();
        assert_eq!(rec.capabilities.worker_version.as_deref(), Some("0.9.1"));
        assert_eq!(rec.capabilities.protocol_version, Some(WORKER_PROTOCOL_VERSION));
        assert_eq!(rec.capabilities.hostname.as_deref(), Some("mini-host"));
        assert_eq!(rec.capabilities.os.as_deref(), Some(std::env::consts::OS));
        assert_eq!(rec.capabilities.arch.as_deref(), Some(std::env::consts::ARCH));
        assert_eq!(rec.capabilities.commit.as_deref(), Some("abc1234"));
        assert_eq!(rec.capabilities.can_self_update, Some(true));
        assert_eq!(rec.capabilities.build_id, None);

        let view = state.workers.view_for_record(&state, rec);
        assert!(view.update_available);
        assert_eq!(view.mismatch, Some(WorkerMismatchKind::MissingBuildId));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn updating_an_unreachable_worker_answers_that_it_is_offline() {
        let (state, dir) =
            make_test_state_with_timings(Duration::from_secs(60), Duration::from_secs(60));
        let build = self_update::build_id().unwrap().to_string();
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = reads.clone();
        state.workers.set_test_build_reader(Some(Arc::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok((b"fake-binary".to_vec(), build.clone()))
        })));
        let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", closed.local_addr().unwrap());
        drop(closed);
        insert_worker_in_db(&state, "node_gone", "omarchy", &url, "tok", false);

        let press_update = || async {
            let err = state.workers.update_node(&state, "node_gone").await.unwrap_err();
            worker_offline_reason(&err).map(str::to_string)
        };
        let offline = Some("omarchy is offline. Update it when it reconnects.".to_string());

        assert_eq!(press_update().await, offline);
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        let rec = state.db.get_worker_node("node_gone").unwrap().unwrap();
        let view = state.workers.view_for_record(&state, rec);
        assert_eq!(view.update_status.state, WorkerUpdateState::Failed);
        assert_eq!(view.update_status.error, offline);

        state
            .workers
            .mark_node_offline(&state, "node_gone", "Worker heartbeat timed out")
            .await;
        assert_eq!(press_update().await, offline);
        assert_eq!(reads.load(Ordering::SeqCst), 1);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn auto_patch_lifecycle_publishes_views_and_detects_old_build_after_restart() {
        let (state, dir) =
            make_test_state_with_timings(Duration::from_millis(25), Duration::from_millis(80));
        let hub_build_id = self_update::build_id().unwrap().to_string();
        let build_for_reader = hub_build_id.clone();
        state.workers.set_test_build_reader(Some(Arc::new(move || {
            Ok((b"fake-binary".to_vec(), build_for_reader.clone()))
        })));

        let status = Arc::new(std::sync::atomic::AtomicU16::new(200));
        let body_err = Arc::new(std::sync::Mutex::new(None));
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (addr, server) =
            spawn_mock_update_endpoint(status.clone(), body_err.clone(), hits.clone()).await;

        insert_worker_in_db(
            &state,
            "node_life",
            "Mini Life",
            &format!("http://{addr}"),
            "tok",
            true,
        );
        let mut events_rx = state.events.subscribe();

        state
            .workers
            .handle_heartbeat(
                &state,
                "node_life",
                make_test_heartbeat(
                    "node_life",
                    1,
                    Some("old_build"),
                    WORKER_PROTOCOL_VERSION,
                    Some(true),
                ),
            )
            .await;
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        assert_eq!(
            drain_worker_update_states(&mut events_rx, "node_life"),
            vec![WorkerUpdateState::WaitingForIdle]
        );

        state
            .workers
            .handle_heartbeat(
                &state,
                "node_life",
                make_test_heartbeat(
                    "node_life",
                    0,
                    Some("old_build"),
                    WORKER_PROTOCOL_VERSION,
                    Some(true),
                ),
            )
            .await;
        let restarting =
            wait_for_update_state(&state, "node_life", WorkerUpdateState::Restarting).await;
        assert_eq!(restarting.update_status.state, WorkerUpdateState::Restarting);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        let emitted = drain_worker_update_states(&mut events_rx, "node_life");
        assert!(
            emitted.contains(&WorkerUpdateState::Uploading)
                && emitted.contains(&WorkerUpdateState::Restarting),
            "expected Uploading and Restarting events, got {emitted:?}"
        );

        state
            .workers
            .handle_heartbeat(
                &state,
                "node_life",
                make_test_heartbeat(
                    "node_life",
                    0,
                    Some("old_build"),
                    WORKER_PROTOCOL_VERSION,
                    Some(true),
                ),
            )
            .await;
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        state
            .workers
            .mark_node_offline(&state, "node_life", "restarting")
            .await;
        let during_offline = state
            .workers
            .view_for_record(&state, state.db.get_worker_node("node_life").unwrap().unwrap());
        assert_eq!(
            during_offline.update_status.state,
            WorkerUpdateState::Restarting
        );
        assert_eq!(during_offline.last_error, None);

        state.workers.on_worker_reconnected(&state, "node_life");
        let after_reconnect = state
            .workers
            .view_for_record(&state, state.db.get_worker_node("node_life").unwrap().unwrap());
        assert_eq!(
            after_reconnect.update_status.state,
            WorkerUpdateState::Restarting
        );
        let _ = drain_worker_update_states(&mut events_rx, "node_life");

        state
            .workers
            .handle_heartbeat(
                &state,
                "node_life",
                make_test_heartbeat(
                    "node_life",
                    0,
                    Some(&hub_build_id),
                    WORKER_PROTOCOL_VERSION,
                    Some(true),
                ),
            )
            .await;
        let idle = state
            .workers
            .view_for_record(&state, state.db.get_worker_node("node_life").unwrap().unwrap());
        assert_eq!(idle.update_status.state, WorkerUpdateState::Idle);
        assert!(!idle.update_available);
        assert_eq!(idle.mismatch, None);
        assert_eq!(
            drain_worker_update_states(&mut events_rx, "node_life"),
            vec![WorkerUpdateState::Idle]
        );

        state
            .workers
            .handle_heartbeat(
                &state,
                "node_life",
                make_test_heartbeat(
                    "node_life",
                    0,
                    Some("old_build_2"),
                    WORKER_PROTOCOL_VERSION,
                    Some(true),
                ),
            )
            .await;
        wait_for_update_state(&state, "node_life", WorkerUpdateState::Restarting).await;
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        state
            .workers
            .mark_node_offline(&state, "node_life", "restarting")
            .await;
        state.workers.on_worker_reconnected(&state, "node_life");
        let _ = drain_worker_update_states(&mut events_rx, "node_life");

        state
            .workers
            .handle_heartbeat(
                &state,
                "node_life",
                make_test_heartbeat(
                    "node_life",
                    0,
                    Some("old_build_2"),
                    WORKER_PROTOCOL_VERSION,
                    Some(true),
                ),
            )
            .await;
        let failed = state
            .workers
            .view_for_record(&state, state.db.get_worker_node("node_life").unwrap().unwrap());
        assert_eq!(failed.update_status.state, WorkerUpdateState::Failed);
        assert_eq!(failed.update_status.attempts, 1);
        assert!(failed
            .update_status
            .error
            .as_deref()
            .unwrap_or("")
            .contains("still running the previous build"));
        assert!(failed.update_status.next_retry_at.is_some());
        assert_eq!(
            drain_worker_update_states(&mut events_rx, "node_life"),
            vec![WorkerUpdateState::Failed]
        );

        {
            let mut guard = state.workers.update_trackers.lock().unwrap();
            let tracker = guard.get_mut("node_life").unwrap();
            tracker.queued_by_user = false;
            tracker.busy_conflicts = 0;
            tracker.state = WorkerUpdateState::Restarting;
            tracker.restarting_since = Some(Instant::now() - Duration::from_millis(200));
            tracker.saw_disconnect_while_restarting = false;
        }
        state.workers.check_restarting_timeouts(&state);
        let timed_out = state
            .workers
            .view_for_record(&state, state.db.get_worker_node("node_life").unwrap().unwrap());
        assert_eq!(timed_out.update_status.state, WorkerUpdateState::Failed);
        assert!(timed_out
            .update_status
            .error
            .as_deref()
            .unwrap_or("")
            .contains("did not confirm the new build"));

        server.abort();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn auto_patch_backoff_cap_and_resets_on_reconnect_build_change_and_manual_update() {
        let (state, dir) =
            make_test_state_with_timings(Duration::from_millis(15), Duration::from_millis(100));
        let hub_build_id = self_update::build_id().unwrap().to_string();
        let build_for_reader = hub_build_id.clone();
        state.workers.set_test_build_reader(Some(Arc::new(move || {
            Ok((b"fake-binary".to_vec(), build_for_reader.clone()))
        })));

        let status = Arc::new(std::sync::atomic::AtomicU16::new(500));
        let body_err = Arc::new(std::sync::Mutex::new(Some("disk full".to_string())));
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (addr, server) =
            spawn_mock_update_endpoint(status.clone(), body_err.clone(), hits.clone()).await;

        insert_worker_in_db(
            &state,
            "node_retry",
            "Mini Retry",
            &format!("http://{addr}"),
            "tok",
            true,
        );

        let stale_hb = || {
            make_test_heartbeat(
                "node_retry",
                0,
                Some("old_build"),
                WORKER_PROTOCOL_VERSION,
                Some(true),
            )
        };

        state
            .workers
            .handle_heartbeat(&state, "node_retry", stale_hb())
            .await;
        let first_fail =
            wait_for_update_state(&state, "node_retry", WorkerUpdateState::Failed).await;
        assert_eq!(first_fail.update_status.attempts, 1);
        assert!(first_fail.update_status.next_retry_at.is_some());
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        state
            .workers
            .handle_heartbeat(&state, "node_retry", stale_hb())
            .await;
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        for expected_attempt in 2..=UPDATE_MAX_AUTO_ATTEMPTS {
            {
                let mut guard = state.workers.update_trackers.lock().unwrap();
                let tracker = guard.get_mut("node_retry").unwrap();
                tracker.next_retry_at = Some(Instant::now() - Duration::from_millis(1));
            }
            state
                .workers
                .handle_heartbeat(&state, "node_retry", stale_hb())
                .await;
            for _ in 0..100 {
                let rec = state.db.get_worker_node("node_retry").unwrap().unwrap();
                let view = state.workers.view_for_record(&state, rec);
                if view.update_status.state == WorkerUpdateState::Failed
                    && view.update_status.attempts == expected_attempt
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let view = state.workers.view_for_record(
                &state,
                state.db.get_worker_node("node_retry").unwrap().unwrap(),
            );
            assert_eq!(view.update_status.attempts, expected_attempt);
            if expected_attempt < UPDATE_MAX_AUTO_ATTEMPTS {
                assert!(view.update_status.next_retry_at.is_some());
            } else {
                assert!(view.update_status.next_retry_at.is_none());
            }
        }
        assert_eq!(hits.load(Ordering::SeqCst), UPDATE_MAX_AUTO_ATTEMPTS as usize);

        state
            .workers
            .handle_heartbeat(&state, "node_retry", stale_hb())
            .await;
        tokio::time::sleep(Duration::from_millis(25)).await;
        assert_eq!(hits.load(Ordering::SeqCst), UPDATE_MAX_AUTO_ATTEMPTS as usize);

        state.workers.on_worker_reconnected(&state, "node_retry");
        let after_reconnect = state.workers.view_for_record(
            &state,
            state.db.get_worker_node("node_retry").unwrap().unwrap(),
        );
        assert_eq!(after_reconnect.update_status.state, WorkerUpdateState::Idle);
        assert_eq!(after_reconnect.update_status.attempts, 0);
        assert_eq!(after_reconnect.update_status.next_retry_at, None);

        {
            let mut guard = state.workers.update_trackers.lock().unwrap();
            let tracker = guard.get_mut("node_retry").unwrap();
            tracker.state = WorkerUpdateState::Failed;
            tracker.attempts = UPDATE_MAX_AUTO_ATTEMPTS;
            tracker.target_build_id = Some("previous_hub_build".to_string());
        }
        let rec = state.db.get_worker_node("node_retry").unwrap().unwrap();
        let next_hub = WorkerHubBuildInfo {
            version: env!("CARGO_PKG_VERSION").to_string(),
            commit: None,
            build_id: Some(hub_build_id.clone()),
            build_profile: None,
            commit_epoch: None,
            built_at_epoch: None,
            git_dirty: None,
            protocol_version: WORKER_PROTOCOL_VERSION,
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
        };
        state
            .workers
            .reconcile_auto_update(&state, &rec, &next_hub, WorkerMismatchKind::BuildMismatch)
            .await;
        let after_hub_change =
            wait_for_update_state(&state, "node_retry", WorkerUpdateState::Failed).await;
        assert_eq!(after_hub_change.update_status.attempts, 1);
        assert_eq!(
            hits.load(Ordering::SeqCst),
            UPDATE_MAX_AUTO_ATTEMPTS as usize + 1
        );

        {
            let mut guard = state.workers.update_trackers.lock().unwrap();
            let tracker = guard.get_mut("node_retry").unwrap();
            tracker.state = WorkerUpdateState::Failed;
            tracker.attempts = UPDATE_MAX_AUTO_ATTEMPTS;
            tracker.next_retry_at = Some(Instant::now() + Duration::from_secs(60));
        }
        status.store(200, Ordering::SeqCst);
        let manual_view = state
            .workers
            .update_node(&state, "node_retry")
            .await
            .unwrap();
        assert_eq!(
            manual_view.update_status.state,
            WorkerUpdateState::Restarting
        );
        assert_eq!(manual_view.update_status.attempts, 0);
        assert_eq!(
            hits.load(Ordering::SeqCst),
            UPDATE_MAX_AUTO_ATTEMPTS as usize + 2
        );

        server.abort();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn http_404_and_501_mark_unsupported_without_retry_loops() {
        let (state, dir) =
            make_test_state_with_timings(Duration::from_millis(10), Duration::from_millis(100));
        let hub_build_id = self_update::build_id().unwrap().to_string();
        let build_for_reader = hub_build_id.clone();
        state.workers.set_test_build_reader(Some(Arc::new(move || {
            Ok((b"fake-binary".to_vec(), build_for_reader.clone()))
        })));

        let status = Arc::new(std::sync::atomic::AtomicU16::new(404));
        let body_err = Arc::new(std::sync::Mutex::new(Some("not found".to_string())));
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (addr, server) =
            spawn_mock_update_endpoint(status.clone(), body_err.clone(), hits.clone()).await;

        insert_worker_in_db(
            &state,
            "node_unsup",
            "Old Worker",
            &format!("http://{addr}"),
            "tok",
            true,
        );

        let stale_hb = || {
            make_test_heartbeat(
                "node_unsup",
                0,
                Some("old_build"),
                WORKER_PROTOCOL_VERSION,
                Some(true),
            )
        };

        state
            .workers
            .handle_heartbeat(&state, "node_unsup", stale_hb())
            .await;
        let view_404 =
            wait_for_update_state(&state, "node_unsup", WorkerUpdateState::Unsupported).await;
        assert!(view_404
            .update_status
            .error
            .as_deref()
            .unwrap_or("")
            .contains("404"));
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        for _ in 0..3 {
            state
                .workers
                .handle_heartbeat(&state, "node_unsup", stale_hb())
                .await;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        status.store(501, Ordering::SeqCst);
        *body_err.lock().unwrap() = Some("self-update disabled".to_string());
        let err_501 = state
            .workers
            .update_node(&state, "node_unsup")
            .await
            .unwrap_err();
        assert!(err_501.contains("501"));
        let view_501 = state.workers.view_for_record(
            &state,
            state.db.get_worker_node("node_unsup").unwrap().unwrap(),
        );
        assert_eq!(view_501.update_status.state, WorkerUpdateState::Unsupported);
        assert!(view_501
            .update_status
            .error
            .as_deref()
            .unwrap_or("")
            .contains("501"));
        assert_eq!(hits.load(Ordering::SeqCst), 2);

        for _ in 0..3 {
            state
                .workers
                .handle_heartbeat(&state, "node_unsup", stale_hb())
                .await;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 2);

        status.store(409, Ordering::SeqCst);
        *body_err.lock().unwrap() = Some("running task".to_string());
        let err_409 = state
            .workers
            .update_node(&state, "node_unsup")
            .await
            .unwrap_err();
        assert!(err_409.contains("409"));
        let view_409 = state.workers.view_for_record(
            &state,
            state.db.get_worker_node("node_unsup").unwrap().unwrap(),
        );
        assert_eq!(
            view_409.update_status.state,
            WorkerUpdateState::WaitingForIdle
        );

        server.abort();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn http_409_from_worker_backs_off_auto_updates_and_remote_exec_marks_worker_busy() {
        let (state, dir) =
            make_test_state_with_timings(Duration::from_secs(60), Duration::from_secs(60));
        let hub_build_id = self_update::build_id().unwrap().to_string();
        let build_for_reader = hub_build_id.clone();
        state.workers.set_test_build_reader(Some(Arc::new(move || {
            Ok((b"fake-binary".to_vec(), build_for_reader.clone()))
        })));

        let status = Arc::new(std::sync::atomic::AtomicU16::new(409));
        let body_err = Arc::new(std::sync::Mutex::new(Some(
            "A thread is running on this worker.".to_string(),
        )));
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (addr, server) =
            spawn_mock_update_endpoint(status.clone(), body_err.clone(), hits.clone()).await;

        insert_worker_in_db(
            &state,
            "node_busy",
            "Mac Mini",
            &format!("http://{addr}"),
            "tok",
            true,
        );

        let stale_hb = || {
            make_test_heartbeat(
                "node_busy",
                0,
                Some("old_build"),
                WORKER_PROTOCOL_VERSION,
                Some(true),
            )
        };

        state
            .workers
            .handle_heartbeat(&state, "node_busy", stale_hb())
            .await;
        let waiting =
            wait_for_update_state(&state, "node_busy", WorkerUpdateState::WaitingForIdle).await;
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert!(waiting.update_status.next_retry_at.is_some());
        let first_backoff = {
            let guard = state.workers.update_trackers.lock().unwrap();
            let tracker = guard.get("node_busy").unwrap();
            assert_eq!(tracker.busy_conflicts, 1);
            tracker.next_retry_at.unwrap().saturating_duration_since(Instant::now())
        };

        for _ in 0..3 {
            state
                .workers
                .handle_heartbeat(&state, "node_busy", stale_hb())
                .await;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        {
            let mut guard = state.workers.update_trackers.lock().unwrap();
            let tracker = guard.get_mut("node_busy").unwrap();
            tracker.next_retry_at = Some(Instant::now() - Duration::from_millis(1));
        }
        state
            .workers
            .handle_heartbeat(&state, "node_busy", stale_hb())
            .await;
        for _ in 0..100 {
            if hits.load(Ordering::SeqCst) >= 2 {
                let guard = state.workers.update_trackers.lock().unwrap();
                if guard
                    .get("node_busy")
                    .is_some_and(|t| t.state == WorkerUpdateState::WaitingForIdle && t.busy_conflicts == 2)
                {
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let second_backoff = {
            let guard = state.workers.update_trackers.lock().unwrap();
            let tracker = guard.get("node_busy").unwrap();
            assert_eq!(tracker.state, WorkerUpdateState::WaitingForIdle);
            assert_eq!(tracker.busy_conflicts, 2);
            tracker.next_retry_at.unwrap().saturating_duration_since(Instant::now())
        };
        assert!(
            second_backoff > first_backoff,
            "expected exponential backoff on repeated 409: first={first_backoff:?}, second={second_backoff:?}"
        );

        status.store(200, Ordering::SeqCst);
        {
            let mut guard = state.workers.update_trackers.lock().unwrap();
            let tracker = guard.get_mut("node_busy").unwrap();
            tracker.next_retry_at = Some(Instant::now() - Duration::from_millis(1));
        }

        let exec_guard = state.workers.track_remote_exec(&state, "node_busy");
        let during_exec = state.workers.view_for_record(
            &state,
            state.db.get_worker_node("node_busy").unwrap().unwrap(),
        );
        assert_eq!(during_exec.telemetry.running_execs, 1);

        state
            .workers
            .handle_heartbeat(&state, "node_busy", stale_hb())
            .await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 2);

        drop(exec_guard);
        let after_exec = state.workers.view_for_record(
            &state,
            state.db.get_worker_node("node_busy").unwrap().unwrap(),
        );
        assert_eq!(after_exec.telemetry.running_execs, 0);

        state
            .workers
            .handle_heartbeat(&state, "node_busy", stale_hb())
            .await;
        let restarting =
            wait_for_update_state(&state, "node_busy", WorkerUpdateState::Restarting).await;
        assert_eq!(restarting.update_status.state, WorkerUpdateState::Restarting);
        assert_eq!(hits.load(Ordering::SeqCst), 3);

        server.abort();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn hub_rebuilt_error_sets_failed_publishes_views_and_does_not_retry() {
        let (state, dir) =
            make_test_state_with_timings(Duration::from_millis(10), Duration::from_millis(100));
        let read_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = read_calls.clone();
        state.workers.set_test_build_reader(Some(Arc::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
            Err(self_update::HUB_REBUILT_ERR.to_string())
        })));

        insert_worker_in_db(
            &state,
            "node_rebuilt",
            "Mini Rebuilt",
            "http://127.0.0.1:9",
            "tok",
            true,
        );
        let mut events_rx = state.events.subscribe();

        let err = state
            .workers
            .update_node(&state, "node_rebuilt")
            .await
            .unwrap_err();
        assert_eq!(err, self_update::HUB_REBUILT_ERR);
        assert_eq!(read_calls.load(Ordering::SeqCst), 1);

        let view = state.workers.view_for_record(
            &state,
            state.db.get_worker_node("node_rebuilt").unwrap().unwrap(),
        );
        assert_eq!(view.update_status.state, WorkerUpdateState::Failed);
        assert_eq!(
            view.update_status.error.as_deref(),
            Some(self_update::HUB_REBUILT_ERR)
        );
        assert_eq!(view.update_status.next_retry_at, None);

        let emitted = drain_worker_update_states(&mut events_rx, "node_rebuilt");
        assert_eq!(
            emitted,
            vec![WorkerUpdateState::Uploading, WorkerUpdateState::Failed]
        );

        for _ in 0..3 {
            state
                .workers
                .handle_heartbeat(
                    &state,
                    "node_rebuilt",
                    make_test_heartbeat(
                        "node_rebuilt",
                        0,
                        Some("old_build"),
                        WORKER_PROTOCOL_VERSION,
                        Some(true),
                    ),
                )
                .await;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
        assert_eq!(read_calls.load(Ordering::SeqCst), 1);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn protocol_mismatch_refuses_auto_and_explicit_scheduling_until_updated() {
        let project = make_project("proj_1", true, "/tmp/repo");
        let local = make_local(0, 4, 0.0, 0.0);

        let mut old_node = make_node(
            "n_old",
            "OldMini",
            WorkerNodeStatus::Online,
            0,
            4,
            0.0,
            0.0,
            10,
            vec!["proj_1"],
            vec!["claude"],
        );
        old_node.capabilities.protocol_version = Some(WORKER_PROTOCOL_VERSION - 1);

        let mut ok_node = make_node(
            "n_ok",
            "FreshMini",
            WorkerNodeStatus::Online,
            0,
            4,
            0.0,
            0.0,
            100,
            vec![],
            vec!["claude"],
        );
        ok_node.capabilities.protocol_version = Some(WORKER_PROTOCOL_VERSION);

        assert!(rank_overflow_candidates(&[old_node.clone()], "claude", Some("proj_1")).is_empty());
        let ranked = rank_overflow_candidates(
            &[old_node.clone(), ok_node.clone()],
            "claude",
            Some("proj_1"),
        );
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].id, "n_ok");

        let auto_task = make_task(Some("proj_1"));
        assert_eq!(
            select_node_from_list_with_policy(
                &[old_node.clone()],
                &auto_task,
                Some(&project),
                &local,
                NodeRoutingMode::PreferWorkers,
                false,
            ),
            NodePlacement::Local
        );

        let mut explicit_task = make_task(Some("proj_1"));
        explicit_task.requested_node_id = Some("n_old".into());
        assert_eq!(
            select_node_from_list_with_policy(
                &[old_node.clone(), ok_node.clone()],
                &explicit_task,
                Some(&project),
                &local,
                NodeRoutingMode::Balanced,
                false,
            ),
            NodePlacement::WaitForNode {
                node_id: "n_old".to_string(),
                reason: format!(
                    "Waiting for OldMini (protocol v{} != hub v{} — update required)",
                    WORKER_PROTOCOL_VERSION - 1,
                    WORKER_PROTOCOL_VERSION
                ),
            }
        );

        let (state, dir) =
            make_test_state_with_timings(Duration::from_millis(20), Duration::from_millis(100));
        insert_worker_in_db(
            &state,
            "node_proto",
            "Proto Mini",
            "http://127.0.0.1:9",
            "tok",
            false,
        );
        state
            .workers
            .handle_heartbeat(
                &state,
                "node_proto",
                make_test_heartbeat(
                    "node_proto",
                    0,
                    Some("old_build"),
                    WORKER_PROTOCOL_VERSION - 1,
                    Some(true),
                ),
            )
            .await;
        assert!(!state.workers.has_eligible_capacity(&state));

        let hub_build_id = self_update::build_id().unwrap().to_string();
        state
            .workers
            .handle_heartbeat(
                &state,
                "node_proto",
                make_test_heartbeat(
                    "node_proto",
                    0,
                    Some(&hub_build_id),
                    WORKER_PROTOCOL_VERSION,
                    Some(true),
                ),
            )
            .await;
        assert!(state.workers.has_eligible_capacity(&state));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn cross_target_missing_linux_build_marks_unsupported_with_message() {
        let (state, dir) =
            make_test_state_with_timings(Duration::from_millis(20), Duration::from_millis(100));
        insert_worker_in_db(
            &state,
            "node_linux",
            "Linux Box",
            "http://127.0.0.1:9",
            "tok",
            true,
        );

        let mut hb = make_test_heartbeat(
            "node_linux",
            0,
            Some("linux_old_sha"),
            WORKER_PROTOCOL_VERSION,
            Some(true),
        );
        hb.os = "linux".to_string();
        hb.arch = FOREIGN_LINUX_ARCH.to_string();
        hb.target = Some(FOREIGN_LINUX_TARGET.to_string());

        state
            .workers
            .handle_heartbeat(&state, "node_linux", hb)
            .await;

        let rec = state.db.get_worker_node("node_linux").unwrap().unwrap();
        assert_eq!(rec.capabilities.os.as_deref(), Some("linux"));
        assert_eq!(rec.capabilities.arch.as_deref(), Some(FOREIGN_LINUX_ARCH));
        assert_eq!(
            rec.capabilities.target.as_deref(),
            Some(FOREIGN_LINUX_TARGET)
        );

        let view = state.workers.view_for_record(&state, rec.clone());
        assert!(view.update_available);
        assert_eq!(view.mismatch, Some(WorkerMismatchKind::PlatformMismatch));
        assert_eq!(view.update_status.state, WorkerUpdateState::Unsupported);
        assert_eq!(
            view.update_status.error.as_deref(),
            Some("This Roger has no Linux build.")
        );

        let fresh_view = WorkerNodeView::from_record(rec, None);
        assert_eq!(
            fresh_view.update_status.state,
            WorkerUpdateState::Unsupported
        );
        assert_eq!(
            fresh_view.update_status.error.as_deref(),
            Some("This Roger has no Linux build.")
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cross_os_config_bundle_strips_cli_paths_and_same_os_preserves_them() {
        let (state, dir) =
            make_test_state_with_timings(Duration::from_millis(20), Duration::from_millis(100));
        let mut settings = state.db.get_settings().unwrap();
        settings.claude_cli_path = "/opt/homebrew/bin/claude".to_string();
        settings.antigravity_cli_path = "/Users/dev/.local/bin/agy".to_string();
        state.db.save_settings(&settings).unwrap();

        let same_os = WorkerNodeManager::build_hub_config_bundle_for_worker(
            &state,
            false,
            Some(std::env::consts::OS),
        )
        .unwrap();
        assert_eq!(same_os.settings.claude_cli_path, "/opt/homebrew/bin/claude");
        assert_eq!(
            same_os.settings.antigravity_cli_path,
            "/Users/dev/.local/bin/agy"
        );

        let other_os = if std::env::consts::OS == "linux" {
            "macos"
        } else {
            "linux"
        };
        let cross_os = WorkerNodeManager::build_hub_config_bundle_for_worker(
            &state,
            false,
            Some(other_os),
        )
        .unwrap();
        assert!(cross_os.settings.claude_cli_path.is_empty());
        assert!(cross_os.settings.antigravity_cli_path.is_empty());
        assert_ne!(same_os.config_hash, cross_os.config_hash);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn classify_mismatch_protects_manual_builds_and_detects_hub_newer() {
        let base_hub = || WorkerHubBuildInfo {
            version: "0.1.0-alpha.1".to_string(),
            commit: Some("aaaa11112222".to_string()),
            build_id: Some("hub_build".to_string()),
            build_profile: Some("debug".to_string()),
            commit_epoch: Some(1_700_000_100),
            built_at_epoch: Some(1_700_000_500),
            git_dirty: Some(false),
            protocol_version: WORKER_PROTOCOL_VERSION,
            os: "macos".to_string(),
            arch: "aarch64".to_string(),
        };

        let base_caps = || WorkerCapabilities {
            worker_version: Some("0.1.0-alpha.1".to_string()),
            os: Some("macos".to_string()),
            arch: Some("aarch64".to_string()),
            build_id: Some("worker_build".to_string()),
            commit: Some("aaaa11112222".to_string()),
            build_profile: Some("debug".to_string()),
            commit_epoch: Some(1_700_000_100),
            built_at_epoch: Some(1_700_000_500),
            git_dirty: Some(false),
            protocol_version: Some(WORKER_PROTOCOL_VERSION),
            can_self_update: Some(true),
            ..Default::default()
        };

        let hub = base_hub();
        let mut caps = base_caps();
        caps.build_profile = Some("release".to_string());
        caps.built_at_epoch = Some(1_700_000_200);
        assert_eq!(
            self_update::classify_mismatch(&caps, &hub),
            Some(WorkerMismatchKind::DifferentProfile)
        );

        let mut dirty_same_commit = base_caps();
        dirty_same_commit.build_profile = Some("release".to_string());
        dirty_same_commit.git_dirty = Some(true);
        dirty_same_commit.built_at_epoch = Some(1_700_000_200);
        assert_eq!(
            self_update::classify_mismatch(&dirty_same_commit, &hub),
            Some(WorkerMismatchKind::DifferentProfile)
        );

        let mut worker_newer_semver = base_caps();
        worker_newer_semver.worker_version = Some("0.1.0".to_string());
        assert_eq!(
            self_update::classify_mismatch(&worker_newer_semver, &hub),
            Some(WorkerMismatchKind::WorkerNewer)
        );

        let mut worker_newer_commit = base_caps();
        worker_newer_commit.commit = Some("bbbb33334444".to_string());
        worker_newer_commit.commit_epoch = Some(1_700_000_200);
        assert_eq!(
            self_update::classify_mismatch(&worker_newer_commit, &hub),
            Some(WorkerMismatchKind::WorkerNewer)
        );

        let mut worker_newer_built_at = base_caps();
        worker_newer_built_at.built_at_epoch = Some(1_700_000_900);
        assert_eq!(
            self_update::classify_mismatch(&worker_newer_built_at, &hub),
            Some(WorkerMismatchKind::WorkerNewer)
        );

        let mut hub_newer_commit = base_caps();
        hub_newer_commit.commit = Some("999900001111".to_string());
        hub_newer_commit.commit_epoch = Some(1_700_000_050);
        assert_eq!(
            self_update::classify_mismatch(&hub_newer_commit, &hub),
            Some(WorkerMismatchKind::BuildMismatch)
        );

        let mut legacy_worker = base_caps();
        legacy_worker.commit = None;
        legacy_worker.build_profile = None;
        legacy_worker.commit_epoch = None;
        legacy_worker.built_at_epoch = None;
        legacy_worker.git_dirty = None;
        assert_eq!(
            self_update::classify_mismatch(&legacy_worker, &hub),
            Some(WorkerMismatchKind::BuildMismatch)
        );

        let mut ambiguous_worker = base_caps();
        ambiguous_worker.commit = Some("cccc55556666".to_string());
        ambiguous_worker.commit_epoch = None;
        ambiguous_worker.built_at_epoch = None;
        assert_eq!(
            self_update::classify_mismatch(&ambiguous_worker, &hub),
            Some(WorkerMismatchKind::DifferentBuild)
        );

        let mut cross_platform_clean = base_caps();
        cross_platform_clean.os = Some("linux".to_string());
        assert_eq!(self_update::classify_mismatch(&cross_platform_clean, &hub), None);

        let mut cross_platform_dirty = cross_platform_clean;
        cross_platform_dirty.git_dirty = Some(true);
        assert_eq!(
            self_update::classify_mismatch(&cross_platform_dirty, &hub),
            Some(WorkerMismatchKind::PlatformMismatch)
        );
    }

    #[tokio::test]
    async fn reconcile_auto_update_protects_manual_builds_while_allowing_manual_update() {
        stamp_hub_build();
        let (state, dir) =
            make_test_state_with_timings(Duration::from_millis(15), Duration::from_millis(80));
        let hub_build_id = self_update::build_id().unwrap().to_string();
        let build_for_reader = hub_build_id.clone();
        state.workers.set_test_build_reader(Some(Arc::new(move || {
            Ok((b"fake-binary".to_vec(), build_for_reader.clone()))
        })));

        let status = Arc::new(std::sync::atomic::AtomicU16::new(200));
        let body_err = Arc::new(std::sync::Mutex::new(None));
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (addr, server) =
            spawn_mock_update_endpoint(status.clone(), body_err.clone(), hits.clone()).await;

        insert_worker_in_db(
            &state,
            "node_protected",
            "Protected Mini",
            &format!("http://{addr}"),
            "tok",
            true,
        );
        let rec = state
            .db
            .get_worker_node("node_protected")
            .unwrap()
            .unwrap();
        let hub = WorkerHubBuildInfo {
            version: env!("CARGO_PKG_VERSION").to_string(),
            commit: Some("aaaa11112222".to_string()),
            build_id: Some(hub_build_id.clone()),
            build_profile: Some("debug".to_string()),
            commit_epoch: Some(1_700_000_100),
            built_at_epoch: Some(1_700_000_500),
            git_dirty: Some(false),
            protocol_version: WORKER_PROTOCOL_VERSION,
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
        };

        let mut events_rx = state.events.subscribe();
        for kind in [
            WorkerMismatchKind::DifferentProfile,
            WorkerMismatchKind::WorkerNewer,
            WorkerMismatchKind::DifferentBuild,
        ] {
            {
                let mut guard = state.workers.update_trackers.lock().unwrap();
                let tracker = guard
                    .entry("node_protected".to_string())
                    .or_insert_with(|| NodeUpdateTracker::new(Some(hub_build_id.clone())));
                tracker.state = WorkerUpdateState::WaitingForIdle;
                tracker.error = Some("stale error".to_string());
            }
            let _ = drain_worker_update_states(&mut events_rx, "node_protected");

            let published = state
                .workers
                .reconcile_auto_update(&state, &rec, &hub, kind)
                .await;
            assert!(published, "expected publish when resetting tracker for {kind:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert_eq!(hits.load(Ordering::SeqCst), 0);

            let view = state.workers.view_for_record(
                &state,
                state.db.get_worker_node("node_protected").unwrap().unwrap(),
            );
            assert_eq!(view.update_status.state, WorkerUpdateState::Idle);
            assert_eq!(view.update_status.error, None);
            assert_eq!(
                drain_worker_update_states(&mut events_rx, "node_protected"),
                vec![WorkerUpdateState::Idle]
            );
        }

        let manual_view = state
            .workers
            .update_node(&state, "node_protected")
            .await
            .unwrap();
        assert_eq!(
            manual_view.update_status.state,
            WorkerUpdateState::Restarting
        );
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        state
            .workers
            .mark_node_offline(&state, "node_protected", "restarting")
            .await;
        state.workers.on_worker_reconnected(&state, "node_protected");
        state
            .workers
            .reconcile_auto_update(&state, &rec, &hub, WorkerMismatchKind::DifferentProfile)
            .await;
        let failed_after_manual = state.workers.view_for_record(
            &state,
            state.db.get_worker_node("node_protected").unwrap().unwrap(),
        );
        assert_eq!(
            failed_after_manual.update_status.state,
            WorkerUpdateState::Failed
        );

        state.db.delete_worker_node("node_protected").unwrap();
        insert_worker_in_db(
            &state,
            "node_older",
            "Older Mini",
            &format!("http://{addr}"),
            "tok",
            true,
        );
        let mut older_hb = make_test_heartbeat(
            "node_older",
            0,
            Some("older_build"),
            WORKER_PROTOCOL_VERSION,
            Some(true),
        );
        older_hb.worker_version = env!("CARGO_PKG_VERSION").to_string();
        older_hb.commit = Some("000011112222".to_string());
        older_hb.capabilities.commit_epoch = Some(1);
        older_hb.capabilities.build_profile = self_update::build_profile();
        older_hb.capabilities.git_dirty = Some(false);
        state
            .workers
            .handle_heartbeat(&state, "node_older", older_hb)
            .await;
        wait_for_update_state(&state, "node_older", WorkerUpdateState::Restarting).await;
        assert_eq!(hits.load(Ordering::SeqCst), 2);

        state.db.delete_worker_node("node_older").unwrap();
        insert_worker_in_db(
            &state,
            "node_legacy_auto",
            "Legacy Auto Mini",
            &format!("http://{addr}"),
            "tok",
            true,
        );
        let mut legacy_hb = make_test_heartbeat(
            "node_legacy_auto",
            0,
            Some("legacy_build"),
            WORKER_PROTOCOL_VERSION,
            Some(true),
        );
        legacy_hb.worker_version = env!("CARGO_PKG_VERSION").to_string();
        legacy_hb.commit = None;
        state
            .workers
            .handle_heartbeat(&state, "node_legacy_auto", legacy_hb)
            .await;
        wait_for_update_state(&state, "node_legacy_auto", WorkerUpdateState::Restarting).await;
        assert_eq!(hits.load(Ordering::SeqCst), 3);

        server.abort();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn abrupt_worker_ws_reset_marks_disconnected_without_protocol_error() {
        let (state, dir) =
            make_test_state_with_timings(Duration::from_millis(20), Duration::from_millis(100));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            if let Ok((stream, _)) = listener.accept().await {
                if let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await {
                    let hb = WorkerToHubFrame::WorkerHeartbeat(Box::new(make_test_heartbeat(
                        "node_reset",
                        0,
                        self_update::build_id(),
                        WORKER_PROTOCOL_VERSION,
                        Some(true),
                    )));
                    let text = serde_json::to_string(&hb).unwrap();
                    let _ = ws.send(Message::Text(text.into())).await;
                    tokio::time::sleep(Duration::from_millis(40)).await;
                    let mut raw = ws.into_inner();
                    let _ = raw.shutdown().await;
                    drop(raw);
                }
            }
        });

        insert_worker_in_db(
            &state,
            "node_reset",
            "Reset Mini",
            &format!("http://{addr}"),
            "tok",
            false,
        );
        let mut events_rx = state.events.subscribe();
        state
            .workers
            .ensure_connection(state.clone(), "node_reset".to_string())
            .await;

        let offline_err = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match events_rx.recv().await {
                    Ok(ServerEvent::WorkersUpdated(views)) => {
                        if let Some(view) = views.into_iter().find(|v| v.id == "node_reset") {
                            if view.status == WorkerNodeStatus::Offline && view.last_error.is_some()
                            {
                                return view.last_error;
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => return None,
                }
            }
        })
        .await
        .expect("timed out waiting for offline event");

        assert_eq!(offline_err.as_deref(), Some("Worker disconnected"));

        state.workers.disconnect_node("node_reset").await;
        server.abort();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn ws_connect_timeout_marks_unreachable_and_skips_stale_heartbeat_clobber() {
        let dir = std::env::temp_dir().join(format!("roger-ws-timeout-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();
        let mut state = AppState::new_with_data_dir(db, agents, dir.clone(), 0);
        state.workers = Arc::new(
            WorkerNodeManager::new().with_ws_connect_timeout(Duration::from_millis(80)),
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            if let Ok((_stream, _)) = listener.accept().await {
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });

        insert_worker_in_db(
            &state,
            "node_hang",
            "Sleeping Mini",
            &format!("http://{addr}"),
            "tok",
            false,
        );
        let mut events_rx = state.events.subscribe();
        state
            .workers
            .ensure_connection(state.clone(), "node_hang".to_string())
            .await;

        let offline_err = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                match events_rx.recv().await {
                    Ok(ServerEvent::WorkersUpdated(views)) => {
                        if let Some(view) = views.into_iter().find(|v| v.id == "node_hang") {
                            if view.status == WorkerNodeStatus::Offline && view.last_error.is_some()
                            {
                                return view.last_error;
                            }
                        }
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => return None,
                }
            }
        })
        .await
        .expect("timed out waiting for offline connect timeout event");

        assert_eq!(
            offline_err.as_deref(),
            Some("Worker unreachable (connection timed out)")
        );

        {
            let mut guard = state.workers.connections.lock().await;
            if let Some(conn) = guard.get_mut("node_hang") {
                conn.last_heartbeat_at = Instant::now() - Duration::from_secs(60);
            }
        }
        state.workers.check_stale_heartbeats(&state).await;
        let persisted = state.db.get_worker_node("node_hang").unwrap().unwrap();
        assert_eq!(
            persisted.last_error.as_deref(),
            Some("Worker unreachable (connection timed out)")
        );

        state.workers.disconnect_node("node_hang").await;
        server.abort();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[expect(clippy::too_many_arguments, reason = "test builder helper")]
    fn make_load_node(
        id: &str,
        name: &str,
        cpu_cores: usize,
        ram_total_gb: f32,
        active_slots: usize,
        cpu_pct: f32,
        ram_pct: f32,
        gpu_pct: Option<f32>,
        stage: LoadStage,
        reason: Option<&str>,
    ) -> WorkerNodeRecord {
        let mut node = make_node(
            id,
            name,
            WorkerNodeStatus::Online,
            active_slots,
            2,
            cpu_pct,
            ram_pct,
            100,
            vec![],
            vec!["claude", "mock"],
        );
        node.telemetry.cpu_cores = cpu_cores;
        node.telemetry.ram_total_gb = ram_total_gb;
        node.telemetry.gpu_pct = gpu_pct;
        node.telemetry.load = Some(roger_protocol::WorkerLoad {
            stage,
            reason: reason.map(str::to_string),
            since: None,
            caps: LoadCaps {
                cpu_pct: 90,
                gpu_pct: 85,
                ram_pct: 85,
            },
        });
        node
    }

    #[test]
    fn load_based_burst_of_twelve_spreads_across_two_workers() {
        let project = make_project("proj_1", true, "/tmp/repo");
        let task = make_task(Some("proj_1"));
        let mut local = make_local(4, 4, 80.0, 80.0);
        local.admission_err = Some("local full".into());
        let nodes = vec![
            make_load_node("n_studio", "Studio", 16, 64.0, 0, 10.0, 20.0, None, LoadStage::Open, None),
            make_load_node("n_mini", "Mini", 10, 32.0, 0, 10.0, 20.0, None, LoadStage::Open, None),
        ];
        let mut pending: HashMap<String, (usize, usize)> = HashMap::new();
        let mut counts: HashMap<String, usize> = HashMap::new();
        for _ in 0..12 {
            let placement = select_node_from_list_with_pending(
                &nodes,
                &pending,
                &task,
                Some(&project),
                &local,
                AutoRoutingPolicy {
                    mode: NodeRoutingMode::Balanced,
                    excluded_nodes: &[],
                    local_no_project_work: false,
                    ..Default::default()
                },
                false,
            );
            let NodePlacement::Remote(id) = placement else {
                panic!("expected Remote placement, got {placement:?}");
            };
            let entry = pending.entry(id.clone()).or_insert((0, 0));
            entry.0 += 1;
            entry.1 += 1;
            *counts.entry(id).or_insert(0) += 1;
        }
        let studio_count = counts.get("n_studio").copied().unwrap_or(0);
        let mini_count = counts.get("n_mini").copied().unwrap_or(0);
        assert_eq!(studio_count + mini_count, 12);
        assert!(studio_count >= 5, "expected Studio to receive >=5 threads, got {studio_count}");
        assert!(mini_count >= 4, "expected Mini to receive >=4 threads, got {mini_count}");
    }

    #[test]
    fn exclusion_blocks_explicit_targets_and_auto_skips_excluded_devices() {
        let project = make_project("proj_1", true, "/tmp/repo");
        let auto_task = make_task(Some("proj_1"));
        let local = make_local(0, 4, 15.0, 20.0);
        let nodes = vec![
            make_load_node("n_studio", "Studio", 16, 64.0, 0, 5.0, 10.0, None, LoadStage::Open, None),
            make_load_node("n_mini", "Mini", 10, 32.0, 0, 10.0, 20.0, None, LoadStage::Open, None),
        ];

        let placement = select_node_from_list_with_pending(
            &nodes,
            &HashMap::new(),
            &auto_task,
            Some(&project),
            &local,
            AutoRoutingPolicy {
                mode: NodeRoutingMode::PreferWorkers,
                excluded_nodes: &["n_studio".to_string()],
                local_no_project_work: false,
                ..Default::default()
            },
            false,
        );
        assert_eq!(placement, NodePlacement::Remote("n_mini".to_string()));

        let placement = select_node_from_list_with_pending(
            &nodes,
            &HashMap::new(),
            &auto_task,
            Some(&project),
            &local,
            AutoRoutingPolicy {
                mode: NodeRoutingMode::LocalFirst,
                excluded_nodes: &["local".to_string()],
                local_no_project_work: false,
                ..Default::default()
            },
            false,
        );
        assert_eq!(placement, NodePlacement::Remote("n_studio".to_string()));

        let placement = select_node_from_list_with_pending(
            &nodes,
            &HashMap::new(),
            &auto_task,
            Some(&project),
            &local,
            AutoRoutingPolicy {
                mode: NodeRoutingMode::Balanced,
                excluded_nodes: &["local".to_string(), "n_studio".to_string()],
                local_no_project_work: false,
                ..Default::default()
            },
            false,
        );
        assert_eq!(placement, NodePlacement::Remote("n_mini".to_string()));

        let placement = select_node_from_list_with_pending(
            &nodes,
            &HashMap::new(),
            &auto_task,
            Some(&project),
            &local,
            AutoRoutingPolicy {
                mode: NodeRoutingMode::Balanced,
                excluded_nodes: &["local".to_string(), "n_studio".to_string(), "n_mini".to_string()],
                local_no_project_work: false,
                ..Default::default()
            },
            false,
        );
        assert!(
            matches!(placement, NodePlacement::WaitForNode { ref node_id, .. } if node_id == "auto"),
            "expected WaitForNode(auto) when all devices are excluded, got {placement:?}"
        );

        let place = |policy_excluded: &[String], task: &OrchTask, project: &Project| {
            select_node_from_list_with_pending(
                &nodes,
                &HashMap::new(),
                task,
                Some(project),
                &local,
                AutoRoutingPolicy {
                    mode: NodeRoutingMode::PreferWorkers,
                    excluded_nodes: policy_excluded,
                    local_no_project_work: false,
                    ..Default::default()
                },
                false,
            )
        };

        let mut explicit_worker_task = make_task(Some("proj_1"));
        explicit_worker_task.requested_node_id = Some("n_studio".to_string());
        let placement = place(&["n_studio".to_string()], &explicit_worker_task, &project);
        assert!(
            matches!(&placement, NodePlacement::WaitForNode { node_id, reason }
                if node_id == "n_studio" && reason.contains("Studio") && reason.contains("excluded")),
            "explicit excluded worker must wait, got {placement:?}"
        );

        let mut explicit_local_task = make_task(Some("proj_1"));
        explicit_local_task.requested_node_id = Some("local".to_string());
        let placement = place(&["local".to_string()], &explicit_local_task, &project);
        assert!(
            matches!(&placement, NodePlacement::WaitForNode { node_id, reason }
                if node_id == "local" && reason.contains("This Mac")),
            "explicit excluded This Mac must wait, got {placement:?}"
        );

        let mut saved_node_task = make_task(Some("proj_1"));
        saved_node_task.node_id = Some("n_studio".to_string());
        let placement = place(&["n_studio".to_string()], &saved_node_task, &project);
        assert!(
            matches!(&placement, NodePlacement::WaitForNode { node_id, .. } if node_id == "n_studio"),
            "saved excluded worker must wait, got {placement:?}"
        );

        let mut defaulted_project = make_project("proj_1", true, "/tmp/repo");
        defaulted_project.default_node_id = Some("n_studio".to_string());
        let placement = place(&["n_studio".to_string()], &auto_task, &defaulted_project);
        assert_eq!(placement, NodePlacement::Remote("n_mini".to_string()));
        let placement = place(&[], &auto_task, &defaulted_project);
        assert_eq!(placement, NodePlacement::Remote("n_studio".to_string()));

        let non_remote_project = make_project("proj_1", false, "/tmp/repo");
        let placement = place(&[], &auto_task, &non_remote_project);
        assert_eq!(placement, NodePlacement::Local);
        let placement = place(&["local".to_string()], &auto_task, &non_remote_project);
        assert!(
            matches!(&placement, NodePlacement::WaitForNode { node_id, reason }
                if node_id == "auto" && reason.contains("can only run there")),
            "local-only thread with This Mac excluded must wait, got {placement:?}"
        );
    }

    #[test]
    fn load_based_worker_at_cpu_cap_gets_none_and_holding_stage_holds() {
        let project = make_project("proj_1", true, "/tmp/repo");
        let task = make_task(Some("proj_1"));
        let mut local = make_local(4, 4, 80.0, 80.0);
        local.admission_err = Some("local full".into());

        let cpu_full = make_load_node("n_hot", "HotBox", 8, 32.0, 1, 91.0, 30.0, None, LoadStage::Open, None);
        let holding = make_load_node(
            "n_hold",
            "GpuBox",
            8,
            32.0,
            1,
            20.0,
            30.0,
            Some(90.0),
            LoadStage::Holding,
            Some("GPU 90% >= 85% cap"),
        );
        let healthy = make_load_node("n_ok", "CoolBox", 8, 32.0, 1, 20.0, 25.0, None, LoadStage::Open, None);

        match evaluate_worker_admission(&cpu_full, 0) {
            Admission::Hold { reason } => {
                assert!(reason.contains("HotBox"), "unexpected reason: {reason}");
                assert!(reason.contains("CPU"), "unexpected reason: {reason}");
            }
            other @ Admission::Open { .. } => panic!("expected Hold for CPU cap, got {other:?}"),
        }
        match evaluate_worker_admission(&holding, 0) {
            Admission::Hold { reason } => {
                assert_eq!(reason, "Waiting for GpuBox: GPU 90% >= 85% cap");
            }
            other @ Admission::Open { .. } => panic!("expected Hold for Holding stage, got {other:?}"),
        }

        let nodes = vec![cpu_full, holding, healthy];
        assert_eq!(
            select_node_from_list_with_policy(
                &nodes,
                &task,
                Some(&project),
                &local,
                NodeRoutingMode::Balanced,
                false,
            ),
            NodePlacement::Remote("n_ok".into())
        );
    }

    #[test]
    fn load_based_idle_worker_gets_one_unless_ram_at_safety_cap() {
        let idle_busy_cpu = make_load_node(
            "n_idle",
            "Studio",
            16,
            64.0,
            0,
            96.0,
            88.0,
            None,
            LoadStage::Holding,
            Some("CPU 96% >= 90% cap"),
        );
        assert!(matches!(
            evaluate_worker_admission(&idle_busy_cpu, 0),
            Admission::Open { .. }
        ));
        assert!(matches!(
            evaluate_worker_admission(&idle_busy_cpu, 1),
            Admission::Hold { .. }
        ));

        let idle_ram_full = make_load_node(
            "n_ram",
            "Studio",
            16,
            64.0,
            0,
            10.0,
            92.0,
            None,
            LoadStage::Open,
            None,
        );
        match evaluate_worker_admission(&idle_ram_full, 0) {
            Admission::Hold { reason } => {
                assert!(reason.contains("RAM"), "unexpected reason: {reason}");
                assert!(reason.contains("92%"), "unexpected reason: {reason}");
            }
            other @ Admission::Open { .. } => panic!("expected Hold at RAM 92% safety cap, got {other:?}"),
        }
    }

    #[test]
    fn load_based_skips_missing_gpu_reading() {
        let no_gpu = make_load_node("n_nogpu", "Mini", 10, 32.0, 1, 20.0, 20.0, None, LoadStage::Open, None);
        let Admission::Open { headroom } = evaluate_worker_admission(&no_gpu, 0) else {
            panic!("expected Open when gpu_pct is None");
        };
        let expected = ((85.0_f32 - 20.0) / 85.0).min((90.0 - 20.0) / 90.0);
        assert!((headroom - expected).abs() < 0.001, "headroom={headroom} expected={expected}");

        let hot_gpu = make_load_node("n_gpu", "Gpu", 10, 32.0, 1, 20.0, 20.0, Some(86.0), LoadStage::Open, None);
        match evaluate_worker_admission(&hot_gpu, 0) {
            Admission::Hold { reason } => assert!(reason.contains("GPU"), "unexpected reason: {reason}"),
            other @ Admission::Open { .. } => panic!("expected Hold for GPU >= cap, got {other:?}"),
        }
    }

    #[test]
    fn legacy_worker_without_load_uses_slot_rules() {
        let mut legacy = make_node(
            "n_legacy",
            "Legacy",
            WorkerNodeStatus::Online,
            1,
            2,
            15.0,
            25.0,
            100,
            vec![],
            vec!["claude"],
        );
        assert!(legacy.telemetry.load.is_none());
        assert!(matches!(evaluate_worker_admission(&legacy, 0), Admission::Open { .. }));

        legacy.telemetry.active_slots = 2;
        match evaluate_worker_admission(&legacy, 0) {
            Admission::Hold { reason } => assert!(reason.contains("2/2 slots"), "unexpected reason: {reason}"),
            other @ Admission::Open { .. } => panic!("expected Hold at legacy slot cap, got {other:?}"),
        }
    }

    #[test]
    fn load_based_automatic_above_four_threads_vs_explicit_max_slots_override() {
        let mut node = make_load_node("n_auto", "Studio", 16, 64.0, 5, 30.0, 30.0, None, LoadStage::Open, None);
        node.max_slots_override = None;
        assert!(matches!(evaluate_worker_admission(&node, 0), Admission::Open { .. }));

        node.max_slots_override = Some(5);
        match evaluate_worker_admission(&node, 0) {
            Admission::Hold { reason } => assert!(reason.contains("5/5 threads"), "unexpected reason: {reason}"),
            other @ Admission::Open { .. } => panic!("expected Hold at max_slots_override, got {other:?}"),
        }

        node.max_slots_override = Some(6);
        assert!(matches!(evaluate_worker_admission(&node, 0), Admission::Open { .. }));
        match evaluate_worker_admission(&node, 1) {
            Admission::Hold { reason } => assert!(reason.contains("6/6 threads"), "unexpected reason: {reason}"),
            other @ Admission::Open { .. } => panic!("expected Hold with pending allowance at max_slots_override, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_worker_is_sent_the_conversation_when_another_provider_takes_over() {
        let dir = std::env::temp_dir().join(format!("roger-switch-remote-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();
        let state = AppState::new_with_data_dir(db, agents, dir.clone(), 0);
        let mut studio = make_load_node("studio", "Studio", 16, 64.0, 0, 15.0, 20.0, None, LoadStage::Open, None);
        let mut gemini = studio.capabilities.agents[0].clone();
        gemini.id = "agy".into();
        studio.capabilities.agents.push(gemini);
        state.db.insert_worker_node(&studio).unwrap();
        let (frame_tx, mut frame_rx) = mpsc::unbounded_channel::<HubToWorkerFrame>();
        let (stop_tx, _stop_rx) = watch::channel(false);
        state.workers.connections.lock().await.insert(
            "studio".to_string(),
            LiveConnection {
                id: Uuid::new_v4(),
                tx: frame_tx,
                last_heartbeat_at: Instant::now(),
                stop_tx,
                connected: true,
            },
        );
        let task = store::create_task(
            &state.db,
            store::CreateOrchTaskParams {
                title: "Remote work".into(),
                goal: "Work".into(),
                agent_id: "claude".into(),
                model: "opus-high".into(),
                requested_node_id: Some("studio".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let task = store::update_task(
            &state.db,
            &task.id,
            UpdateOrchTaskParams {
                node_id: Some(Some("studio".into())),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
        let edit = ToolCallRecord {
            id: "tc1".into(),
            title: "cargo test".into(),
            kind: "execute".into(),
            status: "completed".into(),
            input: Some(serde_json::json!({ "command": "cargo test" })),
            output: None,
            diff: None,
        };
        store::add_task_message(&state.db, &task.id, "user", "The codeword is heron", vec![], vec![])
            .unwrap();
        store::add_task_message(&state.db, &task.id, "assistant", "I can't do that", vec![], vec![edit])
            .unwrap();
        super::super::model_changes::apply(
            &state,
            &task,
            "agy",
            "gemini-4-neon-high",
            super::super::types::ModelChangeCause::User,
        )
        .await
        .unwrap();
        super::super::runner::spawn_task_turn(state.clone(), task.id.clone(), "Try it".into())
            .await
            .unwrap();
        let dispatch = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(HubToWorkerFrame::TaskStartTurn { dispatch, .. }) = frame_rx.recv().await {
                    return dispatch;
                }
            }
        })
        .await
        .expect("expected TaskStartTurn");
        assert_eq!(dispatch.agent_id, "agy");
        assert_eq!(dispatch.prompt, "Try it");
        for expected in ["The codeword is heron", "I can't do that", "ran `cargo test`", "opus-high"] {
            assert!(dispatch.context_block.contains(expected), "{}", dispatch.context_block);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn paused_for_load_queues_resumes_ahead_of_new_and_sets_may_pause_and_recap() {
        let dir = std::env::temp_dir().join(format!("roger-pause-load-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();
        let state = AppState::new_with_data_dir(db, agents, dir.clone(), 0);

        let studio = make_load_node("studio", "Studio", 16, 64.0, 0, 15.0, 20.0, None, LoadStage::Open, None);
        state.db.insert_worker_node(&studio).unwrap();
        let (frame_tx, mut frame_rx) = mpsc::unbounded_channel::<HubToWorkerFrame>();
        let (stop_tx, _stop_rx) = watch::channel(false);
        state.workers.connections.lock().await.insert(
            "studio".to_string(),
            LiveConnection {
                id: Uuid::new_v4(),
                tx: frame_tx,
                last_heartbeat_at: Instant::now(),
                stop_tx,
                connected: true,
            },
        );

        let paused_task = store::create_task(
            &state.db,
            store::CreateOrchTaskParams {
                title: "Remote work".into(),
                goal: "Build the load scheduler".into(),
                project_id: None,
                agent_id: "mock".into(),
                model: "mock-default".into(),
                requested_node_id: Some("studio".into()),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &paused_task.id,
            UpdateOrchTaskParams {
                node_id: Some(Some("studio".into())),
                ..Default::default()
            },
        )
        .unwrap();

        super::super::runner::spawn_task_turn(
            state.clone(),
            paused_task.id.clone(),
            "Start the build".into(),
        )
        .await
        .unwrap();

        let first_dispatch = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(HubToWorkerFrame::TaskStartTurn { dispatch, .. }) = frame_rx.recv().await {
                    return dispatch;
                }
            }
        })
        .await
        .expect("expected first TaskStartTurn");
        assert!(first_dispatch.may_pause);
        assert!(first_dispatch.recap.is_none());

        state
            .workers
            .handle_worker_frame(
                &state,
                "studio",
                WorkerToHubFrame::TaskProgress {
                    task_id: paused_task.id.clone(),
                    run_id: first_dispatch.run_id.clone(),
                    delta: Some("Compiled half the crate".into()),
                    thought: None,
                    tool_call: Some(ToolCallRecord {
                        id: "tc_build".into(),
                        title: "Shell".into(),
                        kind: "execute".into(),
                        status: "running".into(),
                        input: Some(serde_json::json!({ "command": "cargo nextest run" })),
                        output: None,
                        diff: None,
                    }),
                    files_changed: false,
                },
            )
            .await;

        state
            .workers
            .handle_worker_frame(
                &state,
                "studio",
                WorkerToHubFrame::TaskTurnFinished {
                    task_id: paused_task.id.clone(),
                    run_id: first_dispatch.run_id.clone(),
                    outcome: TURN_OUTCOME_PAUSED_FOR_LOAD.to_string(),
                    acp_session_id: Some("sess_pause_1".into()),
                    head_sha: None,
                    dirty: false,
                    error: Some("CPU 94% >= 90% cap".into()),
                },
            )
            .await;

        let deadline = Instant::now() + Duration::from_secs(5);
        let after_pause = loop {
            let t = store::get_task(&state.db, &paused_task.id).unwrap().unwrap();
            if t.status == OrchTaskStatus::Queued && !state.orchestrator.is_task_active(&paused_task.id).await {
                break t;
            }
            assert!(Instant::now() < deadline, "task never queued after paused_for_load: {t:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert!(after_pause.compute_paused_at.is_some());
        assert_eq!(after_pause.node_id.as_deref(), Some("studio"));
        assert_eq!(
            after_pause.queue_reason.as_deref(),
            Some("Paused on Studio: CPU 94% >= 90% cap")
        );
        let msgs = store::list_task_messages(&state.db, &paused_task.id).unwrap();
        assert!(msgs.iter().any(|m| m.role == "assistant" && m.content.contains("Compiled half the crate")));
        let saved_sess = state
            .db
            .get_acp_session(&paused_task.id, "mock", &format!("remote-scratch:{}", paused_task.id))
            .unwrap()
            .expect("expected saved acp_session_id");
        assert_eq!(saved_sess.session_id, "sess_pause_1");

        ticket_manager::refresh_compute_paused_reasons(&state, "Local CPU 99% >= 80% cap").await;
        let after_refresh = store::get_task(&state.db, &paused_task.id).unwrap().unwrap();
        assert_eq!(
            after_refresh.queue_reason.as_deref(),
            Some("Paused on Studio: CPU 94% >= 90% cap")
        );

        let never_started = store::create_task(
            &state.db,
            store::CreateOrchTaskParams {
                title: "Fresh task".into(),
                goal: "Never started yet".into(),
                project_id: None,
                agent_id: "mock".into(),
                model: "mock-default".into(),
                requested_node_id: Some("studio".into()),
                ..Default::default()
            },
        )
        .unwrap();
        store::hold_prompt(&state.db, &never_started.id, "Fresh prompt").unwrap();
        store::set_queue_reason(&state.db, &never_started.id, Some("Waiting for Studio: high load")).unwrap();
        store::update_task(
            &state.db,
            &never_started.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Queued),
                ..Default::default()
            },
        )
        .unwrap();

        assert!(ticket_manager::release_next_compute_queued(&state).await);
        assert_eq!(
            store::get_task(&state.db, &paused_task.id).unwrap().unwrap().status,
            OrchTaskStatus::Running
        );
        assert_eq!(
            store::get_task(&state.db, &never_started.id).unwrap().unwrap().status,
            OrchTaskStatus::Queued
        );

        let resume_dispatch = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(HubToWorkerFrame::TaskStartTurn { dispatch, .. }) = frame_rx.recv().await {
                    return dispatch;
                }
            }
        })
        .await
        .expect("expected auto-resume TaskStartTurn");
        assert!(resume_dispatch.may_pause);
        assert_eq!(resume_dispatch.acp_session_id.as_deref(), Some("sess_pause_1"));
        assert!(resume_dispatch.prompt.contains("Paused while running `cargo nextest run`"));
        let recap = resume_dispatch.recap.expect("expected recap on resume");
        assert!(recap.contains("Build the load scheduler"));
        assert!(recap.contains("Compiled half the crate"));

        state
            .workers
            .handle_worker_frame(
                &state,
                "studio",
                WorkerToHubFrame::TaskTurnFinished {
                    task_id: paused_task.id.clone(),
                    run_id: resume_dispatch.run_id.clone(),
                    outcome: TURN_OUTCOME_PAUSED_FOR_LOAD.to_string(),
                    acp_session_id: Some("sess_pause_2".into()),
                    head_sha: None,
                    dirty: false,
                    error: Some("RAM 89% >= 85% cap".into()),
                },
            )
            .await;

        let deadline2 = Instant::now() + Duration::from_secs(5);
        loop {
            let t = store::get_task(&state.db, &paused_task.id).unwrap().unwrap();
            if t.status == OrchTaskStatus::Queued && !state.orchestrator.is_task_active(&paused_task.id).await {
                break;
            }
            assert!(Instant::now() < deadline2, "task never re-queued: {t:?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        ticket_manager::force_start_queued_task(&state, &paused_task.id)
            .await
            .unwrap();
        let force_dispatch = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Some(HubToWorkerFrame::TaskStartTurn { dispatch, .. }) = frame_rx.recv().await {
                    return dispatch;
                }
            }
        })
        .await
        .expect("expected force-resume TaskStartTurn");
        assert!(!force_dispatch.may_pause);
        assert!(force_dispatch.recap.is_some());

        state.orchestrator.stop_active_task(&paused_task.id).await;
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn e2e_worker_load_pause_and_resume_preserves_files_session_and_command() {
        use std::os::unix::fs::PermissionsExt;

        let base = std::env::temp_dir().join(format!("roger-e2e-load-pause-{}", Uuid::new_v4()));
        let hub_dir = base.join("hub");
        let worker_dir = base.join("worker");
        std::fs::create_dir_all(&hub_dir).unwrap();
        std::fs::create_dir_all(&worker_dir).unwrap();

        let script_path = base.join("pause-resume-agent.py");
        let script = r#"#!/usr/bin/env python3
import json, os, sys, time

SID = "e2e-saved-session-1"
sid = SID
reopened = False
cwd = os.getcwd()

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
    elif method == "session/new":
        cwd = params.get("cwd") or cwd
        sid = SID
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": sid}}), flush=True)
    elif method == "session/load":
        cwd = params.get("cwd") or cwd
        if params.get("sessionId") == SID:
            reopened = True
            sid = SID
            print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"sessionId": sid}}), flush=True)
        else:
            print(json.dumps({"jsonrpc": "2.0", "id": mid, "error": {"code": -32001, "message": "not found"}}), flush=True)
    elif method == "session/prompt":
        prompt_parts = params.get("prompt") or []
        text = " ".join(p.get("text", "") for p in prompt_parts if isinstance(p, dict))
        marker = os.path.join(cwd, "uncommitted_work.txt")
        if not reopened:
            with open(marker, "w") as f:
                f.write("draft-in-progress")
            print(json.dumps({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": sid,
                    "update": {
                        "sessionUpdate": "tool_call",
                        "toolCallId": "tc-build-1",
                        "title": "cargo nextest run",
                        "kind": "execute",
                        "status": "in_progress"
                    }
                }
            }), flush=True)
            print(json.dumps({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": sid,
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": "Partial work before pause."}
                    }
                }
            }), flush=True)
            time.sleep(30)
            print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "cancelled"}}), flush=True)
        else:
            file_ok = os.path.exists(marker) and open(marker).read() == "draft-in-progress"
            reply = f"RESUMED|file_ok={file_ok}|reopened={reopened}|prompt={text}"
            print(json.dumps({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": sid,
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": reply}
                    }
                }
            }), flush=True)
            print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {"stopReason": "end_turn"}}), flush=True)
    elif mid is not None:
        print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": {}}), flush=True)
"#;
        std::fs::write(&script_path, script).unwrap();
        std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755)).unwrap();

        let token = "rgw_e2e_load_pause_token".to_string();
        let (worker_addr, worker_state, worker_handle) =
            crate::worker::server::spawn_worker_with_state_for_test(
                worker_dir.clone(),
                token.clone(),
                false,
            )
            .await
            .unwrap();

        let mut worker_settings = worker_state.db.get_settings().unwrap();
        worker_settings.compute_caps_enabled = true;
        worker_settings.compute_auto_pause_enabled = true;
        worker_settings.compute_max_ram_pct = 85;
        worker_state.db.save_settings(&worker_settings).unwrap();

        worker_state
            .agents
            .upsert(crate::models::UpsertAgentReq {
                id: "pause-e2e".to_string(),
                name: "Pause E2E".to_string(),
                description: String::new(),
                transport: "acp".to_string(),
                command: script_path.to_string_lossy().to_string(),
                args: vec![],
                env: HashMap::new(),
                default_model: "default".to_string(),
                enabled: true,
            })
            .unwrap();

        let hub_db = Database::open(&hub_dir).unwrap();
        let hub_agents = AgentRegistry::open(&hub_dir).unwrap();
        let state = AppState::new_with_data_dir(hub_db, hub_agents, hub_dir.clone(), 0);

        let paired = state
            .workers
            .pair_node(
                &state,
                WorkerPairReq {
                    name: "Studio E2E".to_string(),
                    tailscale_url: format!("http://{worker_addr}"),
                    pairing_token: token,
                    auto_sync_configs: false,
                    routing_priority: Some(50),
                    max_slots_override: None,
                    projects_root: None,
                    no_project_work: None,
                },
            )
            .await
            .unwrap();

        let mut connected = false;
        for _ in 0..60 {
            if state
                .workers
                .send_frame(
                    &paired.id,
                    HubToWorkerFrame::TaskCancel {
                        task_id: "probe".to_string(),
                        run_id: "probe".to_string(),
                        reason: "probe".to_string(),
                    },
                )
                .await
                .is_ok()
            {
                connected = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(connected, "worker WS session did not connect");

        let t0 = Instant::now();
        let make_raw = |ram_pct: f32| crate::runtime::compute_monitor::RawComputeSample {
            cpu_pct: 20.0,
            gpu_pct: None,
            gpu_memory_used_mb: None,
            gpu_memory_total_mb: None,
            ram_pct,
            ram_used_gb: 32.0 * (ram_pct / 100.0),
            ram_total_gb: 32.0,
        };
        let _ = worker_state.process_load_sample(make_raw(30.0), t0).await;
        worker_state.push_heartbeat_now().await;
        tokio::time::sleep(Duration::from_millis(100)).await;

        let task = store::create_task(
            &state.db,
            store::CreateOrchTaskParams {
                title: "E2E load pause".to_string(),
                goal: "Run build and survive load pause".to_string(),
                project_id: None,
                agent_id: "pause-e2e".to_string(),
                model: "default".to_string(),
                requested_node_id: Some(paired.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &task.id,
            UpdateOrchTaskParams {
                node_id: Some(Some(paired.id.clone())),
                ..Default::default()
            },
        )
        .unwrap();

        super::super::runner::spawn_task_turn(
            state.clone(),
            task.id.clone(),
            "Start the build".to_string(),
        )
        .await
        .unwrap();

        let scratch_file = worker_dir
            .join("research-scratch")
            .join(&task.id)
            .join("uncommitted_work.txt");
        let start_deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if worker_state.has_active_task(&task.id).await && scratch_file.exists() {
                tokio::time::sleep(Duration::from_millis(150)).await;
                break;
            }
            assert!(
                Instant::now() < start_deadline,
                "worker turn did not reach running tool_call state"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        let _ = worker_state
            .process_load_sample(make_raw(93.0), t0 + Duration::from_secs(3))
            .await;
        let _ = worker_state
            .process_load_sample(make_raw(93.0), t0 + Duration::from_secs(6))
            .await;
        let _ = worker_state
            .process_load_sample(make_raw(93.0), t0 + Duration::from_secs(9))
            .await;
        let paused_snap = worker_state
            .process_load_sample(make_raw(93.0), t0 + Duration::from_secs(24))
            .await;
        assert_eq!(paused_snap.load.stage, LoadStage::Pausing);
        worker_state.push_heartbeat_now().await;

        let pause_deadline = Instant::now() + Duration::from_secs(10);
        let paused_task = loop {
            let t = store::get_task(&state.db, &task.id).unwrap().unwrap();
            if t.status == OrchTaskStatus::Queued
                && t.compute_paused_at.is_some()
                && !state.orchestrator.is_task_active(&task.id).await
            {
                break t;
            }
            assert!(
                Instant::now() < pause_deadline,
                "task never paused for load: {t:?}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        assert_eq!(
            paused_task.node_id.as_deref(),
            Some(paired.id.as_str())
        );
        let pause_err = paused_task.queue_reason.as_deref().unwrap_or("");
        assert!(
            pause_err.contains("Paused on Studio E2E") && pause_err.contains("RAM"),
            "pause_err={pause_err}"
        );
        assert!(scratch_file.exists());

        let _ = worker_state
            .process_load_sample(make_raw(45.0), t0 + Duration::from_secs(30))
            .await;
        let recovered = worker_state
            .process_load_sample(make_raw(45.0), t0 + Duration::from_secs(33))
            .await;
        assert_eq!(recovered.load.stage, LoadStage::Open);
        worker_state.push_heartbeat_now().await;

        let resume_deadline = Instant::now() + Duration::from_secs(10);
        let resumed_reply = loop {
            let msgs = store::list_task_messages(&state.db, &task.id).unwrap();
            if let Some(m) = msgs
                .iter()
                .rev()
                .find(|m| m.role == "assistant" && m.content.contains("RESUMED|"))
            {
                break m.content.clone();
            }
            assert!(
                Instant::now() < resume_deadline,
                "resumed turn never produced reply; msgs={msgs:?}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        };

        assert!(
            resumed_reply.contains("file_ok=True"),
            "uncommitted file missing on resume: {resumed_reply}"
        );
        assert!(
            resumed_reply.contains("reopened=True"),
            "saved ACP session was not reopened: {resumed_reply}"
        );
        assert!(
            resumed_reply.contains("Paused while running `cargo nextest run`"),
            "resume prompt missing interrupted command: {resumed_reply}"
        );
        let final_task = store::get_task(&state.db, &task.id).unwrap().unwrap();
        assert_eq!(
            final_task.node_id.as_deref(),
            Some(paired.id.as_str())
        );

        let _ = worker_state.acp_manager.evict_chat_sessions(&task.id).await;
        worker_handle.abort();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn cross_platform_linux_worker_auto_updates_via_git_endpoint() {
        stamp_hub_build();
        let (state, dir) =
            make_test_state_with_timings(Duration::from_millis(15), Duration::from_secs(5));
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits_clone = hits.clone();
        let app = axum::Router::new().route(
            "/worker/update/from-git",
            axum::routing::post(move || {
                let hits = hits_clone.clone();
                async move {
                    hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    (
                        axum::http::StatusCode::OK,
                        axum::Json(serde_json::json!({
                            "ok": true,
                            "build_id": "new-linux-build",
                            "commit": "deadbeef1234",
                        })),
                    )
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        insert_worker_in_db(
            &state,
            "node_omarchy",
            "omarchy",
            &format!("http://{addr}"),
            "tok",
            true,
        );

        let mut stale_hb = make_test_heartbeat(
            "node_omarchy",
            0,
            Some("old-linux-build"),
            WORKER_PROTOCOL_VERSION,
            Some(true),
        );
        stale_hb.os = "linux".to_string();
        stale_hb.arch = FOREIGN_LINUX_ARCH.to_string();
        stale_hb.target = Some(FOREIGN_LINUX_TARGET.to_string());
        stale_hb.worker_version = "0.0.1".to_string();
        stale_hb.commit = Some("00001111".to_string());
        stale_hb.can_git_update = Some(true);
        stale_hb.capabilities.os = Some("linux".to_string());
        stale_hb.capabilities.arch = Some(FOREIGN_LINUX_ARCH.to_string());
        stale_hb.capabilities.target = Some(FOREIGN_LINUX_TARGET.to_string());
        stale_hb.capabilities.worker_version = Some("0.0.1".to_string());
        stale_hb.capabilities.commit = Some("00001111".to_string());
        stale_hb.capabilities.commit_epoch = Some(1_600_000_000);
        stale_hb.capabilities.can_git_update = Some(true);

        state
            .workers
            .handle_heartbeat(&state, "node_omarchy", stale_hb)
            .await;

        let view = wait_for_update_state(&state, "node_omarchy", WorkerUpdateState::Restarting).await;
        assert_eq!(view.mismatch, Some(WorkerMismatchKind::BuildMismatch));
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);

        let hub = self_update::hub_build_info();
        let mut updated_hb = make_test_heartbeat(
            "node_omarchy",
            0,
            Some("new-linux-build"),
            WORKER_PROTOCOL_VERSION,
            Some(true),
        );
        updated_hb.os = "linux".to_string();
        updated_hb.arch = FOREIGN_LINUX_ARCH.to_string();
        updated_hb.target = Some(FOREIGN_LINUX_TARGET.to_string());
        updated_hb.worker_version = hub.version.clone();
        updated_hb.commit = hub.commit.clone();
        updated_hb.can_git_update = Some(true);
        updated_hb.capabilities.os = Some("linux".to_string());
        updated_hb.capabilities.arch = Some(FOREIGN_LINUX_ARCH.to_string());
        updated_hb.capabilities.target = Some(FOREIGN_LINUX_TARGET.to_string());
        updated_hb.capabilities.worker_version = Some(hub.version);
        updated_hb.capabilities.commit = hub.commit;
        updated_hb.capabilities.can_git_update = Some(true);

        state
            .workers
            .handle_heartbeat(&state, "node_omarchy", updated_hb)
            .await;
        let synced = state.workers.view_for_record(
            &state,
            state.db.get_worker_node("node_omarchy").unwrap().unwrap(),
        );
        assert_eq!(synced.mismatch, None);
        assert_eq!(synced.update_status.state, WorkerUpdateState::Idle);

        server.abort();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn git_self_update_already_up_to_date_succeeds_without_failure_or_retry_loop() {
        for legacy_500 in [false, true] {
            let (state, dir) =
                make_test_state_with_timings(Duration::from_millis(15), Duration::from_secs(5));
            let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let hits_clone = hits.clone();
            let app = axum::Router::new().route(
                "/worker/update/from-git",
                axum::routing::post(move || {
                    let hits = hits_clone.clone();
                    async move {
                        hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        if legacy_500 {
                            (
                                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                                axum::Json(serde_json::json!({
                                    "error": "origin/main (ec2e3a5d40a1) is already running on this worker."
                                })),
                            )
                        } else {
                            (
                                axum::http::StatusCode::OK,
                                axum::Json(serde_json::json!({
                                    "ok": true,
                                    "already_up_to_date": true,
                                    "commit": "ec2e3a5d40a1",
                                    "branch": "main",
                                })),
                            )
                        }
                    }
                }),
            );
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });

            insert_worker_in_db(
                &state,
                "node_pi5",
                "Raspberry Pi 5",
                &format!("http://{addr}"),
                "tok",
                true,
            );

            let mut hb = make_test_heartbeat(
                "node_pi5",
                0,
                Some("pi5-build"),
                WORKER_PROTOCOL_VERSION,
                Some(true),
            );
            hb.os = "linux".to_string();
            hb.arch = FOREIGN_LINUX_ARCH.to_string();
            hb.target = Some(FOREIGN_LINUX_TARGET.to_string());
            hb.worker_version = "0.0.1".to_string();
            hb.commit = Some("ec2e3a5d40a1".to_string());
            hb.can_git_update = Some(true);
            hb.capabilities.os = Some("linux".to_string());
            hb.capabilities.arch = Some(FOREIGN_LINUX_ARCH.to_string());
            hb.capabilities.target = Some(FOREIGN_LINUX_TARGET.to_string());
            hb.capabilities.worker_version = Some("0.0.1".to_string());
            hb.capabilities.commit = Some("ec2e3a5d40a1".to_string());
            hb.capabilities.commit_epoch = Some(1_600_000_000);
            hb.capabilities.can_git_update = Some(true);

            let node_before = state.db.get_worker_node("node_pi5").unwrap().unwrap();
            let _ = state.db.update_worker_node_runtime(
                &node_before.id,
                WorkerNodeStatus::Online,
                Some(&hb.normalized_capabilities()),
                Some(&hb.telemetry),
                None,
                None,
                None,
                Some(None),
            );

            let view = state
                .workers
                .update_node(&state, "node_pi5")
                .await
                .expect("already-up-to-date git self-update should not error");
            assert_eq!(view.update_status.state, WorkerUpdateState::Idle);
            assert_eq!(
                view.update_status.error.as_deref(),
                Some("Raspberry Pi 5 is already running origin/main (ec2e3a5d40a1).")
            );
            assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);

            state
                .workers
                .handle_heartbeat(&state, "node_pi5", hb.clone())
                .await;
            tokio::time::sleep(Duration::from_millis(60)).await;
            assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 1);
            let after_hb = state.workers.view_for_record(
                &state,
                state.db.get_worker_node("node_pi5").unwrap().unwrap(),
            );
            assert_eq!(after_hb.update_status.state, WorkerUpdateState::Idle);
            assert_eq!(
                after_hb.update_status.error.as_deref(),
                Some("Raspberry Pi 5 is already running origin/main (ec2e3a5d40a1).")
            );

            let manual_again = state
                .workers
                .update_node(&state, "node_pi5")
                .await
                .expect("manual retry should re-check origin/main cleanly");
            assert_eq!(manual_again.update_status.state, WorkerUpdateState::Idle);
            assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 2);

            server.abort();
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[tokio::test]
    async fn stale_heartbeat_check_ignores_unconnected_and_times_out_silent_live_session() {
        let dir = std::env::temp_dir().join(format!("roger-hb-stale-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();
        let state = AppState::new_with_data_dir(db, agents, dir.clone(), 0);

        let unconnected = insert_worker_in_db(
            &state,
            "node_unconnected",
            "Sleeping Mini",
            "http://127.0.0.1:1",
            "tok_u",
            false,
        );
        state
            .db
            .update_worker_node_runtime(
                &unconnected.id,
                WorkerNodeStatus::Offline,
                None,
                None,
                None,
                None,
                None,
                Some(Some("Worker WS connect failed: Connection refused")),
            )
            .unwrap();
        let _live_stale = insert_worker_in_db(
            &state,
            "node_live_stale",
            "Silent Studio",
            "http://127.0.0.1:2",
            "tok_s",
            false,
        );

        let (frame_tx_u, _frame_rx_u) = mpsc::unbounded_channel();
        let (stop_tx_u, _stop_rx_u) = watch::channel(false);
        let (frame_tx_s, _frame_rx_s) = mpsc::unbounded_channel();
        let (stop_tx_s, _stop_rx_s) = watch::channel(false);
        {
            let mut guard = state.workers.connections.lock().await;
            guard.insert(
                "node_unconnected".to_string(),
                LiveConnection {
                    id: Uuid::new_v4(),
                    tx: frame_tx_u,
                    last_heartbeat_at: Instant::now() - HEARTBEAT_STALE_TIMEOUT - Duration::from_secs(1),
                    stop_tx: stop_tx_u,
                    connected: false,
                },
            );
            guard.insert(
                "node_live_stale".to_string(),
                LiveConnection {
                    id: Uuid::new_v4(),
                    tx: frame_tx_s,
                    last_heartbeat_at: Instant::now() - HEARTBEAT_STALE_TIMEOUT - Duration::from_secs(1),
                    stop_tx: stop_tx_s,
                    connected: true,
                },
            );
        }

        state.workers.check_stale_heartbeats(&state).await;

        let unconnected_after = state.db.get_worker_node("node_unconnected").unwrap().unwrap();
        assert_eq!(
            unconnected_after.last_error.as_deref(),
            Some("Worker WS connect failed: Connection refused")
        );
        assert!(
            state
                .workers
                .connections
                .lock()
                .await
                .contains_key("node_unconnected")
        );

        let live_stale_after = state.db.get_worker_node("node_live_stale").unwrap().unwrap();
        assert_eq!(live_stale_after.status, WorkerNodeStatus::Offline);
        assert_eq!(
            live_stale_after.last_error.as_deref(),
            Some("Worker heartbeat timed out")
        );
        assert!(
            !state
                .workers
                .connections
                .lock()
                .await
                .contains_key("node_live_stale")
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn defaults_to_no_project_work_uses_ram_threshold() {
        let pi = WorkerTelemetry {
            ram_total_gb: 8.0,
            ..Default::default()
        };
        assert!(defaults_to_no_project_work(&pi));

        let vm = WorkerTelemetry {
            ram_total_gb: 14.9,
            ..Default::default()
        };
        assert!(defaults_to_no_project_work(&vm));

        let mac = WorkerTelemetry {
            ram_total_gb: 16.0,
            ..Default::default()
        };
        assert!(!defaults_to_no_project_work(&mac));

        let boundary = WorkerTelemetry {
            ram_total_gb: PROJECT_WORKER_MIN_RAM_GB,
            ..Default::default()
        };
        assert!(!defaults_to_no_project_work(&boundary));

        let unknown = WorkerTelemetry::default();
        assert!(!defaults_to_no_project_work(&unknown));
    }

    #[test]
    fn no_project_work_enforces_worker_and_local_project_placement() {
        let project = make_project("proj_1", true, "/tmp/repo");
        let local = make_local(0, 4, 15.0, 20.0);

        let mut pi = make_load_node(
            "n_pi",
            "Raspberry Pi",
            4,
            8.0,
            0,
            5.0,
            10.0,
            None,
            LoadStage::Open,
            None,
        );
        pi.no_project_work = true;
        pi.capabilities.supports_projectless_tasks = true;

        let studio = make_load_node(
            "n_studio",
            "Studio",
            16,
            64.0,
            0,
            20.0,
            30.0,
            None,
            LoadStage::Open,
            None,
        );
        let nodes = vec![pi.clone(), studio.clone()];

        let auto_project_task = make_task(Some("proj_1"));
        let placement = select_node_from_list_with_policy(
            &nodes,
            &auto_project_task,
            Some(&project),
            &local,
            NodeRoutingMode::PreferWorkers,
            false,
        );
        assert_eq!(placement, NodePlacement::Remote("n_studio".to_string()));

        let mut explicit_pi_project = make_task(Some("proj_1"));
        explicit_pi_project.requested_node_id = Some("n_pi".to_string());
        let placement = select_node_from_list_with_policy(
            &nodes,
            &explicit_pi_project,
            Some(&project),
            &local,
            NodeRoutingMode::Balanced,
            false,
        );
        assert!(
            matches!(&placement, NodePlacement::WaitForNode { node_id, reason }
                if node_id == "n_pi" && reason.contains("Raspberry Pi") && reason.contains("no project work")),
            "expected WaitForNode for no_project_work worker, got {placement:?}"
        );

        let mut explicit_pi_projectless = make_task(None);
        explicit_pi_projectless.requested_node_id = Some("n_pi".to_string());
        let placement = select_node_from_list_with_policy(
            &nodes,
            &explicit_pi_projectless,
            None,
            &local,
            NodeRoutingMode::Balanced,
            false,
        );
        assert_eq!(placement, NodePlacement::Remote("n_pi".to_string()));

        let mut explicit_local_project = make_task(Some("proj_1"));
        explicit_local_project.requested_node_id = Some("local".to_string());
        let placement = select_node_from_list_with_pending(
            &nodes,
            &HashMap::new(),
            &explicit_local_project,
            Some(&project),
            &local,
            AutoRoutingPolicy {
                mode: NodeRoutingMode::LocalFirst,
                excluded_nodes: &[],
                local_no_project_work: true,
                ..Default::default()
            },
            false,
        );
        assert!(
            matches!(&placement, NodePlacement::WaitForNode { node_id, reason }
                if node_id == "local" && reason.contains("no project work")),
            "expected WaitForNode for local_no_project_work explicit local, got {placement:?}"
        );

        let placement = select_node_from_list_with_pending(
            &[pi.clone()],
            &HashMap::new(),
            &auto_project_task,
            Some(&project),
            &local,
            AutoRoutingPolicy {
                mode: NodeRoutingMode::LocalFirst,
                excluded_nodes: &[],
                local_no_project_work: true,
                ..Default::default()
            },
            false,
        );
        assert!(
            matches!(&placement, NodePlacement::WaitForNode { node_id, .. } if node_id == "auto"),
            "expected WaitForNode(auto) when local_no_project_work and only no_project_work worker, got {placement:?}"
        );

        let placement = select_node_from_list_with_pending(
            &nodes,
            &HashMap::new(),
            &auto_project_task,
            Some(&project),
            &local,
            AutoRoutingPolicy {
                mode: NodeRoutingMode::LocalFirst,
                excluded_nodes: &[],
                local_no_project_work: true,
                ..Default::default()
            },
            false,
        );
        assert_eq!(placement, NodePlacement::Remote("n_studio".to_string()));

        let mut explicit_local_projectless = make_task(None);
        explicit_local_projectless.requested_node_id = Some("local".to_string());
        let placement = select_node_from_list_with_pending(
            &nodes,
            &HashMap::new(),
            &explicit_local_projectless,
            None,
            &local,
            AutoRoutingPolicy {
                mode: NodeRoutingMode::LocalFirst,
                excluded_nodes: &[],
                local_no_project_work: true,
                ..Default::default()
            },
            false,
        );
        assert_eq!(placement, NodePlacement::Local);
    }
}

#[cfg(test)]
mod returning_worker_tests {
    use super::super::checkout_queue::{self, CheckoutPlan, PlannedCheckout};
    use super::*;
    use crate::orchestrator::restart_resume::claim_interrupted_threads;
    use crate::orchestrator::{node_routing, runner, task_lifecycle, turbo};
    use crate::db::Database;
    use crate::runtime::agent_registry::AgentRegistry;
    use std::future::Future;
    use tokio::net::TcpListener;
    use tokio_tungstenite::WebSocketStream;

    const NODE: &str = "node_mini";
    const PARTIAL: &str = "Half of the answer";
    const FULL: &str = "Half of the answer and the other half";

    struct Conn(WebSocketStream<tokio::net::TcpStream>);

    impl Conn {
        async fn send(&mut self, frame: WorkerToHubFrame) {
            let text = serde_json::to_string(&frame).unwrap();
            self.0.send(Message::Text(text.into())).await.unwrap();
        }

        async fn next_matching<T>(&mut self, pick: impl Fn(HubToWorkerFrame) -> Option<T>) -> T {
            tokio::time::timeout(Duration::from_secs(20), async {
                loop {
                    let message = self.0.next().await.expect("hub closed").unwrap();
                    if let Message::Text(text) = message {
                        if let Some(found) = serde_json::from_str(&text).ok().and_then(&pick) {
                            return found;
                        }
                    }
                }
            })
            .await
            .expect("the hub never sent the frame")
        }

        async fn dispatch(&mut self) -> RemoteTurnDispatch {
            self.next_matching(|frame| match frame {
                HubToWorkerFrame::TaskStartTurn { dispatch, .. } => Some(dispatch),
                _ => None,
            })
            .await
        }

        async fn catch_up(&mut self) -> CatchUp {
            self.next_matching(|frame| match frame {
                HubToWorkerFrame::CatchUp(catch_up) => Some(catch_up),
                HubToWorkerFrame::TaskStartTurn { .. } => panic!("the turn was dispatched twice"),
                _ => None,
            })
            .await
        }

        async fn accepted(&mut self) -> Vec<String> {
            self.next_matching(|frame| match frame {
                HubToWorkerFrame::CatchUp(c) if !c.accepted.is_empty() => Some(c.accepted),
                _ => None,
            })
            .await
        }

        async fn report(&mut self, report: ReturnReport) {
            self.send(WorkerToHubFrame::ReturnReport(Box::new(report))).await;
            self.heartbeat().await;
        }

        async fn heartbeat(&mut self) {
            self.send(WorkerToHubFrame::WorkerHeartbeat(Box::new(heartbeat()))).await;
        }
    }

    fn capabilities() -> WorkerCapabilities {
        WorkerCapabilities {
            protocol_version: Some(WORKER_PROTOCOL_VERSION),
            max_concurrent_tasks: 2,
            supports_projectless_tasks: true,
            supports_turbo_leads: true,
            ..Default::default()
        }
    }

    fn heartbeat() -> WorkerHeartbeat {
        WorkerHeartbeat {
            node_id: NODE.into(),
            worker_version: "0.0.1".into(),
            protocol_version: WORKER_PROTOCOL_VERSION,
            hostname: "mini".into(),
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            target: Some(crate::worker::builds::current_target_triple().to_string()),
            build_id: self_update::build_id().map(str::to_string),
            commit: None,
            can_self_update: Some(false),
            can_git_update: None,
            status: WorkerNodeStatus::Online,
            capabilities: capabilities(),
            telemetry: WorkerTelemetry {
                max_slots: 2,
                ..Default::default()
            },
            synced_config_hash: None,
            synced_config_at: None,
            timestamp: Utc::now().to_rfc3339(),
        }
    }

    struct Hub {
        state: AppState,
        dir: PathBuf,
        listener: TcpListener,
    }

    impl Drop for Hub {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn open_state(dir: &Path) -> AppState {
        let db = Database::open(dir).unwrap();
        let agents = AgentRegistry::open(dir).unwrap();
        agents.register_fast_mock();
        let state = AppState::new_with_data_dir(db, agents, dir.to_path_buf(), 0);
        state
            .mcp
            .secrets()
            .set(&worker_token_secret_key(NODE), "tok")
            .unwrap();
        state
    }

    impl Hub {
        async fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("roger-returning-{}", Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let state = open_state(&dir);
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let now = Utc::now().to_rfc3339();
            state
                .db
                .insert_worker_node(&WorkerNodeRecord {
                    id: NODE.into(),
                    worker_id: None,
                    moved_to_hub: None,
                    name: "Mini".into(),
                    tailscale_url: format!("http://{}", listener.local_addr().unwrap()),
                    token_secret_key: worker_token_secret_key(NODE),
                    enabled: true,
                    no_project_work: false,
                    auto_sync_configs: false,
                    routing_priority: 100,
                    max_slots_override: None,
                    status: WorkerNodeStatus::Online,
                    capabilities: capabilities(),
                    telemetry: heartbeat().telemetry,
                    synced_config_hash: None,
                    synced_config_at: None,
                    last_seen_at: Some(now.clone()),
                    last_error: None,
                    created_at: now.clone(),
                    updated_at: now,
                })
                .unwrap();
            Self { state, dir, listener }
        }

        async fn accept(&self) -> Conn {
            tokio::time::timeout(Duration::from_secs(20), async {
                let (stream, _) = self.listener.accept().await.unwrap();
                Conn(tokio_tungstenite::accept_async(stream).await.unwrap())
            })
            .await
            .expect("the hub never connected")
        }

        async fn connect(&self) -> Conn {
            self.state
                .workers
                .ensure_connection(self.state.clone(), NODE.into())
                .await;
            self.accept().await
        }

        fn task(&self, id: &str) -> OrchTask {
            store::get_task(&self.state.db, id).unwrap().unwrap()
        }

        fn replies(&self, id: &str) -> Vec<String> {
            store::list_task_messages(&self.state.db, id)
                .unwrap()
                .into_iter()
                .filter(|m| m.role == "assistant")
                .map(|m| m.content)
                .collect()
        }

        async fn until<F: Future<Output = bool>>(&self, what: &str, check: impl Fn() -> F) {
            let deadline = Instant::now() + Duration::from_secs(20);
            while !check().await {
                assert!(Instant::now() < deadline, "timed out: {what}");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }

        async fn until_idle(&self, id: &str, status_is_not: &[OrchTaskStatus]) {
            self.until("the thread to settle", || async {
                !status_is_not.contains(&self.task(id).status)
                    && !self.state.orchestrator.is_task_active(id).await
            })
            .await;
        }

        async fn start_thread(&self, conn: &mut Conn) -> (String, RemoteTurnDispatch) {
            self.until("the worker to be online", || async {
                self.state
                    .db
                    .get_worker_node(NODE)
                    .unwrap()
                    .is_some_and(|n| n.status == WorkerNodeStatus::Online)
                    && self.state.workers.connections.lock().await[NODE].connected
            })
            .await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            let task = store::create_task(
                &self.state.db,
                store::CreateOrchTaskParams {
                    title: "Remote work".into(),
                    goal: "Work".into(),
                    agent_id: "mock".into(),
                    model: "mock-default".into(),
                    requested_node_id: Some(NODE.into()),
                    ..Default::default()
                },
            )
            .unwrap();
            store::update_task(
                &self.state.db,
                &task.id,
                UpdateOrchTaskParams {
                    node_id: Some(Some(NODE.into())),
                    ..Default::default()
                },
            )
            .unwrap();
            runner::spawn_task_turn(self.state.clone(), task.id.clone(), "Go".into())
                .await
                .unwrap();
            let dispatch = conn.dispatch().await;
            conn.send(WorkerToHubFrame::TaskProgress {
                task_id: task.id.clone(),
                run_id: dispatch.run_id.clone(),
                delta: Some(PARTIAL.into()),
                thought: None,
                tool_call: None,
                files_changed: false,
            })
            .await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            (task.id, dispatch)
        }

        async fn until_waiting(&self, id: &str) {
            self.until("the thread to wait", || async {
                let task = self.task(id);
                task.current_activity.as_deref() == Some("Waiting for Mini")
                    || task.status == OrchTaskStatus::NeedsDecision
            })
            .await;
            self.until_idle(id, &[OrchTaskStatus::Running]).await;
        }
    }

    fn finished(dispatch: &RemoteTurnDispatch) -> FinishedTurn {
        FinishedTurn {
            task_id: dispatch.task_id.clone(),
            run_id: dispatch.run_id.clone(),
            outcome: "completed".into(),
            content: FULL.into(),
            ..Default::default()
        }
    }

    fn running(dispatch: &RemoteTurnDispatch) -> ReturnReport {
        ReturnReport {
            running: vec![crate::worker::protocol::TurnRef {
                task_id: dispatch.task_id.clone(),
                run_id: dispatch.run_id.clone(),
            }],
            ..Default::default()
        }
    }

    const UNSETTLED: &[OrchTaskStatus] = &[
        OrchTaskStatus::Running,
        OrchTaskStatus::Queued,
        OrchTaskStatus::NeedsDecision,
    ];

    #[tokio::test]
    async fn a_turn_finished_while_away_is_delivered_once() {
        let hub = Hub::new().await;
        let mut conn = hub.connect().await;
        conn.report(ReturnReport::default()).await;
        let (id, dispatch) = hub.start_thread(&mut conn).await;
        drop(conn);
        hub.until_waiting(&id).await;
        assert_eq!(turbo::running_here(&hub.state), 0);
        assert_eq!(hub.state.orchestrator.active_task_count(), 0);

        let mut conn = hub.accept().await;
        conn.report(ReturnReport {
            finished: vec![finished(&dispatch)],
            ..Default::default()
        })
        .await;
        assert_eq!(conn.accepted().await, vec![dispatch.run_id.clone()]);
        assert_eq!(hub.replies(&id).last().map(String::as_str), Some(FULL));
        hub.until_idle(&id, UNSETTLED).await;
        assert_eq!(hub.replies(&id), vec![FULL.to_string()]);
        hub.until("the catch-up to finish", || async {
            hub.state
                .workers
                .catch_up_for(NODE)
                .is_some_and(|c| c.state == CatchUpState::Done && c.turns_received == 1)
        })
        .await;
        let views = hub.state.workers.list_views(&hub.state).unwrap();
        let published = views.iter().find(|view| view.id == NODE).unwrap();
        assert_eq!(published.catch_up, hub.state.workers.catch_up_for(NODE));
    }

    #[tokio::test]
    async fn a_turn_still_running_on_return_carries_on() {
        let hub = Hub::new().await;
        let mut conn = hub.connect().await;
        conn.report(ReturnReport::default()).await;
        let (id, dispatch) = hub.start_thread(&mut conn).await;
        drop(conn);
        hub.until_waiting(&id).await;

        let mut conn = hub.accept().await;
        conn.report(running(&dispatch)).await;
        assert_eq!(conn.catch_up().await, CatchUp::default());
        assert_eq!(hub.task(&id).status, OrchTaskStatus::Running);
        conn.send(WorkerToHubFrame::TurnRecovered(Box::new(finished(&dispatch))))
            .await;
        assert_eq!(conn.accepted().await, vec![dispatch.run_id.clone()]);
        assert_eq!(hub.replies(&id).last().map(String::as_str), Some(FULL));
        hub.until_idle(&id, UNSETTLED).await;
        assert_eq!(hub.replies(&id), vec![FULL.to_string()]);
    }

    #[tokio::test]
    async fn a_hub_restart_in_between_still_delivers() {
        let mut hub = Hub::new().await;
        let mut conn = hub.connect().await;
        conn.report(ReturnReport::default()).await;
        let (id, dispatch) = hub.start_thread(&mut conn).await;
        drop(conn);
        hub.until_waiting(&id).await;
        hub.state.workers.stop_connection(NODE, Duration::from_secs(5)).await.unwrap();

        hub.state = open_state(&hub.dir);
        let claimed = claim_interrupted_threads(&hub.state, &[], &[]).await;
        assert!(claimed.ids.is_empty());
        assert!(claimed.id_set().contains(&id));

        let mut conn = hub.connect().await;
        conn.report(ReturnReport {
            finished: vec![finished(&dispatch)],
            ..Default::default()
        })
        .await;
        assert_eq!(conn.accepted().await, vec![dispatch.run_id.clone()]);
        assert_eq!(hub.replies(&id).last().map(String::as_str), Some(FULL));
        hub.until_idle(&id, UNSETTLED).await;
        assert_eq!(hub.replies(&id).last().map(String::as_str), Some(FULL));
    }

    #[tokio::test]
    async fn a_hub_crash_mid_turn_keeps_waiting_rather_than_resuming() {
        let hub = Hub::new().await;
        let mut conn = hub.connect().await;
        conn.report(ReturnReport::default()).await;
        let (id, _dispatch) = hub.start_thread(&mut conn).await;

        let restarted = open_state(&hub.dir);
        let claimed = claim_interrupted_threads(&restarted, &[], &[]).await;
        assert!(claimed.ids.is_empty());
        let task = hub.task(&id);
        assert_eq!(task.status, OrchTaskStatus::Queued);
        assert_eq!(task.queue_reason.as_deref(), Some("Waiting for Mini"));
        hub.state.orchestrator.stop_active_task(&id).await;
    }

    #[tokio::test]
    async fn cancelling_while_away_cancels_and_cleans_up_on_return() {
        let hub = Hub::new().await;
        let mut conn = hub.connect().await;
        conn.report(ReturnReport::default()).await;
        let (id, dispatch) = hub.start_thread(&mut conn).await;
        drop(conn);
        hub.until_waiting(&id).await;
        task_lifecycle::cancel_task_impl(&hub.state, &id).await.unwrap();

        let mut conn = hub.accept().await;
        conn.report(ReturnReport {
            worktrees: vec![id.clone()],
            ..running(&dispatch)
        })
        .await;
        let cancelled = conn
            .next_matching(|frame| match frame {
                HubToWorkerFrame::TaskCancel { task_id, run_id, .. } => Some((task_id, run_id)),
                HubToWorkerFrame::CatchUp(_) => panic!("the cancel must come before the catch-up"),
                _ => None,
            })
            .await;
        assert_eq!(cancelled, (id.clone(), dispatch.run_id.clone()));
        let catch_up = conn.catch_up().await;
        assert!(catch_up.cancel.is_empty());
        assert_eq!(catch_up.remove_worktrees, vec![id.clone()]);
        assert_eq!(hub.task(&id).status, OrchTaskStatus::Cancelled);
    }

    #[tokio::test]
    async fn a_thread_merged_while_away_is_removed_only_if_its_work_reached_the_hub() {
        let hub = Hub::new().await;
        let mut conn = hub.connect().await;
        conn.report(ReturnReport::default()).await;
        let (id, dispatch) = hub.start_thread(&mut conn).await;
        conn.send(WorkerToHubFrame::ReturnReport(Box::new(ReturnReport {
            finished: vec![finished(&dispatch)],
            ..Default::default()
        })))
        .await;
        conn.catch_up().await;
        hub.until_idle(&id, UNSETTLED).await;
        let project = hub
            .state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "Orchard".into(),
                ..Default::default()
            })
            .unwrap();
        hub.state
            .db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE orch_tasks SET project_id = ?2 WHERE id = ?1",
                    rusqlite::params![id, project.id],
                )
                .map_err(|e| e.to_string())
            })
            .unwrap();
        store::update_task(
            &hub.state.db,
            &id,
            store::UpdateOrchTaskParams {
                merged_at: Some(Some(store::now_rfc3339())),
                ..Default::default()
            },
        )
        .unwrap();
        drop(conn);

        let mut conn = hub.accept().await;
        conn.report(ReturnReport {
            worktrees: vec![id.clone()],
            ..Default::default()
        })
        .await;
        let catch_up = conn.catch_up().await;
        assert_eq!(catch_up.remove_if_exported, vec![id.clone()]);
        assert!(catch_up.remove_worktrees.is_empty());
    }

    #[tokio::test]
    async fn running_elsewhere_ignores_the_late_result() {
        let hub = Hub::new().await;
        hub.state
            .db
            .patch_settings(crate::models::PatchSettingsReq {
                acp_permission_mode: Some("bypass".into()),
                ..Default::default()
            })
            .unwrap();
        let mut conn = hub.connect().await;
        conn.report(ReturnReport::default()).await;
        let (id, dispatch) = hub.start_thread(&mut conn).await;
        drop(conn);
        hub.until("the run-elsewhere card", || async {
            hub.task(&id).status == OrchTaskStatus::NeedsDecision
        })
        .await;
        let card = store::list_decisions(&hub.state.db, Some(&id))
            .unwrap()
            .into_iter()
            .find(|d| d.status == "pending")
            .unwrap();
        let option = card
            .options
            .iter()
            .find(|o| o.label == "Run on Local")
            .unwrap()
            .id
            .clone();
        store::resolve_decision(&hub.state.db, &card.id, "Run on Local", None).unwrap();
        node_routing::handle_node_routing_decision_resolved(
            &hub.state,
            &card,
            Some(&option),
            "Run on Local",
        )
        .await
        .unwrap();
        hub.until_idle(&id, UNSETTLED).await;
        assert_eq!(hub.task(&id).node_id, None);

        let mut conn = hub.accept().await;
        conn.report(ReturnReport {
            finished: vec![finished(&dispatch)],
            worktrees: vec![id.clone()],
            ..Default::default()
        })
        .await;
        let catch_up = conn.catch_up().await;
        assert_eq!(catch_up.accepted, vec![dispatch.run_id.clone()]);
        assert_eq!(catch_up.remove_worktrees, vec![id.clone()]);
        let replies = hub.replies(&id);
        assert!(replies.iter().all(|r| r != FULL), "{replies:?}");
        assert!(
            replies.last().unwrap().contains("no longer awaited"),
            "{replies:?}"
        );
    }

    #[tokio::test]
    async fn a_run_the_worker_lost_is_queued_to_resume() {
        let hub = Hub::new().await;
        let mut conn = hub.connect().await;
        conn.report(ReturnReport::default()).await;
        let (id, _dispatch) = hub.start_thread(&mut conn).await;
        drop(conn);
        hub.until_waiting(&id).await;

        let mut conn = hub.accept().await;
        conn.send(WorkerToHubFrame::ReturnReport(Box::default())).await;
        conn.catch_up().await;
        let task = hub.task(&id);
        assert_eq!(task.queue_reason.as_deref(), Some("Resuming on Mini"));
        assert!(store::awaited_run_for_task(&hub.state.db, &id).unwrap().is_none());
        conn.heartbeat().await;
        assert_eq!(conn.dispatch().await.task_id, id);
        hub.state.orchestrator.stop_active_task(&id).await;
    }

    #[tokio::test]
    async fn an_older_worker_behaves_as_before() {
        let hub = Hub::new().await;
        let mut conn = hub.connect().await;
        conn.heartbeat().await;
        let (id, dispatch) = hub.start_thread(&mut conn).await;
        drop(conn);
        hub.until("the thread to queue", || async {
            hub.task(&id).queue_reason.as_deref() == Some("Worker offline")
                || hub.task(&id).status == OrchTaskStatus::NeedsDecision
        })
        .await;
        hub.until_idle(&id, &[OrchTaskStatus::Running]).await;
        assert!(store::get_remote_run(&hub.state.db, &id, &dispatch.run_id)
            .unwrap()
            .is_none());
        assert_eq!(hub.replies(&id), vec![PARTIAL.to_string()]);
        assert!(hub.state.workers.catch_up_for(NODE).is_none());
    }

    #[tokio::test]
    async fn a_clone_cut_off_by_a_drop_waits_instead_of_failing() {
        let hub = Hub::new().await;
        let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", unused.local_addr().unwrap());
        drop(unused);
        let mut node = hub.state.db.get_worker_node(NODE).unwrap().unwrap();
        hub.state.db.delete_worker_node(NODE).unwrap();
        node.tailscale_url = url;
        hub.state.db.insert_worker_node(&node).unwrap();
        lock(&hub.state.workers.reporters).insert(NODE.into(), true);

        let task = store::create_task(
            &hub.state.db,
            store::CreateOrchTaskParams {
                title: "Clone first".into(),
                goal: "Work".into(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                requested_node_id: Some(NODE.into()),
                ..Default::default()
            },
        )
        .unwrap();
        let plan = CheckoutPlan {
            local_repos: Vec::new(),
            worker_node_id: Some(NODE.into()),
            worker_name: Some("Mini".into()),
            worker_repos: vec![PlannedCheckout {
                repo_id: "repo".into(),
                github_repo: "acme/app".into(),
                remote_url: "https://github.com/acme/app.git".into(),
                base_branch: None,
                saved_path: None,
                is_target: true,
                can_bundle_fallback: false,
            }],
            queue_reason: "Cloning".into(),
        };
        checkout_queue::spawn_checkout_and_start(hub.state.clone(), task.id.clone(), plan, false);
        hub.until("the thread to wait", || async {
            !checkout_queue::is_checkout_in_flight(&task.id)
        })
        .await;
        let after = hub.task(&task.id);
        assert_ne!(after.status, OrchTaskStatus::Failed, "{:?}", after.error);
        assert_eq!(after.queue_reason.as_deref(), Some("Waiting for Mini"));
    }
}
