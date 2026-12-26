use roger_protocol::{AttachedContextItem, LoopMode, OrchLoopConfig};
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
    RetryUpload {
        draft: String,
        key: String,
    },
    /// Replaces the `@` word in `field` with the issue's code and attaches the issue.
    Mention {
        field: String,
        draft: String,
        range: (usize, usize),
        issue_id: String,
    },
    /// Opens or closes the chat that stands apart from any thread.
    ToggleChat,
    /// Opens or closes the loop settings.
    EditLoop,
    LoopMode(LoopMode),
    LoopStep(i32),
    ApplyLoop,
}
