use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum OrchTaskStatus {
    #[default]
    Queued,
    Running,
    Paused,
    NeedsDecision,
    NeedsApproval,
    Testing,
    ReadyToShip,
    Shipping,
    Completed,
    Failed,
    Cancelled,
}

impl OrchTaskStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "Queued",
            Self::Running => "Running",
            Self::Paused => "Paused",
            Self::NeedsDecision => "Needs decision",
            Self::NeedsApproval => "Needs approval",
            Self::Testing => "Testing",
            Self::ReadyToShip => "Ready to ship",
            Self::Shipping => "Shipping",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
        }
    }

    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Running | Self::Testing | Self::Shipping
        )
    }

    /// Matches Roger's `isLiveTaskStatus`: actively executing statuses where stale
    /// pending plan/decision cards must not pull the thread out of Working.
    pub fn is_live(self) -> bool {
        matches!(self, Self::Running | Self::Testing | Self::Shipping)
    }

    pub fn needs_attention(self) -> bool {
        matches!(
            self,
            Self::NeedsDecision | Self::NeedsApproval | Self::ReadyToShip | Self::Failed
        )
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AutonomyMode {
    #[default]
    Off,
    Full,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Chat {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ChatMessage {
    pub id: String,
    #[serde(default)]
    pub chat_id: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchTaskBlocker {
    pub task_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub resolved_at: Option<String>,
}

pub const NO_REPO_PROJECT_ID: &str = "__no_repo__";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchSuggestedAction {
    #[serde(default)]
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    pub prompt: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub work_key: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchTask {
    pub id: String,
    #[serde(default)]
    pub ticket_number: i64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub goal: String,
    #[serde(default)]
    pub status: OrchTaskStatus,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub base_branch: Option<String>,
    #[serde(default)]
    pub worktree_path: Option<String>,
    #[serde(default)]
    pub agent_id: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub work_key: Option<String>,
    #[serde(default)]
    pub latest_summary: String,
    #[serde(default)]
    pub current_activity: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub suggested_actions: Vec<OrchSuggestedAction>,
    #[serde(default)]
    pub merge_queued: bool,
    #[serde(default)]
    pub merge_in_progress: bool,
    #[serde(default)]
    pub merged_at: Option<String>,
    #[serde(default)]
    pub acknowledged_at: Option<String>,
    #[serde(default)]
    pub work_stage: String,
    #[serde(default)]
    pub blocked_by: Vec<OrchTaskBlocker>,
    #[serde(default)]
    pub block_note: Option<String>,
    #[serde(default)]
    pub changed_code: bool,
    #[serde(default)]
    pub parent_task_id: Option<String>,
    #[serde(default)]
    pub source_task_ids: Vec<String>,
    #[serde(default)]
    pub unfinished_subthreads: i64,
    #[serde(default)]
    pub autonomy_mode: AutonomyMode,
    #[serde(default)]
    pub node_id: Option<String>,
    #[serde(default)]
    pub node_name: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

impl OrchTask {
    /// True when the task has at least one unresolved blocker.
    pub fn is_blocked(&self) -> bool {
        self.blocked_by.iter().any(|b| b.resolved_at.is_none())
    }

    /// True when the task is attached to a project repository or worktree.
    pub fn has_git_context(&self) -> bool {
        self.project_id
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
            || self
                .worktree_path
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
    }

    /// True when the task is strictly repo-less (no project_id and no worktree_path).
    pub fn is_repoless(&self) -> bool {
        !self.has_git_context()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchTaskMessage {
    pub id: String,
    #[serde(default)]
    pub task_id: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub thoughts: Vec<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchDecisionOption {
    #[serde(default)]
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub recommended: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchDecisionQuestion {
    #[serde(default)]
    pub id: String,
    pub prompt: String,
    #[serde(default)]
    pub section_heading: Option<String>,
    #[serde(default)]
    pub options: Vec<OrchDecisionOption>,
    #[serde(default = "default_true")]
    pub allow_custom: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchDecision {
    pub id: String,
    pub task_id: String,
    #[serde(default = "default_decision_kind")]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub question: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub options: Vec<OrchDecisionOption>,
    #[serde(default)]
    pub questions: Vec<OrchDecisionQuestion>,
    #[serde(default = "default_pending")]
    pub status: String,
    #[serde(default)]
    pub answer: Option<String>,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub resolved_at: Option<String>,
}

fn default_decision_kind() -> String {
    "decision".to_string()
}

fn default_pending() -> String {
    "pending".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchDecisionChatMessage {
    pub id: String,
    #[serde(default)]
    pub decision_id: String,
    #[serde(default)]
    pub question_id: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum OrchStandaloneChatStatus {
    #[default]
    Open,
    Archived,
    Discarded,
}

impl OrchStandaloneChatStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Archived => "archived",
            Self::Discarded => "discarded",
        }
    }
}

fn deserialize_double_option<'de, D>(deserializer: D) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Some(Option::<String>::deserialize(deserializer)?))
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct PatchStandaloneChatBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub project_id: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub model_override: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<OrchStandaloneChatStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StandaloneChatResponse {
    pub side_chat: OrchStandaloneChat,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchStandaloneChatMessage {
    pub id: String,
    #[serde(default)]
    pub chat_id: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchStandaloneChat {
    pub id: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub decision_id: Option<String>,
    #[serde(default)]
    pub artifact_id: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub status: OrchStandaloneChatStatus,
    #[serde(default)]
    pub model_override: Option<String>,
    #[serde(default)]
    pub context_items: Vec<Value>,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub messages: Vec<OrchStandaloneChatMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct OrchActivityStep {
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchActivitySummary {
    pub task_id: String,
    #[serde(default)]
    pub headline: String,
    #[serde(default)]
    pub current_focus: Option<String>,
    #[serde(default)]
    pub steps: Vec<OrchActivityStep>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub cached: bool,
    #[serde(default)]
    pub fingerprint: String,
    #[serde(default)]
    pub message_count: usize,
    #[serde(default)]
    pub tool_call_count: usize,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchArtifact {
    pub id: String,
    pub task_id: String,
    #[serde(default)]
    pub decision_id: Option<String>,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default = "default_version")]
    pub version: i64,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub edited_by_user: bool,
    #[serde(default)]
    pub metadata: Value,
    #[serde(default)]
    pub created_at: String,
}

fn default_version() -> i64 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PermissionOption {
    #[serde(default)]
    pub option_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PermissionRequestEvent {
    pub id: String,
    #[serde(default)]
    pub chat_id: String,
    #[serde(default)]
    pub agent_id: String,
    #[serde(default)]
    pub tool_call_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub options: Vec<PermissionOption>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PermissionDecisionReq {
    pub outcome: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub option_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ApprovalRequestRecord {
    pub id: String,
    #[serde(default)]
    pub chat_id: Option<String>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub payload: Value,
    #[serde(default = "default_pending")]
    pub status: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub resolved_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ApprovalDecisionReq {
    pub decision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edited_payload: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Project {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub ticket_prefix: String,
    #[serde(default)]
    pub default_branch: Option<String>,
    #[serde(default = "default_true")]
    pub default_use_worktree: bool,
    #[serde(default = "default_true")]
    pub auto_push_on_merge: bool,
    #[serde(default)]
    pub linear_team_keys: Vec<String>,
    #[serde(default)]
    pub linear_project_ids: Vec<String>,
    #[serde(default)]
    pub default_node_id: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RepoDomainNode {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub layer: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub globs: Vec<String>,
    #[serde(default)]
    pub entry_points: Vec<String>,
    #[serde(default)]
    pub contracts: Vec<String>,
    #[serde(default)]
    pub file_count: usize,
    #[serde(default)]
    pub app_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RepoDomainEdge {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProjectRepoIndex {
    pub project_id: String,
    #[serde(default)]
    pub repo_name: String,
    #[serde(default)]
    pub repo_path: String,
    #[serde(default)]
    pub structural_hash: String,
    #[serde(default)]
    pub architecture_summary: String,
    #[serde(default)]
    pub domains: Vec<RepoDomainNode>,
    #[serde(default)]
    pub edges: Vec<RepoDomainEdge>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub total_files: usize,
    #[serde(default)]
    pub indexed_at: String,
    #[serde(default)]
    pub is_monorepo: bool,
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

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WorkerNodeView {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub tailscale_url: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub auto_sync_configs: bool,
    #[serde(default)]
    pub routing_priority: i32,
    #[serde(default)]
    pub max_slots_override: Option<u32>,
    #[serde(default)]
    pub status: Value,
    #[serde(default)]
    pub capabilities: Value,
    #[serde(default)]
    pub telemetry: Value,
    #[serde(default)]
    pub config_in_sync: bool,
    #[serde(default)]
    pub last_seen_at: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WorkersResponse {
    #[serde(default)]
    pub workers: Vec<WorkerNodeView>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AgentStatusView {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub transport: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub default_model: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub resolved_command: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct McpServerConfig {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub transport: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub url: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub oauth: bool,
    #[serde(default)]
    pub added_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppSettings {
    #[serde(default)]
    pub user_name: String,
    #[serde(default)]
    pub theme: String,
    #[serde(default)]
    pub accent: String,
    #[serde(default)]
    pub send_with_cmd_enter: bool,
    #[serde(default)]
    pub execution_mode: String,
    #[serde(default)]
    pub antigravity_cli_path: String,
    #[serde(default)]
    pub antigravity_model: String,
    #[serde(default)]
    pub claude_cli_path: String,
    #[serde(default)]
    pub claude_model: String,
    #[serde(default)]
    pub linear_api_key: String,
    #[serde(default)]
    pub slack_bot_token: String,
    #[serde(default)]
    pub slack_user_token: String,
    #[serde(default)]
    pub orchestration_dispatcher_model: String,
    #[serde(default)]
    pub orchestration_main_model: String,
    #[serde(default)]
    pub orchestration_build_model: String,
    #[serde(default)]
    pub orchestration_sub_model: String,
    #[serde(default)]
    pub orchestration_chat_model: String,
    #[serde(default)]
    pub orchestrator_canvas_mode: String,
    #[serde(default = "default_true")]
    pub auto_resume_threads: bool,
    #[serde(default = "default_true")]
    pub auto_generate_plan_explainer_video: bool,
    #[serde(default = "default_true")]
    pub auto_switch_on_provider_limit: bool,
    #[serde(default = "default_true")]
    pub compute_caps_enabled: bool,
    #[serde(default = "default_true")]
    pub compute_auto_pause_enabled: bool,
    #[serde(default)]
    pub compute_max_cpu_pct: u8,
    #[serde(default)]
    pub compute_max_gpu_pct: u8,
    #[serde(default)]
    pub compute_max_ram_pct: u8,
    #[serde(default)]
    pub compute_max_concurrent_tasks: u32,
    #[serde(default)]
    pub compute_queue_paused: bool,
    #[serde(default)]
    pub performance_strip_style: String,
    #[serde(default)]
    pub ticket_manager_autopilot: bool,
}

impl AppSettings {
    /// Returns a copy with integration credentials stripped for safe snapshot export.
    pub fn redacted(&self) -> Self {
        let mut copy = self.clone();
        if !copy.linear_api_key.is_empty() {
            copy.linear_api_key = "[REDACTED]".to_string();
        }
        if !copy.slack_bot_token.is_empty() {
            copy.slack_bot_token = "[REDACTED]".to_string();
        }
        if !copy.slack_user_token.is_empty() {
            copy.slack_user_token = "[REDACTED]".to_string();
        }
        copy
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GitDiffFile {
    pub path: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub additions: usize,
    #[serde(default)]
    pub deletions: usize,
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GitDiffResponse {
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub repo_root: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub files: Vec<GitDiffFile>,
    #[serde(default)]
    pub raw_diff: String,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub commits_ahead: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct TaskDetailResponse {
    pub task: OrchTask,
    #[serde(default)]
    pub messages: Vec<OrchTaskMessage>,
    #[serde(default)]
    pub decisions: Vec<OrchDecision>,
    #[serde(default)]
    pub artifacts: Vec<OrchArtifact>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LinearIssueState {
    #[serde(default)]
    pub name: String,
    #[serde(rename = "type", default)]
    pub state_type: String,
    #[serde(default)]
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LinearIssueAssignee {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LinearIssueInitiative {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LinearIssueProject {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub initiatives: Vec<LinearIssueInitiative>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LinearAssignedIssue {
    pub id: String,
    #[serde(default)]
    pub identifier: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub priority: u8,
    #[serde(default)]
    pub priority_label: String,
    #[serde(default)]
    pub state: LinearIssueState,
    #[serde(default)]
    pub team_key: String,
    #[serde(default)]
    pub assignee: Option<LinearIssueAssignee>,
    #[serde(default)]
    pub project: Option<LinearIssueProject>,
    #[serde(default)]
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LinearAssignedIssuesResponse {
    #[serde(default)]
    pub issues: Vec<LinearAssignedIssue>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SlackThread {
    pub id: String,
    #[serde(default)]
    pub channel_id: String,
    #[serde(default)]
    pub channel_label: String,
    #[serde(default)]
    pub channel_kind: Value,
    #[serde(default)]
    pub thread_ts: String,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub work_key: Option<String>,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub permalink: Option<String>,
    #[serde(default)]
    pub last_reply_at: Option<String>,
    #[serde(default)]
    pub unread_count: usize,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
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
    pub events: Vec<Value>,
    #[serde(default)]
    pub live_task_activity: Value,
    #[serde(default)]
    pub plan_replies: Vec<Value>,
    #[serde(default)]
    pub plan_side_chats: Vec<Value>,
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

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ResolveDecisionBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub option_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendMessageBody {
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetTaskAutonomyBody {
    pub autonomy_mode: AutonomyMode,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UnblockTaskBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocker_task_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendDecisionChatBody {
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct SpawnFollowupTaskBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_id: Option<String>,
    /// Tri-state target repository: `None` omits (inherit), `Some(None)` sends explicit `null`
    /// (repo-less research), and `Some(Some(id))` targets that repository.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_double_option"
    )]
    pub project_id: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_task_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sibling_titles: Vec<String>,
    #[serde(default)]
    pub start_in_plan_mode: bool,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OrchEvent {
    TaskCreated {
        task: OrchTask,
    },
    TaskUpdated {
        task: OrchTask,
    },
    TaskProgress {
        task_id: String,
        #[serde(default)]
        activity: String,
        #[serde(default)]
        tool_call: Option<Value>,
        #[serde(default)]
        delta_preview: Option<String>,
    },
    TaskTurnFinished {
        task_id: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        summary: String,
        #[serde(default)]
        assistant_message: String,
    },
    TaskCompleted {
        task_id: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        summary: String,
        #[serde(default)]
        artifacts: Vec<OrchArtifact>,
    },
    TaskFailed {
        task_id: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        error: String,
    },
    TaskCancelled {
        task_id: String,
        #[serde(default)]
        title: String,
    },
    TaskDeleted {
        task_id: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        merged: bool,
    },
    DecisionRequested {
        decision: OrchDecision,
        #[serde(default)]
        task_title: String,
        #[serde(default)]
        artifacts: Vec<OrchArtifact>,
    },
    DecisionUpdated {
        decision: OrchDecision,
        #[serde(default)]
        task_title: String,
    },
    DecisionResolved {
        decision: OrchDecision,
        #[serde(default)]
        task_title: String,
    },
    ArtifactPublished {
        artifact: OrchArtifact,
        #[serde(default)]
        task_title: String,
        #[serde(default)]
        by_roger: bool,
    },
    ArtifactUpdated {
        artifact: OrchArtifact,
        #[serde(default)]
        task_title: String,
        #[serde(default)]
        by_roger: bool,
    },
    PermissionRequested {
        #[serde(default)]
        task_id: String,
        #[serde(default)]
        task_title: String,
        #[serde(default)]
        permission: Option<PermissionRequestEvent>,
    },
    PermissionResolved {
        #[serde(default)]
        task_id: String,
        #[serde(default, alias = "id")]
        permission_id: String,
        #[serde(default)]
        outcome: String,
    },
    ApprovalRequested {
        #[serde(default)]
        task_id: String,
        #[serde(default)]
        task_title: String,
        #[serde(default)]
        approval: Option<ApprovalRequestRecord>,
    },
    ApprovalResolved {
        #[serde(default)]
        task_id: String,
        #[serde(default)]
        approval: Option<ApprovalRequestRecord>,
        #[serde(default)]
        id: String,
    },
    TaskMergeCompleted {
        task_id: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        merge: Option<Value>,
    },
    TaskMergeBlocked {
        task_id: String,
        #[serde(default)]
        title: String,
        #[serde(default, alias = "reason")]
        error: String,
        #[serde(default)]
        blocker: Option<Value>,
    },
    TaskActivitySummaryUpdated {
        summary: OrchActivitySummary,
    },
    PlanReplyUpdated {
        #[serde(default)]
        reply: Value,
    },
    PlanReplyProgress {
        task_id: String,
        #[serde(default)]
        decision_id: String,
        #[serde(default)]
        reply_id: String,
        #[serde(default)]
        activity: Option<String>,
        #[serde(default)]
        preview: String,
    },
    PlanSideChatUpdated {
        #[serde(default)]
        side_chat: Value,
    },
    ArtifactSideChatUpdated {
        #[serde(default)]
        side_chat: Value,
    },
    StandaloneChatUpdated {
        #[serde(alias = "chat")]
        side_chat: Box<OrchStandaloneChat>,
    },
    PlanExplainerStatus {
        task_id: String,
        #[serde(default)]
        decision_id: String,
        #[serde(default)]
        scope: Option<String>,
        #[serde(default)]
        status: String,
        #[serde(default)]
        reason: Option<String>,
        #[serde(default)]
        artifact_id: Option<String>,
    },
    McpSetupUpdated {
        #[serde(flatten)]
        update: Value,
    },
    WakeupStatus {
        #[serde(default)]
        text: String,
    },
    TaskTestRunUpdated {
        task_id: String,
        #[serde(default)]
        run: Option<Value>,
    },
    #[serde(other)]
    Unknown,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", content = "payload")]
pub enum ServerEvent {
    #[serde(rename = "orchestrator:event")]
    OrchestratorEvent(OrchEvent),
    #[serde(rename = "chat:user_message")]
    ChatUserMessage(ChatMessage),
    #[serde(rename = "chat:updated")]
    ChatUpdated(Chat),
    #[serde(rename = "chat:delta")]
    ChatDelta { chat_id: String, text: String },
    #[serde(rename = "chat:done")]
    ChatDone {
        chat_id: String,
        message: Option<ChatMessage>,
    },
    #[serde(rename = "chat:error")]
    ChatError { chat_id: String, error: String },
    #[serde(rename = "permission:requested")]
    PermissionRequested(PermissionRequestEvent),
    #[serde(rename = "permission:resolved")]
    PermissionResolved { id: String },
    #[serde(rename = "approval:requested")]
    ApprovalRequested(ApprovalRequestRecord),
    #[serde(rename = "approval:resolved")]
    ApprovalResolved { id: String },
    #[serde(rename = "settings:updated")]
    SettingsUpdated(AppSettings),
    #[serde(rename = "system:compute_updated")]
    SystemComputeUpdated(ComputeSnapshot),
    #[serde(rename = "workers:updated")]
    WorkersUpdated(Vec<WorkerNodeView>),
    #[serde(rename = "repo_index:updated")]
    RepoIndexUpdated(ProjectRepoIndex),
    #[serde(rename = "slack_thread:updated")]
    SlackThreadUpdated(SlackThread),
    Unknown {
        event_type: String,
        payload: Value,
    },
}

impl<'de> Deserialize<'de> for ServerEvent {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct RawEnvelope {
            #[serde(rename = "type")]
            event_type: String,
            #[serde(default)]
            payload: Value,
        }
        let env = RawEnvelope::deserialize(deserializer)?;
        let map_err = serde::de::Error::custom;
        match env.event_type.as_str() {
            "orchestrator:event" => Ok(Self::OrchestratorEvent(
                serde_json::from_value(env.payload).map_err(map_err)?,
            )),
            "chat:user_message" => Ok(Self::ChatUserMessage(
                serde_json::from_value(env.payload).map_err(map_err)?,
            )),
            "chat:updated" => Ok(Self::ChatUpdated(
                serde_json::from_value(env.payload).map_err(map_err)?,
            )),
            "chat:delta" => {
                #[derive(Deserialize)]
                struct P {
                    chat_id: String,
                    text: String,
                }
                let p: P = serde_json::from_value(env.payload).map_err(map_err)?;
                Ok(Self::ChatDelta {
                    chat_id: p.chat_id,
                    text: p.text,
                })
            }
            "chat:done" => {
                #[derive(Deserialize)]
                struct P {
                    chat_id: String,
                    message: Option<ChatMessage>,
                }
                let p: P = serde_json::from_value(env.payload).map_err(map_err)?;
                Ok(Self::ChatDone {
                    chat_id: p.chat_id,
                    message: p.message,
                })
            }
            "chat:error" => {
                #[derive(Deserialize)]
                struct P {
                    chat_id: String,
                    error: String,
                }
                let p: P = serde_json::from_value(env.payload).map_err(map_err)?;
                Ok(Self::ChatError {
                    chat_id: p.chat_id,
                    error: p.error,
                })
            }
            "permission:requested" => Ok(Self::PermissionRequested(
                serde_json::from_value(env.payload).map_err(map_err)?,
            )),
            "permission:resolved" => {
                let id = env
                    .payload
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                Ok(Self::PermissionResolved { id })
            }
            "approval:requested" => Ok(Self::ApprovalRequested(
                serde_json::from_value(env.payload).map_err(map_err)?,
            )),
            "approval:resolved" => {
                let id = env
                    .payload
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                Ok(Self::ApprovalResolved { id })
            }
            "settings:updated" => Ok(Self::SettingsUpdated(
                serde_json::from_value(env.payload).map_err(map_err)?,
            )),
            "system:compute_updated" => Ok(Self::SystemComputeUpdated(
                serde_json::from_value(env.payload).map_err(map_err)?,
            )),
            "workers:updated" => {
                let workers = if env.payload.is_array() {
                    serde_json::from_value(env.payload).map_err(map_err)?
                } else if let Some(arr) = env.payload.get("workers") {
                    serde_json::from_value(arr.clone()).map_err(map_err)?
                } else {
                    Vec::new()
                };
                Ok(Self::WorkersUpdated(workers))
            }
            "repo_index:updated" => Ok(Self::RepoIndexUpdated(
                serde_json::from_value(env.payload).map_err(map_err)?,
            )),
            "slack_thread:updated" => Ok(Self::SlackThreadUpdated(
                serde_json::from_value(env.payload).map_err(map_err)?,
            )),
            _ => Ok(Self::Unknown {
                event_type: env.event_type,
                payload: env.payload,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_orchestrator_ws_envelope() {
        let raw = r#"{
            "type": "orchestrator:event",
            "payload": {
                "kind": "task_created",
                "task": {
                    "id": "otask_1",
                    "ticket_number": 42,
                    "title": "Build native renderer",
                    "goal": "Ship wgpu UI",
                    "status": "running",
                    "autonomy_mode": "full",
                    "node_id": "node_m3",
                    "node_name": "Mac Studio"
                }
            }
        }"#;
        let ev: ServerEvent = serde_json::from_str(raw).unwrap();
        match ev {
            ServerEvent::OrchestratorEvent(OrchEvent::TaskCreated { task }) => {
                assert_eq!(task.id, "otask_1");
                assert_eq!(task.ticket_number, 42);
                assert_eq!(task.status, OrchTaskStatus::Running);
                assert_eq!(task.autonomy_mode, AutonomyMode::Full);
                assert_eq!(task.node_name.as_deref(), Some("Mac Studio"));
            }
            other => panic!("unexpected event: {:?}", other),
        }
    }

    #[test]
    fn parses_compute_permission_settings_and_workers_ws_events() {
        let compute_raw = r#"{
            "type": "system:compute_updated",
            "payload": {
                "cpu_pct": 24.5,
                "gpu_pct": 12.0,
                "ram_pct": 58.2,
                "ram_used_gb": 27.9,
                "ram_total_gb": 48.0,
                "active_tasks": 2,
                "queued_tasks": 1,
                "max_cpu_pct": 90,
                "max_gpu_pct": 85,
                "max_ram_pct": 85,
                "max_concurrent_tasks": 4,
                "caps_enabled": true,
                "queue_paused": false,
                "throttled": false,
                "sampled_at": "2026-12-26T10:00:00Z"
            }
        }"#;
        let ev: ServerEvent = serde_json::from_str(compute_raw).unwrap();
        match ev {
            ServerEvent::SystemComputeUpdated(snap) => {
                assert_eq!(snap.active_tasks, 2);
                assert_eq!(snap.max_concurrent_tasks, 4);
                assert_eq!(snap.gpu_pct, Some(12.0));
            }
            other => panic!("unexpected: {:?}", other),
        }

        let perm_raw = r#"{
            "type": "permission:requested",
            "payload": {
                "id": "perm_1",
                "chat_id": "chat_1",
                "agent_id": "claude",
                "tool_call_id": "tc_1",
                "title": "Run cargo test",
                "kind": "bash",
                "options": [
                    {"option_id": "allow_once", "name": "Allow once", "kind": "allow_once"},
                    {"option_id": "reject_once", "name": "Deny", "kind": "reject_once"}
                ],
                "created_at": "2026-12-26T10:00:00Z"
            }
        }"#;
        let pev: ServerEvent = serde_json::from_str(perm_raw).unwrap();
        match pev {
            ServerEvent::PermissionRequested(req) => {
                assert_eq!(req.id, "perm_1");
                assert_eq!(req.options.len(), 2);
            }
            other => panic!("unexpected: {:?}", other),
        }

        let workers_raw = r#"{
            "type": "workers:updated",
            "payload": {
                "workers": [{"id": "w1", "name": "Mac Mini", "enabled": true, "config_in_sync": true}]
            }
        }"#;
        let wev: ServerEvent = serde_json::from_str(workers_raw).unwrap();
        match wev {
            ServerEvent::WorkersUpdated(workers) => {
                assert_eq!(workers.len(), 1);
                assert_eq!(workers[0].name, "Mac Mini");
            }
            other => panic!("unexpected: {:?}", other),
        }
    }

    #[test]
    fn sanitizes_snapshot_bundle_secrets() {
        let bundle = StateSnapshotBundle {
            schema_version: SNAPSHOT_BUNDLE_SCHEMA_VERSION,
            captured_at: "2026-12-26T11:00:00Z".to_string(),
            settings: Some(AppSettings {
                linear_api_key: "lin_api_secret".to_string(),
                slack_bot_token: "xoxb-secret".to_string(),
                slack_user_token: String::new(),
                theme: "dark".to_string(),
                ..AppSettings::default()
            }),
            ..StateSnapshotBundle::default()
        };
        let sanitized = bundle.sanitized();
        let s = sanitized.settings.unwrap();
        assert_eq!(s.linear_api_key, "[REDACTED]");
        assert_eq!(s.slack_bot_token, "[REDACTED]");
        assert!(s.slack_user_token.is_empty());
        assert_eq!(s.theme, "dark");
    }

    #[test]
    fn tolerates_unknown_server_and_orch_events() {
        let unknown_server = r#"{"type":"future:event","payload":{"x":1}}"#;
        let ev: ServerEvent = serde_json::from_str(unknown_server).unwrap();
        assert!(matches!(ev, ServerEvent::Unknown { .. }));

        let unknown_orch =
            r#"{"type":"orchestrator:event","payload":{"kind":"future_orch_kind","foo":true}}"#;
        let ev2: ServerEvent = serde_json::from_str(unknown_orch).unwrap();
        assert!(matches!(
            ev2,
            ServerEvent::OrchestratorEvent(OrchEvent::Unknown)
        ));
    }

    #[test]
    fn parses_plan_decision_with_anchored_questions() {
        let raw = r#"{
            "id": "odec_1",
            "task_id": "otask_1",
            "kind": "plan",
            "title": "Architecture Plan",
            "summary": "Split workspace",
            "questions": [
                {
                    "id": "q1",
                    "prompt": "Workspace mode?",
                    "section_heading": "Scope",
                    "options": [
                        {"id": "sep", "label": "Separate", "recommended": true}
                    ]
                }
            ]
        }"#;
        let dec: OrchDecision = serde_json::from_str(raw).unwrap();
        assert_eq!(dec.kind, "plan");
        assert_eq!(dec.status, "pending");
        assert_eq!(dec.questions.len(), 1);
        assert!(dec.questions[0].allow_custom);
        assert!(dec.questions[0].options[0].recommended);
    }

    #[test]
    fn standalone_chat_status_and_patch_body_round_trip() {
        let raw = r#"{
            "id": "sc_1",
            "scope": "standalone",
            "title": "Quick question",
            "status": "archived",
            "model_override": "claude::sonnet-high",
            "position": 0
        }"#;
        let chat: OrchStandaloneChat = serde_json::from_str(raw).unwrap();
        assert_eq!(chat.status, OrchStandaloneChatStatus::Archived);
        assert_eq!(chat.model_override.as_deref(), Some("claude::sonnet-high"));

        let clear_model = PatchStandaloneChatBody {
            model_override: Some(None),
            status: Some(OrchStandaloneChatStatus::Open),
            ..PatchStandaloneChatBody::default()
        };
        let encoded = serde_json::to_value(&clear_model).unwrap();
        assert_eq!(encoded.get("model_override"), Some(&Value::Null));
        assert_eq!(encoded.get("status").and_then(Value::as_str), Some("open"));
        assert!(encoded.get("title").is_none());
        assert!(encoded.get("project_id").is_none());

        let decoded: PatchStandaloneChatBody = serde_json::from_value(encoded).unwrap();
        assert_eq!(decoded, clear_model);
    }

    #[test]
    fn task_status_is_live_and_is_blocked_match_roger() {
        assert!(OrchTaskStatus::Running.is_live());
        assert!(OrchTaskStatus::Testing.is_live());
        assert!(OrchTaskStatus::Shipping.is_live());
        assert!(!OrchTaskStatus::Queued.is_live());
        assert!(!OrchTaskStatus::NeedsDecision.is_live());
        assert!(!OrchTaskStatus::ReadyToShip.is_live());

        let mut task = OrchTask::default();
        assert!(!task.is_blocked());
        task.blocked_by.push(OrchTaskBlocker {
            task_id: "b1".to_string(),
            resolved_at: Some("2026-12-26T10:00:00Z".to_string()),
            ..OrchTaskBlocker::default()
        });
        assert!(!task.is_blocked());
        task.blocked_by.push(OrchTaskBlocker {
            task_id: "b2".to_string(),
            resolved_at: None,
            ..OrchTaskBlocker::default()
        });
        assert!(task.is_blocked());
    }

    #[test]
    fn repoless_helpers_and_spawn_followup_tri_state_round_trip() {
        let mut task = OrchTask::default();
        assert!(task.is_repoless());
        assert!(!task.has_git_context());

        task.project_id = Some("  ".to_string());
        assert!(task.is_repoless());

        task.project_id = Some("proj_1".to_string());
        assert!(!task.is_repoless());
        assert!(task.has_git_context());

        task.project_id = None;
        task.worktree_path = Some("/tmp/wt".to_string());
        assert!(task.has_git_context());

        let repoless_body = SpawnFollowupTaskBody {
            title: Some("Cross-repo research".to_string()),
            prompt: "Compare approaches".to_string(),
            project_id: Some(None),
            source_task_ids: vec!["otask_src_1".to_string()],
            start_in_plan_mode: false,
            ..SpawnFollowupTaskBody::default()
        };
        let repoless_json = serde_json::to_value(&repoless_body).unwrap();
        assert_eq!(repoless_json.get("project_id"), Some(&Value::Null));
        assert_eq!(
            repoless_json["source_task_ids"],
            serde_json::json!(["otask_src_1"])
        );
        let decoded: SpawnFollowupTaskBody = serde_json::from_value(repoless_json).unwrap();
        assert_eq!(decoded.project_id, Some(None));
        assert_eq!(decoded.source_task_ids, vec!["otask_src_1"]);

        let inherit_body = SpawnFollowupTaskBody {
            prompt: "Inherit repo".to_string(),
            ..SpawnFollowupTaskBody::default()
        };
        let inherit_json = serde_json::to_value(&inherit_body).unwrap();
        assert!(inherit_json.get("project_id").is_none());
        let decoded_inherit: SpawnFollowupTaskBody = serde_json::from_value(inherit_json).unwrap();
        assert_eq!(decoded_inherit.project_id, None);

        let target_body = SpawnFollowupTaskBody {
            prompt: "Act in repo".to_string(),
            project_id: Some(Some("proj_abc".to_string())),
            start_in_plan_mode: true,
            ..SpawnFollowupTaskBody::default()
        };
        let target_json = serde_json::to_value(&target_body).unwrap();
        assert_eq!(
            target_json.get("project_id").and_then(Value::as_str),
            Some("proj_abc")
        );
        let decoded_target: SpawnFollowupTaskBody = serde_json::from_value(target_json).unwrap();
        assert_eq!(decoded_target.project_id, Some(Some("proj_abc".to_string())));

        let action: OrchSuggestedAction = serde_json::from_str(
            r#"{"id":"a1","label":"Fix it","prompt":"Fix","kind":"plan","project_id":"proj_web"}"#,
        )
        .unwrap();
        assert_eq!(action.project_id.as_deref(), Some("proj_web"));

        let parsed_task: OrchTask = serde_json::from_str(
            r#"{"id":"otask_new","source_task_ids":["otask_src_1","otask_src_2"]}"#,
        )
        .unwrap();
        assert_eq!(
            parsed_task.source_task_ids,
            vec!["otask_src_1", "otask_src_2"]
        );
        assert!(parsed_task.is_repoless());
    }

    #[test]
    fn parses_live_roger_orch_event_wire_payloads() {
        // StandaloneChatUpdated uses `side_chat` on the wire (and keeps `chat` alias).
        let sc_raw = r#"{
            "type": "orchestrator:event",
            "payload": {
                "kind": "standalone_chat_updated",
                "side_chat": {
                    "id": "sc_live_1",
                    "scope": "standalone",
                    "title": "Parity check",
                    "status": "archived",
                    "model_override": "claude::sonnet-high",
                    "context_items": [{"kind": "file", "path": "README.md"}],
                    "position": 1
                }
            }
        }"#;
        match serde_json::from_str::<ServerEvent>(sc_raw).unwrap() {
            ServerEvent::OrchestratorEvent(OrchEvent::StandaloneChatUpdated { side_chat }) => {
                assert_eq!(side_chat.id, "sc_live_1");
                assert_eq!(side_chat.status, OrchStandaloneChatStatus::Archived);
                assert_eq!(side_chat.context_items.len(), 1);
            }
            other => panic!("unexpected: {:?}", other),
        }

        // TaskActivitySummaryUpdated wraps OrchActivitySummary under `summary`.
        let summary_raw = r#"{
            "type": "orchestrator:event",
            "payload": {
                "kind": "task_activity_summary_updated",
                "summary": {
                    "task_id": "otask_99",
                    "headline": "Porting protocol types",
                    "current_focus": "Fixing WS serde parity",
                    "steps": [{"phase": "Protocol", "summary": "Updated enum", "status": "done"}],
                    "source": "helium",
                    "model": "gemini-helium-medium",
                    "cached": false,
                    "fingerprint": "fp_1",
                    "message_count": 4,
                    "tool_call_count": 7,
                    "updated_at": "2026-12-26T15:00:00Z"
                }
            }
        }"#;
        match serde_json::from_str::<ServerEvent>(summary_raw).unwrap() {
            ServerEvent::OrchestratorEvent(OrchEvent::TaskActivitySummaryUpdated { summary }) => {
                assert_eq!(summary.task_id, "otask_99");
                assert_eq!(summary.headline, "Porting protocol types");
                assert_eq!(
                    summary.current_focus.as_deref(),
                    Some("Fixing WS serde parity")
                );
                assert_eq!(summary.steps.len(), 1);
            }
            other => panic!("unexpected: {:?}", other),
        }

        // PermissionResolved uses `permission_id` + `task_id` + `outcome`.
        let perm_raw = r#"{
            "type": "orchestrator:event",
            "payload": {
                "kind": "permission_resolved",
                "task_id": "otask_99",
                "permission_id": "perm_77",
                "outcome": "allow_once"
            }
        }"#;
        match serde_json::from_str::<ServerEvent>(perm_raw).unwrap() {
            ServerEvent::OrchestratorEvent(OrchEvent::PermissionResolved {
                task_id,
                permission_id,
                outcome,
            }) => {
                assert_eq!(task_id, "otask_99");
                assert_eq!(permission_id, "perm_77");
                assert_eq!(outcome, "allow_once");
            }
            other => panic!("unexpected: {:?}", other),
        }

        // ApprovalResolved wraps `approval: ApprovalRequestRecord`.
        let appr_raw = r#"{
            "type": "orchestrator:event",
            "payload": {
                "kind": "approval_resolved",
                "task_id": "otask_99",
                "approval": {
                    "id": "appr_88",
                    "status": "approved",
                    "summary": "Push branch"
                }
            }
        }"#;
        match serde_json::from_str::<ServerEvent>(appr_raw).unwrap() {
            ServerEvent::OrchestratorEvent(OrchEvent::ApprovalResolved {
                task_id,
                approval,
                ..
            }) => {
                assert_eq!(task_id, "otask_99");
                assert_eq!(approval.unwrap().id, "appr_88");
            }
            other => panic!("unexpected: {:?}", other),
        }

        // TaskMergeBlocked sends `error` + `blocker`.
        let merge_raw = r#"{
            "type": "orchestrator:event",
            "payload": {
                "kind": "task_merge_blocked",
                "task_id": "otask_99",
                "title": "Port changes",
                "error": "Uncommitted changes on main",
                "blocker": {"code": "dirty_primary", "summary": "Working tree dirty"}
            }
        }"#;
        match serde_json::from_str::<ServerEvent>(merge_raw).unwrap() {
            ServerEvent::OrchestratorEvent(OrchEvent::TaskMergeBlocked {
                task_id,
                title,
                error,
                blocker,
            }) => {
                assert_eq!(task_id, "otask_99");
                assert_eq!(title, "Port changes");
                assert_eq!(error, "Uncommitted changes on main");
                assert!(blocker.is_some());
            }
            other => panic!("unexpected: {:?}", other),
        }

        // New OrchEvent variants parse without falling back to Unknown.
        for raw in [
            r#"{"type":"orchestrator:event","payload":{"kind":"plan_reply_updated","reply":{"id":"r1"}}}"#,
            r#"{"type":"orchestrator:event","payload":{"kind":"plan_reply_progress","task_id":"t1","decision_id":"d1","reply_id":"r1","activity":"Thinking","preview":"..."}}"#,
            r#"{"type":"orchestrator:event","payload":{"kind":"plan_side_chat_updated","side_chat":{"id":"psc1"}}}"#,
            r#"{"type":"orchestrator:event","payload":{"kind":"artifact_side_chat_updated","side_chat":{"id":"asc1"}}}"#,
            r#"{"type":"orchestrator:event","payload":{"kind":"plan_explainer_status","task_id":"t1","decision_id":"d1","scope":"review","status":"ready","artifact_id":"a1"}}"#,
            r#"{"type":"orchestrator:event","payload":{"kind":"mcp_setup_updated","setup_id":"ms1","status":"ready"}}"#,
            r#"{"type":"orchestrator:event","payload":{"kind":"task_test_run_updated","task_id":"t1","run":{"id":"run1","status":"running"}}}"#,
        ] {
            let ev: ServerEvent = serde_json::from_str(raw).unwrap();
            assert!(
                !matches!(ev, ServerEvent::OrchestratorEvent(OrchEvent::Unknown)),
                "event fell back to Unknown: {raw}"
            );
        }
    }
}
