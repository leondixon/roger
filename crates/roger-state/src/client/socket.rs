use super::BackendClient;
use crate::ConnectionStatus;
use futures_util::{SinkExt, StreamExt};
use roger_protocol::{ClientWsMessage, OrchEvent, ServerEvent, StateSnapshotBundle};
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::Message;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(25);
const PONG_TIMEOUT: Duration = Duration::from_secs(10);
const WATCHDOG_INTERVAL: Duration = Duration::from_secs(5);
const SLEEP_JUMP_THRESHOLD: Duration = Duration::from_secs(15);
const RESYNC_ATTEMPTS: u32 = 5;
const BACKOFF_BASE_MS: f64 = 1000.0;
const BACKOFF_FACTOR: f64 = 1.6;
const BACKOFF_CAP_MS: u64 = 10_000;

pub type WakeCallback = Arc<dyn Fn() + Send + Sync>;

#[expect(clippy::large_enum_variant, reason = "unboxed wire event variant")]
#[derive(Debug)]
pub enum LinkEvent {
    Status(ConnectionStatus),
    Server(ServerEvent),
    /// why: a dropped connection may have missed events.
    Resynced(Box<StateSnapshotBundle>),
    ResyncFailed(String),
}

pub fn reconnect_backoff_ms(attempt: u32) -> u64 {
    let scaled = BACKOFF_BASE_MS * BACKOFF_FACTOR.powi(attempt.min(30) as i32);
    (scaled.round() as u64).min(BACKOFF_CAP_MS)
}

/// why: kinds this build does not know are kept and logged.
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
    /// why: reloads state after each gap, and ends once `events` or `outbound` is dropped.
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
            let mut resync_task: Option<JoinHandle<()>> = None;
            loop {
                let status = if attempt == 0 {
                    ConnectionStatus::Connecting
                } else {
                    ConnectionStatus::Reconnecting { attempt }
                };
                if !report(LinkEvent::Status(status)) {
                    if let Some(task) = resync_task.take() {
                        task.abort();
                    }
                    return;
                }
                let connected =
                    tokio::time::timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async(&ws_url))
                        .await;
                match connected {
                    Ok(Ok((socket, _))) => {
                        if !report(LinkEvent::Status(ConnectionStatus::Connected)) {
                            if let Some(task) = resync_task.take() {
                                task.abort();
                            }
                            return;
                        }
                        if attempt > 0 {
                            if let Some(prev) = resync_task.take() {
                                prev.abort();
                            }
                            let resync_client = client.clone();
                            let report = report.clone();
                            resync_task = Some(tokio::spawn(async move {
                                let mut last_error = String::new();
                                for try_idx in 0..RESYNC_ATTEMPTS {
                                    match resync_client.fetch_bootstrap().await {
                                        Ok(bundle) => {
                                            report(LinkEvent::Resynced(Box::new(bundle)));
                                            return;
                                        }
                                        Err(error) => {
                                            last_error = error.to_string();
                                            if try_idx + 1 < RESYNC_ATTEMPTS {
                                                let delay = 500u64.saturating_mul(1u64 << try_idx);
                                                tokio::time::sleep(Duration::from_millis(
                                                    delay.min(4_000),
                                                ))
                                                .await;
                                            }
                                        }
                                    }
                                }
                                report(LinkEvent::ResyncFailed(last_error));
                            }));
                        }
                        let keep_going = pump_with_timeouts(
                            socket,
                            &mut outbound,
                            &report,
                            HEARTBEAT_INTERVAL,
                            PONG_TIMEOUT,
                            WATCHDOG_INTERVAL,
                        )
                        .await;
                        if let Some(task) = resync_task.take() {
                            task.abort();
                        }
                        if !keep_going {
                            return;
                        }
                        attempt = 1;
                    }
                    Ok(Err(error)) => {
                        if attempt == 0 && !report(LinkEvent::Status(offline(&error))) {
                            return;
                        }
                        attempt = attempt.saturating_add(1);
                    }
                    Err(_) => {
                        if attempt == 0
                            && !report(LinkEvent::Status(ConnectionStatus::Offline(
                                "Roger's backend isn't responding. Check Roger is running, then retry."
                                    .into(),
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

fn offline(error: &tokio_tungstenite::tungstenite::Error) -> ConnectionStatus {
    tracing::warn!(detail = %super::error::chain(error), "could not open the live connection");
    ConnectionStatus::Offline(
        "Roger's backend isn't responding. Check Roger is running, then retry.".into(),
    )
}

fn detected_sleep_jump(wall_elapsed: Duration, mono_elapsed: Duration) -> bool {
    wall_elapsed > mono_elapsed.saturating_add(SLEEP_JUMP_THRESHOLD)
}

async fn pump_with_timeouts<S>(
    socket: tokio_tungstenite::WebSocketStream<S>,
    outbound: &mut UnboundedReceiver<ClientWsMessage>,
    report: &impl Fn(LinkEvent) -> bool,
    heartbeat_interval: Duration,
    pong_timeout: Duration,
    watchdog_interval: Duration,
) -> bool
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let (mut write, mut read) = socket.split();
    let mut heartbeat = tokio::time::interval(heartbeat_interval);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    heartbeat.tick().await;
    let mut watchdog = tokio::time::interval(watchdog_interval);
    watchdog.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    watchdog.tick().await;
    let mut last_wall = SystemTime::now();
    let mut last_mono = Instant::now();
    let mut pong_deadline: Option<Instant> = None;
    let encode = |message: &ClientWsMessage| {
        Message::Text(
            serde_json::to_string(message)
                .expect("socket messages serialize")
                .into(),
        )
    };
    loop {
        let pong_wait = async {
            match pong_deadline {
                Some(deadline) => tokio::time::sleep_until(deadline).await,
                None => std::future::pending::<()>().await,
            }
        };
        tokio::select! {
            _ = watchdog.tick() => {
                let now_wall = SystemTime::now();
                let now_mono = Instant::now();
                let wall_elapsed = now_wall.duration_since(last_wall).unwrap_or_default();
                let mono_elapsed = now_mono.saturating_duration_since(last_mono);
                last_wall = now_wall;
                last_mono = now_mono;
                if detected_sleep_jump(wall_elapsed, mono_elapsed) {
                    tracing::warn!(?wall_elapsed, ?mono_elapsed, "clock jump after sleep; reconnecting live socket");
                    return true;
                }
            }
            _ = pong_wait => {
                tracing::warn!("live socket heartbeat timed out; reconnecting");
                return true;
            }
            _ = heartbeat.tick() => {
                if write.send(Message::Ping(Vec::new().into())).await.is_err() {
                    return true;
                }
                if write.send(encode(&ClientWsMessage::Ping)).await.is_err() {
                    return true;
                }
                pong_deadline.get_or_insert_with(|| Instant::now() + pong_timeout);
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
                    pong_deadline = None;
                    if let Some(event) = parse_server_event(text.as_str()) {
                        if !report(LinkEvent::Server(event)) {
                            return false;
                        }
                    }
                }
                Some(Ok(Message::Ping(payload))) => {
                    pong_deadline = None;
                    if write.send(Message::Pong(payload)).await.is_err() {
                        return true;
                    }
                }
                Some(Ok(Message::Pong(_))) | Some(Ok(Message::Binary(_))) => {
                    pong_deadline = None;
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

    #[test]
    fn sleep_jump_is_detected_when_wall_clock_leaps_ahead() {
        assert!(!detected_sleep_jump(
            Duration::from_secs(5),
            Duration::from_secs(5)
        ));
        assert!(!detected_sleep_jump(
            Duration::from_secs(18),
            Duration::from_secs(5)
        ));
        assert!(detected_sleep_jump(
            Duration::from_secs(35),
            Duration::from_secs(5)
        ));
    }

    #[tokio::test]
    async fn dead_socket_times_out_after_unanswered_ping() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind local test ws");
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            while let Some(Ok(_)) = ws.next().await {
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
        let (socket, _) = tokio_tungstenite::connect_async(format!("ws://{addr}"))
            .await
            .unwrap();
        let (_tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let started = Instant::now();
        let should_reconnect = pump_with_timeouts(
            socket,
            &mut rx,
            &|_| true,
            Duration::from_millis(40),
            Duration::from_millis(60),
            Duration::from_secs(10),
        )
        .await;
        assert!(should_reconnect);
        assert!(started.elapsed() < Duration::from_secs(2));
        server.abort();
    }
}
