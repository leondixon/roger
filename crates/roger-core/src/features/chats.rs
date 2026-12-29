use roger_protocol::{CreateStandaloneChatBody, RoutingSlot, StreamTarget, TerminalTarget};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ChatPane {
    #[default]
    Chat,
    Terminal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ChatsAction {
    ShowPane(ChatPane),
    NewTerminal(TerminalTarget),
    SelectTerminal(String),
    CloseTerminal(String),
    StartTerminalRename(String),
    CommitTerminalRename,
    CancelTerminalRename,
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
    ToggleArchivedChats,
    ToggleChatRail,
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
        #[serde(default)]
        region: Option<String>,
    },
    JumpToQuote {
        quote: String,
        #[serde(default)]
        region: Option<String>,
        #[serde(default)]
        decision_id: Option<String>,
        #[serde(default)]
        artifact_id: Option<String>,
        #[serde(default)]
        heading: Option<String>,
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
    EditThreadProposal {
        proposal_id: String,
    },
    CancelThreadProposalEdit,
    SetThreadProposalProject {
        proposal_id: String,
        project_id: Option<String>,
    },
    SetThreadProposalWorkType {
        proposal_id: String,
        work_type: String,
    },
    SetThreadProposalSlot {
        proposal_id: String,
        routing_slot: Option<RoutingSlot>,
    },
    RemoveThreadProposalBlocker {
        proposal_id: String,
        blocker_id: String,
    },
    SetThreadProposalNode {
        proposal_id: String,
        node_id: Option<String>,
    },
    SaveThreadProposal {
        proposal_id: String,
        start: bool,
    },
    StartThreadProposal {
        proposal_id: String,
    },
    DismissThreadProposal {
        proposal_id: String,
        dismissed: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OutcomeApply {
    Smart,
    Custom,
    Note,
}
