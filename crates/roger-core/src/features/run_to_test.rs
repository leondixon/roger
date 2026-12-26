use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RunToTestAction {
    Choose { task_id: String, target_id: String },
    Confirm(String),
    Cancel(String),
    ToggleRemember(String),
    DismissError(String),
    Restart(String),
    Stop(String),
    Dismiss(String),
}
