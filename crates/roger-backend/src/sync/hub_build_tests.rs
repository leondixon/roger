use super::*;

fn hub_plan(hub: &Mac) -> String {
    hub.state.agents.register_fast_mock();
    let mut settings = hub.state.db.get_settings().unwrap();
    settings.antigravity_working_dir = hub.dir.to_string_lossy().to_string();
    hub.state.db.save_settings(&settings).unwrap();
    let task = store::create_task(
        &hub.state.db,
        CreateOrchTaskParams {
            title: "Boot settings".to_string(),
            goal: "Boot settings".to_string(),
            agent_id: "mock".to_string(),
            model: "mock-default".to_string(),
            ..Default::default()
        },
    )
    .unwrap();
    hub.plan(&task.id, "# Plan\n\n## Design\nUse SSH.\n");
    store::create_decision(
        &hub.state.db,
        CreateOrchDecisionParams {
            task_id: task.id,
            kind: Some("plan".to_string()),
            title: "Plan".to_string(),
            question: "Approve?".to_string(),
            summary: String::new(),
            options: Vec::new(),
            questions: Vec::new(),
        },
    )
    .unwrap()
    .id
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plan_note_from_another_mac_is_refined_on_the_hub() {
    let (hub, book) = pair().await;
    let decision = hub_plan(&hub);
    book.connect(&hub).await;
    book.in_step().await;

    let (status, body) = book
        .call(
            Method::POST,
            &format!("/api/orchestrator/decisions/{decision}/refinements"),
            json!({ "content": "Explain the SSH choice.", "auto_split": false }),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["side_chats"].as_array().unwrap().len(), 1, "{body}");

    let path = format!("/api/orchestrator/decisions/{decision}/side-chats");
    until("the refinement to reach the other Mac", || async {
        let (status, body) = book.call(Method::GET, &path, Value::Null).await;
        status == 200
            && body["side_chats"][0]["working"] == json!(false)
            && body["side_chats"][0]["messages"].as_array().map(Vec::len) == Some(2)
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn another_mac_loads_pairing_cards_from_the_hub() {
    let (hub, book) = pair().await;
    book.connect(&hub).await;
    book.in_step().await;

    let (status, body) = book
        .call(Method::GET, "/api/workers/pair-cards", Value::Null)
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!([]));
}
