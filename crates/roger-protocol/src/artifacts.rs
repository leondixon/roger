use crate::common::double_option;
use crate::{Attachment, OrchPlanEdit, ToolCallRecord};
use serde::{Deserialize, Serialize};
use serde_json::Value;

fn default_version() -> i64 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchArtifact {
    pub id: String,
    #[serde(default)]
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

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchArtifactRevision {
    pub id: String,
    #[serde(default)]
    pub artifact_id: String,
    #[serde(default)]
    pub version: i64,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub side_chat_id: Option<String>,
    #[serde(default)]
    pub content_edits: Vec<OrchPlanEdit>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchArtifactAnnotation {
    pub id: String,
    #[serde(default)]
    pub artifact_id: String,
    #[serde(default)]
    pub task_id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub quote: Option<String>,
    #[serde(default)]
    pub heading: Option<String>,
    #[serde(default)]
    pub line_start: Option<i64>,
    #[serde(default)]
    pub line_end: Option<i64>,
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default)]
    pub x_pct: Option<f64>,
    #[serde(default)]
    pub y_pct: Option<f64>,
    #[serde(default)]
    pub selector: Option<String>,
    #[serde(default)]
    pub element_label: Option<String>,
    #[serde(default)]
    pub viewport: Option<String>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchSideChatQuote {
    pub id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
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

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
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
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub applied_at: Option<String>,
    #[serde(default)]
    pub applied_revision_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchArtifactSideChatMessage {
    pub id: String,
    #[serde(default)]
    pub chat_id: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub quotes: Vec<OrchSideChatQuote>,
    #[serde(default)]
    pub thoughts: Vec<String>,
    #[serde(default)]
    pub tool_calls: Vec<ToolCallRecord>,
    #[serde(default)]
    pub thread_proposals: Vec<crate::OrchThreadProposal>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchArtifactSideChat {
    pub id: String,
    #[serde(default)]
    pub artifact_id: String,
    #[serde(default)]
    pub task_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub anchor_kind: String,
    #[serde(default)]
    pub anchor: Option<OrchSideChatQuote>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub model_override: Option<String>,
    #[serde(default)]
    pub draft_content: Option<String>,
    #[serde(default)]
    pub edits: Vec<OrchArtifactSideChatEdit>,
    #[serde(default)]
    pub conflict_note: Option<String>,
    #[serde(default)]
    pub sent_to_thread_at: Option<String>,
    #[serde(default)]
    pub resolved_at: Option<String>,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub messages: Vec<OrchArtifactSideChatMessage>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PlanChangeSectionStatus {
    #[default]
    Added,
    Updated,
    Removed,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PlanChangeKind {
    #[default]
    Added,
    Changed,
    Removed,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchPlanChangePassage {
    #[serde(default)]
    pub kind: PlanChangeKind,
    #[serde(default)]
    pub before: Option<String>,
    #[serde(default)]
    pub after: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchPlanChangeSection {
    #[serde(default)]
    pub section: String,
    #[serde(default)]
    pub previous_section: Option<String>,
    #[serde(default)]
    pub status: PlanChangeSectionStatus,
    #[serde(default)]
    pub passages: Vec<OrchPlanChangePassage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchPlanChangePoint {
    #[serde(default)]
    pub kind: PlanChangeKind,
    #[serde(default)]
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchPlanChangeSummary {
    #[serde(default)]
    pub headline: String,
    #[serde(default)]
    pub points: Vec<OrchPlanChangePoint>,
    #[serde(default)]
    pub omitted_sections: Vec<String>,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub cached: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SummarizePlanChangesBody {
    #[serde(default)]
    pub refresh: bool,
    #[serde(default)]
    pub changes: Vec<OrchPlanChangeSection>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct UpdateArtifactResponse {
    pub artifact: OrchArtifact,
    #[serde(default)]
    pub file_synced: bool,
    #[serde(default)]
    pub file_sync_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ArtifactRevisionsResponse {
    #[serde(default)]
    pub revisions: Vec<OrchArtifactRevision>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ArtifactAnnotationsResponse {
    #[serde(default)]
    pub annotations: Vec<OrchArtifactAnnotation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ArtifactContentResponse {
    pub path: String,
    pub display_path: String,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub disk_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ArtifactSideChatResponse {
    pub side_chat: OrchArtifactSideChat,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ArtifactSideChatsResponse {
    #[serde(default)]
    pub side_chats: Vec<OrchArtifactSideChat>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ApplyArtifactSideChatResponse {
    pub artifact: OrchArtifact,
    pub side_chat: OrchArtifactSideChat,
    #[serde(default)]
    pub revision: Option<OrchArtifactRevision>,
    #[serde(default)]
    pub rebased_side_chats: Vec<OrchArtifactSideChat>,
    #[serde(default)]
    pub file_synced: bool,
    #[serde(default)]
    pub file_sync_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SendSideChatToThreadResponse {
    pub side_chat: OrchArtifactSideChat,
    pub prompt: String,
    pub task_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct UpdateArtifactBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_to_file: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct CreateAnnotationBody {
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_start: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_end: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct UpdateAnnotationBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<Vec<Attachment>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct CreateArtifactSideChatBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<OrchSideChatQuote>,
}

/// why: `model_override: None` clears the override.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct PatchSideChatModelBody {
    pub model_override: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ApplyArtifactSideChatBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_id: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep_open: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct StreamSideChatBody {
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quotes: Vec<OrchSideChatQuote>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub model_override: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub retry: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct RunArtifactTerminalBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip_helium: Option<bool>,
}
