use super::*;
use crate::coordination::orchestrator::spawn::{spawn_orchestrator_task, SpawnTaskRequest};
use crate::worker::protocol::{
    WorkerCapabilities, WorkerNodeRecord, WorkerNodeStatus, WorkerProbeResponse, WorkerTelemetry,
    WORKER_PROTOCOL_VERSION,
};
use axum::routing::{get, post};
use axum::{Json, Router};
use roger_protocol::{AdoptReply, HubWorkersResponse};

fn make_probe_response(node_id: &str) -> WorkerProbeResponse {
    WorkerProbeResponse {
        ok: true,
        node_id: node_id.to_string(),
        hostname: "worker-host".to_string(),
        worker_version: env!("CARGO_PKG_VERSION").to_string(),
        protocol_version: WORKER_PROTOCOL_VERSION,
        os: "linux".to_string(),
        arch: "x86_64".to_string(),
        target: None,
        build_id: None,
        commit: None,
        can_self_update: None,
        can_git_update: None,
        capabilities: WorkerCapabilities {
            supports_projectless_tasks: true,
            supports_turbo_leads: true,
            ..Default::default()
        },
        telemetry: WorkerTelemetry {
            ram_total_gb: 32.0,
            max_slots: 4,
            ..Default::default()
        },
        synced_config_hash: None,
        synced_config_at: None,
    }
}

async fn start_fake_worker(node_id: &str) -> (String, JoinHandle<()>) {
    let probe = make_probe_response(node_id);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().route(
        "/worker/probe",
        get(move || {
            let probe = probe.clone();
            async move { Json(probe) }
        }),
    );
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), handle)
}

async fn call_mcp_worker_pair_open(mac: &Mac, name: &str, url: &str) -> (u16, Value) {
    mac.call(
        Method::POST,
        "/mcp/orchestrator",
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "worker_pair_open",
                "arguments": {
                    "name": name,
                    "worker_url": url,
                    "pairing_token": "rgw_test_token_1234"
                }
            }
        }),
    )
    .await
}

fn insert_local_worker(
    mac: &Mac,
    id: &str,
    worker_id: Option<&str>,
    name: &str,
    url: &str,
) {
    let now = chrono::Utc::now().to_rfc3339();
    let secret_key = format!("worker/{id}/token");
    mac.state.mcp.secrets().set(&secret_key, "rgw_secret_tok").unwrap();
    mac.state
        .db
        .insert_worker_node(&WorkerNodeRecord {
            id: id.to_string(),
            worker_id: worker_id.map(str::to_string),
            moved_to_hub: None,
            name: name.to_string(),
            tailscale_url: url.to_string(),
            token_secret_key: secret_key,
            enabled: true,
            no_project_work: false,
            auto_sync_configs: false,
            routing_priority: 100,
            max_slots_override: None,
            status: WorkerNodeStatus::Offline,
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
async fn pairing_is_refused_on_not_set_up_and_worker_via_http_pair_card_and_mcp() {
    let mac = Mac::start("solo", false).await;

    let (status, body) = mac
        .call(
            Method::POST,
            "/api/workers/pair",
            json!({
                "name": "Box",
                "tailscale_url": "http://127.0.0.1:47822",
                "pairing_token": "rgw_tok"
            }),
        )
        .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"], "Set this machine up as a hub first.");

    let (status, body) = mac
        .call(
            Method::POST,
            "/api/workers/pair-cards",
            json!({
                "name": "Box",
                "worker_url": "http://127.0.0.1:47822",
                "pairing_token": "rgw_tok"
            }),
        )
        .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"], "Set this machine up as a hub first.");

    let (status, body) = call_mcp_worker_pair_open(&mac, "Box", "http://127.0.0.1:47822").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["result"]["isError"], json!(true), "{body}");
    assert!(
        body["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .contains("Set this machine up as a hub first."),
        "{body}"
    );

    let (status, body) = mac.call(Method::GET, "/api/workers", Value::Null).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["workers"], json!([]));

    let (status, body) = mac.call(Method::GET, "/api/hub/workers", Value::Null).await;
    assert_eq!(status, 200, "{body}");
    let hub_workers: HubWorkersResponse = serde_json::from_value(body).unwrap();
    assert!(!hub_workers.reachable);
    assert!(hub_workers.workers.is_empty());

    let (status, body) = mac
        .call(Method::GET, "/api/workers/github-tokens", Value::Null)
        .await;
    assert_eq!(status, 409, "{body}");

    let named_err = spawn_orchestrator_task(
        &mac.state,
        SpawnTaskRequest {
            title: "Run on named worker".into(),
            requested_node_id: Some("node_box".into()),
            start: false,
            ..Default::default()
        },
    )
    .await
    .unwrap_err()
    .into_message();
    assert!(named_err.contains("Set this machine up as a hub first."), "{named_err}");

    mac.state.set_worker_service_installed(true);

    let (status, body) = mac
        .call(
            Method::POST,
            "/api/workers/pair",
            json!({
                "name": "Box",
                "tailscale_url": "http://127.0.0.1:47822",
                "pairing_token": "rgw_tok"
            }),
        )
        .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(
        body["error"],
        "This machine is a worker. Add workers on its hub."
    );

    let (status, body) = mac
        .call(
            Method::POST,
            "/api/workers/pair-cards",
            json!({
                "name": "Box",
                "worker_url": "http://127.0.0.1:47822",
                "pairing_token": "rgw_tok"
            }),
        )
        .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(
        body["error"],
        "This machine is a worker. Add workers on its hub."
    );

    let (status, body) = call_mcp_worker_pair_open(&mac, "Box", "http://127.0.0.1:47822").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["result"]["isError"], json!(true), "{body}");
    assert!(
        body["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .contains("This machine is a worker. Add workers on its hub."),
        "{body}"
    );

    let named_err = spawn_orchestrator_task(
        &mac.state,
        SpawnTaskRequest {
            title: "Run on named worker".into(),
            requested_node_id: Some("node_box".into()),
            start: false,
            ..Default::default()
        },
    )
    .await
    .unwrap_err()
    .into_message();
    assert!(
        named_err.contains("This machine is a worker. Add workers on its hub."),
        "{named_err}"
    );
}

#[tokio::test]
async fn pairing_from_member_saves_only_on_hub_and_member_lists_hub_workers() {
    let (hub, laptop) = pair().await;
    laptop.connect(&hub).await;
    laptop.in_step().await;

    let (worker_url, fake_worker) = start_fake_worker("worker-machine-1").await;

    let (status, body) = laptop
        .call(
            Method::POST,
            "/api/workers/pair",
            json!({
                "name": "GPU Box",
                "tailscale_url": worker_url,
                "pairing_token": "rgw_tok_1234",
                "auto_sync_configs": false
            }),
        )
        .await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["name"], "GPU Box");
    assert_eq!(body["worker_id"], "worker-machine-1");

    let hub_nodes = hub.state.db.list_worker_nodes().unwrap();
    let laptop_nodes = laptop.state.db.list_worker_nodes().unwrap();
    assert_eq!(hub_nodes.len(), 1);
    assert_eq!(hub_nodes[0].worker_id.as_deref(), Some("worker-machine-1"));
    assert!(laptop_nodes.is_empty());

    let (status, body) = laptop.call(Method::GET, "/api/workers", Value::Null).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["workers"].as_array().unwrap().len(), 1);
    assert_eq!(body["workers"][0]["name"], "GPU Box");

    let (status, body) = laptop
        .call(Method::GET, "/api/hub/workers", Value::Null)
        .await;
    assert_eq!(status, 200, "{body}");
    let roster: HubWorkersResponse = serde_json::from_value(body).unwrap();
    assert!(roster.reachable);
    assert_eq!(roster.workers.len(), 1);
    assert_eq!(roster.workers[0].name, "GPU Box");
    assert!(roster.held.is_empty());

    let (status, mcp_body) = call_mcp_worker_pair_open(&laptop, "Card Box", &worker_url).await;
    assert_eq!(status, 200, "{mcp_body}");
    assert_ne!(mcp_body["result"]["isError"], json!(true), "{mcp_body}");
    assert_eq!(hub.state.worker_pair_cards.list(&hub.state).len(), 1);
    assert!(laptop.state.worker_pair_cards.list(&laptop.state).is_empty());

    let (status, cards) = laptop
        .call(Method::GET, "/api/workers/pair-cards", Value::Null)
        .await;
    assert_eq!(status, 200, "{cards}");
    assert_eq!(cards.as_array().unwrap().len(), 1);

    fake_worker.abort();
}

#[tokio::test]
async fn adopt_deduplicates_by_worker_id_and_url_and_refuses_hub_self() {
    let hub = Mac::start("mini", true).await;
    let hub_machine_id = hub.state.hub_identity.machine_id.clone();

    let (status, body) = hub
        .call(
            Method::POST,
            "/api/workers/adopt",
            json!({
                "name": "Hub Self",
                "tailscale_url": "http://100.64.0.1:47822",
                "pairing_token": "rgw_self",
                "worker_id": hub_machine_id,
                "enabled": true
            }),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let reply: AdoptReply = serde_json::from_value(body).unwrap();
    assert!(reply.already_registered);
    assert!(hub.state.db.list_worker_nodes().unwrap().is_empty());

    let (status, body) = hub
        .call(
            Method::POST,
            "/api/workers/adopt",
            json!({
                "name": "GPU Box",
                "tailscale_url": "http://100.64.0.10:47822",
                "pairing_token": "rgw_gpu",
                "worker_id": "w-gpu-1",
                "enabled": false,
                "routing_priority": 50
            }),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let first: AdoptReply = serde_json::from_value(body).unwrap();
    assert!(!first.already_registered);
    assert_eq!(first.worker.name, "GPU Box");
    assert_eq!(first.worker.routing_priority, 50);
    assert_eq!(hub.state.db.list_worker_nodes().unwrap().len(), 1);

    let (status, body) = hub
        .call(
            Method::POST,
            "/api/workers/adopt",
            json!({
                "name": "Renamed GPU",
                "tailscale_url": "http://100.64.0.99:47822",
                "pairing_token": "rgw_gpu_new",
                "worker_id": "w-gpu-1",
                "enabled": true,
                "routing_priority": 10
            }),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let second: AdoptReply = serde_json::from_value(body).unwrap();
    assert!(second.already_registered);
    assert_eq!(second.worker.id, first.worker.id);
    assert_eq!(second.worker.name, "GPU Box");
    assert_eq!(second.worker.routing_priority, 50);
    assert_eq!(hub.state.db.list_worker_nodes().unwrap().len(), 1);

    let (status, body) = hub
        .call(
            Method::POST,
            "/api/workers/adopt",
            json!({
                "name": "Same URL",
                "tailscale_url": "http://100.64.0.10:47822/",
                "pairing_token": "rgw_gpu",
                "enabled": true
            }),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let third: AdoptReply = serde_json::from_value(body).unwrap();
    assert!(third.already_registered);
    assert_eq!(third.worker.id, first.worker.id);
    assert_eq!(hub.state.db.list_worker_nodes().unwrap().len(), 1);
}

#[tokio::test]
async fn automatic_move_waits_for_unfinished_threads_moves_when_idle_and_is_idempotent() {
    let (hub, laptop) = pair().await;
    insert_local_worker(
        &laptop,
        "node_held",
        Some("w-held-1"),
        "Held Box",
        "http://100.64.0.42:47822",
    );

    let task = store::create_task(
        &laptop.state.db,
        CreateOrchTaskParams {
            title: "Busy held task".into(),
            goal: "Finish work".into(),
            agent_id: "claude".into(),
            model: "opus-high".into(),
            ..Default::default()
        },
    )
    .unwrap();
    store::update_task(
        &laptop.state.db,
        &task.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Running),
            node_id: Some(Some("node_held".to_string())),
            ..Default::default()
        },
    )
    .unwrap();

    laptop.connect(&hub).await;
    laptop.in_step().await;
    crate::sync::workers::move_held_workers_once(&laptop.state).await;

    assert!(hub.state.db.list_worker_nodes().unwrap().is_empty());
    let local_held = laptop.state.db.get_worker_node("node_held").unwrap().unwrap();
    assert!(local_held.moved_to_hub.is_none());

    let (status, body) = laptop
        .call(Method::GET, "/api/hub/workers", Value::Null)
        .await;
    assert_eq!(status, 200, "{body}");
    let roster: HubWorkersResponse = serde_json::from_value(body).unwrap();
    assert_eq!(roster.held.len(), 1);
    assert_eq!(roster.held[0].id, "node_held");
    assert_eq!(roster.held[0].unfinished_threads, 1);

    store::update_task(
        &laptop.state.db,
        &task.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            ..Default::default()
        },
    )
    .unwrap();

    crate::sync::workers::move_held_workers_once(&laptop.state).await;

    let hub_nodes = hub.state.db.list_worker_nodes().unwrap();
    assert_eq!(hub_nodes.len(), 1);
    assert_eq!(hub_nodes[0].worker_id.as_deref(), Some("w-held-1"));
    assert_eq!(hub_nodes[0].name, "Held Box");

    let moved_local = laptop.state.db.get_worker_node("node_held").unwrap().unwrap();
    assert_eq!(
        moved_local.moved_to_hub.as_deref(),
        Some(hub.state.hub_identity.machine_id.as_str())
    );
    assert!(!moved_local.enabled);

    let (status, body) = laptop
        .call(Method::GET, "/api/hub/workers", Value::Null)
        .await;
    assert_eq!(status, 200, "{body}");
    let roster: HubWorkersResponse = serde_json::from_value(body).unwrap();
    assert!(roster.held.is_empty());
    assert_eq!(roster.workers.len(), 1);

    laptop
        .state
        .db
        .set_worker_node_moved_to_hub("node_held", None)
        .unwrap();
    crate::sync::workers::move_held_workers_once(&laptop.state).await;

    assert_eq!(hub.state.db.list_worker_nodes().unwrap().len(), 1);
    let moved_again = laptop.state.db.get_worker_node("node_held").unwrap().unwrap();
    assert_eq!(
        moved_again.moved_to_hub.as_deref(),
        Some(hub.state.hub_identity.machine_id.as_str())
    );
    assert!(!moved_again.enabled);
}

#[tokio::test]
async fn when_hub_is_away_mutations_return_503_and_auto_or_named_spawns_do_not_start_locally() {
    let (mut hub, laptop) = pair().await;
    insert_local_worker(
        &hub,
        "node_box",
        Some("w-box-1"),
        "Box",
        "http://100.64.0.50:47822",
    );
    laptop.connect(&hub).await;
    laptop.in_step().await;

    let (status, body) = laptop.call(Method::GET, "/api/workers", Value::Null).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["workers"].as_array().unwrap().len(), 1);

    hub.go_offline().await;

    let (status, body) = laptop.call(Method::GET, "/api/workers", Value::Null).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["workers"].as_array().unwrap().len(), 1);

    let (status, body) = laptop
        .call(Method::GET, "/api/hub/workers", Value::Null)
        .await;
    assert_eq!(status, 200, "{body}");
    let roster: HubWorkersResponse = serde_json::from_value(body).unwrap();
    assert!(!roster.reachable);
    assert!(roster.as_of.is_some());
    assert_eq!(roster.workers.len(), 1);

    let (status, _) = laptop
        .call(
            Method::POST,
            "/api/workers/pair",
            json!({
                "name": "New",
                "tailscale_url": "http://127.0.0.1:47822",
                "pairing_token": "rgw_tok"
            }),
        )
        .await;
    assert_eq!(status, 503);

    let (status, _) = laptop
        .call(
            Method::PATCH,
            "/api/workers/node_box",
            json!({ "name": "Renamed" }),
        )
        .await;
    assert_eq!(status, 503);

    let (status, _) = laptop
        .call(Method::DELETE, "/api/workers/node_box", Value::Null)
        .await;
    assert_eq!(status, 503);

    let (status, _) = laptop
        .call(Method::POST, "/api/workers/sync-all", json!({}))
        .await;
    assert_eq!(status, 503);

    let (status, _) = laptop
        .call(Method::GET, "/api/workers/github-tokens", Value::Null)
        .await;
    assert_eq!(status, 503);

    let named_err = spawn_orchestrator_task(
        &laptop.state,
        SpawnTaskRequest {
            title: "Named worker while away".into(),
            requested_node_id: Some("node_box".into()),
            start: false,
            ..Default::default()
        },
    )
    .await
    .unwrap_err()
    .into_message();
    assert!(named_err.contains("The hub did not start this thread"), "{named_err}");

    let auto_err = spawn_orchestrator_task(
        &laptop.state,
        SpawnTaskRequest {
            title: "Auto while away".into(),
            start: false,
            ..Default::default()
        },
    )
    .await
    .unwrap_err()
    .into_message();
    assert!(auto_err.contains("Hub is away"), "{auto_err}");
    assert_eq!(laptop.count("SELECT count(*) FROM orch_tasks"), 0);

    let local_ok = spawn_orchestrator_task(
        &laptop.state,
        SpawnTaskRequest {
            title: "Explicit local while away".into(),
            requested_node_id: Some("local".into()),
            start: false,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(local_ok.task.requested_node_id.as_deref(), Some("local"));
    assert_eq!(laptop.count("SELECT count(*) FROM orch_tasks"), 1);
}

#[tokio::test]
async fn connect_and_disconnect_publish_hub_info_updated_and_decode_minimal_hub_worker() {
    let hub = Mac::start("Raspberry Pi 5", true).await;
    let laptop = Mac::start("MacBook", false).await;
    let mut events = laptop.state.events.subscribe();

    laptop.connect(&hub).await;
    let mut saw_member = false;
    while let Ok(ev) = events.try_recv() {
        if let crate::events::ServerEvent::HubInfoUpdated(info) = ev {
            if info.role == roger_protocol::MachineRole::Member {
                saw_member = true;
            }
        }
    }
    assert!(saw_member, "connecting to a hub should publish HubInfoUpdated with Member role");

    let (status, _) = laptop.call(Method::DELETE, "/api/sync/hub", Value::Null).await;
    assert_eq!(status, 200);
    let mut saw_not_set_up = false;
    while let Ok(ev) = events.try_recv() {
        if let crate::events::ServerEvent::HubInfoUpdated(info) = ev {
            if info.role == roger_protocol::MachineRole::NotSetUp {
                saw_not_set_up = true;
            }
        }
    }
    assert!(
        saw_not_set_up,
        "disconnecting from a hub should publish HubInfoUpdated with NotSetUp role"
    );

    let minimal = json!({
        "id": "node_legacy",
        "name": "Legacy Worker",
        "tailscale_url": "http://100.64.0.9:47822",
        "enabled": true,
        "status": "online"
    });
    let parsed: crate::worker::protocol::WorkerNodeView =
        serde_json::from_value(minimal).expect("minimal worker payload from older hub should decode");
    assert_eq!(parsed.id, "node_legacy");
    assert_eq!(parsed.name, "Legacy Worker");
}

#[tokio::test]
async fn slow_worker_update_forwarded_from_member_does_not_timeout_as_unreachable_hub() {
    let (mut hub, laptop) = pair().await;
    laptop.connect(&hub).await;
    laptop.in_step().await;
    laptop
        .state
        .sync
        .set_forward_timeout(Duration::from_millis(150));

    let probe = make_probe_response("worker-slow-1");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let fake_worker_app = Router::new()
        .route(
            "/worker/probe",
            get(move || {
                let probe = probe.clone();
                async move {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    Json(probe)
                }
            }),
        )
        .route(
            "/worker/update",
            post(|| async {
                tokio::time::sleep(Duration::from_millis(300)).await;
                Json(json!({ "ok": true }))
            }),
        );
    let fake_worker = tokio::spawn(async move {
        let _ = axum::serve(listener, fake_worker_app).await;
    });

    let now = chrono::Utc::now().to_rfc3339();
    let secret_key = "worker/node_slow/token".to_string();
    hub.state.mcp.secrets().set(&secret_key, "rgw_slow").unwrap();
    hub.state
        .db
        .insert_worker_node(&WorkerNodeRecord {
            id: "node_slow".to_string(),
            worker_id: Some("worker-slow-1".to_string()),
            moved_to_hub: None,
            name: "Slow Box".to_string(),
            tailscale_url: format!("http://{addr}"),
            token_secret_key: secret_key,
            enabled: true,
            no_project_work: false,
            auto_sync_configs: false,
            routing_priority: 100,
            max_slots_override: None,
            status: WorkerNodeStatus::Online,
            capabilities: WorkerCapabilities {
                os: Some(std::env::consts::OS.to_string()),
                arch: Some(std::env::consts::ARCH.to_string()),
                can_self_update: Some(true),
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

    let timed_out = crate::sync::forward_to_hub(
        &laptop.state,
        reqwest::Method::POST,
        "/api/workers/node_slow/test",
        None,
    )
    .await;
    assert_eq!(timed_out.status(), axum::http::StatusCode::SERVICE_UNAVAILABLE);

    let (status, body) = laptop
        .call(Method::POST, "/api/workers/node_slow/update", Value::Null)
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["update_status"]["state"], "restarting");

    let (status, list) = laptop.call(Method::GET, "/api/workers", Value::Null).await;
    assert_eq!(status, 200, "{list}");
    assert_eq!(list["workers"][0]["update_status"]["state"], "restarting");

    hub.go_offline().await;
    let (status, body) = laptop
        .call(Method::POST, "/api/workers/node_slow/update", Value::Null)
        .await;
    assert_eq!(status, 503, "{body}");
    assert_eq!(body["error"], "The hub can't be reached.");

    fake_worker.abort();
}
