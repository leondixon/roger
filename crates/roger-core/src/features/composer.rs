use roger_protocol::{AttachedContextItem, OrchLoopConfig};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ComposerAction {
    AddFiles {
        draft: String,
        paths: Vec<PathBuf>,
    },
    /// Asks for files with the system's dialog.
    PickFiles {
        draft: String,
    },
    RemoveAttachment {
        draft: String,
        key: String,
    },
    AttachContext {
        draft: String,
        item: AttachedContextItem,
    },
    RemoveContext {
        draft: String,
        id: String,
    },
    SetLoop(Option<OrchLoopConfig>),
    SetNode(Option<String>),
    RemoveQueued(String),
    RetryLast,
    StopReply,
    /// The next message answers this reply card.
    ReplyToCard(Option<String>),
    NewSession,
}
