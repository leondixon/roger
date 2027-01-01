#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    CanvasMode, CompactTab, Rect, ResolvedTokens, Size, TextMeasurer, UiAction, ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::{AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::{json, Value};

const PHONES: [(f32, f32); 2] = [(320.0, 568.0), (390.0, 844.0)];
const KINDS: [&str; 2] = ["plan", "decision"];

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

fn asking(kind: &str, question: &str) -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.projects = vec![Project {
        id: "p1".into(),
        name: "Orchard".into(),
        ticket_prefix: "ORC".into(),
        ..Default::default()
    }];
    state.tasks = vec![OrchTask {
        id: "otask_3".into(),
        ticket_number: 3,
        title: "Round till totals".into(),
        status: OrchTaskStatus::NeedsDecision,
        project_id: Some("p1".into()),
        branch: Some("roger/round-till-totals-at-the-end-of-a-sale".into()),
        ..Default::default()
    }];
    state.decisions = vec![decision("odec_3", kind, question)];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    state
}

fn decision(id: &str, kind: &str, question: &str) -> OrchDecision {
    let option = |id: &str, label: &str, recommended| OrchDecisionOption {
        id: id.into(),
        label: label.into(),
        recommended,
        ..Default::default()
    };
    OrchDecision {
        id: id.into(),
        task_id: "otask_3".into(),
        kind: kind.into(),
        title: "Round till totals".into(),
        question: question.into(),
        options: vec![
            option("a", "Round once at the end of the sale", true),
            option("b", "Round every line", false),
        ],
        status: "pending".into(),
        ..Default::default()
    }
}

fn app(width: f32, height: f32, state: AppState) -> TestHarness<impl ViewRenderer> {
    let mut app = TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap();
    app.set_viewport(Size::new(width, height));
    if width < 600.0 {
        run(&mut app, json!([{ "op": "click", "test_id": "compact-tab-cards" }]));
    }
    app.take_effects();
    app
}

fn run(app: &mut TestHarness<impl ViewRenderer>, steps: Value) {
    app.run_script_json(&steps.to_string()).unwrap();
}

fn shot(app: &mut TestHarness<impl ViewRenderer>, name: &str) {
    if let Ok(folder) = std::env::var("ROGER_SHOTS") {
        let path = format!("{folder}/{name}.png");
        run(app, json!([{ "op": "shot", "path": path }]));
    }
}

fn decision_commands(app: &mut TestHarness<impl ViewRenderer>) -> usize {
    app.take_effects()
        .into_iter()
        .flat_map(|effect| match effect {
            BackendEffect::Api(command) => vec![*command],
            BackendEffect::Batch(commands) => commands,
            _ => Vec::new(),
        })
        .filter(|command| matches!(command, ApiCommand::Decision(_)))
        .count()
}

fn bounds(app: &mut TestHarness<impl ViewRenderer>, test_id: &str) -> Rect {
    let frame = app.render_frame().unwrap();
    frame
        .hit_regions
        .iter()
        .rev()
        .find(|region| region.test_id.as_deref() == Some(test_id))
        .unwrap_or_else(|| panic!("no region {test_id}"))
        .bounds
}

#[test]
fn the_phone_close_button_goes_back_to_threads_and_keeps_the_question() {
    for (width, height) in PHONES {
        for kind in KINDS {
            let mut app = app(width, height, asking(kind, "Which way?"));
            run(
                &mut app,
                json!([
                    { "op": "assert_node", "test_id": "deck-tab-close-0", "label_contains": "Back to threads" },
                    { "op": "click", "test_id": "deck-tab-close-0" },
                    { "op": "assert_node", "test_id": "compact-tab-threads", "selected": true }
                ]),
            );
            assert_eq!(app.state().features.shell.compact_tab, CompactTab::Threads);
            assert_eq!(decision_commands(&mut app), 0);
            assert_eq!(app.state().decisions[0].status, "pending");
        }
    }
}

#[test]
fn a_phone_asks_before_dismissing_closes_the_thread() {
    for (width, height) in PHONES {
        for kind in KINDS {
            let mut app = app(width, height, asking(kind, "Which way?"));
            shot(&mut app, &format!("{kind}-{width}"));
            run(
                &mut app,
                json!([
                    { "op": "click", "test_id": "deck-dismiss" },
                    { "op": "assert_node", "test_id": "deck-close-confirm" },
                    { "op": "assert_absent", "test_id": "deck-dismiss" },
                    { "op": "assert_absent", "test_id": "decision-approve" }
                ]),
            );
            shot(&mut app, &format!("{kind}-confirm-{width}"));
            assert_eq!(decision_commands(&mut app), 0);
            run(
                &mut app,
                json!([
                    { "op": "click", "test_id": "deck-close-keep" },
                    { "op": "assert_absent", "test_id": "deck-close-confirm" },
                    { "op": "assert_node", "test_id": "decision-approve" },
                    { "op": "click", "test_id": "deck-dismiss" }
                ]),
            );
            assert_eq!(decision_commands(&mut app), 0);
            run(
                &mut app,
                json!([{ "op": "click", "test_id": "deck-close-confirm-btn" }]),
            );
            assert_eq!(decision_commands(&mut app), 1);
        }
    }
}

#[test]
fn a_thread_with_another_question_is_dismissed_without_asking() {
    for (width, height) in PHONES {
        for kind in KINDS {
            let mut state = asking(kind, "Which way?");
            state
                .decisions
                .push(decision("odec_4", kind, "And which coins?"));
            let mut app = app(width, height, state);
            run(
                &mut app,
                json!([
                    { "op": "click", "test_id": "deck-dismiss" },
                    { "op": "assert_absent", "test_id": "deck-close-confirm" }
                ]),
            );
            assert_eq!(decision_commands(&mut app), 1);
        }
    }
}

#[test]
fn a_tall_phone_decision_fills_the_space_above_the_tab_bar() {
    let question = "Where should the rounding happen, and why? ".repeat(40);
    for (width, height) in PHONES {
        let mut app = app(width, height, asking("decision", &question));
        let card = bounds(&mut app, "active-deck-card");
        let tabs = bounds(&mut app, "compact-tab-bar");
        let gap = tabs.y - (card.y + card.height);
        assert!((0.0..=9.0).contains(&gap), "{gap}pt below the card at {width}");
        let frame = app.render_frame().unwrap();
        let body = frame.interaction.scroll("decision-card-body").unwrap();
        assert!(body.content.height > body.bounds.height);
    }
}

#[test]
fn a_short_question_shows_its_first_option_on_the_smallest_phone() {
    let mut app = app(320.0, 568.0, asking("decision", "Which way?"));
    let option = bounds(&mut app, "option-odec_3-a");
    let frame = app.render_frame().unwrap();
    let body = frame
        .interaction
        .scroll("decision-card-body")
        .unwrap()
        .bounds;
    assert!(
        option.y >= body.y && option.y + option.height <= body.y + body.height,
        "option {option:?} is cut off by {body:?}"
    );
}

#[test]
fn a_desktop_still_dismisses_at_once() {
    for kind in KINDS {
        for button in ["deck-tab-close-0", "deck-dismiss"] {
            let mut app = app(1280.0, 820.0, asking(kind, "Which way?"));
            run(
                &mut app,
                json!([
                    { "op": "hover", "test_id": "deck-tab-0" },
                    { "op": "click", "test_id": button },
                    { "op": "assert_absent", "test_id": "deck-close-confirm" }
                ]),
            );
            assert_eq!(decision_commands(&mut app), 1, "{kind} {button}");
        }
    }
}
