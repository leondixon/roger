use crate::client::ApiError;
use crate::{AppState, BackendEffect, ConnectionStatus, DeckCardKind, CHAT_CARD_ID};
use roger_core::{CanvasMode, ChatsAction, ComposerAction, UiAction, UiCommand};
use roger_protocol::{
    ApiCommand, ApiResponse, AttachedContextItem, Attachment, ChatCommand, ChatReply,
    OrchStandaloneChat, OrchStandaloneChatStatus, StandaloneChatResponse, StreamCommand,
    StreamSideChatBody, StreamTarget,
};

fn chat(id: &str, position: i64) -> OrchStandaloneChat {
    OrchStandaloneChat {
        id: id.to_string(),
        title: format!("Chat {id}"),
        status: OrchStandaloneChatStatus::Open,
        position,
        ..OrchStandaloneChat::default()
    }
}

pub(in crate::features::chats) fn live() -> AppState {
    let mut state = AppState {
        connection: ConnectionStatus::Connected,
        ..AppState::default()
    };
    state.standalone_chats = vec![chat("a", 0), chat("b", 1)];
    state.active_standalone_chat_id = Some("a".to_string());
    state
}

pub(in crate::features::chats) fn target(chat_id: &str) -> StreamTarget {
    StreamTarget::StandaloneChat {
        chat_id: chat_id.to_string(),
    }
}

fn open(state: &mut AppState, open: bool) {
    state.apply_action(ChatsAction::SetStandaloneOpen(open).into());
}

fn send(state: &mut AppState, starter: Option<&str>) -> Option<BackendEffect> {
    state.apply_action(
        ChatsAction::SendStandalone {
            chat_id: "a".to_string(),
            starter: starter.map(str::to_string),
        }
        .into(),
    )
}

fn body(effect: Option<BackendEffect>) -> StreamSideChatBody {
    match effect {
        Some(BackendEffect::Stream(command)) => match *command {
            StreamCommand::StandaloneChat { body, .. } => body,
            other => panic!("expected a standalone chat stream, got {other:?}"),
        },
        other => panic!("expected a stream, got {other:?}"),
    }
}

fn focused(state: &mut AppState, field: &str) -> bool {
    state
        .take_effects()
        .iter()
        .any(|effect| matches!(effect, BackendEffect::Ui(UiCommand::Focus { id }) if id == field))
}

#[test]
fn opening_the_chat_puts_its_card_on_top_and_closing_takes_it_away() {
    let mut state = live();
    state.canvas_mode = CanvasMode::Orbit25;
    open(&mut state, true);
    assert_eq!(state.canvas_mode, CanvasMode::Cards);
    assert!(state.chat_card_shown());
    assert_eq!(state.deck_cards()[0].id, CHAT_CARD_ID);
    assert!(focused(&mut state, "chat:standalone:a"));

    open(&mut state, false);
    assert!(state.deck_cards().is_empty());
    assert_eq!(state.canvas_mode, CanvasMode::Orbit25);
}

#[test]
fn dismissing_the_chat_card_closes_the_chat_and_keeps_it() {
    let mut state = live();
    open(&mut state, true);
    assert_eq!(
        state.card_secondary_action(),
        Some(UiAction::DismissDeckCard(CHAT_CARD_ID.to_string()))
    );
    assert_eq!(state.card_primary_action(), None);
    state.apply_action(UiAction::DismissDeckCard(CHAT_CARD_ID.to_string()));
    assert!(!state.features.chats.standalone_open);
    assert_eq!(state.open_standalone_chats().len(), 2);
}

#[test]
fn a_new_tab_asks_for_a_chat_in_the_launcher_project_and_shows_it_on_reply() {
    let mut state = live();
    state.selected_project = Some("proj".to_string());
    let effect = state.apply_action(ChatsAction::NewStandaloneTab.into());
    let Some(BackendEffect::Api(command)) = effect else {
        panic!("expected a command, got {effect:?}");
    };
    let ApiCommand::Chat(ChatCommand::CreateStandalone { ref body }) = *command else {
        panic!("expected a new chat, got {command:?}");
    };
    assert_eq!(body.project_id.as_deref(), Some("proj"));

    let reply = StandaloneChatResponse {
        side_chat: chat("c", 2),
    };
    state.apply_response(
        &command,
        ApiResponse::Chat(ChatReply::CreateStandalone(Box::new(reply))),
    );
    assert_eq!(state.active_standalone_chat_id.as_deref(), Some("c"));
    assert!(state.chat_card_shown());
    assert!(focused(&mut state, "chat:standalone:c"));

    state.read_only = true;
    assert!(state
        .apply_action(ChatsAction::NewStandaloneTab.into())
        .is_none());
}

#[test]
fn sending_takes_the_draft_and_the_model_and_shows_the_message() {
    let mut state = live();
    state.standalone_chats[0].model_override = Some("claude::opus".to_string());
    assert!(send(&mut state, None).is_none());
    state
        .features
        .chats
        .drafts
        .insert(target("a").key(), "  why?  ".to_string());
    let sent = body(send(&mut state, None));
    assert_eq!(sent.content, "why?");
    assert_eq!(sent.model_override, Some(Some("claude::opus".to_string())));
    assert!(!state.features.chats.drafts.contains_key(&target("a").key()));
    let reply = state.features.chats.live_reply(&target("a"));
    assert_eq!(reply.and_then(|r| r.prompt.as_deref()), Some("why?"));

    state
        .features
        .chats
        .drafts
        .insert(target("a").key(), "and?".to_string());
    assert!(
        send(&mut state, None).is_none(),
        "a reply is still arriving"
    );
    let stop = state.apply_action(UiAction::StopStream(target("a")));
    assert!(matches!(stop, Some(BackendEffect::StopStream(_))));
}

#[test]
fn a_suggested_question_leaves_what_was_typed() {
    let mut state = live();
    let key = target("a").key();
    state
        .features
        .chats
        .drafts
        .insert(key.clone(), "half a thought".to_string());
    assert_eq!(
        body(send(&mut state, Some("What next?"))).content,
        "What next?"
    );
    assert_eq!(state.features.chats.drafts[&key], "half a thought");
}

#[test]
fn a_closed_chat_or_a_read_only_window_sends_nothing() {
    let mut state = live();
    state.standalone_chats[0].status = OrchStandaloneChatStatus::Archived;
    assert!(send(&mut state, Some("hello")).is_none());
    state.standalone_chats[0].status = OrchStandaloneChatStatus::Open;
    state.read_only = true;
    assert!(send(&mut state, Some("hello")).is_none());
}

#[test]
fn a_failed_send_gives_the_text_back_unless_something_new_was_typed() {
    let mut state = live();
    let key = target("a").key();
    send(&mut state, Some("first"));
    state.apply_stream_end(&target("a"), Err(ApiError::local("offline")));
    assert_eq!(state.features.chats.drafts[&key], "first");
    assert!(state.standalone_chats[0].messages.is_empty());

    state.features.chats.drafts.remove(&key);
    send(&mut state, Some("second"));
    state
        .features
        .chats
        .drafts
        .insert(key.clone(), "newer".to_string());
    state.apply_stream_end(&target("a"), Err(ApiError::local("offline")));
    assert_eq!(state.features.chats.drafts[&key], "newer");
}

#[test]
fn archiving_offers_undo_and_the_last_one_closes_the_card() {
    let mut state = live();
    open(&mut state, true);
    state.apply_action(UiAction::ArchiveStandaloneChat("a".to_string()));
    assert!(state.chat_card_shown());
    let toast = state.features.shell.toasts.last().expect("a toast");
    let undo = toast.action.as_ref().expect("an undo");
    assert_eq!(undo.label, "Undo");
    assert_eq!(
        *undo.action,
        UiAction::RestoreStandaloneChat("a".to_string())
    );

    state.apply_action(UiAction::DiscardStandaloneChat("b".to_string()));
    assert!(!state.features.chats.standalone_open);

    state.apply_action(UiAction::RestoreStandaloneChat("a".to_string()));
    assert!(state.chat_card_shown());
}

#[test]
fn a_chat_closed_elsewhere_closes_the_card() {
    let mut state = live();
    state.standalone_chats.truncate(1);
    open(&mut state, true);
    let mut gone = chat("a", 0);
    gone.status = OrchStandaloneChatStatus::Discarded;
    state.upsert_standalone_chat(gone);
    assert!(!state.features.chats.standalone_open);
}

#[test]
fn starting_a_thread_moves_the_conversation_into_the_launcher() {
    let mut state = live();
    state.composer_text = "Please fix it".to_string();
    state.standalone_chats[0].project_id = Some("proj".to_string());
    state.standalone_chats[0].context_items = vec![AttachedContextItem {
        kind: "thread".to_string(),
        ref_id: "task-9".to_string(),
        ..AttachedContextItem::default()
    }];
    state.standalone_chats[0].messages = vec![roger_protocol::OrchStandaloneChatMessage {
        role: "user".to_string(),
        content: "The export drops the last row".to_string(),
        ..Default::default()
    }];
    open(&mut state, true);
    state.take_effects();
    let effect = state.apply_action(
        ChatsAction::StartThread {
            chat_id: "a".to_string(),
        }
        .into(),
    );
    assert!(matches!(
        effect,
        Some(BackendEffect::Ui(UiCommand::Focus { id })) if id == "launcher-input"
    ));
    assert!(!state.features.chats.standalone_open);
    assert_eq!(state.selected_project.as_deref(), Some("proj"));
    assert!(state.composer_text.starts_with("Please fix it\n\n"));
    assert!(state.composer_text.contains("drops the last row"));
}

#[test]
fn the_launcher_chat_button_shows_the_card_it_opened() {
    let mut state = live();
    state.apply_action(ComposerAction::ToggleChat.into());
    assert!(state.chat_card_shown());
    state.apply_action(ComposerAction::ToggleChat.into());
    assert!(!state.features.chats.standalone_open);
}

#[test]
fn the_open_chat_card_comes_back_after_a_restart() {
    let mut state = live();
    open(&mut state, true);
    let saved = state.restart_state();
    let mut next = live();
    next.canvas_mode = CanvasMode::Cards;
    next.restore_screen(&saved);
    assert!(next.chat_card_shown());
    assert_eq!(
        next.selected_deck_card().map(|card| card.kind),
        Some(DeckCardKind::Chat)
    );
}

#[test]
fn attached_files_go_with_the_message_and_one_still_uploading_holds_it() {
    let mut state = live();
    let key = target("a").key();
    let add = ComposerAction::AddFiles {
        draft: key.clone(),
        paths: vec!["/tmp/notes.txt".into()],
    };
    state.apply_action(add.into());
    state.take_effects();
    assert!(send(&mut state, None).is_none(), "still uploading");

    let uploaded = Attachment {
        id: "att-1".to_string(),
        original_name: "notes.txt".to_string(),
        ..Attachment::default()
    };
    state.apply_upload(&key, "file-1", Ok(uploaded));
    let sent = body(send(&mut state, None));
    assert_eq!(sent.content, "");
    assert_eq!(sent.attachments.len(), 1);
    assert_eq!(sent.attachments[0].id, "att-1");
    assert!(!state.features.composer.extras.contains_key(&key));
}
