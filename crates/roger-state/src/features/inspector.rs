use crate::{AppState, BackendEffect, UiAction};
use roger_core::{ArtifactsAction, InspectorAction, InspectorTab};
use roger_protocol::{
    ClientWsMessage, MergeStrategy, MergeTaskBody,
    OrchQueuedMessage, OrchTask, ReviewCommand, RunCommand, TaskCommand, TaskFileResponse,
    TaskRunTargetsResponse, TaskTestRun, ToolCallRecord, UpdateQueuedMessageBody,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const QUEUED_EDIT_FIELD: &str = "queued-edit";

pub fn queued_edit_draft(message_id: &str) -> String {
    format!("queued-edit:{message_id}")
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepFocus {
    pub task_id: String,
    pub message_id: String,
    pub scroll_pending: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OpenFile {
    pub task_id: Option<String>,
    #[serde(default)]
    pub chat_id: Option<String>,
    pub path: String,
    pub line: Option<u32>,
    pub line_end: Option<u32>,
    pub file: Option<TaskFileResponse>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InspectorState {
    pub tool_calls: HashMap<String, Vec<ToolCallRecord>>,
    pub previews: HashMap<String, String>,
    pub modified_files: HashMap<String, Vec<String>>,
    pub run_targets: HashMap<String, TaskRunTargetsResponse>,
    pub runs: HashMap<String, TaskTestRun>,
    pub open_file: Option<OpenFile>,
    pub drafts: HashMap<String, String>,
    pub loop_output_open: bool,
    pub steps_open: Option<String>,
    pub step_lists_expanded: HashSet<String>,
    pub step_focus: Option<StepFocus>,
    pub queued_edit: Option<String>,
}

impl AppState {
    pub(crate) fn apply_inspector(&mut self, action: InspectorAction) -> Option<BackendEffect> {
        match action {
            InspectorAction::Reload(task_id) => {
                self.reload_task(&task_id);
                None
            }
            InspectorAction::OpenFile {
                task_id,
                chat_id,
                path,
                line,
                line_end,
            } => self.open_linked_file(task_id, chat_id, path, line, line_end),
            InspectorAction::CloseFile => {
                self.features.inspector.open_file = None;
                None
            }
            InspectorAction::LoadRun(task_id) => {
                self.enqueue(RunCommand::Targets {
                    task_id: task_id.clone(),
                });
                self.request(RunCommand::Current { task_id })
            }
            InspectorAction::TerminalInput { id, data } => {
                if self.block_if_read_only("typing in the terminal") {
                    return None;
                }
                // why: keys held until a reconnect could run in a terminal the user no longer sees.
                if !self.connection.is_connected() {
                    return None;
                }
                self.socket_effect(ClientWsMessage::TerminalInput { id, data })
            }
            InspectorAction::ResizeTerminal { id, cols, rows } => {
                if self.read_only {
                    return None;
                }
                self.socket_effect(ClientWsMessage::TerminalResize { id, cols, rows })
            }
            InspectorAction::CloseTerminal(id) => self.request(RunCommand::DeleteTerminal { id }),
            InspectorAction::SendFollowUp(task_id) => {
                let text = self.inspector_input_text.trim().to_string();
                self.send_to_thread(&task_id, text, "Follow-up")
            }
            InspectorAction::Resume(task_id) => {
                let command = TaskCommand::Resume {
                    task_id,
                    prompt: None,
                };
                if self.is_loading(command.clone()) {
                    return None;
                }
                self.request(command)
            }
            InspectorAction::StopLoop { task_id, graceful } => {
                let command = TaskCommand::StopLoop { task_id, graceful };
                if self.is_loading(command.clone()) {
                    return None;
                }
                self.request(command)
            }
            InspectorAction::ToggleLoopOutput => {
                self.features.inspector.loop_output_open ^= true;
                None
            }
            InspectorAction::ShipNow(task_id) => {
                let command = TaskCommand::Merge {
                    task_id,
                    body: Some(MergeTaskBody {
                        ship_now: Some(true),
                        ..Default::default()
                    }),
                };
                if self.is_loading(command.clone()) {
                    return None;
                }
                self.request(command)
            }
            InspectorAction::CancelMerge(task_id) => {
                let command = TaskCommand::CancelMerge { task_id };
                if self.is_loading(command.clone()) {
                    return None;
                }
                self.request(command)
            }
            InspectorAction::RetryPush(task_id) => {
                let command = TaskCommand::Merge {
                    task_id,
                    body: Some(MergeTaskBody {
                        strategy: Some(MergeStrategy::RetryPush),
                        ..Default::default()
                    }),
                };
                if self.is_loading(command.clone()) {
                    return None;
                }
                self.request(command)
            }
            InspectorAction::ToggleSteps(task_id) => {
                if self.steps_shown(&task_id) {
                    self.features.inspector.steps_open = None;
                    self.features.inspector.step_focus = None;
                    return None;
                }
                self.open_steps(task_id)
            }
            InspectorAction::OpenSteps(task_id) => {
                if self.steps_shown(&task_id) {
                    return None;
                }
                self.open_steps(task_id)
            }
            InspectorAction::OpenStep {
                task_id,
                message_id,
            } => self.open_step(task_id, message_id),
            InspectorAction::ToggleStepList(task_id) => {
                let expanded = &mut self.features.inspector.step_lists_expanded;
                if !expanded.remove(&task_id) {
                    expanded.insert(task_id);
                }
                None
            }
            InspectorAction::EditQueued {
                task_id,
                message_id,
            } => {
                let message = self.queued_message(&task_id, &message_id)?.clone();
                self.end_queued_edit();
                let draft = queued_edit_draft(&message_id);
                self.seed_attachments(&draft, &message.attachments);
                let fields = &mut self.features.shell.fields;
                fields.insert(QUEUED_EDIT_FIELD.to_string(), message.content);
                self.features.inspector.queued_edit = Some(message_id);
                Some(BackendEffect::Ui(roger_core::UiCommand::Focus {
                    id: QUEUED_EDIT_FIELD.to_string(),
                }))
            }
            InspectorAction::CancelQueuedEdit => {
                self.end_queued_edit();
                None
            }
            InspectorAction::SaveQueuedEdit(task_id) => self.save_queued_edit(task_id),
            InspectorAction::DeleteQueued {
                task_id,
                message_id,
            } => {
                let command = TaskCommand::DeleteQueued {
                    task_id,
                    message_id,
                };
                if self.is_loading(command.clone()) {
                    return None;
                }
                self.request(command)
            }
            InspectorAction::ShowArtifact(artifact_id) => self.show_artifact(artifact_id),
            InspectorAction::OpenAllArtifacts(artifact_id) => {
                self.features.artifacts.rail = true;
                self.show_artifact(artifact_id)
            }
            InspectorAction::SendQueuedNow(task_id) => {
                let command = TaskCommand::DrainQueued { task_id };
                if self.is_loading(command.clone()) {
                    return None;
                }
                self.request(command)
            }
        }
    }

    fn queued_message(&self, task_id: &str, message_id: &str) -> Option<&OrchQueuedMessage> {
        let task = self.task_by_id(task_id)?;
        task.queued_messages
            .iter()
            .find(|message| message.id == message_id)
    }

    pub(crate) fn end_queued_edit(&mut self) {
        if let Some(id) = self.features.inspector.queued_edit.take() {
            self.features
                .composer
                .extras
                .remove(&queued_edit_draft(&id));
        }
        self.features.shell.fields.remove(QUEUED_EDIT_FIELD);
    }

    fn save_queued_edit(&mut self, task_id: String) -> Option<BackendEffect> {
        let message_id = self.features.inspector.queued_edit.clone()?;
        let draft = queued_edit_draft(&message_id);
        if let Some(blocker) = self.attachments_blocker(&draft) {
            self.set_warning_toast(blocker);
            return None;
        }
        let content = self.field_text(QUEUED_EDIT_FIELD).trim().to_string();
        let attachments = self.ready_attachments(&draft);
        let message = self.queued_message(&task_id, &message_id)?;
        if content.is_empty() && attachments.is_empty() {
            return None;
        }
        let same_attachments = attachments.len() == message.attachments.len()
            && attachments
                .iter()
                .zip(&message.attachments)
                .all(|(a, b)| a.id == b.id);
        if content == message.content.trim() && same_attachments {
            self.end_queued_edit();
            return None;
        }
        let command = TaskCommand::UpdateQueued {
            task_id,
            message_id,
            body: UpdateQueuedMessageBody {
                content,
                attachments: Some(attachments),
            },
        };
        if self.is_loading(command.clone()) {
            return None;
        }
        self.request(command)
    }

    fn socket_effect(&self, message: ClientWsMessage) -> Option<BackendEffect> {
        self.connection
            .is_live()
            .then_some(BackendEffect::Socket(message))
    }

    fn show_artifact(&mut self, artifact_id: String) -> Option<BackendEffect> {
        let found = self.artifacts.iter().find(|a| a.id == artifact_id);
        let (task_id, kind) = found.map(|a| (a.task_id.clone(), a.kind.clone()))?;
        let tab = match kind.as_str() {
            "diff" => InspectorTab::Diff,
            "review_guide" => InspectorTab::ReviewGuide,
            _ => InspectorTab::Artifacts,
        };
        self.features.inspector.open_file = None;
        if tab == InspectorTab::Artifacts {
            self.features.artifacts.open = Some(artifact_id.clone());
        }
        let shown = self.inspector_task_id.as_deref() == Some(&task_id);
        let navigate = if shown {
            UiAction::SelectInspectorTab(tab)
        } else {
            UiAction::OpenInspector { task_id, tab }
        };
        let effect = self.apply_action_inner(navigate);
        self.pending_effects.extend(effect);
        if tab != InspectorTab::Artifacts {
            return None;
        }
        self.apply_artifacts(ArtifactsAction::Open(artifact_id))
    }

    /// why: diff and guide are only read while they are on screen.
    pub(crate) fn reload_task(&mut self, task_id: &str) {
        let task_id = task_id.to_string();
        self.enqueue(TaskCommand::Detail {
            task_id: task_id.clone(),
        });
        if self.inspector_task_id.as_deref() == Some(&task_id) {
            self.load_inspector_tab(task_id);
        }
    }

    pub fn steps_shown(&self, task_id: &str) -> bool {
        self.features.inspector.steps_open.as_deref() == Some(task_id)
    }

    fn open_steps(&mut self, task_id: String) -> Option<BackendEffect> {
        self.features.inspector.steps_open = Some(task_id.clone());
        self.request(TaskCommand::Detail { task_id })
    }

    pub fn step_list_expanded(&self, task_id: &str) -> bool {
        self.features
            .inspector
            .step_lists_expanded
            .contains(task_id)
    }

    pub fn focused_step_message(&self, task_id: &str) -> Option<&str> {
        self.features
            .inspector
            .step_focus
            .as_ref()
            .filter(|focus| focus.task_id == task_id)
            .map(|focus| focus.message_id.as_str())
    }

    fn open_step(&mut self, task_id: String, message_id: Option<String>) -> Option<BackendEffect> {
        let loaded = self.task_messages.contains_key(&task_id);
        self.features.inspector.step_focus = message_id.clone().map(|message_id| StepFocus {
            task_id: task_id.clone(),
            message_id,
            scroll_pending: !loaded,
        });
        if let Some(message_id) = message_id.filter(|_| loaded) {
            self.pending_effects
                .push(BackendEffect::Ui(roger_core::UiCommand::ScrollIntoView {
                    id: format!("card-message-{message_id}"),
                }));
        }
        if self.steps_shown(&task_id) {
            return None;
        }
        self.open_steps(task_id)
    }

    pub(crate) fn reveal_pending_step(&mut self, task_id: &str) {
        let Some(focus) = self.features.inspector.step_focus.as_mut() else {
            return;
        };
        if focus.task_id != task_id || !focus.scroll_pending {
            return;
        }
        focus.scroll_pending = false;
        let id = format!("card-message-{}", focus.message_id);
        self.pending_effects
            .push(BackendEffect::Ui(roger_core::UiCommand::ScrollIntoView { id }));
    }

    pub(crate) fn close_left_steps(&mut self) {
        let Some(open) = self.features.inspector.steps_open.clone() else {
            return;
        };
        let still_viewed = self
            .selected_deck_card()
            .is_some_and(|card| card.task_ids().any(|id| id == open));
        if !still_viewed {
            self.features.inspector.steps_open = None;
            self.features.inspector.step_focus = None;
        }
    }

    pub(crate) fn tab_for_thread(&self, task_id: &str, tab: InspectorTab) -> InspectorTab {
        let needs_repo = matches!(
            tab,
            InspectorTab::Diff | InspectorTab::Impact | InspectorTab::ReviewGuide
        );
        if needs_repo && self.task_by_id(task_id).is_some_and(OrchTask::is_repoless) {
            InspectorTab::Artifacts
        } else {
            tab
        }
    }

    pub(crate) fn load_inspector_tab(&mut self, task_id: String) {
        let repoless = self.task_by_id(&task_id).is_some_and(OrchTask::is_repoless);
        match self.inspector_tab {
            InspectorTab::Diff if !repoless => {
                self.enqueue(ReviewCommand::Diff {
                    task_id: task_id.clone(),
                });
                self.enqueue(ReviewCommand::Guide { task_id });
            }
            InspectorTab::Impact if !repoless => {
                self.enqueue(ReviewCommand::Diff { task_id });
            }
            InspectorTab::ReviewGuide if !repoless => {
                self.enqueue(ReviewCommand::Guide { task_id });
            }
            InspectorTab::Run => {
                if let Some(terminal_id) = self
                    .features
                    .inspector
                    .runs
                    .get(&task_id)
                    .map(|run| run.terminal_id.clone())
                {
                    let id = crate::features::terminal::terminal_screen_id(&terminal_id);
                    self.pending_effects
                        .push(BackendEffect::Ui(roger_core::UiCommand::Focus { id }));
                }
                self.apply_inspector(InspectorAction::LoadRun(task_id))
                    .into_iter()
                    .for_each(|effect| self.pending_effects.push(effect));
            }
            InspectorTab::Artifacts => {
                let shown = self.effective_artifact(&task_id).map(|a| a.id.clone());
                if let Some(id) = shown.filter(|id| self.features.artifacts.open.as_ref() != Some(id))
                {
                    let effect = self.apply_artifacts(ArtifactsAction::Open(id));
                    self.pending_effects.extend(effect);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn forget_live_turn(&mut self, task_id: &str) {
        self.live_activity.remove(task_id);
        let inspector = &mut self.features.inspector;
        inspector.tool_calls.remove(task_id);
        inspector.previews.remove(task_id);
    }

    pub(crate) fn receive_run(&mut self, task_id: String, run: Option<TaskTestRun>) {
        let Some(run) = run else {
            self.features.inspector.runs.remove(&task_id);
            return;
        };
        let terminal_id = run.terminal_id.clone();
        let exited = run.status != "running";
        let exit_code = run.exit_code;
        self.open_terminal(&terminal_id);
        if exited {
            if let Some(session) = self.features.terminal.sessions.get_mut(&terminal_id) {
                session.exited = true;
                session.exit_code = session.exit_code.or(exit_code);
            }
        }
        self.features.inspector.runs.insert(task_id.clone(), run);
        if self.inspector_task_id.as_deref() == Some(task_id.as_str())
            && self.inspector_tab == InspectorTab::Run
        {
            let id = crate::features::terminal::terminal_screen_id(&terminal_id);
            self.pending_effects
                .push(BackendEffect::Ui(roger_core::UiCommand::Focus { id }));
        }
    }
}
