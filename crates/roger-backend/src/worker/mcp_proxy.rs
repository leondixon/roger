use crate::runtime::acp_manager::SessionTokenStore;
use crate::worker::protocol::{StagedMediaFile, WorkerToHubFrame};
use axum::{
    body::Bytes,
    extract::State,
    http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{any, post},
    Json, Router,
};
use base64::Engine;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, Mutex};
use uuid::Uuid;

const MAX_STAGED_FILE_BYTES: u64 = 15 * 1024 * 1024;
const MCP_PROXY_TIMEOUT_SECS: u64 = 300;
const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

#[derive(Debug, Clone)]
pub struct ProxiedHttpResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: String,
}

#[derive(Clone)]
pub struct WorkerMcpProxy {
    pending: Arc<Mutex<HashMap<String, oneshot::Sender<ProxiedHttpResponse>>>>,
    outbound: Arc<RwLock<Option<mpsc::UnboundedSender<WorkerToHubFrame>>>>,
    hub_tokens: Arc<RwLock<HashMap<String, String>>>,
    session_tokens: SessionTokenStore,
}

impl WorkerMcpProxy {
    pub fn new(session_tokens: SessionTokenStore) -> Self {
        Self {
            pending: Arc::new(Mutex::new(HashMap::new())),
            outbound: Arc::new(RwLock::new(None)),
            hub_tokens: Arc::new(RwLock::new(HashMap::new())),
            session_tokens,
        }
    }

    pub fn set_outbound(&self, tx: Option<mpsc::UnboundedSender<WorkerToHubFrame>>) {
        if let Ok(mut guard) = self.outbound.write() {
            *guard = tx;
        }
    }

    pub fn clear_outbound_if_closed(&self) {
        if let Ok(mut guard) = self.outbound.write() {
            if guard.as_ref().is_some_and(|tx| tx.is_closed()) {
                *guard = None;
            }
        }
    }

    pub fn register_task_token(&self, task_id: &str, hub_session_token: &str) {
        if let Ok(mut guard) = self.hub_tokens.write() {
            guard.insert(task_id.to_string(), hub_session_token.to_string());
        }
    }

    pub fn clear_task_token(&self, task_id: &str) {
        if let Ok(mut guard) = self.hub_tokens.write() {
            guard.remove(task_id);
        }
    }

    pub async fn resolve_response(&self, req_id: &str, resp: ProxiedHttpResponse) {
        let tx = {
            let mut guard = self.pending.lock().await;
            guard.remove(req_id)
        };
        if let Some(tx) = tx {
            let _ = tx.send(resp);
        }
    }

    pub async fn fail_all_pending(&self) {
        let mut guard = self.pending.lock().await;
        for (_, tx) in guard.drain() {
            let _ = tx.send(ProxiedHttpResponse {
                status: 502,
                headers: HashMap::new(),
                body: json!({ "error": "Hub WebSocket disconnected" }).to_string(),
            });
        }
    }

    fn translate_bearer(&self, incoming: &str) -> String {
        if let Some(info) = self.session_tokens.lookup(incoming) {
            if let Ok(guard) = self.hub_tokens.read() {
                if let Some(hub_tok) = guard.get(&info.chat_id) {
                    return hub_tok.clone();
                }
            }
        }
        incoming.to_string()
    }

    pub async fn spawn(&self) -> Result<(u16, tokio::task::JoinHandle<()>), String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("bind worker mcp proxy: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("worker mcp proxy addr: {e}"))?
            .port();

        let router = Router::new()
            .route(
                "/mcp/orchestrator",
                post(proxy_handler)
                    .get(method_not_allowed)
                    .delete(method_not_allowed),
            )
            .route(
                "/mcp/integrations",
                post(proxy_handler)
                    .get(method_not_allowed)
                    .delete(method_not_allowed),
            )
            .route("/mcp/external/{id}", any(proxy_handler))
            .with_state(self.clone());

        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });

        Ok((port, handle))
    }
}

async fn method_not_allowed() -> impl IntoResponse {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        Json(json!({ "error": "Method not allowed" })),
    )
}

fn collect_staged_files_from_value(
    value: &Value,
    seen: &mut HashSet<String>,
    out: &mut Vec<StagedMediaFile>,
) {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                if matches!(k.as_str(), "path" | "source_path") {
                    if let Some(raw_path) = v.as_str() {
                        let trimmed = raw_path.trim();
                        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
                            let p = Path::new(trimmed);
                            if p.is_file() {
                                if let Ok(meta) = fs::metadata(p) {
                                    if meta.len() <= MAX_STAGED_FILE_BYTES {
                                        if let Ok(bytes) = fs::read(p) {
                                            let filename = p
                                                .file_name()
                                                .and_then(|n| n.to_str())
                                                .unwrap_or("attachment")
                                                .to_string();
                                            out.push(StagedMediaFile {
                                                worker_path: trimmed.to_string(),
                                                filename,
                                                content_b64: B64.encode(bytes),
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    collect_staged_files_from_value(v, seen, out);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_staged_files_from_value(item, seen, out);
            }
        }
        _ => {}
    }
}

fn extract_staged_media_files(body: &str) -> Vec<StagedMediaFile> {
    let Ok(parsed) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    if let Some(args) = parsed.pointer("/params/arguments") {
        collect_staged_files_from_value(args, &mut seen, &mut out);
    }
    out
}

fn is_hop_by_hop_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailers"
            | "transfer-encoding"
            | "upgrade"
            | "content-length"
            | "content-encoding"
    )
}

async fn proxy_handler(
    State(proxy): State<WorkerMcpProxy>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body_bytes: Bytes,
) -> Response {
    let tx = proxy.outbound.read().ok().and_then(|g| g.clone());
    let Some(tx) = tx else {
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": "Hub WebSocket not connected" })),
        )
            .into_response();
    };

    let raw_auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    let incoming_bearer = crate::auth::extract_bearer(raw_auth).unwrap_or("");
    let bearer_token = proxy.translate_bearer(incoming_bearer);

    let path_and_query = uri
        .path_and_query()
        .map(|pq| pq.as_str().to_string())
        .unwrap_or_else(|| uri.path().to_string());
    let body = String::from_utf8_lossy(&body_bytes).into_owned();
    let staged_files = extract_staged_media_files(&body);

    let req_id = format!("mcp_{}", Uuid::new_v4().simple());
    let (resp_tx, resp_rx) = oneshot::channel();
    {
        let mut guard = proxy.pending.lock().await;
        guard.insert(req_id.clone(), resp_tx);
    }

    let frame = WorkerToHubFrame::McpHttpRequest {
        req_id: req_id.clone(),
        method: method.as_str().to_string(),
        path_and_query,
        bearer_token,
        body,
        staged_files,
    };

    if tx.send(frame).is_err() {
        proxy.pending.lock().await.remove(&req_id);
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": "Hub WebSocket send failed" })),
        )
            .into_response();
    }

    match tokio::time::timeout(Duration::from_secs(MCP_PROXY_TIMEOUT_SECS), resp_rx).await {
        Ok(Ok(proxied)) => {
            let status = StatusCode::from_u16(proxied.status).unwrap_or(StatusCode::BAD_GATEWAY);
            let mut resp = (status, proxied.body).into_response();
            let resp_headers = resp.headers_mut();
            for (k, v) in proxied.headers {
                if is_hop_by_hop_header(&k) {
                    continue;
                }
                if let (Ok(name), Ok(val)) = (
                    HeaderName::from_bytes(k.as_bytes()),
                    HeaderValue::from_str(&v),
                ) {
                    resp_headers.insert(name, val);
                }
            }
            resp
        }
        Ok(Err(_)) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": "MCP proxy response channel closed" })),
        )
            .into_response(),
        Err(_) => {
            proxy.pending.lock().await.remove(&req_id);
            (
                StatusCode::GATEWAY_TIMEOUT,
                Json(json!({ "error": "MCP proxy timed out waiting for Hub" })),
            )
                .into_response()
        }
    }
}
