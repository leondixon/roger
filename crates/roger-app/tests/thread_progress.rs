#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    CanvasMode, FrameOutput, ResolvedTokens, Size, TextMeasurer, UiAction, ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::{
    OrchEvent, OrchTask, OrchTaskMessage, OrchTaskStatus, OrchTaskStep, Project, StepState,
    ToolCallRecord,
};
use roger_state::{AppState, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::{FnViewRenderer, TestHarness};
use roger_tokens::TokenStore;
use serde_json::{json, Value};

type Render = fn(
    &AppState,
    &ResolvedTokens,
    Size,
    ViewMode,
    f32,
    &Interaction,
    &dyn TextMeasurer,
) -> anyhow::Result<FrameOutput>;
type App = TestHarness<FnViewRenderer<Render>>;

fn harness(state: AppState) -> App {
    let render: Render = |state, tokens, viewport, mode, time, ui, fonts| {
        Ok(roger_views::render_view_with(
            state, tokens, viewport, mode, time, ui, 1, fonts,
        ))
    };
    TestHarness::new(state, TokenStore::embedded(), FnViewRenderer(render)).unwrap()
}

fn step(id: &str, state: StepState) -> OrchTaskStep {
    OrchTaskStep {
        id: id.into(),
        label: format!("Step {id}"),
        state,
        anchor_message_id: Some(format!("m-{id}")),
        ..Default::default()
    }
}

fn seven(done: usize) -> Vec<OrchTaskStep> {
    (0..7)
        .map(|i| {
            let state = match i.cmp(&done) {
                std::cmp::Ordering::Less => StepState::Completed,
                std::cmp::Ordering::Equal => StepState::InProgress,
                std::cmp::Ordering::Greater => StepState::Pending,
            };
            step(&format!("s{i}"), state)
        })
        .collect()
}

fn task(status: OrchTaskStatus, steps: Vec<OrchTaskStep>) -> OrchTask {
    OrchTask {
        id: "t1".into(),
        ticket_number: 7,
        title: "Count the till".into(),
        goal: "Make the till add up.".into(),
        project_id: Some("p1".into()),
        status,
        base_branch: Some("main".into()),
        steps,
        ..Default::default()
    }
}

fn message(id: &str) -> OrchTaskMessage {
    OrchTaskMessage {
        id: id.into(),
        task_id: "t1".into(),
        role: "assistant".into(),
        content: format!("Notes for {id}"),
        created_at: "2026-12-25T13:30:00Z".into(),
        ..Default::default()
    }
}

fn opened(task: OrchTask) -> App {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.projects = vec![Project {
        id: "p1".into(),
        name: "Orchard".into(),
        ticket_prefix: "ORC".into(),
        ..Default::default()
    }];
    state.tasks = vec![task];
    state.task_messages.insert(
        "t1".into(),
        ["m-s0", "m-s1", "m-s2", "m-s3"].map(message).to_vec(),
    );
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    state.apply_action(UiAction::OpenThreadCard("t1".into()));
    state.take_effects();
    harness(state)
}

fn run(app: &mut App, steps: Value) {
    app.run_script_json(&steps.to_string()).unwrap();
}

fn label_of(app: &mut App, test_id: &str) -> Option<String> {
    let tree = app.render_frame().unwrap().ui_tree;
    tree.find_by_test_id(test_id).map(|node| node.label.clone())
}

#[test]
fn a_working_thread_lists_its_steps_with_a_count() {
    let mut app = opened(task(OrchTaskStatus::Running, seven(3)));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "card-progress" },
            { "op": "assert_node", "test_id": "card-progress-step-s0", "label_contains": "completed" },
            { "op": "assert_node", "test_id": "card-progress-step-s3", "label_contains": "in progress" },
            { "op": "assert_node", "test_id": "card-progress-step-s6", "label_contains": "pending" },
            { "op": "assert_node", "test_id": "task-progress-t1", "label_contains": "3/7" }
        ]),
    );
    assert_eq!(
        label_of(&mut app, "card-progress").as_deref(),
        Some("Progress, 3 of 7")
    );
    if let Ok(folder) = std::env::var("ROGER_SHOTS") {
        run(
            &mut app,
            json!([{ "op": "shot", "path": format!("{folder}/progress-desktop.png") }]),
        );
    }
}

#[test]
fn a_task_steps_event_updates_the_list_live() {
    let mut app = opened(task(OrchTaskStatus::Running, seven(3)));
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "card-progress-step-s3", "label_contains": "in progress" }]),
    );
    app.state_mut().apply_orch_event(OrchEvent::TaskSteps {
        task_id: "t1".into(),
        steps: seven(5),
    });
    assert_eq!(
        label_of(&mut app, "card-progress").as_deref(),
        Some("Progress, 5 of 7")
    );
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "card-progress-step-s3", "label_contains": "completed" },
            { "op": "assert_node", "test_id": "card-progress-step-s5", "label_contains": "in progress" },
            { "op": "assert_node", "test_id": "task-progress-t1", "label_contains": "5/7" }
        ]),
    );
}

#[test]
fn clicking_a_step_opens_the_log_at_its_message() {
    let mut app = opened(task(OrchTaskStatus::Running, seven(3)));
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "card-progress-step-s2" }]),
    );
    assert!(app.state().steps_shown("t1"));
    assert_eq!(app.state().focused_step_message("t1"), Some("m-s2"));
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "card-message-m-s2", "selected": true }]),
    );
}

#[test]
fn a_step_without_an_anchor_just_opens_the_log() {
    let mut steps = seven(3);
    steps[1].anchor_message_id = None;
    let mut app = opened(task(OrchTaskStatus::Running, steps));
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "card-progress-step-s1" }]),
    );
    assert!(app.state().steps_shown("t1"));
    assert_eq!(app.state().focused_step_message("t1"), None);
}

#[test]
fn a_long_list_shows_a_window_until_all_are_shown() {
    let steps: Vec<OrchTaskStep> = (0..12)
        .map(|i| {
            let state = if i < 6 {
                StepState::Completed
            } else if i == 6 {
                StepState::InProgress
            } else {
                StepState::Pending
            };
            step(&format!("s{i}"), state)
        })
        .collect();
    let mut app = opened(task(OrchTaskStatus::Running, steps));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "card-progress-step-s6" },
            { "op": "assert_node", "test_id": "card-progress-step-s4" },
            { "op": "assert_node", "test_id": "card-progress-step-s8" },
            { "op": "assert_absent", "test_id": "card-progress-step-s0" },
            { "op": "assert_absent", "test_id": "card-progress-step-s11" },
            { "op": "assert_node", "test_id": "card-progress-show-all", "label_contains": "Show all 12" },
            { "op": "click", "test_id": "card-progress-show-all" },
            { "op": "assert_node", "test_id": "card-progress-step-s0" },
            { "op": "assert_node", "test_id": "card-progress-step-s11" }
        ]),
    );
}

#[test]
fn a_finished_thread_keeps_its_steps_folded_until_asked() {
    let steps = (0..7)
        .map(|i| step(&format!("s{i}"), StepState::Completed))
        .collect();
    let mut app = opened(task(OrchTaskStatus::Completed, steps));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "card-progress-toggle", "label_contains": "Progress · 7 of 7" },
            { "op": "assert_absent", "test_id": "card-progress-step-s0" },
            { "op": "click", "test_id": "card-progress-toggle" },
            { "op": "assert_node", "test_id": "card-progress-step-s0" },
            { "op": "assert_node", "test_id": "card-progress-step-s6" }
        ]),
    );
}

#[test]
fn a_thread_without_steps_shows_no_progress() {
    let mut app = opened(task(OrchTaskStatus::Running, Vec::new()));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "thread-card" },
            { "op": "assert_absent", "test_id": "card-progress" },
            { "op": "assert_absent", "test_id": "task-progress-t1" }
        ]),
    );
}

#[test]
fn the_phone_folds_steps_into_one_line_until_tapped() {
    let mut app = opened(task(OrchTaskStatus::Running, seven(3)));
    app.set_viewport(Size::new(390.0, 844.0));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "card-progress-toggle", "label_contains": "3 of 7 · Step s3" },
            { "op": "assert_absent", "test_id": "card-progress-step-s0" },
            { "op": "click", "test_id": "card-progress-toggle" },
            { "op": "assert_node", "test_id": "card-progress-step-s0" },
            { "op": "assert_node", "test_id": "card-progress-step-s6" }
        ]),
    );
    if let Ok(folder) = std::env::var("ROGER_SHOTS") {
        run(
            &mut app,
            json!([{ "op": "shot", "path": format!("{folder}/progress-compact.png") }]),
        );
    }
}

fn push_tool_call(app: &mut App, activity: &str, call: ToolCallRecord) {
    app.state_mut().apply_orch_event(OrchEvent::TaskProgress {
        task_id: "t1".into(),
        activity: activity.into(),
        tool_call: Some(call),
        delta_preview: None,
    });
}

#[test]
fn a_running_thread_without_plan_steps_derives_high_level_breakdown_and_opens_formatted_log() {
    let mut app = opened(task(OrchTaskStatus::Running, Vec::new()));

    push_tool_call(
        &mut app,
        "Reading tool_activity.rs…",
        ToolCallRecord {
            id: "c1".into(),
            title: "read_file".into(),
            kind: "read".into(),
            status: "in_progress".into(),
            input: Some(json!({ "Path": "crates/roger-protocol/src/tool_activity.rs" })),
            ..Default::default()
        },
    );
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "card-progress" }]),
    );

    push_tool_call(
        &mut app,
        "Working…",
        ToolCallRecord {
            id: "c1".into(),
            title: "Tool call".into(),
            kind: String::new(),
            status: "completed".into(),
            ..Default::default()
        },
    );
    push_tool_call(
        &mut app,
        "Searching codebase…",
        ToolCallRecord {
            id: "c2".into(),
            title: "grep".into(),
            kind: "search".into(),
            status: "completed".into(),
            input: Some(json!({ "pattern": "Running command" })),
            ..Default::default()
        },
    );
    push_tool_call(
        &mut app,
        "Editing progress.rs…",
        ToolCallRecord {
            id: "c3".into(),
            title: "edit_file".into(),
            kind: "edit".into(),
            status: "completed".into(),
            input: Some(json!({ "Path": "crates/roger-views/src/features/cards/progress.rs" })),
            ..Default::default()
        },
    );
    push_tool_call(
        &mut app,
        "Editing steps.rs…",
        ToolCallRecord {
            id: "c4".into(),
            title: "edit_file".into(),
            kind: "edit".into(),
            status: "completed".into(),
            input: Some(json!({ "Path": "crates/roger-views/src/features/cards/steps.rs" })),
            ..Default::default()
        },
    );
    push_tool_call(
        &mut app,
        "Running tests (roger-app)…",
        ToolCallRecord {
            id: "c5".into(),
            title: "run_command".into(),
            kind: "execute".into(),
            status: "in_progress".into(),
            input: Some(json!({ "CommandLine": "cargo nextest run -p roger-app" })),
            ..Default::default()
        },
    );

    push_tool_call(
        &mut app,
        "Fetching git updates…",
        ToolCallRecord {
            id: "noise-git".into(),
            title: "git fetch origin".into(),
            kind: "execute".into(),
            status: "completed".into(),
            ..Default::default()
        },
    );
    push_tool_call(
        &mut app,
        "Running sed…",
        ToolCallRecord {
            id: "noise-sed".into(),
            title: "sed 's/a/b/'".into(),
            kind: "execute".into(),
            status: "completed".into(),
            ..Default::default()
        },
    );
    push_tool_call(
        &mut app,
        "Running command…",
        ToolCallRecord {
            id: "noise-cmd".into(),
            title: "Terminal".into(),
            kind: "execute".into(),
            status: "completed".into(),
            input: Some(json!({})),
            ..Default::default()
        },
    );
    push_tool_call(
        &mut app,
        "Reading tool_activity.rs…",
        ToolCallRecord {
            id: "c1-dup".into(),
            title: "read_file".into(),
            kind: "read".into(),
            status: "completed".into(),
            input: Some(json!({ "Path": "crates/roger-protocol/src/tool_activity.rs" })),
            ..Default::default()
        },
    );

    assert_eq!(
        label_of(&mut app, "card-progress").as_deref(),
        Some("Progress, 4 of 5")
    );
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "card-progress-step-live-1", "label_contains": "Reading tool_activity.rs, completed" },
            { "op": "assert_node", "test_id": "card-progress-step-live-2", "label_contains": "Searching for “Running command”, completed" },
            { "op": "assert_node", "test_id": "card-progress-step-live-3", "label_contains": "Editing progress.rs, completed" },
            { "op": "assert_node", "test_id": "card-progress-step-live-4", "label_contains": "Editing steps.rs, completed" },
            { "op": "assert_node", "test_id": "card-progress-step-live-5", "label_contains": "Running tests (roger-app), in progress" },
            { "op": "assert_absent", "test_id": "card-progress-step-live-6" }
        ]),
    );

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "card-progress-step-live-2" },
            { "op": "assert_node", "test_id": "card-live-steps" }
        ]),
    );
    assert!(app.state().steps_shown("t1"));
    assert_eq!(app.state().focused_step_message("t1"), None);

    let tree = app.render_frame().unwrap().ui_tree;
    let labels: Vec<&str> = tree.nodes.iter().map(|n| n.label.as_str()).collect();
    assert!(
        labels.contains(&"Reading tool_activity.rs…"),
        "expected preserved formatted read label in steps drawer, got: {labels:?}"
    );
    assert!(
        labels.contains(&"Running tests (roger-app)…"),
        "expected formatted command label in steps drawer, got: {labels:?}"
    );
    assert!(
        !labels.contains(&"Tool call"),
        "raw 'Tool call' label must not appear in steps drawer"
    );

    app.state_mut().apply_orch_event(OrchEvent::TaskSteps {
        task_id: "t1".into(),
        steps: seven(2),
    });
    assert_eq!(
        label_of(&mut app, "card-progress").as_deref(),
        Some("Progress, 2 of 7")
    );
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "card-progress-step-s0", "label_contains": "completed" },
            { "op": "assert_node", "test_id": "card-progress-step-s2", "label_contains": "in progress" },
            { "op": "assert_absent", "test_id": "card-progress-step-live-1" }
        ]),
    );
}

#[test]
fn noise_only_tool_calls_hide_progress_and_structured_plan_tool_calls_take_priority() {
    let mut app = opened(task(OrchTaskStatus::Running, Vec::new()));

    push_tool_call(
        &mut app,
        "Fetching git updates…",
        ToolCallRecord {
            id: "n1".into(),
            title: "git fetch origin".into(),
            kind: "execute".into(),
            status: "completed".into(),
            ..Default::default()
        },
    );
    push_tool_call(
        &mut app,
        "Running sed…",
        ToolCallRecord {
            id: "n2".into(),
            title: "sed 's/foo/bar/'".into(),
            kind: "execute".into(),
            status: "completed".into(),
            ..Default::default()
        },
    );
    push_tool_call(
        &mut app,
        "Running command…",
        ToolCallRecord {
            id: "n3".into(),
            title: "Terminal".into(),
            kind: "execute".into(),
            status: "completed".into(),
            input: Some(json!({})),
            ..Default::default()
        },
    );
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "card-progress" }]),
    );

    push_tool_call(
        &mut app,
        "Updating plan…",
        ToolCallRecord {
            id: "p1".into(),
            title: "update_steps".into(),
            kind: "other".into(),
            status: "completed".into(),
            input: Some(json!({
                "steps": [
                    { "title": "Inspect progress checklist", "status": "done" },
                    { "title": "Verify intent labels", "status": "in_progress" }
                ]
            })),
            ..Default::default()
        },
    );
    assert_eq!(
        label_of(&mut app, "card-progress").as_deref(),
        Some("Progress, 1 of 2")
    );
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "card-progress-step-plan-1", "label_contains": "Inspect progress checklist, completed" },
            { "op": "assert_node", "test_id": "card-progress-step-plan-2", "label_contains": "Verify intent labels, in progress" }
        ]),
    );
}
