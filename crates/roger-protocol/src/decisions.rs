use crate::common::default_true;
use crate::{Attachment, OrchArtifact, RoutingPick, ToolCallRecord};
use serde::{Deserialize, Serialize};

fn default_decision_kind() -> String {
    "decision".to_string()
}

pub(crate) fn default_pending() -> String {
    "pending".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionTerminalAction {
    pub command: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing: Option<RoutingPick>,
}

impl OrchDecisionOption {
    pub fn terminal_action(&self) -> Option<DecisionTerminalAction> {
        if let Some(explicit) = self
            .terminal_command
            .as_deref()
            .and_then(sanitize_terminal_command)
        {
            return Some(DecisionTerminalAction {
                command: Some(explicit),
            });
        }

        let label_lower = self.label.to_ascii_lowercase();
        if label_lower.contains("no terminal")
            || label_lower.contains("without terminal")
            || label_lower.contains("without a terminal")
            || label_lower.contains("don't open a terminal")
            || label_lower.contains("do not open a terminal")
        {
            return None;
        }

        let mentions_terminal = contains_word(&label_lower, "terminal");
        let starts_run = label_lower.starts_with("run ")
            || label_lower.starts_with("execute ")
            || label_lower.contains("run `")
            || label_lower.contains("execute `");
        let mentions_interactive = label_lower.contains("interactive")
            || label_lower.contains("cli login")
            || label_lower.contains("cli auth");

        let allow_single_token = mentions_terminal || starts_run;
        let cmd_from_label = extract_backtick_command(&self.label, allow_single_token);
        let cmd_from_desc = self
            .description
            .as_deref()
            .and_then(|desc| extract_backtick_command(desc, false));

        if mentions_terminal {
            return Some(DecisionTerminalAction {
                command: cmd_from_label.or(cmd_from_desc),
            });
        }
        if starts_run {
            if let Some(cmd) = cmd_from_label {
                return Some(DecisionTerminalAction { command: Some(cmd) });
            }
        }
        if mentions_interactive {
            if let Some(cmd) = cmd_from_label.or(cmd_from_desc) {
                return Some(DecisionTerminalAction { command: Some(cmd) });
            }
        }
        None
    }
}

fn contains_word(haystack: &str, word: &str) -> bool {
    let bytes = haystack.as_bytes();
    let wlen = word.len();
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(word) {
        let abs = start + pos;
        let before_ok = abs == 0 || !bytes[abs - 1].is_ascii_alphanumeric();
        let after_idx = abs + wlen;
        let after_ok = after_idx >= bytes.len() || !bytes[after_idx].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return true;
        }
        start = abs + wlen;
    }
    false
}

fn sanitize_terminal_command(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 200 {
        return None;
    }
    if trimmed.chars().any(|ch| {
        ch.is_control()
            || matches!(
                ch,
                '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
            )
    }) {
        return None;
    }
    Some(trimmed.to_string())
}

fn extract_backtick_command(text: &str, allow_single_token: bool) -> Option<String> {
    let mut rest = text;
    while let Some(open) = rest.find('`') {
        rest = &rest[open + 1..];
        let close = rest.find('`')?;
        let candidate = &rest[..close];
        rest = &rest[close + 1..];
        if let Some(cmd) = sanitize_terminal_command(candidate) {
            if looks_like_command(&cmd, allow_single_token) {
                return Some(cmd);
            }
        }
    }
    None
}

fn looks_like_command(cmd: &str, allow_single_token: bool) -> bool {
    if cmd.starts_with("http://") || cmd.starts_with("https://") {
        return false;
    }
    if cmd
        .chars()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
    {
        return false;
    }
    let Some(first) = cmd.split_whitespace().next() else {
        return false;
    };
    if first.starts_with('-') {
        return false;
    }
    if !first
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '@' | ':'))
    {
        return false;
    }
    if cmd.contains(char::is_whitespace) {
        return true;
    }
    if !allow_single_token {
        return false;
    }
    if cmd.starts_with("./") {
        return true;
    }
    !cmd.contains('/') && !cmd.contains('.')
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

pub const LOOP_STOP_DECISION_PREFIX: &str = "Loop stopped";
pub const MACHINE_ROUTING_WORK_KEY_PREFIX: &str = "machine-routing-stack/";
pub const FALLBACK_NODE_OPTION_PREFIX: &str = "fallback_node:";
pub const WAIT_FOR_NODE_OPTION_ID: &str = "wait_for_node";
pub const EVOLUTION_WORK_KEY_PREFIX: &str = "work-type-evolve/";
pub const SAFEGUARD_SWITCH_OPTION_ID: &str = "safeguard_switch";
pub const SAFEGUARD_REWRITE_OPTION_ID: &str = "safeguard_rewrite";
pub const SAFEGUARD_STOP_OPTION_ID: &str = "safeguard_stop";

impl OrchDecision {
    pub fn is_safeguard_block(&self) -> bool {
        self.options.iter().any(|option| {
            matches!(
                option.id.as_str(),
                SAFEGUARD_SWITCH_OPTION_ID
                    | SAFEGUARD_REWRITE_OPTION_ID
                    | SAFEGUARD_STOP_OPTION_ID
            )
        })
    }
    /// why: raised by syncing and not by the thread's agent, so it is open whatever the thread is doing.
    pub fn is_version_choice(&self) -> bool {
        self.kind == "versions"
    }

    pub fn is_loop_stop(&self) -> bool {
        let offers = |id: &str| self.options.iter().any(|option| option.id == id);
        self.title.starts_with(LOOP_STOP_DECISION_PREFIX)
            || (offers("extend_5") && offers("retry_once") && offers("finish"))
    }

    pub fn picks_machine(&self, work_key: Option<&str>) -> bool {
        work_key.is_some_and(|key| key.starts_with(MACHINE_ROUTING_WORK_KEY_PREFIX))
            || self.options.iter().any(|option| {
                option.id.starts_with(FALLBACK_NODE_OPTION_PREFIX)
                    || option.id == WAIT_FOR_NODE_OPTION_ID
            })
    }

    pub fn takes_routing(&self, work_key: Option<&str>) -> bool {
        matches!(self.kind.as_str(), "decision" | "plan")
            && !self.is_loop_stop()
            && !self.picks_machine(work_key)
            && !work_key.is_some_and(|key| key.starts_with(EVOLUTION_WORK_KEY_PREFIX))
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing: Option<RoutingPick>,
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
