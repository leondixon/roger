use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct GitDiffFile {
    #[serde(default)]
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

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReviewTier {
    #[default]
    LowPriority,
    Skim,
    MustReview,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    #[default]
    Low,
    Typical,
    High,
    VeryHigh,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReversibilityLevel {
    #[default]
    TwoWay,
    Costly,
    OneWay,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FileCategory {
    #[default]
    Implementation,
    SchemaMigration,
    ApiContract,
    SecurityAuth,
    InfraConfig,
    Ui,
    Test,
    Documentation,
    Lockfile,
    Generated,
    Formatting,
    Rename,
    Asset,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ReviewLevel {
    #[default]
    Low,
    Medium,
    High,
    Critical,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum HunkVerdict {
    #[default]
    Review,
    Skim,
    Mechanical,
    Unranked,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RankingState {
    #[default]
    Ranked,
    Pending,
    Failed,
    RulesOnly,
    NotGenerated,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ChangeGuideStats {
    #[serde(default)]
    pub reviewable_additions: usize,
    #[serde(default)]
    pub reviewable_deletions: usize,
    #[serde(default)]
    pub total_additions: usize,
    #[serde(default)]
    pub total_deletions: usize,
    #[serde(default)]
    pub must_review_files: usize,
    #[serde(default)]
    pub skim_files: usize,
    #[serde(default)]
    pub low_priority_files: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ChangeGuideFile {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub tier: ReviewTier,
    #[serde(default)]
    pub category: FileCategory,
    #[serde(default)]
    pub risk: RiskLevel,
    #[serde(default)]
    pub reversibility: ReversibilityLevel,
    #[serde(default)]
    pub additions: usize,
    #[serde(default)]
    pub deletions: usize,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub signals: Vec<String>,
    #[serde(default)]
    pub default_collapsed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ChangeGuideChapter {
    pub id: String,
    #[serde(default)]
    pub index: usize,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub tier: ReviewTier,
    #[serde(default)]
    pub risk: RiskLevel,
    #[serde(default)]
    pub reversibility: ReversibilityLevel,
    #[serde(default)]
    pub narrative: String,
    #[serde(default)]
    pub why_review: String,
    #[serde(default)]
    pub intent_mismatch: Option<String>,
    #[serde(default)]
    pub files: Vec<ChangeGuideFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ChangeGuideLowPriority {
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub files: Vec<ChangeGuideFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ReviewHunk {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub old_start: usize,
    #[serde(default)]
    pub new_start: usize,
    #[serde(default)]
    pub additions: usize,
    #[serde(default)]
    pub deletions: usize,
    #[serde(default)]
    pub level: ReviewLevel,
    #[serde(default)]
    pub verdict: HunkVerdict,
    #[serde(default)]
    pub area: String,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub rule: Option<String>,
    #[serde(default)]
    pub off_task: Option<String>,
    #[serde(default)]
    pub patch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ReviewStory {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub level: ReviewLevel,
    #[serde(default)]
    pub hunk_keys: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct HunkReview {
    #[serde(default)]
    pub state: RankingState,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub guide_found: bool,
    #[serde(default)]
    pub guide_warnings: Vec<String>,
    #[serde(default)]
    pub hunks: Vec<ReviewHunk>,
    #[serde(default)]
    pub stories: Vec<ReviewStory>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ChangeGuideResponse {
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub requested_scope: String,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub base_ref: Option<String>,
    #[serde(default)]
    pub diff_fingerprint: String,
    #[serde(default)]
    pub generated_at: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub overall_risk: RiskLevel,
    #[serde(default)]
    pub overall_reversibility: ReversibilityLevel,
    #[serde(default)]
    pub stats: ChangeGuideStats,
    #[serde(default)]
    pub chapters: Vec<ChangeGuideChapter>,
    #[serde(default)]
    pub low_priority: ChangeGuideLowPriority,
    #[serde(default)]
    pub reviewed_files: Vec<String>,
    #[serde(default)]
    pub raw_diff: String,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub changed_files: Vec<GitDiffFile>,
    #[serde(default)]
    pub review: HunkReview,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct TaskFileResponse {
    pub path: String,
    pub display_path: String,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub truncated: bool,
}
