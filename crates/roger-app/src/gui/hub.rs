use roger_shell::keychain::{SecretStore, HUB_KEYCHAIN_SERVICE};
use roger_state::clock::now_ms;
use roger_state::features::settings::{
    HUB_CHECK_INTERVAL_SECS, HUB_CHECK_MAX_BACKOFF_SECS,
};
use roger_state::prefs::HubPrefs;
use roger_state::{
    probe_hub, validate_hub_address, HubEffect, HubEvent, HubProbeOutcome, HUB_PROBE_TIMEOUT,
};
use std::path::Path;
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
}

#[derive(Debug)]
pub(super) struct HubMessage {
    pub(super) kind: HubEventKind,
    pub(super) generation: u64,
    pub(super) event: HubEvent,
}

pub(super) struct HubManager {
    secrets: Arc<dyn SecretStore>,
    account: String,
    poll_generation: u64,
    test_generation: u64,
    action_task: Option<AbortHandle>,
    poll_task: Option<AbortHandle>,
    poll_base_interval: Duration,
    poll_max_backoff: Duration,
    probe_timeout: Duration,
}

fn account_for_data_dir(data_dir: Option<&Path>) -> String {
    let Some(dir) = data_dir else {
        return "default".to_string();
    };
    std::fs::canonicalize(dir)
        .unwrap_or_else(|_| dir.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn backoff_delay(base: Duration, max: Duration, consecutive_failures: u32) -> Duration {
    if consecutive_failures == 0 {
        return base;
    }
    let factor = 1u32 << consecutive_failures.min(4);
    base.saturating_mul(factor).min(max)
}

impl HubManager {
    pub(super) fn new(secrets: Arc<dyn SecretStore>, data_dir: Option<&Path>) -> Self {
        Self {
            secrets,
            account: account_for_data_dir(data_dir),
            poll_generation: 0,
            test_generation: 0,
            action_task: None,
            poll_task: None,
            poll_base_interval: Duration::from_secs(HUB_CHECK_INTERVAL_SECS),
            poll_max_backoff: Duration::from_secs(HUB_CHECK_MAX_BACKOFF_SECS),
            probe_timeout: HUB_PROBE_TIMEOUT,
        }
    }

    #[cfg(test)]
    fn with_timing(
        secrets: Arc<dyn SecretStore>,
        account: impl Into<String>,
        poll_base_interval: Duration,
        poll_max_backoff: Duration,
        probe_timeout: Duration,
    ) -> Self {
        Self {
            secrets,
            account: account.into(),
            poll_generation: 0,
            test_generation: 0,
            action_task: None,
            poll_task: None,
            poll_base_interval,
            poll_max_backoff,
            probe_timeout,
        }
    }

    pub(super) fn accept(&self, message: &HubMessage) -> bool {
        match message.kind {
            HubEventKind::Test => message.generation == self.test_generation,
            HubEventKind::TokenStatus | HubEventKind::Connect | HubEventKind::Poll => {
                message.generation == self.poll_generation
            }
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
            let secrets = Arc::clone(&self.secrets);
            let account = self.account.clone();
            let send_status = Arc::clone(&send);
            runtime.spawn(async move {
                let read = tokio::task::spawn_blocking(move || {
                    secrets.get(HUB_KEYCHAIN_SERVICE, &account)
                })
                .await;
                let has_saved_token = matches!(read, Ok(Ok(Some(ref t))) if !t.trim().is_empty());
                send_status(HubMessage {
                    kind: HubEventKind::TokenStatus,
                    generation,
                    event: HubEvent::TokenStatus { has_saved_token },
                });
            });
        }
        if prefs.connected {
            if let Some(address) = prefs
                .address
                .as_deref()
                .and_then(|raw| validate_hub_address(raw).ok())
            {
                self.start_polling(runtime, address, true, send);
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
                let secrets = Arc::clone(&self.secrets);
                let account = self.account.clone();
                let timeout = self.probe_timeout;
                let handle = runtime.spawn(async move {
                    let resolved = match resolve_token(secrets, account, token).await {
                        Ok(resolved) => resolved,
                        Err(()) => {
                            send(HubMessage {
                                kind: HubEventKind::Test,
                                generation,
                                event: HubEvent::TestFinished {
                                    address,
                                    outcome: HubProbeOutcome::KeychainError,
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
                if let Some(task) = self.action_task.take() {
                    task.abort();
                }
                self.poll_generation += 1;
                let generation = self.poll_generation;
                let secrets = Arc::clone(&self.secrets);
                let account = self.account.clone();
                let timeout = self.probe_timeout;
                let handle = runtime.spawn(async move {
                    let typed = token.clone();
                    let resolved = match resolve_token(Arc::clone(&secrets), account.clone(), token)
                        .await
                    {
                        Ok(resolved) => resolved,
                        Err(()) => {
                            send(HubMessage {
                                kind: HubEventKind::Connect,
                                generation,
                                event: HubEvent::ConnectFinished {
                                    address,
                                    outcome: HubProbeOutcome::KeychainError,
                                    saved_token: false,
                                    at_ms: now_ms(),
                                },
                            });
                            return;
                        }
                    };
                    let outcome = probe_hub(&address, resolved.as_deref(), timeout).await;
                    if let HubProbeOutcome::Connected(info) = outcome {
                        let saved_token = if let Some(new_token) = typed {
                            let write = tokio::task::spawn_blocking(move || {
                                secrets.set(HUB_KEYCHAIN_SERVICE, &account, &new_token)
                            })
                            .await;
                            match write {
                                Ok(Ok(())) => true,
                                _ => {
                                    send(HubMessage {
                                        kind: HubEventKind::Connect,
                                        generation,
                                        event: HubEvent::ConnectFinished {
                                            address,
                                            outcome: HubProbeOutcome::KeychainError,
                                            saved_token: false,
                                            at_ms: now_ms(),
                                        },
                                    });
                                    return;
                                }
                            }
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
                if let Some(task) = self.action_task.take() {
                    task.abort();
                }
                self.poll_generation += 1;
                self.test_generation += 1;
                self.delete_saved_token(runtime);
            }
            HubEffect::ClearToken => {
                if let Some(task) = self.action_task.take() {
                    task.abort();
                }
                self.poll_generation += 1;
                self.test_generation += 1;
                self.delete_saved_token(runtime);
            }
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
        let secrets = Arc::clone(&self.secrets);
        let account = self.account.clone();
        let base = self.poll_base_interval;
        let max = self.poll_max_backoff;
        let timeout = self.probe_timeout;
        let handle = runtime.spawn(async move {
            let mut consecutive_failures = 0u32;
            if !immediate {
                tokio::time::sleep(base).await;
            }
            loop {
                let outcome = match resolve_token(Arc::clone(&secrets), account.clone(), None).await
                {
                    Ok(token) => probe_hub(&address, token.as_deref(), timeout).await,
                    Err(()) => HubProbeOutcome::KeychainError,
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
        let secrets = Arc::clone(&self.secrets);
        let account = self.account.clone();
        runtime.spawn(async move {
            let result = tokio::task::spawn_blocking(move || {
                secrets.delete(HUB_KEYCHAIN_SERVICE, &account)
            })
            .await;
            if let Ok(Err(error)) = result {
                tracing::warn!(%error, "could not remove hub token from Keychain");
            }
        });
    }
}

impl Drop for HubManager {
    fn drop(&mut self) {
        self.stop_polling();
        if let Some(task) = self.action_task.take() {
            task.abort();
        }
    }
}

async fn resolve_token(
    secrets: Arc<dyn SecretStore>,
    account: String,
    typed: Option<String>,
) -> Result<Option<String>, ()> {
    if typed.is_some() {
        return Ok(typed);
    }
    let result =
        tokio::task::spawn_blocking(move || secrets.get(HUB_KEYCHAIN_SERVICE, &account)).await;
    match result {
        Ok(Ok(token)) => Ok(token.filter(|t| !t.trim().is_empty())),
        Ok(Err(error)) => {
            tracing::warn!(%error, "could not read hub token from Keychain");
            Err(())
        }
        Err(_) => Err(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_shell::keychain::MemorySecretStore;
    use std::sync::atomic::{AtomicUsize, Ordering};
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
                            if req.contains("authorization: Bearer good-token")
                                || req.contains("Authorization: Bearer good-token")
                            {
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
    fn connect_saves_token_polls_with_backoff_and_disconnect_stops_polling() {
        let rt = Runtime::new().unwrap();
        let mode = Arc::new(std::sync::Mutex::new("ok".to_string()));
        let hits = Arc::new(AtomicUsize::new(0));
        let url = rt.block_on(spawn_mock_hub(Arc::clone(&mode), Arc::clone(&hits)));

        let store = Arc::new(MemorySecretStore::default());
        let mut manager = HubManager::with_timing(
            Arc::clone(&store) as Arc<dyn SecretStore>,
            "test-acct",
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
        assert_eq!(
            store.get(HUB_KEYCHAIN_SERVICE, "test-acct").unwrap().as_deref(),
            Some("good-token")
        );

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
        assert_eq!(
            store.get(HUB_KEYCHAIN_SERVICE, "test-acct").unwrap(),
            None
        );
    }

    #[test]
    fn test_connection_distinguishes_401_404_not_hub_and_timeout() {
        let rt = Runtime::new().unwrap();
        let mode = Arc::new(std::sync::Mutex::new("ok".to_string()));
        let hits = Arc::new(AtomicUsize::new(0));
        let url = rt.block_on(spawn_mock_hub(Arc::clone(&mode), Arc::clone(&hits)));

        let store = Arc::new(MemorySecretStore::default());
        let mut manager = HubManager::with_timing(
            Arc::clone(&store) as Arc<dyn SecretStore>,
            "test-acct",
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
        assert_eq!(store.get(HUB_KEYCHAIN_SERVICE, "test-acct").unwrap(), None);
    }
}
