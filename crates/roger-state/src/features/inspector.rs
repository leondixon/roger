use crate::{AppState, BackendEffect, UiAction};
use roger_core::{ArtifactsAction, InspectorAction, InspectorTab};
use roger_protocol::{
    ClientWsMessage, MergeStrategy, MergeTaskBody, OrchActivitySummary,
    OrchQueuedMessage, OrchTask, ReviewCommand, RunCommand, TaskCommand, TaskFileResponse,
    TaskRunTargetsResponse, TaskTestRun, ToolCallRecord, UpdateQueuedMessageBody,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const QUEUED_EDIT_FIELD: &str = "queued-edit";

pub fn queued_edit_draft(message_id: &str) -> String {
    format!("queued-edit:{message_id}")
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OpenFile {
    pub task_id: Option<String>,
    pub path: String,
    pub line: Option<u32>,
    pub line_end: Option<u32>,
    pub file: Option<TaskFileResponse>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InspectorState {
    pub summaries: HashMap<String, OrchActivitySummary>,
    pub tool_calls: HashMap<String, Vec<ToolCallRecord>>,
    pub previews: HashMap<String, String>,
    pub modified_files: HashMap<String, Vec<String>>,
    pub run_targets: HashMap<String, TaskRunTargetsResponse>,
    pub runs: HashMap<String, TaskTestRun>,
    pub open_file: Option<OpenFile>,
    pub drafts: HashMap<String, String>,
    pub loop_output_open: bool,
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
                path,
                line,
                line_end,
            } => self.open_linked_file(task_id, path, line, line_end),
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
            InspectorAction::RefreshActivity(task_id) => {
                self.enqueue(TaskCommand::Detail {
                    task_id: task_id.clone(),
                });
                self.request(TaskCommand::ActivitySummary {
                    task_id,
                    refresh: true,
                })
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

    /// why: summary, diff and guide are only read while they are on screen.
    pub(crate) fn reload_task(&mut self, task_id: &str) {
        let task_id = task_id.to_string();
        self.enqueue(TaskCommand::Detail {
            task_id: task_id.clone(),
        });
        if self.inspector_task_id.as_deref() == Some(&task_id) {
            self.load_inspector_tab(task_id);
        }
    }

    pub(crate) fn load_inspector_tab(&mut self, task_id: String) {
        let repoless = self.task_by_id(&task_id).is_some_and(OrchTask::is_repoless);
        match self.inspector_tab {
            InspectorTab::Activity => self.enqueue(TaskCommand::ActivitySummary {
                task_id,
                refresh: false,
            }),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ConnectionStatus;
    use roger_core::UiAction;
    use roger_protocol::{ApiCommand, Attachment};

    fn live() -> AppState {
        let mut state = AppState::demo();
        state.connection = ConnectionStatus::Connected;
        let task = &mut state.tasks[0];
        task.id = "t1".into();
        task.queued_messages = vec![OrchQueuedMessage {
            id: "q1".into(),
            content: "first".into(),
            attachments: vec![Attachment {
                id: "a1".into(),
                ..Default::default()
            }],
            ..Default::default()
        }];
        state
    }

    fn sent(state: &mut AppState, action: InspectorAction) -> Option<TaskCommand> {
        match state.apply_action(UiAction::from(action))? {
            BackendEffect::Api(command) => match *command {
                ApiCommand::Task(command) => Some(command),
                other => panic!("unexpected command {other:?}"),
            },
            other => panic!("unexpected effect {other:?}"),
        }
    }

    #[test]
    fn each_thread_button_sends_exactly_what_it_says_for_its_thread() {
        let t1 = || "t1".to_string();
        let merge = |body| TaskCommand::Merge {
            task_id: t1(),
            body: Some(body),
        };
        let cases = [
            (
                InspectorAction::Resume(t1()),
                TaskCommand::Resume {
                    task_id: t1(),
                    prompt: None,
                },
            ),
            (
                InspectorAction::StopLoop {
                    task_id: t1(),
                    graceful: true,
                },
                TaskCommand::StopLoop {
                    task_id: t1(),
                    graceful: true,
                },
            ),
            (
                InspectorAction::StopLoop {
                    task_id: t1(),
                    graceful: false,
                },
                TaskCommand::StopLoop {
                    task_id: t1(),
                    graceful: false,
                },
            ),
            (
                InspectorAction::ShipNow(t1()),
                merge(MergeTaskBody {
                    ship_now: Some(true),
                    ..Default::default()
                }),
            ),
            (
                InspectorAction::RetryPush(t1()),
                merge(MergeTaskBody {
                    strategy: Some(MergeStrategy::RetryPush),
                    ..Default::default()
                }),
            ),
            (
                InspectorAction::CancelMerge(t1()),
                TaskCommand::CancelMerge { task_id: t1() },
            ),
            (
                InspectorAction::RefreshActivity(t1()),
                TaskCommand::ActivitySummary {
                    task_id: t1(),
                    refresh: true,
                },
            ),
            (
                InspectorAction::DeleteQueued {
                    task_id: t1(),
                    message_id: "q1".into(),
                },
                TaskCommand::DeleteQueued {
                    task_id: t1(),
                    message_id: "q1".into(),
                },
            ),
            (
                InspectorAction::SendQueuedNow(t1()),
                TaskCommand::DrainQueued { task_id: t1() },
            ),
        ];
        for (action, expected) in cases {
            let mut state = live();
            assert_eq!(sent(&mut state, action), Some(expected));
        }
    }

    #[test]
    fn read_only_mode_sends_nothing() {
        let mut state = live();
        state.read_only = true;
        for action in [
            InspectorAction::Resume("t1".into()),
            InspectorAction::ShipNow("t1".into()),
            InspectorAction::SendQueuedNow("t1".into()),
        ] {
            assert_eq!(sent(&mut state, action), None);
        }
    }

    #[test]
    fn a_follow_up_goes_to_the_thread_on_screen() {
        let mut state = live();
        state.inspector_input_text = "  keep going  ".into();
        let command = sent(&mut state, InspectorAction::SendFollowUp("t1".into()));
        let Some(TaskCommand::Send { task_id, body }) = command else {
            panic!("expected a send");
        };
        assert_eq!((task_id.as_str(), body.content.as_str()), ("t1", "keep going"));
        assert!(state.inspector_input_text.is_empty());
        assert_eq!(sent(&mut state, InspectorAction::SendFollowUp("t1".into())), None);
    }

    #[test]
    fn a_queued_edit_keeps_the_attachments_and_skips_no_change() {
        let mut state = live();
        let edit = InspectorAction::EditQueued {
            task_id: "t1".into(),
            message_id: "q1".into(),
        };
        let save = || InspectorAction::SaveQueuedEdit("t1".into());
        assert_eq!(
            state.apply_action(UiAction::from(edit.clone())),
            Some(BackendEffect::Ui(roger_core::UiCommand::Focus {
                id: QUEUED_EDIT_FIELD.into(),
            }))
        );
        assert_eq!(state.field_text(QUEUED_EDIT_FIELD), "first");
        assert_eq!(sent(&mut state, save()), None);
        assert_eq!(state.features.inspector.queued_edit, None);

        state.apply_action(UiAction::from(edit));
        state.apply_action(UiAction::InputChanged {
            id: QUEUED_EDIT_FIELD.into(),
            text: "second".into(),
        });
        let Some(TaskCommand::UpdateQueued { body, .. }) = sent(&mut state, save()) else {
            panic!("expected an update");
        };
        assert_eq!(body.content, "second");
        assert_eq!(body.attachments.as_ref().map(|a| a.len()), Some(1));
        assert_eq!(state.features.inspector.queued_edit.as_deref(), Some("q1"));
        assert_eq!(sent(&mut state, save()), None);
        let cmd = ApiCommand::Task(TaskCommand::UpdateQueued {
            task_id: "t1".into(),
            message_id: "q1".into(),
            body,
        });
        state.apply_response(
            &cmd,
            roger_protocol::ApiResponse::Task(roger_protocol::TaskReply::UpdateQueued(Box::new(
                state.tasks[0].clone(),
            ))),
        );
        assert_eq!(state.features.inspector.queued_edit, None);
        assert_eq!(
            state.status_toast.as_deref(),
            Some("Updated queued message")
        );
    }

    #[test]
    fn queued_edit_seeds_removes_and_adds_attachments() {
        let mut state = live();
        let edit = InspectorAction::EditQueued {
            task_id: "t1".into(),
            message_id: "q1".into(),
        };
        let save = || InspectorAction::SaveQueuedEdit("t1".into());
        let draft = queued_edit_draft("q1");

        state.apply_action(edit.into());
        assert_eq!(state.ready_attachments(&draft).len(), 1);
        let existing_key = state.features.composer.extras[&draft].attachments[0]
            .key
            .clone();
        state.apply_action(
            roger_core::ComposerAction::RemoveAttachment {
                draft: draft.clone(),
                key: existing_key,
            }
            .into(),
        );
        assert!(state.ready_attachments(&draft).is_empty());

        let Some(TaskCommand::UpdateQueued { body, .. }) = sent(&mut state, save()) else {
            panic!("expected update after removing attachment");
        };
        assert_eq!(body.content, "first");
        assert_eq!(body.attachments, Some(Vec::new()));
    }
}
