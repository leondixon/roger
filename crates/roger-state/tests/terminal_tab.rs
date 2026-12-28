use roger_core::{ChatPane, ChatsAction, ComposerAction, UiAction, UiCommand};
use roger_protocol::{
    ApiCommand, ApiResponse, ChatCommand, OrchEvent, OrchStandaloneChat, OrchStandaloneChatStatus,
    RunCommand, RunReply, ServerEvent, TerminalCard, TerminalCardCloseOutcome, TerminalCardOrigin,
    TerminalCardStatus, TerminalCardUpdate, TerminalTarget, WorkerCapabilities, WorkerNodeStatus,
    WorkerNodeView,
};
use roger_state::fields::terminal_title_field;
use roger_state::{AppState, BackendEffect, ConnectionStatus, DeckCardKind, DEFAULT_BACKEND_URL};

fn worker(id: &str, name: &str) -> WorkerNodeView {
    WorkerNodeView {
        id: id.into(),
        name: name.into(),
        enabled: true,
        status: WorkerNodeStatus::Online,
        capabilities: WorkerCapabilities {
            supports_terminal: true,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn live_state() -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.workers = vec![worker("mini", "Mac Mini"), worker("omarchy", "omarchy")];
    state
}

fn on(node_id: &str) -> TerminalTarget {
    TerminalTarget::Worker {
        node_id: node_id.into(),
    }
}

fn session(id: &str, target: TerminalTarget) -> TerminalCard {
    TerminalCard {
        id: id.into(),
        target,
        reason: "Interactive terminal".into(),
        title: Some(format!("Shell {id}")),
        origin: TerminalCardOrigin::User,
        state: TerminalCardStatus::Live {
            terminal_id: format!("term_{id}"),
        },
        created_at: format!("2026-12-28T10:00:0{id}Z"),
        ..Default::default()
    }
}

fn publish(state: &mut AppState, card: TerminalCard) {
    state.apply_server_event(ServerEvent::OrchestratorEvent(
        OrchEvent::TerminalCardUpdated {
            update: TerminalCardUpdate {
                card_id: card.id.clone(),
                card: Some(Box::new(card)),
            },
        },
    ));
}

fn act(state: &mut AppState, action: ChatsAction) -> Option<BackendEffect> {
    state.apply_action(action.into())
}

fn run_command(effect: Option<BackendEffect>) -> RunCommand {
    match effect {
        Some(BackendEffect::Api(cmd)) => match *cmd {
            ApiCommand::Run(run) => run,
            other => panic!("expected a run command, got {other:?}"),
        },
        other => panic!("expected an API effect, got {other:?}"),
    }
}

fn focused(effects: &[BackendEffect]) -> Vec<&str> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            BackendEffect::Ui(UiCommand::Focus { id }) => Some(id.as_str()),
            _ => None,
        })
        .collect()
}

fn selected(state: &AppState) -> Option<&str> {
    state.selected_terminal_card().map(|card| card.id.as_str())
}

fn chat() -> OrchStandaloneChat {
    OrchStandaloneChat {
        id: "chat1".into(),
        title: "Follow ups".into(),
        status: OrchStandaloneChatStatus::Open,
        ..Default::default()
    }
}

#[test]
fn machines_list_their_sessions_and_say_why_no_more_can_open() {
    let mut state = live_state();
    let mut offline = worker("build", "build-box");
    offline.status = WorkerNodeStatus::Offline;
    let mut disabled = worker("spare", "spare");
    disabled.enabled = false;
    let mut old = worker("old", "old-box");
    old.capabilities.supports_terminal = false;
    state.workers.extend([offline, disabled, old]);

    for n in 1..=8 {
        publish(&mut state, session(&n.to_string(), on("mini")));
    }
    let mut waiting = session("9", on("omarchy"));
    waiting.origin = TerminalCardOrigin::Agent;
    waiting.state = TerminalCardStatus::Ready;
    publish(&mut state, waiting.clone());
    let mut unpaired = session("0", on("gone"));
    unpaired.machine_name = "Old laptop".into();
    unpaired.title = None;
    publish(&mut state, unpaired);

    let machines = state.terminal_machines();
    let summary: Vec<_> = machines
        .iter()
        .map(|m| (m.name.as_str(), m.online, m.blocked.as_deref()))
        .collect();
    assert_eq!(
        summary,
        [
            ("This Mac", true, None),
            (
                "Mac Mini",
                true,
                Some("Mac Mini has 8 terminals open. Close one.")
            ),
            ("omarchy", true, None),
            ("build-box", false, Some("build-box is offline.")),
            ("spare", false, Some("spare is disabled.")),
            (
                "old-box",
                true,
                Some("Update this worker to open a terminal.")
            ),
            ("Old laptop", false, Some("Old laptop is no longer paired.")),
        ]
    );
    assert!(machines[2].sessions.is_empty());
    assert_eq!(machines[6].sessions[0].title, "Interactive terminal");
    assert!(act(&mut state, ChatsAction::NewTerminal(on("mini"))).is_none());
    assert!(act(&mut state, ChatsAction::NewTerminal(on("build"))).is_none());

    waiting.state = TerminalCardStatus::Connecting;
    publish(&mut state, waiting);
    let rows = &state.terminal_machines()[2].sessions;
    assert!(rows[0].from_thread);
}

#[test]
fn a_new_terminal_is_revealed_and_focused_while_agent_cards_stay_in_the_deck() {
    let mut state = live_state();
    assert!(act(&mut state, ChatsAction::ShowPane(ChatPane::Terminal)).is_none());
    assert!(state.take_effects().is_empty());

    let command = run_command(act(&mut state, ChatsAction::NewTerminal(on("mini"))));
    assert!(matches!(
        &command,
        RunCommand::CreateTerminalCard { body }
            if body.start_immediately && body.cols == Some(80) && body.rows == Some(24)
    ));
    state.apply_response(
        &ApiCommand::Run(command),
        ApiResponse::Run(RunReply::CreateTerminalCard(Box::new(session(
            "1",
            on("mini"),
        )))),
    );
    assert!(state.chat_card_shown());
    assert_eq!(selected(&state), Some("1"));
    assert!(focused(&state.take_effects()).contains(&"terminal-screen:term_1"));

    let mut asked = session("2", TerminalTarget::Local);
    asked.origin = TerminalCardOrigin::Agent;
    publish(&mut state, asked);
    assert_eq!(selected(&state), Some("1"));
    let deck: Vec<String> = state
        .deck_cards()
        .into_iter()
        .filter(|card| card.kind == DeckCardKind::Terminal)
        .map(|card| card.id)
        .collect();
    assert_eq!(deck, ["terminal_card:2"]);
}

#[test]
fn switching_tabs_moves_focus_and_closing_picks_a_neighbour() {
    let mut state = live_state();
    for (id, target) in [
        ("1", TerminalTarget::Local),
        ("2", on("mini")),
        ("3", on("mini")),
    ] {
        publish(&mut state, session(id, target));
    }
    act(&mut state, ChatsAction::ShowPane(ChatPane::Terminal));
    state.take_effects();

    act(&mut state, ChatsAction::SelectTerminal("3".into()));
    assert_eq!(focused(&state.take_effects()), ["terminal-screen:term_3"]);

    let command = run_command(act(&mut state, ChatsAction::CloseTerminal("3".into())));
    assert!(matches!(
        &command,
        RunCommand::CloseTerminalCard { id, body }
            if id == "3" && body.outcome == TerminalCardCloseOutcome::Dismissed
    ));
    assert_eq!(selected(&state), Some("2"));
    state.apply_response(
        &ApiCommand::Run(command),
        ApiResponse::Run(RunReply::CloseTerminalCard(Box::default())),
    );
    assert!(state.terminal_card("3").is_none());
    assert!(!state.features.terminal.sessions.contains_key("term_3"));
    assert_eq!(selected(&state), Some("2"));

    state.apply_server_event(ServerEvent::OrchestratorEvent(
        OrchEvent::TerminalCardUpdated {
            update: TerminalCardUpdate {
                card_id: "2".into(),
                card: None,
            },
        },
    ));
    assert_eq!(selected(&state), Some("1"));
    assert!(state.features.terminal.sessions.contains_key("term_1"));
}

#[test]
fn renaming_sends_only_a_changed_title_and_can_be_cancelled() {
    let mut state = live_state();
    publish(&mut state, session("1", TerminalTarget::Local));
    let field = terminal_title_field("1");

    let start = act(&mut state, ChatsAction::StartTerminalRename("1".into()));
    assert!(matches!(
        start,
        Some(BackendEffect::Ui(UiCommand::Focus { ref id })) if *id == field
    ));
    assert_eq!(state.field_text(&field), "Shell 1");
    assert!(act(&mut state, ChatsAction::CommitTerminalRename).is_none());

    act(&mut state, ChatsAction::StartTerminalRename("1".into()));
    state.apply_action(UiAction::InputChanged {
        id: field.clone(),
        text: "  deploy login ".into(),
    });
    let command = run_command(act(&mut state, ChatsAction::CommitTerminalRename));
    assert!(matches!(
        command,
        RunCommand::RenameTerminalCard { ref id, ref body }
            if id == "1" && body.title == "deploy login"
    ));
    assert!(state.features.chats.renaming_terminal.is_none());

    act(&mut state, ChatsAction::StartTerminalRename("1".into()));
    state.apply_action(UiAction::CloseOverlay);
    assert!(state.features.chats.renaming_terminal.is_none());
    assert_eq!(state.field_text(&field), "");
    assert!(act(&mut state, ChatsAction::CommitTerminalRename).is_none());
}

#[test]
fn the_chat_chip_keeps_the_terminal_pane_without_starting_a_chat() {
    let mut state = live_state();
    publish(&mut state, session("1", TerminalTarget::Local));
    act(&mut state, ChatsAction::ShowPane(ChatPane::Terminal));
    state.take_effects();

    assert!(state
        .apply_action(ComposerAction::ToggleChat.into())
        .is_none());
    assert!(state.chat_card_shown());
    assert_eq!(state.chat_pane(), ChatPane::Terminal);
    assert_eq!(focused(&state.take_effects()), ["terminal-screen:term_1"]);

    state.upsert_standalone_chat(chat());
    let mut archived = chat();
    archived.status = OrchStandaloneChatStatus::Archived;
    state.upsert_standalone_chat(archived);
    assert!(state.chat_card_shown());

    state.apply_action(ComposerAction::ToggleChat.into());
    assert!(!state.chat_card_shown());
    state.apply_action(ComposerAction::ToggleChat.into());
    assert_eq!(state.chat_pane(), ChatPane::Terminal);

    let effect = act(&mut state, ChatsAction::ShowPane(ChatPane::Chat));
    assert!(matches!(
        effect,
        Some(BackendEffect::Api(cmd))
            if matches!(*cmd, ApiCommand::Chat(ChatCommand::CreateStandalone { .. }))
    ));

    state.upsert_standalone_chat(chat());
    state.take_effects();
    act(&mut state, ChatsAction::ShowPane(ChatPane::Chat));
    assert_eq!(focused(&state.take_effects()), ["chat:standalone:chat1"]);
}
