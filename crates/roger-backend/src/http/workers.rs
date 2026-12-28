use crate::app::AppState;
use crate::http::err_resp;
use crate::worker::protocol::{
    PatchWorkerReq, WorkerNodeStatus, WorkerPairReq, WorkerSetProjectsRootReq,
    WorkerSetRepoPathReq, WorkerSyncConfigReq,
};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post, put};
use axum::{Json, Router};
use serde_json::json;
use std::time::Duration;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/workers", get(api_list_workers))
        .route("/api/workers/pair", post(api_pair_worker))
        .route("/api/workers/evaluate-routing", post(api_evaluate_worker_routing))
        .route("/api/workers/sync-all", post(api_sync_all_workers))
        .route(
            "/api/workers/{id}",
            patch(api_patch_worker).delete(api_delete_worker),
        )
        .route("/api/workers/{id}/drain", post(api_drain_worker))
        .route("/api/workers/{id}/test", post(api_test_worker))
        .route("/api/workers/{id}/update", post(api_update_worker))
        .route(
            "/api/workers/{id}/update-when-idle",
            post(api_update_worker_when_idle),
        )
        .route("/api/workers/{id}/force-update", post(api_force_update_worker))
        .route("/api/workers/{id}/sync-config", post(api_sync_worker_config))
        .route(
            "/api/workers/{id}/projects-root",
            put(api_set_worker_projects_root),
        )
        .route(
            "/api/workers/{id}/repos/{repo_id}/path",
            put(api_set_worker_repo_path),
        )
}

async fn api_list_workers(State(state): State<AppState>) -> Response {
    match state.workers.list_views(&state) {
        Ok(workers) => Json(json!({ "workers": workers })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_pair_worker(
    State(state): State<AppState>,
    Json(req): Json<WorkerPairReq>,
) -> Response {
    match state.workers.pair_node(&state, req).await {
        Ok(view) => (StatusCode::CREATED, Json(view)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_patch_worker(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<PatchWorkerReq>,
) -> Response {
    if let Some(ref token) = req.pairing_token {
        if !token.trim().is_empty() {
            if let Err(e) = state.workers.update_node_token(&state, &id, token).await {
                return err_resp(StatusCode::BAD_REQUEST, e);
            }
        }
    }
    let updated = match state.db.update_worker_node(&id, &req) {
        Ok(Some(rec)) => rec,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, format!("Worker '{id}' not found")),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if updated.enabled {
        state
            .workers
            .ensure_connection(state.clone(), updated.id.clone())
            .await;
    } else {
        state.workers.disconnect_node(&updated.id).await;
    }
    state.workers.publish_views(&state);
    Json(state.workers.view_for_record(&state, updated)).into_response()
}

async fn api_delete_worker(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.workers.delete_node(&state, &id).await {
        Ok(true) => Json(json!({ "deleted": true, "id": id })).into_response(),
        Ok(false) => err_resp(StatusCode::NOT_FOUND, format!("Worker '{id}' not found")),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_drain_worker(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.workers.toggle_drain(&state, &id).await {
        Ok(view) => Json(view).into_response(),
        Err(e) if e.contains("not found") => err_resp(StatusCode::NOT_FOUND, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_test_worker(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.workers.test_node(&state, &id).await {
        Ok(view) => Json(view).into_response(),
        Err(e) if e.contains("not found") => err_resp(StatusCode::NOT_FOUND, e),
        Err(e) => err_resp(StatusCode::BAD_GATEWAY, e),
    }
}

async fn api_update_worker(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.workers.update_node(&state, &id).await {
        Ok(view) => Json(view).into_response(),
        Err(e) if e.contains("not found") => err_resp(StatusCode::NOT_FOUND, e),
        Err(e) => err_resp(StatusCode::BAD_GATEWAY, e),
    }
}

async fn api_update_worker_when_idle(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.workers.update_node_when_idle(&state, &id).await {
        Ok(view) => Json(view).into_response(),
        Err(e) if e.contains("not found") => err_resp(StatusCode::NOT_FOUND, e),
        Err(e) => err_resp(StatusCode::BAD_GATEWAY, e),
    }
}

async fn api_force_update_worker(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.workers.force_update_node(&state, &id).await {
        Ok(view) => Json(view).into_response(),
        Err(e) if e.contains("not found") => err_resp(StatusCode::NOT_FOUND, e),
        Err(e) => err_resp(StatusCode::BAD_GATEWAY, e),
    }
}

async fn api_sync_worker_config(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<WorkerSyncConfigReq>>,
) -> Response {
    let include_mcp_secrets = body.map(|b| b.include_mcp_secrets).unwrap_or(true);
    match state
        .workers
        .sync_config_to_node(&state, &id, include_mcp_secrets)
        .await
    {
        Ok(result) => {
            let node = state
                .workers
                .list_views(&state)
                .ok()
                .and_then(|views| views.into_iter().find(|v| v.id == id));
            Json(json!({ "node": node, "result": result })).into_response()
        }
        Err(e) if e.contains("not found") => err_resp(StatusCode::NOT_FOUND, e),
        Err(e) => err_resp(StatusCode::BAD_GATEWAY, e),
    }
}

async fn api_evaluate_worker_routing(State(state): State<AppState>) -> Response {
    crate::coordination::orchestrator::node_routing::spawn_stack_routing_evaluation(
        state,
        "manual".to_string(),
    );
    (
        StatusCode::ACCEPTED,
        Json(json!({ "ok": true, "started": true })),
    )
        .into_response()
}

async fn api_sync_all_workers(
    State(state): State<AppState>,
    body: Option<Json<WorkerSyncConfigReq>>,
) -> Response {
    let include_mcp_secrets = body.map(|b| b.include_mcp_secrets).unwrap_or(true);
    let results = state
        .workers
        .sync_config_to_all_enabled(&state, include_mcp_secrets)
        .await;
    let items: Vec<serde_json::Value> = results
        .into_iter()
        .map(|(node_id, res)| match res {
            Ok(sync) => json!({ "node_id": node_id, "ok": true, "result": sync }),
            Err(error) => json!({ "node_id": node_id, "ok": false, "error": error }),
        })
        .collect();
    let workers = state.workers.list_views(&state).unwrap_or_default();
    Json(json!({ "results": items, "workers": workers })).into_response()
}

async fn forward_worker_put<T: serde::Serialize>(
    state: &AppState,
    id: &str,
    path_suffix: &str,
    body: &T,
) -> Response {
    let node = match state.db.get_worker_node(id) {
        Ok(Some(rec)) => rec,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, format!("Worker '{id}' not found")),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if node.status == WorkerNodeStatus::Offline {
        return err_resp(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("Worker '{}' is offline", node.name),
        );
    }
    let token = match state.mcp.secrets().get(&node.token_secret_key) {
        Ok(Some(t)) if !t.trim().is_empty() => t,
        _ => {
            return err_resp(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("Missing pairing token for worker '{}'", node.name),
            )
        }
    };
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
    {
        Ok(c) => c,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    let url = format!("{}{}", node.tailscale_url.trim_end_matches('/'), path_suffix);
    let resp = match client.put(&url).bearer_auth(&token).json(body).send().await {
        Ok(r) => r,
        Err(e) => {
            return err_resp(
                StatusCode::SERVICE_UNAVAILABLE,
                format!("Worker '{}' is unreachable: {e}", node.name),
            )
        }
    };
    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        let message = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                if text.trim().is_empty() {
                    format!("Worker rejected request ({status})")
                } else {
                    text
                }
            });
        let mapped = if status.is_client_error() {
            StatusCode::BAD_REQUEST
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        };
        return err_resp(mapped, message);
    }

    match state.workers.test_node(state, id).await {
        Ok(view) => Json(view).into_response(),
        Err(e) => err_resp(StatusCode::SERVICE_UNAVAILABLE, e),
    }
}

async fn api_set_worker_projects_root(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<WorkerSetProjectsRootReq>,
) -> Response {
    forward_worker_put(&state, &id, "/worker/projects-root", &req).await
}

async fn api_set_worker_repo_path(
    State(state): State<AppState>,
    Path((id, repo_id)): Path<(String, String)>,
    Json(req): Json<WorkerSetRepoPathReq>,
) -> Response {
    let suffix = format!("/worker/repos/{repo_id}/path");
    forward_worker_put(&state, &id, &suffix, &req).await
}
