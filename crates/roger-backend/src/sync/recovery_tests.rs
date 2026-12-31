use super::*;
use crate::coordination::orchestrator::blockers;

const GONE: &str = "Deleted on another Mac";
const LOST: &str = "A message was not delivered";

async fn leave(mac: &Mac) {
    mac.call(Method::DELETE, "/api/sync/hub", Value::Null).await;
}

async fn arrives(mac: &Mac, task: &str) {
    until("the thread", || async {
        store::get_task(&mac.state.db, task).unwrap().is_some()
    })
    .await;
    mac.in_step().await;
}

fn sql(mac: &Mac, text: &str) {
    mac.state
        .db
        .with_conn(|conn| conn.execute_batch(text).map_err(|e| e.to_string()))
        .unwrap();
}

fn message(id: &str, from: &Mac, task: &str, text: &str) -> Request {
    Request {
        id: id.to_string(),
        from: from.state.sync.machine().to_string(),
        task_id: task.to_string(),
        method: "POST".to_string(),
        path: format!("/api/orchestrator/tasks/{task}/send"),
        body: json!({ "content": text }),
        seen: Value::Null,
        created_at: chrono::Utc::now().to_rfc3339(),
    }
}

fn save_and_show(mac: &Mac, request: &Request) {
    mac.state
        .db
        .with_conn(|conn| {
            requests::remember(conn, request)?;
            requests::show(&mac.state.sync, conn, request)
        })
        .unwrap();
}

pub(super) async fn tool(mac: &Mac, name: &str, args: Value) -> String {
    let chat = mac
        .state
        .db
        .create_orchestrator_chat("claude", "opus-high")
        .unwrap();
    let folder = mac.dir.to_string_lossy();
    let token = mac
        .state
        .session_tokens
        .mint(&chat.id, "claude", &folder)
        .token;
    let call = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": name, "arguments": args }
    });
    reqwest::Client::new()
        .post(format!(
            "http://127.0.0.1:{}/mcp/orchestrator?role=orchestrator",
            mac.port
        ))
        .bearer_auth(token)
        .json(&call)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hub_restored_from_a_backup_gets_everything_again() {
    let (mut hub, book) = pair().await;
    let desk = Mac::start("desk", false).await;
    let old = hub.thread("Before the backup", None);
    for mac in [&book, &desk] {
        mac.connect(&hub).await;
        arrives(mac, &old).await;
    }
    let backup = hub.dir.join("backup.db");
    sql(&hub, &format!("VACUUM INTO '{}'", backup.display()));
    let after = desk.thread("After the backup", None);
    arrives(&hub, &after).await;
    arrives(&book, &after).await;
    desk.in_step().await;

    hub.go_offline().await;
    sql(
        &hub,
        &format!(
            "PRAGMA foreign_keys=OFF; ATTACH '{}' AS old;
             DROP TRIGGER sync_orch_tasks_delete;
             DELETE FROM orch_tasks; INSERT INTO orch_tasks SELECT * FROM old.orch_tasks;
             DELETE FROM sync_rows; INSERT INTO sync_rows SELECT * FROM old.sync_rows;
             DELETE FROM sync_marks; INSERT INTO sync_marks SELECT * FROM old.sync_marks;
             DELETE FROM sync_state; INSERT INTO sync_state SELECT * FROM old.sync_state;
             DETACH old; PRAGMA foreign_keys=ON;",
            backup.display()
        ),
    );
    assert!(store::get_task(&hub.state.db, &after).unwrap().is_none());
    for n in 0..30 {
        hub.thread(&format!("Work since the restore {n}"), None);
    }
    hub.go_online().await;
    arrives(&hub, &after).await;
    for mac in [&hub, &book, &desk] {
        until("every thread", || async {
            mac.count("SELECT count(*) FROM orch_tasks") == 32
        })
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edit_on_the_hub_outlives_the_thread_being_deleted_at_home() {
    let (hub, book) = pair().await;
    let task = book.thread("On the book", None);
    let plan = book.plan(&task, "first\n");
    book.connect(&hub).await;
    until("the plan", || async { hub.text(&plan).is_some() }).await;
    book.in_step().await;
    leave(&book).await;
    let path = format!("/api/orchestrator/artifacts/{plan}");
    let (code, _) = hub
        .call(Method::PATCH, &path, edit("typed on the hub\n"))
        .await;
    assert_eq!(code, 200);
    store::delete_task(&book.state.db, &task).unwrap();
    book.connect(&hub).await;
    until("the card", || async {
        hub.open_card(&task, GONE).is_some()
    })
    .await;
    let card = hub.open_card(&task, GONE).unwrap();
    let path = format!("/api/orchestrator/decisions/{card}/resolve");
    let (code, body) = hub
        .call(Method::POST, &path, json!({ "option_id": "keep" }))
        .await;
    assert_eq!(code, 200, "{body}");
    assert_eq!(hub.text(&plan).as_deref(), Some("typed on the hub\n"));
    until("it back on the book", || async {
        book.text(&plan).as_deref() == Some("typed on the hub\n")
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn keeping_a_deleted_thread_carries_out_each_waiting_change_once() {
    let (mut hub, book) = pair().await;
    let task = hub.thread("On the hub", None);
    let plan = hub.plan(&task, "first\n");
    let question = hub.question(&task);
    book.connect(&hub).await;
    until("the thread", || async {
        book.text(&plan).is_some()
            && store::get_decision(&book.state.db, &question)
                .unwrap()
                .is_some()
    })
    .await;
    book.in_step().await;
    hub.go_offline().await;
    let path = format!("/api/orchestrator/artifacts/{plan}");
    book.call(Method::PATCH, &path, edit("changed\n")).await;
    let path = format!("/api/orchestrator/decisions/{question}/resolve");
    book.call(
        Method::POST,
        &path,
        json!({ "answer": "Red", "resume": false }),
    )
    .await;
    store::delete_task(&hub.state.db, &task).unwrap();
    hub.go_online().await;
    until("the card", || async {
        book.open_card(&task, GONE).is_some()
    })
    .await;
    let card = book.open_card(&task, GONE).unwrap();
    let path = format!("/api/orchestrator/decisions/{card}/resolve");
    let (code, body) = book
        .call(Method::POST, &path, json!({ "option_id": "keep" }))
        .await;
    assert_eq!(code, 200, "{body}");
    assert!(book.open_card(&task, GONE).is_none());
    assert_eq!(book.answer(&question).as_deref(), Some("Red"));
    assert_eq!(book.text(&plan).as_deref(), Some("changed\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_tools_cannot_reach_a_thread_elsewhere_by_another_name() {
    let (hub, book) = pair().await;
    let task = hub.thread("On the hub", None);
    let question = hub.question(&task);
    book.connect(&hub).await;
    until("the question", || async {
        store::get_decision(&book.state.db, &question)
            .unwrap()
            .is_some()
    })
    .await;
    book.in_step().await;
    for (name, args) in [
        (
            "task_decide",
            json!({ "id": question, "answer": "Red", "resume": false }),
        ),
        (
            "task_group",
            json!({ "task_ids": [task], "title": "Parent" }),
        ),
        (
            "task_spawn_subthreads",
            json!({ "parent_task_id": task, "subthreads": [] }),
        ),
    ] {
        let answer = tool(&book, name, args).await;
        assert!(answer.contains("runs on mini"), "{name}: {answer}");
    }
    assert_eq!(book.answer(&question), None);
    assert_eq!(book.count("SELECT count(*) FROM orch_tasks"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_project_code_taken_while_apart_does_not_stop_syncing() {
    let (hub, book) = pair().await;
    let add = |mac: &Mac, id: &str, prefix: &str| {
        sql(
            mac,
            &format!(
                "INSERT INTO projects(id,name,path,ticket_prefix,created_at,updated_at)
                 VALUES('{id}','{id}','/x','{prefix}','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')"
            ),
        );
    };
    add(&hub, "p-one", "ONE");
    book.connect(&hub).await;
    until("the project", || async {
        book.count("SELECT count(*) FROM projects") == 1
    })
    .await;
    book.in_step().await;
    leave(&book).await;
    add(&book, "p-web", "WEB");
    sql(
        &hub,
        "UPDATE projects SET ticket_prefix='WEB', updated_at='2026-06-01T00:00:00Z'",
    );
    let later = hub.thread("Later", None);
    book.connect(&hub).await;
    arrives(&book, &later).await;
    for mac in [&hub, &book] {
        until("both projects", || async {
            mac.count("SELECT count(DISTINCT ticket_prefix) FROM projects") == 2
                && mac
                    .count("SELECT count(*) FROM projects WHERE id='p-one' AND ticket_prefix='WEB'")
                    == 1
        })
        .await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_live_message_cut_short_at_the_hub_asks_instead_of_hanging() {
    let (hub, book) = pair().await;
    let task = hub.thread("On the hub", None);
    book.connect(&hub).await;
    arrives(&book, &task).await;
    leave(&book).await;
    let request = message("sreq_live", &book, &task, "hello");
    hub.state
        .db
        .with_conn(|conn| requests::claim(&hub.state.sync, conn, &request))
        .unwrap();
    requests::recover_interrupted(&hub.state).await.unwrap();
    assert!(hub.open_card(&task, LOST).is_some());
    save_and_show(&book, &request);
    book.connect(&hub).await;
    until("nothing waiting", || async {
        book.count("SELECT count(*) FROM sync_requests") == 0
            && hub.count("SELECT count(*) FROM sync_requests") == 0
    })
    .await;
    assert_eq!(hub.count("SELECT count(*) FROM orch_decisions"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_nobody_heard_becomes_a_card() {
    let (hub, book) = pair().await;
    let task = hub.thread("On the hub", None);
    book.connect(&hub).await;
    arrives(&book, &task).await;
    leave(&book).await;
    let other = hub.thread("Blocker", None);
    blockers::block(&hub.state, &task, &[other], None)
        .await
        .unwrap();
    let request = message("sreq_lost", &book, &task, "important");
    let outcome = requests::run_checked(&hub.state, &request).await.unwrap();
    assert_eq!(outcome.state, OutcomeState::Failed);
    assert_eq!(hub.count("SELECT count(*) FROM sync_requests"), 0);
    assert!(
        hub.open_card(&task, LOST).is_none(),
        "the person may have been told"
    );
    sql(
        &hub,
        "UPDATE sync_request_results SET finished_at='2026-01-01T00:00:00Z'",
    );
    save_and_show(&book, &request);
    book.connect(&hub).await;
    until("the card", || async {
        hub.open_card(&task, LOST).is_some()
    })
    .await;
    until("nothing shown as waiting", || async {
        book.count("SELECT count(*) FROM sync_requests") == 0
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_that_waited_too_long_asks_first() {
    let (hub, book) = pair().await;
    let task = hub.thread("On the hub", None);
    let mut request = message("sreq_old", &book, &task, "from last month");
    request.created_at = "2026-01-01T00:00:00Z".to_string();
    let outcome = requests::run(&hub.state, &request, false).await.unwrap();
    assert_eq!(outcome.state, OutcomeState::Failed);
    assert!(hub.open_card(&task, LOST).is_some());
    assert_eq!(hub.count("SELECT count(*) FROM orch_task_messages"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_waiting_at_start_is_done_and_an_early_try_is_not_lost() {
    let (hub, _book) = pair().await;
    let task = hub.thread("On the hub", None);
    let plan = hub.plan(&task, "first\n");
    let dir = hub.dir.clone();
    let agents = AgentRegistry::open(&dir).unwrap();
    let mut early = ServerState::new_with_data_dir(Database::open(&dir).unwrap(), agents, dir, 0);
    early.hub_identity.hub = true;
    crate::sync::resume(&early).unwrap();
    let request = Request {
        method: "PATCH".to_string(),
        path: format!("/api/orchestrator/artifacts/{plan}"),
        body: edit("new\n"),
        seen: json!({ "content": "first\n" }),
        ..message("sreq_early", &hub, &task, "")
    };
    assert!(requests::run(&early, &request, false).await.is_err());
    assert_eq!(hub.count("SELECT count(*) FROM sync_request_results"), 0);
    let outcome = requests::run(&hub.state, &request, false).await.unwrap();
    assert_eq!(outcome.state, OutcomeState::Done);
    assert_eq!(hub.text(&plan).as_deref(), Some("new\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn ending_a_thread_does_not_start_one_that_waits_on_another_mac() {
    let (hub, book) = pair().await;
    let blocker = hub.thread("Blocker", None);
    let waiter = book.thread("Waiter", None);
    book.connect(&hub).await;
    arrives(&book, &blocker).await;
    arrives(&hub, &waiter).await;
    blockers::block(&book.state, &waiter, std::slice::from_ref(&blocker), None)
        .await
        .unwrap();
    until("the hold on the hub", || async {
        hub.count("SELECT count(*) FROM orch_task_waits") == 1
    })
    .await;
    book.in_step().await;
    leave(&book).await;
    let path = format!("/api/orchestrator/tasks/{blocker}/cancel");
    let (code, _) = hub.call(Method::POST, &path, json!({})).await;
    assert_eq!(code, 200);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let copy = store::get_task(&hub.state.db, &waiter).unwrap().unwrap();
    assert_eq!(copy.current_activity, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_one_mac_keeps_a_thread_that_both_changed_after_it_was_deleted() {
    let (mut hub, book) = pair().await;
    let desk = Mac::start("desk", false).await;
    let task = hub.thread("On the hub", None);
    let plan = hub.plan(&task, "first\n");
    for mac in [&book, &desk] {
        mac.connect(&hub).await;
        until("the plan", || async { mac.text(&plan).is_some() }).await;
        mac.in_step().await;
    }
    hub.go_offline().await;
    let path = format!("/api/orchestrator/artifacts/{plan}");
    book.call(Method::PATCH, &path, edit("from the book\n"))
        .await;
    desk.call(Method::PATCH, &path, edit("from the desk\n"))
        .await;
    store::delete_task(&hub.state.db, &task).unwrap();
    hub.go_online().await;
    until("one home", || async {
        let home = "SELECT count(*) FROM orch_tasks WHERE home_machine_id IS NULL";
        hub.count("SELECT count(*) FROM orch_tasks") == 1
            && book.count("SELECT count(*) FROM orch_tasks") == 1
            && desk.count("SELECT count(*) FROM orch_tasks") == 1
            && book.count(home) + desk.count(home) == 1
    })
    .await;
    let keeper = if book.count("SELECT count(*) FROM orch_tasks WHERE home_machine_id IS NULL") == 1
    {
        &book
    } else {
        &desk
    };
    until("the other edit asked about", || async {
        keeper.open_card(&task, "Edited twice").is_some()
    })
    .await;
    assert!(keeper.open_card(&task, GONE).is_some());
}
