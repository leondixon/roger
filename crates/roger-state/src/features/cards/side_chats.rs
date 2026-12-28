use crate::features::cards::decision_question_draft_key;
use crate::fields::chat_field;
use crate::logic::plan::plan_side_chats::{
    derive_side_chat_tab_title, unmerged_side_chats_for_decision, SIDE_CHAT_TITLE_MAX,
};
use crate::{AppState, BackendEffect};
use roger_core::{ChatsAction, UiCommand};
use roger_protocol::{
    CreatePlanRefinementsBody, CreatePlanSideChatBody, PlanCommand, SendPlanSideChatMessageBody,
    StreamTarget,
};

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
        let text = typed.map_or("", |text| text.trim()).to_string();
        let attachments = self.ready_attachments(&key);
        if text.is_empty() && attachments.is_empty() {
            return None;
        }
        if let Some(blocker) = self.attachments_blocker(&key) {
            self.set_warning_toast(blocker);
            return None;
        }
        let model_override = self
            .features
            .chats
            .plan_side_chats
            .iter()
            .find(|chat| chat.id == chat_id)
            .and_then(|chat| chat.model_override.clone());
        let content = if text.is_empty() && !attachments.is_empty() {
            "See the attached files.".to_string()
        } else {
            text
        };
        self.request(PlanCommand::SendSideChatMessage {
            decision_id,
            chat_id,
            body: SendPlanSideChatMessageBody {
                content,
                attachments,
                model_override,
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
            .and_then(|chat| chat.model_override.clone());
        self.request(PlanCommand::SendSideChatMessage {
            decision_id,
            chat_id,
            body: SendPlanSideChatMessageBody {
                content,
                attachments: Vec::new(),
                model_override,
            },
        })
    }

    pub(crate) fn stop_plan_side_chat(&mut self, chat_id: String) -> Option<BackendEffect> {
        let target = StreamTarget::PlanSideChat {
            chat_id: chat_id.clone(),
        };
        let has_local = self.features.chats.is_local(&target);
        self.features.cards.plan_side_chat_progress.remove(&chat_id);
        let decision_id = self
            .features
            .chats
            .plan_side_chats
            .iter()
            .find(|chat| chat.id == chat_id)
            .map(|chat| chat.decision_id.clone());
        if let Some(decision_id) = decision_id {
            let stop = self.request(PlanCommand::StopSideChat {
                decision_id,
                chat_id: chat_id.clone(),
            });
            if stop.is_some() || !self.connection.is_live() {
                if let Some(chat) = self
                    .features
                    .chats
                    .plan_side_chats
                    .iter_mut()
                    .find(|chat| chat.id == chat_id)
                {
                    chat.working = false;
                }
            }
            if let Some(stop) = stop {
                if has_local {
                    self.pending_effects.push(BackendEffect::StopStream(target));
                }
                return Some(stop);
            }
        }
        has_local.then_some(BackendEffect::StopStream(target))
    }

    fn resolve_question_section_heading(
        &self,
        decision_id: &str,
        question_id: &str,
    ) -> Option<String> {
        let decision = self.decision_by_id(decision_id)?;
        let question = decision.questions.iter().find(|q| q.id == question_id)?;
        self.features
            .cards
            .plan_view
            .as_ref()
            .and_then(|view| view.context_for_question(question))
            .map(|ctx| ctx.heading)
            .or_else(|| {
                question
                    .section_heading
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
    }

    pub(crate) fn send_question_refinement(
        &mut self,
        decision_id: String,
        question_id: String,
    ) -> Option<BackendEffect> {
        let draft_key = decision_question_draft_key(&decision_id, &question_id);
        if let Some(blocker) = self.attachments_blocker(&draft_key) {
            self.set_warning_toast(blocker);
            return None;
        }
        let text = self
            .step_note_value(&decision_id, &question_id)
            .trim()
            .to_string();
        let attachments = self.question_attachments(&decision_id, &question_id);
        if text.is_empty() && attachments.is_empty() {
            return None;
        }
        let section_heading = self.resolve_question_section_heading(&decision_id, &question_id);
        let content = if text.is_empty() && !attachments.is_empty() {
            "See the attached files.".to_string()
        } else {
            text
        };
        let effect = self.request(PlanCommand::CreateRefinements {
            decision_id: decision_id.clone(),
            body: CreatePlanRefinementsBody {
                content,
                quotes: Vec::new(),
                attachments,
                question_id: Some(question_id.clone()),
                section_heading,
                auto_split: false,
            },
        })?;
        if let Some(answer) = self.draft_mut(&decision_id).answers.get_mut(&question_id) {
            if answer.is_custom() {
                answer.custom_text.clear();
            } else {
                answer.note.clear();
            }
        }
        self.features.composer.extras.remove(&draft_key);
        Some(effect)
    }

    pub(crate) fn open_question_side_chat(
        &mut self,
        decision_id: String,
        question_id: String,
    ) -> Option<BackendEffect> {
        if let Some(existing_id) = self
            .features
            .chats
            .plan_side_chats
            .iter()
            .find(|chat| {
                chat.decision_id == decision_id
                    && chat.status == "open"
                    && chat.question_id.as_deref() == Some(question_id.as_str())
            })
            .map(|chat| chat.id.clone())
        {
            return self.show_plan_side_chat(decision_id, Some(existing_id));
        }
        let section_heading = self.resolve_question_section_heading(&decision_id, &question_id);
        let prompt = self
            .decision_by_id(&decision_id)
            .and_then(|d| d.questions.iter().find(|q| q.id == question_id))
            .map(|q| q.prompt.as_str())
            .unwrap_or("");
        let title = derive_side_chat_tab_title(prompt, SIDE_CHAT_TITLE_MAX);
        self.request(PlanCommand::CreateSideChat {
            decision_id,
            body: CreatePlanSideChatBody {
                highlight_text: String::new(),
                section_heading,
                title: Some(title),
                question_id: Some(question_id),
            },
        })
    }

    pub(crate) fn restore_settled_refinements(
        &mut self,
        decision_id: String,
    ) -> Option<BackendEffect> {
        let commands: Vec<roger_protocol::ApiCommand> = self
            .settled_plan_pills(&decision_id)
            .into_iter()
            .map(|chat| {
                PlanCommand::SettleSideChat {
                    decision_id: decision_id.clone(),
                    chat_id: chat.id.clone(),
                    settled: false,
                }
                .into()
            })
            .collect();
        self.request_batch(commands)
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
