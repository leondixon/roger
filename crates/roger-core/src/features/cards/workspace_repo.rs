use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkspaceRepoCardAction {
    Dismiss,
    Confirm,
    PickWorkspace(String),
}
