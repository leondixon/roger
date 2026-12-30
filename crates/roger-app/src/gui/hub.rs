mod saved_token;

use roger_protocol::{
    looks_like_pairing_code, JoinSyncHubRequest, SyncHubConfig, SyncState, SyncStatus,
    TransferState, TransferStatus,
};
use roger_shell::hub_token::HubTokenStore;
use roger_shell::legacy_keychain::LegacyHubToken;
use roger_state::client::hub::SyncApiOutcome;
use roger_state::clock::now_ms;
use roger_state::features::settings::hub::{
    HUB_SYNC_BACKGROUND_INTERVAL_SECS, HUB_SYNC_VISIBLE_INTERVAL_SECS,
};
use roger_state::features::settings::{HUB_CHECK_INTERVAL_SECS, HUB_CHECK_MAX_BACKOFF_SECS};
use roger_state::prefs::HubPrefs;
use roger_state::{
    probe_hub, validate_hub_address, BackendClient, HubEffect, HubEvent, HubProbeOutcome,
    HUB_PROBE_TIMEOUT,
};
use saved_token::SavedToken;
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Runtime;
use tokio::task::AbortHandle;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HubEventKind {
    TokenStatus,
    Test,
    Connect,
    Poll,
    Sync,
    Transfer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BackendLinkState {
    Initial,
    Connected,
    Disconnected,
}

#[derive(Debug)]
pub(super) struct HubMessage {
    pub(super) kind: HubEventKind,
    pub(super) generation: u64,
    pub(super) event: HubEvent,
}

pub(super) struct HubManager {
    token: SavedToken,
    local_client: Option<BackendClient>,
    poll_generation: u64,
    test_generation: u64,
    action_task: Option<AbortHandle>,
    poll_task: Option<AbortHandle>,
    sync_config_task: Option<AbortHandle>,
    sync_poll_task: Option<AbortHandle>,
    sync_op_lock: Arc<tokio::sync::Mutex<()>>,
    transfer_task: Option<AbortHandle>,
    finishing_transfer: bool,
    connected_address: Option<String>,
    hub_visible: bool,
    backend_link: BackendLinkState,
    pushed_successfully: bool,
    sync_unsupported: bool,
    poll_base_interval: Duration,
    poll_max_backoff: Duration,
    sync_visible_interval: Duration,
    sync_background_interval: Duration,
    probe_timeout: Duration,
}

fn backoff_delay(base: Duration, max: Duration, consecutive_failures: u32) -> Duration {
    if consecutive_failures == 0 {
        return base;
    }
    let factor = 1u32 << consecutive_failures.min(4);
    base.saturating_mul(factor).min(max)
}

impl HubManager {
    pub(super) fn new(
        store: Arc<dyn HubTokenStore>,
        legacy: Option<Arc<dyn LegacyHubToken>>,
        local_client: Option<BackendClient>,
    ) -> Self {
        Self {
            token: SavedToken::new(store, legacy),
            local_client,
            poll_generation: 0,
            test_generation: 0,
            action_task: None,
            poll_task: None,
            sync_config_task: None,
            sync_poll_task: None,
            sync_op_lock: Arc::new(tokio::sync::Mutex::new(())),
            transfer_task: None,
            finishing_transfer: false,
            connected_address: None,
            hub_visible: false,
            backend_link: BackendLinkState::Initial,
            pushed_successfully: false,
            sync_unsupported: false,
            poll_base_interval: Duration::from_secs(HUB_CHECK_INTERVAL_SECS),
            poll_max_backoff: Duration::from_secs(HUB_CHECK_MAX_BACKOFF_SECS),
            sync_visible_interval: Duration::from_secs(HUB_SYNC_VISIBLE_INTERVAL_SECS),
            sync_background_interval: Duration::from_secs(HUB_SYNC_BACKGROUND_INTERVAL_SECS),
            probe_timeout: HUB_PROBE_TIMEOUT,
        }
    }

    #[cfg(test)]
    fn with_timing(
        store: Arc<dyn HubTokenStore>,
        poll_base_interval: Duration,
        poll_max_backoff: Duration,
        probe_timeout: Duration,
    ) -> Self {
        let mut manager = Self::new(store, None, None);
        manager.poll_base_interval = poll_base_interval;
        manager.poll_max_backoff = poll_max_backoff;
        manager.probe_timeout = probe_timeout;
        manager
    }

    #[cfg(test)]
    fn with_sync_timing(
        store: Arc<dyn HubTokenStore>,
        local_client: Option<BackendClient>,
        sync_visible_interval: Duration,
        sync_background_interval: Duration,
        probe_timeout: Duration,
    ) -> Self {
        let mut manager = Self::new(store, None, local_client);
        manager.sync_visible_interval = sync_visible_interval;
        manager.sync_background_interval = sync_background_interval;
        manager.probe_timeout = probe_timeout;
        manager
    }

    pub(super) fn accept(&self, message: &HubMessage) -> bool {
        match message.kind {
            HubEventKind::Transfer => true,
            HubEventKind::Test => message.generation == self.test_generation,
            HubEventKind::TokenStatus
            | HubEventKind::Connect
            | HubEventKind::Poll
            | HubEventKind::Sync => message.generation == self.poll_generation,
        }
    }

    pub(super) fn start_from_prefs(
        &mut self,
        runtime: &Runtime,
        prefs: &HubPrefs,
        send: Arc<dyn Fn(HubMessage) + Send + Sync>,
    ) {
        let generation = self.poll_generation;
        if prefs.address.is_some() {
            self.token.ask_for_import();
            let token = self.token.clone();
            let send_status = Arc::clone(&send);
            runtime.spawn(async move {
                let saved = token.read().await.map(|token| token.is_some());
                send_status(HubMessage {
                    kind: HubEventKind::TokenStatus,
                    generation,
                    event: HubEvent::TokenStatus { saved },
                });
            });
        }
        if prefs.connected {
            if let Some(address) = prefs
                .address
                .as_deref()
                .and_then(|raw| validate_hub_address(raw).ok())
            {
                self.connected_address = Some(address.clone());
                self.pushed_successfully = false;
                self.sync_unsupported = false;
                if self.local_client.is_some() {
                    self.push_hub_config(runtime, address, Arc::clone(&send));
                    self.start_sync_polling(runtime, false, send);
                } else {
                    self.start_polling(runtime, address, true, send);
                }
            }
        }
    }

    pub(super) fn handle(
        &mut self,
        runtime: &Runtime,
        effect: HubEffect,
        send: Arc<dyn Fn(HubMessage) + Send + Sync>,
    ) {
        match effect {
            HubEffect::Test { address, token } => {
                if let Some(task) = self.action_task.take() {
                    task.abort();
                }
                self.test_generation += 1;
                let generation = self.test_generation;
                let saved = self.token.clone();
                let timeout = self.probe_timeout;
                let handle = runtime.spawn(async move {
                    let resolved = match resolve_token(&saved, token).await {
                        Ok(resolved) => resolved,
                        Err(message) => {
                            send(HubMessage {
                                kind: HubEventKind::Test,
                                generation,
                                event: HubEvent::TestFinished {
                                    address,
                                    outcome: HubProbeOutcome::SecretStoreError(message),
                                    at_ms: now_ms(),
                                },
                            });
                            return;
                        }
                    };
                    let outcome = probe_hub(&address, resolved.as_deref(), timeout).await;
                    send(HubMessage {
                        kind: HubEventKind::Test,
                        generation,
                        event: HubEvent::TestFinished {
                            address,
                            outcome,
                            at_ms: now_ms(),
                        },
                    });
                });
                self.action_task = Some(handle.abort_handle());
            }
            HubEffect::Connect { address, token } => {
                self.stop_polling();
                self.stop_sync_polling();
                self.stop_sync_config();
                if self
                    .connected_address
                    .as_deref()
                    .is_some_and(|prev| prev != address)
                {
                    self.connected_address = None;
                    self.delete_sync_hub(runtime);
                }
                if let Some(task) = self.action_task.take() {
                    task.abort();
                }
                self.poll_generation += 1;
                self.pushed_successfully = false;
                self.sync_unsupported = false;
                let generation = self.poll_generation;
                let saved = self.token.clone();
                let timeout = self.probe_timeout;
                let local_client = self.local_client.clone();
                let sync_op_lock = Arc::clone(&self.sync_op_lock);
                let handle = runtime.spawn(async move {
                    let mut token = token;
                    if let (Some(code), Some(client)) = (
                        token.as_deref().filter(|t| looks_like_pairing_code(t)),
                        local_client.as_ref(),
                    ) {
                        let request = JoinSyncHubRequest {
                            address: address.clone(),
                            code: code.to_string(),
                        };
                        match client.join_sync_hub(&request).await {
                            Ok(joined) => token = Some(joined.token),
                            Err(detail) => {
                                send(HubMessage {
                                    kind: HubEventKind::Connect,
                                    generation,
                                    event: HubEvent::ConnectFinished {
                                        address,
                                        outcome: HubProbeOutcome::Refused(detail),
                                        saved_token: false,
                                        at_ms: now_ms(),
                                    },
                                });
                                return;
                            }
                        }
                    }
                    let typed = token.clone();
                    let resolved = match resolve_token(&saved, token).await {
                        Ok(resolved) => resolved,
                        Err(message) => {
                            send(HubMessage {
                                kind: HubEventKind::Connect,
                                generation,
                                event: HubEvent::ConnectFinished {
                                    address,
                                    outcome: HubProbeOutcome::SecretStoreError(message),
                                    saved_token: false,
                                    at_ms: now_ms(),
                                },
                            });
                            return;
                        }
                    };
                    let outcome = probe_hub(&address, resolved.as_deref(), timeout).await;
                    if let HubProbeOutcome::Connected(info) = outcome {
                        let sync_outcome = if let Some(client) = local_client {
                            let _op = sync_op_lock.lock().await;
                            let config = SyncHubConfig {
                                address: address.clone(),
                                token: resolved.clone().unwrap_or_default(),
                            };
                            Some(client.put_sync_hub(&config).await)
                        } else {
                            None
                        };
                        if let Some(SyncApiOutcome::Refused(detail)) = sync_outcome {
                            send(HubMessage {
                                kind: HubEventKind::Connect,
                                generation,
                                event: HubEvent::ConnectFinished {
                                    address,
                                    outcome: HubProbeOutcome::Refused(detail),
                                    saved_token: false,
                                    at_ms: now_ms(),
                                },
                            });
                            return;
                        }
                        let saved_token = if let Some(new_token) = typed {
                            if let Err(message) = saved.save(new_token).await {
                                send(HubMessage {
                                    kind: HubEventKind::Connect,
                                    generation,
                                    event: HubEvent::ConnectFinished {
                                        address,
                                        outcome: HubProbeOutcome::SecretStoreError(message),
                                        saved_token: false,
                                        at_ms: now_ms(),
                                    },
                                });
                                return;
                            }
                            true
                        } else {
                            resolved.is_some()
                        };
                        send(HubMessage {
                            kind: HubEventKind::Connect,
                            generation,
                            event: HubEvent::ConnectFinished {
                                address,
                                outcome: HubProbeOutcome::Connected(info),
                                saved_token,
                                at_ms: now_ms(),
                            },
                        });
                        if let Some(sync_outcome) = sync_outcome {
                            emit_sync_outcome(sync_outcome, generation, &send);
                        }
                    } else {
                        send(HubMessage {
                            kind: HubEventKind::Connect,
                            generation,
                            event: HubEvent::ConnectFinished {
                                address,
                                outcome,
                                saved_token: false,
                                at_ms: now_ms(),
                            },
                        });
                    }
                });
                self.action_task = Some(handle.abort_handle());
            }
            HubEffect::Disconnect => {
                self.stop_polling();
                self.stop_sync_polling();
                self.stop_sync_config();
                if let Some(task) = self.action_task.take() {
                    task.abort();
                }
                self.connected_address = None;
                self.pushed_successfully = false;
                self.sync_unsupported = false;
                self.poll_generation += 1;
                self.test_generation += 1;
                self.delete_saved_token(runtime);
                self.delete_sync_hub(runtime);
            }
            HubEffect::ClearToken => {
                if let Some(task) = self.action_task.take() {
                    task.abort();
                }
                self.poll_generation += 1;
                self.test_generation += 1;
                self.delete_saved_token(runtime);
            }
            HubEffect::TransferCheck { node_id } => {
                let Some(client) = self.local_client.clone() else {
                    return;
                };
                self.run_transfer(runtime, send, async move {
                    let result = client.check_hub_transfer(&node_id).await;
                    HubEvent::TransferChecked { node_id, result }
                });
            }
            HubEffect::TransferStart { node_id } => {
                let Some(client) = self.local_client.clone() else {
                    return;
                };
                self.run_transfer(runtime, send, async move {
                    let result = start_transfer(&client, &node_id).await;
                    HubEvent::TransferStarted { result }
                });
            }
            HubEffect::TransferFinish { target } => self.finish_transfer(runtime, target, send),
            HubEffect::TransferAcknowledge => {
                let Some(client) = self.local_client.clone() else {
                    return;
                };
                runtime.spawn(async move {
                    if let Err(error) = client.acknowledge_hub_transfer().await {
                        tracing::warn!(%error, "could not acknowledge the hub transfer");
                    }
                });
            }
        }
    }

    fn run_transfer(
        &mut self,
        runtime: &Runtime,
        send: Arc<dyn Fn(HubMessage) + Send + Sync>,
        work: impl std::future::Future<Output = HubEvent> + Send + 'static,
    ) {
        if let Some(task) = self.transfer_task.take() {
            task.abort();
        }
        let handle = runtime.spawn(async move {
            send(HubMessage {
                kind: HubEventKind::Transfer,
                generation: 0,
                event: work.await,
            });
        });
        self.transfer_task = Some(handle.abort_handle());
    }

    fn refresh_transfer(
        &self,
        runtime: &Runtime,
        send: Arc<dyn Fn(HubMessage) + Send + Sync>,
    ) {
        let Some(client) = self.local_client.clone() else {
            return;
        };
        runtime.spawn(async move {
            match client.hub_transfer_status().await {
                Ok(Some(status)) => send(HubMessage {
                    kind: HubEventKind::Transfer,
                    generation: 0,
                    event: HubEvent::TransferStatusLoaded { status },
                }),
                Ok(None) => {}
                Err(error) => tracing::debug!(%error, "could not read the hub transfer"),
            }
        });
    }

    fn finish_transfer(
        &mut self,
        runtime: &Runtime,
        target: String,
        send: Arc<dyn Fn(HubMessage) + Send + Sync>,
    ) {
        let Some(client) = self.local_client.clone() else {
            return;
        };
        // why: every open window asks for this when it hears the transfer is done.
        if std::mem::replace(&mut self.finishing_transfer, true) {
            return;
        }
        let saved = self.token.clone();
        let timeout = self.probe_timeout;
        runtime.spawn(async move {
            let event = save_transferred_hub(client, saved, target, timeout).await;
            send(HubMessage {
                kind: HubEventKind::Transfer,
                generation: 0,
                event,
            });
        });
    }

    pub(super) fn after_event(
        &mut self,
        runtime: &Runtime,
        event: &HubEvent,
        send: Arc<dyn Fn(HubMessage) + Send + Sync>,
    ) {
        match event {
            HubEvent::ConnectFinished {
                address,
                outcome: HubProbeOutcome::Connected(_),
                ..
            } => {
                self.connected_address = Some(address.clone());
                if self.local_client.is_some() {
                    if !self.sync_unsupported {
                        self.start_sync_polling(runtime, false, send);
                    }
                } else {
                    self.start_polling(runtime, address.clone(), false, send);
                }
            }
            HubEvent::ConnectFinished { address, .. }
                if self.connected_address.as_deref() == Some(address.as_str()) =>
            {
                if self.local_client.is_some() {
                    if !self.sync_unsupported {
                        self.start_sync_polling(runtime, false, send);
                    }
                } else {
                    self.start_polling(runtime, address.clone(), false, send);
                }
            }
            HubEvent::SyncStatusUpdated { status } => {
                if status.on {
                    self.pushed_successfully = true;
                }
                self.sync_unsupported = false;
            }
            HubEvent::SyncUnsupported => {
                self.sync_unsupported = true;
                self.stop_sync_polling();
            }
            HubEvent::SyncRefusedNonLoopback => {
                self.stop_sync_polling();
            }
            HubEvent::TransferAdopted { address, .. } => {
                self.finishing_transfer = false;
                self.stop_polling();
                self.stop_sync_polling();
                self.poll_generation += 1;
                self.connected_address = Some(address.clone());
                self.pushed_successfully = false;
                self.sync_unsupported = false;
                self.push_hub_config(runtime, address.clone(), Arc::clone(&send));
                self.start_sync_polling(runtime, false, send);
            }
            HubEvent::TransferSaveFailed { .. } | HubEvent::TransferSettled => {
                self.finishing_transfer = false;
            }
            _ => {}
        }
    }

    pub(super) fn on_backend_reconnected(
        &mut self,
        runtime: &Runtime,
        send: Arc<dyn Fn(HubMessage) + Send + Sync>,
    ) {
        if self.local_client.is_none() {
            return;
        }
        let Some(address) = self.connected_address.clone() else {
            return;
        };
        self.sync_unsupported = false;
        self.pushed_successfully = false;
        self.push_hub_config(runtime, address, Arc::clone(&send));
        self.start_sync_polling(runtime, false, send);
    }

    fn next_backend_link(&self, is_connected: bool, is_disconnected: bool) -> BackendLinkState {
        if is_connected {
            BackendLinkState::Connected
        } else if is_disconnected {
            BackendLinkState::Disconnected
        } else {
            self.backend_link
        }
    }

    pub(super) fn needs_sync_update(
        &self,
        hub_visible: bool,
        is_connected: bool,
        is_disconnected: bool,
    ) -> bool {
        self.hub_visible != hub_visible
            || self.backend_link != self.next_backend_link(is_connected, is_disconnected)
    }

    pub(super) fn update_runtime_state(
        &mut self,
        runtime: &Runtime,
        hub_visible: bool,
        is_connected: bool,
        is_disconnected: bool,
        send: Arc<dyn Fn(HubMessage) + Send + Sync>,
    ) {
        let prev_visible = self.hub_visible;
        let prev_link = self.backend_link;
        let next_link = self.next_backend_link(is_connected, is_disconnected);
        self.hub_visible = hub_visible;
        self.backend_link = next_link;

        if next_link == BackendLinkState::Connected
            && (prev_link != BackendLinkState::Connected || (hub_visible && !prev_visible))
        {
            self.refresh_transfer(runtime, Arc::clone(&send));
        }

        if next_link == BackendLinkState::Connected && prev_link == BackendLinkState::Disconnected {
            self.on_backend_reconnected(runtime, send);
            return;
        }
        if next_link == BackendLinkState::Connected
            && prev_link == BackendLinkState::Initial
            && self.connected_address.is_some()
            && !self.pushed_successfully
            && !self.sync_unsupported
        {
            self.on_backend_reconnected(runtime, send);
            return;
        }
        if hub_visible != prev_visible
            && self.local_client.is_some()
            && self.connected_address.is_some()
            && !self.sync_unsupported
        {
            self.start_sync_polling(runtime, hub_visible, send);
        }
    }

    fn push_hub_config(
        &mut self,
        runtime: &Runtime,
        address: String,
        send: Arc<dyn Fn(HubMessage) + Send + Sync>,
    ) {
        self.stop_sync_config();
        let Some(client) = self.local_client.clone() else {
            return;
        };
        let generation = self.poll_generation;
        let saved = self.token.clone();
        let sync_op_lock = Arc::clone(&self.sync_op_lock);
        let handle = runtime.spawn(async move {
            let token = match saved.read().await {
                Ok(token) => token,
                Err(message) => {
                    emit_token_failure(message, generation, &send);
                    return;
                }
            };
            if token.is_none() {
                let status = client.get_sync_status().await;
                if matches!(
                    status,
                    SyncApiOutcome::Status(ref s) if s.on || s.state != SyncState::Off
                ) {
                    emit_sync_outcome(status, generation, &send);
                    return;
                }
            }
            let _op = sync_op_lock.lock().await;
            let config = SyncHubConfig {
                address,
                token: token.unwrap_or_default(),
            };
            let outcome = client.put_sync_hub(&config).await;
            emit_sync_outcome(outcome, generation, &send);
        });
        self.sync_config_task = Some(handle.abort_handle());
    }

    fn delete_sync_hub(&self, runtime: &Runtime) {
        let Some(client) = self.local_client.clone() else {
            return;
        };
        let sync_op_lock = Arc::clone(&self.sync_op_lock);
        runtime.spawn(async move {
            let _op = sync_op_lock.lock().await;
            let _ = client.delete_sync_hub().await;
        });
    }

    fn start_sync_polling(
        &mut self,
        runtime: &Runtime,
        immediate: bool,
        send: Arc<dyn Fn(HubMessage) + Send + Sync>,
    ) {
        self.stop_sync_polling();
        let Some(client) = self.local_client.clone() else {
            return;
        };
        let Some(address) = self.connected_address.clone() else {
            return;
        };
        let generation = self.poll_generation;
        let interval = if self.hub_visible {
            self.sync_visible_interval
        } else {
            self.sync_background_interval
        };
        let saved = self.token.clone();
        let sync_op_lock = Arc::clone(&self.sync_op_lock);
        let handle = runtime.spawn(async move {
            if !immediate {
                tokio::time::sleep(interval).await;
            }
            loop {
                let token = match saved.read().await {
                    Ok(token) => token,
                    Err(message) => {
                        emit_token_failure(message, generation, &send);
                        tokio::time::sleep(interval).await;
                        continue;
                    }
                };
                let mut outcome = client.get_sync_status().await;
                // why: if the local backend restarted silently and lost its in-memory token, re-send PUT once.
                if let SyncApiOutcome::Status(ref status) = outcome {
                    if !status.on && status.state == SyncState::Off {
                        let _op = sync_op_lock.lock().await;
                        let config = SyncHubConfig {
                            address: address.clone(),
                            token: token.unwrap_or_default(),
                        };
                        outcome = client.put_sync_hub(&config).await;
                    }
                }
                let stop = matches!(
                    outcome,
                    SyncApiOutcome::NotSupported | SyncApiOutcome::RefusedNonLoopback
                );
                emit_sync_outcome(outcome, generation, &send);
                if stop {
                    break;
                }
                tokio::time::sleep(interval).await;
            }
        });
        self.sync_poll_task = Some(handle.abort_handle());
    }

    fn stop_sync_polling(&mut self) {
        if let Some(task) = self.sync_poll_task.take() {
            task.abort();
        }
    }

    fn stop_sync_config(&mut self) {
        if let Some(task) = self.sync_config_task.take() {
            task.abort();
        }
    }

    pub(super) fn start_polling(
        &mut self,
        runtime: &Runtime,
        address: String,
        immediate: bool,
        send: Arc<dyn Fn(HubMessage) + Send + Sync>,
    ) {
        self.stop_polling();
        let generation = self.poll_generation;
        let saved = self.token.clone();
        let base = self.poll_base_interval;
        let max = self.poll_max_backoff;
        let timeout = self.probe_timeout;
        let handle = runtime.spawn(async move {
            let mut consecutive_failures = 0u32;
            if !immediate {
                tokio::time::sleep(base).await;
            }
            loop {
                let outcome = match saved.read().await {
                    Ok(token) => probe_hub(&address, token.as_deref(), timeout).await,
                    Err(message) => HubProbeOutcome::SecretStoreError(message),
                };
                if matches!(outcome, HubProbeOutcome::Connected(_)) {
                    consecutive_failures = 0;
                } else {
                    consecutive_failures = consecutive_failures.saturating_add(1);
                }
                send(HubMessage {
                    kind: HubEventKind::Poll,
                    generation,
                    event: HubEvent::HealthCheck {
                        outcome,
                        at_ms: now_ms(),
                    },
                });
                let delay = backoff_delay(base, max, consecutive_failures);
                tokio::time::sleep(delay).await;
            }
        });
        self.poll_task = Some(handle.abort_handle());
    }

    pub(super) fn stop_polling(&mut self) {
        if let Some(task) = self.poll_task.take() {
            task.abort();
        }
    }

    fn delete_saved_token(&self, runtime: &Runtime) {
        let saved = self.token.clone();
        runtime.spawn(async move {
            if let Err(error) = saved.clear().await {
                tracing::warn!(%error, "could not remove the saved hub token");
            }
        });
    }
}

impl Drop for HubManager {
    fn drop(&mut self) {
        self.stop_polling();
        self.stop_sync_polling();
        self.stop_sync_config();
        if let Some(task) = self.action_task.take() {
            task.abort();
        }
        if let Some(task) = self.transfer_task.take() {
            task.abort();
        }
    }
}

/// why: a start whose answer was lost may still be running, and then something has changed.
async fn start_transfer(client: &BackendClient, node_id: &str) -> Result<TransferStatus, String> {
    let refused = match client.start_hub_transfer(node_id).await {
        Ok(status) => return Ok(status),
        Err(message) => message,
    };
    match client.hub_transfer_status().await {
        Ok(Some(status))
            if matches!(
                status.state,
                TransferState::Running | TransferState::RollingBack | TransferState::WaitingToUndo
            ) =>
        {
            Ok(status)
        }
        _ => Err(refused),
    }
}

async fn save_transferred_hub(
    client: BackendClient,
    saved: SavedToken,
    target: String,
    timeout: Duration,
) -> HubEvent {
    let config = match client.hub_transfer_connection().await {
        Ok(Some(config)) => config,
        Ok(None) => return HubEvent::TransferSettled,
        Err(message) => return HubEvent::TransferSaveFailed { message },
    };
    let address = match validate_hub_address(&config.address) {
        Ok(address) => address,
        Err(message) => return HubEvent::TransferSaveFailed { message },
    };
    if let Err(message) = saved.save(config.token.clone()).await {
        return HubEvent::TransferSaveFailed { message };
    }
    // why: the connection is saved even if the new hub is slow to answer; polling catches up.
    let info = match probe_hub(&address, Some(&config.token), timeout).await {
        HubProbeOutcome::Connected(info) => Some(info),
        _ => None,
    };
    HubEvent::TransferAdopted {
        address,
        info,
        target,
        at_ms: now_ms(),
    }
}

fn emit_sync_outcome(
    outcome: SyncApiOutcome,
    generation: u64,
    send: &Arc<dyn Fn(HubMessage) + Send + Sync>,
) {
    let event = match outcome {
        SyncApiOutcome::Status(status) => HubEvent::SyncStatusUpdated { status },
        SyncApiOutcome::Refused(detail) => HubEvent::SyncStatusUpdated {
            status: SyncStatus {
                state: SyncState::Refused,
                detail: Some(detail),
                ..SyncStatus::default()
            },
        },
        SyncApiOutcome::NotSupported => HubEvent::SyncUnsupported,
        SyncApiOutcome::RefusedNonLoopback => HubEvent::SyncRefusedNonLoopback,
        SyncApiOutcome::ReadOnly | SyncApiOutcome::Unavailable => return,
    };
    send(HubMessage {
        kind: HubEventKind::Sync,
        generation,
        event,
    });
}

fn emit_token_failure(
    message: String,
    generation: u64,
    send: &Arc<dyn Fn(HubMessage) + Send + Sync>,
) {
    send(HubMessage {
        kind: HubEventKind::Poll,
        generation,
        event: HubEvent::HealthCheck {
            outcome: HubProbeOutcome::SecretStoreError(message),
            at_ms: now_ms(),
        },
    });
}

async fn resolve_token(
    saved: &SavedToken,
    typed: Option<String>,
) -> Result<Option<String>, String> {
    match typed {
        Some(token) => Ok(Some(token)),
        None => saved.read().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_shell::hub_token::{hub_token_store, MemoryHubTokenStore};
    use roger_shell::legacy_keychain::LegacyKeychainError;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc::Receiver;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn spawn_mock_hub(
        mode: Arc<std::sync::Mutex<String>>,
        hits: Arc<AtomicUsize>,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mode = Arc::clone(&mode);
                let hits = Arc::clone(&hits);
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    hits.fetch_add(1, Ordering::SeqCst);
                    let current = mode.lock().unwrap().clone();
                    let response = match current.as_str() {
                        "ok" => {
                            if ["good-token", "rgd_device-token"].iter().any(|token| {
                                req.contains(&format!("authorization: Bearer {token}"))
                            }) {
                                concat!(
                                    "HTTP/1.1 200 OK\r\n",
                                    "Content-Type: application/json\r\n",
                                    "Connection: close\r\n\r\n",
                                    r#"{"hub":true,"name":"Mac Mini","machine_id":"m-1","version":"0.1.0","commit":"abc123"}"#
                                )
                            } else {
                                "HTTP/1.1 401 Unauthorized\r\nConnection: close\r\n\r\n"
                            }
                        }
                        "404" => "HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n",
                        "not_hub" => concat!(
                            "HTTP/1.1 200 OK\r\n",
                            "Content-Type: application/json\r\n",
                            "Connection: close\r\n\r\n",
                            r#"{"hub":false,"name":"Laptop","machine_id":"m-2","version":"0.1.0","commit":null}"#
                        ),
                        "slow" => {
                            tokio::time::sleep(Duration::from_millis(500)).await;
                            "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{}"
                        }
                        _ => "HTTP/1.1 503 Service Unavailable\r\nConnection: close\r\n\r\n",
                    };
                    let _ = stream.write_all(response.as_bytes()).await;
                });
            }
        });
        format!("http://127.0.0.1:{}", addr.port())
    }

    #[test]
    fn connect_replaces_the_token_file_polls_with_backoff_and_disconnect_removes_it() {
        let rt = Runtime::new().unwrap();
        let mode = Arc::new(std::sync::Mutex::new("ok".to_string()));
        let hits = Arc::new(AtomicUsize::new(0));
        let url = rt.block_on(spawn_mock_hub(Arc::clone(&mode), Arc::clone(&hits)));

        let dir = tempfile::tempdir().unwrap();
        write_token_file(dir.path(), b"old-token", 0o644);
        let store = hub_token_store(Some(dir.path()), false);
        let mut manager = HubManager::with_timing(
            Arc::clone(&store),
            Duration::from_millis(50),
            Duration::from_millis(200),
            Duration::from_millis(150),
        );

        let (tx, rx) = std::sync::mpsc::channel::<HubMessage>();
        let send: Arc<dyn Fn(HubMessage) + Send + Sync> = Arc::new(move |msg| {
            let _ = tx.send(msg);
        });

        manager.handle(
            &rt,
            HubEffect::Connect {
                address: url.clone(),
                token: Some("good-token".to_string()),
            },
            Arc::clone(&send),
        );
        let msg = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(manager.accept(&msg));
        assert!(matches!(
            msg.event,
            HubEvent::ConnectFinished {
                outcome: HubProbeOutcome::Connected(ref info),
                saved_token: true,
                ..
            } if info.name == "Mac Mini"
        ));
        assert_saved(dir.path(), "good-token");

        manager.start_polling(&rt, url.clone(), false, Arc::clone(&send));
        let poll1 = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(manager.accept(&poll1));
        assert!(matches!(
            poll1.event,
            HubEvent::HealthCheck {
                outcome: HubProbeOutcome::Connected(_),
                ..
            }
        ));

        *mode.lock().unwrap() = "503".to_string();
        let poll2 = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(
            poll2.event,
            HubEvent::HealthCheck {
                outcome: HubProbeOutcome::Unreachable,
                ..
            }
        ));

        manager.handle(&rt, HubEffect::Disconnect, Arc::clone(&send));
        std::thread::sleep(Duration::from_millis(60));
        let after_disconnect = hits.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(180));
        assert_eq!(hits.load(Ordering::SeqCst), after_disconnect);
        assert!(!token_file(dir.path()).exists());
    }

    #[test]
    fn test_connection_distinguishes_401_404_not_hub_and_timeout() {
        let rt = Runtime::new().unwrap();
        let mode = Arc::new(std::sync::Mutex::new("ok".to_string()));
        let hits = Arc::new(AtomicUsize::new(0));
        let url = rt.block_on(spawn_mock_hub(Arc::clone(&mode), Arc::clone(&hits)));

        let store = Arc::new(MemoryHubTokenStore::default());
        let mut manager = HubManager::with_timing(
            Arc::clone(&store) as Arc<dyn HubTokenStore>,
            Duration::from_secs(30),
            Duration::from_secs(300),
            Duration::from_millis(120),
        );
        let (tx, rx) = std::sync::mpsc::channel::<HubMessage>();
        let send: Arc<dyn Fn(HubMessage) + Send + Sync> = Arc::new(move |msg| {
            let _ = tx.send(msg);
        });

        let cases = [
            ("ok", Some("wrong"), HubProbeOutcome::WrongToken),
            ("404", Some("good-token"), HubProbeOutcome::OlderBackend),
            (
                "not_hub",
                Some("good-token"),
                HubProbeOutcome::NotAHub {
                    name: "Laptop".to_string(),
                },
            ),
            ("slow", Some("good-token"), HubProbeOutcome::TimedOut),
        ];
        for (server_mode, token, expected) in cases {
            *mode.lock().unwrap() = server_mode.to_string();
            manager.handle(
                &rt,
                HubEffect::Test {
                    address: url.clone(),
                    token: token.map(str::to_string),
                },
                Arc::clone(&send),
            );
            let msg = rx.recv_timeout(Duration::from_secs(2)).unwrap();
            match msg.event {
                HubEvent::TestFinished { outcome, .. } => assert_eq!(outcome, expected),
                other => panic!("unexpected: {other:?}"),
            }
        }
        assert_eq!(store.get().unwrap(), None);
    }

    async fn read_http_request(stream: &mut tokio::net::TcpStream) -> String {
        let mut data = Vec::new();
        let mut buf = [0u8; 2048];
        let mut expected_total: Option<usize> = None;
        loop {
            let n = stream.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n]);
            if expected_total.is_none() {
                if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                    let header_end = pos + 4;
                    let headers = String::from_utf8_lossy(&data[..header_end]);
                    let content_len = headers
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    expected_total = Some(header_end + content_len);
                }
            }
            if let Some(total) = expected_total {
                if data.len() >= total {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&data).into_owned()
    }

    async fn spawn_mock_local_sync(
        mode: Arc<std::sync::Mutex<String>>,
        requests: Arc<std::sync::Mutex<Vec<String>>>,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mode = Arc::clone(&mode);
                let requests = Arc::clone(&requests);
                tokio::spawn(async move {
                    let req = read_http_request(&mut stream).await;
                    requests.lock().unwrap().push(req.clone());
                    let current = mode.lock().unwrap().clone();
                    let (status, body) = if req.starts_with("POST /api/sync/hub/join ") {
                        (
                            "200 OK",
                            r#"{"token":"rgd_device-token","status":{"on":false,"hub_name":null,"state":"off","detail":null,"waiting":0,"last_synced_at":null,"clashes":0,"machines":[]}}"#,
                        )
                    } else if current == "404" {
                        ("404 Not Found", "")
                    } else if !(req.contains("authorization: Bearer local-secret")
                        || req.contains("Authorization: Bearer local-secret"))
                    {
                        ("401 Unauthorized", "")
                    } else if req.starts_with("PUT /api/sync/hub ") && current == "hub_mode" {
                        ("409 Conflict", r#"{"error":"This Roger is the hub."}"#)
                    } else if req.starts_with("PUT /api/sync/hub ") && req.contains(r#""token":"""#)
                    {
                        ("400 Bad Request", r#"{"error":"The hub token is missing."}"#)
                    } else if req.starts_with("DELETE /api/sync/hub ")
                        || (req.starts_with("GET /api/sync/status ") && current == "off")
                    {
                        (
                            "200 OK",
                            r#"{"on":false,"hub_name":null,"state":"off","detail":null,"waiting":0,"last_synced_at":null,"clashes":0,"machines":[]}"#,
                        )
                    } else if req.starts_with("GET /api/sync/status ") && current == "restarted" {
                        *mode.lock().unwrap() = "ok".to_string();
                        (
                            "200 OK",
                            r#"{"on":false,"hub_name":null,"state":"off","detail":null,"waiting":0,"last_synced_at":null,"clashes":0,"machines":[]}"#,
                        )
                    } else {
                        (
                            "200 OK",
                            r#"{"on":true,"hub_name":"mini","state":"up_to_date","detail":null,"waiting":0,"last_synced_at":"2026-12-27T10:00:00Z","clashes":0,"machines":[]}"#,
                        )
                    };
                    let response = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        format!("http://127.0.0.1:{}", addr.port())
    }

    #[test]
    fn connect_sends_put_polls_status_and_disconnect_sends_delete() {
        let rt = Runtime::new().unwrap();
        let hub_mode = Arc::new(std::sync::Mutex::new("ok".to_string()));
        let hub_hits = Arc::new(AtomicUsize::new(0));
        let hub_url = rt.block_on(spawn_mock_hub(Arc::clone(&hub_mode), Arc::clone(&hub_hits)));

        let local_mode = Arc::new(std::sync::Mutex::new("ok".to_string()));
        let local_reqs = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let local_url = rt.block_on(spawn_mock_local_sync(
            Arc::clone(&local_mode),
            Arc::clone(&local_reqs),
        ));

        let store = Arc::new(MemoryHubTokenStore::default());
        let client = BackendClient::new(local_url, Some("local-secret".into()));
        let mut manager = HubManager::with_sync_timing(
            Arc::clone(&store) as Arc<dyn HubTokenStore>,
            Some(client),
            Duration::from_millis(40),
            Duration::from_secs(60),
            Duration::from_millis(200),
        );
        let (tx, rx) = std::sync::mpsc::channel::<HubMessage>();
        let send: Arc<dyn Fn(HubMessage) + Send + Sync> = Arc::new(move |msg| {
            let _ = tx.send(msg);
        });

        manager.handle(
            &rt,
            HubEffect::Connect {
                address: hub_url.clone(),
                token: Some("good-token".into()),
            },
            Arc::clone(&send),
        );
        let msg1 = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(manager.accept(&msg1));
        assert!(matches!(
            msg1.event,
            HubEvent::ConnectFinished {
                outcome: HubProbeOutcome::Connected(_),
                saved_token: true,
                ..
            }
        ));
        manager.after_event(&rt, &msg1.event, Arc::clone(&send));

        let msg2 = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(manager.accept(&msg2));
        assert!(matches!(
            msg2.event,
            HubEvent::SyncStatusUpdated { ref status } if status.state == SyncState::UpToDate
        ));
        manager.after_event(&rt, &msg2.event, Arc::clone(&send));

        manager.update_runtime_state(&rt, true, true, false, Arc::clone(&send));
        let poll_msg = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(poll_msg.event, HubEvent::SyncStatusUpdated { .. }));

        manager.handle(&rt, HubEffect::Disconnect, Arc::clone(&send));
        std::thread::sleep(Duration::from_millis(80));
        let snapshot = local_reqs.lock().unwrap().clone();
        assert!(
            snapshot.iter().any(|r| {
                r.starts_with("PUT /api/sync/hub ")
                    && r.contains(&hub_url)
                    && r.contains("good-token")
            }),
            "expected PUT /api/sync/hub, got: {snapshot:?}"
        );
        assert!(
            snapshot
                .iter()
                .any(|r| r.starts_with("GET /api/sync/status ")),
            "expected GET /api/sync/status, got: {snapshot:?}"
        );
        assert!(
            snapshot
                .iter()
                .any(|r| r.starts_with("DELETE /api/sync/hub ")),
            "expected DELETE /api/sync/hub, got: {snapshot:?}"
        );
        let after_disconnect = local_reqs.lock().unwrap().len();
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(local_reqs.lock().unwrap().len(), after_disconnect);
    }

    #[test]
    fn startup_and_backend_restart_resend_put_to_local_backend() {
        let rt = Runtime::new().unwrap();
        let local_mode = Arc::new(std::sync::Mutex::new("ok".to_string()));
        let local_reqs = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let local_url = rt.block_on(spawn_mock_local_sync(
            Arc::clone(&local_mode),
            Arc::clone(&local_reqs),
        ));

        let store = Arc::new(MemoryHubTokenStore::default());
        store.set("saved-hub-token").unwrap();
        let client = BackendClient::new(local_url, Some("local-secret".into()));
        let mut manager = HubManager::with_sync_timing(
            Arc::clone(&store) as Arc<dyn HubTokenStore>,
            Some(client),
            Duration::from_millis(40),
            Duration::from_secs(60),
            Duration::from_millis(200),
        );
        let (tx, rx) = std::sync::mpsc::channel::<HubMessage>();
        let send: Arc<dyn Fn(HubMessage) + Send + Sync> = Arc::new(move |msg| {
            let _ = tx.send(msg);
        });

        let prefs = HubPrefs {
            address: Some("http://127.0.0.1:49999".into()),
            connected: true,
            hub_name: Some("mini".into()),
            last_seen_ms: None,
            dismissed_transfer: None,
        };
        manager.start_from_prefs(&rt, &prefs, Arc::clone(&send));
        loop {
            let msg = rx.recv_timeout(Duration::from_secs(2)).unwrap();
            manager.after_event(&rt, &msg.event, Arc::clone(&send));
            if matches!(msg.event, HubEvent::SyncStatusUpdated { .. }) {
                break;
            }
        }
        let put_count = || {
            local_reqs
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.starts_with("PUT /api/sync/hub "))
                .count()
        };
        assert_eq!(put_count(), 1);

        manager.update_runtime_state(&rt, false, true, false, Arc::clone(&send));
        manager.update_runtime_state(&rt, false, false, true, Arc::clone(&send));
        manager.update_runtime_state(&rt, false, true, false, Arc::clone(&send));
        let msg = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(msg.event, HubEvent::SyncStatusUpdated { .. }));
        assert_eq!(put_count(), 2);

        manager.on_backend_reconnected(&rt, Arc::clone(&send));
        let msg = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(msg.event, HubEvent::SyncStatusUpdated { .. }));
        assert_eq!(put_count(), 3);

        *local_mode.lock().unwrap() = "restarted".to_string();
        manager.update_runtime_state(&rt, true, true, false, Arc::clone(&send));
        let msg = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(msg.event, HubEvent::SyncStatusUpdated { .. }));
        assert!(put_count() >= 4);
    }

    #[test]
    fn local_backend_404_stays_quiet_and_non_loopback_refuses_token() {
        let rt = Runtime::new().unwrap();
        let hub_mode = Arc::new(std::sync::Mutex::new("ok".to_string()));
        let hub_hits = Arc::new(AtomicUsize::new(0));
        let hub_url = rt.block_on(spawn_mock_hub(Arc::clone(&hub_mode), Arc::clone(&hub_hits)));

        let local_mode = Arc::new(std::sync::Mutex::new("404".to_string()));
        let local_reqs = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let local_url = rt.block_on(spawn_mock_local_sync(
            Arc::clone(&local_mode),
            Arc::clone(&local_reqs),
        ));

        let store = Arc::new(MemoryHubTokenStore::default());
        let client = BackendClient::new(local_url, Some("local-secret".into()));
        let mut manager = HubManager::with_sync_timing(
            Arc::clone(&store) as Arc<dyn HubTokenStore>,
            Some(client),
            Duration::from_millis(30),
            Duration::from_millis(30),
            Duration::from_millis(200),
        );
        let (tx, rx) = std::sync::mpsc::channel::<HubMessage>();
        let send: Arc<dyn Fn(HubMessage) + Send + Sync> = Arc::new(move |msg| {
            let _ = tx.send(msg);
        });

        manager.handle(
            &rt,
            HubEffect::Connect {
                address: hub_url.clone(),
                token: Some("good-token".into()),
            },
            Arc::clone(&send),
        );
        let msg1 = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        manager.after_event(&rt, &msg1.event, Arc::clone(&send));
        let msg2 = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(msg2.event, HubEvent::SyncUnsupported);
        manager.after_event(&rt, &msg2.event, Arc::clone(&send));

        let after_404 = local_reqs.lock().unwrap().len();
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(local_reqs.lock().unwrap().len(), after_404);

        let non_loopback =
            BackendClient::new("http://100.64.1.2:47821", Some("local-secret".into()));
        let mut manager2 = HubManager::with_sync_timing(
            Arc::new(MemoryHubTokenStore::default()),
            Some(non_loopback),
            Duration::from_millis(30),
            Duration::from_millis(30),
            Duration::from_millis(200),
        );
        let (tx2, rx2) = std::sync::mpsc::channel::<HubMessage>();
        let send2: Arc<dyn Fn(HubMessage) + Send + Sync> = Arc::new(move |msg| {
            let _ = tx2.send(msg);
        });
        manager2.handle(
            &rt,
            HubEffect::Connect {
                address: hub_url,
                token: Some("good-token".into()),
            },
            Arc::clone(&send2),
        );
        let _ = rx2.recv_timeout(Duration::from_secs(2)).unwrap();
        let refused = rx2.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(refused.event, HubEvent::SyncRefusedNonLoopback);
    }

    #[test]
    fn failed_connect_sends_no_put_and_address_change_sends_delete() {
        let rt = Runtime::new().unwrap();
        let hub_mode = Arc::new(std::sync::Mutex::new("ok".to_string()));
        let hub_hits = Arc::new(AtomicUsize::new(0));
        let hub_url = rt.block_on(spawn_mock_hub(Arc::clone(&hub_mode), Arc::clone(&hub_hits)));
        let other_hub_url =
            rt.block_on(spawn_mock_hub(Arc::clone(&hub_mode), Arc::clone(&hub_hits)));

        let local_mode = Arc::new(std::sync::Mutex::new("ok".to_string()));
        let local_reqs = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let local_url = rt.block_on(spawn_mock_local_sync(
            Arc::clone(&local_mode),
            Arc::clone(&local_reqs),
        ));

        let store = Arc::new(MemoryHubTokenStore::default());
        let client = BackendClient::new(local_url, Some("local-secret".into()));
        let mut manager = HubManager::with_sync_timing(
            Arc::clone(&store) as Arc<dyn HubTokenStore>,
            Some(client),
            Duration::from_secs(5),
            Duration::from_secs(60),
            Duration::from_millis(200),
        );
        let (tx, rx) = std::sync::mpsc::channel::<HubMessage>();
        let send: Arc<dyn Fn(HubMessage) + Send + Sync> = Arc::new(move |msg| {
            let _ = tx.send(msg);
        });

        manager.handle(
            &rt,
            HubEffect::Connect {
                address: hub_url.clone(),
                token: Some("wrong-token".into()),
            },
            Arc::clone(&send),
        );
        let failed = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(
            failed.event,
            HubEvent::ConnectFinished {
                outcome: HubProbeOutcome::WrongToken,
                ..
            }
        ));
        std::thread::sleep(Duration::from_millis(50));
        assert!(local_reqs.lock().unwrap().is_empty());

        manager.handle(
            &rt,
            HubEffect::Connect {
                address: hub_url,
                token: Some("good-token".into()),
            },
            Arc::clone(&send),
        );
        let ok1 = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        manager.after_event(&rt, &ok1.event, Arc::clone(&send));
        let sync1 = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        manager.after_event(&rt, &sync1.event, Arc::clone(&send));

        manager.handle(
            &rt,
            HubEffect::Connect {
                address: other_hub_url,
                token: Some("good-token".into()),
            },
            Arc::clone(&send),
        );
        let _ = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let _ = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let reqs = local_reqs.lock().unwrap();
        assert!(
            reqs.iter().any(|r| r.starts_with("DELETE /api/sync/hub ")),
            "expected DELETE when address changed, got: {reqs:?}"
        );
    }

    #[test]
    fn failed_connect_retry_while_connected_resumes_sync_polling() {
        let rt = Runtime::new().unwrap();
        let hub_mode = Arc::new(std::sync::Mutex::new("ok".to_string()));
        let hub_hits = Arc::new(AtomicUsize::new(0));
        let hub_url = rt.block_on(spawn_mock_hub(Arc::clone(&hub_mode), Arc::clone(&hub_hits)));

        let local_mode = Arc::new(std::sync::Mutex::new("ok".to_string()));
        let local_reqs = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let local_url = rt.block_on(spawn_mock_local_sync(
            Arc::clone(&local_mode),
            Arc::clone(&local_reqs),
        ));

        let store = Arc::new(MemoryHubTokenStore::default());
        let client = BackendClient::new(local_url, Some("local-secret".into()));
        let mut manager = HubManager::with_sync_timing(
            Arc::clone(&store) as Arc<dyn HubTokenStore>,
            Some(client),
            Duration::from_millis(30),
            Duration::from_millis(30),
            Duration::from_millis(200),
        );
        let (tx, rx) = std::sync::mpsc::channel::<HubMessage>();
        let send: Arc<dyn Fn(HubMessage) + Send + Sync> = Arc::new(move |msg| {
            let _ = tx.send(msg);
        });

        manager.handle(
            &rt,
            HubEffect::Connect {
                address: hub_url.clone(),
                token: Some("good-token".into()),
            },
            Arc::clone(&send),
        );
        let ok = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        manager.after_event(&rt, &ok.event, Arc::clone(&send));
        let sync = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        manager.after_event(&rt, &sync.event, Arc::clone(&send));

        *hub_mode.lock().unwrap() = "503".to_string();
        manager.handle(
            &rt,
            HubEffect::Connect {
                address: hub_url,
                token: None,
            },
            Arc::clone(&send),
        );
        let failed = loop {
            let msg = rx.recv_timeout(Duration::from_secs(2)).unwrap();
            if manager.accept(&msg) {
                break msg;
            }
        };
        assert!(matches!(
            failed.event,
            HubEvent::ConnectFinished {
                outcome: HubProbeOutcome::Unreachable,
                ..
            }
        ));
        manager.after_event(&rt, &failed.event, Arc::clone(&send));

        let resumed = rx.recv_timeout(Duration::from_millis(500));
        assert!(
            matches!(
                resumed,
                Ok(HubMessage {
                    event: HubEvent::SyncStatusUpdated { ref status },
                    ..
                }) if status.state == SyncState::UpToDate
            ),
            "expected sync polling to resume after failed retry, got: {resumed:?}"
        );
    }

    #[test]
    fn missing_token_on_startup_reports_refused_instead_of_staying_silent() {
        let rt = Runtime::new().unwrap();
        let local_mode = Arc::new(std::sync::Mutex::new("off".to_string()));
        let local_reqs = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let local_url = rt.block_on(spawn_mock_local_sync(
            Arc::clone(&local_mode),
            Arc::clone(&local_reqs),
        ));

        let store = Arc::new(MemoryHubTokenStore::default());
        let client = BackendClient::new(local_url, Some("local-secret".into()));
        let mut manager = HubManager::with_sync_timing(
            Arc::clone(&store) as Arc<dyn HubTokenStore>,
            Some(client),
            Duration::from_secs(5),
            Duration::from_secs(60),
            Duration::from_millis(200),
        );
        let (tx, rx) = std::sync::mpsc::channel::<HubMessage>();
        let send: Arc<dyn Fn(HubMessage) + Send + Sync> = Arc::new(move |msg| {
            let _ = tx.send(msg);
        });

        let prefs = HubPrefs {
            address: Some("http://127.0.0.1:48354".into()),
            connected: true,
            hub_name: Some("Studio Hub".into()),
            last_seen_ms: Some(1000),
            dismissed_transfer: None,
        };
        manager.start_from_prefs(&rt, &prefs, Arc::clone(&send));

        let mut refused = None;
        for _ in 0..3 {
            if let Ok(msg) = rx.recv_timeout(Duration::from_secs(2)) {
                if let HubEvent::SyncStatusUpdated { status } = msg.event {
                    refused = Some(status);
                    break;
                }
            }
        }
        let status = refused.expect("expected SyncStatusUpdated with Refused");
        assert_eq!(status.state, SyncState::Refused);
        assert_eq!(status.detail.as_deref(), Some("The hub token is missing."));
    }

    #[test]
    fn hub_mode_local_backend_409_does_not_connect_or_save_token() {
        let rt = Runtime::new().unwrap();
        let hub_mode = Arc::new(std::sync::Mutex::new("ok".to_string()));
        let hub_hits = Arc::new(AtomicUsize::new(0));
        let hub_url = rt.block_on(spawn_mock_hub(Arc::clone(&hub_mode), Arc::clone(&hub_hits)));

        let local_mode = Arc::new(std::sync::Mutex::new("hub_mode".to_string()));
        let local_reqs = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let local_url = rt.block_on(spawn_mock_local_sync(
            Arc::clone(&local_mode),
            Arc::clone(&local_reqs),
        ));

        let store = Arc::new(MemoryHubTokenStore::default());
        let client = BackendClient::new(local_url, Some("local-secret".into()));
        let mut manager = HubManager::with_sync_timing(
            Arc::clone(&store) as Arc<dyn HubTokenStore>,
            Some(client),
            Duration::from_millis(30),
            Duration::from_millis(30),
            Duration::from_millis(200),
        );
        let (tx, rx) = std::sync::mpsc::channel::<HubMessage>();
        let send: Arc<dyn Fn(HubMessage) + Send + Sync> = Arc::new(move |msg| {
            let _ = tx.send(msg);
        });

        manager.handle(
            &rt,
            HubEffect::Connect {
                address: hub_url,
                token: Some("good-token".into()),
            },
            Arc::clone(&send),
        );
        let msg = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(
            matches!(
                msg.event,
                HubEvent::ConnectFinished {
                    outcome: HubProbeOutcome::Refused(ref detail),
                    saved_token: false,
                    ..
                } if detail == "This Roger is the hub."
            ),
            "unexpected event: {:?}",
            msg.event
        );
        manager.after_event(&rt, &msg.event, Arc::clone(&send));
        assert_eq!(store.get().unwrap(), None);

        std::thread::sleep(Duration::from_millis(120));
        let reqs = local_reqs.lock().unwrap();
        assert!(
            !reqs.iter().any(|r| r.starts_with("GET /api/sync/status ")),
            "expected no sync polling after 409 refusal, got: {reqs:?}"
        );
    }

    async fn spawn_mock_transfer_backend(
        hub_url: String,
        requests: Arc<std::sync::Mutex<Vec<String>>>,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let acknowledged = Arc::new(std::sync::atomic::AtomicBool::new(false));
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let (requests, acknowledged, hub_url) = (
                    Arc::clone(&requests),
                    Arc::clone(&acknowledged),
                    hub_url.clone(),
                );
                tokio::spawn(async move {
                    let req = read_http_request(&mut stream).await;
                    requests.lock().unwrap().push(req.clone());
                    let (status, body) = if req.starts_with("GET /api/hub/transfer ") {
                        (
                            "200 OK",
                            r#"{"status":{"id":"t-1","target":"Mac Mini","state":"done"}}"#
                                .to_string(),
                        )
                    } else if req.starts_with("GET /api/hub/transfer/connection ") {
                        if acknowledged.load(Ordering::SeqCst) {
                            ("404 Not Found", String::new())
                        } else {
                            (
                                "200 OK",
                                format!(r#"{{"address":"{hub_url}","token":"good-token"}}"#),
                            )
                        }
                    } else if req.starts_with("DELETE /api/hub/transfer/connection ") {
                        acknowledged.store(true, Ordering::SeqCst);
                        ("204 No Content", String::new())
                    } else if req.starts_with("POST /api/hub/transfer ") {
                        ("409 Conflict", r#"{"error":"A thread is merging."}"#.to_string())
                    } else {
                        (
                            "200 OK",
                            r#"{"on":true,"hub_name":"Mac Mini","state":"up_to_date"}"#.to_string(),
                        )
                    };
                    let response = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        format!("http://127.0.0.1:{}", addr.port())
    }

    #[test]
    fn a_transfer_finished_while_closed_is_saved_to_the_file_pushed_and_acknowledged() {
        let rt = Runtime::new().unwrap();
        let hub_mode = Arc::new(std::sync::Mutex::new("ok".to_string()));
        let hub_url = rt.block_on(spawn_mock_hub(hub_mode, Arc::new(AtomicUsize::new(0))));
        let requests = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let local_url = rt.block_on(spawn_mock_transfer_backend(
            hub_url.clone(),
            Arc::clone(&requests),
        ));
        let dir = tempfile::tempdir().unwrap();
        let store = hub_token_store(Some(dir.path()), false);
        store.set("token-of-the-old-hub").unwrap();
        let mut manager = HubManager::with_sync_timing(
            Arc::clone(&store),
            Some(BackendClient::new(local_url, Some("local-secret".into()))),
            Duration::from_secs(5),
            Duration::from_secs(60),
            Duration::from_millis(500),
        );
        let (tx, rx) = std::sync::mpsc::channel::<HubMessage>();
        let send: Arc<dyn Fn(HubMessage) + Send + Sync> = Arc::new(move |msg| {
            let _ = tx.send(msg);
        });
        let next = || rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let finish = || HubEffect::TransferFinish {
            target: "Mac Mini".into(),
        };

        manager.update_runtime_state(&rt, false, true, false, Arc::clone(&send));
        assert!(matches!(
            next().event,
            HubEvent::TransferStatusLoaded { ref status } if status.id == "t-1"
        ));

        manager.handle(&rt, finish(), Arc::clone(&send));
        manager.handle(&rt, finish(), Arc::clone(&send));
        let adopted = next();
        assert!(manager.accept(&adopted));
        assert!(matches!(
            adopted.event,
            HubEvent::TransferAdopted { ref address, info: Some(_), .. } if *address == hub_url
        ));
        assert_saved(dir.path(), "good-token");
        manager.after_event(&rt, &adopted.event, Arc::clone(&send));
        assert!(matches!(next().event, HubEvent::SyncStatusUpdated { .. }));

        manager.handle(&rt, HubEffect::TransferAcknowledge, Arc::clone(&send));
        std::thread::sleep(Duration::from_millis(200));
        manager.handle(&rt, finish(), Arc::clone(&send));
        assert_eq!(next().event, HubEvent::TransferSettled);

        manager.handle(
            &rt,
            HubEffect::TransferStart {
                node_id: "mini".into(),
            },
            Arc::clone(&send),
        );
        assert_eq!(
            next().event,
            HubEvent::TransferStarted {
                result: Err("A thread is merging.".into())
            }
        );

        let seen = requests.lock().unwrap();
        let count = |prefix: &str| seen.iter().filter(|r| r.starts_with(prefix)).count();
        assert_eq!(count("GET /api/hub/transfer/connection "), 2);
        assert_eq!(count("DELETE /api/hub/transfer/connection "), 1);
        assert!(seen
            .iter()
            .any(|r| r.starts_with("PUT /api/sync/hub ") && r.contains("good-token")));
    }

    const IMPORT_FAILED: &str = "Roger couldn't move the hub token out of the Keychain";

    #[derive(Default)]
    struct FakeKeychain {
        item: Mutex<Option<String>>,
        read_status: Option<i32>,
        delete_fails: AtomicBool,
        reads: AtomicUsize,
    }

    impl FakeKeychain {
        fn holding(token: &str) -> Arc<Self> {
            Arc::new(Self {
                item: Mutex::new(Some(token.to_string())),
                ..Self::default()
            })
        }

        fn item(&self) -> Option<String> {
            self.item.lock().unwrap().clone()
        }
    }

    impl LegacyHubToken for FakeKeychain {
        fn read(&self) -> Result<Option<String>, LegacyKeychainError> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            match self.read_status {
                Some(status) => Err(LegacyKeychainError(status)),
                None => Ok(self.item()),
            }
        }

        fn delete(&self) -> Result<(), LegacyKeychainError> {
            if self.delete_fails.load(Ordering::SeqCst) {
                return Err(LegacyKeychainError(-128));
            }
            let mut item = self.item.lock().map_err(|_| LegacyKeychainError(-1))?;
            *item = None;
            Ok(())
        }
    }

    fn token_file(dir: &Path) -> PathBuf {
        dir.join("hub_token")
    }

    fn write_token_file(dir: &Path, bytes: &[u8], mode: u32) {
        std::fs::write(token_file(dir), bytes).unwrap();
        std::fs::set_permissions(token_file(dir), std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn assert_saved(dir: &Path, token: &str) {
        assert_eq!(std::fs::read_to_string(token_file(dir)).unwrap(), token);
        let mode = std::fs::metadata(token_file(dir)).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1);
    }

    struct Window {
        manager: HubManager,
        send: Arc<dyn Fn(HubMessage) + Send + Sync>,
        messages: Receiver<HubMessage>,
    }

    impl Window {
        fn open(
            dir: &Path,
            keychain: Option<&Arc<FakeKeychain>>,
            local_client: Option<BackendClient>,
        ) -> Self {
            let mut manager = HubManager::new(
                hub_token_store(Some(dir), false),
                keychain.map(|keychain| Arc::clone(keychain) as Arc<dyn LegacyHubToken>),
                local_client,
            );
            manager.sync_visible_interval = Duration::from_millis(30);
            manager.sync_background_interval = Duration::from_millis(30);
            manager.probe_timeout = Duration::from_secs(1);
            let (tx, messages) = std::sync::mpsc::channel::<HubMessage>();
            let send: Arc<dyn Fn(HubMessage) + Send + Sync> = Arc::new(move |message| {
                let _ = tx.send(message);
            });
            Self {
                manager,
                send,
                messages,
            }
        }

        fn start(&mut self, rt: &Runtime, address: &str, connected: bool) {
            let prefs = HubPrefs {
                address: Some(address.to_string()),
                connected,
                hub_name: Some("Mac Mini".into()),
                last_seen_ms: None,
                dismissed_transfer: None,
            };
            self.manager
                .start_from_prefs(rt, &prefs, Arc::clone(&self.send));
        }

        fn handle(&mut self, rt: &Runtime, effect: HubEffect) {
            self.manager.handle(rt, effect, Arc::clone(&self.send));
        }

        fn wait_for(&self, wanted: impl Fn(&HubEvent) -> bool) -> HubEvent {
            loop {
                let message = self.messages.recv_timeout(Duration::from_secs(5)).unwrap();
                if self.manager.accept(&message) && wanted(&message.event) {
                    return message.event;
                }
            }
        }

        fn token_status(&self) -> Result<bool, String> {
            loop {
                let event = self.wait_for(|event| matches!(event, HubEvent::TokenStatus { .. }));
                if let HubEvent::TokenStatus { saved } = event {
                    break saved;
                }
            }
        }

        fn connect(&mut self, rt: &Runtime, address: &str, token: Option<&str>) -> HubProbeOutcome {
            self.handle(
                rt,
                HubEffect::Connect {
                    address: address.to_string(),
                    token: token.map(str::to_string),
                },
            );
            match self.wait_for(|event| matches!(event, HubEvent::ConnectFinished { .. })) {
                HubEvent::ConnectFinished { outcome, .. } => outcome,
                other => panic!("unexpected: {other:?}"),
            }
        }
    }

    struct Backends {
        rt: Runtime,
        hub: String,
        hub_hits: Arc<AtomicUsize>,
        local: String,
        local_requests: Arc<Mutex<Vec<String>>>,
    }

    impl Backends {
        fn start() -> Self {
            let rt = Runtime::new().unwrap();
            let hub_hits = Arc::new(AtomicUsize::new(0));
            let hub = rt.block_on(spawn_mock_hub(
                Arc::new(Mutex::new("ok".to_string())),
                Arc::clone(&hub_hits),
            ));
            let local_requests = Arc::new(Mutex::new(Vec::new()));
            let local = rt.block_on(spawn_mock_local_sync(
                Arc::new(Mutex::new("off".to_string())),
                Arc::clone(&local_requests),
            ));
            Self {
                rt,
                hub,
                hub_hits,
                local,
                local_requests,
            }
        }

        fn client(&self) -> Option<BackendClient> {
            Some(BackendClient::new(
                self.local.clone(),
                Some("local-secret".into()),
            ))
        }

        fn pushes(&self) -> Vec<String> {
            self.local_requests
                .lock()
                .unwrap()
                .iter()
                .filter(|request| request.starts_with("PUT /api/sync/hub "))
                .cloned()
                .collect()
        }

        fn wait_for_push(&self, token: &str) {
            let wanted = format!(r#""token":"{token}""#);
            for _ in 0..200 {
                if self.pushes().iter().any(|push| push.contains(&wanted)) {
                    assert!(self.pushes().iter().all(|push| push.contains(&wanted)));
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("the token was never sent to the local backend");
        }
    }

    #[test]
    fn pairing_saves_the_device_token_in_a_private_file_and_a_restart_reconnects_with_it() {
        let backends = Backends::start();
        let dir = tempfile::tempdir().unwrap();

        let mut window = Window::open(dir.path(), None, backends.client());
        let outcome = window.connect(&backends.rt, &backends.hub, Some("ABCD-EFGH"));
        assert!(matches!(outcome, HubProbeOutcome::Connected(_)), "{outcome:?}");
        assert_saved(dir.path(), "rgd_device-token");
        drop(window);

        let mut restarted = Window::open(dir.path(), None, None);
        restarted.start(&backends.rt, &backends.hub, true);
        let health = restarted.wait_for(|event| matches!(event, HubEvent::HealthCheck { .. }));
        assert!(
            matches!(
                health,
                HubEvent::HealthCheck {
                    outcome: HubProbeOutcome::Connected(_),
                    ..
                }
            ),
            "{health:?}"
        );
    }

    #[test]
    fn start_moves_the_old_keychain_item_into_the_file_before_anything_uses_it() {
        let backends = Backends::start();
        let dir = tempfile::tempdir().unwrap();
        let keychain = FakeKeychain::holding("good-token");

        let mut window = Window::open(dir.path(), Some(&keychain), backends.client());
        window.start(&backends.rt, &backends.hub, true);
        assert_eq!(window.token_status(), Ok(true));
        backends.wait_for_push("good-token");
        assert_saved(dir.path(), "good-token");
        assert_eq!(keychain.item(), None);
        assert_eq!(keychain.reads.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_refused_import_says_so_and_a_pasted_token_recovers_without_the_keychain() {
        let backends = Backends::start();
        let dir = tempfile::tempdir().unwrap();
        let keychain = Arc::new(FakeKeychain {
            item: Mutex::new(Some("old-token".to_string())),
            read_status: Some(-128),
            ..FakeKeychain::default()
        });

        let mut window = Window::open(dir.path(), Some(&keychain), backends.client());
        window.start(&backends.rt, &backends.hub, true);
        let message = window.token_status().unwrap_err();
        assert!(message.starts_with(IMPORT_FAILED), "{message}");
        assert!(message.ends_with("Paste the hub token or pair again."), "{message}");
        window
            .manager
            .on_backend_reconnected(&backends.rt, Arc::clone(&window.send));
        window.wait_for(|event| {
            matches!(
                event,
                HubEvent::HealthCheck {
                    outcome: HubProbeOutcome::SecretStoreError(error),
                    ..
                } if *error == message
            )
        });
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(backends.hub_hits.load(Ordering::SeqCst), 0);
        assert!(backends.local_requests.lock().unwrap().is_empty());
        assert_eq!(keychain.reads.load(Ordering::SeqCst), 1);
        assert!(!token_file(dir.path()).exists());

        let outcome = window.connect(&backends.rt, &backends.hub, Some("good-token"));
        assert!(matches!(outcome, HubProbeOutcome::Connected(_)), "{outcome:?}");
        assert_saved(dir.path(), "good-token");
        backends.wait_for_push("good-token");
        assert_eq!(keychain.reads.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn an_import_stopped_before_the_delete_finishes_on_the_next_start() {
        let backends = Backends::start();
        let dir = tempfile::tempdir().unwrap();
        let keychain = FakeKeychain::holding("good-token");
        keychain.delete_fails.store(true, Ordering::SeqCst);

        let mut window = Window::open(dir.path(), Some(&keychain), backends.client());
        window.start(&backends.rt, &backends.hub, true);
        assert_eq!(window.token_status(), Ok(true));
        assert_saved(dir.path(), "good-token");
        assert_eq!(keychain.item().as_deref(), Some("good-token"));
        drop(window);

        keychain.delete_fails.store(false, Ordering::SeqCst);
        let mut restarted = Window::open(dir.path(), Some(&keychain), backends.client());
        restarted.start(&backends.rt, &backends.hub, true);
        assert_eq!(restarted.token_status(), Ok(true));
        assert_eq!(keychain.item(), None);
        assert_saved(dir.path(), "good-token");
        assert_eq!(keychain.reads.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn clearing_the_token_removes_the_old_keychain_item_so_a_restart_stays_cleared() {
        let backends = Backends::start();
        for effect in [HubEffect::ClearToken, HubEffect::Disconnect] {
            let dir = tempfile::tempdir().unwrap();
            let keychain = FakeKeychain::holding("old-token");
            let mut window = Window::open(dir.path(), Some(&keychain), None);
            let outcome = window.connect(&backends.rt, &backends.hub, Some("good-token"));
            assert!(matches!(outcome, HubProbeOutcome::Connected(_)), "{outcome:?}");

            window.handle(&backends.rt, effect);
            for _ in 0..200 {
                if keychain.item().is_none() && !token_file(dir.path()).exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(keychain.item(), None);
            assert!(!token_file(dir.path()).exists());
            drop(window);

            let mut restarted = Window::open(dir.path(), Some(&keychain), None);
            restarted.start(&backends.rt, &backends.hub, false);
            assert_eq!(restarted.token_status(), Ok(false));
            assert!(!token_file(dir.path()).exists());
        }
    }

    #[test]
    fn a_damaged_token_file_is_reported_nothing_is_sent_and_a_new_token_replaces_it() {
        let cases: [(&[u8], u32, &str); 5] = [
            (b"", 0o600, "is empty"),
            (b" \n", 0o600, "is empty"),
            (&[0xff, 0xfe], 0o600, "isn't text"),
            (b"good-token", 0o644, "Run: chmod 600 '"),
            (b"good-token", 0o000, "couldn't read the hub token"),
        ];
        for (bytes, mode, expected) in cases {
            let backends = Backends::start();
            let dir = tempfile::tempdir().unwrap();
            write_token_file(dir.path(), bytes, mode);
            let keychain = FakeKeychain::holding("old-token");

            let mut window = Window::open(dir.path(), Some(&keychain), backends.client());
            window.start(&backends.rt, &backends.hub, true);
            let message = window.token_status().unwrap_err();
            let path = token_file(dir.path()).display().to_string();
            assert!(message.contains(expected), "{message}");
            assert!(message.contains(&path), "{message}");
            let failed = HubProbeOutcome::SecretStoreError(message.clone());
            assert_eq!(window.connect(&backends.rt, &backends.hub, None), failed);
            window.handle(
                &backends.rt,
                HubEffect::Test {
                    address: backends.hub.clone(),
                    token: None,
                },
            );
            window.wait_for(|event| {
                matches!(event, HubEvent::TestFinished { outcome, .. } if *outcome == failed)
            });

            let mut remote = Window::open(dir.path(), None, None);
            remote.start(&backends.rt, &backends.hub, true);
            remote.wait_for(|event| {
                matches!(event, HubEvent::HealthCheck { outcome, .. } if *outcome == failed)
            });
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(backends.hub_hits.load(Ordering::SeqCst), 0);
            assert!(backends.local_requests.lock().unwrap().is_empty());
            assert_eq!(keychain.item().as_deref(), Some("old-token"));
            drop(remote);

            let outcome = window.connect(&backends.rt, &backends.hub, Some("good-token"));
            assert!(matches!(outcome, HubProbeOutcome::Connected(_)), "{outcome:?}");
            assert_saved(dir.path(), "good-token");
        }
    }
}
