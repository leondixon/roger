use crate::features::composer::{composer_field, DraftExtras};
use crate::logic::integrations::mcp_setup::is_mcp_secret_message;
use crate::logic::threads::thread_context::{build_reply_card_followup_prompt, PendingReplyTurn};
use crate::{AppState, BackendEffect};
use roger_protocol::StreamTarget;

const FILES_ONLY_PROMPT: &str =
    "Please review the attached files in the context of your previous reply.";

pub fn reply_draft_key(card_id: &str) -> String {
    format!("reply:{card_id}")
}

pub fn reply_field(card_id: &str) -> String {
    composer_field(&reply_draft_key(card_id))
}

impl AppState {
    pub fn pending_reply(&self, card_id: &str) -> Option<&PendingReplyTurn> {
        let turns = &self.features.composer.turns;
        turns
            .iter()
            .find(|turn| turn.target_reply_card_id.as_deref() == Some(card_id))
    }

    pub fn streaming_reply(&self, card_id: &str) -> Option<&str> {
        let turn = self.features.composer.turns.first()?;
        if turn.target_reply_card_id.as_deref() != Some(card_id) || turn.user_message_id.is_none() {
            return None;
        }
        let target = StreamTarget::Orchestrator {
            chat_id: self.chat.as_ref()?.id.clone(),
        };
        let text = self.features.chats.live_reply(&target)?.text.trim();
        (!text.is_empty()).then_some(text)
    }

    pub fn reply_status(&self, card_id: &str) -> String {
        let answering = self.features.composer.turns.first().is_some_and(|turn| {
            turn.target_reply_card_id.as_deref() == Some(card_id) && turn.user_message_id.is_some()
        });
        match self.roger_status() {
            Some(status) if answering => status,
            _ if answering && self.is_roger_replying() => "Roger is replying…".to_string(),
            _ => "Roger is thinking…".to_string(),
        }
    }

    pub fn is_opening_reply_chat(&self) -> bool {
        self.features.chats.opening_reply.is_some()
    }

    pub(crate) fn send_card_reply(&mut self, card_id: &str) -> Option<BackendEffect> {
        let field = reply_field(card_id);
        let draft = reply_draft_key(card_id);
        let text = self.field_text(&field).trim().to_string();
        let attachments = self.ready_attachments(&draft);
        if (text.is_empty() && attachments.is_empty()) || self.pending_reply(card_id).is_some() {
            return None;
        }
        if self.block_if_read_only("dispatching message") {
            return None;
        }
        if let Some(blocker) = self.attachments_blocker(&draft) {
            self.set_warning_toast(blocker);
            return None;
        }
        if is_mcp_secret_message(&text) {
            self.set_error_toast_no_autofix(
                "Not sent: that looks like an API key. Add it in MCP setup instead.",
            );
            return None;
        }
        if self.chat.is_none() || !self.connection.is_live() {
            self.set_error_toast_no_autofix("Orchestrator is still initializing — try again");
            return None;
        }
        let card = self
            .features
            .cards
            .reply_cards
            .iter()
            .find(|card| card.id == card_id)?;
        let asked = if text.is_empty() {
            FILES_ONLY_PROMPT
        } else {
            &text
        };
        let content = build_reply_card_followup_prompt(card, asked);
        let context = card.attached_threads.clone();
        let prompt_text = if text.is_empty() {
            format!("Sent {} attachment(s)", attachments.len())
        } else {
            text.clone()
        };
        self.features.shell.fields.remove(&field);
        let mut extras = self
            .features
            .composer
            .extras
            .remove(&draft)
            .unwrap_or_default();
        extras.context = context.clone();
        self.features.composer.echo = Some(format!("Replying: {}", clipped(&prompt_text)));
        self.dispatched_messages.push(prompt_text.clone());
        let turn = PendingReplyTurn {
            target_reply_card_id: Some(card_id.to_string()),
            submitted_at_ms: self.now_ms,
            prompt_text,
            attached_threads: context,
            ..Default::default()
        };
        self.dispatch_turn(turn, content, text, extras, None)
    }

    pub(crate) fn return_to_reply_card(
        &mut self,
        card_id: &str,
        text: String,
        extras: DraftExtras,
    ) {
        let field = self
            .features
            .shell
            .fields
            .entry(reply_field(card_id))
            .or_default();
        *field = if field.trim().is_empty() {
            text
        } else {
            format!("{text}\n\n{field}")
        };
        let draft = self
            .features
            .composer
            .extras
            .entry(reply_draft_key(card_id))
            .or_default();
        draft.attachments.extend(extras.attachments);
    }
}

fn clipped(text: &str) -> String {
    match text.char_indices().nth(72) {
        Some(_) => {
            let end = text.char_indices().nth(71).map_or(text.len(), |(at, _)| at);
            format!("{}…", &text[..end])
        }
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::threads::thread_context::{ReplyCard, ReplyTurnEntry};
    use crate::{ConnectionStatus, DeckCardKind, DEFAULT_BACKEND_URL};
    use roger_core::{CardsAction, UiAction};
    use roger_protocol::{ApiCommand, Chat, ChatCommand, StreamCommand};

    fn live() -> AppState {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        state.chat = Some(Chat {
            id: "main".into(),
            ..Default::default()
        });
        state.features.cards.reply_cards = vec![ReplyCard {
            id: "r1".into(),
            turns: vec![ReplyTurnEntry {
                id: "t1".into(),
                prompt_text: "Why is the build slow?".into(),
                reply_content: "Debug symbols.".into(),
                ..Default::default()
            }],
            ..Default::default()
        }];
        state
    }

    fn typed(state: &mut AppState, text: &str) {
        state.apply_action(UiAction::InputChanged {
            id: reply_field("r1"),
            text: text.into(),
        });
    }

    fn send(state: &mut AppState) -> Option<BackendEffect> {
        state.apply_action(CardsAction::SendReply("r1".into()).into())
    }

    #[test]
    fn a_reply_goes_to_roger_with_the_answer_it_replies_to() {
        let mut state = live();
        typed(&mut state, " split it ");
        let Some(BackendEffect::Stream(command)) = send(&mut state) else {
            panic!("nothing was sent");
        };
        let StreamCommand::Orchestrator { chat_id, body } = *command else {
            panic!("not sent to Roger");
        };
        assert_eq!(chat_id, "main");
        assert!(body.content.contains("Why is the build slow?"));
        assert!(body.content.contains("Debug symbols."));
        assert!(body.content.contains("User reply:\nsplit it"));
        assert_eq!(state.field_text(&reply_field("r1")), "");
        assert_eq!(state.pending_reply("r1").unwrap().prompt_text, "split it");
        assert_eq!(state.composer_text, "");
    }

    #[test]
    fn a_second_reply_waits_for_the_first_answer() {
        let mut state = live();
        typed(&mut state, "one");
        assert!(send(&mut state).is_some());
        typed(&mut state, "two");
        assert!(send(&mut state).is_none());
        assert_eq!(state.field_text(&reply_field("r1")), "two");
    }

    #[test]
    fn an_api_key_is_never_sent() {
        let mut state = live();
        typed(
            &mut state,
            "the api key is sk-ant-api03-abcdefghijklmnopqrstuvwxyz012345",
        );
        assert!(send(&mut state).is_none());
        assert!(state.pending_reply("r1").is_none());
    }

    #[test]
    fn continuing_in_a_chat_seeds_it_and_keeps_the_card_until_it_exists() {
        let mut state = live();
        let effect = state.apply_action(CardsAction::ContinueReplyInChat("r1".into()).into());
        let Some(BackendEffect::Api(command)) = effect else {
            panic!("no chat was asked for");
        };
        let ApiCommand::Chat(ChatCommand::CreateStandalone { body }) = *command else {
            panic!("not a new chat");
        };
        assert_eq!(body.seed_messages.len(), 2);
        assert_eq!(body.seed_messages[1].content, "Debug symbols.");
        assert_eq!(state.features.cards.reply_cards.len(), 1);
    }

    #[test]
    fn command_two_dismisses_the_card() {
        let mut state = live();
        assert_eq!(state.deck_cards()[0].kind, DeckCardKind::Reply);
        let action = state.card_secondary_action().expect("an action");
        state.apply_action(action);
        assert!(state.features.cards.reply_cards.is_empty());
    }
}
