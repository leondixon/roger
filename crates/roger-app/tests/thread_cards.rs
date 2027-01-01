#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    CanvasMode, InputEvent, Modifiers, Point, PointerButton, ResolvedTokens, ReviewAction, ShellAction,
    Size,
    TextMeasurer, UiAction, ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::features::cards::mcp::mcp_value_field;
use roger_state::features::cards::reply::reply_field;
use roger_state::features::review::review_field;
use roger_state::logic::threads::thread_context::{ReplyCard, ReplyTurnEntry};
use roger_state::{
    ApiError, AppState, BackendEffect, ConnectionStatus, DeckCardKind, DEFAULT_BACKEND_URL,
};
use roger_test::{point_on, FnViewRenderer, TestHarness, ViewRenderer};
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

#[test]
fn results_compare_shows_aligned_facts_and_omits_empty_rows() {
    let mut state = with_results();
    let a = state.tasks.iter_mut().find(|t| t.id == "a").unwrap();
    a.model = "claude-opus-4-6".into();
    a.created_at = "2026-12-27T01:00:00Z".into();
    a.updated_at = "2026-12-27T01:02:15Z".into();
    a.loop_config = Some(OrchLoopConfig {
        mode: LoopMode::ShellCheck,
        verify_command: Some("cargo test".into()),
        ..Default::default()
    });
    a.loop_state = Some(OrchLoopState {
        iteration: 1,
        phase: LoopPhase::Stopped,
        last_check: Some(OrchLoopCheckResult {
            iteration: 1,
            passed: true,
            exit_code: Some(0),
            duration_ms: 1400,
            ..Default::default()
        }),
        ..Default::default()
    });
    let b = state.tasks.iter_mut().find(|t| t.id == "b").unwrap();
    b.model = "claude-sonnet-4-6".into();
    b.created_at = "2026-12-27T01:00:00Z".into();
    b.updated_at = "2026-12-27T01:00:42Z".into();
    b.latest_summary = "Line one\n\nLine two with extra detail\n\nLine three\n\nLine four".into();
    state.task_diffs.insert(
        "a".into(),
        GitDiffResponse {
            available: true,
            files: vec![
                GitDiffFile {
                    path: "src/grid.rs".into(),
                    additions: 90,
                    deletions: 12,
                    ..Default::default()
                },
                GitDiffFile {
                    path: "src/card.rs".into(),
                    additions: 30,
                    deletions: 8,
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
    );
    state.artifacts.push(OrchArtifact {
        id: "art-grid".into(),
        task_id: "a".into(),
        kind: "doc".into(),
        title: "Notes".into(),
        content: Some("# Notes".into()),
        ..Default::default()
    });

    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "results-pick-b" },
            { "op": "click", "test_id": "results-compare" },
            { "op": "assert_node", "test_id": "results-compare-fact-a-status", "label_contains": "Ready" },
            { "op": "assert_node", "test_id": "results-compare-fact-b-status", "label_contains": "Ready" },
            { "op": "assert_node", "test_id": "results-compare-fact-a-ran", "label_contains": "2m 15s" },
            { "op": "assert_node", "test_id": "results-compare-fact-b-ran", "label_contains": "42s" },
            { "op": "assert_node", "test_id": "results-compare-fact-a-files", "label_contains": "2 files (+120 -20)" },
            { "op": "assert_node", "test_id": "results-compare-fact-b-files", "label_contains": "—" },
            { "op": "assert_node", "test_id": "results-compare-fact-a-checks", "label_contains": "cargo test · passed (1.4s)" },
            { "op": "assert_node", "test_id": "results-compare-fact-b-checks", "label_contains": "—" },
            { "op": "assert_node", "test_id": "results-compare-fact-a-artifacts", "label_contains": "1" },
            { "op": "assert_node", "test_id": "results-compare-fact-b-artifacts", "label_contains": "0" }
        ]),
    );
    for size in [Size::new(1440.0, 900.0), Size::new(1100.0, 760.0)] {
        app.set_viewport(size);
        let frame = app.render_frame().unwrap();
        let bounds = |id: &str| frame.ui_tree.find_by_test_id(id).unwrap().bounds;
        let close = bounds("results-close");
        let card_right = size.width - close.x;
        for id in ["results-continue-a", "results-plan", "results-continue"] {
            let button = bounds(id);
            assert!(
                button.right() <= card_right + 1.0,
                "{id} ran out of the card at {size:?}: {button:?}"
            );
        }
        for key in ["status", "model", "ran", "files", "checks", "artifacts"] {
            let left = frame
                .ui_tree
                .find_by_test_id(&format!("results-compare-fact-a-{key}"))
                .unwrap()
                .bounds;
            let right = frame
                .ui_tree
                .find_by_test_id(&format!("results-compare-fact-b-{key}"))
                .unwrap()
                .bounds;
            assert!(
                (left.y - right.y).abs() < 0.5,
                "fact row {key} did not line up at {size:?}: left={left:?}, right={right:?}"
            );
        }
    }

    let mut bare = with_results();
    for task in &mut bare.tasks {
        task.model.clear();
        task.created_at.clear();
        task.updated_at.clear();
    }
    let mut bare_app = harness(bare);
    run(
        &mut bare_app,
        json!([
            { "op": "click", "test_id": "results-pick-b" },
            { "op": "click", "test_id": "results-compare" },
            { "op": "assert_node", "test_id": "results-compare-fact-a-status" },
            { "op": "assert_absent", "test_id": "results-compare-fact-a-model" },
            { "op": "assert_absent", "test_id": "results-compare-fact-a-ran" },
            { "op": "assert_absent", "test_id": "results-compare-fact-a-files" },
            { "op": "assert_absent", "test_id": "results-compare-fact-a-checks" },
            { "op": "assert_absent", "test_id": "results-compare-fact-a-artifacts" }
        ]),
    );
}

#[test]
fn results_open_button_opens_inspector_on_artifact() {
    let mut state = with_results();
    state.artifacts.push(OrchArtifact {
        id: "art-grid".into(),
        task_id: "a".into(),
        kind: "design".into(),
        title: "Grid mockup".into(),
        content: Some("<html><body>Grid</body></html>".into()),
        ..Default::default()
    });
    let mut app = harness(state);
    app.set_viewport(Size::new(1440.0, 900.0));
    run(
        &mut app,
        json!([
            { "op": "hover", "test_id": "results-pick-a" },
            { "op": "click", "test_id": "results-open-a" }
        ]),
    );
    assert_eq!(app.state().inspector_task_id.as_deref(), Some("a"));
    assert_eq!(app.state().inspector_tab, roger_core::InspectorTab::Artifacts);
    assert_eq!(
        app.state().features.artifacts.open.as_deref(),
        Some("art-grid")
    );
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

fn waiting(outcome: Option<&str>) -> OrchTask {
    let blocker = |id: &str, title: &str, outcome: Option<&str>| OrchTaskBlocker {
        task_id: id.into(),
        title: title.into(),
        outcome: outcome.map(str::to_string),
        ..Default::default()
    };
    OrchTask {
        goal: "Draw the till screen once the **price list** is in.".into(),
        block_note: Some("Use the prices from the export, not the old sheet".into()),
        work_stage: "plan".into(),
        blocked_by: vec![
            blocker("otask_export", "Price list export", outcome),
            blocker("otask_tax", "Tax rounding", Some("merged")),
        ],
        ..thread("till", "Till screen", OrchTaskStatus::Paused)
    }
}

#[test]
fn a_held_thread_says_what_it_waits_for_and_can_be_started() {
    let mut state = live();
    state.tasks = vec![
        waiting(None),
        thread("otask_export", "Price list export", OrchTaskStatus::Running),
    ];
    state.blocked_card_task_id = Some("till".into());
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "blocker-otask_export", "label_contains": "Price list export" },
            { "op": "assert_node", "test_id": "blocker-otask_tax", "label_contains": "Tax rounding" },
            { "op": "assert_node", "test_id": "blocked-start-anyway", "label_contains": "Start anyway" }
        ]),
    );
    shots(&mut app, "blocked");
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "blocked-start-anyway" }]),
    );
    assert!(app.state().is_loading(TaskCommand::Unblock {
        task_id: "till".into(),
        body: UnblockTaskBody::default(),
    }));
}

#[test]
fn an_unblocked_plan_offers_to_be_brought_up_to_date() {
    let mut state = live();
    state.tasks = vec![OrchTask {
        status: OrchTaskStatus::NeedsDecision,
        ..waiting(Some("merged"))
    }];
    state.decisions = vec![OrchDecision {
        id: "d2".into(),
        task_id: "till".into(),
        kind: "plan".into(),
        title: "Plan for the till screen".into(),
        summary: "Three columns of tiles.".into(),
        status: "pending".into(),
        ..Default::default()
    }];
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "unblocked-update-plan", "label_contains": "Update plan" }
        ]),
    );
    shots(&mut app, "unblocked");
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "unblocked-update-plan" }]),
    );
    assert!(app.state().is_loading(DecisionCommand::Resolve {
        decision_id: "d2".into(),
        body: ResolveDecisionBody::default(),
    }));
}

fn asking() -> AppState {
    let mut state = live();
    state.tasks = vec![
        thread("otask_till", "Till screen", OrchTaskStatus::NeedsDecision),
        thread("otask_export", "Price list export", OrchTaskStatus::Running),
        thread("otask_tax", "Tax rounding", OrchTaskStatus::Running),
    ];
    state.decisions = vec![OrchDecision {
        id: "d3".into(),
        task_id: "otask_till".into(),
        kind: "decision".into(),
        title: "How many columns should the till screen use?".into(),
        status: "pending".into(),
        ..Default::default()
    }];
    state
}

#[test]
fn a_note_that_asks_to_wait_offers_to_hold_the_card() {
    let mut app = harness(asking());
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "hold-bar" },
            { "op": "click", "test_id": "note:d3" },
            { "op": "type_text", "text": "wait for the price list export" },
            { "op": "assert_node", "test_id": "hold-bar", "label_contains": "until this thread is done" },
            { "op": "assert_node", "test_id": "hold-send-note", "label_contains": "Send as a note" },
            { "op": "click", "test_id": "hold-add" }
        ]),
    );
    shots(&mut app, "hold-picker");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "hold-pick-otask_tax" },
            { "op": "press_key", "key": "Escape" },
            { "op": "assert_node", "test_id": "hold-bar", "label_contains": "until these threads are done" }
        ]),
    );
    shots(&mut app, "hold");
    run(&mut app, json!([{ "op": "click", "test_id": "hold-card" }]));
    assert!(app.state().is_loading(TaskCommand::Block {
        task_id: "otask_till".into(),
        body: BlockTaskBody::default(),
    }));
}

#[test]
fn enter_in_the_note_holds_the_card_while_the_offer_is_up() {
    let mut app = harness(asking());
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "note:d3" },
            { "op": "type_text", "text": "wait for the price list export" },
            { "op": "press_key", "key": "Enter" }
        ]),
    );
    assert!(app.state().is_loading(TaskCommand::Block {
        task_id: "otask_till".into(),
        body: BlockTaskBody::default(),
    }));
    assert_eq!(app.state().decisions[0].status, "pending");
}

#[test]
fn a_review_card_can_be_held_from_its_follow_up() {
    let mut state = asking();
    state.decisions.clear();
    state.tasks[0].status = OrchTaskStatus::ReadyToShip;
    state.tasks[0].changed_code = true;
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "hold-bar" }
        ]),
    );
    let field = review_field("otask_till");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": field },
            { "op": "type_text", "text": "wait for the price list export" },
            { "op": "assert_node", "test_id": "hold-card", "label_contains": "Hold card" }
        ]),
    );
    shots(&mut app, "hold-review");
    run(&mut app, json!([{ "op": "click", "test_id": "hold-card" }]));
    assert!(app.state().is_loading(TaskCommand::Block {
        task_id: "otask_till".into(),
        body: BlockTaskBody::default(),
    }));
}

#[test]
fn a_read_only_thread_gets_the_review_card_with_done_on_command_two() {
    let mut state = live();
    state.tasks = vec![OrchTask {
        latest_summary: "Both libraries support passkeys; only one handles recovery.".into(),
        suggested_actions: vec![OrchSuggestedAction {
            id: "a1".into(),
            label: "Adopt the library with recovery".into(),
            ..Default::default()
        }],
        ..thread(
            "otask_logins",
            "Compare login libraries",
            OrchTaskStatus::Completed,
        )
    }];
    assert_eq!(
        state.selected_deck_card().map(|card| card.kind),
        Some(DeckCardKind::Audit)
    );
    assert_eq!(
        state.card_primary_action(),
        Some(ReviewAction::StartThreads("otask_logins".into()).into())
    );
    assert_eq!(
        state.card_secondary_action(),
        Some(ReviewAction::Done("otask_logins".into()).into())
    );
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "deck-dismiss", "label_contains": "Done" },
            { "op": "assert_node", "test_id": "audit-followup", "label_contains": "Ask follow-up" }
        ]),
    );
    shots(&mut app, "research");
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "deck-dismiss" }]),
    );
    assert!(app.state().is_loading(TaskCommand::Accept {
        task_id: "otask_logins".into(),
        body: None,
    }));
}

#[test]
fn a_question_from_a_sub_thread_is_shown_under_its_parent() {
    let mut state = live();
    let sub = |id: &str, title: &str, ticket_number| OrchTask {
        parent_task_id: Some("otask_logins".into()),
        ticket_number,
        ..thread(id, title, OrchTaskStatus::NeedsDecision)
    };
    state.tasks = vec![
        thread(
            "otask_logins",
            "Compare login libraries",
            OrchTaskStatus::Running,
        ),
        sub("otask_sessions", "A: Sessions", 8),
        sub("otask_oauth", "B: OAuth", 9),
    ];
    state.decisions = ["sessions", "oauth"]
        .into_iter()
        .map(|task| OrchDecision {
            id: format!("d-{task}"),
            task_id: format!("otask_{task}"),
            kind: "decision".into(),
            title: format!("Which {task} store should it use?"),
            status: "pending".into(),
            created_at: format!("2026-12-26T09:00:00Z-{task}"),
            ..Default::default()
        })
        .collect();
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "ask-from", "label_contains": "needs you · 1 of 2" },
            { "op": "assert_node", "test_id": "ask-from", "label_contains": "Compare login libraries" },
            { "op": "assert_node", "test_id": "deck-tab-0", "label_contains": "ORC-7" },
            { "op": "assert_absent", "test_id": "deck-tab-1" }
        ]),
    );
    shots(&mut app, "sub-thread-ask");
}

#[test]
fn blocker_chips_preview_the_ticket_or_thread_under_the_pointer() {
    let mut state = live();
    let mut held = waiting(None);
    held.blocked_by[1] = OrchTaskBlocker {
        task_id: "ENG-12".into(),
        title: "ENG-12".into(),
        kind: "linear".into(),
        ..Default::default()
    };
    state.tasks = vec![
        held,
        thread("otask_export", "Price list export", OrchTaskStatus::Running),
    ];
    let issue = serde_json::from_value(json!({
        "id": "lin-12", "identifier": "ENG-12", "title": "Price list export API"
    }))
    .unwrap();
    state.features.linear.issues.insert("lin-12".into(), issue);
    state.blocked_card_task_id = Some("till".into());
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "hover", "test_id": "blocker-ENG-12" },
            { "op": "assert_absent", "test_id": "blocker-ENG-12-preview" },
            { "op": "wait", "seconds": 0.2 },
            { "op": "assert_node", "test_id": "blocker-ENG-12-preview", "label_contains": "Preview Linear issue" }
        ]),
    );
    shots(&mut app, "blocked-ticket-preview");
    run(
        &mut app,
        json!([
            { "op": "hover", "test_id": "blocked-start-anyway" },
            { "op": "assert_node", "test_id": "blocked-start-anyway" },
            { "op": "wait", "seconds": 0.2 },
            { "op": "assert_absent", "test_id": "blocker-ENG-12-preview" },
            { "op": "hover", "test_id": "blocker-otask_export" },
            { "op": "wait", "seconds": 0.2 },
            { "op": "assert_node", "test_id": "blocker-otask_export-preview", "label_contains": "Price list export" }
        ]),
    );
}

const API_KEY: &str = "orchard-test-key-0123456789";

fn connecting(step: McpSetupStep) -> AppState {
    let mut state = live();
    state.features.settings.mcp_setups = vec![McpSetup {
        id: "s1".into(),
        step,
        query: "Orchard CRM".into(),
        request_text: Some("connect the orchard CRM".into()),
        selected: Some("c1".into()),
        candidates: vec![McpSetupCandidate {
            id: "c1".into(),
            name: "Orchard CRM".into(),
            transport: "http".into(),
            url: "https://mcp.orchard.test/mcp".into(),
            target: "https://mcp.orchard.test/mcp".into(),
            inputs: vec![McpSetupInput {
                name: "Authorization".into(),
                secret: true,
                required: true,
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    }];
    state
}

fn setup_of(state: &mut AppState) -> &mut McpSetup {
    &mut state.features.settings.mcp_setups[0]
}

fn sent(app: &mut TestHarness<impl ViewRenderer>) -> Vec<McpCommand> {
    app.take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(command) => match *command {
                ApiCommand::Mcp(command) => Some(command),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn an_address_is_allowed_exactly_as_it_is_shown() {
    let mut app = harness(connecting(McpSetupStep::Address));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "mcp-target", "label_contains": "https://mcp.orchard.test/mcp" },
            { "op": "assert_node", "test_id": "mcp-primary", "label_contains": "Allow this address" }
        ]),
    );
    shots(&mut app, "mcp-address");
    sent(&mut app);
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "mcp-primary" }]),
    );
    assert_eq!(
        sent(&mut app),
        [McpCommand::Approve {
            id: "s1".into(),
            target: "https://mcp.orchard.test/mcp".into(),
        }]
    );
}

#[test]
fn a_typed_api_key_is_masked_and_sent_once() {
    let mut state = connecting(McpSetupStep::Connect);
    setup_of(&mut state).auth = Some(McpAuthNeed::Key);
    let mut app = harness(state);
    let field = mcp_value_field("s1", "Authorization");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": field },
            { "op": "type_text", "text": API_KEY }
        ]),
    );
    assert!(!app.dump_tree().unwrap().contains(API_KEY));
    assert!(!format!("{:?}", app.state().features).contains(API_KEY));
    shots(&mut app, "mcp-key");
    sent(&mut app);
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "mcp-primary" }]),
    );
    let [McpCommand::ConnectValues { id, values }] = &sent(&mut app)[..] else {
        panic!("the key was not sent");
    };
    assert_eq!(id, "s1");
    assert_eq!(
        values.get("Authorization").map(String::as_str),
        Some(API_KEY)
    );
    assert!(!app.dump_tree().unwrap().contains(API_KEY));
    assert_eq!(app.state().mcp_typed("s1", "Authorization"), "");
}

#[test]
fn a_server_is_shared_with_what_is_ticked_and_removed_only_after_asking() {
    let mut state = connecting(McpSetupStep::Access);
    setup_of(&mut state).test = Some(McpSetupTest::Passed {
        tools: vec![McpToolInfo {
            name: "find_grower".into(),
            ..Default::default()
        }],
    });
    state.projects[0].path = "/code/orchard".into();
    let mut app = harness(state);
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "mcp-repo-/code/orchard" }]),
    );
    shots(&mut app, "mcp-access");
    sent(&mut app);
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "mcp-primary" }]),
    );
    assert!(matches!(
        &sent(&mut app)[..],
        [McpCommand::Finish { id, body }]
            if id == "s1" && body.repos == ["/code/orchard"]
    ));

    let mut state = connecting(McpSetupStep::Manage);
    setup_of(&mut state).mode = McpSetupMode::Edit;
    setup_of(&mut state).server = Some(McpSavedServer {
        name: "Orchard CRM".into(),
        transport: "http".into(),
        target: "https://mcp.orchard.test/mcp".into(),
        auth: "key".into(),
        added_at: Some("2026-03-04T10:00:00Z".into()),
        ..Default::default()
    });
    let mut app = harness(state);
    shots(&mut app, "mcp-manage");
    sent(&mut app);
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "mcp-remove" }]),
    );
    assert!(sent(&mut app).is_empty());
    shots(&mut app, "mcp-remove");
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "mcp-remove-confirm" }]),
    );
    assert_eq!(sent(&mut app), [McpCommand::Remove { id: "s1".into() }]);
}

#[test]
fn a_search_and_a_failed_connection_say_what_happened() {
    let mut state = connecting(McpSetupStep::Lookup);
    setup_of(&mut state).candidates.clear();
    setup_of(&mut state).selected = None;
    let mut app = harness(state);
    shots(&mut app, "mcp-lookup");
    assert!(app.dump_tree().unwrap().contains("Looking for Orchard CRM"));

    let mut state = connecting(McpSetupStep::Address);
    setup_of(&mut state).candidates.clear();
    setup_of(&mut state).selected = None;
    setup_of(&mut state).lookup_error = Some("The registry did not answer.".into());
    let mut app = harness(state);
    shots(&mut app, "mcp-lookup-failed");

    let mut state = connecting(McpSetupStep::Connect);
    setup_of(&mut state).test = Some(McpSetupTest::Failed {
        error: McpConnectError {
            kind: McpConnectErrorKind::Refused,
            message: "403 Forbidden".into(),
        },
    });
    let mut app = harness(state);
    shots(&mut app, "mcp-connect-failed");
}

fn two_to_merge() -> AppState {
    let mut state = asking();
    state.decisions.clear();
    let mut first = state.tasks[0].clone();
    first.status = OrchTaskStatus::ReadyToShip;
    first.changed_code = true;
    first.worktree_path = Some("/repo/.worktrees/till".into());
    first.branch = Some("roger/till".into());
    let mut second = first.clone();
    second.id = "otask_second".into();
    state.tasks = vec![first, second];
    state
}

fn merges(app: &mut TestHarness<impl ViewRenderer>) -> Vec<String> {
    app.take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(command) => match *command {
                ApiCommand::Task(TaskCommand::Merge { task_id, .. }) => Some(task_id),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn a_double_click_on_merge_does_not_merge_the_next_thread() {
    let mut app = harness(two_to_merge());
    fn next(app: &mut TestHarness<impl ViewRenderer>) {
        app.state_mut().tasks.retain(|task| task.id == "otask_second");
    }
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "task-merge-otask_till" }]),
    );
    assert_eq!(merges(&mut app), ["otask_till"]);
    next(&mut app);

    let merge = "task-merge-otask_second";
    let point = point_on(&app.render_frame().unwrap(), merge).unwrap();
    press(&mut app, point);
    run(&mut app, json!([{ "op": "press_key", "key": "cmd+1" }]));
    assert!(merges(&mut app).is_empty());

    run(
        &mut app,
        json!([
            { "op": "wait", "seconds": 0.6 },
            { "op": "click", "test_id": merge }
        ]),
    );
    assert_eq!(merges(&mut app), ["otask_second"]);
}

fn press(app: &mut TestHarness<impl ViewRenderer>, point: Point) {
    app.send(InputEvent::PointerDown {
        point,
        button: PointerButton::Primary,
        modifiers: Modifiers::default(),
    })
    .unwrap();
    app.send(InputEvent::PointerUp {
        point,
        button: PointerButton::Primary,
    })
    .unwrap();
}

#[test]
fn an_error_toast_does_not_cover_the_cards_buttons() {
    let mut app = harness(two_to_merge());
    let before = app.render_frame().unwrap();
    let card_before = before
        .ui_tree
        .find_by_test_id("active-deck-card")
        .expect("no active-deck-card")
        .bounds;
    let launcher_before = before
        .ui_tree
        .find_by_test_id("launcher")
        .expect("no launcher")
        .bounds;

    app.state_mut()
        .set_error_toast("Could not merge: the branch is gone. ".repeat(4));
    app.state_mut().set_info_toast("Synced branch status");
    let frame = app.render_frame().unwrap();
    let bounds = |id: &str| {
        let node = frame.ui_tree.find_by_test_id(id);
        node.unwrap_or_else(|| panic!("no {id}")).bounds
    };
    let titlebar = bounds("titlebar");
    let toast = bounds("toast-stack");
    assert!(toast.x <= 32.0, "expected top-left toast, got x={}", toast.x);
    assert!(
        toast.y >= titlebar.y + titlebar.height,
        "toast overlaps titlebar: toast.y={} titlebar_bottom={}",
        toast.y,
        titlebar.y + titlebar.height
    );
    assert_eq!(bounds("active-deck-card"), card_before);
    assert_eq!(bounds("launcher"), launcher_before);
    for id in ["task-merge-otask_till", "card-steps-toggle-otask_till"] {
        let button = bounds(id);
        let overlaps = toast.x < button.x + button.width
            && toast.x + toast.width > button.x
            && toast.y < button.y + button.height
            && toast.y + toast.height > button.y;
        assert!(!overlaps, "{id} is covered by toast");
    }
    assert!(toast.y + toast.height <= bounds("launcher").y);
}

#[test]
fn command_scrolling_over_a_picture_zooms_it() {
    let mut app = harness(two_to_merge());
    let picture = Attachment {
        id: "a".into(),
        original_name: "a.png".into(),
        url: "/api/attachments/a.png".into(),
        is_image: true,
        ..Default::default()
    };
    app.state_mut().apply_action(
        ShellAction::OpenLightbox {
            images: vec![picture],
            index: 0,
        }
        .into(),
    );
    let zoom = |app: &TestHarness<_>| app.state().features.shell.lightbox.as_ref().unwrap().zoom();
    run(
        &mut app,
        json!([{ "op": "scroll", "test_id": "lightbox-stage", "dy": -100.0, "cmd": true }]),
    );
    let zoomed = zoom(&app);
    assert!(zoomed > 1.2, "{zoomed}");
    run(
        &mut app,
        json!([{ "op": "scroll", "test_id": "lightbox-stage", "dy": 100.0, "cmd": true }]),
    );
    assert!((zoom(&app) - 1.0).abs() < 0.01);
}

fn sent_worker(app: &mut TestHarness<impl ViewRenderer>) -> Vec<WorkerCommand> {
    app.take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(command) => match *command {
                ApiCommand::Worker(command) => Some(command),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn worker_pair_card_renders_and_dispatches_probe_and_pair() {
    let mut state = live();
    state.features.settings.worker_pair_cards = vec![WorkerPairCard {
        id: "wp1".into(),
        name: "GCP Spot 1".into(),
        worker_url: "http://100.76.192.2:47822".into(),
        node_id: Some("wkr_d2a049540593".into()),
        has_token: true,
        token_preview: Some("rgw_••••••••7f3c".into()),
        auto_sync_configs: true,
        source_task_id: Some("otask_1".into()),
        source_title: Some("Set up GCP Spot 1".into()),
        ..Default::default()
    }];
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "worker-pair-name" },
            { "op": "assert_node", "test_id": "worker-pair-url" },
            { "op": "assert_node", "test_id": "worker-pair-check", "label_contains": "Check connection" },
            { "op": "assert_node", "test_id": "worker-pair-submit", "label_contains": "Pair worker" }
        ]),
    );
    sent_worker(&mut app);
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "worker-pair-check" }]),
    );
    assert_eq!(
        sent_worker(&mut app),
        [WorkerCommand::ProbePairCard {
            id: "wp1".into(),
            body: WorkerPairProbeReq {
                worker_url: Some("http://100.76.192.2:47822".into()),
                pairing_token: None,
            },
        }]
    );

    let mut existing_state = live();
    existing_state.features.settings.worker_pair_cards = vec![WorkerPairCard {
        id: "wp2".into(),
        name: "GCP Spot 1".into(),
        worker_url: "http://100.76.192.2:47822".into(),
        has_token: true,
        token_preview: Some("rgw_••••••••7f3c".into()),
        auto_sync_configs: true,
        existing_worker: Some(ExistingWorkerRef {
            id: "node_1".into(),
            name: "GCP Spot 1".into(),
            status: WorkerNodeStatus::Offline,
        }),
        ..Default::default()
    }];
    let mut existing_app = harness(existing_state);
    run(
        &mut existing_app,
        json!([
            { "op": "assert_node", "test_id": "worker-pair-existing", "label_contains": "Already paired" },
            { "op": "assert_node", "test_id": "worker-pair-submit", "label_contains": "Update & reconnect" }
        ]),
    );
    sent_worker(&mut existing_app);
    run(
        &mut existing_app,
        json!([{ "op": "click", "test_id": "worker-pair-submit" }]),
    );
    assert_eq!(
        sent_worker(&mut existing_app),
        [WorkerCommand::SubmitPairCard {
            id: "wp2".into(),
            body: WorkerPairSubmitReq {
                name: "GCP Spot 1".into(),
                worker_url: "http://100.76.192.2:47822".into(),
                pairing_token: None,
                auto_sync_configs: true,
                projects_root: Some("~/coding".into()),
            },
        }]
    );
}

fn sent_run(app: &mut TestHarness<impl ViewRenderer>) -> Vec<RunCommand> {
    app.take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(cmd) => match *cmd {
                ApiCommand::Run(run) => Some(run),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn terminal_card_renders_states_handover_and_dispatches_commands() {
    let mut ready_state = live();
    ready_state.features.settings.terminal_cards = vec![TerminalCard {
        id: "tc1".into(),
        target: TerminalTarget::Worker {
            node_id: "wkr_omarchy".into(),
        },
        machine_name: "omarchy".into(),
        account: Some("leon@omarchy".into()),
        reason: "Unlock Bitwarden vault for deploy".into(),
        command: Some("bw unlock".into()),
        source_task_id: Some("otask_1".into()),
        source_title: Some("Deploy service".into()),
        expected_keys: vec!["BW_SESSION".into()],
        state: TerminalCardStatus::Ready,
        ..Default::default()
    }];
    let mut ready_app = harness(ready_state);
    run(
        &mut ready_app,
        json!([
            { "op": "assert_node", "test_id": "terminal-card-ready:tc1" },
            { "op": "assert_node", "test_id": "terminal-card-command:tc1" },
            { "op": "assert_node", "test_id": "terminal-card-start:tc1" },
            { "op": "assert_node", "test_id": "terminal-card-dismiss:tc1" }
        ]),
    );
    let ready_tree = ready_app.dump_tree().unwrap();
    assert!(ready_tree.contains("BW_SESSION"));
    assert!(ready_tree.contains("“Deploy service” and no other chat"));
    shots(&mut ready_app, "terminal-card-ready");
    sent_run(&mut ready_app);
    run(
        &mut ready_app,
        json!([{ "op": "click", "test_id": "terminal-card-start:tc1" }]),
    );
    assert!(matches!(
        sent_run(&mut ready_app).as_slice(),
        [RunCommand::StartTerminalCard { id, .. }] if id == "tc1"
    ));

    let mut live_state = live();
    live_state.apply_server_event(ServerEvent::OrchestratorEvent(
        OrchEvent::TerminalCardUpdated {
            update: TerminalCardUpdate {
                card_id: "tc2".into(),
                card: Some(Box::new(TerminalCard {
                    id: "tc2".into(),
                    target: TerminalTarget::Worker {
                        node_id: "wkr_omarchy".into(),
                    },
                    machine_name: "omarchy".into(),
                    account: Some("leon@omarchy".into()),
                    reason: "Unlock Bitwarden vault".into(),
                    command: Some("bw unlock".into()),
                    state: TerminalCardStatus::Live {
                        terminal_id: "term_live_1".into(),
                    },
                    ..Default::default()
                })),
            },
        },
    ));
    live_state.apply_server_event(ServerEvent::TerminalOutput {
        id: "term_live_1".into(),
        data_b64: "R28gdG8gaHR0cHM6Ly9hY2NvdW50cy5nb29nbGUuY29tL28vb2F1dGgyL2F1dGg/Y29kZT0xMjMK"
            .into(),
    });
    let mut live_app = harness(live_state);
    run(
        &mut live_app,
        json!([
            { "op": "assert_node", "test_id": "terminal-card-frame:tc2" },
            { "op": "assert_node", "test_id": "terminal-card-handover-toggle:tc2" },
            { "op": "assert_node", "test_id": "terminal-card-end:tc2" },
            { "op": "assert_node", "test_id": "terminal-card-done:tc2" }
        ]),
    );
    shots(&mut live_app, "terminal-card-live");
    run(
        &mut live_app,
        json!([
            { "op": "click", "test_id": "terminal-card-handover-toggle:tc2" },
            { "op": "assert_node", "test_id": "terminal-card-handover-drawer:tc2" }
        ]),
    );
    shots(&mut live_app, "terminal-card-handover");

    let mut ended_state = live();
    ended_state.features.settings.terminal_cards = vec![TerminalCard {
        id: "tc3".into(),
        target: TerminalTarget::Local,
        machine_name: "This Mac".into(),
        reason: "Authenticate gcloud".into(),
        state: TerminalCardStatus::Ended {
            reason: TerminalEndReason::Exited,
            exit_code: Some(0),
        },
        handed_over_keys: vec!["BW_SESSION".into()],
        ..Default::default()
    }];
    let mut ended_app = harness(ended_state);
    run(
        &mut ended_app,
        json!([
            { "op": "assert_node", "test_id": "terminal-card-ended:tc3" },
            { "op": "assert_node", "test_id": "terminal-card-shared-keys:tc3" },
            { "op": "assert_node", "test_id": "terminal-card-start:tc3" },
            { "op": "assert_node", "test_id": "terminal-card-done:tc3" }
        ]),
    );
    shots(&mut ended_app, "terminal-card-ended");

    let mut passed_state = live();
    passed_state.features.settings.terminal_cards = vec![TerminalCard {
        id: "tc4".into(),
        target: TerminalTarget::Local,
        machine_name: "This Mac".into(),
        reason: "Unlock Bitwarden vault".into(),
        source_title: Some("Deploy service".into()),
        expected_keys: vec!["BW_SESSION".into()],
        passed_keys: vec!["BW_SESSION".into()],
        state: TerminalCardStatus::Ended {
            reason: TerminalEndReason::Exited,
            exit_code: Some(0),
        },
        ..Default::default()
    }];
    let mut passed_app = harness(passed_state);
    let passed_tree = passed_app.dump_tree().unwrap();
    assert!(passed_tree.contains("Passed: BW_SESSION"));
    assert!(!passed_tree.contains("no other chat"));
    shots(&mut passed_app, "terminal-card-passed");
}

#[test]
fn terminal_card_sends_prompt_to_owning_thread_when_ended() {
    let mut state = live();
    state.tasks = vec![OrchTask {
        ticket_number: 604,
        ..thread(
            "otask_604",
            "Evaluate and improve orchestration architecture",
            OrchTaskStatus::Running,
        )
    }];
    state.features.settings.terminal_cards = vec![TerminalCard {
        id: "tc-ended-prompt".into(),
        target: TerminalTarget::Worker {
            node_id: "wkr_omarchy".into(),
        },
        machine_name: "omarchy".into(),
        account: Some("leon@omarchy".into()),
        reason: "Authenticate gh on omarchy".into(),
        command: Some("gh auth login".into()),
        source_task_id: Some("otask_604".into()),
        source_title: Some("Evaluate and improve orchestration architecture".into()),
        state: TerminalCardStatus::Ended {
            reason: TerminalEndReason::Exited,
            exit_code: Some(0),
        },
        ..Default::default()
    }];
    let mut app = harness(state);
    let field = roger_state::features::composer::composer_field("otask_604");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "terminal-card-ended:tc-ended-prompt" },
            { "op": "assert_node", "test_id": "terminal-card-handover-toggle:tc-ended-prompt" },
            { "op": "assert_node", "test_id": "terminal-card-start:tc-ended-prompt" },
            { "op": "assert_node", "test_id": "terminal-card-done:tc-ended-prompt" },
            { "op": "assert_node", "test_id": "card-follow-up" },
            { "op": "assert_node", "test_id": field }
        ]),
    );
    app.take_effects();
    shots(&mut app, "terminal-card-ended-follow-up");

    let prompt = "Terminal ended without the command text; please run it another way";
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": field },
            { "op": "type_text", "text": prompt },
            { "op": "click", "test_id": format!("{field}-send") }
        ]),
    );
    let sent_tasks: Vec<TaskCommand> = app
        .take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(cmd) => match *cmd {
                ApiCommand::Task(task_cmd) => Some(task_cmd),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert!(matches!(
        sent_tasks.as_slice(),
        [TaskCommand::Send { task_id, body }] if task_id == "otask_604" && body.content == prompt
    ));
    assert_eq!(app.state().field_text(&field), "");

    let failed_send = TaskCommand::Send {
        task_id: "otask_604".into(),
        body: SendTaskMessageBody {
            content: prompt.into(),
            attachments: Vec::new(),
            requested_node_id: None,
        },
    };
    app.state_mut()
        .apply_failure(&failed_send.into(), &ApiError::local("Offline"));
    assert_eq!(app.state().field_text(&field), prompt);

    let mut unowned_state = live();
    unowned_state.features.settings.terminal_cards = vec![TerminalCard {
        id: "tc-unowned".into(),
        target: TerminalTarget::Local,
        machine_name: "This Mac".into(),
        reason: "Local shell".into(),
        state: TerminalCardStatus::Ended {
            reason: TerminalEndReason::Exited,
            exit_code: Some(0),
        },
        ..Default::default()
    }];
    let mut unowned_app = harness(unowned_state);
    run(
        &mut unowned_app,
        json!([
            { "op": "assert_node", "test_id": "terminal-card-ended:tc-unowned" },
            { "op": "assert_absent", "test_id": "card-follow-up" }
        ]),
    );
}

fn deck_of(cards: i64) -> AppState {
    let mut state = live();
    state.tasks = (0..cards)
        .map(|n| OrchTask {
            ticket_number: 400 + n,
            ..thread(
                &format!("otask_{n}"),
                "Choose a store",
                OrchTaskStatus::NeedsDecision,
            )
        })
        .collect();
    state.decisions = (0..cards)
        .map(|n| OrchDecision {
            id: format!("d{n}"),
            task_id: format!("otask_{n}"),
            kind: "decision".into(),
            title: "Which store?".into(),
            status: "pending".into(),
            created_at: format!("2026-12-26T09:{n:02}:00Z"),
            ..Default::default()
        })
        .collect();
    state
}

#[test]
fn the_card_tabs_get_a_scrollbar_only_when_they_overflow() {
    let strip = |app: &mut TestHarness<_>| {
        let frame = app.render_frame().unwrap();
        frame.interaction.scroll("deck-pills").unwrap().clone()
    };

    let mut few = harness(deck_of(2));
    few.set_viewport(Size::new(1280.0, 820.0));
    assert_eq!(strip(&mut few).thumb_h, None);
    shots(&mut few, "deck-tabs-fit");

    let mut many = harness(deck_of(14));
    many.set_viewport(Size::new(640.0, 820.0));
    let start = strip(&mut many);
    let thumb = start.thumb_h.expect("a scrollbar under the overflowing tabs");
    let tab = many.render_frame().unwrap().ui_tree.find_by_test_id("deck-tab-0").unwrap().bounds;
    assert!(thumb.y >= tab.bottom(), "{thumb:?} covers the labels {tab:?}");
    shots(&mut many, "deck-tabs-overflow");

    many.scroll("deck-pills", 0.0, 120.0).unwrap();
    let wheeled = strip(&mut many);
    assert!(wheeled.offset.x > 0.0);
    assert!(wheeled.thumb_h.unwrap().x > thumb.x);

    many.scroll("deck-pills", -60.0, 0.0).unwrap();
    let swiped = strip(&mut many);
    assert!(swiped.offset.x < wheeled.offset.x);

    let grab = swiped.thumb_h.unwrap().center();
    for event in [
        InputEvent::PointerMove(grab),
        InputEvent::PointerDown {
            point: grab,
            button: PointerButton::Primary,
            modifiers: Modifiers::default(),
        },
        InputEvent::PointerMove(Point::new(grab.x + 40.0, grab.y)),
        InputEvent::PointerUp {
            point: Point::new(grab.x + 40.0, grab.y),
            button: PointerButton::Primary,
        },
    ] {
        many.send(event).unwrap();
    }
    assert!(strip(&mut many).offset.x > swiped.offset.x);
}

#[test]
fn a_hovered_card_tab_closes_only_its_own_card() {
    let mut state = deck_of(3);
    state.apply_action(UiAction::SelectDeckIndex(2));
    let ids = |state: &AppState| -> Vec<String> {
        state.deck_cards().into_iter().map(|card| card.id).collect()
    };
    let before = ids(&state);
    let mut app = harness(state);
    app.set_viewport(Size::new(1280.0, 820.0));
    let width = |app: &mut TestHarness<_>| {
        let frame = app.render_frame().unwrap();
        frame.ui_tree.find_by_test_id("deck-tab-1").unwrap().bounds.width
    };
    let resting = width(&mut app);

    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "deck-tab-close-1" },
            { "op": "hover", "test_id": "deck-tab-1" },
            { "op": "assert_node", "test_id": "deck-tab-close-1", "label_contains": "Close" },
            { "op": "assert_absent", "test_id": "deck-tab-close-0" }
        ]),
    );
    assert_eq!(width(&mut app), resting);
    shots(&mut app, "deck-tab-close-hover");

    run(
        &mut app,
        json!([
            { "op": "hover", "test_id": "deck-tab-close-1" },
            { "op": "assert_node", "test_id": "deck-tab-close-1" },
            { "op": "click", "test_id": "deck-tab-close-1" }
        ]),
    );
    assert_eq!(ids(app.state()), [before[0].clone(), before[2].clone()]);
    assert_eq!(app.state().selected_deck_card().unwrap().id, before[2]);
}

#[test]
fn the_chat_tab_closes_and_an_access_request_tab_does_not() {
    let kinds = |state: &AppState| -> Vec<DeckCardKind> {
        state.deck_cards().into_iter().map(|card| card.kind).collect()
    };
    let mut state = live();
    state.features.chats.standalone_open = true;
    state.apply_server_event(ServerEvent::PermissionRequested(PermissionRequestEvent {
        id: "p1".into(),
        chat_id: "chat_main".into(),
        title: "Run the till tests".into(),
        ..Default::default()
    }));
    assert_eq!(kinds(&state), [DeckCardKind::Chat, DeckCardKind::Permission]);

    let mut app = harness(state);
    app.set_viewport(Size::new(1280.0, 820.0));
    run(
        &mut app,
        json!([
            { "op": "hover", "test_id": "deck-tab-1" },
            { "op": "assert_absent", "test_id": "deck-tab-close-1" },
            { "op": "hover", "test_id": "deck-tab-0" },
            { "op": "click", "test_id": "deck-tab-close-0" }
        ]),
    );
    assert_eq!(kinds(app.state()), [DeckCardKind::Permission]);
}

#[test]
fn a_proposed_thread_shows_what_it_starts_after_and_lets_the_blocker_go() {
    let mut state = live();
    state.tasks = vec![thread("otask_map", "Seed to map", OrchTaskStatus::Running)];
    let blocker = |id: &str, title: &str| ThreadProposalBlocker {
        id: id.into(),
        title: title.into(),
    };
    state.standalone_chats = vec![OrchStandaloneChat {
        id: "c1".into(),
        messages: vec![OrchStandaloneChatMessage {
            id: "m1".into(),
            chat_id: "c1".into(),
            role: "assistant".into(),
            content: "I can do that.".into(),
            thread_proposals: vec![OrchThreadProposal {
                id: "tp1".into(),
                chat_id: "c1".into(),
                message_id: "m1".into(),
                title: "Shut down omarchy".into(),
                prompt: "Shut the machine down".into(),
                blocked_by: vec![blocker("otask_map", "Seed to map"), blocker("AOES-9", "")],
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    }];
    state.features.chats.standalone_open = true;
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "blocker-otask_map", "label_contains": "Seed to map" },
            { "op": "assert_node", "test_id": "proposal-unblock-tp1-AOES-9" }
        ]),
    );
    shots(&mut app, "proposal-blocked");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "proposal-unblock-tp1-AOES-9" },
            { "op": "assert_absent", "test_id": "proposal-unblock-tp1-AOES-9" },
            { "op": "assert_node", "test_id": "blocker-otask_map" }
        ]),
    );
}

#[test]
fn a_thread_whose_blocker_can_no_longer_merge_returns_to_the_deck_until_dismissed() {
    let mut held = waiting(None);
    held.blocked_by = vec![OrchTaskBlocker {
        task_id: "otask_export".into(),
        title: "Price list export".into(),
        require_merge: true,
        ..Default::default()
    }];
    let mut state = live();
    state.tasks = vec![held.clone()];
    assert!(state.deck_cards().is_empty());

    held.blocked_by[0].ended = Some("cancelled".into());
    state.tasks = vec![held];
    assert_eq!(state.needs_attention_task_ids(), ["till"]);
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "blocker-otask_export", "label_contains": "Price list export" },
            { "op": "assert_node", "test_id": "blocked-start-anyway" }
        ]),
    );
    shots(&mut app, "blocker-cancelled");
    run(&mut app, json!([{ "op": "click", "test_id": "deck-dismiss" }]));
    assert!(app.state().deck_cards().is_empty());
    assert!(app.state().needs_attention_task_ids().is_empty());
}

fn sent_project(app: &mut TestHarness<impl ViewRenderer>) -> Vec<ProjectCommand> {
    app.take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(command) => match *command {
                ApiCommand::Project(command) => Some(command),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn repo_card(action: RepoCardAction) -> WorkspaceRepoCard {
    let choice = |project_id: &str, name: &str| RepoCardWorkspace {
        project_id: project_id.into(),
        name: name.into(),
    };
    WorkspaceRepoCard {
        id: "r1".into(),
        action,
        repo: "acme/till".into(),
        project_id: (action != RepoCardAction::Create).then(|| "p1".into()),
        workspace_name: "till".into(),
        choices: vec![choice("p1", "Orchard"), choice("p2", "Payments")],
        private: Some(true),
        clone_destination: (action != RepoCardAction::Remove).then(|| "~/coding/till".into()),
        ..Default::default()
    }
}

fn repo_card_arrives(state: &mut AppState, card: WorkspaceRepoCard) {
    state.apply_server_event(ServerEvent::OrchestratorEvent(
        OrchEvent::WorkspaceRepoCardUpdated {
            update: WorkspaceRepoCardUpdate {
                card_id: card.id.clone(),
                card: Some(Box::new(card)),
            },
        },
    ));
}

fn repo_card_app(card: WorkspaceRepoCard) -> TestHarness<impl ViewRenderer> {
    let mut state = live();
    repo_card_arrives(&mut state, card);
    state.take_effects();
    harness(state)
}

fn confirmed(project_id: Option<&str>, name: Option<&str>) -> ProjectCommand {
    ProjectCommand::ConfirmRepoCard {
        id: "r1".into(),
        body: RepoCardConfirmReq {
            project_id: project_id.map(Into::into),
            name: name.map(Into::into),
        },
    }
}

#[test]
fn a_repo_is_added_to_the_workspace_picked_on_the_card() {
    let mut app = repo_card_app(repo_card(RepoCardAction::Add));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "workspace-repo-repo", "label_contains": "acme/till" },
            { "op": "assert_node", "test_id": "workspace-repo-visibility", "label_contains": "private, verified" },
            { "op": "assert_node", "test_id": "workspace-repo-select", "label_contains": "Orchard" },
            { "op": "assert_node", "test_id": "workspace-repo-note", "label_contains": "Clone: on first use, into ~/coding/till" },
            { "op": "assert_node", "test_id": "workspace-repo-confirm", "label_contains": "Add repo" }
        ]),
    );
    shots(&mut app, "workspace-repo-add");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "workspace-repo-select" },
            { "op": "click", "test_id": "workspace-repo-choice-p2" },
            { "op": "assert_node", "test_id": "workspace-repo-select", "label_contains": "Payments" },
            { "op": "assert_absent", "test_id": "workspace-repo-choice-p2" }
        ]),
    );
    assert_eq!(sent_project(&mut app), []);
    run(&mut app, json!([{ "op": "click", "test_id": "workspace-repo-confirm" }]));
    assert_eq!(sent_project(&mut app), [confirmed(Some("p2"), None)]);
}

#[test]
fn a_workspace_is_created_under_the_edited_name_and_done_closes_the_card() {
    let mut app = repo_card_app(repo_card(RepoCardAction::Create));
    let field = "workspace-repo:r1:name";
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "workspace-repo-confirm", "label_contains": "Create workspace" },
            { "op": "assert_absent", "test_id": "workspace-repo-select" },
            { "op": "click", "test_id": field },
            { "op": "press_key", "key": "cmd+a" },
            { "op": "type_text", "text": "Payments desk" }
        ]),
    );
    shots(&mut app, "workspace-repo-create");
    run(&mut app, json!([{ "op": "click", "test_id": "workspace-repo-confirm" }]));
    let sent = confirmed(None, Some("Payments desk"));
    assert_eq!(sent_project(&mut app), std::slice::from_ref(&sent));

    let done = WorkspaceRepoCard {
        state: RepoCardStatus::Done,
        ..repo_card(RepoCardAction::Create)
    };
    app.state_mut().apply_response(
        &sent.into(),
        ApiResponse::Project(ProjectReply::ConfirmRepoCard(Box::new(done))),
    );
    assert_eq!(
        app.state_mut().take_effects(),
        [BackendEffect::Api(Box::new(ProjectCommand::List {}.into()))]
    );
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "workspace-repo-success", "label_contains": "Payments desk" },
            { "op": "assert_absent", "test_id": "workspace-repo-confirm" },
            { "op": "assert_absent", "test_id": "workspace-repo-cancel" }
        ]),
    );
    shots(&mut app, "workspace-repo-done");
    run(&mut app, json!([{ "op": "click", "test_id": "workspace-repo-done" }]));
    assert_eq!(
        sent_project(&mut app),
        [ProjectCommand::DismissRepoCard { id: "r1".into() }]
    );
}

#[test]
fn removing_says_what_stays_and_cancel_only_dismisses() {
    let mut app = repo_card_app(repo_card(RepoCardAction::Remove));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "workspace-repo-note", "label_contains": "local clone and its history stay" },
            { "op": "assert_node", "test_id": "workspace-repo-confirm", "label_contains": "Remove repo" }
        ]),
    );
    shots(&mut app, "workspace-repo-remove");
    run(&mut app, json!([{ "op": "click", "test_id": "workspace-repo-cancel" }]));
    assert_eq!(
        sent_project(&mut app),
        [ProjectCommand::DismissRepoCard { id: "r1".into() }]
    );
}

#[test]
fn a_refused_change_is_explained_on_the_card_and_an_incomplete_one_cannot_be_sent() {
    let refused = WorkspaceRepoCard {
        project_id: None,
        error: Some("acme/till is unknown or you do not have access to it.".into()),
        ..repo_card(RepoCardAction::Add)
    };
    let mut app = repo_card_app(refused);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "workspace-repo-error", "label_contains": "do not have access" },
            { "op": "assert_node", "test_id": "workspace-repo-select", "label_contains": "Choose a workspace" },
            { "op": "click", "test_id": "workspace-repo-confirm" }
        ]),
    );
    assert_eq!(sent_project(&mut app), []);
    shots(&mut app, "workspace-repo-error");
}

#[test]
fn a_repo_card_that_arrives_during_a_side_chat_is_reachable_from_its_tab() {
    let mut state = live();
    state.features.chats.standalone_open = true;
    repo_card_arrives(&mut state, repo_card(RepoCardAction::Add));
    let mut app = harness(state);
    app.set_viewport(Size::new(1280.0, 820.0));
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "workspace-repo-confirm" },
            { "op": "click", "test_id": "deck-tab-1" },
            { "op": "assert_node", "test_id": "workspace-repo-confirm" }
        ]),
    );
}

#[test]
fn a_kept_worktree_is_a_quiet_line_until_it_goes() {
    let mut state = live();
    state.tasks = vec![OrchTask {
        merged_at: Some("2026-12-30T10:00:00Z".into()),
        acknowledged_at: Some("2026-12-30T10:00:00Z".into()),
        worktree_path: Some("/worktrees/orchard/till".into()),
        latest_summary: "The till opens faster.".into(),
        ..thread("kept", "Faster till", OrchTaskStatus::Completed)
    }];
    state.apply_orch_event(
        serde_json::from_value(json!({
            "kind": "task_merge_completed",
            "task_id": "kept",
            "title": "Faster till",
            "merge": { "merged": true, "base_branch": "main", "worktree_kept": "a process is running in it" }
        }))
        .unwrap(),
    );
    state.thread_card_task_id = Some("kept".into());
    state.clamp_deck_selection();
    let mut app = harness(state);
    shots(&mut app, "worktree-kept");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "thread-worktree-kept", "label_contains": "Worktree kept after the merge: a process is running in it. Roger will try again." }]),
    );
    let removed = OrchTask {
        worktree_path: None,
        ..app.state().history_tasks[0].clone()
    };
    app.state_mut()
        .apply_orch_event(OrchEvent::TaskUpdated { task: removed });
    assert_eq!(app.state().thread_card_task_id.as_deref(), Some("kept"));
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "thread-worktree-kept" }]),
    );
}

fn machine(node_id: &str, name: &str, not_run: Option<&str>) -> MachineRunTarget {
    MachineRunTarget {
        node_id: node_id.into(),
        name: name.into(),
        ready: not_run.is_none(),
        not_run: not_run.map(Into::into),
        ..Default::default()
    }
}

fn machine_run(phase: MachineRunPhase, status: OrchTaskStatus) -> OrchTask {
    OrchTask {
        project_id: None,
        machine_run: Some(MachineRun {
            phase,
            prompt: "Close every thread in Roger that nobody has used for **30 days**.".into(),
            machines: vec![
                machine("local", "mini-hub", None),
                machine("w1", "Mac Studio", None),
                machine("w2", "Linux Builder", None),
                machine("w3", "Old laptop", Some("Offline")),
            ],
        }),
        ..thread("run", "Clear unused threads", status)
    }
}

fn machine_thread(id: &str, status: OrchTaskStatus) -> OrchTask {
    OrchTask {
        project_id: None,
        parent_task_id: Some("run".into()),
        ..thread(id, &format!("Clear unused threads · {id}"), status)
    }
}

fn started_run() -> AppState {
    let mut state = live();
    let mut parent = machine_run(MachineRunPhase::Started, OrchTaskStatus::Paused);
    parent.unfinished_subthreads = 1;
    let machines = &mut parent.machine_run.as_mut().unwrap().machines;
    for (target, id) in machines.iter_mut().zip(["t0", "t1", "t2"]) {
        target.task_id = Some(id.into());
    }
    state.tasks = vec![
        parent,
        OrchTask {
            latest_summary: "Closed 4 threads.".into(),
            ..machine_thread("t0", OrchTaskStatus::Completed)
        },
        OrchTask {
            error: Some("The disk is full".into()),
            ..machine_thread("t1", OrchTaskStatus::Failed)
        },
        machine_thread("t2", OrchTaskStatus::Running),
        thread("review", "Tidy the README", OrchTaskStatus::ReadyToShip),
    ];
    state
}

fn sent_tasks(app: &mut TestHarness<impl ViewRenderer>) -> Vec<TaskCommand> {
    app.take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(command) => match *command {
                ApiCommand::Task(command) => Some(command),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

#[test]
fn only_the_ticked_machines_are_asked_to_run() {
    let mut state = live();
    state.tasks = vec![machine_run(MachineRunPhase::Confirming, OrchTaskStatus::NeedsDecision)];
    assert_eq!(state.deck_cards()[0].kind, DeckCardKind::MachineRun);
    let mut app = harness(state);
    sent_tasks(&mut app);
    shots(&mut app, "machine-run-confirming");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "machine-run-pick-w3", "label_contains": "Offline" },
            { "op": "assert_node", "test_id": "machine-run-start", "label_contains": "Run on 3 machines" },
            { "op": "click", "test_id": "machine-run-pick-w3" },
            { "op": "click", "test_id": "machine-run-pick-w1" },
            { "op": "assert_node", "test_id": "machine-run-start", "label_contains": "Run on 2 machines" },
            { "op": "click", "test_id": "machine-run-start" }
        ]),
    );
    assert_eq!(
        sent_tasks(&mut app),
        [TaskCommand::StartMachineRun {
            task_id: "run".into(),
            body: StartMachineRunBody {
                node_ids: vec!["local".into(), "w2".into()],
            },
        }]
    );
}

#[test]
fn cancelling_before_the_run_deletes_the_card() {
    let mut state = live();
    state.tasks = vec![machine_run(MachineRunPhase::Confirming, OrchTaskStatus::NeedsDecision)];
    let mut app = harness(state);
    sent_tasks(&mut app);
    run(&mut app, json!([{ "op": "click", "test_id": "machine-run-cancel" }]));
    assert_eq!(
        sent_tasks(&mut app),
        [TaskCommand::Delete { task_id: "run".into() }]
    );
}

#[test]
fn a_run_under_way_waits_behind_other_cards_and_shows_each_machine() {
    let state = started_run();
    let kinds: Vec<DeckCardKind> = state.deck_cards().iter().map(|card| card.kind).collect();
    assert_eq!(kinds, [DeckCardKind::Review, DeckCardKind::MachineRun]);
    let mut app = harness(state);
    run(&mut app, json!([{ "op": "assert_absent", "test_id": "task-show-run" }]));
    app.state_mut().apply_action(UiAction::SelectDeckIndex(1));
    sent_tasks(&mut app);
    shots(&mut app, "machine-run-started");
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "machine-run-progress", "label_contains": "2 of 3 done" },
            { "op": "assert_node", "test_id": "machine-run-row-local", "label_contains": "Done. Closed 4 threads." },
            { "op": "assert_node", "test_id": "machine-run-row-w1", "label_contains": "Failed. The disk is full" },
            { "op": "assert_node", "test_id": "machine-run-row-w2", "label_contains": "Working" },
            { "op": "assert_node", "test_id": "machine-run-row-w3", "label_contains": "Not run. Offline" },
            { "op": "assert_absent", "test_id": "machine-run-again-w3" },
            { "op": "assert_absent", "test_id": "machine-run-again-local" },
            { "op": "click", "test_id": "machine-run-again-w1" }
        ]),
    );
    assert_eq!(
        sent_tasks(&mut app),
        [TaskCommand::RunOnMachine {
            task_id: "run".into(),
            node_id: "w1".into(),
        }]
    );
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "machine-run-close" },
            { "op": "assert_node", "test_id": "machine-run-close-anyway", "label_contains": "Stop and close" }
        ]),
    );
    assert_eq!(sent_tasks(&mut app), []);
    shots(&mut app, "machine-run-closing");
    run(&mut app, json!([{ "op": "click", "test_id": "machine-run-close-anyway" }]));
    assert_eq!(
        sent_tasks(&mut app),
        [TaskCommand::Accept { task_id: "run".into(), body: None }]
    );
}

#[test]
fn a_finished_run_offers_the_machine_that_came_back() {
    let mut state = started_run();
    state.tasks[3].status = OrchTaskStatus::Completed;
    state.tasks[0].status = OrchTaskStatus::Completed;
    let machines = &mut state.tasks[0].machine_run.as_mut().unwrap().machines;
    machines[3] = MachineRunTarget {
        ready: true,
        ..machine("w3", "Old laptop", Some("Not run"))
    };
    let kinds: Vec<DeckCardKind> = state.deck_cards().iter().map(|card| card.kind).collect();
    assert_eq!(
        kinds.iter().filter(|kind| **kind == DeckCardKind::MachineRun).count(),
        1
    );
    assert!(!kinds.contains(&DeckCardKind::Audit));
    let at = kinds.iter().position(|kind| *kind == DeckCardKind::MachineRun).unwrap();
    let mut app = harness(state);
    app.state_mut().apply_action(UiAction::SelectDeckIndex(at));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "machine-run-again-w3", "label_contains": "Run now" }
        ]),
    );
    shots(&mut app, "machine-run-done");
}
