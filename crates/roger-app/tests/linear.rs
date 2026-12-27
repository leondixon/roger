#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{LinearAction, ResolvedTokens, Size, TextMeasurer, UiAction, ViewMode};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::{AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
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

fn issue(
    number: u8,
    title: &str,
    state: (&str, &str),
    priority: (u8, &str),
) -> LinearAssignedIssue {
    LinearAssignedIssue {
        id: format!("lin-{number}"),
        identifier: format!("ORC-{number}"),
        title: title.into(),
        url: format!("https://linear.app/orchard/issue/ORC-{number}"),
        state: LinearIssueState {
            name: state.0.into(),
            state_type: state.1.into(),
            ..Default::default()
        },
        priority: priority.0,
        priority_label: priority.1.into(),
        ..Default::default()
    }
}

fn issues() -> Vec<LinearAssignedIssue> {
    let doing = ("In Progress", "started");
    let todo = ("Todo", "unstarted");
    let mut issues = vec![
        issue(1, "Retry failed uploads", doing, (2, "High")),
        issue(2, "Add pagination to the orders list", todo, (3, "Medium")),
        issue(3, "Rotate the signing keys", todo, (1, "Urgent")),
        issue(
            4,
            "Document the webhooks",
            ("Backlog", "backlog"),
            (4, "Low"),
        ),
    ];
    issues[1].relations = vec![LinearIssueRelation {
        id: "r1".into(),
        relation_type: "blocked_by".into(),
        issue_identifier: "ORC-1".into(),
        ..Default::default()
    }];
    issues[0].project = Some(LinearIssueProject {
        id: "shop".into(),
        name: "Storefront".into(),
        initiatives: vec![LinearIssueRef {
            id: "rel".into(),
            name: "Reliability".into(),
        }],
    });
    issues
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
    state.chat = Some(Chat {
        id: "chat_main".into(),
        project_id: Some("p1".into()),
        ..Default::default()
    });
    state.now_ms = 1_800_000_000_000;
    state
}

fn loaded() -> AppState {
    let mut state = live();
    state.linear_issues = issues();
    state.features.linear.loaded_at_ms = state.now_ms - 120_000;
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

fn drain(app: &mut TestHarness<impl ViewRenderer>) {
    // why: the window applies them all to the frame on screen, with none drawn in between.
    let frame = app.render_frame().unwrap();
    for effect in app.state_mut().take_effects() {
        if let BackendEffect::Ui(command) = effect {
            app.ui_mut().command(command, &frame);
        }
    }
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

fn answer(app: &mut TestHarness<impl ViewRenderer>, to: LinearCommand, reply: LinearReply) {
    app.state_mut()
        .apply_response(&ApiCommand::Linear(to), ApiResponse::Linear(reply));
}

#[test]
fn issues_are_grouped_filtered_folded_and_the_pane_collapses() {
    let mut app = harness(loaded());
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "linear-pane", "label_contains": "My Linear issues" },
            { "op": "assert_node", "test_id": "linear-group-in_progress" },
            { "op": "assert_node", "test_id": "linear-issue-orc-2", "label_contains": "Add pagination" },
            { "op": "assert_absent", "test_id": "linear-issue-orc-4" },
            { "op": "click", "test_id": "linear-group-backlog" },
            { "op": "assert_node", "test_id": "linear-issue-orc-4" },
            { "op": "hover", "test_id": "linear-issue-orc-3" }
        ]),
    );
    shots(&mut app, "linear-pane");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "linear-ready-filter" },
            { "op": "assert_absent", "test_id": "linear-issue-orc-2" },
            { "op": "assert_node", "test_id": "linear-issue-orc-3" },
            { "op": "click", "test_id": "linear-ready-filter" },
            { "op": "click", "test_id": "linear-filter-btn" },
            { "op": "assert_node", "test_id": "linear-filter-me" },
            { "op": "click", "test_id": "linear-filter-project-shop" },
            { "op": "assert_node", "test_id": "linear-filter-project-shop" },
            { "op": "assert_node", "test_id": "linear-filter-btn", "label_contains": "1 active" },
            { "op": "assert_absent", "test_id": "linear-issue-orc-3" }
        ]),
    );
    shots(&mut app, "linear-filters");
    run(
        &mut app,
        json!([
            { "op": "press_key", "key": "Escape" },
            { "op": "assert_absent", "test_id": "linear-filter-me" },
            { "op": "click", "test_id": "linear-filter-btn" },
            { "op": "click", "test_id": "linear-filter-clear" },
            { "op": "assert_node", "test_id": "linear-issue-orc-3" },
            { "op": "click", "test_id": "linear-filter-all" },
            { "op": "assert_absent", "test_id": "linear-filter-me" },
            { "op": "assert_node", "test_id": "linear-pane", "label_contains": "All Linear issues" },
            { "op": "assert_node", "test_id": "linear-loading" },
            { "op": "click", "test_id": "linear-pane-close" },
            { "op": "assert_absent", "test_id": "linear-pane" },
            { "op": "click", "test_id": "linear-pill" },
            { "op": "assert_node", "test_id": "linear-pane" }
        ]),
    );
    assert_eq!(
        app.state().prefs.linear_pane.assignee.as_deref(),
        Some("all")
    );
    assert!(!app.state().prefs.linear_pane.pane_collapsed);
}

#[test]
fn a_narrow_window_opens_the_pane_over_the_work() {
    let mut app = harness(loaded());
    app.set_viewport(Size::new(900.0, 800.0));
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "linear-pane" },
            { "op": "click", "test_id": "linear-pill" },
            { "op": "assert_node", "test_id": "linear-pane" }
        ]),
    );
    shots(&mut app, "linear-narrow");
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "linear-pane-close" },
            { "op": "assert_absent", "test_id": "linear-pane" }
        ]),
    );
}

#[test]
fn a_ticket_is_read_and_started_from_its_row() {
    let mut app = harness(loaded());
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "linear-issue-orc-3" },
            { "op": "assert_node", "test_id": "linear-issue-status", "label_contains": "Loading description" },
            { "op": "assert_node", "test_id": "linear-issue-open" }
        ]),
    );
    shots(&mut app, "linear-issue-loading");
    let detail = LinearIssue {
        id: "lin-3".into(),
        identifier: "ORC-3".into(),
        title: "Rotate the signing keys".into(),
        description: "The keys are a year old.\n\n- Create a new pair\n- Publish it".into(),
        status: "Todo".into(),
        priority: "Urgent".into(),
        assignee: "Ada".into(),
        labels: vec!["security".into(), "ops".into()],
        url: "https://linear.app/orchard/issue/ORC-3".into(),
        ..Default::default()
    };
    answer(
        &mut app,
        LinearCommand::Issue { id: "ORC-3".into() },
        LinearReply::Issue(Box::new(LinearIssueResponse { issue: detail })),
    );
    shots(&mut app, "linear-issue");
    let open = app.click_test_id("linear-issue-open").unwrap();
    assert_eq!(
        open,
        Some(UiAction::Native(roger_core::NativeAction::OpenExternal(
            "https://linear.app/orchard/issue/ORC-3".into()
        )))
    );
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "linear-issue-start" }]),
    );
    drain(&mut app);
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "linear-issue-start" },
            { "op": "type_text", "text": "Start with the staging keys" }
        ]),
    );
    shots(&mut app, "linear-attached");
    assert_eq!(
        app.focus().focused_test_id.as_deref(),
        Some("launcher-input")
    );
    assert_eq!(app.state().composer_text, "Start with the staging keys");
    let extras = &app.state().features.composer.extras["launcher"];
    assert_eq!(extras.context[0].ref_id, "ORC-3");
}

#[test]
fn a_ticket_with_a_thread_opens_it() {
    let mut state = loaded();
    state.tasks = vec![OrchTask {
        id: "t1".into(),
        title: "Uploads".into(),
        work_key: Some("ORC-1".into()),
        status: OrchTaskStatus::Running,
        ..Default::default()
    }];
    let mut app = harness(state);
    run(
        &mut app,
        json!([{ "op": "hover", "test_id": "linear-issue-orc-1" }]),
    );
    shots(&mut app, "linear-linked");
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "linear-issue-orc-1" }]),
    );
    assert_eq!(app.state().selected_task_id.as_deref(), Some("t1"));
}

fn failed(app: &mut TestHarness<impl ViewRenderer>, code: &str) {
    let mut error = roger_state::client::ApiError::local("502 from api.linear.app");
    error.data = json!({ "code": code });
    let command = LinearCommand::Assigned {
        assignee: LinearIssueScope::Me,
    };
    app.state_mut()
        .apply_failure(&ApiCommand::Linear(command), &error);
}

#[test]
fn every_way_the_list_can_be_missing_is_said() {
    let mut app = harness(live());
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "linear-loading" }]),
    );
    shots(&mut app, "linear-loading");
    for (code, title, name) in [
        ("not_configured", "Connect Linear", "linear-unconnected"),
        ("auth", "Linear rejected the API key", "linear-rejected"),
        (
            "rate_limited",
            "Linear rate limit reached",
            "linear-limited",
        ),
        ("upstream", "Couldn’t load Linear issues", "linear-upstream"),
    ] {
        failed(&mut app, code);
        run(
            &mut app,
            json!([{ "op": "assert_node", "test_id": "linear-message", "label_contains": title }]),
        );
        shots(&mut app, name);
    }
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "linear-retry" }]),
    );
    assert!(app.state().linear_loading());
    answer(
        &mut app,
        LinearCommand::Assigned {
            assignee: LinearIssueScope::Me,
        },
        LinearReply::Assigned(Box::default()),
    );
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "linear-message", "label_contains": "No open issues assigned to you" }]),
    );
    shots(&mut app, "linear-empty");

    let mut stale = harness(loaded());
    failed(&mut stale, "upstream");
    run(
        &mut stale,
        json!([
            { "op": "assert_node", "test_id": "linear-notice", "label_contains": "Couldn’t refresh Linear issues." },
            { "op": "assert_node", "test_id": "linear-issue-orc-1" }
        ]),
    );
    shots(&mut stale, "linear-stale");
}

fn candidate(number: u8, title: &str, readiness: TicketReadiness) -> TicketWaveCandidate {
    TicketWaveCandidate {
        identifier: format!("ORC-{number}"),
        id: format!("lin-{number}"),
        title: title.into(),
        url: format!("https://linear.app/orchard/issue/ORC-{number}"),
        priority: 2,
        priority_label: "High".into(),
        target_project_id: Some("p1".into()),
        target_project_name: Some("Orchard".into()),
        readiness,
        ..Default::default()
    }
}

fn wave() -> TicketWaveResponse {
    let ready = TicketReadiness::Ready;
    let mut chained = candidate(
        2,
        "Add pagination to the orders list",
        TicketReadiness::Staged,
    );
    chained.wave = 1;
    chained.blocked_by_keys = vec!["ORC-1".into()];
    let mut blocked = candidate(5, "Ship the new receipts", TicketReadiness::BlockedInLinear);
    blocked.blocked_by_keys = vec!["ORC-9".into()];
    let mut held = candidate(6, "Speed up the search", TicketReadiness::Held);
    held.active_thread_ids = vec!["t9".into()];
    let mut first = candidate(3, "Rotate the signing keys", ready);
    first.priority = 1;
    first.priority_label = "Urgent".into();
    TicketWaveResponse {
        configured: true,
        candidates: vec![
            first,
            candidate(1, "Retry failed uploads", ready),
            chained,
            blocked,
            held,
        ],
        ..Default::default()
    }
}

fn waves() -> LinearCommand {
    LinearCommand::TicketWaves {
        assignee: Some(LinearIssueScope::Me),
        force: true,
    }
}

fn item(number: u8, allow_multiple: bool) -> TicketBatchSpawnItem {
    TicketBatchSpawnItem {
        identifier: format!("ORC-{number}"),
        project_id: Some("p1".into()),
        allow_multiple,
        ..Default::default()
    }
}

#[test]
fn a_wave_queues_the_tickets_that_are_ticked_and_nothing_else() {
    let mut app = harness(loaded());
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "linear-suggest-wave" },
            { "op": "assert_node", "test_id": "ticket-wave-empty", "label_contains": "Analyzing" },
            { "op": "assert_node", "test_id": "ticket-wave-queue", "label_contains": "Select tickets" }
        ]),
    );
    shots(&mut app, "wave-loading");
    answer(
        &mut app,
        waves(),
        LinearReply::TicketWaves(Box::new(wave())),
    );
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "ticket-wave-queue", "label_contains": "Queue 2 tickets" },
            { "op": "click", "test_id": "ticket-wave-item-orc-1" },
            { "op": "assert_node", "test_id": "ticket-wave-queue", "label_contains": "Queue 1 ticket" },
            { "op": "click", "test_id": "ticket-wave-item-orc-2" },
            { "op": "click", "test_id": "ticket-wave-blocked" },
            { "op": "click", "test_id": "ticket-wave-held" },
            { "op": "click", "test_id": "ticket-wave-extra-orc-6" },
            { "op": "assert_node", "test_id": "ticket-wave-queue", "label_contains": "Queue 3 tickets" }
        ]),
    );
    shots(&mut app, "wave");
    let queued = app.click_test_id("ticket-wave-queue").unwrap();
    assert_eq!(
        queued,
        Some(
            LinearAction::QueueWave {
                items: vec![item(3, false), item(2, false), item(6, true)],
                serialize_related: true,
            }
            .into()
        )
    );
    assert!(app.state().features.linear.wave.manager.is_spawning);
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "ticket-wave-queue", "label_contains": "Queueing" }]),
    );
    shots(&mut app, "wave-queueing");
    assert_eq!(app.click_test_id("ticket-wave-queue").unwrap(), None);
}

#[test]
fn escape_closes_the_wave_and_its_failures_are_shown() {
    let mut app = harness(loaded());
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "linear-suggest-wave" }]),
    );
    answer(
        &mut app,
        waves(),
        LinearReply::TicketWaves(Box::default()),
    );
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "ticket-wave-empty", "label_contains": "Connect Linear in Settings" }]),
    );
    shots(&mut app, "wave-unconnected");
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "ticket-wave-refresh" }]),
    );
    app.state_mut().apply_failure(
        &ApiCommand::Linear(waves()),
        &roger_state::client::ApiError::local("Linear did not answer"),
    );
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "ticket-wave-error", "label_contains": "Linear did not answer" }]),
    );
    shots(&mut app, "wave-error");
    run(
        &mut app,
        json!([
            { "op": "press_key", "key": "Escape" },
            { "op": "assert_absent", "test_id": "ticket-wave-card" }
        ]),
    );
}
