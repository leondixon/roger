use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum InspectorAction {
    Reload(String),
    OpenFile {
        task_id: String,
        path: String,
        line: Option<u32>,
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
}
