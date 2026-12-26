use roger_protocol::{SlackChannel, TierChoice};
use serde::{Deserialize, Serialize};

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
    /// Shows every line of what a permission request wants to run, or only the first few.
    TogglePreview(String),
    /// Switches a Slack message between how it will read and its source.
    ShowSlackSource {
        approval_id: String,
        source: bool,
    },
    TogglePayload(String),
    SetRejecting {
        approval_id: String,
        rejecting: bool,
    },
    /// Opens the list of places a Slack message can go.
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
    /// Runs the request once, with whatever the user changed.
    ApproveRequest(String),
    /// Refuses the request, with the reason written under it.
    RejectRequest(String),
    /// Refuses a Slack message and asks the agent to write it again.
    SendBackSlackPost(String),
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

/// A part of an approval request the user can change before approving it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ApprovalField {
    Text,
    Destination,
    Body,
    Status,
    Priority,
    Title,
}
