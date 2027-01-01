use crate::common::double_option;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WorkerNodeStatus {
    Online,
    Degraded,
    Draining,
    #[default]
    Offline,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentProblemKind {
    NotInstalled,
    NodeMissing,
    FailedToRun,
    SignedOut,
    #[serde(other)]
    Unknown,
}

impl AgentProblemKind {
    pub fn reason(self) -> &'static str {
        match self {
            Self::NotInstalled => "is not installed",
            Self::NodeMissing => "needs Node.js, which was not found",
            Self::FailedToRun => "failed to run",
            Self::SignedOut => "is not signed in",
            Self::Unknown => "is unavailable",
        }
    }

    pub fn fix(self, agent: &str, machine: &str) -> String {
        match self {
            Self::NotInstalled => format!("Install {agent} on {machine}."),
            Self::NodeMissing => {
                format!("Install Node.js on {machine} so that `npx` is available.")
            }
            Self::FailedToRun => {
                format!("Run `{agent} --version` on {machine} to see why it fails.")
            }
            Self::SignedOut => {
                let login = match agent {
                    "claude" => "claude auth login",
                    "agy" => "agy acp --login",
                    _ => return format!("Sign in to {agent} on {machine}."),
                };
                format!("Run `{login}` on {machine}.")
            }
            Self::Unknown => format!("Check {agent} on {machine}."),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentProblem {
    pub kind: AgentProblemKind,
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct WorkerAgentCapability {
    pub id: String,
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub logged_in: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<AgentProblem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerMismatchKind {
    ProtocolMismatch,
    BuildMismatch,
    MissingBuildId,
    PlatformMismatch,
    WorkerNewer,
    DifferentProfile,
    DifferentBuild,
    #[serde(other)]
    Unknown,
}

impl WorkerMismatchKind {
    pub fn allows_auto_update(self) -> bool {
        matches!(
            self,
            Self::ProtocolMismatch | Self::BuildMismatch | Self::MissingBuildId
        )
    }

    pub fn is_protected_manual_build(self) -> bool {
        matches!(
            self,
            Self::WorkerNewer | Self::DifferentProfile | Self::DifferentBuild
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WorkerUpdateState {
    #[default]
    Idle,
    WaitingForIdle,
    Uploading,
    Building,
    Restarting,
    Failed,
    Unsupported,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct WorkerUpdateStatus {
    #[serde(default)]
    pub state: WorkerUpdateState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_build_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_retry_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct WorkerHubBuildInfo {
    #[serde(default)]
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build_profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_epoch: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub built_at_epoch: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_dirty: Option<bool>,
    #[serde(default)]
    pub protocol_version: u32,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub arch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct WorkerCapabilities {
    #[serde(default)]
    pub agents: Vec<WorkerAgentCapability>,
    #[serde(default)]
    pub max_concurrent_tasks: u32,
    #[serde(default)]
    pub max_heavy_commands: u32,
    #[serde(default)]
    pub cached_project_ids: Vec<String>,
    #[serde(default)]
    pub supports_browser_capture: bool,
    #[serde(default)]
    pub supports_projectless_tasks: bool,
    #[serde(default)]
    pub supports_turbo_leads: bool,
    #[serde(default)]
    pub supports_terminal: bool,
    #[serde(default)]
    pub supports_block_run: bool,
    #[serde(default)]
    pub supports_tool_install: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing_tools: Vec<crate::ToolId>,
    #[serde(default)]
    pub worker_version: Option<String>,
    #[serde(default)]
    pub hostname: Option<String>,
    #[serde(default)]
    pub os: Option<String>,
    #[serde(default)]
    pub arch: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub build_id: Option<String>,
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub build_profile: Option<String>,
    #[serde(default)]
    pub commit_epoch: Option<i64>,
    #[serde(default)]
    pub built_at_epoch: Option<i64>,
    #[serde(default)]
    pub git_dirty: Option<bool>,
    #[serde(default)]
    pub protocol_version: Option<u32>,
    #[serde(default)]
    pub can_self_update: Option<bool>,
    #[serde(default)]
    pub can_git_update: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_vram_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects_root: Option<String>,
    #[serde(default)]
    pub repo_paths: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LoadStage {
    #[default]
    Open,
    Holding,
    Pausing,
    #[serde(other)]
    Unknown,
}

impl LoadStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Holding => "holding",
            Self::Pausing => "pausing",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub struct LoadCaps {
    #[serde(default)]
    pub cpu_pct: u8,
    #[serde(default)]
    pub gpu_pct: u8,
    #[serde(default)]
    pub ram_pct: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct WorkerLoad {
    #[serde(default)]
    pub stage: LoadStage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    #[serde(default)]
    pub caps: LoadCaps,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Admission {
    Open { headroom: f32 },
    Hold { reason: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct WorkerTelemetry {
    #[serde(default)]
    pub cpu_pct: f32,
    #[serde(default)]
    pub gpu_pct: Option<f32>,
    #[serde(default)]
    pub ram_pct: f32,
    #[serde(default)]
    pub ram_used_gb: f32,
    #[serde(default)]
    pub ram_total_gb: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_mem_used_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_mem_total_mb: Option<u64>,
    #[serde(default)]
    pub cpu_cores: usize,
    #[serde(default)]
    pub throttled_metrics: Vec<String>,
    #[serde(default)]
    pub active_slots: usize,
    #[serde(default)]
    pub max_slots: u32,
    #[serde(default)]
    pub active_task_ids: Vec<String>,
    #[serde(default)]
    pub open_terminals: u32,
    #[serde(default)]
    pub running_execs: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load: Option<WorkerLoad>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CatchUpState {
    #[default]
    CatchingUp,
    Done,
    Failed,
    #[serde(other)]
    Unknown,
}

/// why: what a returning worker is doing, or did, to get back in step.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkerCatchUp {
    #[serde(default)]
    pub state: CatchUpState,
    #[serde(default)]
    pub away_secs: u64,
    #[serde(default)]
    pub turns_received: u32,
    #[serde(default)]
    pub config_updated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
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
    pub catch_up: Option<WorkerCatchUp>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct WorkerConfigSyncResult {
    #[serde(default)]
    pub config_hash: String,
    #[serde(default)]
    pub synced_at: String,
    #[serde(default)]
    pub mcp_server_count: usize,
    #[serde(default)]
    pub secret_count: usize,
    #[serde(default)]
    pub agent_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct WorkerPairReq {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub tailscale_url: String,
    #[serde(default)]
    pub pairing_token: String,
    #[serde(default)]
    pub auto_sync_configs: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_priority: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_slots_override: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_project_work: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct WorkerAdoptReq {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub tailscale_url: String,
    #[serde(default)]
    pub pairing_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_id: Option<String>,
    #[serde(default = "default_pair_auto_sync")]
    pub auto_sync_configs: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_priority: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_slots_override: Option<u32>,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub no_project_work: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects_root: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct AdoptReply {
    pub worker: WorkerNodeView,
    #[serde(default)]
    pub already_registered: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct PatchWorkerReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_project_work: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_sync_configs: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_priority: Option<i32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub max_slots_override: Option<Option<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pairing_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ComputeSnapshot {
    #[serde(default)]
    pub cpu_pct: f32,
    #[serde(default)]
    pub gpu_pct: Option<f32>,
    #[serde(default)]
    pub gpu_memory_used_mb: Option<u64>,
    #[serde(default)]
    pub ram_pct: f32,
    #[serde(default)]
    pub ram_used_gb: f32,
    #[serde(default)]
    pub ram_total_gb: f32,
    #[serde(default)]
    pub active_tasks: usize,
    #[serde(default)]
    pub queued_tasks: usize,
    #[serde(default)]
    pub auto_paused_tasks: usize,
    #[serde(default)]
    pub max_cpu_pct: u8,
    #[serde(default)]
    pub max_gpu_pct: u8,
    #[serde(default)]
    pub max_ram_pct: u8,
    #[serde(default)]
    pub max_concurrent_tasks: u32,
    #[serde(default)]
    pub caps_enabled: bool,
    #[serde(default)]
    pub queue_paused: bool,
    #[serde(default)]
    pub throttled: bool,
    #[serde(default)]
    pub throttle_reason: Option<String>,
    #[serde(default)]
    pub sampled_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct WorkersResponse {
    #[serde(default)]
    pub workers: Vec<WorkerNodeView>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SyncWorkerResponse {
    #[serde(default)]
    pub node: Option<WorkerNodeView>,
    pub result: WorkerConfigSyncResult,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct WorkerSyncOutcome {
    pub node_id: String,
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub result: Option<WorkerConfigSyncResult>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SyncAllWorkersResponse {
    #[serde(default)]
    pub results: Vec<WorkerSyncOutcome>,
    #[serde(default)]
    pub workers: Vec<WorkerNodeView>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum OriginSync {
    UpToDate { sha: String },
    FastForwarded { from: String, to: String },
    Diverged { local_ahead: u32, remote_ahead: u32 },
    Unreachable { error: String },
    AuthFailed { error: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BaseSyncOutcome {
    UpToDate,
    FastForwarded { from: String, to: String },
    SkippedDirty { behind: u32 },
    SkippedDiverged { ahead: u32, behind: u32 },
    NoOrigin,
    FetchFailed { error: String },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectOriginStatus {
    pub project_id: String,
    #[serde(default)]
    pub origin_url: Option<String>,
    pub hub: BaseSyncOutcome,
    #[serde(default)]
    pub workers: Vec<(String, OriginSync)>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SetProjectOriginReq {
    pub origin_url: String,
}

fn default_pair_auto_sync() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExistingWorkerRef {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub status: WorkerNodeStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerPairProbePreview {
    #[serde(default)]
    pub node_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id_matches: Option<bool>,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub capabilities: WorkerCapabilities,
    #[serde(default)]
    pub telemetry: WorkerTelemetry,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mismatch: Option<WorkerMismatchKind>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum WorkerPairProbeState {
    Passed(Box<WorkerPairProbePreview>),
    Failed { error: String },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum WorkerPairCardStatus {
    #[default]
    Pending,
    Pairing,
    Paired {
        worker_id: String,
        #[serde(default)]
        updated_existing: bool,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct WorkerPairCard {
    pub id: String,
    pub name: String,
    pub worker_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    #[serde(default)]
    pub has_token: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_preview: Option<String>,
    #[serde(default = "default_pair_auto_sync")]
    pub auto_sync_configs: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects_root: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub existing_worker: Option<ExistingWorkerRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub probe: Option<WorkerPairProbeState>,
    #[serde(default)]
    pub state: WorkerPairCardStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerPairCardUpdate {
    pub card_id: String,
    #[serde(default)]
    pub card: Option<Box<WorkerPairCard>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct WorkerPairProbeReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pairing_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct WorkerPairSubmitReq {
    pub name: String,
    pub worker_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pairing_token: Option<String>,
    #[serde(default = "default_pair_auto_sync")]
    pub auto_sync_configs: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects_root: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct SetWorkerProjectsRootReq {
    pub projects_root: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct SetWorkerRepoPathReq {
    pub path: String,
}
