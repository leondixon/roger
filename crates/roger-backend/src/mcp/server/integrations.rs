use crate::coordination::orchestrator::slack_threads;
use crate::integrations::approval_gate::ApprovalOutcome;
use crate::integrations::external::{BrowserCaptureReq, LinearUpdateReq};
use crate::mcp::server::protocol::{
    arg_required_str, arg_str, arg_str_any, arg_str_or_num, arg_str_raw, arg_usize,
    handle_mcp_http, ToolDef, ToolOutput,
};
use crate::app::{AppState, AuthContext};
use axum::{
    body::Bytes,
    extract::{Extension, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};

const SERVER_NAME: &str = "roger-integrations";

pub fn tool_definitions() -> Vec<ToolDef> {
    vec![
        ToolDef::new(
            "linear_list",
            "List Linear issues with optional search query and status filter.",
            json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Optional search query string." },
                    "status": { "type": "string", "description": "Optional workflow status filter (e.g. 'In Progress', 'Todo')." }
                },
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "linear_get",
            "Fetch full details and comments for a single Linear issue by identifier (e.g. ENG-123) or ID.",
            json!({
                "type": "object",
                "properties": {
                    "issue_id": { "type": "string", "description": "Linear issue identifier (e.g. ENG-123) or UUID." }
                },
                "required": ["issue_id"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "linear_comment",
            "Add a comment to a Linear issue. Mutating action: pauses for human approval in Roger UI before executing.",
            json!({
                "type": "object",
                "properties": {
                    "issue_id": { "type": "string", "description": "Linear issue identifier (e.g. ENG-123) or UUID." },
                    "body": { "type": "string", "description": "Markdown comment body to post." }
                },
                "required": ["issue_id", "body"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "linear_update",
            "Update fields on a Linear issue (title, status, priority, description). Mutating action: pauses for human approval in Roger UI before executing.",
            json!({
                "type": "object",
                "properties": {
                    "issue_id": { "type": "string", "description": "Linear issue identifier (e.g. ENG-123) or UUID." },
                    "title": { "type": "string", "description": "New issue title." },
                    "status": { "type": "string", "description": "New workflow state name." },
                    "priority": {
                        "description": "New priority name or number (e.g. 'High', 'Medium', 1..4).",
                        "oneOf": [{ "type": "string" }, { "type": "integer" }]
                    },
                    "description": { "type": "string", "description": "New issue description." }
                },
                "required": ["issue_id"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "slack_channels",
            "List the user's Slack channels, direct messages and group DMs, with their IDs. Direct messages also carry the person's user_id.",
            json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "slack_history",
            "Read recent messages from a Slack conversation or replies in a specific thread. Reading direct messages or group DMs asks the user once per chat.",
            json!({
                "type": "object",
                "properties": {
                    "channel": { "type": "string", "description": "Conversation ID or channel name (e.g. 'C12345' or '#engineering'). Use the ID from slack_channels for direct messages." },
                    "thread_ts": { "type": "string", "description": "Optional parent thread timestamp to fetch thread replies." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200, "description": "Maximum number of messages to return (default: 50)." }
                },
                "required": ["channel"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "slack_post",
            "Post a Slack message as the user, or reply to a thread. Mutating action: pauses for human approval in Roger UI before executing.",
            json!({
                "type": "object",
                "properties": {
                    "channel": { "type": "string", "description": "Channel ID or name, or a DM or user ID." },
                    "text": { "type": "string", "description": "Message text to post. To notify a person, write <@USER_ID> using the user_id on their direct message in slack_channels; a plain @name notifies nobody." },
                    "thread_ts": { "type": "string", "description": "Optional parent thread timestamp to reply to." }
                },
                "required": ["channel", "text"],
                "additionalProperties": false
            }),
        ),
        #[cfg(feature = "desktop")]
        ToolDef::new(
            "workspace_repo_card",
            "Propose a change to which GitHub repositories are in which Roger workspace: add a repo to a workspace, create a new workspace with it, or remove it from one. This only opens a confirmation card. Nothing changes until the user confirms on the card, and they may cancel, so never say the change is done.",
            json!({
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["add", "create", "remove"], "description": "add: put the repo in an existing workspace. create: make a new workspace with it. remove: take it out of a workspace (the local clone is kept)." },
                    "repo": { "type": "string", "description": "GitHub repository as owner/name or a GitHub URL." },
                    "workspace": { "type": "string", "description": "For add and remove: the workspace's id or name (optional, the user can pick on the card). For create: the new workspace's name (required)." }
                },
                "required": ["action", "repo"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "browser_capture",
            "Capture a screenshot of a URL (or ingest a local screenshot file) and attach it to the active chat.",
            json!({
                "type": "object",
                "properties": {
                    "url": { "type": "string", "description": "Target HTTP/HTTPS URL to capture." },
                    "title": { "type": "string", "description": "Optional descriptive title for the screenshot." },
                    "source_path": { "type": "string", "description": "Optional local image file path to ingest instead of launching headless browser." },
                    "chat_id": { "type": "string", "description": "Optional chat ID to attach the screenshot to (defaults to the caller's active chat)." }
                },
                "required": ["url"],
                "additionalProperties": false
            }),
        ),
    ]
}

fn auth_chat_id(auth: &AuthContext) -> Option<String> {
    match auth {
        AuthContext::AgentSession(info) => Some(info.chat_id.clone()),
        AuthContext::UiClient | AuthContext::Device(_) => None,
    }
}

pub async fn handle_integrations_mcp(
    State(state): State<AppState>,
    auth_ext: Option<Extension<AuthContext>>,
    body: Bytes,
) -> Response {
    let Some(Extension(auth)) = auth_ext else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Unauthorized: missing auth context" })),
        )
            .into_response();
    };
    let tools = tool_definitions();
    handle_mcp_http(SERVER_NAME, &tools, body, move |name, args| {
        let state = state.clone();
        let auth = auth.clone();
        async move {
            let args = super::redact_agent_args(&state, &auth, args);
            execute_tool(&state, &auth, &name, args).await
        }
    })
    .await
}

async fn execute_tool(
    state: &AppState,
    auth: &AuthContext,
    name: &str,
    args: Value,
) -> ToolOutput {
    let settings = state.db.get_settings().unwrap_or_default();
    match name {
        "linear_list" => {
            let query = arg_str_any(&args, &["query", "q"]);
            let status = arg_str(&args, "status");
            match state
                .external
                .list_linear_issues(query.as_deref(), status.as_deref(), &settings)
                .await
            {
                Ok(issues) => ToolOutput::ok_json(&json!({ "issues": issues })),
                Err(e) => ToolOutput::err(e),
            }
        }
        "linear_get" => {
            let id = match arg_required_str(&args, &["issue_id", "id"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            match state.external.get_linear_issue(&id, &settings).await {
                Ok(issue) => ToolOutput::ok_json(&json!({ "issue": issue })),
                Err(e) => ToolOutput::err(e),
            }
        }
        "linear_comment" => {
            let id = match arg_required_str(&args, &["issue_id", "id"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let body_text = match arg_str_raw(&args, "body") {
                Some(v) => v,
                None => return ToolOutput::err("Missing required string argument 'body'"),
            };

            // MCP integration writes always pause for human approval via ApprovalGate.
            let payload = json!({
                "issue_id": id,
                "body": body_text,
            });
            let summary = format!("Add comment to Linear issue {id}");
            let (body_to_send, edited) = match state
                .approval_gate
                .request_approval(
                    &state.db,
                    &state.events,
                    auth_chat_id(auth),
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
                        .unwrap_or(&body_text)
                        .to_string();
                    (final_body, edited)
                }
                Ok(ApprovalOutcome::Rejected { reason }) => {
                    let detail = reason.unwrap_or_else(|| "Rejected by user".to_string());
                    return ToolOutput::err(format!("Approval rejected: {detail}"));
                }
                Err(e) => return ToolOutput::err(e),
            };

            match state
                .external
                .add_linear_comment(&id, &body_to_send, &settings)
                .await
            {
                Ok(comment) => ToolOutput::ok_json(&json!({
                    "approved": true,
                    "edited": edited,
                    "issue_id": id,
                    "comment": comment,
                })),
                Err(e) => ToolOutput::err(e),
            }
        }
        "linear_update" => {
            let id = match arg_required_str(&args, &["issue_id", "id"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let req = LinearUpdateReq {
                title: arg_str(&args, "title"),
                status: arg_str(&args, "status"),
                priority: arg_str_or_num(&args, "priority"),
                description: arg_str_raw(&args, "description"),
            };
            if req.title.is_none()
                && req.status.is_none()
                && req.priority.is_none()
                && req.description.is_none()
            {
                return ToolOutput::err(
                    "At least one of 'title', 'status', 'priority', or 'description' must be provided",
                );
            }

            let payload = json!({
                "issue_id": id,
                "title": req.title,
                "status": req.status,
                "priority": req.priority,
                "description": req.description,
            });
            let summary = format!("Update Linear issue {id}");
            let (update_to_apply, edited) = match state
                .approval_gate
                .request_approval(
                    &state.db,
                    &state.events,
                    auth_chat_id(auth),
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
                    let detail = reason.unwrap_or_else(|| "Rejected by user".to_string());
                    return ToolOutput::err(format!("Approval rejected: {detail}"));
                }
                Err(e) => return ToolOutput::err(e),
            };

            match state
                .external
                .update_linear_issue(&id, update_to_apply, &settings)
                .await
            {
                Ok(issue) => ToolOutput::ok_json(&json!({
                    "approved": true,
                    "edited": edited,
                    "issue": issue,
                })),
                Err(e) => ToolOutput::err(e),
            }
        }
        "slack_channels" => match state.external.list_slack_channels(&settings).await {
            Ok(channels) => ToolOutput::ok_json(&json!({ "channels": channels })),
            Err(e) => ToolOutput::err(e),
        },
        "slack_history" => {
            let channel = match arg_required_str(&args, &["channel"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let thread_ts = arg_str(&args, "thread_ts");
            let limit = arg_usize(&args, "limit").unwrap_or(50);
            match state
                .external
                .read_slack_history(
                    &state.db,
                    &state.events,
                    &state.approval_gate,
                    auth_chat_id(auth).as_deref(),
                    &channel,
                    thread_ts.as_deref(),
                    limit,
                    &settings,
                )
                .await
            {
                Ok((channel_id, messages)) => ToolOutput::ok_json(&json!({
                    "channel": channel_id,
                    "messages": messages,
                })),
                Err(e) => ToolOutput::err(e.into_message()),
            }
        }
        "slack_post" => {
            let channel = match arg_required_str(&args, &["channel"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let text = match arg_str_raw(&args, "text") {
                Some(v) => v,
                None => return ToolOutput::err("Missing required string argument 'text'"),
            };
            let thread_ts = arg_str(&args, "thread_ts");

            let post = match state
                .external
                .prepare_slack_post(&channel, &text, thread_ts.as_deref(), &settings)
                .await
            {
                Ok(post) => post,
                Err(e) => return ToolOutput::err(e),
            };
            let (payload, edited) = match state
                .approval_gate
                .request_approval(
                    &state.db,
                    &state.events,
                    auth_chat_id(auth),
                    "slack",
                    "slack.post",
                    post.summary.clone(),
                    post.payload.clone(),
                )
                .await
            {
                Ok(ApprovalOutcome::Approved { edited, payload }) => (payload, edited),
                Ok(ApprovalOutcome::Rejected { reason }) => {
                    let detail = reason.unwrap_or_else(|| "Rejected by user".to_string());
                    return ToolOutput::err(format!("Approval rejected: {detail}"));
                }
                Err(e) => return ToolOutput::err(e),
            };
            let approved = match state
                .external
                .approved_slack_post(&post, &payload, &settings)
                .await
            {
                Ok(approved) => approved,
                Err(e) => return ToolOutput::err(e),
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
                        state,
                        auth_chat_id(auth).as_deref(),
                        approved.recipient,
                        &message,
                        &approved.shown_text,
                        &settings,
                    )
                    .await
                    {
                        result["tracking_error"] = json!(e);
                    }
                    ToolOutput::ok_json(&result)
                }
                Err(e) => ToolOutput::err(e),
            }
        }
        #[cfg(feature = "desktop")]
        "workspace_repo_card" => state.workspace_repo_cards.open_tool(state, auth, &args).await,
        "browser_capture" => {
            let url = match arg_required_str(&args, &["url"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let title = arg_str(&args, "title");
            let source_path = arg_str_any(&args, &["source_path", "file"]);
            let chat_id = match auth {
                AuthContext::AgentSession(info) => {
                    let requested = arg_str(&args, "chat_id");
                    if let Some(ref cid) = requested {
                        if cid != &info.chat_id {
                            return ToolOutput::err(format!(
                                "Forbidden: agent session '{}' cannot capture screenshots into different chat '{cid}'",
                                info.chat_id
                            ));
                        }
                    }
                    Some(info.chat_id.clone())
                }
                AuthContext::UiClient | AuthContext::Device(_) => arg_str(&args, "chat_id"),
            };

            let req = BrowserCaptureReq {
                url,
                title,
                source_path,
                chat_id,
            };
            match state
                .external
                .capture_browser_screenshot(&state.db, &state.events, req)
                .await
            {
                Ok(shot) => ToolOutput::ok_json(&shot),
                Err(e) => ToolOutput::err(e),
            }
        }
        other => ToolOutput::err(format!("Unknown integrations tool '{other}'")),
    }
}
