use roger_protocol::{AttachedContextItem, LoopMode, OrchLoopConfig};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ComposerAction {
    SetAutonomy(roger_protocol::AutonomyMode),
    AddFiles {
        draft: String,
        paths: Vec<PathBuf>,
    },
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
    ReplyToCard(Option<String>),
    NewSession,
    RetryUpload {
        draft: String,
        key: String,
    },
    Mention {
        field: String,
        draft: String,
        range: (usize, usize),
        issue_id: String,
    },
    ToggleChat,
    EditLoop,
    LoopMode(LoopMode),
    LoopStep(i32),
    ApplyLoop,
}
