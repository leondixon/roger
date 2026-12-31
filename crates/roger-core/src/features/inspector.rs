use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum InspectorAction {
    Reload(String),
    OpenFile {
        task_id: Option<String>,
        #[serde(default)]
        chat_id: Option<String>,
        path: String,
        line: Option<u32>,
        line_end: Option<u32>,
    },
    CloseFile,
    LoadRun(String),
    TerminalInput {
        id: String,
        data: String,
    },
    ResizeTerminal {
        id: String,
        cols: u16,
        rows: u16,
    },
    CloseTerminal(String),
    SendFollowUp(String),
    Resume(String),
    StopLoop {
        task_id: String,
        graceful: bool,
    },
    ToggleLoopOutput,
    ShipNow(String),
    CancelMerge(String),
    RetryPush(String),
    ToggleSteps(String),
    OpenSteps(String),
    OpenStep {
        task_id: String,
        message_id: Option<String>,
    },
    ToggleStepList(String),
    EditQueued {
        task_id: String,
        message_id: String,
    },
    CancelQueuedEdit,
    SaveQueuedEdit(String),
    DeleteQueued {
        task_id: String,
        message_id: String,
    },
    SendQueuedNow(String),
    ShowArtifact(String),
    OpenAllArtifacts(String),
}
