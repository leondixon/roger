use roger_protocol::{SlackChannel, TierChoice};
use serde::{Deserialize, Serialize};

mod results;
pub use results::ResultsAction;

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
    TogglePreview(String),
    ShowSlackSource {
        approval_id: String,
        source: bool,
    },
    TogglePayload(String),
    SetRejecting {
        approval_id: String,
        rejecting: bool,
    },
    OpenDestinations {
        approval_id: String,
        popover: String,
        anchor: String,
    },
    PickDestination {
        approval_id: String,
        popover: String,
        channel: Box<SlackChannel>,
    },
    SetApprovalChoice {
        approval_id: String,
        field: ApprovalField,
        value: String,
    },
    RevertApprovalField {
        approval_id: String,
        field: ApprovalField,
    },
    ApproveRequest(String),
    RejectRequest(String),
    SendBackSlackPost(String),
    ShowSideChat {
        decision_id: String,
        chat_id: Option<String>,
    },
    SendSideChat {
        decision_id: String,
        chat_id: String,
    },
    StopSideChat(String),
    MergeSideChats(String),
    CancelUnmergedApprove,
    OpenDeckCard(usize),
    ToggleTicketContext(String),
    TogglePlanChanges(String),
    TogglePlanCompare(String),
    TogglePlanSummary(String),
    SelectPlanSection {
        decision_id: String,
        section_id: String,
    },
    TogglePlanSections(String),
    SubmitNote,
    DismissReply(String),
    SendReply(String),
    ContinueReplyInChat(String),
    UpdatePlan(String),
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
    Results(ResultsAction),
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ApprovalField {
    Text,
    Destination,
    Body,
    Status,
    Priority,
    Title,
}
