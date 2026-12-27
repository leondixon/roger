use crate::logic::threads::design_canvas::is_design_kind;
use crate::logic::threads::sandbox_session::{
    SandboxAction, SandboxCall, SandboxError, SandboxSession,
};
use crate::client::ApiError;
use crate::AppState;
use roger_core::{InspectorTab, SandboxStep};
use roger_protocol::{ApiCommand, RunCommand, Sandbox, SandboxListResponse};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SandboxHost {
    pub artifact_id: String,
    pub session: SandboxSession,
    pending: Vec<(String, SandboxCall)>,
}

pub(crate) enum SandboxAnswer {
    List(SandboxListResponse),
    Sandbox(Sandbox),
    Done,
}

fn key_of(command: RunCommand) -> String {
    ApiCommand::from(command).key()
}

impl AppState {
    pub(crate) fn open_sandbox(&mut self, artifact_id: &str) {
        let design = self
            .artifacts
            .iter()
            .any(|a| a.id == artifact_id && is_design_kind(&a.kind));
        if !design || !self.connection.is_live() {
            return;
        }
        let host = &self.features.artifacts.sandbox;
        if host.artifact_id != artifact_id {
            self.features.artifacts.sandbox = SandboxHost {
                artifact_id: artifact_id.to_string(),
                session: SandboxSession::new(artifact_id),
                pending: Vec::new(),
            };
        }
        let call = self.features.artifacts.sandbox.session.init();
        self.send_sandbox(Some(call));
    }

    pub(crate) fn step_sandbox(&mut self, step: SandboxStep) {
        let session = &mut self.features.artifacts.sandbox.session;
        let call = match step {
            SandboxStep::Start => session.start(),
            SandboxStep::Reset => session.reset(),
            SandboxStep::Stop => session.stop(),
            SandboxStep::Dismiss => session.dismiss(),
        };
        self.send_sandbox(call);
    }

    fn send_sandbox(&mut self, call: Option<SandboxCall>) {
        let Some(call) = call else {
            return;
        };
        let (command, answered) = match &call.action {
            SandboxAction::List => (RunCommand::ListSandboxes {}, true),
            SandboxAction::Create {
                artifact_id,
                replaces,
            } => {
                if let Some(id) = replaces.clone() {
                    self.enqueue(RunCommand::DeleteSandbox { id });
                }
                let artifact_id = artifact_id.clone();
                (RunCommand::CreateSandbox { artifact_id }, true)
            }
            SandboxAction::Get { id, .. } => (RunCommand::GetSandbox { id: id.clone() }, true),
            SandboxAction::Beat { id } => (RunCommand::HeartbeatSandbox { id: id.clone() }, true),
            SandboxAction::Reset { id } => (RunCommand::ResetSandbox { id: id.clone() }, true),
            SandboxAction::Stop { id } => (RunCommand::DeleteSandbox { id: id.clone() }, true),
            SandboxAction::KeepAlive { id } => {
                (RunCommand::HeartbeatSandbox { id: id.clone() }, false)
            }
            SandboxAction::Discard { id } => (RunCommand::DeleteSandbox { id: id.clone() }, false),
        };
        if answered {
            let key = key_of(command.clone());
            let pending = &mut self.features.artifacts.sandbox.pending;
            pending.retain(|(known, _)| *known != key);
            pending.push((key, call));
        }
        self.enqueue(command);
    }

    fn take_sandbox_call(&mut self, command: &RunCommand) -> Option<SandboxCall> {
        let key = key_of(command.clone());
        let pending = &mut self.features.artifacts.sandbox.pending;
        let at = pending.iter().position(|(known, _)| *known == key)?;
        Some(pending.remove(at).1)
    }

    pub(crate) fn sandbox_answered(&mut self, command: &RunCommand, answer: SandboxAnswer) {
        let Some(call) = self.take_sandbox_call(command) else {
            return;
        };
        let now = self.now_ms;
        let session = &mut self.features.artifacts.sandbox.session;
        match answer {
            SandboxAnswer::List(list) => {
                let next = session.on_list(&call, list, now);
                self.send_sandbox(next);
            }
            SandboxAnswer::Sandbox(sandbox) => session.on_sandbox(&call, Ok(sandbox), now),
            SandboxAnswer::Done => match &call.action {
                // why: a heartbeat says nothing about health, so the status is read next.
                SandboxAction::Beat { id } => {
                    let get = RunCommand::GetSandbox { id: id.clone() };
                    let key = key_of(get.clone());
                    self.features.artifacts.sandbox.pending.push((key, call));
                    self.enqueue(get);
                }
                _ => session.on_stopped(&call, Ok(())),
            },
        }
    }

    pub(crate) fn sandbox_failed(&mut self, command: &RunCommand, error: &ApiError) {
        let Some(call) = self.take_sandbox_call(command) else {
            return;
        };
        let now = self.now_ms;
        let error = SandboxError {
            status: error.status,
            message: error.message.clone(),
        };
        let session = &mut self.features.artifacts.sandbox.session;
        match &call.action {
            SandboxAction::List => {}
            SandboxAction::Stop { .. } => session.on_stopped(&call, Err(error)),
            _ => session.on_sandbox(&call, Err(error), now),
        }
    }

    pub(crate) fn poll_sandboxes(&mut self) {
        let host = &self.features.artifacts.sandbox;
        let on_screen = self.inspector_tab == InspectorTab::Artifacts
            && self
                .inspector_task_id
                .as_deref()
                .and_then(|task| self.effective_artifact(task))
                .is_some_and(|artifact| artifact.id == host.artifact_id);
        if !on_screen || self.read_only {
            return;
        }
        let now = self.now_ms;
        let call = self.features.artifacts.sandbox.session.poll(now);
        self.send_sandbox(call);
    }
}
