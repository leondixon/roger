use crate::fields::{proposal_prompt_field, proposal_title_field};
use crate::logic::threads::routing_feedback::slot_configured;
use crate::{AppState, BackendEffect};
use roger_core::UiCommand;
use roger_protocol::{
    lookup_work_type, AppSettings, ChatCommand, DismissThreadProposalBody, OrchQueuedMessage,
    OrchTask, OrchTaskStatus, OrchThreadProposal, PatchThreadProposalBody, RoutingSlot,
    ThreadProposalDeliveryOutcome, ThreadProposalKind, ThreadProposalStatus,
    WorkTypeIndexOverrides, NO_REPO_PROJECT_ID,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadProposalEditDraft {
    pub proposal_id: String,
    pub project_id: Option<String>,
    pub work_type: String,
    pub routing_slot: Option<RoutingSlot>,
    pub requested_node_id: Option<String>,
}

fn replace_proposal_by_id(
    proposals: &mut [OrchThreadProposal],
    proposal: &OrchThreadProposal,
) -> bool {
    if let Some(existing) = proposals.iter_mut().find(|p| p.id == proposal.id) {
        *existing = proposal.clone();
        return true;
    }
    false
}

fn normalize_project_id(project_id: Option<String>) -> Option<String> {
    project_id
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty() && id != NO_REPO_PROJECT_ID)
}

impl AppState {
    pub fn find_thread_proposal(&self, proposal_id: &str) -> Option<&OrchThreadProposal> {
        self.standalone_chats
            .iter()
            .flat_map(|chat| &chat.messages)
            .flat_map(|msg| &msg.thread_proposals)
            .chain(
                self.features
                    .chats
                    .plan_side_chats
                    .iter()
                    .flat_map(|chat| &chat.messages)
                    .flat_map(|msg| &msg.thread_proposals),
            )
            .chain(
                self.features
                    .chats
                    .artifact_side_chats
                    .iter()
                    .flat_map(|chat| &chat.messages)
                    .flat_map(|msg| &msg.thread_proposals),
            )
            .chain(
                self.decision_chats
                    .values()
                    .flat_map(|messages| messages.iter())
                    .flat_map(|msg| &msg.thread_proposals),
            )
            .chain(
                self.features
                    .chats
                    .live_proposals
                    .values()
                    .flat_map(|proposals| proposals.iter()),
            )
            .find(|proposal| proposal.id == proposal_id)
    }

    pub fn upsert_thread_proposal(&mut self, proposal: OrchThreadProposal) {
        for live in self.features.chats.live_proposals.values_mut() {
            replace_proposal_by_id(live, &proposal);
        }

        for chat in &mut self.standalone_chats {
            for message in &mut chat.messages {
                if replace_proposal_by_id(&mut message.thread_proposals, &proposal) {
                    return;
                }
            }
        }
        for chat in &mut self.features.chats.plan_side_chats {
            for message in &mut chat.messages {
                if replace_proposal_by_id(&mut message.thread_proposals, &proposal) {
                    return;
                }
            }
        }
        for chat in &mut self.features.chats.artifact_side_chats {
            for message in &mut chat.messages {
                if replace_proposal_by_id(&mut message.thread_proposals, &proposal) {
                    return;
                }
            }
        }
        for messages in self.decision_chats.values_mut() {
            for message in messages {
                if replace_proposal_by_id(&mut message.thread_proposals, &proposal) {
                    return;
                }
            }
        }

        if proposal.message_id.is_empty() {
            return;
        }

        for chat in &mut self.standalone_chats {
            if let Some(message) = chat.messages.iter_mut().find(|m| m.id == proposal.message_id) {
                message.thread_proposals.push(proposal);
                return;
            }
        }
        for chat in &mut self.features.chats.plan_side_chats {
            if let Some(message) = chat.messages.iter_mut().find(|m| m.id == proposal.message_id) {
                message.thread_proposals.push(proposal);
                return;
            }
        }
        for chat in &mut self.features.chats.artifact_side_chats {
            if let Some(message) = chat.messages.iter_mut().find(|m| m.id == proposal.message_id) {
                message.thread_proposals.push(proposal);
                return;
            }
        }
        for messages in self.decision_chats.values_mut() {
            if let Some(message) = messages.iter_mut().find(|m| m.id == proposal.message_id) {
                message.thread_proposals.push(proposal);
                return;
            }
        }
    }

    pub(crate) fn edit_thread_proposal(&mut self, proposal_id: String) -> Option<BackendEffect> {
        let proposal = self.find_thread_proposal(&proposal_id)?.clone();
        let title_field = proposal_title_field(&proposal_id);
        let prompt_field = proposal_prompt_field(&proposal_id);
        let focus_id = if proposal.kind.is_send_message() {
            prompt_field.clone()
        } else {
            title_field.clone()
        };
        self.set_field(title_field, proposal.title);
        self.set_field(prompt_field, proposal.prompt);
        self.features.chats.editing_proposal = Some(ThreadProposalEditDraft {
            proposal_id: proposal.id,
            project_id: proposal.project_id,
            work_type: proposal.work_type,
            routing_slot: proposal.routing_slot,
            requested_node_id: proposal.requested_node_id,
        });
        self.features.chats.proposal_errors.remove(&proposal_id);
        Some(BackendEffect::Ui(UiCommand::Focus { id: focus_id }))
    }

    pub(crate) fn cancel_thread_proposal_edit(&mut self) {
        self.features.chats.editing_proposal = None;
    }

    pub(crate) fn set_thread_proposal_project(
        &mut self,
        proposal_id: String,
        project_id: Option<String>,
    ) {
        if let Some(draft) = self
            .features
            .chats
            .editing_proposal
            .as_mut()
            .filter(|draft| draft.proposal_id == proposal_id)
        {
            draft.project_id = normalize_project_id(project_id);
        }
    }

    pub(crate) fn set_thread_proposal_work_type(
        &mut self,
        proposal_id: String,
        work_type: String,
    ) -> Option<BackendEffect> {
        let default_overrides = WorkTypeIndexOverrides::default();
        let overrides = self
            .settings
            .as_ref()
            .map_or(&default_overrides, |s| &s.work_type_index_overrides);
        let entry = lookup_work_type(&work_type, overrides);
        if let Some(draft) = self
            .features
            .chats
            .editing_proposal
            .as_mut()
            .filter(|draft| draft.proposal_id == proposal_id)
        {
            draft.work_type = work_type;
            if let Some(slot) = draft.routing_slot {
                if !entry.as_ref().is_some_and(|e| e.allows_slot(slot)) {
                    draft.routing_slot = None;
                }
            }
        }
        Some(BackendEffect::Ui(UiCommand::ClosePopover {
            id: format!("proposal-work-type-menu-{proposal_id}"),
        }))
    }

    pub(crate) fn set_thread_proposal_slot(
        &mut self,
        proposal_id: String,
        routing_slot: Option<RoutingSlot>,
    ) -> Option<BackendEffect> {
        if let Some(draft) = self
            .features
            .chats
            .editing_proposal
            .as_mut()
            .filter(|draft| draft.proposal_id == proposal_id)
        {
            draft.routing_slot = routing_slot;
        }
        Some(BackendEffect::Ui(UiCommand::ClosePopover {
            id: format!("proposal-slot-menu-{proposal_id}"),
        }))
    }

    pub(crate) fn set_thread_proposal_node(
        &mut self,
        proposal_id: String,
        node_id: Option<String>,
    ) -> Option<BackendEffect> {
        let normalized = node_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty() && !id.eq_ignore_ascii_case("auto"))
            .map(|id| {
                if id.eq_ignore_ascii_case("local") {
                    "local".to_string()
                } else {
                    id.to_string()
                }
            });
        if let Some(draft) = self
            .features
            .chats
            .editing_proposal
            .as_mut()
            .filter(|draft| draft.proposal_id == proposal_id)
        {
            draft.requested_node_id = normalized;
            return None;
        }
        if let Some(mut proposal) = self.find_thread_proposal(&proposal_id).cloned() {
            proposal.requested_node_id = normalized.clone();
            proposal.updated_at = self.now_iso();
            self.upsert_thread_proposal(proposal);
        }
        if self.connection.is_demo() {
            return None;
        }
        self.request(ChatCommand::PatchThreadProposal {
            proposal_id,
            body: PatchThreadProposalBody {
                requested_node_id: Some(normalized),
                ..Default::default()
            },
        })
    }

    pub(crate) fn remove_thread_proposal_blocker(
        &mut self,
        proposal_id: String,
        blocker_id: String,
    ) -> Option<BackendEffect> {
        let mut proposal = self.find_thread_proposal(&proposal_id)?.clone();
        proposal.blocked_by.retain(|b| b.id != blocker_id);
        let remaining = proposal.blocked_by.iter().map(|b| b.id.clone()).collect();
        self.features.chats.proposal_errors.remove(&proposal_id);
        self.upsert_thread_proposal(proposal);
        if self.connection.is_demo() {
            return None;
        }
        self.request(ChatCommand::PatchThreadProposal {
            proposal_id,
            body: PatchThreadProposalBody {
                blocked_by: Some(remaining),
                ..Default::default()
            },
        })
    }

    pub(crate) fn save_thread_proposal(
        &mut self,
        proposal_id: String,
        start: bool,
    ) -> Option<BackendEffect> {
        let title = self
            .field_text(&proposal_title_field(&proposal_id))
            .trim()
            .to_string();
        let prompt = self
            .field_text(&proposal_prompt_field(&proposal_id))
            .trim()
            .to_string();
        let draft = self
            .features
            .chats
            .editing_proposal
            .as_ref()
            .filter(|draft| draft.proposal_id == proposal_id)
            .cloned();
        let existing = self.find_thread_proposal(&proposal_id).cloned();
        let is_send_message = existing.as_ref().is_some_and(|p| p.kind.is_send_message());
        let body = if is_send_message {
            PatchThreadProposalBody {
                title: None,
                prompt: (!prompt.is_empty()).then_some(prompt),
                project_id: None,
                work_type: None,
                routing_slot: None,
                work_key: None,
                requested_node_id: None,
                blocked_by: None,
            }
        } else {
            let project_id = match &draft {
                Some(draft) => draft.project_id.clone(),
                None => existing.as_ref().and_then(|p| p.project_id.clone()),
            };
            let work_type = match &draft {
                Some(draft) => draft.work_type.trim().to_string(),
                None => existing
                    .as_ref()
                    .map(|p| p.work_type.trim().to_string())
                    .unwrap_or_default(),
            };
            let routing_slot = match &draft {
                Some(draft) => draft.routing_slot,
                None => existing.as_ref().and_then(|p| p.routing_slot),
            };
            let requested_node_id = match &draft {
                Some(draft) => draft.requested_node_id.clone(),
                None => existing.as_ref().and_then(|p| p.requested_node_id.clone()),
            };
            PatchThreadProposalBody {
                title: (!title.is_empty()).then_some(title),
                prompt: (!prompt.is_empty()).then_some(prompt),
                project_id: Some(project_id),
                work_type: (!work_type.is_empty()).then_some(work_type),
                routing_slot: Some(routing_slot),
                work_key: None,
                requested_node_id: Some(requested_node_id),
                blocked_by: None,
            }
        };
        self.features.chats.editing_proposal = None;
        self.features.chats.proposal_errors.remove(&proposal_id);

        if self.connection.is_demo() {
            if let Some(mut proposal) = existing {
                if let Some(next_title) = body.title {
                    proposal.title = next_title;
                }
                if let Some(next_prompt) = body.prompt {
                    proposal.prompt = next_prompt;
                }
                if let Some(next_project_id) = body.project_id {
                    proposal.project_id = next_project_id;
                }
                if let Some(next_work_type) = body.work_type {
                    proposal.work_type = next_work_type;
                }
                if let Some(next_routing_slot) = body.routing_slot {
                    proposal.routing_slot = next_routing_slot;
                }
                if let Some(next_node_id) = body.requested_node_id {
                    proposal.requested_node_id = next_node_id;
                }
                proposal.updated_at = self.now_iso();
                self.upsert_thread_proposal(proposal);
                if start {
                    self.start_demo_thread_proposal(&proposal_id);
                }
            }
            return None;
        }

        if start {
            let effect = self.request(ChatCommand::StartThreadProposal {
                proposal_id: proposal_id.clone(),
                body,
            });
            if effect.is_some() {
                self.features.chats.starting_proposals.insert(proposal_id);
            }
            effect
        } else {
            self.request(ChatCommand::PatchThreadProposal { proposal_id, body })
        }
    }

    pub(crate) fn start_thread_proposal(&mut self, proposal_id: String) -> Option<BackendEffect> {
        self.features.chats.proposal_errors.remove(&proposal_id);
        if self
            .features
            .chats
            .editing_proposal
            .as_ref()
            .is_some_and(|draft| draft.proposal_id == proposal_id)
        {
            self.features.chats.editing_proposal = None;
        }

        if self.connection.is_demo() {
            self.start_demo_thread_proposal(&proposal_id);
            return None;
        }

        let body = PatchThreadProposalBody::default();

        let effect = self.request(ChatCommand::StartThreadProposal {
            proposal_id: proposal_id.clone(),
            body,
        });
        if effect.is_some() {
            self.features.chats.starting_proposals.insert(proposal_id);
        }
        effect
    }

    pub(crate) fn dismiss_thread_proposal(
        &mut self,
        proposal_id: String,
        dismissed: bool,
    ) -> Option<BackendEffect> {
        if self
            .features
            .chats
            .editing_proposal
            .as_ref()
            .is_some_and(|draft| draft.proposal_id == proposal_id)
        {
            self.features.chats.editing_proposal = None;
        }
        self.features.chats.proposal_errors.remove(&proposal_id);

        if self.connection.is_demo() {
            if let Some(mut proposal) = self.find_thread_proposal(&proposal_id).cloned() {
                proposal.status = if dismissed {
                    ThreadProposalStatus::Dismissed
                } else {
                    ThreadProposalStatus::Pending
                };
                proposal.updated_at = self.now_iso();
                self.upsert_thread_proposal(proposal);
            }
            return None;
        }

        self.request(ChatCommand::DismissThreadProposal {
            proposal_id,
            body: DismissThreadProposalBody { dismissed },
        })
    }

    fn start_demo_thread_proposal(&mut self, proposal_id: &str) {
        let Some(mut proposal) = self.find_thread_proposal(proposal_id).cloned() else {
            return;
        };
        if proposal.status == ThreadProposalStatus::Started {
            return;
        }
        let now = self.now_iso();
        match proposal.kind {
            ThreadProposalKind::NewThread => {
                let preview =
                    self.preview_proposal_routing(&proposal.work_type, proposal.routing_slot);
                let default_settings = AppSettings::default();
                let active_settings = self.settings.as_ref().unwrap_or(&default_settings);
                let (agent, model) = slot_configured(preview.slot, active_settings);
                let task_id = format!("otask_from_{}", proposal.id);
                let ticket_number = self
                    .tasks
                    .iter()
                    .map(|task| task.ticket_number)
                    .max()
                    .unwrap_or(0)
                    + 1;
                let resolved_node = (proposal.requested_node_id.is_some()
                    || !self.workers.is_empty())
                .then(|| self.resolved_proposal_node(&proposal))
                .filter(|id| id != "auto");
                let node_name = resolved_node
                    .as_deref()
                    .filter(|id| *id != "local")
                    .and_then(|id| self.workers.iter().find(|w| w.id == id))
                    .map(|w| w.name.clone());
                let task = OrchTask {
                    id: task_id.clone(),
                    ticket_number,
                    title: proposal.title.clone(),
                    goal: proposal.prompt.clone(),
                    status: OrchTaskStatus::Running,
                    project_id: proposal.project_id.clone(),
                    agent_id: agent.to_string(),
                    model: model.to_string(),
                    work_type: (!preview.work_type.is_empty()).then_some(preview.work_type),
                    routing_slot: Some(preview.slot),
                    work_key: proposal.work_key.clone(),
                    requested_node_id: resolved_node,
                    node_name,
                    latest_summary: "Started from chat proposal.".to_string(),
                    current_activity: Some(format!("Starting · {}", preview.model_label)),
                    work_stage: "implement".to_string(),
                    created_at: now.clone(),
                    updated_at: now.clone(),
                    ..Default::default()
                };
                self.receive_task(task);
                proposal.status = ThreadProposalStatus::Started;
                proposal.spawned_task_id = Some(task_id);
                proposal.updated_at = now;
                self.upsert_thread_proposal(proposal);
            }
            ThreadProposalKind::SendMessage => {
                let Some(target_task_id) = proposal.target_task_id.as_deref() else {
                    self.features
                        .chats
                        .proposal_errors
                        .insert(proposal.id, "Target thread no longer exists".to_string());
                    return;
                };
                let Some(mut task) = self.task_by_id(target_task_id).cloned() else {
                    self.features
                        .chats
                        .proposal_errors
                        .insert(proposal.id, "Target thread no longer exists".to_string());
                    return;
                };
                if matches!(
                    task.status,
                    OrchTaskStatus::Running | OrchTaskStatus::NeedsApproval
                ) {
                    let queued_id = format!(
                        "qmsg_from_{}_{}",
                        proposal.id,
                        task.queued_messages.len() + 1
                    );
                    task.queued_messages.push(OrchQueuedMessage {
                        id: queued_id,
                        task_id: task.id.clone(),
                        content: proposal.prompt.clone(),
                        attachments: Vec::new(),
                        created_at: now.clone(),
                        updated_at: now.clone(),
                    });
                    proposal.delivery_outcome = Some(ThreadProposalDeliveryOutcome::Queued);
                } else {
                    task.status = OrchTaskStatus::Running;
                    let snippet = proposal
                        .prompt
                        .lines()
                        .find(|line| !line.trim().is_empty())
                        .unwrap_or(&proposal.title)
                        .trim();
                    task.latest_summary = format!("Received follow-up from chat: {snippet}");
                    proposal.delivery_outcome = Some(ThreadProposalDeliveryOutcome::Started);
                }
                task.updated_at = now.clone();
                proposal.status = ThreadProposalStatus::Started;
                proposal.updated_at = now;
                self.receive_task(task);
                self.upsert_thread_proposal(proposal);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ApiError;
    use crate::logic::threads::routing_feedback::preview_work_type_routing;
    use roger_core::{ChatsAction, UiAction};
    use roger_protocol::{
        ApiCommand, ApiResponse, ChatReply, OrchArtifactSideChat, OrchArtifactSideChatMessage,
        OrchDecisionChatMessage, OrchEvent, OrchPlanSideChat, RoutingSlot, ServerEvent,
        StartThreadProposalResponse, StreamEvent, StreamTarget, ThreadProposalResponse,
        WorkTypeEntry, WorkTypeIndexOverrides,
    };

    fn sample_proposal(id: &str, message_id: &str) -> OrchThreadProposal {
        OrchThreadProposal {
            id: id.to_string(),
            chat_kind: "standalone".to_string(),
            chat_id: "schat_demo_fruit_shop".to_string(),
            message_id: message_id.to_string(),
            title: "Initial title".to_string(),
            prompt: "Initial prompt".to_string(),
            project_id: Some("Pixel Fruit Shop".to_string()),
            work_type: "skill_or_prompt_edit".to_string(),
            work_key: None,
            status: ThreadProposalStatus::Pending,
            spawned_task_id: None,
            position: 0,
            created_at: "2026-12-25T14:00:00Z".to_string(),
            updated_at: "2026-12-25T14:00:00Z".to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn preview_work_type_routing_resolves_builtin_unknown_and_custom_types() {
        let state = AppState::demo();
        let easy = state.preview_work_type_routing("lookup");
        assert_eq!(easy.work_type, "lookup");
        assert_eq!(easy.slot, RoutingSlot::Easy);
        assert_eq!(easy.slot_label, "easy");
        assert!(!easy.model_label.is_empty());

        let unknown = preview_work_type_routing("nonexistent_slug", state.settings.as_ref(), None);
        assert_eq!(unknown.work_type, "nonexistent_slug");
        assert_eq!(unknown.slot, RoutingSlot::Medium);
        assert_eq!(unknown.slot_label, "medium");

        let mut custom_settings = state.settings.clone().unwrap_or_default();
        custom_settings.work_type_index_overrides = WorkTypeIndexOverrides {
            added: vec![WorkTypeEntry {
                slug: "custom_hard_job".to_string(),
                default_slot: RoutingSlot::Hard,
                allowed_slots: vec![],
                description: "Custom hard work".to_string(),
                builtin: false,
            }],
            ..Default::default()
        };
        let custom = preview_work_type_routing("custom_hard_job", Some(&custom_settings), None);
        assert_eq!(custom.work_type, "custom_hard_job");
        assert_eq!(custom.slot, RoutingSlot::Hard);
        assert_eq!(custom.slot_label, "hard");

        let mut custom_state = state;
        custom_state.settings = Some(custom_settings);
        assert!(custom_state
            .available_work_types()
            .iter()
            .any(|entry| entry.slug == "custom_hard_job"));
    }

    #[test]
    fn upsert_and_find_thread_proposal_across_chat_collections() {
        let mut state = AppState::demo();
        state.features.chats.plan_side_chats.push(OrchPlanSideChat {
            id: "pschat_1".to_string(),
            messages: vec![OrchDecisionChatMessage {
                id: "pmsg_1".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        });
        state
            .features
            .chats
            .artifact_side_chats
            .push(OrchArtifactSideChat {
                id: "aschat_1".to_string(),
                messages: vec![OrchArtifactSideChatMessage {
                    id: "amsg_1".to_string(),
                    ..Default::default()
                }],
                ..Default::default()
            });
        state.decision_chats.insert(
            "dec_1".to_string(),
            vec![OrchDecisionChatMessage {
                id: "dmsg_1".to_string(),
                ..Default::default()
            }],
        );

        let p_plan = sample_proposal("tp_plan", "pmsg_1");
        let p_art = sample_proposal("tp_art", "amsg_1");
        let p_dec = sample_proposal("tp_dec", "dmsg_1");
        state.upsert_thread_proposal(p_plan.clone());
        state.upsert_thread_proposal(p_art);
        state.upsert_thread_proposal(p_dec);

        assert!(state.find_thread_proposal("tp_plan").is_some());
        assert!(state.find_thread_proposal("tp_art").is_some());
        assert!(state.find_thread_proposal("tp_dec").is_some());

        let mut updated = p_plan;
        updated.title = "Updated plan proposal".to_string();
        state.upsert_thread_proposal(updated);
        assert_eq!(
            state.find_thread_proposal("tp_plan").map(|p| p.title.as_str()),
            Some("Updated plan proposal")
        );
    }

    #[test]
    fn stream_events_track_and_clear_live_proposals() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        let target = StreamTarget::StandaloneChat {
            chat_id: "chat_1".to_string(),
        };
        let prop = sample_proposal("tp_live", "msg_1");
        state.apply_stream_event(&target, StreamEvent::ThreadProposal(Box::new(prop)));
        assert_eq!(
            state
                .features
                .chats
                .live_proposals
                .get(&target.key())
                .map(Vec::len),
            Some(1)
        );
        assert!(state.find_thread_proposal("tp_live").is_some());

        state.apply_stream_event(
            &target,
            StreamEvent::Done {
                message: None,
                side_chat: None,
            },
        );
        assert!(!state.features.chats.live_proposals.contains_key(&target.key()));
    }

    #[test]
    fn demo_mode_edit_save_start_and_dismiss_flows() {
        let mut state = AppState::demo();
        assert!(state.find_thread_proposal("tprop_demo_1").is_some());
        assert!(state.find_thread_proposal("tprop_demo_2").is_some());

        state.apply_action(UiAction::from(ChatsAction::EditThreadProposal {
            proposal_id: "tprop_demo_1".to_string(),
        }));
        assert_eq!(
            state
                .features
                .chats
                .editing_proposal
                .as_ref()
                .map(|d| d.proposal_id.as_str()),
            Some("tprop_demo_1")
        );
        assert_eq!(
            state.field_text(&proposal_title_field("tprop_demo_1")),
            "Tighten checkout skill prompt"
        );

        state.apply_input(
            &proposal_title_field("tprop_demo_1"),
            "Refine checkout skill rules".to_string(),
        );
        state.apply_input(
            &proposal_prompt_field("tprop_demo_1"),
            "Clarify promo code rules in the checkout skill.".to_string(),
        );
        state.apply_action(UiAction::from(ChatsAction::SetThreadProposalProject {
            proposal_id: "tprop_demo_1".to_string(),
            project_id: Some(NO_REPO_PROJECT_ID.to_string()),
        }));
        state.apply_action(UiAction::from(ChatsAction::SetThreadProposalWorkType {
            proposal_id: "tprop_demo_1".to_string(),
            work_type: "doc_update".to_string(),
        }));
        assert_eq!(
            state
                .features
                .chats
                .editing_proposal
                .as_ref()
                .and_then(|d| d.project_id.as_deref()),
            None
        );

        state.apply_action(UiAction::from(ChatsAction::SaveThreadProposal {
            proposal_id: "tprop_demo_1".to_string(),
            start: false,
        }));
        assert!(state.features.chats.editing_proposal.is_none());
        let saved = state.find_thread_proposal("tprop_demo_1").unwrap();
        assert_eq!(saved.title, "Refine checkout skill rules");
        assert_eq!(saved.project_id, None);
        assert_eq!(saved.work_type, "doc_update");
        assert_eq!(saved.status, ThreadProposalStatus::Pending);

        let before_tasks = state.tasks.len();
        state.apply_action(UiAction::from(ChatsAction::StartThreadProposal {
            proposal_id: "tprop_demo_1".to_string(),
        }));
        assert_eq!(state.tasks.len(), before_tasks + 1);
        let started = state.find_thread_proposal("tprop_demo_1").unwrap();
        assert_eq!(started.status, ThreadProposalStatus::Started);
        let spawned_id = started.spawned_task_id.clone().unwrap();
        let spawned = state.task_by_id(&spawned_id).unwrap();
        assert_eq!(spawned.title, "Refine checkout skill rules");
        assert_eq!(spawned.routing_slot, Some(RoutingSlot::Easy));
        assert_eq!(spawned.work_type.as_deref(), Some("doc_update"));

        state.apply_action(UiAction::from(ChatsAction::EditThreadProposal {
            proposal_id: "tprop_demo_2".to_string(),
        }));
        state.apply_action(UiAction::from(ChatsAction::DismissThreadProposal {
            proposal_id: "tprop_demo_2".to_string(),
            dismissed: true,
        }));
        assert!(state.features.chats.editing_proposal.is_none());
        assert_eq!(
            state.find_thread_proposal("tprop_demo_2").unwrap().status,
            ThreadProposalStatus::Dismissed
        );

        state.apply_action(UiAction::from(ChatsAction::DismissThreadProposal {
            proposal_id: "tprop_demo_2".to_string(),
            dismissed: false,
        }));
        assert_eq!(
            state.find_thread_proposal("tprop_demo_2").unwrap().status,
            ThreadProposalStatus::Pending
        );
    }

    #[test]
    fn live_mode_commands_replies_events_and_failures() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.standalone_chats = crate::demo::build_demo_state().standalone_chats;

        let effect = state.apply_action(UiAction::from(ChatsAction::StartThreadProposal {
            proposal_id: "tprop_demo_1".to_string(),
        }));
        assert!(state
            .features
            .chats
            .starting_proposals
            .contains("tprop_demo_1"));
        let cmd = match effect {
            Some(BackendEffect::Api(cmd)) => *cmd,
            other => panic!("expected Api effect, got {other:?}"),
        };

        state.apply_failure(&cmd, &ApiError::local("backend rejected start"));
        assert!(!state
            .features
            .chats
            .starting_proposals
            .contains("tprop_demo_1"));
        assert_eq!(
            state
                .features
                .chats
                .proposal_errors
                .get("tprop_demo_1")
                .map(String::as_str),
            Some("backend rejected start")
        );

        let mut updated = state.find_thread_proposal("tprop_demo_1").unwrap().clone();
        updated.status = ThreadProposalStatus::Started;
        updated.spawned_task_id = Some("otask_live_1".to_string());
        let task = OrchTask {
            id: "otask_live_1".to_string(),
            title: updated.title.clone(),
            status: OrchTaskStatus::Running,
            ..Default::default()
        };
        state.apply_response(
            &cmd,
            ApiResponse::Chat(ChatReply::StartThreadProposal(Box::new(
                StartThreadProposalResponse {
                    proposal: updated.clone(),
                    task,
                },
            ))),
        );
        assert!(!state
            .features
            .chats
            .proposal_errors
            .contains_key("tprop_demo_1"));
        assert_eq!(
            state.find_thread_proposal("tprop_demo_1").unwrap().status,
            ThreadProposalStatus::Started
        );
        assert!(state.task_by_id("otask_live_1").is_some());

        let mut ws_updated = updated;
        ws_updated.title = "Updated via WS".to_string();
        state.apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::ThreadProposalUpdated {
                proposal: Box::new(ws_updated),
            },
        ));
        assert_eq!(
            state
                .find_thread_proposal("tprop_demo_1")
                .unwrap()
                .title,
            "Updated via WS"
        );

        let patch_cmd = ApiCommand::Chat(ChatCommand::PatchThreadProposal {
            proposal_id: "tprop_demo_2".to_string(),
            body: PatchThreadProposalBody::default(),
        });
        let mut patched = state.find_thread_proposal("tprop_demo_2").unwrap().clone();
        patched.title = "Patched title".to_string();
        state.apply_response(
            &patch_cmd,
            ApiResponse::Chat(ChatReply::PatchThreadProposal(Box::new(
                ThreadProposalResponse { proposal: patched },
            ))),
        );
        assert_eq!(
            state
                .find_thread_proposal("tprop_demo_2")
                .unwrap()
                .title,
            "Patched title"
        );
    }

    #[test]
    fn demo_mode_send_message_edit_queue_start_missing_and_dismiss() {
        let mut state = AppState::demo();
        assert!(state.find_thread_proposal("tprop_demo_send_1").is_some());

        let focus_effect = state.apply_action(UiAction::from(ChatsAction::EditThreadProposal {
            proposal_id: "tprop_demo_send_1".to_string(),
        }));
        assert_eq!(
            focus_effect,
            Some(BackendEffect::Ui(UiCommand::Focus {
                id: proposal_prompt_field("tprop_demo_send_1"),
            }))
        );

        state.apply_input(
            &proposal_prompt_field("tprop_demo_send_1"),
            "Also trim blank promo codes before lookup.".to_string(),
        );
        state.apply_action(UiAction::from(ChatsAction::SaveThreadProposal {
            proposal_id: "tprop_demo_send_1".to_string(),
            start: true,
        }));
        assert!(state.features.chats.editing_proposal.is_none());

        let sent = state.find_thread_proposal("tprop_demo_send_1").unwrap();
        assert_eq!(sent.status, ThreadProposalStatus::Started);
        assert_eq!(
            sent.delivery_outcome,
            Some(ThreadProposalDeliveryOutcome::Queued)
        );
        assert_eq!(sent.prompt, "Also trim blank promo codes before lookup.");
        let target_id = sent.target_task_id.clone().unwrap();
        let target_task = state.task_by_id(&target_id).unwrap();
        assert_eq!(target_task.queued_messages.len(), 1);
        assert_eq!(
            target_task.queued_messages[0].content,
            "Also trim blank promo codes before lookup."
        );

        let paused_proposal = OrchThreadProposal {
            id: "tprop_send_paused".to_string(),
            chat_kind: "standalone".to_string(),
            chat_id: "schat_demo_fruit_shop".to_string(),
            message_id: "smsg_demo_assistant_1".to_string(),
            kind: ThreadProposalKind::SendMessage,
            title: "Resume paused sprite task".to_string(),
            prompt: "Proceed with the gift box sprite using the 16x16 palette.".to_string(),
            target_task_id: Some("otask_pfs_8".to_string()),
            status: ThreadProposalStatus::Pending,
            position: 3,
            ..Default::default()
        };
        state.upsert_thread_proposal(paused_proposal);
        state.apply_action(UiAction::from(ChatsAction::StartThreadProposal {
            proposal_id: "tprop_send_paused".to_string(),
        }));
        let started_paused = state.find_thread_proposal("tprop_send_paused").unwrap();
        assert_eq!(started_paused.status, ThreadProposalStatus::Started);
        assert_eq!(
            started_paused.delivery_outcome,
            Some(ThreadProposalDeliveryOutcome::Started)
        );
        let resumed_task = state.task_by_id("otask_pfs_8").unwrap();
        assert_eq!(resumed_task.status, OrchTaskStatus::Running);
        assert!(resumed_task
            .latest_summary
            .contains("Proceed with the gift box sprite"));

        let completed_proposal = OrchThreadProposal {
            id: "tprop_send_completed".to_string(),
            chat_kind: "standalone".to_string(),
            chat_id: "schat_demo_fruit_shop".to_string(),
            message_id: "smsg_demo_assistant_1".to_string(),
            kind: ThreadProposalKind::SendMessage,
            title: "Reopen stock audit".to_string(),
            prompt: "Double-check seasonal berries stock too.".to_string(),
            target_task_id: Some("otask_pfs_10".to_string()),
            status: ThreadProposalStatus::Pending,
            position: 4,
            ..Default::default()
        };
        state.upsert_thread_proposal(completed_proposal);
        state.apply_action(UiAction::from(ChatsAction::StartThreadProposal {
            proposal_id: "tprop_send_completed".to_string(),
        }));
        let reopened = state.find_thread_proposal("tprop_send_completed").unwrap();
        assert_eq!(reopened.status, ThreadProposalStatus::Started);
        assert_eq!(
            reopened.delivery_outcome,
            Some(ThreadProposalDeliveryOutcome::Started)
        );
        assert_eq!(
            state.task_by_id("otask_pfs_10").unwrap().status,
            OrchTaskStatus::Running
        );

        let missing_proposal = OrchThreadProposal {
            id: "tprop_send_missing".to_string(),
            chat_kind: "standalone".to_string(),
            chat_id: "schat_demo_fruit_shop".to_string(),
            message_id: "smsg_demo_assistant_1".to_string(),
            kind: ThreadProposalKind::SendMessage,
            title: "Send to missing thread".to_string(),
            prompt: "Hello?".to_string(),
            target_task_id: Some("otask_does_not_exist".to_string()),
            status: ThreadProposalStatus::Pending,
            position: 5,
            ..Default::default()
        };
        state.upsert_thread_proposal(missing_proposal);
        state.apply_action(UiAction::from(ChatsAction::StartThreadProposal {
            proposal_id: "tprop_send_missing".to_string(),
        }));
        assert_eq!(
            state
                .features
                .chats
                .proposal_errors
                .get("tprop_send_missing")
                .map(String::as_str),
            Some("Target thread no longer exists")
        );
        assert_eq!(
            state.find_thread_proposal("tprop_send_missing").unwrap().status,
            ThreadProposalStatus::Pending
        );

        state.apply_action(UiAction::from(ChatsAction::DismissThreadProposal {
            proposal_id: "tprop_send_missing".to_string(),
            dismissed: true,
        }));
        assert_eq!(
            state.find_thread_proposal("tprop_send_missing").unwrap().status,
            ThreadProposalStatus::Dismissed
        );
        state.apply_action(UiAction::from(ChatsAction::DismissThreadProposal {
            proposal_id: "tprop_send_missing".to_string(),
            dismissed: false,
        }));
        assert_eq!(
            state.find_thread_proposal("tprop_send_missing").unwrap().status,
            ThreadProposalStatus::Pending
        );
    }

    #[test]
    fn live_mode_send_message_patch_start_and_ws_delivery_outcome() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.standalone_chats = crate::demo::build_demo_state().standalone_chats;

        state.apply_action(UiAction::from(ChatsAction::EditThreadProposal {
            proposal_id: "tprop_demo_send_1".to_string(),
        }));
        state.apply_input(
            &proposal_prompt_field("tprop_demo_send_1"),
            "Updated message body".to_string(),
        );
        let patch_effect = state.apply_action(UiAction::from(ChatsAction::SaveThreadProposal {
            proposal_id: "tprop_demo_send_1".to_string(),
            start: false,
        }));
        match patch_effect {
            Some(BackendEffect::Api(cmd)) => match *cmd {
                ApiCommand::Chat(ChatCommand::PatchThreadProposal { proposal_id, body }) => {
                    assert_eq!(proposal_id, "tprop_demo_send_1");
                    assert_eq!(body.prompt.as_deref(), Some("Updated message body"));
                    assert_eq!(body.title, None);
                    assert_eq!(body.project_id, None);
                    assert_eq!(body.work_type, None);
                    assert_eq!(body.work_key, None);
                }
                other => panic!("expected PatchThreadProposal, got {other:?}"),
            },
            other => panic!("expected Api effect, got {other:?}"),
        }

        let start_effect = state.apply_action(UiAction::from(ChatsAction::StartThreadProposal {
            proposal_id: "tprop_demo_send_1".to_string(),
        }));
        let start_cmd = match start_effect {
            Some(BackendEffect::Api(cmd)) => *cmd,
            other => panic!("expected Api effect, got {other:?}"),
        };
        assert!(state
            .features
            .chats
            .starting_proposals
            .contains("tprop_demo_send_1"));

        let mut updated = state
            .find_thread_proposal("tprop_demo_send_1")
            .unwrap()
            .clone();
        updated.status = ThreadProposalStatus::Started;
        updated.delivery_outcome = Some(ThreadProposalDeliveryOutcome::Queued);
        let target_task = OrchTask {
            id: updated.target_task_id.clone().unwrap(),
            title: "Target thread".to_string(),
            status: OrchTaskStatus::Running,
            ..Default::default()
        };
        state.apply_response(
            &start_cmd,
            ApiResponse::Chat(ChatReply::StartThreadProposal(Box::new(
                StartThreadProposalResponse {
                    proposal: updated.clone(),
                    task: target_task,
                },
            ))),
        );
        assert_eq!(
            state
                .find_thread_proposal("tprop_demo_send_1")
                .unwrap()
                .delivery_outcome,
            Some(ThreadProposalDeliveryOutcome::Queued)
        );

        let mut ws_updated = updated;
        ws_updated.delivery_outcome = Some(ThreadProposalDeliveryOutcome::Started);
        state.apply_server_event(ServerEvent::OrchestratorEvent(
            OrchEvent::ThreadProposalUpdated {
                proposal: Box::new(ws_updated),
            },
        ));
        assert_eq!(
            state
                .find_thread_proposal("tprop_demo_send_1")
                .unwrap()
                .delivery_outcome,
            Some(ThreadProposalDeliveryOutcome::Started)
        );
    }

    #[test]
    fn proposal_routing_preview_and_work_type_slot_preservation() {
        let mut state = AppState::demo();

        let default_preview = state.preview_proposal_routing("feature_spec", None);
        assert_eq!(default_preview.slot, RoutingSlot::Hard);
        assert_eq!(default_preview.default_slot, RoutingSlot::Hard);

        let override_preview =
            state.preview_proposal_routing("feature_spec", Some(RoutingSlot::Medium));
        assert_eq!(override_preview.slot, RoutingSlot::Medium);
        assert_eq!(override_preview.default_slot, RoutingSlot::Hard);
        assert_eq!(override_preview.slot_label, "medium");

        let prop = state.find_thread_proposal("tprop_demo_2").unwrap();
        assert_eq!(prop.work_type, "feature_spec");
        assert_eq!(prop.routing_slot, Some(RoutingSlot::Medium));

        state.apply_action(UiAction::from(ChatsAction::EditThreadProposal {
            proposal_id: "tprop_demo_2".to_string(),
        }));
        assert_eq!(
            state
                .features
                .chats
                .editing_proposal
                .as_ref()
                .and_then(|d| d.routing_slot),
            Some(RoutingSlot::Medium)
        );

        state.apply_action(UiAction::from(ChatsAction::SetThreadProposalWorkType {
            proposal_id: "tprop_demo_2".to_string(),
            work_type: "bounded_feature".to_string(),
        }));
        assert_eq!(
            state
                .features
                .chats
                .editing_proposal
                .as_ref()
                .and_then(|d| d.routing_slot),
            Some(RoutingSlot::Medium)
        );

        state.apply_action(UiAction::from(ChatsAction::SetThreadProposalWorkType {
            proposal_id: "tprop_demo_2".to_string(),
            work_type: "repo_rearchitecture".to_string(),
        }));
        assert_eq!(
            state
                .features
                .chats
                .editing_proposal
                .as_ref()
                .and_then(|d| d.routing_slot),
            None
        );

        state.apply_action(UiAction::from(ChatsAction::SetThreadProposalWorkType {
            proposal_id: "tprop_demo_2".to_string(),
            work_type: "feature_spec".to_string(),
        }));
        state.apply_action(UiAction::from(ChatsAction::SetThreadProposalSlot {
            proposal_id: "tprop_demo_2".to_string(),
            routing_slot: Some(RoutingSlot::Medium),
        }));
        state.apply_action(UiAction::from(ChatsAction::SaveThreadProposal {
            proposal_id: "tprop_demo_2".to_string(),
            start: false,
        }));
        assert_eq!(
            state
                .find_thread_proposal("tprop_demo_2")
                .unwrap()
                .routing_slot,
            Some(RoutingSlot::Medium)
        );
    }
}
