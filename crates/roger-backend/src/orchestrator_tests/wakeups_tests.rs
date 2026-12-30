use super::bus::spawn_dispatcher;
use super::types::OrchEvent;
use super::wakeups::delete_leftover_sessions;
use crate::db::Database;
use crate::coordination::state::AppState;
use crate::models::ChatMessage;
use crate::runtime::acp_manager::WAKEUP_SESSION_PREFIX;
use crate::runtime::agent_registry::{resolve_mock_acp_binary, AgentRegistry};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::broadcast;

const AUTH: &str = "wakeup-test-token";

struct Harness {
    state: AppState,
    base: String,
    chat_id: String,
    dir: PathBuf,
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Harness {
    async fn new(turn_limit: Option<Duration>) -> Self {
        resolve_mock_acp_binary().expect("run `cargo build --bin roger-mock-acp`");
        let dir = std::env::temp_dir().join(format!("roger-wakeup-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let db = Database::open_in_memory().unwrap();
        let mut settings = db.get_settings().unwrap();
        settings.execution_mode = "Off".into();
        settings.antigravity_working_dir = dir.to_string_lossy().to_string();
        db.save_settings(&settings).unwrap();
        let agents = AgentRegistry::open_in_temp().unwrap();
        let mut state = AppState::new_with_data_dir(db, agents, dir.join("data"), addr.port());
        if let Some(limit) = turn_limit {
            state.orchestrator.wakeup_turn_limit = limit;
        }
        let chat_id = state
            .db
            .create_orchestrator_chat("mock", "mock-default")
            .unwrap()
            .id;
        let app = crate::test_app::build_app(state.clone(), Arc::new(AUTH.to_string()));
        tokio::spawn(async move { axum::serve(listener, app).await });
        spawn_dispatcher(state.clone());
        Self {
            state,
            base: format!("http://{addr}"),
            chat_id,
            dir,
        }
    }

    fn wake(&self, error: &str) {
        self.state.orchestrator.queue_wakeup(OrchEvent::TaskFailed {
            task_id: "otask_gone".into(),
            title: "Background thread".into(),
            error: error.into(),
        });
    }

    async fn wakeup_sessions(&self) -> Vec<String> {
        let mut ids = self.state.acp_manager.live_chat_ids().await;
        ids.retain(|id| id.starts_with(WAKEUP_SESSION_PREFIX));
        ids
    }

    fn wakeup_rows(&self) -> i64 {
        self.state
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM acp_sessions WHERE chat_id GLOB 'wakeup_*'",
                    [],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())
            })
            .unwrap()
    }

    fn messages(&self) -> Vec<ChatMessage> {
        self.state.db.list_messages(&self.chat_id).unwrap()
    }

    async fn mcp_tool(&self, token: &str, role: &str, name: &str) -> (u16, Value) {
        let response = reqwest::Client::new()
            .post(format!("{}/mcp/orchestrator?role={role}", self.base))
            .bearer_auth(token)
            .json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": name, "arguments": {} }
            }))
            .send()
            .await
            .unwrap();
        (response.status().as_u16(), response.json().await.unwrap())
    }
}

async fn eventually(what: &str, mut done: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(30), async {
        while !done().await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

async fn next_status(events: &mut broadcast::Receiver<OrchEvent>) -> String {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let OrchEvent::WakeupStatus { text } = events.recv().await.unwrap() {
                return text;
            }
        }
    })
    .await
    .expect("no wakeup status")
}

#[tokio::test]
async fn a_user_message_runs_beside_a_slow_wakeup_in_its_own_session() {
    let harness = Harness::new(None).await;
    let mut events = harness.state.orchestrator.subscribe();
    let release = harness.dir.join("release");
    harness.wake(&format!("holdturn={}", release.display()));
    eventually("the wakeup session", async || harness.wakeup_rows() == 1).await;

    let sent = reqwest::Client::new()
        .post(format!(
            "{}/api/chats/{}/messages",
            harness.base, harness.chat_id
        ))
        .bearer_auth(AUTH)
        .json(&json!({ "content": "promptcheck please" }))
        .send()
        .await
        .unwrap();
    assert_eq!(sent.status(), 202);
    eventually("the user's reply", async || harness.messages().len() == 2).await;
    assert_eq!(harness.wakeup_sessions().await.len(), 1);

    let reply = harness.messages().remove(1).content;
    assert!(reply.contains("Prompt echo:") && reply.contains("promptcheck please"));
    assert!(!reply.contains("ORCHESTRATOR_EVENT_WAKEUP"), "{reply}");
    assert!(!reply.contains("holdturn"), "{reply}");

    let tokens = harness
        .state
        .session_tokens
        .tokens_for_chat_prefix(WAKEUP_SESSION_PREFIX);
    assert_eq!(tokens.len(), 1);
    let token = &tokens[0].token;
    let (status, listed) = harness.mcp_tool(token, "orchestrator", "task_list").await;
    assert_eq!(status, 200, "{listed}");
    assert_eq!(listed["result"]["isError"], false, "{listed}");
    let (_, asked) = harness
        .mcp_tool(token, "task-worker", "task_request_decision")
        .await;
    assert!(
        asked.to_string().contains("'task_id'"),
        "expected the caller to be let through to argument checks: {asked}"
    );

    std::fs::write(&release, "").unwrap();
    assert_eq!(next_status(&mut events).await, "Partial output while held");
    assert!(harness.wakeup_sessions().await.is_empty());
    assert_eq!(harness.wakeup_rows(), 0);
    assert!(harness.state.session_tokens.lookup(token).is_none());

    let messages = harness.messages();
    assert_eq!(messages.len(), 2, "{messages:?}");
    assert_eq!(messages[0].content, "promptcheck please");
    assert!(messages.iter().all(|m| !m.hidden));
}

#[tokio::test]
async fn an_overlong_wakeup_is_stopped_silently_and_the_next_batch_runs() {
    let harness = Harness::new(Some(Duration::from_secs(5))).await;
    let mut events = harness.state.orchestrator.subscribe();
    harness.wake("waitcancel");
    eventually("the stuck session", async || harness.wakeup_rows() == 1).await;
    let stuck = harness.wakeup_sessions().await;

    harness.wake("echo-mcp");
    let status = next_status(&mut events).await;
    assert!(status.starts_with("MCP_SERVERS="), "{status}");
    assert!(status.contains("role=orchestrator"), "{status}");

    assert!(!harness.wakeup_sessions().await.contains(&stuck[0]));
    assert!(harness.wakeup_sessions().await.is_empty());
    assert_eq!(harness.wakeup_rows(), 0);
    assert!(harness
        .state
        .session_tokens
        .tokens_for_chat_prefix(WAKEUP_SESSION_PREFIX)
        .is_empty());
    assert!(harness.messages().is_empty());
}

#[test]
fn leftover_wakeup_sessions_are_deleted() {
    let db = Database::open_in_memory().unwrap();
    db.with_conn(|conn| {
        conn.execute_batch(
            "INSERT INTO acp_sessions (chat_id, agent_id, cwd, session_id, updated_at)
             VALUES ('wakeup_1', 'mock', '/tmp', 's', ''), ('chat_1', 'mock', '/tmp', 's', '');",
        )
        .map_err(|e| e.to_string())
    })
    .unwrap();

    delete_leftover_sessions(&db);

    let left: String = db
        .with_conn(|conn| {
            conn.query_row("SELECT group_concat(chat_id) FROM acp_sessions", [], |r| {
                r.get(0)
            })
            .map_err(|e| e.to_string())
        })
        .unwrap();
    assert_eq!(left, "chat_1");
}
