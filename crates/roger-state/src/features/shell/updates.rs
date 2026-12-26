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

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{AppUpdateStatus, NativeEvent, ShellAction};
    use roger_protocol::{
        AgentUpdateInfo, AgentUpdatesStatusResponse, ApiCommand, ApiResponse, SettingsReply,
        UpdateAgentsResponse,
    };

    fn status(state: AppUpdateState, progress: f64, error: Option<&str>) -> NativeEvent {
        NativeEvent::AppUpdate(AppUpdateStatus {
            enabled: true,
            state,
            latest_version: Some("2.0.0".into()),
            progress,
            error: error.map(str::to_string),
            ..AppUpdateStatus::default()
        })
    }

    fn agent(id: &str, outdated: bool) -> AgentUpdateInfo {
        AgentUpdateInfo {
            id: id.into(),
            name: id.to_uppercase(),
            attached: true,
            update_available: outdated,
            ..AgentUpdateInfo::default()
        }
    }

    fn click(state: &mut AppState, action: ShellAction) -> Option<BackendEffect> {
        state.apply_action(action.into())
    }

    #[test]
    fn the_app_pill_does_what_it_says_at_each_step() {
        let mut state = AppState::demo();
        assert_eq!(state.app_update_pill(), None);
        assert_eq!(click(&mut state, ShellAction::RunAppUpdate), None);

        state.apply_native_event(status(AppUpdateState::Available, 0.0, None));
        assert_eq!(state.app_update_pill().unwrap().label, "Update to 2.0.0");
        assert_eq!(
            click(&mut state, ShellAction::RunAppUpdate),
            Some(BackendEffect::Native(NativeAction::DownloadUpdate))
        );

        state.apply_native_event(status(AppUpdateState::Downloading, 0.426, None));
        let pill = state.app_update_pill().unwrap();
        assert_eq!((pill.label.as_str(), pill.busy), ("Downloading 43%", true));
        assert_eq!(click(&mut state, ShellAction::RunAppUpdate), None);

        state.apply_native_event(status(AppUpdateState::Available, 0.0, Some("No network.")));
        let pill = state.app_update_pill().unwrap();
        assert_eq!(
            (pill.label.as_str(), pill.is_error),
            ("Update failed", true)
        );
        assert!(pill.tooltip.starts_with("No network. Click to retry"));

        state.apply_native_event(status(AppUpdateState::Ready, 1.0, None));
        assert_eq!(state.app_update_pill().unwrap().label, "Restart to update");
        assert_eq!(
            click(&mut state, ShellAction::RunAppUpdate),
            Some(BackendEffect::Native(NativeAction::InstallUpdate))
        );
    }

    #[test]
    fn the_agent_pill_updates_the_agents_it_names_and_reports_the_result() {
        let mut state = AppState::demo();
        state.connection = crate::ConnectionStatus::Connected;
        assert!(state.agent_update_pill().is_none());
        state.features.settings.agent_updates = Some(AgentUpdatesStatusResponse {
            agents: vec![agent("claude", true), agent("gemini", false)],
            ..AgentUpdatesStatusResponse::default()
        });
        let command = SettingsCommand::UpdateAgents {
            agent_ids: vec!["claude".into()],
        };
        assert_eq!(
            click(&mut state, ShellAction::UpdateAgents),
            Some(BackendEffect::Api(Box::new(command.clone().into())))
        );
        assert_eq!(state.agent_update_pill().unwrap().label, "Updating…");
        assert_eq!(click(&mut state, ShellAction::UpdateAgents), None);

        let reply = UpdateAgentsResponse {
            outcomes: vec![AgentUpdateOutcome {
                id: "claude".into(),
                name: "Claude Code".into(),
                success: false,
                detail: "npm is missing".into(),
                ..AgentUpdateOutcome::default()
            }],
            ..UpdateAgentsResponse::default()
        };
        state.apply_response(
            &ApiCommand::from(command),
            ApiResponse::Settings(SettingsReply::UpdateAgents(Box::new(reply))),
        );
        assert_eq!(
            state.status_toast.as_deref(),
            Some("Update failed — Claude Code: npm is missing")
        );
    }
}
