use crate::ConnectionStatus;
use anyhow::{anyhow, Context, Result};
use futures_util::{SinkExt, StreamExt};
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION};
use roger_protocol::{
    AgentStatusView, AppSettings, ApprovalDecisionReq, AutonomyMode, ComputeSnapshot,
    GitDiffResponse, HealthResponse, LinearAssignedIssue, LinearAssignedIssues, McpServerConfig,
    OrchDecision, OrchDecisionChatMessage, OrchStandaloneChat, OrchTask, OrchestratorSnapshot,
    PatchStandaloneChatBody, PermissionDecisionReq, Project, ProjectRepoIndex, ResolveDecisionBody,
    RuntimeDiscoveryManifest, SendDecisionChatBody, SendTaskMessageBody, ServerEvent,
    SetTaskAutonomyBody, SlackThread, SpawnFollowupTaskBody, StandaloneChatResponse,
    StateSnapshotBundle, TaskDetailResponse, UnblockTaskBody, WorkerNodeView, WorkersResponse,
    SNAPSHOT_BUNDLE_SCHEMA_VERSION,
};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use url::Url;

pub const DEFAULT_BACKEND_URL: &str = "http://127.0.0.1:47821";
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(25);
const BACKOFF_BASE_MS: f64 = 1000.0;
const BACKOFF_FACTOR: f64 = 1.6;
const BACKOFF_CAP_MS: u64 = 10_000;

pub type WakeCallback = Arc<dyn Fn() + Send + Sync>;

pub fn reconnect_backoff_ms(attempt: u32) -> u64 {
    let scaled = BACKOFF_BASE_MS * BACKOFF_FACTOR.powi(attempt.min(30) as i32);
    (scaled.round() as u64).min(BACKOFF_CAP_MS)
}

/// Default location of Roger's `runtime.json` discovery file.
pub fn default_runtime_manifest_path() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("ROGER_RUNTIME_MANIFEST") {
        let p = PathBuf::from(explicit);
        if !p.as_os_str().is_empty() {
            return Some(p);
        }
    }
    if let Some(data_dir) = std::env::var_os("ROGER_DATA_DIR") {
        let p = PathBuf::from(data_dir);
        if !p.as_os_str().is_empty() {
            return Some(p.join("runtime.json"));
        }
    }
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    #[cfg(target_os = "macos")]
    {
        Some(home.join("Library/Application Support/Clankers/runtime.json"))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Some(home.join(".local/share/Clankers/runtime.json"))
    }
}

/// Reads and parses a `runtime.json` discovery manifest if present.
pub fn discover_runtime_manifest(explicit_path: Option<&Path>) -> Option<RuntimeDiscoveryManifest> {
    let path = explicit_path
        .map(PathBuf::from)
        .or_else(default_runtime_manifest_path)?;
    let raw = std::fs::read_to_string(path).ok()?;
    let manifest: RuntimeDiscoveryManifest = serde_json::from_str(&raw).ok()?;
    if manifest.url.trim().is_empty() && manifest.port == 0 {
        return None;
    }
    Some(manifest)
}

fn unix_timestamp_string() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("unix:{secs}")
}

#[derive(Debug, Clone)]
pub struct BackendClient {
    base_url: String,
    auth_token: Option<String>,
    read_only: bool,
    http: reqwest::Client,
}

impl Default for BackendClient {
    fn default() -> Self {
        Self::new(DEFAULT_BACKEND_URL, None)
    }
}

impl BackendClient {
    pub fn new(base_url: impl Into<String>, auth_token: Option<String>) -> Self {
        let raw_base = base_url.into();
        let trimmed = raw_base.trim().trim_end_matches('/');
        let normalized_base = if trimmed.is_empty() {
            DEFAULT_BACKEND_URL.to_string()
        } else {
            trimmed.to_string()
        };

        let normalized_token = auth_token.and_then(|t| {
            let trimmed = t.trim().to_string();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed)
            }
        });

        let mut headers = HeaderMap::new();
        if let Some(ref token) = normalized_token {
            if let Ok(value) = HeaderValue::from_str(&format!("Bearer {token}")) {
                headers.insert(AUTHORIZATION, value);
            }
        }

        let http = reqwest::Client::builder()
            .default_headers(headers)
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        Self {
            base_url: normalized_base,
            auth_token: normalized_token,
            read_only: false,
            http,
        }
    }

    pub fn with_read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn auth_token(&self) -> Option<&str> {
        self.auth_token.as_deref()
    }

    fn ensure_writable(&self, action: &str) -> Result<()> {
        if self.read_only {
            return Err(anyhow!(
                "read-only mode blocked '{action}' — launch with --writable to mutate live state"
            ));
        }
        Ok(())
    }

    pub fn ws_url(&self) -> String {
        let ws_base = if let Some(rest) = self.base_url.strip_prefix("https://") {
            format!("wss://{rest}")
        } else if let Some(rest) = self.base_url.strip_prefix("http://") {
            format!("ws://{rest}")
        } else if self.base_url.starts_with("ws://") || self.base_url.starts_with("wss://") {
            self.base_url.clone()
        } else {
            format!("ws://{}", self.base_url)
        };

        let raw = format!("{}/api/ws", ws_base.trim_end_matches('/'));
        match Url::parse(&raw) {
            Ok(mut parsed) => {
                if let Some(ref token) = self.auth_token {
                    parsed.query_pairs_mut().append_pair("token", token);
                }
                parsed.to_string()
            }
            Err(_) => {
                if let Some(ref token) = self.auth_token {
                    format!("{raw}?token={token}")
                } else {
                    raw
                }
            }
        }
    }

    fn endpoint(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    async fn get_json<T: serde::de::DeserializeOwned>(&self, path: &str, label: &str) -> Result<T> {
        let url = self.endpoint(path);
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .with_context(|| format!("GET {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(anyhow!("{label} failed ({status}): {body}"));
        }
        resp.json::<T>()
            .await
            .with_context(|| format!("decoding {label}"))
    }

    pub async fn health(&self) -> Result<HealthResponse> {
        self.get_json("/api/health", "health check").await
    }

    pub async fn fetch_orchestrator(&self) -> Result<OrchestratorSnapshot> {
        self.get_json("/api/orchestrator", "fetch orchestrator")
            .await
    }

    pub async fn fetch_projects(&self) -> Result<Vec<Project>> {
        self.get_json("/api/projects", "fetch projects").await
    }

    pub async fn fetch_repo_indexes(&self) -> Result<Vec<ProjectRepoIndex>> {
        self.get_json("/api/projects/repo-indexes", "fetch repo indexes")
            .await
    }

    pub async fn fetch_settings(&self) -> Result<AppSettings> {
        self.get_json("/api/settings", "fetch settings").await
    }

    pub async fn fetch_compute(&self) -> Result<ComputeSnapshot> {
        self.get_json("/api/system/compute", "fetch compute").await
    }

    pub async fn fetch_workers(&self) -> Result<Vec<WorkerNodeView>> {
        let resp: WorkersResponse = self.get_json("/api/workers", "fetch workers").await?;
        Ok(resp.workers)
    }

    pub async fn fetch_agents(&self) -> Result<Vec<AgentStatusView>> {
        self.get_json("/api/agents", "fetch agents").await
    }

    pub async fn fetch_mcp_servers(&self) -> Result<Vec<McpServerConfig>> {
        self.get_json("/api/mcp", "fetch mcp servers").await
    }

    pub async fn fetch_linear_issues(&self) -> Result<Vec<LinearAssignedIssue>> {
        let resp: LinearAssignedIssues = self
            .get_json("/api/integrations/linear/assigned", "fetch linear issues")
            .await?;
        Ok(resp.issues)
    }

    pub async fn fetch_slack_threads(&self) -> Result<Vec<SlackThread>> {
        self.get_json("/api/orchestrator/slack-threads", "fetch slack threads")
            .await
    }

    pub async fn fetch_task_detail(&self, task_id: &str) -> Result<TaskDetailResponse> {
        self.get_json(
            &format!("/api/orchestrator/tasks/{task_id}"),
            "fetch task detail",
        )
        .await
    }

    pub async fn fetch_task_diff(&self, task_id: &str) -> Result<GitDiffResponse> {
        self.get_json(
            &format!("/api/orchestrator/tasks/{task_id}/diff"),
            "fetch task diff",
        )
        .await
    }

    pub async fn fetch_decision_chat(
        &self,
        decision_id: &str,
    ) -> Result<Vec<OrchDecisionChatMessage>> {
        self.get_json(
            &format!("/api/orchestrator/decisions/{decision_id}/chat"),
            "fetch decision chat",
        )
        .await
    }

    /// Parallel fan-out across core Roger state endpoints.
    /// `/api/orchestrator` is required; secondary subsystems degrade gracefully if unavailable.
    pub async fn fetch_bootstrap(&self) -> Result<StateSnapshotBundle> {
        let (
            orch_res,
            projects_res,
            indexes_res,
            settings_res,
            compute_res,
            workers_res,
            agents_res,
            mcp_res,
            slack_res,
        ) = tokio::join!(
            self.fetch_orchestrator(),
            self.fetch_projects(),
            self.fetch_repo_indexes(),
            self.fetch_settings(),
            self.fetch_compute(),
            self.fetch_workers(),
            self.fetch_agents(),
            self.fetch_mcp_servers(),
            self.fetch_slack_threads(),
        );

        let orchestrator = orch_res?;
        Ok(StateSnapshotBundle {
            schema_version: SNAPSHOT_BUNDLE_SCHEMA_VERSION,
            captured_at: unix_timestamp_string(),
            source_url: Some(self.base_url.clone()),
            orchestrator,
            projects: projects_res.unwrap_or_default(),
            repo_indexes: indexes_res.unwrap_or_default(),
            settings: settings_res.ok(),
            compute: compute_res.ok(),
            workers: workers_res.unwrap_or_default(),
            agents: agents_res.unwrap_or_default(),
            mcp_servers: mcp_res.unwrap_or_default(),
            linear_issues: Vec::new(),
            slack_threads: slack_res.unwrap_or_default(),
            task_diffs: Default::default(),
            task_messages: Default::default(),
        })
    }

    pub async fn resolve_decision(
        &self,
        decision_id: &str,
        body: &ResolveDecisionBody,
    ) -> Result<OrchDecision> {
        self.ensure_writable("resolve_decision")?;
        let url = self.endpoint(&format!(
            "/api/orchestrator/decisions/{decision_id}/resolve"
        ));
        let resp = self
            .http
            .post(&url)
            .json(body)
            .send()
            .await
            .with_context(|| format!("POST {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("resolve decision failed ({status}): {text}"));
        }
        resp.json::<OrchDecision>()
            .await
            .context("decoding resolved decision")
    }

    pub async fn send_chat_message(&self, chat_id: &str, content: &str) -> Result<()> {
        self.ensure_writable("send_chat_message")?;
        let url = self.endpoint(&format!("/api/chats/{chat_id}/messages"));
        let payload = SendTaskMessageBody {
            content: content.to_string(),
            ..Default::default()
        };
        let resp = self
            .http
            .post(&url)
            .json(&payload)
            .send()
            .await
            .with_context(|| format!("POST {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("send chat message failed ({status}): {text}"));
        }
        Ok(())
    }

    pub async fn merge_task(&self, task_id: &str) -> Result<()> {
        self.ensure_writable("merge_task")?;
        let url = self.endpoint(&format!("/api/orchestrator/tasks/{task_id}/merge"));
        let resp = self
            .http
            .post(&url)
            .send()
            .await
            .with_context(|| format!("POST {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("merge task failed ({status}): {text}"));
        }
        Ok(())
    }

    pub async fn accept_task(&self, task_id: &str) -> Result<()> {
        self.ensure_writable("accept_task")?;
        let url = self.endpoint(&format!("/api/orchestrator/tasks/{task_id}/accept"));
        let resp = self
            .http
            .post(&url)
            .send()
            .await
            .with_context(|| format!("POST {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("accept task failed ({status}): {text}"));
        }
        Ok(())
    }

    pub async fn cancel_task(&self, task_id: &str) -> Result<OrchTask> {
        self.ensure_writable("cancel_task")?;
        let url = self.endpoint(&format!("/api/orchestrator/tasks/{task_id}/cancel"));
        let resp = self
            .http
            .post(&url)
            .send()
            .await
            .with_context(|| format!("POST {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("cancel task failed ({status}): {text}"));
        }
        resp.json::<OrchTask>()
            .await
            .context("decoding cancelled task")
    }

    pub async fn stop_task(&self, task_id: &str) -> Result<OrchTask> {
        self.ensure_writable("stop_task")?;
        let url = self.endpoint(&format!("/api/orchestrator/tasks/{task_id}/stop"));
        let resp = self
            .http
            .post(&url)
            .send()
            .await
            .with_context(|| format!("POST {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("stop task failed ({status}): {text}"));
        }
        resp.json::<OrchTask>()
            .await
            .context("decoding stopped task")
    }

    pub async fn unblock_task(&self, task_id: &str) -> Result<OrchTask> {
        self.ensure_writable("unblock_task")?;
        let url = self.endpoint(&format!("/api/orchestrator/tasks/{task_id}/unblock"));
        let resp = self
            .http
            .post(&url)
            .json(&UnblockTaskBody::default())
            .send()
            .await
            .with_context(|| format!("POST {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("unblock task failed ({status}): {text}"));
        }
        resp.json::<OrchTask>()
            .await
            .context("decoding unblocked task")
    }

    pub async fn send_task_message(&self, task_id: &str, content: &str) -> Result<OrchTask> {
        self.ensure_writable("send_task_message")?;
        let url = self.endpoint(&format!("/api/orchestrator/tasks/{task_id}/send"));
        let payload = SendTaskMessageBody {
            content: content.to_string(),
            ..Default::default()
        };
        let resp = self
            .http
            .post(&url)
            .json(&payload)
            .send()
            .await
            .with_context(|| format!("POST {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("send task message failed ({status}): {text}"));
        }
        resp.json::<OrchTask>()
            .await
            .context("decoding task after message send")
    }

    pub async fn spawn_followup_task(
        &self,
        source_task_id: &str,
        body: &SpawnFollowupTaskBody,
    ) -> Result<OrchTask> {
        self.ensure_writable("spawn_followup_task")?;
        let url = self.endpoint(&format!(
            "/api/orchestrator/tasks/{source_task_id}/spawn-followup"
        ));
        let resp = self
            .http
            .post(&url)
            .json(body)
            .send()
            .await
            .with_context(|| format!("POST {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("spawn followup task failed ({status}): {text}"));
        }
        resp.json::<OrchTask>()
            .await
            .context("decoding spawned followup task")
    }

    pub async fn set_task_autonomy(
        &self,
        task_id: &str,
        autonomy_mode: AutonomyMode,
    ) -> Result<()> {
        self.ensure_writable("set_task_autonomy")?;
        let url = self.endpoint(&format!("/api/orchestrator/tasks/{task_id}/autonomy"));
        let resp = self
            .http
            .post(&url)
            .json(&SetTaskAutonomyBody { autonomy_mode })
            .send()
            .await
            .with_context(|| format!("POST {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("set task autonomy failed ({status}): {text}"));
        }
        Ok(())
    }

    pub async fn respond_permission(
        &self,
        permission_id: &str,
        body: &PermissionDecisionReq,
    ) -> Result<()> {
        self.ensure_writable("respond_permission")?;
        let url = self.endpoint(&format!("/api/permissions/{permission_id}/respond"));
        let resp = self
            .http
            .post(&url)
            .json(body)
            .send()
            .await
            .with_context(|| format!("POST {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("respond permission failed ({status}): {text}"));
        }
        Ok(())
    }

    pub async fn respond_approval(
        &self,
        approval_id: &str,
        body: &ApprovalDecisionReq,
    ) -> Result<()> {
        self.ensure_writable("respond_approval")?;
        let url = self.endpoint(&format!("/api/approvals/{approval_id}/respond"));
        let resp = self
            .http
            .post(&url)
            .json(body)
            .send()
            .await
            .with_context(|| format!("POST {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("respond approval failed ({status}): {text}"));
        }
        Ok(())
    }

    pub async fn send_decision_chat(&self, decision_id: &str, content: &str) -> Result<()> {
        self.ensure_writable("send_decision_chat")?;
        let url = self.endpoint(&format!("/api/orchestrator/decisions/{decision_id}/chat"));
        let payload = SendDecisionChatBody {
            content: content.to_string(),
            question_id: None,
            ..Default::default()
        };
        let resp = self
            .http
            .post(&url)
            .json(&payload)
            .send()
            .await
            .with_context(|| format!("POST {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("send decision chat failed ({status}): {text}"));
        }
        Ok(())
    }

    pub async fn patch_settings(&self, patch: &Value) -> Result<AppSettings> {
        self.ensure_writable("patch_settings")?;
        let url = self.endpoint("/api/settings");
        let resp = self
            .http
            .patch(&url)
            .json(patch)
            .send()
            .await
            .with_context(|| format!("PATCH {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("patch settings failed ({status}): {text}"));
        }
        resp.json::<AppSettings>()
            .await
            .context("decoding patched settings")
    }

    pub async fn patch_standalone_chat(
        &self,
        chat_id: &str,
        body: &PatchStandaloneChatBody,
    ) -> Result<OrchStandaloneChat> {
        self.ensure_writable("patch_standalone_chat")?;
        let url = self.endpoint(&format!("/api/orchestrator/side-chats/{chat_id}"));
        let resp = self
            .http
            .patch(&url)
            .json(body)
            .send()
            .await
            .with_context(|| format!("PATCH {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("patch standalone chat failed ({status}): {text}"));
        }
        let parsed = resp
            .json::<StandaloneChatResponse>()
            .await
            .context("decoding patched standalone chat")?;
        Ok(parsed.side_chat)
    }

    pub async fn discard_standalone_chat(&self, chat_id: &str) -> Result<OrchStandaloneChat> {
        self.ensure_writable("discard_standalone_chat")?;
        let url = self.endpoint(&format!("/api/orchestrator/side-chats/{chat_id}/discard"));
        let resp = self
            .http
            .post(&url)
            .send()
            .await
            .with_context(|| format!("POST {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow!("discard standalone chat failed ({status}): {text}"));
        }
        let parsed = resp
            .json::<StandaloneChatResponse>()
            .await
            .context("decoding discarded standalone chat")?;
        Ok(parsed.side_chat)
    }

    pub fn spawn_ws_stream(
        &self,
        event_tx: UnboundedSender<ServerEvent>,
        status_tx: UnboundedSender<ConnectionStatus>,
    ) -> JoinHandle<()> {
        self.spawn_ws_stream_with_resync(event_tx, status_tx, None, None)
    }

    pub fn spawn_ws_stream_with_resync(
        &self,
        event_tx: UnboundedSender<ServerEvent>,
        status_tx: UnboundedSender<ConnectionStatus>,
        resync_tx: Option<UnboundedSender<StateSnapshotBundle>>,
        wake: Option<WakeCallback>,
    ) -> JoinHandle<()> {
        let client = self.clone();
        let ws_url = self.ws_url();
        tokio::spawn(async move {
            let mut attempt: u32 = 0;

            loop {
                if event_tx.is_closed() {
                    break;
                }

                let next_status = if attempt == 0 {
                    ConnectionStatus::Connecting
                } else {
                    ConnectionStatus::Reconnecting { attempt }
                };
                let _ = status_tx.send(next_status);
                if let Some(ref w) = wake {
                    w();
                }

                match tokio_tungstenite::connect_async(&ws_url).await {
                    Ok((ws_stream, _)) => {
                        let _ = status_tx.send(ConnectionStatus::Connected);
                        if let Some(ref w) = wake {
                            w();
                        }

                        if attempt > 0 {
                            if let Some(ref rtx) = resync_tx {
                                let resync_client = client.clone();
                                let rtx_clone = rtx.clone();
                                let wake_clone = wake.clone();
                                tokio::spawn(async move {
                                    if let Ok(bundle) = resync_client.fetch_bootstrap().await {
                                        let _ = rtx_clone.send(bundle);
                                        if let Some(ref w) = wake_clone {
                                            w();
                                        }
                                    }
                                });
                            }
                        }

                        let (mut write, mut read) = ws_stream.split();
                        let mut heartbeat = tokio::time::interval(HEARTBEAT_INTERVAL);
                        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                        heartbeat.tick().await;

                        loop {
                            tokio::select! {
                                _ = event_tx.closed() => {
                                    let _ = write.send(Message::Close(None)).await;
                                    return;
                                }
                                _ = heartbeat.tick() => {
                                    if write.send(Message::Text(r#"{"type":"ping"}"#.into())).await.is_err() {
                                        break;
                                    }
                                }
                                maybe_msg = read.next() => {
                                    match maybe_msg {
                                        Some(Ok(Message::Text(text))) => {
                                            if let Ok(event) = serde_json::from_str::<ServerEvent>(text.as_str()) {
                                                if event_tx.send(event).is_err() {
                                                    return;
                                                }
                                                if let Some(ref w) = wake {
                                                    w();
                                                }
                                            }
                                        }
                                        Some(Ok(Message::Ping(payload))) => {
                                            if write.send(Message::Pong(payload)).await.is_err() {
                                                break;
                                            }
                                        }
                                        Some(Ok(Message::Close(_))) | None | Some(Err(_)) => {
                                            break;
                                        }
                                        Some(Ok(_)) => {}
                                    }
                                }
                            }
                        }

                        attempt = 1;
                    }
                    Err(err) => {
                        if attempt == 0 {
                            let _ = status_tx.send(ConnectionStatus::Offline(err.to_string()));
                            if let Some(ref w) = wake {
                                w();
                            }
                        }
                        attempt = attempt.saturating_add(1);
                    }
                }

                let backoff =
                    Duration::from_millis(reconnect_backoff_ms(attempt.saturating_sub(1)));
                tokio::select! {
                    _ = event_tx.closed() => return,
                    _ = tokio::time::sleep(backoff) => {}
                }
            }
        })
    }
}
