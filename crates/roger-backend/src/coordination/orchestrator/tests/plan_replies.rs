use super::fixtures::{spawn_test_server, post_json};
use super::super::*;
use super::super::store::{self, CreateOrchArtifactParams, CreateOrchDecisionParams, CreateOrchTaskParams};
use super::super::types::*;
use crate::coordination::state::AppState;
use axum::http::StatusCode;
use serde_json::{json, Value};

fn quote(label: &str, text: &str) -> OrchPlanReplyQuote {
    OrchPlanReplyQuote {
        label: label.into(),
        text: text.into(),
        section_heading: Some("Scope".into()),
    }
}

fn joined(pieces: &[plan_replies::NotePiece]) -> String {
    pieces.iter().map(|p| p.text.as_str()).collect()
}

#[test]
fn plan_note_pieces_reproduce_the_content() {
    let quotes = [
        quote("“Cache it”", "Cache it"),
        quote("“Cache”", "Cache"),
        quote("“Cache it”", "Cache it"),
        quote("“Missing”", "Missing"),
    ];
    let content =
        "\n  Why “Cache it”? Seems odd. “Cache” é.g. here!\n\nAlso “Cache it” again, e.g. v1.2  ";
    let pieces = plan_replies::split_note_pieces(content, &quotes);
    assert_eq!(joined(&pieces), content);
    assert_eq!(
        pieces.iter().filter_map(|p| p.quote).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    assert!(pieces.iter().all(|p| !p.text.trim().is_empty()));
}

#[test]
fn plan_note_grouping_loses_no_text() {
    let quotes = [quote("“A”", "Alpha"), quote("“B”", "Beta")];
    let content =
        "“A” should be bigger. Ok. “B” is wrong. Please also add logging here. Thanks.";
    let pieces = plan_replies::split_note_pieces(content, &quotes);
    assert_eq!(pieces.len(), 7);

    // Unknown and repeated indexes are ignored, an empty group is dropped, and pieces 2,
    // 3, 4, 5 and 6 are left out by the agent.
    let raw = r#"```json
{"replies":[{"title":"Size","pieces":[0,1,99,-1]},{"title":"Empty","pieces":[1,42]}]}
```"#;
    let groups = plan_replies::parse_sorted_groups(raw, &pieces).unwrap();
    let mut covered: Vec<usize> = groups.iter().flat_map(|g| g.pieces.clone()).collect();
    covered.sort_unstable();
    assert_eq!(covered, (0..pieces.len()).collect::<Vec<_>>());
    let drafts = plan_replies::draft_replies(&pieces, &quotes, groups);
    assert_eq!(drafts.len(), 2);
    assert_eq!(drafts[0].title, "Size");
    assert_eq!(drafts[0].quotes, vec![quotes[0].clone()]);
    assert_eq!(drafts[1].quotes, vec![quotes[1].clone()]);
    assert!(drafts[1].content.contains("Please also add logging here."));

    // Short leftovers join their neighbour.
    let raw = r#"{"replies":[{"title":"Size","pieces":[0,1]},{"title":"Wrong","pieces":[3,4]},{"title":"Logs","pieces":[5]}]}"#;
    let groups = plan_replies::parse_sorted_groups(raw, &pieces).unwrap();
    assert_eq!(
        groups.iter().map(|g| g.pieces.clone()).collect::<Vec<_>>(),
        vec![vec![0, 1, 2], vec![3, 4], vec![5, 6]]
    );

    for unusable in ["no json", "{\"replies\":[]}", "{\"replies\":[{\"pieces\":[99]}]}"] {
        assert!(plan_replies::parse_sorted_groups(unusable, &pieces).is_none());
    }
}

#[test]
fn plan_note_fallback_is_one_reply_per_quote() {
    let quotes = [
        quote("“A”", "Alpha"),
        quote("“B”", "Beta"),
        quote("“Gone”", "Gone"),
    ];
    let content = "First, “A” is too small. “B” is wrong.";
    let pieces = plan_replies::split_note_pieces(content, &quotes);
    let drafts = plan_replies::draft_replies(
        &pieces,
        &quotes,
        plan_replies::fallback_groups(&pieces),
    );
    assert_eq!(drafts.len(), 2);
    assert_eq!(drafts[0].content, "First, “A” is too small.");
    assert_eq!(drafts[0].title, "First, is too small.");
    assert_eq!(drafts[0].quotes, vec![quotes[2].clone(), quotes[0].clone()]);
    assert_eq!(drafts[1].content, "“B” is wrong.");

    let only_quote = plan_replies::split_note_pieces("“A”", &quotes[..1]);
    let drafts = plan_replies::draft_replies(
        &only_quote,
        &quotes[..1],
        plan_replies::fallback_groups(&only_quote),
    );
    assert_eq!(drafts[0].title, "Alpha");
}

#[test]
fn plan_change_blocks_are_parsed_and_stripped() {
    use plan_replies::{parse_plan_change, strip_plan_change, PlanChangeOutcome};

    let block = r#"<plan-change>{"summary":"S","edits":[{"section_heading":"H","before":"a","after":"b"}]}</plan-change>"#;
    let PlanChangeOutcome::Proposed(change) = parse_plan_change(&format!("Sure.\n{block}"))
    else {
        panic!("expected a change");
    };
    assert_eq!(change.edits[0].before, "a");
    let fenced = "<plan-change>\n```json\n{\"summary\":\"S\",\"edits\":[]}\n```\n</plan-change>";
    assert!(matches!(
        parse_plan_change(fenced),
        PlanChangeOutcome::Proposed(_)
    ));
    assert_eq!(
        parse_plan_change("Fine <plan-change>none</plan-change>"),
        PlanChangeOutcome::Withdrawn
    );
    assert_eq!(
        parse_plan_change("No block here"),
        PlanChangeOutcome::Unchanged
    );
    for unreadable in [
        "<plan-change>{broken</plan-change>",
        "<plan-change>{\"summary\":\"two\nlines\",\"edits\":[]}</plan-change>",
        "<plan-change>{\"summary\":\"S\",\"edits\":[]}",
    ] {
        assert_eq!(parse_plan_change(unreadable), PlanChangeOutcome::Unreadable);
    }
    assert!(matches!(
        parse_plan_change(&format!("{block} <plan-change>{{broken</plan-change>")),
        PlanChangeOutcome::Proposed(_)
    ));

    assert_eq!(strip_plan_change(&format!("Sure.\n{block}\n")), "Sure.");
    assert_eq!(strip_plan_change(&format!("A {block} B")), "A  B");
    assert_eq!(
        strip_plan_change(&format!("Sure.\n```json\n{block}\n```")),
        "Sure."
    );
    for end in 1..block.len() {
        assert_eq!(strip_plan_change(&format!("Sure. {}", &block[..end])), "Sure.");
    }
}

#[tokio::test]
async fn plan_context_uses_the_newest_spec() {
    let (_base, state, tmp) = spawn_test_server().await;
    let (task, decision) = seed_plan(&state, &tmp);
    for (title, content, decision_id) in [
        ("v1", "Old plan", Some(decision.id.clone())),
        ("v2", "Revised plan", Some(decision.id.clone())),
        ("other", "Unrelated later spec", None),
    ] {
        store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id,
                kind: "spec".into(),
                title: title.into(),
                path: None,
                content: Some(content.into()),
                metadata: None,
            },
        )
        .unwrap();
    }
    let plan = |decision_id: &str| {
        decision_chat::resolve_primary_plan_markdown(&state, &task, decision_id)
    };
    assert_eq!(plan(&decision.id).as_deref(), Some("Revised plan"));
    assert_eq!(plan("odec_other").as_deref(), Some("Unrelated later spec"));
    let _ = std::fs::remove_dir_all(&tmp);
}

fn seed_plan(state: &AppState, tmp: &std::path::Path) -> (OrchTask, OrchDecision) {
    // Without a registered mock, turns for a "mock" task fall back to the real `agy` CLI.
    assert!(
        crate::runtime::agent_registry::resolve_mock_acp_binary().is_some(),
        "run `cargo build --bin roger-mock-acp` first"
    );
    state
        .agents
        .upsert(crate::models::UpsertAgentReq {
            id: "mock".into(),
            name: "Mock ACP Agent".into(),
            description: String::new(),
            transport: "acp".into(),
            command: "roger-mock-acp".into(),
            args: vec![],
            env: Default::default(),
            default_model: "mock-default".into(),
            enabled: true,
        })
        .unwrap();
    let mut settings = state.db.get_settings().unwrap();
    settings.antigravity_working_dir = tmp.to_string_lossy().to_string();
    state.db.save_settings(&settings).unwrap();
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: "Plan reply test".into(),
            goal: "Verify plan replies".into(),
            agent_id: "mock".into(),
            model: "mock-default".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let decision = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            kind: Some("plan".into()),
            title: "Plan card".into(),
            question: "Review the plan".into(),
            summary: String::new(),
            options: vec![],
            questions: vec![],
        },
    )
    .unwrap();
    (task, decision)
}

/// The mock agent echoes the last line of the prompt, so this makes it draft a change.
fn change_request(name: &str) -> String {
    format!(
        "“{name}” should change.\n<plan-change>{{\"summary\":\"Change {name}\",\"edits\":[{{\"section_heading\":\"Scope\",\"before\":\"old {name}\",\"after\":\"new {name}\"}}]}}</plan-change>"
    )
}

async fn post_api(base: &str, path: &str, body: Value) -> (StatusCode, Value) {
    post_json(format!("{base}/api/orchestrator/{path}"), body).await
}

async fn wait_for_idle_replies(state: &AppState, decision_id: &str) -> Vec<OrchPlanReply> {
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let replies = store::list_plan_replies(&state.db, decision_id).unwrap();
            if replies.iter().all(|r| !r.working) {
                return replies;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("plan reply turns did not finish")
}

/// Creates one reply per name, each with a drafted change, and returns their ids.
async fn seed_replies(
    base: &str,
    state: &AppState,
    decision_id: &str,
    names: &[&str],
) -> Vec<String> {
    let content: Vec<String> = names.iter().map(|n| change_request(n)).collect();
    let quotes: Vec<Value> = names
        .iter()
        .map(|n| json!({ "label": format!("“{n}”"), "text": format!("old {n}") }))
        .collect();
    let (status, body) = post_api(
        base,
        &format!("decisions/{decision_id}/replies"),
        json!({ "content": content.join("\n"), "quotes": quotes }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let replies = wait_for_idle_replies(state, decision_id).await;
    for reply in &replies {
        assert_eq!(reply.error, None);
        assert!(reply.proposed_change.is_some(), "{}", reply.title);
    }
    replies.into_iter().map(|r| r.id).collect()
}

fn thread_prompts(state: &AppState, task_id: &str) -> Vec<String> {
    store::list_task_messages(&state.db, task_id)
        .unwrap()
        .into_iter()
        .filter(|m| m.role == "user")
        .map(|m| m.content)
        .collect()
}

fn decision_status(state: &AppState, id: &str) -> String {
    store::get_decision(&state.db, id).unwrap().unwrap().status
}

#[tokio::test]
async fn titled_plan_reply_is_one_reply_kept_as_written() {
    let (base, state, tmp) = spawn_test_server().await;
    let (_, decision) = seed_plan(&state, &tmp);
    *state.orchestrator.plan_split_test_hook.lock().unwrap() =
        Some(std::sync::Arc::new(|_| panic!("a titled note must not be split")));
    let content = "From Slack:\n\n> Sam, 10:31\n> First point.\n> Second point.";
    let (status, body) = post_api(&base, &format!("decisions/{}/replies", decision.id),
        json!({ "title": "From Slack: Sam", "content": content }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let replies = body["replies"].as_array().unwrap();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0]["title"], "From Slack: Sam");
    assert_eq!(replies[0]["messages"][0]["content"], content);
    wait_for_reply(&state, replies[0]["id"].as_str().unwrap()).await;
}

#[tokio::test]
async fn plan_reply_routes_validate_and_run_turns() {
    let (base, state, tmp) = spawn_test_server().await;
    let (task, decision) = seed_plan(&state, &tmp);
    let create = format!("decisions/{}/replies", decision.id);
    let quotes = json!([{ "label": "“A”", "text": "Alpha", "section_heading": "Scope" }]);

    let (status, _) = post_api(&base, "decisions/odec_missing/replies",
        json!({ "content": "hi", "quotes": quotes }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    for body in [
        json!({ "content": "  ", "quotes": quotes }),
        json!({ "content": "hi", "quotes": [] }),
    ] {
        let (status, body) = post_api(&base, &create, body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body["error"].is_string());
    }
    let plain = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            kind: Some("decision".into()),
            title: "Pick".into(),
            question: "Which?".into(),
            summary: String::new(),
            options: vec![],
            questions: vec![],
        },
    )
    .unwrap();
    let (status, _) = post_api(&base, &format!("decisions/{}/replies", plain.id),
        json!({ "content": "hi", "quotes": quotes }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = post_api(&base, &format!("decisions/{}/replies/note", decision.id),
        json!({ "content": "Too early" }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    for action in ["messages", "retry", "apply", "dismiss"] {
        let (status, _) = post_api(&base, &format!("plan-replies/oprep_missing/{action}"),
            json!({ "content": "hi" }),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{action}");
    }

    *state.orchestrator.plan_split_test_hook.lock().unwrap() = Some(std::sync::Arc::new(|prompt| {
        assert!(prompt.contains("never answer"));
        assert!(prompt.contains("\"Alpha\""));
        Some(r#"{"replies":[{"title":"Hold","pieces":[0,1]},{"title":"Fail","pieces":[2]},{"title":"Talk","pieces":[3]}]}"#.to_string())
    }));
    let (status, body) = post_api(&base, &create,
        json!({ "content": "“A” waitcancel. Then trigger_transient_error please. Now.", "quotes": quotes }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let replies = body["replies"].as_array().unwrap();
    assert_eq!(replies.len(), 3);
    assert_eq!(replies[0]["title"], "Hold");
    assert_eq!(replies[0]["working"], true);
    assert_eq!(replies[0]["quotes"][0]["section_heading"], "Scope");
    assert_eq!(replies[1]["position"], 1);
    let held = replies[0]["id"].as_str().unwrap().to_string();
    let failed = replies[1]["id"].as_str().unwrap().to_string();
    let talk = replies[2]["id"].as_str().unwrap().to_string();

    for action in ["messages", "retry", "apply"] {
        let (status, body) = post_api(&base, &format!("plan-replies/{held}/{action}"),
            json!({ "content": "hi" }),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{action}: {body}");
    }

    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        while store::get_plan_reply(&state.db, &failed).unwrap().unwrap().working {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let reply = store::get_plan_reply(&state.db, &failed).unwrap().unwrap();
    assert!(reply.error.is_some());
    let (status, _) = post_api(&base, &format!("plan-replies/{failed}/apply"), json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, body) =
        post_api(&base, &format!("plan-replies/{failed}/retry"), json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["reply"]["working"], true);
    assert_eq!(body["reply"]["messages"].as_array().unwrap().len(), 1);
    wait_for_reply(&state, &failed).await;
    wait_for_reply(&state, &talk).await;

    let (status, _) = post_api(&base, &format!("plan-replies/{talk}/messages"),
        json!({ "content": "  " }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, body) = post_api(&base, &format!("plan-replies/{talk}/messages"),
        json!({ "content": change_request("A") }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let reply = wait_for_reply(&state, &talk).await;
    assert_eq!(reply.error, None);
    assert_eq!(reply.proposed_change.unwrap().summary, "Change A");

    let snapshot: Value = reqwest::get(format!("{base}/api/orchestrator"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let listed = snapshot["plan_replies"].as_array().unwrap();
    assert_eq!(listed.len(), 3);
    let answer = listed[2]["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(answer["role"], "assistant");
    assert!(!answer["content"].as_str().unwrap().contains("plan-change"));
    assert!(store::list_decision_chat_messages(&state.db, &decision.id, None)
        .unwrap()
        .is_empty());

    // Dismissing a working reply cancels its turn and leaves nothing behind from it.
    let (status, body) =
        post_api(&base, &format!("plan-replies/{held}/dismiss"), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["reply"]["status"], "dismissed");
    assert_eq!(body["reply"]["working"], false);
    assert_eq!(body["update_started"], false);
    let (status, _) = post_api(&base, &format!("plan-replies/{held}/dismiss"), json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT);
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(
        store::list_decision_chat_messages(&state.db, &decision.id, Some(&held))
            .unwrap()
            .len(),
        1
    );

    let events = store::list_events(&state.db, 200).unwrap();
    assert!(events.iter().all(|e| !e.event_type.starts_with("plan_reply")));
    let _ = std::fs::remove_dir_all(&tmp);
}

async fn wait_for_reply(state: &AppState, id: &str) -> OrchPlanReply {
    tokio::time::timeout(std::time::Duration::from_secs(30), async {
        loop {
            let reply = store::get_plan_reply(&state.db, id).unwrap().unwrap();
            if !reply.working {
                return reply;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("plan reply turn did not finish")
}

#[tokio::test]
async fn plan_reply_unreadable_change_asks_for_a_retry() {
    let (base, state, tmp) = spawn_test_server().await;
    let (task, decision) = seed_plan(&state, &tmp);
    let ids = seed_replies(&base, &state, &decision.id, &["A"]).await;

    let (status, _) = post_api(
        &base,
        &format!("plan-replies/{}/messages", ids[0]),
        json!({ "content": "Make it shorter.\n<plan-change>{\"summary\":\"Cut" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let reply = wait_for_reply(&state, &ids[0]).await;
    assert_eq!(
        reply.error.as_deref(),
        Some("The proposed change couldn't be read. Try again.")
    );
    assert_eq!(reply.proposed_change.unwrap().summary, "Change A");

    let (status, body) =
        post_api(&base, &format!("plan-replies/{}/retry", ids[0]), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["reply"]["error"], Value::Null);
    let answer = body["reply"]["messages"].as_array().unwrap().last().unwrap();
    assert!(answer["content"].as_str().unwrap().contains("Mock ACP"));
    assert!(!answer["content"].as_str().unwrap().contains("<plan-change>"));
    wait_for_reply(&state, &ids[0]).await;

    let context = |resend| {
        plan_replies::build_reply_context_block(&task, &decision, &[], &[], None, resend)
    };
    assert!(context(true).contains("couldn't be read"));
    assert!(!context(false).contains("couldn't be read"));
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn plan_reply_apply_then_dismiss_sends_one_revision() {
    let (base, state, tmp) = spawn_test_server().await;
    let (task, decision) = seed_plan(&state, &tmp);
    let ids = seed_replies(&base, &state, &decision.id, &["A", "B"]).await;

    let (status, body) =
        post_api(&base, &format!("plan-replies/{}/apply", ids[0]), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["reply"]["status"], "applied");
    assert_eq!(body["update_started"], false);
    assert!(thread_prompts(&state, &task.id).is_empty());

    let (status, body) =
        post_api(&base, &format!("plan-replies/{}/dismiss", ids[1]), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["update_started"], true);
    let prompts = thread_prompts(&state, &task.id);
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].contains("Plan revision requested"));
    assert!(prompts[0].contains("<before>\nold A\n</before>"));
    assert!(prompts[0].contains("<after>\nnew A\n</after>"));
    assert!(!prompts[0].contains("new B"));
    assert!(prompts[0].contains("Use the agreed wording exactly"));
    assert_eq!(decision_status(&state, &decision.id), "resolved");
    let answer = store::get_decision(&state.db, &decision.id)
        .unwrap()
        .unwrap()
        .answer
        .unwrap();
    assert!(!answer.contains("<before>"));

    let (status, _) =
        post_api(&base, &format!("plan-replies/{}/dismiss", ids[1]), json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn plan_reply_concurrent_finishes_send_one_revision() {
    let (base, state, tmp) = spawn_test_server().await;
    let (task, decision) = seed_plan(&state, &tmp);
    let ids = seed_replies(&base, &state, &decision.id, &["A", "B"]).await;

    let first = format!("plan-replies/{}/apply", ids[0]);
    let second = format!("plan-replies/{}/apply", ids[1]);
    let (a, b) = tokio::join!(
        post_api(&base, &first, json!({})),
        post_api(&base, &second, json!({}))
    );
    assert_eq!((a.0, b.0), (StatusCode::OK, StatusCode::OK));
    assert_ne!(a.1["update_started"], b.1["update_started"]);
    let prompts = thread_prompts(&state, &task.id);
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].contains("new A") && prompts[0].contains("new B"));
    let answer = store::get_decision(&state.db, &decision.id)
        .unwrap()
        .unwrap()
        .answer
        .unwrap();
    let entries: Vec<&str> = answer.lines().skip(1).collect();
    assert_eq!(entries.len(), 2, "{answer}");
    assert!(entries.iter().all(|line| line.starts_with("- ")), "{answer}");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn plan_reply_dismissing_everything_leaves_the_plan_pending() {
    let (base, state, tmp) = spawn_test_server().await;
    let (task, decision) = seed_plan(&state, &tmp);
    let ids = seed_replies(&base, &state, &decision.id, &["A", "B"]).await;
    for id in ids {
        let (status, body) =
            post_api(&base, &format!("plan-replies/{id}/dismiss"), json!({})).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["update_started"], false);
    }
    assert!(thread_prompts(&state, &task.id).is_empty());
    assert_eq!(decision_status(&state, &decision.id), "pending");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn plan_reply_change_is_never_left_unsent() {
    let (base, state, tmp) = spawn_test_server().await;
    let (task, decision) = seed_plan(&state, &tmp);
    let ids = seed_replies(&base, &state, &decision.id, &["A"]).await;
    let apply = format!("plan-replies/{}/apply", ids[0]);

    let (run_id, _cancel) = state.orchestrator.register_active_task(&task.id).await;
    let (status, body) = post_api(&base, &apply, json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let reply = store::get_plan_reply(&state.db, &ids[0]).unwrap().unwrap();
    assert_eq!(reply.status, "open");
    assert_eq!(decision_status(&state, &decision.id), "pending");
    assert!(thread_prompts(&state, &task.id).is_empty());

    state.orchestrator.finish_active_task(&task.id, &run_id).await;
    let (status, body) = post_api(&base, &apply, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["update_started"], true);
    assert_eq!(thread_prompts(&state, &task.id).len(), 1);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn plan_approval_includes_waiting_changes_and_closes_replies() {
    let (base, state, tmp) = spawn_test_server().await;
    let (task, decision) = seed_plan(&state, &tmp);
    let ids = seed_replies(&base, &state, &decision.id, &["A", "B"]).await;
    let (status, _) =
        post_api(&base, &format!("plan-replies/{}/apply", ids[0]), json!({})).await;
    assert_eq!(status, StatusCode::OK);

    let (status, body) = post_api(&base, &format!("decisions/{}/resolve", decision.id),
        json!({ "action": "approve" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["answer"], "Approved plan.");
    let prompts = thread_prompts(&state, &task.id);
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].contains("Plan approved for"));
    assert!(prompts[0].contains("new A"));
    assert!(!prompts[0].contains("new B"));
    assert!(prompts[0].contains("not in the published plan yet"));
    let open = store::get_plan_reply(&state.db, &ids[1]).unwrap().unwrap();
    assert_eq!(open.status, "dismissed");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn plan_dismissal_closes_open_replies() {
    let (base, state, tmp) = spawn_test_server().await;
    let (_task, decision) = seed_plan(&state, &tmp);
    let ids = seed_replies(&base, &state, &decision.id, &["A"]).await;
    let (status, _) = post_api(&base, &format!("decisions/{}/dismiss", decision.id),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let reply = store::get_plan_reply(&state.db, &ids[0]).unwrap().unwrap();
    assert_eq!(reply.status, "dismissed");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn plan_held_note_joins_the_update() {
    let (base, state, tmp) = spawn_test_server().await;
    let (task, decision) = seed_plan(&state, &tmp);
    let ids = seed_replies(&base, &state, &decision.id, &["A"]).await;
    let (status, body) = post_api(&base, &format!("decisions/{}/replies/note", decision.id),
        json!({
            "content": "Keep the whole thing smaller.",
            "attachments": [{
                "id": "att_1", "filename": "a.png", "original_name": "a.png",
                "mime": "image/png", "size": 1, "url": "/a.png", "is_image": true,
                "created_at": "2026-01-01T00:00:00Z"
            }]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["reply"]["kind"], "note");
    assert_eq!(body["reply"]["status"], "applied");
    assert_eq!(body["reply"]["title"], "Keep the whole thing smaller.");
    assert!(thread_prompts(&state, &task.id).is_empty());

    let (status, body) =
        post_api(&base, &format!("plan-replies/{}/dismiss", ids[0]), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["update_started"], true);
    let sent = store::list_task_messages(&state.db, &task.id)
        .unwrap()
        .into_iter()
        .find(|m| m.role == "user")
        .unwrap();
    assert!(sent.content.contains("(note on the whole plan)"));
    assert!(sent.content.contains("Keep the whole thing smaller."));
    assert_eq!(sent.attachments.len(), 1);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn plan_replies_are_reset_on_startup_and_deleted_with_their_task() {
    let (_base, state, tmp) = spawn_test_server().await;
    let (task, decision) = seed_plan(&state, &tmp);
    let seed = |status: &str, working: bool| {
        store::create_plan_reply(
            &state.db,
            store::CreateOrchPlanReplyParams {
                decision_id: &decision.id,
                task_id: &task.id,
                kind: "reply",
                title: "Point",
                quotes: &[],
                status,
                working,
            },
        )
        .unwrap()
    };
    let unsent = seed("applied", false);
    assert_eq!(store::reset_interrupted_plan_replies(&state.db).unwrap(), 0);
    let reply = store::get_plan_reply(&state.db, &unsent).unwrap().unwrap();
    assert_eq!(reply.status, "open");

    let running = seed("open", true);
    assert_eq!(store::reset_interrupted_plan_replies(&state.db).unwrap(), 1);
    let reply = store::get_plan_reply(&state.db, &running).unwrap().unwrap();
    assert!(!reply.working);
    assert_eq!(
        reply.error.as_deref(),
        Some("Interrupted when Roger restarted. Try again.")
    );

    store::add_decision_chat_message(
        &state.db,
        &decision.id,
        &running,
        "user",
        "Hello",
        vec![],
        vec![],
        vec![],
    )
    .unwrap();
    assert!(store::delete_task(&state.db, &task.id).unwrap());
    assert!(store::list_plan_replies(&state.db, &decision.id)
        .unwrap()
        .is_empty());
    assert!(
        store::list_decision_chat_messages(&state.db, &decision.id, Some(&running))
            .unwrap()
            .is_empty()
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

