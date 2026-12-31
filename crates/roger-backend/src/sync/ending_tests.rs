use super::*;
use crate::coordination::orchestrator::types::OrchTask;

const ROOT: &str = "/api/orchestrator/tasks";

fn task(mac: &Mac, id: &str) -> Option<OrchTask> {
    store::get_task(&mac.state.db, id).unwrap()
}

fn sql(mac: &Mac, text: &str) {
    mac.state
        .db
        .with_conn(|conn| conn.execute_batch(text).map_err(|e| e.to_string()))
        .unwrap();
}

fn queue_merge(mac: &Mac, id: &str) {
    sql(
        mac,
        &format!("UPDATE orch_tasks SET merge_queued=1, status='shipping' WHERE id='{id}'"),
    );
}

async fn arrives(mac: &Mac, id: &str) {
    until("the thread to arrive", || async { task(mac, id).is_some() }).await;
}

fn asked(id: &str, from: &Mac, task: &str, method: &str, end: &str) -> Request {
    Request {
        id: id.to_string(),
        from: from.state.sync.machine().to_string(),
        task_id: task.to_string(),
        method: method.to_string(),
        path: format!("{ROOT}/{task}{end}"),
        body: Value::Null,
        seen: Value::Null,
        created_at: chrono::Utc::now().to_rfc3339(),
    }
}

fn minutes_ago(minutes: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::minutes(minutes)).to_rfc3339()
}

async fn end_all_four(from: &Mac, home: &Mac, ids: &[String; 4]) {
    let [cancel, stop, merge, delete] = ids;
    for (method, path) in [
        (Method::POST, format!("{ROOT}/{cancel}/cancel")),
        (Method::POST, format!("{ROOT}/{stop}/stop")),
        (Method::DELETE, format!("{ROOT}/{merge}/merge")),
        (Method::DELETE, format!("{ROOT}/{delete}")),
    ] {
        let (code, body) = from.call(method, &path, Value::Null).await;
        assert_eq!(code, 200, "{path}: {body}");
    }
    until("all four done at home", || async {
        task(home, cancel).unwrap().status == OrchTaskStatus::Cancelled
            && task(home, stop).unwrap().status == OrchTaskStatus::Paused
            && !task(home, merge).unwrap().merge_queued
            && task(home, delete).is_none()
    })
    .await;
    until("all four shown where they were asked", || async {
        task(from, cancel).unwrap().status == OrchTaskStatus::Cancelled
            && task(from, stop).unwrap().status == OrchTaskStatus::Paused
            && !task(from, merge).unwrap().merge_queued
            && task(from, delete).is_none()
    })
    .await;
}

fn four_threads(home: &Mac) -> [String; 4] {
    let ids = ["Cancel", "Stop", "Merge", "Delete"].map(|title| home.thread(title, None));
    sql(
        home,
        &format!("UPDATE orch_tasks SET status='queued' WHERE id='{}'", ids[1]),
    );
    queue_merge(home, &ids[2]);
    ids
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_on_the_hub_can_be_ended_from_another_mac() {
    let (hub, book) = pair().await;
    let ids = four_threads(&hub);
    book.connect(&hub).await;
    arrives(&book, &ids[3]).await;
    book.in_step().await;
    end_all_four(&book, &hub, &ids).await;
    assert_eq!(book.count("SELECT count(*) FROM sync_requests"), 0);
    assert_eq!(book.count("SELECT count(*) FROM orch_decisions"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn versions_that_differ_do_not_stop_a_thread_from_being_ended() {
    let (hub, mut book) = pair().await;
    let ids = four_threads(&hub);
    book.connect(&hub).await;
    arrives(&book, &ids[3]).await;
    book.in_step().await;
    book.go_offline().await;
    for task in crate::sync::hold(&book.state.sync.loops).drain(..) {
        task.abort();
    }
    sql(&hub, "ALTER TABLE orch_tasks ADD COLUMN from_a_newer_roger TEXT");
    let agents = AgentRegistry::open(&book.dir).unwrap();
    let db = Database::open(&book.dir).unwrap();
    let mut again = ServerState::new_with_data_dir(db, agents, book.dir.clone(), 0);
    again.hub_identity.name = "book".to_string();
    again.sync = Arc::new(crate::sync::SyncService::new(book.state.sync.machine()));
    crate::sync::resume(&again).unwrap();
    book.state = again;
    book.go_online().await;
    crate::sync::start(&book.state);
    book.connect(&hub).await;
    until("the versions to be compared", || async {
        status(&book.state).unwrap().state == SyncState::NeedsUpdate
    })
    .await;
    end_all_four(&book, &hub, &ids).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_on_a_third_machine_is_ended_through_the_hub() {
    let (hub, book) = pair().await;
    let studio = Mac::start("studio", false).await;
    let ids = four_threads(&studio);
    studio.connect(&hub).await;
    book.connect(&hub).await;
    arrives(&book, &ids[3]).await;
    book.in_step().await;
    let from_hub = studio.thread("Ended from the hub", None);
    arrives(&hub, &from_hub).await;
    end_all_four(&book, &studio, &ids).await;
    let path = format!("{ROOT}/{from_hub}");
    let (code, body) = hub.call(Method::DELETE, &path, Value::Null).await;
    assert_eq!((code, &body["waiting_for"]), (200, &json!("studio")));
    until("the hub's request done", || async {
        task(&studio, &from_hub).is_none() && task(&hub, &from_hub).is_none()
    })
    .await;
    until("nothing left waiting", || async {
        book.count("SELECT count(*) FROM sync_requests") == 0
            && hub.count("SELECT count(*) FROM sync_requests") == 0
    })
    .await;
    for mac in [&hub, &book, &studio] {
        assert_eq!(mac.count("SELECT count(*) FROM orch_decisions"), 0);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ending_a_thread_waits_for_a_hub_that_is_away() {
    let (mut hub, book) = pair().await;
    let doomed = hub.thread("Delete me", None);
    let ended = hub.thread("Cancel me", None);
    book.connect(&hub).await;
    arrives(&book, &ended).await;
    book.in_step().await;
    hub.go_offline().await;
    let path = format!("{ROOT}/{doomed}");
    for _ in 0..2 {
        let (code, body) = book.call(Method::DELETE, &path, Value::Null).await;
        assert_eq!(code, 200, "{body}");
        assert_eq!(body["waiting_for"], "mini");
        assert_eq!(body["deleted"], false);
    }
    let path = format!("{ROOT}/{ended}/cancel");
    let (_, body) = book.call(Method::POST, &path, Value::Null).await;
    assert_eq!(body["status"], "paused");
    assert_eq!(
        body["current_activity"],
        "Waiting for mini to cancel this thread"
    );
    assert_eq!(book.count("SELECT count(*) FROM sync_requests"), 2);
    assert!(task(&book, &doomed).is_some());
    hub.go_online().await;
    // why: a question still open on the old connection would otherwise hold up the next one.
    hub.thread("News", None);
    book.state.sync.nudge();
    until("both done everywhere", || async {
        [&hub, &book].iter().all(|mac| {
            task(mac, &doomed).is_none()
                && task(mac, &ended).unwrap().status == OrchTaskStatus::Cancelled
        })
    })
    .await;
    until("nothing left waiting", || async {
        book.count("SELECT count(*) FROM sync_requests") == 0
    })
    .await;
    assert_eq!(book.count("SELECT count(*) FROM orch_decisions"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_late_request_does_no_harm() {
    let (hub, book) = pair().await;
    let merged = hub.thread("Merged", None);
    sql(
        &hub,
        "UPDATE orch_tasks SET status='completed', merged_at='2026-12-30T00:00:00Z'",
    );
    let cancel = asked("sreq_cancel", &book, &merged, "POST", "/cancel");
    let outcome = requests::run(&hub.state, &cancel, false).await.unwrap();
    assert_eq!(outcome.state, OutcomeState::Done);
    assert_eq!(
        task(&hub, &merged).unwrap().status,
        OrchTaskStatus::Completed
    );

    let shipping = hub.thread("Shipping", None);
    queue_merge(&hub, &shipping);
    let mut late = asked("sreq_late", &book, &shipping, "DELETE", "/merge");
    late.created_at = minutes_ago(11);
    let outcome = requests::run(&hub.state, &late, false).await.unwrap();
    assert_eq!(outcome.state, OutcomeState::Failed);
    assert!(task(&hub, &shipping).unwrap().merge_queued);
    assert!(hub
        .open_card(&shipping, "The merge was not cancelled")
        .is_some());

    let old = hub.thread("Old", None);
    let mut delete = asked("sreq_old", &book, &old, "DELETE", "");
    delete.created_at = minutes_ago(60 * 24 * 31);
    requests::run(&hub.state, &delete, false).await.unwrap();
    let card = hub.open_card(&old, "This thread was not deleted").unwrap();
    let path = format!("/api/orchestrator/decisions/{card}/resolve");
    let (code, body) = hub
        .call(Method::POST, &path, json!({ "option_id": "retry" }))
        .await;
    assert_eq!(code, 200, "{body}");
    assert!(task(&hub, &old).is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queued_request_can_only_do_what_is_allowed_to_its_own_thread() {
    let (hub, book) = pair().await;
    let mine = hub.thread("Named", None);
    let other = hub.thread("Another", None);
    let mut crossed = asked("sreq_crossed", &book, &other, "DELETE", "");
    crossed.task_id = mine.clone();
    let unlisted = asked("sreq_unlisted", &book, &mine, "POST", "/accept");
    for request in [&crossed, &unlisted] {
        hub.state
            .db
            .with_conn(|conn| requests::remember(conn, request))
            .unwrap();
    }
    requests::run_waiting(&hub.state).await.unwrap();
    assert!(task(&hub, &other).is_some());
    assert!(task(&hub, &mine).unwrap().acknowledged_at.is_none());
    assert_eq!(
        hub.count("SELECT count(*) FROM sync_request_results WHERE state='failed'"),
        2
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mac_without_a_hub_says_how_to_reach_the_thread() {
    let (hub, book) = pair().await;
    let id = hub.thread("On the hub", None);
    book.connect(&hub).await;
    arrives(&book, &id).await;
    book.in_step().await;
    book.call(Method::DELETE, "/api/sync/hub", Value::Null).await;
    let (code, body) = book
        .call(Method::DELETE, &format!("{ROOT}/{id}"), Value::Null)
        .await;
    assert_eq!(code, 409);
    let error = body["error"].as_str().unwrap();
    assert!(error.contains("Connect this machine to the hub"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_orchestrator_chat_ends_threads_anywhere_and_a_threads_agent_does_not() {
    let (hub, book) = pair().await;
    let cancelled = hub.thread("Cancel", None);
    let deleted = hub.thread("Delete", None);
    book.connect(&hub).await;
    arrives(&book, &deleted).await;
    book.in_step().await;
    let worker = book.thread("Working here", None);
    let folder = book.dir.to_string_lossy();
    let token = book
        .state
        .session_tokens
        .mint(&worker, "claude", &folder)
        .token;
    for name in ["task_cancel", "task_stop", "task_delete"] {
        for id in [&deleted, &worker] {
            let answer = reqwest::Client::new()
                .post(format!(
                    "http://127.0.0.1:{}/mcp/orchestrator?role=task-worker",
                    book.port
                ))
                .bearer_auth(&token)
                .json(&json!({
                    "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": { "name": name, "arguments": { "task_id": id } }
                }))
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            assert!(answer.contains("Unknown tool"), "{answer}");
        }
    }
    let args = json!({ "task_id": cancelled });
    let answer = recovery_tests::tool(&book, "task_cancel", args).await;
    assert!(answer.contains("runs_on"), "{answer}");
    let args = json!({ "task_id": deleted });
    recovery_tests::tool(&book, "task_delete", args).await;
    let args = json!({ "task_id": worker });
    recovery_tests::tool(&book, "task_delete", args).await;
    assert_eq!(
        task(&hub, &cancelled).unwrap().status,
        OrchTaskStatus::Cancelled
    );
    assert!(task(&hub, &deleted).is_none());
    assert!(task(&book, &worker).is_none());
}
