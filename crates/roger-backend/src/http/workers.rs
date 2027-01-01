use crate::app::ServerState;
use crate::coordination::orchestrator::nodes::worker_update_conflict_reason;
use crate::http::err_resp;
use crate::worker::protocol::{
    PatchWorkerReq, WorkerNodeStatus, WorkerNodeView, WorkerPairReq, WorkerSetProjectsRootReq,
    WorkerSetRepoPathReq, WorkerSyncConfigReq,
};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post, put};
use axum::{Json, Router};
use roger_protocol::{HubWorkersResponse, MachineRole, WorkerAdoptReq};
use serde_json::json;
use std::time::Duration;

pub fn router() -> Router<ServerState> {
    Router::new()
        .route("/api/workers", get(api_list_workers))
        .route("/api/workers/pair", post(api_pair_worker))
        .route("/api/workers/adopt", post(api_adopt_worker))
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

pub(crate) fn ownership_error_for(state: &ServerState) -> Option<String> {
    if let Some(err) = state.server.worker_ownership_error() {
        return Some(err);
    }
    match state.machine_role() {
        MachineRole::Hub => None,
        MachineRole::Worker => {
            Some("This machine is a worker. Add workers on its hub.".to_string())
        }
        MachineRole::Member => {
            Some("Workers belong to the hub. Manage them through the hub.".to_string())
        }
        MachineRole::NotSetUp | MachineRole::Unknown => {
            Some("Set this machine up as a hub first.".to_string())
        }
    }
}

async fn proxy_mutation_or_gate(
    state: &ServerState,
    method: reqwest::Method,
    path: &str,
    body: Option<serde_json::Value>,
) -> Option<Response> {
    match state.machine_role() {
        MachineRole::Hub => None,
        MachineRole::Member => {
            // why: worker updates, probes, and config syncs run downstream worker RPCs that
            // legitimately take minutes; hub_client still enforces connect_timeout and keepalive.
            let resp =
                crate::sync::forward_to_hub_with_timeout(state, method, path, body, None).await;
            if resp.status().is_success() {
                let _ = crate::sync::refresh_hub_workers(state).await;
            }
            Some(resp)
        }
        MachineRole::Worker | MachineRole::NotSetUp | MachineRole::Unknown => {
            let msg = ownership_error_for(state)
                .unwrap_or_else(|| "Set this machine up as a hub first.".to_string());
            Some(err_resp(StatusCode::CONFLICT, msg))
        }
    }
}

pub(crate) async fn api_hub_workers(State(state): State<ServerState>) -> Response {
    match state.machine_role() {
        MachineRole::Hub => match state.workers.roster(&state) {
            Ok(mut roster) => {
                roster.hub_name = state.effective_machine_name();
                roster.held.clear();
                Json(roster).into_response()
            }
            Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        },
        MachineRole::Member => {
            let (_, roster) = crate::sync::refresh_hub_workers(&state).await;
            Json(roster).into_response()
        }
        MachineRole::Worker | MachineRole::NotSetUp | MachineRole::Unknown => {
            Json(HubWorkersResponse {
                hub_name: String::new(),
                reachable: false,
                as_of: None,
                workers: Vec::new(),
                held: crate::sync::held_workers_for(&state),
            })
            .into_response()
        }
    }
}

async fn api_list_workers(State(state): State<ServerState>) -> Response {
    match state.machine_role() {
        MachineRole::Hub => match state.workers.list_views(&state) {
            Ok(workers) => Json(json!({ "workers": workers })).into_response(),
            Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        },
        MachineRole::Member => {
            let (workers, _) = crate::sync::refresh_hub_workers(&state).await;
            Json(json!({ "workers": workers })).into_response()
        }
        MachineRole::Worker | MachineRole::NotSetUp | MachineRole::Unknown => {
            Json(json!({ "workers": Vec::<WorkerNodeView>::new() })).into_response()
        }
    }
}

async fn api_adopt_worker(
    State(state): State<ServerState>,
    Json(req): Json<WorkerAdoptReq>,
) -> Response {
    if state.machine_role() != MachineRole::Hub {
        let msg = ownership_error_for(&state)
            .unwrap_or_else(|| "Set this machine up as a hub first.".to_string());
        return err_resp(StatusCode::CONFLICT, msg);
    }
    match state
        .workers
        .adopt_node(&state, &state.hub_identity.machine_id, req)
        .await
    {
        Ok(reply) => Json(reply).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_pair_worker(
    State(state): State<ServerState>,
    Json(raw): Json<serde_json::Value>,
) -> Response {
    if let Some(resp) =
        proxy_mutation_or_gate(&state, reqwest::Method::POST, "/api/workers/pair", Some(raw.clone()))
            .await
    {
        return resp;
    }
    let req: WorkerPairReq = match serde_json::from_value(raw) {
        Ok(req) => req,
        Err(e) => return err_resp(StatusCode::BAD_REQUEST, format!("Invalid worker pair request: {e}")),
    };
    match state.workers.pair_node(&state, req).await {
        Ok(view) => (StatusCode::CREATED, Json(view)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn api_patch_worker(
    State(state): State<ServerState>,
    Path(id): Path<String>,
    Json(raw): Json<serde_json::Value>,
) -> Response {
    if let Some(resp) = proxy_mutation_or_gate(
        &state,
        reqwest::Method::PATCH,
        &format!("/api/workers/{id}"),
        Some(raw.clone()),
    )
    .await
    {
        return resp;
    }
    let req: PatchWorkerReq = match serde_json::from_value(raw) {
        Ok(req) => req,
        Err(e) => return err_resp(StatusCode::BAD_REQUEST, format!("Invalid worker patch request: {e}")),
    };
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
    if updated.enabled && updated.moved_to_hub.is_none() {
        state
            .workers
            .ensure_connection(state.app.clone(), updated.id.clone())
            .await;
    } else {
        state.workers.disconnect_node(&updated.id).await;
    }
    state.workers.publish_views(&state);
    Json(state.workers.view_for_record(&state, updated)).into_response()
}

async fn api_delete_worker(State(state): State<ServerState>, Path(id): Path<String>) -> Response {
    if let Some(resp) = proxy_mutation_or_gate(
        &state,
        reqwest::Method::DELETE,
        &format!("/api/workers/{id}"),
        None,
    )
    .await
    {
        return resp;
    }
    match state.workers.delete_node(&state, &id).await {
        Ok(true) => Json(json!({ "deleted": true, "id": id })).into_response(),
        Ok(false) => err_resp(StatusCode::NOT_FOUND, format!("Worker '{id}' not found")),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_drain_worker(State(state): State<ServerState>, Path(id): Path<String>) -> Response {
    if let Some(resp) = proxy_mutation_or_gate(
        &state,
        reqwest::Method::POST,
        &format!("/api/workers/{id}/drain"),
        None,
    )
    .await
    {
        return resp;
    }
    match state.workers.toggle_drain(&state, &id).await {
        Ok(view) => Json(view).into_response(),
        Err(e) if e.contains("not found") => err_resp(StatusCode::NOT_FOUND, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn api_test_worker(State(state): State<ServerState>, Path(id): Path<String>) -> Response {
    if let Some(resp) = proxy_mutation_or_gate(
        &state,
        reqwest::Method::POST,
        &format!("/api/workers/{id}/test"),
        None,
    )
    .await
    {
        return resp;
    }
    match state.workers.test_node(&state, &id).await {
        Ok(view) => Json(view).into_response(),
        Err(e) if e.contains("not found") => err_resp(StatusCode::NOT_FOUND, e),
        Err(e) => err_resp(StatusCode::BAD_GATEWAY, e),
    }
}

fn update_response(result: Result<WorkerNodeView, String>) -> Response {
    match result {
        Ok(view) => Json(view).into_response(),
        Err(e) => match worker_update_conflict_reason(&e) {
            Some(reason) => err_resp(StatusCode::CONFLICT, reason.to_string()),
            None if e.contains("not found") => err_resp(StatusCode::NOT_FOUND, e),
            None => err_resp(StatusCode::BAD_GATEWAY, e),
        },
    }
}

async fn api_update_worker(State(state): State<ServerState>, Path(id): Path<String>) -> Response {
    if let Some(resp) = proxy_mutation_or_gate(
        &state,
        reqwest::Method::POST,
        &format!("/api/workers/{id}/update"),
        None,
    )
    .await
    {
        return resp;
    }
    update_response(state.workers.update_node(&state, &id).await)
}

async fn api_update_worker_when_idle(
    State(state): State<ServerState>,
    Path(id): Path<String>,
) -> Response {
    if let Some(resp) = proxy_mutation_or_gate(
        &state,
        reqwest::Method::POST,
        &format!("/api/workers/{id}/update-when-idle"),
        None,
    )
    .await
    {
        return resp;
    }
    update_response(state.workers.update_node_when_idle(&state, &id).await)
}

async fn api_force_update_worker(
    State(state): State<ServerState>,
    Path(id): Path<String>,
) -> Response {
    if let Some(resp) = proxy_mutation_or_gate(
        &state,
        reqwest::Method::POST,
        &format!("/api/workers/{id}/force-update"),
        None,
    )
    .await
    {
        return resp;
    }
    update_response(state.workers.force_update_node(&state, &id).await)
}

async fn api_sync_worker_config(
    State(state): State<ServerState>,
    Path(id): Path<String>,
    body: Option<Json<WorkerSyncConfigReq>>,
) -> Response {
    let include_mcp_secrets = body.map(|b| b.include_mcp_secrets).unwrap_or(true);
    if let Some(resp) = proxy_mutation_or_gate(
        &state,
        reqwest::Method::POST,
        &format!("/api/workers/{id}/sync-config"),
        Some(json!({ "include_mcp_secrets": include_mcp_secrets })),
    )
    .await
    {
        return resp;
    }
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

async fn api_evaluate_worker_routing(State(state): State<ServerState>) -> Response {
    if let Some(resp) = proxy_mutation_or_gate(
        &state,
        reqwest::Method::POST,
        "/api/workers/evaluate-routing",
        None,
    )
    .await
    {
        return resp;
    }
    crate::coordination::orchestrator::node_routing::spawn_stack_routing_evaluation(
        state.app.clone(),
        "manual".to_string(),
    );
    (
        StatusCode::ACCEPTED,
        Json(json!({ "ok": true, "started": true })),
    )
        .into_response()
}

async fn api_sync_all_workers(
    State(state): State<ServerState>,
    body: Option<Json<WorkerSyncConfigReq>>,
) -> Response {
    let include_mcp_secrets = body.map(|b| b.include_mcp_secrets).unwrap_or(true);
    if let Some(resp) = proxy_mutation_or_gate(
        &state,
        reqwest::Method::POST,
        "/api/workers/sync-all",
        Some(json!({ "include_mcp_secrets": include_mcp_secrets })),
    )
    .await
    {
        return resp;
    }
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
    state: &ServerState,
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
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        Ok(_) => {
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
    State(state): State<ServerState>,
    Path(id): Path<String>,
    Json(req): Json<WorkerSetProjectsRootReq>,
) -> Response {
    let body = serde_json::to_value(&req).ok();
    if let Some(resp) = proxy_mutation_or_gate(
        &state,
        reqwest::Method::PUT,
        &format!("/api/workers/{id}/projects-root"),
        body,
    )
    .await
    {
        return resp;
    }
    forward_worker_put(&state, &id, "/worker/projects-root", &req).await
}

async fn api_set_worker_repo_path(
    State(state): State<ServerState>,
    Path((id, repo_id)): Path<(String, String)>,
    Json(req): Json<WorkerSetRepoPathReq>,
) -> Response {
    let body = serde_json::to_value(&req).ok();
    if let Some(resp) = proxy_mutation_or_gate(
        &state,
        reqwest::Method::PUT,
        &format!("/api/workers/{id}/repos/{repo_id}/path"),
        body,
    )
    .await
    {
        return resp;
    }
    let suffix = format!("/worker/repos/{repo_id}/path");
    forward_worker_put(&state, &id, &suffix, &req).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::worker::protocol::WorkerNodeRecord;
    use axum::body::{to_bytes, Body};
    use axum::http::Request;
    use tower::ServiceExt;

    async fn test_worker_at(url: String) -> (StatusCode, serde_json::Value, WorkerNodeRecord) {
        post_to_worker(url, WorkerNodeStatus::Online, "test").await
    }

    async fn post_to_worker(
        url: String,
        status: WorkerNodeStatus,
        action: &str,
    ) -> (StatusCode, serde_json::Value, WorkerNodeRecord) {
        let dir = std::env::temp_dir().join(format!("roger-worker-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut state = ServerState::new_with_data_dir(
            Database::open(&dir).unwrap(),
            crate::runtime::agent_registry::AgentRegistry::open(&dir).unwrap(),
            dir.clone(),
            0,
        );
        state.hub_identity.hub = true;
        state.bind_ports();
        let now = chrono::Utc::now().to_rfc3339();
        let secret_key = "worker/node_test/token".to_string();
        state.mcp.secrets().set(&secret_key, "tok").unwrap();
        state
            .db
            .insert_worker_node(&WorkerNodeRecord {
                id: "node_test".into(),
                worker_id: None,
                moved_to_hub: None,
                name: "Mac Mini".into(),
                tailscale_url: url,
                token_secret_key: secret_key,
                enabled: true,
                no_project_work: false,
                auto_sync_configs: false,
                routing_priority: 100,
                max_slots_override: None,
                status,
                capabilities: Default::default(),
                telemetry: Default::default(),
                synced_config_hash: None,
                synced_config_at: None,
                last_seen_at: None,
                last_error: None,
                created_at: now.clone(),
                updated_at: now,
            })
            .unwrap();

        let response = router()
            .with_state(state.clone())
            .oneshot(
                Request::post(format!("/api/workers/node_test/{action}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let saved = state.db.get_worker_node("node_test").unwrap().unwrap();
        let _ = std::fs::remove_dir_all(dir);
        (status, serde_json::from_slice(&body).unwrap(), saved)
    }

    #[tokio::test]
    async fn testing_an_unreachable_worker_answers_that_it_is_offline() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);

        let (status, body, saved) = test_worker_at(format!("http://{addr}")).await;

        assert_eq!(status, StatusCode::OK, "{body}");
        let view: WorkerNodeView = serde_json::from_value(body).unwrap();
        assert_eq!(view.status, WorkerNodeStatus::Offline);
        assert!(view
            .last_error
            .is_some_and(|e| e.starts_with("Failed to reach worker")));
        assert_eq!(saved.status, WorkerNodeStatus::Offline);
    }

    #[tokio::test]
    async fn updating_an_offline_worker_is_a_conflict_not_a_hub_failure() {
        for action in ["update", "update-when-idle", "force-update"] {
            let (status, body, _) = post_to_worker(
                "http://127.0.0.1:9".into(),
                WorkerNodeStatus::Offline,
                action,
            )
            .await;

            assert_eq!(status, StatusCode::CONFLICT, "{action}: {body}");
            assert_eq!(
                body["error"],
                "Mac Mini is offline. Update it when it reconnects."
            );
        }
    }

    #[tokio::test]
    async fn updating_a_busy_worker_is_a_conflict_not_a_hub_failure() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let busy_worker = Router::new().route(
            "/worker/update",
            post(|| async {
                (
                    StatusCode::CONFLICT,
                    Json(json!({ "error": "A thread is running on this worker." })),
                )
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, busy_worker).await });

        let dir = std::env::temp_dir().join(format!("roger-worker-busy-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut state = ServerState::new_with_data_dir(
            Database::open(&dir).unwrap(),
            crate::runtime::agent_registry::AgentRegistry::open(&dir).unwrap(),
            dir.clone(),
            0,
        );
        state.hub_identity.hub = true;
        state.bind_ports();
        let now = chrono::Utc::now().to_rfc3339();
        let secret_key = "worker/node_busy/token".to_string();
        state.mcp.secrets().set(&secret_key, "tok").unwrap();
        state
            .db
            .insert_worker_node(&WorkerNodeRecord {
                id: "node_busy".into(),
                worker_id: None,
                moved_to_hub: None,
                name: "Mac Mini".into(),
                tailscale_url: format!("http://{addr}"),
                token_secret_key: secret_key,
                enabled: true,
                no_project_work: false,
                auto_sync_configs: false,
                routing_priority: 100,
                max_slots_override: None,
                status: WorkerNodeStatus::Online,
                capabilities: crate::worker::protocol::WorkerCapabilities {
                    os: Some(std::env::consts::OS.to_string()),
                    arch: Some(std::env::consts::ARCH.to_string()),
                    can_self_update: Some(true),
                    ..Default::default()
                },
                telemetry: crate::worker::protocol::WorkerTelemetry {
                    running_execs: 1,
                    ..Default::default()
                },
                synced_config_hash: None,
                synced_config_at: None,
                last_seen_at: None,
                last_error: None,
                created_at: now.clone(),
                updated_at: now,
            })
            .unwrap();

        let resp = router()
            .with_state(state.clone())
            .oneshot(
                Request::post("/api/workers/node_busy/update")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(
            body["error"],
            "A check is running on Mac Mini. Update it when the check finishes."
        );

        state
            .db
            .update_worker_node_runtime(
                "node_busy",
                WorkerNodeStatus::Online,
                None,
                Some(&crate::worker::protocol::WorkerTelemetry::default()),
                None,
                None,
                None,
                None,
            )
            .unwrap();

        let resp = router()
            .with_state(state.clone())
            .oneshot(
                Request::post("/api/workers/node_busy/update")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
        assert_eq!(
            body["error"],
            "Mac Mini is busy (HTTP 409): A thread is running on this worker."
        );

        let queued = router()
            .with_state(state.clone())
            .oneshot(
                Request::post("/api/workers/node_busy/update-when-idle")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(queued.status(), StatusCode::OK);
        let view: WorkerNodeView =
            serde_json::from_slice(&to_bytes(queued.into_body(), usize::MAX).await.unwrap())
                .unwrap();
        assert_eq!(
            view.update_status.state,
            crate::worker::protocol::WorkerUpdateState::WaitingForIdle
        );

        server.abort();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn testing_a_worker_that_rejects_the_probe_still_fails() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let rejecting = Router::new().route(
            "/worker/probe",
            get(|| async { (StatusCode::UNAUTHORIZED, "bad token") }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, rejecting).await });

        let (status, body, _) = test_worker_at(format!("http://{addr}")).await;
        server.abort();

        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert!(body["error"].as_str().unwrap().contains("bad token"));
    }
}
