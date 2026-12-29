use super::fallback_fixture::{exhaust, Harness, LIMIT_TEXT};
use crate::runtime::provider_limits::LimitProvider;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn refused_dispatcher_turn_is_retried_on_the_stand_in() {
    let harness = Harness::new(true, false);
    let db = &harness.state.db;
    let chat = db.create_orchestrator_chat("claude", "sonnet-low").unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://{}/api/chats/{}/messages",
        listener.local_addr().unwrap(),
        chat.id
    );
    let router = crate::test_app::build_router(harness.state.clone());
    tokio::spawn(async move { axum::serve(listener, router).await });
    let sent = reqwest::Client::new()
        .post(url)
        .json(&json!({ "content": "Hello" }))
        .send()
        .await
        .unwrap();
    assert_eq!(sent.status(), 202);
    tokio::time::timeout(Duration::from_secs(30), async {
        while harness
            .state
            .active_streams
            .lock()
            .await
            .contains_key(&chat.id)
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("dispatcher turn did not finish");

    let replies: Vec<_> = db
        .list_messages(&chat.id)
        .unwrap()
        .into_iter()
        .filter(|m| m.role == "assistant")
        .collect();
    assert_eq!(replies.len(), 1);
    assert!(!replies[0].content.contains(LIMIT_TEXT));
    assert_eq!(replies[0].model.as_deref(), Some("gemini-helium-low"));
    assert_eq!(db.get_chat(&chat.id).unwrap().unwrap().agent_id, "agy");
}

#[tokio::test]
async fn status_endpoints_follow_the_contract_and_publish_changes() {
    let harness = Harness::new(false, false);
    let app = crate::test_app::build_app(harness.state.clone(), Arc::new(String::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/api", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let client = reqwest::Client::new();
    let body = |response: reqwest::Response| async { response.json::<Value>().await.unwrap() };

    exhaust(&harness.state.db, LimitProvider::Claude);
    let now = body(client.get(format!("{base}/provider-limits")).send().await.unwrap()).await;
    assert_eq!(now["auto_switch"], true);
    assert_eq!(now["claude"]["exhausted"], true);
    assert_eq!(now["claude"]["reason"], "Claude hit its plan limit");
    assert_eq!(now["antigravity"]["resets_at"], Value::Null);
    assert_eq!(now["active_profile"], "claude_limit");
    assert_eq!(now["all_exhausted"], false);
    assert_eq!(now["effective"]["medium"]["agent"], "agy");
    assert_eq!(now["defaults"]["claude_limit"]["easy"]["model"], "gemini-helium-medium");
    assert_eq!(
        now["defaults"]["antigravity_limit"]["medium"]["model"],
        "sonnet-medium"
    );

    let mut events = harness.state.events.subscribe();
    client
        .patch(format!("{base}/settings"))
        .json(&json!({ "auto_switch_on_provider_limit": false }))
        .send()
        .await
        .unwrap();
    let published = serde_json::to_value(events.recv().await.unwrap()).unwrap();
    assert_eq!(published["type"], "provider_limits:updated");
    assert_eq!(published["payload"]["active_profile"], "all");

    let checked = body(
        client
            .post(format!("{base}/provider-limits/check"))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(checked["claude"]["exhausted"], true);
}
