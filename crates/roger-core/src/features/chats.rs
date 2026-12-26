use roger_protocol::{CreateStandaloneChatBody, StreamTarget};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ChatsAction {
    Draft {
        target: StreamTarget,
        text: String,
    },
    CreateStandalone(CreateStandaloneChatBody),
    SetStandaloneOpen(bool),
    NewStandaloneTab,
    SendStandalone {
        chat_id: String,
        starter: Option<String>,
    },
    StartThread {
        chat_id: String,
    },
    SelectPlanSideChat {
        decision_id: String,
        chat_id: Option<String>,
    },
    SelectArtifactSideChat {
        artifact_id: String,
        chat_id: Option<String>,
    },
}
