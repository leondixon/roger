use roger_core::{CanvasMode, ResolvedTokens, Size, TextMeasurer, UiAction, ViewMode};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::features::cards::reply::reply_field;
use roger_state::logic::threads::thread_context::{ReplyCard, ReplyTurnEntry};
use roger_state::{AppState, ConnectionStatus, DEFAULT_BACKEND_URL};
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

fn live() -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.projects = vec![Project {
        id: "p1".into(),
        name: "Orchard".into(),
        ticket_prefix: "ORC".into(),
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    state
}

fn harness(state: AppState) -> TestHarness<impl ViewRenderer> {
    TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap()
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

fn thread(id: &str, title: &str, status: OrchTaskStatus) -> OrchTask {
    OrchTask {
        id: id.into(),
        ticket_number: 7,
        title: title.into(),
        project_id: Some("p1".into()),
        status,
        ..Default::default()
    }
}

fn with_results() -> AppState {
    let mut state = live();
    let sub = |id: &str, title: &str, status, summary: &str| OrchTask {
        parent_task_id: Some("parent".into()),
        latest_summary: summary.into(),
        ..thread(id, title, status)
    };
    state.tasks = vec![
        thread(
            "parent",
            "Till screen layouts",
            OrchTaskStatus::NeedsDecision,
        ),
        sub(
            "a",
            "Till layout grid",
            OrchTaskStatus::Completed,
            "Big tiles, three across.",
        ),
        sub(
            "b",
            "Till layout list",
            OrchTaskStatus::Completed,
            "One dense column with search on top.",
        ),
        OrchTask {
            error: Some("The build ran out of memory".into()),
            ..sub("c", "Till layout split", OrchTaskStatus::Failed, "")
        },
    ];
    state.decisions = vec![OrchDecision {
        id: "d1".into(),
        task_id: "parent".into(),
        kind: "results".into(),
        title: "Which till layout should we build?".into(),
        status: "pending".into(),
        summary: "**Grid** is quicker for staff. **List** fits more products.".into(),
        options: vec![OrchDecisionOption {
            id: "a".into(),
            recommended: true,
            ..Default::default()
        }],
        ..Default::default()
    }];
    state
}

#[test]
fn results_are_ticked_compared_and_continued() {
    let mut app = harness(with_results());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "results-continue", "label_contains": "Continue with grid" },
            { "op": "assert_node", "test_id": "results-compare", "label_contains": "Tick two to compare" },
            { "op": "assert_node", "test_id": "results-pick-a", "checked": true },
            { "op": "assert_node", "test_id": "results-resume-c", "label_contains": "Retry" }
        ]),
    );
    shots(&mut app, "results");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "results-pick-b" },
            { "op": "assert_node", "test_id": "results-continue", "label_contains": "Continue with grid and list" },
            { "op": "click", "test_id": "results-compare" },
            { "op": "assert_node", "test_id": "results-continue", "label_contains": "Continue with both" },
            { "op": "assert_node", "test_id": "results-continue-b", "label_contains": "Continue with list" }
        ]),
    );
    shots(&mut app, "results-compare");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "results-back" },
            { "op": "click", "test_id": "results-close" },
            { "op": "assert_node", "test_id": "results-delete", "label_contains": "Delete everything" },
            { "op": "assert_absent", "test_id": "results-continue" }
        ]),
    );
    shots(&mut app, "results-close");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "results-cancel-close" },
            { "op": "click", "test_id": "results-continue" }
        ]),
    );
    assert!(app.state().is_loading(DecisionCommand::Continue {
        decision_id: "d1".into(),
        body: ContinueResultsBody::default(),
    }));
}

fn with_reply() -> AppState {
    let mut state = live();
    state.chat = Some(Chat {
        id: "chat_main".into(),
        ..Default::default()
    });
    state.features.cards.reply_cards = vec![ReplyCard {
        id: "r1".into(),
        turns: vec![ReplyTurnEntry {
            id: "t1".into(),
            prompt_text: "Why did the nightly export stop?".into(),
            reply_content: "The **storage token** expired on Tuesday. Two fixes:\n\n1. Rotate it now.\n2. Alert a week before it expires.".into(),
            ..Default::default()
        }],
        ..Default::default()
    }];
    state
}

#[test]
fn a_reply_is_typed_and_sent_on_its_own_card() {
    let mut app = harness(with_reply());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "reply-send", "label_contains": "Reply" },
            { "op": "assert_node", "test_id": "reply-to-chat", "label_contains": "Continue in Chat" }
        ]),
    );
    shots(&mut app, "reply");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": reply_field("r1") },
            { "op": "type_text", "text": "Do the second one" },
            { "op": "press_key", "key": "Enter" },
            { "op": "assert_node", "test_id": "reply-pending" }
        ]),
    );
    shots(&mut app, "reply-waiting");
    assert_eq!(
        app.state().pending_reply("r1").unwrap().prompt_text,
        "Do the second one"
    );
}
