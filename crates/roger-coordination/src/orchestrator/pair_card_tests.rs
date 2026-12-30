use super::store::{self, CreateOrchTaskParams};
use crate::state::{AppState, AuthContext};
use crate::db::Database;
use crate::mcp::server::protocol::ToolOutput;
use crate::runtime::acp_manager::SessionTokenInfo;
use crate::runtime::agent_registry::AgentRegistry;
use crate::worker::protocol::{
    WorkerAgentCapability, WorkerCapabilities, WorkerProbeResponse, WorkerTelemetry,
};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use roger_protocol::{WorkerPairCard, WorkerPairCardStatus, WorkerPairProbeState};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;
use uuid::Uuid;

struct PairCardFixture {
    base: String,
    client: reqwest::Client,
    state: AppState,
    tmp: PathBuf,
}

impl Drop for PairCardFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

fn unwrap_tool_json(output: ToolOutput) -> Value {
    match output {
        ToolOutput::Json(val) => val,
        ToolOutput::Error(err) => panic!("unexpected tool error: {err}"),
    }
}

async fn setup_fixture() -> PairCardFixture {
    let tmp = std::env::temp_dir().join(format!("roger-pair-card-{}", Uuid::new_v4()));
    let data = tmp.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let db = Database::open(&data).unwrap();
    let agents = AgentRegistry::open_in_temp().unwrap();
    let state = AppState::new_with_data_dir(db, agents, data, 0);

    let app = crate::test_app::build_router(state.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    PairCardFixture {
        base: format!("http://{addr}"),
        client: reqwest::Client::new(),
        state,
        tmp,
    }
}

#[derive(Clone)]
struct MockWorkerState {
    expected_token: Arc<Mutex<String>>,
    node_id: String,
    hostname: String,
}

async fn spawn_mock_worker(
    token: &str,
    node_id: &str,
    hostname: &str,
) -> (String, MockWorkerState) {
    let shared = MockWorkerState {
        expected_token: Arc::new(Mutex::new(token.to_string())),
        node_id: node_id.to_string(),
        hostname: hostname.to_string(),
    };
    let app = Router::new()
        .route(
            "/worker/probe",
            get(
                |State(st): State<MockWorkerState>, headers: HeaderMap| async move {
                    let expected = st.expected_token.lock().unwrap().clone();
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if auth != format!("Bearer {expected}") {
                        return (
                            StatusCode::UNAUTHORIZED,
                            Json(json!({ "error": "unauthorized" })),
                        )
                            .into_response();
                    }
                    let resp = WorkerProbeResponse {
                        ok: true,
                        node_id: st.node_id.clone(),
                        worker_version: "0.1.0-alpha.1".into(),
                        protocol_version: 1,
                        hostname: st.hostname.clone(),
                        os: "linux".into(),
                        arch: "x86_64".into(),
                        target: None,
                        build_id: None,
                        commit: None,
                        can_self_update: Some(false),
                        can_git_update: Some(false),
                        capabilities: WorkerCapabilities {
                            agents: vec![WorkerAgentCapability {
                                id: "claude".into(),
                                available: true,
                                version: Some("1.0.0".into()),
                                logged_in: true,
                                problem: None,
                            }],
                            max_concurrent_tasks: 4,
                            max_heavy_commands: 2,
                            os: Some("linux".into()),
                            arch: Some("x86_64".into()),
                            cpu_model: Some("Test CPU".into()),
                            gpu_model: None,
                            gpu_vram_mb: None,
                            worker_version: Some("0.1.0-alpha.1".into()),
                            protocol_version: Some(1),
                            build_id: None,
                            commit: None,
                            commit_epoch: None,
                            built_at_epoch: None,
                            build_profile: None,
                            git_dirty: None,
                            can_self_update: Some(false),
                            can_git_update: Some(false),
                            ..Default::default()
                        },
                        telemetry: WorkerTelemetry {
                            cpu_pct: 12.0,
                            gpu_pct: None,
                            ram_pct: 25.0,
                            ram_total_gb: 32.0,
                            ..Default::default()
                        },
                        synced_config_hash: None,
                        synced_config_at: None,
                    };
                    Json(resp).into_response()
                },
            ),
        )
        .with_state(shared.clone());

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (format!("http://{addr}"), shared)
}

#[tokio::test]
async fn worker_pair_open_seals_token_dedups_and_captures_task_source() {
    let fx = setup_fixture().await;
    let task = store::create_task(
        &fx.state.db,
        CreateOrchTaskParams {
            title: "Set up GCP Spot 1".into(),
            goal: "Provision worker".into(),
            agent_id: "claude".into(),
            model: "sonnet".into(),
            ..Default::default()
        },
    )
    .unwrap();

    let auth = AuthContext::AgentSession(SessionTokenInfo {
        token: "clks_test".into(),
        chat_id: task.id.clone(),
        provider_id: "claude".into(),
        workspace_dir: "/tmp".into(),
    });
    let raw_token = "rgw_0123456789abcdef0123456789abcdef";

    let first_json = unwrap_tool_json(fx.state.worker_pair_cards.open_tool(
        &fx.state,
        &auth,
        &json!({
            "name": "GCP Spot 1",
            "worker_url": "100.76.192.2:47822/",
            "pairing_token": raw_token,
            "node_id": "wkr_d2a049540593"
        }),
    ));
    assert_eq!(first_json["opened"], true);
    let card_id = first_json["card_id"].as_str().unwrap().to_string();

    let cards = fx.state.worker_pair_cards.list(&fx.state);
    assert_eq!(cards.len(), 1);
    let card = &cards[0];
    assert_eq!(card.id, card_id);
    assert_eq!(card.worker_url, "http://100.76.192.2:47822");
    assert_eq!(card.node_id.as_deref(), Some("wkr_d2a049540593"));
    assert_eq!(card.source_task_id.as_deref(), Some(task.id.as_str()));
    assert_eq!(card.source_title.as_deref(), Some("Set up GCP Spot 1"));
    assert!(card.has_token);
    assert_eq!(card.token_preview.as_deref(), Some("rgw_••••••••cdef"));

    let serialized = serde_json::to_string(card).unwrap();
    assert!(!serialized.contains(raw_token));

    let disk_json =
        std::fs::read_to_string(fx.state.data_dir.join("worker_pair_cards.json")).unwrap();
    assert!(!disk_json.contains(raw_token));

    let second_json = unwrap_tool_json(fx.state.worker_pair_cards.open_tool(
        &fx.state,
        &auth,
        &json!({
            "name": "GCP Spot 1 Renamed",
            "worker_url": "http://100.76.192.2:47822",
            "node_id": "wkr_d2a049540593"
        }),
    ));
    assert_eq!(second_json["card_id"], card_id);
    let cards = fx.state.worker_pair_cards.list(&fx.state);
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].name, "GCP Spot 1 Renamed");
    assert!(cards[0].has_token);
}

#[tokio::test]
async fn pair_card_routes_reject_agent_session_and_clean_up_on_dismiss() {
    let fx = setup_fixture().await;
    let raw_token = "rgw_secret_token_9999";
    let opened = unwrap_tool_json(fx.state.worker_pair_cards.open_tool(
        &fx.state,
        &AuthContext::UiClient,
        &json!({
            "name": "Spot Node",
            "worker_url": "http://100.76.192.3:47822",
            "pairing_token": raw_token
        }),
    ));
    let card_id = opened["card_id"].as_str().unwrap().to_string();

    let agent_info = SessionTokenInfo {
        token: "clks_agent".into(),
        chat_id: "otask_untrusted".into(),
        provider_id: "claude".into(),
        workspace_dir: "/tmp".into(),
    };
    let app = crate::test_app::build_router(fx.state.clone())
        .layer(axum::Extension(AuthContext::AgentSession(agent_info)));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let auth_base = format!("http://{addr}");

    let list_resp = fx
        .client
        .get(format!("{auth_base}/api/workers/pair-cards"))
        .send()
        .await
        .unwrap();
    assert_eq!(list_resp.status(), StatusCode::FORBIDDEN);

    let pair_resp = fx
        .client
        .post(format!("{auth_base}/api/workers/pair-cards/{card_id}/pair"))
        .json(&json!({
            "name": "Spot Node",
            "worker_url": "http://100.76.192.3:47822",
            "auto_sync_configs": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(pair_resp.status(), StatusCode::FORBIDDEN);

    let dismiss_resp = fx
        .client
        .post(format!(
            "{}/api/workers/pair-cards/{card_id}/dismiss",
            fx.base
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(dismiss_resp.status(), StatusCode::OK);
    assert!(fx.state.worker_pair_cards.list(&fx.state).is_empty());
    let stored = fx
        .state
        .mcp
        .secrets()
        .get(&format!("worker_pair_card/{card_id}/token"))
        .unwrap();
    assert!(stored.is_none());
}

#[tokio::test]
async fn pair_card_probes_pairs_and_updates_existing_worker() {
    let fx = setup_fixture().await;
    let token_v1 = "rgw_aaaaaaaaaaaaaaaaaaaa1111";
    let (worker_url, mock_worker) =
        spawn_mock_worker(token_v1, "wkr_actual_01", "gcp-spot-1").await;

    let opened = unwrap_tool_json(fx.state.worker_pair_cards.open_tool(
        &fx.state,
        &AuthContext::UiClient,
        &json!({
            "name": "GCP Spot 1",
            "worker_url": worker_url,
            "pairing_token": token_v1,
            "node_id": "wkr_expected_mismatch",
            "auto_sync_configs": false
        }),
    ));
    let card_id = opened["card_id"].as_str().unwrap().to_string();

    let probed: WorkerPairCard = fx
        .client
        .post(format!("{}/api/workers/pair-cards/{card_id}/probe", fx.base))
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    match &probed.probe {
        Some(WorkerPairProbeState::Passed(preview)) => {
            assert_eq!(preview.node_id, "wkr_actual_01");
            assert_eq!(preview.node_id_matches, Some(false));
            assert_eq!(preview.hostname, "gcp-spot-1");
            assert_eq!(preview.capabilities.agents.len(), 1);
        }
        other => panic!("expected Passed probe, got {other:?}"),
    }

    let paired: WorkerPairCard = fx
        .client
        .post(format!("{}/api/workers/pair-cards/{card_id}/pair", fx.base))
        .json(&json!({
            "name": "GCP Spot 1",
            "worker_url": worker_url,
            "auto_sync_configs": false
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let paired_worker_id = match paired.state {
        WorkerPairCardStatus::Paired {
            worker_id,
            updated_existing,
        } => {
            assert!(!updated_existing);
            worker_id
        }
        other => panic!("expected Paired state, got {other:?}"),
    };
    let stored = fx
        .state
        .mcp
        .secrets()
        .get(&format!("worker_pair_card/{card_id}/token"))
        .unwrap();
    assert!(stored.is_none());

    let token_v2 = "rgw_bbbbbbbbbbbbbbbbbbbb2222";
    *mock_worker.expected_token.lock().unwrap() = token_v2.to_string();

    let rot_json = unwrap_tool_json(fx.state.worker_pair_cards.open_tool(
        &fx.state,
        &AuthContext::UiClient,
        &json!({
            "name": "GCP Spot 1 Rotated",
            "worker_url": worker_url,
            "pairing_token": token_v2,
            "node_id": "wkr_actual_01",
            "auto_sync_configs": false
        }),
    ));
    assert_eq!(rot_json["already_paired"], true);
    let rot_card_id = rot_json["card_id"].as_str().unwrap().to_string();

    let updated: WorkerPairCard = fx
        .client
        .post(format!(
            "{}/api/workers/pair-cards/{rot_card_id}/pair",
            fx.base
        ))
        .json(&json!({
            "name": "GCP Spot 1 Rotated",
            "worker_url": worker_url,
            "auto_sync_configs": false
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    match updated.state {
        WorkerPairCardStatus::Paired {
            worker_id,
            updated_existing,
        } => {
            assert!(updated_existing);
            assert_eq!(worker_id, paired_worker_id);
        }
        other => panic!("expected Paired(updated_existing=true), got {other:?}"),
    }

    let nodes = fx.state.db.list_worker_nodes().unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].name, "GCP Spot 1 Rotated");
}
