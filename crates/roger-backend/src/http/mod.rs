//! HTTP & WebSocket transport layer split into focused thin-adapter submodules.

pub mod chats;
pub mod integrations;
pub mod projects;
pub mod settings;
pub mod system;
pub mod workers;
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

pub(crate) use chats::{
    hand_off_threads_for_shutdown, resume_after_restart, with_paragraph_break,
};

pub(super) const MAX_ATTACHMENT_BYTES: usize = 25 * 1024 * 1024;

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/api/ws", get(ws::ws_handler))
        .merge(settings::router())
        .merge(crate::hub::router())
        .merge(system::router())
        .merge(workers::router())
        .merge(chats::router())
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

pub(crate) struct ReceiverStream<T>(tokio::sync::mpsc::Receiver<T>);

impl<T> ReceiverStream<T> {
    pub(crate) fn new(rx: tokio::sync::mpsc::Receiver<T>) -> Self {
        Self(rx)
    }
}

impl<T> futures_util::Stream for ReceiverStream<T> {
    type Item = T;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

pub(super) fn err_resp(status: StatusCode, msg: String) -> Response {
    (status, Json(json!({ "error": msg }))).into_response()
}
