use roger_protocol::TierChoice;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CardsAction {
    /// The note belongs to this decision alone.
    SetNote {
        decision_id: String,
        text: String,
    },
    /// `None` picks "Other", which is answered in the user's own words.
    PickOption {
        decision_id: String,
        question_id: String,
        option_id: Option<String>,
    },
    SetAnswer {
        decision_id: String,
        question_id: String,
        text: String,
    },
    SetAnswerNote {
        decision_id: String,
        question_id: String,
        text: String,
    },
    AnswerPermission {
        permission_id: String,
        tier: PermissionTier,
        /// The provider's own option when the choice names one.
        option_id: Option<String>,
    },
    AnswerApproval {
        approval_id: String,
        approve: bool,
        edited_payload: Option<Value>,
        reason: Option<String>,
    },
    DismissReply(String),
    /// Builds an approved plan with another model. `None` keeps the thread's own.
    SetBuildModel {
        decision_id: String,
        choice: Option<TierChoice>,
    },
    /// Shows one reply to a plan, or the plan itself.
    OpenPlanReply {
        decision_id: String,
        reply_id: Option<String>,
    },
    DraftPlanReply {
        reply_id: String,
        text: String,
    },
    /// Sends the draft now, or once the reply being written is finished.
    SendPlanReply(String),
}

/// How far an answer to a permission request reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionTier {
    Once,
    Session,
    Always,
    Deny,
}
