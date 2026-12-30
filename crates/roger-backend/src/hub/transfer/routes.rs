use super::run;
use crate::app::{ServerState, AuthContext};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use roger_protocol::{TransferAsk, TransferOverview};
use serde_json::json;

pub fn router() -> Router<ServerState> {
    Router::new()
        .route("/api/hub/transfer/check", post(check))
        .route("/api/hub/transfer", get(overview).post(start))
        .route(
            "/api/hub/transfer/connection",
            get(connection).delete(forget_connection),
        )
}

fn refuse(status: StatusCode, error: impl Into<String>) -> Response {
    (status, Json(json!({ "error": error.into() }))).into_response()
}

fn only_the_window(auth: &AuthContext) -> Result<(), Response> {
    match auth {
        AuthContext::UiClient => Ok(()),
        AuthContext::AgentSession(_) | AuthContext::Device(_) => Err(refuse(
            StatusCode::FORBIDDEN,
            "Only Roger's window can move the hub.",
        )),
    }
}

async fn check(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
    Json(ask): Json<TransferAsk>,
) -> Response {
    if let Err(refused) = only_the_window(&auth) {
        return refused;
    }
    match run::check(&state, &ask.node_id).await {
        Ok(report) => Json(report).into_response(),
        Err(e) => refuse(StatusCode::BAD_REQUEST, e),
    }
}

async fn start(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
    Json(ask): Json<TransferAsk>,
) -> Response {
    if let Err(refused) = only_the_window(&auth) {
        return refused;
    }
    match run::start(&state, &ask.node_id) {
        Ok(status) => (StatusCode::ACCEPTED, Json(status)).into_response(),
        Err(e) => refuse(StatusCode::CONFLICT, e),
    }
}

async fn overview(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
) -> Response {
    if let Err(refused) = only_the_window(&auth) {
        return refused;
    }
    match run::status(&state) {
        Ok(status) => Json(TransferOverview { status }).into_response(),
        Err(e) => refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn connection(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
) -> Response {
    if let Err(refused) = only_the_window(&auth) {
        return refused;
    }
    match run::connection(&state) {
        Ok(Some(config)) => Json(config).into_response(),
        Ok(None) => refuse(StatusCode::NOT_FOUND, "There is no new hub to save."),
        Err(e) => refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn forget_connection(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
) -> Response {
    if let Err(refused) = only_the_window(&auth) {
        return refused;
    }
    match run::forget_connection(&state) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}
