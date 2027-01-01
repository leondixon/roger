use crate::logic::threads::status_ref_text::strip_status_refs;
use crate::AppState;
use roger_protocol::{OrchStandaloneChat, OrchTaskStatus, StreamTarget};
use std::cmp::Reverse;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadBadge {
    Building,
    Running,
    Decision,
    Done,
}

impl ThreadBadge {
    pub fn label(self) -> &'static str {
        match self {
            Self::Building => "Building",
            Self::Running => "Running",
            Self::Decision => "Decision",
            Self::Done => "Done",
        }
    }

    pub fn from_status(status: OrchTaskStatus) -> Option<Self> {
        match status {
            OrchTaskStatus::Queued | OrchTaskStatus::Running => Some(Self::Building),
            OrchTaskStatus::Testing | OrchTaskStatus::Shipping => Some(Self::Running),
            OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval => Some(Self::Decision),
            OrchTaskStatus::ReadyToShip | OrchTaskStatus::Completed => Some(Self::Done),
            OrchTaskStatus::Paused | OrchTaskStatus::Failed | OrchTaskStatus::Cancelled => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatRow {
    pub chat_id: String,
    pub title: String,
    pub replying: bool,
    pub thread_id: Option<String>,
    pub thread: Option<ThreadBadge>,
}

fn linked_thread(chat: &OrchStandaloneChat) -> Option<&str> {
    chat.task_id.as_deref().or_else(|| {
        chat.context_items
            .iter()
            .find(|item| item.kind == "thread")
            .map(|item| item.ref_id.as_str())
    })
}

fn last_activity(chat: &OrchStandaloneChat) -> &str {
    chat.messages
        .iter()
        .map(|message| message.created_at.as_str())
        .fold(chat.updated_at.as_str(), Ord::max)
}

impl AppState {
    pub fn thread_badge(&self, task_id: &str) -> Option<ThreadBadge> {
        ThreadBadge::from_status(self.task_by_id(task_id)?.status)
    }

    pub fn side_chat_rows(&self) -> Vec<ChatRow> {
        let mut chats = self.open_standalone_chats();
        chats.sort_by_key(|chat| Reverse(last_activity(chat)));
        chats
            .into_iter()
            .map(|chat| {
                let target = StreamTarget::StandaloneChat {
                    chat_id: chat.id.clone(),
                };
                let thread_id = linked_thread(chat).map(str::to_string);
                let thread = thread_id.as_deref().and_then(|id| self.thread_badge(id));
                ChatRow {
                    chat_id: chat.id.clone(),
                    title: strip_status_refs(&chat.title).into_owned(),
                    replying: self.features.chats.live_reply(&target).is_some(),
                    thread_id,
                    thread,
                }
            })
            .collect()
    }

    pub fn active_chat_decision_thread(&self) -> Option<&str> {
        let chat = self.active_standalone_chat()?;
        let id = linked_thread(chat)?;
        (self.thread_badge(id) == Some(ThreadBadge::Decision)).then_some(id)
    }
}
