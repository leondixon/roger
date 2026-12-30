use crate::coordination::orchestrator::store;
use crate::coordination::sandbox::{LaunchConfig, SandboxManager};
use crate::coordination::state::AppState;
use crate::db::Database;
use crate::runtime::agent_registry::AgentRegistry;
use serde_json::{json, Value};
use std::sync::Arc;

#[cfg(target_os = "macos")]
#[tokio::test]
async fn agents_cannot_use_sandboxes_and_an_unsupported_machine_says_why() {
    let dir = std::env::temp_dir().join(format!("roger-sandbox-access-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let mut state = AppState::new_with_data_dir(
        Database::open_in_memory().unwrap(),
        AgentRegistry::open_in_temp().unwrap(),
        dir.clone(),
        address.port(),
    );
    state.sandboxes = SandboxManager::with_config(LaunchConfig {
        roots: dir.join("roger-sandboxes"),
        backend_bin: dir.join("missing"),
        ..LaunchConfig::from_env()
    });
    let task = store::create_task(
        &state.db,
        store::CreateOrchTaskParams {
            title: "Mock".into(),
            goal: "Mock".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let mockup = store::create_artifact(
        &state.db,
        store::CreateOrchArtifactParams {
            task_id: task.id,
            decision_id: None,
            kind: "mockup".into(),
            title: "Mock".into(),
            path: None,
            content: Some("<!doctype html><script>mock()</script>".into()),
            metadata: None,
        },
    )
    .unwrap()
    .id;
    let app = crate::test_app::build_app(state.clone(), Arc::new(String::new()));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let base = format!("http://{address}");
    let session = state
        .session_tokens
        .mint("chat_1", "claude", &dir.to_string_lossy());
    let client = reqwest::Client::builder().no_proxy().build().unwrap();

    for (method, path) in [
        ("GET", "/api/sandboxes".to_string()),
        ("POST", "/api/sandboxes".into()),
        ("GET", "/api/sandboxes/sbx_1".into()),
        ("DELETE", "/api/sandboxes/sbx_1".into()),
        ("POST", "/api/sandboxes/sbx_1/reset".into()),
        ("POST", "/api/sandboxes/sbx_1/heartbeat".into()),
        (
            "GET",
            format!("/api/orchestrator/artifacts/{mockup}/preview?sandbox=sbx_1"),
        ),
    ] {
        let response = client
            .request(method.parse().unwrap(), format!("{base}{path}"))
            .bearer_auth(&session.token)
            .json(&json!({ "artifact_id": mockup }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 403, "{method} {path}");
    }

    let created = client
        .post(format!("{base}/api/sandboxes"))
        .json(&json!({ "artifact_id": mockup }))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 501);
    let list: Value = client
        .get(format!("{base}/api/sandboxes"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list["supported"], false);
    assert_eq!(
        list["unsupported_reason"],
        "Sandboxes need the backend's own program file, which is missing."
    );
    let _ = std::fs::remove_dir_all(&dir);
}
