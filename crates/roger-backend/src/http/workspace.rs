use crate::app::AppState;
use crate::workspace::locate::{resolve_chat_workspace, resolve_request_workspace};
use super::err_resp;
use crate::workspace::markdown_files::{self, ReadMarkdownError};
use crate::workspace::terminal::CreateTerminalReq;
use axum::{
    body::{Body, Bytes},
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/chats/{id}/files/read", get(read_chat_file))
        .route("/api/chats/{id}/files/raw", get(serve_chat_file_raw))
        .route("/api/skills", get(list_skills))
        // Interactive PTY Terminals
        .route("/api/terminals", get(list_terminals).post(create_terminal))
        .route("/api/terminals/{id}", delete(delete_terminal))
        .route("/api/terminals/{id}/buffer", get(get_terminal_buffer))
        .route("/api/terminals/{id}/input", post(write_terminal_input))
        .route("/api/terminals/{id}/resize", post(resize_terminal))
}

// ============================================================================
// Chat Markdown Files & Inline Document Comments
// ============================================================================

#[derive(Debug, Deserialize, Default)]
struct ReadChatFileQuery {
    #[serde(default)]
    path: String,
    #[serde(default)]
    download: Option<String>,
    #[serde(default)]
    preview: Option<String>,
    #[serde(default)]
    from: Option<String>,
}

fn map_read_file_err(err: ReadMarkdownError) -> Response {
    match err {
        ReadMarkdownError::BadRequest(msg) => err_resp(StatusCode::BAD_REQUEST, msg),
        ReadMarkdownError::Forbidden(msg) => err_resp(StatusCode::FORBIDDEN, msg),
        ReadMarkdownError::NotFound(msg) => err_resp(StatusCode::NOT_FOUND, msg),
        ReadMarkdownError::PayloadTooLarge(msg) => err_resp(StatusCode::PAYLOAD_TOO_LARGE, msg),
        ReadMarkdownError::Internal(msg) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, msg),
    }
}

async fn read_chat_file(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<ReadChatFileQuery>,
) -> Response {
    let chat = match state.db.get_chat(&id) {
        Ok(Some(c)) => c,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Chat not found".into()),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let settings = state.db.get_settings().unwrap_or_default();
    let workspace = resolve_chat_workspace(&state.db, &chat, &settings);
    match markdown_files::read_chat_file(&state.db, &chat.id, &workspace, &q.path).await {
        Ok(file) => Json(file).into_response(),
        Err(e) => map_read_file_err(e),
    }
}

fn parse_single_byte_range(range_header: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 {
        return None;
    }
    let spec = range_header.trim().strip_prefix("bytes=")?;
    // Only handle a single byte range; multi-range falls back to full content.
    if spec.contains(',') {
        return None;
    }
    let (start_s, end_s) = spec.split_once('-')?;
    let start_s = start_s.trim();
    let end_s = end_s.trim();
    if start_s.is_empty() {
        // Suffix range: bytes=-N
        let suffix: u64 = end_s.parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total_len.saturating_sub(suffix);
        return Some((start, total_len - 1));
    }
    let start: u64 = start_s.parse().ok()?;
    if start >= total_len {
        return None;
    }
    let end = if end_s.is_empty() {
        total_len - 1
    } else {
        let parsed_end: u64 = end_s.parse().ok()?;
        parsed_end.min(total_len - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

fn safe_disposition_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|&c| !c.is_control() && c != '"' && c != '\\' && c != '/' && c != '\n' && c != '\r')
        .collect();
    if cleaned.is_empty() {
        "file".to_string()
    } else {
        cleaned
    }
}

/// Streams `file`, honouring a single byte range so media elements can seek. Sets only the
/// length/range headers; an `Err` is the finished response for a request that cannot be served.
pub(crate) async fn stream_file_range(
    mut file: tokio::fs::File,
    total_len: u64,
    headers: &HeaderMap,
) -> Result<Response, Response> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};

    let range_header = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let mut status = StatusCode::OK;
    let mut content_len = total_len;
    let mut content_range = None;

    if let Some(rh) = range_header {
        if let Some((start, end)) = parse_single_byte_range(rh, total_len) {
            if let Err(e) = file.seek(std::io::SeekFrom::Start(start)).await {
                return Err(err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("Seek failed: {e}")));
            }
            status = StatusCode::PARTIAL_CONTENT;
            content_len = end - start + 1;
            content_range = Some(format!("bytes {start}-{end}/{total_len}"));
        } else if total_len > 0 && rh.trim().starts_with("bytes=") && !rh.contains(',') {
            let mut resp = Response::new(Body::empty());
            *resp.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            if let Ok(v) = format!("bytes */{total_len}").parse() {
                resp.headers_mut().insert(header::CONTENT_RANGE, v);
            }
            return Err(resp);
        }
    }

    let limited = file.take(content_len);
    let stream = futures_util::stream::try_unfold(limited, |mut reader| async move {
        let mut buf = vec![0u8; 64 * 1024];
        match reader.read(&mut buf).await {
            Ok(0) => Ok::<_, std::io::Error>(None),
            Ok(n) => {
                buf.truncate(n);
                Ok(Some((Bytes::from(buf), reader)))
            }
            Err(e) => Err(e),
        }
    });

    let mut resp = Response::new(Body::from_stream(stream));
    *resp.status_mut() = status;
    let hdrs = resp.headers_mut();
    if let Ok(v) = content_len.to_string().parse() {
        hdrs.insert(header::CONTENT_LENGTH, v);
    }
    hdrs.insert(header::ACCEPT_RANGES, header::HeaderValue::from_static("bytes"));
    if let Some(Ok(v)) = content_range.map(|cr| cr.parse()) {
        hdrs.insert(header::CONTENT_RANGE, v);
    }
    Ok(resp)
}

async fn serve_chat_file_raw(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<ReadChatFileQuery>,
) -> Response {
    let chat = match state.db.get_chat(&id) {
        Ok(Some(c)) => c,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Chat not found".into()),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let settings = state.db.get_settings().unwrap_or_default();
    let workspace = resolve_chat_workspace(&state.db, &chat, &settings);

    let (resolved, file, meta, kind, mime) =
        match markdown_files::open_chat_file_raw(
            &state.db,
            &chat.id,
            &workspace,
            &q.path,
            q.from.as_deref(),
        )
        .await
        {
            Ok(v) => v,
            Err(e) => return map_read_file_err(e),
        };

    let total_len = meta.len();
    let explicit_download = matches!(q.download.as_deref(), Some("1" | "true" | "yes"));
    let html_preview = kind == "html"
        && !explicit_download
        && matches!(q.preview.as_deref(), Some("1" | "true" | "yes"));
    let force_download = explicit_download
        || (kind == "html" && !html_preview)
        || kind == "binary";

    let mut resp = match stream_file_range(file, total_len, &headers).await {
        Ok(resp) => resp,
        Err(early) => return early,
    };
    let hdrs = resp.headers_mut();
    if let Ok(v) = mime.parse() {
        hdrs.insert(header::CONTENT_TYPE, v);
    }
    hdrs.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    hdrs.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );

    // why: Chromium's built-in PDF viewer inside an iframe breaks under `sandbox`, so PDF gets a
    // PDFium-compatible CSP. Interactive HTML previews (`?preview=1`) run on the backend origin
    // (cross-origin from the app UI) without CSP `sandbox` so mockups using
    // `localStorage`, `sessionStorage`, or URL params work fully in iframes and webviews.
    let csp = if html_preview {
        "default-src 'self' data: blob: http: https:; script-src 'unsafe-inline' 'unsafe-eval' data: blob: http: https:; style-src 'unsafe-inline' data: blob: http: https:; img-src 'self' data: blob: http: https:; font-src 'self' data: blob: http: https:; connect-src 'self' http: https: data: blob:"
    } else {
        match kind {
            "pdf" => "default-src 'self'; object-src 'self'; style-src 'unsafe-inline'",
            "image" | "video" | "audio" | "font" => {
                "default-src 'none'; media-src 'self'; img-src 'self'; style-src 'unsafe-inline'"
            }
            _ => "default-src 'none'; sandbox",
        }
    };
    if let Ok(v) = csp.parse() {
        hdrs.insert(header::CONTENT_SECURITY_POLICY, v);
    }

    let safe_name = safe_disposition_filename(&resolved.name);
    let disp = if force_download {
        format!("attachment; filename=\"{safe_name}\"")
    } else {
        format!("inline; filename=\"{safe_name}\"")
    };
    if let Ok(v) = disp.parse() {
        hdrs.insert(header::CONTENT_DISPOSITION, v);
    }

    resp
}

#[derive(Deserialize, Default)]
struct ListSkillsQuery {
    #[serde(default)]
    chat_id: Option<String>,
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    agent_id: Option<String>,
    #[serde(default)]
    refresh: bool,
}


async fn list_skills(
    State(state): State<AppState>,
    Query(q): Query<ListSkillsQuery>,
) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();

    let chat = q
        .chat_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|id| state.db.get_chat(id).ok().flatten());

    let effective_project_id = q
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| chat.as_ref().and_then(|c| c.project_id.clone()));

    let project = effective_project_id
        .as_deref()
        .and_then(|id| state.db.get_project(id).ok().flatten());

    let effective_agent_id = q
        .agent_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| chat.as_ref().map(|c| c.agent_id.clone()));

    let workspace_dir = resolve_request_workspace(chat.as_ref(), project.as_ref(), &settings);

    let res = state
        .acp_manager
        .get_available_commands(
            effective_agent_id.as_deref(),
            &workspace_dir,
            &settings,
            q.refresh,
        )
        .await;

    Json(res).into_response()
}

// ---------------------------------------------------------------------------
// Interactive PTY Terminals
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct ListTerminalsQuery {
    chat_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TerminalInputReq {
    data: String,
}

#[derive(Debug, Deserialize)]
struct TerminalResizeReq {
    cols: u16,
    rows: u16,
}

fn resolve_terminal_cwd_for_chat(state: &AppState, chat_id: Option<&str>) -> Option<String> {
    let cid = chat_id.map(str::trim).filter(|s| !s.is_empty());
    let chat = cid.and_then(|id| state.db.get_chat(id).ok().flatten());
    if let Some(wt) = chat
        .as_ref()
        .and_then(|c| c.worktree_path.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty() && std::path::Path::new(s).is_dir())
    {
        return Some(wt.to_string());
    }
    if let Some(pid) = chat.as_ref().and_then(|c| c.project_id.as_deref()) {
        if let Ok(Some(proj)) = state.db.get_project(pid) {
            let p = proj.path.trim();
            if !p.is_empty() && std::path::Path::new(p).is_dir() {
                return Some(p.to_string());
            }
        }
    }
    if let Ok(settings) = state.db.get_settings() {
        let dir = settings.antigravity_working_dir.trim();
        if !dir.is_empty() && std::path::Path::new(dir).is_dir() {
            return Some(dir.to_string());
        }
    }
    None
}

async fn list_terminals(
    State(state): State<AppState>,
    Query(q): Query<ListTerminalsQuery>,
) -> impl IntoResponse {
    let sessions = state.terminals.list_sessions(q.chat_id.as_deref()).await;
    Json(json!({ "sessions": sessions })).into_response()
}

async fn create_terminal(
    State(state): State<AppState>,
    Json(mut req): Json<CreateTerminalReq>,
) -> impl IntoResponse {
    let has_cwd = req
        .cwd
        .as_deref()
        .map(str::trim)
        .map(|s| !s.is_empty())
        .unwrap_or(false);
    if !has_cwd {
        req.cwd = resolve_terminal_cwd_for_chat(&state, req.chat_id.as_deref());
    }
    match state.terminals.create_session(req).await {
        Ok(info) => (StatusCode::CREATED, Json(info)).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn get_terminal_buffer(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    match state.terminals.get_buffer(&id).await {
        Some(buf) => Json(buf).into_response(),
        None => err_resp(StatusCode::NOT_FOUND, "Terminal session not found".into()),
    }
}

async fn write_terminal_input(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<TerminalInputReq>,
) -> impl IntoResponse {
    match state.terminals.write_input(&id, req.data.as_bytes()).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn resize_terminal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<TerminalResizeReq>,
) -> impl IntoResponse {
    match state.terminals.resize(&id, req.cols, req.rows).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn delete_terminal(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    if state.terminals.delete_session(&id).await {
        Json(json!({ "ok": true })).into_response()
    } else {
        err_resp(StatusCode::NOT_FOUND, "Terminal session not found".into())
    }
}

