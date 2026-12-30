use super::fallback_fixture::exhaust;
use super::lifecycle_fixture::{fixture, within_deadline, Fixture};
use super::runner::build_worker_context_block;
use super::store;
use super::types::{AutonomyMode, OrchTaskStatus};
use crate::runtime::provider_limits::LimitProvider;
use roger_protocol::{RoutingPick, RoutingSlot};
use serde_json::{json, Value};

async fn request_decision(f: &Fixture, args: Value) -> Result<Value, String> {
    let resp: Value = f
        .client
        .post(format!("{}/mcp/orchestrator?role=task-worker", f.base))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "task_request_decision", "arguments": args }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let text = resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("{resp}"))
        .to_string();
    if resp["result"]["isError"] == true {
        return Err(text);
    }
    Ok(serde_json::from_str(&text).unwrap())
}

#[tokio::test]
async fn option_routing_is_saved_with_the_decision() {
    within_deadline(async {
        let f = fixture().await;
        let task = f.bare_thread("switch", None);
        assert!(build_worker_context_block(&task).contains("set `routing` on a"));

        let shown = request_decision(
            &f,
            json!({
                "task_id": task.id,
                "kind": "plan",
                "options": [{ "id": "gemini", "label": "Run on Gemini", "routing": { "preset": "gemini" } }],
                "questions": [{
                    "prompt": "How hard is it?",
                    "options": [{ "id": "harder", "label": "Harder", "routing": { "slot": "hardest" } }]
                }]
            }),
        )
        .await
        .unwrap();
        assert!(shown.get("routing_warnings").is_none(), "{shown}");

        let saved = store::list_decisions(&f.state.db, Some(&task.id)).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(
            saved[0].options[0].routing,
            Some(RoutingPick {
                preset: Some("gemini".into()),
                slot: None
            })
        );
        assert_eq!(
            saved[0].questions[0].options[0].routing,
            Some(RoutingPick {
                preset: None,
                slot: Some(RoutingSlot::Hardest)
            })
        );
    })
    .await;
}

#[tokio::test]
async fn a_pick_that_cannot_be_applied_shows_no_card() {
    within_deadline(async {
        let f = fixture().await;
        let task = f.bare_thread("rejected", None);
        let option =
            |routing: Value| json!({ "id": "a", "label": "Switch it", "routing": routing });
        let request = |args: Value| {
            let mut args = args;
            args["task_id"] = json!(task.id);
            args["question"] = json!("Which model?");
            args["work_key"] = json!("ABC-1");
            request_decision(&f, args)
        };

        let unknown = request(json!({ "options": [option(json!({ "preset": "Gemni" }))] }))
            .await
            .unwrap_err();
        for expected in ["Switch it", "Gemni", "Claude", "Gemini", "Hybrid"] {
            assert!(unknown.contains(expected), "{unknown}");
        }
        let empty = request(json!({
            "questions": [{ "prompt": "Which?", "options": [option(json!({ "preset": " " }))] }]
        }))
        .await
        .unwrap_err();
        assert!(
            empty.contains("Switch it") && empty.contains("needs a preset"),
            "{empty}"
        );
        let results = request(json!({
            "kind": "results",
            "options": [option(json!({ "preset": "Gemini" }))]
        }))
        .await
        .unwrap_err();
        assert!(results.contains("results card"), "{results}");

        assert!(store::list_decisions(&f.state.db, Some(&task.id))
            .unwrap()
            .is_empty());
        let task = f.get(&task.id);
        assert_eq!(task.work_key, None);
        assert_ne!(task.status, OrchTaskStatus::NeedsDecision);
    })
    .await;
}

#[tokio::test]
async fn a_preset_at_its_limit_can_still_be_offered() {
    within_deadline(async {
        let f = fixture().await;
        let task = f.bare_thread("limited", None);
        exhaust(&f.state.db, LimitProvider::Antigravity);

        let shown = request_decision(
            &f,
            json!({
                "task_id": task.id,
                "question": "Which model?",
                "options": [{ "id": "g", "label": "Gemini", "routing": { "preset": "Gemini" } }]
            }),
        )
        .await
        .unwrap();
        assert_eq!(shown["decision"]["status"], "pending");
    })
    .await;
}

#[tokio::test]
async fn a_switch_promised_only_in_words_is_reported_to_the_agent() {
    within_deadline(async {
        let f = fixture().await;
        let task = f.bare_thread("wording", None);

        let shown = request_decision(
            &f,
            json!({
                "task_id": task.id,
                "question": "Which model?",
                "options": [
                    { "id": "words", "label": "Switch this thread to Gemini in the routing chip, then resume" },
                    { "id": "keep", "label": "Keep it on Claude" },
                    { "id": "stay", "label": "Don't switch, continue on Opus" },
                    { "id": "real", "label": "Switch to Gemini", "routing": { "preset": "Gemini" } },
                    { "id": "other", "label": "Run the tests again" }
                ]
            }),
        )
        .await
        .unwrap();
        let warnings = shown["routing_warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 2, "{shown}");
        assert!(
            warnings[0].as_str().unwrap().contains("in the routing chip"),
            "{shown}"
        );
        assert_eq!(shown["decision"]["status"], "pending");
        assert_eq!(f.get(&task.id).status, OrchTaskStatus::NeedsDecision);
    })
    .await;
}

#[tokio::test]
async fn following_the_warning_replaces_the_card_instead_of_adding_one() {
    within_deadline(async {
        let f = fixture().await;
        let task = f.bare_thread("replace", None);
        let ask = |option: Value, replaces: Option<String>| {
            let mut args = json!({
                "task_id": task.id,
                "question": "Which model?",
                "options": [option]
            });
            if let Some(id) = replaces {
                args["replaces_decision_id"] = json!(id);
            }
            request_decision(&f, args)
        };

        let first = ask(json!({ "id": "g", "label": "Switch to Gemini" }), None)
            .await
            .unwrap();
        let old = first["decision"]["id"].as_str().unwrap().to_string();
        assert!(first["routing_warnings"].to_string().contains(&old), "{first}");

        let routed = json!({ "id": "g", "label": "Switch to Gemini", "routing": { "preset": "Gemini" } });
        let second = ask(routed.clone(), Some(old.clone())).await.unwrap();
        assert!(second.get("routing_warnings").is_none(), "{second}");
        let pending: Vec<String> = store::list_decisions(&f.state.db, Some(&task.id))
            .unwrap()
            .into_iter()
            .filter(|d| d.status == "pending")
            .map(|d| d.id)
            .collect();
        assert_eq!(pending, [second["decision"]["id"].as_str().unwrap()]);
        assert_eq!(f.get(&task.id).status, OrchTaskStatus::NeedsDecision);

        let closed = ask(routed.clone(), Some(old)).await.unwrap_err();
        assert!(closed.contains("already dismissed"), "{closed}");
        let other = f.bare_thread("other", None);
        let foreign = request_decision(
            &f,
            json!({
                "task_id": other.id,
                "question": "Which model?",
                "options": [routed],
                "replaces_decision_id": pending[0]
            }),
        )
        .await
        .unwrap_err();
        assert!(foreign.contains("no card"), "{foreign}");
        assert!(store::list_decisions(&f.state.db, Some(&other.id))
            .unwrap()
            .is_empty());
        assert_eq!(store::list_decisions(&f.state.db, Some(&task.id)).unwrap().len(), 2);
    })
    .await;
}

#[tokio::test]
async fn an_autonomous_thread_waits_only_when_its_default_option_switches_model() {
    within_deadline(async {
        let f = fixture().await;
        let task = f.bare_thread("autonomous", None);
        store::update_task(
            &f.state.db,
            &task.id,
            store::UpdateOrchTaskParams {
                autonomy_mode: Some(AutonomyMode::Full),
                ..Default::default()
            },
        )
        .unwrap();
        let ask = |options: Value| {
            request_decision(
                &f,
                json!({ "task_id": task.id, "question": "Next?", "options": options }),
            )
        };
        let routed = |recommended: bool| {
            json!({ "id": "g", "label": "Gemini", "recommended": recommended, "routing": { "preset": "Gemini" } })
        };

        let other = ask(json!([
            { "id": "words", "label": "Switch to Gemini", "recommended": true },
            routed(false)
        ]))
        .await
        .unwrap();
        assert_eq!(other["auto_resolved"], true, "{other}");
        let warnings = other["routing_warnings"].to_string();
        assert!(warnings.contains("does not change"), "{other}");
        assert!(!warnings.contains("replaces_decision_id"), "{other}");

        let waiting = ask(json!([{ "id": "stay", "label": "Carry on" }, routed(true)]))
            .await
            .unwrap();
        assert_eq!(waiting["decision"]["status"], "pending", "{waiting}");
        assert_eq!(f.get(&task.id).status, OrchTaskStatus::NeedsDecision);
    })
    .await;
}
