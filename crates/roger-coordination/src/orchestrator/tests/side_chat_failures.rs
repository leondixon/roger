use crate::orchestrator::store::{
    self, CreateOrchArtifactParams, CreateOrchDecisionParams, CreateOrchTaskParams,
};
use crate::orchestrator::types::{OrchArtifact, OrchDecision};
use crate::runtime::agent_registry::AgentRegistry;
use crate::state::AppState;
use crate::test_app::build_router;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;
use tokio::net::TcpListener;
use uuid::Uuid;

const FAILING_PROMPT: &str = "trigger_partial_failure";
const SAVED: &str =
    "_This reply was interrupted before it finished._\n\nPartial output before the failure";
const ERROR: &str = "Simulated failure partway";

struct Server {
    base: String,
    state: AppState,
    client: reqwest::Client,
    dir: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Server {
    async fn start() -> Self {
        let dir = std::env::temp_dir().join(format!("roger-side-fail-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = crate::db::Database::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();
        agents.register_fast_mock();
        let state = AppState::new_with_data_dir(db, agents, dir.clone(), 0);
        let app = build_router(state.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/api/orchestrator", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            base,
            state,
            client: reqwest::Client::new(),
            dir,
        }
    }

    async fn post(&self, path: &str, body: Value) -> String {
        let response = self
            .client
            .post(format!("{}{path}", self.base))
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = response.status();
        let text = response.text().await.unwrap();
        assert!(status.is_success(), "{path}: {status} {text}");
        text
    }

    async fn create_chat(&self, path: &str, body: Value) -> String {
        let created: Value = serde_json::from_str(&self.post(path, body).await).unwrap();
        created["side_chat"]["id"].as_str().unwrap().to_string()
    }

    fn plan(&self) -> (OrchDecision, OrchArtifact) {
        let db = &self.state.db;
        let task = store::create_task(
            db,
            CreateOrchTaskParams {
                title: "Plan it".into(),
                goal: "Plan it".into(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let decision = store::create_decision(
            db,
            CreateOrchDecisionParams {
                task_id: task.id.clone(),
                title: "The plan".into(),
                question: "Approve?".into(),
                kind: Some("plan".into()),
                ..Default::default()
            },
        )
        .unwrap();
        let artifact = store::create_artifact(
            db,
            CreateOrchArtifactParams {
                task_id: task.id,
                decision_id: Some(decision.id.clone()),
                kind: "spec".into(),
                title: "Plan".into(),
                path: None,
                content: Some("# Plan\n\n## PTY\nUse a worktree PTY.\n".into()),
                metadata: None,
            },
        )
        .unwrap();
        (decision, artifact)
    }
}

fn assert_saved_then_failed(sse: &str) {
    let done = sse.find("event: done").unwrap_or_else(|| panic!("not saved:\n{sse}"));
    let error = sse.find("event: error").unwrap_or_else(|| panic!("no error:\n{sse}"));
    assert!(done < error, "{sse}");
    assert!(sse[error..].contains(ERROR), "{sse}");
}

fn replies(messages: impl IntoIterator<Item = (String, String)>) -> Vec<String> {
    messages
        .into_iter()
        .filter(|(role, _)| role == "assistant")
        .map(|(_, content)| content)
        .collect()
}

#[tokio::test]
async fn a_standalone_chat_marks_a_reply_the_agent_did_not_finish() {
    let server = Server::start().await;
    let chat = server
        .create_chat("/side-chats", json!({ "model_override": "mock::mock-default" }))
        .await;
    let sse = server
        .post(
            &format!("/side-chats/{chat}/stream"),
            json!({ "content": FAILING_PROMPT }),
        )
        .await;
    assert_saved_then_failed(&sse);
    let saved = store::list_standalone_chat_messages(&server.state.db, &chat).unwrap();
    assert_eq!(replies(saved.into_iter().map(|m| (m.role, m.content))), [SAVED]);
}

#[tokio::test]
async fn a_decision_discussion_marks_a_reply_the_agent_did_not_finish() {
    let server = Server::start().await;
    let (decision, _) = server.plan();
    let sse = server
        .post(
            &format!("/decisions/{}/chat", decision.id),
            json!({ "content": FAILING_PROMPT }),
        )
        .await;
    assert_saved_then_failed(&sse);
    let saved = store::list_decision_chat_messages(&server.state.db, &decision.id, None).unwrap();
    assert_eq!(replies(saved.into_iter().map(|m| (m.role, m.content))), [SAVED]);
}

#[tokio::test]
async fn a_plan_chat_marks_a_reply_the_agent_did_not_finish() {
    let server = Server::start().await;
    let (decision, _) = server.plan();
    let chats = format!("/decisions/{}/side-chats", decision.id);
    let chat = server
        .create_chat(
            &chats,
            json!({ "highlight_text": "worktree PTY", "section_heading": "PTY" }),
        )
        .await;
    let sse = server
        .post(
            &format!("{chats}/{chat}/stream"),
            json!({ "content": FAILING_PROMPT, "attachments": [] }),
        )
        .await;
    assert_saved_then_failed(&sse);
    let saved = store::list_decision_chat_messages(&server.state.db, &decision.id, Some(&chat));
    let saved = saved.unwrap();
    assert_eq!(replies(saved.into_iter().map(|m| (m.role, m.content))), [SAVED]);
}

#[tokio::test]
async fn a_plan_chat_running_on_its_own_marks_a_reply_the_agent_did_not_finish() {
    let server = Server::start().await;
    let (decision, _) = server.plan();
    let chats = format!("/decisions/{}/side-chats", decision.id);
    let chat = server
        .create_chat(
            &chats,
            json!({ "highlight_text": "worktree PTY", "section_heading": "PTY" }),
        )
        .await;
    server
        .post(
            &format!("{chats}/{chat}/messages"),
            json!({ "content": FAILING_PROMPT, "attachments": [] }),
        )
        .await;
    let mut finished = None;
    for _ in 0..500 {
        let current = store::get_plan_side_chat(&server.state.db, &chat).unwrap().unwrap();
        if !current.working {
            finished = Some(current);
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let error = finished.expect("the turn ends").error.unwrap();
    assert!(error.contains(ERROR), "{error}");
    let saved = store::list_decision_chat_messages(&server.state.db, &decision.id, Some(&chat));
    let saved = saved.unwrap();
    assert_eq!(replies(saved.into_iter().map(|m| (m.role, m.content))), [SAVED]);
}

#[tokio::test]
async fn a_document_chat_marks_a_reply_the_agent_did_not_finish() {
    let server = Server::start().await;
    let (_, artifact) = server.plan();
    let chats = format!("/artifacts/{}/side-chats", artifact.id);
    let chat = server.create_chat(&chats, json!({ "title": "Check" })).await;
    let sse = server
        .post(
            &format!("{chats}/{chat}/stream"),
            json!({ "content": FAILING_PROMPT, "attachments": [], "quotes": [] }),
        )
        .await;
    assert_saved_then_failed(&sse);
    let saved = store::list_artifact_side_chat_messages(&server.state.db, &chat).unwrap();
    assert_eq!(replies(saved.into_iter().map(|m| (m.role, m.content))), [SAVED]);
}
