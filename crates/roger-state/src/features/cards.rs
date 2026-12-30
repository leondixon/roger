pub mod approval;
mod blocked;
pub mod catch_up;
pub mod hold;
pub mod machine_run;
pub mod mcp;
pub mod reply;
pub mod results;
mod plan;
pub mod plan_document;
pub mod plan_edit;
mod settle;
mod side_chats;
pub mod terminal;
pub mod ticket;
pub mod tool_fix;
pub mod vault;
pub mod worker_pair;
pub mod workspace_repo;

pub use approval::{approval_field, ApprovalDraft, ApprovalForm};
pub use results::ResultsState;
pub(crate) use settle::OnSuccess;

use crate::features::composer::UploadState;
use crate::fields::plan_reply_field;
use crate::approvals::ApprovalRule;
use crate::decisions::PlanStage;
use crate::logic::integrations::models::{
    format_task_model_label, is_antigravity_detected, is_claude_detected,
};
use crate::logic::integrations::provider_limits::{active_limit_reason, uses_limited_provider};
use crate::logic::plan::plan_card::{
    build_initial_plan_answers, can_offer_build_model, format_plan_submission,
    is_plan_decision, is_question_step_valid, plan_questions, resolve_approval_build_model,
    BuildModelChoice, PlanAction, PlanAnswer, PlanAnswers, PlanSubmission,
    DEFAULT_STAGE2_BUILD_AGENT, DEFAULT_STAGE2_BUILD_MODEL, DEFAULT_USE_BUILD_MODEL,
    PLAN_OTHER_OPTION_ID,
};
use crate::logic::plan::plan_replies::{
    create_plan_draft, merge_plan_reply, unsent_decision_notes, PlanDraft,
};
use crate::logic::threads::build_copy::describe_build;
use crate::logic::threads::thread_context::ReplyCard;
use crate::permissions::is_thread_chat;
use crate::logic::integrations::hold_request::HoldRequest;
use crate::{AppState, BackendEffect, DeckCardKind};
use roger_core::{
    CanvasMode, CardsAction, HoldAction, InlinePlanViewMode, MachineRunAction, PermissionTier,
    ResultsAction, SidePlanView, UiAction,
};
use roger_protocol::{
    Attachment, MachineRunPhase, OrchDecision, OrchPlanQuote, OrchPlanReply, OrchPlanSideChat,
    PermissionRequestEvent, PlanCommand, PlanReplyMessageBody, ResolveDecisionBody, TierChoice,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// why: what is written on one decision card is never shared with another.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DecisionDraft {
    pub note: String,
    /// why: a decision without questions keeps its answer under its own id.
    pub answers: PlanAnswers,
    pub use_build_model: Option<bool>,
    pub quotes: Vec<OrchPlanQuote>,
    pub sent_notes: HashMap<String, String>,
    pub sent_files: HashMap<String, Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanBuildModelOffer {
    pub agent: String,
    pub model: String,
    pub name: String,
    pub title: String,
    pub description: String,
    pub checked: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReplyProgress {
    pub activity: Option<String>,
    pub preview: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ExplainerStatus {
    pub status: String,
    pub reason: Option<String>,
    pub artifact_id: Option<String>,
}

impl ExplainerStatus {
    pub fn is_running(&self) -> bool {
        matches!(self.status.as_str(), "queued" | "generating")
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CardsState {
    #[serde(skip)]
    pub mcp: mcp::McpCards,
    #[serde(skip)]
    pub worker_pair: worker_pair::WorkerPairCards,
    #[serde(skip)]
    pub workspace_repo: workspace_repo::WorkspaceRepoCards,
    #[serde(skip)]
    pub machine_runs: machine_run::MachineRunCards,
    #[serde(skip)]
    pub terminal: terminal::TerminalCards,
    #[serde(skip)]
    pub(crate) panels: tool_fix::ActionPanels,
    #[serde(skip)]
    pub vault: vault::VaultCards,
    #[serde(skip)]
    pub(crate) holds: HashMap<String, HoldRequest>,
    #[serde(skip)]
    pub(crate) pending_terminal_task_id: Option<String>,
    pub drafts: HashMap<String, DecisionDraft>,
    pub approvals: HashMap<String, ApprovalDraft>,
    pub expanded_previews: HashSet<String>,
    // why: cards arriving around the viewed one must not put another under the finger.
    pub(crate) viewed_card: Option<(String, usize)>,
    pub(crate) request_threads: HashMap<String, String>,
    /// why: kept so a failed rule answer can still reach the user.
    pub(crate) rule_answers: HashMap<String, PermissionRequestEvent>,
    pub(crate) session_rules: Vec<ApprovalRule>,
    pub plan_replies: Vec<OrchPlanReply>,
    pub plan_reply_progress: HashMap<String, ReplyProgress>,
    pub plan_side_chat_progress: HashMap<String, ReplyProgress>,
    pub inline_plan_view: HashMap<String, InlinePlanViewMode>,
    pub expanded_diff_blocks: HashSet<String>,
    pub plan_reply_drafts: HashMap<String, String>,
    pub(crate) plan_reply_queue: HashMap<String, (String, Vec<Attachment>)>,
    pub open_plan_reply: HashMap<String, String>,
    pub explainers_by_decision: HashMap<String, ExplainerStatus>,
    pub(crate) listed_side_chats: HashSet<String>,
    pub confirm_unmerged: Option<String>,
    pub approve_after_merge: Option<String>,
    pub side_plan: HashMap<String, SidePlanView>,
    pub plan_edit: Option<plan_edit::PlanEdit>,
    pub no_summary_model: bool,
    pub(crate) read_tickets: HashSet<String>,
    pub(crate) ticket_open: HashMap<String, bool>,
    #[serde(skip)]
    pub plan_view: Option<plan_document::PlanDocumentView>,
    #[serde(skip)]
    pub(crate) plan_reading: HashMap<String, plan_document::PlanReading>,
    #[serde(skip)]
    pub return_to_decision_step: Option<(String, usize)>,
    pub explainers_by_task: HashMap<String, ExplainerStatus>,
    pub reply_cards: Vec<ReplyCard>,
    pub results: ResultsState,
    pub catch_up: catch_up::CatchUpState,
    pub(crate) on_success: HashMap<String, OnSuccess>,
}

impl AppState {
    pub(crate) fn apply_cards(&mut self, action: CardsAction) -> Option<BackendEffect> {
        match action {
            CardsAction::SetNote { decision_id, text } => {
                let custom_qid = self
                    .decision_by_id(&decision_id)
                    .filter(|d| !is_plan_decision(d))
                    .map(|d| self.current_question_id(d).to_string())
                    .filter(|qid| {
                        qid != &decision_id
                            && self.is_option_selected(&decision_id, qid, PLAN_OTHER_OPTION_ID)
                    });
                if let Some(qid) = custom_qid {
                    self.answer_mut(&decision_id, qid).custom_text = text.clone();
                }
                self.draft_mut(&decision_id).note = text;
            }
            CardsAction::PickOption {
                decision_id,
                question_id,
                option_id,
            } => {
                if question_id == decision_id {
                    if let Some(option_id) = &option_id {
                        self.selected_options
                            .insert(decision_id.clone(), option_id.clone());
                    }
                }
                let picking_other = option_id.is_none();
                self.answer_mut(&decision_id, question_id.clone()).option_id =
                    option_id.unwrap_or_else(|| PLAN_OTHER_OPTION_ID.to_string());
                if picking_other {
                    let is_plan = self
                        .decision_by_id(&decision_id)
                        .is_some_and(is_plan_decision);
                    let field = if is_plan && question_id != decision_id {
                        crate::fields::step_note_field(&decision_id, &question_id)
                    } else {
                        crate::fields::note_field(&decision_id)
                    };
                    return Some(BackendEffect::Ui(roger_core::UiCommand::Focus { id: field }));
                }
            }
            CardsAction::SetAnswer {
                decision_id,
                question_id,
                text,
            } => {
                let answer = self.answer_mut(&decision_id, question_id);
                answer.option_id = PLAN_OTHER_OPTION_ID.to_string();
                answer.custom_text = text;
            }
            CardsAction::SetAnswerNote {
                decision_id,
                question_id,
                text,
            } => self.answer_mut(&decision_id, question_id).note = text,
            CardsAction::AnswerPermission {
                permission_id,
                tier,
                option_id,
            } => return self.answer_permission(&permission_id, tier, option_id.as_deref()),
            CardsAction::TogglePreview(permission_id) => {
                let expanded = &mut self.features.cards.expanded_previews;
                if !expanded.remove(&permission_id) {
                    expanded.insert(permission_id);
                }
            }
            CardsAction::ShowSlackSource {
                approval_id,
                source,
            } => return self.show_slack_source(&approval_id, source),
            CardsAction::TogglePayload(approval_id) => self.toggle_payload(&approval_id),
            CardsAction::SetRejecting {
                approval_id,
                rejecting,
            } => return self.set_rejecting(&approval_id, rejecting),
            CardsAction::OpenDestinations {
                approval_id,
                popover,
                anchor,
            } => return self.open_destinations(&approval_id, popover, anchor),
            CardsAction::PickDestination {
                approval_id,
                popover,
                channel,
            } => return self.pick_destination(&approval_id, popover, *channel),
            CardsAction::SetApprovalChoice {
                approval_id,
                field,
                value,
            } => self.set_approval_choice(&approval_id, field, value),
            CardsAction::RevertApprovalField { approval_id, field } => {
                self.revert_approval_field(&approval_id, field);
            }
            CardsAction::ApproveRequest(approval_id) => return self.approve_request(&approval_id),
            CardsAction::RejectRequest(approval_id) => return self.reject_request(&approval_id),
            CardsAction::SendBackSlackPost(approval_id) => {
                return self.send_back_slack_post(&approval_id)
            }
            CardsAction::DismissReply(card_id) => self.dismiss_reply_card(&card_id),
            CardsAction::SendReply(card_id) => return self.send_card_reply(&card_id),
            CardsAction::ContinueReplyInChat(card_id) => {
                return self.continue_reply_in_chat(&card_id)
            }
            CardsAction::Hold(action) => return self.apply_hold(action),
            CardsAction::Mcp { setup_id, action } => return self.apply_mcp_card(&setup_id, action),
            CardsAction::WorkerPair { card_id, action } => {
                return self.apply_worker_pair_card(&card_id, action)
            }
            CardsAction::WorkspaceRepo { card_id, action } => {
                return self.apply_workspace_repo_card(&card_id, action)
            }
            CardsAction::MachineRun { task_id, action } => {
                return self.apply_machine_run(&task_id, action)
            }
            CardsAction::Vault { card_id, action } => {
                return self.apply_vault_card(&card_id, action)
            }
            CardsAction::UpdatePlan(decision_id) => return self.update_plan(&decision_id),
            CardsAction::SetBuildModel {
                decision_id,
                enabled,
            } => self.draft_mut(&decision_id).use_build_model = Some(enabled),
            CardsAction::OpenPlanReply {
                decision_id,
                reply_id,
            } => {
                let open = &mut self.features.cards.open_plan_reply;
                self.features.chats.active_plan_side_chat.remove(&decision_id);
                match reply_id {
                    Some(reply_id) => open.insert(decision_id, reply_id),
                    None => open.remove(&decision_id),
                };
            }
            CardsAction::DraftPlanReply { reply_id, text } => {
                self.features.cards.plan_reply_drafts.insert(reply_id, text);
            }
            CardsAction::SendPlanReply(reply_id) => return self.send_plan_reply(reply_id),
            CardsAction::Results(action) => return self.apply_results(action),
            CardsAction::ShowSideChat {
                decision_id,
                chat_id,
            } => return self.show_plan_side_chat(decision_id, chat_id),
            CardsAction::SendSideChat {
                decision_id,
                chat_id,
            } => return self.send_plan_side_chat(decision_id, chat_id),
            CardsAction::UseSideChatStarter {
                decision_id,
                chat_id,
                prompt,
            } => return self.use_plan_side_chat_starter(decision_id, chat_id, prompt),
            CardsAction::StopSideChat(chat_id) => return self.stop_plan_side_chat(chat_id),
            CardsAction::MergeSideChats(decision_id) => self.merge_plan_side_chats(&decision_id),
            CardsAction::SubmitNote => return self.submit_card_note(),
            CardsAction::OpenDeckCard(index) => {
                self.apply_action_inner(UiAction::SelectDeckIndex(index));
                return self.apply_action_inner(UiAction::SetCanvasMode(CanvasMode::Cards));
            }
            CardsAction::TogglePlanChanges(decision_id) => self.toggle_plan_changes(&decision_id),
            CardsAction::TogglePlanCompare(decision_id) => self.toggle_plan_compare(&decision_id),
            CardsAction::TogglePlanSummary(decision_id) => {
                return self.toggle_plan_summary(&decision_id)
            }
            CardsAction::SelectPlanSection {
                decision_id,
                section_id,
            } => self.select_plan_section(&decision_id, section_id),
            CardsAction::TogglePlanSections(decision_id) => self.toggle_plan_sections(&decision_id),
            CardsAction::EditPlan(decision_id) => return self.edit_plan(&decision_id),
            CardsAction::TogglePlanPreview => self.toggle_plan_preview(),
            CardsAction::CancelPlanEdit => return self.cancel_plan_edit(),
            CardsAction::ShowSidePlan { chat_id, view } => {
                self.features.cards.side_plan.insert(chat_id, view);
            }
            CardsAction::SetInlinePlanView { decision_id, mode } => {
                self.features
                    .cards
                    .inline_plan_view
                    .insert(decision_id, mode);
            }
            CardsAction::ToggleInlineDiffBlock { key } => {
                let expanded = &mut self.features.cards.expanded_diff_blocks;
                if !expanded.remove(&key) {
                    expanded.insert(key);
                }
            }
            CardsAction::SendQuestionRefinement {
                decision_id,
                question_id,
            } => return self.send_question_refinement(decision_id, question_id),
            CardsAction::OpenQuestionSideChat {
                decision_id,
                question_id,
            } => return self.open_question_side_chat(decision_id, question_id),
            CardsAction::RestoreSettledRefinements(decision_id) => {
                return self.restore_settled_refinements(decision_id)
            }
            CardsAction::ViewInPlan {
                decision_id,
                heading,
            } => self.view_in_plan(&decision_id, heading.as_deref()),
            CardsAction::ToggleTicketContext(decision_id) => {
                self.toggle_ticket_context(&decision_id)
            }
            CardsAction::OpenCatchUp(task_id) => return self.toggle_catch_up(task_id),
            CardsAction::CloseCatchUp(task_id) => self.close_catch_up(&task_id),
            CardsAction::RefreshCatchUp(task_id) => return self.refresh_catch_up(task_id),
            CardsAction::CancelUnmergedApprove => self.features.cards.confirm_unmerged = None,
            CardsAction::TerminalCard { card_id, action } => {
                return self.apply_terminal_card(&card_id, action)
            }
            CardsAction::InstallTool {
                machine,
                tool,
                sign_in_only,
                then,
            } => return self.install_tool(machine, tool, sign_in_only, then),
            CardsAction::ShowActionTerminal(card_id) => self.show_action_terminal(&card_id),
            CardsAction::CloseActionPanel(deck_id) => self.close_action_panel(&deck_id),
            CardsAction::OpenTerminalForTarget(target) => {
                return self.open_terminal_for_target(target)
            }
            CardsAction::OpenDecisionOptionTerminal {
                decision_id,
                option_id,
            } => return self.open_decision_option_terminal(&decision_id, &option_id),
        }
        None
    }

    pub(crate) fn keep_viewed_card(&mut self) {
        let cards = self.deck_cards();
        if let Some((id, at)) = &self.features.cards.viewed_card {
            if self.selected_deck_index == *at {
                if let Some(index) = cards.iter().position(|card| card.id == *id) {
                    self.selected_deck_index = index;
                }
            }
        }
        self.selected_deck_index = self.selected_deck_index.min(cards.len().saturating_sub(1));
        self.features.cards.viewed_card = cards
            .get(self.selected_deck_index)
            .map(|card| (card.id.clone(), self.selected_deck_index));
    }

    pub fn card_primary_action(&self) -> Option<UiAction> {
        let card = self.selected_deck_card()?;
        if self.hold_offer(&card).is_some() {
            return Some(CardsAction::Hold(HoldAction::Hold(card.id)).into());
        }
        let decision = || self.decision_by_id(card.decision_id.as_deref()?);
        match card.kind {
            DeckCardKind::Plan => decision().map(|decision| {
                if !self.plan_has_stepper(decision)
                    || self.plan_stage(decision) == PlanStage::Approve
                {
                    UiAction::ApproveDecision {
                        decision_id: decision.id.clone(),
                    }
                } else {
                    UiAction::SetPlanStep(self.plan_step + 1)
                }
            }),
            DeckCardKind::Decision => decision().map(|decision| {
                if self.plan_step + 1 < decision.questions.len() {
                    UiAction::SetPlanStep(self.plan_step + 1)
                } else {
                    UiAction::ApproveDecision {
                        decision_id: decision.id.clone(),
                    }
                }
            }),
            DeckCardKind::Review | DeckCardKind::Audit => {
                self.review_primary_action(&card.task_id)
            }
            DeckCardKind::Results => decision().and_then(|decision| {
                if self.results_locked(decision) {
                    return None;
                }
                let picked = self.picked_results(decision);
                (!picked.is_empty()).then(|| {
                    CardsAction::Results(ResultsAction::Continue {
                        decision_id: decision.id.clone(),
                        picked_ids: picked.iter().map(|sub| sub.id.clone()).collect(),
                    })
                    .into()
                })
            }),
            DeckCardKind::MachineRun => {
                let run = self.task_by_id(&card.task_id)?.machine_run.as_ref()?;
                let action = match run.phase {
                    MachineRunPhase::Confirming => MachineRunAction::Start,
                    MachineRunPhase::Started if self.machines_working(run) > 0 => return None,
                    MachineRunPhase::Started => MachineRunAction::Close,
                };
                Some(
                    CardsAction::MachineRun {
                        task_id: card.task_id,
                        action,
                    }
                    .into(),
                )
            }
            DeckCardKind::Failed => {
                let offer = self
                    .task_by_id(&card.task_id)
                    .and_then(|task| self.failed_tool_offer(task));
                offer
                    .and_then(|offer| offer.primary_action())
                    .or_else(|| Some(roger_core::DockAction::Resume(card.task_id).into()))
            }
            DeckCardKind::Thread => {
                let task = self.task_by_id(&card.task_id)?;
                if crate::features::dock::can_resume(task, false) {
                    Some(roger_core::DockAction::Resume(card.task_id).into())
                } else if task.status == roger_protocol::OrchTaskStatus::Queued
                    && !crate::logic::threads::thread_blocking::is_thread_blocked(task)
                {
                    Some(roger_core::DockAction::StartNow(card.task_id).into())
                } else {
                    None
                }
            }
            // why: a request for access is only ever answered on its own card.
            DeckCardKind::Permission
            | DeckCardKind::Approval
            | DeckCardKind::Blocked
            | DeckCardKind::McpSetup
            | DeckCardKind::WorkerPair
            | DeckCardKind::WorkspaceRepo
            | DeckCardKind::Terminal
            | DeckCardKind::VaultSecret
            | DeckCardKind::Chat
            | DeckCardKind::Reply => None,
        }
    }

    pub fn card_secondary_action(&self) -> Option<UiAction> {
        let card = self.selected_deck_card()?;
        match card.kind {
            DeckCardKind::Permission | DeckCardKind::Approval => None,
            DeckCardKind::Review | DeckCardKind::Audit => {
                self.review_secondary_action(&card.task_id)
            }
            _ => Some(UiAction::DismissDeckCard(card.id)),
        }
    }

    // why: rules never answer for threads, so a lasting choice there would promise more than it does.
    pub fn can_remember_permission(&self, request: &PermissionRequestEvent) -> bool {
        !is_thread_chat(&request.chat_id)
    }

    pub fn decision_draft(&self, decision_id: &str) -> Option<&DecisionDraft> {
        self.features.cards.drafts.get(decision_id)
    }

    pub fn decision_note(&self, decision_id: &str) -> &str {
        self.decision_draft(decision_id)
            .map_or("", |draft| draft.note.as_str())
    }

    pub(crate) fn answer_mut(&mut self, decision_id: &str, question_id: String) -> &mut PlanAnswer {
        let shown = self.answers(decision_id).remove(&question_id);
        self.draft_mut(decision_id)
            .answers
            .entry(question_id)
            .or_insert_with(|| shown.unwrap_or_default())
    }

    pub fn answers(&self, decision_id: &str) -> PlanAnswers {
        let Some(decision) = self.decision_by_id(decision_id) else {
            return PlanAnswers::new();
        };
        let questions = decision.questions.iter().collect::<Vec<_>>();
        let mut answers = build_initial_plan_answers(&questions);
        if questions.is_empty() {
            if let Some(option_id) = self.selected_options.get(decision_id) {
                answers.insert(
                    decision_id.to_string(),
                    PlanAnswer {
                        option_id: option_id.clone(),
                        ..Default::default()
                    },
                );
            }
        }
        if let Some(draft) = self.decision_draft(decision_id) {
            answers.extend(draft.answers.clone());
        }
        answers
    }

    pub fn step_note_value(&self, decision_id: &str, question_id: &str) -> &str {
        let Some(answer) = self
            .decision_draft(decision_id)
            .and_then(|draft| draft.answers.get(question_id))
        else {
            return "";
        };
        if answer.is_custom() {
            &answer.custom_text
        } else {
            &answer.note
        }
    }

    pub(crate) fn plan_draft_view(&self, decision: &OrchDecision) -> PlanDraft {
        let mut out = create_plan_draft(decision);
        out.answers = self.answers(&decision.id);
        if let Some(draft) = self.decision_draft(&decision.id) {
            out.note = draft.note.clone();
            out.sent_notes = draft.sent_notes.clone();
            out.sent_files = draft.sent_files.clone();
            out.quotes = draft.quotes.clone();
        }
        out
    }

    pub fn question_attachments(&self, decision_id: &str, question_id: &str) -> Vec<Attachment> {
        self.ready_attachments(&decision_question_draft_key(decision_id, question_id))
    }

    pub fn question_failed_attachments(&self, decision_id: &str, question_id: &str) -> usize {
        self.features
            .composer
            .extras
            .get(&decision_question_draft_key(decision_id, question_id))
            .map_or(0, |extras| {
                extras
                    .attachments
                    .iter()
                    .filter(|item| matches!(item.state, UploadState::Failed(_)))
                    .count()
            })
    }

    pub fn plan_files_by_question(&self, decision: &OrchDecision) -> HashMap<String, Vec<Attachment>> {
        if !is_plan_decision(decision) {
            return HashMap::new();
        }
        plan_questions(decision)
            .into_iter()
            .filter_map(|question| {
                let files = self.question_attachments(&decision.id, &question.id);
                (!files.is_empty()).then(|| (question.id.clone(), files))
            })
            .collect()
    }

    pub fn queued_section_notes_count(&self, decision: &OrchDecision) -> usize {
        if !is_plan_decision(decision) {
            return 0;
        }
        let questions = plan_questions(decision);
        if questions.is_empty() {
            return 0;
        }
        let draft = self.plan_draft_view(decision);
        let files = self.plan_files_by_question(decision);
        unsent_decision_notes(&questions, &draft, &files).len()
    }

    pub fn unanswered_question(&self, decision_id: &str) -> Option<usize> {
        let decision = self.decision_by_id(decision_id)?;
        let answers = self.answers(decision_id);
        decision.questions.iter().position(|question| {
            let files = self.question_attachments(decision_id, &question.id);
            !is_question_step_valid(question, answers.get(&question.id), &files)
        })
    }

    pub fn use_plan_build_model(&self, decision_id: &str) -> bool {
        self.decision_draft(decision_id)
            .and_then(|draft| draft.use_build_model)
            .unwrap_or(DEFAULT_USE_BUILD_MODEL)
    }

    pub fn plan_build_model_offer(&self, decision: &OrchDecision) -> Option<PlanBuildModelOffer> {
        let is_plan = is_plan_decision(decision);
        if !is_plan {
            return None;
        }
        let task = self.task_by_id(&decision.task_id);
        let limits = self.features.settings.provider_limits.as_ref();
        let fallback_build = limits
            .filter(|limits| limits.active_profile != "all")
            .map(|limits| &limits.effective.medium);
        let settings = self.settings.as_ref();
        let build_agent = fallback_build
            .map(|choice| choice.agent.trim())
            .filter(|agent| !agent.is_empty())
            .or_else(|| {
                settings
                    .map(|s| s.orchestration_medium_agent.trim())
                    .filter(|agent| !agent.is_empty())
            })
            .unwrap_or(DEFAULT_STAGE2_BUILD_AGENT);
        let build_model = fallback_build
            .map(|choice| choice.model.trim())
            .filter(|model| !model.is_empty())
            .or_else(|| {
                settings
                    .map(|s| s.orchestration_medium_model.trim())
                    .filter(|model| !model.is_empty())
            })
            .unwrap_or(DEFAULT_STAGE2_BUILD_MODEL);
        let models = self.features.settings.models.as_ref();
        let integrations = self.features.settings.integrations.as_ref();
        let antigravity_ok = is_antigravity_detected(models, &self.agents, integrations);
        let claude_ok = is_claude_detected(models, &self.agents, integrations);
        let choice = BuildModelChoice {
            is_plan,
            current_model: task.map_or("", |t| t.model.as_str()),
            current_agent_id: task.map_or("", |t| t.agent_id.as_str()),
            target_model: Some(build_model),
            target_agent_id: Some(build_agent),
        };
        if !can_offer_build_model(choice, antigravity_ok, claude_ok) {
            return None;
        }
        let checked = self.use_plan_build_model(&decision.id);
        let build = describe_build(build_model, models);
        let limit_reason = limits.and_then(active_limit_reason);
        let task_on_limited_provider = limits
            .zip(task)
            .is_some_and(|(limits, task)| uses_limited_provider(limits, task));
        let task_model_label = task
            .filter(|t| !t.model.trim().is_empty())
            .map(|t| format_task_model_label(&t.model, models))
            .unwrap_or_default();
        let description = if checked {
            if let Some(reason) = limit_reason {
                format!(
                    "{reason}, so this uses your fallback models. {}",
                    build.card_description
                )
            } else {
                build.card_description
            }
        } else if let Some(reason) = limit_reason.filter(|_| task_on_limited_provider) {
            format!("{reason}, so Roger still moves this build to a fallback model.")
        } else {
            let kept = if task_model_label.is_empty() {
                "current model"
            } else {
                task_model_label.as_str()
            };
            format!(
                "Keeps {kept} for this build instead of switching to {}.",
                build.name
            )
        };
        Some(PlanBuildModelOffer {
            agent: build_agent.to_string(),
            model: build_model.to_string(),
            name: build.name,
            title: build.card_title,
            description,
            checked,
        })
    }

    pub fn default_plan_build_model(&self, decision: &OrchDecision) -> Option<TierChoice> {
        let offer = self.plan_build_model_offer(decision)?;
        let task = self.task_by_id(&decision.task_id);
        let choice = BuildModelChoice {
            is_plan: true,
            current_model: task.map_or("", |t| t.model.as_str()),
            current_agent_id: task.map_or("", |t| t.agent_id.as_str()),
            target_model: Some(&offer.model),
            target_agent_id: Some(&offer.agent),
        };
        let model =
            resolve_approval_build_model(choice, PlanAction::Approve, offer.checked)?.to_string();
        Some(TierChoice {
            agent: offer.agent,
            model,
        })
    }

    pub(crate) fn decision_answer(
        &self,
        decision: &OrchDecision,
        action: PlanAction,
        extra: Option<&str>,
    ) -> Result<ResolveDecisionBody, String> {
        let answers = self.answers(&decision.id);
        let draft = self.decision_draft(&decision.id);
        let typed = draft.map_or("", |draft| draft.note.trim());
        let note = [Some(typed), extra]
            .into_iter()
            .flatten()
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        let note = note.as_str();
        let single = answers.get(&decision.id);
        let option = single
            .filter(|answer| !answer.is_custom())
            .and_then(|answer| decision.options.iter().find(|o| o.id == answer.option_id));
        let custom = single
            .filter(|answer| answer.is_custom())
            .map_or("", |answer| answer.custom_text.trim());

        if action == PlanAction::Approve {
            if let Some(index) = self.unanswered_question(&decision.id) {
                return Err(format!("Answer question {} first", index + 1));
            }
        } else if note.is_empty()
            && custom.is_empty()
            && self
                .ready_attachments(&decision_draft_key(&decision.id))
                .is_empty()
            && self.queued_section_notes_count(decision) == 0
        {
            return Err("Add a note saying what to change, then send".to_string());
        }

        let is_plan = decision.kind == "plan";
        let section_headings: HashMap<String, String> = if is_plan {
            let plan_view = self.features.cards.plan_view.as_ref();
            plan_questions(decision)
                .into_iter()
                .filter_map(|q| {
                    let heading = plan_view
                        .and_then(|view| view.context_for_question(q))
                        .map(|context| context.heading)
                        .or_else(|| {
                            q.section_heading
                                .as_deref()
                                .map(str::trim)
                                .filter(|trimmed| !trimmed.is_empty())
                                .map(str::to_string)
                        })?;
                    Some((q.id.clone(), heading))
                })
                .collect()
        } else {
            HashMap::new()
        };
        let files_by_question = self.plan_files_by_question(decision);
        let answer = if is_plan || !decision.questions.is_empty() {
            let note_used_as_custom = !is_plan
                && !note.is_empty()
                && answers
                    .values()
                    .any(|a| a.is_custom() && a.custom_text.trim() == note);
            let extra_note = if note_used_as_custom { "" } else { note };
            let own_words = [custom, extra_note]
                .into_iter()
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n");
            let questions = if is_plan {
                plan_questions(decision)
            } else {
                decision.questions.iter().collect()
            };
            format_plan_submission(PlanSubmission {
                action,
                questions: &questions,
                answers: &answers,
                discourse: &own_words,
                selected_option_label: option.map(|option| option.label.as_str()),
                section_headings: &section_headings,
                files: &files_by_question,
            })
        } else {
            let lead = option.map_or(custom, |option| option.label.as_str());
            match (lead.is_empty(), note.is_empty()) {
                (true, true) => {
                    return Err("Choose an option or write your answer first".to_string())
                }
                (true, false) => note.to_string(),
                (false, true) => lead.to_string(),
                (false, false) => format!("{lead}\n\nAdditional guidance:\n{note}"),
            }
        };
        let build_model = if is_plan && action == PlanAction::Approve {
            self.default_plan_build_model(decision)
        } else {
            None
        };
        let mut seen = HashSet::new();
        let mut attachments = Vec::new();
        if is_plan {
            for question in plan_questions(decision) {
                if let Some(files) = files_by_question.get(&question.id) {
                    for file in files {
                        if seen.insert(file.id.clone()) {
                            attachments.push(file.clone());
                        }
                    }
                }
            }
        }
        for file in self.ready_attachments(&decision_draft_key(&decision.id)) {
            if seen.insert(file.id.clone()) {
                attachments.push(file);
            }
        }
        let selected_terminal_option_id = if option.is_none() {
            decision.questions.iter().find_map(|q| {
                let answer = answers.get(&q.id)?;
                if answer.is_custom() {
                    return None;
                }
                q.options
                    .iter()
                    .find(|o| o.id == answer.option_id && o.terminal_action().is_some())
                    .map(|o| o.id.clone())
            })
        } else {
            None
        };
        Ok(ResolveDecisionBody {
            answer: Some(answer),
            option_id: option
                .map(|option| option.id.clone())
                .or(selected_terminal_option_id),
            action: is_plan.then(|| action.as_str().to_string()),
            resume: Some(true),
            attachments,
            model: build_model.as_ref().map(|choice| choice.model.clone()),
            agent_id: build_model.map(|choice| choice.agent),
            routing: None,
        })
    }

    pub(crate) fn clear_decision_draft(&mut self, decision_id: &str) {
        let shown = self.card_inputs_for.as_ref();
        if shown.is_some_and(|(card_id, _)| card_id == decision_id) {
            self.clear_card_note();
            self.custom_decision_text.clear();
            self.card_inputs_for = None;
        }
        self.features.cards.drafts.remove(decision_id);
        self.selected_options.remove(decision_id);
        let root_key = decision_draft_key(decision_id);
        let question_prefix = format!("{root_key}:");
        self.features
            .composer
            .extras
            .retain(|key, _| key != &root_key && !key.starts_with(&question_prefix));
    }

    pub fn plan_highlight_quotes<'a>(&'a self, decision_id: &'a str) -> Vec<&'a str> {
        let open = self
            .plan_replies_for(decision_id)
            .filter(|reply| reply.kind == "reply" && reply.status == "open")
            .flat_map(|reply| reply.quotes.iter().map(|quote| quote.text.as_str()));
        let chats = &self.features.chats;
        let shown = chats.active_plan_side_chat.get(decision_id);
        let side_chat = chats
            .plan_side_chats
            .iter()
            .find(|chat| Some(&chat.id) == shown)
            .map(|chat| chat.highlight_text.as_str());
        open.chain(side_chat)
            .chain(chats.highlighted_quote.as_deref())
            .filter(|quote| !quote.trim().is_empty())
            .collect()
    }

    pub fn plan_replies_for<'a>(
        &'a self,
        decision_id: &'a str,
    ) -> impl Iterator<Item = &'a OrchPlanReply> + 'a {
        self.features
            .cards
            .plan_replies
            .iter()
            .filter(move |reply| reply.decision_id == decision_id)
    }

    pub fn inline_plan_view(&self, decision_id: &str) -> InlinePlanViewMode {
        self.features
            .cards
            .inline_plan_view
            .get(decision_id)
            .copied()
            .unwrap_or_default()
    }

    pub fn is_diff_block_expanded(&self, key: &str) -> bool {
        self.features.cards.expanded_diff_blocks.contains(key)
    }

    pub fn plan_side_chat_progress(&self, chat_id: &str) -> Option<&ReplyProgress> {
        self.features.cards.plan_side_chat_progress.get(chat_id)
    }

    pub fn floating_plan_pills(&self, decision_id: &str) -> Vec<&OrchPlanSideChat> {
        let mut pills: Vec<&OrchPlanSideChat> = self
            .features
            .chats
            .plan_side_chats
            .iter()
            .filter(|chat| {
                chat.decision_id == decision_id && chat.status == "open" && !chat.settled
            })
            .collect();
        pills.sort_by(|a, b| {
            (a.position, a.created_at.as_str()).cmp(&(b.position, b.created_at.as_str()))
        });
        pills
    }

    pub fn settled_plan_pills(&self, decision_id: &str) -> Vec<&OrchPlanSideChat> {
        let mut pills: Vec<&OrchPlanSideChat> = self
            .features
            .chats
            .plan_side_chats
            .iter()
            .filter(|chat| {
                chat.decision_id == decision_id && chat.status == "open" && chat.settled
            })
            .collect();
        pills.sort_by(|a, b| {
            (a.position, a.created_at.as_str()).cmp(&(b.position, b.created_at.as_str()))
        });
        pills
    }

    fn send_plan_reply(&mut self, reply_id: String) -> Option<BackendEffect> {
        if self.block_if_read_only("sending the plan reply") {
            return None;
        }
        let draft = plan_reply_field(&reply_id);
        let attachments = self.ready_attachments(&draft);
        let typed = self.features.cards.plan_reply_drafts.get(&reply_id);
        let text = typed.map_or("", |text| text.trim()).to_string();
        if text.is_empty() && attachments.is_empty() {
            return None;
        }
        if let Some(blocker) = self.attachments_blocker(&draft) {
            self.set_info_toast(blocker);
            return None;
        }
        let cards = &mut self.features.cards;
        let reply = cards.plan_replies.iter().find(|r| r.id == reply_id)?;
        if reply.working {
            cards.plan_reply_drafts.remove(&reply_id);
            let (queued, files) = cards.plan_reply_queue.entry(reply_id).or_default();
            if !queued.is_empty() && !text.is_empty() {
                queued.push_str("\n\n");
            }
            queued.push_str(&text);
            files.extend(attachments);
            self.features.composer.extras.remove(&draft);
            return None;
        }
        let content = if text.is_empty() && !attachments.is_empty() {
            "See the attached files.".to_string()
        } else {
            text
        };
        self.request(PlanCommand::SendReplyMessage {
            reply_id,
            body: PlanReplyMessageBody {
                content,
                attachments,
            },
        })
    }

    pub(crate) fn upsert_plan_reply(&mut self, reply: OrchPlanReply) {
        let cards = &mut self.features.cards;
        let (id, decision_id) = (reply.id.clone(), reply.decision_id.clone());
        let (open, working) = (reply.status == "open", reply.working);
        if !merge_plan_reply(&mut cards.plan_replies, reply) {
            return;
        }
        cards.plan_replies.sort_by_key(|reply| reply.position);
        if !working {
            cards.plan_reply_progress.remove(&id);
        }
        if !open {
            cards.plan_reply_drafts.remove(&id);
            cards.plan_reply_queue.remove(&id);
            if cards.open_plan_reply.get(&decision_id) == Some(&id) {
                let next = cards
                    .plan_replies
                    .iter()
                    .find(|r| r.decision_id == decision_id && r.status == "open")
                    .map(|reply| reply.id.clone());
                match next {
                    Some(next) => cards.open_plan_reply.insert(decision_id, next),
                    None => cards.open_plan_reply.remove(&decision_id),
                };
            }
        } else if !working {
            if let Some((content, attachments)) = cards.plan_reply_queue.remove(&id) {
                cards.plan_reply_drafts.insert(id.clone(), content.clone());
                self.enqueue(PlanCommand::SendReplyMessage {
                    reply_id: id,
                    body: PlanReplyMessageBody {
                        content,
                        attachments,
                    },
                });
            }
        }
    }

    pub(crate) fn answer_demo_permission(
        &mut self,
        request: &PermissionRequestEvent,
        tier: PermissionTier,
    ) {
        let task_id = request.chat_id.clone();
        self.remove_permission(&request.id);
        if tier == PermissionTier::Deny {
            self.set_info_toast("Permission denied");
        }
        if let Some(task) = self.tasks.iter_mut().find(|task| task.id == task_id) {
            let activity = if tier == PermissionTier::Deny {
                "Continuing without that command"
            } else {
                "Permission granted · running command"
            };
            task.status = roger_protocol::OrchTaskStatus::Running;
            task.current_activity = Some(activity.to_string());
            self.live_activity.insert(task_id, activity.to_string());
        }
        self.sync_task_to_selected_deck();
    }
}

pub fn decision_draft_key(decision_id: &str) -> String {
    format!("decision:{decision_id}")
}

pub fn decision_question_draft_key(decision_id: &str, question_id: &str) -> String {
    format!("decision:{decision_id}:{question_id}")
}
