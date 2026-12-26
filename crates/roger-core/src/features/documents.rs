use crate::MdEvent;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DocumentsAction {
    /// Something the reader did in rendered Markdown.
    Event {
        /// Names the view state. Give every document on screen its own key.
        document: String,
        /// The thread whose files the document's paths are in.
        task_id: Option<String>,
        event: MdEvent,
    },
    /// Forgets how a document was left.
    Reset(String),
}
