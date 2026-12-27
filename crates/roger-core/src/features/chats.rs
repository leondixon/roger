use roger_protocol::{CreateStandaloneChatBody, StreamTarget};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ChatsAction {
    Draft {
        target: StreamTarget,
        text: String,
    },
    CreateStandalone(CreateStandaloneChatBody),
    SetStandaloneOpen(bool),
    SendDiscussion {
        decision_id: String,
        question_id: Option<String>,
    },
    UseStarter {
        target: StreamTarget,
        text: String,
    },
    ToggleDiscussionContext {
        decision_id: String,
        question_id: Option<String>,
    },
    AskClearDiscussion {
        decision_id: String,
        question_id: Option<String>,
    },
    CancelClearDiscussion,
    ClearDiscussion {
        decision_id: String,
        question_id: Option<String>,
    },
    EditOutcome {
        decision_id: String,
        question_id: Option<String>,
        message_id: String,
    },
    CancelOutcomeEdit,
    ApplyOutcome {
        decision_id: String,
        question_id: Option<String>,
        message_id: String,
        apply: OutcomeApply,
    },
    NewStandaloneTab,
    SendStandalone {
        chat_id: String,
        starter: Option<String>,
    },
    StartThread {
        chat_id: String,
    },
    Quote {
        field: String,
        text: String,
        at: Option<(usize, usize)>,
    },
    SideChatOnPassage {
        decision_id: String,
        text: String,
    },
    SideChatFromChat {
        chat_id: String,
        text: String,
    },
    SelectPlanSideChat {
        decision_id: String,
        chat_id: Option<String>,
    },
    SelectArtifactSideChat {
        artifact_id: String,
        chat_id: Option<String>,
    },
    RetryStream {
        target: StreamTarget,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutcomeApply {
    Smart,
    Custom,
    Note,
}
