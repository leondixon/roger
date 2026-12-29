use super::*;
use crate::coordination::orchestrator::home::away_home;
use crate::coordination::orchestrator::spawn::{spawn_orchestrator_task, SpawnTaskRequest};

fn draft(title: &str) -> SpawnTaskRequest {
    SpawnTaskRequest {
        title: title.to_string(),
        agent_id: Some("claude".to_string()),
        model: Some("opus-high".to_string()),
        start: false,
        ..Default::default()
    }
}

fn runs_on(mac: &Mac, task_id: &str) -> Option<String> {
    mac.state
        .db
        .with_conn(|conn| away_home(conn, task_id))
        .unwrap()
        .map(|home| home.name)
}

async fn connected() -> (Mac, Mac) {
    let (hub, laptop) = pair().await;
    laptop.connect(&hub).await;
    laptop.in_step().await;
    (hub, laptop)
}

fn threads(mac: &Mac) -> i64 {
    mac.count("SELECT count(*) FROM orch_tasks")
}

#[tokio::test]
async fn a_thread_left_on_auto_starts_on_the_hub() {
    let (hub, laptop) = connected().await;

    let outcome = spawn_orchestrator_task(&laptop.state, draft("Tidy the release notes"))
        .await
        .unwrap();

    assert_eq!(runs_on(&hub, &outcome.task.id), None);
    assert_eq!(runs_on(&laptop, &outcome.task.id), Some("mini".to_string()));
    assert_eq!(threads(&hub), 1);
    assert_eq!(threads(&laptop), 1);
}

#[tokio::test]
async fn a_thread_pinned_to_this_mac_starts_here() {
    let (_hub, laptop) = connected().await;
    let pinned = SpawnTaskRequest {
        requested_node_id: Some("local".to_string()),
        ..draft("Check the laptop only setup")
    };

    let outcome = spawn_orchestrator_task(&laptop.state, pinned).await.unwrap();

    assert_eq!(runs_on(&laptop, &outcome.task.id), None);
}

#[tokio::test]
async fn a_thread_starts_here_while_the_hub_is_away() {
    let (mut hub, laptop) = connected().await;
    hub.go_offline().await;

    let outcome = spawn_orchestrator_task(&laptop.state, draft("Work while on a train"))
        .await
        .unwrap();

    assert_eq!(runs_on(&laptop, &outcome.task.id), None);
    assert_eq!(threads(&hub), 0);
}

#[tokio::test]
async fn asking_the_hub_twice_makes_one_thread() {
    let (hub, laptop) = pair().await;
    let schema = hub
        .state
        .db
        .with_conn(|conn| {
            super::super::catalog::CATALOG
                .fingerprint(conn)
                .map_err(|e| e.to_string())
        })
        .unwrap();
    let ask = json!({
        "machine": laptop.state.sync.machine(),
        "name": "laptop",
        "schema": schema,
        "id": "sstart_once",
        "thread": draft("Only once please"),
    });

    let (first_status, first) = hub.call(Method::POST, "/api/sync/start", ask.clone()).await;
    let (again_status, again) = hub.call(Method::POST, "/api/sync/start", ask).await;

    assert_eq!((first_status, again_status), (200, 200), "{first} {again}");
    assert_eq!(first["task"]["id"], again["task"]["id"]);
    assert_eq!(threads(&hub), 1);
}
