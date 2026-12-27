use crate::models::{
    ActiveStreamSnapshot, AntigravityUsageResponse, ApprovalRequestRecord, BrowserScreenshot, Chat, ChatMessage, ComputeSnapshot, ContextWindowUsage, GitDiffResponse, PermissionRequestEvent, PlanEntry, ToolCallRecord,
};
use crate::workspace::skills::SkillInfo;
use serde::Serialize;
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", content = "payload")]
pub enum ServerEvent {
    #[serde(rename = "chat:user_message")]
    ChatUserMessage(ChatMessage),
    #[serde(rename = "chat:updated")]
    ChatUpdated(Chat),
    #[serde(rename = "chat:stream_snapshot")]
    ChatStreamSnapshot(ActiveStreamSnapshot),
    #[serde(rename = "chat:delta")]
    ChatDelta { chat_id: String, text: String },
    #[serde(rename = "chat:thought")]
    ChatThought { chat_id: String, text: String },
    #[serde(rename = "chat:tool_call")]
    ChatToolCall {
        chat_id: String,
        tool_call: ToolCallRecord,
    },
    #[serde(rename = "chat:plan")]
    ChatPlan {
        chat_id: String,
        entries: Vec<PlanEntry>,
    },
    #[serde(rename = "chat:usage")]
    ChatUsage {
        chat_id: String,
        usage: ContextWindowUsage,
    },
    #[serde(rename = "chat:diff")]
    ChatDiff {
        chat_id: String,
        diff: GitDiffResponse,
    },
    #[serde(rename = "chat:done")]
    ChatDone {
        chat_id: String,
        message: Option<ChatMessage>,
    },
    #[serde(rename = "chat:error")]
    ChatError { chat_id: String, error: String },
    #[serde(rename = "permission:requested")]
    PermissionRequested(PermissionRequestEvent),
    #[serde(rename = "permission:resolved")]
    PermissionResolved {
        id: String,
        chat_id: String,
        outcome: String,
        option_id: Option<String>,
    },
    #[serde(rename = "approval:requested")]
    ApprovalRequested(ApprovalRequestRecord),
    #[serde(rename = "approval:resolved")]
    ApprovalResolved(ApprovalRequestRecord),
    #[serde(rename = "browser:screenshot")]
    BrowserScreenshot(BrowserScreenshot),
    #[serde(rename = "skills:updated")]
    SkillsUpdated {
        agent_id: String,
        workspace_dir: String,
        skills: Vec<SkillInfo>,
    },
    #[serde(rename = "usage:claude_updated")]
    ClaudeUsageUpdated(AntigravityUsageResponse),
    #[serde(rename = "provider_limits:updated")]
    ProviderLimitsUpdated(crate::coordination::orchestrator::fallback::ProviderLimitsStatus),
    #[serde(rename = "settings:updated")]
    SettingsUpdated(crate::models::AppSettings),
    #[serde(rename = "terminal:output")]
    TerminalOutput { id: String, data_b64: String },
    #[serde(rename = "terminal:exit")]
    TerminalExit {
        id: String,
        exit_code: Option<i32>,
    },
    #[serde(rename = "repo_index:updated")]
    RepoIndexUpdated(crate::workspace::repo_index::ProjectRepoIndex),
    #[serde(rename = "slack_thread:updated")]
    SlackThreadUpdated(crate::coordination::orchestrator::slack_threads::SlackThread),
    #[serde(rename = "system:compute_updated")]
    ComputeStatsUpdated(ComputeSnapshot),
    #[serde(rename = "workers:updated")]
    WorkersUpdated(Vec<crate::worker::protocol::WorkerNodeView>),
    #[serde(rename = "orchestrator:event")]
    OrchestratorEvent(crate::coordination::orchestrator::OrchEvent),
}


#[derive(Clone)]
pub struct EventHub {
    tx: broadcast::Sender<ServerEvent>,
}

impl EventHub {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(512);
        Self { tx }
    }

    pub fn publish(&self, event: ServerEvent) {
        let _ = self.tx.send(event);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ServerEvent> {
        self.tx.subscribe()
    }
}
