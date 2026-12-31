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
        // why: trusting a folder lets its MCP servers run, which stays a choice made on the Mac.
        if self.is_paired_device() {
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
