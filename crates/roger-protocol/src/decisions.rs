use crate::common::default_true;
use crate::{Attachment, OrchArtifact, ToolCallRecord};
use serde::{Deserialize, Serialize};

fn default_decision_kind() -> String {
    "decision".to_string()
}

pub(crate) fn default_pending() -> String {
    "pending".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchDecisionOption {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub recommended: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchDecisionQuestion {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub section_heading: Option<String>,
    #[serde(default)]
    pub options: Vec<OrchDecisionOption>,
    #[serde(default = "default_true")]
    pub allow_custom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchDecision {
    pub id: String,
    #[serde(default)]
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

impl OrchDecision {
    /// why: raised by syncing and not by the thread's agent, so it is open whatever the thread is doing.
    pub fn is_version_choice(&self) -> bool {
        self.kind == "versions"
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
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
    pub attachments: Vec<Attachment>,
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
pub struct OrchPlanQuote {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub section_heading: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchPlanEdit {
    #[serde(default)]
    pub section_heading: Option<String>,
    #[serde(default)]
    pub before: String,
    #[serde(default)]
    pub after: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchPlanChange {
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub edits: Vec<OrchPlanEdit>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchPlanReply {
    pub id: String,
    #[serde(default)]
    pub decision_id: String,
    #[serde(default)]
    pub task_id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub quotes: Vec<OrchPlanQuote>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub working: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub proposed_change: Option<OrchPlanChange>,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub messages: Vec<OrchDecisionChatMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchPlanQuestionUpdate {
    #[serde(default)]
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

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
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
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct OrchPlanSideChat {
    pub id: String,
    #[serde(default)]
    pub decision_id: String,
    #[serde(default)]
    pub task_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub highlight_text: String,
    #[serde(default)]
    pub section_heading: Option<String>,
    #[serde(default)]
    pub question_id: Option<String>,
    #[serde(default)]
    pub quotes: Vec<OrchPlanQuote>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub working: bool,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub settled: bool,
    #[serde(default)]
    pub applied_live: bool,
    #[serde(default)]
    pub base_spec_snapshot: Option<String>,
    #[serde(default)]
    pub model_override: Option<String>,
    #[serde(default)]
    pub draft_spec_markdown: Option<String>,
    #[serde(default)]
    pub draft_questions: Option<Vec<OrchDecisionQuestion>>,
    #[serde(default)]
    pub edits: Vec<OrchPlanSideChatEdit>,
    #[serde(default)]
    pub conflict_note: Option<String>,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub messages: Vec<OrchDecisionChatMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct PlanReplyResponse {
    pub reply: OrchPlanReply,
    #[serde(default)]
    pub update_started: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct PlanRepliesResponse {
    #[serde(default)]
    pub replies: Vec<OrchPlanReply>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct DecisionChatResponse {
    pub decision_id: String,
    #[serde(default)]
    pub messages: Vec<OrchDecisionChatMessage>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct PlanSideChatResponse {
    pub side_chat: OrchPlanSideChat,
    #[serde(default)]
    pub artifact: Option<OrchArtifact>,
    #[serde(default)]
    pub decision: Option<OrchDecision>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct PlanSideChatsResponse {
    #[serde(default)]
    pub side_chats: Vec<OrchPlanSideChat>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct MergePlanSideChatResponse {
    pub side_chat: OrchPlanSideChat,
    #[serde(default)]
    pub artifact: Option<OrchArtifact>,
    pub decision: OrchDecision,
    #[serde(default)]
    pub rebased_side_chats: Vec<OrchPlanSideChat>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ExplainerRequestResponse {
    #[serde(default)]
    pub ok: bool,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ResolveDecisionBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub option_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ContinueResultsBody {
    pub picked_ids: Vec<String>,
    pub note: String,
    pub attachments: Vec<Attachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SendDecisionChatBody {
    pub content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_option_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchored_section_heading: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchored_section_body: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub retry: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct CreatePlanRepliesBody {
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quotes: Vec<OrchPlanQuote>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct PlanReplyMessageBody {
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct CreatePlanSideChatBody {
    pub highlight_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_heading: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct CreatePlanRefinementsBody {
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quotes: Vec<OrchPlanQuote>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_heading: Option<String>,
    #[serde(default)]
    pub auto_split: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct SendPlanSideChatMessageBody {
    pub content: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_override: Option<String>,
}
