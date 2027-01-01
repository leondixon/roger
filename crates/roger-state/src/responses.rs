use crate::features::artifacts::sandbox::SandboxAnswer;
use crate::client::ApiError;
use crate::events::upsert_by_id;
use crate::{AppState, BackendEffect};
use roger_protocol::*;

const NESTED_SANDBOX_REASON: &str = "A sandbox cannot start another sandbox.";

fn counted(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

fn affects_provider_limits(patch: &serde_json::Value) -> bool {
    let Some(map) = patch.as_object() else {
        return false;
    };
    const KEYS: [&str; 23] = [
        "auto_switch_on_provider_limit",
        "fallback_on_claude_limit",
        "fallback_on_antigravity_limit",
        "orchestration_dispatch_agent",
        "orchestration_dispatch_model",
        "orchestration_easy_agent",
        "orchestration_easy_model",
        "orchestration_medium_agent",
        "orchestration_medium_model",
        "orchestration_hard_agent",
        "orchestration_hard_model",
        "orchestration_hardest_agent",
        "orchestration_hardest_model",
        "orchestration_3d_build_agent",
        "orchestration_3d_build_model",
        "orchestration_3d_design_agent",
        "orchestration_3d_design_model",
        "orchestration_chat_agent",
        "orchestration_chat_model",
        "orchestration_chat_fast_agent",
        "orchestration_chat_fast_model",
        "orchestration_define_agent",
        "orchestration_define_model",
    ];
    KEYS.iter().any(|key| map.contains_key(*key))
}

pub(crate) fn waiting_notice(machine: &str, what: &str, title: &str) -> String {
    format!("{machine} will {what} “{title}” when it can be reached")
}

impl AppState {
    pub fn apply_response(&mut self, command: &ApiCommand, response: ApiResponse) {
        let key = command.key();
        self.requests.finished(&key, None);
        self.settle_slack_delivery(&key, None);
        self.settle_settings(command, &response);
        match (command, response) {
            (ApiCommand::Task(command), ApiResponse::Task(reply)) => {
                self.apply_task_reply(command, reply);
            }
            (ApiCommand::Decision(command), ApiResponse::Decision(reply)) => {
                self.apply_decision_reply(command, reply);
            }
            (ApiCommand::Plan(command), ApiResponse::Plan(reply)) => {
                self.apply_plan_reply(command, reply);
            }
            (ApiCommand::Artifact(command), ApiResponse::Artifact(reply)) => {
                self.apply_artifact_reply(command, reply);
            }
            (ApiCommand::Chat(command), ApiResponse::Chat(reply)) => {
                self.apply_chat_reply(command, reply);
            }
            (ApiCommand::Review(command), ApiResponse::Review(reply)) => {
                self.apply_review_reply(command, reply);
            }
            (ApiCommand::Run(command), ApiResponse::Run(reply)) => {
                self.apply_run_reply(command, reply);
            }
            (ApiCommand::Project(command), ApiResponse::Project(reply)) => {
                self.apply_project_reply(command, reply);
            }
            (ApiCommand::Settings(command), ApiResponse::Settings(reply)) => {
                self.apply_settings_reply(command, reply);
            }
            (ApiCommand::Mcp(command), ApiResponse::Mcp(reply)) => {
                self.apply_mcp_reply(command, reply);
            }
            (ApiCommand::Slack(command), ApiResponse::Slack(reply)) => {
                self.apply_slack_reply(command, reply);
            }
            (ApiCommand::Linear(command), ApiResponse::Linear(reply)) => {
                self.apply_linear_reply(command, reply);
            }
            (ApiCommand::Worker(command), ApiResponse::Worker(reply)) => {
                self.apply_worker_reply(command, reply);
            }
            (ApiCommand::Hub(_), ApiResponse::Hub(reply)) => match reply {
                HubReply::Info(info) => self.apply_hub_info(*info, false),
                HubReply::Setup(info) | HubReply::StopSetup(info) => {
                    self.apply_hub_info(*info, true);
                }
                HubReply::Workers(roster) => self.apply_hub_workers(*roster),
                HubReply::OpenPhoneApp(app) => self.features.settings.phone_app = Some(*app),
                HubReply::UpdateStatus(status) | HubReply::Update(status) | HubReply::FollowMain(status) => {
                    self.features.settings.hub.update = Some(*status);
                }
                HubReply::SetProjectWork(info) => {
                    self.apply_hub_project_work(*info);
                }
                HubReply::Devices(list) => self.devices = list.devices,
                HubReply::PairMac(code) => {
                    self.features.settings.mac_pairing = Some(*code);
                    self.load_hub_devices();
                }
                HubReply::RevokeDevice(_) => self.load_hub_devices(),
            },
            (ApiCommand::Vault(command), ApiResponse::Vault(reply)) => {
                self.apply_vault_reply(command, reply);
            }
            (command, _) => {
                debug_assert!(false, "{} was answered by another group", command.key());
            }
        }
        self.request_succeeded(&key);
        self.clamp_deck_selection();
        self.reconcile_card_inputs();
        self.sync_impact();
        self.sync_orbit_state();
        self.bump_rev();
    }

    fn apply_task_reply(&mut self, command: &TaskCommand, reply: TaskReply) {
        self.review_replied(command, &reply);
        self.dock_task_replied(command, &reply);
        match reply {
            TaskReply::Snapshot(snapshot) => self.apply_snapshot(*snapshot),
            TaskReply::RepoActivity(activity) => {
                self.features.canvas.repo_activity = Some(*activity);
            }
            TaskReply::List(list) => {
                for task in list.tasks {
                    self.receive_task(task);
                }
            }
            TaskReply::Detail(detail) => self.apply_task_detail(*detail),
            TaskReply::CatchUp(catch_up) => {
                if let TaskCommand::CatchUp { task_id, .. } = command {
                    self.apply_catch_up_reply(task_id, *catch_up);
                }
            }
            TaskReply::Define(response) => {
                if let TaskCommand::Define { body } = command {
                    self.apply_define_reply(&body.term, *response);
                }
            }
            TaskReply::SetAutonomy(reply) => {
                self.card_autonomy_overrides.remove(&reply.task.id);
                self.receive_task(reply.task);
                if !reply.auto_resolved_decision_ids.is_empty() {
                    let now = self.now_iso();
                    for id in &reply.auto_resolved_decision_ids {
                        if let Some(decision) = self.decisions.iter_mut().find(|d| d.id == *id) {
                            decision.status = "resolved".to_string();
                            decision.resolved_at.get_or_insert_with(|| now.clone());
                        }
                        self.stop_plan_side_chats(id);
                        self.features.cards.explainers_by_decision.remove(id);
                    }
                    self.clamp_deck_selection();
                    self.set_success_toast("Autonomous mode enabled — auto-resolved pending card");
                }
            }
            TaskReply::SetNode(reply)
            | TaskReply::SetLoop(reply)
            | TaskReply::StopLoop(reply) => {
                self.receive_task(reply.task);
            }
            TaskReply::CheckMerge(reply) => {
                let stale = self.task_by_id(&reply.task.id).is_some_and(|existing| {
                    !existing.updated_at.is_empty()
                        && !reply.task.updated_at.is_empty()
                        && existing.updated_at != reply.task.updated_at
                });
                if !stale {
                    self.receive_task(reply.task);
                }
            }
            TaskReply::Cancel(task)
            | TaskReply::Stop(task)
            | TaskReply::Block(task)
            | TaskReply::Unblock(task)
            | TaskReply::StartNow(task)
            | TaskReply::SpawnFollowup(task)
            | TaskReply::ShowResults(task)
            | TaskReply::StartMachineRun(task)
            | TaskReply::RunOnMachine(task) => self.receive_task(*task),
            TaskReply::Resume(task) => {
                let from_dock = self.features.dock.awaiting.contains_key(&task.id);
                let title = task.title.clone();
                self.receive_task(*task);
                if !from_dock {
                    self.set_success_toast(format!("Resumed “{title}”"));
                }
            }
            TaskReply::UpdateQueued(task) => {
                self.end_queued_edit();
                self.receive_task(*task);
                self.set_success_toast("Updated queued message");
            }
            TaskReply::DeleteQueued(task) => {
                self.receive_task(*task);
                self.set_info_toast("Cancelled queued message");
            }
            TaskReply::DrainQueued(task) => {
                let prev_count = self
                    .task_by_id(&task.id)
                    .map_or(1, |known| known.queued_messages.len());
                let title = task.title.clone();
                let task_id = task.id.clone();
                let running = task.status == OrchTaskStatus::Running;
                self.receive_task(*task);
                if running {
                    self.resolve_pending_decisions_for_new_turn(&task_id, None);
                }
                self.unacknowledge_task(&task_id);
                let label = if prev_count > 1 {
                    format!("Sent {prev_count} queued follow-ups to “{title}”")
                } else {
                    format!("Sent queued follow-up to “{title}”")
                };
                self.set_success_toast(label);
            }
            TaskReply::Send(task) => {
                let prev_queued = self
                    .task_by_id(&task.id)
                    .map_or(0, |known| known.queued_messages.len());
                let was_queued = task.queued_messages.len() > prev_queued;
                let title = task.title.clone();
                let task_id = task.id.clone();
                let running = task.status == OrchTaskStatus::Running;
                if let TaskCommand::Send { body, .. } = command {
                    if running && !was_queued {
                        self.resolve_pending_decisions_for_new_turn(&task.id, Some(&body.content));
                    }
                    self.document_message_sent(&body.content);
                    self.test_results_message_sent(&body.content);
                }
                self.unacknowledge_task(&task.id);
                self.receive_task(*task);
                if self.inspector_task_id.as_deref() == Some(task_id.as_str()) {
                    let msg = if was_queued {
                        format!("Queued follow-up for “{title}”")
                    } else {
                        format!("Sent follow-up to “{title}”")
                    };
                    self.set_success_toast(msg);
                }
            }
            TaskReply::Merge(reply) => self.receive_task(reply.task),
            TaskReply::CancelMerge(reply) => {
                let from_dock = self.features.dock.awaiting.contains_key(&reply.task.id);
                let title = reply.task.title.clone();
                let task_id = reply.task.id.clone();
                self.receive_task(reply.task);
                if !from_dock {
                    self.unacknowledge_task(&task_id);
                    self.set_info_toast(match reply.waiting_for {
                        Some(machine) => waiting_notice(&machine, "cancel the merge for", &title),
                        None => format!("Cancelled automatic merge for “{title}”"),
                    });
                }
            }
            TaskReply::Accept(reply) => {
                self.acknowledge_task(&reply.task.id);
                self.receive_task(reply.task);
            }
            TaskReply::Delete(reply) if reply.waiting_for.is_some() => {}
            TaskReply::Delete(reply) => {
                self.remove_task(&reply.id);
                for id in reply.deleted_ids {
                    self.remove_task(&id);
                }
            }
            TaskReply::GenerateExplainer(reply) => {
                if let TaskCommand::GenerateExplainer { task_id } = command {
                    let explainers = &mut self.features.cards.explainers_by_task;
                    explainers.entry(task_id.clone()).or_default().status = reply.status;
                }
            }
            TaskReply::SubmitRoutingFeedback(reply) => {
                let known = &mut self.features.settings.routing_feedback;
                upsert_by_id(known, reply.feedback, |feedback| &feedback.id);
                self.receive_task(reply.task);
            }
            TaskReply::SwitchModel(reply) => {
                if let TaskCommand::SwitchModel { task_id, .. } = command {
                    self.receive_task(reply.task);
                    if let Some(change) = reply.change {
                        self.record_model_change(task_id.clone(), change);
                    }
                }
            }
            TaskReply::ListRoutingFeedback(reply) => {
                self.features.settings.routing_feedback = reply.items;
            }
            TaskReply::DeleteRoutingFeedback(_) => {
                if let TaskCommand::DeleteRoutingFeedback { id } = command {
                    let known = &mut self.features.settings.routing_feedback;
                    known.retain(|feedback| feedback.id != *id);
                }
                self.set_success_toast("Removed routing refinement");
            }
            TaskReply::ClearRoutingFeedback(_) => {
                self.features.settings.routing_feedback.clear();
                self.set_success_toast("Cleared all routing refinements");
            }
        }
    }

    fn apply_decision_reply(&mut self, command: &DecisionCommand, reply: DecisionReply) {
        match reply {
            DecisionReply::Resolve(decision) => {
                self.clear_decision_draft(&decision.id);
                self.receive_decision(*decision);
            }
            DecisionReply::Continue(decision) | DecisionReply::Dismiss(decision) => {
                self.receive_decision(*decision);
            }
            DecisionReply::RetryExplainer(reply) => {
                if let DecisionCommand::RetryExplainer { decision_id } = command {
                    let explainers = &mut self.features.cards.explainers_by_decision;
                    explainers.entry(decision_id.clone()).or_default().status = reply.status;
                }
            }
            DecisionReply::Chat(reply) => {
                if let DecisionCommand::Chat {
                    decision_id,
                    question_id,
                } = command
                {
                    self.receive_decision_chat(decision_id, question_id.as_deref(), reply.messages);
                }
            }
            DecisionReply::ClearChat(_) => {
                if let DecisionCommand::ClearChat {
                    decision_id,
                    question_id,
                } = command
                {
                    self.receive_decision_chat(decision_id, question_id.as_deref(), Vec::new());
                    self.discussion_cleared(decision_id, question_id.as_deref());
                }
            }
        }
    }

    fn apply_plan_side_chat_response(&mut self, reply: PlanSideChatResponse) {
        let decision_id = reply.side_chat.decision_id.clone();
        let mut refreshed_doc = false;
        if let Some(artifact) = reply.artifact {
            self.features.artifacts.contents.remove(&artifact.id);
            self.receive_artifact(artifact);
            refreshed_doc = true;
        }
        if let Some(decision) = reply.decision {
            self.receive_decision(decision);
            refreshed_doc = true;
        }
        self.upsert_plan_side_chat(reply.side_chat);
        if refreshed_doc {
            self.refresh_plan_view_if_active(&decision_id);
        }
    }

    fn apply_plan_reply(&mut self, command: &PlanCommand, reply: PlanReply) {
        match reply {
            PlanReply::CreateReplies(reply) => {
                if let PlanCommand::CreateReplies { decision_id, .. } = command {
                    let first = reply.replies.first().map(|reply| reply.id.clone());
                    let open = &mut self.features.cards.open_plan_reply;
                    if let Some(first) = first {
                        open.insert(decision_id.clone(), first);
                    }
                    self.draft_mut(decision_id).note.clear();
                }
                for reply in reply.replies {
                    self.upsert_plan_reply(reply);
                }
            }
            PlanReply::SendReplyMessage(reply) => {
                self.features
                    .cards
                    .plan_reply_drafts
                    .remove(&reply.reply.id);
                let draft = crate::fields::plan_reply_field(&reply.reply.id);
                self.features.composer.extras.remove(&draft);
                self.upsert_plan_reply(reply.reply);
            }
            PlanReply::AddNote(reply) | PlanReply::RetryReply(reply) => {
                self.upsert_plan_reply(reply.reply);
            }
            PlanReply::ApplyReply(reply) | PlanReply::DismissReply(reply) => {
                let update_started = reply.update_started;
                self.upsert_plan_reply(reply.reply);
                if update_started {
                    self.set_success_toast("Updating the plan with your replies");
                }
            }
            PlanReply::ListSideChats(reply) => {
                for chat in reply.side_chats {
                    self.upsert_plan_side_chat(chat);
                }
            }
            PlanReply::CreateSideChat(reply) => {
                let chat_id = reply.side_chat.id.clone();
                let decision_id = reply.side_chat.decision_id.clone();
                let highlight_text = reply.side_chat.highlight_text.clone();
                let section_heading = reply.side_chat.section_heading.clone();
                let is_empty = reply.side_chat.messages.is_empty();
                let active = &mut self.features.chats.active_plan_side_chat;
                active.insert(decision_id.clone(), chat_id.clone());
                self.apply_plan_side_chat_response(*reply);
                let id = crate::fields::chat_field(&StreamTarget::PlanSideChat { chat_id });
                if is_empty && !highlight_text.trim().is_empty() {
                    let region = Some(format!("card-passage:decision:{decision_id}"));
                    self.seed_side_chat_quote(
                        &id,
                        &highlight_text,
                        region,
                        Some(decision_id),
                        None,
                        section_heading,
                    );
                }
                self.pending_effects
                    .push(BackendEffect::Ui(roger_core::UiCommand::Focus { id }));
            }
            PlanReply::CreateRefinements(reply) => {
                for chat in reply.side_chats {
                    self.upsert_plan_side_chat(chat);
                }
                if let PlanCommand::CreateRefinements { decision_id, .. } = command {
                    self.refresh_plan_view_if_active(decision_id);
                }
            }
            PlanReply::SendSideChatMessage(reply) => {
                let key = StreamTarget::PlanSideChat {
                    chat_id: reply.side_chat.id.clone(),
                }
                .key();
                self.features.chats.drafts.remove(&key);
                self.features.composer.extras.remove(&key);
                self.apply_plan_side_chat_response(*reply);
            }
            PlanReply::SetSideChatModel(reply)
            | PlanReply::StopSideChat(reply)
            | PlanReply::RetrySideChat(reply)
            | PlanReply::SettleSideChat(reply)
            | PlanReply::RevertSideChat(reply)
            | PlanReply::UndoSideChatEdit(reply) => {
                self.apply_plan_side_chat_response(*reply);
            }
            PlanReply::DiscardSideChat(reply) => {
                self.apply_plan_side_chat_response(*reply);
                self.set_info_toast("Side chat discarded");
            }
            PlanReply::MergeSideChat(reply) => {
                let decision_id = reply.decision.id.clone();
                if let Some(artifact) = reply.artifact {
                    self.features.artifacts.contents.remove(&artifact.id);
                    self.receive_artifact(artifact);
                }
                self.receive_decision(reply.decision);
                self.upsert_plan_side_chat(reply.side_chat);
                for chat in reply.rebased_side_chats {
                    self.upsert_plan_side_chat(chat);
                }
                self.set_success_toast("Merged side-chat edits into plan");
                if self.features.cards.approve_after_merge.as_deref() == Some(decision_id.as_str())
                    && self.unmerged_side_chat_count(&decision_id) == 0
                {
                    self.features.cards.approve_after_merge = None;
                    if let Some(effect) =
                        self.apply_action_inner(roger_core::UiAction::ApproveDecision {
                            decision_id,
                        })
                    {
                        self.pending_effects.push(effect);
                    }
                }
            }
        }
    }

    fn apply_artifact_reply(&mut self, command: &ArtifactCommand, reply: ArtifactReply) {
        use ArtifactCommand as C;
        self.document_reply(command, &reply);
        match (command, reply) {
            (_, ArtifactReply::Get(artifact)) => self.receive_artifact(*artifact),
            (C::Content { artifact_id }, ArtifactReply::Content(content)) => {
                let open = self.features.artifacts.open.clone();
                let contents = &mut self.features.artifacts.contents;
                if contents.len() >= 4 && !contents.contains_key(artifact_id) {
                    contents.retain(|id, _| open.as_deref() == Some(id.as_str()));
                }
                contents.insert(artifact_id.clone(), *content);
                self.sync_artifact_json(artifact_id);
                self.sync_test_results(artifact_id);
            }
            (C::Update { artifact_id, body }, ArtifactReply::Update(reply)) => {
                let artifacts = &mut self.features.artifacts;
                // why: text typed while the save was running is newer than what was saved.
                if artifacts.drafts.get(artifact_id) == body.content.as_ref() {
                    artifacts.drafts.remove(artifact_id);
                }
                self.close_saved_plan_edit(artifact_id);
                self.artifact_saved(reply.artifact, reply.file_sync_error);
            }
            (C::RunInTerminal { artifact_id, .. }, ArtifactReply::RunInTerminal(reply)) => {
                self.script_started(artifact_id, *reply);
            }
            (C::Revisions { artifact_id }, ArtifactReply::Revisions(reply)) => {
                let revisions = &mut self.features.artifacts.revisions;
                revisions.insert(artifact_id.clone(), reply.revisions);
            }
            (C::RestoreRevision { version, .. }, ArtifactReply::RestoreRevision(artifact)) => {
                let next_version = artifact.version.max(1);
                self.features.artifacts.drafts.remove(&artifact.id);
                self.artifact_saved(*artifact, None);
                self.set_success_toast(format!("Restored v{version} as v{next_version}"));
            }
            (C::SummarizeChanges { artifact_id, .. }, ArtifactReply::SummarizeChanges(summary)) => {
                let summaries = &mut self.features.artifacts.change_summaries;
                summaries.insert(artifact_id.clone(), *summary);
            }
            (C::Annotations { artifact_id }, ArtifactReply::Annotations(reply))
            | (
                C::MarkAnnotationsSent { artifact_id, .. },
                ArtifactReply::MarkAnnotationsSent(reply),
            ) => {
                let annotations = &mut self.features.artifacts.annotations;
                annotations.insert(artifact_id.clone(), reply.annotations);
                self.sync_design_pins(artifact_id);
            }
            (_, ArtifactReply::CreateAnnotation(annotation))
            | (_, ArtifactReply::UpdateAnnotation(annotation)) => {
                let annotations = &mut self.features.artifacts.annotations;
                let list = annotations
                    .entry(annotation.artifact_id.clone())
                    .or_default();
                let artifact_id = annotation.artifact_id.clone();
                upsert_by_id(list, *annotation, |annotation| &annotation.id);
                if matches!(command, C::CreateAnnotation { .. }) {
                    self.pin_dropped(&artifact_id);
                }
                self.sync_design_pins(&artifact_id);
            }
            (C::DeleteAnnotation { annotation_id }, ArtifactReply::DeleteAnnotation(_)) => {
                for list in self.features.artifacts.annotations.values_mut() {
                    list.retain(|annotation| annotation.id != *annotation_id);
                }
                let shown = self.features.artifacts.design.artifact_id.clone();
                self.sync_design_pins(&shown);
            }
            (_, ArtifactReply::ListSideChats(reply)) => {
                for chat in reply.side_chats {
                    self.upsert_artifact_side_chat(chat);
                }
            }
            (_, ArtifactReply::CreateSideChat(reply)) => {
                let chat_id = reply.side_chat.id.clone();
                let artifact_id = reply.side_chat.artifact_id.clone();
                let is_empty = reply.side_chat.messages.is_empty();
                let text_anchor = reply
                    .side_chat
                    .anchor
                    .as_ref()
                    .filter(|anchor| anchor.kind == "text")
                    .and_then(|anchor| {
                        let text = anchor.text.as_deref()?.trim();
                        (!text.is_empty())
                            .then(|| (text.to_string(), anchor.section_heading.clone()))
                    });
                let active = &mut self.features.chats.active_artifact_side_chat;
                active.insert(artifact_id.clone(), chat_id.clone());
                self.upsert_artifact_side_chat(reply.side_chat);
                let id = crate::fields::chat_field(&StreamTarget::ArtifactSideChat { chat_id });
                if is_empty {
                    if let Some((text, heading)) = text_anchor {
                        self.seed_side_chat_quote(
                            &id,
                            &text,
                            None,
                            None,
                            Some(artifact_id),
                            heading,
                        );
                    }
                }
                self.pending_effects
                    .push(BackendEffect::Ui(roger_core::UiCommand::Focus { id }));
            }
            (_, ArtifactReply::SetSideChatModel(reply))
            | (_, ArtifactReply::SetSideChatStatus(reply))
            | (_, ArtifactReply::UndoSideChatEdit(reply))
            | (_, ArtifactReply::DiscardSideChat(reply)) => {
                self.upsert_artifact_side_chat(reply.side_chat);
            }
            (_, ArtifactReply::ApplySideChat(reply)) => {
                self.artifact_saved(reply.artifact, reply.file_sync_error);
                self.upsert_artifact_side_chat(reply.side_chat);
                for chat in reply.rebased_side_chats {
                    self.upsert_artifact_side_chat(chat);
                }
            }
            (_, ArtifactReply::ApplySideChatEdit(reply)) => {
                let artifact_id = reply.artifact.id.clone();
                self.features.artifacts.contents.remove(&artifact_id);
                self.receive_artifact(reply.artifact);
                if let Some(rev) = reply.revision {
                    let list = self
                        .features
                        .artifacts
                        .revisions
                        .entry(artifact_id.clone())
                        .or_default();
                    if let Some(existing) = list.iter_mut().find(|r| r.id == rev.id) {
                        *existing = rev;
                    } else {
                        list.insert(0, rev);
                    }
                }
                self.upsert_artifact_side_chat(reply.side_chat);
                for chat in reply.rebased_side_chats {
                    self.upsert_artifact_side_chat(chat);
                }
                self.document_changed(&artifact_id);
                if let Some(error) = reply
                    .file_sync_error
                    .filter(|error| !error.trim().is_empty())
                {
                    self.set_warning_toast(format!("Saved here, but not to the file: {error}"));
                }
            }
            (_, ArtifactReply::SendSideChatToThread(reply)) => {
                self.upsert_artifact_side_chat(reply.side_chat);
            }
            (command, _) => {
                debug_assert!(false, "mismatched reply to {}", command.request().key());
            }
        }
    }

    fn artifact_saved(&mut self, artifact: OrchArtifact, sync_error: Option<String>) {
        self.features.artifacts.contents.remove(&artifact.id);
        self.features.artifacts.revisions.remove(&artifact.id);
        let id = artifact.id.clone();
        self.receive_artifact(artifact);
        self.document_changed(&id);
        if let Some(error) = sync_error.filter(|error| !error.trim().is_empty()) {
            self.set_warning_toast(format!("Saved here, but not to the file: {error}"));
        }
    }

    fn apply_chat_reply(&mut self, command: &ChatCommand, reply: ChatReply) {
        match reply {
            ChatReply::ActiveStreams(streams) => self.sync_active_streams(*streams),
            ChatReply::Messages(messages) => {
                if let ChatCommand::Messages { chat_id } = command {
                    self.receive_history(chat_id, *messages);
                }
            }
            // why: the stream reports that it ended, so there is nothing to do here.
            ChatReply::Stop(_) | ChatReply::DeleteAttachment(_) => {}
            ChatReply::ResetOrchestrator(reply) => {
                self.chat = Some(reply.chat);
                self.features.chats.messages.clear();
                self.features.composer.turns.clear();
                self.features.composer.queue.clear();
                self.features.composer.echo = None;
                self.features.cards.reply_cards.clear();
                self.dispatched_messages.clear();
                self.edit_prefs(|prefs| prefs.reply_cards = None);
                self.set_success_toast("Fresh Orchestrator session started");
            }
            ChatReply::ReadFile(file) => {
                if let ChatCommand::ReadFile { chat_id, path } = command {
                    self.chat_file_read(chat_id, path, *file);
                }
            }
            ChatReply::Permissions(requests) => self.sync_all_permissions(*requests),
            ChatReply::RespondPermission(_) => {
                if let ChatCommand::RespondPermission { id, .. } = command {
                    self.remove_permission(id);
                }
            }
            ChatReply::Approvals(approvals) => self.sync_all_approvals(*approvals),
            ChatReply::RespondApproval(_) => {
                if let ChatCommand::RespondApproval { id, body } = command {
                    self.approval_answered(id, &body.decision);
                }
            }
            ChatReply::ListStandalone(reply) => {
                for chat in reply.side_chats {
                    self.upsert_standalone_chat(chat);
                }
            }
            ChatReply::CreateStandalone(reply) => {
                if let Some(card_id) = self.features.chats.opening_reply.take() {
                    self.dismiss_reply_card(&card_id);
                }
                let chat_id = reply.side_chat.id.clone();
                let is_empty = reply.side_chat.messages.is_empty();
                let quote_item = reply
                    .side_chat
                    .context_items
                    .iter()
                    .find(|item| item.kind == "quote" && !item.snippet.trim().is_empty())
                    .map(|item| (item.snippet.clone(), item.ref_id.clone()));
                self.active_standalone_chat_id = Some(chat_id.clone());
                self.upsert_standalone_chat(reply.side_chat);
                self.show_chat_conversation();
                if is_empty {
                    if let Some((snippet, ref_id)) = quote_item {
                        let id =
                            crate::fields::chat_field(&StreamTarget::StandaloneChat { chat_id });
                        let region =
                            (!ref_id.is_empty()).then(|| format!("standalone-messages:{ref_id}"));
                        self.seed_side_chat_quote(&id, &snippet, region, None, None, None);
                    }
                }
            }
            ChatReply::PatchStandalone(reply) | ChatReply::DiscardStandalone(reply) => {
                self.upsert_standalone_chat(reply.side_chat);
            }
            ChatReply::PatchThreadProposal(reply) => {
                self.upsert_thread_proposal(reply.proposal);
            }
            ChatReply::StartThreadProposal(reply) => {
                self.features
                    .chats
                    .starting_proposals
                    .remove(&reply.proposal.id);
                self.features
                    .chats
                    .proposal_errors
                    .remove(&reply.proposal.id);
                self.upsert_thread_proposal(reply.proposal);
                self.receive_task(reply.task);
            }
            ChatReply::DismissThreadProposal(reply) => {
                self.upsert_thread_proposal(reply.proposal);
            }
            ChatReply::Skills(reply) => self.features.chats.skills = reply.skills,
        }
    }

    fn apply_review_reply(&mut self, command: &ReviewCommand, reply: ReviewReply) {
        match (command, reply) {
            (ReviewCommand::Diff { task_id }, ReviewReply::Diff(diff)) => {
                self.apply_task_diff(task_id.clone(), *diff);
            }
            (ReviewCommand::ReadFile { task_id, path }, ReviewReply::ReadFile(file)) => {
                self.document_file_read(task_id, path, &file);
                let open = self.features.inspector.open_file.as_mut();
                let open = open.filter(|o| o.task_id.as_ref() == Some(task_id) && o.path == *path);
                if let Some(open) = open {
                    open.file = Some(*file);
                    self.thread_file_read(path);
                    self.reveal_line();
                }
            }
            (ReviewCommand::Guide { task_id }, ReviewReply::Guide(guide))
            | (ReviewCommand::GenerateGuide { task_id }, ReviewReply::GenerateGuide(guide)) => {
                self.count_guide(task_id, &guide);
                self.guide_loaded(task_id, *guide);
            }
            (command, _) => {
                debug_assert!(false, "mismatched reply to {}", command.request().key());
            }
        }
    }

    fn apply_run_reply(&mut self, command: &RunCommand, reply: RunReply) {
        match reply {
            RunReply::Targets(targets) => {
                let task_id = targets.task_id.clone();
                self.receive_run(task_id.clone(), targets.active_run.clone());
                let known = &mut self.features.inspector.run_targets;
                known.insert(task_id, *targets);
            }
            RunReply::Current(reply) => {
                if let RunCommand::Current { task_id } = command {
                    self.receive_run(task_id.clone(), reply.run);
                }
            }
            RunReply::Start(reply) => {
                self.run_started(&reply.run.task_id);
                if let Some(project) = reply.saved_project {
                    upsert_by_id(&mut self.projects, project, |project| &project.id);
                }
                self.receive_run(reply.run.task_id.clone(), Some(reply.run));
            }
            RunReply::Stop(_) => {
                if let RunCommand::Stop { task_id, .. } = command {
                    self.features.inspector.runs.remove(task_id);
                }
            }
            RunReply::TerminalBuffer(buffer) => self.receive_terminal_buffer(*buffer),
            RunReply::TerminalInput(_) | RunReply::ResizeTerminal(_) => {}
            RunReply::ListTerminalCards(cards) => {
                let open_ids: Vec<String> = cards
                    .iter()
                    .filter_map(|c| {
                        crate::features::cards::terminal::terminal_card_session_id(c)
                            .map(str::to_string)
                    })
                    .collect();
                let closed: Vec<String> = self
                    .features
                    .settings
                    .terminal_cards
                    .iter()
                    .filter(|old| cards.iter().all(|card| card.id != old.id))
                    .map(|old| old.id.clone())
                    .collect();
                for card_id in closed {
                    self.forget_terminal_card(&card_id);
                }
                self.features.settings.terminal_cards = *cards;
                self.prune_terminal_card_drafts();
                for terminal_id in open_ids {
                    self.open_terminal(&terminal_id);
                }
            }
            RunReply::CreateTerminalCard(card) => {
                let card_id = card.id.clone();
                let origin = card.origin;
                self.receive_terminal_card(*card);
                match origin {
                    TerminalCardOrigin::User => self.reveal_terminal_tab(&card_id),
                    TerminalCardOrigin::Agent => self.select_terminal_card(&card_id),
                }
            }
            RunReply::InstallMachineTool(card) => self.tool_install_opened(*card),
            RunReply::RenameTerminalCard(card) => self.receive_terminal_card(*card),
            RunReply::StartTerminalCard(card) | RunReply::EndTerminalCard(card) => {
                self.terminal_card_replied(*card);
            }
            RunReply::CloseTerminalCard(_) => {
                if let RunCommand::CloseTerminalCard { id, .. } = command {
                    self.forget_terminal_card(id);
                }
            }
            RunReply::HandOverTerminalEnv(card) => {
                let env_name = match command {
                    RunCommand::HandOverTerminalEnv { body, .. } => body.name.as_str(),
                    _ => "",
                };
                self.terminal_card_handover_replied(*card, env_name);
            }
            RunReply::HeartbeatSandbox(_) => self.sandbox_answered(command, SandboxAnswer::Done),
            RunReply::DeleteTerminal(_) => {
                if let RunCommand::DeleteTerminal { id } = command {
                    self.forget_terminal(id);
                }
            }
            RunReply::ListSandboxes(list) => {
                self.features.documents.run_refused =
                    list.unsupported_reason.as_deref() == Some(NESTED_SANDBOX_REASON);
                self.sandbox_answered(command, SandboxAnswer::List(*list));
            }
            RunReply::CreateSandbox(sandbox)
            | RunReply::GetSandbox(sandbox)
            | RunReply::ResetSandbox(sandbox) => {
                self.sandbox_answered(command, SandboxAnswer::Sandbox(*sandbox));
            }
            RunReply::DeleteSandbox(_) => self.sandbox_answered(command, SandboxAnswer::Done),
            RunReply::ReseedSandbox(_) => {
                self.set_success_toast("Sandbox data reset");
                self.pending_effects.push(BackendEffect::RefreshBootstrap);
            }
        }
    }

    fn apply_project_reply(&mut self, command: &ProjectCommand, reply: ProjectReply) {
        match reply {
            ProjectReply::List(projects) => self.projects = *projects,
            ProjectReply::Create(project) => {
                self.set_success_toast(format!("Added workspace \"{}\"", project.name));
                self.selected_project = Some(project.id.clone());
                self.repo_popover_open = false;
                self.close_project_form_for(Some(project.id.clone()));
                upsert_by_id(&mut self.projects, *project, |project| &project.id);
            }
            ProjectReply::Update(project) => {
                self.set_success_toast(format!("Updated workspace \"{}\"", project.name));
                self.close_project_form_for(Some(project.id.clone()));
                upsert_by_id(&mut self.projects, *project, |project| &project.id);
            }
            ProjectReply::AddRepo(project)
            | ProjectReply::UpdateRepo(project)
            | ProjectReply::DeleteRepo(project) => {
                self.workspace_repos_updated(*project);
            }
            ProjectReply::ListRepoCards(cards) => self.replace_workspace_repo_cards(*cards),
            ProjectReply::ConfirmRepoCard(card) => self.receive_workspace_repo_card(*card),
            ProjectReply::DismissRepoCard(_) => {
                if let ProjectCommand::DismissRepoCard { id } = command {
                    self.forget_workspace_repo_card(id);
                }
            }
            ProjectReply::GithubRepos(repos) => self.receive_github_repos(*repos),
            ProjectReply::Delete(_) => {
                if let ProjectCommand::Delete { project_id } = command {
                    self.projects.retain(|project| project.id != *project_id);
                    self.project_origin_statuses.remove(project_id);
                    self.repo_indexes
                        .retain(|index| index.project_id != *project_id);
                    if self.selected_project.as_deref() == Some(project_id) {
                        self.selected_project = None;
                    }
                    self.set_success_toast("Workspace removed");
                    self.close_project_form();
                }
            }
            ProjectReply::RepoIndexes(reply) | ProjectReply::ReindexAll(reply) => {
                self.repo_indexes = reply.indexes;
            }
            ProjectReply::RepoIndex(index)
            | ProjectReply::Reindex(index)
            | ProjectReply::Refine(index) => self.receive_repo_index(*index),
            ProjectReply::OriginStatuses(statuses) => {
                self.project_origin_statuses = statuses
                    .into_iter()
                    .map(|status| (status.project_id.clone(), status))
                    .collect();
            }
            ProjectReply::SyncOrigin(status) => {
                let status = *status;
                match &status.hub {
                    BaseSyncOutcome::FastForwarded { .. } => {
                        self.set_success_toast("Synced with origin");
                    }
                    BaseSyncOutcome::UpToDate => {
                        self.set_info_toast("Already up to date with origin");
                    }
                    BaseSyncOutcome::SkippedDirty { behind } => {
                        self.set_info_toast(format!(
                            "Working tree has uncommitted changes ({behind} behind origin)"
                        ));
                    }
                    BaseSyncOutcome::SkippedDiverged { ahead, behind } => {
                        self.set_info_toast(format!(
                            "Branch diverged from origin (+{ahead} / -{behind})"
                        ));
                    }
                    BaseSyncOutcome::NoOrigin => {
                        self.set_info_toast("No origin remote configured");
                    }
                    BaseSyncOutcome::FetchFailed { error } => {
                        self.set_error_toast_no_autofix(format!("Origin fetch failed: {error}"));
                    }
                }
                self.project_origin_statuses
                    .insert(status.project_id.clone(), status);
            }
            ProjectReply::SetOrigin(status) => {
                let status = *status;
                self.project_origin_statuses
                    .insert(status.project_id.clone(), status);
                self.clear_project_origin_url();
                self.set_success_toast("Origin remote configured");
            }
        }
    }

    fn apply_settings_reply(&mut self, command: &SettingsCommand, reply: SettingsReply) {
        let settings = &mut self.features.settings;
        match reply {
            SettingsReply::Get(settings) => self.apply_app_settings(*settings),
            SettingsReply::Patch(settings) => {
                self.apply_app_settings(*settings);
                if std::mem::take(&mut self.features.setup.finishing) {
                    self.setup_open = false;
                    self.enqueue(SettingsCommand::IntegrationsStatus {});
                    self.enqueue(SettingsCommand::Models { refresh: true });
                    self.enqueue(SettingsCommand::ListAgents {});
                }
                if let SettingsCommand::Patch { patch } = command {
                    if affects_provider_limits(patch) {
                        self.enqueue(SettingsCommand::ProviderLimits {});
                    }
                }
            }
            SettingsReply::ProviderLimits(limits) | SettingsReply::CheckProviderLimits(limits) => {
                settings.provider_limits = Some(*limits);
            }
            SettingsReply::IntegrationsStatus(status) => settings.integrations = Some(*status),
            SettingsReply::Models(models) => settings.models = Some(*models),
            SettingsReply::TestIntegration(check) => {
                settings.integration_tests.insert(check.id.clone(), *check);
            }
            SettingsReply::AntigravityUsage(usage) => settings.antigravity_usage = Some(*usage),
            SettingsReply::ClaudeUsage(usage) => settings.claude_usage = Some(*usage),
            SettingsReply::ExternalStatus(status) | SettingsReply::InstallBrowser(status) => {
                let linear_configured = status.linear.configured;
                settings.external = Some(*status);
                if linear_configured {
                    self.enqueue(LinearCommand::Workspace {});
                } else {
                    self.features.linear.workspace = None;
                }
            }
            SettingsReply::SetupStatus(status) => self.receive_setup_status(*status),
            SettingsReply::InstallTool(status) => {
                let status = *status;
                // why: Apple's own installer has to be finished by hand.
                let by_hand = status.tools.iter().any(|t| t.id == "git" && t.installing);
                self.receive_setup_status(status);
                if by_hand {
                    self.set_info_toast("Follow the macOS installer window, then come back here.");
                }
            }
            SettingsReply::SignInTool(_) => {
                self.set_info_toast("Finish signing in in the Terminal window that opened.");
            }
            SettingsReply::ListAgents(agents) => self.receive_agents(*agents),
            SettingsReply::CreateAgent(agent) | SettingsReply::UpdateAgent(agent) => {
                upsert_by_id(&mut self.agents, *agent, |agent| &agent.id);
                self.receive_agents(self.agents.clone());
            }
            SettingsReply::DeleteAgent(_) => {
                if let SettingsCommand::DeleteAgent { id } = command {
                    self.agents.retain(|agent| agent.id != *id);
                }
            }
            SettingsReply::AgentUpdates(status) => settings.agent_updates = Some(*status),
            SettingsReply::UpdateAgents(reply) => {
                settings.agent_updates = Some(reply.status);
                settings.update_outcomes.clone_from(&reply.outcomes);
                self.agents_updated(&reply.outcomes);
            }
            SettingsReply::ReportError(report) => self.error_report_answered(&report),
        }
    }

    pub(crate) fn receive_agents(&mut self, agents: Vec<AgentStatusView>) {
        if let Some(claude) = agents.iter().find(|agent| agent.id == "claude") {
            self.claude_agent_enabled = claude.enabled;
        }
        self.agents = agents;
    }

    fn apply_mcp_reply(&mut self, command: &McpCommand, reply: McpReply) {
        match reply {
            McpReply::ListServers(servers) => self.mcp_servers = *servers,
            McpReply::CreateServer(server) | McpReply::UpdateServer(server) => {
                upsert_by_id(&mut self.mcp_servers, *server, |server| &server.id);
            }
            McpReply::DeleteServer(_) => {
                if let McpCommand::DeleteServer { id } = command {
                    self.mcp_servers.retain(|server| server.id != *id);
                }
            }
            McpReply::Import(reply) => {
                self.set_success_toast(format!("Imported {}", counted(reply.count, "MCP server")));
                self.mcp_servers = reply.servers;
            }
            McpReply::Discover(found) => {
                self.features.settings.discovered_mcp_servers = *found;
            }
            McpReply::ListTrust(folders) => self.features.settings.trusted_folders = *folders,
            McpReply::SetWorkspaceTrust(folders) => {
                self.features.settings.trusted_folders = *folders;
                self.trust_saved(command);
            }
            McpReply::CheckTrust(folder) => self.receive_trust_check(command, &folder),
            McpReply::SignIns(snapshot)
            | McpReply::CheckSignIns(snapshot)
            | McpReply::SkipSignIn(snapshot) => {
                self.features.settings.mcp_sign_ins = *snapshot;
            }
            McpReply::StartSignIn(reply) => {
                self.features.settings.sign_in_url = Some(reply.url);
                self.enqueue(McpCommand::SignIns {});
            }
            McpReply::ListSetups(setups) => self.features.settings.mcp_setups = *setups,
            McpReply::CreateSetup(setup)
            | McpReply::SelectCandidate(setup)
            | McpReply::SetCustom(setup)
            | McpReply::Approve(setup)
            | McpReply::ConnectValues(setup)
            | McpReply::Test(setup)
            | McpReply::Back(setup)
            | McpReply::SetAccess(setup)
            | McpReply::SignOut(setup) => {
                self.receive_mcp_setup(*setup);
                self.mcp_replied(command);
            }
            McpReply::ConnectOAuth(reply) => {
                let (id, url) = (reply.setup.id.clone(), reply.auth_url);
                self.receive_mcp_setup(reply.setup);
                self.mcp_signing_in(&id, &url);
            }
            McpReply::Finish(_) => {
                self.mcp_replied(command);
                self.enqueue(McpCommand::ListServers {});
                self.enqueue(McpCommand::ListSetups {});
            }
            McpReply::Remove(_) => {
                self.mcp_replied(command);
                self.enqueue(McpCommand::ListServers {});
            }
            McpReply::DismissSetup(_) => {
                self.mcp_replied(command);
                if let McpCommand::DismissSetup { id } = command {
                    self.forget_mcp_setup(id);
                }
            }
        }
    }

    fn apply_slack_reply(&mut self, command: &SlackCommand, reply: SlackReply) {
        match (command, reply) {
            (_, SlackReply::Channels(reply)) => self.features.slack.channels = reply.channels,
            (_, SlackReply::Threads(reply)) => self.receive_slack_threads(reply.threads),
            (_, SlackReply::Watch(reply)) => self.slack_watched(reply.thread),
            (SlackCommand::Messages { id }, SlackReply::Messages(reply)) => {
                self.receive_slack_messages(id, reply.thread, reply.messages);
            }
            (SlackCommand::Refresh { id }, SlackReply::Refresh(reply)) => {
                self.slack_refreshed(id, reply.thread);
            }
            (SlackCommand::Reply { id, .. }, SlackReply::Reply(reply)) => {
                self.slack_reply_sent(id, *reply);
            }
            (_, SlackReply::MarkRead(reply)) | (_, SlackReply::MarkAdded(reply)) => {
                self.receive_slack_thread(reply.thread);
            }
            (SlackCommand::Unwatch { id }, SlackReply::Unwatch(_)) => self.forget_slack_thread(id),
            (command, _) => {
                debug_assert!(false, "mismatched reply to {}", command.request().key());
            }
        }
    }

    fn apply_linear_reply(&mut self, command: &LinearCommand, reply: LinearReply) {
        match reply {
            LinearReply::Workspace(workspace) => self.features.linear.workspace = Some(*workspace),
            LinearReply::Assigned(reply) => {
                // why: an answer for the scope the user has since left would show the wrong list.
                let scope = self.linear_scope();
                if matches!(command, LinearCommand::Assigned { assignee } if *assignee == scope) {
                    self.receive_linear_issues(reply.issues, reply.truncated);
                }
            }
            LinearReply::Search(reply) => {
                let typed = self.features.linear.search_text.trim();
                if matches!(command, LinearCommand::Search { q: Some(q), .. } if q == typed) {
                    self.features.linear.search_results = reply.issues;
                }
            }
            LinearReply::Issue(reply) => {
                self.resolve_linear_context(&reply.issue);
                let issues = &mut self.features.linear.issues;
                issues.insert(reply.issue.id.clone(), reply.issue);
            }
            LinearReply::StatusRefs(reply) => {
                if let LinearCommand::StatusRefs { refs } = command {
                    let now = self.now_ms;
                    let statuses = &mut self.features.linear.statuses;
                    statuses.apply_answer(refs, reply.items, now);
                }
            }
            LinearReply::TicketWaves(wave) => {
                if let LinearCommand::TicketWaves { assignee, .. } = command {
                    self.receive_ticket_wave(*assignee, Ok(*wave));
                }
            }
            LinearReply::SpawnTickets(batch) => self.receive_ticket_batch(*batch),
        }
    }

    fn apply_worker_reply(&mut self, command: &WorkerCommand, reply: WorkerReply) {
        match reply {
            WorkerReply::Compute(compute) => self.apply_compute_snapshot(*compute),
            WorkerReply::List(reply) => {
                self.workers = reply.workers;
                self.sync_worker_alert();
            }
            WorkerReply::Pair(worker) => {
                self.set_success_toast(format!("Paired {}", worker.name));
                upsert_by_id(&mut self.workers, *worker, |worker| &worker.id);
                self.sync_worker_alert();
            }
            WorkerReply::Update(worker)
            | WorkerReply::Drain(worker)
            | WorkerReply::Upgrade(worker)
            | WorkerReply::UpgradeWhenIdle(worker)
            | WorkerReply::ForceUpgrade(worker)
            | WorkerReply::Test(worker)
            | WorkerReply::SetProjectsRoot(worker)
            | WorkerReply::SetRepoPath(worker) => {
                upsert_by_id(&mut self.workers, *worker, |worker| &worker.id);
                self.sync_worker_alert();
            }
            WorkerReply::Delete(_) => {
                if let WorkerCommand::Delete { id } = command {
                    self.workers.retain(|worker| worker.id != *id);
                    self.sync_worker_alert();
                }
            }
            WorkerReply::SyncConfig(reply) => {
                if let Some(node) = reply.node {
                    upsert_by_id(&mut self.workers, node, |worker| &worker.id);
                    self.sync_worker_alert();
                }
            }
            WorkerReply::SyncAll(reply) => {
                self.features.settings.worker_sync_results = reply.results;
                self.workers = reply.workers;
                self.sync_worker_alert();
            }
            WorkerReply::EvaluateRouting(_) => {
                self.set_success_toast("Evaluating machine stack…".to_string());
            }
            WorkerReply::ListPairCards(cards) => {
                self.features.settings.worker_pair_cards = *cards;
                self.prune_worker_pair_drafts();
            }
            WorkerReply::ProbePairCard(card) => {
                self.worker_pair_replied(*card, false);
            }
            WorkerReply::SubmitPairCard(card) => {
                self.worker_pair_replied(*card, true);
            }
            WorkerReply::DismissPairCard(_) => {
                if let WorkerCommand::DismissPairCard { id } = command {
                    self.forget_worker_pair_card(id);
                }
            }
            WorkerReply::ListGithubTokens(_)
            | WorkerReply::UpsertGithubToken(_)
            | WorkerReply::DeleteGithubToken(_) => {}
        }
    }

    fn apply_vault_reply(&mut self, command: &VaultCommand, reply: VaultReply) {
        match reply {
            VaultReply::Status(status) => {
                self.features.settings.vault_status = *status;
                if self.features.settings.vault_projects.is_empty()
                    && self.features.shell.api_keys.dialog.open
                    && self.features.settings.vault_status.configured
                {
                    self.enqueue(VaultCommand::ListProjects {});
                }
            }
            VaultReply::SaveConfig(status) => {
                self.features.settings.vault_status = *status;
                self.features.settings.vault_busy = false;
                self.features.settings.vault_error = None;
                self.features
                    .shell
                    .fields
                    .remove(crate::features::settings::field::BWS_DEFAULT_PROJECT_ID);
                self.set_success_toast("Bitwarden Vault settings saved");
                self.reload_api_keys();
            }
            VaultReply::ClearConfig(status) => {
                self.features.settings.vault_status = *status;
                self.features.settings.vault_busy = false;
                self.features.settings.vault_error = None;
                self.features.settings.vault_test = None;
                self.features.settings.vault_projects.clear();
                self.set_info_toast("Bitwarden Vault settings cleared");
                self.reload_api_keys();
            }
            VaultReply::Test(resp) => {
                let resp = *resp;
                self.features.settings.vault_busy = false;
                if resp.ok {
                    self.features.settings.vault_error = None;
                    self.set_success_toast(format!(
                        "Bitwarden connected ({})",
                        counted(resp.project_count, "project")
                    ));
                } else {
                    self.features.settings.vault_error = resp.error.clone();
                }
                self.features.settings.vault_test = Some(resp);
            }
            VaultReply::ListProjects(projects) => {
                self.features.settings.vault_projects = *projects;
            }
            VaultReply::ListSecrets(_) => {}
            VaultReply::ListCards(cards) => {
                self.features.settings.vault_cards = cards
                    .into_iter()
                    .filter(|card| card.status == VaultCardStatus::Pending)
                    .collect();
                self.prune_vault_card_drafts();
            }
            VaultReply::SubmitCard(card) | VaultReply::ApproveCard(card) => {
                self.vault_card_replied(*card);
            }
            VaultReply::DismissCard(_) => {
                if let VaultCommand::DismissCard { id } = command {
                    self.forget_vault_card(id);
                }
            }
            VaultReply::ProjectSecrets(list) => {
                if let VaultCommand::ProjectSecrets { project_id } = command {
                    self.receive_project_secrets(project_id, *list);
                }
            }
            VaultReply::PutProjectSecret(_) => self.api_key_saved(command),
            VaultReply::RemoveProjectSecret(_) => self.api_key_removed(command),
        }
    }

    pub(crate) fn failure_handled(&mut self, command: &ApiCommand, error: &ApiError) -> bool {
        self.settle_slack_delivery(&command.key(), Some(&error.message));
        if let ApiCommand::Mcp(command) = command {
            if self.mcp_failed(command, error.status) {
                return true;
            }
        }
        // why: it is read again and again, and an older hub has no such route.
        if let ApiCommand::Hub(HubCommand::UpdateStatus {}) = command {
            if error.status == Some(404) {
                self.features.settings.hub.update = None;
            }
            return true;
        }
        if let ApiCommand::Worker(command) = command {
            if self.worker_pair_failed(command, &error.message) {
                return true;
            }
        }
        if let ApiCommand::Project(command) = command {
            if self.workspace_repo_failed(command, &error.message) {
                return true;
            }
        }
        if let ApiCommand::Run(command) = command {
            if self.terminal_card_failed(command, &error.message) {
                return true;
            }
        }
        if let ApiCommand::Vault(command) = command {
            if self.vault_card_failed(command, &error.message)
                || self.api_key_failed(command, error)
            {
                return true;
            }
            match command {
                VaultCommand::SaveConfig { .. }
                | VaultCommand::ClearConfig {}
                | VaultCommand::Test {} => {
                    self.features.settings.vault_busy = false;
                    self.features.settings.vault_error = Some(error.message.clone());
                    return true;
                }
                _ => {}
            }
        }
        if let ApiCommand::Review(ReviewCommand::Diff { task_id }) = command {
            self.finish_early_approval(task_id);
            return true;
        }
        if let ApiCommand::Task(command) = command {
            if let TaskCommand::CatchUp { task_id, .. } = command {
                self.apply_catch_up_failure(task_id);
                return true;
            }
            if let TaskCommand::Define { body } = command {
                self.apply_define_failure(&body.term, &error.message);
                return true;
            }
            if self.review_failed(command, error) {
                return true;
            }
        }
        if let ApiCommand::Review(ReviewCommand::Guide { .. }) = command {
            return true;
        }
        if self.explainer_failed(command, error) {
            return true;
        }
        if self.run_failed(command, error) {
            return true;
        }
        if self.settings_failure(command, &error.message)
            || self.document_command_failed(command, error)
            || self.test_results_command_failed(command, error)
            || self.file_read_failed(command)
        {
            return true;
        }
        match command {
            ApiCommand::Artifact(ArtifactCommand::CreateAnnotation { artifact_id, .. }) => {
                self.pin_failed(artifact_id);
                false
            }
            ApiCommand::Run(
                run @ (RunCommand::ListSandboxes {}
                | RunCommand::CreateSandbox { .. }
                | RunCommand::GetSandbox { .. }
                | RunCommand::ResetSandbox { .. }
                | RunCommand::HeartbeatSandbox { .. }
                | RunCommand::DeleteSandbox { .. }),
            ) => {
                // why: the canvas shows the failure itself, and best-effort calls have none to show.
                self.sandbox_failed(run, error);
                true
            }
            // why: the image's own view says it cannot be shown.
            ApiCommand::Artifact(ArtifactCommand::Content { artifact_id }) => {
                self.artifacts
                    .iter()
                    .any(|artifact| artifact.id == *artifact_id && artifact.kind == "image")
            }
            ApiCommand::Artifact(ArtifactCommand::RunInTerminal { artifact_id, .. }) => {
                self.script_failed(artifact_id, &error.message);
                true
            }
            // why: the session has already ended, which is what was asked for.
            ApiCommand::Run(RunCommand::DeleteTerminal { .. }) => error.status == Some(404),
            ApiCommand::Settings(SettingsCommand::ReportError { .. }) => {
                self.error_report_failed(error);
                true
            }
            ApiCommand::Chat(ChatCommand::RespondPermission { id, .. }) => {
                let Some(request) = self.features.cards.rule_answers.remove(id) else {
                    return false;
                };
                // why: every window hears about the same request, and another one answered it.
                if error.status == Some(404) {
                    return true;
                }
                upsert_by_id(&mut self.pending_permissions, request, |request| {
                    &request.id
                });
                self.set_error_toast_no_autofix(format!(
                    "Couldn't use your saved approval: {}",
                    error.message
                ));
                true
            }
            ApiCommand::Chat(ChatCommand::CreateStandalone { .. }) => {
                self.close_chat_card_if_empty();
                let opening = self.features.chats.opening_reply.take().is_some();
                if opening {
                    self.set_error_toast_no_autofix("Could not open standalone chat");
                }
                opening
            }
            ApiCommand::Chat(
                ChatCommand::StartThreadProposal { proposal_id, .. }
                | ChatCommand::PatchThreadProposal { proposal_id, .. }
                | ChatCommand::DismissThreadProposal { proposal_id, .. },
            ) => {
                self.features.chats.starting_proposals.remove(proposal_id);
                self.features
                    .chats
                    .proposal_errors
                    .insert(proposal_id.clone(), error.message.clone());
                true
            }
            ApiCommand::Mcp(command) => self.trust_failed(command, error),
            ApiCommand::Project(ProjectCommand::Delete { .. }) => {
                self.features.shell.project_form.confirming_remove = false;
                false
            }
            ApiCommand::Task(TaskCommand::SetAutonomy { task_id, .. }) => {
                self.card_autonomy_overrides.remove(task_id);
                false
            }
            ApiCommand::Task(TaskCommand::Send { task_id, body }) => {
                self.return_thread_message(task_id, &body.content);
                false
            }
            ApiCommand::Settings(SettingsCommand::Patch { .. }) => {
                self.setup_save_failed();
                false
            }
            ApiCommand::Decision(DecisionCommand::ClearChat { .. }) => {
                self.features.chats.discussion.clearing = false;
                false
            }
            ApiCommand::Decision(DecisionCommand::Chat { decision_id, .. }) => {
                // why: the discussion stops loading and can still be written in.
                self.decision_chats.entry(decision_id.clone()).or_default();
                true
            }
            ApiCommand::Linear(LinearCommand::Assigned { .. }) => {
                self.linear_failed(error);
                true
            }
            ApiCommand::Linear(LinearCommand::TicketWaves { assignee, .. }) => {
                self.receive_ticket_wave(*assignee, Err(error.message.clone()));
                true
            }
            ApiCommand::Linear(LinearCommand::SpawnTickets { .. }) => {
                self.ticket_batch_failed(error);
                false
            }
            // why: the summary's own panel says why it is missing.
            ApiCommand::Artifact(ArtifactCommand::SummarizeChanges { .. }) => {
                self.features.cards.no_summary_model = error.code() == Some("no_model");
                true
            }
            // why: the open details say so themselves.
            ApiCommand::Linear(LinearCommand::Issue { id }) => {
                let selected = self.features.linear.selected.as_deref();
                selected
                    .and_then(|selected| self.linear_issue(selected))
                    .is_some_and(|issue| issue.identifier.eq_ignore_ascii_case(id))
            }
            ApiCommand::Linear(LinearCommand::Workspace {}) => true,
            ApiCommand::Linear(LinearCommand::StatusRefs { refs }) => {
                let now = self.now_ms;
                self.features.linear.statuses.apply_failure(refs, now);
                true
            }
            ApiCommand::Slack(SlackCommand::Channels {}) => true,
            ApiCommand::Slack(SlackCommand::Threads {}) => {
                self.features.slack.list_error = Some(error.message.clone());
                true
            }
            ApiCommand::Slack(SlackCommand::Messages { id } | SlackCommand::Refresh { id }) => {
                if error.status == Some(404) {
                    self.forget_slack_thread(id);
                } else {
                    self.slack_failed(id, error);
                }
                true
            }
            ApiCommand::Slack(SlackCommand::Reply { id, .. }) => {
                let errors = &mut self.features.slack.send_errors;
                errors.insert(id.clone(), error.message.clone());
                true
            }
            ApiCommand::Slack(SlackCommand::Watch { .. }) => {
                self.features.slack.watch_error = Some(error.message.clone());
                true
            }
            ApiCommand::Slack(SlackCommand::Unwatch { .. }) => {
                self.features.slack.stop_error = Some(error.message.clone());
                true
            }
            _ => false,
        }
    }
}
