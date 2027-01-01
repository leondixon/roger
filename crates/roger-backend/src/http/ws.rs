use crate::models::{
    ActiveStreamSnapshot, ApprovalDecisionReq, PermissionDecisionReq,
};
use crate::app::{ServerState, AuthContext};
use crate::events::ServerEvent;
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Extension, State,
    },
    response::IntoResponse,
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::broadcast;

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

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<ServerState>,
    auth: Option<Extension<AuthContext>>,
) -> impl IntoResponse {
    let device = match auth {
        Some(Extension(AuthContext::Device(id))) => Some(id),
        _ => None,
    };
    ws.on_upgrade(move |socket| handle_socket(socket, state, device))
}

async fn handle_socket(socket: WebSocket, state: ServerState, device: Option<String>) {
    let mut revoked = device
        .as_deref()
        .map(|id| state.devices.watch_revocation(id));
    if let Some(id) = device.as_deref() {
        if !matches!(state.db.get_device(id), Ok(Some(rec)) if rec.revoked_at.is_none()) {
            return;
        }
    }
    let for_device = device.is_some();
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
                    let ev = if for_device {
                        if !crate::auth::devices::device_event_visible(&ev) {
                            continue;
                        }
                        crate::auth::devices::redact_event(ev)
                    } else {
                        ev
                    };
                    if let Ok(txt) = serde_json::to_string(&ev) {
                        if sender.send(Message::Text(txt.into())).await.is_err() {
                            break;
                        }
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    loop {
        let next = match revoked.as_mut() {
            Some(rx) => tokio::select! {
                msg = receiver.next() => msg,
                _ = rx.recv() => break,
            },
            None => receiver.next().await,
        };
        let Some(Ok(msg)) = next else { break };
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
                            #[cfg(feature = "desktop")]
                            if state.terminal_cards.has_remote_terminal(&id) {
                                let _ = state
                                    .terminal_cards
                                    .write_remote_input(&id, data.as_bytes());
                                continue;
                            }
                            let _ = state.terminals.write_input(&id, data.as_bytes()).await;
                        }
                        ClientWsMessage::TerminalResize { id, cols, rows } => {
                            #[cfg(feature = "desktop")]
                            if state.terminal_cards.has_remote_terminal(&id) {
                                let _ = state.terminal_cards.resize_remote(&id, cols, rows);
                                continue;
                            }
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
