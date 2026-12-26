use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GuideAction {
    Load(String),
    Generate(String),
    SetViewed {
        task_id: String,
        key: String,
        viewed: bool,
    },
    ToggleReviewed {
        task_id: String,
        key: String,
    },
    SetOpen {
        task_id: String,
        key: String,
        open: bool,
    },
    Step {
        task_id: String,
        forward: bool,
    },
    ReviewFocused(String),
}
