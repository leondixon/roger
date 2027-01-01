use serde::{Deserialize, Serialize};

pub const MERGE_PRIORITY_NORMAL: i32 = 0;
pub const MERGE_PRIORITY_MAIN_FIX: i32 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MergeStrategy {
    #[default]
    Default,
    StashAndMerge,
    CommitWipAndMerge,
    RebaseInThread,
    RetryPush,
    FixChecks,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MergeBlockerCode {
    #[default]
    DirtyPrimary,
    MergeConflict,
    RepoInProgress,
    CheckoutFailed,
    WorktreeMissing,
    TaskRunning,
    RemoteDiverged,
    ResolutionIncomplete,
    ChecksFailed,
    ChecksUnavailable,
    BaseBranchBroken,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct MergeBlockerFile {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct MergeBlockerInfo {
    #[serde(default)]
    pub code: MergeBlockerCode,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub primary_branch: Option<String>,
    #[serde(default)]
    pub base_branch: Option<String>,
    #[serde(default)]
    pub source_branch: Option<String>,
    #[serde(default)]
    pub in_progress_op: Option<String>,
    #[serde(default)]
    pub files: Vec<MergeBlockerFile>,
    #[serde(default)]
    pub total_files: usize,
    #[serde(default)]
    pub suggested_strategies: Vec<MergeStrategy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<MergeCheck>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MergeCheckState {
    #[default]
    Running,
    Passed,
    Failed,
    Unavailable,
    Overridden,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct MergeCheck {
    #[serde(default)]
    pub state: MergeCheckState,
    #[serde(default)]
    pub head_sha: String,
    #[serde(default)]
    pub base_sha: String,
    #[serde(default)]
    pub crates: Vec<String>,
    #[serde(default)]
    pub failed_tests: Vec<String>,
    #[serde(default)]
    pub failed_total: usize,
    #[serde(default)]
    pub output_tail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing_tool: Option<crate::MissingTool>,
    #[serde(default)]
    pub fix_attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix_task_id: Option<String>,
    #[serde(default)]
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchTaskMergeResult {
    #[serde(default)]
    pub merged: bool,
    #[serde(default)]
    pub noop: bool,
    #[serde(default)]
    pub base_branch: String,
    #[serde(default)]
    pub source_branch: String,
    #[serde(default)]
    pub merge_commit: Option<String>,
    #[serde(default)]
    pub auto_committed: bool,
    #[serde(default)]
    pub cleaned_worktree: bool,
    #[serde(default)]
    pub worktree_kept: Option<String>,
    #[serde(default)]
    pub strategy_used: Option<String>,
    #[serde(default)]
    pub stashed_primary: bool,
    #[serde(default)]
    pub stash_restored: bool,
    #[serde(default)]
    pub stash_ref: Option<String>,
    #[serde(default)]
    pub wip_commit: Option<String>,
    #[serde(default)]
    pub warning: Option<String>,
    #[serde(default)]
    pub synced_from_origin: bool,
    #[serde(default)]
    pub pushed_to_origin: bool,
    #[serde(default)]
    pub remote_name: Option<String>,
    #[serde(default)]
    pub push_error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AfterResolve {
    #[default]
    Merge,
    Review,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ConflictResolution {
    #[serde(default)]
    pub mode: AfterResolve,
    #[serde(default)]
    pub base_branch: String,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default)]
    pub handed_over: bool,
    #[serde(default)]
    pub original_summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct MergeTaskBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strategy: Option<MergeStrategy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_resolve: Option<AfterResolve>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wip_commit_message: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflict_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ship_now: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub override_checks: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct AcceptTaskBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_unmerged: Option<bool>,
}
