use roger_backend_models::events::{CoreEvent, CoreEventPublisher};
use crate::models::{
    ActiveStreamSnapshot, AntigravityUsageResponse, AppSettings, ApprovalRequestRecord,
    BrowserScreenshot, Chat, ChatMessage, ComputeSnapshot, ContextWindowUsage, GitDiffResponse,
    PermissionRequestEvent, PlanEntry, ProjectRepoIndex, ProviderLimitsStatus, SkillInfo,
    SlackThread, ToolCallRecord,
};
use serde::Serialize;
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", content = "payload")]
#[expect(
    clippy::large_enum_variant,
    reason = "AppSettings is carried inline on SettingsUpdated"
)]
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
    ProviderLimitsUpdated(ProviderLimitsStatus),
    #[serde(rename = "settings:updated")]
    SettingsUpdated(AppSettings),
    #[serde(rename = "terminal:output")]
    TerminalOutput { id: String, data_b64: String },
    #[serde(rename = "terminal:exit")]
    TerminalExit {
        id: String,
        exit_code: Option<i32>,
    },
    #[serde(rename = "repo_index:updated")]
    RepoIndexUpdated(ProjectRepoIndex),
    #[serde(rename = "slack_thread:updated")]
    SlackThreadUpdated(SlackThread),
    #[serde(rename = "system:compute_updated")]
    ComputeStatsUpdated(ComputeSnapshot),
    #[serde(rename = "workers:updated")]
    WorkersUpdated(Vec<crate::worker::protocol::WorkerNodeView>),
    #[serde(rename = "hub:transfer_updated")]
    HubTransferUpdated(roger_protocol::TransferStatus),
    #[serde(rename = "hub:info_updated")]
    HubInfoUpdated(roger_protocol::HubInfo),
    #[serde(rename = "hub:workers_updated")]
    HubWorkersUpdated(roger_protocol::HubWorkersResponse),
    #[serde(rename = "hub:update_changed")]
    HubUpdateChanged(roger_protocol::HubUpdateStatus),
    #[serde(rename = "devices:updated")]
    DevicesUpdated(roger_protocol::DevicesResponse),
    #[serde(rename = "orchestrator:event")]
    OrchestratorEvent(crate::orchestrator::OrchEvent),
}


#[derive(Clone)]
pub struct EventHub {
    tx: broadcast::Sender<ServerEvent>,
}

impl Default for EventHub {
    fn default() -> Self {
        Self::new()
    }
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

impl From<CoreEvent> for ServerEvent {
    fn from(event: CoreEvent) -> Self {
        match event {
            CoreEvent::ChatDiff { chat_id, diff } => Self::ChatDiff { chat_id, diff },
            CoreEvent::PermissionRequested(e) => Self::PermissionRequested(e),
            CoreEvent::PermissionResolved {
                id,
                chat_id,
                outcome,
                option_id,
            } => Self::PermissionResolved {
                id,
                chat_id,
                outcome,
                option_id,
            },
            CoreEvent::ApprovalRequested(r) => Self::ApprovalRequested(r),
            CoreEvent::ApprovalResolved(r) => Self::ApprovalResolved(r),
            CoreEvent::BrowserScreenshot(s) => Self::BrowserScreenshot(s),
            CoreEvent::SkillsUpdated {
                agent_id,
                workspace_dir,
                skills,
            } => Self::SkillsUpdated {
                agent_id,
                workspace_dir,
                skills,
            },
            CoreEvent::ClaudeUsageUpdated(u) => Self::ClaudeUsageUpdated(u),
            CoreEvent::TerminalOutput { id, data_b64 } => Self::TerminalOutput { id, data_b64 },
            CoreEvent::TerminalExit { id, exit_code } => Self::TerminalExit { id, exit_code },
        }
    }
}

impl CoreEventPublisher for EventHub {
    fn publish_core(&self, event: CoreEvent) {
        self.publish(event.into());
    }
}
