use roger_mcp::registry::McpServerConfig;
use roger_backend_models::models::{
    AgentConfig, AppSettings, GitDiffResponse, PermissionRequestEvent, PlanEntry, ToolCallRecord,
};
use ring::digest::{digest, SHA256};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;

pub const WORKER_PROTOCOL_VERSION: u32 = 3;
/// why: the library default of 16 MiB dropped the connection on one large file or report.
pub const MAX_SESSION_FRAME_BYTES: usize = 64 * 1024 * 1024;
pub const DEFAULT_WORKER_PORT: u16 = 47822;
pub const TURN_OUTCOME_PAUSED_FOR_LOAD: &str = "paused_for_load";
pub const TURN_OUTCOME_SAFEGUARD_BLOCKED: &str = "safeguard_blocked";

pub use roger_backend_models::worker_types::{
    Admission, LoadCaps, LoadStage, PatchWorkerReq, WorkerAgentCapability, WorkerCapabilities,
    WorkerHubBuildInfo, WorkerMismatchKind, WorkerNodeRecord, WorkerNodeStatus, WorkerTelemetry,
    WorkerUpdateState, WorkerUpdateStatus,
};
pub use roger_protocol::{CheckoutState, OriginSync};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerHeartbeat {
    pub node_id: String,
    pub worker_version: String,
    pub protocol_version: u32,
    pub hostname: String,
    pub os: String,
    pub arch: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub build_id: Option<String>,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub can_self_update: Option<bool>,
    #[serde(default)]
    pub can_git_update: Option<bool>,
    pub status: WorkerNodeStatus,
    pub capabilities: WorkerCapabilities,
    pub telemetry: WorkerTelemetry,
    #[serde(default)]
    pub synced_config_hash: Option<String>,
    #[serde(default)]
    pub synced_config_at: Option<String>,
    pub timestamp: String,
}

impl WorkerHeartbeat {
    pub fn normalized_capabilities(&self) -> WorkerCapabilities {
        merge_worker_identity(
            self.capabilities.clone(),
            &self.worker_version,
            self.protocol_version,
            &self.hostname,
            &self.os,
            &self.arch,
            self.target.as_deref(),
            self.build_id.as_deref(),
            self.commit.as_deref(),
            self.can_self_update,
            self.can_git_update,
        )
    }
}

#[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
fn merge_worker_identity(
    mut caps: WorkerCapabilities,
    worker_version: &str,
    protocol_version: u32,
    hostname: &str,
    os: &str,
    arch: &str,
    target: Option<&str>,
    build_id: Option<&str>,
    commit: Option<&str>,
    can_self_update: Option<bool>,
    can_git_update: Option<bool>,
) -> WorkerCapabilities {
    let non_empty = |s: &str| {
        let trimmed = s.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    };
    if caps.worker_version.as_deref().map(str::trim).is_none_or(str::is_empty) {
        caps.worker_version = non_empty(worker_version);
    }
    if caps.hostname.as_deref().map(str::trim).is_none_or(str::is_empty) {
        caps.hostname = non_empty(hostname);
    }
    if caps.os.as_deref().map(str::trim).is_none_or(str::is_empty) {
        caps.os = non_empty(os);
    }
    if caps.arch.as_deref().map(str::trim).is_none_or(str::is_empty) {
        caps.arch = non_empty(arch);
    }
    if caps.target.as_deref().map(str::trim).is_none_or(str::is_empty) {
        caps.target = target.and_then(non_empty);
    }
    caps.protocol_version = Some(protocol_version);
    if caps.build_id.as_deref().map(str::trim).is_none_or(str::is_empty) {
        caps.build_id = build_id.and_then(non_empty);
    }
    if caps.commit.as_deref().map(str::trim).is_none_or(str::is_empty) {
        caps.commit = commit.and_then(non_empty);
    }
    if caps.can_self_update.is_none() {
        caps.can_self_update = can_self_update;
    }
    if caps.can_git_update.is_none() {
        caps.can_git_update = can_git_update;
    }
    caps
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerNodeView {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_id: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub tailscale_url: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub no_project_work: bool,
    #[serde(default)]
    pub auto_sync_configs: bool,
    #[serde(default)]
    pub routing_priority: i32,
    #[serde(default)]
    pub max_slots_override: Option<u32>,
    #[serde(default)]
    pub status: WorkerNodeStatus,
    #[serde(default)]
    pub capabilities: WorkerCapabilities,
    #[serde(default)]
    pub telemetry: WorkerTelemetry,
    #[serde(default)]
    pub synced_config_hash: Option<String>,
    #[serde(default)]
    pub synced_config_at: Option<String>,
    #[serde(default)]
    pub hub_config_hash: Option<String>,
    #[serde(default)]
    pub config_in_sync: bool,
    #[serde(default)]
    pub update_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mismatch: Option<WorkerMismatchKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub_build: Option<WorkerHubBuildInfo>,
    #[serde(default)]
    pub update_status: WorkerUpdateStatus,
    #[serde(default)]
    pub last_seen_at: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catch_up: Option<roger_protocol::WorkerCatchUp>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

impl WorkerNodeView {
    #[cfg(any(test, feature = "test-support"))]
    pub fn from_record(rec: WorkerNodeRecord, hub_config_hash: Option<String>) -> Self {
        Self::from_record_with_update(rec, hub_config_hash, WorkerUpdateStatus::default())
    }

    pub fn from_record_with_update(
        rec: WorkerNodeRecord,
        hub_config_hash: Option<String>,
        mut update_status: WorkerUpdateStatus,
    ) -> Self {
        let config_in_sync = match (
            rec.synced_config_hash.as_deref(),
            hub_config_hash.as_deref(),
        ) {
            (Some(worker_hash), Some(hub_hash)) => !hub_hash.is_empty() && worker_hash == hub_hash,
            _ => false,
        };
        let hub_build = super::self_update::hub_build_info();
        let mismatch = super::self_update::classify_mismatch(&rec.capabilities, &hub_build);
        let update_available = mismatch.is_some_and(WorkerMismatchKind::allows_auto_update)
            || mismatch == Some(WorkerMismatchKind::PlatformMismatch);
        if update_available
            && update_status.state == WorkerUpdateState::Idle
            && !super::self_update::can_update_worker(&rec.capabilities, &hub_build)
        {
            update_status.state = WorkerUpdateState::Unsupported;
            if update_status.error.is_none() {
                update_status.error =
                    super::self_update::missing_build_message(&rec.capabilities, &hub_build);
            }
        }
        Self {
            id: rec.id,
            worker_id: rec.worker_id,
            name: rec.name,
            tailscale_url: rec.tailscale_url,
            enabled: rec.enabled,
            no_project_work: rec.no_project_work,
            auto_sync_configs: rec.auto_sync_configs,
            routing_priority: rec.routing_priority,
            max_slots_override: rec.max_slots_override,
            status: rec.status,
            capabilities: rec.capabilities,
            telemetry: rec.telemetry,
            synced_config_hash: rec.synced_config_hash,
            synced_config_at: rec.synced_config_at,
            hub_config_hash,
            config_in_sync,
            update_available,
            mismatch,
            hub_build: Some(hub_build),
            update_status,
            last_seen_at: rec.last_seen_at,
            last_error: rec.last_error,
            catch_up: None,
            created_at: rec.created_at,
            updated_at: rec.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkerSyncedSettings {
    pub execution_mode: String,
    pub antigravity_cli_path: String,
    pub antigravity_model: String,
    pub antigravity_agent: String,
    pub antigravity_minimal_customizations: bool,
    pub antigravity_permission_mode: String,
    pub claude_cli_path: String,
    pub claude_model: String,
    pub claude_permission_mode: String,
    pub acp_permission_mode: String,
    pub claude_minimal_mode: bool,
    pub compute_caps_enabled: bool,
    pub compute_auto_pause_enabled: bool,
    pub compute_max_cpu_pct: u8,
    pub compute_max_gpu_pct: u8,
    pub compute_max_ram_pct: u8,
    pub compute_max_heavy_commands: u32,
    pub compute_sleep_idle_minutes: u32,
}

impl WorkerSyncedSettings {
    pub fn from_app_settings(s: &AppSettings) -> Self {
        Self {
            execution_mode: s.execution_mode.clone(),
            antigravity_cli_path: s.antigravity_cli_path.clone(),
            antigravity_model: s.antigravity_model.clone(),
            antigravity_agent: s.antigravity_agent.clone(),
            antigravity_minimal_customizations: s.antigravity_minimal_customizations,
            antigravity_permission_mode: s.antigravity_permission_mode.clone(),
            claude_cli_path: s.claude_cli_path.clone(),
            claude_model: s.claude_model.clone(),
            claude_permission_mode: s.claude_permission_mode.clone(),
            acp_permission_mode: s.acp_permission_mode.clone(),
            claude_minimal_mode: s.claude_minimal_mode,
            compute_caps_enabled: s.compute_caps_enabled,
            compute_auto_pause_enabled: s.compute_auto_pause_enabled,
            compute_max_cpu_pct: s.compute_max_cpu_pct,
            compute_max_gpu_pct: s.compute_max_gpu_pct,
            compute_max_ram_pct: s.compute_max_ram_pct,
            compute_max_heavy_commands: s.compute_max_heavy_commands,
            compute_sleep_idle_minutes: s.compute_sleep_idle_minutes,
        }
    }

    pub fn apply_to_app_settings(&self, target: &mut AppSettings) {
        target.execution_mode = self.execution_mode.clone();
        if !self.antigravity_cli_path.trim().is_empty() {
            target.antigravity_cli_path = self.antigravity_cli_path.clone();
        }
        target.antigravity_model = self.antigravity_model.clone();
        target.antigravity_agent = self.antigravity_agent.clone();
        target.antigravity_minimal_customizations = self.antigravity_minimal_customizations;
        target.antigravity_permission_mode = self.antigravity_permission_mode.clone();
        if !self.claude_cli_path.trim().is_empty() {
            target.claude_cli_path = self.claude_cli_path.clone();
        }
        target.claude_model = self.claude_model.clone();
        target.claude_permission_mode = self.claude_permission_mode.clone();
        target.acp_permission_mode = self.acp_permission_mode.clone();
        target.claude_minimal_mode = self.claude_minimal_mode;
        target.compute_caps_enabled = self.compute_caps_enabled;
        target.compute_auto_pause_enabled = self.compute_auto_pause_enabled;
        target.compute_max_cpu_pct = self.compute_max_cpu_pct;
        target.compute_max_gpu_pct = self.compute_max_gpu_pct;
        target.compute_max_ram_pct = self.compute_max_ram_pct;
        target.compute_max_heavy_commands = self.compute_max_heavy_commands;
        target.compute_sleep_idle_minutes = self.compute_sleep_idle_minutes;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerConfigSyncBundle {
    pub config_hash: String,
    pub synced_at: String,
    pub mcp_servers: Vec<McpServerConfig>,
    #[serde(default)]
    pub mcp_secrets: BTreeMap<String, String>,
    #[serde(default)]
    pub git_credentials: BTreeMap<String, String>,
    pub agents: Vec<AgentConfig>,
    pub settings: WorkerSyncedSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkerConfigSyncResult {
    pub config_hash: String,
    pub synced_at: String,
    pub mcp_server_count: usize,
    pub secret_count: usize,
    pub agent_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StagedMediaFile {
    pub worker_path: String,
    pub filename: String,
    #[serde(default)]
    pub content_b64: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteExtraRepo {
    pub repo_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_sha: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RemoteBranch {
    pub branch: String,
    pub sha: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct RemoteTurnDispatch {
    pub task_id: String,
    pub run_id: String,
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
    #[serde(default)]
    pub extra_repos: Vec<RemoteExtraRepo>,
    pub repo_slug: String,
    pub branch: String,
    pub base_branch: String,
    pub base_sha: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unmerged: Vec<RemoteBranch>,
    pub use_worktree: bool,
    pub agent_id: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub effort: Option<String>,
    pub prompt: String,
    pub context_block: String,
    pub session_token: String,
    #[serde(default)]
    pub acp_session_id: Option<String>,
    #[serde(default)]
    pub env_overrides: HashMap<String, String>,
    #[serde(default)]
    pub skip_permission_prompts: bool,
    #[serde(default)]
    pub may_pause: bool,
    #[serde(default)]
    pub auto_merge_base: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recap: Option<String>,
}

impl std::fmt::Debug for RemoteTurnDispatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut env_override_keys: Vec<&str> =
            self.env_overrides.keys().map(String::as_str).collect();
        env_override_keys.sort_unstable();
        f.debug_struct("RemoteTurnDispatch")
            .field("task_id", &self.task_id)
            .field("run_id", &self.run_id)
            .field("project_id", &self.project_id)
            .field("repo_id", &self.repo_id)
            .field("extra_repos", &self.extra_repos)
            .field("repo_slug", &self.repo_slug)
            .field("branch", &self.branch)
            .field("base_branch", &self.base_branch)
            .field("base_sha", &self.base_sha)
            .field("branch_sha", &self.branch_sha)
            .field("unmerged", &self.unmerged)
            .field("use_worktree", &self.use_worktree)
            .field("agent_id", &self.agent_id)
            .field("model", &self.model)
            .field("effort", &self.effort)
            .field("prompt", &self.prompt)
            .field("context_block", &self.context_block)
            .field("session_token", &"[REDACTED]")
            .field("acp_session_id", &self.acp_session_id)
            .field("env_override_keys", &env_override_keys)
            .field("skip_permission_prompts", &self.skip_permission_prompts)
            .field("may_pause", &self.may_pause)
            .field("auto_merge_base", &self.auto_merge_base)
            .field("recap", &self.recap)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TurnRef {
    pub task_id: String,
    pub run_id: String,
}

/// why: the whole turn, not the last delta, as anything streamed while the hub was away is gone.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FinishedTurn {
    pub task_id: String,
    pub run_id: String,
    pub outcome: String,
    #[serde(default)]
    pub acp_session_id: Option<String>,
    #[serde(default)]
    pub head_sha: Option<String>,
    #[serde(default)]
    pub dirty: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub thought: String,
    #[serde(default)]
    pub tool_calls: Vec<ToolCallRecord>,
}

/// why: sent on every connection, after the kept results; a worker that never sends it cannot keep a turn's result.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReturnReport {
    #[serde(default)]
    pub running: Vec<TurnRef>,
    #[serde(default)]
    pub finished: Vec<FinishedTurn>,
    #[serde(default)]
    pub worktrees: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CatchUp {
    #[serde(default)]
    pub accepted: Vec<String>,
    #[serde(default)]
    pub cancel: Vec<String>,
    #[serde(default)]
    pub remove_worktrees: Vec<String>,
    #[serde(default)]
    pub remove_if_exported: Vec<String>,
}

/// why: `POST /worker/exec` runs a hub's check on a commit, as a hub with no project work cannot.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkerExecReq {
    pub exec_id: String,
    pub project_id: String,
    #[serde(default)]
    pub repo_id: Option<String>,
    pub repo_slug: String,
    pub head_sha: String,
    /// why: a base64 git bundle, for commits this worker may not have.
    #[serde(default)]
    pub bundle_b64: Option<String>,
    pub script: String,
    pub timeout_secs: u64,
    /// why: written into `$ROGER_EXEC_SCRATCH` before the script starts.
    #[serde(default)]
    pub inputs: BTreeMap<String, String>,
    /// why: read back from `$ROGER_EXEC_SCRATCH` after the script ends.
    #[serde(default)]
    pub collect: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorkerExecState {
    #[default]
    Running,
    Finished,
    TimedOut,
}

/// why: the reply of `GET /worker/exec/{exec_id}`; an unknown id answers 404.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkerExecStatus {
    pub state: WorkerExecState,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub stdout: String,
    #[serde(default)]
    pub output: String,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum HubToWorkerFrame {
    #[serde(rename = "hub:catch_up")]
    CatchUp(CatchUp),
    #[serde(rename = "task:start_turn")]
    TaskStartTurn {
        req_id: String,
        dispatch: RemoteTurnDispatch,
    },
    #[serde(rename = "task:cancel")]
    TaskCancel {
        task_id: String,
        run_id: String,
        reason: String,
    },
    #[serde(rename = "task:permission_respond")]
    TaskPermissionRespond {
        request_id: String,
        option_id: String,
        allow_always: bool,
    },
    #[serde(rename = "task:diff_request")]
    TaskDiffRequest {
        req_id: String,
        task_id: String,
        base_branch: Option<String>,
    },
    #[serde(rename = "task:file_request")]
    TaskFileRequest {
        req_id: String,
        task_id: String,
        rel_path: String,
    },
    #[serde(rename = "task:image_request")]
    TaskImageRequest {
        req_id: String,
        task_id: String,
        rel_path: String,
    },
    #[serde(rename = "task:cleanup")]
    TaskCleanup {
        req_id: String,
        task_id: String,
    },
    #[serde(rename = "worktree:cleanup")]
    WorktreeCleanup {
        req_id: String,
        project_id: String,
        branch: String,
        #[serde(default)]
        only_if_exported: bool,
    },
    #[serde(rename = "config:sync")]
    ConfigSync {
        req_id: String,
        bundle: WorkerConfigSyncBundle,
    },
    #[serde(rename = "mcp:http_response")]
    McpHttpResponse {
        req_id: String,
        status: u16,
        headers: HashMap<String, String>,
        body: String,
    },
    #[serde(rename = "repo:sync")]
    RepoSync {
        project_id: String,
        origin_url: String,
        base_branch: String,
    },
    #[serde(rename = "vault:prepare_drop")]
    VaultPrepareDrop {
        req_id: String,
        task_id: String,
        drop_id: String,
    },
    #[serde(rename = "vault:inspect_drop")]
    VaultInspectDrop {
        req_id: String,
        task_id: String,
        drop_id: String,
        #[serde(default)]
        explicit_key: Option<String>,
    },
    #[serde(rename = "vault:read_drop")]
    VaultReadDrop {
        req_id: String,
        task_id: String,
        drop_id: String,
        #[serde(default)]
        explicit_key: Option<String>,
    },
    #[serde(rename = "vault:shred_drop")]
    VaultShredDrop {
        req_id: String,
        task_id: String,
        drop_id: String,
    },
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum WorkerToHubFrame {
    #[serde(rename = "worker:return_report")]
    ReturnReport(Box<ReturnReport>),
    #[serde(rename = "task:turn_recovered")]
    TurnRecovered(Box<FinishedTurn>),
    #[serde(rename = "worker:heartbeat")]
    WorkerHeartbeat(Box<WorkerHeartbeat>),
    #[serde(rename = "task:progress")]
    TaskProgress {
        task_id: String,
        run_id: String,
        #[serde(default)]
        delta: Option<String>,
        #[serde(default)]
        thought: Option<String>,
        #[serde(default)]
        tool_call: Option<ToolCallRecord>,
        #[serde(default)]
        files_changed: bool,
    },
    #[serde(rename = "task:plan")]
    TaskPlan {
        task_id: String,
        run_id: String,
        #[serde(default)]
        entries: Vec<PlanEntry>,
    },
    #[serde(rename = "task:permission_requested")]
    TaskPermissionRequested {
        task_id: String,
        request_id: String,
        event: PermissionRequestEvent,
    },
    #[serde(rename = "task:turn_finished")]
    TaskTurnFinished {
        task_id: String,
        run_id: String,
        outcome: String,
        #[serde(default)]
        acp_session_id: Option<String>,
        #[serde(default)]
        head_sha: Option<String>,
        #[serde(default)]
        dirty: bool,
        #[serde(default)]
        error: Option<String>,
    },
    #[serde(rename = "task:diff_response")]
    TaskDiffResponse {
        req_id: String,
        #[serde(default)]
        diff: Option<GitDiffResponse>,
        #[serde(default)]
        error: Option<String>,
    },
    #[serde(rename = "task:file_response")]
    TaskFileResponse {
        req_id: String,
        #[serde(default)]
        content: Option<String>,
        #[serde(default)]
        error: Option<String>,
    },
    #[serde(rename = "task:image_response")]
    TaskImageResponse {
        req_id: String,
        #[serde(default)]
        mime: Option<String>,
        #[serde(default)]
        content_b64: Option<String>,
        #[serde(default)]
        error: Option<String>,
    },
    #[serde(rename = "task:cleanup_response")]
    TaskCleanupResponse {
        req_id: String,
        ok: bool,
        #[serde(default)]
        error: Option<String>,
    },
    #[serde(rename = "worktree:cleanup_response")]
    WorktreeCleanupResponse {
        req_id: String,
        ok: bool,
        #[serde(default)]
        error: Option<String>,
    },
    #[serde(rename = "config:sync_response")]
    ConfigSyncResponse {
        req_id: String,
        #[serde(default)]
        result: Option<WorkerConfigSyncResult>,
        #[serde(default)]
        error: Option<String>,
    },
    #[serde(rename = "mcp:http_request")]
    McpHttpRequest {
        req_id: String,
        method: String,
        path_and_query: String,
        bearer_token: String,
        body: String,
        #[serde(default)]
        staged_files: Vec<StagedMediaFile>,
    },
    #[serde(rename = "mcp:http_cancel")]
    McpHttpCancel { req_id: String },
    #[serde(rename = "repo:checkout_updated")]
    CheckoutUpdated {
        repo_id: String,
        state: CheckoutState,
    },
    #[serde(rename = "vault:prepare_drop_response")]
    VaultPrepareDropResponse {
        req_id: String,
        #[serde(default)]
        path: Option<String>,
        #[serde(default)]
        error: Option<String>,
    },
    #[serde(rename = "vault:inspect_drop_response")]
    VaultInspectDropResponse {
        req_id: String,
        #[serde(default)]
        key: Option<String>,
        #[serde(default)]
        byte_len: Option<usize>,
        #[serde(default)]
        sha256_prefix: Option<String>,
        #[serde(default)]
        error: Option<String>,
    },
    #[serde(rename = "vault:read_drop_response")]
    VaultReadDropResponse {
        req_id: String,
        #[serde(default)]
        key: Option<String>,
        #[serde(default)]
        value: Option<String>,
        #[serde(default)]
        byte_len: Option<usize>,
        #[serde(default)]
        sha256_prefix: Option<String>,
        #[serde(default)]
        error: Option<String>,
    },
    #[serde(rename = "vault:shred_drop_response")]
    VaultShredDropResponse {
        req_id: String,
        #[serde(default)]
        deleted: bool,
        #[serde(default)]
        error: Option<String>,
    },
}

impl std::fmt::Debug for WorkerToHubFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::WorkerHeartbeat(hb) => f.debug_tuple("WorkerHeartbeat").field(hb).finish(),
            Self::ReturnReport(report) => f.debug_tuple("ReturnReport").field(report).finish(),
            Self::TurnRecovered(turn) => f.debug_tuple("TurnRecovered").field(turn).finish(),
            Self::TaskProgress {
                task_id,
                run_id,
                delta,
                thought,
                tool_call,
                files_changed,
            } => f
                .debug_struct("TaskProgress")
                .field("task_id", task_id)
                .field("run_id", run_id)
                .field("delta", delta)
                .field("thought", thought)
                .field("tool_call", tool_call)
                .field("files_changed", files_changed)
                .finish(),
            Self::TaskPlan {
                task_id,
                run_id,
                entries,
            } => f
                .debug_struct("TaskPlan")
                .field("task_id", task_id)
                .field("run_id", run_id)
                .field("entries", entries)
                .finish(),
            Self::TaskPermissionRequested {
                task_id,
                request_id,
                event,
            } => f
                .debug_struct("TaskPermissionRequested")
                .field("task_id", task_id)
                .field("request_id", request_id)
                .field("event", event)
                .finish(),
            Self::TaskTurnFinished {
                task_id,
                run_id,
                outcome,
                acp_session_id,
                head_sha,
                dirty,
                error,
            } => f
                .debug_struct("TaskTurnFinished")
                .field("task_id", task_id)
                .field("run_id", run_id)
                .field("outcome", outcome)
                .field("acp_session_id", acp_session_id)
                .field("head_sha", head_sha)
                .field("dirty", dirty)
                .field("error", error)
                .finish(),
            Self::TaskDiffResponse {
                req_id,
                diff,
                error,
            } => f
                .debug_struct("TaskDiffResponse")
                .field("req_id", req_id)
                .field("diff", diff)
                .field("error", error)
                .finish(),
            Self::TaskFileResponse {
                req_id,
                content,
                error,
            } => f
                .debug_struct("TaskFileResponse")
                .field("req_id", req_id)
                .field("content", content)
                .field("error", error)
                .finish(),
            Self::TaskImageResponse {
                req_id,
                mime,
                content_b64,
                error,
            } => f
                .debug_struct("TaskImageResponse")
                .field("req_id", req_id)
                .field("mime", mime)
                .field("content_b64", content_b64)
                .field("error", error)
                .finish(),
            Self::TaskCleanupResponse { req_id, ok, error } => f
                .debug_struct("TaskCleanupResponse")
                .field("req_id", req_id)
                .field("ok", ok)
                .field("error", error)
                .finish(),
            Self::WorktreeCleanupResponse { req_id, ok, error } => f
                .debug_struct("WorktreeCleanupResponse")
                .field("req_id", req_id)
                .field("ok", ok)
                .field("error", error)
                .finish(),
            Self::ConfigSyncResponse {
                req_id,
                result,
                error,
            } => f
                .debug_struct("ConfigSyncResponse")
                .field("req_id", req_id)
                .field("result", result)
                .field("error", error)
                .finish(),
            Self::McpHttpRequest {
                req_id,
                method,
                path_and_query,
                bearer_token: _,
                body,
                staged_files,
            } => f
                .debug_struct("McpHttpRequest")
                .field("req_id", req_id)
                .field("method", method)
                .field("path_and_query", path_and_query)
                .field("bearer_token", &"[REDACTED]")
                .field("body", body)
                .field("staged_files", staged_files)
                .finish(),
            Self::McpHttpCancel { req_id } => f
                .debug_struct("McpHttpCancel")
                .field("req_id", req_id)
                .finish(),
            Self::CheckoutUpdated { repo_id, state } => f
                .debug_struct("CheckoutUpdated")
                .field("repo_id", repo_id)
                .field("state", state)
                .finish(),
            Self::VaultPrepareDropResponse {
                req_id,
                path,
                error,
            } => f
                .debug_struct("VaultPrepareDropResponse")
                .field("req_id", req_id)
                .field("path", path)
                .field("error", error)
                .finish(),
            Self::VaultInspectDropResponse {
                req_id,
                key,
                byte_len,
                sha256_prefix,
                error,
            } => f
                .debug_struct("VaultInspectDropResponse")
                .field("req_id", req_id)
                .field("key", key)
                .field("byte_len", byte_len)
                .field("sha256_prefix", sha256_prefix)
                .field("error", error)
                .finish(),
            Self::VaultReadDropResponse {
                req_id,
                key,
                value,
                byte_len,
                sha256_prefix,
                error,
            } => f
                .debug_struct("VaultReadDropResponse")
                .field("req_id", req_id)
                .field("key", key)
                .field("value", &value.as_ref().map(|_| "[REDACTED]"))
                .field("byte_len", byte_len)
                .field("sha256_prefix", sha256_prefix)
                .field("error", error)
                .finish(),
            Self::VaultShredDropResponse {
                req_id,
                deleted,
                error,
            } => f
                .debug_struct("VaultShredDropResponse")
                .field("req_id", req_id)
                .field("deleted", deleted)
                .field("error", error)
                .finish(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct WorkerPairReq {
    pub name: String,
    pub tailscale_url: String,
    pub pairing_token: String,
    #[serde(default = "default_true_bool")]
    pub auto_sync_configs: bool,
    #[serde(default)]
    pub routing_priority: Option<i32>,
    #[serde(default)]
    pub max_slots_override: Option<u32>,
    #[serde(default)]
    pub projects_root: Option<String>,
    #[serde(default)]
    pub no_project_work: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkerCheckoutReq {
    pub github_repo: String,
    pub remote_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkerCheckoutResp {
    pub state: CheckoutState,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkerSetProjectsRootReq {
    pub projects_root: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkerSetRepoPathReq {
    pub path: String,
}

fn default_true_bool() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct WorkerSyncConfigReq {
    #[serde(default = "default_true_bool")]
    pub include_mcp_secrets: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WorkerRefsResponse {
    pub project_id: String,
    pub has_repo: bool,
    #[serde(default)]
    pub refs: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerProbeResponse {
    pub ok: bool,
    pub node_id: String,
    pub worker_version: String,
    pub protocol_version: u32,
    pub hostname: String,
    pub os: String,
    pub arch: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub build_id: Option<String>,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub can_self_update: Option<bool>,
    #[serde(default)]
    pub can_git_update: Option<bool>,
    pub capabilities: WorkerCapabilities,
    pub telemetry: WorkerTelemetry,
    #[serde(default)]
    pub synced_config_hash: Option<String>,
    #[serde(default)]
    pub synced_config_at: Option<String>,
}

impl WorkerProbeResponse {
    pub fn normalized_capabilities(&self) -> WorkerCapabilities {
        merge_worker_identity(
            self.capabilities.clone(),
            &self.worker_version,
            self.protocol_version,
            &self.hostname,
            &self.os,
            &self.arch,
            self.target.as_deref(),
            self.build_id.as_deref(),
            self.commit.as_deref(),
            self.can_self_update,
            self.can_git_update,
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct WorkerUpdateFromGitReq {
    #[serde(default)]
    pub target_commit: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub repo_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct WorkerUpdateFromGitResp {
    pub ok: bool,
    #[serde(default)]
    pub already_up_to_date: bool,
    #[serde(default)]
    pub build_id: Option<String>,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerSeedOriginReq {
    pub origin_url: String,
    #[serde(default)]
    pub branch: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkerRepoSyncReq {
    pub origin_url: String,
    pub base_branch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerRepoSyncResp {
    pub refs: WorkerRefsResponse,
    pub origin: OriginSync,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkerPushBranchReq {
    pub project_id: String,
    pub branch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkerPushBranchResp {
    pub pushed_sha: String,
}

pub fn is_tailscale_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            octets[0] == 100 && (octets[1] & 0b1100_0000) == 64
        }
        IpAddr::V6(v6) => {
            let segs = v6.segments();
            segs[0] == 0xfd7a && segs[1] == 0x115c && segs[2] == 0xa1e0
        }
    }
}

pub fn validate_worker_bind_ip(ip: IpAddr, allow_non_tailscale: bool) -> Result<(), String> {
    if allow_non_tailscale || is_tailscale_ip(ip) {
        return Ok(());
    }
    Err(format!(
        "Refusing to bind worker to non-Tailscale address {ip}. Bind to a Tailscale IP (100.64.0.0/10 or fd7a:115c:a1e0::/48) or pass --allow-non-tailscale for local testing."
    ))
}

pub fn compute_config_hash(
    mcp_servers: &[McpServerConfig],
    mcp_secrets: &BTreeMap<String, String>,
    git_credentials: &BTreeMap<String, String>,
    agents: &[AgentConfig],
    settings: &WorkerSyncedSettings,
) -> String {
    let mut sorted_servers = mcp_servers.to_vec();
    sorted_servers.sort_by(|a, b| a.id.cmp(&b.id));
    let mut sorted_agents = agents.to_vec();
    sorted_agents.sort_by(|a, b| a.id.cmp(&b.id));
    let payload = serde_json::json!({
        "mcp_servers": sorted_servers,
        "mcp_secrets": mcp_secrets,
        "git_credentials": git_credentials,
        "agents": sorted_agents,
        "settings": settings,
    });
    let bytes = serde_json::to_vec(&payload).unwrap_or_default();
    let hash = digest(&SHA256, &bytes);
    let mut hex = String::with_capacity(hash.as_ref().len() * 2);
    for b in hash.as_ref() {
        hex.push_str(&format!("{b:02x}"));
    }
    hex
}

pub fn normalize_tailscale_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("Worker Tailscale URL is required".to_string());
    }
    let with_scheme = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    };
    let parsed = reqwest::Url::parse(&with_scheme)
        .map_err(|e| format!("Invalid worker URL '{trimmed}': {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Worker URL must use http:// or https://".to_string());
    }
    if parsed.host_str().is_none() {
        return Err("Worker URL must include a host".to_string());
    }
    Ok(parsed.as_str().trim_end_matches('/').to_string())
}

fn default_terminal_cols() -> u16 {
    80
}

fn default_terminal_rows() -> u16 {
    24
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerTerminalFolder {
    pub repo_slug: String,
    pub branch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerTerminalBlock {
    pub lang: String,
    pub code: String,
    pub delivery: roger_protocol::BlockDelivery,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerCreateTerminalReq {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<WorkerTerminalBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<WorkerTerminalFolder>,
    #[serde(default = "default_terminal_cols")]
    pub cols: u16,
    #[serde(default = "default_terminal_rows")]
    pub rows: u16,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub key_files: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_timeout_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install: Option<roger_protocol::ToolInstall>,
    #[serde(default)]
    pub run_as_action: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerCreateTerminalResp {
    pub id: String,
    pub account: String,
    pub cols: u16,
    pub rows: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkerTerminalHubMsg {
    Resize { cols: u16, rows: u16 },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkerTerminalWorkerMsg {
    Attached {
        replay_bytes: usize,
    },
    Action {
        state: roger_protocol::ActionState,
    },
    Exit {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
        reason: roger_protocol::TerminalEndReason,
    },
}

#[derive(Clone, Serialize, Deserialize)]
pub struct WorkerSetRuntimeEnvReq {
    pub name: String,
    pub value: String,
}

impl std::fmt::Debug for WorkerSetRuntimeEnvReq {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkerSetRuntimeEnvReq")
            .field("name", &self.name)
            .field("value", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerSetRuntimeEnvResp {
    pub ok: bool,
    pub name: String,
}

pub use roger_runtime::acp_transport::validate_runtime_env_name;

pub fn is_encrypted_or_local_worker_url(raw: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(raw.trim()) else {
        return false;
    };
    if parsed.scheme() == "https" {
        return true;
    }
    if parsed.scheme() != "http" {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    if host.eq_ignore_ascii_case("localhost") || host.ends_with(".ts.net") {
        return true;
    }
    let host_clean = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = host_clean.parse::<std::net::IpAddr>() {
        if ip.is_loopback() {
            return true;
        }
        return match ip {
            std::net::IpAddr::V4(v4) => {
                let o = v4.octets();
                o[0] == 100 && (64..=127).contains(&o[1])
            }
            std::net::IpAddr::V6(v6) => {
                let s = v6.segments();
                s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0
            }
        };
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_redacts_remote_turn_secrets_and_drop_value() {
        let mut env_overrides = HashMap::new();
        env_overrides.insert("Z_KEY".to_string(), "super-secret-z".to_string());
        env_overrides.insert("A_KEY".to_string(), "super-secret-a".to_string());
        let dispatch = RemoteTurnDispatch {
            task_id: "t1".to_string(),
            run_id: "r1".to_string(),
            project_id: "p1".to_string(),
            repo_id: None,
            extra_repos: Vec::new(),
            repo_slug: "repo".to_string(),
            branch: "roger/b".to_string(),
            base_branch: "main".to_string(),
            base_sha: "abc".to_string(),
            branch_sha: None,
            unmerged: Vec::new(),
            use_worktree: true,
            agent_id: "claude".to_string(),
            model: None,
            effort: None,
            prompt: "hi".to_string(),
            context_block: String::new(),
            session_token: "tok-secret-123".to_string(),
            acp_session_id: None,
            env_overrides,
            skip_permission_prompts: false,
            may_pause: false,
            auto_merge_base: false,
            recap: None,
        };
        let dispatch_dbg = format!("{dispatch:?}");
        assert!(!dispatch_dbg.contains("super-secret-a"));
        assert!(!dispatch_dbg.contains("super-secret-z"));
        assert!(!dispatch_dbg.contains("tok-secret-123"));
        assert!(dispatch_dbg.contains("env_override_keys: [\"A_KEY\", \"Z_KEY\"]"));
        assert!(dispatch_dbg.contains("session_token: \"[REDACTED]\""));

        let frame = WorkerToHubFrame::VaultReadDropResponse {
            req_id: "req1".to_string(),
            key: Some("GEMINI_API_KEY".to_string()),
            value: Some("sk-live-secret-999".to_string()),
            byte_len: Some(18),
            sha256_prefix: Some("deadbeef".to_string()),
            error: None,
        };
        let frame_dbg = format!("{frame:?}");
        assert!(!frame_dbg.contains("sk-live-secret-999"));
        assert!(frame_dbg.contains("[REDACTED]"));
        assert!(frame_dbg.contains("GEMINI_API_KEY"));

        let set_env = WorkerSetRuntimeEnvReq {
            name: "DEMO_API_KEY".to_string(),
            value: "fake-runtime-value".to_string(),
        };
        let set_env_dbg = format!("{set_env:?}");
        assert!(!set_env_dbg.contains("fake-runtime-value"));
        assert!(set_env_dbg.contains("DEMO_API_KEY"));
    }
}
