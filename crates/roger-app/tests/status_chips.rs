#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{CanvasMode, PaintCommand, ResolvedTokens, Size, TextMeasurer, UiAction, ViewMode};
use roger_kit::Interaction;
use roger_protocol::*;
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

fn planning() -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.projects = vec![Project {
        id: "p1".into(),
        name: "Orchard".into(),
        ticket_prefix: "ORC".into(),
        ..Default::default()
    }];
    state.tasks = vec![
        OrchTask {
            id: "otask_1".into(),
            ticket_number: 3,
            title: "Round till totals".into(),
            status: OrchTaskStatus::NeedsDecision,
            project_id: Some("p1".into()),
            work_stage: "plan".into(),
            work_key: Some("ENG-10".into()),
            ..Default::default()
        },
        OrchTask {
            id: "otask_2".into(),
            title: "Price the basket".into(),
            status: OrchTaskStatus::Running,
            project_id: Some("p1".into()),
            ..Default::default()
        },
    ];
    state.decisions = vec![OrchDecision {
        id: "odec_1".into(),
        task_id: "otask_1".into(),
        kind: "plan".into(),
        title: "Round till totals".into(),
        summary: "Follows [the basket work](status:otask_2).".into(),
        status: "pending".into(),
        ..Default::default()
    }];
    state.features.linear.statuses.apply_answer(
        &["ENG-9".to_string()],
        vec![StatusRefItem {
            reference: "ENG-9".into(),
            found: StatusRefFound::Live,
            label: "In Progress".into(),
            issue: Some(LinearIssue {
                id: "i9".into(),
                identifier: "ENG-9".into(),
                title: "Weigh the coins".into(),
                url: "https://linear.app/orchard/issue/ENG-9".into(),
                status_type: Some("started".into()),
                ..Default::default()
            }),
            ..Default::default()
        }],
        0,
    );
    state.linear_issues = vec![LinearAssignedIssue {
        id: "i10".into(),
        identifier: "ENG-10".into(),
        relations: vec![LinearIssueRelation {
            id: "r1".into(),
            relation_type: "blocks".into(),
            inverse: true,
            issue_identifier: "ENG-9".into(),
            issue_state_type: "started".into(),
            ..Default::default()
        }],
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

fn shot(app: &mut TestHarness<impl ViewRenderer>, name: &str) {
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

#[test]
fn a_card_shows_what_blocks_its_ticket_and_previews_it_on_hover() {
    let mut app = harness(planning());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "linear-relations" },
            { "op": "assert_node", "test_id": "relation-ENG-9", "label_contains": "status: In progress" },
            { "op": "hover", "test_id": "relation-ENG-9" },
            { "op": "wait", "seconds": 0.5 },
            { "op": "assert_node", "test_id": "relation-ENG-9-preview", "label_contains": "Weigh the coins" }
        ]),
    );
    shot(&mut app, "relations-preview");
}

#[test]
fn a_thread_named_in_a_plan_reads_as_a_chip_with_its_title_and_status() {
    let mut app = harness(planning());
    let tree = app
        .run_script_json(r#"[{ "op": "dump_tree" }]"#)
        .unwrap()
        .final_tree;
    shot(&mut app, "inline-chip");
    assert!(tree.contains("Price the basket, status: "), "{tree}");
}

#[test]
fn a_thread_named_in_a_result_reads_as_the_same_chip_on_the_review_card() {
    let mut state = planning();
    state.decisions = Vec::new();
    state.tasks[0].status = OrchTaskStatus::Completed;
    state.tasks[0].latest_summary = "Follows [the basket work](status:otask_2).".into();
    state.artifacts.push(OrchArtifact {
        id: "tests".into(),
        task_id: state.tasks[0].id.clone(),
        kind: "test_results".into(),
        ..Default::default()
    });
    let mut app = harness(state);
    let tree = app
        .run_script_json(r#"[{ "op": "dump_tree" }]"#)
        .unwrap()
        .final_tree;
    shot(&mut app, "review-chip");
    assert!(tree.contains("Price the basket, status: "), "{tree}");
}

#[test]
fn a_thread_chip_inside_text_previews_on_hover() {
    let mut app = harness(planning());
    run(
        &mut app,
        json!([{ "op": "scroll", "test_id": "plan-approve-body", "dy": 60.0 }]),
    );
    let frame = app.render_frame().unwrap();
    let chip = frame
        .hit_regions
        .iter()
        .filter_map(|region| region.test_id.clone())
        .find(|id| id.starts_with("inline-ref:otask_2#"))
        .unwrap();
    let preview = format!("{chip}-preview");
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": preview },
            { "op": "hover", "test_id": chip },
            { "op": "wait", "seconds": 0.5 },
            { "op": "assert_node", "test_id": preview, "label_contains": "Price the basket" }
        ]),
    );
    shot(&mut app, "inline-preview");
}

#[test]
fn a_question_and_its_options_show_references_as_chips() {
    let mut state = planning();
    state.decisions[0].kind = "decision".into();
    state.decisions[0].question = "Wait for [the basket work](status:otask_2)?".into();
    state.decisions[0].options = vec![OrchDecisionOption {
        id: "wait".into(),
        label: "Wait on [ENG-9](status:ENG-9)".into(),
        ..Default::default()
    }];
    let mut app = harness(state);
    let frame = app.render_frame().unwrap();
    let spans: Vec<(String, String)> = frame
        .paint_list
        .commands
        .iter()
        .filter_map(|command| match command {
            PaintCommand::RichText { text, .. } => Some(text),
            _ => None,
        })
        .flat_map(|text| &text.spans)
        .filter_map(|span| {
            let pill = span.pill.as_ref()?;
            Some((span.text.clone(), pill.suffix.clone()))
        })
        .collect();
    assert!(
        spans.contains(&("Price the basket".into(), "Building".into())),
        "{spans:?}"
    );
    assert!(
        spans.contains(&("ENG-9".into(), "In progress".into())),
        "{spans:?}"
    );
    let ids: Vec<&str> = frame
        .hit_regions
        .iter()
        .filter_map(|region| region.test_id.as_deref())
        .collect();
    assert!(ids.iter().any(|id| id.starts_with("inline-ref:otask_2#")));
    assert!(!ids.iter().any(|id| id.starts_with("inline-ref:ENG-9#")));
    let tree = app
        .run_script_json(r#"[{ "op": "dump_tree" }]"#)
        .unwrap()
        .final_tree;
    assert!(!format!("{tree:?}").contains("](status:"));
    shot(&mut app, "option-chips");
}

#[test]
fn clicking_a_thread_status_link_opens_its_card_instead_of_inspector() {
    let mut state = planning();
    state.failed_tasks.push(OrchTask {
        id: "otask_3".into(),
        title: "Reconcile till drawer".into(),
        status: OrchTaskStatus::Failed,
        project_id: Some("p1".into()),
        error: Some("Drawer count did not match.".into()),
        ..Default::default()
    });
    state.decisions[0].summary =
        "Follows [the basket work](status:otask_2) and [drawer fix](status:otask_3).".into();
    let mut app = harness(state);
    run(
        &mut app,
        json!([{ "op": "scroll", "test_id": "plan-approve-body", "dy": 60.0 }]),
    );
    let frame = app.render_frame().unwrap();
    let running_chip = frame
        .hit_regions
        .iter()
        .filter_map(|region| region.test_id.clone())
        .find(|id| id.starts_with("inline-ref:otask_2#"))
        .unwrap();
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": running_chip },
            { "op": "assert_absent", "test_id": "thread-card" },
            { "op": "assert_node", "test_id": "inspector-close" }
        ]),
    );
    assert_eq!(app.state().inspector_task_id.as_deref(), Some("otask_2"));
    assert_eq!(app.state().thread_card_task_id, None);
    assert!(
        !app.state()
            .deck_cards()
            .iter()
            .any(|card| card.task_id == "otask_2")
    );

    app.state_mut()
        .apply_action(UiAction::OpenThreadCard("otask_3".into()));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "failed-card" },
            { "op": "assert_node", "test_id": "failed-open-activity" }
        ]),
    );
    assert_eq!(app.state().canvas_mode, CanvasMode::Cards);
    assert_eq!(app.state().inspector_task_id, None);
    assert_eq!(app.state().selected_task_id.as_deref(), Some("otask_3"));
}
