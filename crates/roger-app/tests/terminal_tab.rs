#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{CanvasMode, ResolvedTokens, Size, TextMeasurer, UiAction, ViewMode};
use roger_kit::Interaction;
use roger_protocol::*;
use roger_state::{AppState, BackendEffect, ConnectionStatus, DeckCardKind, DEFAULT_BACKEND_URL};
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

fn worker(id: &str, name: &str, status: WorkerNodeStatus) -> WorkerNodeView {
    WorkerNodeView {
        id: id.into(),
        name: name.into(),
        enabled: true,
        status,
        capabilities: WorkerCapabilities {
            supports_terminal: true,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn live() -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.workers = vec![
        worker("w_mini", "Mac Mini", WorkerNodeStatus::Online),
        worker("w_omarchy", "omarchy", WorkerNodeStatus::Online),
        worker("w_build", "build-box", WorkerNodeStatus::Offline),
    ];
    state.standalone_chats = vec![OrchStandaloneChat {
        id: "chat1".into(),
        title: "Basket follow ups".into(),
        status: OrchStandaloneChatStatus::Open,
        ..Default::default()
    }];
    state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
    state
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

fn sent(app: &mut TestHarness<impl ViewRenderer>) -> Vec<RunCommand> {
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

fn session(
    id: &str,
    target: TerminalTarget,
    title: &str,
    origin: TerminalCardOrigin,
) -> TerminalCard {
    TerminalCard {
        id: id.into(),
        target,
        title: Some(title.into()),
        origin,
        state: TerminalCardStatus::Live {
            terminal_id: format!("term_{id}"),
        },
        created_at: format!("2026-12-28T10:00:00Z-{id}"),
        ..Default::default()
    }
}

fn publish(app: &mut TestHarness<impl ViewRenderer>, card: TerminalCard) {
    app.state_mut()
        .apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::TerminalCardUpdated {
                update: TerminalCardUpdate {
                    card_id: card.id.clone(),
                    card: Some(Box::new(card)),
                },
            },
        ));
}

fn output(app: &mut TestHarness<impl ViewRenderer>, terminal_id: &str, text: &str) {
    use base64::Engine;
    app.state_mut()
        .apply_server_event(ServerEvent::TerminalOutput {
            id: terminal_id.into(),
            data_b64: base64::engine::general_purpose::STANDARD.encode(text),
        });
}

fn screen_text(app: &TestHarness<impl ViewRenderer>, terminal_id: &str) -> String {
    app.state()
        .features
        .terminal
        .sessions
        .get(terminal_id)
        .and_then(|session| session.visible_text())
        .unwrap_or_default()
}

#[test]
fn terminal_tab_lists_machines_and_keeps_sessions_apart() {
    let mut app = TestHarness::new(live(), TokenStore::embedded(), renderer()).unwrap();
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "launcher-chat" },
            { "op": "click", "test_id": "chat-pane-terminal" },
            { "op": "assert_node", "test_id": "terminal-machine:local" },
            { "op": "assert_node", "test_id": "terminal-machine:w_mini" },
            { "op": "assert_node", "test_id": "terminal-machine:w_omarchy" },
            { "op": "assert_node", "test_id": "terminal-machine:w_build" },
            { "op": "assert_node", "test_id": "terminal-empty-new:local" },
            { "op": "assert_absent", "test_id": "terminal-empty-new:w_build" }
        ]),
    );
    shots(&mut app, "terminal-tab-empty");
    assert!(
        !sent(&mut app)
            .iter()
            .any(|command| matches!(command, RunCommand::CreateTerminalCard { .. })),
        "opening the tab must not start a shell"
    );

    run(
        &mut app,
        json!([{ "op": "click", "test_id": "terminal-new:w_mini" }]),
    );
    assert!(matches!(
        sent(&mut app).as_slice(),
        [RunCommand::CreateTerminalCard { body }]
            if body.start_immediately
                && body.target == TerminalTarget::Worker { node_id: "w_mini".into() }
    ));

    let mini = TerminalTarget::Worker {
        node_id: "w_mini".into(),
    };
    publish(
        &mut app,
        session(
            "a",
            TerminalTarget::Local,
            "Shell 1",
            TerminalCardOrigin::User,
        ),
    );
    publish(
        &mut app,
        session("b", mini.clone(), "Shell 1", TerminalCardOrigin::User),
    );
    publish(
        &mut app,
        session("c", mini, "Shell 2", TerminalCardOrigin::User),
    );
    let mut asked = session(
        "d",
        TerminalTarget::Worker {
            node_id: "w_omarchy".into(),
        },
        "gcloud login",
        TerminalCardOrigin::Agent,
    );
    asked.source_task_id = Some("otask_1".into());
    asked.source_title = Some("Fix failing deploy".into());
    publish(&mut app, asked);
    output(&mut app, "term_a", "alpha-output\r\n");
    output(&mut app, "term_b", "bravo-output\r\n");
    output(&mut app, "term_c", "charlie-output\r\n");

    let deck_terminals: Vec<String> = app
        .state()
        .deck_cards()
        .into_iter()
        .filter(|card| card.kind == DeckCardKind::Terminal)
        .map(|card| card.id)
        .collect();
    assert_eq!(deck_terminals, ["terminal_card:d"]);

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "terminal-tab:a" },
            { "op": "assert_node", "test_id": "terminal-tab:a", "selected": true },
            { "op": "assert_node", "test_id": "terminal-card-frame:a" }
        ]),
    );
    assert!(screen_text(&app, "term_a").contains("alpha-output"));
    assert!(!screen_text(&app, "term_a").contains("bravo-output"));
    shots(&mut app, "terminal-tab-live");

    sent(&mut app);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "terminal-tab:c" },
            { "op": "wait", "seconds": 0.1 },
            { "op": "type_text", "text": "ls" }
        ]),
    );
    let inputs: Vec<String> = app
        .take_effects()
        .into_iter()
        .filter_map(|effect| match effect {
            BackendEffect::Socket(ClientWsMessage::TerminalInput { id, .. }) => Some(id),
            _ => None,
        })
        .collect();
    assert!(
        !inputs.is_empty() && inputs.iter().all(|id| id == "term_c"),
        "input went to {inputs:?}"
    );

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "chat-pane-chat" },
            { "op": "assert_absent", "test_id": "terminal-card-frame:c" },
            { "op": "click", "test_id": "chat-pane-terminal" },
            { "op": "assert_node", "test_id": "terminal-card-frame:c" }
        ]),
    );
    assert!(screen_text(&app, "term_c").contains("charlie-output"));
    assert!(!sent(&mut app)
        .iter()
        .any(|command| matches!(command, RunCommand::CloseTerminalCard { .. })));

    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "terminal-tab:d" },
            { "op": "assert_node", "test_id": "terminal-card-done:d" }
        ]),
    );
    shots(&mut app, "terminal-tab-asked");

    run(
        &mut app,
        json!([{ "op": "click", "test_id": "terminal-rename:d" }]),
    );
    run(
        &mut app,
        json!([
            { "op": "press_key", "key": "cmd+a" },
            { "op": "type_text", "text": "deploy login" },
            { "op": "press_key", "key": "Enter" }
        ]),
    );
    assert!(sent(&mut app).iter().any(|command| matches!(
        command,
        RunCommand::RenameTerminalCard { id, body } if id == "d" && body.title == "deploy login"
    )));

    run(
        &mut app,
        json!([{ "op": "click", "test_id": "terminal-close:d" }]),
    );
    assert!(sent(&mut app).iter().any(|command| matches!(
        command,
        RunCommand::CloseTerminalCard { id, .. } if id == "d"
    )));

    let mut ended = session(
        "a",
        TerminalTarget::Local,
        "Shell 1",
        TerminalCardOrigin::User,
    );
    ended.state = TerminalCardStatus::Ended {
        reason: TerminalEndReason::Idle,
        exit_code: None,
    };
    publish(&mut app, ended);
    run(
        &mut app,
        json!([
            { "op": "click", "test_id": "terminal-tab:a" },
            { "op": "assert_node", "test_id": "terminal-card-start:a" }
        ]),
    );
    shots(&mut app, "terminal-tab-ended");
    sent(&mut app);
    run(
        &mut app,
        json!([{ "op": "click", "test_id": "terminal-card-start:a" }]),
    );
    assert!(matches!(
        sent(&mut app).as_slice(),
        [RunCommand::StartTerminalCard { id, .. }] if id == "a"
    ));
}
