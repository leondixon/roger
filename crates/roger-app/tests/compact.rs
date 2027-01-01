#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{ResolvedTokens, Size, TextMeasurer, ViewMode};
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

fn app(width: f32, height: f32) -> TestHarness<impl ViewRenderer> {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    let mut app = TestHarness::new(state, TokenStore::embedded(), renderer()).unwrap();
    app.set_viewport(Size::new(width, height));
    app
}

fn run(app: &mut TestHarness<impl ViewRenderer>, steps: Value) {
    app.run_script_json(&steps.to_string()).unwrap();
}

fn add_terminal_card(app: &mut TestHarness<impl ViewRenderer>) {
    let card = TerminalCard {
        id: "t1".into(),
        target: TerminalTarget::Local,
        title: Some("gcloud login".into()),
        origin: TerminalCardOrigin::Agent,
        source_task_id: Some("otask_1".into()),
        state: TerminalCardStatus::Live {
            terminal_id: "term_t1".into(),
        },
        created_at: "2026-12-28T10:00:00Z".into(),
        ..Default::default()
    };
    app.state_mut()
        .apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::TerminalCardUpdated {
                update: TerminalCardUpdate {
                    card_id: card.id.clone(),
                    card: Some(Box::new(card)),
                },
            },
        ));
    app.state_mut()
        .apply_server_event(ServerEvent::TerminalOutput {
            id: "term_t1".into(),
            data_b64: "aGVsbG8NCg==".into(),
        });
}

fn bounds(app: &mut TestHarness<impl ViewRenderer>, test_id: &str) -> roger_core::Rect {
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
fn compact_tab_bar_has_five_thumb_sized_tabs_and_switches_surface() {
    let mut app = app(390.0, 844.0);
    add_terminal_card(&mut app);
    for tab in ["threads", "cards", "orbit", "linear", "more"] {
        let rect = bounds(&mut app, &format!("compact-tab-{tab}"));
        assert!(rect.height >= 44.0, "{tab} is {}pt tall", rect.height);
        assert!(rect.x >= 0.0 && rect.x + rect.width <= 390.0);
    }
    run(
        &mut app,
        json!([
            { "op": "assert_node", "test_id": "compact-tab-threads", "selected": true },
            { "op": "click", "test_id": "compact-tab-more" },
            { "op": "assert_node", "test_id": "compact-tab-more", "selected": true },
            { "op": "assert_node", "test_id": "compact-more" },
            { "op": "click", "test_id": "compact-tab-cards" },
            { "op": "assert_absent", "test_id": "compact-more" },
            { "op": "assert_node", "test_id": "deck-header" }
        ]),
    );
}

#[test]
fn compact_card_fills_the_width() {
    let mut app = app(390.0, 844.0);
    add_terminal_card(&mut app);
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "compact-tab-cards" }]),
    );
    let header = bounds(&mut app, "deck-header");
    assert!(
        header.width >= 390.0 - 16.0,
        "deck header is {}pt",
        header.width
    );
}

#[test]
fn compact_terminal_card_has_a_key_bar() {
    let mut app = app(390.0, 844.0);
    add_terminal_card(&mut app);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "compact-tab-cards" },
            { "op": "assert_node", "test_id": "terminal-key-esc" },
            { "op": "assert_node", "test_id": "terminal-key-tab" },
            { "op": "assert_node", "test_id": "terminal-key-ctrl-c" },
            { "op": "assert_node", "test_id": "terminal-key-up" }
        ]),
    );
}

#[test]
fn regular_layout_has_no_tab_bar() {
    let mut app = app(1280.0, 820.0);
    run(
        &mut app,
        json!([
            { "op": "assert_absent", "test_id": "compact-tab-bar" },
            { "op": "assert_absent", "test_id": "compact-top-strip" },
            { "op": "assert_node", "test_id": "titlebar" }
        ]),
    );
}

#[test]
fn compact_picker_offers_the_hub_and_its_workers_to_a_phone() {
    let mut app = app(390.0, 844.0);
    app.state_mut().this_machine = HubInfo {
        hub: true,
        name: "pi".into(),
        ..Default::default()
    };
    app.state_mut()
        .apply_server_event(ServerEvent::HubWorkersUpdated(HubWorkersResponse {
            hub_name: "pi".into(),
            reachable: true,
            as_of: None,
            held: Vec::new(),
            workers: vec![
                HubWorkerView {
                    id: "node_studio".into(),
                    name: "Studio".into(),
                    status: WorkerNodeStatus::Online,
                    enabled: true,
                    active_slots: 1,
                    max_slots: 4,
                    ..Default::default()
                },
                HubWorkerView {
                    id: "node_omarchy".into(),
                    name: "omarchy".into(),
                    status: WorkerNodeStatus::Offline,
                    enabled: true,
                    max_slots: 2,
                    ..Default::default()
                },
            ],
        }));
    assert!(app.state().workers.is_empty());
    app.state_mut().settings = Some(AppSettings {
        node_routing_excluded_nodes: vec!["local".into()],
        ..Default::default()
    });

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "compact-new-thread" },
            { "op": "click", "test_id": "new-thread-more-options" },
            { "op": "click", "test_id": "launcher-node" },
            { "op": "assert_node", "test_id": "launcher-node-auto" },
            { "op": "assert_node", "test_id": "launcher-node-local", "label_contains": "pi (hub)" },
            { "op": "assert_absent", "test_id": "launcher-node-local-badge" },
            { "op": "assert_absent", "test_id": "launcher-node-hub" },
            { "op": "assert_node", "test_id": "launcher-node-node_studio", "label_contains": "Studio" },
            { "op": "assert_node", "test_id": "launcher-node-node_omarchy", "label_contains": "omarchy" },
            { "op": "click", "test_id": "launcher-node-node_studio" }
        ]),
    );
    assert_eq!(
        app.state().features.composer.node_id.as_deref(),
        Some("node_studio")
    );
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "launcher-node", "label_contains": "Studio" }]),
    );
}

fn thread(id: &str, title: &str, status: OrchTaskStatus) -> OrchTask {
    OrchTask {
        id: id.into(),
        title: title.into(),
        goal: title.into(),
        status,
        created_at: "2026-12-28T10:00:00Z".into(),
        updated_at: "2026-12-28T10:00:00Z".into(),
        ..Default::default()
    }
}

fn arrive(app: &mut TestHarness<impl ViewRenderer>, task: OrchTask) {
    app.state_mut()
        .apply_server_event(ServerEvent::OrchestratorEvent(OrchEvent::TaskCreated {
            task,
        }));
}

#[test]
fn tapping_a_thread_on_a_phone_shows_its_card() {
    for (width, height) in [(390.0, 844.0), (320.0, 568.0)] {
        let mut app = app(width, height);
        for id in ["otask_1", "otask_2"] {
            arrive(&mut app, thread(id, id, OrchTaskStatus::Running));
        }
        run(
            &mut app,
            json!([
                { "op": "assert_node", "test_id": "compact-tab-threads", "selected": true },
                { "op": "click", "test_id": "task-row-otask_1" },
                { "op": "assert_node", "test_id": "compact-tab-cards", "selected": true },
                { "op": "assert_node", "test_id": "deck-header" }
            ]),
        );
        assert_eq!(app.state().selected_deck_card().unwrap().task_id, "otask_1");
    }
}

#[test]
fn open_on_the_started_thread_notice_shows_its_card() {
    let mut app = app(390.0, 844.0);
    let state = app.state_mut();
    state.chat = Some(Chat {
        id: "chat_roger".into(),
        ..Default::default()
    });
    state.apply_action(roger_core::ShellAction::OpenNewThread.into());
    state.apply_action(roger_core::UiAction::ComposerInput("Share button".into()));
    state.apply_action(roger_core::UiAction::SubmitComposer);
    arrive(&mut app, thread("otask_1", "Share button", OrchTaskStatus::Running));
    let toast = app.state().features.shell.toasts.last().unwrap();
    assert_eq!(toast.message, "Started thread: Share button");
    let open = toast.action.as_ref().unwrap().action.as_ref().clone();
    app.state_mut().apply_action(open);
    run(
        &mut app,
        json!([{ "op": "assert_node", "test_id": "compact-tab-cards", "selected": true }]),
    );
    assert_eq!(app.state().selected_deck_card().unwrap().task_id, "otask_1");
}

#[test]
fn phone_settings_say_what_is_managed_on_the_mac() {
    let mut app = app(390.0, 844.0);
    app.state_mut().access = roger_state::ClientAccess::PairedDevice;
    for section in ["mcp", "workers"] {
        let section = roger_core::SettingsSection::ALL
            .into_iter()
            .find(|known| known.id().starts_with(section))
            .unwrap();
        app.state_mut()
            .apply_action(roger_core::UiAction::OpenSettings(section));
        run(
            &mut app,
            json!([
                { "op": "assert_node", "test_id": "settings-mac-only", "label_contains": "on your Mac" },
                { "op": "assert_absent", "test_id": "mcp-empty" }
            ]),
        );
    }
}

#[test]
fn a_paused_thread_opens_its_pop_up_over_the_list() {
    let mut app = app(390.0, 844.0);
    arrive(&mut app, thread("otask_1", "Share button", OrchTaskStatus::Paused));
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "task-row-otask_1" },
            { "op": "assert_node", "test_id": "compact-tab-threads", "selected": true },
            { "op": "assert_node", "test_id": "paused-close" }
        ]),
    );
}
