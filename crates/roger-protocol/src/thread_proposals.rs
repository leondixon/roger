use crate::common::double_option;
use crate::{OrchTask, RoutingSlot};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThreadProposalKind {
    #[default]
    NewThread,
    SendMessage,
}

impl ThreadProposalKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NewThread => "new_thread",
            Self::SendMessage => "send_message",
        }
    }

    pub fn is_send_message(self) -> bool {
        matches!(self, Self::SendMessage)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ThreadProposalDeliveryOutcome {
    Started,
    Queued,
}

impl ThreadProposalDeliveryOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Started => "started",
            Self::Queued => "queued",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThreadProposalStatus {
    #[default]
    Pending,
    Started,
    Dismissed,
}

impl ThreadProposalStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Started => "started",
            Self::Dismissed => "dismissed",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ThreadProposalBlocker {
    pub id: String,
    #[serde(default)]
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct OrchThreadProposal {
    pub id: String,
    #[serde(default)]
    pub chat_kind: String,
    #[serde(default)]
    pub chat_id: String,
    #[serde(default)]
    pub message_id: String,
    #[serde(default)]
    pub kind: ThreadProposalKind,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub work_type: String,
    #[serde(default)]
    pub routing_slot: Option<RoutingSlot>,
    #[serde(default)]
    pub work_key: Option<String>,
    #[serde(default)]
    pub requested_node_id: Option<String>,
    #[serde(default)]
    pub target_task_id: Option<String>,
    #[serde(default)]
    pub blocked_by: Vec<ThreadProposalBlocker>,
    #[serde(default)]
    pub delivery_outcome: Option<ThreadProposalDeliveryOutcome>,
    #[serde(default)]
    pub status: ThreadProposalStatus,
    #[serde(default)]
    pub spawned_task_id: Option<String>,
    #[serde(default)]
    pub position: i64,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct PatchThreadProposalBody {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub project_id: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_type: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub routing_slot: Option<Option<RoutingSlot>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub work_key: Option<Option<String>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "double_option"
    )]
    pub requested_node_id: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_by: Option<Vec<String>>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DismissThreadProposalBody {
    #[serde(default = "default_true")]
    pub dismissed: bool,
}

impl Default for DismissThreadProposalBody {
    fn default() -> Self {
        Self { dismissed: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ThreadProposalResponse {
    pub proposal: OrchThreadProposal,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StartThreadProposalResponse {
    pub proposal: OrchThreadProposal,
    pub task: OrchTask,
}
