use super::*;
use crate::worker::protocol::{
    WorkerCapabilities, WorkerNodeRecord, WorkerNodeStatus, WorkerTelemetry,
};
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

fn give_worker(hub: &Mac, status: WorkerNodeStatus) {
    let now = chrono::Utc::now().to_rfc3339();
    hub.state
        .db
        .insert_worker_node(&WorkerNodeRecord {
            id: "node_box".to_string(),
            worker_id: None,
            moved_to_hub: None,
            name: "box".to_string(),
            tailscale_url: "http://127.0.0.1:9".to_string(),
            token_secret_key: "worker/node_box/token".to_string(),
            enabled: true,
            no_project_work: false,
            auto_sync_configs: false,
            routing_priority: 100,
            max_slots_override: None,
            status,
            capabilities: WorkerCapabilities {
                supports_projectless_tasks: true,
                supports_turbo_leads: true,
                ..Default::default()
            },
            telemetry: WorkerTelemetry::default(),
            synced_config_hash: None,
            synced_config_at: None,
            last_seen_at: None,
            last_error: None,
            created_at: now.clone(),
            updated_at: now,
        })
        .unwrap();
}

#[tokio::test]
async fn a_thread_left_on_auto_goes_to_the_hub_for_one_of_its_workers() {
    let (hub, laptop) = connected().await;
    give_worker(&hub, WorkerNodeStatus::Offline);
    let waiting = SpawnTaskRequest {
        start: true,
        ..draft("Tidy the release notes")
    };

    let outcome = spawn_orchestrator_task(&laptop.state, waiting).await.unwrap();

    assert_eq!(runs_on(&laptop, &outcome.task.id), Some("mini".to_string()));
    let there = store::get_task(&hub.state.db, &outcome.task.id).unwrap().unwrap();
    assert_eq!(there.status, OrchTaskStatus::Queued);
    assert_eq!((there.requested_node_id, there.node_id), (None, None));
    assert!(!hub.state.orchestrator.is_task_active(&there.id).await);
    assert_eq!((threads(&hub), threads(&laptop)), (1, 1));
}

#[tokio::test]
async fn a_thread_left_on_auto_starts_here_when_no_worker_on_the_hub_could_take_it() {
    let (hub, laptop) = connected().await;

    let outcome = spawn_orchestrator_task(&laptop.state, draft("Tidy the release notes"))
        .await
        .unwrap();

    assert_eq!(runs_on(&laptop, &outcome.task.id), None);
    assert_eq!(threads(&hub), 0);
}

#[tokio::test]
async fn a_hub_without_project_work_says_so_and_starts_nothing_anywhere() {
    let (hub, laptop) = connected().await;
    let mut settings = hub.state.db.get_settings().unwrap();
    settings.local_no_project_work = true;
    hub.state.db.save_settings(&settings).unwrap();

    let (status, info) = hub.call(Method::GET, "/api/hub", Value::Null).await;
    let refused = spawn_orchestrator_task(&laptop.state, on_the_hub("Check the disk"))
        .await
        .unwrap_err()
        .into_message();

    assert_eq!((status, &info["no_project_work"]), (200, &json!(true)));
    assert!(
        refused.contains("This hub is set to no project work. Pick a worker or Auto."),
        "{refused}"
    );
    assert_eq!((threads(&hub), threads(&laptop)), (0, 0));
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
async fn auto_while_the_hub_is_away_refuses_instead_of_silently_starting_locally() {
    let (mut hub, laptop) = connected().await;
    hub.go_offline().await;

    let refused = spawn_orchestrator_task(&laptop.state, draft("Work while on a train"))
        .await
        .unwrap_err()
        .into_message();

    assert!(refused.contains("Hub is away"), "{refused}");
    assert_eq!((threads(&hub), threads(&laptop)), (0, 0));

    let pinned_local = SpawnTaskRequest {
        requested_node_id: Some("local".to_string()),
        ..draft("Work while on a train")
    };
    let outcome = spawn_orchestrator_task(&laptop.state, pinned_local)
        .await
        .unwrap();
    assert_eq!(runs_on(&laptop, &outcome.task.id), None);
    assert_eq!(threads(&hub), 0);
}

#[tokio::test]
async fn asking_the_hub_twice_makes_one_thread() {
    let (hub, laptop) = pair().await;
    give_worker(&hub, WorkerNodeStatus::Offline);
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

fn on_the_hub(title: &str) -> SpawnTaskRequest {
    SpawnTaskRequest {
        requested_node_id: Some("hub".to_string()),
        ..draft(title)
    }
}

#[tokio::test]
async fn a_thread_pinned_to_the_hub_runs_on_the_hub_itself() {
    let (hub, laptop) = connected().await;

    let outcome = spawn_orchestrator_task(&laptop.state, on_the_hub("Check the disk"))
        .await
        .unwrap();

    let there = store::get_task(&hub.state.db, &outcome.task.id).unwrap().unwrap();
    assert_eq!(there.requested_node_id.as_deref(), Some("local"));
    assert_eq!(runs_on(&laptop, &outcome.task.id), Some("mini".to_string()));
}

#[tokio::test]
async fn a_thread_pinned_to_the_hub_never_starts_anywhere_else() {
    let (mut hub, laptop) = connected().await;
    hub.go_offline().await;

    let refused = spawn_orchestrator_task(&laptop.state, on_the_hub("Check the disk"))
        .await
        .unwrap_err()
        .into_message();

    assert!(refused.contains("The hub did not start this thread"), "{refused}");
    assert_eq!(threads(&laptop), 0);
}

#[tokio::test]
async fn the_hub_treats_itself_as_local() {
    let (hub, _laptop) = connected().await;

    let outcome = spawn_orchestrator_task(&hub.state, on_the_hub("Check the disk"))
        .await
        .unwrap();

    assert_eq!(outcome.task.requested_node_id.as_deref(), Some("local"));
}

fn on_every_machine() -> SpawnTaskRequest {
    SpawnTaskRequest {
        requested_node_id: Some("every".to_string()),
        ..draft("Clear unused threads")
    }
}

#[tokio::test]
async fn an_action_for_every_machine_is_handed_to_the_hub() {
    let (hub, laptop) = connected().await;

    let outcome = spawn_orchestrator_task(&laptop.state, on_every_machine())
        .await
        .unwrap();

    assert_eq!(runs_on(&hub, &outcome.task.id), None);
    assert_eq!(runs_on(&laptop, &outcome.task.id), Some("mini".to_string()));
    let there = store::get_task(&hub.state.db, &outcome.task.id).unwrap().unwrap();
    let machines = there.machine_run.unwrap().machines;
    assert_eq!(machines.len(), 2);
    assert_eq!(machines[0].node_id, "local");
    assert_eq!(machines[1].name, "book");
    assert!(!machines[1].ready);
    assert_eq!(
        machines[1].not_run.as_deref(),
        Some("Not paired with the hub as a worker")
    );
}

#[tokio::test]
async fn a_mismatched_or_absent_hub_never_leaves_the_action_running_here() {
    let (mut hub, laptop) = connected().await;
    hub.state
        .db
        .with_conn(|conn| {
            conn.execute_batch("ALTER TABLE orch_tasks ADD COLUMN another_version TEXT")
                .map_err(|e| e.to_string())
        })
        .unwrap();
    for _ in 0..2 {
        let refused = spawn_orchestrator_task(&laptop.state, on_every_machine())
            .await
            .unwrap_err()
            .into_message();
        assert!(refused.contains("did not start this on every machine"), "{refused}");
        assert_eq!(threads(&laptop), 0);
        hub.go_offline().await;
    }
}
