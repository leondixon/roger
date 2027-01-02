use crate::common::double_option;
use crate::routing::RoutingSlot;
use crate::{
    Attachment, ConflictResolution, MachineRun, MergeBlockerInfo, MergeCheck, OrchArtifact, OrchDecision,
    OrchTaskMergeResult, RunCommandSpec, ToolCallRecord,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const NO_REPO_PROJECT_ID: &str = "__no_repo__";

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
pub enum ClankMode {
    #[default]
    Auto,
    On,
    Off,
}

impl ClankMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::On => "on",
            Self::Off => "off",
        }
    }

    pub fn parse_strict(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "on" => Ok(Self::On),
            "off" => Ok(Self::Off),
            other => Err(format!(
                "Invalid clank_mode '{other}': expected 'auto', 'on' or 'off'"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum ClankSliceState {
    Waiting,
    Running,
    Merging,
    Merged,
    HandedBack,
    Cancelled,
}

impl ClankSliceState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Running => "running",
            Self::Merging => "merging",
            Self::Merged => "merged",
            Self::HandedBack => "handed_back",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "waiting" => Ok(Self::Waiting),
            "running" => Ok(Self::Running),
            "merging" => Ok(Self::Merging),
            "merged" => Ok(Self::Merged),
            "handed_back" => Ok(Self::HandedBack),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(format!("Invalid Clank slice state '{other}'")),
        }
    }

    pub fn is_settled(&self) -> bool {
        matches!(self, Self::Merged | Self::HandedBack | Self::Cancelled)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClankProgress {
    pub total: u32,
    pub waiting: u32,
    pub running: u32,
    pub retrying: u32,
    pub merged: u32,
    pub handed_back: u32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AutonomyMode {
    #[default]
    Off,
    Full,
    Turbo,
}

impl AutonomyMode {
    pub fn is_autonomous(self) -> bool {
        matches!(self, Self::Full | Self::Turbo)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LoopMode {
    #[default]
    Off,
    ShellCheck,
    SelfCheck,
    #[serde(other)]
    Unknown,
}

/// why: limits that are left out take the backend's defaults.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct OrchLoopConfig {
    pub mode: LoopMode,
    pub max_iterations: u32,
    pub verify_command: Option<String>,
    pub check_criteria: Option<String>,
    pub check_timeout_secs: u64,
    pub max_identical_failures: u32,
}

impl Default for OrchLoopConfig {
    fn default() -> Self {
        Self {
            mode: LoopMode::default(),
            max_iterations: 5,
            verify_command: None,
            check_criteria: None,
            check_timeout_secs: 300,
            max_identical_failures: 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LoopPhase {
    #[default]
    Idle,
    Running,
    Checking,
    WaitingRetry,
    Stopped,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LoopStopReason {
    #[default]
    Passed,
    MaxIterations,
    RepeatedFailure,
    CheckTimeout,
    UserStopped,
    Cancelled,
    TurnError,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchLoopCheckResult {
    #[serde(default)]
    pub iteration: u32,
    #[serde(default)]
    pub passed: bool,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub timed_out: bool,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub output_tail: String,
    #[serde(default)]
    pub fingerprint: Option<String>,
    #[serde(default)]
    pub checked_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchLoopState {
    #[serde(default)]
    pub iteration: u32,
    #[serde(default)]
    pub phase: LoopPhase,
    #[serde(default)]
    pub stop_after_current: bool,
    #[serde(default)]
    pub stop_reason: Option<LoopStopReason>,
    #[serde(default)]
    pub identical_failure_streak: u32,
    #[serde(default)]
    pub last_failure_fingerprint: Option<String>,
    #[serde(default)]
    pub last_check: Option<OrchLoopCheckResult>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    #[default]
    Pending,
    InProgress,
    Completed,
    Skipped,
    Failed,
}

impl StepState {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "in_progress" | "in-progress" | "running" | "active" => Self::InProgress,
            "completed" | "done" | "complete" => Self::Completed,
            "skipped" | "cancelled" => Self::Skipped,
            "failed" | "error" => Self::Failed,
            _ => Self::Pending,
        }
    }

    pub fn is_done(self) -> bool {
        matches!(self, Self::Completed | Self::Skipped)
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Skipped | Self::Failed)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct OrchTaskStep {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub state: StepState,
    #[serde(default)]
    pub started_at: Option<String>,
    #[serde(default)]
    pub finished_at: Option<String>,
    #[serde(default)]
    pub anchor_message_id: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ModelSource {
    Slot,
    Explicit,
}

impl ModelSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Slot => "slot",
            Self::Explicit => "explicit",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "slot" => Some(Self::Slot),
            "explicit" => Some(Self::Explicit),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct SafeguardBlockInfo {
    pub agent_id: String,
    pub model: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(default)]
    pub at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_source: Option<ModelSource>,
    #[serde(default)]
    pub preferred_agent_id: Option<String>,
    #[serde(default)]
    pub preferred_model: Option<String>,
    #[serde(default)]
    pub work_type: Option<String>,
    #[serde(default)]
    pub routing_slot: Option<RoutingSlot>,
    #[serde(default)]
    pub base_routing_slot: Option<RoutingSlot>,
    #[serde(default)]
    pub slot_escalation_reason: Option<String>,
    #[serde(default)]
    pub verification_failures_on_slot: u32,
    #[serde(default)]
    pub is_writer: bool,
    #[serde(default)]
    pub work_key: Option<String>,
    #[serde(default)]
    pub latest_summary: String,
    #[serde(default)]
    pub current_activity: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safeguard_block: Option<SafeguardBlockInfo>,
    #[serde(default)]
    pub suggested_actions: Vec<OrchSuggestedAction>,
    #[serde(default)]
    pub run_targets: Vec<RunCommandSpec>,
    #[serde(default)]
    pub merge_queued: bool,
    #[serde(default)]
    pub merge_queued_strategy: Option<String>,
    #[serde(default)]
    pub merge_in_progress: bool,
    #[serde(default)]
    pub merged_at: Option<String>,
    #[serde(default)]
    pub acknowledged_at: Option<String>,
    #[serde(default)]
    pub merge_push_error: Option<String>,
    #[serde(default)]
    pub auto_resumed_at: Option<String>,
    #[serde(default)]
    pub auto_resume_count: i64,
    #[serde(default)]
    pub merge_blocker: Option<MergeBlockerInfo>,
    #[serde(default)]
    pub merge_check: Option<MergeCheck>,
    #[serde(default)]
    pub conflict_resolution: Option<ConflictResolution>,
    #[serde(default)]
    pub work_stage: String,
    #[serde(default)]
    pub blocked_by: Vec<OrchTaskBlocker>,
    #[serde(default)]
    pub block_note: Option<String>,
    #[serde(default)]
    pub queue_reason: Option<String>,
    #[serde(default)]
    pub compute_paused_at: Option<String>,
    #[serde(default)]
    pub changed_code: bool,
    #[serde(default)]
    pub parent_task_id: Option<String>,
    #[serde(default)]
    pub source_task_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autofix_link: Option<OrchAutofixLink>,
    #[serde(default)]
    pub unfinished_subthreads: i64,
    #[serde(default)]
    pub waits_held: bool,
    #[serde(default)]
    pub queued_messages: Vec<OrchQueuedMessage>,
    #[serde(default)]
    pub autonomy_mode: AutonomyMode,
    #[serde(default)]
    pub clank_mode: ClankMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clank: Option<ClankProgress>,
    #[serde(default)]
    pub loop_config: Option<OrchLoopConfig>,
    #[serde(default)]
    pub loop_state: Option<OrchLoopState>,
    #[serde(default)]
    pub node_id: Option<String>,
    #[serde(default)]
    pub requested_node_id: Option<String>,
    #[serde(default)]
    pub remote_branch_sha: Option<String>,
    #[serde(default)]
    pub node_name: Option<String>,
    #[serde(default)]
    pub vault_secret_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_run: Option<MachineRun>,
    #[serde(default)]
    pub steps: Vec<OrchTaskStep>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

impl OrchTask {
    /// why: a thread waiting for a worker has only asked for it, and its home is not where it runs.
    pub fn worker_id(&self) -> Option<&str> {
        fn set(id: &Option<String>) -> Option<&str> {
            id.as_deref().map(str::trim).filter(|id| !id.is_empty())
        }
        let elsewhere = |id: &&str| {
            !["auto", "every", "local", "hub"]
                .iter()
                .any(|other| id.eq_ignore_ascii_case(other))
        };
        match set(&self.node_id) {
            Some(id) => Some(id).filter(elsewhere),
            None if self.status != OrchTaskStatus::Running => {
                set(&self.requested_node_id).filter(elsewhere)
            }
            None => None,
        }
    }

    pub fn is_safeguard_blocked(&self) -> bool {
        self.safeguard_block.is_some()
    }

    /// True when the task has at least one unresolved blocker.
    pub fn is_blocked(&self) -> bool {
        self.blocked_by.iter().any(|b| b.resolved_at.is_none())
    }

    pub fn is_stuck(&self) -> bool {
        self.blocked_by.iter().any(OrchTaskBlocker::is_stuck)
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

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchQueuedMessage {
    pub id: String,
    #[serde(default)]
    pub task_id: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AutofixLinkState {
    Active,
    PendingReload,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OrchAutofixLink {
    pub task_id: String,
    pub state: AutofixLinkState,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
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
    #[serde(default)]
    pub require_merge: bool,
    #[serde(default)]
    pub ended: Option<String>,
}

impl OrchTaskBlocker {
    pub fn is_stuck(&self) -> bool {
        self.require_merge
            && self.resolved_at.is_none()
            && self.ended.as_deref().is_some_and(|ended| ended != "merged")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchSuggestedAction {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub work_key: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchTaskMessage {
    pub id: String,
    #[serde(default)]
    pub task_id: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub thoughts: Vec<String>,
    #[serde(default)]
    pub tool_calls: Vec<ToolCallRecord>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchRoutingFeedback {
    pub id: String,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub task_title: String,
    #[serde(default)]
    pub prompt_snippet: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub project_name: Option<String>,
    #[serde(default)]
    pub actual_agent_id: String,
    #[serde(default)]
    pub actual_model: String,
    #[serde(default)]
    pub actual_slot: Option<RoutingSlot>,
    #[serde(default)]
    pub actual_work_type: Option<String>,
    #[serde(default)]
    pub expected_agent_id: Option<String>,
    #[serde(default)]
    pub expected_model: Option<String>,
    #[serde(default)]
    pub expected_slot: Option<RoutingSlot>,
    #[serde(default)]
    pub expected_work_type: Option<String>,
    #[serde(default)]
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index_decision_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index_outcome: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchLiveTaskTelemetry {
    #[serde(default)]
    pub activity: Option<String>,
    #[serde(default)]
    pub quiet_ms: Option<i64>,
    #[serde(default)]
    pub tool_calls: Vec<ToolCallRecord>,
    #[serde(default)]
    pub modified_files: Vec<String>,
    #[serde(default)]
    pub added_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct TaskDetailResponse {
    pub task: OrchTask,
    #[serde(default)]
    pub messages: Vec<OrchTaskMessage>,
    #[serde(default)]
    pub decisions: Vec<OrchDecision>,
    #[serde(default)]
    pub artifacts: Vec<OrchArtifact>,
    #[serde(default)]
    pub model_changes: Vec<ModelChange>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ModelChangeCause {
    #[default]
    User,
    RoutingDefault,
    PlanApproval,
    Feedback,
    Escalation,
    ProviderLimit,
    LimitCleared,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ModelChange {
    #[serde(default)]
    pub id: String,
    pub from_agent_id: String,
    pub from_model: String,
    pub to_agent_id: String,
    pub to_model: String,
    pub cause: ModelChangeCause,
    pub applied: bool,
    #[serde(default)]
    pub created_at: String,
}

pub fn pending_model_change(changes: &[ModelChange]) -> Option<&ModelChange> {
    changes
        .iter()
        .rev()
        .find(|c| {
            !matches!(
                c.cause,
                ModelChangeCause::ProviderLimit | ModelChangeCause::LimitCleared
            )
        })
        .filter(|c| !c.applied && (c.to_agent_id != c.from_agent_id || c.to_model != c.from_model))
}

pub fn is_model_pinned(changes: &[ModelChange]) -> bool {
    changes
        .iter()
        .rev()
        .find(|c| {
            c.applied
                && !matches!(
                    c.cause,
                    ModelChangeCause::ProviderLimit | ModelChangeCause::LimitCleared
                )
        })
        .is_some_and(|c| c.cause == ModelChangeCause::User)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ModelSwitchWhen {
    #[default]
    NextTurn,
    Now,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SwitchTaskModelBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default)]
    pub when: ModelSwitchWhen,
    #[serde(default)]
    pub continue_last: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SwitchTaskModelResponse {
    pub task: OrchTask,
    #[serde(default)]
    pub change: Option<ModelChange>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct TaskResponse {
    pub task: OrchTask,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct TasksResponse {
    #[serde(default)]
    pub tasks: Vec<OrchTask>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SetTaskAutonomyResponse {
    pub task: OrchTask,
    #[serde(default)]
    pub auto_resolved_decision_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchTaskMergeResponse {
    pub task: OrchTask,
    #[serde(default)]
    pub merge: Option<OrchTaskMergeResult>,
    #[serde(default)]
    pub queued: bool,
    #[serde(default)]
    pub merging: bool,
    #[serde(default)]
    pub cancelled: bool,
    #[serde(default)]
    pub rebased_in_thread: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchTaskAcceptResponse {
    pub task: OrchTask,
    #[serde(default)]
    pub cleaned_worktree: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct DeleteTaskResponse {
    #[serde(default)]
    pub deleted: bool,
    pub id: String,
    #[serde(default)]
    pub deleted_ids: Vec<String>,
    #[serde(default)]
    pub cleaned_worktree: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct CreateOrchRoutingFeedbackResponse {
    pub feedback: OrchRoutingFeedback,
    pub task: OrchTask,
    #[serde(default)]
    pub switched: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct RoutingFeedbackListResponse {
    #[serde(default)]
    pub items: Vec<OrchRoutingFeedback>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetTaskAutonomyBody {
    pub autonomy_mode: AutonomyMode,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct SetTaskNodeBody {
    #[serde(default)]
    pub requested_node_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct UnblockTaskBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocker_task_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct BlockTaskBody {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocker_task_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SendTaskMessageBody {
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_node_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct UpdateQueuedMessageBody {
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<Attachment>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct CreateOrchRoutingFeedbackRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_slot: Option<RoutingSlot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_work_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_agent_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_active_thread: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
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
        deserialize_with = "double_option"
    )]
    pub project_id: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_task_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sibling_titles: Vec<String>,
    #[serde(default)]
    pub start_in_plan_mode: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_slot: Option<RoutingSlot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_node_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct RepoActivityResponse {
    #[serde(default)]
    pub task_activity: HashMap<String, OrchLiveTaskTelemetry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ThreadCatchUpRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    #[serde(default)]
    pub refresh: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum CatchUpSource {
    Model,
    #[default]
    Facts,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CatchUpPoint {
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ThreadCatchUp {
    pub purpose: String,
    #[serde(default)]
    pub points: Vec<CatchUpPoint>,
    #[serde(default)]
    pub generated_at: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub source: CatchUpSource,
}
