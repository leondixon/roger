use roger_core::{CardsAction, UiAction, WorkspaceRepoCardAction};
use roger_protocol::*;
use roger_state::features::cards::workspace_repo::workspace_repo_name_field;
use roger_state::{
    ApiError, AppState, BackendEffect, ConnectionStatus, DeckCardKind, DEFAULT_BACKEND_URL,
};

fn live_state() -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state
}

fn card(id: &str, action: RepoCardAction) -> WorkspaceRepoCard {
    let choice = |project_id: &str, name: &str| RepoCardWorkspace {
        project_id: project_id.into(),
        name: name.into(),
    };
    WorkspaceRepoCard {
        id: id.into(),
        action,
        repo: "acme/till".into(),
        project_id: (action != RepoCardAction::Create).then(|| "p1".into()),
        workspace_name: "till".into(),
        choices: vec![choice("p1", "Orchard"), choice("p2", "Payments")],
        ..Default::default()
    }
}

fn updated(state: &mut AppState, card_id: &str, card: Option<WorkspaceRepoCard>) {
    state.apply_server_event(ServerEvent::OrchestratorEvent(
        OrchEvent::WorkspaceRepoCardUpdated {
            update: WorkspaceRepoCardUpdate {
                card_id: card_id.into(),
                card: card.map(Box::new),
            },
        },
    ));
}

fn act(state: &mut AppState, action: WorkspaceRepoCardAction) -> Option<ProjectCommand> {
    let effect = state.apply_action(
        CardsAction::WorkspaceRepo {
            card_id: "r1".into(),
            action,
        }
        .into(),
    );
    match effect {
        Some(BackendEffect::Api(command)) => match *command {
            ApiCommand::Project(command) => Some(command),
            other => panic!("expected a project command, got {other:?}"),
        },
        None => None,
        other => panic!("expected an API effect, got {other:?}"),
    }
}

fn project_reloads(state: &mut AppState) -> usize {
    state
        .take_effects()
        .into_iter()
        .filter(|effect| {
            matches!(effect, BackendEffect::Api(command)
                if **command == ApiCommand::Project(ProjectCommand::List {}))
        })
        .count()
}

fn confirm(project_id: Option<&str>, name: Option<&str>) -> ProjectCommand {
    ProjectCommand::ConfirmRepoCard {
        id: "r1".into(),
        body: RepoCardConfirmReq {
            project_id: project_id.map(Into::into),
            name: name.map(Into::into),
        },
    }
}

#[test]
fn a_picked_workspace_survives_updates_and_done_reloads_the_projects_once() {
    let mut state = live_state();
    updated(&mut state, "r1", Some(card("r1", RepoCardAction::Add)));
    let deck = state.deck_cards();
    assert_eq!(deck[0].kind, DeckCardKind::WorkspaceRepo);
    assert_eq!(deck[0].id, "workspace_repo:r1");

    assert_eq!(
        act(
            &mut state,
            WorkspaceRepoCardAction::PickWorkspace("p2".into())
        ),
        None
    );
    updated(&mut state, "r1", Some(card("r1", RepoCardAction::Add)));
    state.take_effects();

    let sent = confirm(Some("p2"), None);
    assert_eq!(
        act(&mut state, WorkspaceRepoCardAction::Confirm),
        Some(sent.clone())
    );
    assert_eq!(act(&mut state, WorkspaceRepoCardAction::Confirm), None);
    assert_eq!(act(&mut state, WorkspaceRepoCardAction::Dismiss), None);

    let done = WorkspaceRepoCard {
        project_id: Some("p2".into()),
        state: RepoCardStatus::Done,
        ..card("r1", RepoCardAction::Add)
    };
    updated(&mut state, "r1", Some(done.clone()));
    state.apply_response(
        &sent.into(),
        ApiResponse::Project(ProjectReply::ConfirmRepoCard(Box::new(done))),
    );
    assert_eq!(project_reloads(&mut state), 1);
}

#[test]
fn a_new_workspace_takes_the_typed_name_and_keeps_it_after_a_refusal() {
    let mut state = live_state();
    updated(&mut state, "r1", Some(card("r1", RepoCardAction::Create)));
    let name = |state: &mut AppState, text: &str| {
        state.apply_action(UiAction::InputChanged {
            id: workspace_repo_name_field("r1"),
            text: text.into(),
        });
    };
    name(&mut state, "   ");
    assert_eq!(act(&mut state, WorkspaceRepoCardAction::Confirm), None);

    name(&mut state, "Orchard");
    let sent = confirm(None, Some("Orchard"));
    assert_eq!(
        act(&mut state, WorkspaceRepoCardAction::Confirm),
        Some(sent.clone())
    );
    let refusal = "A workspace named \"Orchard\" already exists.";
    state.apply_failure(&sent.into(), &ApiError::local(refusal));
    let shown = state.workspace_repo_card("r1").unwrap().clone();
    assert_eq!(state.workspace_repo_error(&shown), Some(refusal));
    assert_eq!(state.workspace_repo_name(&shown), "Orchard");

    name(&mut state, "Orchard Two");
    assert_eq!(state.workspace_repo_error(&shown), None);
    assert_eq!(
        act(&mut state, WorkspaceRepoCardAction::Confirm),
        Some(confirm(None, Some("Orchard Two")))
    );
}

#[test]
fn cancelling_only_dismisses_and_the_list_reply_replaces_the_cards() {
    let mut state = live_state();
    state.apply_response(
        &ProjectCommand::ListRepoCards {}.into(),
        ApiResponse::Project(ProjectReply::ListRepoCards(Box::new(vec![card(
            "r1",
            RepoCardAction::Remove,
        )]))),
    );
    state.take_effects();

    let dismiss = ProjectCommand::DismissRepoCard { id: "r1".into() };
    assert_eq!(
        act(&mut state, WorkspaceRepoCardAction::Dismiss),
        Some(dismiss.clone())
    );
    state.apply_response(
        &dismiss.into(),
        ApiResponse::Project(ProjectReply::DismissRepoCard(Box::default())),
    );
    assert!(state.deck_cards().is_empty());
    assert_eq!(project_reloads(&mut state), 0);

    updated(&mut state, "r1", Some(card("r1", RepoCardAction::Remove)));
    updated(&mut state, "r1", None);
    assert!(state.workspace_repo_cards().is_empty());
}
