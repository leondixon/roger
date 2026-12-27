use crate::mcp::setup::types::McpSetupUpdate;
use crate::models::{
    ApprovalRequestRecord, AttachedContextItem, Attachment, PermissionRequestEvent, ToolCallRecord,
};
use crate::workspace::git_diff::{MergeBlockerInfo, MergeWorktreeResult};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OrchTaskStatus {
    Queued,
    Running,
    Paused,
    NeedsDecision,
    NeedsApproval,
    /// Handed over, with the worker's final checks still running.
    Testing,
    /// Checks are over and the unmerged work waits for the user.
    ReadyToShip,
    /// Waiting for the repository, merging or pushing.
    Shipping,
    Completed,
    Failed,
    Cancelled,
}

impl OrchTaskStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::NeedsDecision => "needs_decision",
            Self::NeedsApproval => "needs_approval",
            Self::Testing => "testing",
            Self::ReadyToShip => "ready_to_ship",
            Self::Shipping => "shipping",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
            "queued" | "pending" => Ok(Self::Queued),
            "running" | "in_progress" | "active" => Ok(Self::Running),
            "paused" | "interrupted" | "stopped" => Ok(Self::Paused),
            "needs_decision" | "needsdecision" => Ok(Self::NeedsDecision),
            "needs_approval" | "needsapproval" => Ok(Self::NeedsApproval),
            "testing" => Ok(Self::Testing),
            "ready_to_ship" => Ok(Self::ReadyToShip),
            "shipping" => Ok(Self::Shipping),
            "completed" | "done" => Ok(Self::Completed),
            "failed" | "error" => Ok(Self::Failed),
            "cancelled" | "canceled" => Ok(Self::Cancelled),
            other => Err(format!(
                "Invalid task status '{other}': expected one of queued, running, paused, needs_decision, needs_approval, testing, ready_to_ship, shipping, completed, failed, cancelled"
            )),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutonomyMode {
    #[default]
    Off,
    Full,
    Turbo,
}

impl AutonomyMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Full => "full",
            Self::Turbo => "turbo",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "full" | "on" | "true" | "autonomous" => Self::Full,
            "turbo" => Self::Turbo,
            _ => Self::Off,
        }
    }

    pub fn parse_strict(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" => Ok(Self::Off),
            "full" => Ok(Self::Full),
            "turbo" => Ok(Self::Turbo),
            other => Err(format!(
                "Invalid autonomy_mode '{other}': expected 'off', 'full' or 'turbo'"
            )),
        }
    }

    pub fn is_autonomous(&self) -> bool {
        matches!(self, Self::Full | Self::Turbo)
    }
}

pub const DEFAULT_LOOP_MAX_ITERATIONS: u32 = 5;
pub const MAX_LOOP_ITERATIONS: u32 = 25;
pub const DEFAULT_LOOP_CHECK_TIMEOUT_SECS: u64 = 300;
pub const MIN_LOOP_CHECK_TIMEOUT_SECS: u64 = 10;
pub const MAX_LOOP_CHECK_TIMEOUT_SECS: u64 = 1800;
pub const DEFAULT_LOOP_MAX_IDENTICAL_FAILURES: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopMode {
    #[default]
    Off,
    ShellCheck,
    SelfCheck,
}

impl LoopMode {
    pub fn is_active(self) -> bool {
        !matches!(self, Self::Off)
    }
}

fn default_loop_max_iterations() -> u32 {
    DEFAULT_LOOP_MAX_ITERATIONS
}

fn default_loop_check_timeout_secs() -> u64 {
    DEFAULT_LOOP_CHECK_TIMEOUT_SECS
}

fn default_loop_max_identical_failures() -> u32 {
    DEFAULT_LOOP_MAX_IDENTICAL_FAILURES
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrchLoopConfig {
    #[serde(default)]
    pub mode: LoopMode,
    #[serde(default = "default_loop_max_iterations")]
    pub max_iterations: u32,
    #[serde(default)]
    pub verify_command: Option<String>,
    #[serde(default)]
    pub check_criteria: Option<String>,
    #[serde(default = "default_loop_check_timeout_secs")]
    pub check_timeout_secs: u64,
    #[serde(default = "default_loop_max_identical_failures")]
    pub max_identical_failures: u32,
}

impl Default for OrchLoopConfig {
    fn default() -> Self {
        Self {
            mode: LoopMode::Off,
            max_iterations: DEFAULT_LOOP_MAX_ITERATIONS,
            verify_command: None,
            check_criteria: None,
            check_timeout_secs: DEFAULT_LOOP_CHECK_TIMEOUT_SECS,
            max_identical_failures: DEFAULT_LOOP_MAX_IDENTICAL_FAILURES,
        }
    }
}

impl OrchLoopConfig {
    pub fn is_active(&self) -> bool {
        self.mode.is_active()
    }

    pub fn normalized(mut self) -> Result<Option<Self>, String> {
        if !self.mode.is_active() {
            return Ok(None);
        }
        self.max_iterations = self.max_iterations.clamp(1, MAX_LOOP_ITERATIONS);
        self.check_timeout_secs = self
            .check_timeout_secs
            .clamp(MIN_LOOP_CHECK_TIMEOUT_SECS, MAX_LOOP_CHECK_TIMEOUT_SECS);
        self.max_identical_failures = self.max_identical_failures.clamp(1, MAX_LOOP_ITERATIONS);
        self.verify_command = self
            .verify_command
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(1024).collect());
        self.check_criteria = self
            .check_criteria
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.chars().take(2048).collect());
        if self.mode == LoopMode::ShellCheck && self.verify_command.is_none() {
            return Err("verify_command is required when loop mode is 'shell_check'".to_string());
        }
        Ok(Some(self))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopPhase {
    #[default]
    Idle,
    Running,
    Checking,
    WaitingRetry,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopStopReason {
    Passed,
    MaxIterations,
    RepeatedFailure,
    CheckTimeout,
    UserStopped,
    Cancelled,
    TurnError,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrchLoopCheckResult {
    pub iteration: u32,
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
    pub checked_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OrchLoopState {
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

impl OrchLoopState {
    pub fn initial_running() -> Self {
        Self {
            iteration: 1,
            phase: LoopPhase::Running,
            stop_after_current: false,
            stop_reason: None,
            identical_failure_streak: 0,
            last_failure_fingerprint: None,
            last_check: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchTask {
    pub id: String,
    #[serde(default)]
    pub ticket_number: i64,
    pub title: String,
    pub goal: String,
    pub status: OrchTaskStatus,
    pub project_id: Option<String>,
    pub branch: Option<String>,
    #[serde(default)]
    pub base_branch: Option<String>,
    pub worktree_path: Option<String>,
    pub agent_id: String,
    pub model: String,
    #[serde(default)]
    pub preferred_agent_id: Option<String>,
    #[serde(default)]
    pub preferred_model: Option<String>,
    #[serde(default)]
    pub task_class: Option<String>,
    #[serde(default)]
    pub model_tier: Option<String>,
    /// Work item this thread holds: a Linear key (`ABC-123`) or `<source task>/<action id>`.
    #[serde(default)]
    pub work_key: Option<String>,
    pub latest_summary: String,
    pub current_activity: Option<String>,
    pub error: Option<String>,
    #[serde(default)]
    pub suggested_actions: Vec<OrchSuggestedAction>,
    #[serde(default)]
    pub run_targets: Vec<crate::models::RunCommandSpec>,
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
    /// Set while a turn started by a backend restart is running.
    #[serde(default)]
    pub auto_resumed_at: Option<String>,
    /// Restarts in a row that resumed this thread before a turn finished.
    #[serde(default)]
    pub auto_resume_count: i64,
    /// Why the last merge did not happen, or why the next one cannot.
    #[serde(default)]
    pub merge_blocker: Option<MergeBlockerInfo>,
    /// Set while the worker resolves conflicts with the base branch.
    #[serde(default)]
    pub conflict_resolution: Option<ConflictResolution>,
    /// "research" | "planning" | "building", derived from plans, task class and file changes.
    #[serde(default)]
    pub work_stage: String,
    /// Threads this one is on hold for. Kept once all have ended, until its next turn starts.
    #[serde(default)]
    pub blocked_by: Vec<OrchTaskBlocker>,
    #[serde(default)]
    pub block_note: Option<String>,
    #[serde(default)]
    pub queue_reason: Option<String>,
    #[serde(default)]
    pub compute_paused_at: Option<String>,
    /// The thread's job was to change code, whether or not a worktree was recorded for it.
    #[serde(default)]
    pub changed_code: bool,
    #[serde(default)]
    pub parent_task_id: Option<String>,
    #[serde(default)]
    pub source_task_ids: Vec<String>,
    #[serde(default)]
    pub unfinished_subthreads: i64,
    #[serde(default)]
    pub waits_held: bool,
    #[serde(default)]
    pub queued_messages: Vec<OrchQueuedMessage>,
    #[serde(default)]
    pub autonomy_mode: AutonomyMode,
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
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchQueuedMessage {
    pub id: String,
    pub task_id: String,
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    pub created_at: String,
    pub updated_at: String,
}

fn default_blocker_kind() -> String {
    "thread".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OrchTaskBlocker {
    pub task_id: String,
    pub title: String,
    #[serde(default = "default_blocker_kind")]
    pub kind: String,
    /// "merged" | "closed" | "cancelled" | "discarded" | "removed"; `None` while still waiting.
    pub outcome: Option<String>,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

impl OrchTaskBlocker {
    pub fn is_linear(&self) -> bool {
        self.kind == "linear"
    }
}

impl OrchTask {
    pub fn waiting_for(&self) -> impl Iterator<Item = &OrchTaskBlocker> {
        self.blocked_by.iter().filter(|b| b.resolved_at.is_none())
    }

    pub fn is_blocked(&self) -> bool {
        self.waiting_for().next().is_some()
    }

    pub fn is_waiting_on_subthreads(&self) -> bool {
        self.status == OrchTaskStatus::Paused
            && self.unfinished_subthreads > 0
            && !self.waits_held
            && !self.is_blocked()
    }

    pub fn loop_mode(&self) -> LoopMode {
        self.loop_config
            .as_ref()
            .map(|c| c.mode)
            .unwrap_or(LoopMode::Off)
    }

    pub fn has_active_loop(&self) -> bool {
        self.loop_mode().is_active()
            && !self
                .loop_state
                .as_ref()
                .is_some_and(|s| s.phase == LoopPhase::Stopped)
    }

    /// How the user dealt with this thread; `None` while it is open. Must match
    /// `WaitRule::Settled` in `waits.rs`.
    pub fn settled_as(&self) -> Option<&'static str> {
        match self.status {
            OrchTaskStatus::Cancelled => Some("cancelled"),
            OrchTaskStatus::Completed if self.merged_at.is_some() => Some("merged"),
            OrchTaskStatus::Completed if self.acknowledged_at.is_some() => Some("closed"),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AfterResolve {
    Merge,
    Review,
}

/// Kept apart from `merge_queued`, which every new turn clears: this must outlive a restart or an
/// answered question.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConflictResolution {
    pub mode: AfterResolve,
    pub base_branch: String,
    pub files: Vec<String>,
    pub attempts: u32,
    /// The worker called `task_complete`, rather than its turn just ending.
    pub handed_over: bool,
    pub original_summary: String,
}

fn default_suggested_action_kind() -> String {
    "plan".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OrchSuggestedAction {
    #[serde(default)]
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    pub prompt: String,
    #[serde(default = "default_suggested_action_kind")]
    pub kind: String, // "plan" | "research" | "run"
    #[serde(default)]
    pub work_key: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
}

impl OrchSuggestedAction {
    pub fn assignment_key(&self, source_task_id: &str) -> String {
        self.work_key
            .clone()
            .unwrap_or_else(|| format!("{source_task_id}/{}", self.id))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchTaskMessage {
    pub id: String,
    pub task_id: String,
    pub role: String, // "user" | "assistant"
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub thoughts: Vec<String>,
    #[serde(default)]
    pub tool_calls: Vec<ToolCallRecord>,
    pub created_at: String,
}

fn default_decision_kind() -> String {
    "decision".to_string()
}

fn default_allow_custom() -> bool {
    true
}

pub fn normalize_decision_kind(raw: Option<&str>) -> Result<String, String> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok("decision".to_string()),
        Some(v) => match v.to_ascii_lowercase().as_str() {
            "decision" => Ok("decision".to_string()),
            "plan" => Ok("plan".to_string()),
            "results" => Ok("results".to_string()),
            other => Err(format!(
                "Invalid decision kind '{other}': must be 'decision', 'plan' or 'results'"
            )),
        },
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OrchDecisionOption {
    #[serde(default)]
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub recommended: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OrchDecisionQuestion {
    #[serde(default)]
    pub id: String,
    pub prompt: String,
    #[serde(default)]
    pub section_heading: Option<String>,
    #[serde(default)]
    pub options: Vec<OrchDecisionOption>,
    #[serde(default = "default_allow_custom")]
    pub allow_custom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchDecision {
    pub id: String,
    pub task_id: String,
    #[serde(default = "default_decision_kind")]
    pub kind: String,
    pub title: String,
    pub question: String,
    pub summary: String,
    #[serde(default)]
    pub options: Vec<OrchDecisionOption>,
    #[serde(default)]
    pub questions: Vec<OrchDecisionQuestion>,
    pub status: String, // "pending" | "resolved" | "dismissed"
    pub answer: Option<String>,
    /// "approve" | "revise", set when a plan is resolved.
    #[serde(default)]
    pub outcome: Option<String>,
    pub created_at: String,
    pub resolved_at: Option<String>,
}

fn default_artifact_version() -> i64 {
    1
}

fn default_artifact_metadata() -> Value {
    serde_json::json!({})
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchDecisionChatMessage {
    pub id: String,
    pub decision_id: String,
    pub question_id: String,
    pub role: String, // "user" | "assistant"
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub thoughts: Vec<String>,
    #[serde(default)]
    pub tool_calls: Vec<ToolCallRecord>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OrchPlanReplyQuote {
    pub label: String,
    pub text: String,
    #[serde(default)]
    pub section_heading: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OrchPlanEdit {
    #[serde(default)]
    pub section_heading: Option<String>,
    #[serde(default)]
    pub before: String,
    #[serde(default)]
    pub after: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OrchPlanChange {
    #[serde(default)]
    pub summary: String,
    pub edits: Vec<OrchPlanEdit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchPlanReply {
    pub id: String,
    pub decision_id: String,
    pub task_id: String,
    pub kind: String, // "reply" | "note"
    pub title: String,
    pub quotes: Vec<OrchPlanReplyQuote>,
    pub status: String, // "open" | "applied" | "dismissed"
    pub working: bool,
    pub error: Option<String>,
    pub proposed_change: Option<OrchPlanChange>,
    pub position: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub messages: Vec<OrchDecisionChatMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OrchPlanQuestionUpdate {
    pub op: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    #[serde(default)]
    pub section_heading: Option<String>,
    #[serde(default)]
    pub options: Option<Vec<OrchDecisionOption>>,
    #[serde(default)]
    pub allow_custom: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OrchPlanSideChatEdit {
    pub id: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub spec_edits: Vec<OrchPlanEdit>,
    #[serde(default)]
    pub question_updates: Vec<OrchPlanQuestionUpdate>,
    #[serde(default)]
    pub undone: bool,
    #[serde(default)]
    pub message_id: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchPlanSideChat {
    pub id: String,
    pub decision_id: String,
    pub task_id: String,
    pub title: String,
    pub highlight_text: String,
    pub section_heading: Option<String>,
    pub status: String,
    pub model_override: Option<String>,
    pub draft_spec_markdown: Option<String>,
    pub draft_questions: Option<Vec<OrchDecisionQuestion>>,
    #[serde(default)]
    pub edits: Vec<OrchPlanSideChatEdit>,
    pub conflict_note: Option<String>,
    pub position: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub messages: Vec<OrchDecisionChatMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct OrchSideChatQuote {
    pub id: String,
    pub kind: String,
    pub label: String,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub section_heading: Option<String>,
    #[serde(default)]
    pub selector: Option<String>,
    #[serde(default)]
    pub element_label: Option<String>,
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default)]
    pub viewport: Option<String>,
    #[serde(default)]
    pub html_snippet: Option<String>,
    #[serde(default)]
    pub x_pct: Option<f64>,
    #[serde(default)]
    pub y_pct: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OrchArtifactSideChatEdit {
    pub id: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub content_edits: Vec<OrchPlanEdit>,
    #[serde(default)]
    pub undone: bool,
    #[serde(default)]
    pub message_id: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchArtifactSideChatMessage {
    pub id: String,
    pub chat_id: String,
    pub role: String,
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub quotes: Vec<OrchSideChatQuote>,
    #[serde(default)]
    pub thoughts: Vec<String>,
    #[serde(default)]
    pub tool_calls: Vec<ToolCallRecord>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchArtifactSideChat {
    pub id: String,
    pub artifact_id: String,
    pub task_id: String,
    pub title: String,
    pub anchor_kind: String,
    #[serde(default)]
    pub anchor: Option<OrchSideChatQuote>,
    pub status: String,
    pub model_override: Option<String>,
    pub draft_content: Option<String>,
    #[serde(default)]
    pub edits: Vec<OrchArtifactSideChatEdit>,
    pub conflict_note: Option<String>,
    pub sent_to_thread_at: Option<String>,
    pub position: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub messages: Vec<OrchArtifactSideChatMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchStandaloneChatMessage {
    pub id: String,
    pub chat_id: String,
    pub role: String,
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub thoughts: Vec<String>,
    #[serde(default)]
    pub tool_calls: Vec<ToolCallRecord>,
    #[serde(default)]
    pub artifact_ids: Vec<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchStandaloneChat {
    pub id: String,
    pub scope: String,
    pub task_id: Option<String>,
    pub decision_id: Option<String>,
    pub artifact_id: Option<String>,
    pub project_id: Option<String>,
    pub title: String,
    pub status: String,
    pub model_override: Option<String>,
    #[serde(default)]
    pub context_items: Vec<AttachedContextItem>,
    pub position: i64,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub messages: Vec<OrchStandaloneChatMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchArtifact {
    pub id: String,
    pub task_id: String,
    pub decision_id: Option<String>,
    pub kind: String, // "spec" | "doc" | "design" | "mockup" | "mermaid" | "script" | "image" | "diff" | "review_guide" | "url"
    pub title: String,
    pub path: Option<String>,
    pub content: Option<String>,
    #[serde(default = "default_artifact_version")]
    pub version: i64,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub edited_by_user: bool,
    #[serde(default = "default_artifact_metadata")]
    pub metadata: Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchArtifactRevision {
    pub id: String,
    pub artifact_id: String,
    pub version: i64,
    pub author: String, // "agent" | "user"
    pub title: String,
    pub content: Option<String>,
    pub summary: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchArtifactAnnotation {
    pub id: String,
    pub artifact_id: String,
    pub task_id: String,
    pub kind: String,   // "text" | "pin"
    pub status: String, // "open" | "sent" | "resolved"
    pub body: String,
    pub quote: Option<String>,
    pub heading: Option<String>,
    pub line_start: Option<i64>,
    pub line_end: Option<i64>,
    pub variant_id: Option<String>,
    pub x_pct: Option<f64>,
    pub y_pct: Option<f64>,
    pub selector: Option<String>,
    pub element_label: Option<String>,
    pub viewport: Option<String>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchEventRecord {
    pub id: String,
    pub event_type: String,
    pub task_id: Option<String>,
    pub payload: Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchRoutingFeedback {
    pub id: String,
    pub task_id: Option<String>,
    pub task_title: String,
    pub prompt_snippet: String,
    pub project_id: Option<String>,
    pub project_name: Option<String>,
    pub actual_agent_id: String,
    pub actual_model: String,
    pub actual_tier: Option<String>,
    pub actual_task_class: Option<String>,
    pub expected_agent_id: Option<String>,
    pub expected_model: Option<String>,
    pub expected_tier: Option<String>,
    pub reason: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OrchActivityStep {
    pub phase: String,
    pub summary: String,
    pub status: String, // "done" | "in_progress" | "blocked" | "failed"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OrchActivitySummary {
    pub task_id: String,
    pub headline: String,
    #[serde(default)]
    pub current_focus: Option<String>,
    #[serde(default)]
    pub steps: Vec<OrchActivityStep>,
    pub source: String, // "helium" | "gemini_flash" | "claude_haiku" | "deterministic"
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub cached: bool,
    pub fingerprint: String,
    pub message_count: usize,
    pub tool_call_count: usize,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunTargetSource {
    Worker,
    Project,
    Detected,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResolvedRunTarget {
    pub id: String,
    pub label: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd_rel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub source: RunTargetSource,
    pub trusted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TaskTestRun {
    pub id: String,
    pub task_id: String,
    pub terminal_id: String,
    pub target_id: String,
    pub label: String,
    pub command: String,
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd_rel: Option<String>,
    pub source: RunTargetSource,
    pub status: String,
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_url: Option<String>,
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exited_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskRunTargetsResponse {
    pub task_id: String,
    pub cwd: Option<String>,
    pub targets: Vec<ResolvedRunTarget>,
    pub active_run: Option<TaskTestRun>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct StartTaskTestRunReq {
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub cwd_rel: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub source: Option<RunTargetSource>,
    #[serde(default)]
    pub remember_for_project: bool,
    #[serde(default)]
    pub cols: Option<u16>,
    #[serde(default)]
    pub rows: Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartTaskTestRunResponse {
    pub run: TaskTestRun,
    pub session: crate::workspace::terminal::TerminalSessionInfo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_project: Option<crate::models::Project>,
}

fn default_explainer_scope() -> String {
    "plan".to_string()
}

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
        activity: String,
        tool_call: Option<ToolCallRecord>,
        delta_preview: Option<String>,
    },
    TaskTurnFinished {
        task_id: String,
        title: String,
        summary: String,
        assistant_message: String,
    },
    TaskCompleted {
        task_id: String,
        title: String,
        summary: String,
        artifacts: Vec<OrchArtifact>,
    },
    TaskFailed {
        task_id: String,
        title: String,
        error: String,
    },
    TaskCancelled {
        task_id: String,
        title: String,
    },
    TaskDeleted {
        task_id: String,
        title: String,
        merged: bool,
    },
    DecisionRequested {
        decision: OrchDecision,
        task_title: String,
        artifacts: Vec<OrchArtifact>,
    },
    DecisionUpdated {
        decision: OrchDecision,
        task_title: String,
    },
    DecisionResolved {
        decision: OrchDecision,
        task_title: String,
    },
    ArtifactPublished {
        artifact: OrchArtifact,
        task_title: String,
        /// Lets the UI attach Roger's own publishes to the Reply Card being answered.
        #[serde(default)]
        by_roger: bool,
    },
    ArtifactUpdated {
        artifact: OrchArtifact,
        task_title: String,
        /// Lets the UI attach Roger's own publishes to the Reply Card being answered.
        #[serde(default)]
        by_roger: bool,
    },
    PermissionRequested {
        task_id: String,
        task_title: String,
        permission: PermissionRequestEvent,
    },
    PermissionResolved {
        task_id: String,
        permission_id: String,
        outcome: String,
    },
    ApprovalRequested {
        task_id: String,
        task_title: String,
        approval: ApprovalRequestRecord,
    },
    ApprovalResolved {
        task_id: String,
        approval: ApprovalRequestRecord,
    },
    TaskActivitySummaryUpdated {
        summary: OrchActivitySummary,
    },
    TaskMergeCompleted {
        task_id: String,
        title: String,
        merge: MergeWorktreeResult,
    },
    TaskMergeBlocked {
        task_id: String,
        title: String,
        error: String,
        blocker: Option<MergeBlockerInfo>,
    },
    PlanReplyUpdated {
        reply: OrchPlanReply,
    },
    PlanReplyProgress {
        task_id: String,
        decision_id: String,
        reply_id: String,
        activity: Option<String>,
        preview: String,
    },
    PlanSideChatUpdated {
        side_chat: OrchPlanSideChat,
    },
    ArtifactSideChatUpdated {
        side_chat: OrchArtifactSideChat,
    },
    StandaloneChatUpdated {
        side_chat: Box<OrchStandaloneChat>,
    },
    PlanExplainerStatus {
        task_id: String,
        decision_id: String,
        #[serde(default = "default_explainer_scope")]
        scope: String,
        status: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        artifact_id: Option<String>,
    },
    McpSetupUpdated {
        #[serde(flatten)]
        update: McpSetupUpdate,
    },
    WakeupStatus {
        text: String,
    },
    TaskTestRunUpdated {
        task_id: String,
        run: Option<TaskTestRun>,
    },
}

impl OrchEvent {
    pub fn event_type(&self) -> &'static str {
        match self {
            Self::TaskCreated { .. } => "task_created",
            Self::TaskUpdated { .. } => "task_updated",
            Self::TaskProgress { .. } => "task_progress",
            Self::TaskTurnFinished { .. } => "task_turn_finished",
            Self::TaskCompleted { .. } => "task_completed",
            Self::TaskFailed { .. } => "task_failed",
            Self::TaskCancelled { .. } => "task_cancelled",
            Self::TaskDeleted { .. } => "task_deleted",
            Self::DecisionRequested { .. } => "decision_requested",
            Self::DecisionUpdated { .. } => "decision_updated",
            Self::DecisionResolved { .. } => "decision_resolved",
            Self::ArtifactPublished { .. } => "artifact_published",
            Self::ArtifactUpdated { .. } => "artifact_updated",
            Self::PermissionRequested { .. } => "permission_requested",
            Self::PermissionResolved { .. } => "permission_resolved",
            Self::ApprovalRequested { .. } => "approval_requested",
            Self::ApprovalResolved { .. } => "approval_resolved",
            Self::TaskActivitySummaryUpdated { .. } => "task_activity_summary_updated",
            Self::TaskMergeCompleted { .. } => "task_merge_completed",
            Self::TaskMergeBlocked { .. } => "task_merge_blocked",
            Self::PlanReplyUpdated { .. } => "plan_reply_updated",
            Self::PlanReplyProgress { .. } => "plan_reply_progress",
            Self::PlanSideChatUpdated { .. } => "plan_side_chat_updated",
            Self::ArtifactSideChatUpdated { .. } => "artifact_side_chat_updated",
            Self::StandaloneChatUpdated { .. } => "standalone_chat_updated",
            Self::PlanExplainerStatus { .. } => "plan_explainer_status",
            Self::McpSetupUpdated { .. } => "mcp_setup_updated",
            Self::WakeupStatus { .. } => "wakeup_status",
            Self::TaskTestRunUpdated { .. } => "task_test_run_updated",
        }
    }

    pub fn task_id(&self) -> Option<&str> {
        match self {
            Self::TaskCreated { task } | Self::TaskUpdated { task } => Some(task.id.as_str()),
            Self::TaskProgress { task_id, .. }
            | Self::TaskTurnFinished { task_id, .. }
            | Self::TaskCompleted { task_id, .. }
            | Self::TaskFailed { task_id, .. }
            | Self::TaskCancelled { task_id, .. }
            | Self::TaskDeleted { task_id, .. }
            | Self::PermissionRequested { task_id, .. }
            | Self::PermissionResolved { task_id, .. }
            | Self::ApprovalRequested { task_id, .. }
            | Self::ApprovalResolved { task_id, .. }
            | Self::TaskMergeCompleted { task_id, .. }
            | Self::TaskMergeBlocked { task_id, .. }
            | Self::PlanReplyProgress { task_id, .. }
            | Self::PlanExplainerStatus { task_id, .. }
            | Self::TaskTestRunUpdated { task_id, .. } => Some(task_id.as_str()),
            Self::PlanReplyUpdated { reply } => Some(reply.task_id.as_str()),
            Self::PlanSideChatUpdated { side_chat } => Some(side_chat.task_id.as_str()),
            Self::ArtifactSideChatUpdated { side_chat } => Some(side_chat.task_id.as_str()),
            Self::DecisionRequested { decision, .. }
            | Self::DecisionUpdated { decision, .. }
            | Self::DecisionResolved { decision, .. } => Some(decision.task_id.as_str()),
            Self::ArtifactPublished { artifact, .. }
            | Self::ArtifactUpdated { artifact, .. } => Some(artifact.task_id.as_str()),
            Self::TaskActivitySummaryUpdated { summary } => Some(summary.task_id.as_str()),
            Self::McpSetupUpdated { .. }
            | Self::WakeupStatus { .. }
            | Self::StandaloneChatUpdated { .. } => None,
        }
    }

    pub fn is_ephemeral(&self) -> bool {
        matches!(
            self,
            Self::TaskProgress { .. }
                | Self::TaskActivitySummaryUpdated { .. }
                | Self::PlanReplyUpdated { .. }
                | Self::PlanReplyProgress { .. }
                | Self::PlanSideChatUpdated { .. }
                | Self::ArtifactSideChatUpdated { .. }
                | Self::StandaloneChatUpdated { .. }
                | Self::PlanExplainerStatus { .. }
                | Self::McpSetupUpdated { .. }
                | Self::WakeupStatus { .. }
                | Self::TaskTestRunUpdated { .. }
        )
    }

    pub fn triggers_wakeup(&self) -> bool {
        matches!(
            self,
            Self::TaskCompleted { .. } | Self::TaskTurnFinished { .. } | Self::TaskFailed { .. }
        )
    }
}

pub fn normalize_artifact_kind(raw: &str) -> Result<String, String> {
    match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "spec" => Ok("spec".to_string()),
        "doc" => Ok("doc".to_string()),
        "design" => Ok("design".to_string()),
        "mockup" => Ok("mockup".to_string()),
        "mermaid" => Ok("mermaid".to_string()),
        "script" | "sh" | "shell" | "code" => Ok("script".to_string()),
        "image" => Ok("image".to_string()),
        "video" => Ok("video".to_string()),
        "diff" => Ok("diff".to_string()),
        "review_guide" | "change_guide" => Ok("review_guide".to_string()),
        "test_results" | "test_result" | "tests" | "junit" => Ok("test_results".to_string()),
        "url" => Ok("url".to_string()),
        other => Err(format!(
            "Invalid artifact kind '{other}': must be one of spec, doc, design, mockup, mermaid, script, image, video, diff, review_guide, test_results, url"
        )),
    }
}

/// Agents sometimes publish a Markdown document as `mermaid`; no diagram opens with a
/// heading or code fence, so store those as `doc` instead of failing to render them.
pub fn coerce_markdown_mermaid_kind(kind: String, content: Option<&str>) -> String {
    if kind != "mermaid" {
        return kind;
    }
    let mut lines = content.unwrap_or_default().lines().map(str::trim).peekable();
    while lines.next_if(|l| l.is_empty()).is_some() {}
    if lines.next_if_eq(&"---").is_some() {
        lines.find(|l| *l == "---");
    }
    let first = lines.find(|l| !l.is_empty() && !l.starts_with("%%")).unwrap_or_default();
    let heading = first.trim_start_matches('#');
    let is_heading = heading.len() < first.len() && heading.starts_with(' ');
    if is_heading || first.starts_with("```") {
        "doc".to_string()
    } else {
        kind
    }
}

pub fn normalize_annotation_kind(raw: Option<&str>) -> Result<String, String> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok("text".to_string()),
        Some(v) => match v.to_ascii_lowercase().as_str() {
            "text" => Ok("text".to_string()),
            "pin" => Ok("pin".to_string()),
            other => Err(format!(
                "Invalid annotation kind '{other}': must be 'text' or 'pin'"
            )),
        },
    }
}

pub fn normalize_annotation_status(raw: &str) -> Result<String, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "open" => Ok("open".to_string()),
        "sent" => Ok("sent".to_string()),
        "resolved" => Ok("resolved".to_string()),
        other => Err(format!(
            "Invalid annotation status '{other}': must be 'open', 'sent', or 'resolved'"
        )),
    }
}

pub fn cap_text(raw: &str, max_chars: usize) -> String {
    raw.trim()
        .chars()
        .take(max_chars)
        .collect::<String>()
        .trim()
        .to_string()
}

pub fn compact_single_line(raw: &str, max_chars: usize) -> String {
    let single: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = single.chars().collect();
    if chars.len() <= max_chars {
        single
    } else {
        let mut out: String = chars[..max_chars.saturating_sub(1)].iter().collect();
        out.push('…');
        out
    }
}
