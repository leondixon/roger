use crate::features::cards::{ExplainerStatus, ReplyProgress};
use crate::logic::review::review_card::{has_pending_merge_push_error, is_task_closed_or_merging};
use crate::logic::threads::assignments::is_auto_fix_task;
use crate::logic::threads::thread_blocking::is_thread_blocked;
use crate::logic::threads::thread_context::first_echo_line;
use crate::AppState;
use roger_core::{ToastVariant, UiAction};
use roger_protocol::*;

const MAX_LIVE_TOOL_CALLS: usize = 128;

/// why: a ready-to-ship thread's activity is a message for the user, so a finished turn keeps it.
fn finish_turn(task: &mut OrchTask) {
    if task.status != OrchTaskStatus::ReadyToShip {
        task.current_activity = None;
    }
}

fn replace_if_set(target: &mut String, value: String) {
    if !value.is_empty() {
        *target = value;
    }
}

impl AppState {
    pub fn apply_server_event(&mut self, event: ServerEvent) {
        self.record_for_loads(&event);
        let fast_progress = matches!(
            &event,
            ServerEvent::OrchestratorEvent(
                OrchEvent::TaskProgress { .. } | OrchEvent::TaskBaseSynced { .. }
            )
        );
        match event {
            ServerEvent::OrchestratorEvent(event) => self.apply_orch_event(event),
            ServerEvent::ChatUpdated(chat) => self.receive_chat(chat),
            ServerEvent::ChatUserMessage(message) => {
                let target = StreamTarget::Orchestrator {
                    chat_id: message.chat_id.clone(),
                };
                if !message.content.is_empty() && !self.features.chats.is_local(&target) {
                    self.dispatched_messages.push(message.content.clone());
                }
                self.receive_message(message);
            }
            ServerEvent::ChatStreamSnapshot(snapshot) => self.receive_stream_snapshot(snapshot),
            ServerEvent::ChatDelta { chat_id, text } => {
                if let Some(reply) = self.socket_reply(chat_id) {
                    reply.text.push_str(&text);
                }
            }
            ServerEvent::ChatThought { chat_id, text } => {
                if let Some(reply) = self.socket_reply(chat_id) {
                    reply.thoughts.push(text);
                }
            }
            ServerEvent::ChatToolCall { chat_id, tool_call } => {
                self.add_socket_tool_call(chat_id, tool_call);
            }
            ServerEvent::ChatPlan { chat_id, entries } => {
                if let Some(reply) = self.socket_reply(chat_id) {
                    reply.plan = entries;
                }
            }
            ServerEvent::ChatUsage { chat_id, usage } => {
                if let Some(chat) = self.chat.as_mut().filter(|chat| chat.id == chat_id) {
                    chat.context_usage = Some(usage.clone());
                }
                if let Some(reply) = self.socket_reply(chat_id) {
                    reply.usage = Some(usage);
                }
            }
            ServerEvent::ChatDone { chat_id, message } => {
                self.finish_socket_reply(chat_id, message);
            }
            ServerEvent::ChatError { chat_id, error } => {
                let target = StreamTarget::Orchestrator {
                    chat_id: chat_id.clone(),
                };
                if !self.features.chats.is_local(&target) {
                    self.finish_socket_reply(chat_id, None);
                    if !error.is_empty() {
                        self.set_error_toast_no_autofix(error);
                    }
                }
            }
            ServerEvent::PermissionRequested(request) => self.receive_permission(request, None),
            ServerEvent::PermissionResolved { id, .. } => self.remove_permission(&id),
            ServerEvent::ApprovalRequested(approval) => self.receive_approval(approval, None),
            ServerEvent::ApprovalResolved(approval) => self.remove_approval(&approval.id),
            ServerEvent::SettingsUpdated(settings) => self.apply_app_settings(settings),
            ServerEvent::SystemComputeUpdated(compute) => self.apply_compute_snapshot(compute),
            ServerEvent::WorkersUpdated(workers) => {
                self.workers = workers;
                self.sync_worker_alert();
            }
            ServerEvent::DevicesUpdated(devices) => self.devices = devices,
            ServerEvent::HubTransferUpdated(status) => self.apply_transfer_status(status),
            ServerEvent::HubInfoUpdated(info) => self.apply_hub_info(info, true),
            ServerEvent::HubWorkersUpdated(roster) => self.apply_hub_workers(roster),
            ServerEvent::HubUpdateChanged(status) => self.features.settings.hub.update = Some(status),
            ServerEvent::RepoIndexUpdated(index) => self.receive_repo_index(index),
            ServerEvent::SlackThreadUpdated(thread) => self.receive_slack_thread(thread),
            ServerEvent::BrowserScreenshot(screenshot) => self.receive_screenshot(screenshot),
            ServerEvent::SkillsUpdated { skills, .. } => self.features.chats.skills = skills,
            ServerEvent::ClaudeUsageUpdated(usage) => {
                self.features.settings.claude_usage = Some(usage);
            }
            ServerEvent::ProviderLimitsUpdated(limits) => {
                self.features.settings.provider_limits = Some(limits);
            }
            ServerEvent::TerminalOutput { id, data_b64 } => {
                self.receive_terminal_output(&id, &data_b64);
            }
            ServerEvent::TerminalExit { id, exit_code } => self.terminal_exited(&id, exit_code),
            // why: only per-chat worktrees have these, and Roger's threads load their own diff.
            ServerEvent::ChatDiff { .. } => {}
            ServerEvent::Unknown { event_type, .. } => {
                tracing::warn!(%event_type, "ignoring an unknown event from the backend");
            }
        }
        if fast_progress {
            return;
        }
        self.reconcile_card_inputs();
        self.close_offscreen_script();
        self.sync_impact();
        self.sync_orbit_state();
        self.bump_rev();
    }

    pub fn apply_orch_event(&mut self, event: OrchEvent) {
        match event {
            OrchEvent::TaskCreated { task } => {
                self.show_activity_of(&task);
                self.unacknowledge_task(&task.id);
                if is_auto_fix_task(&task) {
                    let title = task.title.strip_prefix("Fix:").unwrap_or(&task.title);
                    self.push_toast(
                        format!("Fixing: {}", title.trim()),
                        ToastVariant::Info,
                        false,
                        Some(crate::features::shell::ToastAction {
                            label: "Open".to_string(),
                            action: Box::new(UiAction::OpenThreadCard(task.id.clone())),
                        }),
                    );
                } else if task.parent_task_id.is_none()
                    && !self.features.shell.loads.is_replaying()
                {
                    let verb = if is_thread_blocked(&task) {
                        "On hold"
                    } else {
                        "Started thread"
                    };
                    self.features.composer.echo = Some(format!("{verb}: {}", task.title));
                    if std::mem::take(&mut self.features.shell.new_thread_sent) {
                        self.push_toast(
                            format!("{verb}: {}", task.title),
                            ToastVariant::Info,
                            false,
                            Some(crate::features::shell::ToastAction {
                                label: "Open".to_string(),
                                action: Box::new(UiAction::OpenThreadCard(task.id.clone())),
                            }),
                        );
                    }
                }
                if self.selected_task_id.is_none() {
                    self.selected_task_id = Some(task.id.clone());
                }
                self.receive_task_placed(task, true);
            }
            OrchEvent::TaskUpdated { task } => {
                let changed_content = self.task_by_id(&task.id).is_some_and(|prev| {
                    prev.status != task.status
                        || prev.latest_summary != task.latest_summary
                        || (!task.updated_at.is_empty() && prev.updated_at != task.updated_at)
                });
                let revived_after_autofix = self.task_by_id(&task.id).is_some_and(|prev| {
                    prev.status == OrchTaskStatus::Failed
                        && prev.autofix_link.is_some()
                        && task.status == OrchTaskStatus::Running
                        && task.autofix_link.is_none()
                });
                let task_id = task.id.clone();
                self.show_activity_of(&task);
                if is_task_closed_or_merging(&task) {
                    self.acknowledge_task(&task.id);
                } else if matches!(
                    task.status,
                    OrchTaskStatus::Running | OrchTaskStatus::Testing | OrchTaskStatus::ReadyToShip
                ) || has_pending_merge_push_error(&task)
                {
                    self.unacknowledge_task(&task.id);
                }
                if !task.status.is_live() {
                    self.forget_live_turn(&task.id);
                }
                self.receive_task(task);
                if revived_after_autofix {
                    self.push_toast(
                        format!(
                            "Resumed {} after auto-fix merged",
                            self.format_source_thread_ref(&task_id)
                        ),
                        ToastVariant::Info,
                        false,
                        Some(crate::features::shell::ToastAction {
                            label: "Open".to_string(),
                            action: Box::new(UiAction::OpenThreadCard(task_id.clone())),
                        }),
                    );
                }
                if changed_content {
                    self.mark_catch_up_updated(&task_id);
                }
                self.notice_restart_resume();
            }
            OrchEvent::TaskProgress {
                task_id,
                activity,
                tool_call,
                delta_preview,
            } => {
                let inspector = &mut self.features.inspector;
                if let Some(call) = tool_call {
                    let calls = inspector.tool_calls.entry(task_id.clone()).or_default();
                    roger_protocol::upsert_tool_call_record(calls, call);
                    if calls.len() > MAX_LIVE_TOOL_CALLS {
                        let excess = calls.len() - MAX_LIVE_TOOL_CALLS;
                        calls.drain(..excess);
                    }
                }
                if let Some(preview) = &delta_preview {
                    inspector.previews.insert(task_id.clone(), preview.clone());
                }
                let text = if activity.is_empty() {
                    delta_preview.unwrap_or_default()
                } else {
                    activity
                };
                if self.now_ms > 0 {
                    self.live_activity_at.insert(task_id.clone(), self.now_ms);
                }
                if !text.is_empty() {
                    self.set_live_activity(task_id, text);
                }
                self.bump_rev();
                return;
            }
            OrchEvent::TaskTurnFinished {
                task_id,
                title,
                summary,
                assistant_message,
            } => {
                self.live_activity.remove(&task_id);
                self.live_activity_at.remove(&task_id);
                if !assistant_message.is_empty() {
                    let previews = &mut self.features.inspector.previews;
                    previews.insert(task_id.clone(), assistant_message);
                }
                self.edit_task(&task_id, |task| {
                    replace_if_set(&mut task.title, title);
                    replace_if_set(&mut task.latest_summary, summary);
                    finish_turn(task);
                });
                self.mark_catch_up_updated(&task_id);
                self.reload_shown_thread(&task_id);
            }
            OrchEvent::TaskCompleted {
                task_id,
                title,
                summary,
                artifacts,
            } => {
                for artifact in artifacts {
                    self.receive_artifact(artifact);
                }
                let merging = self
                    .task_by_id(&task_id)
                    .is_some_and(|task| task.merge_queued || task.merge_in_progress);
                if !merging {
                    self.unacknowledge_task(&task_id);
                }
                self.forget_live_turn(&task_id);
                // why: the status is left alone. The backend says separately whether the thread
                // is done, ready to ship or waiting for the user.
                self.edit_task(&task_id, |task| {
                    replace_if_set(&mut task.title, title);
                    replace_if_set(&mut task.latest_summary, summary);
                    finish_turn(task);
                });
                self.mark_catch_up_updated(&task_id);
                self.reload_shown_thread(&task_id);
            }
            OrchEvent::TaskFailed {
                task_id,
                title,
                error,
            } => {
                self.forget_live_turn(&task_id);
                let now_ms = self.now_ms;
                self.edit_task(&task_id, |task| {
                    task.status = OrchTaskStatus::Failed;
                    task.current_activity = None;
                    replace_if_set(&mut task.title, title.clone());
                    if !error.is_empty() {
                        task.error = Some(error.clone());
                    }
                    if now_ms > 0 {
                        task.updated_at = crate::clock::iso(now_ms);
                    }
                });
                if !error.is_empty() {
                    let name = if title.is_empty() { "Task" } else { &title };
                    self.set_error_toast_no_autofix(format!("{name}: {error}"));
                }
                self.reload_shown_thread(&task_id);
            }
            OrchEvent::TaskCancelled { task_id, title } => {
                self.forget_live_turn(&task_id);
                self.features.inspector.runs.remove(&task_id);
                self.edit_task(&task_id, |task| {
                    task.status = OrchTaskStatus::Cancelled;
                    task.current_activity = None;
                    replace_if_set(&mut task.title, title);
                });
            }
            OrchEvent::TaskDeleted { task_id, .. } => self.remove_task(&task_id),
            OrchEvent::DecisionRequested {
                decision,
                artifacts,
                ..
            } => {
                let task_id = decision.task_id.clone();
                self.carry_plan_draft(&decision);
                let picks_version = decision.is_version_choice();
                if decision.kind != "results" && !picks_version {
                    self.supersede_results(&task_id, &decision.id);
                }
                self.receive_decision(decision);
                for artifact in artifacts {
                    self.receive_artifact(artifact);
                }
                if !picks_version {
                    self.edit_task(&task_id, |task| {
                        task.status = OrchTaskStatus::NeedsDecision;
                        task.current_activity = None;
                    });
                }
                self.mark_catch_up_updated(&task_id);
            }
            OrchEvent::DecisionUpdated { decision, .. } => {
                let task_id = decision.task_id.clone();
                self.receive_decision(decision);
                self.mark_catch_up_updated(&task_id);
            }
            OrchEvent::DecisionResolved { decision, .. } => {
                let task_id = decision.task_id.clone();
                self.stop_plan_side_chats(&decision.id);
                let explainers = &mut self.features.cards.explainers_by_decision;
                if explainers
                    .get(&decision.id)
                    .is_some_and(ExplainerStatus::is_running)
                {
                    explainers.remove(&decision.id);
                }
                self.receive_decision(decision);
                self.fold_catch_up(&task_id);
            }
            OrchEvent::ArtifactPublished {
                artifact, by_roger, ..
            } => {
                let task_id = artifact.task_id.clone();
                self.explainer_arrived(&artifact);
                if by_roger {
                    self.attach_artifact_to_reply(&artifact.id);
                }
                let id = artifact.id.clone();
                self.receive_artifact(artifact);
                self.document_changed(&id);
                self.mark_catch_up_updated(&task_id);
            }
            OrchEvent::ArtifactUpdated {
                artifact, by_roger, ..
            } => {
                let task_id = artifact.task_id.clone();
                self.features.artifacts.contents.remove(&artifact.id);
                self.explainer_arrived(&artifact);
                if by_roger {
                    self.attach_artifact_to_reply(&artifact.id);
                }
                self.receive_artifact(artifact);
                self.mark_catch_up_updated(&task_id);
            }
            OrchEvent::PermissionRequested {
                task_id,
                permission,
                ..
            } => self.receive_permission(permission, Some(task_id)),
            OrchEvent::PermissionResolved { permission_id, .. } => {
                self.remove_permission(&permission_id);
            }
            OrchEvent::ApprovalRequested {
                task_id, approval, ..
            } => self.receive_approval(approval, Some(task_id)),
            OrchEvent::ApprovalResolved { approval, .. } => self.remove_approval(&approval.id),
            OrchEvent::TaskMergeCompleted {
                task_id,
                title,
                merge,
            } => {
                let push_error = merge
                    .push_error
                    .as_deref()
                    .map(|error| error.trim().to_string())
                    .filter(|error| !error.is_empty());
                if push_error.is_some() {
                    self.unacknowledge_task(&task_id);
                } else {
                    self.acknowledge_task(&task_id);
                }
                self.forget_live_turn(&task_id);
                let now = self.now_iso();
                let failed_push = push_error.is_some();
                self.edit_task(&task_id, |task| {
                    task.status = OrchTaskStatus::Completed;
                    task.merge_queued = false;
                    task.merge_queued_strategy = None;
                    task.merge_in_progress = false;
                    task.merge_blocker = None;
                    task.conflict_resolution = None;
                    task.merged_at.get_or_insert_with(|| now.clone());
                    task.acknowledged_at = if failed_push {
                        None
                    } else {
                        task.acknowledged_at.take().or(Some(now))
                    };
                    task.merge_push_error = push_error;
                    task.current_activity = None;
                    task.error = None;
                });
                self.review_merge_reported(&task_id, &title, merge);
            }
            OrchEvent::TaskMergeBlocked {
                task_id,
                title,
                error,
                blocker,
            } => {
                self.unacknowledge_task(&task_id);
                self.block_merge(&task_id, blocker.clone());
                let label = if title.is_empty() { &task_id } else { &title };
                self.say_merge_blocked(&task_id, label, &error, blocker.as_ref());
            }
            OrchEvent::StandaloneChatUpdated { side_chat } => {
                self.upsert_standalone_chat(*side_chat);
            }
            OrchEvent::ThreadProposalUpdated { proposal } => {
                self.upsert_thread_proposal(*proposal);
            }
            OrchEvent::PlanReplyUpdated { reply } => {
                let task_id = reply.task_id.clone();
                self.upsert_plan_reply(reply);
                self.mark_catch_up_updated(&task_id);
            }
            OrchEvent::PlanReplyProgress {
                reply_id,
                activity,
                preview,
                ..
            } => {
                let cards = &mut self.features.cards;
                let known = cards.plan_replies.iter().find(|reply| reply.id == reply_id);
                // why: a delayed update can arrive after the reply has ended.
                if known.is_none_or(|reply| reply.working) {
                    cards
                        .plan_reply_progress
                        .insert(reply_id, ReplyProgress { activity, preview });
                }
            }
            OrchEvent::PlanSideChatUpdated { side_chat } => {
                let task_id = side_chat.task_id.clone();
                self.upsert_plan_side_chat(side_chat);
                self.mark_catch_up_updated(&task_id);
            }
            OrchEvent::PlanSideChatProgress {
                chat_id,
                activity,
                preview,
                ..
            } => {
                let known = self
                    .features
                    .chats
                    .plan_side_chats
                    .iter()
                    .find(|chat| chat.id == chat_id);
                if known.is_none_or(|chat| chat.working) {
                    self.features
                        .cards
                        .plan_side_chat_progress
                        .insert(chat_id, ReplyProgress { activity, preview });
                }
            }
            OrchEvent::ArtifactSideChatUpdated { side_chat } => {
                self.upsert_artifact_side_chat(side_chat);
            }
            OrchEvent::PlanExplainerStatus {
                task_id,
                decision_id,
                scope,
                status,
                reason,
                artifact_id,
            } => {
                let status = ExplainerStatus {
                    status,
                    reason,
                    artifact_id,
                };
                let cards = &mut self.features.cards;
                if scope == "review" {
                    cards.explainers_by_task.insert(task_id, status);
                } else {
                    cards.explainers_by_decision.insert(decision_id, status);
                }
            }
            OrchEvent::McpSetupUpdated { update } => match update.setup {
                Some(setup) => self.receive_mcp_setup(setup),
                None => self.forget_mcp_setup(&update.setup_id),
            },
            OrchEvent::WorkerPairCardUpdated { update } => match update.card {
                Some(card) => self.receive_worker_pair_card(*card),
                None => self.forget_worker_pair_card(&update.card_id),
            },
            OrchEvent::WorkspaceRepoCardUpdated { update } => match update.card {
                Some(card) => self.receive_workspace_repo_card(*card),
                None => self.forget_workspace_repo_card(&update.card_id),
            },
            OrchEvent::TerminalCardUpdated { update } => match update.card {
                Some(card) => self.receive_terminal_card(*card),
                None => self.forget_terminal_card(&update.card_id),
            },
            OrchEvent::VaultCardUpdated { update } => match update.card {
                Some(card) if card.status == VaultCardStatus::Pending => {
                    self.receive_vault_card(*card);
                }
                _ => self.forget_vault_card(&update.card_id),
            },
            OrchEvent::TaskTestRunUpdated { task_id, run } => self.receive_run(task_id, run),
            OrchEvent::WakeupStatus { text } => {
                if let (true, Some(line)) = (
                    self.features.composer.turns.is_empty(),
                    first_echo_line(&text),
                ) {
                    self.features.composer.echo = Some(line.clone());
                    self.set_info_toast(line);
                }
            }
            OrchEvent::ProjectOriginStatus {
                project_id,
                origin_url,
                hub,
                workers,
            } => {
                self.project_origin_statuses.insert(
                    project_id.clone(),
                    ProjectOriginStatus {
                        project_id,
                        origin_url,
                        hub,
                        workers,
                    },
                );
            }
            OrchEvent::RepoCheckoutUpdated {
                repo_id,
                node_id,
                state,
            } => {
                self.features
                    .composer
                    .repo_checkouts
                    .insert((repo_id, node_id), state);
            }
            OrchEvent::RoutingCorrected {
                feedback,
                task,
                switched: _,
            } => {
                self.receive_task(*task);
                let list = &mut self.features.settings.routing_feedback;
                list.retain(|item| item.id != feedback.id);
                list.insert(0, *feedback);
            }
            OrchEvent::ModelChanged { task_id, change } => {
                self.record_model_change(task_id, change);
            }
            OrchEvent::TaskSteps { task_id, steps } => {
                self.edit_task(&task_id, |task| task.steps = steps);
            }
            OrchEvent::TaskBaseSynced {
                task_id,
                base_branch,
                status,
                ..
            } => {
                let text = match status {
                    BaseSyncStatus::FastForwarded | BaseSyncStatus::Merged => {
                        format!("Synced latest {base_branch}")
                    }
                    BaseSyncStatus::ConflictPrompted => {
                        format!("Resolving conflicts with {base_branch}")
                    }
                    BaseSyncStatus::DirtyDeferred => {
                        format!("Waiting to merge {base_branch}")
                    }
                };
                self.set_live_activity(task_id, text);
                self.bump_rev();
                return;
            }
            OrchEvent::Unknown => {
                tracing::warn!("ignoring an unknown orchestrator event from the backend");
            }
        }
        self.clamp_deck_selection();
        self.reconcile_card_inputs();
        self.sync_orbit_state();
        self.bump_rev();
    }

    pub(crate) fn receive_task(&mut self, task: OrchTask) {
        self.receive_task_placed(task, false);
    }

    fn receive_task_placed(&mut self, task: OrchTask, prepend: bool) {
        self.close_stale_paused_card(&task);
        let home = task_home(&task);
        self.note_orbit_change(&task, home);
        if self.connection.is_demo() {
            if prepend {
                upsert_first(&mut self.tasks, task);
            } else {
                upsert_by_id(&mut self.tasks, task, |task| &task.id);
            }
            return;
        }
        if !prepend {
            let target = match home {
                TaskHome::Active => &mut self.tasks,
                TaskHome::Finished => &mut self.history_tasks,
                TaskHome::Ended => &mut self.failed_tasks,
            };
            if let Some(existing) = target.iter_mut().find(|known| known.id == task.id) {
                *existing = task;
                return;
            }
        }
        for (list, place) in [
            (&mut self.tasks, TaskHome::Active),
            (&mut self.history_tasks, TaskHome::Finished),
            (&mut self.failed_tasks, TaskHome::Ended),
        ] {
            if place != home {
                list.retain(|known| known.id != task.id);
            }
        }
        match home {
            TaskHome::Active if prepend => upsert_first(&mut self.tasks, task),
            TaskHome::Active => upsert_by_id(&mut self.tasks, task, |task| &task.id),
            TaskHome::Finished => upsert_first(&mut self.history_tasks, task),
            TaskHome::Ended => upsert_first(&mut self.failed_tasks, task),
        }
        self.history_count = self.history_tasks.len();
        self.failed_count = self.failed_tasks.len();
    }

    pub(crate) fn edit_task(&mut self, task_id: &str, edit: impl FnOnce(&mut OrchTask)) {
        if let Some(mut task) = self.task_by_id(task_id).cloned() {
            edit(&mut task);
            self.receive_task(task);
        }
    }

    pub(crate) fn remove_task(&mut self, task_id: &str) {
        for list in [
            &mut self.tasks,
            &mut self.history_tasks,
            &mut self.failed_tasks,
        ] {
            list.retain(|task| task.id != task_id);
        }
        self.history_count = self.history_tasks.len();
        self.failed_count = self.failed_tasks.len();
        self.decisions
            .retain(|decision| decision.task_id != task_id);
        self.artifacts
            .retain(|artifact| artifact.task_id != task_id);
        self.pending_permissions
            .retain(|request| request.chat_id != task_id);
        self.remove_catch_up_for_task(task_id);
        self.forget_live_turn(task_id);
        self.task_diffs.remove(task_id);
        self.task_messages.remove(task_id);
        self.model_changes.remove(task_id);
        self.task_notes.remove(task_id);
        self.card_autonomy_overrides.remove(task_id);
        let features = &mut self.features;
        features.cards.explainers_by_task.remove(task_id);
        features.inspector.runs.remove(task_id);
        features.guide.guides.remove(task_id);
        let file = features.inspector.open_file.as_ref();
        if file.is_some_and(|file| file.task_id.as_deref() == Some(task_id)) {
            features.inspector.open_file = None;
        }
        if self.inspector_task_id.as_deref() == Some(task_id) {
            self.inspector_task_id = None;
        }
        if self.blocked_card_task_id.as_deref() == Some(task_id) {
            self.blocked_card_task_id = None;
        }
        if self.thread_card_task_id.as_deref() == Some(task_id) {
            self.thread_card_task_id = None;
        }
        if self.paused_card_task_id.as_deref() == Some(task_id) {
            self.paused_card_task_id = None;
        }
        if self.selected_task_id.as_deref() == Some(task_id) {
            self.selected_task_id = self
                .selected_deck_card()
                .map(|card| card.task_id)
                .or_else(|| self.tasks.first().map(|task| task.id.clone()));
        }
    }

    pub(crate) fn receive_decision(&mut self, decision: OrchDecision) {
        self.ensure_default_option(&decision);
        upsert_by_id(&mut self.decisions, decision, |decision| &decision.id);
    }

    pub(crate) fn receive_artifact(&mut self, artifact: OrchArtifact) {
        upsert_by_id(&mut self.artifacts, artifact, |artifact| &artifact.id);
    }

    pub(crate) fn receive_chat(&mut self, chat: Chat) {
        if chat.is_orchestrator || self.chat.as_ref().is_none_or(|known| known.id == chat.id) {
            self.chat = Some(chat);
        }
    }

    pub(crate) fn receive_repo_index(&mut self, index: ProjectRepoIndex) {
        upsert_by_id(&mut self.repo_indexes, index, |index| &index.project_id);
    }

    pub(crate) fn block_merge(&mut self, task_id: &str, blocker: Option<MergeBlockerInfo>) {
        self.edit_task(task_id, |task| {
            if task.status == OrchTaskStatus::Shipping {
                task.status = OrchTaskStatus::ReadyToShip;
            }
            task.merge_queued = false;
            task.merge_queued_strategy = None;
            task.merge_in_progress = false;
            task.merge_blocker = blocker;
            task.conflict_resolution = None;
            finish_turn(task);
        });
    }

    fn set_live_activity(&mut self, task_id: String, text: String) {
        if let Some(task) = self.tasks.iter_mut().find(|t| t.id == task_id) {
            task.current_activity = Some(text.clone());
        } else if let Some(task) = self.history_tasks.iter_mut().find(|t| t.id == task_id) {
            task.current_activity = Some(text.clone());
        } else if let Some(task) = self.failed_tasks.iter_mut().find(|t| t.id == task_id) {
            task.current_activity = Some(text.clone());
        }
        self.live_activity.insert(task_id, text);
    }

    fn show_activity_of(&mut self, task: &OrchTask) {
        if !task.status.is_live() {
            self.live_activity_at.remove(&task.id);
        } else if self.now_ms > 0 {
            self.live_activity_at
                .entry(task.id.clone())
                .or_insert(self.now_ms);
        }
        match task.current_activity.as_deref() {
            Some("") => {
                self.live_activity.remove(&task.id);
            }
            Some(activity) => {
                self.live_activity
                    .insert(task.id.clone(), activity.to_string());
            }
            None if !task.status.is_active() => {
                self.live_activity.remove(&task.id);
            }
            None => {}
        }
    }

    fn reload_shown_thread(&mut self, task_id: &str) {
        if self.inspector_task_id.as_deref() == Some(task_id) || self.steps_shown(task_id) {
            self.reload_task(task_id);
        }
    }

    fn explainer_arrived(&mut self, artifact: &OrchArtifact) {
        if artifact.kind != "video" {
            return;
        }
        let ready = ExplainerStatus {
            status: "ready".to_string(),
            reason: None,
            artifact_id: Some(artifact.id.clone()),
        };
        let cards = &mut self.features.cards;
        match (artifact.metadata["ref"].as_str(), &artifact.decision_id) {
            (Some("plan-explainer"), Some(decision_id)) => {
                cards
                    .explainers_by_decision
                    .insert(decision_id.clone(), ready);
            }
            (Some("research-explainer"), _) => {
                cards
                    .explainers_by_task
                    .insert(artifact.task_id.clone(), ready);
            }
            _ => {}
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TaskHome {
    Active,
    Finished,
    Ended,
}

pub(crate) fn task_home(task: &OrchTask) -> TaskHome {
    match task.status {
        OrchTaskStatus::Failed | OrchTaskStatus::Cancelled => TaskHome::Ended,
        // why: a merge that was not pushed still needs the user, so it stays on screen.
        OrchTaskStatus::Completed
            if (task.merged_at.is_some() && !has_pending_merge_push_error(task))
                || task.acknowledged_at.is_some() =>
        {
            TaskHome::Finished
        }
        _ => TaskHome::Active,
    }
}

fn upsert_first(tasks: &mut Vec<OrchTask>, task: OrchTask) {
    match tasks.iter().position(|known| known.id == task.id) {
        Some(index) => tasks[index] = task,
        None => tasks.insert(0, task),
    }
}

pub(crate) fn upsert_by_id<T>(list: &mut Vec<T>, item: T, id: impl Fn(&T) -> &String) {
    match list.iter().position(|known| id(known) == id(&item)) {
        Some(index) => list[index] = item,
        None => list.push(item),
    }
}
