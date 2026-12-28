use crate::Rect;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DefineAction {
    Open {
        term: String,
        context_before: String,
        context_after: String,
        region: String,
        bounds: Rect,
    },
    Retry,
    Close,
    Copy,
    Escalate,
}
