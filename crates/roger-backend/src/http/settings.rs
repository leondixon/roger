use crate::app::{ServerState, AuthContext};
use super::err_resp;
use crate::coordination::orchestrator::fallback;
use crate::models::{
    AgentStatusView, PatchSettingsReq, TestIntegrationReq, UpsertAgentReq,
};
use crate::runtime::agent_registry::AgentRegistry;
use crate::runtime::agent_updates::{UpdateAgentsReq, UpdateAgentsResponse};
use crate::runtime::providers;
use axum::{
    extract::{Extension, Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, patch, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;

pub(super) fn router() -> Router<ServerState> {
    Router::new()
        .route("/api/health", get(health))
        // Agents
        .route("/api/agents", get(list_agents).post(create_agent))
        .route(
            "/api/agents/updates",
            get(get_agent_updates).post(run_agent_updates),
        )
        .route("/api/agents/{id}", patch(update_agent).delete(delete_agent))
        // Settings & Search
        .route("/api/settings", get(get_settings).patch(patch_settings))
        // Provider Integrations & Setup
        .route("/api/integrations/status", get(integrations_status))
        .route("/api/setup/status", get(setup_status))
        .route("/api/setup/{id}/install", post(setup_install))
        .route("/api/setup/{id}/sign-in", post(setup_sign_in))
        .route("/api/integrations/models", get(integrations_models))
        .route("/api/integrations/test", post(test_integration))
        .route("/api/integrations/antigravity/usage", get(antigravity_usage))
        .route("/api/integrations/claude/usage", get(claude_usage))
        .route("/api/provider-limits", get(provider_limits_status))
        .route("/api/provider-limits/check", post(check_provider_limits))
        // UI State & Command Bridge
}

async fn health() -> impl IntoResponse {
    Json(json!({ "ok": true, "service": "roger-backend" }))
}

// ============================================================================
// Agents Registry
// ============================================================================

async fn list_agents(
    State(state): State<ServerState>,
    auth_ext: Option<Extension<AuthContext>>,
) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    let mut list = state.agents.list_with_status(&settings);
    if matches!(
        auth_ext,
        Some(Extension(AuthContext::AgentSession(_) | AuthContext::Device(_)))
    ) {
        for view in &mut list {
            for val in view.config.env.values_mut() {
                val.clear();
            }
        }
    }
    Json(list).into_response()
}

#[derive(Debug, Deserialize, Default)]
struct AgentUpdatesQuery {
    #[serde(default)]
    refresh: bool,
}

async fn get_agent_updates(
    State(state): State<ServerState>,
    Query(q): Query<AgentUpdatesQuery>,
) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    let status = state
        .agent_updates
        .check_updates(&state.agents, &settings, q.refresh)
        .await;
    Json(status).into_response()
}

async fn run_agent_updates(
    State(state): State<ServerState>,
    payload: Option<Json<UpdateAgentsReq>>,
) -> Response {
    let req = payload.map(|Json(r)| r).unwrap_or_default();
    let settings = state.db.get_settings().unwrap_or_default();
    let (outcomes, updated_ids, status) = state
        .agent_updates
        .run_updates(&state.agents, &settings, &req.agent_ids)
        .await;

    for id in &updated_ids {
        let _ = state.acp_manager.evict_idle_agent_sessions(id).await;
        if id == "agy" {
            let _ = providers::evict_idle_acp_workers().await;
        }
    }

    Json(UpdateAgentsResponse { outcomes, status }).into_response()
}

async fn create_agent(
    State(state): State<ServerState>,
    Json(req): Json<UpsertAgentReq>,
) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    match state.agents.upsert(req) {
        Ok(cfg) => {
            let resolved = AgentRegistry::resolve_command(&cfg, &settings);
            let available = cfg.enabled && resolved.is_some();
            let view = AgentStatusView {
                config: cfg,
                available,
                resolved_command: resolved.map(|p| p.to_string_lossy().to_string()),
            };
            state.workers.on_hub_config_changed(state.app.clone());
            (StatusCode::CREATED, Json(view)).into_response()
        }
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Debug, Deserialize, Default)]
struct PatchAgentReq {
    name: Option<String>,
    description: Option<String>,
    transport: Option<String>,
    command: Option<String>,
    args: Option<Vec<String>>,
    env: Option<HashMap<String, String>>,
    default_model: Option<String>,
    enabled: Option<bool>,
}

async fn update_agent(
    State(state): State<ServerState>,
    Path(id): Path<String>,
    Json(patch): Json<PatchAgentReq>,
) -> Response {
    let Some(existing) = state.agents.get(&id) else {
        return err_resp(StatusCode::NOT_FOUND, format!("Agent '{id}' not found"));
    };
    let merged = UpsertAgentReq {
        id: existing.id,
        name: patch.name.unwrap_or(existing.name),
        description: patch.description.unwrap_or(existing.description),
        transport: patch.transport.unwrap_or(existing.transport),
        command: patch.command.unwrap_or(existing.command),
        args: patch.args.unwrap_or(existing.args),
        env: patch.env.unwrap_or(existing.env),
        default_model: patch.default_model.unwrap_or(existing.default_model),
        enabled: patch.enabled.unwrap_or(existing.enabled),
    };
    let settings = state.db.get_settings().unwrap_or_default();
    match state.agents.upsert(merged) {
        Ok(cfg) => {
            let resolved = AgentRegistry::resolve_command(&cfg, &settings);
            let available = cfg.enabled && resolved.is_some();
            let view = AgentStatusView {
                config: cfg,
                available,
                resolved_command: resolved.map(|p| p.to_string_lossy().to_string()),
            };
            state.workers.on_hub_config_changed(state.app.clone());
            Json(view).into_response()
        }
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn delete_agent(State(state): State<ServerState>, Path(id): Path<String>) -> Response {
    match state.agents.delete(&id) {
        Ok(true) => {
            state.workers.on_hub_config_changed(state.app.clone());
            Json(json!({ "deleted": true })).into_response()
        }
        Ok(false) => err_resp(StatusCode::NOT_FOUND, "Agent not found".into()),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}


// ============================================================================
// Settings & Search
// ============================================================================

async fn get_settings(
    State(state): State<ServerState>,
    auth_ext: Option<Extension<AuthContext>>,
) -> Response {
    match state.db.get_settings() {
        Ok(mut s) => {
            if matches!(auth_ext, Some(Extension(AuthContext::Device(_)))) {
                crate::auth::devices::redact_settings(&mut s);
            }
            Json(s).into_response()
        }
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// Token errors must never echo the token itself.
async fn validate_slack_tokens(state: &ServerState, req: &PatchSettingsReq) -> Result<(), Response> {
    let user = req.slack_user_token.as_deref().map(str::trim).unwrap_or("");
    let bot = req.slack_bot_token.as_deref().map(str::trim).unwrap_or("");
    if user.is_empty() && bot.is_empty() {
        return Ok(());
    }
    let stored = state
        .db
        .get_settings()
        .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let reject = |msg: &str| Err(err_resp(StatusCode::BAD_REQUEST, msg.to_string()));

    // The settings form re-sends stored values alongside whatever else changed.
    if !bot.is_empty() && bot != stored.slack_bot_token {
        return reject(
            "Roger now posts and reads as you. Add your User OAuth Token (xoxp-) instead of a bot token.",
        );
    }
    if user.is_empty() || user == stored.slack_user_token {
        return Ok(());
    }
    if user.starts_with("xoxb-") {
        return reject(
            "That's a bot token (xoxb-). Paste the User OAuth Token, which starts with xoxp-.",
        );
    }
    if user.starts_with("xapp-") {
        return reject(
            "That's an app-level token (xapp-). Paste the User OAuth Token, which starts with xoxp-.",
        );
    }
    if !user.starts_with("xoxp-") {
        return reject(
            "A Slack user token starts with xoxp-. Copy the User OAuth Token from your Slack app's OAuth & Permissions page.",
        );
    }
    state
        .external
        .verify_slack_user_token(user)
        .await
        .map_err(|e| err_resp(StatusCode::BAD_REQUEST, e))
}

async fn patch_settings(
    State(state): State<ServerState>,
    auth_ext: Option<Extension<AuthContext>>,
    Json(req): Json<PatchSettingsReq>,
) -> Response {
    let from_device = matches!(auth_ext, Some(Extension(AuthContext::Device(_))));
    if from_device
        && (req.linear_api_key.is_some()
            || req.slack_bot_token.is_some()
            || req.slack_user_token.is_some())
    {
        return err_resp(
            StatusCode::FORBIDDEN,
            "Forbidden: paired devices cannot change API keys or tokens".to_string(),
        );
    }
    if let Err(resp) = validate_slack_tokens(&state, &req).await {
        return resp;
    }
    let reroute = changes_routing(&req);
    let linear_key_changed = req.linear_api_key.is_some();
    let compute_or_ticket_changed = changes_compute_or_ticket(&req);
    match state.db.patch_settings(req) {
        Ok(s) => {
            if reroute {
                fallback::refresh_routing(&state);
            }
            if linear_key_changed {
                state.external.invalidate_linear_cache();
            }
            if compute_or_ticket_changed {
                crate::runtime::build_slots::apply_settings(&s);
                state.compute.notify_change();
            }
            state
                .events
                .publish(crate::events::ServerEvent::SettingsUpdated(s.clone()));
            state.workers.on_hub_config_changed(state.app.clone());
            let mut s = s;
            if from_device {
                crate::auth::devices::redact_settings(&mut s);
            }
            Json(s).into_response()
        }
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

fn changes_compute_or_ticket(req: &PatchSettingsReq) -> bool {
    req.compute_caps_enabled.is_some()
        || req.compute_auto_pause_enabled.is_some()
        || req.compute_max_cpu_pct.is_some()
        || req.compute_max_gpu_pct.is_some()
        || req.compute_max_ram_pct.is_some()
        || req.compute_max_concurrent_tasks.is_some()
        || req.compute_max_heavy_commands.is_some()
        || req.compute_sleep_idle_minutes.is_some()
        || req.compute_queue_paused.is_some()
        || req.ticket_manager_autopilot.is_some()
        || req.ticket_manager_move_to_started.is_some()
        || req.node_routing_mode.is_some()
        || req.node_routing_excluded_nodes.is_some()
        || req.local_no_project_work.is_some()
}

fn changes_routing(req: &PatchSettingsReq) -> bool {
    [
        &req.orchestration_dispatch_agent,
        &req.orchestration_dispatch_model,
        &req.orchestration_easy_agent,
        &req.orchestration_easy_model,
        &req.orchestration_medium_agent,
        &req.orchestration_medium_model,
        &req.orchestration_hard_agent,
        &req.orchestration_hard_model,
        &req.orchestration_hardest_agent,
        &req.orchestration_hardest_model,
        &req.orchestration_3d_build_agent,
        &req.orchestration_3d_build_model,
        &req.orchestration_3d_design_agent,
        &req.orchestration_3d_design_model,
        &req.orchestration_chat_agent,
        &req.orchestration_chat_model,
        &req.orchestration_chat_fast_agent,
        &req.orchestration_chat_fast_model,
        &req.orchestration_define_agent,
        &req.orchestration_define_model,
    ]
    .iter()
    .any(|field| field.is_some())
        || req.work_type_index_overrides.is_some()
        || req.auto_switch_on_provider_limit.is_some()
        || req.fallback_on_claude_limit.is_some()
        || req.fallback_on_antigravity_limit.is_some()
        || req.model_presets.is_some()
}

async fn provider_limits_status(State(state): State<ServerState>) -> Response {
    Json(fallback::status(&state.db)).into_response()
}

async fn check_provider_limits(State(state): State<ServerState>) -> Response {
    Json(fallback::check_now(&state).await).into_response()
}

// ============================================================================
// Integrations (Antigravity ACP & Claude Code)
// ============================================================================

#[derive(Deserialize, Default)]
struct RefreshQuery {
    #[serde(default)]
    refresh: bool,
}

async fn integrations_status(State(state): State<ServerState>) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    let status = providers::check_all_integrations(&settings).await;
    Json(status).into_response()
}

async fn setup_status(
    State(state): State<ServerState>,
    Query(q): Query<RefreshQuery>,
) -> Response {
    setup_snapshot(&state, q.refresh).await
}

async fn setup_snapshot(state: &ServerState, refresh: bool) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    let status = crate::runtime::setup::status(&settings, &state.agents, refresh).await;
    match fallback::save_setup_engines(&state.db, &status.engines) {
        Ok(true) => fallback::refresh_routing(state),
        Ok(false) => {}
        Err(e) => eprintln!("[provider-limits] cannot save ready engines: {e}"),
    }
    Json(status).into_response()
}

async fn setup_install(State(state): State<ServerState>, Path(id): Path<String>) -> Response {
    if let Err(e) = crate::runtime::setup::start_install(&id) {
        let code = if e.contains("already installing") {
            StatusCode::CONFLICT
        } else {
            StatusCode::BAD_REQUEST
        };
        return err_resp(code, e);
    }
    setup_snapshot(&state, false).await
}

async fn setup_sign_in(State(state): State<ServerState>, Path(id): Path<String>) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    match crate::runtime::setup::open_sign_in(&id, &settings, &state.data_dir).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn integrations_models(
    State(state): State<ServerState>,
    Query(q): Query<RefreshQuery>,
) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    let res = providers::fetch_all_integration_models(&settings, q.refresh).await;
    Json(res).into_response()
}

async fn test_integration(
    State(state): State<ServerState>,
    Json(req): Json<TestIntegrationReq>,
) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    match providers::test_integration(&settings, &req.integration).await {
        Ok(check) => Json(check).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn antigravity_usage(
    State(state): State<ServerState>,
    Query(q): Query<RefreshQuery>,
) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    let res = state
        .acp_manager
        .fetch_antigravity_usage(&settings, q.refresh)
        .await;
    Json(res).into_response()
}

async fn claude_usage(
    State(state): State<ServerState>,
    Query(q): Query<RefreshQuery>,
) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    let res = state.acp_manager.fetch_claude_usage(&settings, q.refresh).await;
    Json(res).into_response()
}


// ============================================================================
// UI State & Command Bridge
// ============================================================================

