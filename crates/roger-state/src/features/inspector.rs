use crate::{UiAction, AppState, BackendEffect};
use base64::Engine;
use roger_core::{ArtifactsAction, InspectorAction, InspectorTab};
use roger_protocol::{
    ClientWsMessage, MergeStrategy, MergeTaskBody, OrchActivitySummary,
    OrchQueuedMessage, OrchTask, ReviewCommand, RunCommand, TaskCommand, TaskFileResponse,
    TaskRunTargetsResponse, TaskTestRun, ToolCallRecord, UpdateQueuedMessageBody,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const MAX_TERMINAL_BYTES: usize = 256 * 1024;
pub const QUEUED_EDIT_FIELD: &str = "queued-edit";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Terminal {
    pub output: Vec<u8>,
    pub exited: bool,
    pub exit_code: Option<i32>,
}

impl Terminal {
    fn append(&mut self, bytes: &[u8]) {
        self.output.extend_from_slice(bytes);
        if self.output.len() > MAX_TERMINAL_BYTES {
            // why: cutting at a line keeps escape codes whole. Halving keeps the copy rare.
            let earliest = self.output.len() - MAX_TERMINAL_BYTES / 2;
            let line = self.output[earliest..].iter().position(|b| *b == b'\n');
            self.output
                .drain(..earliest + line.map_or(0, |line| line + 1));
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OpenFile {
    pub task_id: String,
    pub path: String,
    pub line: Option<u32>,
    pub file: Option<TaskFileResponse>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct InspectorState {
    pub summaries: HashMap<String, OrchActivitySummary>,
    /// Tool calls of each running turn.
    pub tool_calls: HashMap<String, Vec<ToolCallRecord>>,
    /// The latest text of each running turn.
    pub previews: HashMap<String, String>,
    pub modified_files: HashMap<String, Vec<String>>,
    pub run_targets: HashMap<String, TaskRunTargetsResponse>,
    pub runs: HashMap<String, TaskTestRun>,
    pub terminals: HashMap<String, Terminal>,
    pub open_file: Option<OpenFile>,
    /// Unsent text for each thread.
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
            } => {
                self.features.inspector.open_file = Some(OpenFile {
                    task_id: task_id.clone(),
                    path: path.clone(),
                    line,
                    file: None,
                });
                self.request(ReviewCommand::ReadFile { task_id, path })
            }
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
            InspectorAction::Resume(task_id) => self.request(TaskCommand::Resume {
                task_id,
                prompt: None,
            }),
            InspectorAction::StopLoop { task_id, graceful } => {
                self.request(TaskCommand::StopLoop { task_id, graceful })
            }
            InspectorAction::ToggleLoopOutput => {
                self.features.inspector.loop_output_open ^= true;
                None
            }
            InspectorAction::ShipNow(task_id) => self.request(TaskCommand::Merge {
                task_id,
                body: Some(MergeTaskBody {
                    ship_now: Some(true),
                    ..Default::default()
                }),
            }),
            InspectorAction::CancelMerge(task_id) => {
                self.request(TaskCommand::CancelMerge { task_id })
            }
            InspectorAction::RetryPush(task_id) => self.request(TaskCommand::Merge {
                task_id,
                body: Some(MergeTaskBody {
                    strategy: Some(MergeStrategy::RetryPush),
                    ..Default::default()
                }),
            }),
            InspectorAction::RefreshActivity(task_id) => {
                self.request(TaskCommand::ActivitySummary {
                    task_id,
                    refresh: true,
                })
            }
            InspectorAction::EditQueued {
                task_id,
                message_id,
            } => {
                let content = self.queued_message(&task_id, &message_id)?.content.clone();
                let fields = &mut self.features.shell.fields;
                fields.insert(QUEUED_EDIT_FIELD.to_string(), content);
                self.features.inspector.queued_edit = Some(message_id);
                None
            }
            InspectorAction::CancelQueuedEdit => {
                self.end_queued_edit();
                None
            }
            InspectorAction::SaveQueuedEdit(task_id) => self.save_queued_edit(task_id),
            InspectorAction::DeleteQueued {
                task_id,
                message_id,
            } => self.request(TaskCommand::DeleteQueued {
                task_id,
                message_id,
            }),
            InspectorAction::ShowArtifact(artifact_id) => self.show_artifact(artifact_id),
            InspectorAction::SendQueuedNow(task_id) => {
                self.request(TaskCommand::DrainQueued { task_id })
            }
        }
    }

    fn queued_message(&self, task_id: &str, message_id: &str) -> Option<&OrchQueuedMessage> {
        let task = self.task_by_id(task_id)?;
        task.queued_messages
            .iter()
            .find(|message| message.id == message_id)
    }

    fn end_queued_edit(&mut self) {
        self.features.inspector.queued_edit = None;
        self.features.shell.fields.remove(QUEUED_EDIT_FIELD);
    }

    fn save_queued_edit(&mut self, task_id: String) -> Option<BackendEffect> {
        let message_id = self.features.inspector.queued_edit.clone()?;
        let content = self.field_text(QUEUED_EDIT_FIELD).trim().to_string();
        let message = self.queued_message(&task_id, &message_id)?;
        if content.is_empty() && message.attachments.is_empty() {
            return None;
        }
        if content == message.content {
            self.end_queued_edit();
            return None;
        }
        let attachments = Some(message.attachments.clone());
        let effect = self.request(TaskCommand::UpdateQueued {
            task_id,
            message_id,
            body: UpdateQueuedMessageBody {
                content,
                attachments,
            },
        })?;
        self.end_queued_edit();
        Some(effect)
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

    /// Reads a thread again. Its summary, diff and guide are read only when they are on screen.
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

    pub(crate) fn receive_terminal_output(&mut self, id: String, data_b64: &str) {
        match base64::engine::general_purpose::STANDARD.decode(data_b64) {
            Ok(bytes) => {
                let terminals = &mut self.features.inspector.terminals;
                terminals.entry(id).or_default().append(&bytes);
            }
            Err(error) => tracing::warn!(%error, %id, "ignoring malformed terminal output"),
        }
    }

    pub(crate) fn receive_run(&mut self, task_id: String, run: Option<TaskTestRun>) {
        let Some(run) = run else {
            self.features.inspector.runs.remove(&task_id);
            return;
        };
        let terminals = &self.features.inspector.terminals;
        if !terminals.contains_key(&run.terminal_id) {
            self.enqueue(RunCommand::TerminalBuffer {
                id: run.terminal_id.clone(),
            });
        }
        self.features.inspector.runs.insert(task_id, run);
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
        sent(&mut state, edit.clone());
        assert_eq!(state.field_text(QUEUED_EDIT_FIELD), "first");
        assert_eq!(sent(&mut state, save()), None);
        assert_eq!(state.features.inspector.queued_edit, None);

        sent(&mut state, edit);
        state.apply_action(UiAction::InputChanged {
            id: QUEUED_EDIT_FIELD.into(),
            text: "second".into(),
        });
        let Some(TaskCommand::UpdateQueued { body, .. }) = sent(&mut state, save()) else {
            panic!("expected an update");
        };
        assert_eq!(body.content, "second");
        assert_eq!(body.attachments.map(|a| a.len()), Some(1));
        assert_eq!(state.features.inspector.queued_edit, None);
    }

    #[test]
    fn long_terminal_output_keeps_whole_recent_lines() {
        let mut terminal = Terminal::default();
        for index in 0..60_000 {
            terminal.append(format!("line {index}\n").as_bytes());
        }
        assert!(terminal.output.len() <= MAX_TERMINAL_BYTES);
        assert!(terminal.output.starts_with(b"line "));
        assert!(terminal.output.ends_with(b"line 59999\n"));
    }
}
