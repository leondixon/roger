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

#[cfg(test)]
mod tests {
    use super::super::design::tests::{canvas, sent};
    use super::*;
    use crate::logic::threads::sandbox_session::SandboxPhase;
    use crate::BackendEffect;
    use roger_core::{ArtifactsAction, UiAction};
    use roger_protocol::{ApiResponse, RunReply, SandboxStatus};

    fn commands(effects: Vec<BackendEffect>) -> Vec<RunCommand> {
        effects
            .into_iter()
            .filter_map(|effect| match effect {
                BackendEffect::Api(command) => match *command {
                    ApiCommand::Run(run) => Some(run),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    fn act(state: &mut AppState, action: ArtifactsAction) -> Vec<RunCommand> {
        let returned = state.apply_action(UiAction::from(action));
        commands(sent(state, returned))
    }

    fn answer(state: &mut AppState, command: RunCommand, reply: RunReply) -> Vec<RunCommand> {
        state.apply_response(&command.into(), ApiResponse::Run(reply));
        commands(sent(state, None))
    }

    fn phase(state: &AppState) -> SandboxPhase {
        state.features.artifacts.sandbox.session.state().phase
    }

    fn sandbox(status: SandboxStatus) -> Box<Sandbox> {
        Box::new(Sandbox {
            id: "s".into(),
            artifact_id: "d".into(),
            status,
            model_available: true,
            ..Sandbox::default()
        })
    }

    fn idle() -> AppState {
        let mut state = canvas();
        let asked = act(&mut state, ArtifactsAction::Open("d".into()));
        assert_eq!(asked, [RunCommand::ListSandboxes {}]);
        let list = SandboxListResponse {
            supported: true,
            ..SandboxListResponse::default()
        };
        answer(
            &mut state,
            RunCommand::ListSandboxes {},
            RunReply::ListSandboxes(Box::new(list)),
        );
        assert_eq!(phase(&state), SandboxPhase::Idle);
        state
    }

    fn create() -> RunCommand {
        RunCommand::CreateSandbox {
            artifact_id: "d".into(),
        }
    }

    fn ready() -> AppState {
        let mut state = idle();
        let asked = act(&mut state, ArtifactsAction::Sandbox(SandboxStep::Start));
        assert_eq!(asked, [create()]);
        answer(
            &mut state,
            create(),
            RunReply::CreateSandbox(sandbox(SandboxStatus::Ready)),
        );
        assert_eq!(phase(&state), SandboxPhase::Ready);
        state
    }

    #[test]
    fn a_ready_sandbox_is_kept_alive_and_its_status_read() {
        let mut state = ready();
        state.now_ms += 61_000;
        state.poll_sandboxes();
        let beat = RunCommand::HeartbeatSandbox { id: "s".into() };
        assert_eq!(
            commands(sent(&mut state, None)),
            std::slice::from_ref(&beat)
        );
        let next = answer(&mut state, beat, RunReply::HeartbeatSandbox(Box::default()));
        assert_eq!(next, [RunCommand::GetSandbox { id: "s".into() }]);
    }

    #[test]
    fn no_heartbeat_once_the_canvas_is_left() {
        let mut state = ready();
        state.inspector_tab = InspectorTab::Activity;
        state.now_ms += 61_000;
        state.poll_sandboxes();
        assert!(state.pending_effects.is_empty());
    }

    #[test]
    fn stop_deletes_the_sandbox_on_screen() {
        let mut state = ready();
        let asked = act(&mut state, ArtifactsAction::Sandbox(SandboxStep::Stop));
        assert_eq!(asked, [RunCommand::DeleteSandbox { id: "s".into() }]);
        assert_eq!(phase(&state), SandboxPhase::Idle);
    }

    #[test]
    fn a_sandbox_that_cannot_start_says_why() {
        let mut state = idle();
        act(&mut state, ArtifactsAction::Sandbox(SandboxStep::Start));
        let error = ApiError::local("no room");
        assert!(state.failure_handled(&create().into(), &error));
        assert_eq!(phase(&state), SandboxPhase::Failed);
        let shown = state.features.artifacts.sandbox.session.state();
        assert_eq!(shown.error.as_deref(), Some("no room"));
    }
}
