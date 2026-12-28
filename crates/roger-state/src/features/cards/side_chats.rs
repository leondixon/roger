use crate::fields::chat_field;
use crate::logic::plan::plan_side_chats::unmerged_side_chats_for_decision;
use crate::{AppState, BackendEffect};
use roger_core::{ChatsAction, UiCommand};
use roger_protocol::{PlanCommand, StreamCommand, StreamSideChatBody, StreamTarget};

impl AppState {
    pub(crate) fn show_plan_side_chat(
        &mut self,
        decision_id: String,
        chat_id: Option<String>,
    ) -> Option<BackendEffect> {
        self.features.cards.open_plan_reply.remove(&decision_id);
        let opened = chat_id.clone();
        let effect = self.apply_chats(ChatsAction::SelectPlanSideChat {
            decision_id: decision_id.clone(),
            chat_id,
        });
        if let Some(chat_id) = opened {
            self.jump_to_side_chat_section(&decision_id);
            let id = chat_field(&StreamTarget::PlanSideChat { chat_id });
            self.pending_effects
                .push(BackendEffect::Ui(UiCommand::Focus { id }));
        }
        effect
    }

    pub(crate) fn send_plan_side_chat(
        &mut self,
        decision_id: String,
        chat_id: String,
    ) -> Option<BackendEffect> {
        let key = StreamTarget::PlanSideChat {
            chat_id: chat_id.clone(),
        }
        .key();
        let typed = self.features.chats.drafts.get(&key);
        let content = typed.map_or("", |text| text.trim()).to_string();
        let extras = self.features.composer.extras.get(&key);
        let has_files = extras.is_some_and(|extras| !extras.attachments.is_empty());
        if content.is_empty() && !has_files {
            return None;
        }
        let model_override = self
            .features
            .chats
            .plan_side_chats
            .iter()
            .find(|chat| chat.id == chat_id)
            .map(|chat| chat.model_override.clone());
        self.start_stream(StreamCommand::PlanSideChat {
            decision_id,
            chat_id,
            body: StreamSideChatBody {
                content,
                model_override,
                ..Default::default()
            },
        })
    }

    pub(crate) fn use_plan_side_chat_starter(
        &mut self,
        decision_id: String,
        chat_id: String,
        prompt: String,
    ) -> Option<BackendEffect> {
        let content = prompt.trim().to_string();
        if content.is_empty() {
            return None;
        }
        let model_override = self
            .features
            .chats
            .plan_side_chats
            .iter()
            .find(|chat| chat.id == chat_id)
            .map(|chat| chat.model_override.clone());
        self.start_stream(StreamCommand::PlanSideChat {
            decision_id,
            chat_id,
            body: StreamSideChatBody {
                content,
                model_override,
                ..Default::default()
            },
        })
    }

    pub fn unmerged_side_chat_count(&self, decision_id: &str) -> usize {
        unmerged_side_chats_for_decision(&self.features.chats.plan_side_chats, decision_id).len()
    }

    // why: approving closes the side chats, so edits nobody merged would be dropped unseen.
    pub(crate) fn hold_for_unmerged_edits(&mut self, decision_id: &str) -> bool {
        let confirmed = self.features.cards.confirm_unmerged.as_deref() == Some(decision_id);
        if confirmed || self.unmerged_side_chat_count(decision_id) == 0 {
            self.features.cards.confirm_unmerged = None;
            return false;
        }
        self.features.cards.confirm_unmerged = Some(decision_id.to_string());
        true
    }

    pub(crate) fn merge_plan_side_chats(&mut self, decision_id: &str) {
        let chats = &self.features.chats.plan_side_chats;
        let commands: Vec<roger_protocol::ApiCommand> =
            unmerged_side_chats_for_decision(chats, decision_id)
                .into_iter()
                .map(|chat| {
                    let target = StreamTarget::PlanSideChat {
                        chat_id: chat.id.clone(),
                    };
                    if self.features.chats.is_local(&target) {
                        self.pending_effects.push(BackendEffect::StopStream(target));
                    }
                    PlanCommand::MergeSideChat {
                        decision_id: decision_id.to_string(),
                        chat_id: chat.id.clone(),
                    }
                    .into()
                })
                .collect();
        if let Some(batch) = self.request_batch(commands) {
            self.pending_effects.push(batch);
        }
        self.features.cards.confirm_unmerged = None;
        self.features.cards.approve_after_merge = Some(decision_id.to_string());
    }
}
