//! Starts, tracks and stops disposable sandbox backends for mockups.
//! What a sandbox does once it is running is `crate::sandbox_mode`.

mod egress;
mod launch;
mod preview;
mod profile;
mod record;
mod routes;
mod sweep;
#[cfg(test)]
mod tests;
mod tools;

pub use launch::LaunchConfig;
pub use preview::{content_security_policy, inject_client};
pub use routes::router;

use crate::models::AppSettings;
use futures_util::future::join_all;
use launch::Instance;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

const MAX_RUNNING: usize = 2;

/// Where a mockup preview connects. The token only opens this sandbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxConnection {
    pub port: u16,
    pub token: String,
    /// Bundled `sandbox-client/mockClient.ts`, which defines `window.roger`.
    pub client_js: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SandboxStatus {
    Starting,
    Ready,
    Failed,
}

/// What the UI sees. The port and token stay out of it.
#[derive(Debug, Clone, Serialize)]
pub struct Sandbox {
    pub id: String,
    pub artifact_id: String,
    pub status: SandboxStatus,
    pub error: Option<String>,
    pub model_available: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxError {
    Unsupported(&'static str),
    Full,
    NotFound,
    ShuttingDown,
}

/// The task that owns one sandbox's process from launch to cleanup.
struct Supervisor {
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

impl Supervisor {
    /// Returns once the processes are gone and the folder is deleted.
    async fn stop(self) {
        // It may already have finished on its own.
        let _ = self.stop.send(());
        if let Err(e) = self.task.await {
            eprintln!("[sandbox] supervisor failed: {e}");
        }
    }
}

struct Entry {
    sandbox: Sandbox,
    connection: Option<SandboxConnection>,
    last_used: Instant,
    supervisor: Option<Supervisor>,
}

#[derive(Clone)]
pub struct SandboxManager {
    config: Arc<LaunchConfig>,
    entries: Arc<Mutex<HashMap<String, Entry>>>,
    /// Held while sandboxes are added, reset or removed. `true` once shutting down.
    changes: Arc<tokio::sync::Mutex<bool>>,
}

impl SandboxManager {
    pub fn new() -> Self {
        Self::with_config(LaunchConfig::from_env())
    }

    pub fn with_config(config: LaunchConfig) -> Self {
        Self {
            config: Arc::new(config),
            entries: Arc::default(),
            changes: Arc::default(),
        }
    }

    fn entries(&self) -> MutexGuard<'_, HashMap<String, Entry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn update(&self, id: &str, change: impl FnOnce(&mut Entry)) {
        if let Some(entry) = self.entries().get_mut(id) {
            change(entry);
        }
    }

    pub fn unsupported_reason(&self) -> Option<&'static str> {
        self.config.unsupported_reason()
    }

    pub fn list(&self) -> Vec<Sandbox> {
        let mut all: Vec<Sandbox> = self.entries().values().map(|e| e.sandbox.clone()).collect();
        all.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        all
    }

    pub fn get(&self, id: &str) -> Option<Sandbox> {
        self.entries().get(id).map(|e| e.sandbox.clone())
    }

    /// `true` when a new one was started rather than the artifact's existing one returned.
    pub async fn create(
        &self,
        artifact_id: &str,
        settings: AppSettings,
    ) -> Result<(Sandbox, bool), SandboxError> {
        if let Some(reason) = self.unsupported_reason() {
            return Err(SandboxError::Unsupported(reason));
        }
        let closed = self.changes.lock().await;
        if *closed {
            return Err(SandboxError::ShuttingDown);
        }
        let mut entries = self.entries();
        let existing = entries
            .values_mut()
            .find(|e| e.sandbox.artifact_id == artifact_id);
        let failed_id = match existing {
            Some(entry) if entry.sandbox.status != SandboxStatus::Failed => {
                entry.last_used = Instant::now();
                return Ok((entry.sandbox.clone(), false));
            }
            existing => existing.map(|e| e.sandbox.id.clone()),
        };
        if running(&entries) >= MAX_RUNNING {
            return Err(SandboxError::Full);
        }
        // Trying again replaces the failed one.
        if let Some(id) = failed_id {
            entries.remove(&id);
        }
        let id = format!("sbx_{}", &uuid::Uuid::new_v4().simple().to_string()[..12]);
        let sandbox = Sandbox {
            id: id.clone(),
            artifact_id: artifact_id.to_string(),
            status: SandboxStatus::Starting,
            error: None,
            model_available: false,
            created_at: chrono::Utc::now().to_rfc3339(),
        };
        entries.insert(
            id.clone(),
            Entry {
                sandbox: sandbox.clone(),
                connection: None,
                last_used: Instant::now(),
                supervisor: Some(self.supervise(id, artifact_id.to_string(), settings)),
            },
        );
        Ok((sandbox, true))
    }

    pub async fn reset(&self, id: &str, settings: AppSettings) -> Result<Sandbox, SandboxError> {
        let manager = self.clone();
        let id = id.to_string();
        // Its own task: a dropped request must not leave a sandbox stopped but still listed.
        tokio::spawn(async move { manager.restart(id, settings).await })
            .await
            .unwrap_or(Err(SandboxError::NotFound))
    }

    async fn restart(&self, id: String, settings: AppSettings) -> Result<Sandbox, SandboxError> {
        let closed = self.changes.lock().await;
        if *closed {
            return Err(SandboxError::ShuttingDown);
        }
        let (artifact_id, supervisor) = {
            let mut entries = self.entries();
            let full = running(&entries) >= MAX_RUNNING;
            let entry = entries.get_mut(&id).ok_or(SandboxError::NotFound)?;
            if entry.sandbox.status == SandboxStatus::Failed && full {
                return Err(SandboxError::Full);
            }
            entry.sandbox.status = SandboxStatus::Starting;
            entry.connection = None;
            (entry.sandbox.artifact_id.clone(), entry.supervisor.take())
        };
        if let Some(supervisor) = supervisor {
            supervisor.stop().await;
        }
        let supervisor = self.supervise(id.clone(), artifact_id, settings);
        let mut entries = self.entries();
        // Gone only if it idled out while being stopped.
        let entry = entries.get_mut(&id).ok_or(SandboxError::NotFound)?;
        entry.sandbox.status = SandboxStatus::Starting;
        entry.sandbox.error = None;
        entry.sandbox.model_available = false;
        entry.connection = None;
        entry.supervisor = Some(supervisor);
        Ok(entry.sandbox.clone())
    }

    /// `false` when there is no such sandbox.
    pub async fn delete(&self, id: &str) -> bool {
        let manager = self.clone();
        let id = id.to_string();
        tokio::spawn(async move {
            let _changes = manager.changes.lock().await;
            let Some(entry) = manager.entries().remove(&id) else {
                return false;
            };
            if let Some(supervisor) = entry.supervisor {
                supervisor.stop().await;
            }
            true
        })
        .await
        .unwrap_or(false)
    }

    /// Marks a sandbox as in use. `false` when there is no such sandbox.
    pub fn heartbeat(&self, id: &str) -> bool {
        let mut entries = self.entries();
        let entry = entries.get_mut(id);
        entry.map(|e| e.last_used = Instant::now()).is_some()
    }

    /// `None` unless sandbox `id` is ready and belongs to `artifact_id`.
    pub async fn connection(&self, id: &str, artifact_id: &str) -> Option<SandboxConnection> {
        let mut entries = self.entries();
        let entry = entries
            .get_mut(id)
            .filter(|e| e.sandbox.artifact_id == artifact_id)?;
        let connection = entry.connection.clone()?;
        entry.last_used = Instant::now();
        Some(connection)
    }

    /// Clears processes and folders left by a live backend that did not shut down cleanly.
    pub async fn clear_leftovers(&self) {
        record::clear_leftovers(&self.config.roots).await;
    }

    pub async fn stop_all(&self) {
        let mut closed = self.changes.lock().await;
        *closed = true;
        let supervisors: Vec<Supervisor> = self
            .entries()
            .drain()
            .filter_map(|(_, entry)| entry.supervisor)
            .collect();
        join_all(supervisors.into_iter().map(Supervisor::stop)).await;
    }

    fn supervise(&self, id: String, artifact_id: String, settings: AppSettings) -> Supervisor {
        let (stop, mut stopped) = oneshot::channel();
        let manager = self.clone();
        let task = tokio::spawn(async move {
            let config = manager.config.clone();
            let mut instance = Instance::new(&config, &id);
            let launched = tokio::select! {
                _ = &mut stopped => None,
                result = instance.launch(&config, &artifact_id, &settings, |available| {
                    manager.update(&id, |e| e.sandbox.model_available = available)
                }) => Some(result),
            };
            let ready = match launched {
                Some(Ok(ready)) => ready,
                Some(Err(error)) => {
                    eprintln!("[sandbox] {id}: {error}");
                    instance.destroy().await;
                    manager.update(&id, |e| fail(e, error));
                    return;
                }
                None => return instance.destroy().await,
            };
            let token = ready.token.clone();
            manager.update(&id, |e| {
                e.sandbox.status = SandboxStatus::Ready;
                e.last_used = Instant::now();
                e.connection = Some(SandboxConnection {
                    port: ready.port,
                    token: ready.token,
                    client_js: ready.client_js,
                });
            });
            loop {
                tokio::select! {
                    _ = &mut stopped => return instance.destroy().await,
                    _ = tokio::time::sleep(config.watch_interval) => {}
                }
                if let Some(status) = instance.exit_status() {
                    let tail = instance.log_tail().replace(&token, "[token]");
                    instance.destroy().await;
                    let error = format!("The sandbox stopped unexpectedly ({status}).\n{tail}");
                    manager.update(&id, |e| fail(e, error));
                    return;
                }
                let idle = manager
                    .entries()
                    .get(&id)
                    .is_none_or(|e| e.last_used.elapsed() >= config.idle_timeout);
                if idle {
                    manager.update(&id, |e| e.connection = None);
                    instance.destroy().await;
                    manager.entries().remove(&id);
                    return;
                }
            }
        });
        Supervisor { stop, task }
    }

    /// The folder a sandbox runs in, for tests that look inside one.
    #[cfg(test)]
    fn root_of(&self, id: &str) -> std::path::PathBuf {
        self.config.roots.join(id)
    }
}

fn running(entries: &HashMap<String, Entry>) -> usize {
    entries
        .values()
        .filter(|e| e.sandbox.status != SandboxStatus::Failed)
        .count()
}

fn fail(entry: &mut Entry, error: String) {
    entry.sandbox.status = SandboxStatus::Failed;
    entry.sandbox.error = Some(error);
    entry.connection = None;
}
