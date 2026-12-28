use roger_core::{CardsAction, UiAction, WorkerPairCardAction};
use roger_protocol::{
    ApiCommand, ApiResponse, ExistingWorkerRef, OrchEvent, ServerEvent, WorkerCommand,
    WorkerNodeStatus, WorkerPairCard, WorkerPairCardStatus, WorkerPairCardUpdate, WorkerReply,
};
use roger_state::features::cards::worker_pair::{
    worker_pair_name_field, worker_pair_token_field, worker_pair_url_field,
};
use roger_state::{AppState, BackendEffect, ConnectionStatus, DeckCardKind, DEFAULT_BACKEND_URL};

fn live_state() -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state
}

fn sample_card(id: &str) -> WorkerPairCard {
    WorkerPairCard {
        id: id.into(),
        name: "GCP Spot 1".into(),
        worker_url: "http://100.76.192.2:47822".into(),
        node_id: Some("wkr_d2a049540593".into()),
        has_token: true,
        token_preview: Some("rgw_••••••••7f3c".into()),
        auto_sync_configs: true,
        source_task_id: Some("otask_1".into()),
        source_title: Some("Set up GCP Spot 1".into()),
        ..Default::default()
    }
}

fn unwrap_worker_command(effect: Option<BackendEffect>) -> WorkerCommand {
    match effect {
        Some(BackendEffect::Api(cmd)) => match *cmd {
            ApiCommand::Worker(w) => w,
            other => panic!("expected WorkerCommand, got {other:?}"),
        },
        other => panic!("expected Api effect, got {other:?}"),
    }
}

#[test]
fn worker_pair_card_event_places_card_in_deck_and_handles_pair_and_dismiss() {
    let mut state = live_state();
    let card = sample_card("wpair-1");
    state.apply_server_event(ServerEvent::OrchestratorEvent(
        OrchEvent::WorkerPairCardUpdated {
            update: WorkerPairCardUpdate {
                card_id: card.id.clone(),
                card: Some(Box::new(card.clone())),
            },
        },
    ));

    let deck = state.deck_cards();
    assert_eq!(deck.len(), 1);
    assert_eq!(deck[0].kind, DeckCardKind::WorkerPair);
    assert_eq!(deck[0].id, "worker_pair:wpair-1");

    state.apply_action(UiAction::InputChanged {
        id: worker_pair_name_field("wpair-1"),
        text: "GCP Spot Custom".into(),
    });
    state.apply_action(UiAction::InputChanged {
        id: worker_pair_url_field("wpair-1"),
        text: "http://100.76.192.9:47822".into(),
    });
    state.apply_action(
        CardsAction::WorkerPair {
            card_id: "wpair-1".into(),
            action: WorkerPairCardAction::ToggleAutoSync,
        }
        .into(),
    );

    let cmd = unwrap_worker_command(state.apply_action(
        CardsAction::WorkerPair {
            card_id: "wpair-1".into(),
            action: WorkerPairCardAction::Pair,
        }
        .into(),
    ));
    match cmd {
        WorkerCommand::SubmitPairCard { id, body } => {
            assert_eq!(id, "wpair-1");
            assert_eq!(body.name, "GCP Spot Custom");
            assert_eq!(body.worker_url, "http://100.76.192.9:47822");
            assert_eq!(body.pairing_token, None);
            assert!(!body.auto_sync_configs);
        }
        other => panic!("expected SubmitPairCard, got {other:?}"),
    }

    let mut paired = card.clone();
    paired.name = "GCP Spot Custom".into();
    paired.state = WorkerPairCardStatus::Paired {
        worker_id: "node_123".into(),
        updated_existing: false,
    };
    let submit_cmd = ApiCommand::Worker(WorkerCommand::SubmitPairCard {
        id: "wpair-1".into(),
        body: Default::default(),
    });
    state.apply_response(
        &submit_cmd,
        ApiResponse::Worker(WorkerReply::SubmitPairCard(Box::new(paired))),
    );
    assert_eq!(
        state.worker_pair_card("wpair-1").map(|c| &c.state),
        Some(&WorkerPairCardStatus::Paired {
            worker_id: "node_123".into(),
            updated_existing: false,
        })
    );

    let dismiss_cmd = unwrap_worker_command(state.apply_action(
        CardsAction::WorkerPair {
            card_id: "wpair-1".into(),
            action: WorkerPairCardAction::Dismiss,
        }
        .into(),
    ));
    assert_eq!(
        dismiss_cmd,
        WorkerCommand::DismissPairCard {
            id: "wpair-1".into()
        }
    );
}

#[test]
fn replacement_token_is_sent_once_and_wiped_from_state() {
    let mut state = live_state();
    let mut card = sample_card("wpair-2");
    card.existing_worker = Some(ExistingWorkerRef {
        id: "node_existing".into(),
        name: "GCP Spot 1".into(),
        status: WorkerNodeStatus::Offline,
    });
    state.features.settings.worker_pair_cards = vec![card];

    state.apply_action(
        CardsAction::WorkerPair {
            card_id: "wpair-2".into(),
            action: WorkerPairCardAction::StartReplaceToken,
        }
        .into(),
    );
    assert!(state.is_replacing_token("wpair-2"));

    state.apply_action(UiAction::InputChanged {
        id: worker_pair_token_field("wpair-2"),
        text: "rgw_replacement_secret_1234".into(),
    });
    assert_eq!(
        state.effective_token("wpair-2"),
        "rgw_replacement_secret_1234"
    );

    let cmd = unwrap_worker_command(state.apply_action(
        CardsAction::WorkerPair {
            card_id: "wpair-2".into(),
            action: WorkerPairCardAction::Probe,
        }
        .into(),
    ));
    match cmd {
        WorkerCommand::ProbePairCard { id, body } => {
            assert_eq!(id, "wpair-2");
            assert_eq!(
                body.pairing_token.as_deref(),
                Some("rgw_replacement_secret_1234")
            );
        }
        other => panic!("expected ProbePairCard, got {other:?}"),
    }
    assert_eq!(state.effective_token("wpair-2"), "");
}
