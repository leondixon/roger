mod forms;
mod recorder;
mod replies;
#[cfg(test)]
mod tests;

pub use forms::{field, CLI_PATHS, CREDENTIALS};
pub use replies::status_label;

use crate::events::upsert_by_id;
use crate::logic::integrations::shortcuts::{
    find_shortcut_conflict, format_accelerator, normalize_accelerator, parse_accelerator,
    ShortcutAction, ShortcutBinding, ShortcutCommand, ShortcutConflict,
};
use crate::{AppState, BackendEffect};
use roger_core::{
    FallbackProfile, RecordTarget, SettingsAction, SettingsSection, ShellAction, UiAction,
};
use roger_protocol::{
    AgentUpdateOutcome, AgentUpdatesStatusResponse, AntigravityUsageResponse, DiscoveredMcpServer,
    ExternalIntegrationsStatus, IntegrationCheck, IntegrationsModelsResponse,
    IntegrationsStatusResponse, McpCommand, McpSetup, McpSignInSnapshot, McpSignInStatus,
    OrchRoutingFeedback, ProviderLimitsStatus, SettingsCommand, TaskCommand, WorkerCommand,
    WorkerSyncOutcome, WorkspaceTrust,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

const USAGE_POLL_MS: i64 = 5 * 60_000;
const AGENT_UPDATES_POLL_MS: i64 = 30 * 60_000;
const SIGN_IN_POLL_MS: i64 = 2_000;
const CLI_PATH_SETTLE_MS: i64 = 400;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsState {
    pub models: Option<IntegrationsModelsResponse>,
    pub integrations: Option<IntegrationsStatusResponse>,
    pub integration_tests: HashMap<String, IntegrationCheck>,
    pub external: Option<ExternalIntegrationsStatus>,
    pub provider_limits: Option<ProviderLimitsStatus>,
    pub claude_usage: Option<AntigravityUsageResponse>,
    pub antigravity_usage: Option<AntigravityUsageResponse>,
    pub agent_updates: Option<AgentUpdatesStatusResponse>,
    pub update_outcomes: Vec<AgentUpdateOutcome>,
    pub trusted_folders: Vec<WorkspaceTrust>,
    pub mcp_sign_ins: McpSignInSnapshot,
    pub mcp_setups: Vec<McpSetup>,
    pub discovered_mcp_servers: Vec<DiscoveredMcpServer>,
    /// A page the user must open to finish signing in.
    pub sign_in_url: Option<String>,
    pub routing_feedback: Vec<OrchRoutingFeedback>,
    pub worker_sync_results: Vec<WorkerSyncOutcome>,
    /// What the open Settings window holds that is not saved yet.
    pub draft: SettingsDraft,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsDraft {
    /// Which destructive button is waiting to be pressed again, such as `agent:<id>`.
    pub confirming: Option<String>,
    pub recording: Option<RecordTarget>,
    pub record_error: Option<String>,
    pub new_shortcut: Option<NewShortcut>,
    pub agent_error: Option<String>,
    pub mcp: McpForm,
    pub card_pending: bool,
    pub card_error: Option<String>,
    pub profile: FallbackProfile,
    pub naming_preset: bool,
    pub pair_without_sync: bool,
    pub pair_error: Option<String>,
    /// Secret fields shown in clear.
    pub revealed: Vec<String>,
    saving_credentials: bool,
    /// CLI paths as they were at the last look, to save one only when typing has stopped.
    settling_paths: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewShortcut {
    pub command: ShortcutCommand,
    pub keys: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct McpForm {
    pub json: bool,
    pub editing: Option<String>,
    /// `stdio`, `http` or `sse`; empty means `stdio`.
    pub transport: String,
    pub error: Option<String>,
}

impl AppState {
    pub(crate) fn apply_settings(&mut self, action: SettingsAction) -> Option<BackendEffect> {
        match action {
            SettingsAction::Patch(patch) => return self.patch_settings(patch),
            SettingsAction::RevokeApproval(id) => self.revoke_rule(&id),
            SettingsAction::RevokeProjectApprovals(id) => self.revoke_project_rules(&id),
            SettingsAction::SaveShortcut {
                id,
                keys,
                command,
                enabled,
            } => self.save_shortcut(id, &keys, &command, enabled),
            SettingsAction::RemoveShortcut(id) => {
                self.edit_prefs(|prefs| prefs.shortcuts.retain(|shortcut| shortcut.id != id));
            }
            SettingsAction::LoadUsage { refresh } => {
                self.enqueue(SettingsCommand::ClaudeUsage { refresh });
                return self.request(SettingsCommand::AntigravityUsage { refresh });
            }
            SettingsAction::LoadModels { refresh } => {
                return self.request(SettingsCommand::Models { refresh });
            }
            SettingsAction::Confirm(what) => self.features.settings.draft.confirming = what,
            SettingsAction::Record(target) => self.start_recording(target),
            SettingsAction::KeyPressed { key, modifiers } => {
                return self.record_key(key, modifiers);
            }
            SettingsAction::ShowShortcutForm(show) => self.show_shortcut_form(show),
            SettingsAction::SetShortcutCommand(command) => self.set_shortcut_command(command),
            SettingsAction::SaveNewShortcut => self.save_new_shortcut(),
            SettingsAction::SubmitAgent => return self.submit_agent(),
            SettingsAction::DeleteAgent(id) => {
                self.features.settings.draft.confirming = None;
                return self.request(SettingsCommand::DeleteAgent { id });
            }
            SettingsAction::EditMcp(id) => self.edit_mcp(&id),
            SettingsAction::ResetMcpForm => self.reset_mcp_form(),
            SettingsAction::SetMcpJson(json) => {
                let form = &mut self.features.settings.draft.mcp;
                form.json = json;
                form.error = None;
            }
            SettingsAction::SetMcpTransport(transport) => {
                self.features.settings.draft.mcp.transport = transport;
            }
            SettingsAction::SubmitMcp => return self.submit_mcp(),
            SettingsAction::ImportDiscovered(id) => return self.import_discovered(&id),
            SettingsAction::DeleteMcp(id) => {
                self.features.settings.draft.confirming = None;
                return self.request(McpCommand::DeleteServer { id });
            }
            SettingsAction::SetUpWithCard => return self.set_up_with_card(),
            SettingsAction::RefreshProviders => {
                self.enqueue(SettingsCommand::IntegrationsStatus {});
                self.enqueue(SettingsCommand::SetupStatus { refresh: true });
                return self.request(SettingsCommand::Models { refresh: true });
            }
            SettingsAction::SelectProfile(profile) => {
                self.features.settings.draft.profile = profile;
            }
            SettingsAction::NamePreset(naming) => {
                self.features.settings.draft.naming_preset = naming;
                self.clear_field(field::PRESET_NAME);
            }
            SettingsAction::DeletePreset(id) => return self.delete_preset(&id),
            SettingsAction::ClearRoutingFeedback => {
                self.features.settings.draft.confirming = None;
                return self.request(TaskCommand::ClearRoutingFeedback {});
            }
            SettingsAction::SetPairAutoSync(sync) => {
                self.features.settings.draft.pair_without_sync = !sync;
            }
            SettingsAction::PairWorker => return self.pair_worker(),
            SettingsAction::DeleteWorker(id) => {
                self.features.settings.draft.confirming = None;
                return self.request(WorkerCommand::Delete { id });
            }
            SettingsAction::ToggleReveal(id) => {
                crate::features::toggle(&mut self.features.settings.draft.revealed, id);
            }
            SettingsAction::SaveCredentials => return self.save_credentials(),
            SettingsAction::SaveCliPaths => self.save_cli_paths(),
        }
        None
    }

    fn clear_field(&mut self, id: &str) {
        self.apply_action_inner(UiAction::from(ShellAction::ClearField(id.to_string())));
    }

    /// Forgets everything typed or half done in Settings.
    pub(crate) fn reset_settings_draft(&mut self) {
        let profile = self.features.settings.draft.profile;
        self.features.settings.draft = SettingsDraft {
            profile,
            ..Default::default()
        };
        let fields = &mut self.features.shell.fields;
        fields.retain(|id, _| !id.starts_with(field::PREFIX));
    }

    /// A search shows rows from every section.
    pub(crate) fn load_every_settings_section(&mut self) {
        for section in SettingsSection::ALL {
            self.load_settings_section(section);
        }
    }

    pub(crate) fn save_cli_paths_before_closing(&mut self) {
        if self.settings_open {
            self.save_cli_paths();
        }
    }

    /// Reads what a section shows that the app does not keep up to date by itself.
    pub(crate) fn load_settings_section(&mut self, section: SettingsSection) {
        self.features.settings.draft.confirming = None;
        self.features.settings.draft.recording = None;
        match section {
            SettingsSection::General
            | SettingsSection::Shortcuts
            | SettingsSection::Approvals => {}
            SettingsSection::Agents => self.enqueue(SettingsCommand::ListAgents {}),
            SettingsSection::McpServers => {
                self.enqueue(McpCommand::ListServers {});
                self.enqueue(McpCommand::Discover {});
                self.enqueue(McpCommand::ListTrust {});
                self.enqueue(McpCommand::SignIns {});
            }
            SettingsSection::Providers => {
                self.enqueue(SettingsCommand::Models { refresh: false });
                self.enqueue(SettingsCommand::IntegrationsStatus {});
                self.enqueue(SettingsCommand::ProviderLimits {});
                self.enqueue(SettingsCommand::ClaudeUsage { refresh: false });
                self.enqueue(SettingsCommand::AntigravityUsage { refresh: false });
                self.enqueue(SettingsCommand::SetupStatus { refresh: false });
                self.enqueue(SettingsCommand::ListAgents {});
                self.enqueue(TaskCommand::ListRoutingFeedback {});
            }
            SettingsSection::Workers => self.enqueue(WorkerCommand::List {}),
            SettingsSection::Integrations => self.enqueue(SettingsCommand::ExternalStatus {}),
        }
    }

    pub(crate) fn patch_settings(&mut self, patch: Value) -> Option<BackendEffect> {
        if self.connection.is_demo() {
            self.apply_demo_patch(patch);
            return None;
        }
        self.request(SettingsCommand::Patch { patch })
    }

    /// The demo has no backend to save to, so the change is only kept on screen.
    fn apply_demo_patch(&mut self, patch: Value) {
        let settings = self.settings.clone().unwrap_or_default();
        let Ok(Value::Object(mut merged)) = serde_json::to_value(settings) else {
            return;
        };
        let Value::Object(changes) = patch else {
            return;
        };
        merged.extend(changes);
        if let Ok(settings) = serde_json::from_value(Value::Object(merged)) {
            self.apply_app_settings(settings);
        }
    }

    pub(crate) fn save_shortcut(
        &mut self,
        id: Option<String>,
        keys: &str,
        command: &str,
        enabled: bool,
    ) {
        let Ok(command) = serde_json::from_value(Value::from(command)) else {
            self.set_error_toast_no_autofix(format!("Unknown command {command}"));
            return;
        };
        if parse_accelerator(keys).is_none() {
            self.set_error_toast_no_autofix("Those keys can't be used as a shortcut");
            return;
        }
        let keys = normalize_accelerator(keys);
        let conflict = find_shortcut_conflict(&keys, &self.prefs.shortcuts, id.as_deref());
        // why: a disabled shortcut may share its keys until it is turned on.
        if let Some(conflict) = conflict.filter(|_| enabled) {
            let other = match conflict {
                ShortcutConflict::Custom(shortcut) => shortcut.action.label(),
                ShortcutConflict::Builtin(shortcut) => shortcut.label,
            };
            let shown = format_accelerator(&keys, cfg!(target_os = "macos"));
            let message = format!("{shown} is already used by {other}.");
            self.features.settings.draft.record_error = Some(message.clone());
            self.set_warning_toast(message);
            return;
        }
        let shortcut = ShortcutBinding {
            id: id.unwrap_or_else(|| format!("shortcut-{}", self.now_ms)),
            keys,
            action: ShortcutAction::Command { command },
            enabled,
        };
        self.edit_prefs(|prefs| upsert_by_id(&mut prefs.shortcuts, shortcut, |s| &s.id));
    }

    fn poll_settings_window(&mut self) {
        if !self.settings_open {
            return;
        }
        let browser = self.features.settings.external.as_ref();
        if browser.is_some_and(|status| status.browser.installing)
            && self.poll_due("browser-install", SIGN_IN_POLL_MS)
        {
            self.enqueue(SettingsCommand::ExternalStatus {});
        }
        if self.poll_due("cli-paths", CLI_PATH_SETTLE_MS) {
            self.save_settled_cli_paths();
        }
    }

    pub(crate) fn receive_mcp_setup(&mut self, setup: McpSetup) {
        upsert_by_id(&mut self.features.settings.mcp_setups, setup, |s| &s.id);
    }

    pub(crate) fn forget_mcp_setup(&mut self, id: &str) {
        let setups = &mut self.features.settings.mcp_setups;
        setups.retain(|setup| setup.id != id);
    }

    pub(crate) fn poll_settings(&mut self) {
        self.poll_settings_window();
        if self.poll_due("usage", USAGE_POLL_MS) {
            self.enqueue(SettingsCommand::ClaudeUsage { refresh: false });
            self.enqueue(SettingsCommand::AntigravityUsage { refresh: false });
        }
        if self.poll_due("agent-updates", AGENT_UPDATES_POLL_MS) {
            self.enqueue(SettingsCommand::AgentUpdates { refresh: false });
        }
        let servers = &self.features.settings.mcp_sign_ins.servers;
        let signing_in = servers
            .iter()
            .any(|server| server.status == McpSignInStatus::SigningIn);
        if signing_in && self.poll_due("mcp-sign-ins", SIGN_IN_POLL_MS) {
            self.enqueue(McpCommand::SignIns {});
        }
    }
}
