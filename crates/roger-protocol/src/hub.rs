use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MachineRole {
    #[default]
    NotSetUp,
    Hub,
    Member,
    Worker,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HubInfo {
    pub hub: bool,
    pub name: String,
    pub machine_id: String,
    pub version: String,
    pub commit: Option<String>,
    #[serde(default)]
    pub no_project_work: bool,
    #[serde(default)]
    pub role: MachineRole,
    #[serde(default)]
    pub can_stop_hub: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HubSetup {
    pub name: String,
    pub project_work: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PhoneApp {
    pub hub_name: String,
    pub url: String,
    pub code: String,
    pub expires_at: i64,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferState {
    #[default]
    Running,
    Done,
    RollingBack,
    RolledBack,
    WaitingToUndo,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferStepName {
    #[default]
    Check,
    Pause,
    Backup,
    SwitchOff,
    Copy,
    Start,
    Connect,
    #[serde(other)]
    Unknown,
}

impl TransferStepName {
    pub const ALL: [Self; 7] = [
        Self::Check,
        Self::Pause,
        Self::Backup,
        Self::SwitchOff,
        Self::Copy,
        Self::Start,
        Self::Connect,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Check => "Check",
            Self::Pause => "Pause",
            Self::Backup => "Back up",
            Self::Copy => "Copy",
            Self::SwitchOff => "Switch off workers here",
            Self::Start => "Start the hub",
            Self::Connect => "Connect",
            Self::Unknown => "Step",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferStepState {
    #[default]
    Waiting,
    Running,
    Done,
    Failed,
    Undone,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TransferStep {
    pub name: TransferStepName,
    pub state: TransferStepState,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TransferProblem {
    pub step: TransferStepName,
    pub what: String,
    pub fix: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TransferStatus {
    pub id: String,
    pub node_id: String,
    pub target: String,
    pub state: TransferState,
    pub steps: Vec<TransferStep>,
    pub failure: Option<TransferProblem>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TransferCheck {
    pub name: String,
    pub ok: bool,
    pub detail: String,
    pub fix: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TransferReport {
    pub node_id: String,
    pub target: String,
    pub checks: Vec<TransferCheck>,
    pub warnings: Vec<String>,
}

impl TransferReport {
    pub fn passed(&self) -> bool {
        !self.checks.is_empty() && self.checks.iter().all(|check| check.ok)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TransferAsk {
    pub node_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TransferOverview {
    pub status: Option<TransferStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HubWorkerView {
    pub id: String,
    pub name: String,
    pub status: crate::WorkerNodeStatus,
    pub enabled: bool,
    pub no_project_work: bool,
    pub active_slots: u32,
    pub max_slots: u32,
    pub providers: Vec<String>,
    pub last_seen_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HeldWorker {
    pub id: String,
    pub name: String,
    pub unfinished_threads: u32,
    pub waiting_for: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HubWorkersResponse {
    pub hub_name: String,
    pub reachable: bool,
    pub as_of: Option<String>,
    pub workers: Vec<HubWorkerView>,
    #[serde(default)]
    pub held: Vec<HeldWorker>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HubUpdateState {
    #[default]
    UpToDate,
    Building,
    Rehearsing,
    NeedsApproval,
    WaitingForIdle,
    Restarting,
    Failed,
    RolledBack,
    Offline,
    CustomBuild,
    Unsupported,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HubUpdateStatus {
    pub hub_name: String,
    pub follow_main: bool,
    pub state: HubUpdateState,
    pub running_commit: Option<String>,
    pub target_commit: Option<String>,
    pub last_checked_at: Option<String>,
    pub waiting_since: Option<String>,
    pub detail: Option<String>,
    pub error: Option<String>,
    pub failed_commit: Option<String>,
    pub rolled_back_from: Option<String>,
}

impl Default for HubUpdateStatus {
    fn default() -> Self {
        Self {
            hub_name: String::new(),
            follow_main: true,
            state: HubUpdateState::default(),
            running_commit: None,
            target_commit: None,
            last_checked_at: None,
            waiting_since: None,
            detail: None,
            error: None,
            failed_commit: None,
            rolled_back_from: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HubUpdateAction {
    Check,
    UpdateNow,
    Retry,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubUpdateAsk {
    pub action: HubUpdateAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubUpdateSettings {
    pub follow_main: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubProjectWorkReq {
    pub no_project_work: bool,
}
