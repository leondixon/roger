use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchEventRecord {
    pub id: String,
    #[serde(default)]
    pub event_type: String,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub payload: serde_json::Value,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchestratorSnapshot {
    #[serde(default)]
    pub chat: Option<Chat>,
    #[serde(default)]
    pub tasks: Vec<OrchTask>,
    #[serde(default)]
    pub decisions: Vec<OrchDecision>,
    #[serde(default)]
    pub artifacts: Vec<OrchArtifact>,
    #[serde(default)]
    pub pending_permissions: Vec<PermissionRequestEvent>,
    #[serde(default)]
    pub pending_approvals: Vec<ApprovalRequestRecord>,
    #[serde(default)]
    pub events: Vec<OrchEventRecord>,
    #[serde(default)]
    pub live_task_activity: HashMap<String, OrchLiveTaskTelemetry>,
    #[serde(default)]
    pub plan_replies: Vec<OrchPlanReply>,
    #[serde(default)]
    pub plan_side_chats: Vec<OrchPlanSideChat>,
    #[serde(default)]
    pub standalone_chats: Vec<OrchStandaloneChat>,
}

pub const SNAPSHOT_BUNDLE_SCHEMA_VERSION: u32 = 1;

fn default_snapshot_schema_version() -> u32 {
    SNAPSHOT_BUNDLE_SCHEMA_VERSION
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StateSnapshotBundle {
    #[serde(default = "default_snapshot_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub captured_at: String,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub orchestrator: OrchestratorSnapshot,
    #[serde(default)]
    pub projects: Vec<Project>,
    #[serde(default)]
    pub repo_indexes: Vec<ProjectRepoIndex>,
    #[serde(default)]
    pub settings: Option<AppSettings>,
    #[serde(default)]
    pub compute: Option<ComputeSnapshot>,
    #[serde(default)]
    pub workers: Vec<WorkerNodeView>,
    #[serde(default)]
    pub agents: Vec<AgentStatusView>,
    #[serde(default)]
    pub mcp_servers: Vec<McpServerConfig>,
    #[serde(default)]
    pub linear_issues: Vec<LinearAssignedIssue>,
    #[serde(default)]
    pub slack_threads: Vec<SlackThread>,
    #[serde(default)]
    pub task_diffs: HashMap<String, GitDiffResponse>,
    #[serde(default)]
    pub task_messages: HashMap<String, Vec<OrchTaskMessage>>,
    #[serde(default)]
    pub chat_messages: Vec<ChatMessage>,
    #[serde(default)]
    pub active_streams: Vec<ActiveStreamSnapshot>,
    #[serde(default)]
    pub this_machine: HubInfo,
    #[serde(default)]
    pub hub_workers: HubWorkersResponse,
    #[serde(default)]
    pub failures: Vec<LoadFailure>,
}

/// why: that part's field is empty because it failed to load, not because there is nothing in it.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LoadFailure {
    pub key: String,
    pub label: String,
    pub error: String,
}

impl StateSnapshotBundle {
    /// Strips credentials from settings before writing an offline snapshot to disk.
    pub fn sanitized(&self) -> Self {
        let mut copy = self.clone();
        copy.settings = copy.settings.as_ref().map(AppSettings::redacted);
        copy
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RuntimeDiscoveryManifest {
    pub url: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub started_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HealthResponse {
    pub ok: bool,
    #[serde(default)]
    pub service: String,
}
