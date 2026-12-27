use crate::logic::plan::decision_chat::{
    parse_decision_chat_reply, resolve_smart_apply_action, ApplyContext, ApplyKind,
};
use crate::logic::plan::plan_card::{
    is_plan_decision, plan_questions, PlanAnswer, PLAN_OTHER_OPTION_ID,
};
use crate::logic::plan::plan_sections::find_display_section_by_heading;
use crate::logic::threads::status_ref_text::strip_status_refs;
use crate::{AppState, BackendEffect};
use roger_core::{CardsAction, OutcomeApply, TextInputTarget, UiCommand};
use roger_protocol::{
    DecisionCommand, OrchDecisionOption, OrchDecisionQuestion, SendDecisionChatBody,
    StreamCommand, StreamTarget,
};
use serde::{Deserialize, Serialize};

pub const OUTCOME_FIELD: &str = "dchat-edit";
const CLEAR_CONFIRM_MS: i64 = 4_000;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Discussion {
    decision_id: String,
    question_id: Option<String>,
    pub context_expanded: bool,
    pub clear_armed_ms: Option<i64>,
    pub editing: Option<String>,
    pub clearing: bool,
}

pub struct DiscussionScope<'a> {
    pub label: String,
    pub prompt: &'a str,
    pub options: &'a [OrchDecisionOption],
    pub allow_custom: bool,
}

pub fn discussion_target(decision_id: &str, question_id: Option<&str>) -> StreamTarget {
    StreamTarget::DecisionChat {
        decision_id: decision_id.to_string(),
        question_id: question_id.map(str::to_string),
    }
}

impl AppState {
    pub fn discussion_scope(
        &self,
        decision_id: &str,
        question_id: Option<&str>,
    ) -> Option<DiscussionScope<'_>> {
        let decision = self.decision_by_id(decision_id)?;
        let questions: Vec<&OrchDecisionQuestion> = if is_plan_decision(decision) {
            plan_questions(decision)
        } else {
            decision.questions.iter().collect()
        };
        let asked = question_id.and_then(|id| questions.iter().position(|q| q.id == id));
        Some(match asked {
            Some(index) => {
                let question = questions[index];
                DiscussionScope {
                    label: format!("Decision {}", index + 1),
                    prompt: &question.prompt,
                    options: &question.options,
                    allow_custom: question.allow_custom,
                }
            }
            None => DiscussionScope {
                label: "Decision".to_string(),
                prompt: &decision.question,
                options: &decision.options,
                allow_custom: true,
            },
        })
    }

    pub fn discussion_answer(
        &self,
        decision_id: &str,
        question_id: Option<&str>,
    ) -> (Option<String>, String) {
        let answer = self
            .answers(decision_id)
            .remove(question_id.unwrap_or(decision_id));
        let note = match (&answer, question_id) {
            (Some(answer), Some(_)) if answer.is_custom() => answer.custom_text.clone(),
            (Some(answer), Some(_)) => answer.note.clone(),
            (None, Some(_)) => String::new(),
            (_, None) => self.decision_note(decision_id).to_string(),
        };
        let option = answer.map(|answer: PlanAnswer| answer.option_id);
        (option.filter(|id| !id.is_empty()), note)
    }

    pub fn discussion(&self, decision_id: &str, question_id: Option<&str>) -> Option<&Discussion> {
        Some(&self.features.chats.discussion).filter(|d| {
            d.decision_id == decision_id && d.question_id.as_deref() == question_id
        })
    }

    fn discussion_mut(&mut self, decision_id: &str, question_id: Option<&str>) -> &mut Discussion {
        if self.discussion(decision_id, question_id).is_none() {
            self.features.chats.discussion = Discussion {
                decision_id: decision_id.to_string(),
                question_id: question_id.map(str::to_string),
                ..Discussion::default()
            };
        }
        &mut self.features.chats.discussion
    }

    pub(crate) fn toggle_discussion_context(
        &mut self,
        decision_id: &str,
        question_id: Option<&str>,
    ) {
        let view = self.discussion_mut(decision_id, question_id);
        view.context_expanded = !view.context_expanded;
    }

    pub(crate) fn arm_clear_discussion(&mut self, decision_id: &str, question_id: Option<&str>) {
        self.discussion_mut(decision_id, question_id).clear_armed_ms = Some(CLEAR_CONFIRM_MS);
    }

    pub(crate) fn disarm_clear_discussion(&mut self) {
        self.features.chats.discussion.clear_armed_ms = None;
    }

    pub(crate) fn expire_clear_confirm(&mut self, elapsed_ms: i64) -> bool {
        let armed = &mut self.features.chats.discussion.clear_armed_ms;
        match armed {
            Some(remaining) if *remaining <= elapsed_ms => {
                *armed = None;
                true
            }
            Some(remaining) => {
                *remaining -= elapsed_ms;
                false
            }
            None => false,
        }
    }

    pub(crate) fn clear_confirm_due_in(&self) -> Option<i64> {
        self.features.chats.discussion.clear_armed_ms
    }

    pub(crate) fn send_discussion(
        &mut self,
        decision_id: String,
        question_id: Option<String>,
    ) -> Option<BackendEffect> {
        let key = discussion_target(&decision_id, question_id.as_deref()).key();
        let drafts = &self.features.chats.drafts;
        let content = drafts.get(&key).map_or("", |d| d.trim()).to_string();
        let attached = self.features.composer.extras.get(&key);
        if content.is_empty() && attached.is_none_or(|e| e.attachments.is_empty()) {
            return None;
        }
        self.store_card_inputs();
        let (current_option_id, note) =
            self.discussion_answer(&decision_id, question_id.as_deref());
        let (anchored_section_heading, anchored_section_body) =
            self.anchored_discussion_section(&decision_id, question_id.as_deref());
        let body = SendDecisionChatBody {
            content,
            question_id,
            current_option_id,
            current_note: Some(note.trim().to_string()).filter(|note| !note.is_empty()),
            anchored_section_heading,
            anchored_section_body,
            ..Default::default()
        };
        self.start_stream(StreamCommand::DecisionChat { decision_id, body })
    }

    pub(crate) fn retry_discussion(
        &mut self,
        decision_id: String,
        question_id: Option<String>,
    ) -> Option<BackendEffect> {
        self.store_card_inputs();
        let (current_option_id, note) =
            self.discussion_answer(&decision_id, question_id.as_deref());
        let (anchored_section_heading, anchored_section_body) =
            self.anchored_discussion_section(&decision_id, question_id.as_deref());
        let body = SendDecisionChatBody {
            content: String::new(),
            question_id,
            current_option_id,
            current_note: Some(note.trim().to_string()).filter(|note| !note.is_empty()),
            anchored_section_heading,
            anchored_section_body,
            retry: true,
            ..Default::default()
        };
        self.start_stream(StreamCommand::DecisionChat { decision_id, body })
    }

    fn anchored_discussion_section(
        &self,
        decision_id: &str,
        question_id: Option<&str>,
    ) -> (Option<String>, Option<String>) {
        let Some(qid) = question_id else {
            return (None, None);
        };
        let Some(decision) = self.decision_by_id(decision_id) else {
            return (None, None);
        };
        if !is_plan_decision(decision) {
            return (None, None);
        }
        let Some(raw_heading) = decision
            .questions
            .iter()
            .find(|q| q.id == qid)
            .and_then(|q| q.section_heading.as_deref())
            .map(str::trim)
            .filter(|h| !h.is_empty())
        else {
            return (None, None);
        };
        let sections = self
            .features
            .cards
            .plan_view
            .as_ref()
            .map(|view| view.sections.as_slice())
            .unwrap_or(&[]);
        match find_display_section_by_heading(sections, raw_heading) {
            Some(sec) => (Some(sec.heading.clone()), Some(sec.body.clone())),
            None => (Some(raw_heading.to_string()), None),
        }
    }

    pub(crate) fn clear_discussion(
        &mut self,
        decision_id: String,
        question_id: Option<String>,
    ) -> Option<BackendEffect> {
        self.disarm_clear_discussion();
        let target = discussion_target(&decision_id, question_id.as_deref());
        if self.features.chats.live_reply(&target).is_some() {
            return None;
        }
        self.discussion_mut(&decision_id, question_id.as_deref())
            .clearing = true;
        self.request(DecisionCommand::ClearChat {
            decision_id,
            question_id: Some(question_id.unwrap_or_default()),
        })
    }

    pub(crate) fn discussion_cleared(&mut self, decision_id: &str, question_id: Option<&str>) {
        let key = discussion_target(decision_id, question_id).key();
        self.features.chats.errors.remove(&key);
        self.features.chats.discussion.clearing = false;
        self.set_info_toast("Decision chat cleared");
    }

    pub(crate) fn read_proposals(&mut self, decision_id: &str) {
        let Some(messages) = self.decision_chats.get(decision_id) else {
            return;
        };
        let replies = messages.iter().filter(|m| m.role != "user");
        let read: Vec<_> = replies
            .filter_map(|message| {
                let question_id = Some(message.question_id.as_str()).filter(|id| !id.is_empty());
                let scope = self.discussion_scope(decision_id, question_id)?;
                let reply = parse_decision_chat_reply(&message.content, scope.options);
                Some((message.id.clone(), reply))
            })
            .collect();
        self.features.chats.proposals.extend(read);
    }

    pub(crate) fn close_discussion_layer(&mut self) -> bool {
        let view = &mut self.features.chats.discussion;
        view.editing.take().is_some() || view.clear_armed_ms.take().is_some()
    }

    pub(crate) fn edit_outcome(
        &mut self,
        decision_id: &str,
        question_id: Option<&str>,
        message_id: String,
    ) -> Option<BackendEffect> {
        let reply = self.features.chats.proposals.get(&message_id)?;
        let text = match &reply.outcome {
            Some(outcome) if !outcome.summary.is_empty() => &outcome.summary,
            _ => &reply.fallback_summary,
        };
        let text = text.trim().to_string();
        self.discussion_mut(decision_id, question_id).editing = Some(message_id);
        self.apply_input(OUTCOME_FIELD, text);
        Some(BackendEffect::Ui(UiCommand::Focus {
            id: OUTCOME_FIELD.to_string(),
        }))
    }

    pub(crate) fn cancel_outcome_edit(&mut self) {
        self.features.chats.discussion.editing = None;
    }

    pub(crate) fn apply_outcome(
        &mut self,
        decision_id: &str,
        question_id: Option<&str>,
        message_id: &str,
        apply: OutcomeApply,
    ) {
        let edited = self
            .discussion(decision_id, question_id)
            .filter(|d| d.editing.as_deref() == Some(message_id))
            .map(|_| self.field_text(OUTCOME_FIELD).trim().to_string());
        if edited.as_deref() == Some("") {
            return;
        }
        let Some(reply) = self.features.chats.proposals.get(message_id).cloned() else {
            self.set_error_toast_no_autofix("That suggestion is no longer available");
            return;
        };
        self.store_card_inputs();
        let Some(scope) = self.discussion_scope(decision_id, question_id) else {
            return;
        };
        let (current_option_id, note) = self.discussion_answer(decision_id, question_id);
        let applied = resolve_smart_apply_action(
            match apply {
                OutcomeApply::Smart => ApplyKind::Smart,
                OutcomeApply::Custom => ApplyKind::Custom,
                OutcomeApply::Note => ApplyKind::Note,
            },
            &reply,
            edited.as_deref(),
            ApplyContext {
                options: scope.options,
                current_option_id: current_option_id.as_deref(),
                existing_note: &note,
                allow_custom: scope.allow_custom,
            },
        );
        let other = applied.option_id == PLAN_OTHER_OPTION_ID;
        self.apply_cards(CardsAction::PickOption {
            decision_id: decision_id.to_string(),
            question_id: question_id.unwrap_or(decision_id).to_string(),
            option_id: (!other).then_some(applied.option_id),
        });
        match question_id {
            Some(question_id) => {
                let answer = self.answer_mut(decision_id, question_id.to_string());
                if let Some(text) = applied.custom_text {
                    answer.custom_text = text;
                }
                if let Some(note) = applied.note {
                    answer.note = note;
                }
            }
            None => {
                // why: a decision without questions submits its own words from the card note.
                let answer = self.answer_mut(decision_id, decision_id.to_string());
                answer.custom_text.clear();
                if let Some(text) = applied.custom_text.or(applied.note) {
                    self.draft_mut(decision_id).note = text;
                }
            }
        }
        self.features.chats.discussion = Discussion::default();
        self.decision_discuss_open = false;
        if self.active_input == TextInputTarget::Discuss {
            self.active_input = TextInputTarget::Launcher;
        }
        self.set_success_toast(strip_status_refs(&applied.feedback_label).into_owned());
    }
}
