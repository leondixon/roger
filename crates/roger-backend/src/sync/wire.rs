use crate::coordination::orchestrator::spawn::SpawnTaskRequest;
use crate::models::{ApprovalRequestRecord, PermissionRequestEvent};
use roger_sync::{Change, Page, Refusal};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PULL_ROUTE: &str = "/api/sync/pull";
pub const PUSH_ROUTE: &str = "/api/sync/push";
pub const RUN_ROUTE: &str = "/api/sync/run";
pub const START_ROUTE: &str = "/api/sync/start";
pub const FILES_ROUTE: &str = "/api/sync/files";
pub const PHONE_APP_ROUTE: &str = "/api/sync/phone-app";
pub const REPO_UPDATED_ROUTE: &str = "/api/sync/repo-updated";
pub const REQUEST_HEADER: &str = "x-roger-synced-request";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Caller {
    pub machine: String,
    pub name: String,
    pub schema: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PullAsk {
    #[serde(flatten)]
    pub caller: Caller,
    pub since: i64,
    #[serde(default)]
    pub marks: Marks,
    #[serde(default)]
    pub asks_seen: String,
    #[serde(default)]
    pub repo_updates_since: u64,
    #[serde(default)]
    pub wait: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoUpdatedSignal {
    pub seq: u64,
    pub project_id: String,
    pub base_branch: String,
    pub from_machine: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct RepoUpdatedAsk {
    #[serde(flatten)]
    pub caller: Caller,
    pub project_id: String,
    pub base_branch: String,
}

/// why: base64 by path, so the whole client arrives in one request or not at all.
pub type ClientFiles = std::collections::BTreeMap<String, String>;

#[derive(Serialize, Deserialize)]
pub struct PhoneAppAsk {
    #[serde(flatten)]
    pub caller: Caller,
    pub files: ClientFiles,
}

/// why: proof that the hub's database still holds what it last told this Mac.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Marks {
    pub pull: String,
    pub push: String,
}

/// why: questions from running agents live in memory at home, so they travel beside the rows.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Asks {
    #[serde(default)]
    pub permissions: Vec<PermissionRequestEvent>,
    #[serde(default)]
    pub approvals: Vec<ApprovalRequestRecord>,
}

impl Asks {
    pub fn mark(&self) -> String {
        let ids = self.permissions.iter().map(|p| p.id.as_str());
        ids.chain(self.approvals.iter().map(|a| a.id.as_str()))
            .collect::<Vec<_>>()
            .join(",")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MachineSeen {
    pub id: String,
    pub name: String,
    pub last_seen_at: Option<String>,
    #[serde(default)]
    pub this: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PullReply {
    /// why: this hub was restored from a backup, so both sides have to compare everything again.
    pub lost_track: bool,
    pub mark: String,
    pub hub: String,
    pub hub_name: String,
    pub page: Page,
    pub asks: Asks,
    pub asks_mark: String,
    pub machines: Vec<MachineSeen>,
    #[serde(default)]
    pub repo_updates_seq: u64,
    #[serde(default)]
    pub repo_updates: Vec<RepoUpdatedSignal>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct PushAsk {
    #[serde(flatten)]
    pub caller: Caller,
    pub pulled: i64,
    #[serde(default)]
    pub marks: Marks,
    pub changes: Vec<Change>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct PushReply {
    pub lost_track: bool,
    pub mark: String,
    pub refusals: Vec<Refusal>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub id: String,
    pub from: String,
    pub task_id: String,
    pub method: String,
    pub path: String,
    pub body: Value,
    /// why: what the person saw when they acted, so a later change at home is noticed.
    #[serde(default)]
    pub seen: Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeState {
    Running,
    Done,
    Failed,
    Clash,
    Held,
    Gone,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    pub state: OutcomeState,
    #[serde(default)]
    pub status: Option<u16>,
    #[serde(default)]
    pub body: Value,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct RunAsk {
    #[serde(flatten)]
    pub caller: Caller,
    pub request: Request,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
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
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct SyncStatus {
    pub on: bool,
    pub hub_name: Option<String>,
    pub state: SyncState,
    pub detail: Option<String>,
    pub waiting: i64,
    pub last_synced_at: Option<String>,
    pub clashes: i64,
    pub machines: Vec<MachineSeen>,
}

/// why: the id lets a repeated ask, after a lost answer, find the thread instead of making another.
#[derive(Debug, Serialize, Deserialize)]
pub struct StartAsk {
    #[serde(flatten)]
    pub caller: Caller,
    pub id: String,
    pub thread: SpawnTaskRequest,
}
