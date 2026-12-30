use crate::app::ServerState;
use crate::coordination::orchestrator::store;
use crate::db::Database;
use crate::integrations::slack::test_stub::{spawn, Stub};
use crate::integrations::slack::*;
use crate::models::{AppSettings, ApprovalDecisionReq, ApprovalRequestRecord, CreateChatReq};
use crate::runtime::agent_registry::AgentRegistry;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinHandle;

fn user_settings() -> AppSettings {
    AppSettings {
        slack_user_token: "xoxp-test".into(),
        ..Default::default()
    }
}

fn bot_settings() -> AppSettings {
    AppSettings {
        slack_bot_token: "xoxb-test-token".into(),
        ..Default::default()
    }
}

// ------------------------------------------------------------------------
// Through the server
// ------------------------------------------------------------------------

struct Server {
    base: String,
    state: ServerState,
    stub: Stub,
    handles: [JoinHandle<()>; 2],
}

impl Drop for Server {
    fn drop(&mut self) {
        self.handles.iter().for_each(JoinHandle::abort);
    }
}

async fn server(settings: AppSettings) -> Server {
    let (ext, stub, stub_handle) = spawn().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let db = Database::open_in_memory().unwrap();
    db.save_settings(&settings).unwrap();
    let agents = AgentRegistry::open_in_temp().unwrap();
    let mut state = ServerState::new(db, agents, addr.port());
    state.external = ext;
    let app = crate::server::build_app(state.clone(), Arc::new(String::new()));
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    Server {
        base: format!("http://{addr}"),
        state,
        stub,
        handles: [handle, stub_handle],
    }
}

impl Server {
    fn token(&self, chat_id: &str) -> String {
        self.state
            .session_tokens
            .mint(chat_id, "claude", "/tmp")
            .token
    }

    /// Calls an MCP tool as an agent; returns (is_error, text).
    fn mcp(&self, token: &str, tool: &str, arguments: Value) -> JoinHandle<(bool, String)> {
        let request = reqwest::Client::new()
            .post(format!("{}/mcp/integrations", self.base))
            .bearer_auth(token)
            .json(&json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": { "name": tool, "arguments": arguments }
            }));
        tokio::spawn(async move {
            let value: Value = request.send().await.unwrap().json().await.unwrap();
            (
                value["result"]["isError"].as_bool().unwrap(),
                value["result"]["content"][0]["text"]
                    .as_str()
                    .unwrap()
                    .to_string(),
            )
        })
    }

    fn read(&self, token: &str, channel: &str) -> JoinHandle<(bool, String)> {
        self.mcp(token, "slack_history", json!({ "channel": channel }))
    }

    fn http_read(&self, token: Option<&str>, channel: &str) -> JoinHandle<u16> {
        let mut request = reqwest::Client::new().get(format!(
            "{}/api/integrations/slack/channels/{channel}/history",
            self.base
        ));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        tokio::spawn(async move { request.send().await.unwrap().status().as_u16() })
    }

    fn agent_post(&self, chat_id: &str, channel: &str, text: &str) -> JoinHandle<(bool, String)> {
        self.mcp(
            &self.token(chat_id),
            "slack_post",
            json!({ "channel": channel, "text": text }),
        )
    }

    async fn watched_threads(&self) -> Vec<Value> {
        let body: Value = reqwest::get(format!("{}/api/orchestrator/slack-threads", self.base))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        body["threads"].as_array().unwrap().clone()
    }

    async fn pending(&self) -> ApprovalRequestRecord {
        for _ in 0..1000 {
            if let Some(record) = self.state.approval_gate.list_pending().await.pop() {
                return record;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        panic!("no approval was requested");
    }

    async fn decide(&self, id: &str, decision: &str, edited_payload: Option<Value>) {
        self.state
            .approval_gate
            .resolve(
                id,
                ApprovalDecisionReq {
                    decision: decision.into(),
                    edited_payload,
                    reason: None,
                },
            )
            .await
            .unwrap();
    }

    fn prompts(&self) -> usize {
        self.state.db.list_approval_records(100).unwrap().len()
    }

    fn history_reads(&self) -> usize {
        self.stub
            .lock()
            .unwrap()
            .calls_to("conversations.history")
            .len()
    }
}

#[tokio::test]
async fn test_dm_gate_asks_once_per_chat() {
    let server = server(user_settings()).await;
    let token = server.token("chat-a");

    let read = server.read(&token, "D01SAM00001");
    let prompt = server.pending().await;
    assert_eq!(prompt.action, "slack.dm_access");
    assert_eq!(prompt.source, "slack");
    assert_eq!(prompt.chat_id.as_deref(), Some("chat-a"));
    assert_eq!(
        prompt.payload,
        json!({
            "conversation": { "id": "D01SAM00001", "label": "Sam Smith", "kind": "dm" },
            "scope": "chat"
        })
    );
    assert_eq!(server.history_reads(), 0);
    server.decide(&prompt.id, "approve", None).await;
    assert!(!read.await.unwrap().0);

    // The grant covers every DM and group DM, over both entry points.
    assert!(!server.read(&token, "C09GROUP001").await.unwrap().0);
    assert_eq!(
        server.http_read(Some(&token), "D03CONN0001").await.unwrap(),
        200
    );
    assert_eq!(server.prompts(), 1);
    assert!(server
        .state
        .db
        .has_approved_approval("chat-a", DM_ACCESS_ACTION)
        .unwrap());

    // Another chat asks again; a group DM with a channel-like ID is still gated.
    let other = server.token("chat-b");
    let read = server.http_read(Some(&other), "C09GROUP001");
    let prompt = server.pending().await;
    assert_eq!(prompt.payload["conversation"]["kind"], "group_dm");
    assert_eq!(prompt.payload["conversation"]["label"], "Sam Smith, Priya");
    let reads = server.history_reads();
    server.decide(&prompt.id, "reject", None).await;
    assert_eq!(read.await.unwrap(), 403);
    assert_eq!(server.history_reads(), reads);

    let read = server.read(&other, "D01SAM00001");
    let prompt = server.pending().await;
    server.decide(&prompt.id, "reject", None).await;
    let (is_error, text) = read.await.unwrap();
    assert!(is_error && text.contains("Do not try again"), "{text}");
    assert_eq!(server.prompts(), 3);

    // The user's own requests and ordinary channels are never gated.
    assert_eq!(server.http_read(None, "D01SAM00001").await.unwrap(), 200);
    assert!(!server.read(&other, "#engineering").await.unwrap().0);
    assert!(!server.read(&other, "C02OPS00001").await.unwrap().0);
    assert_eq!(server.prompts(), 3);
}

#[tokio::test]
async fn test_simultaneous_dm_reads_share_one_prompt() {
    let server = server(user_settings()).await;
    for (chat, decision, refused, blocked_elsewhere) in [
        ("chat-yes", "approve", false, true),
        ("chat-no", "reject", true, false),
    ] {
        let token = server.token(chat);
        let before = server.prompts();
        let infos = server
            .stub
            .lock()
            .unwrap()
            .calls_to("conversations.info")
            .len();
        let first = server.read(&token, "D01SAM00001");
        let second = server.read(&token, "D03CONN0001");
        let prompt = server.pending().await;
        while server
            .stub
            .lock()
            .unwrap()
            .calls_to("conversations.info")
            .len()
            < infos + 2
        {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(server.state.approval_gate.list_pending().await.len(), 1);
        if blocked_elsewhere {
            assert!(
                !server
                    .read(&server.token("chat-free"), "C01-ENG")
                    .await
                    .unwrap()
                    .0
            );
        }
        server.decide(&prompt.id, decision, None).await;
        assert_eq!(first.await.unwrap().0, refused);
        assert_eq!(second.await.unwrap().0, refused);
        assert_eq!(server.prompts(), before + 1);
    }
}

#[tokio::test]
async fn test_dm_gate_fails_closed() {
    let server = server(user_settings()).await;
    let token = server.token("chat-a");
    let (is_error, text) = server.read(&token, "C0NOFLAGS01").await.unwrap();
    assert!(is_error && text.contains("not read"), "{text}");
    server
        .stub
        .lock()
        .unwrap()
        .failures
        .insert("conversations.info", ("missing_scope", Some("mpim:read")));
    let (is_error, text) = server.read(&token, "C09GROUP001").await.unwrap();
    assert!(is_error && text.contains("mpim:read"), "{text}");
    assert!(server.read(&server.token(""), "C01-ENG").await.unwrap().0);
    assert_eq!(server.history_reads(), 0);
    assert_eq!(server.prompts(), 0);
}

#[tokio::test]
async fn test_old_bot_token_without_info_scope_still_reads_channels() {
    let server = server(bot_settings()).await;
    server.stub.lock().unwrap().failures.insert(
        "conversations.info",
        ("missing_scope", Some("channels:read")),
    );
    let token = server.token("chat-a");
    assert!(!server.read(&token, "C01-ENG").await.unwrap().0);
    assert_eq!(server.prompts(), 0);

    let read = server.read(&token, "D01SAM00001");
    let prompt = server.pending().await;
    assert_eq!(prompt.payload["conversation"]["label"], "D01SAM00001");
    server.decide(&prompt.id, "reject", None).await;
    assert!(read.await.unwrap().0);
}

#[tokio::test]
async fn test_approval_can_change_text_but_not_inject_a_thread() {
    let server = server(user_settings()).await;
    let token = server.token("chat-a");
    let edited = json!({ "channel": "C01-ENG", "text": "edited", "thread_ts": "9.9" });

    let post = server.mcp(
        &token,
        "slack_post",
        json!({ "channel": "#engineering", "text": "draft" }),
    );
    let prompt = server.pending().await;
    assert_eq!(prompt.summary, "Post as you to #engineering");
    assert_eq!(prompt.payload["recipient"]["label"], "engineering");
    server
        .decide(&prompt.id, "approve", Some(edited.clone()))
        .await;
    assert!(!post.await.unwrap().0);

    let request = reqwest::Client::new()
        .post(format!("{}/api/integrations/slack/messages", server.base))
        .bearer_auth(&token)
        .json(&json!({ "channel": "engineering", "text": "draft" }));
    let post = tokio::spawn(async move { request.send().await.unwrap().status().as_u16() });
    let prompt = server.pending().await;
    server.decide(&prompt.id, "approve", Some(edited)).await;
    assert_eq!(post.await.unwrap(), 200);

    let sent = server.stub.lock().unwrap().calls_to("chat.postMessage");
    assert_eq!(sent.len(), 2);
    for call in sent {
        assert_eq!(call.params["channel"], "C01-ENG");
        assert_eq!(call.params["text"], "edited");
        assert!(!call.params.contains_key("thread_ts"));
    }
}

#[tokio::test]
async fn test_approval_can_redirect_a_reply_as_a_new_message() {
    let server = server(user_settings()).await;
    let token = server.token("chat-a");
    let post = server.mcp(
        &token,
        "slack_post",
        json!({ "channel": "#engineering", "text": "Hi <@U02SAM00001>", "thread_ts": "1.2" }),
    );
    let prompt = server.pending().await;
    assert_eq!(prompt.payload["text"], "Hi @Sam Smith");
    assert_eq!(
        prompt.payload["mentions"],
        json!([{ "id": "U02SAM00001", "name": "Sam Smith" }])
    );
    let mut edited = prompt.payload.clone();
    edited["channel"] = json!("C02OPS00001");
    server.decide(&prompt.id, "approve", Some(edited)).await;

    let (is_error, text) = post.await.unwrap();
    assert!(!is_error, "{text}");
    let response: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(response["edited"], true);
    assert_eq!(response["channel_changed"], true);
    assert_eq!(response["sent_to"], "#Alpha-ops");

    let sent = server.stub.lock().unwrap().calls_to("chat.postMessage");
    assert_eq!(sent[0].params["channel"], "C02OPS00001");
    assert_eq!(sent[0].params["text"], "Hi <@U02SAM00001>");
    assert!(!sent[0].params.contains_key("thread_ts"));
}

#[test]
fn test_mentions_survive_being_shown_by_name() {
    let mention = |id: &str, name: &str| SlackMention {
        id: id.into(),
        name: name.into(),
    };
    let mentions = [mention("U1", "Kate"), mention("U2", "Kate Cleavely")];
    let raw = "<@U2> and <@U1|kate>, mail a@Kate.com, not @Katelyn <@U9>";
    let shown = show_mentions(raw, &mentions);
    assert_eq!(
        shown,
        "@Kate Cleavely and @Kate, mail a@Kate.com, not @Katelyn <@U9>"
    );
    assert_eq!(
        restore_mentions(&shown, &mentions),
        "<@U2> and <@U1>, mail a@Kate.com, not @Katelyn <@U9>"
    );
}

#[tokio::test]
async fn test_rejection_tells_the_agent_where_attached_files_are() {
    let server = server(user_settings()).await;
    let token = server.token("chat-a");
    let post = server.mcp(
        &token,
        "slack_post",
        json!({ "channel": "#engineering", "text": "draft" }),
    );
    let prompt = server.pending().await;
    let status = reqwest::Client::new()
        .post(format!(
            "{}/api/approvals/{}/respond",
            server.base, prompt.id
        ))
        .json(&json!({
            "decision": "reject",
            "reason": "Use this screenshot",
            "attachments": [{
                "id": "a1", "filename": "a1.png", "original_name": "shot.png",
                "mime": "image/png", "size": 1, "url": "/api/attachments/a1.png",
                "is_image": true, "created_at": "2026-01-01T00:00:00Z"
            }]
        }))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status.as_u16(), 200);
    let (is_error, text) = post.await.unwrap();
    assert!(is_error, "{text}");
    assert!(text.contains("Use this screenshot"), "{text}");
    assert!(text.contains("[Attached files: shot.png ("), "{text}");
    assert!(server.stub.lock().unwrap().calls_to("chat.postMessage").is_empty());
}

#[tokio::test]
async fn test_agents_cannot_attach_slack_context() {
    let server = server(user_settings()).await;
    let chat = server
        .state
        .db
        .create_chat(CreateChatReq::default())
        .unwrap();
    let status = reqwest::Client::new()
        .post(format!("{}/api/chats/{}/messages", server.base, chat.id))
        .bearer_auth(server.token("chat-a"))
        .json(&json!({
            "content": "read this",
            "context_items": [{
                "id": "ctx", "kind": "slack", "ref_id": "D01SAM00001", "title": "Sam"
            }]
        }))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status.as_u16(), 403);
    assert!(server.stub.lock().unwrap().calls.is_empty());
}

#[tokio::test]
async fn test_settings_only_save_usable_user_tokens() {
    let server = server(bot_settings()).await;
    let client = reqwest::Client::new();
    let patch = |body: Value| {
        let request = client
            .patch(format!("{}/api/settings", server.base))
            .json(&body);
        async move {
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            (status, response.json::<Value>().await.unwrap())
        }
    };
    for (body, expected) in [
        (
            json!({ "slack_user_token": "xoxb-secret" }),
            "That's a bot token",
        ),
        (
            json!({ "slack_user_token": "xapp-secret" }),
            "app-level token",
        ),
        (json!({ "slack_user_token": "secret" }), "starts with xoxp-"),
        (
            json!({ "slack_user_token": "xoxp-revoked" }),
            "token_revoked",
        ),
        (
            json!({ "slack_bot_token": "xoxb-secret" }),
            "instead of a bot token",
        ),
    ] {
        let mut body = body;
        body["user_name"] = json!("Not Saved");
        let (status, reply) = patch(body).await;
        let error = reply["error"].as_str().unwrap();
        assert_eq!(status, 400);
        assert!(error.contains(expected), "{error}");
        assert!(!error.contains("secret") && !error.contains("xoxp-revoked"));
    }
    let saved = server.state.db.get_settings().unwrap();
    assert_eq!(saved.slack_user_token, "");
    assert_eq!(saved.slack_bot_token, "xoxb-test-token");
    assert_ne!(saved.user_name, "Not Saved");

    let (status, reply) = patch(json!({
        "slack_user_token": "  xoxp-good  ",
        "slack_bot_token": "xoxb-test-token"
    }))
    .await;
    assert_eq!(status, 200);
    assert_eq!(reply["slack_user_token"], "xoxp-good");

    server
        .stub
        .lock()
        .unwrap()
        .failures
        .insert("auth.test", ("fatal_error", None));
    assert_eq!(
        patch(json!({ "slack_user_token": "xoxp-offline" })).await.0,
        200
    );
    let (status, reply) = patch(json!({ "slack_user_token": "", "slack_bot_token": "" })).await;
    assert_eq!(status, 200);
    assert_eq!(reply["slack_user_token"], "");
    assert_eq!(reply["slack_bot_token"], "");
}

#[tokio::test]
async fn only_messages_slack_accepted_are_watched() {
    let server = server(user_settings()).await;
    let task_id = store::create_task(
        &server.state.db,
        store::CreateOrchTaskParams {
            title: "Exports".into(),
            goal: "Plan exports".into(),
            work_key: Some("ENG-179".into()),
            ..Default::default()
        },
    )
    .unwrap()
    .id;

    let call = server.agent_post(&task_id, "U02SAM00001", "Who owns the export format?");
    let prompt = server.pending().await;
    server.decide(&prompt.id, "reject", None).await;
    call.await.unwrap();
    assert!(server.watched_threads().await.is_empty());

    server
        .stub
        .lock()
        .unwrap()
        .failures
        .insert("chat.postMessage", ("not_in_channel", None));
    let call = server.agent_post(&task_id, "U02SAM00001", "Who owns the export format?");
    let prompt = server.pending().await;
    server.decide(&prompt.id, "approve", None).await;
    call.await.unwrap();
    assert!(server.watched_threads().await.is_empty());

    server.stub.lock().unwrap().failures.clear();
    let call = server.agent_post(&task_id, "U02SAM00001", "Who owns the export format?");
    let prompt = server.pending().await;
    server.decide(&prompt.id, "approve", None).await;
    call.await.unwrap();
    let rows = server.watched_threads().await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["channel_id"], "D01SAM00001");
    assert_eq!(rows[0]["channel_kind"], "dm");
    assert_eq!(rows[0]["task_id"], task_id.as_str());
    assert_eq!(rows[0]["work_key"], "ENG-179");
    assert_eq!(rows[0]["subject"], "Who owns the export format?");
    assert_eq!(rows[0]["unread_count"], 0);
    assert!(rows[0]["permalink"].is_string());
}
#[tokio::test]
async fn a_redirected_post_watches_where_it_really_went() {
    let server = server(user_settings()).await;
    let call = server.agent_post("chat-a", "#engineering", "<@U02SAM00001> who pays?");
    let prompt = server.pending().await;
    let mut edited = prompt.payload.clone();
    edited["channel"] = json!("C02OPS00001");
    server.decide(&prompt.id, "approve", Some(edited)).await;
    call.await.unwrap();

    let rows = server.watched_threads().await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["channel_id"], "C02OPS00001");
    assert_eq!(rows[0]["channel_label"], "Alpha-ops");
    assert_eq!(rows[0]["channel_kind"], "private_channel");
    assert_eq!(rows[0]["subject"], "@Sam Smith who pays?");
}
