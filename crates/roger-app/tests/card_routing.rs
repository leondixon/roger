#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{CanvasMode, ResolvedTokens, Size, TextMeasurer, UiAction, ViewMode};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::{ApiError, AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::{json, Value};

fn renderer() -> impl ViewRenderer {
    FnViewRenderer::new(
        |state: &AppState,
         tokens: &ResolvedTokens,
         viewport: Size,
         mode: ViewMode,
         time: f32,
         ui: &Interaction,
         fonts: &dyn TextMeasurer| {
            Ok(roger_views::render_view_with(
                state, tokens, viewport, mode, time, ui, 1, fonts,
            ))
        },
    )
}

fn run(app: &mut TestHarness<impl ViewRenderer>, steps: Value) {
    app.run_script_json(&steps.to_string()).unwrap();
}

fn shots(app: &mut TestHarness<impl ViewRenderer>, name: &str) {
    let Ok(folder) = std::env::var("ROGER_SHOTS") else {
        return;
    };
    for theme in ["Dark", "Light"] {
        let path = format!("{folder}/{name}-{}.png", theme.to_lowercase());
        run(
            app,
            json!([{ "op": "set_theme", "theme": theme }, { "op": "shot", "path": path }]),
        );
    }
}

fn option(id: &str, label: &str, preset: Option<&str>) -> OrchDecisionOption {
    OrchDecisionOption {
        id: id.into(),
        label: label.into(),
        routing: preset.map(|preset| RoutingPick {
            preset: Some(preset.into()),
            slot: None,
        }),
        ..Default::default()
    }
}

fn card(kind: &str, options: Vec<OrchDecisionOption>) -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.settings = Some(AppSettings {
        orchestration_medium_agent: "claude".into(),
        orchestration_medium_model: "sonnet-high".into(),
        ..Default::default()
    });
    let available = ProviderModelsGroup {
        available: true,
        ..Default::default()
    };
    state.features.settings.models = Some(IntegrationsModelsResponse {
        claude_code: available.clone(),
        antigravity: available,
        ..Default::default()
    });
    state.tasks = vec![OrchTask {
        id: "t".into(),
        ticket_number: 3,
        title: "Import the ledger".into(),
        status: OrchTaskStatus::NeedsDecision,
        agent_id: "claude".into(),
        model: "opus-medium".into(),
        routing_slot: Some(RoutingSlot::Hard),
        ..Default::default()
    }];
    state.decisions = vec![OrchDecision {
        id: "d".into(),
        task_id: "t".into(),
        kind: kind.into(),
        title: "How to carry on".into(),
        question: "Claude is close to its limit. How should this carry on?".into(),
        options,
        status: "pending".into(),
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    state.take_effects();
    state
}

fn decision() -> AppState {
    card(
        "decision",
        vec![
            option("wait", "Wait for the reset", None),
            option("gemini", "Carry on with Gemini", Some("gemini")),
        ],
    )
}

fn harness(state: AppState) -> TestHarness<impl ViewRenderer> {
    let mut app = TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap();
    app.set_viewport(Size::new(1100.0, 820.0));
    app
}

fn pick(app: &mut TestHarness<impl ViewRenderer>, row: &str) {
    run(
        app,
        json!([
            { "op": "click", "test_id": "card-routing-pill" },
            { "op": "wait", "seconds": 1 },
            { "op": "click", "test_id": row },
            { "op": "wait", "seconds": 1 }
        ]),
    );
}

fn confirm(app: &mut TestHarness<impl ViewRenderer>) -> (ApiCommand, ResolveDecisionBody) {
    run(app, json!([{ "op": "click", "test_id": "decision-approve" }]));
    sent(app)
}

fn sent(app: &mut TestHarness<impl ViewRenderer>) -> (ApiCommand, ResolveDecisionBody) {
    app.take_effects()
        .into_iter()
        .find_map(|effect| match effect {
            BackendEffect::Api(command) => match &*command {
                ApiCommand::Decision(DecisionCommand::Resolve { body, .. }) => {
                    let body = body.clone();
                    Some((*command, body))
                }
                _ => None,
            },
            _ => None,
        })
        .unwrap()
}

fn routing(preset: Option<&str>, slot: Option<RoutingSlot>) -> Option<RoutingPick> {
    Some(RoutingPick {
        preset: preset.map(str::to_string),
        slot,
    })
}

fn says(app: &mut TestHarness<impl ViewRenderer>, test_id: &str, text: &str) {
    run(
        app,
        json!([{ "op": "assert_node", "test_id": test_id, "label_contains": text }]),
    );
}

#[test]
fn a_decision_left_alone_changes_nothing() {
    let mut app = harness(decision());
    run(&mut app, json!([{ "op": "click", "test_id": "option-d-wait" }]));
    says(&mut app, "card-routing-pill", "Keep current");
    says(&mut app, "decision-approve", "Confirm choice");
    shots(&mut app, "decision-untouched");
    let (_, body) = confirm(&mut app);
    assert_eq!((body.routing, body.model, body.agent_id), (None, None, None));
}

#[test]
fn a_preset_and_difficulty_are_picked_and_sent_by_the_confirm_button() {
    let mut app = harness(decision());
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "option-d-wait" },
            { "op": "click", "test_id": "card-routing-pill" },
            { "op": "wait", "seconds": 1 },
            { "op": "assert_node", "test_id": "card-routing-preset-keep", "checked": true },
            { "op": "assert_node", "test_id": "card-routing-slot-hard", "checked": false }
        ]),
    );
    shots(&mut app, "decision-menu");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "card-routing-preset-builtin:gemini" },
            { "op": "wait", "seconds": 1 }
        ]),
    );
    says(&mut app, "card-routing-pill", "Gemini · Hard");
    says(&mut app, "decision-approve", "Confirm & switch to Gemini");
    says(&mut app, "card-routing-detail", "was Claude Opus");
    pick(&mut app, "card-routing-slot-easy");
    says(&mut app, "card-routing-pill", "Gemini · Easy");
    let (_, body) = confirm(&mut app);
    assert_eq!(body.routing, routing(Some("builtin:gemini"), Some(RoutingSlot::Easy)));
    assert_eq!((body.model, body.agent_id), (None, None));
}

#[test]
fn an_option_sets_the_control_and_a_manual_choice_wins_until_it_is_picked_again() {
    let mut app = harness(decision());
    run(&mut app, json!([{ "op": "click", "test_id": "option-d-gemini" }]));
    says(&mut app, "card-routing-pill", "Gemini · Hard");
    says(&mut app, "decision-approve", "Confirm & switch to Gemini");
    shots(&mut app, "decision-option");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "card-routing-pill" },
            { "op": "wait", "seconds": 1 },
            { "op": "assert_node", "test_id": "card-routing-preset-keep", "disabled": true },
            { "op": "click", "test_id": "card-routing-preset-builtin:hybrid" },
            { "op": "wait", "seconds": 1 }
        ]),
    );
    says(&mut app, "card-routing-pill", "Hybrid · Hard");
    run(&mut app, json!([{ "op": "click", "test_id": "option-d-gemini" }]));
    says(&mut app, "card-routing-pill", "Gemini · Hard");

    let (_, body) = confirm(&mut app);
    assert_eq!(body.option_id.as_deref(), Some("gemini"));
    assert_eq!(body.routing, routing(Some("gemini"), None));
}

#[test]
fn an_unavailable_preset_is_disabled_with_its_reason() {
    let mut state = decision();
    state.features.settings.provider_limits = Some(ProviderLimitsStatus {
        active_profile: "all".into(),
        antigravity: ProviderLimitState {
            exhausted: true,
            ..Default::default()
        },
        ..Default::default()
    });
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "option-d-wait" },
            { "op": "click", "test_id": "card-routing-pill" },
            { "op": "wait", "seconds": 1 },
            { "op": "assert_node", "test_id": "card-routing-preset-builtin:gemini", "disabled": true },
            { "op": "assert_node", "test_id": "card-routing-preset-builtin:claude", "disabled": false }
        ]),
    );
    shots(&mut app, "decision-blocked");
    run(
        &mut app,
        json!([
            { "op": "press_key", "key": "escape" },
            { "op": "click", "test_id": "option-d-gemini" }
        ]),
    );
    says(&mut app, "card-routing-detail", "At limit");
}

#[test]
fn a_plan_builds_on_the_build_model_unless_told_otherwise() {
    let mut app = harness(card("plan", Vec::new()));
    says(&mut app, "card-routing-pill", "Build model");
    says(&mut app, "decision-approve", "Approve & Build");
    shots(&mut app, "plan-untouched");
    let (_, body) = confirm(&mut app);
    assert_eq!(body.routing, None);
    assert_eq!(body.agent_id, Some("claude".to_string()));
    assert_eq!(body.model, Some("sonnet-high".to_string()));

    let mut app = harness(card("plan", Vec::new()));
    pick(&mut app, "card-routing-preset-keep");
    says(&mut app, "card-routing-pill", "Keep current");
    let (_, body) = confirm(&mut app);
    assert_eq!((body.routing, body.model, body.agent_id), (None, None, None));

    let mut app = harness(card("plan", Vec::new()));
    pick(&mut app, "card-routing-preset-builtin:gemini");
    says(&mut app, "decision-approve", "Approve & switch to Gemini");
    shots(&mut app, "plan-gemini");
    let (_, body) = confirm(&mut app);
    assert_eq!(body.routing, routing(Some("builtin:gemini"), None));
    assert_eq!((body.model, body.agent_id), (None, None));
}

#[test]
fn asking_for_plan_changes_never_switches_model() {
    let mut app = harness(card("plan", Vec::new()));
    pick(&mut app, "card-routing-preset-builtin:gemini");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "note:d" },
            { "op": "type_text", "text": "Shorter please" }
        ]),
    );
    app.state_mut().apply_action(UiAction::ReviseDecision {
        decision_id: "d".into(),
    });
    let revised = app.state().decisions[0].clone();
    assert_ne!(revised.outcome.as_deref(), Some("approved"));
    for effect in app.take_effects() {
        if let BackendEffect::Api(command) = effect {
            if let ApiCommand::Decision(DecisionCommand::Resolve { body, .. }) = *command {
                assert_eq!((body.routing, body.model), (None, None));
            }
        }
    }
}

#[test]
fn a_refused_switch_brings_the_card_back_with_the_pick() {
    let mut app = harness(decision());
    let before = app.state().clone();
    run(&mut app, json!([{ "op": "click", "test_id": "option-d-wait" }]));
    pick(&mut app, "card-routing-preset-builtin:gemini");
    let (command, _) = confirm(&mut app);
    app.state_mut()
        .apply_failure(&command, &ApiError::local("Antigravity is not signed in"));
    let toasts = &app.state().features.shell.toasts;
    assert!(toasts.iter().any(|t| t.message.contains("not signed in")));
    assert!(app.state_mut().take_effects().contains(&BackendEffect::RefreshBootstrap));

    let state = app.state_mut();
    state.decisions = before.decisions;
    state.tasks = before.tasks;
    says(&mut app, "card-routing-pill", "Gemini · Hard");
}

#[test]
fn cards_that_manage_the_thread_themselves_have_no_control() {
    let machine = card("decision", vec![option("wait_for_node", "Wait", None)]);
    let mut stopped = decision();
    stopped.decisions[0].title = "Loop stopped after 5 rounds".into();
    let mut evolving = decision();
    evolving.tasks[0].work_key = Some("work-type-evolve/x".into());
    for state in [machine, stopped, evolving] {
        let mut app = harness(state);
        run(
            &mut app,
            json!([
                { "op": "assert_node", "test_id": "decision-approve" },
                { "op": "assert_absent", "test_id": "card-routing-pill" }
            ]),
        );
    }
}
