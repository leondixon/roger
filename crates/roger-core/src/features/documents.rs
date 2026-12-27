use crate::MdEvent;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DocumentsAction {
    Event {
        /// why: documents on screen that share a key would share their view state.
        document: String,
        task_id: Option<String>,
        #[serde(default)]
        chat_id: Option<String>,
        event: MdEvent,
    },
    Reset(String),
}
