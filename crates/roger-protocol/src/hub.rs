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
