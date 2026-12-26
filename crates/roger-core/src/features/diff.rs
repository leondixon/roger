use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DiffAction {
    SetReviewed {
        task_id: String,
        path: String,
        reviewed: bool,
    },
    SetExpanded {
        task_id: String,
        path: String,
        expanded: bool,
    },
    SetAllExpanded {
        task_id: String,
        expanded: bool,
    },
    SetWrap(bool),
    SetTier(usize),
    Show {
        task_id: String,
        path: String,
    },
    Filter {
        task_id: String,
        paths: Vec<String>,
        label: String,
    },
    ClearFilter,
    Step {
        task_id: String,
        forward: bool,
    },
    CopyPath(String),
    Refresh(String),
}
