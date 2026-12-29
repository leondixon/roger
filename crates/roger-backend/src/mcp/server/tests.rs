use crate::runtime::acp_manager::{AcpStreamEvent, AcpTurnRequest};
use crate::runtime::agent_registry::AgentRegistry;
use crate::db::Database;
use crate::mcp::server::{
    acp_entries_for_chat, append_acp_entries, ChatMcpProfile,
};
use crate::models::{ApprovalDecisionReq, ChatMessage, CreateChatReq, CreateProjectReq};
use crate::app::AppState;
use crate::coordination::orchestrator::types::OrchEvent;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};

async fn spawn_mcp_test_server(
    auth_token: &str,
) -> (
    SocketAddr,
    AppState,
    tokio::task::JoinHandle<()>,
    tokio::task::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let db = Database::open_in_memory().unwrap();
    let mut settings = db.get_settings().unwrap();
    settings.linear_api_key = "lin_test_key".into();
    settings.slack_bot_token = "xoxb-test-token".into();
    db.save_settings(&settings).unwrap();
    let agents = AgentRegistry::open_in_temp().unwrap();
    let (ext, stub_handle) =
        crate::integrations::external::test_stub::spawn_external_api_stub().await;
    let mut state = AppState::new(db, agents, addr.port());
    state.external = ext;
    let app = crate::server::build_app(state.clone(), Arc::new(auth_token.to_string()));
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (addr, state, handle, stub_handle)
}

async fn mcp_post(
    client: &reqwest::Client,
    url: &str,
    bearer: Option<&str>,
    body: Value,
) -> reqwest::Response {
    let mut req = client.post(url).json(&body);
    if let Some(tok) = bearer {
        req = req.header("Authorization", format!("Bearer {tok}"));
    }
    req.send().await.unwrap()
}

/// Run the full stateless MCP handshake (`initialize` -> `notifications/initialized`) on an endpoint
/// and assert zero `Mcp-Session-Id` header plus expected server name.
async fn assert_stateless_handshake(
    client: &reqwest::Client,
    url: &str,
    bearer: &str,
    expected_server_name: &str,
) {
    let init_resp = mcp_post(
        client,
        url,
        Some(bearer),
        json!({
            "jsonrpc": "2.0",
            "id": "init-1",
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": { "name": "test-harness", "version": "1.0" }
            }
        }),
    )
    .await;
    assert_eq!(init_resp.status(), 200, "initialize failed on {url}");
    assert!(
        init_resp.headers().get("mcp-session-id").is_none(),
        "stateless server must not emit Mcp-Session-Id on {url}"
    );
    let init_json: Value = init_resp.json().await.unwrap();
    assert_eq!(init_json["id"], "init-1");
    assert_eq!(init_json["result"]["protocolVersion"], "2025-11-25");
    assert_eq!(init_json["result"]["serverInfo"]["name"], expected_server_name);
    assert_eq!(init_json["result"]["capabilities"]["tools"]["listChanged"], false);

    let notif = mcp_post(
        client,
        url,
        Some(bearer),
        json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }),
    )
    .await;
    assert_eq!(notif.status(), 202, "notifications/initialized must return 202 on {url}");
    assert!(notif.text().await.unwrap().is_empty());
}

fn parse_tool_json(resp: &Value) -> Value {
    assert_eq!(
        resp.pointer("/result/isError").and_then(Value::as_bool),
        Some(false),
        "expected isError=false, got: {resp}"
    );
    let text = resp
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .expect("expected text content");
    serde_json::from_str(text).expect("expected valid JSON tool text")
}

fn mock_user_message(id: &str, chat_id: &str, content: &str) -> ChatMessage {
    ChatMessage {
        id: id.into(),
        chat_id: chat_id.into(),
        role: "user".into(),
        content: content.into(),
        model: None,
        thoughts: vec![],
        tool_calls: vec![],
        attachments: vec![],
        context_items: vec![],
        plan: vec![],
        hidden: false,
        created_at: "2026-01-01T00:00:00Z".into(),
    }
}

#[test]
fn test_acp_entry_builders_and_deduplication() {
    assert!(acp_entries_for_chat(0, "clks_x", ChatMcpProfile::Normal).is_empty());

    let normal = acp_entries_for_chat(47821, "clks_1", ChatMcpProfile::Normal);
    assert_eq!(normal.len(), 1);
    assert_eq!(normal[0]["name"], "roger-integrations");
    assert_eq!(normal[0]["type"], "http");
    assert_eq!(normal[0]["url"], "http://127.0.0.1:47821/mcp/integrations");
    assert_eq!(
        normal[0]["headers"],
        json!([{ "name": "Authorization", "value": "Bearer clks_1" }])
    );

    let orch = acp_entries_for_chat(47821, "clks_2", ChatMcpProfile::Orchestrator);
    assert_eq!(orch.len(), 2);
    assert_eq!(orch[0]["name"], "roger-orchestrator");
    assert_eq!(
        orch[0]["url"],
        "http://127.0.0.1:47821/mcp/orchestrator?role=orchestrator"
    );
    assert_eq!(orch[1]["name"], "roger-integrations");

    let task_worker = acp_entries_for_chat(47821, "clks_3", ChatMcpProfile::TaskWorker);
    assert_eq!(task_worker.len(), 2);
    assert_eq!(task_worker[0]["name"], "roger-task-worker");
    assert_eq!(
        task_worker[0]["url"],
        "http://127.0.0.1:47821/mcp/orchestrator?role=task-worker"
    );
    assert_eq!(task_worker[1]["name"], "roger-integrations");

    // Deduplication preserves existing user-defined entry names
    let mut existing = vec![json!({ "type": "http", "name": "roger-integrations", "url": "http://custom" })];
    append_acp_entries(&mut existing, orch);
    assert_eq!(existing.len(), 2);
    assert_eq!(existing[0]["url"], "http://custom");
    assert_eq!(existing[1]["name"], "roger-orchestrator");
}

#[tokio::test]
async fn test_mcp_protocol_stateless_lifecycle_batches_and_errors() {
    let (addr, state, server_handle, stub_handle) = spawn_mcp_test_server("ui-secret").await;
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();
    let tok = state.session_tokens.mint("chat-1", "claude", "/tmp").token;
    let url = format!("{base}/mcp/integrations");

    // 1. Auth checks across both endpoints: missing -> 401, bogus -> 401
    for ep in [
        format!("{base}/mcp/integrations"),
        format!("{base}/mcp/orchestrator?role=task-worker"),
    ] {
        let unauth = mcp_post(&client, &ep, None, json!({"jsonrpc": "2.0", "id": 1, "method": "ping"})).await;
        assert_eq!(unauth.status(), 401, "expected 401 without bearer on {ep}");
        let bogus = mcp_post(&client, &ep, Some("clks_bogus"), json!({"jsonrpc": "2.0", "id": 1, "method": "ping"})).await;
        assert_eq!(bogus.status(), 401, "expected 401 for bogus bearer on {ep}");
    }

    // 2. Invalid role query parameters -> 400 Bad Request
    let bad_orch_role = mcp_post(
        &client,
        &format!("{base}/mcp/orchestrator?role=superuser"),
        Some(&tok),
        json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }),
    )
    .await;
    assert_eq!(bad_orch_role.status(), 400);

    // 3. GET / DELETE with valid AgentSession token -> 405 Method Not Allowed + Allow: POST
    //    (verifies Claude MCP SDK's optional SSE GET probe is NOT rejected with 403)
    let get_resp = client
        .get(&url)
        .header("Authorization", format!("Bearer {tok}"))
        .send()
        .await
        .unwrap();
    assert_eq!(get_resp.status(), 405);
    assert_eq!(
        get_resp.headers().get("allow").and_then(|v| v.to_str().ok()),
        Some("POST")
    );
    let del_resp = client
        .delete(&url)
        .header("Authorization", format!("Bearer {tok}"))
        .send()
        .await
        .unwrap();
    assert_eq!(del_resp.status(), 405);

    // 4. Stateless initialize + notifications/initialized + protocol version fallback
    assert_stateless_handshake(&client, &url, &tok, "roger-integrations").await;
    let fallback_init: Value = mcp_post(
        &client,
        &url,
        Some(&tok),
        json!({
            "jsonrpc": "2.0",
            "id": 99,
            "method": "initialize",
            "params": { "protocolVersion": "1999-01-01" }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(fallback_init["result"]["protocolVersion"], "2025-03-26");

    // 5. ping -> 200 OK {}
    let ping_resp: Value = mcp_post(
        &client,
        &url,
        Some(&tok),
        json!({ "jsonrpc": "2.0", "id": "p1", "method": "ping" }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(ping_resp, json!({ "jsonrpc": "2.0", "id": "p1", "result": {} }));

    // 6. Batch JSON-RPC request: skips notifications, returns array of responses
    let batch_resp: Value = mcp_post(
        &client,
        &url,
        Some(&tok),
        json!([
            { "jsonrpc": "2.0", "id": 10, "method": "ping" },
            { "jsonrpc": "2.0", "method": "notifications/initialized" },
            { "jsonrpc": "2.0", "id": 11, "method": "tools/list" }
        ]),
    )
    .await
    .json()
    .await
    .unwrap();
    let arr = batch_resp.as_array().expect("expected JSON-RPC batch array");
    assert_eq!(arr.len(), 2);
    assert_eq!(arr[0]["id"], 10);
    assert_eq!(arr[1]["id"], 11);
    assert!(arr[1]["result"]["tools"].is_array());

    // Notification-only batch -> 202 Accepted
    let notif_batch = mcp_post(
        &client,
        &url,
        Some(&tok),
        json!([{ "jsonrpc": "2.0", "method": "notifications/cancelled" }]),
    )
    .await;
    assert_eq!(notif_batch.status(), 202);

    // 7. Unknown methods (including `server/discover` probe used by agy & claude-agent-acp) -> -32601
    for method in ["server/discover", "resources/list"] {
        let unknown_method: Value = mcp_post(
            &client,
            &url,
            Some(&tok),
            json!({ "jsonrpc": "2.0", "id": 2, "method": method }),
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(unknown_method["error"]["code"], -32601);
    }

    // 8. Unknown / out-of-scope tool & invalid params -> -32602
    let unknown_tool: Value = mcp_post(
        &client,
        &url,
        Some(&tok),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "task_complete", "arguments": { "summary": "nope" } }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(unknown_tool["error"]["code"], -32602);

    let bad_args: Value = mcp_post(
        &client,
        &url,
        Some(&tok),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "linear_list", "arguments": "not-an-object" }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(bad_args["error"]["code"], -32602);

    // 9. Invalid jsonrpc version -> -32600; malformed JSON -> 400 with -32700
    let bad_ver: Value = mcp_post(
        &client,
        &url,
        Some(&tok),
        json!({ "jsonrpc": "1.0", "id": 5, "method": "ping" }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(bad_ver["error"]["code"], -32600);

    let bad_json_resp = client
        .post(&url)
        .header("Authorization", format!("Bearer {tok}"))
        .header("Content-Type", "application/json")
        .body("{not-json")
        .send()
        .await
        .unwrap();
    assert_eq!(bad_json_resp.status(), 400);
    let bad_json: Value = bad_json_resp.json().await.unwrap();
    assert_eq!(bad_json["error"]["code"], -32700);

    server_handle.abort();
    stub_handle.abort();
}

#[tokio::test]
async fn test_mcp_revoked_token_rejected_even_without_global_auth_token() {
    let (addr, state, server_handle, stub_handle) = spawn_mcp_test_server("").await;
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();
    let tok = state.session_tokens.mint("chat-rev", "claude", "/tmp").token;
    state.session_tokens.revoke_for_chat("chat-rev");

    let resp = mcp_post(
        &client,
        &format!("{base}/mcp/integrations"),
        Some(&tok),
        json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }),
    )
    .await;
    assert_eq!(resp.status(), 401);

    server_handle.abort();
    stub_handle.abort();
}

#[tokio::test]
async fn test_mcp_integrations_tools_and_approval_gate() {
    let (addr, state, server_handle, stub_handle) = spawn_mcp_test_server("").await;
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();
    let chat = state.db.create_chat(CreateChatReq::default()).unwrap();
    let tok = state.session_tokens.mint(&chat.id, "claude", "/tmp").token;
    let url = format!("{base}/mcp/integrations");

    // 1. Handshake + exact 8 tools advertised (no team or grok_bot)
    assert_stateless_handshake(&client, &url, &tok, "roger-integrations").await;
    let list_json: Value = mcp_post(
        &client,
        &url,
        Some(&tok),
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await
    .json()
    .await
    .unwrap();
    let names: HashSet<String> = list_json["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    let expected: HashSet<String> = [
        "linear_list",
        "linear_get",
        "linear_comment",
        "linear_update",
        "slack_channels",
        "slack_history",
        "slack_post",
        "workspace_repo_card",
        "browser_capture",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    assert_eq!(names, expected);

    // 2. Read tools: linear_list, linear_get, slack_channels, slack_history
    let issues_resp: Value = mcp_post(
        &client,
        &url,
        Some(&tok),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "linear_list", "arguments": {} }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    let issues_data = parse_tool_json(&issues_resp);
    let first_id = issues_data["issues"][0]["identifier"]
        .as_str()
        .expect("stub should return at least one linear issue")
        .to_string();

    let get_resp: Value = mcp_post(
        &client,
        &url,
        Some(&tok),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": { "name": "linear_get", "arguments": { "issue_id": first_id } }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(parse_tool_json(&get_resp)["issue"]["identifier"], first_id);

    let ch_resp: Value = mcp_post(
        &client,
        &url,
        Some(&tok),
        json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": { "name": "slack_channels", "arguments": {} }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    let ch_data = parse_tool_json(&ch_resp);
    let ch_id = ch_data["channels"][0]["id"].as_str().unwrap().to_string();

    let hist_resp: Value = mcp_post(
        &client,
        &url,
        Some(&tok),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": { "name": "slack_history", "arguments": { "channel": ch_id, "limit": 10 } }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert!(parse_tool_json(&hist_resp)["messages"].is_array());

    // 3. Mutating linear_comment pauses on ApprovalGate; approving with edited body executes!
    let client_bg = client.clone();
    let url_bg = url.clone();
    let tok_bg = tok.clone();
    let issue_for_comment = first_id.clone();
    let comment_task = tokio::spawn(async move {
        mcp_post(
            &client_bg,
            &url_bg,
            Some(&tok_bg),
            json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "tools/call",
                "params": {
                    "name": "linear_comment",
                    "arguments": { "issue_id": issue_for_comment, "body": "original comment" }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap()
    });

    let pending = loop {
        let list = state.approval_gate.list_pending().await;
        if let Some(item) = list.into_iter().find(|p| p.action == "linear.comment") {
            break item;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    assert_eq!(pending.chat_id.as_deref(), Some(chat.id.as_str()));
    state
        .approval_gate
        .resolve(
            &pending.id,
            ApprovalDecisionReq {
                decision: "approve".into(),
                edited_payload: Some(json!({ "body": "edited by human" })),
                reason: None,
            },
        )
        .await
        .unwrap();

    let comment_resp = comment_task.await.unwrap();
    let comment_data = parse_tool_json(&comment_resp);
    assert_eq!(comment_data["approved"], true);
    assert_eq!(comment_data["edited"], true);
    assert_eq!(comment_data["comment"]["body"], "edited by human");

    // 4. Mutating linear_update pauses on ApprovalGate; approving executes update!
    let empty_update: Value = mcp_post(
        &client,
        &url,
        Some(&tok),
        json!({
            "jsonrpc": "2.0",
            "id": 61,
            "method": "tools/call",
            "params": { "name": "linear_update", "arguments": { "issue_id": first_id } }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(empty_update["result"]["isError"], true);

    let client_upd = client.clone();
    let url_upd = url.clone();
    let tok_upd = tok.clone();
    let issue_for_upd = first_id.clone();
    let update_task = tokio::spawn(async move {
        mcp_post(
            &client_upd,
            &url_upd,
            Some(&tok_upd),
            json!({
                "jsonrpc": "2.0",
                "id": 62,
                "method": "tools/call",
                "params": {
                    "name": "linear_update",
                    "arguments": {
                        "issue_id": issue_for_upd,
                        "title": "Updated Title",
                        "priority": 2
                    }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap()
    });
    let pending_upd = loop {
        let list = state.approval_gate.list_pending().await;
        if let Some(item) = list.into_iter().find(|p| p.action == "linear.update") {
            break item;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    state
        .approval_gate
        .resolve(
            &pending_upd.id,
            ApprovalDecisionReq {
                decision: "approve".into(),
                edited_payload: Some(json!({ "title": "Human Approved Title", "priority": "1" })),
                reason: None,
            },
        )
        .await
        .unwrap();
    let upd_data = parse_tool_json(&update_task.await.unwrap());
    assert_eq!(upd_data["approved"], true);
    assert_eq!(upd_data["edited"], true);
    assert_eq!(upd_data["issue"]["title"], "Human Approved Title");

    // 5. Mutating slack_post: both approve AND reject via ApprovalGate
    let client_ok = client.clone();
    let url_ok = url.clone();
    let tok_ok = tok.clone();
    let ch_ok = ch_id.clone();
    let slack_approve_task = tokio::spawn(async move {
        mcp_post(
            &client_ok,
            &url_ok,
            Some(&tok_ok),
            json!({
                "jsonrpc": "2.0",
                "id": 70,
                "method": "tools/call",
                "params": {
                    "name": "slack_post",
                    "arguments": { "channel": ch_ok, "text": "ship it!" }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap()
    });
    let pending_slack_ok = loop {
        let list = state.approval_gate.list_pending().await;
        if let Some(item) = list.into_iter().find(|p| p.action == "slack.post") {
            break item;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    state
        .approval_gate
        .resolve(
            &pending_slack_ok.id,
            ApprovalDecisionReq {
                decision: "approve".into(),
                edited_payload: None,
                reason: None,
            },
        )
        .await
        .unwrap();
    let slack_ok_data = parse_tool_json(&slack_approve_task.await.unwrap());
    assert_eq!(slack_ok_data["approved"], true);
    assert_eq!(slack_ok_data["edited"], false);
    assert_eq!(slack_ok_data["message"]["text"], "ship it!");

    let client_rej = client.clone();
    let url_rej = url.clone();
    let tok_rej = tok.clone();
    let ch_rej = ch_id.clone();
    let post_task = tokio::spawn(async move {
        mcp_post(
            &client_rej,
            &url_rej,
            Some(&tok_rej),
            json!({
                "jsonrpc": "2.0",
                "id": 71,
                "method": "tools/call",
                "params": {
                    "name": "slack_post",
                    "arguments": { "channel": ch_rej, "text": "hello team" }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap()
    });

    let pending_slack = loop {
        let list = state.approval_gate.list_pending().await;
        if let Some(item) = list.into_iter().find(|p| p.action == "slack.post") {
            break item;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    };
    state
        .approval_gate
        .resolve(
            &pending_slack.id,
            ApprovalDecisionReq {
                decision: "reject".into(),
                edited_payload: None,
                reason: Some("Wrong channel".into()),
            },
        )
        .await
        .unwrap();

    let slack_resp = post_task.await.unwrap();
    assert_eq!(slack_resp["result"]["isError"], true);
    assert!(slack_resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("Wrong channel"));

    // 6. browser_capture attaches to caller's chat (ingesting a temp PNG file)
    let tmp_png = std::env::temp_dir().join(format!("mcp-shot-{}.png", uuid::Uuid::new_v4()));
    let png_bytes: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
        0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
        0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08,
        0xD7, 0x63, 0x68, 0xA0, 0xF8, 0x0F, 0x00, 0x02, 0x08, 0x01, 0x7E, 0x8B, 0x9F, 0x70,
        0x7B, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    std::fs::write(&tmp_png, png_bytes).unwrap();
    let cap_resp: Value = mcp_post(
        &client,
        &url,
        Some(&tok),
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "browser_capture",
                "arguments": {
                    "url": "http://localhost:4000",
                    "title": "MCP Capture",
                    "source_path": tmp_png.to_string_lossy()
                }
            }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    let cap_data = parse_tool_json(&cap_resp);
    assert_eq!(cap_data["chat_id"], chat.id);
    assert_eq!(cap_data["title"], "MCP Capture");
    let _ = std::fs::remove_file(&tmp_png);

    server_handle.abort();
    stub_handle.abort();
}

#[tokio::test]
async fn test_mcp_orchestrator_and_task_worker_scopes_and_lifecycle() {
    let (addr, state, server_handle, stub_handle) = spawn_mcp_test_server("").await;
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();

    let orch_chat = state
        .db
        .create_orchestrator_chat("agy", "gemini-4-neon-high")
        .unwrap();
    let orch_tok = state
        .session_tokens
        .mint(&orch_chat.id, "agy", "/tmp")
        .token;

    let normal_chat = state.db.create_chat(CreateChatReq::default()).unwrap();
    let normal_tok = state
        .session_tokens
        .mint(&normal_chat.id, "claude", "/tmp")
        .token;

    let orch_url = format!("{base}/mcp/orchestrator?role=orchestrator");
    let worker_url = format!("{base}/mcp/orchestrator?role=task-worker");

    let forbidden = mcp_post(
        &client,
        &orch_url,
        Some(&normal_tok),
        json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    )
    .await;
    assert_eq!(forbidden.status(), 403);

    let worker_list_forbidden = mcp_post(
        &client,
        &worker_url,
        Some(&normal_tok),
        json!({ "jsonrpc": "2.0", "id": 10, "method": "tools/list" }),
    )
    .await;
    assert_eq!(worker_list_forbidden.status(), 403);

    let worker_status_forbidden = mcp_post(
        &client,
        &worker_url,
        Some(&normal_tok),
        json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "tools/call",
            "params": { "name": "status_get", "arguments": {} }
        }),
    )
    .await;
    assert_eq!(worker_status_forbidden.status(), 403);

    let early_worker_tok = state
        .session_tokens
        .mint("otask_scope_check", "claude", "/tmp")
        .token;

    // 2. Stateless handshakes + exact orchestrator and task-worker tools
    assert_stateless_handshake(&client, &orch_url, &orch_tok, "roger-orchestrator").await;
    assert_stateless_handshake(&client, &worker_url, &early_worker_tok, "roger-task-worker").await;

    let orch_list: Value = mcp_post(
        &client,
        &orch_url,
        Some(&orch_tok),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    )
    .await
    .json()
    .await
    .unwrap();
    let orch_names: HashSet<String> = orch_list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        orch_names,
        [
            "projects_list",
            "task_spawn",
            "task_spawn_subthreads",
            "task_group",
            "task_promote_worktree",
            "task_list",
            "task_get",
            "task_send",
            "task_decide",
            "task_publish_decision",
            "task_publish_artifact",
            "task_diff",
            "task_read_file",
            "task_stop",
            "task_cancel",
            "task_block",
            "task_unblock",
            "mcp_setup_open",
            "worker_pair_open",
            "terminal_open",
            "vault_request_secret",
            "vault_prepare_drop",
            "vault_capture_drop",
            "models_get",
            "models_update",
            "models_preset_manage",
            "status_get",
        ]
        .into_iter()
        .map(String::from)
        .collect()
    );

    let worker_list: Value = mcp_post(
        &client,
        &worker_url,
        Some(&early_worker_tok),
        json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
    )
    .await
    .json()
    .await
    .unwrap();
    let worker_names: HashSet<String> = worker_list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        worker_names,
        [
            "task_request_decision",
            "task_publish_artifact",
            "task_complete",
            "task_loop_retry",
            "task_block",
            "status_get",
            "task_run_writers",
            "task_spawn_subthreads",
            "task_get_subthread",
            "task_get_source",
            "task_send_subthread",
            "worker_pair_open",
            "terminal_open",
            "vault_request_secret",
            "vault_prepare_drop",
            "vault_capture_drop"
        ]
        .into_iter()
        .map(String::from)
        .collect()
    );

    // Cross-role tool invocation rejected with JSON-RPC -32602
    let worker_calls_orch: Value = mcp_post(
        &client,
        &worker_url,
        Some(&early_worker_tok),
        json!({
            "jsonrpc": "2.0",
            "id": 31,
            "method": "tools/call",
            "params": { "name": "task_spawn", "arguments": { "title": "Nope" } }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(worker_calls_orch["error"]["code"], -32602);

    let orch_calls_worker: Value = mcp_post(
        &client,
        &orch_url,
        Some(&orch_tok),
        json!({
            "jsonrpc": "2.0",
            "id": 32,
            "method": "tools/call",
            "params": { "name": "task_complete", "arguments": { "task_id": "t1" } }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(orch_calls_worker["error"]["code"], -32602);

    // 3. Create project with readable file, list projects, spawn 2 isolated tasks (start=false)
    let ws = std::env::temp_dir().join(format!("roger-mcp-orch-ws-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(ws.join("README.md"), "# Demo Repo\n").unwrap();

    let proj = state
        .db
        .create_project(CreateProjectReq {
            name: "demo-repo".into(),
            path: Some(ws.to_string_lossy().to_string()),
            github: None,
            color: String::new(),
            description: String::new(),
            default_use_worktree: None,
            auto_push_on_merge: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();

    let projs = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": { "name": "projects_list", "arguments": {} }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert_eq!(projs["projects"][0]["id"], proj.id);

    let spawned1 = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "task_spawn",
                    "arguments": {
                        "title": "Spec task",
                        "goal": "Draft architecture spec",
                        "project_id": proj.id,
                        "start": false
                    }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    let task1_id = spawned1["task"]["id"].as_str().unwrap().to_string();
    assert!(task1_id.starts_with("otask_"));
    assert_eq!(spawned1["started"], false);
    assert!(state.db.get_chat(&task1_id).unwrap().is_none());

    let spawned2 = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 50,
                "method": "tools/call",
                "params": {
                    "name": "task_spawn",
                    "arguments": {
                        "title": "Other task",
                        "goal": "Other work",
                        "project_id": proj.id,
                        "start": false
                    }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    let task2_id = spawned2["task"]["id"].as_str().unwrap().to_string();

    let task1_tok = state
        .session_tokens
        .mint(&task1_id, "claude", &ws.to_string_lossy())
        .token;

    let tasks_list_data = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 51,
                "method": "tools/call",
                "params": { "name": "task_list", "arguments": { "project_id": proj.id } }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert_eq!(tasks_list_data["tasks"].as_array().unwrap().len(), 2);

    let task_detail = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 52,
                "method": "tools/call",
                "params": {
                    "name": "task_get",
                    "arguments": { "task_id": task1_id }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert_eq!(task_detail["task"]["title"], "Spec task");

    let diff_data = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 53,
                "method": "tools/call",
                "params": { "name": "task_diff", "arguments": { "task_id": task1_id } }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert!(diff_data.get("available").is_some());

    let read_data = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 54,
                "method": "tools/call",
                "params": {
                    "name": "task_read_file",
                    "arguments": { "task_id": task1_id, "path": "README.md" }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert_eq!(read_data["content"], "# Demo Repo\n");

    let trav_err: Value = mcp_post(
        &client,
        &orch_url,
        Some(&orch_tok),
        json!({
            "jsonrpc": "2.0",
            "id": 55,
            "method": "tools/call",
            "params": {
                "name": "task_read_file",
                "arguments": { "task_id": task1_id, "path": "../etc/passwd" }
            }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(trav_err["result"]["isError"], true);

    let stop_data = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 56,
                "method": "tools/call",
                "params": { "name": "task_stop", "arguments": { "task_id": task1_id } }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert_eq!(stop_data["stopped"], false);

    // 4. Ownership enforcement on roger-task-worker
    let normal_calls_worker = mcp_post(
        &client,
        &worker_url,
        Some(&normal_tok),
        json!({
            "jsonrpc": "2.0",
            "id": 60,
            "method": "tools/call",
            "params": {
                "name": "task_request_decision",
                "arguments": { "task_id": task1_id, "question": "hijack?" }
            }
        }),
    )
    .await;
    assert_eq!(normal_calls_worker.status(), 403);

    let cross_task_err: Value = mcp_post(
        &client,
        &worker_url,
        Some(&task1_tok),
        json!({
            "jsonrpc": "2.0",
            "id": 61,
            "method": "tools/call",
            "params": {
                "name": "task_complete",
                "arguments": { "task_id": task2_id, "summary": "hijack?" }
            }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(cross_task_err["result"]["isError"], true);

    // 5. task1_tok omits task_id -> defaults to task1_id cleanly
    let requested = parse_tool_json(
        &mcp_post(
            &client,
            &worker_url,
            Some(&task1_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 70,
                "method": "tools/call",
                "params": {
                    "name": "task_request_decision",
                    "arguments": {
                        "title": "Storage engine",
                        "question": "Use SQLite or JSON?",
                        "options": [
                            { "id": "sqlite", "label": "SQLite", "recommended": true },
                            { "id": "json", "label": "JSON" }
                        ],
                        "artifacts": [
                            { "kind": "mermaid", "title": "Flow", "content": "flowchart LR; A-->B" }
                        ]
                    }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    let decision_id = requested["decision"]["id"].as_str().unwrap().to_string();
    assert_eq!(requested["decision"]["task_id"], task1_id);
    assert_eq!(requested["artifacts"][0]["kind"], "mermaid");
    assert_eq!(requested["artifacts"][0]["decision_id"], decision_id);

    let decided = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 71,
                "method": "tools/call",
                "params": {
                    "name": "task_decide",
                    "arguments": {
                        "decision_id": decision_id,
                        "option_id": "sqlite",
                        "resume": false
                    }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert_eq!(decided["status"], "resolved");
    assert_eq!(decided["answer"], "SQLite");

    let mut artifact_events = state.orchestrator.subscribe();

    let pub_art = parse_tool_json(
        &mcp_post(
            &client,
            &worker_url,
            Some(&task1_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 72,
                "method": "tools/call",
                "params": {
                    "name": "task_publish_artifact",
                    "arguments": {
                        "kind": "mockup",
                        "title": "UI Mockup",
                        "content": "<div>Mockup</div>"
                    }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert_eq!(pub_art["task_id"], task1_id);
    assert_eq!(pub_art["kind"], "mockup");

    let completed = parse_tool_json(
        &mcp_post(
            &client,
            &worker_url,
            Some(&task1_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 73,
                "method": "tools/call",
                "params": {
                    "name": "task_complete",
                    "arguments": {
                        "summary": "Implemented with SQLite",
                        "artifacts": [{ "kind": "spec", "title": "Final Spec", "content": "# Spec" }]
                    }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert_eq!(completed["task"]["status"], "completed");
    assert_eq!(completed["task"]["latest_summary"], "Implemented with SQLite");
    assert_eq!(completed["artifacts"][0]["kind"], "spec");

    // Orchestrator publishes a decision and cancels task2
    let orch_dec = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 80,
                "method": "tools/call",
                "params": {
                    "name": "task_publish_decision",
                    "arguments": {
                        "task_id": task2_id,
                        "title": "Ship it?",
                        "question": "Approve plan?"
                    }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert_eq!(orch_dec["decision"]["task_id"], task2_id);
    assert_eq!(orch_dec["decision"]["kind"], "decision");

    // Orchestrator publishes a Stacked Plan Card (kind='plan') with discrete questions[]
    let plan_dec = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 801,
                "method": "tools/call",
                "params": {
                    "name": "task_publish_decision",
                    "arguments": {
                        "task_id": task2_id,
                        "kind": "plan",
                        "title": "Plan v2",
                        "summary": "Review plan and settle open choices",
                        "questions": [
                            {
                                "id": "q1",
                                "prompt": "Skip trivial fixes?",
                                "options": [
                                    { "id": "yes", "label": "Skip trivial", "recommended": true },
                                    { "id": "no", "label": "Always plan" }
                                ]
                            }
                        ]
                    }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert_eq!(plan_dec["decision"]["kind"], "plan");
    assert_eq!(plan_dec["decision"]["questions"][0]["id"], "q1");
    assert_eq!(plan_dec["decision"]["questions"][0]["options"].as_array().unwrap().len(), 2);

    let orch_art = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 81,
                "method": "tools/call",
                "params": {
                    "name": "task_publish_artifact",
                    "arguments": {
                        "task_id": task2_id,
                        "kind": "doc",
                        "title": "Checklist",
                        "content": "- Done"
                    }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert_eq!(orch_art["task_id"], task2_id);

    let mut published_by_roger = Vec::new();
    while let Ok(event) = artifact_events.try_recv() {
        if let OrchEvent::ArtifactPublished {
            artifact, by_roger, ..
        } = event
        {
            published_by_roger.push((artifact.title, by_roger));
        }
    }
    assert!(published_by_roger.contains(&("UI Mockup".to_string(), false)));
    assert!(published_by_roger.contains(&("Checklist".to_string(), true)));

    let cancelled = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 82,
                "method": "tools/call",
                "params": { "name": "task_cancel", "arguments": { "task_id": task2_id } }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert_eq!(cancelled["status"], "cancelled");

    let _ = std::fs::remove_dir_all(&ws);
    server_handle.abort();
    stub_handle.abort();
}

#[tokio::test]
async fn test_acp_auto_injection_for_side_question_orchestrator_and_task_worker() {
    let (addr, state, server_handle, stub_handle) = spawn_mcp_test_server("").await;
    let settings = state.db.get_settings().unwrap_or_default();

    let run_echo_turn = |chat_id: String, msg_id: String| {
        let state = state.clone();
        let settings = settings.clone();
        async move {
            let (tx, mut rx) = mpsc::channel::<AcpStreamEvent>(64);
            let (_cancel_tx, cancel_rx) = oneshot::channel::<()>();
            state
                .acp_manager
                .stream_turn(
                    AcpTurnRequest {
                        chat_id: chat_id.clone(),
                        agent_id: "mock".into(),
                        model: Some("mock-default".into()),
                        project: None,
                        workspace_override: None,
                        branch: None,
                        extra_dirs: Vec::new(),
                        history: vec![mock_user_message(&msg_id, &chat_id, "echo-mcp")],
                        context_block: String::new(),
                        settings,
                        attachments_dir: state.db.attachments_dir.clone(),
                        env_overrides: Default::default(),
                    },
                    tx,
                    cancel_rx,
                )
                .await
                .expect("ACP turn should succeed");
            let mut out = String::new();
            while let Some(ev) = rx.recv().await {
                if let AcpStreamEvent::Delta(t) = ev {
                    out.push_str(&t);
                }
            }
            out
        }
    };

    // 1. Side question on a Card -> roger-integrations only, with Authorization Bearer header
    let out_normal = run_echo_turn("dchat_1".into(), "m1".into()).await;
    assert!(
        out_normal.contains("roger-integrations")
            && out_normal.contains(&format!("http://127.0.0.1:{}/mcp/integrations", addr.port()))
            && out_normal.contains("Bearer clks_"),
        "side question missing roger-integrations: {out_normal}"
    );
    assert!(
        !out_normal.contains("roger-orchestrator") && !out_normal.contains("roger-task-worker"),
        "side question should not receive orchestrator/task-worker: {out_normal}"
    );

    // 2. A thread (`otask_*`) always receives roger-task-worker + roger-integrations without any chat row
    let otask_id = format!("otask_{}", uuid::Uuid::new_v4());
    let out_otask = run_echo_turn(otask_id, "m2b".into()).await;
    assert!(
        out_otask.contains("roger-task-worker")
            && out_otask.contains("/mcp/orchestrator?role=task-worker")
            && out_otask.contains("roger-integrations"),
        "otask_* worker missing roger-task-worker + roger-integrations: {out_otask}"
    );
    assert!(
        !out_otask.contains("roger-orchestrator"),
        "otask_* worker must not receive full roger-orchestrator: {out_otask}"
    );

    // 3. Orchestrator chat -> receives roger-orchestrator + roger-integrations
    let orch_chat = state
        .db
        .create_orchestrator_chat("mock", "mock-default")
        .unwrap();
    let out_orch = run_echo_turn(orch_chat.id.clone(), "m3".into()).await;
    assert!(
        out_orch.contains("roger-orchestrator")
            && out_orch.contains("/mcp/orchestrator?role=orchestrator")
            && out_orch.contains("roger-integrations"),
        "orchestrator chat missing roger-orchestrator + roger-integrations: {out_orch}"
    );

    server_handle.abort();
    stub_handle.abort();
}

/// why: this live smoke test needs a local `agy acp`, so it is run explicitly (`cargo test -- --ignored live_smoke`).
/// Verifies a real ACP agent connects to Roger's stateless HTTP `/mcp/integrations` and
/// `/mcp/orchestrator?role=orchestrator` using a minted `ROGER_SESSION_TOKEN` without error.
#[tokio::test]
#[ignore = "requires local `agy` binary on PATH"]
async fn test_live_smoke_agy_acp_connects_to_stateless_http_mcp() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::process::Command;

    let (addr, state, server_handle, stub_handle) = spawn_mcp_test_server("smoke-secret").await;
    let orch_chat = state
        .db
        .create_orchestrator_chat("agy", "gemini-4-neon-high")
        .unwrap();
    let tok = state
        .session_tokens
        .mint(&orch_chat.id, "agy", "/tmp")
        .token;
    let mcp_servers = acp_entries_for_chat(addr.port(), &tok, ChatMcpProfile::Orchestrator);

    let mut child = Command::new("agy")
        .arg("acp")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn `agy acp`");

    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap()).lines();

    async fn send_rpc(stdin: &mut tokio::process::ChildStdin, val: Value) {
        let mut line = serde_json::to_string(&val).unwrap();
        line.push('\n');
        stdin.write_all(line.as_bytes()).await.unwrap();
        stdin.flush().await.unwrap();
    }

    send_rpc(
        &mut stdin,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": { "readTextFile": false, "writeTextFile": false },
                    "terminal": false
                },
                "clientInfo": { "name": "roger-live-smoke", "version": "0.1.0" }
            }
        }),
    )
    .await;

    let mut init_resp = None;
    while let Ok(Some(line)) =
        tokio::time::timeout(std::time::Duration::from_secs(20), stdout.next_line())
            .await
            .expect("initialize timed out")
    {
        if let Ok(v) = serde_json::from_str::<Value>(line.trim()) {
            if v.get("id").and_then(Value::as_u64) == Some(1) && v.get("method").is_none() {
                init_resp = Some(v);
                break;
            }
        }
    }
    let init_resp = init_resp.expect("missing ACP initialize response");
    assert_eq!(
        init_resp
            .pointer("/result/agentCapabilities/mcpCapabilities/http")
            .and_then(Value::as_bool),
        Some(true),
        "agy acp must advertise mcpCapabilities.http = true"
    );

    send_rpc(
        &mut stdin,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session/new",
            "params": {
                "cwd": std::env::current_dir().unwrap().to_string_lossy(),
                "mcpServers": mcp_servers
            }
        }),
    )
    .await;

    let mut session_id = None;
    let mut mcp_error_notices = Vec::new();
    while let Ok(Some(line)) =
        tokio::time::timeout(std::time::Duration::from_secs(30), stdout.next_line())
            .await
            .expect("session/new timed out")
    {
        if let Ok(v) = serde_json::from_str::<Value>(line.trim()) {
            if v.get("method").and_then(Value::as_str) == Some("session/update") {
                if let Some(upd) = v.pointer("/params/update") {
                    if upd.get("sessionUpdate").and_then(Value::as_str) == Some("notice") {
                        mcp_error_notices.push(upd.clone());
                    }
                }
            }
            if v.get("id").and_then(Value::as_u64) == Some(2) && v.get("method").is_none() {
                assert!(v.get("error").is_none(), "session/new returned error: {v}");
                session_id = v
                    .pointer("/result/sessionId")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                break;
            }
        }
    }

    assert!(session_id.is_some(), "expected valid ACP sessionId");
    assert!(
        mcp_error_notices.is_empty(),
        "unexpected MCP error notices from agy acp: {mcp_error_notices:?}"
    );

    let _ = child.kill().await;
    server_handle.abort();
    stub_handle.abort();
}

#[tokio::test]
async fn test_orchestrator_task_spawn_work_type_routing_and_plan_decide_model_switch() {
    let (addr, state, server_handle, stub_handle) = spawn_mcp_test_server("").await;
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();

    state
        .db
        .patch_settings(crate::models::PatchSettingsReq {
            orchestration_easy_agent: Some("agy".into()),
            orchestration_easy_model: Some("gemini-helium-medium".into()),
            orchestration_medium_agent: Some("claude".into()),
            orchestration_medium_model: Some("sonnet-medium".into()),
            orchestration_hard_agent: Some("agy".into()),
            orchestration_hard_model: Some("gemini-4-neon-high".into()),
            orchestration_hardest_agent: Some("claude".into()),
            orchestration_hardest_model: Some("opus-high".into()),
            ..Default::default()
        })
        .unwrap();

    let orch_chat = state
        .db
        .create_orchestrator_chat("agy", "gemini-helium-low")
        .unwrap();
    let orch_url = format!("{base}/mcp/orchestrator?role=orchestrator");
    let orch_tok = state
        .session_tokens
        .mint(&orch_chat.id, "agy", "/tmp")
        .token;

    let default_spawn = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 101,
                "method": "tools/call",
                "params": {
                    "name": "task_spawn",
                    "arguments": {
                        "title": "Stage-1 spec",
                        "use_worktree": false,
                        "start": false
                    }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert_eq!(default_spawn["task"]["agent_id"], "claude");
    assert_eq!(default_spawn["task"]["model"], "sonnet-medium");
    assert_eq!(default_spawn["task"]["routing_slot"], "medium");
    assert_eq!(default_spawn["task"]["work_type"], "bounded_feature");

    let slot_spawn = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 102,
                "method": "tools/call",
                "params": {
                    "name": "task_spawn",
                    "arguments": {
                        "title": "Read-only lookup",
                        "use_worktree": false,
                        "work_type": "lookup",
                        "start": false
                    }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert_eq!(slot_spawn["task"]["agent_id"], "agy");
    assert_eq!(slot_spawn["task"]["model"], "gemini-helium-medium");
    assert_eq!(slot_spawn["task"]["routing_slot"], "easy");
    assert_eq!(slot_spawn["task"]["work_type"], "lookup");

    let spec_spawn = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 1022,
                "method": "tools/call",
                "params": {
                    "name": "task_spawn",
                    "arguments": {
                        "title": "Spec billing webhook architecture",
                        "use_worktree": false,
                        "work_type": "feature_spec",
                        "start": false
                    }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert_eq!(spec_spawn["task"]["agent_id"], "agy");
    assert_eq!(spec_spawn["task"]["model"], "gemini-4-neon-high");
    assert_eq!(spec_spawn["task"]["routing_slot"], "hard");

    let bumped_spawn = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 1023,
                "method": "tools/call",
                "params": {
                    "name": "task_spawn",
                    "arguments": {
                        "title": "One-way door feature",
                        "use_worktree": false,
                        "work_type": "bounded_feature",
                        "one_way_door": true,
                        "start": false
                    }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert_eq!(bumped_spawn["task"]["agent_id"], "agy");
    assert_eq!(bumped_spawn["task"]["model"], "gemini-4-neon-high");
    assert_eq!(bumped_spawn["task"]["base_routing_slot"], "medium");
    assert_eq!(bumped_spawn["task"]["routing_slot"], "hard");
    assert_eq!(bumped_spawn["task"]["slot_escalation_reason"], "one_way_door");

    let override_spawn = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 104,
                "method": "tools/call",
                "params": {
                    "name": "task_spawn",
                    "arguments": {
                        "title": "Explicit override",
                        "use_worktree": false,
                        "work_type": "lookup",
                        "model": "gemini-4-carbon-high",
                        "start": false
                    }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert_eq!(override_spawn["task"]["model"], "gemini-4-carbon-high");

    let bad_wt_resp: Value = mcp_post(
        &client,
        &orch_url,
        Some(&orch_tok),
        json!({
            "jsonrpc": "2.0",
            "id": 105,
            "method": "tools/call",
            "params": {
                "name": "task_spawn",
                "arguments": {
                    "title": "Invalid work type",
                    "work_type": "nonexistent_slug",
                    "start": false
                }
            }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(bad_wt_resp["result"]["isError"], true);

    let main_task_id = default_spawn["task"]["id"].as_str().unwrap().to_string();
    let pub_dec = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 106,
                "method": "tools/call",
                "params": {
                    "name": "task_publish_decision",
                    "arguments": {
                        "task_id": main_task_id,
                        "kind": "plan",
                        "title": "Routing Plan",
                        "question": "Approve plan?"
                    }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    let dec_id = pub_dec["decision"]["id"].as_str().unwrap().to_string();

    let decide_out = parse_tool_json(
        &mcp_post(
            &client,
            &orch_url,
            Some(&orch_tok),
            json!({
                "jsonrpc": "2.0",
                "id": 107,
                "method": "tools/call",
                "params": {
                    "name": "task_decide",
                    "arguments": {
                        "decision_id": dec_id,
                        "answer": "Approved",
                        "action": "approve",
                        "model": "gemini-pro-orchestrator-neon",
                        "resume": false
                    }
                }
            }),
        )
        .await
        .json::<Value>()
        .await
        .unwrap(),
    );
    assert_eq!(decide_out["status"], "resolved");

    let task_after =
        crate::coordination::orchestrator::store::get_task(&state.db, &main_task_id)
            .unwrap()
            .unwrap();
    assert_eq!(task_after.model, "gemini-pro-orchestrator-neon");
    assert_eq!(task_after.agent_id, "agy");

    server_handle.abort();
    stub_handle.abort();
}

#[tokio::test]
async fn test_mcp_handlers_reject_missing_auth_context_without_middleware() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let db = Database::open_in_memory().unwrap();
    let agents = AgentRegistry::open_in_temp().unwrap();
    let state = AppState::new(db, agents, addr.port());
    let app = crate::http::build_router(state);
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let base = format!("http://{addr}");
    let client = reqwest::Client::new();
    for path in [
        "/mcp/orchestrator?role=orchestrator",
        "/mcp/orchestrator?role=task-worker",
        "/mcp/integrations",
    ] {
        let resp = mcp_post(
            &client,
            &format!("{base}{path}"),
            None,
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
        )
        .await;
        assert_eq!(resp.status(), 401, "expected 401 without auth middleware on {path}");
    }

    server_handle.abort();
}

#[tokio::test]
async fn test_mcp_browser_capture_scoped_to_agent_session() {
    let (addr, state, server_handle, stub_handle) = spawn_mcp_test_server("").await;
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();
    let chat_a = state.db.create_chat(CreateChatReq::default()).unwrap();
    let chat_b = state.db.create_chat(CreateChatReq::default()).unwrap();
    let tok_a = state.session_tokens.mint(&chat_a.id, "claude", "/tmp").token;
    let url = format!("{base}/mcp/integrations");

    let tmp_png = std::env::temp_dir().join(format!("mcp-scope-shot-{}.png", uuid::Uuid::new_v4()));
    let png_bytes: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
        0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
        0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08,
        0xD7, 0x63, 0x68, 0xA0, 0xF8, 0x0F, 0x00, 0x02, 0x08, 0x01, 0x7E, 0x8B, 0x9F, 0x70,
        0x7B, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    std::fs::write(&tmp_png, png_bytes).unwrap();

    let wrong_chat_resp: Value = mcp_post(
        &client,
        &url,
        Some(&tok_a),
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "browser_capture",
                "arguments": {
                    "url": "http://localhost:4000",
                    "source_path": tmp_png.to_string_lossy(),
                    "chat_id": chat_b.id
                }
            }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(wrong_chat_resp["result"]["isError"], true);
    let err_text = wrong_chat_resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .to_lowercase();
    assert!(
        err_text.contains("forbidden") && err_text.contains("different chat"),
        "unexpected error text: {err_text}"
    );

    let omitted_resp: Value = mcp_post(
        &client,
        &url,
        Some(&tok_a),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "browser_capture",
                "arguments": {
                    "url": "http://localhost:4000",
                    "source_path": tmp_png.to_string_lossy()
                }
            }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    let omitted_data = parse_tool_json(&omitted_resp);
    assert_eq!(omitted_data["chat_id"], chat_a.id);

    let matching_resp: Value = mcp_post(
        &client,
        &url,
        Some(&tok_a),
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "browser_capture",
                "arguments": {
                    "url": "http://localhost:4000",
                    "source_path": tmp_png.to_string_lossy(),
                    "chat_id": chat_a.id
                }
            }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    let matching_data = parse_tool_json(&matching_resp);
    assert_eq!(matching_data["chat_id"], chat_a.id);

    let _ = std::fs::remove_file(&tmp_png);
    server_handle.abort();
    stub_handle.abort();
}

#[tokio::test]
async fn test_http_browser_capture_rejects_different_chat_for_agent_session() {
    let (addr, state, server_handle, stub_handle) = spawn_mcp_test_server("").await;
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();
    let chat_a = state.db.create_chat(CreateChatReq::default()).unwrap();
    let chat_b = state.db.create_chat(CreateChatReq::default()).unwrap();
    let tok_a = state.session_tokens.mint(&chat_a.id, "claude", "/tmp").token;

    let resp = client
        .post(format!("{base}/api/integrations/browser/capture"))
        .header("Authorization", format!("Bearer {tok_a}"))
        .json(&json!({
            "url": "http://localhost:4000",
            "chat_id": chat_b.id
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 403);

    server_handle.abort();
    stub_handle.abort();
}

#[tokio::test]
async fn test_dev_prepare_reload_auth_and_agent_session_forbidden() {
    let (addr, state, server_handle, stub_handle) = spawn_mcp_test_server("dev-secret").await;
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();
    let chat = state.db.create_chat(CreateChatReq::default()).unwrap();
    let agent_tok = state.session_tokens.mint(&chat.id, "claude", "/tmp").token;

    let header_only = client
        .post(format!("{base}/api/dev/prepare-reload"))
        .header("X-Roger-Auth", "dev-secret")
        .send()
        .await
        .unwrap();
    assert_eq!(header_only.status(), 401);

    let bearer_ok = client
        .post(format!("{base}/api/dev/prepare-reload"))
        .header("Authorization", "Bearer dev-secret")
        .send()
        .await
        .unwrap();
    assert_eq!(bearer_ok.status(), 200);

    let agent_forbidden = client
        .post(format!("{base}/api/dev/prepare-reload"))
        .header("Authorization", format!("Bearer {agent_tok}"))
        .send()
        .await
        .unwrap();
    assert_eq!(agent_forbidden.status(), 403);

    server_handle.abort();
    stub_handle.abort();
}

#[tokio::test]
async fn test_task_run_writers_accepts_routing_slot_and_enforces_allowed_range() {
    let (addr, state, server_handle, stub_handle) = spawn_mcp_test_server("").await;
    let client = reqwest::Client::new();
    let worker_url = format!("http://{addr}/mcp/orchestrator?role=task-worker");

    state
        .db
        .patch_settings(crate::models::PatchSettingsReq {
            orchestration_medium_agent: Some("agy".into()),
            orchestration_medium_model: Some("medium-model".into()),
            orchestration_hard_agent: Some("claude".into()),
            orchestration_hard_model: Some("hard-model".into()),
            ..Default::default()
        })
        .unwrap();

    let parent = crate::coordination::orchestrator::store::create_task(
        &state.db,
        crate::coordination::orchestrator::store::CreateOrchTaskParams {
            title: "Plan-high parent".into(),
            goal: "Delegate slices".into(),
            agent_id: "claude".into(),
            model: "hard-model".into(),
            work_type: Some("swarm_plan".into()),
            routing_slot: Some(roger_protocol::RoutingSlot::Hard),
            base_routing_slot: Some(roger_protocol::RoutingSlot::Hard),
            ..Default::default()
        },
    )
    .unwrap();
    let worker_tok = state
        .session_tokens
        .mint(&parent.id, "claude", "/tmp")
        .token;

    let rejected: Value = mcp_post(
        &client,
        &worker_url,
        Some(&worker_tok),
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "task_run_writers",
                "arguments": {
                    "items": [{
                        "title": "Out of range slice",
                        "prompt": "Try invalid slot",
                        "work_type": "feature_spec",
                        "routing_slot": "easy"
                    }]
                }
            }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(rejected["result"]["isError"], true);
    let err_text = rejected["result"]["content"][0]["text"].as_str().unwrap();
    assert!(err_text.contains("feature_spec"));
    assert!(err_text.contains("medium to hardest"));

    let accepted: Value = mcp_post(
        &client,
        &worker_url,
        Some(&worker_tok),
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "task_run_writers",
                "arguments": {
                    "items": [{
                        "title": "In range slice",
                        "prompt": "Run medium feature_spec slice",
                        "work_type": "feature_spec",
                        "routing_slot": "medium"
                    }]
                }
            }
        }),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_ne!(accepted["result"]["isError"], true);
    let data = parse_tool_json(&accepted);
    let writers = data["writers"].as_array().unwrap();
    assert_eq!(writers.len(), 1);
    assert_eq!(writers[0]["work_type"], "feature_spec");
    assert_eq!(writers[0]["routing_slot"], "medium");
    assert_eq!(writers[0]["model"], "medium-model");

    if let Some(wid) = writers[0]["id"].as_str() {
        state.orchestrator.stop_active_task(wid).await;
    }

    server_handle.abort();
    stub_handle.abort();
}
