use crate::logic::threads::shell_script::{build_manual_run_command, resolve_shell_interpreter};
use crate::{AppState, BackendEffect};
use roger_core::{InspectorAction, InspectorTab, NativeAction, ScriptsAction};
use roger_protocol::{
    ArtifactCommand, OrchArtifact, RunArtifactTerminalBody, RunArtifactTerminalResponse, RunCommand,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const INTERRUPT: &str = "\x03";
const START_COLS: u16 = 100;
const START_ROWS: u16 = 28;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScriptRun {
    pub artifact_id: String,
    pub starting: bool,
    pub error: Option<String>,
    pub terminal_id: Option<String>,
    pub folder: Option<String>,
    pub folder_source: String,
    pub interpreter: Option<String>,
    pub showing_terminal: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ScriptsState {
    pub run: Option<ScriptRun>,
    pub exit_codes: HashMap<String, i32>,
}

pub struct ScriptSource<'a> {
    pub display_path: &'a str,
    pub disk_path: Option<&'a str>,
    pub truncated: bool,
}

impl AppState {
    pub(crate) fn apply_scripts(&mut self, action: ScriptsAction) -> Option<BackendEffect> {
        match action {
            ScriptsAction::Run {
                artifact_id,
                reuse_folder,
            } => self.run_script(artifact_id, reuse_folder),
            ScriptsAction::ShowTerminal(showing) => {
                self.features.scripts.run.as_mut()?.showing_terminal = showing;
                None
            }
            ScriptsAction::Stop => {
                let id = self.features.scripts.run.as_ref()?.terminal_id.clone()?;
                if self.features.terminal.sessions.get(&id)?.exited {
                    return None;
                }
                self.apply_inspector(InspectorAction::TerminalInput {
                    id,
                    data: INTERRUPT.into(),
                })
            }
            ScriptsAction::Close => {
                self.close_script();
                None
            }
            ScriptsAction::CopyContent(id) => {
                let text = self.artifact_text(&id)?.to_string();
                self.mark_copied(format!("script-content:{id}"));
                Some(BackendEffect::Native(NativeAction::CopyText(text)))
            }
            ScriptsAction::CopyCommand(id) => {
                let artifact = self.artifacts.iter().find(|a| a.id == id)?;
                let command = self.script_command(artifact)?;
                self.mark_copied(format!("script-command:{id}"));
                Some(BackendEffect::Native(NativeAction::CopyText(command)))
            }
        }
    }

    pub fn script_run(&self, artifact_id: &str) -> Option<&ScriptRun> {
        let run = self.features.scripts.run.as_ref();
        run.filter(|run| run.artifact_id == artifact_id)
    }

    pub fn script_exit_code(&self, artifact_id: &str) -> Option<i32> {
        if let Some(run) = self.script_run(artifact_id) {
            if let Some(code) = run
                .terminal_id
                .as_deref()
                .and_then(|id| self.features.terminal.sessions.get(id))
                .and_then(|session| session.exit_code)
            {
                return Some(code);
            }
        }
        self.features.scripts.exit_codes.get(artifact_id).copied()
    }

    pub fn script_source<'a>(&'a self, artifact: &'a OrchArtifact) -> ScriptSource<'a> {
        let loaded = self.features.artifacts.contents.get(&artifact.id);
        let recorded = artifact.path.as_deref();
        ScriptSource {
            display_path: loaded
                .map(|loaded| loaded.display_path.as_str())
                .filter(|path| !path.is_empty())
                .or(recorded)
                .unwrap_or(&artifact.title),
            disk_path: loaded
                .and_then(|loaded| loaded.disk_path.as_deref())
                .or(recorded),
            truncated: loaded.is_some_and(|loaded| loaded.truncated),
        }
    }

    pub fn script_interpreter(&self, artifact: &OrchArtifact) -> String {
        let run = self.script_run(&artifact.id);
        if let Some(interpreter) = run.and_then(|run| run.interpreter.clone()) {
            return interpreter;
        }
        let name = self.script_source(artifact).disk_path;
        let content = self.artifact_text(&artifact.id).unwrap_or_default();
        resolve_shell_interpreter(content, name.unwrap_or(&artifact.title)).to_string()
    }

    pub fn script_command(&self, artifact: &OrchArtifact) -> Option<String> {
        let path = self.script_source(artifact).disk_path;
        build_manual_run_command(path, &self.script_interpreter(artifact))
    }

    fn run_script(&mut self, artifact_id: String, reuse_folder: bool) -> Option<BackendEffect> {
        let previous = self.script_run(&artifact_id);
        if previous.is_some_and(|run| run.starting) {
            return None;
        }
        let folder = previous.and_then(|run| run.folder.clone());
        let folder_source = previous.map(|run| run.folder_source.clone());
        let cwd = folder.clone().filter(|_| reuse_folder);
        let effect = self.request(ArtifactCommand::RunInTerminal {
            artifact_id: artifact_id.clone(),
            body: RunArtifactTerminalBody {
                skip_helium: Some(cwd.is_some()),
                cwd,
                cols: Some(START_COLS),
                rows: Some(START_ROWS),
            },
        })?;
        self.close_script();
        self.features.artifacts.open = Some(artifact_id.clone());
        self.features.scripts.run = Some(ScriptRun {
            artifact_id,
            starting: true,
            showing_terminal: true,
            folder,
            folder_source: folder_source.unwrap_or_default(),
            ..Default::default()
        });
        Some(effect)
    }

    pub(crate) fn script_started(&mut self, artifact_id: &str, reply: RunArtifactTerminalResponse) {
        let session = reply.session;
        let run = self.features.scripts.run.as_mut();
        let Some(run) = run.filter(|run| run.artifact_id == artifact_id && run.starting) else {
            // why: nobody is looking at this script any more, so its program must not keep running.
            self.enqueue(RunCommand::DeleteTerminal { id: session.id });
            return;
        };
        run.starting = false;
        run.terminal_id = Some(session.id.clone());
        run.folder = Some(session.cwd);
        run.folder_source = reply.cwd_source;
        run.interpreter = Some(reply.interpreter);
        self.open_terminal(&session.id);
    }

    pub(crate) fn script_failed(&mut self, artifact_id: &str, message: &str) {
        let run = self.features.scripts.run.as_mut();
        if let Some(run) = run.filter(|run| run.artifact_id == artifact_id && run.starting) {
            run.starting = false;
            run.error = Some(message.to_string());
        }
    }

    fn close_script(&mut self) {
        let run = self.features.scripts.run.take();
        if let Some(id) = run.and_then(|run| run.terminal_id) {
            self.enqueue(RunCommand::DeleteTerminal { id });
        }
    }

    pub(crate) fn close_offscreen_script(&mut self) {
        let Some(run) = &self.features.scripts.run else {
            return;
        };
        let on_tab = self.inspector_tab == InspectorTab::Artifacts
            && self.features.inspector.open_file.is_none();
        let shown = self
            .inspector_task_id
            .as_deref()
            .filter(|_| on_tab)
            .and_then(|task_id| self.effective_artifact(task_id));
        if shown.is_none_or(|artifact| artifact.id != run.artifact_id) {
            self.close_script();
        }
    }
}
