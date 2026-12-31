use crate::client::{ApiError, ClientAccess};
use crate::{AppState, BackendEffect};
use roger_protocol::ApiCommand;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RequestStatus {
    pub in_flight: u32,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Requests(HashMap<String, RequestStatus>);

impl Requests {
    pub fn is_loading(&self, command: &ApiCommand) -> bool {
        self.0
            .get(&command.key())
            .is_some_and(|status| status.in_flight > 0)
    }

    pub fn error(&self, command: &ApiCommand) -> Option<&str> {
        self.0.get(&command.key())?.error.as_deref()
    }

    fn started(&mut self, key: String) {
        let status = self.0.entry(key).or_default();
        status.in_flight += 1;
        status.error = None;
    }

    pub(crate) fn finished(&mut self, key: &str, error: Option<String>) {
        let Some(status) = self.0.get_mut(key) else {
            return;
        };
        status.in_flight = status.in_flight.saturating_sub(1);
        status.error = error;
        if status.in_flight == 0 && status.error.is_none() {
            self.0.remove(key);
        }
    }
}

impl AppState {
    pub fn is_paired_device(&self) -> bool {
        self.access == ClientAccess::PairedDevice
    }

    pub fn is_loading(&self, command: impl Into<ApiCommand>) -> bool {
        self.requests.is_loading(&command.into())
    }

    pub fn load_error(&self, command: impl Into<ApiCommand>) -> Option<&str> {
        self.requests.error(&command.into())
    }

    /// why: must not run in read-only mode, with no backend, or while the same read is on its way.
    pub(crate) fn request(&mut self, command: impl Into<ApiCommand>) -> Option<BackendEffect> {
        let command = command.into();
        let request = command.request();
        if request.mutating && self.block_if_read_only(request.label) {
            return None;
        }
        if !self.connection.is_live() {
            return None;
        }
        if !self.access.allows(&request) {
            if request.mutating {
                self.set_info_toast("Do this on your Mac");
            }
            return None;
        }
        let key = request.key();
        if !request.mutating
            && !matches!(command, ApiCommand::Task(roger_protocol::TaskCommand::Define { .. }))
            && self.requests.is_loading(&command)
        {
            return None;
        }
        self.requests.started(key);
        Some(BackendEffect::Api(Box::new(command)))
    }

    pub(crate) fn request_batch(
        &mut self,
        commands: impl IntoIterator<Item = ApiCommand>,
    ) -> Option<BackendEffect> {
        let commands: Vec<ApiCommand> = commands
            .into_iter()
            .filter_map(|command| match self.request(command)? {
                BackendEffect::Api(command) => Some(*command),
                _ => None,
            })
            .collect();
        (!commands.is_empty()).then_some(BackendEffect::Batch(commands))
    }

    pub(crate) fn enqueue(&mut self, command: impl Into<ApiCommand>) {
        if let Some(effect) = self.request(command) {
            self.pending_effects.push(effect);
        }
    }

    pub fn take_effects(&mut self) -> Vec<BackendEffect> {
        std::mem::take(&mut self.pending_effects)
    }

    /// why: a failed change may already be on screen, so the user is told and state is read again.
    pub fn apply_failure(&mut self, command: &ApiCommand, error: &ApiError) {
        let request = command.request();
        self.requests
            .finished(&request.key(), Some(error.message.clone()));
        self.features.cards.on_success.remove(&request.key());
        self.bump_rev();
        if self.access.is_refusal(&error.message) {
            if request.mutating {
                self.set_info_toast("Do this on your Mac");
            }
            return;
        }
        if self.failure_handled(command, error) {
            return;
        }
        let message = format!("Couldn't {}: {}", request.label, error.message);
        if request.mutating {
            self.set_error_toast_no_autofix(message);
            self.pending_effects.push(BackendEffect::RefreshBootstrap);
        } else if !command.is_background() {
            self.set_error_toast_no_autofix(message);
        }
    }
}

trait Background {
    fn is_background(&self) -> bool;
}

impl Background for ApiCommand {
    /// why: repeated reads keep their error in place rather than raising a notice every time.
    fn is_background(&self) -> bool {
        use roger_protocol::{
            LinearCommand as L, ProjectCommand as P, RunCommand as R, SettingsCommand as S,
            SlackCommand as K, TaskCommand as T, WorkerCommand as W,
        };
        matches!(
            self,
            Self::Task(T::RepoActivity {})
                | Self::Project(P::OriginStatuses {})
                | Self::Settings(
                    S::ProviderLimits {}
                        | S::ClaudeUsage { .. }
                        | S::AntigravityUsage { .. }
                        | S::AgentUpdates { .. }
                        | S::SetupStatus { .. }
                )
                | Self::Slack(K::Threads {} | K::Messages { .. } | K::Refresh { .. })
                | Self::Linear(
                    L::Assigned { .. }
                        | L::Search { .. }
                        | L::StatusRefs { .. }
                        | L::TicketWaves { .. }
                )
                | Self::Run(R::GetSandbox { .. } | R::ListSandboxes {})
                | Self::Worker(W::Compute {})
        )
    }
}
