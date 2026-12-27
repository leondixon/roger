use crate::OrchTask;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LinearComment {
    pub id: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LinearViewer {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub email: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LinearIssue {
    pub id: String,
    #[serde(default)]
    pub identifier: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub priority: String,
    #[serde(default)]
    pub assignee: String,
    #[serde(default)]
    pub assignee_id: Option<String>,
    #[serde(default)]
    pub assignee_email: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub comments: Vec<LinearComment>,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub status_type: Option<String>,
    #[serde(default)]
    pub status_color: Option<String>,
    #[serde(default)]
    pub relations: Vec<LinearIssueRelation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LinearIssueState {
    #[serde(default)]
    pub name: String,
    #[serde(rename = "type", default)]
    pub state_type: String,
    #[serde(default)]
    pub position: f64,
    #[serde(default)]
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LinearIssueRelation {
    pub id: String,
    #[serde(default)]
    pub relation_type: String,
    #[serde(default)]
    pub issue_id: String,
    #[serde(default)]
    pub issue_identifier: String,
    #[serde(default)]
    pub issue_title: String,
    #[serde(default)]
    pub issue_state_name: String,
    #[serde(default)]
    pub issue_state_type: String,
    #[serde(default)]
    pub inverse: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LinearIssueParentRef {
    pub id: String,
    #[serde(default)]
    pub identifier: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub state_name: String,
    #[serde(default)]
    pub state_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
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
    #[serde(default)]
    pub relations: Vec<LinearIssueRelation>,
    #[serde(default)]
    pub parent: Option<LinearIssueParentRef>,
    #[serde(default)]
    pub children: Vec<LinearIssueParentRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LinearIssueAssignee {
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LinearIssueProject {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub initiatives: Vec<LinearIssueRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LinearIssueRef {
    pub id: String,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LinearWorkspace {
    #[serde(default)]
    pub url_key: String,
    #[serde(default)]
    pub team_keys: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LinearAssignedIssues {
    #[serde(default)]
    pub issues: Vec<LinearAssignedIssue>,
    #[serde(default)]
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LinearErrorCode {
    NotConfigured,
    Auth,
    RateLimited,
    #[default]
    Upstream,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LinearError {
    #[serde(rename = "error", default)]
    pub message: String,
    #[serde(default)]
    pub code: LinearErrorCode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LinearIssueScope {
    #[default]
    Me,
    All,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LinearIssueResponse {
    pub issue: LinearIssue,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LinearIssuesResponse {
    #[serde(default)]
    pub issues: Vec<LinearIssue>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LinearCommentBody {
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LinearUpdateBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LinearCommentResponse {
    #[serde(default)]
    pub approved: bool,
    #[serde(default)]
    pub edited: bool,
    pub issue_id: String,
    pub comment: LinearComment,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct LinearUpdateResponse {
    #[serde(default)]
    pub approved: bool,
    #[serde(default)]
    pub edited: bool,
    pub issue: LinearIssue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SlackConversationKind {
    Channel,
    PrivateChannel,
    Dm,
    GroupDm,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SlackTokenKind {
    #[default]
    User,
    Bot,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SlackChannel {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub topic: String,
    #[serde(default)]
    pub member_count: usize,
    #[serde(default)]
    pub kind: SlackConversationKind,
    #[serde(default)]
    pub user_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SlackMessage {
    #[serde(default)]
    pub ts: String,
    #[serde(default)]
    pub channel: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub is_app: bool,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub thread_ts: Option<String>,
    #[serde(default)]
    pub reply_count: usize,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SlackThreadMessage {
    #[serde(flatten)]
    pub message: SlackMessage,
    #[serde(default)]
    pub is_self: bool,
    #[serde(default)]
    pub has_files: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SlackAccount {
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub team: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SlackStatus {
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub token_kind: Option<SlackTokenKind>,
    #[serde(default)]
    pub account: Option<SlackAccount>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SlackThread {
    pub id: String,
    #[serde(default)]
    pub channel_id: String,
    #[serde(default)]
    pub channel_label: String,
    #[serde(default)]
    pub channel_kind: SlackConversationKind,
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
    pub last_read_ts: Option<String>,
    #[serde(default)]
    pub last_added_ts: Option<String>,
    #[serde(default)]
    pub last_reply_at: Option<String>,
    #[serde(default)]
    pub unread_count: usize,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SlackChannelsResponse {
    #[serde(default)]
    pub channels: Vec<SlackChannel>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SlackHistoryResponse {
    pub channel: String,
    #[serde(default)]
    pub messages: Vec<SlackMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SlackThreadsResponse {
    #[serde(default)]
    pub threads: Vec<SlackThread>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SlackThreadResponse {
    pub thread: SlackThread,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SlackConversationResponse {
    pub thread: SlackThread,
    #[serde(default)]
    pub messages: Vec<SlackThreadMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SlackReplyResponse {
    pub thread: SlackThread,
    pub message: SlackThreadMessage,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SlackPostBody {
    pub channel: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_ts: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SlackPostResponse {
    #[serde(default)]
    pub approved: bool,
    #[serde(default)]
    pub edited: bool,
    pub channel: String,
    pub message: SlackMessage,
    #[serde(default)]
    pub channel_changed: bool,
    #[serde(default)]
    pub sent_to: Option<String>,
    #[serde(default)]
    pub tracking_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ExternalServiceStatus {
    #[serde(default)]
    pub configured: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct BrowserServiceStatus {
    #[serde(default)]
    pub playwright_available: bool,
    #[serde(default)]
    pub installing: bool,
    #[serde(default)]
    pub binary_path: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ExternalIntegrationsStatus {
    #[serde(default)]
    pub linear: ExternalServiceStatus,
    #[serde(default)]
    pub slack: SlackStatus,
    #[serde(default)]
    pub browser: BrowserServiceStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TicketReadiness {
    #[default]
    Ready,
    Staged,
    BlockedInLinear,
    Held,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct TicketWaveCandidate {
    #[serde(default)]
    pub identifier: String,
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub priority: i64,
    #[serde(default)]
    pub priority_label: String,
    #[serde(default)]
    pub state_name: String,
    #[serde(default)]
    pub state_type: String,
    #[serde(default)]
    pub team_key: String,
    #[serde(default)]
    pub project_name: Option<String>,
    #[serde(default)]
    pub target_project_id: Option<String>,
    #[serde(default)]
    pub target_project_name: Option<String>,
    #[serde(default)]
    pub wave: usize,
    #[serde(default)]
    pub readiness: TicketReadiness,
    #[serde(default)]
    pub unblock_count: usize,
    #[serde(default)]
    pub blocked_by_keys: Vec<String>,
    #[serde(default)]
    pub blocks_keys: Vec<String>,
    #[serde(default)]
    pub related_keys: Vec<String>,
    #[serde(default)]
    pub related_cluster_id: Option<String>,
    #[serde(default)]
    pub cycle_warning: bool,
    #[serde(default)]
    pub active_thread_ids: Vec<String>,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct TicketWaveResponse {
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub autopilot: bool,
    #[serde(default)]
    pub fetched_at: Option<String>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub candidates: Vec<TicketWaveCandidate>,
    #[serde(default)]
    pub error: Option<String>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct TicketBatchSpawnItem {
    #[serde(default)]
    pub identifier: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub allow_multiple: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_node_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct TicketBatchSpawnRequest {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<TicketBatchSpawnItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serialize_related: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct TicketBatchSpawnedTask {
    #[serde(default)]
    pub identifier: String,
    #[serde(default)]
    pub task: OrchTask,
    #[serde(default)]
    pub blocked_by_keys: Vec<String>,
    #[serde(default)]
    pub queued_for_compute: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct TicketBatchSkippedItem {
    #[serde(default)]
    pub identifier: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct TicketBatchSpawnResponse {
    #[serde(default)]
    pub spawned: Vec<TicketBatchSpawnedTask>,
    #[serde(default)]
    pub skipped: Vec<TicketBatchSkippedItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StatusRefTone {
    Live,
    Warn,
    Done,
    Fail,
    #[default]
    Muted,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StatusRefKind {
    #[default]
    Thread,
    Linear,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StatusRefFound {
    Live,
    Discarded,
    Unavailable,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct StatusRefItem {
    #[serde(rename = "ref", default)]
    pub reference: String,
    #[serde(default)]
    pub kind: StatusRefKind,
    #[serde(default)]
    pub found: StatusRefFound,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub tone: StatusRefTone,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default)]
    pub issue: Option<LinearIssue>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct StatusRefsResponse {
    #[serde(default)]
    pub items: Vec<StatusRefItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct BrowserScreenshot {
    pub id: String,
    #[serde(default)]
    pub chat_id: Option<String>,
    #[serde(default)]
    pub page_url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub created_at: String,
}
