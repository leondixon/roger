use super::forms::field;
use crate::client::{validate_hub_address, HubProbeOutcome};
use crate::effect::HubEffect;
use crate::logic::integrations::dates::parse_iso_ms;
use crate::{AppState, BackendEffect};
use roger_core::{SettingsSection, UiCommand};
use roger_protocol::{
    HeldWorker, HubCommand, HubInfo, HubSetup, HubUpdateStatus, HubWorkerView, HubWorkersResponse,
    MachineRole, SyncState, SyncStatus, TransferReport, TransferStatus, WorkerCommand,
};
use serde::{Deserialize, Serialize};

pub const ACTION_TEST: &str = "hub:test";
pub const ACTION_CONNECT: &str = "hub:connect";
pub const ACTION_DISCONNECT: &str = "hub:disconnect";
pub const ACTION_PAIR_PHONE: &str = "hub:pair-phone";
pub const ACTION_PAIR_MAC: &str = "hub:pair-mac";
pub const ACTION_REVOKE_DEVICE_PREFIX: &str = "hub:revoke-device:";
pub const ACTION_SETUP_OPEN: &str = "hub:setup-open";
pub const ACTION_SETUP_CLOSE: &str = "hub:setup-close";
pub const ACTION_SETUP_TOGGLE_PROJECT_WORK: &str = "hub:setup-toggle-project-work";
pub const ACTION_SETUP_SUBMIT: &str = "hub:setup-submit";
pub const ACTION_STOP_SETUP: &str = "hub:stop-setup";
pub const ACTION_CONNECT_OPEN: &str = "hub:connect-open";
pub const ACTION_MEMBER_PAIR_TOGGLE: &str = "hub:member-pair-toggle";
pub const ACTION_AWAY_START_LOCAL: &str = "hub:away-start-local";
pub const ACTION_AWAY_DISMISS: &str = "hub:away-dismiss";

/// why: names the hub itself, wherever this window is; the backend sends the thread there.
pub const HUB_NODE: &str = "hub";

pub const HUB_CHECK_INTERVAL_SECS: u64 = 30;
pub const HUB_CHECK_MAX_BACKOFF_SECS: u64 = 300;
pub const HUB_SYNC_VISIBLE_INTERVAL_SECS: u64 = 5;
pub const HUB_SYNC_BACKGROUND_INTERVAL_SECS: u64 = 60;
const HUB_UPDATE_VISIBLE_POLL_MS: i64 = 5_000;
const HUB_UPDATE_BACKGROUND_POLL_MS: i64 = 300_000;

pub fn hub_check_delay_secs(consecutive_failures: u32) -> u64 {
    if consecutive_failures == 0 {
        HUB_CHECK_INTERVAL_SECS
    } else {
        let shift = consecutive_failures.min(4);
        HUB_CHECK_INTERVAL_SECS
            .saturating_mul(1u64 << shift)
            .min(HUB_CHECK_MAX_BACKOFF_SECS)
    }
}

pub fn format_last_seen(elapsed_ms: i64) -> String {
    let secs = (elapsed_ms.max(0)) / 1_000;
    if secs < 60 {
        "just now".to_string()
    } else if secs < 3_600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{}h ago", secs / 3_600)
    } else {
        format!("{}d ago", secs / 86_400)
    }
}

pub fn format_sync_ago(elapsed_ms: i64) -> String {
    let secs = (elapsed_ms.max(0)) / 1_000;
    if secs < 60 {
        "just now".to_string()
    } else if secs < 3_600 {
        let mins = secs / 60;
        if mins == 1 {
            "1 minute ago".to_string()
        } else {
            format!("{mins} minutes ago")
        }
    } else if secs < 86_400 {
        let hours = secs / 3_600;
        if hours == 1 {
            "1 hour ago".to_string()
        } else {
            format!("{hours} hours ago")
        }
    } else {
        let days = secs / 86_400;
        if days == 1 {
            "1 day ago".to_string()
        } else {
            format!("{days} days ago")
        }
    }
}

fn changes_phrase(count: u64) -> String {
    if count == 1 {
        "1 change".to_string()
    } else {
        format!("{count} changes")
    }
}

fn append_clashes(text: &mut String, clashes: u64) {
    if clashes == 0 {
        return;
    }
    if !text.is_empty() && !text.ends_with(['.', '?', '!', '…']) {
        text.push('.');
    }
    if clashes == 1 {
        text.push_str(" 1 thread needs you to choose a version.");
    } else {
        text.push_str(&format!(" {clashes} threads need you to choose a version."));
    }
}

pub fn sync_status_line(
    sync: &SyncStatus,
    fallback_name: Option<&str>,
    now_ms: i64,
) -> (HubStatusTone, String) {
    let name = sync
        .hub_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| fallback_name.map(str::trim).filter(|s| !s.is_empty()));
    let (mut tone, mut text) = match sync.state {
        SyncState::UpToDate => {
            let target = name.unwrap_or("the hub");
            if sync.waiting > 0 {
                (
                    HubStatusTone::Neutral,
                    format!("Sending {} to {target}", changes_phrase(sync.waiting)),
                )
            } else {
                (HubStatusTone::Success, format!("In step with {target}"))
            }
        }
        SyncState::Syncing => {
            let target = name.unwrap_or("the hub");
            if sync.waiting > 0 {
                (
                    HubStatusTone::Neutral,
                    format!("Sending {} to {target}", changes_phrase(sync.waiting)),
                )
            } else {
                (HubStatusTone::Neutral, format!("Syncing with {target}…"))
            }
        }
        SyncState::Connecting => {
            let target = name.unwrap_or("the hub");
            (HubStatusTone::Neutral, format!("Connecting to {target}…"))
        }
        SyncState::Unreachable => {
            let mut parts = match name {
                Some(n) => format!("{n} can't be reached."),
                None => "Hub can't be reached.".to_string(),
            };
            if sync.waiting == 1 {
                parts.push_str(" 1 change is waiting and will sync later.");
            } else if sync.waiting > 1 {
                parts.push_str(&format!(
                    " {} changes are waiting and will sync later.",
                    sync.waiting
                ));
            }
            if let Some(synced_ms) = sync.last_synced_at.as_deref().and_then(parse_iso_ms) {
                let age = format_sync_ago((now_ms - synced_ms).max(0));
                parts.push_str(&format!(" Last synced {age}."));
            }
            (HubStatusTone::Warning, parts)
        }
        SyncState::Refused => {
            let detail = sync
                .detail
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Hub refused the connection.");
            (HubStatusTone::Danger, detail.to_string())
        }
        SyncState::NeedsUpdate => {
            let detail = sync
                .detail
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Update Roger to sync.");
            (HubStatusTone::Warning, detail.to_string())
        }
        SyncState::Off => (HubStatusTone::Neutral, "Not connected".to_string()),
        SyncState::Unknown => {
            let detail = sync
                .detail
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(detail) = detail {
                (HubStatusTone::Neutral, detail.to_string())
            } else if sync.waiting > 0 {
                let target = name.unwrap_or("the hub");
                (
                    HubStatusTone::Neutral,
                    format!("Sending {} to {target}", changes_phrase(sync.waiting)),
                )
            } else {
                let target = name.unwrap_or("the hub");
                (HubStatusTone::Neutral, format!("Connected to {target}"))
            }
        }
    };
    if sync.clashes > 0 {
        append_clashes(&mut text, sync.clashes);
        if matches!(tone, HubStatusTone::Success | HubStatusTone::Neutral) {
            tone = HubStatusTone::Warning;
        }
    }
    (tone, text)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HubBusy {
    Testing,
    Connecting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HubStatusTone {
    Neutral,
    Success,
    Warning,
    Danger,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum HubStatus {
    #[default]
    NotConnected,
    Connected {
        name: String,
    },
    Reached {
        name: String,
    },
    Unreachable,
    TimedOut,
    WrongToken,
    OlderBackend,
    NotAHub {
        name: String,
    },
    InvalidAddress(String),
    SecretStoreError(String),
    Refused(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HubState {
    pub connected: bool,
    pub hub_name: Option<String>,
    pub machine_id: Option<String>,
    pub version: Option<String>,
    pub commit: Option<String>,
    pub last_seen_ms: Option<i64>,
    pub has_saved_token: bool,
    pub busy: Option<HubBusy>,
    pub status: HubStatus,
    /// why: tracks which address owns the typed or saved token so changing the address clears it.
    pub token_for_address: Option<String>,
    pub sync_status: Option<SyncStatus>,
    pub sync_unsupported: bool,
    pub sync_refused_non_loopback: bool,
    pub workers: Vec<HubWorkerView>,
    pub workers_hub_name: Option<String>,
    pub workers_reachable: Option<bool>,
    pub workers_as_of: Option<String>,
    pub held: Vec<HeldWorker>,
    pub no_project_work: bool,
    pub update: Option<HubUpdateStatus>,
    pub setup_open: bool,
    pub setup_project_work: bool,
    pub setup_error: Option<String>,
    pub stop_error: Option<String>,
    pub member_pair_open: bool,
    pub connect_open: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubEvent {
    TokenStatus {
        saved: Result<bool, String>,
    },
    TestFinished {
        address: String,
        outcome: HubProbeOutcome,
        at_ms: i64,
    },
    ConnectFinished {
        address: String,
        outcome: HubProbeOutcome,
        saved_token: bool,
        at_ms: i64,
    },
    HealthCheck {
        outcome: HubProbeOutcome,
        at_ms: i64,
    },
    SyncStatusUpdated {
        status: SyncStatus,
    },
    SyncUnsupported,
    SyncRefusedNonLoopback,
    TransferChecked {
        node_id: String,
        result: Result<TransferReport, String>,
    },
    TransferStarted {
        result: Result<TransferStatus, String>,
    },
    TransferStatusLoaded {
        status: TransferStatus,
    },
    TransferAdopted {
        address: String,
        info: Option<HubInfo>,
        target: String,
        at_ms: i64,
    },
    TransferSaveFailed {
        message: String,
    },
    TransferSettled,
}

impl HubState {
    pub fn is_unreachable(&self) -> bool {
        self.workers_reachable == Some(false)
            || (self.connected
                && (matches!(
                    self.status,
                    HubStatus::Unreachable | HubStatus::TimedOut | HubStatus::Refused(_)
                ) || self.sync_status.as_ref().is_some_and(|sync| {
                    matches!(sync.state, SyncState::Unreachable | SyncState::Refused)
                })))
    }

    pub fn status_line(&self, now_ms: i64) -> (HubStatusTone, String) {
        if self.busy == Some(HubBusy::Testing) {
            return (HubStatusTone::Neutral, "Testing…".to_string());
        }
        if self.busy == Some(HubBusy::Connecting) {
            return (HubStatusTone::Neutral, "Connecting…".to_string());
        }
        if self.connected
            && !matches!(
                self.status,
                HubStatus::InvalidAddress(_)
                    | HubStatus::SecretStoreError(_)
                    | HubStatus::Refused(_)
                    | HubStatus::WrongToken
                    | HubStatus::NotAHub { .. }
                    | HubStatus::OlderBackend
            )
        {
            if self.sync_unsupported {
                return (HubStatusTone::Warning, "Update Roger to sync.".to_string());
            }
            if self.sync_refused_non_loopback {
                return (
                    HubStatusTone::Warning,
                    "Syncing requires a local Roger backend.".to_string(),
                );
            }
            if let Some(sync) = &self.sync_status {
                if sync.on || sync.state != SyncState::Off {
                    return sync_status_line(sync, self.hub_name.as_deref(), now_ms);
                }
            }
        }
        match &self.status {
            HubStatus::NotConnected => (HubStatusTone::Neutral, "Not connected".to_string()),
            HubStatus::Connected { name } => (
                HubStatusTone::Success,
                if name.is_empty() {
                    "Connected".to_string()
                } else {
                    format!("Connected to {name}")
                },
            ),
            HubStatus::Reached { name } => (
                HubStatusTone::Success,
                if name.is_empty() {
                    "Reached hub".to_string()
                } else {
                    format!("Reached {name}")
                },
            ),
            HubStatus::WrongToken => (HubStatusTone::Danger, "Wrong token".to_string()),
            HubStatus::OlderBackend => (
                HubStatusTone::Warning,
                "Older Roger backend (no hub support)".to_string(),
            ),
            HubStatus::NotAHub { name } => (
                HubStatusTone::Warning,
                if name.is_empty() {
                    "That backend isn't running as a hub".to_string()
                } else {
                    format!("{name} isn't running as a hub")
                },
            ),
            HubStatus::InvalidAddress(message) => (HubStatusTone::Danger, message.clone()),
            HubStatus::Refused(message) | HubStatus::SecretStoreError(message) => {
                (HubStatusTone::Danger, message.clone())
            }
            HubStatus::Unreachable | HubStatus::TimedOut => {
                if self.connected {
                    if let Some(name) = self.hub_name.as_deref().filter(|s| !s.is_empty()) {
                        let text = match self.last_seen_ms {
                            Some(last) => {
                                let age = format_last_seen((now_ms - last).max(0));
                                format!("Can't reach {name}, last seen {age}")
                            }
                            None => format!("Can't reach {name}"),
                        };
                        return (HubStatusTone::Warning, text);
                    }
                }
                if matches!(self.status, HubStatus::TimedOut) {
                    (HubStatusTone::Warning, "Hub timed out".to_string())
                } else {
                    (HubStatusTone::Warning, "Can't reach hub".to_string())
                }
            }
        }
    }
}

fn hub_label(name: &str) -> String {
    match name.trim() {
        "" => "Hub".to_string(),
        name => format!("{name} (hub)"),
    }
}

fn address_key(raw: &str) -> String {
    validate_hub_address(raw).unwrap_or_else(|_| raw.trim().to_string())
}

impl AppState {
    pub(crate) fn restore_hub_from_prefs(&mut self) {
        if self.connection.is_demo() {
            self.features.settings.hub = HubState {
                update: self.features.settings.hub.update.take(),
                ..HubState::default()
            };
            return;
        }
        let saved = &self.prefs.hub;
        let connected = saved.connected && saved.address.is_some();
        let status = if connected {
            match saved.hub_name.as_deref().filter(|s| !s.is_empty()) {
                Some(name) => HubStatus::Connected {
                    name: name.to_string(),
                },
                None => HubStatus::NotConnected,
            }
        } else {
            HubStatus::NotConnected
        };
        self.features.settings.hub = HubState {
            connected,
            hub_name: saved.hub_name.clone(),
            machine_id: None,
            version: None,
            commit: None,
            last_seen_ms: saved.last_seen_ms,
            has_saved_token: self.features.settings.hub.has_saved_token,
            busy: None,
            status,
            token_for_address: saved.address.clone(),
            sync_status: None,
            sync_unsupported: false,
            sync_refused_non_loopback: false,
            workers: std::mem::take(&mut self.features.settings.hub.workers),
            workers_hub_name: self.features.settings.hub.workers_hub_name.take(),
            workers_reachable: self.features.settings.hub.workers_reachable,
            workers_as_of: self.features.settings.hub.workers_as_of.take(),
            held: std::mem::take(&mut self.features.settings.hub.held),
            no_project_work: false,
            update: self.features.settings.hub.update.take(),
            setup_open: false,
            setup_project_work: false,
            setup_error: None,
            stop_error: None,
            member_pair_open: false,
            connect_open: false,
        };
    }

    pub fn machine_role(&self) -> MachineRole {
        match self.this_machine.role {
            MachineRole::NotSetUp => {
                if self.this_machine.hub {
                    MachineRole::Hub
                } else if self.features.settings.hub.connected {
                    MachineRole::Member
                } else {
                    MachineRole::NotSetUp
                }
            }
            other => other,
        }
    }

    pub fn effective_hub_name(&self) -> Option<&str> {
        let hub = &self.features.settings.hub;
        hub.hub_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                hub.workers_hub_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .or_else(|| {
                hub.sync_status
                    .as_ref()
                    .and_then(|s| s.hub_name.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
    }

    pub fn is_member_hub_away(&self) -> bool {
        if self.connection.is_demo() || self.machine_role() != MachineRole::Member {
            return false;
        }
        let hub = &self.features.settings.hub;
        hub.workers_reachable == Some(false)
            || matches!(
                hub.status,
                HubStatus::Unreachable | HubStatus::TimedOut | HubStatus::Refused(_)
            )
            || hub.sync_status.as_ref().is_some_and(|sync| {
                matches!(sync.state, SyncState::Unreachable | SyncState::Refused)
            })
    }

    pub(crate) fn apply_hub_workers(&mut self, roster: HubWorkersResponse) {
        let hub = &mut self.features.settings.hub;
        let name = roster.hub_name.trim();
        hub.workers_hub_name = (!name.is_empty()).then(|| name.to_string());
        if !name.is_empty() && hub.hub_name.as_deref().is_none_or(|n| n.trim().is_empty()) {
            hub.hub_name = Some(name.to_string());
        }
        let unprobed_startup = self.this_machine.role != MachineRole::Member
            && !roster.reachable
            && name.is_empty()
            && roster.as_of.is_none();
        if !unprobed_startup {
            hub.workers_reachable = Some(roster.reachable);
        }
        hub.workers_as_of = roster.as_of;
        hub.workers = roster.workers;
        hub.held = roster.held;
    }

    pub(crate) fn apply_hub_info(&mut self, info: HubInfo, refresh: bool) {
        let became_hub = info.role == MachineRole::Hub || info.hub;
        self.this_machine = info;
        let is_member = self.machine_role() == MachineRole::Member;
        let hub = &mut self.features.settings.hub;
        hub.setup_open = false;
        hub.setup_error = None;
        hub.stop_error = None;
        if !is_member {
            hub.member_pair_open = false;
        }
        if refresh {
            self.enqueue(WorkerCommand::List {});
            self.enqueue(HubCommand::Workers {});
            if became_hub {
                self.enqueue(HubCommand::Devices {});
            }
        }
    }

    fn pair_phone(&mut self) -> Option<BackendEffect> {
        if !self.can_pair_phone() {
            return None;
        }
        self.features.settings.phone_app = None;
        self.request(HubCommand::OpenPhoneApp {})
    }

    fn pair_mac(&mut self) -> Option<BackendEffect> {
        if !self.can_pair_phone() {
            return None;
        }
        self.features.settings.mac_pairing = None;
        self.request(HubCommand::PairMac {})
    }

    fn revoke_device(&mut self, id: &str) -> Option<BackendEffect> {
        if !self.can_pair_phone() {
            return None;
        }
        self.devices.retain(|device| device.id != id);
        self.request(HubCommand::RevokeDevice { id: id.to_string() })
    }

    pub(crate) fn apply_hub_project_work(&mut self, info: HubInfo) {
        self.features.settings.hub.no_project_work = info.no_project_work;
        if self.this_machine.hub {
            self.this_machine.no_project_work = info.no_project_work;
            if let Some(settings) = &mut self.settings {
                settings.local_no_project_work = info.no_project_work;
            }
        }
    }

    pub(crate) fn load_hub_devices(&mut self) {
        if self.can_pair_phone() {
            self.enqueue(HubCommand::Devices {});
        }
    }

    pub(crate) fn load_hub_update(&mut self) {
        if self.connection.is_connected()
            && matches!(
                self.machine_role(),
                MachineRole::Hub | MachineRole::Member
            )
        {
            self.enqueue(HubCommand::UpdateStatus {});
        }
    }

    /// why: only the hub's own windows get `hub:update_changed`, so a member has to ask again.
    pub(crate) fn poll_hub_update(&mut self) {
        if self.machine_role() != MachineRole::Member {
            return;
        }
        let every_ms = if self.is_hub_section_visible() {
            HUB_UPDATE_VISIBLE_POLL_MS
        } else {
            HUB_UPDATE_BACKGROUND_POLL_MS
        };
        if self.poll_due("hub-update", every_ms) {
            self.load_hub_update();
        }
    }

    pub fn can_pair_phone(&self) -> bool {
        self.connection.is_connected()
            && !self.hub_transfer_locked()
            && matches!(
                self.machine_role(),
                MachineRole::Hub | MachineRole::Member
            )
    }

    pub fn this_machine_label(&self) -> String {
        if self.machine_role() == MachineRole::Hub {
            hub_label(&self.this_machine.name)
        } else {
            "This Mac".to_string()
        }
    }

    pub fn away_hub_label(&self) -> Option<String> {
        (self.machine_role() == MachineRole::Member)
            .then(|| hub_label(self.effective_hub_name().unwrap_or_default()))
    }

    pub fn is_hub_node(&self, node_id: &str) -> bool {
        node_id == HUB_NODE
            || (self.machine_role() == MachineRole::Hub && node_id.eq_ignore_ascii_case("local"))
    }

    pub fn offers_hub(&self) -> bool {
        match self.machine_role() {
            MachineRole::Hub => !self.settings.as_ref().is_some_and(|s| s.local_no_project_work),
            MachineRole::Member => !self.features.settings.hub.no_project_work,
            _ => false,
        }
    }

    pub fn launcher_node_id(&self) -> Option<&str> {
        self.features
            .composer
            .node_id
            .as_deref()
            .filter(|id| self.offers_hub() || !self.is_hub_node(id))
    }

    pub fn can_choose_machine(&self) -> bool {
        !self.workers.is_empty()
            || !self.features.settings.hub.workers.is_empty()
            || self.machine_role() == MachineRole::Hub
            || self.away_hub_label().is_some()
    }

    pub fn is_hub_section_visible(&self) -> bool {
        if !self.settings_open {
            return false;
        }
        let query = self.settings_search_text.trim();
        if query.is_empty() {
            return self.settings_section == SettingsSection::Workers;
        }
        let haystack = "hub keeps this mac's threads in step with a roger that is always on each thread still runs on the mac it was started on sync remote tailscale address token connect disconnect status workers transfer always-on move mac mini pair phone app mobile site devices revoke pair mac update follow main commit build";
        query
            .split_whitespace()
            .all(|term| haystack.contains(&term.to_ascii_lowercase()))
    }

    pub(crate) fn apply_hub_action(&mut self, action: &str) -> Option<BackendEffect> {
        match action {
            ACTION_TEST => self.hub_test(),
            ACTION_CONNECT => self.hub_connect(),
            ACTION_DISCONNECT => self.hub_disconnect(),
            ACTION_PAIR_PHONE => self.pair_phone(),
            ACTION_PAIR_MAC => self.pair_mac(),
            ACTION_SETUP_OPEN => self.open_hub_setup(),
            ACTION_SETUP_CLOSE => {
                self.features.settings.hub.setup_open = false;
                self.features.settings.hub.setup_error = None;
                None
            }
            ACTION_SETUP_TOGGLE_PROJECT_WORK => {
                let on = &mut self.features.settings.hub.setup_project_work;
                *on = !*on;
                None
            }
            ACTION_SETUP_SUBMIT => self.submit_hub_setup(),
            ACTION_STOP_SETUP => self.stop_hub_setup(),
            ACTION_CONNECT_OPEN => {
                self.features.settings.hub.setup_open = false;
                self.features.settings.hub.connect_open = true;
                Some(BackendEffect::Ui(UiCommand::Focus {
                    id: field::HUB_ADDRESS.to_string(),
                }))
            }
            ACTION_MEMBER_PAIR_TOGGLE => {
                if !self.is_member_hub_away() {
                    let open = &mut self.features.settings.hub.member_pair_open;
                    *open = !*open;
                }
                None
            }
            ACTION_AWAY_START_LOCAL => self.start_hub_away_on_local(),
            ACTION_AWAY_DISMISS => {
                self.dismiss_hub_away_prompt();
                None
            }
            _ if action.starts_with(ACTION_REVOKE_DEVICE_PREFIX) => {
                self.revoke_device(&action[ACTION_REVOKE_DEVICE_PREFIX.len()..])
            }
            _ => self.apply_transfer_action(action),
        }
    }

    fn open_hub_setup(&mut self) -> Option<BackendEffect> {
        let default_name = self.this_machine.name.trim().to_string();
        self.features
            .shell
            .fields
            .insert(field::HUB_SETUP_NAME.to_string(), default_name);
        let project_work = self
            .compute
            .as_ref()
            .is_none_or(|compute| compute.ram_total_gb >= 15.0);
        let hub = &mut self.features.settings.hub;
        hub.setup_project_work = project_work;
        hub.setup_error = None;
        hub.setup_open = true;
        Some(BackendEffect::Ui(UiCommand::Focus {
            id: field::HUB_SETUP_NAME.to_string(),
        }))
    }

    fn submit_hub_setup(&mut self) -> Option<BackendEffect> {
        let name = self.field_text(field::HUB_SETUP_NAME).trim().to_string();
        if name.is_empty() {
            self.features.settings.hub.setup_error = Some("Enter a name for this hub.".to_string());
            return None;
        }
        self.features.settings.hub.setup_error = None;
        let project_work = self.features.settings.hub.setup_project_work;
        self.request(HubCommand::Setup {
            body: HubSetup { name, project_work },
        })
    }

    fn stop_hub_setup(&mut self) -> Option<BackendEffect> {
        if self.hub_transfer_locked() {
            return None;
        }
        self.features.settings.hub.stop_error = None;
        self.request(HubCommand::StopSetup {})
    }

    pub(crate) fn on_hub_address_changed(&mut self, text: String) -> Option<BackendEffect> {
        self.features
            .shell
            .fields
            .insert(field::HUB_ADDRESS.to_string(), text.clone());
        if self.connection.is_demo() {
            return None;
        }
        let hub = &self.features.settings.hub;
        let has_token =
            hub.has_saved_token || !self.field_text(field::HUB_TOKEN).is_empty();
        let owner = hub
            .token_for_address
            .as_deref()
            .or(self.prefs.hub.address.as_deref());
        let address_changed = owner.is_some_and(|prev| address_key(prev) != address_key(&text));

        if address_changed && (has_token || hub.connected) {
            self.features.shell.fields.remove(field::HUB_TOKEN);
            let was_connected = self.features.settings.hub.connected;
            let hub = &mut self.features.settings.hub;
            hub.has_saved_token = false;
            hub.token_for_address = None;
            hub.busy = None;
            hub.connected = false;
            hub.hub_name = None;
            hub.machine_id = None;
            hub.version = None;
            hub.commit = None;
            hub.last_seen_ms = None;
            hub.status = HubStatus::NotConnected;
            hub.sync_status = None;
            hub.sync_unsupported = false;
            hub.sync_refused_non_loopback = false;
            hub.workers.clear();
            hub.workers_hub_name = None;
            hub.workers_reachable = None;
            hub.workers_as_of = None;
            hub.held.clear();
            hub.member_pair_open = false;
            hub.no_project_work = false;
            hub.update = None;
            if was_connected {
                let next_addr = (!text.trim().is_empty()).then(|| text.trim().to_string());
                self.edit_prefs(|prefs| {
                    prefs.hub.address = next_addr;
                    prefs.hub.connected = false;
                    prefs.hub.hub_name = None;
                    prefs.hub.last_seen_ms = None;
                });
                return Some(BackendEffect::Hub(HubEffect::Disconnect));
            }
            return Some(BackendEffect::Hub(HubEffect::ClearToken));
        }

        if matches!(
            self.features.settings.hub.status,
            HubStatus::InvalidAddress(_)
        ) {
            self.features.settings.hub.status = HubStatus::NotConnected;
        }
        None
    }

    pub(crate) fn on_hub_token_changed(&mut self, text: String) {
        self.features
            .shell
            .fields
            .insert(field::HUB_TOKEN.to_string(), text.clone());
        if !text.is_empty() {
            let addr = self.settings_field(field::HUB_ADDRESS).trim().to_string();
            if !addr.is_empty() {
                self.features.settings.hub.token_for_address = Some(addr);
            }
        }
    }

    fn hub_typed_token(&self) -> Option<String> {
        let token = self.field_text(field::HUB_TOKEN).trim().to_string();
        (!token.is_empty()).then_some(token)
    }

    fn hub_test(&mut self) -> Option<BackendEffect> {
        if self.connection.is_demo() {
            self.features.settings.hub.status = HubStatus::NotConnected;
            return None;
        }
        let raw = self.settings_field(field::HUB_ADDRESS).to_string();
        let address = match validate_hub_address(&raw) {
            Ok(address) => address,
            Err(message) => {
                self.features.settings.hub.status = HubStatus::InvalidAddress(message);
                return None;
            }
        };
        self.features
            .shell
            .fields
            .insert(field::HUB_ADDRESS.to_string(), address.clone());
        let token = self.hub_typed_token();
        self.features.settings.hub.busy = Some(HubBusy::Testing);
        Some(BackendEffect::Hub(HubEffect::Test { address, token }))
    }

    fn hub_connect(&mut self) -> Option<BackendEffect> {
        if self.hub_transfer_locked() {
            return None;
        }
        if self.connection.is_demo() {
            self.features.settings.hub.status = HubStatus::NotConnected;
            return None;
        }
        let raw = self.settings_field(field::HUB_ADDRESS).to_string();
        let address = match validate_hub_address(&raw) {
            Ok(address) => address,
            Err(message) => {
                self.features.settings.hub.status = HubStatus::InvalidAddress(message);
                return None;
            }
        };
        self.features
            .shell
            .fields
            .insert(field::HUB_ADDRESS.to_string(), address.clone());
        let token = self.hub_typed_token();
        self.features.settings.hub.busy = Some(HubBusy::Connecting);
        Some(BackendEffect::Hub(HubEffect::Connect { address, token }))
    }

    fn hub_disconnect(&mut self) -> Option<BackendEffect> {
        if self.connection.is_demo() {
            self.features.settings.hub = HubState::default();
            return None;
        }
        self.features.shell.fields.remove(field::HUB_TOKEN);
        self.dismiss_transfer();
        let hub = &mut self.features.settings.hub;
        hub.connected = false;
        hub.hub_name = None;
        hub.machine_id = None;
        hub.version = None;
        hub.commit = None;
        hub.last_seen_ms = None;
        hub.has_saved_token = false;
        hub.token_for_address = None;
        hub.busy = None;
        hub.status = HubStatus::NotConnected;
        hub.sync_status = None;
        hub.sync_unsupported = false;
        hub.sync_refused_non_loopback = false;
        hub.workers.clear();
        hub.workers_hub_name = None;
        hub.workers_reachable = None;
        hub.workers_as_of = None;
        hub.held.clear();
        hub.member_pair_open = false;
        hub.no_project_work = false;
        hub.update = None;
        self.edit_prefs(|prefs| {
            prefs.hub.connected = false;
            prefs.hub.hub_name = None;
            prefs.hub.last_seen_ms = None;
        });
        Some(BackendEffect::Hub(HubEffect::Disconnect))
    }

    pub(crate) fn adopt_hub(
        &mut self,
        address: String,
        info: HubInfo,
        saved_token: bool,
        at_ms: i64,
    ) {
        // why: once saved, drop the plaintext draft from UI state.
        self.features.shell.fields.remove(field::HUB_TOKEN);
        self.features
            .shell
            .fields
            .insert(field::HUB_ADDRESS.to_string(), address.clone());
        let hub = &mut self.features.settings.hub;
        hub.connected = true;
        hub.hub_name = Some(info.name.clone());
        hub.machine_id = Some(info.machine_id);
        hub.version = Some(info.version);
        hub.commit = info.commit;
        hub.no_project_work = info.no_project_work;
        hub.last_seen_ms = Some(at_ms);
        hub.has_saved_token = saved_token;
        hub.token_for_address = Some(address.clone());
        hub.status = HubStatus::Connected {
            name: info.name.clone(),
        };
        hub.sync_status = None;
        hub.sync_unsupported = false;
        hub.sync_refused_non_loopback = false;
        hub.update = None;
        self.edit_prefs(|prefs| {
            prefs.hub.address = Some(address);
            prefs.hub.connected = true;
            prefs.hub.hub_name = Some(info.name);
            prefs.hub.last_seen_ms = Some(at_ms);
        });
    }

    pub fn apply_hub_event(&mut self, event: HubEvent) {
        if self.connection.is_demo() {
            return;
        }
        match event {
            HubEvent::TokenStatus { saved: Ok(saved) } => {
                self.features.settings.hub.has_saved_token = saved;
                if saved {
                    self.features.settings.hub.token_for_address = self.prefs.hub.address.clone();
                }
            }
            HubEvent::TokenStatus { saved: Err(message) } => {
                self.features.settings.hub.has_saved_token = false;
                self.features.settings.hub.status = HubStatus::SecretStoreError(message);
            }
            HubEvent::TestFinished {
                address,
                outcome,
                at_ms,
            } => {
                self.features.settings.hub.busy = None;
                let same_connected = self.features.settings.hub.connected
                    && self.prefs.hub.address.as_deref() == Some(address.as_str());
                match outcome {
                    HubProbeOutcome::Connected(info) => {
                        if same_connected {
                            let hub = &mut self.features.settings.hub;
                            hub.hub_name = Some(info.name.clone());
                            hub.machine_id = Some(info.machine_id);
                            hub.version = Some(info.version);
                            hub.commit = info.commit;
                            hub.no_project_work = info.no_project_work;
                            hub.last_seen_ms = Some(at_ms);
                            hub.status = HubStatus::Connected { name: info.name.clone() };
                            self.edit_prefs(|prefs| {
                                prefs.hub.hub_name = Some(info.name);
                                prefs.hub.last_seen_ms = Some(at_ms);
                            });
                        } else {
                            self.features.settings.hub.status =
                                HubStatus::Reached { name: info.name };
                        }
                    }
                    other => {
                        self.features.settings.hub.status = status_from_failure(other);
                    }
                }
            }
            HubEvent::ConnectFinished {
                address,
                outcome,
                saved_token,
                at_ms,
            } => {
                self.features.settings.hub.busy = None;
                match outcome {
                    HubProbeOutcome::Connected(info) => {
                        self.adopt_hub(address, info, saved_token, at_ms);
                        self.load_hub_devices();
                        self.load_hub_update();
                    }
                    other => {
                        self.features.settings.hub.status = status_from_failure(other);
                    }
                }
            }
            HubEvent::HealthCheck { outcome, at_ms } => {
                if !self.features.settings.hub.connected {
                    return;
                }
                match outcome {
                    HubProbeOutcome::Connected(info) => {
                        let hub = &mut self.features.settings.hub;
                        let name_changed = hub.hub_name.as_deref() != Some(info.name.as_str());
                        hub.hub_name = Some(info.name.clone());
                        hub.machine_id = Some(info.machine_id);
                        hub.version = Some(info.version);
                        hub.commit = info.commit;
                        hub.no_project_work = info.no_project_work;
                        hub.last_seen_ms = Some(at_ms);
                        hub.status = HubStatus::Connected {
                            name: info.name.clone(),
                        };
                        if name_changed {
                            self.edit_prefs(|prefs| {
                                prefs.hub.hub_name = Some(info.name);
                                prefs.hub.last_seen_ms = Some(at_ms);
                            });
                        } else {
                            self.prefs.hub.last_seen_ms = Some(at_ms);
                        }
                    }
                    other => {
                        self.features.settings.hub.status = status_from_failure(other);
                    }
                }
            }
            HubEvent::SyncStatusUpdated { status } => {
                if !self.features.settings.hub.connected {
                    return;
                }
                let hub = &mut self.features.settings.hub;
                hub.sync_unsupported = false;
                hub.sync_refused_non_loopback = false;
                // why: sync status is only asked for once the saved token reads again.
                if matches!(hub.status, HubStatus::SecretStoreError(_)) {
                    hub.status = match hub.hub_name.clone() {
                        Some(name) => HubStatus::Connected { name },
                        None => HubStatus::NotConnected,
                    };
                }
                if let Some(name) = status
                    .hub_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    hub.hub_name = Some(name.to_string());
                    if matches!(
                        status.state,
                        SyncState::UpToDate | SyncState::Syncing | SyncState::Connecting
                    ) {
                        hub.status = HubStatus::Connected {
                            name: name.to_string(),
                        };
                    }
                }
                hub.sync_status = Some(status);
            }
            HubEvent::SyncUnsupported => {
                if !self.features.settings.hub.connected {
                    return;
                }
                let hub = &mut self.features.settings.hub;
                hub.sync_status = None;
                hub.sync_refused_non_loopback = false;
                hub.sync_unsupported = true;
            }
            HubEvent::SyncRefusedNonLoopback => {
                if !self.features.settings.hub.connected {
                    return;
                }
                let hub = &mut self.features.settings.hub;
                hub.sync_status = None;
                hub.sync_unsupported = false;
                hub.sync_refused_non_loopback = true;
            }
            HubEvent::TransferChecked { node_id, result } => {
                self.apply_transfer_checked(&node_id, result);
            }
            HubEvent::TransferStarted { result } => self.apply_transfer_started(result),
            HubEvent::TransferStatusLoaded { status } => self.apply_transfer_status(status),
            HubEvent::TransferAdopted {
                address,
                info,
                target,
                at_ms,
            } => self.adopt_transferred_hub(address, info, target, at_ms),
            HubEvent::TransferSaveFailed { message } => {
                self.features.settings.transfer.save_error = Some(message);
            }
            HubEvent::TransferSettled => self.features.settings.transfer.save_error = None,
        }
        self.sync_worker_alert();
        self.bump_rev();
    }

    pub(crate) fn refresh_hub_age(&self, previous_now_ms: i64) -> bool {
        if !self.settings_open {
            return false;
        }
        let hub = &self.features.settings.hub;
        if !hub.connected {
            return false;
        }
        if let Some(sync) = &hub.sync_status {
            if sync.state == SyncState::Unreachable {
                if let Some(synced_ms) = sync.last_synced_at.as_deref().and_then(parse_iso_ms) {
                    return format_sync_ago((previous_now_ms - synced_ms).max(0))
                        != format_sync_ago((self.now_ms - synced_ms).max(0));
                }
            }
        }
        if !matches!(hub.status, HubStatus::Unreachable | HubStatus::TimedOut) {
            return false;
        }
        let Some(last_seen) = hub.last_seen_ms else {
            return false;
        };
        format_last_seen((previous_now_ms - last_seen).max(0))
            != format_last_seen((self.now_ms - last_seen).max(0))
    }
}

fn status_from_failure(outcome: HubProbeOutcome) -> HubStatus {
    match outcome {
        HubProbeOutcome::Connected(info) => HubStatus::Connected { name: info.name },
        HubProbeOutcome::NotAHub { name } => HubStatus::NotAHub { name },
        HubProbeOutcome::WrongToken => HubStatus::WrongToken,
        HubProbeOutcome::OlderBackend => HubStatus::OlderBackend,
        HubProbeOutcome::TimedOut => HubStatus::TimedOut,
        HubProbeOutcome::Unreachable => HubStatus::Unreachable,
        HubProbeOutcome::InvalidAddress(message) => HubStatus::InvalidAddress(message),
        HubProbeOutcome::SecretStoreError(message) => HubStatus::SecretStoreError(message),
        HubProbeOutcome::Refused(message) => HubStatus::Refused(message),
    }
}
