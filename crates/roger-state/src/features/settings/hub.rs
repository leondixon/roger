use super::forms::field;
use crate::client::{validate_hub_address, HubProbeOutcome};
use crate::effect::HubEffect;
use crate::{AppState, BackendEffect};
use serde::{Deserialize, Serialize};

pub const ACTION_TEST: &str = "hub:test";
pub const ACTION_CONNECT: &str = "hub:connect";
pub const ACTION_DISCONNECT: &str = "hub:disconnect";

pub const HUB_CHECK_INTERVAL_SECS: u64 = 30;
pub const HUB_CHECK_MAX_BACKOFF_SECS: u64 = 300;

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
}

impl HubState {
    pub fn status_line(&self, now_ms: i64) -> (HubStatusTone, String) {
        if self.busy == Some(HubBusy::Testing) {
            return (HubStatusTone::Neutral, "Testing…".to_string());
        }
        if self.busy == Some(HubBusy::Connecting) {
            return (HubStatusTone::Neutral, "Connecting…".to_string());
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
        };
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
        }
        self.bump_rev();
    }

    pub(crate) fn refresh_hub_age(&self, previous_now_ms: i64) -> bool {
        if !self.settings_open {
            return false;
        }
        let hub = &self.features.settings.hub;
        if !hub.connected
            || !matches!(hub.status, HubStatus::Unreachable | HubStatus::TimedOut)
        {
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
}
