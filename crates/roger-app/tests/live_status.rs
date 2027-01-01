#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    CanvasMode, DockAction, FrameOutput, InspectorTab, ResolvedTokens, ShellAction, Size, TextMeasurer,
    UiAction, ViewMode,
};
use roger_kit::Interaction;
use roger_protocol::{
    ApiCommand, LoopMode, LoopPhase, MergeCheck, OrchEvent, OrchLoopConfig, OrchLoopState,
    OrchQueuedMessage, OrchTask, OrchTaskStatus, Project, TaskCommand, ToolCallRecord,
};
use roger_state::features::composer::composer_field;
use roger_state::{ApiError, AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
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

fn working() -> OrchTask {
    OrchTask {
        id: "t1".into(),
        ticket_number: 7,
        title: "Count the till".into(),
        goal: "Make the till add up.".into(),
        project_id: Some("p1".into()),
        status: OrchTaskStatus::Running,
        base_branch: Some("main".into()),
        ..Default::default()
    }
}

fn live(task: OrchTask) -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.projects = vec![Project {
        id: "p1".into(),
        name: "Orchard".into(),
        ticket_prefix: "ORC".into(),
        ..Default::default()
    }];
    state.tasks = vec![task];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    state
}

fn opened(task: OrchTask) -> App {
    let mut state = live(task);
    state.apply_action(UiAction::OpenThreadCard("t1".into()));
    state.take_effects();
    harness(state)
}

fn run(app: &mut App, steps: Value) {
    app.run_script_json(&steps.to_string()).unwrap();
}

fn click(app: &mut App, test_id: &str) {
    run(app, json!([{ "op": "click", "test_id": test_id }]));
}

fn status_line(app: &mut App) -> Option<String> {
    let tree = app.render_frame().unwrap().ui_tree;
    tree.find_by_test_id("card-live-status")
        .map(|node| node.label.clone())
}

fn asked(app: &mut App) -> Vec<TaskCommand> {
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

fn progress(app: &mut App, activity: &str, call: Option<ToolCallRecord>) {
    app.state_mut().apply_orch_event(OrchEvent::TaskProgress {
        task_id: "t1".into(),
        activity: activity.into(),
        tool_call: call,
        delta_preview: None,
    });
}

fn updated(app: &mut App, task: OrchTask) {
    app.state_mut()
        .apply_orch_event(OrchEvent::TaskUpdated { task });
}

fn shot(app: &mut App, name: &str) {
    if let Ok(folder) = std::env::var("ROGER_SHOTS") {
        run(app, json!([{ "op": "shot", "path": format!("{folder}/{name}.png") }]));
    }
}

#[test]
fn the_card_follows_a_thread_from_work_to_merge() {
    let mut app = opened(working());
    assert_eq!(status_line(&mut app).as_deref(), Some("Working…"));

    progress(&mut app, "Running command…", None);
    assert_eq!(status_line(&mut app).as_deref(), Some("Running command…"));
    progress(&mut app, "Building project…", None);
    assert_eq!(status_line(&mut app).as_deref(), Some("Building project…"));
    shot(&mut app, "card-working");

    let mut merging = OrchTask {
        status: OrchTaskStatus::Shipping,
        merge_queued: true,
        merge_check: Some(MergeCheck {
            crates: vec!["till".into(); 22],
            ..Default::default()
        }),
        ..working()
    };
    updated(&mut app, merging.clone());
    assert_eq!(
        status_line(&mut app).as_deref(),
        Some("Testing 22 crates before merging into main"),
        "the last tool label must not hide the merge test"
    );
    merging.current_activity = Some("Waiting for a worker to test".into());
    updated(&mut app, merging.clone());
    assert_eq!(
        status_line(&mut app).as_deref(),
        Some("Waiting for a worker to test")
    );
    merging.merge_in_progress = true;
    updated(&mut app, merging.clone());
    assert_eq!(status_line(&mut app).as_deref(), Some("Merging into main…"));

    updated(
        &mut app,
        OrchTask {
            status: OrchTaskStatus::Completed,
            merged_at: Some("2026-12-30T10:00:00Z".into()),
            ..working()
        },
    );
    assert_eq!(status_line(&mut app), None);
}

#[test]
fn a_silent_call_shows_how_long_it_has_been_quiet() {
    let mut app = opened(working());
    app.state_mut().tick(1_000);
    progress(&mut app, "Running tests…", None);
    app.state_mut().tick(5_000);
    assert_eq!(status_line(&mut app).as_deref(), Some("Running tests…"));

    assert!(app.state_mut().tick(126_000), "the new age must be redrawn");
    assert_eq!(
        status_line(&mut app).as_deref(),
        Some("Running tests… · 2m 5s since last update")
    );
    shot(&mut app, "card-quiet");

    progress(&mut app, "Reading till.rs…", None);
    assert_eq!(status_line(&mut app).as_deref(), Some("Reading till.rs…"));
}

#[test]
fn a_queued_thread_says_why_it_waits() {
    let mut app = opened(OrchTask {
        status: OrchTaskStatus::Queued,
        queue_reason: Some("Waiting for a free slot on this Mac".into()),
        ..working()
    });
    assert_eq!(
        status_line(&mut app).as_deref(),
        Some("Waiting for a free slot on this Mac")
    );
}

#[test]
fn steps_load_when_opened_and_show_live_and_recorded_work() {
    let mut app = opened(working());
    let call = ToolCallRecord {
        id: "call-live".into(),
        title: "cargo build".into(),
        kind: "execute".into(),
        status: "in_progress".into(),
        ..Default::default()
    };
    progress(&mut app, "Building project…", Some(call));
    let detail = TaskCommand::Detail {
        task_id: "t1".into(),
    };
    assert!(!asked(&mut app).contains(&detail));

    click(&mut app, "card-steps-toggle-t1");
    assert_eq!(asked(&mut app), std::slice::from_ref(&detail));
    app.state_mut()
        .apply_failure(&detail.clone().into(), &ApiError::local("Backend unreachable"));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "card-live-steps" },
            { "op": "click", "test_id": "card-steps-retry" }
        ]),
    );
    assert_eq!(asked(&mut app), [detail]);

    let messages = serde_json::from_value(json!([{
        "id": "m1", "task_id": "t1", "role": "assistant", "content": "The till was off by one.",
        "tool_calls": [{ "id": "c1", "title": "Read till.rs", "kind": "read", "status": "completed" }],
        "created_at": "2026-12-30T09:00:00Z"
    }]))
    .unwrap();
    app.state_mut().task_messages.insert("t1".into(), messages);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "card-message-m1" },
            { "op": "assert_node", "test_id": "thread-dismiss" }
        ]),
    );
    shot(&mut app, "card-steps");
    app.set_viewport(Size::new(390.0, 844.0));
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "compact-tab-cards" },
            { "op": "assert_node", "test_id": "card-live-status" },
            { "op": "assert_node", "test_id": "card-message-m1" },
            { "op": "assert_node", "test_id": "thread-dismiss" }
        ]),
    );
    shot(&mut app, "card-steps-phone");
    app.set_viewport(Size::new(1440.0, 900.0));
    click(&mut app, "card-steps-toggle-t1");
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "card-message-m1" }]),
    );
}

#[test]
fn a_loop_is_stopped_and_a_merge_is_shipped_or_called_off_from_the_card() {
    let mut app = opened(OrchTask {
        loop_config: Some(OrchLoopConfig {
            mode: LoopMode::ShellCheck,
            verify_command: Some("cargo test".into()),
            ..Default::default()
        }),
        loop_state: Some(OrchLoopState {
            iteration: 2,
            phase: LoopPhase::Running,
            ..Default::default()
        }),
        ..working()
    });
    click(&mut app, "card-loop-stop");
    assert_eq!(
        asked(&mut app),
        [TaskCommand::StopLoop {
            task_id: "t1".into(),
            graceful: false
        }]
    );

    let mut app = opened(OrchTask {
        status: OrchTaskStatus::Testing,
        merge_queued: true,
        worktree_path: Some("/tmp/till".into()),
        ..working()
    });
    click(&mut app, "card-ship-now");
    let sent = asked(&mut app);
    assert!(
        matches!(&sent[..], [TaskCommand::Merge { body: Some(body), .. }] if body.ship_now == Some(true)),
        "{sent:?}"
    );

    let mut app = opened(OrchTask {
        status: OrchTaskStatus::Shipping,
        merge_queued: true,
        ..working()
    });
    click(&mut app, "card-cancel-merge");
    assert_eq!(
        asked(&mut app),
        [TaskCommand::CancelMerge {
            task_id: "t1".into()
        }]
    );
}

#[test]
fn a_follow_up_is_sent_and_queued_ones_are_edited_on_the_card() {
    let mut app = opened(OrchTask {
        queued_messages: vec![OrchQueuedMessage {
            id: "q1".into(),
            content: "Also count the coins.".into(),
            ..Default::default()
        }],
        ..working()
    });
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "inspector-queued-edit-q1" },
            { "op": "assert_node", "test_id": "inspector-queued-editor" },
            { "op": "click", "test_id": "inspector-queued-cancel" },
            { "op": "click", "test_id": composer_field("t1") },
            { "op": "type_text", "text": "Check the float too" },
            { "op": "press_key", "key": "enter" }
        ]),
    );
    let sent = asked(&mut app);
    assert!(
        matches!(&sent[..], [TaskCommand::Send { task_id, body }]
            if task_id == "t1" && body.content == "Check the float too"),
        "{sent:?}"
    );
}

#[test]
fn a_saved_screen_that_names_the_old_view_opens_the_card() {
    let mut source = live(working());
    source.composer_text = "keep this".into();
    source.apply_action(UiAction::OpenInspector {
        task_id: "t1".into(),
        tab: InspectorTab::Diff,
    });
    let mut saved = serde_json::to_value(source.restart_state()).unwrap();
    assert_eq!(saved["screen"]["inspector"], json!(["t1", "Diff"]));
    saved["screen"]["inspector"] = json!(["t1", "Activity"]);
    saved["screen"]["project"] = json!("p1");
    saved["navigation"]["history"] = json!({
        "index": 1,
        "entries": [
            { "overlay": "modal", "cardKey": null, "artifactsListOpen": false,
              "modalTarget": { "kind": "activity", "taskId": "t1" } },
            { "overlay": "none", "cardKey": null }
        ]
    });
    let saved = serde_json::from_value(saved).unwrap();

    let mut restored = live(working());
    restored.canvas_mode = CanvasMode::Orbit25;
    restored.restore_unsent(&saved);
    restored.restore_screen(&saved);
    assert_eq!(restored.inspector_task_id, None);
    assert_eq!(restored.thread_card_task_id.as_deref(), Some("t1"));
    assert_eq!(restored.canvas_mode, CanvasMode::Cards);
    assert_eq!(restored.selected_project.as_deref(), Some("p1"));
    assert_eq!(restored.composer_text, "keep this");

    restored.apply_action(UiAction::CloseThreadCard);
    assert_eq!(restored.thread_card_task_id, None);
    restored.now_ms = 10_000;
    restored.apply_action(ShellAction::NavigateBack.into());
    assert_eq!(restored.thread_card_task_id.as_deref(), Some("t1"));
    assert_eq!(restored.inspector_task_id, None);
}

#[test]
fn work_in_progress_and_its_model_are_reached_from_the_card() {
    let mut app = opened(OrchTask {
        model: "claude-sonnet-4-5".into(),
        ..working()
    });
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "card-open-diff" },
            { "op": "wait", "seconds": 1 },
            { "op": "click", "test_id": "inspector-routing-pill" },
            { "op": "wait", "seconds": 1 },
            { "op": "assert_node", "test_id": "model-current" }
        ]),
    );
    assert_eq!(app.state().inspector_task_id.as_deref(), Some("t1"));
    assert_eq!(app.state().inspector_tab, InspectorTab::Diff);
}

#[test]
fn a_thread_without_a_repo_never_opens_an_empty_diff() {
    let mut state = live(OrchTask {
        project_id: None,
        worktree_path: None,
        ..working()
    });
    assert!(state.tasks[0].is_repoless());
    state.apply_action(UiAction::OpenInspector {
        task_id: "t1".into(),
        tab: InspectorTab::Diff,
    });
    assert_eq!(state.inspector_tab, InspectorTab::Artifacts);
}

fn replied(state: &mut AppState, action: DockAction, reply: Value) -> String {
    let sent = state.apply_action(action.into());
    let command = sent
        .into_iter()
        .chain(state.take_effects())
        .find_map(|effect| match effect {
            BackendEffect::Api(command) => Some(command),
            _ => None,
        })
        .unwrap();
    let reply = command.decode(reply).unwrap();
    state.apply_response(&command, reply);
    let toasts = &state.features.shell.toasts;
    toasts.last().unwrap().message.clone()
}

#[test]
fn ending_a_thread_on_a_machine_that_is_away_says_it_waits() {
    let mut state = live(OrchTask {
        status: OrchTaskStatus::Paused,
        ..working()
    });
    let waiting = json!({ "id": "t1", "deleted": false, "waiting_for": "Raspberry Pi 5" });
    assert_eq!(
        replied(&mut state, DockAction::Remove("t1".into()), waiting),
        "Raspberry Pi 5 will delete “Count the till” when it can be reached"
    );
    assert_eq!(state.tasks.len(), 1);

    let mut state = live(working());
    let task = OrchTask {
        current_activity: Some("Waiting for Raspberry Pi 5 to cancel this thread".into()),
        ..working()
    };
    assert_eq!(
        replied(
            &mut state,
            DockAction::Cancel("t1".into()),
            serde_json::to_value(task).unwrap()
        ),
        "“Count the till”: Waiting for Raspberry Pi 5 to cancel this thread"
    );
}
