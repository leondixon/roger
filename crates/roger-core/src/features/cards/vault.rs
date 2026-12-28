use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum VaultCardAction {
    Submit,
    Approve,
    Dismiss,
    ToggleReveal,
    ToggleGrantToProject,
}
