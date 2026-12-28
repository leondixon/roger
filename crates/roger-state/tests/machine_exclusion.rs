use roger_core::{ChatsAction, UiAction};
use roger_protocol::{
    ApiCommand, AppSettings, ChatCommand, OrchStandaloneChat, OrchStandaloneChatMessage,
    OrchThreadProposal, PatchThreadProposalBody, WorkerNodeStatus, WorkerNodeView,
};
use roger_state::{AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};

fn live_state(excluded: &[&str]) -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.settings = Some(AppSettings {
        node_routing_excluded_nodes: excluded.iter().map(|id| id.to_string()).collect(),
        ..Default::default()
    });
    state
}

fn online_worker(id: &str, name: &str, routing_priority: i32) -> WorkerNodeView {
    WorkerNodeView {
        id: id.into(),
        name: name.into(),
        enabled: true,
        status: WorkerNodeStatus::Online,
        routing_priority,
        ..Default::default()
    }
}

fn add_proposal(state: &mut AppState, requested_node_id: Option<&str>) {
    state.standalone_chats.push(OrchStandaloneChat {
        id: "schat_1".into(),
        messages: vec![OrchStandaloneChatMessage {
            id: "msg_1".into(),
            chat_id: "schat_1".into(),
            thread_proposals: vec![OrchThreadProposal {
                id: "tprop_1".into(),
                chat_id: "schat_1".into(),
                message_id: "msg_1".into(),
                title: "Do the thing".into(),
                prompt: "Do the thing".into(),
                requested_node_id: requested_node_id.map(str::to_string),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    });
}

fn start_body(state: &mut AppState) -> PatchThreadProposalBody {
    let effect = state.apply_action(UiAction::from(ChatsAction::StartThreadProposal {
        proposal_id: "tprop_1".into(),
    }));
    match effect {
        Some(BackendEffect::Api(cmd)) => match *cmd {
            ApiCommand::Chat(ChatCommand::StartThreadProposal { body, .. }) => body,
            other => panic!("expected StartThreadProposal, got {other:?}"),
        },
        other => panic!("expected Api effect, got {other:?}"),
    }
}

#[test]
fn preview_skips_excluded_workers() {
    let mut state = live_state(&[" W1 "]);
    state.workers = vec![
        online_worker("w1", "Alpha", 10),
        online_worker("w2", "Beta", 0),
    ];

    assert_eq!(state.preview_target_node(None), "w2");
}

#[test]
fn preview_never_returns_excluded_local() {
    let mut state = live_state(&["LOCAL"]);
    state.workers = vec![online_worker("w1", "Alpha", 0)];
    assert_eq!(state.preview_target_node(None), "w1");

    state.workers = vec![
        online_worker("w1", "Alpha", 0),
        online_worker("w2", "Beta", 0),
    ];
    state.settings.as_mut().unwrap().node_routing_excluded_nodes =
        vec!["local".into(), "w1".into()];
    assert_eq!(state.preview_target_node(None), "w2");
}

#[test]
fn preview_is_auto_when_local_and_every_worker_are_excluded() {
    let mut state = live_state(&["local", "w1"]);
    state.workers = vec![online_worker("w1", "Alpha", 0)];

    assert_eq!(state.preview_target_node(None), "auto");
}

#[test]
fn preview_falls_back_to_local_when_only_workers_are_excluded() {
    let mut state = live_state(&["w1"]);
    state.workers = vec![online_worker("w1", "Alpha", 0)];

    assert_eq!(state.preview_target_node(None), "local");
}

#[test]
fn starting_an_auto_proposal_sends_no_machine() {
    let mut state = live_state(&["w1"]);
    state.workers = vec![
        online_worker("w1", "Alpha", 0),
        online_worker("w2", "Beta", 0),
    ];
    add_proposal(&mut state, None);

    assert_eq!(start_body(&mut state), PatchThreadProposalBody::default());
}

#[test]
fn starting_a_proposal_pinned_to_an_excluded_worker_keeps_that_worker() {
    let mut state = live_state(&["w1"]);
    state.workers = vec![
        online_worker("w1", "Alpha", 0),
        online_worker("w2", "Beta", 0),
    ];
    add_proposal(&mut state, Some("w1"));

    assert_eq!(start_body(&mut state), PatchThreadProposalBody::default());
    assert_eq!(
        state
            .find_thread_proposal("tprop_1")
            .and_then(|p| p.requested_node_id.as_deref()),
        Some("w1")
    );
    assert_eq!(
        state.resolved_proposal_node(state.find_thread_proposal("tprop_1").unwrap()),
        "w1"
    );
}
