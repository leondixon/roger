use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HubInfo {
    pub hub: bool,
    pub name: String,
    pub machine_id: String,
    pub version: String,
    pub commit: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncHubConfig {
    pub address: String,
    pub token: String,
}

impl fmt::Debug for SyncHubConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncHubConfig")
            .field("address", &self.address)
            .field("token", &"[redacted]")
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncState {
    #[default]
    Off,
    Connecting,
    UpToDate,
    Syncing,
    Unreachable,
    Refused,
    NeedsUpdate,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncMachine {
    pub id: String,
    pub name: String,
    pub last_seen_at: Option<String>,
    pub this: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncStatus {
    pub on: bool,
    pub hub_name: Option<String>,
    pub state: SyncState,
    pub detail: Option<String>,
    pub waiting: u64,
    pub last_synced_at: Option<String>,
    pub clashes: u64,
    pub machines: Vec<SyncMachine>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hub_info_with_and_without_commit() {
        let with_commit: HubInfo = serde_json::from_str(
            r#"{"hub":true,"name":"Mac Mini","machine_id":"m-1","version":"0.1.0","commit":"abc1234"}"#,
        )
        .unwrap();
        assert!(with_commit.hub);
        assert_eq!(with_commit.name, "Mac Mini");
        assert_eq!(with_commit.machine_id, "m-1");
        assert_eq!(with_commit.version, "0.1.0");
        assert_eq!(with_commit.commit.as_deref(), Some("abc1234"));

        let without_commit: HubInfo = serde_json::from_str(
            r#"{"hub":false,"name":"Laptop","machine_id":"m-2","version":"0.1.0","commit":null}"#,
        )
        .unwrap();
        assert!(!without_commit.hub);
        assert_eq!(without_commit.commit, None);
    }

    #[test]
    fn parses_sync_status_and_tolerates_unknown_states() {
        let raw = r#"{"on":true,"hub_name":"mini","state":"up_to_date","detail":null,"waiting":0,"last_synced_at":"2026-12-27T10:00:00Z","clashes":0,"machines":[{"id":"m1","name":"mini","last_seen_at":"2026-12-27T10:00:00Z","this":false}]}"#;
        let status: SyncStatus = serde_json::from_str(raw).unwrap();
        assert!(status.on);
        assert_eq!(status.hub_name.as_deref(), Some("mini"));
        assert_eq!(status.state, SyncState::UpToDate);
        assert_eq!(status.detail, None);
        assert_eq!(status.waiting, 0);
        assert_eq!(status.last_synced_at.as_deref(), Some("2026-12-27T10:00:00Z"));
        assert_eq!(status.clashes, 0);
        assert_eq!(status.machines.len(), 1);
        assert_eq!(status.machines[0].id, "m1");
        assert_eq!(status.machines[0].name, "mini");
        assert!(!status.machines[0].this);

        for (wire, expected) in [
            ("off", SyncState::Off),
            ("connecting", SyncState::Connecting),
            ("up_to_date", SyncState::UpToDate),
            ("syncing", SyncState::Syncing),
            ("unreachable", SyncState::Unreachable),
            ("refused", SyncState::Refused),
            ("needs_update", SyncState::NeedsUpdate),
            ("future_state", SyncState::Unknown),
        ] {
            let parsed: SyncStatus =
                serde_json::from_str(&format!(r#"{{"state":"{wire}"}}"#)).unwrap();
            assert_eq!(parsed.state, expected, "{wire}");
        }
    }

    #[test]
    fn sync_hub_config_redacts_token_in_debug() {
        let cfg = SyncHubConfig {
            address: "http://mini:47820".to_string(),
            token: "super-secret-hub-token".to_string(),
        };
        let debug = format!("{cfg:?}");
        assert!(!debug.contains("super-secret-hub-token"), "{debug}");
        assert!(debug.contains("http://mini:47820"), "{debug}");
        let json = serde_json::to_string(&cfg).unwrap();
        assert!(json.contains(r#""address":"http://mini:47820""#), "{json}");
        assert!(json.contains(r#""token":"super-secret-hub-token""#), "{json}");
    }
}
