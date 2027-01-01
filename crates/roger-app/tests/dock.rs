#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{ResolvedTokens, Size, TextMeasurer, ThemeMode, UiAction, ViewMode};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::client::ApiError;
use roger_state::{
    AppState, BackendEffect, ConnectionStatus, HubEvent, HubProbeOutcome, DEFAULT_BACKEND_URL,
};
use roger_test::{FnViewRenderer, TestHarness, ViewRenderer};
use roger_tokens::TokenStore;
use serde_json::{json, Value};

const NOW_MS: i64 = 1_800_000_000_000;
const RECENT: &str = "2027-01-15T07:50:00Z";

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

fn thread(id: &str, title: &str, status: OrchTaskStatus) -> OrchTask {
    OrchTask {
        id: id.into(),
        title: title.into(),
        goal: title.into(),
        status,
        project_id: Some("p1".into()),
        model: "claude-sonnet".into(),
        created_at: RECENT.into(),
        updated_at: RECENT.into(),
        ..Default::default()
    }
}

fn threads() -> Vec<OrchTask> {
    let mut waiting = thread(
        "t2",
        "Add pagination to the orders list",
        OrchTaskStatus::Queued,
    );
    waiting.queue_reason = Some("Waiting for a free slot".into());
    let mut held = thread("t5", "Ship the new receipts", OrchTaskStatus::Queued);
    held.blocked_by = vec![OrchTaskBlocker {
        task_id: "t1".into(),
        title: "Retry failed uploads".into(),
        ..Default::default()
    }];
    let mut failed = thread("t4", "Document the webhooks", OrchTaskStatus::Failed);
    failed.error = Some("The push was rejected.".into());
    let mut child = thread("c1", "Cover the retry with a test", OrchTaskStatus::Running);
    child.parent_task_id = Some("t1".into());
    vec![
        thread("t1", "Retry failed uploads", OrchTaskStatus::Running),
        child,
        waiting,
        thread("t3", "Rotate the signing keys", OrchTaskStatus::Paused),
        failed,
        held,
    ]
}

fn live() -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.now_ms = NOW_MS;
    state.projects = vec![Project {
        id: "p1".into(),
        name: "Orchard".into(),
        ticket_prefix: "ORC".into(),
        ..Default::default()
    }];
    state
}

fn loaded() -> AppState {
    let mut state = live();
    let (failed, active) = threads()
        .into_iter()
        .partition(|task| task.status == OrchTaskStatus::Failed);
    state.tasks = active;
    state.failed_tasks = failed;
    state
}

fn harness(state: AppState) -> TestHarness<impl ViewRenderer> {
    let mut app = TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap();
    app.set_viewport(Size::new(1440.0, 900.0));
    app
}

fn run(app: &mut TestHarness<impl ViewRenderer>, steps: Value) {
    app.run_script_json(&steps.to_string()).unwrap();
}

// why: the light orbit shows the dock the other way round, so both change before the next frame.
fn show(app: &mut TestHarness<impl ViewRenderer>, theme: ThemeMode) {
    let state = app.state_mut();
    state.apply_action(UiAction::SetTheme(theme));
    state.threads_dock_expanded ^= true;
    state.take_effects();
}

fn shots(app: &mut TestHarness<impl ViewRenderer>, name: &str) {
    let Ok(folder) = std::env::var("ROGER_SHOTS") else {
        return;
    };
    let path = |theme: &str| format!("{folder}/{name}-{theme}.png");
    run(app, json!([{ "op": "shot", "path": path("dark") }]));
    show(app, ThemeMode::Light);
    run(app, json!([{ "op": "shot", "path": path("light") }]));
    show(app, ThemeMode::Dark);
}

fn requests(app: &mut TestHarness<impl ViewRenderer>) -> Vec<ApiCommand> {
    app.take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Api(command) => Some(*command),
            _ => None,
        })
        .collect()
}

#[test]
fn every_row_action_asks_for_exactly_that_thread() {
    let mut app = harness(loaded());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "task-row-t1", "label_contains": "Retry failed uploads" },
            { "op": "assert_node", "test_id": "task-row-t5" },
            { "op": "hover", "test_id": "task-row-t2" }
        ]),
    );
    shots(&mut app, "dock-rows");
    requests(&mut app);

    run(
        &mut app,
        json!([{ "op": "click", "test_id": "task-start-t2" }]),
    );
    let start = TaskCommand::StartNow {
        task_id: "t2".into(),
    };
    assert_eq!(requests(&mut app), [start.into()]);

    run(
        &mut app,
        json!([
            { "op": "hover", "test_id": "task-row-t3" },
            { "op": "click", "test_id": "task-resume-t3" }
        ]),
    );
    let resume = TaskCommand::Resume {
        task_id: "t3".into(),
        prompt: None,
    };
    assert_eq!(requests(&mut app), [resume.into()]);

    run(
        &mut app,
        json!([{ "op": "right_click", "test_id": "task-row-t1" }]),
    );
    shots(&mut app, "dock-menu");
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "menu-cancel" }]),
    );
    let cancel = TaskCommand::Cancel {
        task_id: "t1".into(),
    };
    assert_eq!(requests(&mut app), [cancel.into()]);

    run(
        &mut app,
        json!([
            { "op": "right_click", "test_id": "task-row-t2" },
            { "op": "click", "test_id": "menu-block" },
            { "op": "click", "test_id": "block-pick-t3" }
        ]),
    );
    shots(&mut app, "dock-picker");
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "dock-block-confirm" }]),
    );
    let block = TaskCommand::Block {
        task_id: "t2".into(),
        body: BlockTaskBody {
            blocker_task_ids: vec!["t3".into()],
            note: None,
        },
    };
    assert_eq!(requests(&mut app), [block.into()]);
}

#[test]
fn pointing_at_why_keeps_it_there_to_click() {
    let mut app = harness(loaded());
    requests(&mut app);

    run(
        &mut app,
        json!([{ "op": "click", "test_id": "blocked-why-t5" }]),
    );

    assert!(requests(&mut app).is_empty());
    assert_eq!(app.state().blocked_card_task_id.as_deref(), Some("t5"));
}

#[test]
fn a_wrong_model_is_flagged_from_the_menu() {
    let mut app = harness(loaded());
    requests(&mut app);
    run(
        &mut app,
        json!([
            { "op": "right_click", "test_id": "task-row-t1" },
            { "op": "click", "test_id": "menu-flag" },
            { "op": "wait", "seconds": 1 },
            { "op": "click", "test_id": "dock-flag-tier-3d_build" },
            { "op": "wait", "seconds": 1 }
        ]),
    );
    shots(&mut app, "dock-flag");
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "dock-flag-submit" }]),
    );
    let sent = requests(&mut app);
    let [ApiCommand::Task(TaskCommand::SubmitRoutingFeedback { task_id, body })] = &sent[..] else {
        panic!("not one feedback request: {sent:?}");
    };
    assert_eq!(task_id, "t1");
    assert_eq!(body.expected_slot, Some(RoutingSlot::Build3d));
    assert_eq!(body.switch_active_thread, Some(true));

    let mut app = harness(loaded());
    requests(&mut app);
    run(
        &mut app,
        json!([
            { "op": "right_click", "test_id": "task-row-t1" },
            { "op": "click", "test_id": "menu-flag" },
            { "op": "wait", "seconds": 1 },
            { "op": "click", "test_id": "dock-flag-work-type" },
            { "op": "click", "test_id": "dock-flag-work-type-lookup" },
            { "op": "click", "test_id": "dock-flag-switch" },
            { "op": "click", "test_id": "dock-flag-submit" }
        ]),
    );
    let sent = requests(&mut app);
    let [ApiCommand::Task(TaskCommand::SubmitRoutingFeedback { task_id, body })] = &sent[..] else {
        panic!("not one feedback request: {sent:?}");
    };
    assert_eq!(task_id, "t1");
    assert_eq!(body.expected_work_type.as_deref(), Some("lookup"));
    assert_eq!(body.expected_slot, Some(RoutingSlot::Easy));
    assert_eq!(body.switch_active_thread, Some(false));
}

#[test]
fn failed_and_history_lists_open_and_an_ended_thread_is_dismissed() {
    let mut app = harness(loaded());
    requests(&mut app);
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "dock-view-failed" }]),
    );
    shots(&mut app, "dock-failed");
    run(
        &mut app,
        json!([
            { "op": "hover", "test_id": "task-row-t4" },
            { "op": "click", "test_id": "task-dismiss-t4" },
            { "op": "assert_absent", "test_id": "task-row-t4" }
        ]),
    );
    shots(&mut app, "dock-failed-empty");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "dock-view-recent" },
            { "op": "click", "test_id": "dock-collapse-btn" },
            { "op": "assert_absent", "test_id": "threads-sidebar" }
        ]),
    );
    shots(&mut app, "dock-collapsed");
}

fn with_usage_and_load() -> AppState {
    let mut state = loaded();
    let bucket = |id: &str, left: f64| AntigravityQuotaBucket {
        id: id.into(),
        name: format!("{id} limit"),
        window: id.into(),
        remaining_pct: left,
        remaining_fraction: left / 100.0,
        used_pct: 100.0 - left,
        reset_time: Some("2027-01-15T11:00:00Z".into()),
        ..Default::default()
    };
    state.features.settings.claude_usage = Some(AntigravityUsageResponse {
        available: true,
        fetched_at: RECENT.into(),
        groups: vec![AntigravityQuotaGroup {
            name: "Claude".into(),
            buckets: vec![bucket("5h", 72.0), bucket("weekly", 8.0)],
            ..Default::default()
        }],
        ..Default::default()
    });
    let available = IntegrationCheck {
        available: true,
        ..Default::default()
    };
    state.features.settings.integrations = Some(IntegrationsStatusResponse {
        claude_code: available.clone(),
        antigravity: available,
    });
    state.compute = Some(ComputeSnapshot {
        cpu_pct: 93.0,
        gpu_pct: Some(41.0),
        gpu_memory_used_mb: Some(2048),
        ram_pct: 77.0,
        ram_used_gb: 24.6,
        ram_total_gb: 32.0,
        active_tasks: 2,
        queued_tasks: 3,
        auto_paused_tasks: 1,
        max_cpu_pct: 90,
        max_gpu_pct: 85,
        max_ram_pct: 85,
        max_concurrent_tasks: 4,
        caps_enabled: true,
        throttled: true,
        throttle_reason: Some("CPU over its cap".into()),
        ..Default::default()
    });
    state.workers = vec![WorkerNodeView {
        id: "w1".into(),
        name: "studio".into(),
        status: WorkerNodeStatus::Online,
        telemetry: WorkerTelemetry {
            active_slots: 1,
            max_slots: 3,
            cpu_pct: 35.0,
            ram_pct: 50.0,
            ..Default::default()
        },
        ..Default::default()
    }];
    state
}

#[test]
fn the_performance_popover_lists_the_hub_with_its_workers() {
    let mut state = with_usage_and_load();
    state.this_machine.role = MachineRole::Hub;
    state.this_machine.name = "Raspberry Pi 5".into();
    state.workers[0].name = "Mac Mini".into();
    let mut second = state.workers[0].clone();
    second.id = "w2".into();
    second.name = "omarchy".into();
    state.workers.push(second);
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "dock-compute-strip" },
            { "op": "wait", "seconds": 1 },
            { "op": "assert_node", "test_id": "dock-hub", "label_contains": "Raspberry Pi 5" },
            { "op": "assert_node", "test_id": "dock-hub-status", "label_contains": "Paused" },
            { "op": "assert_node", "test_id": "dock-worker-bar-hub-cpu", "label_contains": "93%" },
            { "op": "assert_node", "test_id": "dock-worker-w1", "label_contains": "Mac Mini" },
            { "op": "assert_node", "test_id": "dock-worker-w2", "label_contains": "omarchy" }
        ]),
    );
    shots(&mut app, "dock-machines");
}

#[test]
fn a_member_sees_its_hub_and_the_hubs_workers() {
    let mut state = loaded();
    state.this_machine.role = MachineRole::Member;
    state.features.settings.hub.hub_name = Some("Raspberry Pi 5".into());
    state.features.settings.hub.workers = vec![HubWorkerView {
        id: "w1".into(),
        name: "omarchy".into(),
        status: WorkerNodeStatus::Online,
        enabled: true,
        no_project_work: false,
        active_slots: 2,
        max_slots: 4,
        providers: Vec::new(),
        last_seen_at: None,
    }];
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "dock-compute-strip" },
            { "op": "wait", "seconds": 1 },
            { "op": "assert_node", "test_id": "dock-hub", "label_contains": "Raspberry Pi 5" },
            { "op": "assert_absent", "test_id": "dock-worker-bar-hub-cpu" },
            { "op": "assert_node", "test_id": "dock-worker-w1-detail", "label_contains": "2 running" }
        ]),
    );
}

#[test]
fn usage_and_load_are_shown_and_can_be_changed() {
    let mut app = harness(with_usage_and_load());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "dock-usage-chip-claude", "label_contains": "72% left" },
            { "op": "assert_node", "test_id": "dock-compute-strip", "label_contains": "CPU over its cap" },
            { "op": "assert_node", "test_id": "dock-workers-pill", "label_contains": "1 online" },
            { "op": "click", "test_id": "dock-usage-chip-claude" },
            { "op": "wait", "seconds": 1 }
        ]),
    );
    shots(&mut app, "dock-usage");
    requests(&mut app);
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "dock-usage-refresh-claude" }]),
    );
    let refresh = SettingsCommand::ClaudeUsage { refresh: true };
    assert_eq!(requests(&mut app), [refresh.into()]);

    run(
        &mut app,
        json!([
            { "op": "press_key", "key": "Escape" },
            { "op": "click", "test_id": "dock-compute-strip" },
            { "op": "wait", "seconds": 1 }
        ]),
    );
    shots(&mut app, "dock-compute");
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "dock-pause-queue" }]),
    );
    let sent = requests(&mut app);
    let [ApiCommand::Settings(SettingsCommand::Patch { patch })] = &sent[..] else {
        panic!("not one settings change: {sent:?}");
    };
    assert_eq!(patch["compute_queue_paused"], true);
}

#[test]
fn workers_pill_surfaces_version_mismatch_for_online_workers_only() {
    let mut state = with_usage_and_load();
    state.workers.push(WorkerNodeView {
        id: "w2".into(),
        name: "offline-mini".into(),
        status: WorkerNodeStatus::Offline,
        update_available: true,
        ..Default::default()
    });
    let mut app = harness(state.clone());
    let clean_tree = app.dump_tree().unwrap();
    assert!(
        clean_tree.contains("Worker nodes: 1 online · 1/4 remote"),
        "{clean_tree}"
    );
    assert!(!clean_tree.contains("outdated"), "{clean_tree}");
    assert!(!clean_tree.contains("version mismatch"), "{clean_tree}");

    state.workers[0].update_available = true;
    let mut app = harness(state.clone());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "dock-workers-pill", "label_contains": "1 outdated" },
            { "op": "assert_node", "test_id": "dock-workers-pill", "label_contains": "version mismatch" },
            { "op": "click", "test_id": "dock-workers-pill" },
            { "op": "wait", "seconds": 1 }
        ]),
    );
    let popover_tree = app.dump_tree().unwrap();
    assert!(popover_tree.contains("Outdated"), "{popover_tree}");
    shots(&mut app, "dock-workers-mismatch");

    state.workers[0].update_available = false;
    state.workers[0].capabilities.worker_version = Some("0.0.1-old".into());
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "dock-workers-pill", "label_contains": "1 outdated" },
            { "op": "assert_node", "test_id": "dock-workers-pill", "label_contains": "version mismatch" }
        ]),
    );
}

#[test]
fn claude_usage_defaults_missing_5h_window_to_100_percent() {
    let mut state = loaded();
    state.features.settings.claude_usage = Some(AntigravityUsageResponse {
        available: true,
        fetched_at: RECENT.into(),
        groups: vec![AntigravityQuotaGroup {
            name: "Claude".into(),
            buckets: vec![AntigravityQuotaBucket {
                id: "claude-extra-usage".into(),
                name: "Extra usage".into(),
                window: "monthly".into(),
                remaining_pct: 77.0,
                remaining_fraction: 0.77,
                used_pct: 23.0,
                reset_time: Some("2027-01-15T11:00:00Z".into()),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    });
    let available = IntegrationCheck {
        available: true,
        ..Default::default()
    };
    state.features.settings.integrations = Some(IntegrationsStatusResponse {
        claude_code: available.clone(),
        antigravity: available,
    });
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            {
                "op": "assert_node",
                "test_id": "dock-usage-chip-claude",
                "label_contains": "5h 100% left · monthly 77% left"
            }
        ]),
    );
}

#[test]
fn a_dock_with_nothing_yet_says_so() {
    let mut app = harness(live());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "dock-expand-btn" },
            { "op": "click", "test_id": "dock-expand-btn" },
            { "op": "assert_node", "test_id": "dock-compute-strip", "label_contains": "Sampling" },
            { "op": "assert_absent", "test_id": "slack-pill" }
        ]),
    );
    shots(&mut app, "dock-empty");
}

fn conversation_thread() -> SlackThread {
    SlackThread {
        id: "s1".into(),
        channel_label: "support".into(),
        channel_kind: SlackConversationKind::Channel,
        work_key: Some("ORC-7".into()),
        subject: "Uploads fail on large files".into(),
        permalink: Some("https://orchard.slack.com/archives/C1/p1".into()),
        last_reply_at: Some(RECENT.into()),
        updated_at: RECENT.into(),
        unread_count: 1,
        ..Default::default()
    }
}

fn connected_to_slack() -> AppState {
    let mut state = loaded();
    state.features.settings.external = Some(ExternalIntegrationsStatus {
        slack: SlackStatus {
            configured: true,
            ..Default::default()
        },
        ..Default::default()
    });
    state
}

fn slack_reply(app: &mut TestHarness<impl ViewRenderer>, to: SlackCommand, reply: SlackReply) {
    app.state_mut()
        .apply_response(&ApiCommand::Slack(to), ApiResponse::Slack(reply));
}

fn slack_error(app: &mut TestHarness<impl ViewRenderer>, to: SlackCommand, message: &str) {
    let command = ApiCommand::Slack(to);
    let error = ApiError::local(message);
    app.state_mut().apply_failure(&command, &error);
}

#[test]
fn slack_threads_are_watched_read_and_answered() {
    let mut app = harness(connected_to_slack());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "slack-panel" }
        ]),
    );
    shots(&mut app, "slack-loading");
    slack_error(
        &mut app,
        SlackCommand::Threads {},
        "Slack is not answering.",
    );
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "slack-list-retry" }]),
    );
    shots(&mut app, "slack-error");
    slack_reply(
        &mut app,
        SlackCommand::Threads {},
        SlackReply::Threads(Box::default()),
    );
    shots(&mut app, "slack-empty");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "slack-panel-add" },
            { "op": "click", "test_id": "slack-watch" },
            { "op": "type_text", "text": "https://orchard.slack.com/archives/C1/p1" }
        ]),
    );
    requests(&mut app);
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "slack-watch-submit" }]),
    );
    let watch = SlackCommand::Watch {
        url: "https://orchard.slack.com/archives/C1/p1".into(),
    };
    assert_eq!(requests(&mut app), [watch.clone().into()]);
    slack_error(&mut app, watch.clone(), "That link is not a thread.");
    shots(&mut app, "slack-watch-error");

    let thread = conversation_thread();
    slack_reply(
        &mut app,
        watch,
        SlackReply::Watch(Box::new(SlackThreadResponse {
            thread: thread.clone(),
        })),
    );
    let messages = SlackThreadMessage {
        message: SlackMessage {
            ts: "1799999000.000100".into(),
            author: "Ada".into(),
            text: "A 2 GB file stops at 40% and never retries.".into(),
            ..Default::default()
        },
        has_files: true,
        ..Default::default()
    };
    slack_reply(
        &mut app,
        SlackCommand::Messages { id: "s1".into() },
        SlackReply::Messages(Box::new(SlackConversationResponse {
            thread,
            messages: vec![messages],
        })),
    );
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "slack-tick-1799999000.000100" },
            { "op": "click", "test_id": "slack-reply:s1" },
            { "op": "type_text", "text": "Looking now" }
        ]),
    );
    shots(&mut app, "slack-thread");
    requests(&mut app);
    run(&mut app, json!([{ "op": "press_key", "key": "Enter" }]));
    let reply = SlackCommand::Reply {
        id: "s1".into(),
        text: "Looking now".into(),
    };
    assert_eq!(requests(&mut app), [reply.clone().into()]);
    slack_error(&mut app, reply, "Slack refused the message.");
    shots(&mut app, "slack-send-error");

    run(
        &mut app,
        json!([{ "op": "click", "test_id": "slack-unwatch" }]),
    );
    let unwatch = SlackCommand::Unwatch { id: "s1".into() };
    assert_eq!(requests(&mut app), [unwatch.into()]);

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "slack-back" },
            { "op": "assert_node", "test_id": "slack-row-s1" }
        ]),
    );
    shots(&mut app, "slack-list");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "dock-collapse-btn" },
            { "op": "assert_node", "test_id": "slack-panel" },
            { "op": "assert_node", "test_id": "dock-expand-btn" }
        ]),
    );
    shots(&mut app, "slack-collapsed");
}

#[test]
fn the_section_counts_sit_clear_of_the_scrollbar() {
    let mut app = harness(loaded());
    let nodes = app.render_frame().unwrap().ui_tree.nodes;
    let right_of = |id: &str| {
        nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("{id} is on screen"))
            .bounds
            .right()
    };
    assert!(right_of("dock-section-working") <= right_of("threads-list") - 2.0);
}

#[test]
fn pointing_at_a_row_picks_out_its_robot_in_the_orbit() {
    let mut app = harness(loaded());
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "orbit-bot-tooltip" },
            { "op": "hover", "test_id": "task-row-t3" },
            { "op": "assert_node", "test_id": "orbit-bot-tooltip", "label_contains": "Rotate the signing keys" }
        ]),
    );
    shots(&mut app, "dock-linked-hover");
    run(
        &mut app,
        json!([
            { "op": "hover", "test_id": "task-row-c1" },
            { "op": "assert_node", "test_id": "orbit-bot-tooltip", "label_contains": "Cover the retry with a test" }
        ]),
    );
}

#[test]
fn shift_click_turns_turbo_on_and_any_click_turns_it_off() {
    let mut app = harness(loaded());
    run(
        &mut app,
        json!([
            { "op": "shift_click", "test_id": "autonomous-toggle" },
            { "op": "assert_node", "test_id": "autonomous-toggle", "label_contains": "Turbo", "checked": true }
        ]),
    );
    shots(&mut app, "launcher-turbo");
    assert_eq!(app.state_mut().launcher_autonomy(), AutonomyMode::Turbo);
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "autonomous-toggle" }]),
    );
    assert_eq!(app.state_mut().launcher_autonomy(), AutonomyMode::Off);

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "autonomous-toggle" },
            { "op": "shift_click", "test_id": "autonomous-toggle" }
        ]),
    );
    assert_eq!(app.state_mut().launcher_autonomy(), AutonomyMode::Turbo);
    run(
        &mut app,
        json!([{ "op": "shift_click", "test_id": "autonomous-toggle" }]),
    );
    assert_eq!(app.state_mut().launcher_autonomy(), AutonomyMode::Off);
}

#[test]
fn a_thread_that_already_exists_can_switch_to_turbo_and_back() {
    let mut state = loaded();
    let task_id = state
        .tasks
        .iter()
        .find(|t| t.parent_task_id.is_none() && t.status == roger_protocol::OrchTaskStatus::Running)
        .unwrap()
        .id
        .clone();
    state.inspector_task_id = Some(task_id.clone());
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "shift_click", "test_id": "inspector-autonomy" },
            { "op": "assert_node", "test_id": "inspector-autonomy", "label_contains": "Turbo", "checked": true }
        ]),
    );
    shots(&mut app, "thread-turbo");
    assert!(app.state_mut().is_turbo(&task_id));
    let saved = app.state_mut().task_by_id(&task_id).unwrap().clone();
    app.state_mut().apply_response(
        &TaskCommand::SetAutonomy {
            task_id: task_id.clone(),
            autonomy_mode: AutonomyMode::Turbo,
        }
        .into(),
        ApiResponse::Task(TaskReply::SetAutonomy(Box::new(SetTaskAutonomyResponse {
            task: saved,
            ..Default::default()
        }))),
    );
    assert!(app.state_mut().is_turbo(&task_id));
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "inspector-autonomy" }]),
    );
    assert!(!app.state_mut().is_autonomous(&task_id));
}

#[test]
fn a_turbo_request_tells_the_orchestrator_so_once() {
    let mut state = loaded();
    state.chat = AppState::demo().chat;
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "shift_click", "test_id": "autonomous-toggle" },
            { "op": "click", "test_id": "launcher-input" },
            { "op": "type_text", "text": "Finish the app" }
        ]),
    );
    app.take_effects();
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "launcher-send" }]),
    );
    let sent = format!("{:?}", app.take_effects());
    assert!(sent.contains("[Autonomous mode: turbo]\\n"), "{sent}");
    assert_eq!(app.state_mut().launcher_autonomy(), AutonomyMode::Off);
}

#[test]
fn every_autonomy_mode_can_be_picked_from_the_menu() {
    let mut app = harness(loaded());
    for (item, mode) in [
        ("launcher-autonomy-turbo", AutonomyMode::Turbo),
        ("launcher-autonomy-full", AutonomyMode::Full),
        ("launcher-autonomy-off", AutonomyMode::Off),
    ] {
        run(
            &mut app,
            json!([
                { "op": "click", "test_id": "launcher-autonomy" },
                { "op": "click", "test_id": item }
            ]),
        );
        assert_eq!(app.state_mut().launcher_autonomy(), mode);
    }
}

#[test]
fn a_turbo_thread_says_so_and_its_slices_say_where_they_run() {
    let mut state = loaded();
    for task in &mut state.tasks {
        match task.id.as_str() {
            "t1" => task.autonomy_mode = AutonomyMode::Turbo,
            "c1" => task.node_name = Some("mini".into()),
            _ => {}
        }
    }
    assert_eq!(state.autonomy_tag("t1"), "Turbo");
    let slice = state.tasks.iter().find(|t| t.id == "c1").unwrap().clone();
    assert_eq!(state.runs_on(&slice).as_deref(), Some("mini"));
    let here = OrchTask {
        node_name: None,
        ..slice
    };
    assert_eq!(state.runs_on(&here).as_deref(), Some("This Mac"));
    let mut app = harness(state);
    shots(&mut app, "dock-turbo");
}

#[test]
fn a_thread_row_keeps_its_machine_status_and_slot_under_a_full_width_title() {
    let mut state = loaded();
    state.tasks.retain(|task| task.id != "c1");
    for task in &mut state.tasks {
        if task.id == "t1" {
            task.title = "ORC-7: Retry failed uploads when the network drops".into();
            task.node_name = Some("omarchy".into());
            task.routing_slot = Some(RoutingSlot::Medium);
            task.work_type = Some("ui_tweak".into());
        }
    }
    let mut app = harness(state);
    let tree = app.dump_tree().unwrap();
    assert!(!tree.contains("ui_tweak"), "{tree}");
    let frame = app.render_frame().unwrap();
    let row = frame.ui_tree.find_by_test_id("task-row-t1").unwrap().bounds;
    let top_of = |label: &str| {
        frame
            .ui_tree
            .nodes
            .iter()
            .map(|node| (node.label.as_str(), node.bounds))
            .find(|(found, at)| {
                *found == label && at.y >= row.y && at.y + at.height <= row.y + row.height
            })
            .unwrap_or_else(|| panic!("no {label} in {tree}"))
            .1
            .y
    };
    assert!(top_of("omarchy") >= row.y + 20.0, "{tree}");
    assert!(top_of("Building") >= row.y + 20.0, "{tree}");
    assert!(top_of("medium") >= row.y + 20.0, "{tree}");
    shots(&mut app, "dock-thread-row");
}

#[test]
fn clicking_failed_or_inactive_thread_in_dock_opens_a_card_that_keeps_its_steps_reachable() {
    let mut state = loaded();
    state.failed_tasks[0].acknowledged_at = Some(RECENT.into());
    let mut app = harness(state);
    requests(&mut app);

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "task-row-t2" },
            { "op": "assert_node", "test_id": "thread-card" },
            { "op": "assert_node", "test_id": "thread-start-now" }
        ]),
    );
    assert_eq!(app.state().canvas_mode, roger_core::CanvasMode::Cards);
    assert_eq!(app.state().inspector_task_id, None);
    assert_eq!(app.state().selected_task_id.as_deref(), Some("t2"));

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "card-steps-toggle-t2" }
        ]),
    );
    assert!(app.state().steps_shown("t2"));
    assert_eq!(app.state().inspector_task_id, None);

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "thread-dismiss" },
            { "op": "assert_absent", "test_id": "thread-card" }
        ]),
    );
    assert_eq!(app.state().thread_card_task_id, None);

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "dock-view-failed" },
            { "op": "click", "test_id": "task-row-t4" },
            { "op": "assert_node", "test_id": "failed-card" }
        ]),
    );
    assert_eq!(app.state().canvas_mode, roger_core::CanvasMode::Cards);
    assert_eq!(app.state().inspector_task_id, None);
    assert_eq!(app.state().selected_task_id.as_deref(), Some("t4"));

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "card-steps-toggle-t4" }
        ]),
    );
    assert!(app.state().steps_shown("t4"));
}

#[test]
fn a_thread_of_any_status_opens_as_a_card_that_clicking_off_removes() {
    let mut state = loaded();
    state.tasks.push(thread(
        "t6",
        "Choose the receipt printer",
        OrchTaskStatus::NeedsDecision,
    ));
    state.history_tasks = vec![thread(
        "t7",
        "Tidy the price labels",
        OrchTaskStatus::Completed,
    )];
    let mut app = harness(state);
    requests(&mut app);
    let canvas = app.state().canvas_mode;
    let cards = app.state().deck_cards().len();

    for id in ["t1", "t2", "t6", "t7"] {
        if id == "t7" {
            run(
                &mut app,
                json!([{ "op": "click", "test_id": "dock-view-history" }]),
            );
        }
        let row = format!("task-row-{id}");
        run(
            &mut app,
            json!([
                { "op": "click", "test_id": row },
                { "op": "assert_node", "test_id": "thread-card" },
                { "op": "assert_absent", "test_id": "inspector-close" }
            ]),
        );
        shots(&mut app, &format!("thread-card-{id}"));
        assert_eq!(app.state().thread_card_task_id.as_deref(), Some(id));
        run(
            &mut app,
            json!([
                { "op": "click", "test_id": "thread-card" },
                { "op": "assert_node", "test_id": "thread-card" },
                { "op": "click_point", "x": 100.0, "y": 450.0 },
                { "op": "assert_absent", "test_id": "thread-card" },
                { "op": "assert_node", "test_id": row }
            ]),
        );
        assert_eq!(app.state().canvas_mode, canvas);
        assert_eq!(app.state().thread_card_task_id, None);
        assert_eq!(app.state().inspector_task_id, None);
        assert_eq!(app.state().deck_cards().len(), cards);
    }

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "dock-view-recent" },
            { "op": "click", "test_id": "task-row-t1" },
            { "op": "press_key", "key": "Escape" },
            { "op": "assert_absent", "test_id": "thread-card" },
            { "op": "click", "test_id": "task-row-t1" },
            { "op": "click", "test_id": "thread-dismiss" },
            { "op": "assert_absent", "test_id": "thread-card" },
            { "op": "assert_node", "test_id": "task-row-t1" }
        ]),
    );
    assert_eq!(app.state().canvas_mode, canvas);
    assert!(requests(&mut app).is_empty());
}

#[test]
fn a_building_thread_has_a_deck_tab_only_while_its_clicked_card_is_shown() {
    let mut app = harness(loaded());
    requests(&mut app);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "task-row-t1" },
            { "op": "assert_absent", "test_id": "deck-tab-1" }
        ]),
    );
    let ids = |app: &TestHarness<_>| -> Vec<String> {
        let cards = app.state().deck_cards();
        cards.into_iter().map(|card| card.task_id).collect()
    };
    assert_eq!(ids(&app), ["t4"]);

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "task-row-t1" },
            { "op": "assert_node", "test_id": "thread-card" },
            { "op": "assert_node", "test_id": "deck-tab-1" }
        ]),
    );
    assert_eq!(ids(&app), ["t4", "t1"]);
    shots(&mut app, "deck-tabs-building-open");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "deck-tab-0" },
            { "op": "assert_node", "test_id": "failed-card" },
            { "op": "assert_absent", "test_id": "thread-card" },
            { "op": "assert_absent", "test_id": "deck-tab-1" },
            { "op": "assert_node", "test_id": "task-row-t1" }
        ]),
    );
    shots(&mut app, "deck-tabs-building-left");
    assert_eq!(ids(&app), ["t4"]);
    assert_eq!(app.state().selected_task_id.as_deref(), Some("t4"));
    assert!(requests(&mut app).is_empty());
}

#[test]
fn a_card_stays_open_while_its_thread_starts_building() {
    let mut app = harness(loaded());
    requests(&mut app);
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "task-row-t2" }]),
    );

    let mut started = app.state().task_by_id("t2").unwrap().clone();
    started.status = OrchTaskStatus::Running;
    app.state_mut()
        .apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::TaskUpdated {
            task: started,
        }));

    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "thread-card" }]),
    );
}

#[test]
fn a_resumed_thread_leaves_its_paused_card() {
    let mut app = harness(loaded());
    requests(&mut app);

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "task-row-t3" },
            { "op": "assert_node", "test_id": "paused-card-panel" }
        ]),
    );

    let mut resumed = app.state().task_by_id("t3").unwrap().clone();
    resumed.status = OrchTaskStatus::Running;
    app.state_mut()
        .apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::TaskUpdated {
            task: resumed,
        }));
    run(
        &mut app,
        json!([{ "op": "assert_absent", "test_id": "paused-card-panel" }]),
    );
    assert_eq!(app.state().paused_card_task_id, None);
    assert!(
        !app.state()
            .deck_cards()
            .iter()
            .any(|card| card.task_id == "t3")
    );
}

#[test]
fn a_paused_thread_opens_a_fleeting_card_that_closes_back_to_the_threads_list() {
    let mut app = harness(loaded());
    requests(&mut app);
    let canvas = app.state().canvas_mode;
    let deck_index = app.state().selected_deck_index;
    let selected = app.state().selected_task_id.clone();

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "task-row-t3" },
            { "op": "assert_node", "test_id": "paused-card-panel" },
            { "op": "assert_node", "test_id": "paused-resume" },
            { "op": "assert_node", "test_id": "paused-cancel" },
            { "op": "assert_absent", "test_id": "thread-card" },
            { "op": "assert_absent", "test_id": "inspector-close" }
        ]),
    );
    shots(&mut app, "paused-card");

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "paused-close" },
            { "op": "assert_absent", "test_id": "paused-card-panel" },
            { "op": "assert_node", "test_id": "threads-list" },
            { "op": "click", "test_id": "task-row-t3" },
            { "op": "press_key", "key": "Escape" },
            { "op": "assert_absent", "test_id": "paused-card-panel" }
        ]),
    );
    assert_eq!(app.state().canvas_mode, canvas);
    assert_eq!(app.state().selected_deck_index, deck_index);
    assert_eq!(app.state().selected_task_id, selected);
    assert_eq!(app.state().inspector_task_id, None);
    assert!(requests(&mut app).is_empty());

    let field = roger_state::features::composer::composer_field("t3");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "task-row-t3" },
            { "op": "click", "test_id": field },
            { "op": "type_text", "text": "Use the new keys" },
            { "op": "click", "test_id": format!("{field}-send") }
        ]),
    );
    assert!(matches!(
        requests(&mut app).as_slice(),
        [ApiCommand::Task(TaskCommand::Send { task_id, body })]
            if task_id == "t3" && body.content == "Use the new keys"
    ));
    assert_eq!(app.state().field_text(&field), "");

    run(&mut app, json!([{ "op": "click", "test_id": "paused-resume" }]));
    assert!(matches!(
        requests(&mut app).as_slice(),
        [ApiCommand::Task(TaskCommand::Resume { task_id, prompt: None })] if task_id == "t3"
    ));

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "paused-close" },
            { "op": "click", "test_id": "task-row-t1" },
            { "op": "assert_node", "test_id": "thread-card" },
            { "op": "assert_absent", "test_id": "paused-card-panel" }
        ]),
    );
    assert_eq!(app.state().inspector_task_id, None);
}

#[test]
fn compute_popover_shows_worker_load_stages_bars_and_omits_gpu_when_absent() {
    let mut state = loaded();
    state.tasks[3].node_id = Some("w-pausing".into());
    state.tasks[3].node_name = Some("Mac Studio".into());
    state.workers = vec![
        WorkerNodeView {
            id: "w-open".into(),
            name: "Mac Mini".into(),
            status: WorkerNodeStatus::Online,
            telemetry: WorkerTelemetry {
                cpu_pct: 38.0,
                gpu_pct: Some(25.0),
                ram_pct: 52.0,
                active_slots: 1,
                max_slots: 4,
                load: Some(WorkerLoad {
                    stage: LoadStage::Open,
                    reason: None,
                    since: None,
                    caps: LoadCaps {
                        cpu_pct: 90,
                        gpu_pct: 85,
                        ram_pct: 85,
                    },
                }),
                ..Default::default()
            },
            ..Default::default()
        },
        WorkerNodeView {
            id: "w-holding".into(),
            name: "Linux Box".into(),
            status: WorkerNodeStatus::Online,
            telemetry: WorkerTelemetry {
                cpu_pct: 88.0,
                gpu_pct: None,
                ram_pct: 64.0,
                active_slots: 2,
                max_slots: 4,
                load: Some(WorkerLoad {
                    stage: LoadStage::Holding,
                    reason: Some("CPU at 88% (cap 85%)".into()),
                    since: None,
                    caps: LoadCaps {
                        cpu_pct: 85,
                        gpu_pct: 85,
                        ram_pct: 85,
                    },
                }),
                ..Default::default()
            },
            ..Default::default()
        },
        WorkerNodeView {
            id: "w-pausing".into(),
            name: "Mac Studio".into(),
            status: WorkerNodeStatus::Online,
            telemetry: WorkerTelemetry {
                cpu_pct: 94.0,
                gpu_pct: Some(91.0),
                ram_pct: 89.0,
                active_slots: 1,
                max_slots: 6,
                load: Some(WorkerLoad {
                    stage: LoadStage::Pausing,
                    reason: Some("RAM at 89% (cap 85%)".into()),
                    since: None,
                    caps: LoadCaps {
                        cpu_pct: 90,
                        gpu_pct: 85,
                        ram_pct: 85,
                    },
                }),
                ..Default::default()
            },
            ..Default::default()
        },
    ];

    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "dock-compute-strip" },
            { "op": "wait", "seconds": 1 },
            { "op": "assert_node", "test_id": "dock-worker-stage-w-open", "label_contains": "Open" },
            { "op": "assert_node", "test_id": "dock-worker-bar-w-open-cpu", "label_contains": "38% (cap 90%)" },
            { "op": "assert_node", "test_id": "dock-worker-bar-w-open-gpu", "label_contains": "25% (cap 85%)" },
            { "op": "assert_node", "test_id": "dock-worker-bar-w-open-ram", "label_contains": "52% (cap 85%)" },
            { "op": "assert_node", "test_id": "dock-worker-counts-w-open", "label_contains": "1 running" },
            { "op": "assert_absent", "test_id": "dock-worker-reason-w-open" },
            { "op": "assert_node", "test_id": "dock-worker-stage-w-holding", "label_contains": "Holding" },
            { "op": "assert_node", "test_id": "dock-worker-reason-w-holding", "label_contains": "CPU at 88% (cap 85%)" },
            { "op": "assert_node", "test_id": "dock-worker-bar-w-holding-cpu", "label_contains": "88% (cap 85%)" },
            { "op": "assert_absent", "test_id": "dock-worker-bar-w-holding-gpu" },
            { "op": "assert_node", "test_id": "dock-worker-bar-w-holding-ram", "label_contains": "64% (cap 85%)" },
            { "op": "assert_node", "test_id": "dock-worker-stage-w-pausing", "label_contains": "Pausing" },
            { "op": "assert_node", "test_id": "dock-worker-reason-w-pausing", "label_contains": "RAM at 89% (cap 85%)" },
            { "op": "assert_node", "test_id": "dock-worker-counts-w-pausing", "label_contains": "1 running · 1 paused" }
        ]),
    );
}

#[test]
fn queued_compute_resume_now_floats_on_hover() {
    let mut state = live();
    let mut paused = thread(
        "t-compute",
        "Fix flaky worker reconnect",
        OrchTaskStatus::Queued,
    );
    paused.work_key = Some("autofix/worker-reconnect".into());
    paused.compute_paused_at = Some(RECENT.into());
    paused.queue_reason = Some("Paused for compute: Cooling down (CPU 94%)".into());
    state.tasks = vec![paused];

    let mut app = harness(state);
    requests(&mut app);

    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "task-row-t-compute", "label_contains": "Fix flaky worker reconnect" },
            { "op": "assert_absent", "test_id": "task-start-t-compute" }
        ]),
    );
    shots(&mut app, "dock-compute-rest");

    run(
        &mut app,
        json!([
            { "op": "hover", "test_id": "task-row-t-compute" },
            { "op": "assert_node", "test_id": "task-start-t-compute", "label_contains": "Resume now" }
        ]),
    );
    shots(&mut app, "dock-compute-hover");

    run(
        &mut app,
        json!([{ "op": "click", "test_id": "task-start-t-compute" }]),
    );
    let start = TaskCommand::StartNow {
        task_id: "t-compute".into(),
    };
    assert_eq!(requests(&mut app), [start.into()]);
}

#[test]
fn launcher_device_picker_right_click_toggles_auto_exclusion() {
    let mut state = live();
    state.settings = Some(roger_protocol::AppSettings::default());
    state.workers = vec![
        WorkerNodeView {
            id: "w1".into(),
            name: "Mac Mini".into(),
            enabled: true,
            status: WorkerNodeStatus::Online,
            ..Default::default()
        },
        WorkerNodeView {
            id: "w2".into(),
            name: "omarchy".into(),
            enabled: true,
            status: WorkerNodeStatus::Online,
            ..Default::default()
        },
    ];

    let mut app = harness(state);
    requests(&mut app);

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "launcher-node" },
            { "op": "assert_node", "test_id": "launcher-node-auto", "label_contains": "Auto (balanced)" },
            { "op": "assert_node", "test_id": "launcher-node-local", "label_contains": "This Mac" },
            { "op": "assert_node", "test_id": "launcher-node-w1", "label_contains": "Mac Mini" },
            { "op": "assert_absent", "test_id": "launcher-node-w1-badge" },
            { "op": "right_click", "test_id": "launcher-node-w1" },
            { "op": "assert_node", "test_id": "launcher-node-w1", "label_contains": "Mac Mini" }
        ]),
    );
    assert_eq!(
        requests(&mut app),
        [roger_protocol::SettingsCommand::Patch {
            patch: json!({ "node_routing_excluded_nodes": ["w1"] }),
        }
        .into()]
    );

    app.state_mut().settings = Some(roger_protocol::AppSettings {
        node_routing_excluded_nodes: vec!["w1".into()],
        ..Default::default()
    });
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "launcher-node-w1-badge", "label_contains": "Excluded" },
            { "op": "assert_absent", "test_id": "launcher-node-w2-badge" },
            { "op": "right_click", "test_id": "launcher-node-local" }
        ]),
    );
    assert_eq!(
        requests(&mut app),
        [roger_protocol::SettingsCommand::Patch {
            patch: json!({ "node_routing_excluded_nodes": ["w1", "local"] }),
        }
        .into()]
    );

    app.state_mut().settings = Some(roger_protocol::AppSettings {
        node_routing_excluded_nodes: vec!["w1".into(), "local".into()],
        ..Default::default()
    });
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "launcher-node-local-badge", "label_contains": "Excluded" },
            { "op": "right_click", "test_id": "launcher-node-w1" }
        ]),
    );
    assert_eq!(
        requests(&mut app),
        [roger_protocol::SettingsCommand::Patch {
            patch: json!({ "node_routing_excluded_nodes": ["local"] }),
        }
        .into()]
    );

    app.state_mut().settings = Some(roger_protocol::AppSettings {
        node_routing_excluded_nodes: vec!["local".into()],
        ..Default::default()
    });
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "launcher-node-w1-badge" },
            { "op": "assert_node", "test_id": "launcher-node-local-badge", "label_contains": "Excluded" },
            { "op": "click", "test_id": "launcher-node-local" }
        ]),
    );
    assert_eq!(app.state().features.composer.node_id, None);
    run(&mut app, json!([{ "op": "click", "test_id": "launcher-node-w1" }]));
    assert_eq!(
        app.state().features.composer.node_id.as_deref(),
        Some("w1")
    );
}

#[test]
fn thread_open_entry_points_route_to_card_deck_instead_of_inspector() {
    let mut state = loaded();
    let mut source = thread("t_src", "Audit mapgen pack", OrchTaskStatus::Completed);
    source.ticket_number = 501;
    let mut followup = thread(
        "t_follow",
        "Upload mapgen.pack via CLI",
        OrchTaskStatus::Running,
    );
    followup.ticket_number = 505;
    followup.source_task_ids = vec!["t_src".into()];
    let mut autofix = thread("t_fix", "Fix: Broken map", OrchTaskStatus::Running);
    autofix.work_key = Some("autofix/t_src".into());
    state.tasks.push(source);
    state.tasks.push(followup);
    let mut app = harness(state);

    app.state_mut()
        .apply_server_event(roger_protocol::ServerEvent::OrchestratorEvent(
            roger_protocol::OrchEvent::TaskCreated { task: autofix },
        ));
    let toast_action = app
        .state()
        .features
        .shell
        .toasts
        .last()
        .and_then(|toast| toast.action.as_ref())
        .map(|action| (*action.action).clone())
        .expect("task created toast action");
    assert_eq!(toast_action, roger_core::UiAction::OpenThreadCard("t_fix".into()));
    app.state_mut().apply_action(toast_action);
    assert_eq!(app.state().inspector_task_id, None);
    assert_eq!(app.state().canvas_mode, roger_core::CanvasMode::Cards);
    assert_eq!(app.state().selected_task_id.as_deref(), Some("t_fix"));
    run(&mut app, json!([{ "op": "assert_node", "test_id": "thread-card" }]));

    let notif_action = app
        .state()
        .notification_target("chat_t_follow")
        .expect("notification action");
    app.state_mut().apply_action(notif_action);
    assert_eq!(app.state().inspector_task_id, None);
    assert_eq!(app.state().selected_task_id.as_deref(), Some("t_follow"));

    app.state_mut().apply_action(
        roger_core::ShellAction::OpenChatTarget("t_src".into()).into(),
    );
    assert_eq!(app.state().inspector_task_id, None);
    assert_eq!(app.state().canvas_mode, roger_core::CanvasMode::Cards);
    assert_eq!(app.state().selected_task_id.as_deref(), Some("t_src"));

    app.state_mut()
        .apply_action(roger_core::UiAction::OpenInspector {
            task_id: "t_follow".into(),
            tab: roger_core::InspectorTab::Diff,
        });
    assert_eq!(app.state().inspector_task_id.as_deref(), Some("t_follow"));
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "inspector-source-chip-t_src" },
            { "op": "assert_node", "test_id": "card-title", "label_contains": "Audit mapgen pack" }
        ]),
    );
    assert_eq!(app.state().inspector_task_id, None);
    assert_eq!(app.state().canvas_mode, roger_core::CanvasMode::Cards);
    assert_eq!(app.state().selected_task_id.as_deref(), Some("t_src"));
}

const HUB_TOOLTIP: &str = "Runs on the hub itself. Only used when you pick it.";

fn beside_a_hub() -> AppState {
    let mut state = live();
    state.settings = Some(roger_protocol::AppSettings::default());
    state.chat = Some(roger_protocol::Chat {
        id: "c1".into(),
        ..Default::default()
    });
    state.workers = vec![WorkerNodeView {
        id: "w1".into(),
        name: "Mac Studio".into(),
        enabled: true,
        status: WorkerNodeStatus::Online,
        ..Default::default()
    }];
    state.features.settings.hub.connected = true;
    state.features.settings.hub.hub_name = Some("mini-hub".into());
    state
}

fn on_the_hub(excluded: &[&str]) -> AppState {
    let mut state = beside_a_hub();
    state.features.settings.hub = Default::default();
    state.settings = Some(roger_protocol::AppSettings {
        node_routing_excluded_nodes: excluded.iter().map(|id| id.to_string()).collect(),
        ..Default::default()
    });
    state.this_machine = roger_protocol::HubInfo {
        hub: true,
        name: "mini-hub".into(),
        ..Default::default()
    };
    state
}

fn health(app: &mut TestHarness<impl ViewRenderer>, outcome: HubProbeOutcome) {
    app.state_mut().apply_hub_event(HubEvent::HealthCheck {
        outcome,
        at_ms: NOW_MS,
    });
}

fn hub_answers(no_project_work: bool) -> HubProbeOutcome {
    HubProbeOutcome::Connected(roger_protocol::HubInfo {
        hub: true,
        name: "mini-hub".into(),
        no_project_work,
        ..Default::default()
    })
}

fn send_from_launcher(
    app: &mut TestHarness<impl ViewRenderer>,
    text: &str,
) -> Option<String> {
    run(
        app,
        json!([
            { "op": "click", "test_id": "launcher-input" },
            { "op": "type_text", "text": text },
            { "op": "press_key", "key": "Enter" }
        ]),
    );
    let mut sent: Vec<Option<String>> = app
        .take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Stream(command) => match *command {
                StreamCommand::Orchestrator { body, .. } => Some(body.requested_node_id),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(sent.len(), 1, "the message was sent once");
    sent.remove(0)
}

fn end_reply(app: &mut TestHarness<impl ViewRenderer>, error: Option<&str>) {
    let target = StreamTarget::Orchestrator {
        chat_id: "c1".into(),
    };
    if let Some(error) = error {
        app.state_mut()
            .apply_stream_event(&target, StreamEvent::Error(error.into()));
    }
    app.state_mut().apply_stream_end(&target, Ok(()));
    app.take_effects();
}

fn top_of(app: &mut TestHarness<impl ViewRenderer>, test_id: &str) -> f32 {
    let frame = app.render_frame().unwrap();
    frame
        .hit_regions
        .iter()
        .rev()
        .find(|region| region.test_id.as_deref() == Some(test_id))
        .unwrap_or_else(|| panic!("no region {test_id}"))
        .bounds
        .y
}

fn assert_listed_in_order(app: &mut TestHarness<impl ViewRenderer>, ids: &[&str]) {
    let tops: Vec<f32> = ids.iter().map(|id| top_of(app, id)).collect();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "{ids:?} at {tops:?}");
}

#[test]
fn a_new_thread_can_be_pinned_to_the_hub_from_another_mac() {
    let mut app = harness(beside_a_hub());

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "launcher-node" },
            { "op": "assert_node", "test_id": "launcher-node-local", "label_contains": "This Mac" },
            { "op": "assert_node", "test_id": "launcher-node-hub", "label_contains": "mini-hub (hub)" },
            { "op": "assert_node", "test_id": "launcher-node-every", "label_contains": "Every machine" },
            { "op": "assert_absent", "test_id": "launcher-node-hub-badge" },
            { "op": "hover", "test_id": "launcher-node-hub" },
            { "op": "wait", "seconds": 1 },
            { "op": "assert_node", "test_id": "tooltip", "label_contains": HUB_TOOLTIP }
        ]),
    );
    assert_listed_in_order(
        &mut app,
        &[
            "launcher-node-auto",
            "launcher-node-local",
            "launcher-node-hub",
            "launcher-node-w1",
            "launcher-node-every",
        ],
    );
    shots(&mut app, "hub-picker");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "launcher-node-hub" },
            { "op": "assert_node", "test_id": "launcher-node", "label_contains": "mini-hub (hub)" }
        ]),
    );
    assert_eq!(app.state().features.composer.node_id.as_deref(), Some("hub"));
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "launcher-node" },
            { "op": "click", "test_id": "launcher-node-every" },
            { "op": "assert_node", "test_id": "launcher-node", "label_contains": "Every machine" }
        ]),
    );
    assert_eq!(app.state().features.composer.node_id.as_deref(), Some("every"));
}

#[test]
fn a_hub_pick_covers_one_thread_and_returns_with_a_message_that_was_not_sent() {
    let mut app = harness(beside_a_hub());
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "launcher-node" },
            { "op": "click", "test_id": "launcher-node-hub" }
        ]),
    );

    assert_eq!(send_from_launcher(&mut app, "Ship it").as_deref(), Some("hub"));
    assert_eq!(app.state().features.composer.node_id, None);
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "launcher-node", "label_contains": "Auto" }]),
    );

    end_reply(&mut app, Some("The hub refused it"));
    assert_eq!(app.state().composer_text, "Ship it");
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "launcher-node", "label_contains": "mini-hub (hub)" }]),
    );

    app.state_mut().composer_text.clear();
    assert_eq!(send_from_launcher(&mut app, "Again").as_deref(), Some("hub"));
    end_reply(&mut app, None);
    assert_eq!(send_from_launcher(&mut app, "And this"), None);
}

#[test]
fn a_worker_pick_outlasts_a_send() {
    let mut app = harness(beside_a_hub());
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "launcher-node" },
            { "op": "click", "test_id": "launcher-node-w1" }
        ]),
    );

    assert_eq!(send_from_launcher(&mut app, "Ship it").as_deref(), Some("w1"));
    assert_eq!(app.state().features.composer.node_id.as_deref(), Some("w1"));
}

#[test]
fn an_unreachable_hub_says_offline_and_can_still_be_picked() {
    let mut app = harness(beside_a_hub());
    app.state_mut().apply_hub_event(HubEvent::SyncStatusUpdated {
        status: SyncStatus {
            on: true,
            state: SyncState::Syncing,
            ..Default::default()
        },
    });
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "launcher-node" },
            { "op": "assert_absent", "test_id": "launcher-node-hub-badge" }
        ]),
    );

    health(&mut app, HubProbeOutcome::Unreachable);
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "launcher-node-hub-badge", "label_contains": "Offline" }]),
    );
    shots(&mut app, "hub-picker-offline");
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "launcher-node-hub" }]),
    );
    assert_eq!(app.state().features.composer.node_id.as_deref(), Some("hub"));
}

#[test]
fn a_hub_that_takes_no_project_work_is_not_offered() {
    let mut app = harness(beside_a_hub());
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "launcher-node" },
            { "op": "click", "test_id": "launcher-node-hub" }
        ]),
    );

    health(&mut app, hub_answers(true));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "launcher-node", "label_contains": "Auto" },
            { "op": "click", "test_id": "launcher-node" },
            { "op": "assert_node", "test_id": "launcher-node-local" },
            { "op": "assert_absent", "test_id": "launcher-node-hub" },
            { "op": "press_key", "key": "Escape" }
        ]),
    );
    assert_eq!(send_from_launcher(&mut app, "Ship it"), None);
    assert_eq!(app.state().features.composer.node_id, None);

    health(&mut app, hub_answers(false));
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "launcher-node" },
            { "op": "assert_node", "test_id": "launcher-node-hub" }
        ]),
    );
}

#[test]
fn a_window_on_the_hub_lists_it_once_by_name_with_nothing_to_exclude() {
    let mut app = harness(on_the_hub(&["local"]));
    requests(&mut app);

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "launcher-node" },
            { "op": "assert_node", "test_id": "launcher-node-local", "label_contains": "mini-hub (hub)" },
            { "op": "assert_absent", "test_id": "launcher-node-local-badge" },
            { "op": "assert_absent", "test_id": "launcher-node-hub" },
            { "op": "hover", "test_id": "launcher-node-local" },
            { "op": "wait", "seconds": 1 },
            { "op": "assert_node", "test_id": "tooltip", "label_contains": HUB_TOOLTIP },
            { "op": "right_click", "test_id": "launcher-node-local" }
        ]),
    );
    assert!(requests(&mut app).is_empty());
    assert_listed_in_order(
        &mut app,
        &["launcher-node-auto", "launcher-node-local", "launcher-node-w1"],
    );
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "launcher-node-local" }]),
    );
    assert_eq!(app.state().features.composer.node_id.as_deref(), Some("local"));

    assert_eq!(send_from_launcher(&mut app, "Ship it").as_deref(), Some("local"));
    assert_eq!(app.state().features.composer.node_id, None);
}

#[test]
fn a_hub_window_with_project_work_off_offers_the_hub_nowhere() {
    let mut state = on_the_hub(&[]);
    state.tasks = vec![thread("t1", "Retry failed uploads", OrchTaskStatus::Completed)];
    state.features.composer.node_id = Some("local".into());
    if let Some(settings) = state.settings.as_mut() {
        settings.local_no_project_work = true;
    }
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "launcher-node", "label_contains": "Auto" },
            { "op": "click", "test_id": "launcher-node" },
            { "op": "assert_node", "test_id": "launcher-node-w1" },
            { "op": "assert_absent", "test_id": "launcher-node-local" },
            { "op": "press_key", "key": "Escape" }
        ]),
    );
    app.state_mut()
        .apply_action(UiAction::OpenThreadCard("t1".into()));
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "card-node-chip" },
            { "op": "assert_node", "test_id": "card-node-opt-w1" },
            { "op": "assert_absent", "test_id": "card-node-opt-local" }
        ]),
    );
}

fn inspecting(task_id: &str) -> AppState {
    let mut state = loaded();
    for task in &mut state.tasks {
        task.routing_slot = Some(RoutingSlot::Medium);
    }
    state.features.settings.models = Some(IntegrationsModelsResponse {
        claude_code: ProviderModelsGroup {
            available: true,
            ..Default::default()
        },
        antigravity: ProviderModelsGroup {
            available: true,
            ..Default::default()
        },
        ..Default::default()
    });
    state.apply_action(UiAction::OpenInspector {
        task_id: task_id.into(),
        tab: roger_core::InspectorTab::Diff,
    });
    state.take_effects();
    state
}

fn gemini() -> (String, String) {
    let binding = builtin_preset_binding("builtin:gemini", RoutingSlot::Medium);
    let model = binding.model.to_string();
    (format!("model-pick-{}::{model}", binding.agent), model)
}

fn switched(id: &str, applied: bool, created_at: &str) -> ModelChange {
    ModelChange {
        id: id.into(),
        from_agent_id: "claude".into(),
        from_model: "claude-sonnet-4-5".into(),
        to_agent_id: "agy".into(),
        to_model: gemini().1,
        cause: ModelChangeCause::User,
        applied,
        created_at: created_at.into(),
    }
}

fn texts_under(app: &mut TestHarness<impl ViewRenderer>, test_id: &str) -> String {
    let tree = app.render_frame().unwrap().ui_tree;
    let mut pending = vec![tree.find_by_test_id(test_id).unwrap().id];
    let mut texts = Vec::new();
    while let Some(node) = pending.pop().and_then(|id| tree.get(id)) {
        texts.push(node.label.clone());
        pending.extend(node.children.iter().copied());
    }
    texts.join(" ")
}

fn open_pick(app: &mut TestHarness<impl ViewRenderer>) {
    run(
        app,
        json!([
            { "op": "click", "test_id": "inspector-routing-pill" },
            { "op": "wait", "seconds": 1 },
            { "op": "click", "test_id": gemini().0 },
            { "op": "wait", "seconds": 1 }
        ]),
    );
}

#[test]
fn an_idle_thread_is_switched_and_continued_from_the_chip() {
    let mut app = harness(inspecting("t3"));
    requests(&mut app);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "inspector-routing-pill" },
            { "op": "wait", "seconds": 1 },
            { "op": "assert_node", "test_id": "model-active-preset", "label_contains": "Active preset" },
            { "op": "assert_node", "test_id": "model-current", "checked": true },
            { "op": "assert_node", "test_id": "model-slot-heading", "label_contains": "medium slot" },
            { "op": "assert_absent", "test_id": "model-default" }
        ]),
    );
    shots(&mut app, "model-menu");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": gemini().0 },
            { "op": "wait", "seconds": 1 },
            { "op": "assert_node", "test_id": "model-step-sends", "label_contains": "Antigravity" },
            { "op": "assert_node", "test_id": "model-apply-next", "label_contains": "Switch" },
            { "op": "assert_absent", "test_id": "model-apply-now" }
        ]),
    );
    assert!(requests(&mut app).is_empty());
    shots(&mut app, "model-menu-apply");
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "model-apply-continue" }]),
    );
    let switch = TaskCommand::SwitchModel {
        task_id: "t3".into(),
        body: SwitchTaskModelBody {
            agent_id: Some("agy".into()),
            model: Some(gemini().1),
            when: ModelSwitchWhen::NextTurn,
            continue_last: true,
        },
    };
    assert_eq!(requests(&mut app), [switch.into()]);
}

#[test]
fn a_running_thread_chooses_between_waiting_and_stopping() {
    let mut app = harness(inspecting("t1"));
    requests(&mut app);
    open_pick(&mut app);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "model-apply-next", "label_contains": "After this turn" },
            { "op": "click", "test_id": "model-back" },
            { "op": "wait", "seconds": 1 },
            { "op": "assert_node", "test_id": "model-current" },
            { "op": "click", "test_id": gemini().0 },
            { "op": "wait", "seconds": 1 },
            { "op": "click", "test_id": "model-apply-now" }
        ]),
    );
    let command = TaskCommand::SwitchModel {
        task_id: "t1".into(),
        body: SwitchTaskModelBody {
            agent_id: Some("agy".into()),
            model: Some(gemini().1),
            when: ModelSwitchWhen::Now,
            continue_last: true,
        },
    };
    assert_eq!(requests(&mut app), [command.clone().into()]);

    let task = app.state().task_by_id("t1").unwrap().clone();
    let reply = SwitchTaskModelResponse {
        task,
        change: Some(switched("c1", false, RECENT)),
    };
    app.state_mut().apply_response(
        &command.into(),
        ApiResponse::Task(TaskReply::SwitchModel(Box::new(reply))),
    );
    let toast = app.state().features.shell.toasts.last().unwrap();
    assert!(
        toast.message.starts_with("Switches to"),
        "{}",
        toast.message
    );
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "inspector-model-next", "label_contains": "next:" }]),
    );
}

#[test]
fn a_model_at_its_limit_says_why_and_sends_nothing() {
    let mut state = inspecting("t1");
    state.features.settings.provider_limits = Some(ProviderLimitsStatus {
        antigravity: ProviderLimitState {
            exhausted: true,
            ..Default::default()
        },
        ..Default::default()
    });
    let mut app = harness(state);
    requests(&mut app);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "inspector-routing-pill" },
            { "op": "wait", "seconds": 1 }
        ]),
    );
    let row = texts_under(&mut app, &gemini().0);
    assert!(row.contains("At limit"), "{row}");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": gemini().0 },
            { "op": "wait", "seconds": 1 },
            { "op": "assert_absent", "test_id": "model-apply-next" }
        ]),
    );
    assert!(requests(&mut app).is_empty());
}

#[test]
fn a_picked_model_is_marked_and_can_return_to_the_routing_default() {
    let mut state = inspecting("t3");
    state.apply_orch_event(OrchEvent::ModelChanged {
        task_id: "t3".into(),
        change: switched("c1", true, RECENT),
    });
    let mut app = harness(state);
    requests(&mut app);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "inspector-model-pinned" },
            { "op": "click", "test_id": "inspector-routing-pill" },
            { "op": "wait", "seconds": 1 },
            { "op": "click", "test_id": "model-default" },
            { "op": "wait", "seconds": 1 },
            { "op": "click", "test_id": "model-apply-next" }
        ]),
    );
    let command = TaskCommand::SwitchModel {
        task_id: "t3".into(),
        body: SwitchTaskModelBody::default(),
    };
    assert_eq!(requests(&mut app), [command.into()]);
}

#[test]
fn the_transcript_shows_where_the_model_changed_and_who_wrote_each_reply() {
    let mut state = inspecting("t3");
    state.apply_action(UiAction::OpenThreadCard("t3".into()));
    let task = state.task_by_id("t3").unwrap().clone();
    let reply = |id: &str, created_at: &str| OrchTaskMessage {
        id: id.into(),
        task_id: "t3".into(),
        role: "assistant".into(),
        content: id.into(),
        created_at: created_at.into(),
        ..Default::default()
    };
    state.apply_task_detail(TaskDetailResponse {
        task,
        messages: vec![
            reply("m1", "2027-01-15T07:10:00Z"),
            reply("m2", "2027-01-15T07:30:00Z"),
        ],
        model_changes: vec![switched("c1", true, "2027-01-15T07:20:00Z")],
        ..Default::default()
    });
    state.apply_action(roger_core::InspectorAction::OpenSteps("t3".into()).into());
    let mut app = harness(state);
    app.set_viewport(Size::new(1440.0, 1600.0));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "card-model-change-c1", "label_contains": "Switched from" },
            { "op": "assert_node", "test_id": "card-message-model-m1", "label_contains": "Sonnet" },
            { "op": "assert_node", "test_id": "card-message-model-m2", "label_contains": "Neon" }
        ]),
    );
    shots(&mut app, "model-transcript");
    let tree = app.render_frame().unwrap().ui_tree;
    let top = |id: &str| tree.find_by_test_id(id).unwrap().bounds.y;
    assert!(top("card-message-m1") < top("card-model-change-c1"));
    assert!(top("card-model-change-c1") < top("card-message-m2"));
}

#[test]
fn fixing_the_classification_is_still_reachable_from_the_chip() {
    let mut app = harness(inspecting("t1"));
    requests(&mut app);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "inspector-routing-pill" },
            { "op": "wait", "seconds": 1 },
            { "op": "click", "test_id": "model-fix" },
            { "op": "wait", "seconds": 1 },
            { "op": "assert_node", "test_id": "dock-flag-submit" },
            { "op": "press_key", "key": "Escape" },
            { "op": "wait", "seconds": 1 },
            { "op": "assert_absent", "test_id": "dock-flag-submit" },
            { "op": "assert_node", "test_id": "thread-inspector" }
        ]),
    );
    assert!(requests(&mut app).is_empty());
}

fn thread_card_state(task_id: &str) -> AppState {
    let mut state = loaded();
    for task in &mut state.tasks {
        task.routing_slot = Some(RoutingSlot::Medium);
    }
    state.features.settings.models = Some(IntegrationsModelsResponse {
        claude_code: ProviderModelsGroup {
            available: true,
            ..Default::default()
        },
        antigravity: ProviderModelsGroup {
            available: true,
            ..Default::default()
        },
        ..Default::default()
    });
    state.apply_action(UiAction::OpenThreadCard(task_id.into()));
    state.take_effects();
    state
}

#[test]
fn a_running_thread_card_header_switches_models_mid_flight() {
    let mut app = harness(thread_card_state("t1"));
    requests(&mut app);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "card-model-flag", "label_contains": "claude-sonnet" },
            { "op": "click", "test_id": "card-model-flag" },
            { "op": "wait", "seconds": 1 },
            { "op": "assert_node", "test_id": "model-active-preset", "label_contains": "Active preset" },
            { "op": "assert_node", "test_id": "model-current", "checked": true }
        ]),
    );
    shots(&mut app, "card-model-menu");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": gemini().0 },
            { "op": "wait", "seconds": 1 },
            { "op": "assert_node", "test_id": "model-apply-next", "label_contains": "After this turn" },
            { "op": "assert_node", "test_id": "model-apply-now", "label_contains": "Stop and switch now" }
        ]),
    );
    shots(&mut app, "card-model-menu-apply");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "model-back" },
            { "op": "wait", "seconds": 1 },
            { "op": "assert_node", "test_id": "model-current" },
            { "op": "click", "test_id": gemini().0 },
            { "op": "wait", "seconds": 1 },
            { "op": "click", "test_id": "model-apply-now" }
        ]),
    );
    let command = TaskCommand::SwitchModel {
        task_id: "t1".into(),
        body: SwitchTaskModelBody {
            agent_id: Some("agy".into()),
            model: Some(gemini().1),
            when: ModelSwitchWhen::Now,
            continue_last: true,
        },
    };
    assert_eq!(requests(&mut app), [command.clone().into()]);

    let mut updated = app.state().task_by_id("t1").unwrap().clone();
    updated.agent_id = "agy".into();
    updated.model = gemini().1;
    let reply = SwitchTaskModelResponse {
        task: updated,
        change: Some(switched("c1", true, RECENT)),
    };
    app.state_mut().apply_response(
        &command.into(),
        ApiResponse::Task(TaskReply::SwitchModel(Box::new(reply))),
    );
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "card-model-flag", "label_contains": "Neon" },
            { "op": "assert_node", "test_id": "card-model-pinned" }
        ]),
    );
}

#[test]
fn a_running_thread_card_header_queues_next_turn_and_shows_next_badge() {
    let mut app = harness(thread_card_state("t1"));
    requests(&mut app);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "card-model-flag" },
            { "op": "wait", "seconds": 1 },
            { "op": "click", "test_id": gemini().0 },
            { "op": "wait", "seconds": 1 },
            { "op": "click", "test_id": "model-apply-next" }
        ]),
    );
    let command = TaskCommand::SwitchModel {
        task_id: "t1".into(),
        body: SwitchTaskModelBody {
            agent_id: Some("agy".into()),
            model: Some(gemini().1),
            when: ModelSwitchWhen::NextTurn,
            continue_last: false,
        },
    };
    assert_eq!(requests(&mut app), [command.clone().into()]);

    let task = app.state().task_by_id("t1").unwrap().clone();
    let reply = SwitchTaskModelResponse {
        task,
        change: Some(switched("c1", false, RECENT)),
    };
    app.state_mut().apply_response(
        &command.into(),
        ApiResponse::Task(TaskReply::SwitchModel(Box::new(reply))),
    );
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "card-model-next", "label_contains": "next:" }
        ]),
    );
}

fn with_outdated_worker(active_slots: usize) -> AppState {
    let mut state = with_usage_and_load();
    state.workers[0].update_available = true;
    state.workers[0].telemetry.active_slots = active_slots;
    state
}

fn open_workers_popover(state: AppState) -> TestHarness<impl ViewRenderer> {
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "dock-workers-pill" },
            { "op": "wait", "seconds": 1 }
        ]),
    );
    app.take_effects();
    app
}

fn assert_inside_popover(app: &mut TestHarness<impl ViewRenderer>, ids: &[&str]) {
    let nodes = app.render_frame().unwrap().ui_tree.nodes;
    let bounds = |id: &str| {
        nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("{id} is on screen"))
            .bounds
    };
    let popover = bounds("dock-compute");
    assert!(popover.y >= 0.0 && popover.bottom() <= 900.0, "{popover:?}");
    for id in ids {
        let inside = bounds(id);
        assert!(
            inside.x >= popover.x && inside.right() <= popover.right(),
            "{id} {inside:?} leaves {popover:?}"
        );
    }
}

#[test]
fn an_idle_outdated_worker_updates_on_one_click_in_the_popover() {
    let mut app = open_workers_popover(with_outdated_worker(0));
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "dock-worker-update-w1", "label_contains": "Update" },
            { "op": "assert_absent", "test_id": "dock-worker-force-w1" }
        ]),
    );
    assert_inside_popover(&mut app, &["dock-worker-update-w1"]);
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "dock-worker-update-w1" }]),
    );
    assert_eq!(
        requests(&mut app),
        [WorkerCommand::Upgrade { id: "w1".into() }.into()]
    );
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "dock-compute" }]),
    );
}

#[test]
fn a_busy_outdated_worker_is_forced_only_after_confirming() {
    let mut app = open_workers_popover(with_outdated_worker(1));
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "dock-worker-update-w1" },
            { "op": "click", "test_id": "dock-worker-force-w1" },
            { "op": "assert_node", "test_id": "dock-worker-confirm-w1", "label_contains": "Interrupts 1 running thread" },
            { "op": "assert_node", "test_id": "dock-compute" }
        ]),
    );
    assert_eq!(requests(&mut app), []);
    assert_inside_popover(
        &mut app,
        &[
            "dock-worker-force-confirm-w1",
            "dock-worker-force-cancel-w1",
        ],
    );
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "dock-worker-force-cancel-w1" },
            { "op": "assert_absent", "test_id": "dock-worker-confirm-w1" },
            { "op": "assert_node", "test_id": "dock-compute" }
        ]),
    );
    assert_eq!(requests(&mut app), []);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "dock-worker-force-w1" },
            { "op": "click", "test_id": "dock-worker-force-confirm-w1" },
            { "op": "assert_node", "test_id": "dock-compute" }
        ]),
    );
    assert_eq!(
        requests(&mut app),
        [WorkerCommand::ForceUpgrade { id: "w1".into() }.into()]
    );
}

#[test]
fn the_popover_offers_an_update_only_where_one_can_start() {
    let buttons = json!([
        { "op": "assert_absent", "test_id": "dock-worker-update-w1" },
        { "op": "assert_absent", "test_id": "dock-worker-force-w1" }
    ]);
    let mut app = open_workers_popover(with_usage_and_load());
    run(&mut app, buttons.clone());

    let mut offline = with_outdated_worker(0);
    offline.workers[0].status = WorkerNodeStatus::Offline;
    run(&mut open_workers_popover(offline), buttons.clone());

    for (update, said) in [
        (WorkerUpdateState::Uploading, "Uploading"),
        (WorkerUpdateState::Building, "Building"),
        (WorkerUpdateState::Restarting, "Restarting"),
        (WorkerUpdateState::Unsupported, "Update by hand"),
    ] {
        let mut state = with_outdated_worker(1);
        state.workers[0].update_status.state = update;
        let mut app = open_workers_popover(state);
        run(
            &mut app,
            json!([{ "op": "assert_node", "test_id": "dock-worker-update-state-w1", "label_contains": said }]),
        );
        run(&mut app, buttons.clone());
    }

    let mut failed = with_outdated_worker(0);
    failed.workers[0].update_status.state = WorkerUpdateState::Failed;
    failed.workers[0].update_status.error = Some(
        "Could not send the update to studio: the connection was refused by the worker".into(),
    );
    let mut app = open_workers_popover(failed);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "dock-worker-update-state-w1", "label_contains": "connection was refused" },
            { "op": "assert_node", "test_id": "dock-worker-update-w1" }
        ]),
    );
    assert_inside_popover(
        &mut app,
        &["dock-worker-update-state-w1", "dock-worker-update-w1"],
    );

    let mut waiting = with_outdated_worker(0);
    waiting.workers[0].update_status.state = WorkerUpdateState::WaitingForIdle;
    let mut app = open_workers_popover(waiting);
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "dock-worker-update-state-w1", "label_contains": "Waiting for idle" },
            { "op": "assert_node", "test_id": "dock-worker-force-w1" }
        ]),
    );
}

fn send_from_open_card(app: &mut TestHarness<impl ViewRenderer>, task: &str, text: &str) {
    let field = roger_state::features::composer::composer_field(task);
    run(
        app,
        json!([
            { "op": "click", "test_id": field },
            { "op": "type_text", "text": text },
            { "op": "click", "test_id": format!("{field}-send") }
        ]),
    );
    assert!(matches!(
        requests(app).as_slice(),
        [ApiCommand::Task(TaskCommand::Send { task_id, body })]
            if task_id == task && body.content == text
    ));
    assert_eq!(app.state().field_text(&field), "");
}

#[test]
fn a_failed_card_sends_a_prompt_and_gets_it_back_when_refused() {
    let mut app = harness(loaded());
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "dock-view-failed" },
            { "op": "click", "test_id": "task-row-t4" },
            { "op": "assert_node", "test_id": "card-follow-up" },
            { "op": "assert_node", "test_id": "failed-retry" }
        ]),
    );
    requests(&mut app);
    shots(&mut app, "failed-card-follow-up");
    send_from_open_card(&mut app, "t4", "Rebase and push again");

    let command = TaskCommand::Send {
        task_id: "t4".into(),
        body: SendTaskMessageBody {
            content: "Rebase and push again".into(),
            attachments: Vec::new(),
            requested_node_id: None,
        },
    };
    app.state_mut()
        .apply_failure(&command.into(), &ApiError::local("No machine is free"));
    let field = roger_state::features::composer::composer_field("t4");
    assert_eq!(app.state().field_text(&field), "Rebase and push again");
}

#[test]
fn a_permission_card_sends_a_prompt_into_its_thread() {
    let mut state = loaded();
    state.apply_server_event(ServerEvent::PermissionRequested(PermissionRequestEvent {
        id: "perm1".into(),
        chat_id: "t1".into(),
        title: "Run the upload tests".into(),
        ..Default::default()
    }));
    let mut app = harness(state);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "task-row-t1" },
            { "op": "assert_node", "test_id": "perm-title" },
            { "op": "assert_node", "test_id": "card-follow-up" }
        ]),
    );
    requests(&mut app);
    shots(&mut app, "permission-card-follow-up");
    send_from_open_card(&mut app, "t1", "Skip the slow ones");
}

#[test]
fn a_thread_queued_for_a_worker_shows_that_workers_pill() {
    let mut state = loaded();
    state.workers = vec![WorkerNodeView {
        id: "w1".into(),
        name: "Mac Mini".into(),
        status: WorkerNodeStatus::Online,
        ..Default::default()
    }];
    state.features.settings.hub.workers = vec![HubWorkerView {
        id: "w2".into(),
        name: "omarchy".into(),
        ..Default::default()
    }];
    for task in &mut state.tasks {
        match task.id.as_str() {
            "t2" => task.requested_node_id = Some("w1".into()),
            "t3" => task.node_id = Some("w2".into()),
            _ => {}
        }
    }
    let mut app = harness(state);
    let tree = app.dump_tree().unwrap();
    assert!(tree.contains("badge \"Mac Mini\""), "{tree}");
    assert!(tree.contains("badge \"omarchy\""), "{tree}");
    shots(&mut app, "dock-worker-pills");
}
