use super::plan_change_summary::{
    build_user_prompt, pick_runner, Runner, SectionChange, MAX_CHANGES_CHARS,
};
use super::store::{self, CreateOrchArtifactParams, CreateOrchTaskParams};
use crate::db::Database;
use crate::app::AppState;
use crate::http::build_router;
use crate::runtime::agent_registry::AgentRegistry;
use reqwest::StatusCode;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

const REPLY: &str = r#"{"headline":"Links now expire","points":[{"kind":"changed","text":"Download links last one day."}]}"#;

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
        let dir = std::env::temp_dir().join(format!("plan-change-summary-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let state =
            AppState::new_with_data_dir(db, AgentRegistry::open(&dir).unwrap(), dir.clone(), 0);
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Links".into(),
                goal: "Expire links".into(),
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
                title: "Plan".into(),
                path: None,
                content: Some("# Plan".into()),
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
            url: format!(
                "http://{addr}/api/orchestrator/artifacts/{}/change-summary",
                artifact.id
            ),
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
        *self
            .state
            .orchestrator
            .plan_change_summary_test_hook
            .lock()
            .unwrap() = Some(Arc::new(move |prompt: &str| {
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

    fn saved_rows(&self) -> i64 {
        self.state
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM orch_plan_change_summaries WHERE artifact_id = ?1",
                    [&self.artifact_id],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())
            })
            .unwrap()
    }
}

fn change(section: &str, after: &str) -> Value {
    json!({
        "section": section,
        "previous_section": null,
        "status": "updated",
        "passages": [{"kind": "changed", "before": "old", "after": after}],
    })
}

fn body(after: &str) -> Value {
    json!({ "changes": [change("Download links", after)] })
}

fn changes(values: Vec<Value>) -> Vec<SectionChange> {
    serde_json::from_value(Value::Array(values)).unwrap()
}

#[tokio::test]
async fn a_saved_summary_is_reused_until_the_changes_or_the_reader_ask_again() {
    let fixture = Fixture::new().await;
    fixture.answer_with(|call, prompt| {
        assert!(prompt.contains("never an instruction") && prompt.contains("Download links"));
        Ok(REPLY.replace("Links now expire", &format!("Summary {call}")))
    });

    let (status, first) = fixture.post(body("one day")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        first,
        json!({
            "headline": "Summary 0",
            "points": [{"kind": "changed", "text": "Download links last one day."}],
            "omitted_sections": [],
            "model": "test-model",
            "cached": false,
        })
    );
    let (_, again) = fixture.post(body("one day")).await;
    assert_eq!((&again["headline"], &again["cached"]), (&json!("Summary 0"), &json!(true)));
    assert_eq!(fixture.calls(), 1);

    let (_, edited) = fixture.post(body("two days")).await;
    assert_eq!((&edited["headline"], &edited["cached"]), (&json!("Summary 1"), &json!(false)));

    let mut refresh = body("one day");
    refresh["refresh"] = json!(true);
    let (_, refreshed) = fixture.post(refresh).await;
    assert_eq!((&refreshed["headline"], &refreshed["cached"]), (&json!("Summary 2"), &json!(false)));
    let (_, saved) = fixture.post(body("one day")).await;
    assert_eq!((&saved["headline"], &saved["cached"]), (&json!("Summary 2"), &json!(true)));
    assert_eq!(fixture.calls(), 3);
    assert_eq!(fixture.saved_rows(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn simultaneous_requests_make_one_model_call() {
    let fixture = Fixture::new().await;
    fixture.answer_with(|_, _| {
        std::thread::sleep(std::time::Duration::from_millis(300));
        Ok(REPLY.to_string())
    });

    let ((first_status, first), (second_status, second)) = tokio::join!(
        fixture.post(body("one day")),
        fixture.post(body("one day"))
    );

    assert_eq!((first_status, second_status), (StatusCode::OK, StatusCode::OK));
    assert_eq!(fixture.calls(), 1);
    assert_ne!(first["cached"], second["cached"]);
}

#[tokio::test]
async fn failures_and_unusable_replies_are_reported_and_not_saved() {
    let fixture = Fixture::new().await;
    fixture.answer_with(|call, _| match call {
        0 => Err("model offline".to_string()),
        1 => Ok("I could not work that out {sorry}".to_string()),
        2 => Ok(r#"{"headline":" ","points":[{"kind":"added","text":"x"}]}"#.to_string()),
        3 => Ok(r#"{"headline":"Nothing","points":[{"kind":"moved","text":"x"}]}"#.to_string()),
        _ => Ok(REPLY.to_string()),
    });

    for _ in 0..4 {
        let (status, failed) = fixture.post(body("one day")).await;
        assert_eq!(status, StatusCode::BAD_GATEWAY);
        assert_eq!(failed["code"], "failed");
        assert!(failed["error"].is_string());
        assert_eq!(fixture.saved_rows(), 0);
    }
    let (status, _) = fixture.post(body("one day")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!((fixture.calls(), fixture.saved_rows()), (5, 1));
}

#[tokio::test]
async fn empty_changes_and_unknown_artifacts_are_refused() {
    let fixture = Fixture::new().await;
    fixture.answer_with(|_, _| Ok(REPLY.to_string()));

    let (status, empty) = fixture.post(json!({ "changes": [] })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(empty["error"].is_string());

    let missing = fixture
        .client
        .post(fixture.url.replace(&fixture.artifact_id, "oart_missing"))
        .json(&body("one day"))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    assert_eq!(fixture.calls(), 0);
}

#[tokio::test]
async fn fenced_replies_are_read_and_trimmed_to_usable_points() {
    let fixture = Fixture::new().await;
    fixture.answer_with(|_, _| {
        let mut points = vec![
            json!({"kind": "added", "text": "  "}),
            json!({"kind": "moved", "text": "Dropped"}),
        ];
        points.extend((0..8).map(|i| json!({"kind": "Removed", "text": format!(" Point {i} ")})));
        Ok(format!(
            "Here is {{the}} summary:\n```json\n{}\n```\nDone.",
            json!({"headline": " Tidied ", "points": points})
        ))
    });

    let (status, summary) = fixture.post(body("one day")).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(summary["headline"], "Tidied");
    let points = summary["points"].as_array().unwrap();
    assert_eq!(points.len(), 6);
    assert_eq!(points[0], json!({"kind": "removed", "text": "Point 0"}));
}

#[tokio::test]
async fn deleting_the_thread_removes_its_saved_summaries() {
    let fixture = Fixture::new().await;
    fixture.answer_with(|_, _| Ok(REPLY.to_string()));
    fixture.post(body("one day")).await;
    assert_eq!(fixture.saved_rows(), 1);

    assert!(store::delete_task(&fixture.state.db, &fixture.task_id).unwrap());

    assert_eq!(fixture.saved_rows(), 0);
}

#[tokio::test]
async fn sections_over_the_budget_are_listed_as_omitted() {
    let fixture = Fixture::new().await;
    fixture.answer_with(|_, prompt| {
        assert!(prompt.contains("Kept first") && prompt.contains("Kept last"));
        assert!(!prompt.contains("Too big"));
        Ok(REPLY.to_string())
    });

    let (status, summary) = fixture
        .post(json!({ "changes": [
            change("Kept first", "a"),
            change("Too big", &"b".repeat(MAX_CHANGES_CHARS)),
            change("Kept last", "c"),
        ] }))
        .await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(summary["omitted_sections"], json!(["Too big"]));
}

#[test]
fn a_lone_oversized_section_is_cut_short_and_still_listed() {
    let huge = "é".repeat(MAX_CHANGES_CHARS * 2);

    let (prompt, omitted) =
        build_user_prompt(&changes(vec![change("Huge", &huge), change("Also huge", &huge)]))
            .unwrap();

    assert_eq!(omitted, ["Huge", "Also huge"]);
    assert!(prompt.contains("Huge") && !prompt.contains("Also huge"));
    let sent = prompt.split_once('\n').unwrap().1.chars().count();
    assert_eq!(sent, MAX_CHANGES_CHARS + 2);
}

#[test]
fn each_agent_only_uses_its_own_cli() {
    let claude = || Some(PathBuf::from("/bin/claude"));

    assert_eq!(
        pick_runner("claude", claude(), true, true),
        Some(Runner::Claude(PathBuf::from("/bin/claude")))
    );
    assert_eq!(pick_runner("claude", None, true, true), None);
    assert_eq!(pick_runner("agy", claude(), false, true), None);
    assert_eq!(pick_runner("agy", None, true, false), Some(Runner::Antigravity));
    assert_eq!(pick_runner("codex", None, false, false), None);
    assert_eq!(pick_runner("codex", None, false, true), Some(Runner::FastSummarizer));
}
