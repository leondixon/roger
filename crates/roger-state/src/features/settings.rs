use crate::events::upsert_by_id;
use crate::logic::integrations::shortcuts::{
    find_shortcut_conflict, normalize_accelerator, parse_accelerator, ShortcutAction,
    ShortcutBinding, ShortcutConflict,
};
use crate::{AppState, BackendEffect};
use roger_core::SettingsAction;
use roger_protocol::{
    AgentUpdateOutcome, AgentUpdatesStatusResponse, AntigravityUsageResponse, DiscoveredMcpServer,
    ExternalIntegrationsStatus, IntegrationCheck, IntegrationsModelsResponse,
    IntegrationsStatusResponse, McpCommand, McpSetup, McpSignInSnapshot, McpSignInStatus,
    OrchRoutingFeedback, ProviderLimitsStatus, SettingsCommand, WorkerSyncOutcome, WorkspaceTrust,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

const USAGE_POLL_MS: i64 = 5 * 60_000;
const AGENT_UPDATES_POLL_MS: i64 = 30 * 60_000;
const SIGN_IN_POLL_MS: i64 = 2_000;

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
        }
        None
    }

    pub(crate) fn patch_settings(&mut self, patch: Value) -> Option<BackendEffect> {
        self.request(SettingsCommand::Patch { patch })
    }

    fn save_shortcut(&mut self, id: Option<String>, keys: &str, command: &str, enabled: bool) {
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
        if let Some(conflict) = conflict {
            let other = match conflict {
                ShortcutConflict::Custom(shortcut) => shortcut.action.label(),
                ShortcutConflict::Builtin(shortcut) => shortcut.label,
            };
            self.set_warning_toast(format!("Those keys already run {other}"));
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

    pub(crate) fn receive_mcp_setup(&mut self, setup: McpSetup) {
        upsert_by_id(&mut self.features.settings.mcp_setups, setup, |s| &s.id);
    }

    pub(crate) fn forget_mcp_setup(&mut self, id: &str) {
        let setups = &mut self.features.settings.mcp_setups;
        setups.retain(|setup| setup.id != id);
    }

    pub(crate) fn poll_settings(&mut self) {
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
