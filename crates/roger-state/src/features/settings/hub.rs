use super::forms::field;
use crate::client::{validate_hub_address, HubProbeOutcome};
use crate::effect::HubEffect;
use crate::logic::integrations::dates::parse_iso_ms;
use crate::{AppState, BackendEffect};
use roger_core::SettingsSection;
use roger_protocol::{SyncState, SyncStatus};
use serde::{Deserialize, Serialize};

pub const ACTION_TEST: &str = "hub:test";
pub const ACTION_CONNECT: &str = "hub:connect";
pub const ACTION_DISCONNECT: &str = "hub:disconnect";

pub const HUB_CHECK_INTERVAL_SECS: u64 = 30;
pub const HUB_CHECK_MAX_BACKOFF_SECS: u64 = 300;
pub const HUB_SYNC_VISIBLE_INTERVAL_SECS: u64 = 5;
pub const HUB_SYNC_BACKGROUND_INTERVAL_SECS: u64 = 60;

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
    KeychainError,
    Refused(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HubState {
    pub connected: bool,
    pub hub_name: Option<String>,
    pub machine_id: Option<String>,
    pub version: Option<String>,
    pub last_seen_ms: Option<i64>,
    pub has_saved_token: bool,
    pub busy: Option<HubBusy>,
    pub status: HubStatus,
    /// why: tracks which address owns the typed or saved token so changing the address clears it.
    pub token_for_address: Option<String>,
    pub sync_status: Option<SyncStatus>,
    pub sync_unsupported: bool,
    pub sync_refused_non_loopback: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubEvent {
    TokenStatus {
        has_saved_token: bool,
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
}

impl HubState {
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
                    | HubStatus::KeychainError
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
            HubStatus::Refused(message) => (HubStatusTone::Danger, message.clone()),
            HubStatus::KeychainError => (
                HubStatusTone::Danger,
                "Couldn't access Keychain".to_string(),
            ),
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

fn address_key(raw: &str) -> String {
    validate_hub_address(raw).unwrap_or_else(|_| raw.trim().to_string())
}

impl AppState {
    pub(crate) fn restore_hub_from_prefs(&mut self) {
        if self.connection.is_demo() {
            self.features.settings.hub = HubState::default();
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
            last_seen_ms: saved.last_seen_ms,
            has_saved_token: self.features.settings.hub.has_saved_token,
            busy: None,
            status,
            token_for_address: saved.address.clone(),
            sync_status: None,
            sync_unsupported: false,
            sync_refused_non_loopback: false,
        };
    }

    pub fn is_hub_section_visible(&self) -> bool {
        if !self.settings_open {
            return false;
        }
        let query = self.settings_search_text.trim();
        if query.is_empty() {
            return self.settings_section == SettingsSection::Workers;
        }
        let haystack = "hub keeps this mac's threads in step with a roger that is always on each thread still runs on the mac it was started on sync remote tailscale address token connect disconnect status workers";
        query
            .split_whitespace()
            .all(|term| haystack.contains(&term.to_ascii_lowercase()))
    }

    pub(crate) fn apply_hub_action(&mut self, action: &str) -> Option<BackendEffect> {
        match action {
            ACTION_TEST => self.hub_test(),
            ACTION_CONNECT => self.hub_connect(),
            ACTION_DISCONNECT => self.hub_disconnect(),
            _ => None,
        }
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
            hub.last_seen_ms = None;
            hub.status = HubStatus::NotConnected;
            hub.sync_status = None;
            hub.sync_unsupported = false;
            hub.sync_refused_non_loopback = false;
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
        let hub = &mut self.features.settings.hub;
        hub.connected = false;
        hub.hub_name = None;
        hub.machine_id = None;
        hub.version = None;
        hub.last_seen_ms = None;
        hub.has_saved_token = false;
        hub.token_for_address = None;
        hub.busy = None;
        hub.status = HubStatus::NotConnected;
        hub.sync_status = None;
        hub.sync_unsupported = false;
        hub.sync_refused_non_loopback = false;
        self.edit_prefs(|prefs| {
            prefs.hub.connected = false;
            prefs.hub.hub_name = None;
            prefs.hub.last_seen_ms = None;
        });
        Some(BackendEffect::Hub(HubEffect::Disconnect))
    }

    pub fn apply_hub_event(&mut self, event: HubEvent) {
        if self.connection.is_demo() {
            return;
        }
        match event {
            HubEvent::TokenStatus { has_saved_token } => {
                self.features.settings.hub.has_saved_token = has_saved_token;
                if has_saved_token {
                    self.features.settings.hub.token_for_address = self.prefs.hub.address.clone();
                }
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
                        // why: once stored in Keychain, drop the plaintext draft from UI state.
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
                        hub.last_seen_ms = Some(at_ms);
                        hub.has_saved_token = saved_token;
                        hub.token_for_address = Some(address.clone());
                        hub.status = HubStatus::Connected {
                            name: info.name.clone(),
                        };
                        hub.sync_status = None;
                        hub.sync_unsupported = false;
                        hub.sync_refused_non_loopback = false;
                        self.edit_prefs(|prefs| {
                            prefs.hub.address = Some(address);
                            prefs.hub.connected = true;
                            prefs.hub.hub_name = Some(info.name);
                            prefs.hub.last_seen_ms = Some(at_ms);
                        });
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
        }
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
        HubProbeOutcome::KeychainError => HubStatus::KeychainError,
        HubProbeOutcome::Refused(message) => HubStatus::Refused(message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ConnectionStatus;
    use roger_core::UiAction;
    use roger_protocol::HubInfo;

    fn live() -> AppState {
        let mut state = AppState::empty_live("http://127.0.0.1:1", false);
        state.connection = ConnectionStatus::Connected;
        state.prefs_writable = true;
        state.now_ms = 1_000_000;
        state.take_effects();
        state
    }

    fn typed(state: &mut AppState, id: &str, text: &str) -> Option<BackendEffect> {
        state.apply_action(UiAction::InputChanged {
            id: id.into(),
            text: text.into(),
        })
    }

    fn hub_info(name: &str) -> HubInfo {
        HubInfo {
            hub: true,
            name: name.into(),
            machine_id: "m-1".into(),
            version: "0.1.0".into(),
            commit: Some("abc1234".into()),
        }
    }

    #[test]
    fn backoff_starts_at_30s_doubles_on_failure_and_caps_at_5m() {
        assert_eq!(hub_check_delay_secs(0), 30);
        assert_eq!(hub_check_delay_secs(1), 60);
        assert_eq!(hub_check_delay_secs(2), 120);
        assert_eq!(hub_check_delay_secs(3), 240);
        assert_eq!(hub_check_delay_secs(4), 300);
        assert_eq!(hub_check_delay_secs(9), 300);
    }

    #[test]
    fn last_seen_formats_elapsed_time_plainly() {
        assert_eq!(format_last_seen(0), "just now");
        assert_eq!(format_last_seen(59_999), "just now");
        assert_eq!(format_last_seen(60_000), "1m ago");
        assert_eq!(format_last_seen(180_000), "3m ago");
        assert_eq!(format_last_seen(7_200_000), "2h ago");
        assert_eq!(format_last_seen(172_800_000), "2d ago");
    }

    #[test]
    fn demo_mode_stays_not_connected_and_emits_no_effects() {
        let mut demo = AppState::demo();
        assert_eq!(
            demo.features.settings.hub.status_line(demo.now_ms),
            (HubStatusTone::Neutral, "Not connected".to_string())
        );
        assert_eq!(
            demo.apply_action(UiAction::Custom(ACTION_TEST.into())),
            None
        );
        assert_eq!(
            demo.apply_action(UiAction::Custom(ACTION_CONNECT.into())),
            None
        );
        assert_eq!(
            demo.apply_action(UiAction::Custom(ACTION_DISCONNECT.into())),
            None
        );
        assert!(demo.take_effects().is_empty());
        assert_eq!(demo.status_toast, None);
    }

    #[test]
    fn invalid_address_is_rejected_without_network_or_toasts() {
        let mut state = live();
        typed(&mut state, field::HUB_ADDRESS, "http://192.168.1.10:47821");
        let effect = state.apply_action(UiAction::Custom(ACTION_CONNECT.into()));
        assert_eq!(effect, None);
        let (tone, line) = state.features.settings.hub.status_line(state.now_ms);
        assert_eq!(tone, HubStatusTone::Danger);
        assert!(line.contains("100.64.0.0/10"), "{line}");
        assert_eq!(state.status_toast, None);
    }

    #[test]
    fn connect_strips_path_saves_only_address_in_prefs_and_redacts_token_debug() {
        let mut state = live();
        typed(
            &mut state,
            field::HUB_ADDRESS,
            "http://100.64.1.2:47821/api/hub/",
        );
        typed(&mut state, field::HUB_TOKEN, "secret-hub-token");
        let effect = state
            .apply_action(UiAction::Custom(ACTION_CONNECT.into()))
            .expect("connect effect");
        let debug = format!("{effect:?}");
        assert!(!debug.contains("secret-hub-token"), "{debug}");
        assert_eq!(
            effect,
            BackendEffect::Hub(HubEffect::Connect {
                address: "http://100.64.1.2:47821".into(),
                token: Some("secret-hub-token".into()),
            })
        );
        assert_eq!(
            state.settings_field(field::HUB_ADDRESS),
            "http://100.64.1.2:47821"
        );
        assert_eq!(
            state.features.settings.hub.status_line(state.now_ms).1,
            "Connecting…"
        );

        state.apply_hub_event(HubEvent::ConnectFinished {
            address: "http://100.64.1.2:47821".into(),
            outcome: HubProbeOutcome::Connected(hub_info("Mac Mini")),
            saved_token: true,
            at_ms: 1_000_000,
        });
        assert!(state.features.settings.hub.connected);
        assert!(state.features.settings.hub.has_saved_token);
        assert_eq!(state.field_text(field::HUB_TOKEN), "");
        assert_eq!(
            state.features.settings.hub.status_line(state.now_ms),
            (HubStatusTone::Success, "Connected to Mac Mini".to_string())
        );
        assert_eq!(state.status_toast, None);
        let serialized_prefs = serde_json::to_string(&state.prefs).unwrap();
        assert!(serialized_prefs.contains("http://100.64.1.2:47821"));
        assert!(!serialized_prefs.contains("secret-hub-token"));
        assert!(state.take_effects().contains(&BackendEffect::SavePrefs));
    }

    #[test]
    fn health_check_reports_unreachable_with_last_seen_and_wrong_token_without_toasts() {
        let mut state = live();
        state.apply_hub_event(HubEvent::ConnectFinished {
            address: "http://127.0.0.1:48331".into(),
            outcome: HubProbeOutcome::Connected(hub_info("Mac Mini")),
            saved_token: true,
            at_ms: 1_000_000,
        });
        state.now_ms = 1_180_000;
        state.apply_hub_event(HubEvent::HealthCheck {
            outcome: HubProbeOutcome::Unreachable,
            at_ms: 1_180_000,
        });
        assert_eq!(
            state.features.settings.hub.status_line(state.now_ms),
            (
                HubStatusTone::Warning,
                "Can't reach Mac Mini, last seen 3m ago".to_string()
            )
        );
        assert_eq!(state.status_toast, None);

        state.apply_hub_event(HubEvent::HealthCheck {
            outcome: HubProbeOutcome::WrongToken,
            at_ms: 1_240_000,
        });
        assert_eq!(
            state.features.settings.hub.status_line(state.now_ms),
            (HubStatusTone::Danger, "Wrong token".to_string())
        );
        assert_eq!(state.status_toast, None);

        state.apply_hub_event(HubEvent::TestFinished {
            address: "http://127.0.0.1:48331".into(),
            outcome: HubProbeOutcome::OlderBackend,
            at_ms: 1_250_000,
        });
        assert_eq!(
            state.features.settings.hub.status_line(state.now_ms),
            (
                HubStatusTone::Warning,
                "Older Roger backend (no hub support)".to_string()
            )
        );
    }

    #[test]
    fn changing_address_clears_old_token_and_disconnects() {
        let mut state = live();
        typed(&mut state, field::HUB_ADDRESS, "http://127.0.0.1:48331");
        typed(&mut state, field::HUB_TOKEN, "old-token");
        let effect = typed(&mut state, field::HUB_ADDRESS, "http://127.0.0.1:48332");
        assert_eq!(effect, Some(BackendEffect::Hub(HubEffect::ClearToken)));
        assert_eq!(state.field_text(field::HUB_TOKEN), "");
        assert!(!state.features.settings.hub.has_saved_token);

        state.apply_hub_event(HubEvent::ConnectFinished {
            address: "http://127.0.0.1:48332".into(),
            outcome: HubProbeOutcome::Connected(hub_info("Mac Mini")),
            saved_token: true,
            at_ms: 1_000_000,
        });
        assert!(state.features.settings.hub.connected);
        let effect = typed(&mut state, field::HUB_ADDRESS, "http://127.0.0.1:48333");
        assert_eq!(effect, Some(BackendEffect::Hub(HubEffect::Disconnect)));
        assert!(!state.features.settings.hub.connected);
        assert!(!state.features.settings.hub.has_saved_token);
        assert_eq!(
            state.features.settings.hub.status_line(state.now_ms).1,
            "Not connected"
        );
    }

    #[test]
    fn disconnect_clears_state_and_emits_disconnect_effect() {
        let mut state = live();
        state.apply_hub_event(HubEvent::ConnectFinished {
            address: "http://127.0.0.1:48331".into(),
            outcome: HubProbeOutcome::Connected(hub_info("Mac Mini")),
            saved_token: true,
            at_ms: 1_000_000,
        });
        state.take_effects();
        let effect = state.apply_action(UiAction::Custom(ACTION_DISCONNECT.into()));
        assert_eq!(effect, Some(BackendEffect::Hub(HubEffect::Disconnect)));
        assert!(!state.features.settings.hub.connected);
        assert!(!state.features.settings.hub.has_saved_token);
        assert!(!state.prefs.hub.connected);
        assert_eq!(
            state.features.settings.hub.status_line(state.now_ms).1,
            "Not connected"
        );
        assert!(state.take_effects().contains(&BackendEffect::SavePrefs));
    }

    #[test]
    fn sync_status_texts_cover_every_state_singular_plural_and_clashes() {
        let mut state = live();
        let synced_ms = parse_iso_ms("2026-12-27T10:00:00Z").unwrap();
        state.now_ms = synced_ms + 5 * 60_000;
        state.apply_hub_event(HubEvent::ConnectFinished {
            address: "http://127.0.0.1:48331".into(),
            outcome: HubProbeOutcome::Connected(hub_info("mini")),
            saved_token: true,
            at_ms: synced_ms,
        });

        let apply = |state: &mut AppState, status: SyncStatus| {
            state.apply_hub_event(HubEvent::SyncStatusUpdated { status });
            state.features.settings.hub.status_line(state.now_ms)
        };

        assert_eq!(
            apply(
                &mut state,
                SyncStatus {
                    on: true,
                    hub_name: Some("mini".into()),
                    state: SyncState::UpToDate,
                    ..SyncStatus::default()
                },
            ),
            (HubStatusTone::Success, "In step with mini".to_string())
        );

        assert_eq!(
            apply(
                &mut state,
                SyncStatus {
                    on: true,
                    hub_name: Some("mini".into()),
                    state: SyncState::UpToDate,
                    waiting: 3,
                    ..SyncStatus::default()
                },
            ),
            (
                HubStatusTone::Neutral,
                "Sending 3 changes to mini".to_string()
            )
        );

        assert_eq!(
            apply(
                &mut state,
                SyncStatus {
                    on: true,
                    hub_name: Some("mini".into()),
                    state: SyncState::Syncing,
                    waiting: 1,
                    ..SyncStatus::default()
                },
            ),
            (
                HubStatusTone::Neutral,
                "Sending 1 change to mini".to_string()
            )
        );

        assert_eq!(
            apply(
                &mut state,
                SyncStatus {
                    on: true,
                    hub_name: Some("mini".into()),
                    state: SyncState::Syncing,
                    waiting: 0,
                    ..SyncStatus::default()
                },
            ),
            (HubStatusTone::Neutral, "Syncing with mini…".to_string())
        );

        assert_eq!(
            apply(
                &mut state,
                SyncStatus {
                    on: true,
                    hub_name: Some("mini".into()),
                    state: SyncState::Connecting,
                    ..SyncStatus::default()
                },
            ),
            (HubStatusTone::Neutral, "Connecting to mini…".to_string())
        );

        assert_eq!(
            apply(
                &mut state,
                SyncStatus {
                    on: true,
                    hub_name: Some("mini".into()),
                    state: SyncState::Unreachable,
                    waiting: 3,
                    last_synced_at: Some("2026-12-27T10:00:00Z".into()),
                    ..SyncStatus::default()
                },
            ),
            (
                HubStatusTone::Warning,
                "mini can't be reached. 3 changes are waiting and will sync later. Last synced 5 minutes ago."
                    .to_string()
            )
        );

        state.now_ms = synced_ms + 60_000;
        assert_eq!(
            apply(
                &mut state,
                SyncStatus {
                    on: true,
                    hub_name: Some("mini".into()),
                    state: SyncState::Unreachable,
                    waiting: 1,
                    last_synced_at: Some("2026-12-27T10:00:00Z".into()),
                    ..SyncStatus::default()
                },
            ),
            (
                HubStatusTone::Warning,
                "mini can't be reached. 1 change is waiting and will sync later. Last synced 1 minute ago."
                    .to_string()
            )
        );

        assert_eq!(
            apply(
                &mut state,
                SyncStatus {
                    on: true,
                    hub_name: Some("mini".into()),
                    state: SyncState::Refused,
                    detail: Some("Token was revoked on mini.".into()),
                    ..SyncStatus::default()
                },
            ),
            (
                HubStatusTone::Danger,
                "Token was revoked on mini.".to_string()
            )
        );

        assert_eq!(
            apply(
                &mut state,
                SyncStatus {
                    on: true,
                    hub_name: Some("mini".into()),
                    state: SyncState::NeedsUpdate,
                    detail: Some("Update Roger on this Mac to sync with mini.".into()),
                    ..SyncStatus::default()
                },
            ),
            (
                HubStatusTone::Warning,
                "Update Roger on this Mac to sync with mini.".to_string()
            )
        );

        assert_eq!(
            apply(
                &mut state,
                SyncStatus {
                    on: true,
                    hub_name: Some("mini".into()),
                    state: SyncState::UpToDate,
                    clashes: 2,
                    ..SyncStatus::default()
                },
            ),
            (
                HubStatusTone::Warning,
                "In step with mini. 2 threads need you to choose a version.".to_string()
            )
        );

        assert_eq!(
            apply(
                &mut state,
                SyncStatus {
                    on: true,
                    hub_name: Some("mini".into()),
                    state: SyncState::Unreachable,
                    waiting: 3,
                    last_synced_at: Some("2026-12-27T10:00:00Z".into()),
                    clashes: 1,
                    ..SyncStatus::default()
                },
            ),
            (
                HubStatusTone::Warning,
                "mini can't be reached. 3 changes are waiting and will sync later. Last synced 1 minute ago. 1 thread needs you to choose a version."
                    .to_string()
            )
        );

        state.apply_hub_event(HubEvent::SyncUnsupported);
        assert_eq!(
            state.features.settings.hub.status_line(state.now_ms),
            (HubStatusTone::Warning, "Update Roger to sync.".to_string())
        );
        assert_eq!(state.status_toast, None);

        state.apply_hub_event(HubEvent::SyncRefusedNonLoopback);
        assert_eq!(
            state.features.settings.hub.status_line(state.now_ms),
            (
                HubStatusTone::Warning,
                "Syncing requires a local Roger backend.".to_string()
            )
        );
        assert_eq!(state.status_toast, None);
    }

    #[test]
    fn demo_mode_ignores_sync_events_and_hub_visibility_tracks_section_and_search() {
        let mut demo = AppState::demo();
        demo.apply_hub_event(HubEvent::SyncStatusUpdated {
            status: SyncStatus {
                on: true,
                hub_name: Some("mini".into()),
                state: SyncState::UpToDate,
                ..SyncStatus::default()
            },
        });
        demo.apply_hub_event(HubEvent::SyncUnsupported);
        assert_eq!(
            demo.features.settings.hub.status_line(demo.now_ms),
            (HubStatusTone::Neutral, "Not connected".to_string())
        );

        let mut state = live();
        assert!(!state.is_hub_section_visible());
        state.settings_open = true;
        state.settings_section = SettingsSection::General;
        assert!(!state.is_hub_section_visible());
        state.settings_section = SettingsSection::Workers;
        assert!(state.is_hub_section_visible());
        state.settings_section = SettingsSection::General;
        state.settings_search_text = "hub".into();
        assert!(state.is_hub_section_visible());
        state.settings_search_text = "shortcuts".into();
        assert!(!state.is_hub_section_visible());
    }
}
