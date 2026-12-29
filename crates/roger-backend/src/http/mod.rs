//! HTTP & WebSocket transport layer split into focused thin-adapter submodules.

pub mod chats;
pub mod devices;
pub mod github;
pub mod integrations;
pub mod projects;
pub mod settings;
pub mod system;
pub mod vault;
pub mod workers;
pub mod web;
pub mod workspace;
pub mod ws;

use crate::app::AppState;
use crate::coordination::{auto_fix, sandbox};
use crate::sandbox_mode;
use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde_json::json;

pub(crate) use chats::{hand_off_threads_for_shutdown, resume_after_restart};

pub(super) const MAX_ATTACHMENT_BYTES: usize = 25 * 1024 * 1024;

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/api/ws", get(ws::ws_handler))
        .merge(settings::router())
        .merge(crate::hub::router())
        .merge(crate::hub::phone_app::router())
        .merge(crate::hub::transfer::routes::router())
        .merge(devices::router())
        .merge(web::router())
        .merge(crate::sync::router())
        .merge(system::router())
        .merge(workers::router())
        .merge(vault::router())
        .merge(crate::coordination::orchestrator::pair_card::router())
        .merge(crate::coordination::orchestrator::repo_card::router())
        .merge(crate::coordination::orchestrator::terminal_card::router())
        .merge(chats::router())
        .merge(github::router())
        .merge(projects::router())
        .merge(workspace::router())
        .merge(integrations::router())
        .merge(crate::mcp::setup::routes::router())
        .merge(crate::coordination::orchestrator::orchestrator_router())
        .merge(crate::mcp::server::router())
        .merge(crate::mcp::relay::router())
        .merge(auto_fix::router(&state.auto_fix))
        .merge(sandbox::router())
        .merge(sandbox_mode::stand_in_router())
        .with_state(state)
}

pub(super) fn err_resp(status: StatusCode, msg: String) -> Response {
    (status, Json(json!({ "error": msg }))).into_response()
}
