use super::side_chat_common::err_resp;
use super::terminal_card::UiOnly;
use crate::state::AppState;
use crate::workspace::terminal::CreateTerminalReq;
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
    routing::{delete, get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/terminals", get(list_terminals).post(create_terminal))
        .route("/api/terminals/{id}", delete(delete_terminal))
        .route("/api/terminals/{id}/buffer", get(get_terminal_buffer))
        .route("/api/terminals/{id}/input", post(write_terminal_input))
        .route("/api/terminals/{id}/resize", post(resize_terminal))
}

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
            None => err_resp(StatusCode::NOT_FOUND, "Terminal session not found"),
        };
    }
    match state.terminals.get_buffer(&id).await {
        Some(buf) => Json(buf).into_response(),
        None => err_resp(StatusCode::NOT_FOUND, "Terminal session not found"),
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
        return err_resp(StatusCode::NOT_FOUND, "Terminal session not found");
    }
    if state.terminals.delete_session(&id).await {
        Json(json!({ "ok": true })).into_response()
    } else {
        err_resp(StatusCode::NOT_FOUND, "Terminal session not found")
    }
}

