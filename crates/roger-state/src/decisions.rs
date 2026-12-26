//! Answering plans and decisions: what is typed for each card, the steps of a plan, the answer
//! that is sent, and the discussion next to it.

use crate::features::cards::{decision_draft_key, DecisionDraft};
use crate::features::chats::UNSAVED_PREFIX;
use crate::logic::plan::plan_card::{
    is_plan_decision, plan_questions, PlanAction, PLAN_OTHER_OPTION_ID,
};
use crate::logic::plan::plan_replies::{
    carry_over_plan_draft, create_plan_draft, find_previous_plan_decision, PlanDraft,
};
use crate::{AppState, BackendEffect, DeckCardKind};
use roger_core::{CardsAction, HoldAction};
use roger_protocol::*;

/// The part of a plan card that `plan_step` shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlanStage<'a> {
    Document,
    Question {
        index: usize,
        question: &'a OrchDecisionQuestion,
    },
    Approve,
}

impl AppState {
    // --- Steps and options ---

    pub fn plan_stage<'a>(&self, decision: &'a OrchDecision) -> PlanStage<'a> {
        let questions = plan_questions(decision);
        match self.plan_step {
            0 => PlanStage::Document,
            step => questions
                .get(step - 1)
                .map_or(PlanStage::Approve, |question| PlanStage::Question {
                    index: step - 1,
                    question,
                }),
        }
    }

    /// The document, one step for each question, and the approval.
    pub fn plan_step_count(decision: &OrchDecision) -> usize {
        plan_questions(decision).len() + 2
    }

    /// The question on screen, or the decision's own id when it asks nothing separately.
    pub fn current_question_id<'a>(&self, decision: &'a OrchDecision) -> &'a str {
        if is_plan_decision(decision) {
            return match self.plan_stage(decision) {
                PlanStage::Question { question, .. } => &question.id,
                PlanStage::Document | PlanStage::Approve => &decision.id,
            };
        }
        let last = decision.questions.len().saturating_sub(1);
        decision
            .questions
            .get(self.plan_step.min(last))
            .map_or(&decision.id, |question| &question.id)
    }

    /// Whether the card shows this option as the answer to a question.
    pub fn is_option_selected(
        &self,
        decision_id: &str,
        question_id: &str,
        option_id: &str,
    ) -> bool {
        self.answers(decision_id)
            .get(question_id)
            .is_some_and(|answer| answer.option_id == option_id)
    }

    pub(crate) fn select_option(&mut self, decision_id: String, option_id: String) {
        let Some(decision) = self.decision_by_id(&decision_id) else {
            return;
        };
        let current = self.current_question_id(decision);
        let offers = |question: &&OrchDecisionQuestion| {
            question.options.iter().any(|option| option.id == option_id)
        };
        let question_id = decision
            .questions
            .iter()
            .find(|question| question.id == current && offers(question))
            .or_else(|| decision.questions.iter().find(offers))
            .map_or_else(|| decision_id.clone(), |question| question.id.clone());
        self.apply_cards(CardsAction::PickOption {
            decision_id,
            question_id,
            option_id: Some(option_id),
        });
    }

    pub(crate) fn ensure_default_option(&mut self, decision: &OrchDecision) {
        if decision.status != "pending" || self.selected_options.contains_key(&decision.id) {
            return;
        }
        let recommended = decision.options.iter().find(|option| option.recommended);
        if let Some(option) = recommended.or_else(|| decision.options.first()) {
            self.selected_options
                .insert(decision.id.clone(), option.id.clone());
        }
    }

    // --- Input fields ---

    fn current_card_inputs(&self) -> Option<(String, String)> {
        let card = self.selected_deck_card()?;
        let question = card
            .decision_id
            .as_deref()
            .and_then(|id| self.decision_by_id(id))
            .map_or(card.id.as_str(), |d| self.current_question_id(d))
            .to_string();
        Some((card.id, question))
    }

    /// Keeps what was typed under the card and question it was typed for.
    pub(crate) fn store_card_inputs(&mut self) {
        let typed = !self.card_note_text.is_empty()
            || !self.plan_note.is_empty()
            || !self.custom_decision_text.is_empty();
        if self.card_inputs_for.is_none() && typed {
            self.card_inputs_for = self.current_card_inputs();
        }
        if let Some((card_id, question_id)) = self.card_inputs_for.clone() {
            let note = if self.card_note_text.is_empty() {
                self.plan_note.clone()
            } else {
                self.card_note_text.clone()
            };
            let custom = self.custom_decision_text.clone();
            let shown = self.answers(&card_id).remove(&question_id);
            let known = self.features.cards.drafts.contains_key(&card_id);
            if known || !note.is_empty() || !custom.is_empty() {
                let drafts = &mut self.features.cards.drafts;
                let draft = drafts.entry(card_id).or_default();
                draft.note = note;
                let saved = draft
                    .answers
                    .get(&question_id)
                    .map_or("", |answer| answer.custom_text.as_str());
                if saved != custom {
                    let answer = draft
                        .answers
                        .entry(question_id)
                        .or_insert_with(|| shown.unwrap_or_default());
                    if custom.trim().is_empty() {
                        answer.option_id.clear();
                    } else {
                        answer.option_id = PLAN_OTHER_OPTION_ID.to_string();
                    }
                    answer.custom_text = custom;
                }
            }
        }
        if let Some(task_id) = self.inspector_input_for.clone() {
            let text = self.inspector_input_text.clone();
            let drafts = &mut self.features.inspector.drafts;
            if text.is_empty() {
                drafts.remove(&task_id);
            } else {
                drafts.insert(task_id, text);
            }
        }
    }

    /// Fills the input fields for the card, question and thread now on screen.
    pub(crate) fn reconcile_card_inputs(&mut self) {
        self.keep_viewed_card();
        self.load_review_card();
        self.load_card_artifacts();
        self.load_plan_document();
        let current = self.current_card_inputs();
        if self.card_inputs_for.is_some() && self.card_inputs_for == current {
            self.store_card_inputs();
        } else {
            let moved = self.card_inputs_for.is_some();
            let draft = current
                .as_ref()
                .and_then(|(card_id, _)| self.features.cards.drafts.get(card_id));
            self.card_note_text = draft.map(|d| d.note.clone()).unwrap_or_default();
            self.plan_note = self.card_note_text.clone();
            self.custom_decision_text = current
                .as_ref()
                .and_then(|(_, question)| draft?.answers.get(question))
                .map(|answer| answer.custom_text.clone())
                .unwrap_or_default();
            self.card_inputs_for = current;
            if moved && self.decision_discuss_open {
                let effect = self.load_discussion();
                self.pending_effects.extend(effect);
            }
        }
        if self.inspector_input_for != self.inspector_task_id {
            let drafts = &self.features.inspector.drafts;
            let text = self
                .inspector_task_id
                .as_ref()
                .and_then(|id| drafts.get(id));
            self.inspector_input_text = text.cloned().unwrap_or_default();
            self.inspector_input_for = self.inspector_task_id.clone();
        }
    }

    /// Changes a draft from outside its input fields, which then show the new text.
    pub(crate) fn draft_mut(&mut self, card_id: &str) -> &mut DecisionDraft {
        self.card_inputs_for = None;
        self.card_note_text.clear();
        self.plan_note.clear();
        self.custom_decision_text.clear();
        self.features
            .cards
            .drafts
            .entry(card_id.to_string())
            .or_default()
    }

    pub(crate) fn clear_card_note(&mut self) {
        self.card_note_text.clear();
        self.plan_note.clear();
    }

    /// Enter in the note field of a card.
    pub(crate) fn submit_card_note(&mut self) -> Option<BackendEffect> {
        let note = self.card_note_text.trim().to_string();
        let card = self.selected_deck_card();
        if note.is_empty() {
            return None;
        }
        if let Some(card) = card.as_ref().filter(|card| self.hold_offer(card).is_some()) {
            return self.apply_hold(HoldAction::Hold(card.id.clone()));
        }
        match card.as_ref().map(|card| (card.kind, &card.decision_id)) {
            Some((DeckCardKind::Plan, Some(id))) => self.resolve_decision(id, PlanAction::Revise),
            Some((DeckCardKind::Decision, Some(id))) => {
                self.resolve_decision(id, PlanAction::Approve)
            }
            _ => {
                let task_id = card
                    .map(|card| card.task_id)
                    .or_else(|| self.selected_task_id.clone())?;
                let effect = self.send_to_thread(&task_id, note, "Note");
                if effect.is_some() || self.connection.is_demo() {
                    self.clear_card_note();
                }
                effect
            }
        }
    }

    // --- Answering ---

    pub(crate) fn resolve_decision(
        &mut self,
        decision_id: &str,
        action: PlanAction,
    ) -> Option<BackendEffect> {
        self.resolve_decision_with(decision_id, action, None)
    }

    pub(crate) fn resolve_decision_with(
        &mut self,
        decision_id: &str,
        action: PlanAction,
        extra: Option<&str>,
    ) -> Option<BackendEffect> {
        let approve = action == PlanAction::Approve;
        if self.block_if_read_only(if approve {
            "approving decision"
        } else {
            "revising decision"
        }) {
            return None;
        }
        if approve && self.hold_for_unmerged_edits(decision_id) {
            return None;
        }
        let Some(decision) = self.decision_by_id(decision_id).cloned() else {
            self.set_error_toast_no_autofix("That decision is no longer waiting");
            return None;
        };
        if let Some(blocker) = self.attachments_blocker(&decision_draft_key(decision_id)) {
            self.set_warning_toast(blocker);
            return None;
        }
        let body = match self.decision_answer(&decision, action, extra) {
            Ok(body) => body,
            Err(needed) => {
                if approve {
                    if let Some(index) = self.unanswered_question(decision_id) {
                        let offset = usize::from(is_plan_decision(&decision));
                        self.plan_step = index + offset;
                    }
                }
                self.set_warning_toast(needed);
                return None;
            }
        };
        let answer = body.answer.clone().unwrap_or_default();
        let effect = if self.connection.is_demo() {
            None
        } else {
            let effect = self.request(DecisionCommand::Resolve {
                decision_id: decision_id.to_string(),
                body,
            });
            effect.as_ref()?;
            effect
        };

        let now = self.now_iso();
        if let Some(known) = self.decisions.iter_mut().find(|d| d.id == decision_id) {
            known.status = "resolved".to_string();
            known.answer = Some(answer.clone());
            known.outcome = Some(if approve { "approved" } else { "revise" }.to_string());
            known.resolved_at = Some(now);
        }
        let headline = answer.lines().next().unwrap_or_default().to_string();
        let activity = if approve {
            format!("Resuming with: {headline}")
        } else {
            "Revising plan from feedback".to_string()
        };
        let task_id = decision.task_id.clone();
        self.edit_task(&task_id, |task| {
            if matches!(
                task.status,
                OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval
            ) || task.work_stage == "plan"
            {
                task.status = OrchTaskStatus::Running;
                if approve {
                    task.work_stage = "implement".to_string();
                }
                task.current_activity = Some(activity.clone());
            }
        });
        if self
            .task_by_id(&task_id)
            .is_some_and(|task| task.current_activity.as_ref() == Some(&activity))
        {
            self.live_activity.insert(task_id, activity);
        }
        if self.connection.is_demo() {
            self.clear_decision_draft(decision_id);
        }
        self.set_success_toast(match (is_plan_decision(&decision), approve) {
            (true, true) => "Plan approved — starting build".to_string(),
            (true, false) => "Revision requested — updating plan read-only".to_string(),
            (false, _) => format!("Decision sent: {headline}"),
        });
        self.plan_step = 0;
        self.sync_task_to_selected_deck();
        effect
    }

    /// Closes the cards of a thread that was given something else to do. A plan ends as "revise",
    /// so one nobody approved is never built.
    pub fn resolve_pending_decisions_for_new_turn(
        &mut self,
        task_id: &str,
        answer: Option<&str>,
    ) -> bool {
        let now = self.now_iso();
        let answer = answer.map(str::trim).filter(|answer| !answer.is_empty());
        let mut closed = Vec::new();
        for decision in &mut self.decisions {
            if decision.task_id != task_id || decision.status != "pending" {
                continue;
            }
            decision.status = "resolved".to_string();
            if matches!(decision.kind.as_str(), "plan" | "results") {
                decision.outcome = Some("revise".to_string());
            }
            if let Some(answer) = answer {
                decision.answer = Some(answer.to_string());
            }
            decision.resolved_at.get_or_insert_with(|| now.clone());
            closed.push(decision.id.clone());
        }
        for decision_id in &closed {
            self.stop_plan_side_chats(decision_id);
        }
        if !closed.is_empty() {
            self.clamp_deck_selection();
        }
        !closed.is_empty()
    }

    /// Moves what was written for a plan to the version that replaces it.
    pub(crate) fn carry_plan_draft(&mut self, next: &OrchDecision) {
        if !is_plan_decision(next) || self.decision_by_id(&next.id).is_some() {
            return;
        }
        let Some(previous) = find_previous_plan_decision(&self.decisions, next).cloned() else {
            return;
        };
        self.store_card_inputs();
        let Some(draft) = self.features.cards.drafts.remove(&previous.id) else {
            return;
        };
        let from = PlanDraft {
            note: draft.note,
            answers: draft.answers,
            selected_option_id: self
                .selected_options
                .get(&previous.id)
                .cloned()
                .unwrap_or_default(),
            ..create_plan_draft(&previous)
        };
        let carried = carry_over_plan_draft(&previous, &from, next);
        if next
            .options
            .iter()
            .any(|o| o.id == carried.selected_option_id)
        {
            self.selected_options
                .insert(next.id.clone(), carried.selected_option_id);
        }
        let to = self.draft_mut(&next.id);
        to.note = carried.note;
        to.answers = carried.answers;
        to.build_model = draft.build_model;
        let extras = &mut self.features.composer.extras;
        if let Some(files) = extras.remove(&decision_draft_key(&previous.id)) {
            extras.insert(decision_draft_key(&next.id), files);
        }
    }

    // --- Discussion ---

    /// The decision card on screen and the question being discussed, if it has several.
    pub fn discussed(&self) -> Option<(String, Option<String>)> {
        let decision_id = self.selected_deck_card()?.decision_id?;
        let decision = self.decision_by_id(&decision_id)?;
        let question = self.current_question_id(decision);
        let question = (question != decision_id).then(|| question.to_string());
        Some((decision_id, question))
    }

    pub(crate) fn load_discussion(&mut self) -> Option<BackendEffect> {
        let (decision_id, question_id) = self.discussed()?;
        self.show_decision_chat(&decision_id);
        self.request(DecisionCommand::Chat {
            decision_id,
            question_id,
        })
    }

    pub(crate) fn receive_decision_chat(
        &mut self,
        decision_id: &str,
        question_id: Option<&str>,
        messages: Vec<OrchDecisionChatMessage>,
    ) {
        let known = self
            .decision_chats
            .entry(decision_id.to_string())
            .or_default();
        known.retain(|message| message.question_id != question_id.unwrap_or_default());
        known.extend(messages);
        self.show_decision_chat(decision_id);
    }

    pub(crate) fn show_decision_chat(&mut self, decision_id: &str) {
        self.read_proposals(decision_id);
        let Some((shown, question_id)) = self.discussed() else {
            return;
        };
        if shown != decision_id || self.connection.is_demo() {
            return;
        }
        let target = StreamTarget::DecisionChat {
            decision_id: shown,
            question_id: question_id.clone(),
        };
        let mut messages: Vec<(String, String)> = self
            .decision_chats
            .get(decision_id)
            .into_iter()
            .flatten()
            .filter(|message| message.question_id == question_id.as_deref().unwrap_or_default())
            .map(|message| (message.role.clone(), message.content.clone()))
            .collect();
        if let Some(reply) = self.features.chats.live_reply(&target) {
            if !reply.text.is_empty() {
                messages.push(("assistant".to_string(), reply.text.clone()));
            }
        }
        self.discuss_messages = messages;
    }

    pub(crate) fn ask_discuss(&mut self, prompt: String) -> Option<BackendEffect> {
        let message_id = format!("{UNSAVED_PREFIX}{}", self.state_rev);
        if self.connection.is_demo() {
            self.answer_demo_question(prompt);
            self.discuss_input_text.clear();
            self.scroll_discussion("discuss:default", &message_id);
            return None;
        }
        let created_at = self.now_iso();
        if let Some((decision_id, question_id)) = self.discussed() {
            let answer = self
                .answers(&decision_id)
                .remove(question_id.as_deref().unwrap_or(&decision_id));
            let effect = self.start_stream(StreamCommand::DecisionChat {
                decision_id: decision_id.clone(),
                body: SendDecisionChatBody {
                    content: prompt.clone(),
                    question_id: question_id.clone(),
                    current_option_id: answer
                        .map(|answer| answer.option_id)
                        .filter(|id| !id.is_empty()),
                    current_note: Some(self.card_note_text.trim().to_string())
                        .filter(|note| !note.is_empty()),
                    ..Default::default()
                },
            })?;
            self.decision_chats
                .entry(decision_id.clone())
                .or_default()
                .push(OrchDecisionChatMessage {
                    id: message_id.clone(),
                    decision_id: decision_id.clone(),
                    question_id: question_id.unwrap_or_default(),
                    role: "user".to_string(),
                    content: prompt,
                    created_at,
                    ..Default::default()
                });
            self.show_decision_chat(&decision_id);
            self.discuss_input_text.clear();
            self.scroll_discussion(&format!("dchat:{decision_id}"), &message_id);
            return Some(effect);
        }
        let Some(chat_id) = self.active_standalone_chat().map(|chat| chat.id.clone()) else {
            self.set_error_toast_no_autofix("Not sent: open a chat or a decision first");
            return None;
        };
        let effect = self.start_stream(StreamCommand::StandaloneChat {
            chat_id: chat_id.clone(),
            body: StreamSideChatBody {
                content: prompt.clone(),
                ..Default::default()
            },
        })?;
        if let Some(chat) = self.standalone_chats.iter_mut().find(|c| c.id == chat_id) {
            chat.messages.push(OrchStandaloneChatMessage {
                id: message_id.clone(),
                chat_id: chat_id.clone(),
                role: "user".to_string(),
                content: prompt,
                created_at,
                ..Default::default()
            });
        }
        self.discuss_input_text.clear();
        self.scroll_discussion(&format!("sc:{chat_id}"), &message_id);
        Some(effect)
    }

    fn scroll_discussion(&mut self, scope: &str, message_id: &str) {
        let height = (self.discuss_messages.len() as f32 * 84.0).max(360.0);
        self.chat_scroll.on_transcript_updated(
            scope,
            Some(message_id),
            height,
            self.chat_scroll.client_height.max(320.0),
        );
    }

    fn answer_demo_question(&mut self, prompt: String) {
        let asked = prompt.to_ascii_lowercase();
        let answer = if asked.contains("trade-off") {
            "localStorage persists across browser restarts with zero server cost; sessionStorage clears automatically when the tab closes."
        } else if asked.contains("edge") {
            "Watch out for private browsing quota errors and JSON parse failures on older basket payloads—wrap reads in try/catch."
        } else {
            "Checked src/cart.js read-only: basket state is already JSON-serializable with no server dependency."
        };
        self.discuss_messages.push(("user".to_string(), prompt));
        self.discuss_messages
            .push(("assistant".to_string(), answer.to_string()));
    }
}
