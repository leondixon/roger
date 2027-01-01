use roger_runtime::acp_manager::SessionTokenStore;
use crate::protocol::{StagedMediaFile, WorkerToHubFrame};
use axum::{
    body::Bytes,
    extract::State,
    http::{header, HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{any, post},
    Json, Router,
};
use base64::Engine;
use ring::digest::{Context, SHA256};
use roger_integrations::external::{is_browser_capture_available, ExternalIntegrations};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

const MAX_INLINE_BYTES_PER_CALL: u64 = 15 * 1024 * 1024;
const MAX_PULL_MEDIA_BYTES: u64 = 512 * 1024 * 1024;
const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

#[derive(Debug, Clone)]
pub struct ProxiedHttpResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: String,
}

type HubSession = mpsc::UnboundedSender<WorkerToHubFrame>;

struct PendingCall {
    session: HubSession,
    reply: oneshot::Sender<ProxiedHttpResponse>,
    task_id: Option<String>,
    staged: Vec<PathBuf>,
}

#[derive(Clone, Default)]
struct PendingCalls(Arc<Mutex<HashMap<String, PendingCall>>>);

impl PendingCalls {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, PendingCall>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn fail_where(&self, lost: impl Fn(&HubSession) -> bool) {
        for (_, call) in self.lock().extract_if(|_, call| lost(&call.session)) {
            let _ = call.reply.send(ProxiedHttpResponse {
                status: 502,
                headers: HashMap::new(),
                body: json!({ "error": "Hub WebSocket disconnected" }).to_string(),
            });
        }
    }
}

/// why: an agent that hangs up drops its request here, and the hub must not act on it later.
struct CancelOnDrop {
    pending: PendingCalls,
    session: HubSession,
    req_id: String,
}

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        if self.pending.lock().remove(&self.req_id).is_some() {
            let _ = self.session.send(WorkerToHubFrame::McpHttpCancel {
                req_id: self.req_id.clone(),
            });
        }
    }
}

struct TempCapture(PathBuf);

impl Drop for TempCapture {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[derive(Clone)]
pub struct WorkerMcpProxy {
    pending: PendingCalls,
    outbound: Arc<RwLock<Option<HubSession>>>,
    hub_tokens: Arc<RwLock<HashMap<String, String>>>,
    session_tokens: SessionTokenStore,
    data_dir: Option<PathBuf>,
}

impl WorkerMcpProxy {
    pub fn with_data_dir(session_tokens: SessionTokenStore, data_dir: PathBuf) -> Self {
        Self {
            pending: PendingCalls::default(),
            outbound: Arc::new(RwLock::new(None)),
            hub_tokens: Arc::new(RwLock::new(HashMap::new())),
            session_tokens,
            data_dir: Some(data_dir),
        }
    }

    /// why: the hub answers on its newest connection only, so calls sent on an older one are lost.
    pub fn open_session(&self, tx: &HubSession) {
        let mut outbound = self.outbound.write().unwrap_or_else(PoisonError::into_inner);
        *outbound = Some(tx.clone());
        drop(outbound);
        self.pending.fail_where(|session| !session.same_channel(tx));
    }

    pub fn close_session(&self, tx: &HubSession) {
        let mut outbound = self.outbound.write().unwrap_or_else(PoisonError::into_inner);
        outbound.take_if(|current| current.same_channel(tx));
        drop(outbound);
        self.pending.fail_where(|session| session.same_channel(tx));
    }

    /// why: the hub may read a file outside the thread's folders only while a call names it.
    pub fn is_staged(&self, task_id: &str, path: &Path) -> bool {
        self.pending.lock().values().any(|call| {
            call.task_id.as_deref() == Some(task_id) && call.staged.iter().any(|p| p == path)
        })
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

    pub fn resolve_response(&self, req_id: &str, resp: ProxiedHttpResponse) {
        let call = self.pending.lock().remove(req_id);
        if let Some(call) = call {
            let _ = call.reply.send(resp);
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

fn format_sha256_hex(digest: &ring::digest::Digest) -> String {
    let mut hex = String::with_capacity(digest.as_ref().len() * 2);
    for b in digest.as_ref() {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn stream_sha256_file(path: &Path) -> std::io::Result<(u64, String)> {
    let mut file = fs::File::open(path)?;
    let mut ctx = Context::new(&SHA256);
    let mut buf = [0u8; 64 * 1024];
    let mut total: u64 = 0;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        ctx.update(&buf[..n]);
        total = total.saturating_add(n as u64);
    }
    Ok((total, format_sha256_hex(&ctx.finish())))
}

fn collect_staged_files_from_value(
    value: &Value,
    task_id: Option<&str>,
    seen: &mut HashSet<String>,
    inline_left: &mut u64,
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
                                    let file_len = meta.len();
                                    let filename = p
                                        .file_name()
                                        .and_then(|n| n.to_str())
                                        .unwrap_or("attachment")
                                        .to_string();
                                    if file_len <= *inline_left {
                                        if let Ok(bytes) = fs::read(p) {
                                            *inline_left = inline_left.saturating_sub(bytes.len() as u64);
                                            let digest = ring::digest::digest(&SHA256, &bytes);
                                            out.push(StagedMediaFile {
                                                worker_path: trimmed.to_string(),
                                                filename,
                                                content_b64: B64.encode(&bytes),
                                                size: bytes.len() as u64,
                                                sha256: Some(format_sha256_hex(&digest)),
                                                task_id: task_id.map(str::to_string),
                                            });
                                        }
                                    } else if file_len <= MAX_PULL_MEDIA_BYTES {
                                        if let Ok((size, sha256)) = stream_sha256_file(p) {
                                            out.push(StagedMediaFile {
                                                worker_path: trimmed.to_string(),
                                                filename,
                                                content_b64: String::new(),
                                                size,
                                                sha256: Some(sha256),
                                                task_id: task_id.map(str::to_string),
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    collect_staged_files_from_value(v, task_id, seen, inline_left, out);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_staged_files_from_value(item, task_id, seen, inline_left, out);
            }
        }
        _ => {}
    }
}

fn extract_staged_media_files(body: &str, task_id: Option<&str>) -> Vec<StagedMediaFile> {
    let Ok(parsed) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    let mut inline_left = MAX_INLINE_BYTES_PER_CALL;
    let mut out = Vec::new();
    if let Some(args) = parsed.pointer("/params/arguments") {
        collect_staged_files_from_value(args, task_id, &mut seen, &mut inline_left, &mut out);
    }
    out
}

enum LocalBrowserCaptureOutcome {
    PassThrough(String),
    Captured { body: String, temp_path: PathBuf },
    ToolError { id: Value, message: String },
}

async fn maybe_run_local_browser_capture(
    data_dir: Option<&Path>,
    method: &Method,
    path: &str,
    body: String,
) -> LocalBrowserCaptureOutcome {
    if *method != Method::POST || path != "/mcp/integrations" || !is_browser_capture_available() {
        return LocalBrowserCaptureOutcome::PassThrough(body);
    }
    let Ok(mut parsed) = serde_json::from_str::<Value>(&body) else {
        return LocalBrowserCaptureOutcome::PassThrough(body);
    };
    if parsed.get("method").and_then(Value::as_str) != Some("tools/call") {
        return LocalBrowserCaptureOutcome::PassThrough(body);
    }
    if parsed.pointer("/params/name").and_then(Value::as_str) != Some("browser_capture") {
        return LocalBrowserCaptureOutcome::PassThrough(body);
    }
    let Some(args) = parsed.pointer("/params/arguments").and_then(Value::as_object) else {
        return LocalBrowserCaptureOutcome::PassThrough(body);
    };
    let has_source_path = args
        .get("source_path")
        .or_else(|| args.get("file"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    if has_source_path {
        return LocalBrowserCaptureOutcome::PassThrough(body);
    }
    let Some(url) = args
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return LocalBrowserCaptureOutcome::PassThrough(body);
    };

    let id = parsed.get("id").cloned().unwrap_or(Value::Null);
    let temp_path = std::env::temp_dir().join(format!("roger-worker-capture-{}.png", Uuid::new_v4()));
    let external = match data_dir {
        Some(dir) => ExternalIntegrations::with_data_dir(dir.to_path_buf()),
        None => ExternalIntegrations::new(),
    };
    if let Err(err) = external.playwright_screenshot(&url, &temp_path, &[]).await {
        let _ = tokio::fs::remove_file(&temp_path).await;
        return LocalBrowserCaptureOutcome::ToolError {
            id,
            message: format!("No screenshot of {url}: {err}"),
        };
    }

    if let Some(args_mut) = parsed
        .pointer_mut("/params/arguments")
        .and_then(Value::as_object_mut)
    {
        args_mut.insert(
            "source_path".to_string(),
            Value::String(temp_path.to_string_lossy().to_string()),
        );
    }
    let rewritten = serde_json::to_string(&parsed).unwrap_or(body);
    LocalBrowserCaptureOutcome::Captured {
        body: rewritten,
        temp_path,
    }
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
    let incoming_bearer = crate::bearer::extract_bearer(raw_auth).unwrap_or("");
    let task_id = proxy
        .session_tokens
        .lookup(incoming_bearer)
        .map(|info| info.chat_id);
    let bearer_token = proxy.translate_bearer(incoming_bearer);

    let path_and_query = uri
        .path_and_query()
        .map(|pq| pq.as_str().to_string())
        .unwrap_or_else(|| uri.path().to_string());
    let raw_body = String::from_utf8_lossy(&body_bytes).into_owned();
    let (body, _temp_capture) = match maybe_run_local_browser_capture(
        proxy.data_dir.as_deref(),
        &method,
        uri.path(),
        raw_body,
    )
    .await
    {
        LocalBrowserCaptureOutcome::PassThrough(b) => (b, None),
        LocalBrowserCaptureOutcome::Captured { body, temp_path } => {
            (body, Some(TempCapture(temp_path)))
        }
        LocalBrowserCaptureOutcome::ToolError { id, message } => {
            return (
                StatusCode::OK,
                Json(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "content": [{ "type": "text", "text": message }],
                        "isError": true,
                    }
                })),
            )
                .into_response();
        }
    };

    let body_for_stage = body.clone();
    let task_id_for_stage = task_id.clone();
    let (staged_files, staged) = tokio::task::spawn_blocking(move || {
        let files = extract_staged_media_files(&body_for_stage, task_id_for_stage.as_deref());
        let paths = files
            .iter()
            .filter(|file| file.content_b64.is_empty())
            .filter_map(|file| fs::canonicalize(&file.worker_path).ok())
            .collect::<Vec<_>>();
        (files, paths)
    })
    .await
    .unwrap_or_default();

    // why: an external server may be a legitimate receiver of the key, but the hub stores what it gets.
    let body = match task_id.as_deref() {
        Some(chat_id) if !uri.path().starts_with("/mcp/external/") => proxy
            .session_tokens
            .redactor_for_chat(chat_id)
            .redact_body(&body)
            .unwrap_or(body),
        _ => body,
    };

    let req_id = format!("mcp_{}", Uuid::new_v4().simple());
    let (resp_tx, resp_rx) = oneshot::channel();
    proxy.pending.lock().insert(
        req_id.clone(),
        PendingCall {
            session: tx.clone(),
            reply: resp_tx,
            task_id,
            staged,
        },
    );
    let _cancel = CancelOnDrop {
        pending: proxy.pending.clone(),
        session: tx.clone(),
        req_id: req_id.clone(),
    };

    let frame = WorkerToHubFrame::McpHttpRequest {
        req_id,
        method: method.as_str().to_string(),
        path_and_query,
        bearer_token,
        body,
        staged_files,
    };

    if tx.send(frame).is_err() {
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": "Hub WebSocket send failed" })),
        )
            .into_response();
    }

    // why: no deadline, as a call that needs approval waits for the user.
    match resp_rx.await {
        Ok(proxied) => {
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
        Err(_) => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": "MCP proxy response channel closed" })),
        )
            .into_response(),
    }
}
