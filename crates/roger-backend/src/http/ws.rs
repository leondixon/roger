use crate::models::{
    ActiveStreamSnapshot, AntigravityUsageResponse, ApprovalDecisionReq, ApprovalRequestRecord,
    BrowserScreenshot, Chat, ChatMessage, ComputeSnapshot, ContextWindowUsage, GitDiffResponse,
    PermissionDecisionReq, PermissionRequestEvent, PlanEntry, ToolCallRecord,
};
use crate::http::AppState;
use crate::workspace::skills::SkillInfo;
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        State,
    },
    response::IntoResponse,
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::json;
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

#[derive(Debug, Deserialize)]
#[serde(tag = "type", content = "payload")]
enum ClientWsMessage {
    #[serde(rename = "ping")]
    Ping,
    #[serde(rename = "permission:respond")]
    PermissionRespond {
        id: String,
        #[serde(flatten)]
        decision: PermissionDecisionReq,
    },
    #[serde(rename = "approval:respond")]
    ApprovalRespond {
        id: String,
        #[serde(flatten)]
        decision: ApprovalDecisionReq,
    },
    #[serde(rename = "terminal:input")]
    TerminalInput { id: String, data: String },
    #[serde(rename = "terminal:resize")]
    TerminalResize { id: String, cols: u16, rows: u16 },
}

pub async fn ws_handler(ws: WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, state))
}

async fn handle_socket(socket: WebSocket, state: AppState) {
    let (mut sender, mut receiver) = socket.split();

    // Linearize snapshot + broadcast subscription under active_streams lock so reconnecting
    // clients never miss or duplicate events between the snapshot and live stream.
    let (mut rx, active_snapshots) = {
        let map = state.active_streams.lock().await;
        let rx = state.events.subscribe();
        let snapshots: Vec<ActiveStreamSnapshot> = map
            .values()
            .map(|entry| entry.snapshot.clone())
            .collect();
        (rx, snapshots)
    };

    // Send initial active streams, pending permissions & approvals snapshots on connect
    for snap in active_snapshots {
        if let Ok(txt) = serde_json::to_string(&ServerEvent::ChatStreamSnapshot(snap)) {
            if sender.send(Message::Text(txt.into())).await.is_err() {
                return;
            }
        }
    }
    let pending_perms = state.acp_manager.list_pending_permissions().await;
    for perm in pending_perms {
        if let Ok(txt) = serde_json::to_string(&ServerEvent::PermissionRequested(perm)) {
            if sender.send(Message::Text(txt.into())).await.is_err() {
                return;
            }
        }
    }
    let pending_approvals = state.approval_gate.list_pending().await;
    for appr in pending_approvals {
        if let Ok(txt) = serde_json::to_string(&ServerEvent::ApprovalRequested(appr)) {
            if sender.send(Message::Text(txt.into())).await.is_err() {
                return;
            }
        }
    }

    let send_task = tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    if let Ok(txt) = serde_json::to_string(&ev) {
                        if sender.send(Message::Text(txt.into())).await.is_err() {
                            break;
                        }
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    while let Some(Ok(msg)) = receiver.next().await {
        match msg {
            Message::Text(text) => {
                if let Ok(parsed) = serde_json::from_str::<ClientWsMessage>(&text) {
                    match parsed {
                        ClientWsMessage::Ping => {
                            let _ = json!({ "type": "pong" });
                        }
                        ClientWsMessage::PermissionRespond { id, decision } => {
                            let _ = state.acp_manager.resolve_permission(&id, decision).await;
                        }
                        ClientWsMessage::ApprovalRespond { id, decision } => {
                            let _ = state.approval_gate.resolve(&id, decision).await;
                        }
                        ClientWsMessage::TerminalInput { id, data } => {
                            let _ = state.terminals.write_input(&id, data.as_bytes()).await;
                        }
                        ClientWsMessage::TerminalResize { id, cols, rows } => {
                            let _ = state.terminals.resize(&id, cols, rows).await;
                        }
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    send_task.abort();
}
