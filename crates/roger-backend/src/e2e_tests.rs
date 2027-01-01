use crate::runtime::acp_manager::{AcpStreamEvent, AcpTurnRequest};
use crate::runtime::agent_registry::AgentRegistry;
use crate::server::build_app;
use crate::db::Database;
use crate::models::{
    ActiveStreamSnapshot, AppSettings, AttachedContextItem, ChatMessage, CreateChatReq,
    CreateProjectReq, PermissionDecisionReq,
};
use crate::app::ServerState;
use crate::events::ServerEvent;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};

async fn spawn_test_server(auth_token: &str) -> (SocketAddr, ServerState, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let db = Database::open_in_memory().unwrap();
    let agents = AgentRegistry::open_in_temp().unwrap();
    let state = ServerState::new(db, agents, addr.port());
    let app = build_app(state.clone(), Arc::new(auth_token.to_string()));
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (addr, state, handle)
}

async fn spawn_test_server_with_external_stub(
    auth_token: &str,
) -> (
    SocketAddr,
    ServerState,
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
    let (ext, stub_handle) = crate::integrations::external::test_stub::spawn_external_api_stub().await;
    let mut state = ServerState::new(db, agents, addr.port());
    state.external = ext;
    let app = build_app(state.clone(), Arc::new(auth_token.to_string()));
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (addr, state, handle, stub_handle)
}

async fn mcp_call(
    client: &reqwest::Client,
    url: &str,
    bearer: &str,
    tool: &str,
    arguments: Value,
) -> Value {
    let resp = client
        .post(url)
        .bearer_auth(bearer)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": tool,
                "arguments": arguments
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        200,
        "expected HTTP 200 for MCP call {tool} on {url}"
    );
    resp.json().await.unwrap()
}

async fn mcp_call_ok(
    client: &reqwest::Client,
    url: &str,
    bearer: &str,
    tool: &str,
    arguments: Value,
) -> Value {
    let body = mcp_call(client, url, bearer, tool, arguments).await;
    assert_eq!(
        body.pointer("/result/isError").and_then(Value::as_bool),
        Some(false),
        "expected MCP tool '{tool}' to succeed, got: {body}"
    );
    let text = body
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .expect("expected text content from MCP tool");
    serde_json::from_str(text).expect("expected valid JSON text from MCP tool")
}

fn mock_user_message(id: &str, chat_id: &str, content: &str) -> ChatMessage {
    ChatMessage {
        id: id.into(),
        chat_id: chat_id.into(),
        role: "user".into(),
        content: content.into(),
        model: None,
        attachments: vec![],
        thoughts: vec![],
        tool_calls: vec![],
        plan: vec![],
        context_items: vec![],
        hidden: false,
        created_at: chrono::Utc::now().to_rfc3339(),
    }
}

// ============================================================================
// 1. ACP Lifecycle: streaming thoughts, tool calls, interactive permissions,
//    session reuse, and env credential stripping
// ============================================================================

#[tokio::test]
async fn test_acp_lifecycle_thoughts_tools_permissions_reuse_and_env_stripping() {
    let (_addr, state, server_handle) = spawn_test_server("").await;

    // Ensure raw keys exist in parent env to prove AcpSessionManager strips them
    std::env::set_var("LINEAR_API_KEY", "lin_secret_should_be_stripped");
    std::env::set_var("SLACK_BOT_TOKEN", "xoxb-secret-should-be-stripped");
    std::env::set_var("SLACK_USER_TOKEN", "xoxp-secret-should-be-stripped");
    std::env::set_var("SLACK_APP_TOKEN", "xapp-secret-should-be-stripped");
    std::env::set_var("MOCK_ACP_FAST", "1");

    let cwd = std::env::temp_dir();
    let cwd_str = cwd.to_string_lossy().to_string();
    let settings = AppSettings {
        execution_mode: "Ask every time".into(),
        antigravity_working_dir: cwd_str.clone(),
        ..Default::default()
    };

    let chat_id = "chat-acp-e2e".to_string();

    // Turn 1: envcheck + permission approve (allow_once)
    let (tx1, mut rx1) = mpsc::channel::<AcpStreamEvent>(64);
    let (_cancel_tx1, cancel_rx1) = oneshot::channel::<()>();
    let mgr1 = state.acp_manager.clone();
    let req1 = AcpTurnRequest {
        chat_id: chat_id.clone(),
        agent_id: "mock".into(),
        model: Some("mock-default".into()),
        project: None,
        workspace_override: None,
        branch: None,
        extra_dirs: Vec::new(),
        history: vec![mock_user_message(
            "m1",
            &chat_id,
            "Please run envcheck with permission",
        )],
        context_block: String::new(),
        settings: settings.clone(),
        attachments_dir: state.db.attachments_dir.clone(),
        env_overrides: Default::default(),
    };
    let turn1_handle = tokio::spawn(async move { mgr1.stream_turn(req1, tx1, cancel_rx1).await });

    // Wait for interactive permission request and approve it with allow_once
    let perm_id = loop {
        let pending = state.acp_manager.list_pending_permissions().await;
        if let Some(p) = pending.first() {
            assert_eq!(p.chat_id, chat_id);
            assert_eq!(p.agent_id, "mock");
            assert!(p.options.iter().any(|o| o.option_id == "allow_once"));
            break p.id.clone();
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    };
    state
        .acp_manager
        .resolve_permission(
            &perm_id,
            PermissionDecisionReq {
                outcome: "selected".into(),
                option_id: Some("allow_once".into()),
            },
        )
        .await
        .unwrap();

    let mut deltas1 = String::new();
    let mut thoughts1 = Vec::new();
    let mut tools1 = Vec::new();
    let mut plans1 = Vec::new();
    let mut usages1 = Vec::new();
    while let Some(ev) = rx1.recv().await {
        match ev {
            AcpStreamEvent::Delta(t) => deltas1.push_str(&t),
            AcpStreamEvent::Thought(t) => thoughts1.push(t),
            AcpStreamEvent::ToolCall(tc) => tools1.push(tc),
            AcpStreamEvent::Plan(entries) => plans1.push(entries),
            AcpStreamEvent::Usage(u) => usages1.push(u),
            AcpStreamEvent::Error(e) => panic!("unexpected stream error: {e}"),
        }
    }
    turn1_handle.await.unwrap().unwrap();

    assert!(!thoughts1.is_empty(), "expected agent_thought_chunk events");
    assert!(!plans1.is_empty(), "expected ACP plan updates");
    assert!(!usages1.is_empty(), "expected ACP usage_update events");
    assert!(usages1.last().unwrap().used > 0);
    assert_eq!(usages1.last().unwrap().size, 200_000);
    assert!(
        plans1
            .last()
            .unwrap()
            .iter()
            .all(|e| e.status == "completed"),
        "expected final mock ACP plan entries to be completed"
    );
    assert!(
        tools1.iter().any(|t| t.status == "completed"),
        "expected completed tool calls"
    );
    assert!(
        deltas1.contains("Permission decision: `selected:allow_once`"),
        "expected allow_once decision in output, got: {deltas1}"
    );
    assert!(
        deltas1.contains(
            "Env check: session_token=true, api_url=true, linear_stripped=true, slack_stripped=true"
        ),
        "expected credentials stripped & session token injected, got: {deltas1}"
    );

    let sid_after_turn1 = state
        .acp_manager
        .get_live_session_id(&chat_id, "mock", &cwd_str)
        .await
        .expect("live ACP session should be cached after turn 1");

    // Turn 2: same session reused + permission DENY (reject_once)
    let (tx2, mut rx2) = mpsc::channel::<AcpStreamEvent>(64);
    let (_cancel_tx2, cancel_rx2) = oneshot::channel::<()>();
    let mgr2 = state.acp_manager.clone();
    let req2 = AcpTurnRequest {
        chat_id: chat_id.clone(),
        agent_id: "mock".into(),
        model: Some("mock-default".into()),
        project: None,
        workspace_override: None,
        branch: None,
        extra_dirs: Vec::new(),
        history: vec![
            mock_user_message("m1", &chat_id, "Please run envcheck with permission"),
            mock_user_message("m2", &chat_id, "Please run another permission action"),
        ],
        context_block: String::new(),
        settings: settings.clone(),
        attachments_dir: state.db.attachments_dir.clone(),
        env_overrides: Default::default(),
    };
    let turn2_handle = tokio::spawn(async move { mgr2.stream_turn(req2, tx2, cancel_rx2).await });

    let perm_id2 = loop {
        let pending = state.acp_manager.list_pending_permissions().await;
        if let Some(p) = pending.first() {
            break p.id.clone();
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    };
    state
        .acp_manager
        .resolve_permission(
            &perm_id2,
            PermissionDecisionReq {
                outcome: "selected".into(),
                option_id: Some("reject_once".into()),
            },
        )
        .await
        .unwrap();

    let mut deltas2 = String::new();
    let mut tools2 = Vec::new();
    while let Some(ev) = rx2.recv().await {
        match ev {
            AcpStreamEvent::Delta(t) => deltas2.push_str(&t),
            AcpStreamEvent::ToolCall(tc) => tools2.push(tc),
            AcpStreamEvent::Error(e) => panic!("unexpected stream error: {e}"),
            _ => {}
        }
    }
    turn2_handle.await.unwrap().unwrap();

    assert!(
        deltas2.contains("Permission decision: `selected:reject_once`"),
        "expected reject_once in output, got: {deltas2}"
    );
    assert!(
        tools2.iter().any(|t| t.status == "failed"),
        "denied tool call should report failed status"
    );

    let sid_after_turn2 = state
        .acp_manager
        .get_live_session_id(&chat_id, "mock", &cwd_str)
        .await
        .expect("live ACP session should still be cached");
    assert_eq!(
        sid_after_turn1, sid_after_turn2,
        "ACP sessionId should be reused across turns"
    );

    let evicted = state.acp_manager.evict_chat_sessions(&chat_id).await;
    assert_eq!(evicted, 1);
    server_handle.abort();
}

// ============================================================================
// 2. Thread Handoff & Git Diff
// ============================================================================

// ============================================================================
// 3. Linear / Slack / Browser endpoints + Session Token Least-Privilege 403
// ============================================================================

#[tokio::test]
async fn test_external_integrations_and_session_token_least_privilege() {
    // why: an EMPTY ROGER_AUTH_TOKEN proves AgentSession tokens are STILL
    // strictly enforced and blocked from non-integration endpoints!
    let (addr, state, server_handle, stub_handle) =
        spawn_test_server_with_external_stub("").await;
    let client = reqwest::Client::new();
    let base = format!("http://{addr}");

    // Status endpoint
    let status: Value = client
        .get(format!("{base}/api/integrations/external/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(status["linear"]["configured"], true);
    assert_eq!(status["slack"]["configured"], true);
    assert!(status.get("mock_integrations").is_none());

    // Mint scoped agent session token
    let session_tok = state.session_tokens.mint("chat-sec", "mock", "/tmp");

    // Allowed: Linear list & get
    let issues_resp = client
        .get(format!("{base}/api/integrations/linear/issues?q=ENG-101"))
        .bearer_auth(&session_tok.token)
        .send()
        .await
        .unwrap();
    assert_eq!(issues_resp.status(), 200);
    let issues_val: Value = issues_resp.json().await.unwrap();
    assert!(issues_val.get("mock").is_none());
    assert_eq!(issues_val["issues"][0]["identifier"], "ENG-101");

    // Allowed: Slack channels & history
    let ch_resp = client
        .get(format!("{base}/api/integrations/slack/channels"))
        .bearer_auth(&session_tok.token)
        .send()
        .await
        .unwrap();
    assert_eq!(ch_resp.status(), 200);

    // Allowed: Browser capture (automatically inherits chat_id from AgentSession!)
    let source = std::env::temp_dir().join(format!("e2e-shot-{}.png", uuid::Uuid::new_v4()));
    std::fs::write(&source, b"\x89PNG\r\n\x1a\n").unwrap();
    let cap_resp = client
        .post(format!("{base}/api/integrations/browser/capture"))
        .bearer_auth(&session_tok.token)
        .json(&json!({ "url": "https://example.org", "title": "Example Org", "source_path": source }))
        .send()
        .await
        .unwrap();
    assert_eq!(cap_resp.status(), 201);
    let shot: Value = cap_resp.json().await.unwrap();
    assert_eq!(shot["chat_id"], "chat-sec");
    let shot_filename = shot["filename"].as_str().unwrap().to_string();
    let _ = std::fs::remove_file(&source);

    // Allowed: GET /api/attachments/{filename}
    let att_get = client
        .get(format!("{base}/api/attachments/{shot_filename}"))
        .bearer_auth(&session_tok.token)
        .send()
        .await
        .unwrap();
    assert_eq!(att_get.status(), 200);

    // Allowed (200) for AgentSession under the expanded agent API allowlist:
    for path in [
        "/api/agents",
        "/api/projects",
        "/api/orchestrator",
    ] {
        let resp = client
            .get(format!("{base}{path}"))
            .bearer_auth(&session_tok.token)
            .send()
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            200,
            "AgentSession must be allowed on GET {path}"
        );
    }

    // Forbidden (403) for AgentSession:
    for (method, path) in [
        ("GET", "/api/settings"),
        ("PATCH", "/api/settings"),
        ("GET", "/api/approvals"),
        ("POST", "/api/approvals/appr-1/respond"),
        ("GET", "/api/permissions"),
        ("POST", "/api/permissions/perm-1/respond"),
        ("POST", "/api/agents"),
        ("POST", "/api/projects"),
        ("POST", "/api/chats/some-chat/messages"),
        ("POST", "/api/chats/some-chat/messages/stream"),
        ("POST", "/api/chats/some-chat/stop"),
        ("GET", "/api/chats/some-chat/files/read"),
        ("GET", "/api/chats/some-chat/files/raw"),
        ("POST", "/api/attachments"),
        ("DELETE", &format!("/api/attachments/{shot_filename}")),
    ] {
        let req = match method {
            "GET" => client.get(format!("{base}{path}")),
            "POST" => client.post(format!("{base}{path}")).json(&json!({})),
            "PATCH" => client.patch(format!("{base}{path}")).json(&json!({})),
            "DELETE" => client.delete(format!("{base}{path}")),
            _ => unreachable!(),
        };
        let resp = req.bearer_auth(&session_tok.token).send().await.unwrap();
        assert_eq!(
            resp.status(),
            403,
            "AgentSession must get 403 on {method} {path}"
        );
        let body: Value = resp.json().await.unwrap();
        assert_eq!(
            body["error"],
            format!("Forbidden: agent session tokens cannot access {method} {path}")
        );
    }

    server_handle.abort();
    stub_handle.abort();
}

#[tokio::test]
async fn test_mcp_integrations_disconnect_cancels_pending_approval() {
    let (addr, state, server_handle, stub_handle) =
        spawn_test_server_with_external_stub("").await;
    let client = reqwest::Client::new();
    let url = format!("http://{addr}/mcp/integrations");
    let token = state.session_tokens.mint("chat-mcp-drop", "mock", "/tmp").token;

    let call = tokio::spawn(async move {
        mcp_call(
            &client,
            &url,
            &token,
            "linear_comment",
            json!({ "issue_id": "ENG-101", "body": "Never sent" }),
        )
        .await
    });

    tokio::time::timeout(Duration::from_secs(10), async {
        while state.approval_gate.list_pending().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("approval request");
    call.abort();

    tokio::time::timeout(Duration::from_secs(10), async {
        while !state.approval_gate.list_pending().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("disconnecting should cancel the pending approval");

    server_handle.abort();
    stub_handle.abort();
}

// ============================================================================
// 4. Approval Gate Pause/Resume via Stateless HTTP `/mcp/integrations`
//    (Approve with Edited Payload + Reject)
// ============================================================================

#[tokio::test]
async fn test_mcp_integrations_approval_gate_edit_approve_and_reject() {
    let (addr, state, server_handle, stub_handle) =
        spawn_test_server_with_external_stub("").await;
    let client = reqwest::Client::new();
    let base = format!("http://{addr}");
    let mcp_url = format!("{base}/mcp/integrations");
    let session_tok = state.session_tokens.mint("chat-mcp-appr", "mock", "/tmp");

    // 4a. Call `slack_post` over `/mcp/integrations` -> pauses at approval gate -> UI approves with edited text
    let client1 = client.clone();
    let url1 = mcp_url.clone();
    let tok1 = session_tok.token.clone();
    let call1 = tokio::spawn(async move {
        mcp_call_ok(
            &client1,
            &url1,
            &tok1,
            "slack_post",
            json!({
                "channel": "C01-ENG",
                "text": "Draft from agent"
            }),
        )
        .await
    });

    // Poll UI endpoint GET /api/approvals until pending approval appears
    let appr_id = loop {
        let pending: Vec<Value> = client
            .get(format!("{base}/api/approvals"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if let Some(first) = pending.first() {
            assert_eq!(first["source"], "slack");
            assert_eq!(first["action"], "slack.post");
            assert_eq!(first["chat_id"], "chat-mcp-appr");
            assert_eq!(first["payload"]["text"], "Draft from agent");
            break first["id"].as_str().unwrap().to_string();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };

    // Approve with edited payload
    let approve_resp = client
        .post(format!("{base}/api/approvals/{appr_id}/respond"))
        .json(&json!({
            "decision": "approve",
            "edited_payload": {
                "channel": "C01-ENG",
                "text": "Approved and edited by human!"
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(approve_resp.status(), 200);

    let mcp_json = call1.await.unwrap();
    assert_eq!(mcp_json["approved"], true);
    assert_eq!(mcp_json["edited"], true);
    assert_eq!(mcp_json["message"]["text"], "Approved and edited by human!");

    // Confirm Slack history contains the edited message
    let hist: Value = client
        .get(format!("{base}/api/integrations/slack/channels/C01-ENG/history"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(hist["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["text"] == "Approved and edited by human!"));

    // 4b. Call `linear_comment` over `/mcp/integrations` -> UI rejects -> MCP returns isError=true
    let client2 = client.clone();
    let url2 = mcp_url.clone();
    let tok2 = session_tok.token.clone();
    let call2 = tokio::spawn(async move {
        mcp_call(
            &client2,
            &url2,
            &tok2,
            "linear_comment",
            json!({
                "issue_id": "ENG-101",
                "body": "Premature comment"
            }),
        )
        .await
    });

    let appr_id2 = loop {
        let pending: Vec<Value> = client
            .get(format!("{base}/api/approvals"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if let Some(first) = pending.first() {
            assert_eq!(first["action"], "linear.comment");
            break first["id"].as_str().unwrap().to_string();
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };

    let reject_resp = client
        .post(format!("{base}/api/approvals/{appr_id2}/respond"))
        .json(&json!({
            "decision": "reject",
            "reason": "Wait for CI green"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(reject_resp.status(), 200);

    let resp2 = call2.await.unwrap();
    assert_eq!(
        resp2.pointer("/result/isError").and_then(Value::as_bool),
        Some(true),
        "rejected MCP call must return isError=true, got: {resp2}"
    );
    let err_text = resp2
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .unwrap_or("");
    assert!(
        err_text.contains("Wait for CI green") || err_text.to_lowercase().contains("reject"),
        "MCP error should report rejection, got: {err_text}"
    );

    // Ensure comment was NOT added to ENG-101
    let issue: Value = client
        .get(format!("{base}/api/integrations/linear/issues/ENG-101"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!issue["issue"]["comments"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["body"] == "Premature comment"));

    server_handle.abort();
    stub_handle.abort();
}

// ============================================================================
// 5. Context Pre-Fetch & Injection + Persisted Thoughts/ToolCalls/ContextItems
// ============================================================================

#[tokio::test]
async fn test_stream_chat_with_context_prefetch_and_persistence() {
    std::env::set_var("MOCK_ACP_FAST", "1");
    let (addr, state, server_handle) = spawn_test_server("").await;
    let client = reqwest::Client::new();
    let base = format!("http://{addr}");

    // Set execution_mode="Off" so any permission check triggered by attached ENG-101 text
    // ("permission prompts") exercises the auto-approve path cleanly without blocking.
    let mut settings = state.db.get_settings().unwrap();
    settings.execution_mode = "Off".into();
    state.db.save_settings(&settings).unwrap();

    let chat = state
        .db
        .create_chat(CreateChatReq {
            title: Some("New Chat".into()),
            model: Some("mock-default".into()),
            agent_id: Some("mock".into()),
            project_id: None,
            ..Default::default()
        })
        .unwrap();

    let ctx_item = AttachedContextItem {
        id: "ctx-eng-101".into(),
        kind: "linear".into(),
        ref_id: "ENG-101".into(),
        title: "ENG-101: ACP persistence".into(),
        subtitle: "In Progress".into(),
        url: Some("https://linear.app/roger/issue/ENG-101".into()),
        snippet: "Keep ACP stdio sessions warm".into(),
        metadata: None,
    };

    let resp = client
        .post(format!("{base}/api/chats/{}/messages/stream", chat.id))
        .json(&json!({
            "content": "Summarize the attached issue",
            "agent_id": "mock",
            "context_items": [ctx_item]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let sse_text = resp.text().await.unwrap();

    assert!(sse_text.contains("event: user_message"));
    assert!(sse_text.contains("event: thought"));
    assert!(sse_text.contains("event: tool_call"));
    assert!(sse_text.contains("event: plan"));
    assert!(sse_text.contains("event: delta"));
    assert!(sse_text.contains("event: done"));
    assert!(
        sse_text.contains("Attached context block detected and included"),
        "expected mock ACP to receive <attached_context>, got SSE:\n{sse_text}"
    );

    let msgs = state.db.list_messages(&chat.id).unwrap();
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0].role, "user");
    assert_eq!(msgs[0].context_items.len(), 1);
    assert_eq!(msgs[0].context_items[0].ref_id, "ENG-101");

    assert_eq!(msgs[1].role, "assistant");
    assert!(!msgs[1].thoughts.is_empty());
    assert!(!msgs[1].tool_calls.is_empty());
    assert_eq!(msgs[1].plan.len(), 2);
    assert!(msgs[1].plan.iter().all(|e| e.status == "completed"));
    assert!(msgs[1]
        .content
        .contains("Attached context block detected and included"));

    let _ = state.acp_manager.evict_chat_sessions(&chat.id).await;
    server_handle.abort();
}

#[tokio::test]
async fn test_full_mock_acp_to_mcp_to_approval_gate_loop() {
    std::env::set_var("MOCK_ACP_FAST", "1");
    let (addr, state, server_handle, stub_handle) =
        spawn_test_server_with_external_stub("").await;
    let client = reqwest::Client::new();
    let base = format!("http://{addr}");

    // Set execution_mode="Off" so any permission check exercises the auto-approve path cleanly without blocking.
    let mut settings = state.db.get_settings().unwrap();
    settings.execution_mode = "Off".into();
    state.db.save_settings(&settings).unwrap();

    let chat = state
        .db
        .create_chat(CreateChatReq {
            title: Some("Full MCP Approval Loop".into()),
            model: Some("mock-default".into()),
            agent_id: Some("mock".into()),
            project_id: None,
            ..Default::default()
        })
        .unwrap();

    // Launch streaming chat turn where mock ACP calls injected `roger-integrations` MCP tool `slack_post`
    let base_for_stream = base.clone();
    let chat_id_for_stream = chat.id.clone();
    let client_for_stream = client.clone();
    let stream_handle = tokio::spawn(async move {
        let resp = client_for_stream
            .post(format!(
                "{base_for_stream}/api/chats/{chat_id_for_stream}/messages/stream"
            ))
            .json(&json!({
                "content": "mcp: roger-integrations slack_post {\"channel\":\"C01-ENG\",\"text\":\"Hello from mock ACP via MCP\"}",
                "agent_id": "mock"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        resp.text().await.unwrap()
    });

    let appr_id = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let pending: Vec<Value> = client
                .get(format!("{base}/api/approvals"))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(found) = pending
                .iter()
                .find(|a| a["chat_id"] == chat.id && a["action"] == "slack.post")
            {
                return found["id"].as_str().unwrap().to_string();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("Timed out waiting for approval request from mock ACP -> /mcp/integrations");

    // Approve with edited text from the UI
    let approve_resp = client
        .post(format!("{base}/api/approvals/{appr_id}/respond"))
        .json(&json!({
            "decision": "approve",
            "edited_payload": {
                "channel": "C01-ENG",
                "text": "Hello from mock ACP (human approved)"
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(approve_resp.status(), 200);

    let sse_text = tokio::time::timeout(Duration::from_secs(15), stream_handle)
        .await
        .expect("Timed out waiting for SSE turn to complete")
        .unwrap();
    assert!(sse_text.contains("event: done"));
    assert!(
        sse_text.contains("Hello from mock ACP (human approved)"),
        "expected approved MCP output in assistant response, got:\n{sse_text}"
    );

    // Verify Slack history persisted the approved message
    let hist: Value = client
        .get(format!("{base}/api/integrations/slack/channels/C01-ENG/history"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(hist["messages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["text"] == "Hello from mock ACP (human approved)"));

    let _ = state.acp_manager.evict_chat_sessions(&chat.id).await;
    server_handle.abort();
    stub_handle.abort();
}

// ============================================================================
// 7. Regression test: Multi-turn reused ACP session does not resend prior
//    assistant reply (which would spuriously re-trigger permissions on turn 2)
// ============================================================================

#[tokio::test]
async fn test_multiturn_reused_acp_session_skips_prior_assistant_reply() {
    std::env::set_var("MOCK_ACP_FAST", "1");
    let (addr, state, server_handle, stub_handle) =
        spawn_test_server_with_external_stub("").await;
    let client = reqwest::Client::new();
    let base = format!("http://{addr}");

    // Ensure execution_mode is "Ask every time" so a spurious permission would block!
    let mut settings = state.db.get_settings().unwrap();
    settings.execution_mode = "Ask every time".into();
    state.db.save_settings(&settings).unwrap();

    let chat = state
        .db
        .create_chat(CreateChatReq {
            title: Some("Multi-turn regression".into()),
            model: Some("mock-default".into()),
            agent_id: Some("mock".into()),
            project_id: None,
            ..Default::default()
        })
        .unwrap();

    // Turn 1: triggers permission prompt -> approve once -> assistant message saved with "Permission decision"
    let base1 = base.clone();
    let cid1 = chat.id.clone();
    let cli1 = client.clone();
    let t1_handle = tokio::spawn(async move {
        let resp = cli1
            .post(format!("{base1}/api/chats/{cid1}/messages/stream"))
            .json(&json!({
                "content": "Please run permission check",
                "agent_id": "mock"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        resp.text().await.unwrap()
    });

    let perm_id = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let pending: Vec<Value> = client
                .get(format!("{base}/api/permissions"))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(p) = pending.iter().find(|p| p["chat_id"] == chat.id) {
                return p["id"].as_str().unwrap().to_string();
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .expect("Turn 1 should request permission");

    client
        .post(format!("{base}/api/permissions/{perm_id}/respond"))
        .json(&json!({ "outcome": "selected", "option_id": "allow_once" }))
        .send()
        .await
        .unwrap();

    let sse1 = tokio::time::timeout(Duration::from_secs(10), t1_handle)
        .await
        .unwrap()
        .unwrap();
    assert!(sse1.contains("Permission decision: `selected:allow_once`"));

    // Turn 2 on SAME reused session: MCP slack_post (does NOT contain "permission")
    // Must NOT trigger a spurious ACP permission request, only the Slack approval gate!
    let base2 = base.clone();
    let cid2 = chat.id.clone();
    let cli2 = client.clone();
    let t2_handle = tokio::spawn(async move {
        let resp = cli2
            .post(format!("{base2}/api/chats/{cid2}/messages/stream"))
            .json(&json!({
                "content": "mcp: roger-integrations slack_post {\"channel\":\"C01-ENG\",\"text\":\"Turn 2 clean\"}",
                "agent_id": "mock"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        resp.text().await.unwrap()
    });

    let appr_id = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let perms: Vec<Value> = client
                .get(format!("{base}/api/permissions"))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert!(
                perms.is_empty(),
                "Turn 2 must NOT trigger spurious permission request, got: {perms:?}"
            );

            let pending: Vec<Value> = client
                .get(format!("{base}/api/approvals"))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(a) = pending
                .iter()
                .find(|a| a["chat_id"] == chat.id && a["action"] == "slack.post")
            {
                return a["id"].as_str().unwrap().to_string();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("Turn 2 should reach Slack approval gate without hanging on permission");

    client
        .post(format!("{base}/api/approvals/{appr_id}/respond"))
        .json(&json!({ "decision": "approve" }))
        .send()
        .await
        .unwrap();

    let sse2 = tokio::time::timeout(Duration::from_secs(10), t2_handle)
        .await
        .unwrap()
        .unwrap();
    assert!(sse2.contains("event: done"));
    assert!(sse2.contains("Turn 2 clean"));
    assert!(
        !sse2.contains("Permission decision"),
        "Turn 2 must not contain spurious permission decision: {sse2}"
    );

    let _ = state.acp_manager.evict_chat_sessions(&chat.id).await;
    server_handle.abort();
    stub_handle.abort();
}

#[tokio::test]
async fn test_raw_attachment_upload_and_auth() {
    let ui_token = "test-ui-secret-token";
    let (addr, state, server_handle) = spawn_test_server(ui_token).await;
    let client = reqwest::Client::new();
    let base = format!("http://{addr}");

    let payload: Vec<u8> = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];

    // Upload raw binary bytes with UI bearer token
    let upload_resp = client
        .post(format!(
            "{base}/api/attachments/raw?name=fast%20shot.png&mime=image%2Fpng"
        ))
        .bearer_auth(ui_token)
        .header("Content-Type", "application/octet-stream")
        .body(payload.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(upload_resp.status(), 201);

    let att: Value = upload_resp.json().await.unwrap();
    assert_eq!(att["original_name"], "fast shot.png");
    assert_eq!(att["mime"], "image/png");
    assert_eq!(att["is_image"], true);
    assert_eq!(att["size"], payload.len() as u64);
    let filename = att["filename"].as_str().unwrap();
    assert!(filename.ends_with(".png"));

    // Fetch uploaded attachment and verify exact raw bytes
    let get_resp = client
        .get(format!("{base}/api/attachments/{filename}"))
        .bearer_auth(ui_token)
        .send()
        .await
        .unwrap();
    assert_eq!(get_resp.status(), 200);
    let downloaded = get_resp.bytes().await.unwrap();
    assert_eq!(downloaded.as_ref(), payload.as_slice());

    // AgentSession token must be rejected with 403 Forbidden
    let session_tok = state.session_tokens.mint("chat-att-raw", "mock", "/tmp");
    let forbidden_resp = client
        .post(format!(
            "{base}/api/attachments/raw?name=blocked.png&mime=image%2Fpng"
        ))
        .bearer_auth(&session_tok.token)
        .header("Content-Type", "application/octet-stream")
        .body(payload)
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden_resp.status(), 403);

    server_handle.abort();
}

// ============================================================================
// 9. Per-subscription permission mode: ACP Turbo (bypass) auto-allows,
//    switching back to default resumes interactive permission prompts
// ============================================================================

#[tokio::test]
async fn test_acp_permission_mode_bypass_and_toggle_back_to_default() {
    std::env::set_var("MOCK_ACP_FAST", "1");
    let (addr, state, server_handle) = spawn_test_server("").await;
    let client = reqwest::Client::new();
    let base = format!("http://{addr}");

    // Enable Turbo (bypass) for ACP agents via PATCH /api/settings
    let patch_resp = client
        .patch(format!("{base}/api/settings"))
        .json(&json!({
            "execution_mode": "Ask every time",
            "acp_permission_mode": "turbo"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(patch_resp.status(), 200);
    let patched: Value = patch_resp.json().await.unwrap();
    assert_eq!(patched["acp_permission_mode"], "bypass");

    let chat = state
        .db
        .create_chat(CreateChatReq {
            title: Some("Permission mode toggle".into()),
            model: Some("mock-default".into()),
            agent_id: Some("mock".into()),
            project_id: None,
            ..Default::default()
        })
        .unwrap();

    // Turn 1 in Turbo (bypass): should auto-approve without waiting on /api/permissions
    let sse1 = tokio::time::timeout(Duration::from_secs(10), async {
        let resp = client
            .post(format!("{base}/api/chats/{}/messages/stream", chat.id))
            .json(&json!({
                "content": "Please run permission check in turbo mode",
                "agent_id": "mock"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        resp.text().await.unwrap()
    })
    .await
    .expect("Turn 1 in bypass mode should auto-allow without prompting");
    assert!(sse1.contains("Permission decision: `selected:allow_once`"));

    // Switch back to Default via PATCH /api/settings on the same live chat
    let patch_back = client
        .patch(format!("{base}/api/settings"))
        .json(&json!({ "acp_permission_mode": "default" }))
        .send()
        .await
        .unwrap();
    assert_eq!(patch_back.status(), 200);

    // Turn 2 in Default: must prompt interactively again
    let base2 = base.clone();
    let cid2 = chat.id.clone();
    let cli2 = client.clone();
    let t2_handle = tokio::spawn(async move {
        let resp = cli2
            .post(format!("{base2}/api/chats/{cid2}/messages/stream"))
            .json(&json!({
                "content": "Please run permission check in default mode",
                "agent_id": "mock"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        resp.text().await.unwrap()
    });

    let perm_id = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let pending: Vec<Value> = client
                .get(format!("{base}/api/permissions"))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(p) = pending.iter().find(|p| p["chat_id"] == chat.id) {
                return p["id"].as_str().unwrap().to_string();
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .expect("Turn 2 in default mode should trigger an interactive permission request");

    client
        .post(format!("{base}/api/permissions/{perm_id}/respond"))
        .json(&json!({ "outcome": "selected", "option_id": "allow_once" }))
        .send()
        .await
        .unwrap();

    let sse2 = tokio::time::timeout(Duration::from_secs(10), t2_handle)
        .await
        .unwrap()
        .unwrap();
    assert!(sse2.contains("Permission decision: `selected:allow_once`"));

    let _ = state.acp_manager.evict_chat_sessions(&chat.id).await;
    server_handle.abort();
}

#[tokio::test]
async fn test_active_stream_survives_sse_disconnect_and_resumes_from_snapshot() {
    std::env::set_var("MOCK_ACP_FAST", "1");
    let (addr, state, server_handle) = spawn_test_server("").await;
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();

    let chat = state
        .db
        .create_chat(CreateChatReq {
            title: Some("Resume Test".into()),
            model: Some("mock-default".into()),
            agent_id: Some("mock".into()),
            project_id: None,
            ..Default::default()
        })
        .unwrap();

    // Start SSE stream (triggers interactive permission request in default mode)
    let sse_base = base.clone();
    let sse_cid = chat.id.clone();
    let sse_client = client.clone();
    let sse_handle = tokio::spawn(async move {
        let resp = sse_client
            .post(format!("{sse_base}/api/chats/{sse_cid}/messages/stream"))
            .json(&json!({
                "content": "Please run permission check so we can refresh mid-stream",
                "agent_id": "mock"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let _ = resp.text().await;
    });

    // Wait until the stream is actively running and paused on permission
    let perm_id = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let pending: Vec<Value> = client
                .get(format!("{base}/api/permissions"))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(p) = pending.iter().find(|p| p["chat_id"] == chat.id) {
                return p["id"].as_str().unwrap().to_string();
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .expect("expected permission request while stream is active");

    // Simulate a browser refresh by aborting the SSE HTTP request mid-stream
    sse_handle.abort();
    tokio::time::sleep(Duration::from_millis(50)).await;

    // GET /api/streams must STILL show the running session with accumulated state
    let active: Vec<ActiveStreamSnapshot> = client
        .get(format!("{base}/api/streams"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let snap = active
        .iter()
        .find(|s| s.chat_id == chat.id)
        .expect("expected active stream snapshot to survive SSE disconnect");
    assert!(snap.started_at_ms > 0);
    assert!(
        !snap.thoughts.is_empty() || !snap.tool_calls.is_empty() || !snap.plan.is_empty(),
        "expected snapshot to include pre-refresh stream state"
    );

    // Simulate WS reconnect: linearized snapshot + subscribe under active_streams lock
    let (mut rx, ws_snap) = {
        let map = state.active_streams.lock().await;
        let rx = state.events.subscribe();
        let snap = map.get(&chat.id).map(|e| e.snapshot.clone()).unwrap();
        (rx, snap)
    };

    // Approve the pending permission from the refreshed client
    let approve_resp = client
        .post(format!("{base}/api/permissions/{perm_id}/respond"))
        .json(&json!({ "outcome": "selected", "option_id": "allow_once" }))
        .send()
        .await
        .unwrap();
    assert_eq!(approve_resp.status(), 200);

    // Collect remaining WS deltas until ChatDone
    let mut combined_content = ws_snap.content.clone();
    let done_msg = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            match rx.recv().await {
                Ok(ServerEvent::ChatDelta { chat_id, text }) if chat_id == chat.id => {
                    combined_content.push_str(&text);
                }
                Ok(ServerEvent::ChatDone { chat_id, message }) if chat_id == chat.id => {
                    break message;
                }
                Ok(ServerEvent::ChatError { chat_id, error }) if chat_id == chat.id => {
                    panic!("unexpected chat error after refresh: {error}");
                }
                Ok(_) => {}
                Err(e) => panic!("event hub error: {e}"),
            }
        }
    })
    .await
    .expect("expected ChatDone on reconnected WS")
    .expect("expected saved assistant message in ChatDone");

    assert!(
        done_msg
            .content
            .contains("Permission decision: `selected:allow_once`"),
        "unexpected final content: {}",
        done_msg.content
    );
    assert_eq!(
        combined_content.trim_end(),
        done_msg.content,
        "snapshot + live WS deltas should exactly match persisted assistant message without duplicates or gaps"
    );

    // Once completed, GET /api/streams must be empty and DB must contain the message
    let remaining: Vec<ActiveStreamSnapshot> = client
        .get(format!("{base}/api/streams"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        !remaining.iter().any(|s| s.chat_id == chat.id),
        "expected stream to be removed from /api/streams after completion"
    );

    let msgs: Vec<ChatMessage> = client
        .get(format!("{base}/api/chats/{}/messages", chat.id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(msgs.iter().any(|m| m.id == done_msg.id));

    let _ = state.acp_manager.evict_chat_sessions(&chat.id).await;
    server_handle.abort();
}

#[tokio::test]
async fn test_acp_skills_endpoint_returns_available_commands() {
    let (addr, _state, server_handle) = spawn_test_server("").await;
    let client = reqwest::Client::new();
    let base = format!("http://{addr}");

    let resp = client
        .get(format!("{base}/api/skills?agent_id=mock"))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.unwrap();
    let skills = body["skills"].as_array().expect("skills array");
    let names: Vec<&str> = skills
        .iter()
        .filter_map(|s| s["name"].as_str())
        .collect();
    assert_eq!(names, vec!["plan", "review"]);
    assert_eq!(skills[0]["source"], "acp");
    assert_eq!(skills[1]["argument_hint"], "[branch]");

    server_handle.abort();
}

#[tokio::test]
async fn test_context_window_usage_streams_and_persists() {
    let (addr, state, server_handle) = spawn_test_server("").await;
    let client = reqwest::Client::new();
    let base = format!("http://{addr}");

    let chat = state
        .db
        .create_chat(CreateChatReq {
            agent_id: Some("mock".into()),
            model: Some("mock-default".into()),
            ..Default::default()
        })
        .unwrap();
    assert!(chat.context_usage.is_none());

    let sse_resp = client
        .post(format!("{base}/api/chats/{}/messages/stream", chat.id))
        .json(&json!({
            "content": "Summarize repository status",
            "agent_id": "mock",
            "model": "mock-default"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status(), 200);
    let sse_body = sse_resp.text().await.unwrap();
    assert!(
        sse_body.contains("event: usage"),
        "expected SSE usage event in stream body, got: {sse_body}"
    );

    // Persisted on the chat record
    let fetched = state.db.get_chat(&chat.id).unwrap().unwrap();
    let usage = fetched
        .context_usage
        .expect("expected context_usage persisted on chat");
    assert!(usage.used > 0);
    assert_eq!(usage.size, 200_000);
    assert_eq!(usage.source, "acp");
    assert!(usage.input_tokens.unwrap_or(0) > 0);
    assert!(usage.output_tokens.unwrap_or(0) > 0);

    let _ = state.acp_manager.evict_chat_sessions(&chat.id).await;
    server_handle.abort();
}

#[tokio::test]
async fn test_acp_session_persists_and_resumes_across_manager_restart() {
    let (_addr, state, server_handle) = spawn_test_server("").await;
    std::env::set_var("MOCK_ACP_FAST", "1");

    let cwd = std::env::temp_dir();
    let cwd_str = cwd.to_string_lossy().to_string();
    let settings = AppSettings {
        execution_mode: "Off".into(),
        antigravity_working_dir: cwd_str.clone(),
        ..Default::default()
    };

    let chat_id = "chat-acp-persist-test".to_string();

    // Turn 1 on the initial AcpSessionManager
    let (tx1, mut rx1) = mpsc::channel::<AcpStreamEvent>(64);
    let (_cancel_tx1, cancel_rx1) = oneshot::channel::<()>();
    let req1 = AcpTurnRequest {
        chat_id: chat_id.clone(),
        agent_id: "mock".into(),
        model: Some("mock-default".into()),
        project: None,
        workspace_override: None,
        branch: None,
        extra_dirs: Vec::new(),
        history: vec![mock_user_message("m1", &chat_id, "FIRST_UNIQUE_TOKEN_111")],
        context_block: String::new(),
        settings: settings.clone(),
        attachments_dir: state.db.attachments_dir.clone(),
        env_overrides: Default::default(),
    };
    state
        .acp_manager
        .stream_turn(req1, tx1, cancel_rx1)
        .await
        .expect("turn 1 should succeed");
    let mut out1 = String::new();
    while let Some(ev) = rx1.recv().await {
        if let AcpStreamEvent::Delta(t) = ev {
            out1.push_str(&t);
        }
    }
    assert!(out1.contains("FIRST_UNIQUE_TOKEN_111"));

    let sid1 = state
        .acp_manager
        .get_live_session_id(&chat_id, "mock", &cwd_str)
        .await
        .expect("turn 1 live session should exist");

    let persisted = state
        .db
        .get_acp_session(&chat_id, "mock", &cwd_str)
        .unwrap()
        .expect("session should be persisted to SQLite after turn 1");
    assert_eq!(persisted.session_id, sid1);
    assert!(persisted.sent_message_ids.contains(&"m1".to_string()));
    assert_eq!(persisted.last_context_size, Some(200_000));

    // Simulate a backend restart / refresh: brand-new AcpSessionManager sharing the same DB
    let restarted_mgr = crate::runtime::acp_manager::AcpSessionManager::new(
        state.db.clone(),
        state.agents.clone(),
        Arc::new(state.mcp.clone()),
        crate::runtime::acp_manager::SessionTokenStore::new(),
        Arc::new(crate::events::EventHub::new()),
        state.port,
    );

    // Turn 2 on restarted manager should resume sid1 and send ONLY m2 (not re-send m1)
    let (tx2, mut rx2) = mpsc::channel::<AcpStreamEvent>(64);
    let (_cancel_tx2, cancel_rx2) = oneshot::channel::<()>();
    let req2 = AcpTurnRequest {
        chat_id: chat_id.clone(),
        agent_id: "mock".into(),
        model: Some("mock-default".into()),
        project: None,
        workspace_override: None,
        branch: None,
        extra_dirs: Vec::new(),
        history: vec![
            mock_user_message("m1", &chat_id, "FIRST_UNIQUE_TOKEN_111"),
            mock_user_message("m2", &chat_id, "promptcheck SECOND_UNIQUE_TOKEN_222"),
        ],
        context_block: String::new(),
        settings: settings.clone(),
        attachments_dir: state.db.attachments_dir.clone(),
        env_overrides: Default::default(),
    };
    restarted_mgr
        .stream_turn(req2, tx2, cancel_rx2)
        .await
        .expect("turn 2 on restarted manager should succeed");
    let mut out2 = String::new();
    while let Some(ev) = rx2.recv().await {
        if let AcpStreamEvent::Delta(t) = ev {
            out2.push_str(&t);
        }
    }
    let sid2 = restarted_mgr
        .get_live_session_id(&chat_id, "mock", &cwd_str)
        .await
        .expect("restarted manager should have live resumed session");
    assert_eq!(
        sid1, sid2,
        "restarted manager should resume the persisted ACP sessionId"
    );
    assert!(
        out2.contains("SECOND_UNIQUE_TOKEN_222"),
        "turn 2 should include new message"
    );
    assert!(
        !out2.contains("FIRST_UNIQUE_TOKEN_111"),
        "resumed session should NOT re-send already-sent message m1 (keeps prompt cache), got: {out2}"
    );

    // Expired persisted session should gracefully fall back to session/new with full history
    let expired = crate::db::PersistedAcpSession {
        chat_id: chat_id.clone(),
        agent_id: "mock".into(),
        cwd: cwd_str.clone(),
        session_id: "expired-sess-999".into(),
        sent_message_ids: vec!["m1".into(), "m2".into()],
        model: "mock-default".into(),
        last_context_size: Some(200_000),
    };
    state.db.upsert_acp_session(&expired).unwrap();

    let restarted_mgr2 = crate::runtime::acp_manager::AcpSessionManager::new(
        state.db.clone(),
        state.agents.clone(),
        Arc::new(state.mcp.clone()),
        crate::runtime::acp_manager::SessionTokenStore::new(),
        Arc::new(crate::events::EventHub::new()),
        state.port,
    );
    let (tx3, mut rx3) = mpsc::channel::<AcpStreamEvent>(64);
    let (_cancel_tx3, cancel_rx3) = oneshot::channel::<()>();
    let req3 = AcpTurnRequest {
        chat_id: chat_id.clone(),
        agent_id: "mock".into(),
        model: Some("mock-default".into()),
        project: None,
        workspace_override: None,
        branch: None,
        extra_dirs: Vec::new(),
        history: vec![
            mock_user_message("m1", &chat_id, "FIRST_UNIQUE_TOKEN_111"),
            mock_user_message("m3", &chat_id, "promptcheck THIRD_UNIQUE_TOKEN_333"),
        ],
        context_block: String::new(),
        settings: settings.clone(),
        attachments_dir: state.db.attachments_dir.clone(),
        env_overrides: Default::default(),
    };
    restarted_mgr2
        .stream_turn(req3, tx3, cancel_rx3)
        .await
        .expect("turn 3 should fall back to session/new");
    let mut out3 = String::new();
    while let Some(ev) = rx3.recv().await {
        if let AcpStreamEvent::Delta(t) = ev {
            out3.push_str(&t);
        }
    }
    let sid3 = restarted_mgr2
        .get_live_session_id(&chat_id, "mock", &cwd_str)
        .await
        .expect("fallback session should be live");
    assert_ne!(
        sid3, "expired-sess-999",
        "expired session must fall back to a fresh session/new"
    );
    assert!(
        out3.contains("FIRST_UNIQUE_TOKEN_111") && out3.contains("THIRD_UNIQUE_TOKEN_333"),
        "fallback fresh session should receive full history"
    );

    // Evicting chat sessions must also clear persisted SQLite rows
    let evicted = restarted_mgr2.evict_chat_sessions(&chat_id).await;
    assert_eq!(evicted, 1);
    assert!(
        state
            .db
            .get_acp_session(&chat_id, "mock", &cwd_str)
            .unwrap()
            .is_none(),
        "evict_chat_sessions must remove persisted ACP session from SQLite"
    );

    let _ = state.acp_manager.evict_chat_sessions(&chat_id).await;
    let _ = restarted_mgr.evict_chat_sessions(&chat_id).await;
    server_handle.abort();
}

#[tokio::test]
async fn test_acp_stop_cancel_keeps_live_session_and_resumes_next_message() {
    let (_addr, state, server_handle) = spawn_test_server("").await;
    std::env::set_var("MOCK_ACP_FAST", "1");

    let cwd = std::env::temp_dir();
    let cwd_str = cwd.to_string_lossy().to_string();
    let settings = AppSettings {
        execution_mode: "Off".into(),
        antigravity_working_dir: cwd_str.clone(),
        ..Default::default()
    };

    let chat_id = "chat-acp-stop-keeps-session".to_string();

    // Turn 1: normal turn establishes session + context
    let (tx1, mut rx1) = mpsc::channel::<AcpStreamEvent>(64);
    let (_cancel_tx1, cancel_rx1) = oneshot::channel::<()>();
    let req1 = AcpTurnRequest {
        chat_id: chat_id.clone(),
        agent_id: "mock".into(),
        model: Some("mock-default".into()),
        project: None,
        workspace_override: None,
        branch: None,
        extra_dirs: Vec::new(),
        history: vec![mock_user_message("m1", &chat_id, "INITIAL_CONTEXT_TOKEN_AAA")],
        context_block: String::new(),
        settings: settings.clone(),
        attachments_dir: state.db.attachments_dir.clone(),
        env_overrides: Default::default(),
    };
    state
        .acp_manager
        .stream_turn(req1, tx1, cancel_rx1)
        .await
        .expect("turn 1 should succeed");
    while rx1.recv().await.is_some() {}

    let sid1 = state
        .acp_manager
        .get_live_session_id(&chat_id, "mock", &cwd_str)
        .await
        .expect("turn 1 session should be live");

    // Turn 2: streaming turn cancelled mid-execution (Stop button)
    let (tx2, mut rx2) = mpsc::channel::<AcpStreamEvent>(64);
    let (cancel_tx2, cancel_rx2) = oneshot::channel::<()>();
    let mgr2 = state.acp_manager.clone();
    let req2 = AcpTurnRequest {
        chat_id: chat_id.clone(),
        agent_id: "mock".into(),
        model: Some("mock-default".into()),
        project: None,
        workspace_override: None,
        branch: None,
        extra_dirs: Vec::new(),
        history: vec![
            mock_user_message("m1", &chat_id, "INITIAL_CONTEXT_TOKEN_AAA"),
            mock_user_message("m2", &chat_id, "waitcancel STOPPED_TURN_TOKEN_BBB"),
        ],
        context_block: String::new(),
        settings: settings.clone(),
        attachments_dir: state.db.attachments_dir.clone(),
        env_overrides: Default::default(),
    };
    let turn2_handle = tokio::spawn(async move { mgr2.stream_turn(req2, tx2, cancel_rx2).await });

    // Wait for partial chunk, then trigger Stop (cancel_tx2)
    let mut saw_partial = false;
    while let Some(ev) = rx2.recv().await {
        if let AcpStreamEvent::Delta(t) = ev {
            if t.contains("Partial output before cancel") {
                saw_partial = true;
                break;
            }
        }
    }
    assert!(saw_partial, "expected partial output before clicking Stop");
    let _ = cancel_tx2.send(());
    while rx2.recv().await.is_some() {}
    turn2_handle
        .await
        .unwrap()
        .expect("cancelled turn should exit cleanly");

    // Live session must STILL be alive with the exact same sessionId!
    let sid_after_stop = state
        .acp_manager
        .get_live_session_id(&chat_id, "mock", &cwd_str)
        .await
        .expect("ACP session must stay live after Stop");
    assert_eq!(
        sid1, sid_after_stop,
        "Stop must keep the same ACP sessionId instead of resetting"
    );

    // Turn 3: next message resumes on the same session and sends only m3 (not m1/m2)
    let (tx3, mut rx3) = mpsc::channel::<AcpStreamEvent>(64);
    let (_cancel_tx3, cancel_rx3) = oneshot::channel::<()>();
    let req3 = AcpTurnRequest {
        chat_id: chat_id.clone(),
        agent_id: "mock".into(),
        model: Some("mock-default".into()),
        project: None,
        workspace_override: None,
        branch: None,
        extra_dirs: Vec::new(),
        history: vec![
            mock_user_message("m1", &chat_id, "INITIAL_CONTEXT_TOKEN_AAA"),
            mock_user_message("m2", &chat_id, "waitcancel STOPPED_TURN_TOKEN_BBB"),
            mock_user_message("m3", &chat_id, "promptcheck RESUMED_AFTER_STOP_CCC"),
        ],
        context_block: String::new(),
        settings: settings.clone(),
        attachments_dir: state.db.attachments_dir.clone(),
        env_overrides: Default::default(),
    };
    state
        .acp_manager
        .stream_turn(req3, tx3, cancel_rx3)
        .await
        .expect("turn 3 after stop should succeed");
    let mut out3 = String::new();
    while let Some(ev) = rx3.recv().await {
        if let AcpStreamEvent::Delta(t) = ev {
            out3.push_str(&t);
        }
    }
    let sid3 = state
        .acp_manager
        .get_live_session_id(&chat_id, "mock", &cwd_str)
        .await
        .expect("session should remain live after turn 3");
    assert_eq!(sid1, sid3, "turn 3 must reuse the exact same session");
    assert!(out3.contains("RESUMED_AFTER_STOP_CCC"));
    assert!(
        !out3.contains("INITIAL_CONTEXT_TOKEN_AAA"),
        "turn 3 must NOT re-send prior messages after Stop, got: {out3}"
    );
    assert!(
        !out3.contains("STOPPED_TURN_TOKEN_BBB"),
        "turn 3 must NOT re-send the stopped message, got: {out3}"
    );

    let _ = state.acp_manager.evict_chat_sessions(&chat_id).await;
    server_handle.abort();
}

#[tokio::test]
async fn test_acp_keeps_session_after_transient_error() {
    let (_addr, state, server_handle) = spawn_test_server("").await;
    std::env::set_var("MOCK_ACP_FAST", "1");

    // Create a temp git repo with main and dev branches
    let repo_dir =
        std::env::temp_dir().join(format!("roger-keep-ctx-repo-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&repo_dir).unwrap();
    let run_git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(&repo_dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run_git(&["init", "-b", "main"]);
    run_git(&["config", "user.email", "test@roger.local"]);
    run_git(&["config", "user.name", "Roger Test"]);
    std::fs::write(repo_dir.join("README.md"), "hello\n").unwrap();
    run_git(&["add", "."]);
    run_git(&["commit", "-m", "initial"]);
    run_git(&["checkout", "-b", "dev"]);
    run_git(&["checkout", "main"]);

    let repo_str = repo_dir.to_string_lossy().to_string();
    let proj = state
        .db
        .create_project(CreateProjectReq {
            name: "KeepCtxRepo".into(),
            description: String::new(),
            path: Some(repo_str.clone()),
            github: None,
            color: String::new(),
            default_use_worktree: None,
            auto_push_on_merge: None,
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();

    let chat = state
        .db
        .create_chat(CreateChatReq {
            title: Some("Context Persistence Chat".into()),
            model: Some("mock-default".into()),
            agent_id: Some("mock".into()),
            project_id: Some(proj.id.clone()),
            branch: Some("main".into()),
            worktree_path: None,
        })
        .unwrap();

    let settings = AppSettings {
        execution_mode: "Off".into(),
        antigravity_working_dir: repo_str.clone(),
        ..Default::default()
    };

    // Turn 1 establishes session
    let (tx1, mut rx1) = mpsc::channel::<AcpStreamEvent>(64);
    let (_cancel_tx1, cancel_rx1) = oneshot::channel::<()>();
    state
        .acp_manager
        .stream_turn(
            AcpTurnRequest {
                chat_id: chat.id.clone(),
                agent_id: "mock".into(),
                model: Some("mock-default".into()),
                project: Some(proj.clone()),
                workspace_override: None,
                branch: Some("main".into()),
                extra_dirs: Vec::new(),
                history: vec![mock_user_message("m1", &chat.id, "CTX_ORIGIN_111")],
                context_block: String::new(),
                settings: settings.clone(),
                attachments_dir: state.db.attachments_dir.clone(),
                env_overrides: Default::default(),
            },
            tx1,
            cancel_rx1,
        )
        .await
        .expect("turn 1 should succeed");
    while rx1.recv().await.is_some() {}

    let sid1 = state
        .acp_manager
        .get_live_session_id(&chat.id, "mock", &repo_str)
        .await
        .expect("turn 1 session should be live");

    // Transient turn error must keep persisted session so next turn resumes sid1
    let (tx_err, mut rx_err) = mpsc::channel::<AcpStreamEvent>(64);
    let (_cancel_tx_err, cancel_rx_err) = oneshot::channel::<()>();
    let err_res = state
        .acp_manager
        .stream_turn(
            AcpTurnRequest {
                chat_id: chat.id.clone(),
                agent_id: "mock".into(),
                model: Some("mock-default".into()),
                project: Some(proj.clone()),
                workspace_override: None,
                branch: Some("dev".into()),
                extra_dirs: Vec::new(),
                history: vec![
                    mock_user_message("m1", &chat.id, "CTX_ORIGIN_111"),
                    mock_user_message("m2", &chat.id, "trigger_transient_error"),
                ],
                context_block: String::new(),
                settings: settings.clone(),
                attachments_dir: state.db.attachments_dir.clone(),
                env_overrides: Default::default(),
            },
            tx_err,
            cancel_rx_err,
        )
        .await;
    while rx_err.recv().await.is_some() {}
    assert!(err_res.is_err(), "simulated transient error should return Err");

    // Persisted session must STILL be in SQLite!
    let persisted_after_err = state
        .db
        .get_acp_session(&chat.id, "mock", &repo_str)
        .unwrap()
        .expect("persisted ACP session must survive transient turn error");
    assert_eq!(persisted_after_err.session_id, sid1);

    // Next turn recovers and resumes sid1 without re-sending m1
    let (tx3, mut rx3) = mpsc::channel::<AcpStreamEvent>(64);
    let (_cancel_tx3, cancel_rx3) = oneshot::channel::<()>();
    state
        .acp_manager
        .stream_turn(
            AcpTurnRequest {
                chat_id: chat.id.clone(),
                agent_id: "mock".into(),
                model: Some("mock-default".into()),
                project: Some(proj.clone()),
                workspace_override: None,
                branch: Some("dev".into()),
                extra_dirs: Vec::new(),
                history: vec![
                    mock_user_message("m1", &chat.id, "CTX_ORIGIN_111"),
                    mock_user_message("m3", &chat.id, "promptcheck RECOVERED_TURN_333"),
                ],
                context_block: String::new(),
                settings: settings.clone(),
                attachments_dir: state.db.attachments_dir.clone(),
                env_overrides: Default::default(),
            },
            tx3,
            cancel_rx3,
        )
        .await
        .expect("recovery turn after transient error should succeed");
    let mut out3 = String::new();
    while let Some(ev) = rx3.recv().await {
        if let AcpStreamEvent::Delta(t) = ev {
            out3.push_str(&t);
        }
    }
    let sid3 = state
        .acp_manager
        .get_live_session_id(&chat.id, "mock", &repo_str)
        .await
        .expect("recovered session should be live");
    assert_eq!(
        sid1, sid3,
        "recovery turn after transient error must resume the same ACP sessionId"
    );
    assert!(out3.contains("RECOVERED_TURN_333"));
    assert!(
        !out3.contains("CTX_ORIGIN_111"),
        "resumed session after transient error should not re-send m1, got: {out3}"
    );

    let _ = state.acp_manager.evict_chat_sessions(&chat.id).await;
    let _ = std::fs::remove_dir_all(&repo_dir);
    server_handle.abort();
}

// ============================================================================
// 13. Non-SSE Chat Send
// ============================================================================

#[tokio::test]
async fn test_non_sse_chat_send_202_409_ws_broadcast_and_mcp_roundtrip() {
    std::env::set_var("MOCK_ACP_FAST", "1");
    let (addr, state, server_handle) = spawn_test_server("ui-secret").await;
    let client = reqwest::Client::new();
    let base = format!("http://{addr}");

    let mut settings = state.db.get_settings().unwrap();
    settings.execution_mode = "Off".into();
    state.db.save_settings(&settings).unwrap();

    let agent_tok = state.session_tokens.mint("agent:a", "mock", "/tmp");

    let chat_id = state
        .db
        .create_orchestrator_chat("mock", "mock-default")
        .unwrap()
        .id;

    // Verify 409 Conflict when chat is already in active_streams
    {
        let (tx, _rx) = oneshot::channel::<()>();
        state.active_streams.lock().await.insert(
            chat_id.clone(),
            crate::app::ActiveStreamEntry {
                stream_id: "synthetic-stream".into(),
                saved_by_quit: false,
                cancel_tx: Some(tx),
                snapshot: ActiveStreamSnapshot {
                    chat_id: chat_id.clone(),
                    content: String::new(),
                    thoughts: vec![],
                    tool_calls: vec![],
                    plan: vec![],
                    context_usage: None,
                    started_at_ms: 0,
                },
            },
        );
    }
    let agent_resp = client
        .post(format!("{base}/api/chats/{chat_id}/messages"))
        .bearer_auth(&agent_tok.token)
        .json(&json!({ "content": "agents may not talk to Roger" }))
        .send()
        .await
        .unwrap();
    assert_eq!(agent_resp.status(), 403);

    let conflict_resp = client
        .post(format!("{base}/api/chats/{chat_id}/messages"))
        .bearer_auth("ui-secret")
        .json(&json!({ "content": "should conflict" }))
        .send()
        .await
        .unwrap();
    assert_eq!(conflict_resp.status(), 409);
    let conflict_body: Value = conflict_resp.json().await.unwrap();
    assert_eq!(conflict_body["error"], "Chat is already streaming");

    // Clear synthetic stream and test real 202 + WS broadcast
    state.active_streams.lock().await.remove(&chat_id);
    let mut events_rx = state.events.subscribe();

    let send_resp = client
        .post(format!("{base}/api/chats/{chat_id}/messages"))
        .bearer_auth("ui-secret")
        .json(&json!({ "content": "Hello via non-SSE endpoint" }))
        .send()
        .await
        .unwrap();
    assert_eq!(send_resp.status(), 202);
    let send_body: Value = send_resp.json().await.unwrap();
    assert_eq!(send_body["stream_started"], true);
    assert_eq!(send_body["chat"]["id"], chat_id);
    assert_eq!(send_body["user_message"]["content"], "Hello via non-SSE endpoint");

    // Collect WS events until ChatDone arrives
    let mut saw_user_msg = false;
    let mut saw_snapshot = false;
    let mut saw_delta = false;
    let mut saw_done = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    while tokio::time::Instant::now() < deadline && !saw_done {
        match tokio::time::timeout(Duration::from_millis(500), events_rx.recv()).await {
            Ok(Ok(ServerEvent::ChatUserMessage(m))) if m.chat_id == chat_id => {
                saw_user_msg = true;
            }
            Ok(Ok(ServerEvent::ChatStreamSnapshot(s))) if s.chat_id == chat_id => {
                saw_snapshot = true;
            }
            Ok(Ok(ServerEvent::ChatDelta { chat_id: cid, .. })) if cid == chat_id => {
                saw_delta = true;
            }
            Ok(Ok(ServerEvent::ChatDone {
                chat_id: cid,
                message,
            })) if cid == chat_id => {
                assert!(message.is_some(), "expected saved assistant message on ChatDone");
                saw_done = true;
            }
            _ => {}
        }
    }
    assert!(saw_user_msg, "expected ChatUserMessage WS event");
    assert!(saw_snapshot, "expected ChatStreamSnapshot WS event");
    assert!(saw_delta, "expected ChatDelta WS event");
    assert!(saw_done, "expected ChatDone WS event");

    let msgs = state.db.list_messages(&chat_id).unwrap();
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0].role, "user");
    assert_eq!(msgs[1].role, "assistant");
    assert!(!msgs[1].content.trim().is_empty());

    // Orchestrator MCP roundtrip: isolated `task_spawn`, `task_list`, `task_get`, `task_send`,
    // `task_publish_decision`, `task_decide`, `task_publish_artifact`, `task_stop`, `task_cancel`.
    let orch_chat = state
        .db
        .create_orchestrator_chat("mock", "mock-default")
        .unwrap();
    let orch_tok = state
        .session_tokens
        .mint(&orch_chat.id, "mock", "/tmp")
        .token;
    let orch_url = format!("{base}/mcp/orchestrator?role=orchestrator");
    let worker_url = format!("{base}/mcp/orchestrator?role=task-worker");

    let mut mcp_events_rx = state.orchestrator.subscribe();
    let spawned = mcp_call_ok(
        &client,
        &orch_url,
        &orch_tok,
        "task_spawn",
        json!({
            "title": "MCP Isolated Task",
            "goal": "Reply to MCP roundtrip test",
            "agent_id": "mock",
            "model": "mock-default"
        }),
    )
    .await;
    assert_eq!(spawned["started"], true);
    let task_id = spawned["task"]["id"].as_str().unwrap().to_string();
    assert!(task_id.starts_with("otask_"));
    assert!(state.db.get_chat(&task_id).unwrap().is_none());

    // Wait for automatic TaskTurnFinished wakeup event (worker didn't call task_complete)
    let turn_finished_msg = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Ok(crate::coordination::orchestrator::OrchEvent::TaskTurnFinished {
                task_id: tid,
                assistant_message,
                ..
            }) = mcp_events_rx.recv().await
            {
                if tid == task_id {
                    break assistant_message;
                }
            }
        }
    })
    .await
    .expect("Timed out waiting for task_spawn TaskTurnFinished event");
    assert!(!turn_finished_msg.trim().is_empty());

    // Verify `task_list`, `task_get`, and `projects_list` via `/mcp/orchestrator`
    let listed = mcp_call_ok(&client, &orch_url, &orch_tok, "task_list", json!({})).await;
    assert!(listed["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["id"] == task_id));

    let fetched = mcp_call_ok(
        &client,
        &orch_url,
        &orch_tok,
        "task_get",
        json!({ "task_id": task_id, "include_messages": true, "message_limit": 10 }),
    )
    .await;
    assert_eq!(fetched["task"]["id"], task_id);
    assert_eq!(fetched["task"]["status"], "completed");
    assert_eq!(fetched["messages"].as_array().unwrap().len(), 2);

    let projects = mcp_call_ok(&client, &orch_url, &orch_tok, "projects_list", json!({})).await;
    assert!(projects["projects"].is_array());

    // Verify `task_send` kicks off a follow-up turn and persists a second assistant reply
    let send_mcp = mcp_call_ok(
        &client,
        &orch_url,
        &orch_tok,
        "task_send",
        json!({ "task_id": task_id, "content": "Follow-up via task_send MCP" }),
    )
    .await;
    assert_eq!(send_mcp["started"], true);

    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Ok(crate::coordination::orchestrator::OrchEvent::TaskTurnFinished {
                task_id: tid,
                ..
            }) = mcp_events_rx.recv().await
            {
                if tid == task_id {
                    break;
                }
            }
        }
    })
    .await
    .expect("Timed out waiting for task_send follow-up turn");
    let detail_after_send = mcp_call_ok(
        &client,
        &orch_url,
        &orch_tok,
        "task_get",
        json!({ "task_id": task_id }),
    )
    .await;
    assert_eq!(detail_after_send["messages"].as_array().unwrap().len(), 4);

    // Verify worker `task_request_decision` (omitting task_id) -> `task_decide(resume=false)` -> `task_complete`
    let task_tok = state
        .session_tokens
        .mint(&task_id, "mock", "/tmp")
        .token;
    let dec_req = mcp_call_ok(
        &client,
        &worker_url,
        &task_tok,
        "task_request_decision",
        json!({
            "title": "Confirm approach",
            "question": "Proceed with option A?"
        }),
    )
    .await;
    let decision_id = dec_req["decision"]["id"].as_str().unwrap().to_string();

    let decided = mcp_call_ok(
        &client,
        &orch_url,
        &orch_tok,
        "task_decide",
        json!({
            "decision_id": decision_id,
            "answer": "Proceed with option A",
            "resume": false
        }),
    )
    .await;
    assert_eq!(decided["status"], "resolved");

    let completed_task = mcp_call_ok(
        &client,
        &worker_url,
        &task_tok,
        "task_complete",
        json!({
            "summary": "Verified over MCP",
            "artifacts": [{ "kind": "doc", "title": "Summary", "content": "All green" }]
        }),
    )
    .await;
    assert_eq!(completed_task["task"]["status"], "completed");

    // Verify `task_stop` stops an active task paused on interactive permission
    let mut ask_settings = state.db.get_settings().unwrap();
    ask_settings.execution_mode = "Ask every time".into();
    state.db.save_settings(&ask_settings).unwrap();

    let paused_send = mcp_call_ok(
        &client,
        &orch_url,
        &orch_tok,
        "task_send",
        json!({
            "task_id": task_id,
            "content": "Please run envcheck with permission"
        }),
    )
    .await;
    assert_eq!(paused_send["started"], true);

    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let pending: Vec<Value> = client
                .get(format!("{base}/api/permissions"))
                .bearer_auth("ui-secret")
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if pending.iter().any(|p| p["chat_id"] == task_id) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("expected permission request before task_stop");

    let stop_mcp = mcp_call_ok(
        &client,
        &orch_url,
        &orch_tok,
        "task_stop",
        json!({ "task_id": task_id }),
    )
    .await;
    assert_eq!(stop_mcp["stopped"], true);

    let _ = state.acp_manager.evict_chat_sessions(&chat_id).await;
    let _ = state.acp_manager.evict_chat_sessions(&task_id).await;
    server_handle.abort();
}

// ============================================================================
// Follow-ups to a thread whose turn is still open after the worker handed back
// ============================================================================

#[tokio::test]
async fn test_follow_up_takes_over_turn_left_open_after_worker_hands_back() {
    use crate::coordination::orchestrator::store;
    use crate::coordination::orchestrator::types::OrchTaskStatus;

    async fn wait_for_open_turn(state: &ServerState, task_id: &str) {
        tokio::time::timeout(Duration::from_secs(15), async {
            while !state
                .orchestrator
                .get_live_transcript(task_id)
                .await
                .is_some_and(|t| t.accumulated.contains("Partial output"))
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("mock turn should be open");
    }

    let (addr, state, server_handle) = spawn_test_server("ui-secret").await;
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();
    let mut settings = state.db.get_settings().unwrap();
    settings.execution_mode = "Off".into();
    state.db.save_settings(&settings).unwrap();
    let orch_chat = state
        .db
        .create_orchestrator_chat("mock", "mock-default")
        .unwrap();
    let orch_tok = state.session_tokens.mint(&orch_chat.id, "mock", "/tmp").token;
    let orch_url = format!("{base}/mcp/orchestrator?role=orchestrator");
    let worker_url = format!("{base}/mcp/orchestrator?role=task-worker");

    // `waitcancel` keeps the turn open, like a Stop hook that sends the worker back to work.
    let spawned = mcp_call_ok(
        &client,
        &orch_url,
        &orch_tok,
        "task_spawn",
        json!({
            "title": "Lingering turn",
            "goal": "Finish, then linger",
            "prompt": "waitcancel first",
            "agent_id": "mock",
            "model": "mock-default"
        }),
    )
    .await;
    let task_id = spawned["task"]["id"].as_str().unwrap().to_string();
    let task_tok = state.session_tokens.mint(&task_id, "mock", "/tmp").token;
    let send_url = format!("{base}/api/orchestrator/tasks/{task_id}/send");
    wait_for_open_turn(&state, &task_id).await;

    let busy = client
        .post(&send_url)
        .bearer_auth("ui-secret")
        .json(&json!({ "content": "Too early" }))
        .send()
        .await
        .unwrap();
    assert_eq!(busy.status(), 200);
    let queued = store::list_queued_messages(&state.db, &task_id).unwrap();
    assert_eq!(queued.len(), 1, "a turn that is still working must not be interrupted");
    assert_eq!(queued[0].content, "Too early");
    assert!(store::delete_queued_message(&state.db, &task_id, &queued[0].id).unwrap());

    mcp_call_ok(
        &client,
        &worker_url,
        &task_tok,
        "task_complete",
        json!({ "summary": "Done" }),
    )
    .await;
    assert!(state.orchestrator.is_task_active(&task_id).await);

    let send = |content: &'static str| {
        client
            .post(&send_url)
            .bearer_auth("ui-secret")
            .json(&json!({ "content": content }))
            .send()
    };
    let (a, b) = tokio::join!(send("waitcancel second"), send("waitcancel second"));
    let statuses = [a.unwrap().status().as_u16(), b.unwrap().status().as_u16()];
    assert!(statuses.iter().all(|s| [200, 409].contains(s)), "{statuses:?}");
    let accepted = statuses.iter().filter(|s| **s == 200).count();
    let queued = store::list_queued_messages(&state.db, &task_id).unwrap();
    assert_eq!(
        accepted - queued.len(),
        1,
        "exactly one follow-up takes over; the other is refused or queued"
    );
    store::clear_queued_messages(&state.db, &task_id).unwrap();
    wait_for_open_turn(&state, &task_id).await;
    let running = store::get_task(&state.db, &task_id).unwrap().unwrap();
    assert_eq!(running.status, OrchTaskStatus::Running);

    // A decision answered before the asking turn has closed must still reach the worker.
    let decision = mcp_call_ok(
        &client,
        &worker_url,
        &task_tok,
        "task_request_decision",
        json!({ "title": "Pick", "question": "A or B?" }),
    )
    .await;
    mcp_call_ok(
        &client,
        &orch_url,
        &orch_tok,
        "task_decide",
        json!({ "decision_id": decision["decision"]["id"], "answer": "Option A" }),
    )
    .await;

    tokio::time::timeout(Duration::from_secs(15), async {
        while state.orchestrator.is_task_active(&task_id).await
            || store::get_task(&state.db, &task_id).unwrap().unwrap().status
                != OrchTaskStatus::Completed
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the answered turn should run to completion");

    let settled = store::get_task(&state.db, &task_id).unwrap().unwrap();
    assert!(settled.current_activity.is_none());
    let messages = store::list_task_messages(&state.db, &task_id).unwrap();
    let roles: Vec<&str> = messages.iter().map(|m| m.role.as_str()).collect();
    assert_eq!(
        roles,
        ["user", "assistant", "user", "assistant", "user", "assistant"],
        "each interrupted reply must be kept, ahead of the follow-up"
    );
    assert!(messages[4].content.contains("Option A"));

    let _ = state.acp_manager.evict_chat_sessions(&task_id).await;
    server_handle.abort();
}

// ============================================================================
// Markdown Files Discovery, Safe Reading, and Inline Doc Comments HTTP E2E
// ============================================================================

#[tokio::test]
async fn test_universal_file_viewer_endpoints_e2e() {
    let (addr, state, server_handle) = spawn_test_server("").await;
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();

    let workspace = std::env::temp_dir().join(format!("roger-fv-ws-{}", uuid::Uuid::new_v4()));
    let outside = std::env::temp_dir().join(format!("roger-fv-out-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(workspace.join("src")).unwrap();
    std::fs::create_dir_all(workspace.join("assets")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    // Populate representative file types inside workspace
    std::fs::write(workspace.join("README.md"), "# Hello\nWorld\n").unwrap();
    std::fs::write(workspace.join("src/main.rs"), "fn main() {\n    println!(\"hi\");\n}\n").unwrap();
    std::fs::write(workspace.join("config.json"), "{\"ok\":true,\"items\":[1,2]}\n").unwrap();
    std::fs::write(workspace.join("metrics.csv"), "k,v\na,1\nb,2\n").unwrap();
    std::fs::write(
        workspace.join("assets/icon.svg"),
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"></svg>",
    )
    .unwrap();
    std::fs::write(workspace.join("preview.html"), "<h1>Hi</h1><script>alert(1)</script>").unwrap();
    std::fs::write(workspace.join("report.pdf"), b"%PDF-1.4\n%fake\n").unwrap();
    std::fs::write(workspace.join("assets/shot.png"), b"\x89PNG\r\n\x1a\n0123456789ABCDEF").unwrap();
    std::fs::write(workspace.join("assets/clip.mp4"), b"0123456789ABCDEFGHIJ").unwrap();
    std::fs::write(workspace.join("assets/sound.mp3"), b"ID3fakeaudiobytes").unwrap();
    std::fs::write(workspace.join("assets/font.woff2"), b"wOF2fakefont").unwrap();
    std::fs::write(workspace.join("assets/archive.bin"), b"\x00\x01\x02\x03binary\x00").unwrap();
    std::fs::write(workspace.join("CUSTOM_NOTES"), "Plain UTF-8 without extension\n").unwrap();
    // Sensitive files that must always be blocked
    std::fs::write(workspace.join(".env"), "API_KEY=secret\n").unwrap();
    std::fs::write(workspace.join("private.key"), "-----BEGIN PRIVATE KEY-----\n").unwrap();
    std::fs::write(workspace.join(".env.example"), "API_KEY=replace-me\n").unwrap();

    // External files (one referenced image, one unreferenced code file, one referenced .env)
    let ext_png = outside.join("ext-shot.png");
    std::fs::write(&ext_png, b"\x89PNG\r\n\x1a\nEXTERNAL").unwrap();
    let ext_secret_rs = outside.join("unreferenced.rs");
    std::fs::write(&ext_secret_rs, "fn secret() {}\n").unwrap();
    let ext_env = outside.join(".env");
    std::fs::write(&ext_env, "SECRET=nope\n").unwrap();

    let project = state
        .db
        .create_project(CreateProjectReq {
            name: "FileViewer Test".into(),
            description: String::new(),
            path: Some(workspace.to_string_lossy().to_string()),
            github: None,
            color: String::new(),
            default_use_worktree: None,
            auto_push_on_merge: None,
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();
    let chat = state
        .db
        .create_chat(CreateChatReq {
            title: Some("File Viewer".into()),
            project_id: Some(project.id),
            ..Default::default()
        })
        .unwrap();

    // Reference external PNG and external .env in a chat message
    state
        .db
        .create_message(
            &chat.id,
            "assistant",
            &format!(
                "Captured [shot](file://{}) and mentioned {}",
                ext_png.to_string_lossy(),
                ext_env.to_string_lossy()
            ),
            Some("neon"),
            vec![],
        )
        .unwrap();

    // 1. Check classification & text content for text-based kinds
    for (rel, expected_kind, expect_content) in [
        ("README.md", "markdown", true),
        ("src/main.rs:1-3", "code", true),
        ("config.json", "json", true),
        ("metrics.csv", "csv", true),
        ("assets/icon.svg", "svg", true),
        ("preview.html", "html", true),
        ("CUSTOM_NOTES", "text", true),
        (".env.example", "text", true),
        ("report.pdf", "pdf", false),
        ("assets/shot.png", "image", false),
        ("assets/clip.mp4", "video", false),
        ("assets/sound.mp3", "audio", false),
        ("assets/font.woff2", "font", false),
        ("assets/archive.bin", "binary", false),
    ] {
        let resp = client
            .get(format!("{base}/api/chats/{}/files/read", chat.id))
            .query(&[("path", rel)])
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200, "expected 200 for {rel}");
        let body: Value = resp.json().await.unwrap();
        assert_eq!(body["viewer_kind"], expected_kind, "wrong kind for {rel}");
        assert_eq!(body["content"].is_string(), expect_content, "content mismatch for {rel}");
        assert!(body["raw_url"].as_str().unwrap().starts_with("/api/chats/"));
    }

    // 2. External referenced PNG is readable via both /files/read and /files/raw
    let ext_read = client
        .get(format!("{base}/api/chats/{}/files/read", chat.id))
        .query(&[("path", ext_png.to_string_lossy().as_ref())])
        .send()
        .await
        .unwrap();
    assert_eq!(ext_read.status(), 200);
    let ext_json: Value = ext_read.json().await.unwrap();
    assert_eq!(ext_json["viewer_kind"], "image");
    assert_eq!(ext_json["outside_workspace"], true);

    // 3. Raw endpoint supports HTTP Range (206 Partial Content) for media seeking
    let range_resp = client
        .get(format!("{base}/api/chats/{}/files/raw", chat.id))
        .query(&[("path", "assets/clip.mp4")])
        .header("Range", "bytes=4-9")
        .send()
        .await
        .unwrap();
    assert_eq!(range_resp.status(), 206);
    assert_eq!(
        range_resp.headers().get("content-range").unwrap(),
        "bytes 4-9/20"
    );
    assert_eq!(range_resp.headers().get("content-type").unwrap(), "video/mp4");
    assert_eq!(range_resp.bytes().await.unwrap().as_ref(), b"456789");

    // 4. HTML raw response stays sandboxed and forces attachment download
    let html_raw = client
        .get(format!("{base}/api/chats/{}/files/raw", chat.id))
        .query(&[("path", "preview.html")])
        .send()
        .await
        .unwrap();
    assert_eq!(html_raw.status(), 200);
    let html_raw_csp = html_raw
        .headers()
        .get("content-security-policy")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(html_raw_csp.contains("sandbox"));
    assert!(!html_raw_csp.contains("allow-scripts"));
    assert!(html_raw
        .headers()
        .get("content-disposition")
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("attachment"));

    // 4b. HTML interactive preview (?preview=1) serves inline with scripts enabled and no sandbox
    // restriction that breaks localStorage in interactive mockups.
    let html_preview = client
        .get(format!("{base}/api/chats/{}/files/raw", chat.id))
        .query(&[("path", "preview.html"), ("preview", "1")])
        .send()
        .await
        .unwrap();
    assert_eq!(html_preview.status(), 200);
    let html_preview_csp = html_preview
        .headers()
        .get("content-security-policy")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(html_preview_csp.contains("script-src 'unsafe-inline'"));
    assert!(!html_preview_csp.contains("sandbox"));
    assert!(html_preview
        .headers()
        .get("content-disposition")
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("inline"));

    // 5. PDF raw response serves inline without sandbox so browser PDF viewer renders it
    let pdf_raw = client
        .get(format!("{base}/api/chats/{}/files/raw", chat.id))
        .query(&[("path", "report.pdf")])
        .send()
        .await
        .unwrap();
    assert_eq!(pdf_raw.status(), 200);
    assert_eq!(pdf_raw.headers().get("content-type").unwrap(), "application/pdf");
    assert!(pdf_raw
        .headers()
        .get("content-disposition")
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("inline"));
    assert!(!pdf_raw
        .headers()
        .get("content-security-policy")
        .unwrap()
        .to_str()
        .unwrap()
        .contains("sandbox"));

    // 6. Security: sensitive files, traversal, and unreferenced external files return 403
    for blocked in [
        ".env",
        "private.key",
        "../../../etc/passwd",
        ext_secret_rs.to_string_lossy().as_ref(),
        ext_env.to_string_lossy().as_ref(),
    ] {
        let r = client
            .get(format!("{base}/api/chats/{}/files/read", chat.id))
            .query(&[("path", blocked)])
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 403, "expected 403 on /files/read for {blocked}");

        let raw_r = client
            .get(format!("{base}/api/chats/{}/files/raw", chat.id))
            .query(&[("path", blocked)])
            .send()
            .await
            .unwrap();
        assert_eq!(raw_r.status(), 403, "expected 403 on /files/raw for {blocked}");
    }

    let _ = std::fs::remove_dir_all(&workspace);
    let _ = std::fs::remove_dir_all(&outside);
    server_handle.abort();
}

#[cfg(feature = "desktop")]
#[tokio::test]
async fn test_standalone_chat_file_viewer_endpoints_e2e() {
    use crate::coordination::orchestrator::store;

    let (addr, state, server_handle) = spawn_test_server("").await;
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();

    let proj_a = std::env::temp_dir().join(format!("roger-sc-proja-{}", uuid::Uuid::new_v4()));
    let proj_b = std::env::temp_dir().join(format!("roger-sc-projb-{}", uuid::Uuid::new_v4()));
    let outside = std::env::temp_dir().join(format!("roger-sc-out-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&proj_a).unwrap();
    std::fs::create_dir_all(proj_b.join("docs")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    std::fs::write(proj_a.join("README.md"), "# Project A\n").unwrap();
    let proj_b_doc = proj_b.join("docs/guide.md");
    std::fs::write(&proj_b_doc, "# Project B Guide\nHello from B\n").unwrap();
    let proj_b_env = proj_b.join(".env");
    std::fs::write(&proj_b_env, "SECRET=proj_b_secret\n").unwrap();

    let ext_manifest = outside.join("manifest.json");
    std::fs::write(&ext_manifest, "{\"name\":\"external-manifest\"}\n").unwrap();
    let ext_unreferenced = outside.join("private.txt");
    std::fs::write(&ext_unreferenced, "unreferenced secret\n").unwrap();

    state
        .db
        .create_project(CreateProjectReq {
            name: "Project A".into(),
            description: String::new(),
            path: Some(proj_a.to_string_lossy().to_string()),
            github: None,
            color: String::new(),
            default_use_worktree: None,
            auto_push_on_merge: None,
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();
    state
        .db
        .create_project(CreateProjectReq {
            name: "Project B".into(),
            description: String::new(),
            path: Some(proj_b.to_string_lossy().to_string()),
            github: None,
            color: String::new(),
            default_use_worktree: None,
            auto_push_on_merge: None,
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();

    let standalone = store::create_standalone_chat(
        &state.db,
        store::CreateOrchStandaloneChatParams {
            project_id: None,
            title: "Standalone File Preview",
            model_override: None,
            context_items: &[],
        },
    )
    .unwrap();

    store::add_standalone_chat_message(
        &state.db,
        &standalone.id,
        "assistant",
        &format!(
            "Checked [manifest.json](file://{})",
            ext_manifest.to_string_lossy()
        ),
        &[],
        &[],
        &[],
        &[],
    )
    .unwrap();

    for query_path in [proj_b_doc.to_string_lossy().as_ref(), "docs/guide.md"] {
        let read_resp = client
            .get(format!("{base}/api/chats/{}/files/read", standalone.id))
            .query(&[("path", query_path)])
            .send()
            .await
            .unwrap();
        assert_eq!(
            read_resp.status(),
            200,
            "expected 200 on /files/read for {query_path}"
        );
        let body: Value = read_resp.json().await.unwrap();
        assert_eq!(body["viewer_kind"], "markdown");
        assert_eq!(body["name"], "guide.md");
        assert_eq!(body["content"], "# Project B Guide\nHello from B\n");
        let raw_url = body["raw_url"].as_str().unwrap();
        assert!(raw_url.starts_with(&format!("/api/chats/{}/files/raw?path=", standalone.id)));

        let raw_resp = client
            .get(format!("{base}/api/chats/{}/files/raw", standalone.id))
            .query(&[("path", query_path)])
            .send()
            .await
            .unwrap();
        assert_eq!(
            raw_resp.status(),
            200,
            "expected 200 on /files/raw for {query_path}"
        );
        assert_eq!(
            raw_resp.text().await.unwrap(),
            "# Project B Guide\nHello from B\n"
        );
    }

    let ext_read = client
        .get(format!("{base}/api/chats/{}/files/read", standalone.id))
        .query(&[("path", ext_manifest.to_string_lossy().as_ref())])
        .send()
        .await
        .unwrap();
    assert_eq!(ext_read.status(), 200);
    let ext_body: Value = ext_read.json().await.unwrap();
    assert_eq!(ext_body["viewer_kind"], "json");
    assert_eq!(ext_body["outside_workspace"], true);
    assert_eq!(ext_body["content"], "{\"name\":\"external-manifest\"}\n");

    let ext_raw = client
        .get(format!("{base}/api/chats/{}/files/raw", standalone.id))
        .query(&[("path", ext_manifest.to_string_lossy().as_ref())])
        .send()
        .await
        .unwrap();
    assert_eq!(ext_raw.status(), 200);
    assert_eq!(
        ext_raw.text().await.unwrap(),
        "{\"name\":\"external-manifest\"}\n"
    );

    for blocked in [
        proj_b_env.to_string_lossy().as_ref(),
        ".env",
        ext_unreferenced.to_string_lossy().as_ref(),
    ] {
        let r = client
            .get(format!("{base}/api/chats/{}/files/read", standalone.id))
            .query(&[("path", blocked)])
            .send()
            .await
            .unwrap();
        assert_eq!(
            r.status(),
            403,
            "expected 403 on /files/read for {blocked}"
        );

        let raw_r = client
            .get(format!("{base}/api/chats/{}/files/raw", standalone.id))
            .query(&[("path", blocked)])
            .send()
            .await
            .unwrap();
        assert_eq!(
            raw_r.status(),
            403,
            "expected 403 on /files/raw for {blocked}"
        );
    }

    let _ = std::fs::remove_dir_all(&proj_a);
    let _ = std::fs::remove_dir_all(&proj_b);
    let _ = std::fs::remove_dir_all(&outside);
    server_handle.abort();
}

#[tokio::test]
async fn test_mcp_crud_and_acp_passthrough_reloads_on_change_e2e() {
    let (addr, state, server_handle) = spawn_test_server("").await;
    let base = format!("http://{addr}");
    let client = reqwest::Client::new();

    // 1. Add stdio MCP server via POST /api/mcp
    let create_resp = client
        .post(format!("{base}/api/mcp"))
        .json(&json!({
            "id": "fs-tools",
            "name": "Filesystem Tools",
            "transport": "stdio",
            "command": "/bin/echo",
            "args": ["ok"],
            "env": { "MODE": "ro" },
            "enabled": true
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_resp.status(), 201);

    // 2. Import an HTTP MCP server via POST /api/mcp/import
    let imp_resp = client
        .post(format!("{base}/api/mcp/import"))
        .json(&json!({
            "mcpServers": {
                "remote-docs": {
                    "type": "http",
                    "url": "https://docs.example.com/mcp",
                    "headers": { "X-Key": "abc" }
                }
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(imp_resp.status(), 201);
    let imp_body: Value = imp_resp.json().await.unwrap();
    assert_eq!(imp_body["count"], 1);

    // 3. List via GET /api/mcp
    let list: Vec<Value> = client
        .get(format!("{base}/api/mcp"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list.len(), 2);

    // 4. Run ACP turn 1 -> mock ACP echoes received mcpServers
    let chat = state.db.create_chat(CreateChatReq::default()).unwrap();
    let settings = state.db.get_settings().unwrap_or_default();
    let (tx1, mut rx1) = mpsc::channel::<AcpStreamEvent>(64);
    let (_cancel_tx1, cancel_rx1) = oneshot::channel::<()>();
    state
        .acp_manager
        .stream_turn(
            AcpTurnRequest {
                chat_id: chat.id.clone(),
                agent_id: "mock".into(),
                model: Some("mock-default".into()),
                project: None,
                workspace_override: None,
                branch: None,
                extra_dirs: Vec::new(),
                history: vec![mock_user_message("m1", &chat.id, "echo-mcp")],
                context_block: String::new(),
                settings: settings.clone(),
                attachments_dir: state.db.attachments_dir.clone(),
                env_overrides: Default::default(),
            },
            tx1,
            cancel_rx1,
        )
        .await
        .expect("turn 1 should succeed");
    let mut out1 = String::new();
    while let Some(ev) = rx1.recv().await {
        if let AcpStreamEvent::Delta(t) = ev {
            out1.push_str(&t);
        }
    }
    assert!(out1.contains("fs-tools"), "turn 1 missing fs-tools: {out1}");
    assert!(
        out1.contains("remote-docs"),
        "turn 1 missing remote-docs: {out1}"
    );

    // 5. Disable remote-docs via PATCH /api/mcp/remote-docs -> next turn recycles live session
    //    and resumes with updated mcpServers list!
    let patch_resp = client
        .patch(format!("{base}/api/mcp/remote-docs"))
        .json(&json!({ "enabled": false }))
        .send()
        .await
        .unwrap();
    assert_eq!(patch_resp.status(), 200);

    let (tx2, mut rx2) = mpsc::channel::<AcpStreamEvent>(64);
    let (_cancel_tx2, cancel_rx2) = oneshot::channel::<()>();
    state
        .acp_manager
        .stream_turn(
            AcpTurnRequest {
                chat_id: chat.id.clone(),
                agent_id: "mock".into(),
                model: Some("mock-default".into()),
                project: None,
                workspace_override: None,
                branch: None,
                extra_dirs: Vec::new(),
                history: vec![
                    mock_user_message("m1", &chat.id, "echo-mcp"),
                    mock_user_message("m2", &chat.id, "echo-mcp"),
                ],
                context_block: String::new(),
                settings,
                attachments_dir: state.db.attachments_dir.clone(),
                env_overrides: Default::default(),
            },
            tx2,
            cancel_rx2,
        )
        .await
        .expect("turn 2 should succeed");
    let mut out2 = String::new();
    while let Some(ev) = rx2.recv().await {
        if let AcpStreamEvent::Delta(t) = ev {
            out2.push_str(&t);
        }
    }
    assert!(out2.contains("fs-tools"), "turn 2 missing fs-tools: {out2}");
    assert!(
        !out2.contains("remote-docs"),
        "turn 2 should omit disabled remote-docs after live reload: {out2}"
    );

    // 6. Delete via DELETE /api/mcp/fs-tools
    let del_resp = client
        .delete(format!("{base}/api/mcp/fs-tools"))
        .send()
        .await
        .unwrap();
    assert_eq!(del_resp.status(), 200);

    server_handle.abort();
}

#[tokio::test]
async fn test_create_project_rejects_bad_folder_paths() {
    let (addr, state, server_handle) = spawn_test_server("").await;
    let client = reqwest::Client::new();
    let base = format!("http://{addr}");

    let root = std::env::temp_dir().join(format!("roger-e2e-paths-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("file.txt"), "hello\n").unwrap();
    let missing = root.join("missing").to_string_lossy().to_string();
    let file = root.join("file.txt").to_string_lossy().to_string();

    let cases = [
        (
            format!("  {missing}  "),
            format!("Folder does not exist: {missing}"),
        ),
        (file.clone(), format!("Path is not a folder: {file}")),
        (
            "my-app".to_string(),
            "Folder path must be a full path, starting with /: my-app".to_string(),
        ),
        (
            "~/my-app".to_string(),
            "Folder path must be a full path, starting with /: ~/my-app".to_string(),
        ),
    ];

    for (path, message) in cases {
        let resp = client
            .post(format!("{base}/api/projects"))
            .json(&json!({ "name": "Bad", "path": path }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 400, "path {path:?}");
        let body: Value = resp.json().await.unwrap();
        assert_eq!(body["error"], message);
    }
    assert!(state.db.list_projects().unwrap().is_empty());

    let _ = std::fs::remove_dir_all(&root);
    server_handle.abort();
}

#[tokio::test]
async fn test_create_project_accepts_no_folder_or_existing_folder() {
    let (addr, _state, server_handle) = spawn_test_server("").await;
    let client = reqwest::Client::new();
    let base = format!("http://{addr}");

    let root = std::env::temp_dir().join(format!("roger-e2e-paths-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let folder = root.to_string_lossy().to_string();

    let cases = [
        (json!({ "name": "Blank", "path": "   " }), ""),
        (json!({ "name": "NoPath" }), ""),
        (json!({ "name": "Plain", "path": folder }), folder.as_str()),
    ];

    for (req, saved_path) in cases {
        let resp = client
            .post(format!("{base}/api/projects"))
            .json(&req)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 201, "request {req}");
        let body: Value = resp.json().await.unwrap();
        assert_eq!(body["path"], saved_path);
    }

    let _ = std::fs::remove_dir_all(&root);
    server_handle.abort();
}

#[tokio::test]
async fn test_update_project_validates_only_a_changed_folder_path() {
    let (addr, state, server_handle) = spawn_test_server("").await;
    let client = reqwest::Client::new();
    let base = format!("http://{addr}");

    let root = std::env::temp_dir().join(format!("roger-e2e-paths-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let folder = root.to_string_lossy().to_string();
    let missing = root.join("missing").to_string_lossy().to_string();

    let proj = state
        .db
        .create_project(CreateProjectReq {
            name: "Original".into(),
            description: String::new(),
            path: Some(folder.clone()),
            github: None,
            color: "#1884fc".into(),
            default_use_worktree: None,
            auto_push_on_merge: None,
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();
    let url = format!("{base}/api/projects/{}", proj.id);

    let resp = client
        .patch(&url)
        .json(&json!({ "path": missing }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 400);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["error"], format!("Folder does not exist: {missing}"));
    assert_eq!(state.db.get_project(&proj.id).unwrap().unwrap().path, folder);

    std::fs::remove_dir_all(&root).unwrap();
    let resp = client
        .patch(&url)
        .json(&json!({ "name": "Renamed", "path": format!(" {folder} ") }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["name"], "Renamed");
    assert_eq!(body["path"], folder);

    let resp = client
        .patch(&url)
        .json(&json!({ "path": "" }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["path"], "");

    let resp = client
        .patch(format!("{base}/api/projects/proj-unknown"))
        .json(&json!({ "path": missing }))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 404);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["error"], "Project not found");

    server_handle.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn test_mockup_picture_shows_the_mockup_when_the_backend_needs_a_token() {
    use crate::coordination::orchestrator::store;
    use crate::integrations::external::ExternalIntegrations;
    use std::os::unix::fs::PermissionsExt;

    let data_dir = std::env::temp_dir().join(format!("still-{}", uuid::Uuid::new_v4()));
    let bin = data_dir.join("playwright/node_modules/.bin/playwright");
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    std::fs::write(data_dir.join("playwright/.chromium-ready"), "").unwrap();
    // why: Saves what the page answered in place of a picture, errors included, as a browser would.
    std::fs::write(
        &bin,
        "#!/bin/sh\nwhile [ $# -gt 2 ]; do shift; done\nexec curl -s \"$1\" -o \"$2\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let db = Database::open_in_memory().unwrap();
    let mut state = ServerState::new(db, AgentRegistry::open_in_temp().unwrap(), addr.port());
    state.external = ExternalIntegrations::with_data_dir(data_dir.clone());
    let app = build_app(state.clone(), Arc::new("master-secret".to_string()));
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let task = store::create_task(
        &state.db,
        store::CreateOrchTaskParams {
            title: "Orbit mock".into(),
            goal: "Goal".into(),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let artifact = store::create_artifact(
        &state.db,
        store::CreateOrchArtifactParams {
            task_id: task.id,
            decision_id: None,
            kind: "mockup".into(),
            title: "Orbit".into(),
            path: None,
            content: Some("<h1>Solar system</h1>".into()),
            metadata: None,
        },
    )
    .unwrap();

    let resp = reqwest::Client::new()
        .get(format!(
            "http://{addr}/api/orchestrator/artifacts/{}/still",
            artifact.id
        ))
        .bearer_auth("master-secret")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let picture = resp.text().await.unwrap();
    assert!(picture.contains("Solar system"), "{picture}");

    server_handle.abort();
    std::fs::remove_dir_all(&data_dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn test_mockup_picture_coalesces_concurrent_requests_and_survives_client_disconnect() {
    use crate::coordination::orchestrator::store;
    use crate::integrations::external::ExternalIntegrations;
    use std::os::unix::fs::PermissionsExt;

    let data_dir = std::env::temp_dir().join(format!("still-race-{}", uuid::Uuid::new_v4()));
    let bin = data_dir.join("playwright/node_modules/.bin/playwright");
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    std::fs::write(data_dir.join("playwright/.chromium-ready"), "").unwrap();
    let installs_log = bin.with_file_name("installs.log");
    let shots_log = bin.with_file_name("shots.log");
    std::fs::write(
        &bin,
        r#"#!/bin/sh
here=$(dirname "$0")
if [ "$1" = install ]; then
  echo install >> "$here/installs.log"
  sleep 0.25
  touch "$here/chromium"
  exit 0
fi
if [ ! -f "$here/chromium" ]; then
  echo "Error: browserType.launch: Executable doesn't exist at /cache/chrome-headless-shell" >&2
  echo '╔═════════════════════════════╗' >&2
  echo '║ npx playwright install      ║' >&2
  echo '╚═════════════════════════════╝' >&2
  echo '    at /playwright/cli.js:1:1' >&2
  echo 'Node.js v22.12.0' >&2
  exit 1
fi
echo shot >> "$here/shots.log"
sleep 0.15
while [ $# -gt 2 ]; do shift; done
exec curl -s "$1" -o "$2"
"#,
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let db = Database::open_in_memory().unwrap();
    let mut state = ServerState::new(db, AgentRegistry::open_in_temp().unwrap(), addr.port());
    state.external = ExternalIntegrations::with_data_dir(data_dir.clone());
    let app = build_app(state.clone(), Arc::new("master-secret".to_string()));
    let server_handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let task = store::create_task(
        &state.db,
        store::CreateOrchTaskParams {
            title: "Race mock".into(),
            goal: "Goal".into(),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let artifact = store::create_artifact(
        &state.db,
        store::CreateOrchArtifactParams {
            task_id: task.id,
            decision_id: None,
            kind: "mockup".into(),
            title: "Orbit".into(),
            path: None,
            content: Some("<h1>Resilient still</h1>".into()),
            metadata: None,
        },
    )
    .unwrap();

    let url = format!(
        "http://{addr}/api/orchestrator/artifacts/{}/still",
        artifact.id
    );
    let short_client = reqwest::Client::builder()
        .read_timeout(std::time::Duration::from_millis(80))
        .build()
        .unwrap();
    let timed_out = short_client
        .get(&url)
        .bearer_auth("master-secret")
        .send()
        .await;
    assert!(timed_out.is_err());

    let client = reqwest::Client::new();
    let (resp_a, resp_b) = tokio::join!(
        client.get(&url).bearer_auth("master-secret").send(),
        client.get(&url).bearer_auth("master-secret").send(),
    );
    let resp_a = resp_a.unwrap();
    let resp_b = resp_b.unwrap();
    assert_eq!(resp_a.status(), 200);
    assert_eq!(resp_b.status(), 200);
    assert!(resp_a.text().await.unwrap().contains("Resilient still"));
    assert!(resp_b.text().await.unwrap().contains("Resilient still"));

    assert_eq!(
        std::fs::read_to_string(&installs_log).unwrap().lines().count(),
        1
    );
    assert_eq!(
        std::fs::read_to_string(&shots_log).unwrap().lines().count(),
        1
    );

    server_handle.abort();
    std::fs::remove_dir_all(&data_dir).unwrap();
}

#[tokio::test]
async fn workers_http_contract_returns_expected_envelopes() {
    let (addr, _state, server_handle) = spawn_test_server("master-secret").await;
    let client = reqwest::Client::new();

    let setup_resp = client
        .post(format!("http://{addr}/api/hub/setup"))
        .bearer_auth("master-secret")
        .json(&json!({ "name": "Test Hub", "project_work": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(setup_resp.status(), 200);

    let list_resp = client
        .get(format!("http://{addr}/api/workers"))
        .bearer_auth("master-secret")
        .send()
        .await
        .unwrap();
    assert_eq!(list_resp.status(), 200);
    let list_body: Value = list_resp.json().await.unwrap();
    assert!(list_body["workers"].is_array(), "{list_body}");

    let sync_all_resp = client
        .post(format!("http://{addr}/api/workers/sync-all"))
        .bearer_auth("master-secret")
        .json(&json!({ "include_mcp_secrets": false }))
        .send()
        .await
        .unwrap();
    assert_eq!(sync_all_resp.status(), 200);
    let sync_all_body: Value = sync_all_resp.json().await.unwrap();
    assert!(sync_all_body["results"].is_array(), "{sync_all_body}");
    assert!(sync_all_body["workers"].is_array(), "{sync_all_body}");

    server_handle.abort();
}

#[test]
fn legacy_upgrade_preserves_data_across_restarts_without_starting_to_sync() {
    use rusqlite::Connection;
    use std::fs;
    use uuid::Uuid;
    let tmp = std::env::temp_dir().join(format!("roger-upgrade-no-sync-{}", Uuid::new_v4()));
    fs::create_dir_all(&tmp).unwrap();
    let db_path = tmp.join("clankers.db");
    {
        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE projects (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                path TEXT NOT NULL,
                color TEXT NOT NULL DEFAULT '#1884fc',
                default_branch TEXT,
                default_use_worktree INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            INSERT INTO projects VALUES
                ('proj_1', 'roger', 'Main app', '/tmp/roger', '#1884fc', 'main', 0, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');

            CREATE TABLE chats (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                model TEXT NOT NULL DEFAULT 'neon',
                project_id TEXT,
                pinned INTEGER NOT NULL DEFAULT 0,
                is_orchestrator INTEGER NOT NULL DEFAULT 0,
                last_message_preview TEXT NOT NULL DEFAULT '',
                last_message_at TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            INSERT INTO chats VALUES
                ('chat_orch', 'Orchestrator', 'neon', NULL, 0, 1, 'Hello', '2026-01-05T00:00:00Z', '2026-01-01T00:00:00Z', '2026-01-05T00:00:00Z');

            CREATE TABLE chat_messages (
                id TEXT PRIMARY KEY,
                chat_id TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL DEFAULT '',
                model TEXT,
                attachments_json TEXT NOT NULL DEFAULT '[]',
                created_at TEXT NOT NULL
            );
            INSERT INTO chat_messages VALUES
                ('cm_1', 'chat_orch', 'user', 'Build widgets', 'neon', '[]', '2026-01-05T00:00:00Z');

            CREATE TABLE orch_tasks (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                goal TEXT NOT NULL DEFAULT '',
                status TEXT NOT NULL DEFAULT 'queued',
                project_id TEXT,
                branch TEXT,
                worktree_path TEXT,
                agent_id TEXT NOT NULL DEFAULT 'agy',
                model TEXT NOT NULL DEFAULT 'gemini-4-neon-high',
                latest_summary TEXT NOT NULL DEFAULT '',
                current_activity TEXT,
                error TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            INSERT INTO orch_tasks VALUES
                ('otask_1', 'Ship dark mode', 'Add dark mode', 'paused', 'proj_1', 'feat/dark', NULL, 'agy', 'gemini-4-neon-high', 'In progress', NULL, NULL, '2026-01-02T00:00:00Z', '2026-01-02T01:00:00Z');

            CREATE TABLE orch_task_messages (
                id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL DEFAULT '',
                thoughts_json TEXT NOT NULL DEFAULT '[]',
                tool_calls_json TEXT NOT NULL DEFAULT '[]',
                created_at TEXT NOT NULL
            );
            INSERT INTO orch_task_messages VALUES
                ('omsg_1', 'otask_1', 'user', 'Add dark mode', '[]', '[]', '2026-01-02T00:00:00Z');

            CREATE TABLE orch_decisions (
                id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                title TEXT NOT NULL,
                question TEXT NOT NULL,
                summary TEXT NOT NULL DEFAULT '',
                options_json TEXT NOT NULL DEFAULT '[]',
                status TEXT NOT NULL DEFAULT 'pending',
                answer TEXT,
                created_at TEXT NOT NULL,
                resolved_at TEXT
            );
            INSERT INTO orch_decisions VALUES
                ('odec_1', 'otask_1', 'Default theme', 'Dark by default?', '', '[]', 'pending', NULL, '2026-01-02T00:05:00Z', NULL);

            CREATE TABLE orch_artifacts (
                id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                decision_id TEXT,
                kind TEXT NOT NULL,
                title TEXT NOT NULL,
                path TEXT,
                content TEXT,
                created_at TEXT NOT NULL
            );
            INSERT INTO orch_artifacts VALUES
                ('oart_1', 'otask_1', NULL, 'doc', 'Spec', NULL, '# Dark mode', '2026-01-02T00:03:00Z');",
        )
        .unwrap();
    }

    for _ in 0..3 {
        let db = Database::open(&tmp).unwrap();
        let sync_objects: Vec<(String, String)> = db
            .with_conn(|conn| {
                let mut stmt = conn
                    .prepare(
                        "SELECT type, name FROM sqlite_master
                         WHERE type IN ('table', 'trigger') AND lower(name) LIKE '%sync%' AND name != 'sync_machines'
                         ORDER BY type, name",
                    )
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map_err(|e| e.to_string())?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| e.to_string());
                rows
            })
            .unwrap();
        assert!(
            sync_objects.is_empty(),
            "no sync tables or triggers should exist without a hub, found: {sync_objects:?}"
        );
        assert_eq!(db.list_projects().unwrap().len(), 1);
        assert_eq!(db.get_active_orchestrator_chat().unwrap().unwrap().id, "chat_orch");
        assert_eq!(db.list_messages("chat_orch").unwrap().len(), 1);
        let tasks = crate::coordination::orchestrator::store::list_tasks(&db, None, None, None).unwrap();
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].id, "otask_1");
        assert_eq!(tasks[0].ticket_number, 1);
        assert_eq!(
            crate::coordination::orchestrator::store::list_task_messages(&db, "otask_1")
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            crate::coordination::orchestrator::store::list_decisions(&db, Some("otask_1"))
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            crate::coordination::orchestrator::store::list_artifacts(&db, Some("otask_1"))
                .unwrap()
                .len(),
            1
        );
        assert!(db
            .with_conn(|conn| crate::coordination::orchestrator::home::away_home(conn, "otask_1"))
            .unwrap()
            .is_none());
        assert!(db
            .with_conn(|conn| crate::coordination::orchestrator::home::machine_name(conn, "other"))
            .unwrap()
            .is_none());
    }

    let db = Database::open(&tmp).unwrap();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sync_machines (id, name) VALUES ('mac-2', 'mini')",
            [],
        )
        .map_err(|e| e.to_string())?;
        conn.execute(
            "UPDATE orch_tasks SET home_machine_id = 'mac-2' WHERE id = 'otask_1'",
            [],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    })
    .unwrap();
    let away = db
        .with_conn(|conn| crate::coordination::orchestrator::home::away_home(conn, "otask_1"))
        .unwrap()
        .unwrap();
    assert_eq!(away.machine, "mac-2");
    assert_eq!(away.name, "mini");
    assert_eq!(
        crate::coordination::orchestrator::store::get_task(&db, "otask_1")
            .unwrap()
            .unwrap()
            .node_name
            .as_deref(),
        Some("mini")
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn a_key_the_agent_prints_never_reaches_the_stream_or_its_artifacts() {
    let (addr, state, server_handle) = spawn_test_server("").await;
    std::env::set_var("MOCK_ACP_FAST", "1");
    let task = crate::coordination::orchestrator::store::create_task(
        &state.db,
        crate::coordination::orchestrator::store::CreateOrchTaskParams {
            title: "Use a key".into(),
            goal: "Use a key".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let value = "fake-demo-key-value-0001";

    let (tx, mut rx) = mpsc::channel::<AcpStreamEvent>(64);
    let (_cancel_tx, cancel_rx) = oneshot::channel::<()>();
    let req = AcpTurnRequest {
        chat_id: task.id.clone(),
        agent_id: "mock".into(),
        model: Some("mock-default".into()),
        project: None,
        workspace_override: None,
        branch: None,
        extra_dirs: Vec::new(),
        history: vec![mock_user_message("m1", &task.id, "Go\nprintenv: DEMO_API_KEY")],
        context_block: String::new(),
        settings: AppSettings::default(),
        attachments_dir: state.db.attachments_dir.clone(),
        env_overrides: [("DEMO_API_KEY".to_string(), value.to_string())].into(),
    };
    let manager = state.acp_manager.clone();
    let turn = tokio::spawn(async move { manager.stream_turn(req, tx, cancel_rx).await });
    let mut streamed = String::new();
    while let Some(event) = rx.recv().await {
        match event {
            AcpStreamEvent::Delta(text) => streamed.push_str(&text),
            other => assert!(!format!("{other:?}").contains(value)),
        }
    }
    turn.await.unwrap().unwrap();
    assert!(
        streamed.contains("DEMO_API_KEY=[secret:DEMO_API_KEY];"),
        "the agent should hold the key and only its marker should show: {}",
        streamed.replace(value, "<LEAKED>")
    );
    assert!(!streamed.contains(value));

    let token = state.session_tokens.mint(&task.id, "mock", "/tmp").token;
    let published = reqwest::Client::new()
        .post(format!("http://{addr}/mcp/orchestrator?role=task-worker"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "task_publish_artifact",
                "arguments": { "kind": "doc", "title": "Notes", "content": format!("key is {value}") }
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(published.status(), 200);
    let artifacts =
        crate::coordination::orchestrator::store::list_artifacts(&state.db, Some(&task.id)).unwrap();
    assert_eq!(artifacts.len(), 1);
    let stored = serde_json::to_string(&artifacts).unwrap();
    assert!(stored.contains("key is [secret:DEMO_API_KEY]"));
    assert!(!stored.contains(value));

    server_handle.abort();
}

#[tokio::test]
async fn a_turn_that_loses_its_connection_carries_on_in_the_same_session() {
    let (_addr, state, server_handle) = spawn_test_server("").await;
    std::env::set_var("MOCK_ACP_FAST", "1");
    let request = |chat_id: &str| AcpTurnRequest {
        chat_id: chat_id.into(),
        agent_id: "mock".into(),
        model: Some("mock-default".into()),
        project: None,
        workspace_override: None,
        branch: None,
        extra_dirs: Vec::new(),
        history: vec![mock_user_message("m1", chat_id, "trigger_connection_lost")],
        context_block: String::new(),
        settings: AppSettings::default(),
        attachments_dir: state.db.attachments_dir.clone(),
        env_overrides: Default::default(),
    };

    let (tx, mut rx) = mpsc::channel::<AcpStreamEvent>(64);
    let (_cancel_tx, cancel_rx) = oneshot::channel::<()>();
    let (manager, req) = (state.acp_manager.clone(), request("chat-reconnect"));
    let turn = tokio::spawn(async move { manager.stream_turn(req, tx, cancel_rx).await });
    let (mut reply, mut waits) = (String::new(), 0);
    while let Some(event) = rx.recv().await {
        match event {
            AcpStreamEvent::Delta(text) => reply.push_str(&text),
            AcpStreamEvent::Thought(text) if text.starts_with("Connection lost.") => waits += 1,
            _ => {}
        }
    }
    assert_eq!(turn.await.unwrap(), Ok(()));
    assert_eq!(waits, 1);
    let (_, resumed) = reply.split_once("(ENOTFOUND)\n\n").expect(&reply);
    assert!(!resumed.trim().is_empty(), "{reply}");

    let (tx, mut rx) = mpsc::channel::<AcpStreamEvent>(64);
    let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
    let (manager, req) = (state.acp_manager.clone(), request("chat-reconnect-stop"));
    let turn = tokio::spawn(async move { manager.stream_turn(req, tx, cancel_rx).await });
    let mut cancel_tx = Some(cancel_tx);
    let mut after_stop = Vec::new();
    while let Some(event) = rx.recv().await {
        match event {
            AcpStreamEvent::Thought(text) if text.starts_with("Connection lost.") => {
                cancel_tx.take().unwrap().send(()).unwrap();
            }
            AcpStreamEvent::Delta(text) if cancel_tx.is_none() => after_stop.push(text),
            _ => {}
        }
    }
    assert_eq!(turn.await.unwrap(), Ok(()));
    assert!(after_stop.is_empty(), "{after_stop:?}");

    server_handle.abort();
}

#[tokio::test]
async fn streamed_reply_blocks_never_run_together() {
    let (_addr, state, server_handle) = spawn_test_server("").await;
    let said = |id: &str, text: &str| {
        json!({
            "sessionUpdate": "agent_message_chunk",
            "messageId": id,
            "content": { "type": "text", "text": text }
        })
    };
    let thought = json!({
        "sessionUpdate": "agent_thought_chunk",
        "content": { "type": "text", "text": "" }
    });
    let tool = json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "tc-1",
        "title": "Read",
        "kind": "read",
        "status": "completed"
    });
    let assumed = || said("a", "My last answer assumed it.");
    let good_shape = || said("a", "That's a good shape");
    let cases = [
        (
            vec![assumed(), good_shape()],
            "My last answer assumed it. That's a good shape",
        ),
        (
            vec![assumed(), thought.clone(), good_shape()],
            "My last answer assumed it.\n\nThat's a good shape",
        ),
        (
            vec![assumed(), tool, good_shape()],
            "My last answer assumed it.\n\nThat's a good shape",
        ),
        (
            vec![assumed(), said("b", "That's a good shape")],
            "My last answer assumed it.\n\nThat's a good shape",
        ),
        (
            vec![said("a", "I **assumed it.**"), good_shape()],
            "I **assumed it.** That's a good shape",
        ),
        (
            vec![said("a", "I **assumed it."), said("a", "**That's a good shape")],
            "I **assumed it.** That's a good shape",
        ),
        (
            vec![assumed(), said("a", "**That's** a good shape")],
            "My last answer assumed it. **That's** a good shape",
        ),
        (
            vec![assumed(), said("a", "\n\nThat's a good shape")],
            "My last answer assumed it.\n\nThat's a good shape",
        ),
        (
            vec![said("a", "Call `System."), said("a", "Out` or https://a.b/c."), said("a", "Md")],
            "Call `System.Out` or https://a.b/c.Md",
        ),
        (
            vec![said("a", "A wo"), thought, said("a", "rd split in two")],
            "A word split in two",
        ),
    ];

    for (index, (updates, expected)) in cases.into_iter().enumerate() {
        let chat_id = format!("chat-blocks-{index}");
        let prompt = updates
            .iter()
            .map(|update| format!("stream_update: {update}"))
            .collect::<Vec<_>>()
            .join("\n");
        let request = AcpTurnRequest {
            chat_id: chat_id.clone(),
            agent_id: "mock".into(),
            model: Some("mock-default".into()),
            project: None,
            workspace_override: None,
            branch: None,
            extra_dirs: Vec::new(),
            history: vec![mock_user_message("m1", &chat_id, &prompt)],
            context_block: String::new(),
            settings: AppSettings::default(),
            attachments_dir: state.db.attachments_dir.clone(),
            env_overrides: Default::default(),
        };
        let (tx, mut rx) = mpsc::channel::<AcpStreamEvent>(64);
        let (_cancel_tx, cancel_rx) = oneshot::channel::<()>();
        state
            .acp_manager
            .stream_turn(request, tx, cancel_rx)
            .await
            .unwrap();
        let mut reply = String::new();
        while let Some(event) = rx.recv().await {
            if let AcpStreamEvent::Delta(text) = event {
                reply.push_str(&text);
            }
        }
        assert_eq!(reply, expected);
    }

    server_handle.abort();
}
