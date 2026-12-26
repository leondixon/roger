use crate::{AppState, BackendEffect};
use base64::Engine;
use roger_core::{InspectorAction, InspectorTab};
use roger_protocol::{
    ArtifactCommand, ClientWsMessage, OrchActivitySummary, OrchTask, ReviewCommand, RunCommand,
    TaskCommand, TaskFileResponse, TaskRunTargetsResponse, TaskTestRun, ToolCallRecord,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const MAX_TERMINAL_BYTES: usize = 256 * 1024;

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
        }
    }

    fn socket_effect(&self, message: ClientWsMessage) -> Option<BackendEffect> {
        self.connection
            .is_live()
            .then_some(BackendEffect::Socket(message))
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
            InspectorTab::Diff | InspectorTab::Impact if !repoless => {
                self.enqueue(ReviewCommand::Diff { task_id });
            }
            InspectorTab::ReviewGuide if !repoless => {
                self.enqueue(ReviewCommand::Guide { task_id });
            }
            InspectorTab::Artifacts => {
                let first = self
                    .artifacts_for_task(&task_id)
                    .first()
                    .map(|a| a.id.clone());
                if let Some(artifact_id) = first.filter(|id| self.artifact_text(id).is_none()) {
                    self.enqueue(ArtifactCommand::Content { artifact_id });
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
