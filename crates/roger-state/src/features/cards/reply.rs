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
