use crate::models::{
    AntigravityUsageResponse, ApprovalRequestRecord, BrowserScreenshot, GitDiffResponse,
    PermissionRequestEvent, SkillInfo,
};
use tokio::sync::broadcast;

#[derive(Debug, Clone)]
pub enum CoreEvent {
    ChatDiff {
        chat_id: String,
        diff: GitDiffResponse,
    },
    PermissionRequested(PermissionRequestEvent),
    PermissionResolved {
        id: String,
        chat_id: String,
        outcome: String,
        option_id: Option<String>,
    },
    ApprovalRequested(ApprovalRequestRecord),
    ApprovalResolved(ApprovalRequestRecord),
    BrowserScreenshot(BrowserScreenshot),
    SkillsUpdated {
        agent_id: String,
        workspace_dir: String,
        skills: Vec<SkillInfo>,
    },
    ClaudeUsageUpdated(AntigravityUsageResponse),
    TerminalOutput {
        id: String,
        data_b64: String,
    },
    TerminalExit {
        id: String,
        exit_code: Option<i32>,
    },
}

pub trait CoreEventPublisher: Send + Sync {
    fn publish_core(&self, event: CoreEvent);
}

#[derive(Clone)]
pub struct CoreEventHub {
    tx: broadcast::Sender<CoreEvent>,
}

impl Default for CoreEventHub {
    fn default() -> Self {
        Self::new()
    }
}

impl CoreEventHub {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(512);
        Self { tx }
    }

    pub fn publish(&self, event: CoreEvent) {
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<CoreEvent> {
        self.tx.subscribe()
    }
}

impl CoreEventPublisher for CoreEventHub {
    fn publish_core(&self, event: CoreEvent) {
        self.publish(event);
    }
}
