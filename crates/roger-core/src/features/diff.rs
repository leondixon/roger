use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DiffAction {
    SetReviewed {
        task_id: String,
        path: String,
        reviewed: bool,
    },
}
