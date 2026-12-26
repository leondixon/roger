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
    /// An index into the review priority filters.
    SetTier(usize),
    /// Opens a thread's diff at one file.
    Show {
        task_id: String,
        path: String,
    },
    /// Moves to the next or previous file.
    Step {
        task_id: String,
        forward: bool,
    },
    CopyPath(String),
    Refresh(String),
}
