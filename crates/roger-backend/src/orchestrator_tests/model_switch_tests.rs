use super::fallback_fixture::{engine, exhaust, Harness, LIMIT_TEXT};
use super::fallback::save_ready_engines;
use super::runner::{continue_task_turn, spawn_task_turn};
use super::store::{self, CreateOrchDecisionParams, CreateOrchTaskParams, UpdateOrchTaskParams};
use super::ticket_manager::release_next_compute_queued;
use super::types::{OrchTask, OrchTaskStatus};
use super::work_types::record_verification_failure_and_maybe_escalate;
use crate::runtime::provider_limits::LimitProvider;
use roger_protocol::RoutingSlot;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const CLAUDE: (&str, &str) = ("claude", "sonnet-high");
const GEMINI: (&str, &str) = ("agy", "gemini-4-neon-high");

struct Server {
    harness: Harness,
    base: String,
    client: reqwest::Client,
}

impl Server {
    async fn start() -> Self {
        let harness = Harness::new(false, false);
        let app = crate::test_app::build_app(harness.state.clone(), Arc::new(String::new()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/api/orchestrator", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            harness,
            base,
            client: reqwest::Client::new(),
        }
    }

    fn thread(&self, (agent, model): (&str, &str)) -> String {
        store::create_task(
            &self.harness.state.db,
            CreateOrchTaskParams {
                title: "Thread".into(),
                goal: "Work".into(),
                agent_id: agent.into(),
                model: model.into(),
                ..Default::default()
            },
        )
        .unwrap()
        .id
    }

    fn get(&self, id: &str) -> OrchTask {
        store::get_task(&self.harness.state.db, id).unwrap().unwrap()
    }

    fn set_status(&self, id: &str, status: OrchTaskStatus) {
        let patch = UpdateOrchTaskParams {
            status: Some(status),
            ..Default::default()
        };
        store::update_task(&self.harness.state.db, id, patch).unwrap();
    }

    async fn settled(&self, id: &str) -> OrchTask {
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let task = self.get(id);
                if task.status != OrchTaskStatus::Running
                    && !self.harness.state.orchestrator.is_task_active(id).await
                {
                    return task;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("turn did not finish")
    }

    async fn say(&self, id: &str, prompt: &str) -> OrchTask {
        continue_task_turn(self.harness.state.clone(), id.into(), prompt.into(), Vec::new())
            .await
            .unwrap();
        self.settled(id).await
    }

    async fn open_turn(&self, id: &str) {
        spawn_task_turn(self.harness.state.clone(), id.into(), "waitcancel".into())
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(15), async {
            while !self
                .harness
                .state
                .orchestrator
                .get_live_transcript(id)
                .await
                .is_some_and(|t| t.accumulated.contains("Partial output"))
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("turn did not start streaming");
    }

    async fn switch(&self, id: &str, model: (&str, &str), when: &str, go: bool) -> (u16, Value) {
        let sent = self
            .client
            .post(format!("{}/tasks/{id}/model", self.base))
            .json(&json!({
                "agent_id": model.0,
                "model": model.1,
                "when": when,
                "continue_last": go,
            }))
            .send()
            .await
            .unwrap();
        (sent.status().as_u16(), sent.json().await.unwrap())
    }

    async fn detail(&self, id: &str) -> Value {
        let url = format!("{}/tasks/{id}", self.base);
        self.client.get(url).send().await.unwrap().json().await.unwrap()
    }

    fn replies(&self, id: &str) -> Vec<String> {
        store::list_task_messages(&self.harness.state.db, id)
            .unwrap()
            .into_iter()
            .filter(|m| m.role == "assistant")
            .map(|m| m.content)
            .collect()
    }

    fn sent(&self, id: &str) -> Vec<String> {
        store::list_task_messages(&self.harness.state.db, id)
            .unwrap()
            .into_iter()
            .filter(|m| m.role == "user")
            .map(|m| m.content)
            .collect()
    }

    fn sign_out_gemini(&self) {
        let left = vec![engine("claude", &["mock-default"], None)];
        save_ready_engines(&self.harness.state.db, left).unwrap();
    }

    fn sign_in_gemini(&self) {
        let both = vec![
            engine("claude", &["mock-default"], None),
            engine("agy", &["mock-default"], None),
        ];
        save_ready_engines(&self.harness.state.db, both).unwrap();
    }
}

fn on(task: &OrchTask) -> (&str, &str) {
    (&task.agent_id, &task.model)
}

#[tokio::test]
async fn the_picked_model_takes_over_the_conversation_and_switching_back_resumes() {
    let server = Server::start().await;
    let id = server.thread(CLAUDE);
    server.say(&id, "The codeword is heron").await;
    server.set_status(&id, OrchTaskStatus::Completed);

    let (status, body) = server.switch(&id, GEMINI, "next_turn", false).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["change"]["applied"], true);
    assert_eq!(on(&server.get(&id)), GEMINI);

    let after = server.say(&id, "promptcheck the gemini question").await;
    assert_eq!(after.error, None);
    let prompt = server.replies(&id).pop().unwrap();
    assert!(prompt.contains("The codeword is heron"), "{prompt}");
    assert!(prompt.contains("taking over this thread from `sonnet-high`"), "{prompt}");

    let (status, _) = server.switch(&id, CLAUDE, "next_turn", false).await;
    assert_eq!(status, 200);
    server.say(&id, "promptcheck back again").await;
    let prompt = server.replies(&id).pop().unwrap();
    assert!(prompt.contains("the gemini question"), "{prompt}");
    assert_eq!(prompt.matches("Handover").count(), 2, "{prompt}");
    let own_part = prompt.split("Prompt echo:").nth(1).unwrap();
    assert!(!own_part.contains("User: The codeword is heron"), "{own_part}");

    let detail = server.detail(&id).await;
    let changes = detail["model_changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0]["from_agent_id"], "claude");
    assert_eq!(changes[1]["to_agent_id"], "claude");
    assert_eq!(changes[1]["cause"], "user");
}

#[tokio::test]
async fn another_model_of_the_same_provider_keeps_its_session_without_a_handover() {
    let server = Server::start().await;
    let id = server.thread(CLAUDE);
    server.say(&id, "Hello").await;
    let (status, _) = server.switch(&id, ("claude", "opus-high"), "next_turn", false).await;
    assert_eq!(status, 200);
    server.say(&id, "promptcheck next").await;
    let prompt = server.replies(&id).pop().unwrap();
    assert!(!prompt.contains("## Handover"), "{prompt}");
    assert_eq!(on(&server.get(&id)), ("claude", "opus-high"));
}

#[tokio::test]
async fn switching_now_saves_the_partial_reply_and_continues_on_the_new_model() {
    let server = Server::start().await;
    let id = server.thread(CLAUDE);
    server.open_turn(&id).await;

    let (status, body) = server.switch(&id, GEMINI, "now", true).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(server.replies(&id)[0], "Partial output before cancel");
    assert_eq!(on(&server.get(&id)), GEMINI);
    assert!(server.harness.state.orchestrator.is_task_active(&id).await);
    assert_eq!(server.sent(&id).len(), 2);
}

#[tokio::test]
async fn a_switch_after_this_turn_waits_in_the_log_and_the_last_pick_wins() {
    let server = Server::start().await;
    let id = server.thread(CLAUDE);
    server.open_turn(&id).await;

    let (_, body) = server.switch(&id, ("agy", "gemini-helium-high"), "next_turn", false).await;
    assert_eq!(body["change"]["applied"], false);
    server.switch(&id, GEMINI, "next_turn", false).await;
    assert_eq!(on(&server.get(&id)), CLAUDE);

    server
        .harness
        .state
        .orchestrator
        .supersede_turn(&id, Duration::from_secs(15))
        .await;
    let db = &server.harness.state.db;
    let first = store::list_task_messages(db, &id).unwrap().remove(0);
    store::delete_task_message(db, &first.id).unwrap();
    server.set_status(&id, OrchTaskStatus::Completed);
    let after = server.say(&id, "Carry on").await;
    assert_eq!(on(&after), GEMINI);
    let detail = server.detail(&id).await;
    let last = detail["model_changes"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["applied"], true);
    assert_eq!(last["from_agent_id"], "claude");
}

#[tokio::test]
async fn refused_switches_say_why_and_change_nothing() {
    let server = Server::start().await;
    let id = server.thread(CLAUDE);

    server.set_status(&id, OrchTaskStatus::Cancelled);
    let (status, body) = server.switch(&id, GEMINI, "next_turn", false).await;
    assert_eq!((status, &body["code"]), (409, &json!("shipping")));
    server.set_status(&id, OrchTaskStatus::Completed);

    server.sign_out_gemini();
    let (status, body) = server.switch(&id, GEMINI, "next_turn", false).await;
    assert_eq!((status, &body["code"]), (409, &json!("not_ready")));
    server.sign_in_gemini();

    exhaust(&server.harness.state.db, LimitProvider::Antigravity);
    let (status, body) = server.switch(&id, GEMINI, "next_turn", false).await;
    assert_eq!((status, &body["code"]), (409, &json!("at_limit")));

    assert_eq!(on(&server.get(&id)), CLAUDE);
    assert_eq!(server.detail(&id).await["model_changes"], json!([]));
}

#[tokio::test]
async fn a_message_waits_while_the_picked_provider_is_signed_out() {
    let server = Server::start().await;
    let state = &server.harness.state;
    let id = server.thread(CLAUDE);
    server.say(&id, "Hello").await;
    server.switch(&id, GEMINI, "next_turn", false).await;
    server.sign_out_gemini();

    let held = server.say(&id, "Please finish it").await;
    assert_eq!(held.status, OrchTaskStatus::Queued);
    assert!(held.queue_reason.unwrap().contains("signed out"));
    assert_eq!(on(&server.get(&id)), GEMINI);
    assert_eq!(server.sent(&id), ["Hello"]);
    assert!(!release_next_compute_queued(state).await);

    server.sign_in_gemini();
    assert!(release_next_compute_queued(state).await);
    let done = server.settled(&id).await;
    assert_eq!(done.error, None);
    assert_eq!(server.sent(&id), ["Hello", "Please finish it"]);
    assert_eq!(on(&done), GEMINI);
}

#[tokio::test]
async fn failed_checks_never_replace_a_picked_model() {
    let server = Server::start().await;
    let state = &server.harness.state;
    let picked = server.thread(CLAUDE);
    server.switch(&picked, GEMINI, "next_turn", false).await;
    for _ in 0..3 {
        record_verification_failure_and_maybe_escalate(state, &picked)
            .await
            .unwrap();
    }
    assert_eq!(on(&server.get(&picked)), GEMINI);
}

#[tokio::test]
async fn a_picked_model_is_replaced_only_while_its_provider_is_at_its_limit() {
    let server = Server::start().await;
    let id = server.thread(CLAUDE);
    server.switch(&id, GEMINI, "next_turn", false).await;
    exhaust(&server.harness.state.db, LimitProvider::Antigravity);

    let stand_in = server.say(&id, "Hello").await;
    assert_eq!(stand_in.agent_id, "claude");
    assert_eq!(stand_in.preferred_agent_id.as_deref(), Some("agy"));
    assert!(!server.replies(&id)[0].contains(LIMIT_TEXT));
    let detail = server.detail(&id).await;
    assert_eq!(detail["model_changes"][1]["cause"], "provider_limit");
}

fn gemini_pick() -> Value {
    json!({ "preset": "Gemini" })
}

fn card(server: &Server, task_id: &str, kind: &str, options: Value) -> String {
    let db = &server.harness.state.db;
    server.set_status(task_id, OrchTaskStatus::NeedsDecision);
    store::create_decision(
        db,
        CreateOrchDecisionParams {
            task_id: task_id.into(),
            kind: Some(kind.into()),
            title: "Which way".into(),
            question: "Which way?".into(),
            summary: String::new(),
            options: serde_json::from_value(options).unwrap(),
            questions: Vec::new(),
        },
    )
    .unwrap()
    .id
}

fn plain_options() -> Value {
    json!([{ "id": "go", "label": "Go on" }, { "id": "wait", "label": "Wait" }])
}

async fn confirm(server: &Server, decision_id: &str, body: Value) -> (u16, Value) {
    let sent = server
        .client
        .post(format!("{}/decisions/{decision_id}/resolve", server.base))
        .json(&body)
        .send()
        .await
        .unwrap();
    (sent.status().as_u16(), sent.json().await.unwrap())
}

fn set_slot(server: &Server, id: &str, slot: RoutingSlot) {
    let patch = UpdateOrchTaskParams {
        routing_slot: Some(Some(slot)),
        ..Default::default()
    };
    store::update_task(&server.harness.state.db, id, patch).unwrap();
}

#[tokio::test]
async fn confirming_a_card_with_a_preset_resumes_on_it_and_pins_it() {
    let server = Server::start().await;
    let id = server.thread(("claude", "sonnet-medium"));
    set_slot(&server, &id, RoutingSlot::Medium);
    server.say(&id, "The codeword is heron").await;
    let decision = card(&server, &id, "decision", plain_options());

    let (status, body) = confirm(
        &server,
        &decision,
        json!({ "answer": "promptcheck Go on", "option_id": "go", "routing": gemini_pick() }),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let after = server.settled(&id).await;
    assert_eq!((after.agent_id.as_str(), after.error.clone()), ("agy", None));
    assert_eq!(after.routing_slot, Some(RoutingSlot::Medium));
    let prompt = server.replies(&id).pop().unwrap();
    assert!(prompt.contains("Go on"), "{prompt}");
    assert!(prompt.contains("The codeword is heron"), "{prompt}");
    assert!(
        prompt.contains(&format!("now running on `{}`", after.model)),
        "{prompt}"
    );
    let changes = server.detail(&id).await["model_changes"].clone();
    assert_eq!(changes.as_array().unwrap().len(), 1, "{changes}");
    assert_eq!(changes[0]["cause"], "user");
}

#[tokio::test]
async fn difficulty_can_be_picked_alone_or_with_a_preset() {
    let server = Server::start().await;
    let settings_model = |slot: RoutingSlot| {
        let choices = super::fallback::effective_choices(&server.harness.state.db);
        let choice = choices.get(slot);
        (choice.agent.clone(), choice.model.clone())
    };
    let cases = [json!({ "slot": "easy" }), json!({ "preset": "Gemini", "slot": "easy" })];
    for (pick, preset) in cases.into_iter().zip([false, true]) {
        let id = server.thread(CLAUDE);
        set_slot(&server, &id, RoutingSlot::Hard);
        let decision = card(&server, &id, "decision", plain_options());
        let body = json!({ "answer": "Go on", "option_id": "go", "resume": false, "routing": pick });
        let (status, body) = confirm(&server, &decision, body).await;
        assert_eq!(status, 200, "{body}");
        let task = server.get(&id);
        assert_eq!(task.routing_slot, Some(RoutingSlot::Easy));
        if preset {
            assert_eq!(task.agent_id, "agy");
        } else {
            assert_eq!((task.agent_id, task.model), settings_model(RoutingSlot::Easy));
        }
    }
}

#[tokio::test]
async fn an_option_switches_by_itself_and_an_explicit_pick_beats_it() {
    let server = Server::start().await;
    let options = json!([
        { "id": "g", "label": "Use Gemini", "routing": { "preset": "Gemini" } },
        { "id": "stay", "label": "Stay" }
    ]);
    for (answer, option, routing, agent) in [
        ("Use Gemini", "g", Value::Null, "agy"),
        ("Stay", "stay", Value::Null, "claude"),
        ("Use Gemini", "g", json!({ "preset": "Claude" }), "claude"),
    ] {
        let id = server.thread(CLAUDE);
        let decision = card(&server, &id, "decision", options.clone());
        let body = json!({
            "answer": answer, "option_id": option, "routing": routing, "resume": false
        });
        let (status, body) = confirm(&server, &decision, body).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(server.get(&id).agent_id, agent, "{answer}");
    }
}

#[tokio::test]
async fn a_refused_pick_leaves_the_card_open_and_the_model_alone() {
    let server = Server::start().await;
    let id = server.thread(CLAUDE);
    let decision = card(&server, &id, "decision", plain_options());
    let body = json!({ "answer": "Go on", "option_id": "go", "routing": gemini_pick() });
    let still_open = || {
        let saved = store::get_decision(&server.harness.state.db, &decision)
            .unwrap()
            .unwrap();
        assert_eq!(saved.status, "pending");
        assert_eq!(on(&server.get(&id)), CLAUDE);
    };

    let unknown = json!({ "answer": "Go on", "routing": { "preset": "Gemni" } });
    let (status, refusal) = confirm(&server, &decision, unknown).await;
    assert_eq!(status, 400, "{refusal}");
    still_open();

    server.sign_out_gemini();
    let (status, refusal) = confirm(&server, &decision, body.clone()).await;
    assert_eq!((status, &refusal["code"]), (409, &json!("not_ready")));
    still_open();
    server.sign_in_gemini();

    exhaust(&server.harness.state.db, LimitProvider::Antigravity);
    let (status, refusal) = confirm(&server, &decision, body).await;
    assert_eq!((status, &refusal["code"]), (409, &json!("at_limit")));
    still_open();

    let plain = json!({ "answer": "Go on", "option_id": "go", "resume": false });
    assert_eq!(confirm(&server, &decision, plain).await.0, 200);
}

#[tokio::test]
async fn a_plan_pins_only_a_pick_and_changes_nothing_when_revised() {
    let server = Server::start().await;
    let approve = |extra: Value| {
        let mut body = json!({ "answer": "", "action": "approve", "resume": false });
        body.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        body
    };
    for (extra, cause) in [
        (json!({ "routing": gemini_pick() }), "user"),
        (json!({ "agent_id": GEMINI.0, "model": GEMINI.1 }), "plan_approval"),
    ] {
        let id = server.thread(CLAUDE);
        let decision = card(&server, &id, "plan", json!([]));
        let (status, body) = confirm(&server, &decision, approve(extra)).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(server.get(&id).agent_id, "agy");
        let changes = server.detail(&id).await["model_changes"].clone();
        assert_eq!(changes[0]["cause"], cause, "{changes}");
    }

    let id = server.thread(CLAUDE);
    let decision = card(&server, &id, "plan", json!([]));
    let revise = json!({
        "answer": "Shorter please", "action": "revise", "resume": false, "routing": gemini_pick()
    });
    assert_eq!(confirm(&server, &decision, revise).await.0, 200);
    assert_eq!(on(&server.get(&id)), CLAUDE);
}
