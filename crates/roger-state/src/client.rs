use crate::ConnectionStatus;
use anyhow::{anyhow, Context, Result};
use futures_util::{SinkExt, StreamExt};
use reqwest::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use roger_protocol::{
    HealthResponse, OrchDecision, OrchestratorSnapshot, ResolveDecisionBody, SendMessageBody,
    ServerEvent,
};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use url::Url;

pub const DEFAULT_BACKEND_URL: &str = "http://127.0.0.1:47821";
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(25);
const BACKOFF_BASE_MS: f64 = 1000.0;
const BACKOFF_FACTOR: f64 = 1.6;
const BACKOFF_CAP_MS: u64 = 10_000;

pub fn reconnect_backoff_ms(attempt: u32) -> u64 {
    let scaled = BACKOFF_BASE_MS * BACKOFF_FACTOR.powi(attempt.min(30) as i32);
    (scaled.round() as u64).min(BACKOFF_CAP_MS)
}

#[derive(Debug, Clone)]
pub struct BackendClient {
    base_url: String,
    auth_token: Option<String>,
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
            http,
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn auth_token(&self) -> Option<&str> {
        self.auth_token.as_deref()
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

    pub async fn health(&self) -> Result<HealthResponse> {
        let url = self.endpoint("/api/health");
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .with_context(|| format!("GET {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(anyhow!("health check failed ({status}): {body}"));
        }
        resp.json::<HealthResponse>()
            .await
            .context("decoding health response")
    }

    pub async fn fetch_orchestrator(&self) -> Result<OrchestratorSnapshot> {
        let url = self.endpoint("/api/orchestrator");
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .with_context(|| format!("GET {url}"))?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(anyhow!("fetch orchestrator failed ({status}): {body}"));
        }
        resp.json::<OrchestratorSnapshot>()
            .await
            .context("decoding orchestrator snapshot")
    }

    pub async fn resolve_decision(
        &self,
        decision_id: &str,
        body: &ResolveDecisionBody,
    ) -> Result<OrchDecision> {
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
        let url = self.endpoint(&format!("/api/chats/{chat_id}/messages"));
        let payload = SendMessageBody {
            content: content.to_string(),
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

    pub fn spawn_ws_stream(
        &self,
        event_tx: UnboundedSender<ServerEvent>,
        status_tx: UnboundedSender<ConnectionStatus>,
    ) -> JoinHandle<()> {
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

                match tokio_tungstenite::connect_async(&ws_url).await {
                    Ok((ws_stream, _)) => {
                        let _ = status_tx.send(ConnectionStatus::Connected);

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
                        }
                        attempt = attempt.saturating_add(1);
                    }
                }

                let backoff = Duration::from_millis(reconnect_backoff_ms(attempt.saturating_sub(1)));
                tokio::select! {
                    _ = event_tx.closed() => return,
                    _ = tokio::time::sleep(backoff) => {}
                }
            }
        })
    }
}
