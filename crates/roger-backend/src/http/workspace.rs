use crate::app::{AppState, ServerState};
use crate::coordination::orchestrator::terminal_card::UiOnly;
use crate::models::{AppSettings, ToolCallRecord};
use crate::workspace::locate::{
    resolve_chat_workspace, resolve_project_workspace, resolve_request_workspace,
};
use super::err_resp;
use crate::workspace::file_range::stream_file_range;
use crate::workspace::markdown_files::{
    self, ChatFileContext, ChatFileMessageRef, ReadMarkdownError,
};
use crate::workspace::terminal::CreateTerminalReq;
use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use std::path::{Path as FsPath, PathBuf};

pub(super) fn router() -> Router<ServerState> {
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

struct OwnedChatFileMessage {
    content: String,
    tool_calls: Vec<ToolCallRecord>,
}

struct ChatFileScope {
    chat_id: String,
    workspace_root: PathBuf,
    extra_workspaces: Vec<PathBuf>,
    messages: Vec<OwnedChatFileMessage>,
}

impl ChatFileScope {
    fn message_refs(&self) -> Vec<ChatFileMessageRef<'_>> {
        self.messages
            .iter()
            .map(|m| ChatFileMessageRef {
                content: &m.content,
                tool_calls: &m.tool_calls,
            })
            .collect()
    }
}

fn registered_project_dirs(state: &AppState) -> Vec<PathBuf> {
    let Ok(projects) = state.db.list_projects() else {
        return Vec::new();
    };
    let mut dirs = Vec::new();
    for project in projects {
        let trimmed = project.path.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_dir() && !dirs.contains(&p) {
                dirs.push(p);
            }
        }
    }
    dirs
}

fn resolve_standalone_workspace(
    state: &AppState,
    project_id: Option<&str>,
    registered_dirs: &[PathBuf],
    settings: &AppSettings,
) -> PathBuf {
    if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(Some(project)) = state.db.get_project(pid) {
            let trimmed = project.path.trim();
            if !trimmed.is_empty() && FsPath::new(trimmed).is_dir() {
                return PathBuf::from(trimmed);
            }
        }
    }
    if let Some(first) = registered_dirs.first() {
        return first.clone();
    }
    let fallback = resolve_project_workspace(&state.db, None, settings);
    if fallback.is_dir() {
        fallback
    } else if state.data_dir.is_dir() {
        state.data_dir.clone()
    } else {
        fallback
    }
}

fn resolve_chat_file_scope(state: &AppState, id: &str) -> Result<ChatFileScope, Response> {
    match state.db.get_chat(id) {
        Ok(Some(chat)) => {
            let settings = state.db.get_settings().unwrap_or_default();
            let workspace_root = resolve_chat_workspace(&state.db, &chat, &settings);
            let extra_workspaces = if chat.is_orchestrator {
                registered_project_dirs(state)
            } else {
                Vec::new()
            };
            let messages = state
                .db
                .list_messages(&chat.id)
                .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e))?
                .into_iter()
                .map(|m| OwnedChatFileMessage {
                    content: m.content,
                    tool_calls: m.tool_calls,
                })
                .collect();
            return Ok(ChatFileScope {
                chat_id: chat.id,
                workspace_root,
                extra_workspaces,
                messages,
            });
        }
        Ok(None) => {}
        Err(e) => return Err(err_resp(StatusCode::INTERNAL_SERVER_ERROR, e)),
    }

    let standalone = match crate::coordination::orchestrator::store::get_standalone_chat(
        &state.db, id,
    ) {
        Ok(Some(c)) => c,
        Ok(None) => return Err(err_resp(StatusCode::NOT_FOUND, "Chat not found".into())),
        Err(e) => return Err(err_resp(StatusCode::INTERNAL_SERVER_ERROR, e)),
    };
    let settings = state.db.get_settings().unwrap_or_default();
    let extra_workspaces = registered_project_dirs(state);
    let workspace_root = resolve_standalone_workspace(
        state,
        standalone.project_id.as_deref(),
        &extra_workspaces,
        &settings,
    );
    let messages = crate::coordination::orchestrator::store::list_standalone_chat_messages(
        &state.db,
        &standalone.id,
    )
    .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e))?
    .into_iter()
    .map(|m| OwnedChatFileMessage {
        content: m.content,
        tool_calls: m.tool_calls,
    })
    .collect();

    Ok(ChatFileScope {
        chat_id: standalone.id,
        workspace_root,
        extra_workspaces,
        messages,
    })
}

async fn read_chat_file(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<ReadChatFileQuery>,
) -> Response {
    let scope = match resolve_chat_file_scope(&state, &id) {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let message_refs = scope.message_refs();
    let ctx = ChatFileContext {
        chat_id: &scope.chat_id,
        workspace_root: &scope.workspace_root,
        extra_workspaces: &scope.extra_workspaces,
        messages: &message_refs,
    };
    match markdown_files::read_chat_file_with_context(&ctx, &q.path).await {
        Ok(file) => Json(file).into_response(),
        Err(e) => map_read_file_err(e),
    }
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

async fn serve_chat_file_raw(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Query(q): Query<ReadChatFileQuery>,
) -> Response {
    let scope = match resolve_chat_file_scope(&state, &id) {
        Ok(s) => s,
        Err(resp) => return resp,
    };
    let message_refs = scope.message_refs();
    let ctx = ChatFileContext {
        chat_id: &scope.chat_id,
        workspace_root: &scope.workspace_root,
        extra_workspaces: &scope.extra_workspaces,
        messages: &message_refs,
    };

    let (resolved, file, meta, kind, mime) =
        match markdown_files::open_chat_file_raw_with_context(&ctx, &q.path, q.from.as_deref())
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
    _: UiOnly,
    State(state): State<AppState>,
    Query(q): Query<ListTerminalsQuery>,
) -> impl IntoResponse {
    let sessions = state.terminals.list_sessions(q.chat_id.as_deref()).await;
    Json(json!({ "sessions": sessions })).into_response()
}

async fn create_terminal(
    _: UiOnly,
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
    _: UiOnly,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    if state.terminal_cards.has_remote_terminal(&id) {
        return match state.terminal_cards.get_remote_buffer(&id) {
            Some(buf) => Json(buf).into_response(),
            None => err_resp(StatusCode::NOT_FOUND, "Terminal session not found".into()),
        };
    }
    match state.terminals.get_buffer(&id).await {
        Some(buf) => Json(buf).into_response(),
        None => err_resp(StatusCode::NOT_FOUND, "Terminal session not found".into()),
    }
}

async fn write_terminal_input(
    _: UiOnly,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<TerminalInputReq>,
) -> impl IntoResponse {
    if state.terminal_cards.has_remote_terminal(&id) {
        return match state
            .terminal_cards
            .write_remote_input(&id, req.data.as_bytes())
        {
            Ok(()) => Json(json!({ "ok": true })).into_response(),
            Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
        };
    }
    match state.terminals.write_input(&id, req.data.as_bytes()).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn resize_terminal(
    _: UiOnly,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<TerminalResizeReq>,
) -> impl IntoResponse {
    if state.terminal_cards.has_remote_terminal(&id) {
        return match state.terminal_cards.resize_remote(&id, req.cols, req.rows) {
            Ok(()) => Json(json!({ "ok": true })).into_response(),
            Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
        };
    }
    match state.terminals.resize(&id, req.cols, req.rows).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn delete_terminal(
    _: UiOnly,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    if state.terminal_cards.has_remote_terminal(&id) {
        if state.terminal_cards.delete_remote_terminal(&id).await {
            return Json(json!({ "ok": true })).into_response();
        }
        return err_resp(StatusCode::NOT_FOUND, "Terminal session not found".into());
    }
    if state.terminals.delete_session(&id).await {
        Json(json!({ "ok": true })).into_response()
    } else {
        err_resp(StatusCode::NOT_FOUND, "Terminal session not found".into())
    }
}

