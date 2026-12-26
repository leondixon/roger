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
}
