use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TerminalCardAction {
    Start,
    End,
    Done,
    Dismiss,
    ToggleHandOver,
    SubmitHandOver,
}
