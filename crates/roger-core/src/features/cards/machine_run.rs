use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MachineRunAction {
    Toggle(String),
    Start,
    Cancel,
    RunOn(String),
    ConfirmClose(bool),
    Close,
}
