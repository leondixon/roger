use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CanvasAction {
    SetPlainView(bool),
    LoadRepoActivity,
}
