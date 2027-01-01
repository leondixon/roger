//! why: what a backend does differently when it runs *as* a disposable sandbox (`ROGER_SANDBOX=1`)
//! is kept apart from the live backend's side in `coordination::sandbox`, which starts and stops them.

#[cfg(feature = "desktop")]
mod agent;
mod guard;
#[cfg(feature = "desktop")]
mod seed;
#[cfg(feature = "desktop")]
mod stand_ins;

#[cfg(feature = "desktop")]
pub use crate::coordination::sandbox::inside::enabled;
#[cfg(feature = "desktop")]
pub use agent::{agents, pin_cheap_models};
#[cfg(feature = "desktop")]
pub use guard::check_data_dir;
pub use guard::{force_exit_after, force_exit_soon, launcher_gone};
#[cfg(feature = "desktop")]
pub use seed::seed;

#[cfg(not(feature = "desktop"))]
pub fn enabled() -> bool {
    false
}

#[cfg(feature = "desktop")]
use crate::app::{AppState, ServerState};
#[cfg(feature = "desktop")]
use axum::extract::State;
#[cfg(feature = "desktop")]
use axum::http::StatusCode;
#[cfg(feature = "desktop")]
use axum::response::{IntoResponse, Response};
#[cfg(feature = "desktop")]
use axum::routing::post;
#[cfg(feature = "desktop")]
use axum::{Json, Router};
#[cfg(feature = "desktop")]
use chrono::Utc;
#[cfg(feature = "desktop")]
use serde_json::json;
#[cfg(feature = "desktop")]
use std::sync::Arc;
#[cfg(feature = "desktop")]
use tokio::sync::Mutex;

/// Linear and Slack stand-ins under `/sandbox/linear` and `/sandbox/slack/{method}`. Empty
/// outside sandbox mode.
#[cfg(feature = "desktop")]
pub fn stand_in_router() -> Router<ServerState> {
    if !enabled() {
        return Router::new();
    }
    let stand_ins = stand_ins::StandIns::seeded();
    let reseed_lock = Arc::new(Mutex::new(()));
    stand_ins.router().route(
        "/api/sandbox/reseed",
        post(move |State(state): State<AppState>| {
            let stand_ins = stand_ins.clone();
            let reseed_lock = reseed_lock.clone();
            async move { api_reseed_sandbox(state, stand_ins, reseed_lock).await }
        }),
    )
}

#[cfg(feature = "desktop")]
async fn api_reseed_sandbox(
    state: AppState,
    stand_ins: stand_ins::StandIns,
    reseed_lock: Arc<Mutex<()>>,
) -> Response {
    let Ok(_guard) = reseed_lock.try_lock() else {
        return (
            StatusCode::CONFLICT,
            Json(json!({ "error": "Sandbox reseed already in progress" })),
        )
            .into_response();
    };
    stand_ins.reset();
    match seed::reseed(&state).await {
        Ok(()) => Json(json!({
            "ok": true,
            "seeded_at": Utc::now().to_rfc3339(),
        }))
        .into_response(),
        Err(error) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": error })),
        )
            .into_response(),
    }
}

#[cfg(test)]
#[cfg(feature = "desktop")]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::runtime::agent_registry::AgentRegistry;

    #[tokio::test]
    async fn reseed_route_is_absent_outside_sandbox_mode() {
        assert!(!enabled());
        let root = std::env::temp_dir().join(format!("non-sandbox-{}", uuid::Uuid::new_v4()));
        let data = root.join("data");
        let db = Database::open(&data).unwrap();
        let agents = AgentRegistry::open(&data).unwrap();
        let state = AppState::new_with_data_dir(db, agents, data, 0);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = stand_in_router().with_state(state.into());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let resp = reqwest::Client::new()
            .post(format!("http://{addr}/api/sandbox/reseed"))
            .send()
            .await
            .unwrap();
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }
}
