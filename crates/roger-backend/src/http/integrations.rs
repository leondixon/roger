use crate::app::{AppState, AuthContext};
use crate::workspace::locate::{resolve_chat_workspace, resolve_project_workspace, resolve_request_workspace};
use super::err_resp;
use crate::coordination::orchestrator::slack_threads;
use crate::integrations::approval_gate::ApprovalOutcome;
use crate::integrations::external::{
    BrowserCaptureReq, LinearCommentReq, LinearError, LinearErrorCode, LinearIssueScope,
    LinearUpdateReq,
};
use crate::integrations::slack::{ApprovedSlackPost, SlackPostReq, SlackReadError};
use crate::llm::attached_files_line;
use crate::mcp::registry::{redacted, McpRegistry, McpServerConfig, UpsertMcpServerReq};
use crate::models::{ApprovalDecisionReq, Attachment};
use axum::{
    extract::{Extension, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, patch, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

pub(super) fn router() -> Router<AppState> {
    Router::new()
        // MCP Servers & Sign-In
        .route("/api/mcp", get(list_mcp_servers).post(create_mcp_server))
        .route("/api/mcp/import", post(import_mcp_servers))
        .route("/api/mcp/discover", get(discover_mcp_servers))
        .route("/api/mcp/sign-in", get(get_mcp_sign_ins))
        .route("/api/mcp/sign-in/check", post(check_mcp_sign_ins))
        .route("/api/mcp/sign-in/start", post(start_mcp_sign_in))
        .route("/api/mcp/sign-in/skip", post(skip_mcp_sign_in))
        .route(
            "/api/workspace-trust",
            get(list_workspace_trust).put(set_workspace_trust),
        )
        .route("/api/workspace-trust/check", get(check_workspace_trust))
        .route(
            "/api/mcp/{id}",
            patch(update_mcp_server).delete(delete_mcp_server),
        )
        // Approval Gate
        .route("/api/approvals", get(list_approvals))
        .route("/api/approvals/{id}/respond", post(respond_approval))
        // External Integrations (Linear, Slack, Browser)
        .route(
            "/api/integrations/external/status",
            get(external_integrations_status),
        )
        .route("/api/integrations/linear/issues", get(list_linear_issues))
        .route(
            "/api/integrations/linear/workspace",
            get(get_linear_workspace),
        )
        .route(
            "/api/integrations/linear/assigned",
            get(list_assigned_linear_issues),
        )
        .route(
            "/api/integrations/linear/issues/{id}",
            get(get_linear_issue).patch(update_linear_issue),
        )
        .route(
            "/api/integrations/linear/issues/{id}/comments",
            post(add_linear_comment),
        )
        .route("/api/integrations/slack/channels", get(list_slack_channels))
        .route(
            "/api/integrations/slack/channels/{channel}/history",
            get(get_slack_history),
        )
        .route("/api/integrations/slack/messages", post(post_slack_message))
        .route(
            "/api/integrations/browser/capture",
            post(capture_browser_screenshot),
        )
        .route(
            "/api/integrations/browser/install",
            post(install_browser_playwright),
        )
}

// ============================================================================
// MCP Servers
// ============================================================================

/// Saving can reach the Keychain, which blocks.
async fn on_registry<T: Send + 'static>(
    state: &AppState,
    work: impl FnOnce(McpRegistry) -> T + Send + 'static,
) -> Result<T, Response> {
    let mcp = state.mcp.clone();
    tokio::task::spawn_blocking(move || work(mcp))
        .await
        .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

fn redacted_list(servers: Vec<McpServerConfig>) -> Vec<McpServerConfig> {
    servers.into_iter().map(redacted).collect()
}

async fn list_mcp_servers(State(state): State<AppState>) -> Response {
    Json(redacted_list(state.mcp.list())).into_response()
}

async fn create_mcp_server(
    State(state): State<AppState>,
    Json(mut req): Json<UpsertMcpServerReq>,
) -> Response {
    let saved = on_registry(&state, move |mcp| {
        mcp.restore_discovered(&mut req);
        mcp.upsert(req)
    })
    .await;
    match saved {
        Ok(Ok(cfg)) => {
            state.workers.on_hub_config_changed(state.clone());
            (StatusCode::CREATED, Json(redacted(cfg))).into_response()
        }
        Ok(Err(e)) => err_resp(StatusCode::BAD_REQUEST, e),
        Err(response) => response,
    }
}

#[derive(Debug, Deserialize, Default)]
struct PatchMcpServerReq {
    name: Option<String>,
    description: Option<String>,
    transport: Option<String>,
    command: Option<String>,
    args: Option<Vec<String>>,
    env: Option<HashMap<String, String>>,
    url: Option<String>,
    headers: Option<HashMap<String, String>>,
    enabled: Option<bool>,
}

async fn update_mcp_server(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(patch): Json<PatchMcpServerReq>,
) -> Response {
    let Some(existing) = state.mcp.get(&id) else {
        return err_resp(StatusCode::NOT_FOUND, format!("MCP server '{id}' not found"));
    };
    let merged = UpsertMcpServerReq {
        id: existing.id,
        name: patch.name.unwrap_or(existing.name),
        description: patch.description.unwrap_or(existing.description),
        transport: patch.transport.unwrap_or(existing.transport),
        command: patch.command.unwrap_or(existing.command),
        args: patch.args.unwrap_or(existing.args),
        env: patch.env.unwrap_or(existing.env),
        url: patch.url.unwrap_or(existing.url),
        headers: patch.headers.unwrap_or(existing.headers),
        enabled: patch.enabled.unwrap_or(existing.enabled),
        agents: existing.agents,
        repos: existing.repos,
        oauth: existing.oauth,
    };
    match on_registry(&state, move |mcp| mcp.upsert(merged)).await {
        Ok(Ok(cfg)) => {
            state.workers.on_hub_config_changed(state.clone());
            Json(redacted(cfg)).into_response()
        }
        Ok(Err(e)) => err_resp(StatusCode::BAD_REQUEST, e),
        Err(response) => response,
    }
}

async fn delete_mcp_server(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.mcp.delete(&id) {
        Ok(true) => {
            state.workers.on_hub_config_changed(state.clone());
            Json(json!({ "deleted": true })).into_response()
        }
        Ok(false) => err_resp(StatusCode::NOT_FOUND, "MCP server not found".into()),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn list_workspace_trust(State(state): State<AppState>) -> Response {
    Json(state.mcp.list_workspace_trust()).into_response()
}

#[derive(Deserialize)]
struct SetWorkspaceTrustReq {
    root: String,
    /// `null` forgets the decision so the user is prompted again.
    trusted: Option<bool>,
}

async fn set_workspace_trust(
    State(state): State<AppState>,
    Json(req): Json<SetWorkspaceTrustReq>,
) -> Response {
    match state.mcp.set_workspace_trust(&req.root, req.trusted) {
        Ok(()) => Json(state.mcp.list_workspace_trust()).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize)]
struct WorkspaceTrustQuery {
    chat_id: Option<String>,
    project_id: Option<String>,
}

/// Resolves the folder a chat (or a new chat in `project_id`) runs in, the same way turns do.
async fn check_workspace_trust(
    State(state): State<AppState>,
    Query(q): Query<WorkspaceTrustQuery>,
) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    let chat = match q.chat_id.as_deref().filter(|id| !id.is_empty()) {
        Some(id) => match state.db.get_chat(id) {
            Ok(Some(chat)) => Some(chat),
            Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Chat not found".into()),
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        },
        None => None,
    };
    let workspace = match chat {
        Some(chat) => resolve_chat_workspace(&state.db, &chat, &settings),
        None => resolve_project_workspace(
            &state.db,
            q.project_id.as_deref().filter(|id| !id.is_empty()),
            &settings,
        ),
    };
    let mcp = state.mcp.clone();
    match tokio::task::spawn_blocking(move || mcp.workspace_trust(&workspace)).await {
        Ok(trust) => Json(trust).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn import_mcp_servers(
    State(state): State<AppState>,
    Json(payload): Json<Value>,
) -> Response {
    match on_registry(&state, move |mcp| mcp.import_json(&payload)).await {
        Ok(Ok(imported)) => (
            StatusCode::CREATED,
            Json(json!({
                "count": imported.len(),
                "imported": redacted_list(imported),
                "servers": redacted_list(state.mcp.list()),
            })),
        )
            .into_response(),
        Ok(Err(e)) => err_resp(StatusCode::BAD_REQUEST, e),
        Err(response) => response,
    }
}

async fn discover_mcp_servers(State(state): State<AppState>) -> Response {
    let mut discovered = state.mcp.discover_local();
    // `create_mcp_server` puts the keys back when one of these is added.
    for server in &mut discovered {
        server.config = redacted(server.config.clone());
    }
    Json(discovered).into_response()
}


#[derive(Deserialize, Default)]
struct ApprovalsQuery {
    #[serde(default)]
    all: bool,
    #[serde(default)]
    status: String,
}

async fn list_approvals(
    State(state): State<AppState>,
    Query(q): Query<ApprovalsQuery>,
) -> Response {
    if q.all || q.status.eq_ignore_ascii_case("all") {
        match state.db.list_approval_records(100) {
            Ok(records) => Json(records).into_response(),
            Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        }
    } else {
        let pending = state.approval_gate.list_pending().await;
        Json(pending).into_response()
    }
}

#[derive(Deserialize)]
struct RespondApprovalReq {
    #[serde(flatten)]
    decision: ApprovalDecisionReq,
    /// Files the user added to a revision request; the agent is told where to read them.
    #[serde(default)]
    attachments: Vec<Attachment>,
}

async fn respond_approval(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(RespondApprovalReq {
        decision: mut req,
        attachments,
    }): Json<RespondApprovalReq>,
) -> Response {
    if let Some(files) = attached_files_line(&attachments, &state.db.attachments_dir) {
        req.reason = Some(match req.reason {
            Some(reason) => format!("{reason}\n\n{files}"),
            None => files,
        });
    }
    match state.approval_gate.resolve(&id, req).await {
        Ok(record) => Json(json!({ "ok": true, "approval": record })).into_response(),
        Err(e) => err_resp(StatusCode::NOT_FOUND, e),
    }
}


// ============================================================================
// External Integrations (Linear, Slack, Browser) + Approval Gate
// ============================================================================

#[derive(Deserialize, Default)]
struct ApprovalFlagQuery {
    #[serde(default)]
    require_approval: bool,
}

fn should_require_approval(
    auth: &AuthContext,
    headers: &HeaderMap,
    query_flag: bool,
) -> bool {
    if matches!(auth, AuthContext::AgentSession(_)) {
        return true;
    }
    if query_flag {
        return true;
    }
    headers
        .get("x-require-approval")
        .and_then(|v| v.to_str().ok())
        .map(|s| {
            let l = s.trim().to_ascii_lowercase();
            l == "true" || l == "1" || l == "yes"
        })
        .unwrap_or(false)
}

fn auth_chat_id(auth: &AuthContext) -> Option<String> {
    match auth {
        AuthContext::AgentSession(info) => Some(info.chat_id.clone()),
        AuthContext::UiClient => None,
    }
}

async fn external_integrations_status(State(state): State<AppState>) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    let status = state.external.status(&settings).await;
    Json(status).into_response()
}

#[derive(Deserialize, Default)]
struct LinearIssuesQuery {
    q: Option<String>,
    status: Option<String>,
}

async fn list_linear_issues(
    State(state): State<AppState>,
    Query(q): Query<LinearIssuesQuery>,
) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    match state
        .external
        .list_linear_issues(q.q.as_deref(), q.status.as_deref(), &settings)
        .await
    {
        Ok(issues) => Json(json!({ "issues": issues })).into_response(),
        Err(e) => err_resp(StatusCode::BAD_GATEWAY, e),
    }
}

async fn get_linear_workspace(State(state): State<AppState>) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    match state.external.get_linear_workspace(&settings).await {
        Ok(workspace) => Json(workspace).into_response(),
        Err(e) => linear_error_response(e),
    }
}

#[derive(Deserialize)]
struct LinearPaneQuery {
    #[serde(default)]
    assignee: LinearIssueScope,
}

async fn list_assigned_linear_issues(
    State(state): State<AppState>,
    Query(q): Query<LinearPaneQuery>,
) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    match state
        .external
        .list_open_linear_issues(q.assignee, &settings)
        .await
    {
        Ok(assigned) => Json(assigned).into_response(),
        Err(e) => linear_error_response(e),
    }
}

fn linear_error_response(error: LinearError) -> Response {
    // Never 401: the UI would read that as its own session failing, not Linear's key.
    let status = match error.code {
        LinearErrorCode::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        LinearErrorCode::NotConfigured | LinearErrorCode::Auth | LinearErrorCode::Upstream => {
            StatusCode::BAD_GATEWAY
        }
    };
    (status, Json(error)).into_response()
}

async fn get_linear_issue(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    match state.external.get_linear_issue(&id, &settings).await {
        Ok(issue) => Json(json!({ "issue": issue })).into_response(),
        Err(e) if e.contains("not found") => err_resp(StatusCode::NOT_FOUND, e),
        Err(e) => err_resp(StatusCode::BAD_GATEWAY, e),
    }
}

async fn add_linear_comment(
    State(state): State<AppState>,
    auth_ext: Option<Extension<AuthContext>>,
    headers: HeaderMap,
    Query(flag): Query<ApprovalFlagQuery>,
    Path(id): Path<String>,
    Json(req): Json<LinearCommentReq>,
) -> Response {
    let auth = auth_ext
        .map(|Extension(a)| a)
        .unwrap_or(AuthContext::UiClient);
    let settings = state.db.get_settings().unwrap_or_default();

    let (body_to_send, edited) = if should_require_approval(&auth, &headers, flag.require_approval) {
        let payload = json!({
            "issue_id": id,
            "body": req.body,
        });
        let summary = format!("Add comment to Linear issue {id}");
        match state
            .approval_gate
            .request_approval(
                &state.db,
                &state.events,
                auth_chat_id(&auth),
                "linear",
                "linear.comment",
                summary,
                payload,
            )
            .await
        {
            Ok(ApprovalOutcome::Approved { edited, payload }) => {
                let final_body = payload
                    .get("body")
                    .and_then(Value::as_str)
                    .unwrap_or(&req.body)
                    .to_string();
                (final_body, edited)
            }
            Ok(ApprovalOutcome::Rejected { reason }) => {
                return (
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": "Rejected by user", "reason": reason })),
                )
                    .into_response();
            }
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        }
    } else {
        (req.body, false)
    };

    match state
        .external
        .add_linear_comment(&id, &body_to_send, &settings)
        .await
    {
        Ok(comment) => Json(json!({
            "approved": true,
            "edited": edited,
            "issue_id": id,
            "comment": comment,
        }))
        .into_response(),
        Err(e) if e.contains("not found") => err_resp(StatusCode::NOT_FOUND, e),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn update_linear_issue(
    State(state): State<AppState>,
    auth_ext: Option<Extension<AuthContext>>,
    headers: HeaderMap,
    Query(flag): Query<ApprovalFlagQuery>,
    Path(id): Path<String>,
    Json(req): Json<LinearUpdateReq>,
) -> Response {
    let auth = auth_ext
        .map(|Extension(a)| a)
        .unwrap_or(AuthContext::UiClient);
    let settings = state.db.get_settings().unwrap_or_default();

    let (update_to_apply, edited) =
        if should_require_approval(&auth, &headers, flag.require_approval) {
            let payload = json!({
                "issue_id": id,
                "title": req.title,
                "status": req.status,
                "priority": req.priority,
                "description": req.description,
            });
            let summary = format!("Update Linear issue {id}");
            match state
                .approval_gate
                .request_approval(
                    &state.db,
                    &state.events,
                    auth_chat_id(&auth),
                    "linear",
                    "linear.update",
                    summary,
                    payload,
                )
                .await
            {
                Ok(ApprovalOutcome::Approved { edited, payload }) => {
                    let parsed =
                        serde_json::from_value::<LinearUpdateReq>(payload).unwrap_or(req);
                    (parsed, edited)
                }
                Ok(ApprovalOutcome::Rejected { reason }) => {
                    return (
                        StatusCode::FORBIDDEN,
                        Json(json!({ "error": "Rejected by user", "reason": reason })),
                    )
                        .into_response();
                }
                Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
            }
        } else {
            (req, false)
        };

    match state
        .external
        .update_linear_issue(&id, update_to_apply, &settings)
        .await
    {
        Ok(issue) => Json(json!({
            "approved": true,
            "edited": edited,
            "issue": issue,
        }))
        .into_response(),
        Err(e) if e.contains("not found") => err_resp(StatusCode::NOT_FOUND, e),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn list_slack_channels(State(state): State<AppState>) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    match state.external.list_slack_channels(&settings).await {
        Ok(channels) => Json(json!({ "channels": channels })).into_response(),
        Err(e) => err_resp(StatusCode::BAD_GATEWAY, e),
    }
}

#[derive(Deserialize, Default)]
struct SlackHistoryQuery {
    thread_ts: Option<String>,
    limit: Option<usize>,
}

async fn get_slack_history(
    State(state): State<AppState>,
    auth_ext: Option<Extension<AuthContext>>,
    Path(channel): Path<String>,
    Query(q): Query<SlackHistoryQuery>,
) -> Response {
    let auth = auth_ext
        .map(|Extension(a)| a)
        .unwrap_or(AuthContext::UiClient);
    let settings = state.db.get_settings().unwrap_or_default();
    match state
        .external
        .read_slack_history(
            &state.db,
            &state.events,
            &state.approval_gate,
            auth_chat_id(&auth).as_deref(),
            &channel,
            q.thread_ts.as_deref(),
            q.limit.unwrap_or(50),
            &settings,
        )
        .await
    {
        Ok((channel_id, messages)) => Json(json!({
            "channel": channel_id,
            "messages": messages,
        }))
        .into_response(),
        Err(SlackReadError::Denied(e)) => err_resp(StatusCode::FORBIDDEN, e),
        Err(SlackReadError::Failed(e)) if e.contains("not found") => {
            err_resp(StatusCode::NOT_FOUND, e)
        }
        Err(SlackReadError::Failed(e)) => err_resp(StatusCode::BAD_GATEWAY, e),
    }
}

async fn post_slack_message(
    State(state): State<AppState>,
    auth_ext: Option<Extension<AuthContext>>,
    headers: HeaderMap,
    Query(flag): Query<ApprovalFlagQuery>,
    Json(req): Json<SlackPostReq>,
) -> Response {
    let auth = auth_ext
        .map(|Extension(a)| a)
        .unwrap_or(AuthContext::UiClient);
    let settings = state.db.get_settings().unwrap_or_default();

    let (approved, edited) = if should_require_approval(&auth, &headers, flag.require_approval) {
        let post = match state
            .external
            .prepare_slack_post(&req.channel, &req.text, req.thread_ts.as_deref(), &settings)
            .await
        {
            Ok(post) => post,
            Err(e) => return err_resp(StatusCode::BAD_REQUEST, e),
        };
        let (payload, edited) = match state
            .approval_gate
            .request_approval(
                &state.db,
                &state.events,
                auth_chat_id(&auth),
                "slack",
                "slack.post",
                post.summary.clone(),
                post.payload.clone(),
            )
            .await
        {
            Ok(ApprovalOutcome::Approved { edited, payload }) => (payload, edited),
            Ok(ApprovalOutcome::Rejected { reason }) => {
                return (
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": "Rejected by user", "reason": reason })),
                )
                    .into_response();
            }
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        };
        match state
            .external
            .approved_slack_post(&post, &payload, &settings)
            .await
        {
            Ok(approved) => (approved, edited),
            Err(e) => return err_resp(StatusCode::BAD_REQUEST, e),
        }
    } else {
        let direct = ApprovedSlackPost {
            channel: req.channel,
            shown_text: req.text.clone(),
            text: req.text,
            thread_ts: req.thread_ts,
            redirected_to: None,
            recipient: None,
        };
        (direct, false)
    };

    match state
        .external
        .post_slack_message(
            &approved.channel,
            &approved.text,
            approved.thread_ts.as_deref(),
            &settings,
        )
        .await
    {
        Ok((channel_id, message)) => {
            let mut result = approved.response(edited, &channel_id, &message);
            if let Some(e) = slack_threads::record_sent(
                &state,
                auth_chat_id(&auth).as_deref(),
                approved.recipient,
                &message,
                &approved.shown_text,
                &settings,
            )
            .await
            {
                result["tracking_error"] = json!(e);
            }
            Json(result).into_response()
        }
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn capture_browser_screenshot(
    State(state): State<AppState>,
    auth_ext: Option<Extension<AuthContext>>,
    Json(mut req): Json<BrowserCaptureReq>,
) -> Response {
    if let Some(Extension(AuthContext::AgentSession(info))) = auth_ext {
        let requested = req
            .chat_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(cid) = requested {
            if cid != info.chat_id {
                return err_resp(
                    StatusCode::FORBIDDEN,
                    format!(
                        "Agent session '{}' cannot capture screenshots into different chat '{cid}'",
                        info.chat_id
                    ),
                );
            }
        }
        req.chat_id = Some(info.chat_id);
    }
    match state
        .external
        .capture_browser_screenshot(&state.db, &state.events, req)
        .await
    {
        Ok(shot) => (StatusCode::CREATED, Json(shot)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn install_browser_playwright(State(state): State<AppState>) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    match state.external.install_playwright(&settings).await {
        Ok(status) => Json(status).into_response(),
        Err(e) if e.contains("already in progress") => err_resp(StatusCode::CONFLICT, e),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}


#[derive(Debug, Deserialize)]
struct McpSignInCheckReq {
    #[serde(default)]
    chat_id: Option<String>,
    #[serde(default)]
    project_id: Option<String>,
}

async fn get_mcp_sign_ins(State(state): State<AppState>) -> Response {
    Json(state.mcp_sign_ins.snapshot().await).into_response()
}

async fn check_mcp_sign_ins(
    State(state): State<AppState>,
    Json(req): Json<McpSignInCheckReq>,
) -> Response {
    let settings = state.db.get_settings().unwrap_or_default();
    let chat = req
        .chat_id
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .and_then(|id| state.db.get_chat(id).ok().flatten());
    let project = req
        .project_id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| chat.as_ref().and_then(|c| c.project_id.clone()))
        .and_then(|id| state.db.get_project(&id).ok().flatten());
    let workspace = resolve_request_workspace(chat.as_ref(), project.as_ref(), &settings);
    match state.mcp_sign_ins.check(&workspace, &settings).await {
        Ok(snapshot) => Json(snapshot).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response(),
    }
}

#[derive(Debug, Deserialize)]
struct McpSignInServerReq {
    server: String,
}

async fn start_mcp_sign_in(
    State(state): State<AppState>,
    Json(req): Json<McpSignInServerReq>,
) -> Response {
    match state.mcp_sign_ins.start(&req.server).await {
        Ok(url) => Json(json!({ "url": url })).into_response(),
        Err(e) => (StatusCode::CONFLICT, Json(json!({ "error": e }))).into_response(),
    }
}

async fn skip_mcp_sign_in(
    State(state): State<AppState>,
    Json(req): Json<McpSignInServerReq>,
) -> Response {
    match state.mcp_sign_ins.skip(&req.server).await {
        Ok(()) => Json(state.mcp_sign_ins.snapshot().await).into_response(),
        Err(e) => (StatusCode::CONFLICT, Json(json!({ "error": e }))).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_linear_pane_query_defaults_to_my_issues() {
        let scope = |uri: &'static str| {
            Query::<LinearPaneQuery>::try_from_uri(&axum::http::Uri::from_static(uri))
                .map(|Query(q)| q.assignee)
                .ok()
        };
        assert_eq!(scope("/assigned"), Some(LinearIssueScope::Me));
        assert_eq!(scope("/assigned?assignee=me"), Some(LinearIssueScope::Me));
        assert_eq!(scope("/assigned?assignee=all"), Some(LinearIssueScope::All));
        assert_eq!(scope("/assigned?assignee=everyone"), None);
    }

    #[tokio::test]
    async fn test_linear_error_response_status_and_body() {
        for (code, name, status) in [
            (
                LinearErrorCode::NotConfigured,
                "not_configured",
                StatusCode::BAD_GATEWAY,
            ),
            (LinearErrorCode::Auth, "auth", StatusCode::BAD_GATEWAY),
            (
                LinearErrorCode::RateLimited,
                "rate_limited",
                StatusCode::TOO_MANY_REQUESTS,
            ),
            (
                LinearErrorCode::Upstream,
                "upstream",
                StatusCode::BAD_GATEWAY,
            ),
        ] {
            let response = linear_error_response(LinearError {
                code,
                message: "Human message".into(),
            });
            assert_eq!(response.status(), status);
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
                .await
                .unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&bytes).unwrap(),
                json!({ "error": "Human message", "code": name })
            );
        }
    }
}
