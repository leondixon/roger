use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HoldAction {
    Toggle { card_id: String, thread_id: String },
    Dismiss(String),
    Hold(String),
}
