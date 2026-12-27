use crate::fields::{proposal_prompt_field, proposal_title_field};
use crate::logic::threads::routing_feedback::slot_configured;
use crate::{AppState, BackendEffect};
use roger_core::UiCommand;
use roger_protocol::{
    AppSettings, ChatCommand, DismissThreadProposalBody, OrchTask, OrchTaskStatus,
    OrchThreadProposal, PatchThreadProposalBody, ThreadProposalStatus, NO_REPO_PROJECT_ID,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThreadProposalEditDraft {
    pub proposal_id: String,
    pub project_id: Option<String>,
    pub work_type: String,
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
        self.set_field(title_field.clone(), proposal.title);
        self.set_field(prompt_field, proposal.prompt);
        self.features.chats.editing_proposal = Some(ThreadProposalEditDraft {
            proposal_id: proposal.id,
            project_id: proposal.project_id,
            work_type: proposal.work_type,
        });
        self.features.chats.proposal_errors.remove(&proposal_id);
        Some(BackendEffect::Ui(UiCommand::Focus { id: title_field }))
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

    pub(crate) fn set_thread_proposal_work_type(&mut self, proposal_id: String, work_type: String) {
        if let Some(draft) = self
            .features
            .chats
            .editing_proposal
            .as_mut()
            .filter(|draft| draft.proposal_id == proposal_id)
        {
            draft.work_type = work_type;
        }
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
        let body = PatchThreadProposalBody {
            title: (!title.is_empty()).then_some(title.clone()),
            prompt: (!prompt.is_empty()).then_some(prompt.clone()),
            project_id: Some(project_id.clone()),
            work_type: (!work_type.is_empty()).then_some(work_type.clone()),
            work_key: None,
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

        let effect = self.request(ChatCommand::StartThreadProposal {
            proposal_id: proposal_id.clone(),
            body: PatchThreadProposalBody::default(),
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
        let preview = self.preview_work_type_routing(&proposal.work_type);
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
        let now = self.now_iso();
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
                slot: RoutingSlot::Hard,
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
}
