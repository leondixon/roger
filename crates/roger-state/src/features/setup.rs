use crate::logic::integrations::engine_setup::{
    decide_setup_launch, saved_tier_choices, SetupLaunchAction, SetupLaunchInput,
};
use crate::{AppState, BackendEffect};
use roger_core::SetupAction;
use roger_protocol::{SettingsCommand, SetupEngineState, SetupStatus};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const INSTALLING_POLL_MS: i64 = 2_000;
const OPEN_POLL_MS: i64 = 5_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SetupState {
    pub status: Option<SetupStatus>,
    /// Setup closes once these choices are saved.
    pub(crate) finishing: bool,
    /// Whether to open setup, once the state of this Mac is known.
    deciding: bool,
    checked_first_run: bool,
}

impl AppState {
    pub(crate) fn apply_setup(&mut self, action: SetupAction) -> Option<BackendEffect> {
        match action {
            SetupAction::Refresh => self.request(SettingsCommand::SetupStatus { refresh: true }),
            SetupAction::Finish(mut patch) => {
                if let (Some(done), Some(patch)) =
                    (self.onboarding_completion(), patch.as_object_mut())
                {
                    patch.insert("onboarding_completed_at".to_string(), done);
                }
                let effect = self.patch_settings(patch);
                self.features.setup.finishing = effect.is_some();
                effect
            }
        }
    }

    /// The completion time to save, unless setup was completed before.
    fn onboarding_completion(&self) -> Option<Value> {
        let settings = self.settings.as_ref()?;
        settings
            .onboarding_completed_at
            .is_empty()
            .then(|| json!(crate::clock::iso(self.now_ms)))
    }

    pub(crate) fn complete_onboarding(&mut self) -> Option<BackendEffect> {
        let done = self.onboarding_completion()?;
        if self.read_only {
            return None;
        }
        self.patch_settings(json!({ "onboarding_completed_at": done }))
    }

    /// Shows setup to someone new, right after the first load.
    pub(crate) fn check_first_run(&mut self) {
        let checked = std::mem::replace(&mut self.features.setup.checked_first_run, true);
        if checked || self.read_only || self.onboarding_completion().is_none() {
            return;
        }
        if self.prefs.setup_seen || self.has_history() {
            self.features.setup.deciding = true;
        } else {
            self.setup_open = true;
        }
        self.enqueue(SettingsCommand::SetupStatus { refresh: true });
    }

    fn has_history(&self) -> bool {
        !self.tasks.is_empty() || !self.history_tasks.is_empty() || !self.projects.is_empty()
    }

    pub(crate) fn receive_setup_status(&mut self, status: SetupStatus) {
        self.features.setup.status = Some(status);
        if !std::mem::take(&mut self.features.setup.deciding) {
            return;
        }
        let Some(settings) = &self.settings else {
            return;
        };
        let action = decide_setup_launch(&SetupLaunchInput {
            completed_at: &settings.onboarding_completed_at,
            seen_flag: self.prefs.setup_seen,
            has_history: self.has_history(),
            status: self.features.setup.status.as_ref(),
            saved: &saved_tier_choices(settings),
        });
        match action {
            SetupLaunchAction::None => {}
            SetupLaunchAction::Complete => {
                let effect = self.complete_onboarding();
                self.pending_effects.extend(effect);
            }
            SetupLaunchAction::Open => self.setup_open = true,
        }
    }

    pub(crate) fn poll_setup(&mut self) {
        let status = self.features.setup.status.as_ref();
        let installing = status.is_some_and(|status| {
            status.tools.iter().any(|tool| tool.installing)
                || status.engines.iter().any(|engine| engine.installing)
        });
        let all_ready = status.is_some_and(|status| {
            status
                .engines
                .iter()
                .all(|engine| engine.state == SetupEngineState::Ready)
                && status.tools.iter().any(|t| t.id == "git" && t.ready)
        });
        // why: signing in happens in Terminal, so an open window has to look for the result.
        let every_ms = match (installing, self.setup_open && !all_ready) {
            (true, _) => INSTALLING_POLL_MS,
            (false, true) => OPEN_POLL_MS,
            (false, false) => return,
        };
        if self.poll_due("setup", every_ms) {
            self.enqueue(SettingsCommand::SetupStatus { refresh: false });
        }
    }
}
