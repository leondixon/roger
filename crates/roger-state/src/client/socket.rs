use super::BackendClient;
use crate::ConnectionStatus;
use futures_util::{SinkExt, StreamExt};
use roger_protocol::{ClientWsMessage, OrchEvent, ServerEvent, StateSnapshotBundle};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;

const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(25);
const BACKOFF_BASE_MS: f64 = 1000.0;
const BACKOFF_FACTOR: f64 = 1.6;
const BACKOFF_CAP_MS: u64 = 10_000;

pub type WakeCallback = Arc<dyn Fn() + Send + Sync>;

/// What the live connection reports to the app.
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum LinkEvent {
    Status(ConnectionStatus),
    Server(ServerEvent),
    /// Fresh state after a dropped connection, which may have missed events.
    Resynced(Box<StateSnapshotBundle>),
    ResyncFailed(String),
}

pub fn reconnect_backoff_ms(attempt: u32) -> u64 {
    let scaled = BACKOFF_BASE_MS * BACKOFF_FACTOR.powi(attempt.min(30) as i32);
    (scaled.round() as u64).min(BACKOFF_CAP_MS)
}

/// Decodes one socket message. Kinds this build does not know are kept and logged.
pub fn parse_server_event(text: &str) -> Option<ServerEvent> {
    let event = match serde_json::from_str::<ServerEvent>(text) {
        Ok(event) => event,
        Err(error) => {
            tracing::warn!(%error, kind = %event_kind(text), "ignoring a malformed server event");
            return None;
        }
    };
    if matches!(
        event,
        ServerEvent::Unknown { .. } | ServerEvent::OrchestratorEvent(OrchEvent::Unknown)
    ) {
        tracing::warn!(kind = %event_kind(text), "ignoring an unknown server event");
    }
    Some(event)
}

fn event_kind(text: &str) -> String {
    let raw: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let kind = raw["type"].as_str().unwrap_or("not json");
    match raw["payload"]["kind"].as_str() {
        Some(inner) => format!("{kind}/{inner}"),
        None => kind.to_string(),
    }
}

impl BackendClient {
    /// Keeps a live connection until the receiver of `events` or the sender of `outbound` is
    /// dropped, reconnecting with backoff and reloading state after each gap.
    pub fn spawn_link(
        &self,
        events: UnboundedSender<LinkEvent>,
        mut outbound: UnboundedReceiver<ClientWsMessage>,
        wake: Option<WakeCallback>,
    ) -> JoinHandle<()> {
        let client = self.clone();
        let report = move |event: LinkEvent| {
            let delivered = events.send(event).is_ok();
            if let Some(wake) = &wake {
                wake();
            }
            delivered
        };
        tokio::spawn(async move {
            let ws_url = client.ws_url();
            let mut attempt: u32 = 0;
            loop {
                let status = if attempt == 0 {
                    ConnectionStatus::Connecting
                } else {
                    ConnectionStatus::Reconnecting { attempt }
                };
                if !report(LinkEvent::Status(status)) {
                    return;
                }
                match tokio_tungstenite::connect_async(&ws_url).await {
                    Ok((socket, _)) => {
                        if !report(LinkEvent::Status(ConnectionStatus::Connected)) {
                            return;
                        }
                        if attempt > 0 {
                            let resync_client = client.clone();
                            let report = report.clone();
                            tokio::spawn(async move {
                                report(match resync_client.fetch_bootstrap().await {
                                    Ok(bundle) => LinkEvent::Resynced(Box::new(bundle)),
                                    Err(error) => LinkEvent::ResyncFailed(error.to_string()),
                                });
                            });
                        }
                        if !pump(socket, &mut outbound, &report).await {
                            return;
                        }
                        attempt = 1;
                    }
                    Err(error) => {
                        if attempt == 0
                            && !report(LinkEvent::Status(ConnectionStatus::Offline(
                                error.to_string(),
                            )))
                        {
                            return;
                        }
                        attempt = attempt.saturating_add(1);
                    }
                }
                tokio::time::sleep(Duration::from_millis(reconnect_backoff_ms(
                    attempt.saturating_sub(1),
                )))
                .await;
            }
        })
    }
}

/// Runs one connection. Returns false once nobody is listening any more.
async fn pump<S>(
    socket: tokio_tungstenite::WebSocketStream<S>,
    outbound: &mut UnboundedReceiver<ClientWsMessage>,
    report: &impl Fn(LinkEvent) -> bool,
) -> bool
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let (mut write, mut read) = socket.split();
    let mut heartbeat = tokio::time::interval(HEARTBEAT_INTERVAL);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    heartbeat.tick().await;
    let encode = |message: &ClientWsMessage| {
        Message::Text(
            serde_json::to_string(message)
                .expect("socket messages serialize")
                .into(),
        )
    };
    loop {
        tokio::select! {
            _ = heartbeat.tick() => {
                if write.send(encode(&ClientWsMessage::Ping)).await.is_err() {
                    return true;
                }
            }
            message = outbound.recv() => match message {
                Some(message) => {
                    if write.send(encode(&message)).await.is_err() {
                        return true;
                    }
                }
                None => {
                    let _ = write.send(Message::Close(None)).await;
                    return false;
                }
            },
            message = read.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    if let Some(event) = parse_server_event(text.as_str()) {
                        if !report(LinkEvent::Server(event)) {
                            return false;
                        }
                    }
                }
                Some(Ok(Message::Ping(payload))) => {
                    if write.send(Message::Pong(payload)).await.is_err() {
                        return true;
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => return true,
                Some(Ok(_)) => {}
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_kinds_are_kept_and_named() {
        assert!(matches!(
            parse_server_event(r#"{"type":"future:thing","payload":{"a":1}}"#),
            Some(ServerEvent::Unknown { .. })
        ));
        let nested = r#"{"type":"orchestrator:event","payload":{"kind":"brand_new"}}"#;
        assert!(matches!(
            parse_server_event(nested),
            Some(ServerEvent::OrchestratorEvent(OrchEvent::Unknown))
        ));
        assert_eq!(event_kind(nested), "orchestrator:event/brand_new");
        assert!(parse_server_event("nope").is_none());
    }
}
