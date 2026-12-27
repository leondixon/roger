use crate::logic::plan::plan_side_chats::unmerged_side_chats_for_decision;
use crate::{AppState, BackendEffect};
use roger_core::ChatsAction;
use roger_protocol::{PlanCommand, StreamCommand, StreamSideChatBody, StreamTarget};

impl AppState {
    pub(crate) fn show_plan_side_chat(
        &mut self,
        decision_id: String,
        chat_id: Option<String>,
    ) -> Option<BackendEffect> {
        self.features.cards.open_plan_reply.remove(&decision_id);
        let opened = chat_id.is_some();
        let effect = self.apply_chats(ChatsAction::SelectPlanSideChat {
            decision_id: decision_id.clone(),
            chat_id,
        });
        if opened {
            self.jump_to_side_chat_section(&decision_id);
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

#[cfg(test)]
mod tests {
    use crate::{AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};
    use roger_core::{CardsAction, UiAction};
    use roger_protocol::{
        ApiCommand, OrchDecision, OrchPlanSideChat, OrchPlanSideChatEdit, OrchTask, OrchTaskStatus,
        StreamCommand,
    };

    fn plan() -> AppState {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        state.tasks = vec![OrchTask {
            id: "otask_1".into(),
            status: OrchTaskStatus::NeedsDecision,
            ..Default::default()
        }];
        state.decisions = vec![OrchDecision {
            id: "odec_1".into(),
            task_id: "otask_1".into(),
            kind: "plan".into(),
            status: "pending".into(),
            ..Default::default()
        }];
        state.features.chats.plan_side_chats = vec![OrchPlanSideChat {
            id: "side_1".into(),
            decision_id: "odec_1".into(),
            status: "open".into(),
            edits: vec![OrchPlanSideChatEdit::default()],
            ..Default::default()
        }];
        state
    }

    fn approve(state: &mut AppState) -> Option<BackendEffect> {
        state.apply_action(UiAction::ApproveDecision {
            decision_id: "odec_1".into(),
        })
    }

    #[test]
    fn approving_with_unmerged_edits_asks_first() {
        let mut state = plan();
        assert!(approve(&mut state).is_none());
        assert_eq!(state.decisions[0].status, "pending");
        assert!(approve(&mut state).is_some());
        assert_eq!(state.decisions[0].status, "resolved");
    }

    #[test]
    fn merging_all_sends_one_merge_per_chat() {
        let mut state = plan();
        state.apply_action(CardsAction::MergeSideChats("odec_1".into()).into());
        let merges: usize = state
            .pending_effects
            .iter()
            .map(|effect| match effect {
                BackendEffect::Batch(commands) => commands
                    .iter()
                    .filter(|c| matches!(c, ApiCommand::Plan(_)))
                    .count(),
                BackendEffect::Api(c) if matches!(c.as_ref(), ApiCommand::Plan(_)) => 1,
                _ => 0,
            })
            .sum();
        assert!(merges >= 1);
    }

    #[test]
    fn a_side_chat_message_goes_to_that_chat_once() {
        let mut state = plan();
        let send = CardsAction::SendSideChat {
            decision_id: "odec_1".into(),
            chat_id: "side_1".into(),
        };
        assert!(state.apply_action(send.clone().into()).is_none());
        state.apply_action(UiAction::InputChanged {
            id: "chat:plan:side_1".into(),
            text: " Why? ".into(),
        });
        let Some(BackendEffect::Stream(command)) = state.apply_action(send.clone().into()) else {
            panic!("nothing sent");
        };
        assert!(matches!(
            *command,
            StreamCommand::PlanSideChat { chat_id, body, .. }
                if chat_id == "side_1" && body.content == "Why?"
        ));
        assert!(state.apply_action(send.into()).is_none());
    }
}
