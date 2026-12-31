//! HTTP & WebSocket transport layer split into focused thin-adapter submodules.

pub mod chats;
pub mod devices;
pub mod github;
pub mod integrations;
pub mod projects;
pub mod settings;
pub mod system;
pub mod vault;
pub mod view;
pub(crate) mod view_sessions;
#[cfg(test)]
mod view_tests;
pub mod workers;
pub mod web;
pub mod workspace;
pub mod ws;

use crate::app::ServerState;
use crate::coordination;
#[cfg(feature = "desktop")]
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

pub fn build_router(state: impl Into<ServerState>) -> Router {
    let state = state.into();
    let router = Router::new()
        .route("/api/ws", get(ws::ws_handler))
        .merge(view::router())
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
        .merge(chats::router())
        .merge(github::router())
        .merge(projects::router())
        .merge(workspace::router())
        .merge(integrations::router())
        .merge(crate::mcp::setup::routes::router())
        .merge(crate::mcp::server::router())
        .merge(crate::mcp::relay::router())
        .merge(coordination::router(state.app.clone()));
    #[cfg(feature = "desktop")]
    let router = router.merge(sandbox_mode::stand_in_router());
    router.with_state(state)
}

pub(super) fn err_resp(status: StatusCode, msg: String) -> Response {
    (status, Json(json!({ "error": msg }))).into_response()
}
