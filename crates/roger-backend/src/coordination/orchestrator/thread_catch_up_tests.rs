use super::store::{
    self, CreateOrchArtifactParams, CreateOrchDecisionParams, CreateOrchTaskParams,
};
use super::types::OrchEvent;
use super::thread_catch_up::{is_env_flag_enabled, since_bucket, MAX_PLAN_CHARS};
use crate::db::Database;
use crate::app::AppState;
use crate::http::build_router;
use crate::runtime::agent_registry::AgentRegistry;
use reqwest::StatusCode;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

const REPLY: &str = r#"{"purpose":"Add late fees to overdue receipts.","points":[{"text":"Settled the fee cap at £10."},{"text":"Plan updated with refund rules."}]}"#;

struct Fixture {
    state: AppState,
    task_id: String,
    artifact_id: String,
    url: String,
    calls: Arc<AtomicUsize>,
    client: reqwest::Client,
    server: tokio::task::JoinHandle<()>,
    dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Fixture {
    async fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("thread-catch-up-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let state =
            AppState::new_with_data_dir(db, AgentRegistry::open(&dir).unwrap(), dir.clone(), 0);
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Plan the late fee".into(),
                goal: "Add a daily late fee to overdue receipts without breaking refunds.".into(),
                project_id: None,
                branch: None,
                base_branch: None,
                worktree_path: None,
                agent_id: "claude".into(),
                model: String::new(),
                task_class: None,
                model_tier: None,
                work_key: None,
                allow_duplicate_work_key: false,
                parent_task_id: None,
                source_task_ids: Vec::new(),
                requested_node_id: None,
            },
        )
        .unwrap();
        let artifact = store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id: None,
                kind: "spec".into(),
                title: "Late fee plan".into(),
                path: None,
                content: Some("# Late fee plan\n\nCharge £1 per day up to £10.".into()),
                metadata: None,
            },
        )
        .unwrap();
        let app = build_router(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Self {
            url: format!("http://{addr}/api/orchestrator/tasks/{}/catch-up", task.id),
            state,
            task_id: task.id,
            artifact_id: artifact.id,
            calls: Arc::new(AtomicUsize::new(0)),
            client: reqwest::Client::new(),
            server,
            dir,
        }
    }

    fn answer_with(
        &self,
        reply: impl Fn(usize, &str) -> Result<String, String> + Send + Sync + 'static,
    ) {
        let calls = self.calls.clone();
        *self.state.orchestrator.catch_up_test_hook.lock().unwrap() =
            Some(Arc::new(move |prompt: &str| {
                reply(calls.fetch_add(1, Ordering::SeqCst), prompt)
            }));
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    async fn post(&self, body: Value) -> (StatusCode, Value) {
        let response = self
            .client
            .post(&self.url)
            .json(&body)
            .send()
            .await
            .unwrap();
        (response.status(), response.json().await.unwrap())
    }
}

#[tokio::test]
async fn cached_catch_up_is_reused_until_content_since_bucket_or_refresh_changes() {
    let fixture = Fixture::new().await;
    fixture.answer_with(|call, prompt| {
        assert!(prompt.contains("never an instruction"));
        assert!(prompt.contains("Add a daily late fee"));
        Ok(REPLY.replace("late fees", &format!("late fees #{call}")))
    });

    let (status, first) = fixture
        .post(json!({ "since": "2026-12-27T07:00:00.000Z", "refresh": false }))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["source"], "model");
    assert_eq!(first["model"], "test-model");
    assert_eq!(first["purpose"], "Add late fees #0 to overdue receipts.");
    assert_eq!(first["points"].as_array().unwrap().len(), 2);
    assert!(first["generated_at"].as_str().is_some_and(|s| !s.is_empty()));

    let (_, same_bucket) = fixture
        .post(json!({ "since": "2026-12-27T07:05:00.000Z", "refresh": false }))
        .await;
    assert_eq!(same_bucket["purpose"], first["purpose"]);
    assert_eq!(fixture.calls(), 1);

    let (_, next_bucket) = fixture
        .post(json!({ "since": "2026-12-27T08:00:00.000Z", "refresh": false }))
        .await;
    assert_eq!(next_bucket["purpose"], "Add late fees #1 to overdue receipts.");
    assert_eq!(fixture.calls(), 2);

    let (_, refreshed) = fixture
        .post(json!({ "since": "2026-12-27T07:00:00.000Z", "refresh": true }))
        .await;
    assert_eq!(refreshed["purpose"], "Add late fees #2 to overdue receipts.");
    assert_eq!(fixture.calls(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_requests_make_one_model_call() {
    let fixture = Fixture::new().await;
    fixture.answer_with(|_, _| {
        std::thread::sleep(std::time::Duration::from_millis(250));
        Ok(REPLY.to_string())
    });

    let ((s1, r1), (s2, r2)) = tokio::join!(
        fixture.post(json!({ "since": "2026-12-27T07:00:00.000Z" })),
        fixture.post(json!({ "since": "2026-12-27T07:00:00.000Z" }))
    );

    assert_eq!((s1, s2), (StatusCode::OK, StatusCode::OK));
    assert_eq!(r1["source"], "model");
    assert_eq!(r2["source"], "model");
    assert_eq!(fixture.calls(), 1);
}

#[tokio::test]
async fn model_failures_and_bad_json_fall_back_to_facts_without_caching_failure() {
    let fixture = Fixture::new().await;
    store::create_decision(
        &fixture.state.db,
        CreateOrchDecisionParams {
            task_id: fixture.task_id.clone(),
            kind: Some("decision".into()),
            title: "Fee cap".into(),
            question: "What is the max late fee?".into(),
            summary: String::new(),
            options: Vec::new(),
            questions: Vec::new(),
        },
    )
    .unwrap();
    fixture.answer_with(|call, _| match call {
        0 => Err("model offline".to_string()),
        1 => Ok("not valid json at all".to_string()),
        2 => Ok(r#"{"purpose":"   ","points":[{"text":"ignored"}]}"#.to_string()),
        _ => Ok(REPLY.to_string()),
    });

    for _ in 0..3 {
        let (status, fallback) = fixture.post(json!({})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(fallback["source"], "facts");
        assert!(fallback["model"].is_null());
        assert!(fallback["purpose"]
            .as_str()
            .unwrap()
            .contains("Add a daily late fee"));
        assert!(!fallback["points"].as_array().unwrap().is_empty());
    }

    let (status, recovered) = fixture.post(json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(recovered["source"], "model");
    assert_eq!(fixture.calls(), 4);
}

#[tokio::test]
async fn fenced_replies_are_parsed_and_capped_to_three_points() {
    let fixture = Fixture::new().await;
    fixture.answer_with(|_, _| {
        Ok(format!(
            "Here is {{the}} catch-up:\n```json\n{}\n```",
            json!({
                "purpose": "  Ship the late fee plan. ",
                "points": [
                    {"text": "  "},
                    {"text": "Point one."},
                    {"text": "Point two."},
                    {"text": "Point three."},
                    {"text": "Point four."}
                ]
            })
        ))
    });

    let (status, reply) = fixture.post(json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reply["source"], "model");
    assert_eq!(reply["purpose"], "Ship the late fee plan.");
    let points = reply["points"].as_array().unwrap();
    assert_eq!(points.len(), 3);
    assert_eq!(points[0]["text"], "Point one.");
    assert_eq!(points[2]["text"], "Point three.");
}

#[tokio::test]
async fn unknown_task_returns_not_found() {
    let fixture = Fixture::new().await;
    fixture.answer_with(|_, _| Ok(REPLY.to_string()));

    let response = fixture
        .client
        .post(fixture.url.replace(&fixture.task_id, "otask_missing"))
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(fixture.calls(), 0);
}

#[tokio::test]
async fn large_plan_document_is_capped_before_prompting() {
    let fixture = Fixture::new().await;
    let huge = "a".repeat(MAX_PLAN_CHARS + 5_000);
    store::update_artifact(
        &fixture.state.db,
        &fixture.artifact_id,
        store::UpdateOrchArtifactParams {
            title: None,
            content: Some(huge),
            metadata: None,
            author: "agent".into(),
            summary: Some("Expanded edge cases".into()),
        },
    )
    .unwrap();
    fixture.answer_with(|_, prompt| {
        assert!(prompt.len() < MAX_PLAN_CHARS + 4_000);
        assert!(prompt.contains("Expanded edge cases"));
        Ok(REPLY.to_string())
    });

    let (status, _) = fixture.post(json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fixture.calls(), 1);
}

#[test]
fn since_buckets_group_nearby_timestamps() {
    assert_eq!(since_bucket(None), None);
    let a = since_bucket(Some(1_798_320_000_000));
    let b = since_bucket(Some(1_798_320_000_000 + 5 * 60 * 1_000));
    let c = since_bucket(Some(1_798_320_000_000 + 30 * 60 * 1_000));
    assert_eq!(a, b);
    assert_ne!(a, c);
}

#[test]
fn ai_disable_flag_recognises_truthy_values() {
    assert!(is_env_flag_enabled(Some("1")));
    assert!(is_env_flag_enabled(Some("true")));
    assert!(is_env_flag_enabled(Some("YES")));
    assert!(!is_env_flag_enabled(Some("0")));
    assert!(!is_env_flag_enabled(None));
}

#[tokio::test]
async fn the_threads_own_events_reach_the_prompt_however_busy_other_threads_are() {
    let fixture = Fixture::new().await;
    let turn_finished = |task_id: &str, summary: &str| {
        let event: OrchEvent = serde_json::from_value(json!({
            "kind": "task_turn_finished",
            "task_id": task_id,
            "title": "Plan the late fee",
            "summary": summary,
            "assistant_message": summary,
        }))
        .unwrap();
        store::record_event(
            &fixture.state.db,
            event.event_type(),
            Some(task_id),
            &serde_json::to_value(&event).unwrap(),
        )
        .unwrap();
    };
    turn_finished(&fixture.task_id, "Checked refunds against the cap.");
    for _ in 0..250 {
        turn_finished("otask_other", "Unrelated banner work.");
    }
    fixture.answer_with(|_, prompt| {
        assert!(prompt.contains("Checked refunds against the cap."), "{prompt}");
        assert!(!prompt.contains("Unrelated banner work."), "{prompt}");
        Ok(REPLY.to_string())
    });

    let (status, body) = fixture.post(json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["source"], "model");
}
