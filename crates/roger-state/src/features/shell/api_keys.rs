use crate::client::ApiError;
use crate::{AppState, BackendEffect};
use roger_core::ApiKeyAction;
use roger_protocol::{
    Project, ProjectCommand, ProjectSecretSource, ProjectSecrets, PutProjectSecretReq, VaultCommand,
};
use std::collections::BTreeMap;

pub const API_KEY_FIELD: &str = "api-key:";
pub const API_KEY_NAME: &str = "api-key:name";
pub const API_KEY_VALUE: &str = "api-key:value";

#[derive(Clone, Default)]
struct Typed(String);

impl std::fmt::Debug for Typed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[REDACTED]")
    }
}

#[derive(Debug, Clone, Default)]
pub struct ApiKeyDialog {
    // why: the rest stays after closing so the dialog reads the same while it fades out.
    pub open: bool,
    pub project_id: String,
    pub name: String,
    pub name_fixed: bool,
    pub replacing: bool,
    value: Typed,
    pub revealed: bool,
    picked_bitwarden_project: Option<String>,
    pub error: Option<String>,
    pub conflict: bool,
}

impl ApiKeyDialog {
    fn wipe(&mut self) {
        self.value = Typed::default();
        self.revealed = false;
    }

    fn edited_target(&mut self) {
        self.conflict = false;
        self.error = None;
    }
}

#[derive(Debug, Clone, Default)]
pub struct ApiKeys {
    pub dialog: ApiKeyDialog,
    listed: BTreeMap<String, ProjectSecrets>,
}

fn non_empty(text: &Option<String>) -> Option<&str> {
    text.as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn put_key(project_id: &str, key: &str) -> VaultCommand {
    VaultCommand::PutProjectSecret {
        project_id: project_id.to_string(),
        key: key.to_string(),
        body: PutProjectSecretReq::default(),
    }
}

impl AppState {
    pub fn api_key_value(&self) -> &str {
        &self.features.shell.api_keys.dialog.value.0
    }

    pub fn project_secrets(&self, project_id: &str) -> Option<&ProjectSecrets> {
        self.features.shell.api_keys.listed.get(project_id)
    }

    pub fn api_key_project(&self) -> Option<&Project> {
        let id = &self.features.shell.api_keys.dialog.project_id;
        self.projects.iter().find(|project| project.id == *id)
    }

    pub fn api_key_bitwarden_project(&self) -> Option<&str> {
        let dialog = &self.features.shell.api_keys.dialog;
        dialog
            .picked_bitwarden_project
            .as_deref()
            .or_else(|| non_empty(&self.api_key_project()?.vault_project_id))
            .or_else(|| non_empty(&self.features.settings.vault_status.default_project_id))
    }

    pub fn api_key_shared_with(&self) -> Vec<&str> {
        let Some(shared) = self.api_key_bitwarden_project() else {
            return Vec::new();
        };
        let fallback = non_empty(&self.features.settings.vault_status.default_project_id);
        let project_id = &self.features.shell.api_keys.dialog.project_id;
        self.projects
            .iter()
            .filter(|project| project.id != *project_id)
            .filter(|project| match non_empty(&project.vault_project_id) {
                Some(linked) => linked == shared,
                None => !project.vault_secret_keys.is_empty() && fallback == Some(shared),
            })
            .map(|project| project.name.as_str())
            .collect()
    }

    pub fn is_changing_api_key(&self, project_id: &str, key: &str) -> bool {
        self.is_loading(put_key(project_id, key))
            || self.is_loading(VaultCommand::RemoveProjectSecret {
                project_id: project_id.to_string(),
                key: key.to_string(),
            })
    }

    pub fn is_saving_api_key(&self) -> bool {
        let dialog = &self.features.shell.api_keys.dialog;
        self.is_loading(put_key(&dialog.project_id, &dialog.name))
    }

    fn current_project_id(&self) -> Option<String> {
        let known = |id: &&str| self.projects.iter().any(|project| project.id == *id);
        self.inspector_task_id
            .as_deref()
            .or(self.paused_card_task_id.as_deref())
            .and_then(|id| self.task_by_id(id))
            .and_then(|task| task.project_id.as_deref())
            .filter(known)
            .or_else(|| self.selected_project.as_deref().filter(known))
            .or_else(|| self.chat.as_ref()?.project_id.as_deref().filter(known))
            .or_else(|| self.projects.first().map(|project| project.id.as_str()))
            .map(str::to_string)
    }

    pub(crate) fn load_project_secrets(&mut self, project_id: &str) {
        self.enqueue(VaultCommand::ProjectSecrets {
            project_id: project_id.to_string(),
        });
    }

    pub(crate) fn reload_api_keys(&mut self) {
        if let Some(Some(project_id)) = self.features.shell.project_editor.clone() {
            self.load_project_secrets(&project_id);
        }
        if self.features.shell.api_keys.dialog.open
            && self.features.settings.vault_status.configured
        {
            self.enqueue(VaultCommand::ListProjects {});
        }
    }

    pub(crate) fn apply_api_key(&mut self, action: ApiKeyAction) -> Option<BackendEffect> {
        match action {
            ApiKeyAction::Open { project_id, key } => self.open_api_key_dialog(project_id, key),
            ApiKeyAction::Close => {
                self.dismiss_api_key_dialog();
            }
            ApiKeyAction::SelectProject(id) => {
                if !self.is_saving_api_key() {
                    let dialog = &mut self.features.shell.api_keys.dialog;
                    if !dialog.name_fixed {
                        dialog.project_id = id;
                        dialog.picked_bitwarden_project = None;
                        dialog.edited_target();
                    }
                }
            }
            ApiKeyAction::SelectBitwardenProject(id) => {
                if !self.is_saving_api_key() {
                    let dialog = &mut self.features.shell.api_keys.dialog;
                    dialog.picked_bitwarden_project = Some(id);
                    dialog.edited_target();
                }
            }
            ApiKeyAction::ToggleReveal => {
                let dialog = &mut self.features.shell.api_keys.dialog;
                dialog.revealed = !dialog.revealed;
            }
            ApiKeyAction::Submit => return self.submit_api_key(),
            ApiKeyAction::UseExisting => {
                let dialog = &self.features.shell.api_keys.dialog;
                if !dialog.open || !dialog.conflict || self.is_saving_api_key() {
                    return None;
                }
                let effect = self.put_api_key(None, false)?;
                self.features.shell.api_keys.dialog.wipe();
                return Some(effect);
            }
            ApiKeyAction::Allow { project_id, key } => {
                if self.is_changing_api_key(&project_id, &key) {
                    return None;
                }
                return self.request(VaultCommand::PutProjectSecret {
                    project_id,
                    key,
                    body: PutProjectSecretReq::default(),
                });
            }
            ApiKeyAction::Remove { project_id, key } => {
                if self.is_changing_api_key(&project_id, &key) {
                    return None;
                }
                return self.request(VaultCommand::RemoveProjectSecret { project_id, key });
            }
        }
        None
    }

    fn open_api_key_dialog(&mut self, project_id: Option<String>, key: Option<String>) {
        if self.features.shell.api_keys.dialog.open {
            return;
        }
        let Some(project_id) = project_id.or_else(|| self.current_project_id()) else {
            self.set_error_toast_no_autofix("Add a project before adding an API key");
            return;
        };
        let listed = key.as_deref().and_then(|key| {
            let secrets = &self.project_secrets(&project_id)?.secrets;
            secrets.iter().find(|secret| secret.key == key)
        });
        let replacing = key.is_some()
            && listed.is_none_or(|secret| secret.source != ProjectSecretSource::Missing);
        self.features.shell.api_keys.dialog = ApiKeyDialog {
            open: true,
            project_id,
            name_fixed: key.is_some(),
            name: key.unwrap_or_default(),
            replacing,
            ..ApiKeyDialog::default()
        };
        self.enqueue(VaultCommand::Status {});
        if self.features.settings.vault_status.configured {
            self.enqueue(VaultCommand::ListProjects {});
        }
    }

    pub(crate) fn close_api_key_dialog(&mut self) {
        let dialog = &mut self.features.shell.api_keys.dialog;
        dialog.open = false;
        dialog.wipe();
    }

    pub(crate) fn dismiss_api_key_dialog(&mut self) -> bool {
        let open = self.features.shell.api_keys.dialog.open;
        if open && !self.is_saving_api_key() {
            self.close_api_key_dialog();
        }
        open
    }

    pub(crate) fn type_in_api_key_field(&mut self, field: &str, text: String) -> bool {
        if !field.starts_with(API_KEY_FIELD) {
            return false;
        }
        let dialog = &mut self.features.shell.api_keys.dialog;
        if !dialog.open {
            return true;
        }
        match field {
            API_KEY_NAME if !dialog.name_fixed => {
                dialog.name = text
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() {
                            c.to_ascii_uppercase()
                        } else {
                            '_'
                        }
                    })
                    .collect();
                dialog.edited_target();
            }
            API_KEY_VALUE => {
                dialog.value = Typed(text);
                dialog.error = None;
            }
            _ => {}
        }
        true
    }

    fn submit_api_key(&mut self) -> Option<BackendEffect> {
        let dialog = &self.features.shell.api_keys.dialog;
        if !dialog.open
            || !self.features.settings.vault_status.configured
            || self.is_saving_api_key()
        {
            return None;
        }
        let replace = dialog.replacing || dialog.conflict;
        let problem = if dialog.name.is_empty() {
            Some("Enter a name.")
        } else if dialog.name.starts_with(|c: char| c.is_ascii_digit()) {
            Some("A name can't start with a number.")
        } else if dialog.value.0.trim().is_empty() {
            Some("Enter the value.")
        } else if self.api_key_bitwarden_project().is_none()
            && !self.features.settings.vault_projects.is_empty()
        {
            Some("Choose a Bitwarden project.")
        } else {
            None
        };
        if let Some(problem) = problem {
            self.features.shell.api_keys.dialog.error = Some(problem.to_string());
            return None;
        }
        let value = self.api_key_value().to_string();
        self.put_api_key(Some(value), replace)
    }

    fn put_api_key(&mut self, value: Option<String>, replace: bool) -> Option<BackendEffect> {
        let dialog = &self.features.shell.api_keys.dialog;
        let command = VaultCommand::PutProjectSecret {
            project_id: dialog.project_id.clone(),
            key: dialog.name.clone(),
            body: PutProjectSecretReq {
                value,
                replace,
                bitwarden_project_id: self.api_key_bitwarden_project().map(str::to_string),
            },
        };
        let effect = self.request(command);
        self.features.shell.api_keys.dialog.error = (effect.is_none()
            && !self.connection.is_live())
        .then(|| "Not saved: Roger isn't connected to its backend.".to_string());
        effect
    }

    pub(crate) fn receive_project_secrets(&mut self, project_id: &str, list: ProjectSecrets) {
        let lists = &mut self.features.shell.api_keys.listed;
        lists.insert(project_id.to_string(), list);
    }

    pub(crate) fn api_key_saved(&mut self, command: &VaultCommand) {
        let VaultCommand::PutProjectSecret {
            project_id,
            key,
            body,
        } = command
        else {
            return;
        };
        let dialog = &self.features.shell.api_keys.dialog;
        if dialog.open && dialog.project_id == *project_id && dialog.name == *key {
            self.close_api_key_dialog();
        }
        self.set_success_toast(if body.value.is_some() {
            format!("Saved {key} to Bitwarden")
        } else {
            format!("Allowed {key}")
        });
        self.api_keys_changed(project_id);
    }

    pub(crate) fn api_key_removed(&mut self, command: &VaultCommand) {
        let VaultCommand::RemoveProjectSecret { project_id, key } = command else {
            return;
        };
        let in_bitwarden = self.project_secrets(project_id).is_some_and(|list| {
            list.secrets
                .iter()
                .any(|secret| secret.key == *key && secret.source == ProjectSecretSource::Bitwarden)
        });
        self.set_success_toast(if in_bitwarden {
            format!("Removed {key}. Its value stays in Bitwarden.")
        } else {
            format!("Removed {key}")
        });
        self.api_keys_changed(project_id);
    }

    fn api_keys_changed(&mut self, project_id: &str) {
        self.load_project_secrets(project_id);
        self.enqueue(ProjectCommand::List {});
    }

    pub(crate) fn api_key_failed(&mut self, command: &VaultCommand, error: &ApiError) -> bool {
        match command {
            VaultCommand::PutProjectSecret {
                project_id,
                key,
                body,
            } => {
                let dialog = &mut self.features.shell.api_keys.dialog;
                if !dialog.open || dialog.project_id != *project_id || dialog.name != *key {
                    return false;
                }
                dialog.conflict =
                    error.status == Some(409) && !body.replace && body.value.is_some();
                if dialog.conflict {
                    dialog.error = None;
                } else {
                    dialog.wipe();
                    dialog.error = Some(error.message.clone());
                }
                true
            }
            VaultCommand::ProjectSecrets { .. } => true,
            VaultCommand::ListProjects {} => self.features.shell.api_keys.dialog.open,
            _ => false,
        }
    }
}
