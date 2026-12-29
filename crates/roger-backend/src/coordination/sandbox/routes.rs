//! UI-only: agent session tokens are not on the allowlist for any of these.

use super::SandboxError;
use crate::coordination::orchestrator::store;
use crate::coordination::state::AppState;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/sandboxes", get(api_list).post(api_create))
        .route("/api/sandboxes/{id}", get(api_get).delete(api_delete))
        .route("/api/sandboxes/{id}/reset", post(api_reset))
        .route("/api/sandboxes/{id}/heartbeat", post(api_heartbeat))
}

#[derive(Deserialize)]
struct CreateSandboxReq {
    artifact_id: String,
}

fn err_resp(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

fn not_found() -> Response {
    err_resp(StatusCode::NOT_FOUND, "Sandbox not found")
}

fn failure(error: SandboxError) -> Response {
    match error {
        SandboxError::Unsupported(reason) => err_resp(StatusCode::NOT_IMPLEMENTED, reason),
        SandboxError::Full => err_resp(
            StatusCode::CONFLICT,
            "Two sandboxes are already running. Stop one first.",
        ),
        SandboxError::NotFound => not_found(),
        SandboxError::ShuttingDown => {
            err_resp(StatusCode::SERVICE_UNAVAILABLE, "Roger is shutting down")
        }
    }
}

async fn api_list(State(state): State<AppState>) -> Response {
    let reason = state.sandboxes.unsupported_reason();
    Json(json!({
        "supported": reason.is_none(),
        "unsupported_reason": reason,
        "sandboxes": state.sandboxes.list(),
    }))
    .into_response()
}

async fn api_create(State(state): State<AppState>, Json(req): Json<CreateSandboxReq>) -> Response {
    match store::get_artifact(&state.db, &req.artifact_id) {
        Ok(Some(a)) if a.kind == "mockup" || a.kind == "design" => {}
        Ok(Some(_)) => {
            return err_resp(
                StatusCode::BAD_REQUEST,
                "Only mockup and design artifacts can be tried live",
            )
        }
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    let settings = match state.db.get_settings() {
        Ok(settings) => settings,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    match state.sandboxes.create(&req.artifact_id, settings).await {
        Ok((sandbox, true)) => (StatusCode::CREATED, Json(sandbox)).into_response(),
        Ok((sandbox, false)) => Json(sandbox).into_response(),
        Err(e) => failure(e),
    }
}

async fn api_get(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.sandboxes.get(&id) {
        Some(sandbox) => Json(sandbox).into_response(),
        None => not_found(),
    }
}

async fn api_reset(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let settings = match state.db.get_settings() {
        Ok(settings) => settings,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    match state.sandboxes.reset(&id, settings).await {
        Ok(sandbox) => Json(sandbox).into_response(),
        Err(e) => failure(e),
    }
}

async fn api_heartbeat(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    if state.sandboxes.heartbeat(&id) {
        StatusCode::NO_CONTENT.into_response()
    } else {
        not_found()
    }
}

async fn api_delete(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    if state.sandboxes.delete(&id).await {
        StatusCode::NO_CONTENT.into_response()
    } else {
        not_found()
    }
}
