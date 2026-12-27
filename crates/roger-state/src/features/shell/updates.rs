use crate::logic::threads::agent_updates::{
    derive_agent_update_display, summarize_update_outcomes, AgentUpdateDisplay,
};
use crate::logic::threads::toast::ToastVariant as NoticeVariant;
use crate::{AppState, BackendEffect};
use roger_core::{AppUpdateState, NativeAction, ToastVariant};
use roger_protocol::{AgentUpdateOutcome, SettingsCommand};

#[derive(Debug, Clone, PartialEq)]
pub struct AppUpdatePill {
    pub label: String,
    pub tooltip: String,
    pub busy: bool,
    pub is_error: bool,
}

impl AppState {
    pub fn app_update_pill(&self) -> Option<AppUpdatePill> {
        let status = self.native.app_update.as_ref().filter(|s| s.enabled)?;
        let version = status.latest_version.as_deref().unwrap_or_default();
        let (label, tooltip) = match (status.state, &status.error) {
            (AppUpdateState::Available, Some(error)) => (
                "Update failed".to_string(),
                format!("{error} Click to retry downloading Roger {version}."),
            ),
            (AppUpdateState::Available, None) => (
                format!("Update to {version}"),
                format!("Roger {version} is available. Click to download."),
            ),
            (AppUpdateState::Downloading, _) => (
                format!("Downloading {}%", (status.progress * 100.0).round()),
                format!("Downloading Roger {version}…"),
            ),
            (AppUpdateState::Ready, _) => (
                "Restart to update".to_string(),
                format!("Roger {version} is ready. Click to restart and install."),
            ),
            _ => return None,
        };
        Some(AppUpdatePill {
            label,
            tooltip,
            busy: status.state == AppUpdateState::Downloading,
            is_error: status.error.is_some(),
        })
    }

    pub(crate) fn run_app_update(&mut self) -> Option<BackendEffect> {
        let action = match self.native.app_update.as_ref()?.state {
            AppUpdateState::Available => NativeAction::DownloadUpdate,
            AppUpdateState::Ready => NativeAction::InstallUpdate,
            _ => return None,
        };
        Some(BackendEffect::Native(action))
    }

    pub fn is_updating_agents(&self) -> bool {
        self.is_loading(SettingsCommand::UpdateAgents {
            agent_ids: Vec::new(),
        })
    }

    pub fn agent_update_pill(&self) -> Option<AgentUpdateDisplay<'_>> {
        let status = self.features.settings.agent_updates.as_ref()?;
        derive_agent_update_display(&status.agents, self.is_updating_agents())
    }

    pub(crate) fn update_agents(&mut self) -> Option<BackendEffect> {
        if self.is_updating_agents() {
            return None;
        }
        let pill = self.agent_update_pill()?;
        let agent_ids = pill.outdated.iter().map(|agent| agent.id.clone()).collect();
        self.request(SettingsCommand::UpdateAgents { agent_ids })
    }

    pub(crate) fn agents_updated(&mut self, outcomes: &[AgentUpdateOutcome]) {
        let notice = summarize_update_outcomes(outcomes);
        let variant = match notice.variant {
            NoticeVariant::Success => ToastVariant::Success,
            NoticeVariant::Error => ToastVariant::Error,
            NoticeVariant::Info => ToastVariant::Info,
        };
        self.push_toast(notice.message, variant, false, None);
        if outcomes.iter().any(|outcome| outcome.success) {
            self.enqueue(SettingsCommand::IntegrationsStatus {});
            self.enqueue(SettingsCommand::Models { refresh: true });
        }
    }
}
