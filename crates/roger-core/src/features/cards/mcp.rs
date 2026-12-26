use roger_protocol::McpSetupStep;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum McpEditing {
    Repos,
    Agents,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum McpCardAction {
    Dismiss,
    Select {
        candidate_id: String,
        option_id: Option<String>,
    },
    EditAddress,
    CancelAddress,
    UseAddress,
    ShowOthers,
    Allow {
        target: String,
    },
    UseKey(bool),
    SignIn,
    OpenAgain,
    Connect,
    Retest,
    Back(McpSetupStep),
    AddAnyway(bool),
    ToggleRepo(String),
    ToggleAllRepos,
    ToggleAgent(String),
    ToggleTools,
    Finish,
    Change(McpEditing),
    CancelChange,
    SaveAccess,
    SignOut,
    AskRemove,
    KeepServer,
    Remove,
}
