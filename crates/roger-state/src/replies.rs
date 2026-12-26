//! Turns Roger's answers to launcher messages into cards the user can reply to.

use crate::logic::plan::standalone_chats::{
    derive_standalone_chat_title, STANDALONE_CHAT_TITLE_MAX,
};
use crate::logic::threads::thread_context::{
    find_turn_reply, first_echo_line, merge_attached_threads, reconcile_pending_reply_turn,
    PendingReplyTurn, ReplyCard, ReplyOutcome,
};
use crate::{AppState, BackendEffect, NO_REPO_PROJECT_ID};
use roger_protocol::{ChatCommand, CreateStandaloneChatBody, StandaloneChatSeedMessage};
use serde::{Deserialize, Serialize};

const MAX_REPLY_CARDS: usize = 10;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct SavedReplyCards {
    chat_id: String,
    cards: Vec<ReplyCard>,
}

impl AppState {
    pub(crate) fn bind_reply_turn(&mut self, turn_id: &str, message_id: &str) {
        let turns = &mut self.features.composer.turns;
        if let Some(turn) = turns.iter_mut().find(|turn| turn.id == turn_id) {
            turn.user_message_id = Some(message_id.to_string());
        }
    }

    pub(crate) fn cancel_reply_turn(&mut self, turn_id: &str) {
        let turns = &mut self.features.composer.turns;
        turns.retain(|turn| turn.id != turn_id);
    }

    /// Questions are answered in the order they were sent, so an artifact belongs to the oldest.
    pub(crate) fn attach_artifact_to_reply(&mut self, artifact_id: &str) {
        if let Some(turn) = self.features.composer.turns.first_mut() {
            let ids = &mut turn.published_artifact_ids;
            if !ids.iter().any(|id| id == artifact_id) {
                ids.push(artifact_id.to_string());
            }
        }
    }

    /// Settles every question that has its answer. With `ended`, nothing is being written any
    /// more, so a saved question without an answer never gets one.
    pub(crate) fn settle_reply_turns(&mut self, ended: bool) {
        for turn in std::mem::take(&mut self.features.composer.turns) {
            let messages = &self.features.chats.messages;
            match reconcile_pending_reply_turn(&turn, messages, self.now_ms) {
                ReplyOutcome::Waiting => {
                    if !ended || turn.user_message_id.is_none() {
                        self.features.composer.turns.push(turn);
                    }
                }
                ReplyOutcome::KeepEcho => {
                    let reply = find_turn_reply(messages, turn.user_message_id.as_deref());
                    let echo = reply.and_then(|reply| first_echo_line(&reply.content));
                    self.features.composer.echo = echo;
                }
                ReplyOutcome::AutoClearCard { card_id, .. } => self.dismiss_reply_card(&card_id),
                ReplyOutcome::AppendTurn { card_id, entry } => {
                    let cards = &mut self.features.cards.reply_cards;
                    let Some(card) = cards.iter_mut().find(|card| card.id == card_id) else {
                        // why: the card was dismissed while Roger was answering it.
                        self.add_reply_card(ReplyCard {
                            id: entry.id.clone(),
                            attached_threads: entry.attached_threads.clone(),
                            latest_message_id: Some(entry.id.clone()),
                            model: entry.model.clone(),
                            created_at: entry.created_at.clone().unwrap_or_default(),
                            turns: vec![entry],
                        });
                        continue;
                    };
                    card.attached_threads =
                        merge_attached_threads(&card.attached_threads, &entry.attached_threads);
                    card.latest_message_id = Some(entry.id.clone());
                    card.model = entry.model.clone().or(card.model.take());
                    if card.turns.iter().all(|known| known.id != entry.id) {
                        card.turns.push(entry);
                    }
                    self.save_reply_cards();
                }
                ReplyOutcome::CreateCard(card) => self.open_reply_as_chat(card, &turn),
            }
        }
    }

    /// Continues an answer as a chat of its own. The card stays until that chat exists.
    fn open_reply_as_chat(&mut self, card: ReplyCard, turn: &PendingReplyTurn) {
        let project_id = self.chat.as_ref().and_then(|chat| chat.project_id.clone());
        let command = chat_seeded_from(&card, &turn.prompt_text, project_id);
        self.features.chats.opening_reply = Some(card.id.clone());
        self.add_reply_card(card);
        self.enqueue(command);
    }

    pub(crate) fn continue_reply_in_chat(&mut self, card_id: &str) -> Option<BackendEffect> {
        if self.pending_reply(card_id).is_some() || self.features.chats.opening_reply.is_some() {
            return None;
        }
        let card = self
            .features
            .cards
            .reply_cards
            .iter()
            .find(|card| card.id == card_id)?;
        let prompt = card.turns.first().map_or("", |turn| &turn.prompt_text);
        let project_id = self
            .selected_project
            .clone()
            .filter(|id| id != NO_REPO_PROJECT_ID);
        let command = chat_seeded_from(card, prompt, project_id);
        let effect = self.request(command)?;
        self.features.chats.opening_reply = Some(card_id.to_string());
        Some(effect)
    }

    fn add_reply_card(&mut self, card: ReplyCard) {
        let cards = &mut self.features.cards.reply_cards;
        cards.retain(|known| known.id != card.id);
        cards.insert(0, card);
        cards.truncate(MAX_REPLY_CARDS);
        self.save_reply_cards();
    }

    pub(crate) fn dismiss_reply_card(&mut self, card_id: &str) {
        let cards = &mut self.features.cards.reply_cards;
        cards.retain(|card| card.id != card_id);
        let turns = &mut self.features.composer.turns;
        turns.retain(|turn| turn.target_reply_card_id.as_deref() != Some(card_id));
        self.save_reply_cards();
    }

    fn save_reply_cards(&mut self) {
        let Some(chat_id) = self.chat.as_ref().map(|chat| chat.id.clone()) else {
            return;
        };
        let cards = self.features.cards.reply_cards.clone();
        self.edit_prefs(|prefs| {
            prefs.reply_cards = (!cards.is_empty()).then(|| {
                serde_json::to_value(SavedReplyCards { chat_id, cards })
                    .expect("reply cards serialize")
            });
        });
    }

    /// Shows the cards saved for this conversation. Cards of an earlier one are left out.
    pub(crate) fn restore_reply_cards(&mut self) {
        let (Some(chat), Some(raw)) = (&self.chat, &self.prefs.reply_cards) else {
            return;
        };
        match serde_json::from_value::<SavedReplyCards>(raw.clone()) {
            Ok(saved) if saved.chat_id == chat.id => {
                self.features.cards.reply_cards = saved
                    .cards
                    .into_iter()
                    .filter(|card| !card.turns.is_empty())
                    .collect();
            }
            Ok(_) => {}
            Err(error) => tracing::warn!(%error, "ignoring damaged reply cards"),
        }
    }
}

fn chat_seeded_from(card: &ReplyCard, prompt: &str, project_id: Option<String>) -> ChatCommand {
    let seed_messages = card
        .turns
        .iter()
        .flat_map(|turn| {
            [
                StandaloneChatSeedMessage {
                    role: "user".to_string(),
                    content: turn.prompt_text.clone(),
                    ..Default::default()
                },
                StandaloneChatSeedMessage {
                    role: "assistant".to_string(),
                    content: turn.reply_content.clone(),
                    artifact_ids: turn.artifact_ids.clone(),
                    ..Default::default()
                },
            ]
        })
        .collect();
    let body = CreateStandaloneChatBody {
        title: Some(derive_standalone_chat_title(
            prompt,
            STANDALONE_CHAT_TITLE_MAX,
        )),
        project_id,
        context_items: card.attached_threads.clone(),
        seed_messages,
        ..Default::default()
    };
    ChatCommand::CreateStandalone { body }
}
