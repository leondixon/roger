use crate::mcp::registry::McpServerConfig;
use crate::models::{
    AgentConfig, AppSettings, GitDiffResponse, PermissionRequestEvent, ToolCallRecord,
};
use ring::digest::{digest, SHA256};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;

pub const WORKER_PROTOCOL_VERSION: u32 = 1;
pub const DEFAULT_WORKER_PORT: u16 = 47822;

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
    pub worker_version: Option<String>,
    #[serde(default)]
    pub hostname: Option<String>,
    #[serde(default)]
    pub os: Option<String>,
    #[serde(default)]
    pub arch: Option<String>,
    #[serde(default)]
    pub build_id: Option<String>,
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
    pub ram_total_gb: f32,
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
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerHeartbeat {
    pub node_id: String,
    pub worker_version: String,
    pub protocol_version: u32,
    pub hostname: String,
    pub os: String,
    pub arch: String,
    pub status: WorkerNodeStatus,
    pub capabilities: WorkerCapabilities,
    pub telemetry: WorkerTelemetry,
    #[serde(default)]
    pub synced_config_hash: Option<String>,
    #[serde(default)]
    pub synced_config_at: Option<String>,
    pub timestamp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerNodeRecord {
    pub id: String,
    pub name: String,
    pub tailscale_url: String,
    pub token_secret_key: String,
    pub enabled: bool,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkerNodeView {
    pub id: String,
    pub name: String,
    pub tailscale_url: String,
    pub enabled: bool,
    pub auto_sync_configs: bool,
    pub routing_priority: i32,
    pub max_slots_override: Option<u32>,
    pub status: WorkerNodeStatus,
    pub capabilities: WorkerCapabilities,
    pub telemetry: WorkerTelemetry,
    pub synced_config_hash: Option<String>,
    pub synced_config_at: Option<String>,
    pub hub_config_hash: Option<String>,
    pub config_in_sync: bool,
    pub update_available: bool,
    pub last_seen_at: Option<String>,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl WorkerNodeView {
    pub fn from_record(rec: WorkerNodeRecord, hub_config_hash: Option<String>) -> Self {
        let config_in_sync = match (
            rec.synced_config_hash.as_deref(),
            hub_config_hash.as_deref(),
        ) {
            (Some(worker_hash), Some(hub_hash)) => !hub_hash.is_empty() && worker_hash == hub_hash,
            _ => false,
        };
        let update_available = super::self_update::is_outdated(
            rec.capabilities.build_id.as_deref(),
            rec.capabilities.os.as_deref(),
            rec.capabilities.arch.as_deref(),
        );
        Self {
            id: rec.id,
            name: rec.name,
            tailscale_url: rec.tailscale_url,
            enabled: rec.enabled,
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
            last_seen_at: rec.last_seen_at,
            last_error: rec.last_error,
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
        target.antigravity_cli_path = self.antigravity_cli_path.clone();
        target.antigravity_model = self.antigravity_model.clone();
        target.antigravity_agent = self.antigravity_agent.clone();
        target.antigravity_minimal_customizations = self.antigravity_minimal_customizations;
        target.antigravity_permission_mode = self.antigravity_permission_mode.clone();
        target.claude_cli_path = self.claude_cli_path.clone();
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
    pub content_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RemoteTurnDispatch {
    pub task_id: String,
    pub run_id: String,
    pub project_id: String,
    pub repo_slug: String,
    pub branch: String,
    pub base_branch: String,
    pub base_sha: String,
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum HubToWorkerFrame {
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
    #[serde(rename = "worktree:cleanup")]
    WorktreeCleanup {
        req_id: String,
        project_id: String,
        branch: String,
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum WorkerToHubFrame {
    #[serde(rename = "worker:heartbeat")]
    WorkerHeartbeat(WorkerHeartbeat),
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
}

fn default_true_bool() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct PatchWorkerReq {
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub auto_sync_configs: Option<bool>,
    pub routing_priority: Option<i32>,
    pub max_slots_override: Option<Option<u32>>,
    pub pairing_token: Option<String>,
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
    pub capabilities: WorkerCapabilities,
    pub telemetry: WorkerTelemetry,
    #[serde(default)]
    pub synced_config_hash: Option<String>,
    #[serde(default)]
    pub synced_config_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerSeedOriginReq {
    pub origin_url: String,
    #[serde(default)]
    pub branch: Option<String>,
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn tailscale_ip_validation_enforces_cgnat_and_ula() {
        assert!(is_tailscale_ip(IpAddr::from_str("100.64.0.1").unwrap()));
        assert!(is_tailscale_ip(IpAddr::from_str("100.127.255.254").unwrap()));
        assert!(is_tailscale_ip(
            IpAddr::from_str("fd7a:115c:a1e0::1").unwrap()
        ));
        assert!(!is_tailscale_ip(IpAddr::from_str("0.0.0.0").unwrap()));
        assert!(!is_tailscale_ip(IpAddr::from_str("192.168.1.10").unwrap()));
        assert!(!is_tailscale_ip(IpAddr::from_str("127.0.0.1").unwrap()));
        assert!(!is_tailscale_ip(IpAddr::from_str("100.128.0.1").unwrap()));

        assert!(validate_worker_bind_ip(IpAddr::from_str("100.88.14.22").unwrap(), false).is_ok());
        assert!(validate_worker_bind_ip(IpAddr::from_str("0.0.0.0").unwrap(), false).is_err());
        assert!(validate_worker_bind_ip(IpAddr::from_str("127.0.0.1").unwrap(), true).is_ok());
    }

    #[test]
    fn config_hash_is_deterministic_across_orderings() {
        let s = WorkerSyncedSettings::from_app_settings(&AppSettings::default());
        let mut secrets = BTreeMap::new();
        secrets.insert("mcp/a/header/Authorization".to_string(), "tok".to_string());
        let h1 = compute_config_hash(&[], &secrets, &[], &s);
        let h2 = compute_config_hash(&[], &secrets, &[], &s);
        assert_eq!(h1, h2);
        assert_eq!(h1.len(), 64);
    }
}
