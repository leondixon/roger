//! Sends backend commands and keeps track of them until they are answered.

use crate::client::ApiError;
use crate::{AppState, BackendEffect};
use roger_protocol::ApiCommand;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RequestStatus {
    pub in_flight: u32,
    pub error: Option<String>,
}

/// The state of each request, by `ApiCommand::key`.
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
    pub fn is_loading(&self, command: impl Into<ApiCommand>) -> bool {
        self.requests.is_loading(&command.into())
    }

    pub fn load_error(&self, command: impl Into<ApiCommand>) -> Option<&str> {
        self.requests.error(&command.into())
    }

    /// The effect that runs a command, or `None` when it must not run: in read-only mode, without
    /// a backend, or when the same read is already on its way.
    pub(crate) fn request(&mut self, command: impl Into<ApiCommand>) -> Option<BackendEffect> {
        let command = command.into();
        let request = command.request();
        if request.mutating && self.block_if_read_only(request.label) {
            return None;
        }
        if !self.connection.is_live() {
            return None;
        }
        let key = request.key();
        if !request.mutating && self.requests.is_loading(&command) {
            return None;
        }
        self.requests.started(key);
        Some(BackendEffect::Api(Box::new(command)))
    }

    /// Runs commands one after another.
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

    /// Runs a command alongside whatever effect the current action returns.
    pub(crate) fn enqueue(&mut self, command: impl Into<ApiCommand>) {
        if let Some(effect) = self.request(command) {
            self.pending_effects.push(effect);
        }
    }

    pub fn take_effects(&mut self) -> Vec<BackendEffect> {
        std::mem::take(&mut self.pending_effects)
    }

    /// Records a failed command. A change that failed is shown to the user and the state is read
    /// again, because the action may already have shown its result.
    pub fn apply_failure(&mut self, command: &ApiCommand, error: &ApiError) {
        let request = command.request();
        self.requests
            .finished(&request.key(), Some(error.message.clone()));
        self.features.cards.on_success.remove(&request.key());
        self.bump_rev();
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
    /// Whether the app repeats this read by itself. The error stays next to what it would have
    /// loaded instead of raising a notice every time.
    fn is_background(&self) -> bool {
        use roger_protocol::{
            LinearCommand as L, RunCommand as R, SettingsCommand as S, SlackCommand as K,
            TaskCommand as T, WorkerCommand as W,
        };
        matches!(
            self,
            Self::Task(T::RepoActivity {})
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
