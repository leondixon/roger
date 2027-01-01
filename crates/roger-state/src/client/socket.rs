use crate::ConnectionStatus;
use roger_protocol::{OrchEvent, ServerEvent, StateSnapshotBundle};
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;

pub use super::socket_native::LinkHandle;

pub(super) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
pub(super) const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(25);
pub(super) const PONG_TIMEOUT: Duration = Duration::from_secs(10);
pub(super) const RESYNC_ATTEMPTS: u32 = 5;
const BACKOFF_BASE_MS: f64 = 1000.0;
const BACKOFF_FACTOR: f64 = 1.6;
const BACKOFF_CAP_MS: u64 = 10_000;

pub type WakeCallback = Arc<dyn Fn() + Send + Sync>;

#[expect(clippy::large_enum_variant, reason = "unboxed wire event variant")]
#[derive(Debug)]
pub enum LinkEvent {
    Status(ConnectionStatus),
    Server(ServerEvent),
    /// why: a snapshot is being fetched, so events from here on may be newer than it.
    SyncStarted,
    /// why: a dropped connection may have missed events.
    Resynced(Box<StateSnapshotBundle>),
    ResyncFailed(String),
}

impl LinkEvent {
    /// why: a snapshot fetched before the socket is open can miss what happens in between.
    pub fn ends_connecting(&self) -> bool {
        matches!(
            self,
            Self::Status(ConnectionStatus::Connected | ConnectionStatus::Offline(_))
        )
    }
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
