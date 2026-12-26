use crate::client::ApiError;
use crate::events::upsert_by_id;
use crate::{AppState, BackendEffect};
use roger_core::ViewMode;
use roger_protocol::{McpCommand, WorkspaceTrust};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrustPrompt {
    project_id: Option<String>,
    folder: Option<WorkspaceTrust>,
    pub saving: Option<bool>,
    pub error: Option<String>,
}

impl AppState {
    pub fn trust_question(&self) -> Option<&WorkspaceTrust> {
        let prompt = &self.features.shell.trust;
        if prompt.project_id != self.trust_target() {
            return None;
        }
        let folder = prompt.folder.as_ref()?;
        (folder.trusted.is_none() && !folder.servers.is_empty()).then_some(folder)
    }

    fn trust_target(&self) -> Option<String> {
        let chosen = self.launcher_project_id()?;
        let mut projects = self.projects.iter();
        projects
            .find(|project| project.id == chosen || project.name == chosen)
            .map(|project| project.id.clone())
    }

    pub(crate) fn sync_workspace_trust(&mut self) {
        // why: a read that failed would not be tried again, so it waits for the backend.
        if !self.connection.is_connected() || self.view_mode != ViewMode::Main {
            return;
        }
        let target = self.trust_target();
        if self.features.shell.trust.project_id == target {
            return;
        }
        self.features.shell.trust = TrustPrompt {
            project_id: target.clone(),
            ..TrustPrompt::default()
        };
        if target.is_some() {
            self.enqueue(McpCommand::CheckTrust {
                chat_id: None,
                project_id: target,
            });
        }
    }

    pub(crate) fn receive_trust_check(&mut self, command: &McpCommand, folder: &WorkspaceTrust) {
        let McpCommand::CheckTrust { project_id, .. } = command else {
            return;
        };
        let prompt = &mut self.features.shell.trust;
        if prompt.project_id == *project_id {
            prompt.folder = Some(folder.clone());
        }
        let known = &mut self.features.settings.trusted_folders;
        upsert_by_id(known, folder.clone(), |folder| &folder.root);
    }

    pub(crate) fn decide_trust(&mut self, root: &str, trusted: bool) -> Option<BackendEffect> {
        // why: the answer must be about the folder the banner shows right now.
        let asked = self.trust_question()?.root == root;
        if !asked || self.features.shell.trust.saving.is_some() {
            return None;
        }
        let effect = self.request(McpCommand::SetWorkspaceTrust {
            root: root.to_string(),
            trusted: Some(trusted),
        })?;
        self.features.shell.trust.saving = Some(trusted);
        self.features.shell.trust.error = None;
        Some(effect)
    }

    pub(crate) fn trust_saved(&mut self, command: &McpCommand) {
        let McpCommand::SetWorkspaceTrust { root, trusted } = command else {
            return;
        };
        let prompt = &mut self.features.shell.trust;
        if let Some(folder) = prompt.folder.as_mut().filter(|f| f.root == *root) {
            folder.trusted = *trusted;
            prompt.saving = None;
        }
    }

    pub(crate) fn trust_failed(&mut self, command: &McpCommand, error: &ApiError) -> bool {
        let prompt = &mut self.features.shell.trust;
        match command {
            // why: an unread folder shows no banner, and nothing is trusted by that.
            McpCommand::CheckTrust { .. } => true,
            McpCommand::SetWorkspaceTrust { root, .. } => {
                let ours = prompt.folder.as_ref().is_some_and(|f| f.root == *root)
                    && prompt.saving.is_some();
                if ours {
                    prompt.saving = None;
                    prompt.error = Some(error.message.clone());
                }
                ours
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{ShellAction, UiAction};
    use roger_protocol::{ApiCommand, ApiResponse, McpReply, Project};

    fn live() -> AppState {
        let mut state = AppState::demo();
        state.connection = crate::ConnectionStatus::Connected;
        state.projects = vec![Project {
            id: "p1".into(),
            name: "Tide".into(),
            ..Project::default()
        }];
        state.take_effects();
        state
    }

    fn folder(trusted: Option<bool>) -> WorkspaceTrust {
        WorkspaceTrust {
            root: "/repos/tide".into(),
            trusted,
            servers: vec!["postgres".into()],
        }
    }

    fn checked() -> AppState {
        let mut state = live();
        state.apply_action(UiAction::SelectProject(Some("p1".into())));
        let effects = state.take_effects();
        let check = McpCommand::CheckTrust {
            chat_id: None,
            project_id: Some("p1".into()),
        };
        assert_eq!(
            effects,
            [BackendEffect::Api(Box::new(check.clone().into()))]
        );
        state.apply_response(
            &ApiCommand::from(check),
            ApiResponse::Mcp(McpReply::CheckTrust(Box::new(folder(None)))),
        );
        state
    }

    fn answers(state: &mut AppState) -> Vec<BackendEffect> {
        state
            .take_effects()
            .into_iter()
            .filter(|effect| {
                matches!(effect, BackendEffect::Api(command) if matches!(
                    **command,
                    ApiCommand::Mcp(McpCommand::SetWorkspaceTrust { .. })
                ))
            })
            .collect()
    }

    fn decide(state: &mut AppState, root: &str, trusted: bool) -> Option<BackendEffect> {
        let action = ShellAction::DecideTrust {
            root: root.into(),
            trusted,
        };
        state.apply_action(action.into())
    }

    #[test]
    fn nothing_is_trusted_without_a_click() {
        let mut state = checked();
        assert!(state.trust_question().is_some());
        for action in [
            UiAction::CloseOverlay,
            UiAction::SubmitActiveInput,
            UiAction::SubmitComposer,
            UiAction::SelectProject(None),
            UiAction::SelectProject(Some("p1".into())),
        ] {
            state.apply_action(action);
            state.tick(state.now_ms + 60_000);
        }
        assert_eq!(answers(&mut state), []);
        assert_eq!(state.features.shell.trust.saving, None);
    }

    #[test]
    fn each_button_sends_its_own_answer_for_the_folder_shown() {
        for trusted in [true, false] {
            let mut state = checked();
            assert_eq!(decide(&mut state, "/repos/other", trusted), None);
            let save = McpCommand::SetWorkspaceTrust {
                root: "/repos/tide".into(),
                trusted: Some(trusted),
            };
            assert_eq!(
                decide(&mut state, "/repos/tide", trusted),
                Some(BackendEffect::Api(Box::new(save.clone().into())))
            );
            assert_eq!(state.features.shell.trust.saving, Some(trusted));
            assert_eq!(decide(&mut state, "/repos/tide", !trusted), None);
            state.apply_response(
                &ApiCommand::from(save),
                ApiResponse::Mcp(McpReply::SetWorkspaceTrust(Box::default())),
            );
            assert_eq!(state.trust_question(), None);
        }
    }

    #[test]
    fn a_failed_save_stays_on_the_banner() {
        let mut state = checked();
        let save = McpCommand::SetWorkspaceTrust {
            root: "/repos/tide".into(),
            trusted: Some(true),
        };
        decide(&mut state, "/repos/tide", true);
        state.apply_failure(&save.into(), &ApiError::local("disk is full"));
        assert!(state.trust_question().is_some());
        let prompt = &state.features.shell.trust;
        assert_eq!(prompt.saving, None);
        assert_eq!(prompt.error.as_deref(), Some("disk is full"));
    }

    #[test]
    fn another_repository_hides_the_question_until_it_is_read() {
        let mut state = checked();
        state.apply_action(UiAction::SelectProject(None));
        assert_eq!(state.trust_question(), None);
        assert_eq!(decide(&mut state, "/repos/tide", true), None);
    }
}
