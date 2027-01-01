use roger_protocol::*;
use roger_state::{AppState, ConnectionStatus, DEFAULT_BACKEND_URL};

fn start(state: &mut AppState) -> u64 {
    state.begin_load_sync()
}

fn finish(state: &mut AppState, load: u64, bundle: StateSnapshotBundle) {
    state.apply_load(load, bundle);
}

fn chat() -> Chat {
    Chat {
        id: "orch".into(),
        is_orchestrator: true,
        ..Default::default()
    }
}

fn task(id: &str, status: OrchTaskStatus) -> OrchTask {
    OrchTask {
        id: id.into(),
        title: format!("Thread {id}"),
        status,
        ..Default::default()
    }
}

fn decision(id: &str, task_id: &str) -> OrchDecision {
    OrchDecision {
        id: id.into(),
        task_id: task_id.into(),
        kind: "decision".into(),
        status: "pending".into(),
        question: "Which?".into(),
        ..Default::default()
    }
}

fn message(id: &str, content: &str) -> ChatMessage {
    ChatMessage {
        id: id.into(),
        chat_id: "orch".into(),
        content: content.into(),
        created_at: "2026-01-01T00:00:00Z".into(),
        ..Default::default()
    }
}

fn snapshot(tasks: Vec<OrchTask>) -> StateSnapshotBundle {
    StateSnapshotBundle {
        orchestrator: OrchestratorSnapshot {
            chat: Some(chat()),
            tasks,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn running() -> Vec<OrchTask> {
    vec![
        task("a", OrchTaskStatus::Running),
        task("b", OrchTaskStatus::Running),
    ]
}

fn loaded() -> AppState {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.set_connection(ConnectionStatus::Connected);
    state.apply_bootstrap(snapshot(running()));
    state.take_effects();
    state
}

fn orch(state: &mut AppState, event: OrchEvent) {
    state.apply_server_event(ServerEvent::OrchestratorEvent(event));
}

fn ids(state: &AppState) -> Vec<&str> {
    let mut ids: Vec<&str> = state.tasks.iter().map(|task| task.id.as_str()).collect();
    ids.sort_unstable();
    ids
}

#[test]
fn what_happens_during_a_slow_load_survives_the_older_snapshot() {
    let mut state = loaded();
    let load = start(&mut state);
    orch(
        &mut state,
        OrchEvent::TaskCreated {
            task: task("c", OrchTaskStatus::Running),
        },
    );
    orch(
        &mut state,
        OrchEvent::DecisionRequested {
            decision: decision("d1", "a"),
            task_title: String::new(),
            artifacts: Vec::new(),
        },
    );
    orch(
        &mut state,
        OrchEvent::TaskDeleted {
            task_id: "b".into(),
            title: String::new(),
            merged: false,
        },
    );
    finish(&mut state, load, snapshot(running()));

    assert_eq!(ids(&state), ["a", "c"]);
    assert!(state.decision_by_id("d1").is_some(), "the new card vanished");
    assert_eq!(
        state.task_by_id("a").unwrap().status,
        OrchTaskStatus::NeedsDecision
    );
}

#[test]
fn a_reply_that_finished_during_the_load_stays_finished() {
    let mut state = loaded();
    let reply = StreamTarget::Orchestrator {
        chat_id: "orch".into(),
    };
    let stream = ActiveStreamSnapshot {
        chat_id: "orch".into(),
        content: "Half".into(),
        ..Default::default()
    };
    state.apply_server_event(ServerEvent::ChatStreamSnapshot(stream.clone()));
    let load = start(&mut state);
    state.apply_server_event(ServerEvent::ChatDelta {
        chat_id: "orch".into(),
        text: " done".into(),
    });
    state.apply_server_event(ServerEvent::ChatDone {
        chat_id: "orch".into(),
        message: Some(message("m1", "Half done")),
    });
    let older = StateSnapshotBundle {
        active_streams: vec![stream],
        ..snapshot(running())
    };
    finish(&mut state, load, older);

    assert!(
        state.features.chats.live_reply(&reply).is_none(),
        "the finished reply looks live again"
    );
    let shown: Vec<&str> = state
        .features
        .chats
        .messages
        .iter()
        .map(|message| message.content.as_str())
        .collect();
    assert_eq!(shown, ["Half done"]);
}

#[test]
fn a_reply_that_finished_before_the_first_history_arrived_is_shown_once() {
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.set_connection(ConnectionStatus::Connected);
    let load = start(&mut state);
    state.apply_server_event(ServerEvent::ChatUserMessage(message("m1", "Hello")));
    state.apply_server_event(ServerEvent::ChatDone {
        chat_id: "orch".into(),
        message: Some(message("m2", "Hi")),
    });
    finish(&mut state, load, snapshot(running()));

    let shown: Vec<&str> = state
        .features
        .chats
        .messages
        .iter()
        .map(|message| message.content.as_str())
        .collect();
    assert_eq!(shown, ["Hello", "Hi"]);
    assert_eq!(state.dispatched_messages, ["Hello"]);
}

#[test]
fn a_notice_already_shown_is_not_shown_again() {
    let mut state = loaded();
    let load = start(&mut state);
    orch(
        &mut state,
        OrchEvent::TaskFailed {
            task_id: "a".into(),
            title: "Thread a".into(),
            error: "it broke".into(),
        },
    );
    orch(
        &mut state,
        OrchEvent::WakeupStatus {
            text: "Woke up".into(),
        },
    );
    assert_eq!(state.features.shell.toasts.len(), 2);
    state.clear_toast();
    state.features.composer.echo = None;
    state.take_effects();
    finish(&mut state, load, snapshot(running()));

    assert_eq!(
        state.failed_tasks.iter().map(|task| task.id.as_str()).collect::<Vec<_>>(),
        ["a"],
        "the failure was lost"
    );
    let toasts = &state.features.shell.toasts;
    assert!(toasts.is_empty(), "shown again: {toasts:?}");
    assert_eq!(state.features.composer.echo, None);
}

#[test]
fn a_late_older_load_does_not_overwrite_a_newer_one() {
    let mut state = loaded();
    let older = start(&mut state);
    let newer = start(&mut state);
    let mut done = running();
    done[0].status = OrchTaskStatus::ReadyToShip;
    finish(&mut state, newer, snapshot(done));
    finish(&mut state, older, snapshot(running()));

    assert_eq!(
        state.task_by_id("a").unwrap().status,
        OrchTaskStatus::ReadyToShip
    );
}
