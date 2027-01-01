use super::wire::{Outcome, OutcomeState, Request, SyncState};
use super::{requests, status};
use crate::app::ServerState;
use crate::coordination::orchestrator::store::{
    self, CreateOrchArtifactParams, CreateOrchDecisionParams, CreateOrchTaskParams,
    UpdateOrchTaskParams,
};
use crate::coordination::orchestrator::types::{AutonomyMode, OrchDecisionOption, OrchTaskStatus};
use crate::coordination::orchestrator::{decisions, runner, task_lifecycle};
use crate::db::Database;
use crate::runtime::agent_registry::AgentRegistry;
use crate::server::build_app;
use reqwest::Method;
use serde_json::{json, Value};
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use uuid::Uuid;

#[path = "hub_build_tests.rs"]
mod hub_build_tests;
#[path = "member_tests.rs"]
mod member_tests;
#[path = "phone_app_tests.rs"]
mod phone_app_tests;
#[path = "recovery_tests.rs"]
mod recovery_tests;
#[path = "ending_tests.rs"]
mod ending_tests;
#[path = "start_tests.rs"]
mod start_tests;
#[path = "workers_tests.rs"]
mod workers_tests;

const HUB_TOKEN: &str = "hub-token-for-tests";

struct Mac {
    state: ServerState,
    dir: PathBuf,
    port: u16,
    token: String,
    server: Option<JoinHandle<()>>,
}

impl Mac {
    async fn start(name: &str, hub: bool) -> Self {
        let dir = std::env::temp_dir().join(format!("roger-sync-{name}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();
        let mut state = ServerState::new_with_data_dir(db, agents, dir.clone(), 0);
        state.hub_identity.hub = hub;
        state.hub_identity.name = name.to_string();
        let token = if hub {
            HUB_TOKEN.to_string()
        } else {
            format!("{name}-token")
        };
        let mut mac = Self {
            state,
            dir,
            port: 0,
            token,
            server: None,
        };
        mac.go_online().await;
        super::resume(&mac.state).unwrap();
        super::start(&mac.state);
        mac
    }

    async fn go_online(&mut self) {
        let listener = loop {
            match TcpListener::bind(("127.0.0.1", self.port)).await {
                Ok(listener) => break listener,
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        };
        self.port = listener.local_addr().unwrap().port();
        let app = build_app(self.state.clone(), Arc::new(self.token.clone()));
        self.server = Some(tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        }));
    }

    async fn go_offline(&mut self) {
        if let Some(server) = self.server.take() {
            server.abort();
            let _ = server.await;
        }
    }

    async fn call(&self, method: Method, path: &str, body: Value) -> (u16, Value) {
        let mut request = reqwest::Client::new()
            .request(method, format!("http://127.0.0.1:{}{path}", self.port))
            .bearer_auth(&self.token);
        if !body.is_null() {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        (status, response.json().await.unwrap_or_default())
    }

    async fn connect(&self, hub: &Mac) {
        let (status, _) = self
            .call(
                Method::PUT,
                "/api/sync/hub",
                json!({ "address": format!("http://127.0.0.1:{}", hub.port), "token": hub.token }),
            )
            .await;
        assert_eq!(status, 200);
    }

    async fn in_step(&self) {
        until("in step with the hub", || async {
            status(&self.state).unwrap().state == SyncState::UpToDate
        })
        .await;
    }

    fn thread(&self, title: &str, project: Option<&str>) -> String {
        let id = store::create_task(
            &self.state.db,
            CreateOrchTaskParams {
                title: title.to_string(),
                goal: title.to_string(),
                project_id: project.map(str::to_string),
                agent_id: "claude".to_string(),
                model: "opus-high".to_string(),
                ..Default::default()
            },
        )
        .unwrap()
        .id;
        let paused = UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Paused),
            ..Default::default()
        };
        store::update_task(&self.state.db, &id, paused).unwrap();
        id
    }

    fn question(&self, task_id: &str) -> String {
        let option = |id: &str, label: &str| OrchDecisionOption {
            id: id.to_string(),
            label: label.to_string(),
            description: None,
            recommended: false,
            terminal_command: None,
            routing: None,
        };
        store::create_decision(
            &self.state.db,
            CreateOrchDecisionParams {
                task_id: task_id.to_string(),
                kind: Some("decision".to_string()),
                title: "Colour".to_string(),
                question: "Which colour?".to_string(),
                summary: String::new(),
                options: vec![option("r", "Red"), option("b", "Blue")],
                questions: Vec::new(),
            },
        )
        .unwrap()
        .id
    }

    fn plan(&self, task_id: &str, content: &str) -> String {
        store::create_artifact(
            &self.state.db,
            CreateOrchArtifactParams {
                task_id: task_id.to_string(),
                kind: "doc".to_string(),
                title: "Plan".to_string(),
                content: Some(content.to_string()),
                ..Default::default()
            },
        )
        .unwrap()
        .id
    }

    fn text(&self, artifact: &str) -> Option<String> {
        store::get_artifact(&self.state.db, artifact)
            .unwrap()
            .and_then(|a| a.content)
    }

    fn answer(&self, decision: &str) -> Option<String> {
        store::get_decision(&self.state.db, decision)
            .unwrap()
            .and_then(|d| d.answer)
    }

    fn open_card(&self, task_id: &str, title: &str) -> Option<String> {
        self.state
            .db
            .with_conn(|conn| {
                conn.prepare(
                    "SELECT id FROM orch_decisions WHERE task_id=?1 AND status='pending' AND title LIKE ?2",
                )
                .and_then(|mut s| s.query_map([task_id, &format!("{title}%")], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>())
                .map_err(|e| e.to_string())
            })
            .unwrap()
            .pop()
    }

    fn count(&self, sql: &str) -> i64 {
        self.state
            .db
            .with_conn(|conn| {
                conn.query_row(sql, [], |r| r.get(0))
                    .map_err(|e| e.to_string())
            })
            .unwrap()
    }
}

impl Drop for Mac {
    fn drop(&mut self) {
        if let Some(server) = self.server.take() {
            server.abort();
        }
        for task in super::hold(&self.state.sync.loops).drain(..) {
            task.abort();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn until<F: Future<Output = bool>>(what: &str, check: impl Fn() -> F) {
    for _ in 0..600 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("gave up waiting for: {what}");
}

async fn pair() -> (Mac, Mac) {
    let hub = Mac::start("mini", true).await;
    let book = Mac::start("book", false).await;
    (hub, book)
}

fn edit(content: &str) -> Value {
    json!({ "content": content, "sync_to_file": false })
}

#[tokio::test(flavor = "multi_thread")]
async fn threads_reach_every_mac_and_numbers_stay_unique() {
    let (hub, book) = pair().await;
    let desk = Mac::start("desk", false).await;
    let there = hub.thread("On the mini", None);
    let here = book.thread("On the book", None);
    let third = desk.thread("On the desk", None);
    book.connect(&hub).await;
    desk.connect(&hub).await;
    for mac in [&hub, &book, &desk] {
        until("all three threads on each Mac", || async {
            [&there, &here, &third]
                .iter()
                .all(|id| store::get_task(&mac.state.db, id).unwrap().is_some())
        })
        .await;
        until("different numbers", || async {
            mac.count("SELECT count(DISTINCT ticket_number) FROM orch_tasks") == 3
        })
        .await;
    }
    let number = |mac: &Mac, id: &str| {
        store::get_task(&mac.state.db, id)
            .unwrap()
            .unwrap()
            .ticket_number
    };
    until("the same numbers on every Mac", || async {
        [&there, &here, &third].iter().all(|id| {
            number(&hub, id) == number(&book, id) && number(&hub, id) == number(&desk, id)
        })
    })
    .await;
    assert_eq!(number(&hub, &there), 1, "the hub keeps its number");
    let next = book.thread("Another", None);
    assert_eq!(number(&book, &next), 4);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_project_on_two_macs_becomes_one_and_keeps_each_folder() {
    let (hub, book) = pair().await;
    for (mac, id, path) in [
        (&hub, "p-mini", "/mini/app"),
        (&book, "p-book", "/book/app"),
    ] {
        mac.state
            .db
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO projects(id,name,path,ticket_prefix,created_at,updated_at)
                     VALUES(?1,'App',?2,'APP','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",
                    [id, path],
                )
                .map_err(|e| e.to_string())
            })
            .unwrap();
    }
    let here = book.thread("On the book", Some("p-book"));
    book.connect(&hub).await;
    until("the book's thread on the mini", || async {
        store::get_task(&hub.state.db, &here).unwrap().is_some()
    })
    .await;
    for (mac, path) in [(&hub, "/mini/app"), (&book, "/book/app")] {
        assert_eq!(mac.count("SELECT count(*) FROM projects"), 1);
        let project = mac.state.db.get_project("p-mini").unwrap().unwrap();
        assert_eq!(project.path, path);
        let task = store::get_task(&mac.state.db, &here).unwrap().unwrap();
        assert_eq!(task.project_id.as_deref(), Some("p-mini"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_goes_to_the_mac_that_runs_the_thread() {
    let (hub, book) = pair().await;
    let task = hub.thread("On the mini", None);
    let decision = hub.question(&task);
    book.connect(&hub).await;
    until("the question on the book", || async {
        store::get_decision(&book.state.db, &decision)
            .unwrap()
            .is_some()
    })
    .await;
    book.in_step().await;
    let path = format!("/api/orchestrator/decisions/{decision}/resolve");
    let (code, body) = book
        .call(
            Method::POST,
            &path,
            json!({ "option_id": "b", "resume": false }),
        )
        .await;
    assert_eq!((code, body["answer"].as_str()), (200, Some("Blue")));
    assert_eq!(hub.answer(&decision).as_deref(), Some("Blue"));
    let (code, _) = book
        .call(
            Method::POST,
            &path,
            json!({ "option_id": "r", "resume": false }),
        )
        .await;
    assert_eq!(
        code, 409,
        "a second, different answer is not taken silently"
    );
    assert_eq!(hub.answer(&decision).as_deref(), Some("Blue"));
    until("nothing left waiting", || async {
        book.count("SELECT count(*) FROM sync_requests") == 0
            && status(&book.state).unwrap().waiting == 0
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn work_done_while_apart_is_put_together_when_the_macs_meet_again() {
    let (mut hub, book) = pair().await;
    let task = hub.thread("On the mini", None);
    let plan = hub.plan(&task, "one\ntwo\nthree\nfour\nfive\n");
    let question = hub.question(&task);
    book.connect(&hub).await;
    until("the plan on the book", || async {
        book.text(&plan).is_some()
    })
    .await;
    book.in_step().await;

    hub.go_offline().await;
    let (code, body) = book
        .call(
            Method::PATCH,
            &format!("/api/orchestrator/artifacts/{plan}"),
            edit("one\ntwo\nthree\nfour\nFIVE\n"),
        )
        .await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(
        book.text(&plan).as_deref(),
        Some("one\ntwo\nthree\nfour\nFIVE\n")
    );
    let (code, _) = book
        .call(
            Method::POST,
            &format!("/api/orchestrator/decisions/{question}/resolve"),
            json!({ "answer": "Red", "resume": false }),
        )
        .await;
    assert_eq!(code, 200);
    let mine = book.thread("Started while away", None);
    assert!(status(&book.state).unwrap().waiting >= 3);
    assert_eq!(
        hub.text(&plan).as_deref(),
        Some("one\ntwo\nthree\nfour\nfive\n")
    );

    hub.go_online().await;
    hub.call(
        Method::PATCH,
        &format!("/api/orchestrator/artifacts/{plan}"),
        edit("ONE\ntwo\nthree\nfour\nfive\n"),
    )
    .await;
    let both = Some("ONE\ntwo\nthree\nfour\nFIVE\n");
    until("both edits on both Macs", || async {
        hub.text(&plan).as_deref() == both && book.text(&plan).as_deref() == both
    })
    .await;
    until("the answer and the new thread on the mini", || async {
        hub.answer(&question).as_deref() == Some("Red")
            && store::get_task(&hub.state.db, &mine).unwrap().is_some()
    })
    .await;
    assert_eq!(hub.count("SELECT count(*) FROM sync_clashes"), 0);
    until("nothing left waiting", || async {
        book.count("SELECT count(*) FROM sync_requests") == 0
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn overlapping_edits_ask_and_either_mac_can_choose() {
    let (mut hub, book) = pair().await;
    let task = hub.thread("On the mini", None);
    let plan = hub.plan(&task, "first\n");
    let question = hub.question(&task);
    book.connect(&hub).await;
    until("the plan on the book", || async {
        book.text(&plan).is_some()
    })
    .await;
    book.in_step().await;

    hub.go_offline().await;
    let artifact = format!("/api/orchestrator/artifacts/{plan}");
    let answer = format!("/api/orchestrator/decisions/{question}/resolve");
    book.call(Method::PATCH, &artifact, edit("from the book\n"))
        .await;
    book.call(
        Method::POST,
        &answer,
        json!({ "answer": "Red", "resume": false }),
    )
    .await;
    hub.state
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE orch_artifacts SET content='from the mini\n', version=2 WHERE id=?1",
                [&plan],
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
    store::resolve_decision(&hub.state.db, &question, "resolved", Some("Blue")).unwrap();
    hub.go_online().await;

    until("both cards on both Macs", || async {
        [&hub, &book].iter().all(|mac| {
            mac.open_card(&task, "Edited twice").is_some()
                && mac.open_card(&task, "Answered twice").is_some()
        })
    })
    .await;
    until(
        "the mini's versions shown until someone chooses",
        || async {
            book.text(&plan).as_deref() == Some("from the mini\n")
                && book.answer(&question).as_deref() == Some("Blue")
        },
    )
    .await;
    assert_eq!(hub.text(&plan).as_deref(), Some("from the mini\n"));
    assert_eq!(status(&book.state).unwrap().clashes, 2);

    let card = book.open_card(&task, "Edited twice").unwrap();
    let (code, body) = book
        .call(
            Method::POST,
            &format!("/api/orchestrator/decisions/{card}/resolve"),
            json!({ "option_id": "mine" }),
        )
        .await;
    assert_eq!(code, 200, "{body}");
    let card = hub.open_card(&task, "Answered twice").unwrap();
    let (code, body) = hub
        .call(
            Method::POST,
            &format!("/api/orchestrator/decisions/{card}/resolve"),
            json!({ "option_id": "theirs" }),
        )
        .await;
    assert_eq!(code, 200, "{body}");
    until("the choices on both Macs", || async {
        [&hub, &book].iter().all(|mac| {
            mac.text(&plan).as_deref() == Some("from the book\n")
                && mac.answer(&question).as_deref() == Some("Blue")
                && status(&mac.state).unwrap().clashes == 0
        })
    })
    .await;
    assert_eq!(
        hub.count("SELECT count(*) FROM sync_clashes WHERE theirs='from the mini\n' AND mine='from the book\n'"),
        1,
        "the version nobody picked is still kept"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_deleted_elsewhere_is_kept_when_this_mac_changed_it() {
    let (mut hub, book) = pair().await;
    let touched = hub.thread("Changed on the book", None);
    let plan = hub.plan(&touched, "first\n");
    let untouched = hub.thread("Not changed", None);
    book.connect(&hub).await;
    until("both threads on the book", || async {
        book.text(&plan).is_some()
            && store::get_task(&book.state.db, &untouched)
                .unwrap()
                .is_some()
    })
    .await;
    book.in_step().await;
    hub.go_offline().await;
    let artifact = format!("/api/orchestrator/artifacts/{plan}");
    book.call(Method::PATCH, &artifact, edit("changed\n")).await;
    hub.state
        .db
        .with_conn(|conn| {
            conn.execute("DELETE FROM orch_tasks", [])
                .map_err(|e| e.to_string())
        })
        .unwrap();
    hub.go_online().await;
    until("the untouched thread gone", || async {
        store::get_task(&book.state.db, &untouched)
            .unwrap()
            .is_none()
    })
    .await;
    until("a card on the kept thread", || async {
        book.open_card(&touched, "Deleted on another Mac").is_some()
    })
    .await;
    let card = book.open_card(&touched, "Deleted on another Mac").unwrap();
    let (code, body) = book
        .call(
            Method::POST,
            &format!("/api/orchestrator/decisions/{card}/resolve"),
            json!({ "option_id": "keep" }),
        )
        .await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(book.text(&plan).as_deref(), Some("changed\n"));
    until(
        "the kept thread back on the mini, run from the book",
        || async { hub.text(&plan).as_deref() == Some("changed\n") },
    )
    .await;
    let (code, body) = hub
        .call(
            Method::POST,
            &format!("/api/orchestrator/tasks/{touched}/merge"),
            json!({}),
        )
        .await;
    assert_eq!(code, 409);
    assert!(
        body["error"].as_str().unwrap().contains("runs on book"),
        "{body}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_request_is_only_done_once() {
    let (hub, _book) = pair().await;
    let task = hub.thread("On the mini", None);
    let plan = hub.plan(&task, "first\n");
    let request = Request {
        id: "sreq_again".to_string(),
        from: "someone".to_string(),
        task_id: task.clone(),
        method: "PATCH".to_string(),
        path: format!("/api/orchestrator/artifacts/{plan}"),
        body: edit("second\n"),
        seen: json!({ "content": "first\n" }),
        created_at: "2026-01-01T00:00:00Z".to_string(),
    };
    let runs = (0..8).map(|_| {
        let (state, request) = (hub.state.clone(), request.clone());
        tokio::spawn(async move { requests::run_checked(&state, &request).await.unwrap() })
    });
    let outcomes: Vec<Outcome> = futures_util::future::try_join_all(runs).await.unwrap();
    assert!(outcomes
        .iter()
        .all(|o| matches!(o.state, OutcomeState::Done | OutcomeState::Running)));
    let artifact = store::get_artifact(&hub.state.db, &plan).unwrap().unwrap();
    assert_eq!(
        (artifact.version, artifact.content.as_deref()),
        (2, Some("second\n"))
    );

    let elsewhere = Request {
        id: "sreq_other".to_string(),
        task_id: hub.thread("Another", None),
        ..request
    };
    let refused = requests::run_checked(&hub.state, &elsewhere).await.unwrap();
    assert_eq!(
        refused.state,
        OutcomeState::Failed,
        "the thread and the path must agree"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_request_cut_short_by_a_restart_asks_instead_of_running_again() {
    let (hub, _book) = pair().await;
    let task = hub.thread("On the mini", None);
    hub.state
        .db
        .with_conn(|conn| {
            conn.execute_batch(&format!(
                "INSERT INTO sync_requests(id,home_machine_id,task_id,method,path,body_json,created_at)
                 VALUES('sreq_cut','someone','{task}','POST','/api/orchestrator/tasks/{task}/send','{{\"content\":\"Ship it\"}}','2026');
                 INSERT INTO sync_request_results(id,task_id,state,finished_at) VALUES('sreq_cut','{task}','running','2026');"
            ))
            .map_err(|e| e.to_string())
        })
        .unwrap();
    requests::recover_interrupted(&hub.state).await.unwrap();
    requests::run_waiting(&hub.state).await.unwrap();
    let card = hub.open_card(&task, "A message was not delivered").unwrap();
    let decision = store::get_decision(&hub.state.db, &card).unwrap().unwrap();
    assert!(decision.summary.contains("may already have happened"));
    assert!(decision.summary.contains("Ship it"));
    assert_eq!(hub.count("SELECT count(*) FROM orch_task_messages"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_written_while_away_shows_at_once_and_waits() {
    let (mut hub, book) = pair().await;
    let task = hub.thread("On the mini", None);
    book.connect(&hub).await;
    until("the thread on the book", || async {
        store::get_task(&book.state.db, &task).unwrap().is_some()
    })
    .await;
    book.in_step().await;
    hub.go_offline().await;
    let send = format!("/api/orchestrator/tasks/{task}/send");
    let (code, body) = book
        .call(Method::POST, &send, json!({ "content": "Keep going" }))
        .await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(body["queued_messages"][0]["content"], "Keep going");
    let (code, _) = book
        .call(Method::POST, &send, json!({ "content": "  " }))
        .await;
    assert_eq!(code, 400);
    let (code, body) = book
        .call(
            Method::GET,
            &format!("/api/orchestrator/tasks/{task}/diff"),
            Value::Null,
        )
        .await;
    assert_eq!(code, 503, "{body}");
    assert_eq!(book.count("SELECT count(*) FROM sync_requests"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn attached_files_follow_their_message() {
    let (hub, book) = pair().await;
    std::fs::write(book.state.db.attachments_dir.join("note-1.txt"), b"hello").unwrap();
    let task = book.thread("On the book", None);
    store::enqueue_task_message(
        &book.state.db,
        &task,
        "Look",
        &[serde_json::from_value(json!({
            "id": "a1", "filename": "note-1.txt", "original_name": "note.txt",
            "url": "/api/attachments/note-1.txt", "mime": "text/plain", "size": 5,
            "is_image": false, "created_at": "2026-01-01T00:00:00Z"
        }))
        .unwrap()],
    )
    .unwrap();
    book.connect(&hub).await;
    until("the file on the mini", || async {
        std::fs::read(hub.state.db.attachments_dir.join("note-1.txt"))
            .ok()
            .as_deref()
            == Some(b"hello")
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_window_and_matching_versions_may_sync() {
    let (hub, book) = pair().await;
    let agent = hub
        .state
        .session_tokens
        .mint("chat-1", "claude", &hub.dir.to_string_lossy());
    let ask = json!({ "machine": "x", "name": "x", "schema": "1-old", "since": 0 });
    let url = format!("http://127.0.0.1:{}/api/sync/pull", hub.port);
    for (token, expected) in [
        ("wrong", 401),
        (agent.token.as_str(), 403),
        (HUB_TOKEN, 426),
    ] {
        let got = reqwest::Client::new()
            .post(&url)
            .bearer_auth(token)
            .json(&ask)
            .send()
            .await
            .unwrap();
        assert_eq!(got.status().as_u16(), expected);
    }
    let (code, _) = book.call(Method::POST, "/api/sync/pull", ask).await;
    assert_eq!(code, 409, "a Roger that is not a hub hands nothing out");
    for name in ["..%2Froger.db", ".hidden", "a%2Fb"] {
        let (code, _) = hub
            .call(Method::GET, &format!("/api/sync/files/{name}"), Value::Null)
            .await;
        assert_eq!(code, 400, "{name}");
    }
    let (_, body) = book
        .call(
            Method::PUT,
            "/api/sync/hub",
            json!({ "address": format!("http://127.0.0.1:{}", hub.port), "token": "wrong" }),
        )
        .await;
    assert!(!body.to_string().contains("wrong"));
    until("a plain reason", || async {
        let now = status(&book.state).unwrap();
        now.state == SyncState::Refused
            && now.detail.as_deref() == Some("The hub did not accept the token.")
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_on_this_mac_starts_a_thread_that_runs_on_another() {
    let (hub, book) = pair().await;
    let task = hub.thread("On the mini", None);
    book.connect(&hub).await;
    until("the thread on the book", || async {
        store::get_task(&book.state.db, &task).unwrap().is_some()
    })
    .await;
    book.in_step().await;
    let seen = store::get_task(&book.state.db, &task).unwrap().unwrap();
    assert_eq!(
        seen.node_name.as_deref(),
        Some("mini"),
        "cards say where it runs"
    );
    assert!(store::list_tasks_here(&book.state.db).unwrap().is_empty());
    assert_eq!(
        store::list_tasks(&book.state.db, None, None, None)
            .unwrap()
            .len(),
        1
    );

    let started =
        runner::continue_task_turn(book.state.app.clone(), task.clone(), "Go".into(), vec![]).await;
    assert!(started.unwrap_err().contains("runs on mini"));
    let args = json!({ "task_id": task });
    let refused = super::away_tool(&book.state, "task_diff", &args).await;
    assert!(refused.unwrap().unwrap_err().contains("runs on mini"));
    assert!(super::away_tool(&book.state, "task_get", &args)
        .await
        .is_none());
    assert!(super::away_tool(&hub.state, "task_cancel", &args)
        .await
        .is_none());

    book.state
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE orch_tasks SET status='running', updated_at='2020-01-01T00:00:00Z'",
                [],
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
    let ended = task_lifecycle::reconcile_stale_runtime_tasks(&book.state, Duration::ZERO).await;
    assert_eq!(ended, 0, "the watchdog leaves it alone");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_person_picks_a_version() {
    let (hub, _book) = pair().await;
    let task = hub.thread("On the mini", None);
    let plan = hub.plan(&task, "now\n");
    let request = Request {
        id: "sreq_overlap".to_string(),
        from: "someone".to_string(),
        task_id: task.clone(),
        method: "PATCH".to_string(),
        path: format!("/api/orchestrator/artifacts/{plan}"),
        body: edit("mine\n"),
        seen: json!({ "content": "before\n" }),
        created_at: "2026-01-01T00:00:00Z".to_string(),
    };
    let outcome = requests::run_checked(&hub.state, &request).await.unwrap();
    assert_eq!(outcome.state, OutcomeState::Clash);
    let card = hub.open_card(&task, "Edited twice").unwrap();
    let mut turbo = store::get_task(&hub.state.db, &task).unwrap().unwrap();
    turbo.autonomy_mode = AutonomyMode::Turbo;
    let (_, resolved) = decisions::auto_resolve_pending_decisions_for_task(&hub.state, &turbo)
        .await
        .unwrap();
    assert!(resolved.is_empty());
    let by_agent = decisions::resolve_decision_with_attachments(
        &hub.state,
        &card,
        "",
        Some("mine"),
        None,
        false,
        vec![],
        None,
        None,
        None,
    )
    .await;
    assert!(by_agent.is_err());
    assert_eq!(hub.text(&plan).as_deref(), Some("now\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_answer_on_both_macs_ends_with_one_record() {
    let (mut hub, book) = pair().await;
    let task = hub.thread("On the mini", None);
    let question = hub.question(&task);
    book.connect(&hub).await;
    until("the question on the book", || async {
        store::get_decision(&book.state.db, &question)
            .unwrap()
            .is_some()
    })
    .await;
    book.in_step().await;
    hub.go_offline().await;
    let path = format!("/api/orchestrator/decisions/{question}/resolve");
    book.call(
        Method::POST,
        &path,
        json!({ "answer": "Red", "resume": false }),
    )
    .await;
    store::resolve_decision(&hub.state.db, &question, "resolved", Some("Red")).unwrap();
    let when = |mac: &Mac| {
        store::get_decision(&mac.state.db, &question)
            .unwrap()
            .unwrap()
            .resolved_at
    };
    assert_ne!(when(&hub), when(&book));
    hub.go_online().await;
    until("the same record on both", || async {
        when(&hub) == when(&book)
    })
    .await;
    assert_eq!(hub.count("SELECT count(*) FROM sync_clashes"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn disconnect_and_hub_switch_clear_previous_hub_state() {
    let (hub1, book) = pair().await;
    let mut hub2 = Mac::start("hub2", true).await;
    let task1 = hub1.thread("On hub1", None);

    book.connect(&hub1).await;
    until("hub1 task on book", || async {
        store::get_task(&book.state.db, &task1).unwrap().is_some()
    })
    .await;
    book.in_step().await;
    assert!(!status(&book.state).unwrap().machines.is_empty());

    let (code, body) = book.call(Method::DELETE, "/api/sync/hub", Value::Null).await;
    assert_eq!(code, 200);
    assert_eq!(body["machines"].as_array().map(Vec::len), Some(0));
    assert!(book.state.sync.hub_id().is_none());

    book.connect(&hub1).await;
    book.in_step().await;
    hub2.go_offline().await;
    let (code, body) = book
        .call(
            Method::PUT,
            "/api/sync/hub",
            json!({ "address": format!("http://127.0.0.1:{}", hub2.port), "token": hub2.token }),
        )
        .await;
    assert_eq!(code, 200);
    assert_eq!(body["machines"].as_array().map(Vec::len), Some(0));
    assert!(book.state.sync.hub_id().is_none());

    let (diff_code, _) = book
        .call(
            Method::GET,
            &format!("/api/orchestrator/tasks/{task1}/diff"),
            Value::Null,
        )
        .await;
    assert_eq!(diff_code, 409);
}

fn run_git_sync(dir: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn repo_updated_signal_propagates_two_way_with_safe_ff_only() {
    let hub = Mac::start("hub", true).await;
    let mac_a = Mac::start("mac-a", false).await;
    let mac_b = Mac::start("mac-b", false).await;

    let tmp = std::env::temp_dir().join(format!("roger-sync-repo-upd-{}", Uuid::new_v4()));
    let bare = tmp.join("origin.git");
    let hub_repo = tmp.join("hub-repo");
    let a_repo = tmp.join("a-repo");
    let b_repo = tmp.join("b-repo");
    std::fs::create_dir_all(&bare).unwrap();
    run_git_sync(&bare, &["init", "--bare", "-b", "main"]);

    std::fs::create_dir_all(&hub_repo).unwrap();
    run_git_sync(&hub_repo, &["init", "-b", "main"]);
    run_git_sync(&hub_repo, &["config", "user.name", "Hub"]);
    run_git_sync(&hub_repo, &["config", "user.email", "hub@example.com"]);
    std::fs::write(hub_repo.join("README.md"), "v1\n").unwrap();
    run_git_sync(&hub_repo, &["add", "-A"]);
    run_git_sync(&hub_repo, &["commit", "-m", "initial"]);
    run_git_sync(&hub_repo, &["remote", "add", "origin", bare.to_str().unwrap()]);
    run_git_sync(&hub_repo, &["push", "-u", "origin", "main"]);

    for (clone_dir, name) in [(&a_repo, "MacA"), (&b_repo, "MacB")] {
        run_git_sync(
            &tmp,
            &["clone", bare.to_str().unwrap(), clone_dir.to_str().unwrap()],
        );
        run_git_sync(clone_dir, &["config", "user.name", name]);
        run_git_sync(
            clone_dir,
            &["config", "user.email", &format!("{name}@example.com")],
        );
    }

    let project = hub
        .state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "TwoWayRepo".to_string(),
            description: String::new(),
            path: Some(hub_repo.to_string_lossy().to_string()),
            github: None,
            color: "#1884fc".to_string(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(true),
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();

    mac_a.connect(&hub).await;
    mac_b.connect(&hub).await;
    until("project synced to both members", || async {
        mac_a.state.db.get_project(&project.id).unwrap().is_some()
            && mac_b.state.db.get_project(&project.id).unwrap().is_some()
    })
    .await;
    mac_a.in_step().await;
    mac_b.in_step().await;

    assert!(hub.state.sync.has_active_peers(true));
    assert!(mac_a.state.sync.has_active_peers(false));
    assert!(crate::coordination::orchestrator::origin_sync::should_poll_origin(&hub.state));
    assert!(crate::coordination::orchestrator::origin_sync::should_poll_origin(&mac_a.state));

    mac_a
        .state
        .db
        .update_project(
            &project.id,
            crate::models::UpdateProjectReq {
                path: Some(a_repo.to_string_lossy().to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    mac_b
        .state
        .db
        .update_project(
            &project.id,
            crate::models::UpdateProjectReq {
                path: Some(b_repo.to_string_lossy().to_string()),
                ..Default::default()
            },
        )
        .unwrap();

    std::fs::write(hub_repo.join("from_hub.txt"), "hub push\n").unwrap();
    run_git_sync(&hub_repo, &["add", "-A"]);
    run_git_sync(&hub_repo, &["commit", "-m", "hub commit"]);
    run_git_sync(&hub_repo, &["push", "origin", "main"]);
    let hub_sha = run_git_sync(&hub_repo, &["rev-parse", "HEAD"]);

    hub.state
        .sync
        .notify_repo_updated(&hub.state, &project.id, "main")
        .await;

    until("both members fast-forward to hub commit", || async {
        run_git_sync(&a_repo, &["rev-parse", "HEAD"]) == hub_sha
            && run_git_sync(&b_repo, &["rev-parse", "HEAD"]) == hub_sha
    })
    .await;

    std::fs::write(a_repo.join("from_a.txt"), "mac a push\n").unwrap();
    run_git_sync(&a_repo, &["add", "-A"]);
    run_git_sync(&a_repo, &["commit", "-m", "mac a commit"]);
    run_git_sync(&a_repo, &["push", "origin", "main"]);
    let a_sha = run_git_sync(&a_repo, &["rev-parse", "HEAD"]);

    mac_a
        .state
        .sync
        .notify_repo_updated(&mac_a.state, &project.id, "main")
        .await;

    until("hub and mac_b fast-forward to mac_a commit", || async {
        run_git_sync(&hub_repo, &["rev-parse", "HEAD"]) == a_sha
            && run_git_sync(&b_repo, &["rev-parse", "HEAD"]) == a_sha
    })
    .await;

    std::fs::write(b_repo.join("README.md"), "dirty edit on mac b\n").unwrap();

    std::fs::write(a_repo.join("diverged_a.txt"), "unpushed local commit\n").unwrap();
    run_git_sync(&a_repo, &["add", "-A"]);
    run_git_sync(&a_repo, &["commit", "-m", "local unpushed"]);
    let a_local_sha = run_git_sync(&a_repo, &["rev-parse", "HEAD"]);

    std::fs::write(hub_repo.join("hub_next.txt"), "another hub push\n").unwrap();
    run_git_sync(&hub_repo, &["add", "-A"]);
    run_git_sync(&hub_repo, &["commit", "-m", "hub next commit"]);
    run_git_sync(&hub_repo, &["push", "origin", "main"]);

    hub.state
        .sync
        .notify_repo_updated(&hub.state, &project.id, "main")
        .await;

    until("mac_b surfaces SkippedDirty and mac_a surfaces SkippedDiverged", || async {
        let a_status = mac_a
            .state
            .workers
            .list_cached_origin_statuses()
            .await
            .get(&project.id)
            .cloned();
        let b_status = mac_b
            .state
            .workers
            .list_cached_origin_statuses()
            .await
            .get(&project.id)
            .cloned();
        matches!(
            a_status.map(|s| s.hub),
            Some(roger_protocol::BaseSyncOutcome::SkippedDiverged {
                ahead: 1,
                behind: 1
            })
        ) && matches!(
            b_status.map(|s| s.hub),
            Some(roger_protocol::BaseSyncOutcome::SkippedDirty { behind: 1 })
        )
    })
    .await;

    assert_eq!(run_git_sync(&a_repo, &["rev-parse", "HEAD"]), a_local_sha);
    assert_eq!(run_git_sync(&b_repo, &["rev-parse", "HEAD"]), a_sha);
    assert_eq!(
        std::fs::read_to_string(b_repo.join("README.md")).unwrap(),
        "dirty edit on mac b\n"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_github_repo_on_two_macs_joins_and_keeps_each_local_path() {
    let (hub, book) = pair().await;
    let hub_proj = hub
        .state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "Mini Billing".to_string(),
            path: Some("/mini/billing".to_string()),
            github: Some("acme/billing".to_string()),
            ticket_prefix: Some("MB".to_string()),
            ..Default::default()
        })
        .unwrap();
    let book_proj = book
        .state
        .db
        .create_project(crate::models::CreateProjectReq {
            name: "Book Billing".to_string(),
            path: Some("/book/billing".to_string()),
            github: Some("Acme/Billing".to_string()),
            ticket_prefix: Some("BB".to_string()),
            ..Default::default()
        })
        .unwrap();
    let here = book.thread("On the book", Some(&book_proj.id));

    book.connect(&hub).await;
    until("the book's thread on the mini", || async {
        store::get_task(&hub.state.db, &here).unwrap().is_some()
    })
    .await;
    book.in_step().await;

    for (mac, expected_path) in [(&hub, "/mini/billing"), (&book, "/book/billing")] {
        assert_eq!(mac.count("SELECT count(*) FROM projects"), 1);
        assert_eq!(mac.count("SELECT count(*) FROM workspace_repos"), 1);
        let project = mac.state.db.get_project(&hub_proj.id).unwrap().unwrap();
        assert_eq!(project.path, expected_path);
        assert_eq!(project.repos.len(), 1);
        assert_eq!(project.repos[0].path, expected_path);
        assert_eq!(
            project.repos[0].github_repo.as_deref(),
            Some("acme/billing")
        );
        let task = store::get_task(&mac.state.db, &here).unwrap().unwrap();
        assert_eq!(task.project_id.as_deref(), Some(hub_proj.id.as_str()));
    }

    let extra_repo_id = roger_workspace::github::repo_id_for_github("acme/api");
    hub.state
        .db
        .add_workspace_repo(
            &hub_proj.id,
            roger_protocol::WorkspaceRepo {
                project_id: hub_proj.id.clone(),
                repo_id: extra_repo_id.clone(),
                github_repo: Some("acme/api".to_string()),
                remote_url: Some("https://github.com/acme/api.git".to_string()),
                default_branch: Some("main".to_string()),
                is_main: false,
                position: 1,
                path: "/mini/api".to_string(),
            },
        )
        .unwrap();
    until("second repo synced to book without overwriting path", || async {
        book.state
            .db
            .get_workspace_repo(&hub_proj.id, &extra_repo_id)
            .unwrap()
            .is_some()
    })
    .await;
    let book_extra = book
        .state
        .db
        .get_workspace_repo(&hub_proj.id, &extra_repo_id)
        .unwrap()
        .unwrap();
    assert_eq!(book_extra.path, "");
    assert_eq!(book_extra.github_repo.as_deref(), Some("acme/api"));

    book.state
        .db
        .update_workspace_repo(
            &hub_proj.id,
            &extra_repo_id,
            None,
            Some("/book/api".to_string()),
            None,
            None,
            None,
        )
        .unwrap();
    book.in_step().await;
    let hub_extra = hub
        .state
        .db
        .get_workspace_repo(&hub_proj.id, &extra_repo_id)
        .unwrap()
        .unwrap();
    assert_eq!(hub_extra.path, "/mini/api");
}
