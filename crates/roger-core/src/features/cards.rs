use roger_protocol::{AfterInstall, RoutingPick, SlackChannel, TerminalTarget, ToolId};
use serde::{Deserialize, Serialize};

mod hold;
mod machine_run;
mod mcp;
mod results;
mod terminal;
mod vault;
mod worker_pair;
mod workspace_repo;
pub use hold::HoldAction;
pub use machine_run::MachineRunAction;
pub use mcp::{McpCardAction, McpEditing};
pub use results::ResultsAction;
pub use terminal::TerminalCardAction;
pub use vault::VaultCardAction;
pub use worker_pair::WorkerPairCardAction;
pub use workspace_repo::WorkspaceRepoCardAction;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SidePlanView {
    #[default]
    Chat,
    Draft,
    Base,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum InlinePlanViewMode {
    #[default]
    Diff,
    Clean,
    Base,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CardRouting {
    KeepCurrent,
    Pick(RoutingPick),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CardsAction {
    EditPlan(String),
    TogglePlanPreview,
    CancelPlanEdit,
    ShowSidePlan {
        chat_id: String,
        view: SidePlanView,
    },
    SetInlinePlanView {
        decision_id: String,
        mode: InlinePlanViewMode,
    },
    ToggleInlineDiffBlock {
        key: String,
    },
    SendQuestionRefinement {
        decision_id: String,
        question_id: String,
    },
    OpenQuestionSideChat {
        decision_id: String,
        question_id: String,
    },
    RestoreSettledRefinements(String),
    SetNote {
        decision_id: String,
        text: String,
    },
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
    UseSideChatStarter {
        decision_id: String,
        chat_id: String,
        prompt: String,
    },
    StopSideChat(String),
    MergeSideChats(String),
    CancelUnmergedApprove,
    AskClose(String),
    KeepOpen,
    OpenDeckCard(usize),
    ToggleTicketContext(String),
    OpenCatchUp(String),
    CloseCatchUp(String),
    RefreshCatchUp(String),
    ViewInPlan {
        decision_id: String,
        heading: Option<String>,
    },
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
    Hold(HoldAction),
    Mcp {
        setup_id: String,
        action: McpCardAction,
    },
    WorkerPair {
        card_id: String,
        action: WorkerPairCardAction,
    },
    WorkspaceRepo {
        card_id: String,
        action: WorkspaceRepoCardAction,
    },
    MachineRun {
        task_id: String,
        action: MachineRunAction,
    },
    TerminalCard {
        card_id: String,
        action: TerminalCardAction,
    },
    OpenTerminalForTarget(TerminalTarget),
    InstallTool {
        machine: String,
        tool: ToolId,
        sign_in_only: bool,
        then: Option<AfterInstall>,
    },
    ShowActionTerminal(String),
    CloseActionPanel(String),
    OpenDecisionOptionTerminal {
        decision_id: String,
        option_id: String,
    },
    Vault {
        card_id: String,
        action: VaultCardAction,
    },
    UpdatePlan(String),
    SetRouting {
        decision_id: String,
        routing: Option<CardRouting>,
    },
    OpenPlanReply {
        decision_id: String,
        reply_id: Option<String>,
    },
    DraftPlanReply {
        reply_id: String,
        text: String,
    },
    SendPlanReply(String),
    Results(ResultsAction),
}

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
