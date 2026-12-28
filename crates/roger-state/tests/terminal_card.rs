use roger_core::{CanvasMode, CardsAction, ChatPane, TerminalCardAction, UiAction};
use roger_protocol::{
    Ack, ApiCommand, ApiResponse, OrchEvent, RunCommand, RunReply, ServerEvent, TerminalCard,
    TerminalCardCloseOutcome, TerminalCardOrigin, TerminalCardStatus, TerminalCardUpdate,
    TerminalEndReason, TerminalTarget,
};
use roger_state::fields::{terminal_env_name_field, terminal_env_value_field};
use roger_state::{AppState, BackendEffect, ConnectionStatus, DeckCardKind, DEFAULT_BACKEND_URL};

fn live_state() -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state
}

fn sample_card(id: &str) -> TerminalCard {
    TerminalCard {
        id: id.into(),
        target: TerminalTarget::Worker {
            node_id: "omarchy".into(),
        },
        machine_name: "Omarchy".into(),
        account: Some("leon@omarchy".into()),
        reason: "Unlock Bitwarden vault to fetch deploy secrets".into(),
        command: Some("bw unlock --raw".into()),
        source_task_id: Some("otask_1".into()),
        source_title: Some("Deploy release".into()),
        state: TerminalCardStatus::Ready,
        ..Default::default()
    }
}

fn unwrap_run_command(effect: Option<BackendEffect>) -> RunCommand {
    match effect {
        Some(BackendEffect::Api(cmd)) => match *cmd {
            ApiCommand::Run(r) => r,
            other => panic!("expected RunCommand, got {other:?}"),
        },
        other => panic!("expected Api effect, got {other:?}"),
    }
}

#[test]
fn terminal_card_lifecycle_and_deck_placement() {
    let mut state = live_state();
    let card = sample_card("tcard-1");

    state.apply_server_event(ServerEvent::OrchestratorEvent(
        OrchEvent::TerminalCardUpdated {
            update: TerminalCardUpdate {
                card_id: card.id.clone(),
                card: Some(Box::new(card.clone())),
            },
        },
    ));

    let deck = state.deck_cards();
    assert_eq!(deck.len(), 1);
    assert_eq!(deck[0].kind, DeckCardKind::Terminal);
    assert_eq!(deck[0].id, "terminal_card:tcard-1");

    let start_cmd = unwrap_run_command(
        state.apply_action(
            CardsAction::TerminalCard {
                card_id: "tcard-1".into(),
                action: TerminalCardAction::Start,
            }
            .into(),
        ),
    );
    assert!(matches!(
        start_cmd,
        RunCommand::StartTerminalCard { ref id, .. } if id == "tcard-1"
    ));

    let mut live_card = card.clone();
    live_card.state = TerminalCardStatus::Live {
        terminal_id: "term_42".into(),
    };
    state.apply_server_event(ServerEvent::OrchestratorEvent(
        OrchEvent::TerminalCardUpdated {
            update: TerminalCardUpdate {
                card_id: "tcard-1".into(),
                card: Some(Box::new(live_card.clone())),
            },
        },
    ));
    assert!(state.features.terminal.sessions.contains_key("term_42"));
    let effects = state.take_effects();
    assert!(effects.iter().any(|e| matches!(
        e,
        BackendEffect::Api(cmd) if matches!(
            cmd.as_ref(),
            ApiCommand::Run(RunCommand::TerminalBuffer { id }) if id == "term_42"
        )
    )));

    let mut ended_card = live_card;
    ended_card.state = TerminalCardStatus::Ended {
        reason: TerminalEndReason::Exited,
        exit_code: Some(0),
    };
    state.apply_server_event(ServerEvent::OrchestratorEvent(
        OrchEvent::TerminalCardUpdated {
            update: TerminalCardUpdate {
                card_id: "tcard-1".into(),
                card: Some(Box::new(ended_card)),
            },
        },
    ));
    assert!(!state.features.terminal.sessions.contains_key("term_42"));

    let dismiss_cmd = unwrap_run_command(
        state.apply_action(UiAction::DismissDeckCard("terminal_card:tcard-1".into())),
    );
    match dismiss_cmd {
        RunCommand::CloseTerminalCard { id, body } => {
            assert_eq!(id, "tcard-1");
            assert_eq!(body.outcome, TerminalCardCloseOutcome::Dismissed);
        }
        other => panic!("expected CloseTerminalCard, got {other:?}"),
    }

    let close_api = ApiCommand::Run(RunCommand::CloseTerminalCard {
        id: "tcard-1".into(),
        body: roger_protocol::CloseTerminalCardReq {
            outcome: TerminalCardCloseOutcome::Dismissed,
        },
    });
    state.apply_response(
        &close_api,
        ApiResponse::Run(RunReply::CloseTerminalCard(Box::new(Ack {}))),
    );
    assert!(state.terminal_card("tcard-1").is_none());
}

#[test]
fn handover_prefills_bw_session_wipes_secret_and_shows_toast() {
    let mut state = live_state();
    let mut card = sample_card("tcard-2");
    card.state = TerminalCardStatus::Live {
        terminal_id: "term_99".into(),
    };
    state.features.settings.terminal_cards = vec![card.clone()];

    state.apply_action(
        CardsAction::TerminalCard {
            card_id: "tcard-2".into(),
            action: TerminalCardAction::ToggleHandOver,
        }
        .into(),
    );
    assert!(state.terminal_card_draft("tcard-2").handover_open);
    assert_eq!(state.terminal_env_name("tcard-2"), "BW_SESSION");

    let empty_submit = state.apply_action(
        CardsAction::TerminalCard {
            card_id: "tcard-2".into(),
            action: TerminalCardAction::SubmitHandOver,
        }
        .into(),
    );
    assert!(empty_submit.is_none());
    assert!(state.terminal_card_draft("tcard-2").error.is_some());

    state.apply_action(UiAction::InputChanged {
        id: terminal_env_value_field("tcard-2"),
        text: "super-secret-session-token".into(),
    });
    assert_eq!(
        state.terminal_env_value("tcard-2"),
        "super-secret-session-token"
    );
    assert_eq!(state.field_text(&terminal_env_value_field("tcard-2")), "");

    let submit_cmd = unwrap_run_command(
        state.apply_action(
            CardsAction::TerminalCard {
                card_id: "tcard-2".into(),
                action: TerminalCardAction::SubmitHandOver,
            }
            .into(),
        ),
    );
    match &submit_cmd {
        RunCommand::HandOverTerminalEnv { id, body } => {
            assert_eq!(id, "tcard-2");
            assert_eq!(body.name, "BW_SESSION");
            assert_eq!(body.value, "super-secret-session-token");
        }
        other => panic!("expected HandOverTerminalEnv, got {other:?}"),
    }
    assert_eq!(state.terminal_env_value("tcard-2"), "");

    let mut updated = card;
    updated.handed_over_keys.push("BW_SESSION".into());
    state.apply_response(
        &ApiCommand::Run(submit_cmd),
        ApiResponse::Run(RunReply::HandOverTerminalEnv(Box::new(updated))),
    );

    assert!(!state.terminal_card_draft("tcard-2").handover_open);
    assert_eq!(state.terminal_env_value("tcard-2"), "");
    assert_eq!(state.terminal_env_name("tcard-2"), "");
    assert_eq!(
        state
            .terminal_card("tcard-2")
            .map(|c| c.handed_over_keys.clone()),
        Some(vec!["BW_SESSION".to_string()])
    );
    assert_eq!(
        state
            .features
            .shell
            .toasts
            .last()
            .map(|t| t.message.as_str()),
        Some("Shared BW_SESSION with agents on Omarchy")
    );
}

#[test]
fn open_terminal_for_target_creates_and_reveals_it_in_the_terminal_tab() {
    let mut state = live_state();
    state.settings_open = true;
    state.canvas_mode = CanvasMode::Orbit25;

    let cmd = unwrap_run_command(
        state.apply_action(CardsAction::OpenTerminalForTarget(TerminalTarget::Local).into()),
    );
    match &cmd {
        RunCommand::CreateTerminalCard { body } => {
            assert_eq!(body.target, TerminalTarget::Local);
            assert!(body.start_immediately);
            assert_eq!(body.cols, Some(80));
            assert_eq!(body.rows, Some(24));
        }
        other => panic!("expected CreateTerminalCard, got {other:?}"),
    }

    let created = TerminalCard {
        id: "tcard-local".into(),
        target: TerminalTarget::Local,
        machine_name: "This Mac".into(),
        origin: TerminalCardOrigin::User,
        state: TerminalCardStatus::Live {
            terminal_id: "term_local".into(),
        },
        ..Default::default()
    };
    state.apply_response(
        &ApiCommand::Run(cmd),
        ApiResponse::Run(RunReply::CreateTerminalCard(Box::new(created))),
    );

    assert!(!state.settings_open);
    assert_eq!(state.canvas_mode, CanvasMode::Cards);
    assert_eq!(state.chat_pane(), ChatPane::Terminal);
    assert!(state.chat_card_shown());
    assert_eq!(
        state.selected_terminal_card().map(|card| card.id.as_str()),
        Some("tcard-local")
    );
    assert!(state
        .deck_cards()
        .iter()
        .all(|card| card.kind != DeckCardKind::Terminal));
    assert!(state.features.terminal.sessions.contains_key("term_local"));
    assert_eq!(
        state.field_text(&terminal_env_name_field("tcard-local")),
        ""
    );
}
