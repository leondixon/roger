pub use roger_protocol::{
    Admission, AgentProblem, AgentProblemKind, LoadCaps, LoadStage, WorkerHubBuildInfo, WorkerLoad, WorkerMismatchKind,
    WorkerUpdateState, WorkerUpdateStatus,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum WorkerNodeStatus {
    Online,
    Degraded,
    Draining,
    #[default]
    Offline,
}

impl WorkerNodeStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Online => "online",
            Self::Degraded => "degraded",
            Self::Draining => "draining",
            Self::Offline => "offline",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "online" => Self::Online,
            "degraded" => Self::Degraded,
            "draining" => Self::Draining,
            _ => Self::Offline,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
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
    pub missing_tools: Vec<roger_protocol::ToolId>,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerNodeRecord {
    pub id: String,
    #[serde(default)]
    pub worker_id: Option<String>,
    #[serde(default)]
    pub moved_to_hub: Option<String>,
    pub name: String,
    pub tailscale_url: String,
    pub token_secret_key: String,
    pub enabled: bool,
    #[serde(default)]
    pub no_project_work: bool,
    pub auto_sync_configs: bool,
    pub routing_priority: i32,
    pub max_slots_override: Option<u32>,
    pub status: WorkerNodeStatus,
    pub capabilities: WorkerCapabilities,
    pub telemetry: WorkerTelemetry,
    pub synced_config_hash: Option<String>,
    pub synced_config_at: Option<String>,
    pub last_seen_at: Option<String>,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct HubSetupRecord {
    pub enabled: bool,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct PatchWorkerReq {
    pub name: Option<String>,
    pub enabled: Option<bool>,
    #[serde(default)]
    pub no_project_work: Option<bool>,
    pub auto_sync_configs: Option<bool>,
    pub routing_priority: Option<i32>,
    pub max_slots_override: Option<Option<u32>>,
    pub pairing_token: Option<String>,
}
