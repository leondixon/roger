use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ScriptsAction {
    Run {
        artifact_id: String,
        reuse_folder: bool,
    },
    ShowTerminal(bool),
    Stop,
    Close,
    CopyContent(String),
    CopyCommand(String),
}
