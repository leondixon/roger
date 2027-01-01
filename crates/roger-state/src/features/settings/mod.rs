mod forms;
pub mod hub;
mod models;
mod recorder;
mod replies;
mod transfer;

pub use forms::{
    effective_worker_max_slots, field, NumberSetting, CLI_PATHS, CREDENTIALS, NUMBERS,
};
pub use hub::{
    format_last_seen, hub_check_delay_secs, HubBusy, HubEvent, HubState, HubStatus, HubStatusTone,
    ACTION_AWAY_DISMISS as HUB_ACTION_AWAY_DISMISS,
    ACTION_AWAY_START_LOCAL as HUB_ACTION_AWAY_START_LOCAL, ACTION_CONNECT as HUB_ACTION_CONNECT,
    ACTION_CONNECT_OPEN as HUB_ACTION_CONNECT_OPEN, ACTION_DISCONNECT as HUB_ACTION_DISCONNECT,
    ACTION_MEMBER_PAIR_TOGGLE as HUB_ACTION_MEMBER_PAIR_TOGGLE,
    ACTION_SETUP_CLOSE as HUB_ACTION_SETUP_CLOSE, ACTION_SETUP_OPEN as HUB_ACTION_SETUP_OPEN,
    ACTION_SETUP_SUBMIT as HUB_ACTION_SETUP_SUBMIT,
    ACTION_SETUP_TOGGLE_PROJECT_WORK as HUB_ACTION_SETUP_TOGGLE_PROJECT_WORK,
    ACTION_STOP_SETUP as HUB_ACTION_STOP_SETUP, ACTION_TEST as HUB_ACTION_TEST,
    HUB_CHECK_INTERVAL_SECS, HUB_CHECK_MAX_BACKOFF_SECS,
};
pub(crate) use models::picked;
pub use models::{fallback_key, ProviderModel};
pub use recorder::command_name;
pub use replies::{catch_up_summary, status_label, worker_status_line};
pub use transfer::{
    TransferPhase, TransferView, ACTION_TRANSFER_CANCEL, ACTION_TRANSFER_CHECK,
    ACTION_TRANSFER_CONFIRM, ACTION_TRANSFER_DEMO_NEXT, ACTION_TRANSFER_DISMISS,
    ACTION_TRANSFER_PICK, ACTION_TRANSFER_SAVE,
};

use crate::events::upsert_by_id;
use crate::logic::integrations::shortcuts::{
    find_shortcut_conflict, format_accelerator, normalize_accelerator, parse_accelerator,
    ShortcutAction, ShortcutBinding, ShortcutCommand, ShortcutConflict,
};
use crate::{AppState, BackendEffect};
use roger_core::{
    AppUpdateState, FallbackProfile, NativeAction, RecordTarget, SettingsAction, SettingsSection,
    ShellAction, UiAction,
};
use roger_protocol::{
    PairingCodeResponse, PhoneApp,
    AgentUpdateOutcome, AgentUpdatesStatusResponse, AntigravityUsageResponse, DiscoveredMcpServer,
    ExternalIntegrationsStatus, IntegrationCheck, IntegrationsModelsResponse,
    IntegrationsStatusResponse, McpCommand, McpSetup, McpSignInSnapshot, OrchRoutingFeedback,
    ProviderLimitsStatus, RunCommand, SettingsCommand, TaskCommand, TerminalCard,
    TerminalCardStatus, VaultCard, VaultCardStatus, VaultCommand, VaultProjectSummary, VaultStatus,
    VaultTestResponse, WorkerCommand, WorkerGithubTokenView, WorkerPairCard, WorkerSyncOutcome,
    WorkspaceTrust,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};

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
    pub worker_pair_cards: Vec<WorkerPairCard>,
    pub terminal_cards: Vec<TerminalCard>,
    pub vault_cards: Vec<VaultCard>,
    pub vault_status: VaultStatus,
    pub vault_projects: Vec<VaultProjectSummary>,
    pub vault_test: Option<VaultTestResponse>,
    pub vault_busy: bool,
    pub vault_error: Option<String>,
    pub discovered_mcp_servers: Vec<DiscoveredMcpServer>,
    pub sign_in_url: Option<String>,
    pub routing_feedback: Vec<OrchRoutingFeedback>,
    pub worker_sync_results: Vec<WorkerSyncOutcome>,
    pub worker_github_tokens: Vec<WorkerGithubTokenView>,
    pub hub: HubState,
    pub phone_app: Option<PhoneApp>,
    pub mac_pairing: Option<PairingCodeResponse>,
    pub transfer: TransferView,
    pub draft: SettingsDraft,
    checking_update: bool,
    refreshing_models: bool,
    refreshing_external: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FormError {
    Invalid(String),
    Failed(String),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsDraft {
    pub confirming: Option<String>,
    pub recording: Option<RecordTarget>,
    pub record_error: Option<String>,
    pub new_shortcut: Option<NewShortcut>,
    pub agent_error: Option<FormError>,
    pub mcp: McpForm,
    pub card_pending: bool,
    pub card_error: Option<FormError>,
    pub profile: FallbackProfile,
    pub naming_preset: bool,
    pub selected_preset: Option<String>,
    pub pair_without_sync: bool,
    pub expanded_workers: BTreeSet<String>,
    pub pair_error: Option<FormError>,
    pub github_token_error: Option<String>,
    pub revealed: Vec<String>,
    saving_credentials: bool,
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
    pub transport: String,
    pub error: Option<FormError>,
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
            SettingsAction::ShowShortcutForm(show) => return self.show_shortcut_form(show),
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
            SettingsAction::RefreshIntegrations => {
                self.features.settings.refreshing_external = true;
                self.enqueue(VaultCommand::Status {});
                return self.request(SettingsCommand::ExternalStatus {});
            }
            SettingsAction::RefreshProviders => {
                self.features.settings.refreshing_models = true;
                self.enqueue(SettingsCommand::IntegrationsStatus {});
                self.enqueue(SettingsCommand::SetupStatus { refresh: true });
                return self.request(SettingsCommand::Models { refresh: true });
            }
            SettingsAction::SelectProfile(profile) => {
                self.features.settings.draft.profile = profile;
            }
            SettingsAction::PickTier { profile, pick } => {
                return self.pick_tier(profile, &pick);
            }
            SettingsAction::ResetFallback(profile) => return self.reset_fallback(profile),
            SettingsAction::PickModelFamily { agent, family } => {
                return self.pick_model_family(&agent, &family);
            }
            SettingsAction::PickModelEffort { agent, effort } => {
                return self.pick_model_effort(&agent, &effort);
            }
            SettingsAction::ApplyPreset(id) => return self.apply_preset(&id),
            SettingsAction::SavePreset => return self.save_preset(),
            SettingsAction::UpdatePreset(id) => return self.update_preset(&id),
            SettingsAction::NamePreset(naming) => {
                self.features.settings.draft.naming_preset = naming;
                self.clear_field(field::PRESET_NAME);
            }
            SettingsAction::DeletePreset(id) => return self.delete_preset(&id),
            SettingsAction::ClearRoutingFeedback => {
                self.features.settings.draft.confirming = None;
                return self.request(TaskCommand::ClearRoutingFeedback {});
            }
            SettingsAction::ResetBuiltinWorkType(slug) => {
                let mut overrides = self
                    .settings
                    .as_ref()
                    .map(|s| s.work_type_index_overrides.clone())
                    .unwrap_or_default();
                if overrides.reset_builtin(&slug) {
                    if let Ok(value) = serde_json::to_value(&overrides) {
                        return self.patch_settings(serde_json::json!({
                            "work_type_index_overrides": value
                        }));
                    }
                }
            }
            SettingsAction::SetPairAutoSync(sync) => {
                self.features.settings.draft.pair_without_sync = !sync;
            }
            SettingsAction::ToggleWorkerExpanded(id) => {
                let expanded = &mut self.features.settings.draft.expanded_workers;
                if !expanded.remove(&id) {
                    expanded.insert(id);
                }
            }
            SettingsAction::PairWorker if self.hub_transfer_locked() => {}
            SettingsAction::PairWorker => return self.pair_worker(),
            SettingsAction::UpdateBusyWorker { .. } | SettingsAction::DeleteWorker(_)
                if self.hub_transfer_locked() =>
            {
                self.features.settings.draft.confirming = None;
            }
            SettingsAction::UpdateBusyWorker { id, force } => {
                self.features.settings.draft.confirming = None;
                return self.request(if force {
                    WorkerCommand::ForceUpgrade { id }
                } else {
                    WorkerCommand::UpgradeWhenIdle { id }
                });
            }
            SettingsAction::DeleteWorker(id) => {
                self.features.settings.draft.confirming = None;
                return self.request(WorkerCommand::Delete { id });
            }
            SettingsAction::PickAgentModel(model) => {
                let fields = &mut self.features.shell.fields;
                fields.insert(forms::field::AGENT_MODEL.to_string(), model);
            }
            SettingsAction::ToggleReveal(id) => {
                crate::features::toggle(&mut self.features.settings.draft.revealed, id);
            }
            SettingsAction::SaveCredentials => return self.save_credentials(),
            SettingsAction::SaveVaultConfig => return self.save_vault_config(),
            SettingsAction::ClearVaultConfig => return self.clear_vault_config(),
            SettingsAction::TestVaultConnection => return self.test_vault_connection(),
            SettingsAction::RefreshMcp => {
                self.load_settings_section(SettingsSection::McpServers);
            }
            SettingsAction::CheckForUpdate => {
                self.features.settings.checking_update = true;
                return Some(BackendEffect::Native(NativeAction::CheckForUpdate));
            }
            SettingsAction::SaveTypedFields => {
                self.save_cli_paths();
                self.save_text_fields();
                self.save_numbers();
            }
            SettingsAction::FocusSetting(id) => {
                self.settings_search_text.clear();
                return Some(BackendEffect::Ui(roger_core::UiCommand::Focus { id }));
            }
        }
        None
    }

    fn clear_field(&mut self, id: &str) {
        self.apply_action_inner(UiAction::from(ShellAction::ClearField(id.to_string())));
    }

    pub(crate) fn reset_settings_draft(&mut self) {
        let profile = self.features.settings.draft.profile;
        self.features.settings.draft = SettingsDraft {
            profile,
            ..Default::default()
        };
        let fields = &mut self.features.shell.fields;
        fields.retain(|id, _| {
            !id.starts_with(field::PREFIX) && id != field::NODE_ROUTING_INSTRUCTIONS
        });
    }

    pub(crate) fn settle_update_check(&mut self) {
        let Some(update) = &self.native.app_update else {
            return;
        };
        if !self.features.settings.checking_update {
            return;
        }
        match update.state {
            AppUpdateState::UpToDate => {
                let message = format!("Roger {} is up to date", update.current_version);
                self.set_success_toast(message);
            }
            AppUpdateState::Error => {
                let error = update.error.clone();
                self.set_error_toast_no_autofix(
                    error.unwrap_or_else(|| "Update check failed".to_string()),
                );
            }
            AppUpdateState::Checking => return,
            _ => {}
        }
        self.features.settings.checking_update = false;
    }

    pub fn settings_dirty(&self) -> bool {
        let typed = |id: &&str| !self.field_text(id).trim().is_empty();
        let mcp = &self.features.settings.draft.mcp;
        field::AGENT.iter().any(typed)
            || mcp.editing.is_some()
            || field::MCP.iter().any(typed)
            || CREDENTIALS
                .iter()
                .any(|(id, _)| self.settings_field_changed(id))
    }

    pub fn settings_submitting(&self) -> bool {
        self.features.settings.draft.saving_credentials
            || self.is_loading(SettingsCommand::CreateAgent {
                body: Default::default(),
            })
            || self.is_loading(SettingsCommand::DeleteAgent { id: String::new() })
            || self.is_loading(McpCommand::CreateServer {
                body: Default::default(),
            })
            || self.is_loading(McpCommand::Import {
                payload: Default::default(),
            })
            || self.is_loading(McpCommand::DeleteServer { id: String::new() })
    }

    pub fn saving_credentials(&self) -> bool {
        self.features.settings.draft.saving_credentials
    }

    pub(crate) fn load_every_settings_section(&mut self) {
        for section in SettingsSection::ALL {
            self.load_settings_section(section);
        }
    }

    pub(crate) fn save_cli_paths_before_closing(&mut self) {
        if self.settings_open {
            self.save_cli_paths();
            self.save_text_fields();
            self.save_numbers();
        }
    }

    pub(crate) fn load_settings_section(&mut self, section: SettingsSection) {
        self.features.settings.draft.confirming = None;
        self.features.settings.draft.recording = None;
        match section {
            SettingsSection::General | SettingsSection::Shortcuts | SettingsSection::Approvals => {}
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
            SettingsSection::Workers => {
                self.enqueue(WorkerCommand::List {});
                self.enqueue(roger_protocol::HubCommand::Workers {});
                self.enqueue(WorkerCommand::ListGithubTokens {});
                self.load_hub_devices();
                self.load_hub_update();
            }
            SettingsSection::Integrations => {
                self.enqueue(SettingsCommand::ExternalStatus {});
                self.enqueue(VaultCommand::Status {});
            }
        }
    }

    pub(crate) fn patch_settings(&mut self, patch: Value) -> Option<BackendEffect> {
        if self.connection.is_demo() {
            self.apply_demo_patch(patch);
            return None;
        }
        self.request(SettingsCommand::Patch { patch })
    }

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
        // why: a disabled shortcut may share its keys until it is turned on.
        let conflict = enabled
            .then(|| self.shortcut_conflict(&keys, id.as_deref()))
            .flatten();
        if let Some(message) = conflict {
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

    pub(crate) fn shortcut_conflict(&self, keys: &str, id: Option<&str>) -> Option<String> {
        let other = match find_shortcut_conflict(keys, &self.prefs.shortcuts, id)? {
            ShortcutConflict::Custom(shortcut) => shortcut.action.label(),
            ShortcutConflict::Builtin(shortcut) => shortcut.label,
        };
        let shown = format_accelerator(keys, cfg!(target_os = "macos"));
        Some(format!("{shown} is already used by {other}."))
    }

    fn poll_settings_window(&mut self) {
        if !self.settings_open {
            return;
        }
        if self.settings_section == SettingsSection::Workers
            && self.features.shell.project_editor.is_none()
        {
            if let Some(path) = self.native.picked_directory.take() {
                self.features
                    .shell
                    .fields
                    .insert(field::PROJECTS_ROOT.to_string(), path);
            }
        }
        let browser = self.features.settings.external.as_ref();
        if browser.is_some_and(|status| status.browser.installing)
            && self.poll_due("browser-install", SIGN_IN_POLL_MS)
        {
            self.enqueue(SettingsCommand::ExternalStatus {});
        }
        if self.poll_due("cli-paths", CLI_PATH_SETTLE_MS) {
            self.save_settled_cli_paths();
            self.save_settled_text_fields();
            self.save_settled_numbers();
        }
    }

    pub(crate) fn receive_mcp_setup(&mut self, setup: McpSetup) {
        upsert_by_id(&mut self.features.settings.mcp_setups, setup, |s| &s.id);
    }

    pub(crate) fn forget_mcp_setup(&mut self, id: &str) {
        let setups = &mut self.features.settings.mcp_setups;
        setups.retain(|setup| setup.id != id);
        self.forget_mcp_card(id);
    }

    pub(crate) fn receive_worker_pair_card(&mut self, card: WorkerPairCard) {
        upsert_by_id(
            &mut self.features.settings.worker_pair_cards,
            card,
            |c| &c.id,
        );
    }

    pub(crate) fn forget_worker_pair_card(&mut self, id: &str) {
        let cards = &mut self.features.settings.worker_pair_cards;
        cards.retain(|card| card.id != id);
        self.forget_worker_pair_draft(id);
    }

    pub(crate) fn receive_terminal_card(&mut self, card: TerminalCard) {
        let existed = self.terminal_card(&card.id).is_some();
        let previous_terminal = self
            .terminal_card(&card.id)
            .and_then(crate::features::cards::terminal::terminal_card_session_id)
            .map(str::to_string);
        let next_terminal = crate::features::cards::terminal::terminal_card_session_id(&card)
            .map(str::to_string);
        let ended = matches!(card.state, TerminalCardStatus::Ended { .. });
        let is_agent = card.origin == roger_protocol::TerminalCardOrigin::Agent;
        let source_task_id = card.source_task_id.clone();
        let card_id = card.id.clone();
        upsert_by_id(&mut self.features.settings.terminal_cards, card, |c| &c.id);
        self.clear_terminal_card_busy(&card_id);
        if !existed
            && is_agent
            && source_task_id.is_some()
            && self.features.cards.pending_terminal_task_id == source_task_id
        {
            self.features.cards.pending_terminal_task_id = None;
            self.select_terminal_card(&card_id);
        }
        match (previous_terminal, next_terminal) {
            (Some(old_id), Some(new_id)) => {
                if old_id != new_id {
                    self.forget_terminal(&old_id);
                }
                self.open_terminal(&new_id);
                if self
                    .features
                    .terminal
                    .sessions
                    .get(&new_id)
                    .is_some_and(|s| !s.loaded)
                    && !self.is_loading(RunCommand::TerminalBuffer { id: new_id.clone() })
                {
                    self.enqueue(RunCommand::TerminalBuffer { id: new_id });
                }
            }
            (None, Some(new_id)) => {
                self.open_terminal(&new_id);
                if self
                    .features
                    .terminal
                    .sessions
                    .get(&new_id)
                    .is_some_and(|s| !s.loaded)
                    && !self.is_loading(RunCommand::TerminalBuffer { id: new_id.clone() })
                {
                    self.enqueue(RunCommand::TerminalBuffer { id: new_id });
                }
            }
            (Some(old_id), None) if ended => {
                self.forget_terminal(&old_id);
            }
            _ => {}
        }
    }

    pub(crate) fn forget_terminal_card(&mut self, id: &str) {
        let old_terminal = self
            .terminal_card(id)
            .and_then(crate::features::cards::terminal::terminal_card_session_id)
            .map(str::to_string);
        self.leave_terminal_tab(id);
        let cards = &mut self.features.settings.terminal_cards;
        cards.retain(|card| card.id != id);
        self.forget_action_terminal(id);
        self.forget_terminal_card_draft(id);
        if let Some(terminal_id) = old_terminal {
            self.forget_terminal(&terminal_id);
        }
    }

    pub(crate) fn receive_vault_card(&mut self, card: VaultCard) {
        if card.status == VaultCardStatus::Pending {
            upsert_by_id(&mut self.features.settings.vault_cards, card, |c| &c.id);
            self.enqueue(VaultCommand::Status {});
        } else {
            self.forget_vault_card(&card.id);
        }
    }

    pub(crate) fn forget_vault_card(&mut self, id: &str) {
        let cards = &mut self.features.settings.vault_cards;
        cards.retain(|card| card.id != id);
        self.forget_vault_card_draft(id);
    }

    pub(crate) fn poll_settings(&mut self) {
        self.poll_settings_window();
        self.poll_hub_update();
        if self.poll_due("usage", USAGE_POLL_MS) {
            self.enqueue(SettingsCommand::ClaudeUsage { refresh: false });
            self.enqueue(SettingsCommand::AntigravityUsage { refresh: false });
        }
        if self.poll_due("agent-updates", AGENT_UPDATES_POLL_MS) {
            self.enqueue(SettingsCommand::AgentUpdates { refresh: false });
        }
        let has_workspace = self.features.settings.mcp_sign_ins.workspace_dir.is_some();
        if has_workspace && self.poll_due("mcp-sign-ins", SIGN_IN_POLL_MS) {
            self.enqueue(McpCommand::SignIns {});
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_protocol::{ApiCommand, PatchWorkerReq, WorkerNodeView, WorkerTelemetry};

    fn test_worker(id: &str, name: &str, max_slots: u32, max_slots_override: Option<u32>) -> WorkerNodeView {
        WorkerNodeView {
            id: id.to_string(),
            name: name.to_string(),
            max_slots_override,
            telemetry: WorkerTelemetry {
                max_slots,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn worker_updates(state: &mut AppState) -> Vec<(String, PatchWorkerReq)> {
        state
            .take_effects()
            .into_iter()
            .filter_map(|effect| match effect {
                BackendEffect::Api(api) => match *api {
                    ApiCommand::Worker(WorkerCommand::Update { id, body }) => Some((id, body)),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    #[test]
    fn save_numbers_dispatches_clamped_worker_max_slots_override() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.workers = vec![test_worker("w1", "Mac Mini", 4, None)];
        let field_id = field::worker_max_slots("w1");

        state
            .features
            .shell
            .fields
            .insert(field_id.clone(), "8".to_string());
        state.apply_action(SettingsAction::SaveTypedFields.into());
        assert_eq!(
            worker_updates(&mut state),
            vec![(
                "w1".to_string(),
                PatchWorkerReq {
                    max_slots_override: Some(Some(8)),
                    ..Default::default()
                },
            )]
        );
        assert_eq!(state.field_text(&field_id), "8");

        state
            .features
            .shell
            .fields
            .insert(field_id.clone(), "99".to_string());
        state.apply_action(SettingsAction::SaveTypedFields.into());
        assert_eq!(
            worker_updates(&mut state),
            vec![(
                "w1".to_string(),
                PatchWorkerReq {
                    max_slots_override: Some(Some(32)),
                    ..Default::default()
                },
            )]
        );
        assert_eq!(state.field_text(&field_id), "32");

        state
            .features
            .shell
            .fields
            .insert(field_id.clone(), "0".to_string());
        state.apply_action(SettingsAction::SaveTypedFields.into());
        assert_eq!(
            worker_updates(&mut state),
            vec![(
                "w1".to_string(),
                PatchWorkerReq {
                    max_slots_override: Some(Some(1)),
                    ..Default::default()
                },
            )]
        );
        assert_eq!(state.field_text(&field_id), "1");

        state
            .features
            .shell
            .fields
            .insert(field_id.clone(), String::new());
        state.apply_action(SettingsAction::SaveTypedFields.into());
        assert!(worker_updates(&mut state).is_empty());

        state.workers[0].max_slots_override = Some(6);
        state
            .features
            .shell
            .fields
            .insert(field_id.clone(), "6".to_string());
        state.apply_action(SettingsAction::SaveTypedFields.into());
        assert!(worker_updates(&mut state).is_empty());

        state
            .features
            .shell
            .fields
            .insert(field_id.clone(), String::new());
        state.apply_action(SettingsAction::SaveTypedFields.into());
        assert_eq!(
            worker_updates(&mut state),
            vec![(
                "w1".to_string(),
                PatchWorkerReq {
                    max_slots_override: Some(None),
                    ..Default::default()
                },
            )]
        );
        assert_eq!(state.field_text(&field_id), "");
    }

    #[test]
    fn save_settled_numbers_dispatches_worker_max_slots_after_settling() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.workers = vec![test_worker("w1", "Mac Mini", 4, None)];
        let field_id = field::worker_max_slots("w1");

        state
            .features
            .shell
            .fields
            .insert(field_id.clone(), "12".to_string());
        state.save_settled_numbers();
        assert!(worker_updates(&mut state).is_empty());

        state.save_settled_numbers();
        assert_eq!(
            worker_updates(&mut state),
            vec![(
                "w1".to_string(),
                PatchWorkerReq {
                    max_slots_override: Some(Some(12)),
                    ..Default::default()
                },
            )]
        );

        state.workers[0].max_slots_override = Some(12);
        state
            .features
            .shell
            .fields
            .insert(field_id, String::new());
        state.save_settled_numbers();
        assert!(worker_updates(&mut state).is_empty());

        state.save_settled_numbers();
        assert_eq!(
            worker_updates(&mut state),
            vec![(
                "w1".to_string(),
                PatchWorkerReq {
                    max_slots_override: Some(None),
                    ..Default::default()
                },
            )]
        );
    }

    fn settings_patches(state: &mut AppState) -> Vec<Value> {
        state
            .take_effects()
            .into_iter()
            .filter_map(|effect| match effect {
                BackendEffect::Api(api) => match *api {
                    ApiCommand::Settings(SettingsCommand::Patch { patch }) => Some(patch),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    #[test]
    fn node_routing_instructions_persists_on_settle_and_close() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.settings = Some(roger_protocol::AppSettings {
            node_routing_instructions: "Initial rule".to_string(),
            ..Default::default()
        });
        assert_eq!(
            state.settings_field(field::NODE_ROUTING_INSTRUCTIONS),
            "Initial rule"
        );
        assert!(!state.settings_field_changed(field::NODE_ROUTING_INSTRUCTIONS));

        state.features.shell.fields.insert(
            field::NODE_ROUTING_INSTRUCTIONS.to_string(),
            "Route GPU work to Omarchy".to_string(),
        );
        assert_eq!(
            state.settings_field(field::NODE_ROUTING_INSTRUCTIONS),
            "Route GPU work to Omarchy"
        );
        assert!(state.settings_field_changed(field::NODE_ROUTING_INSTRUCTIONS));

        state.save_settled_text_fields();
        assert!(settings_patches(&mut state).is_empty());

        state.save_settled_text_fields();
        assert_eq!(
            settings_patches(&mut state),
            vec![serde_json::json!({
                "node_routing_instructions": "Route GPU work to Omarchy"
            })]
        );

        state.features.shell.fields.insert(
            field::NODE_ROUTING_INSTRUCTIONS.to_string(),
            "Prefer Linux for 3D builds".to_string(),
        );
        state.settings_open = true;
        state.save_cli_paths_before_closing();
        assert_eq!(
            settings_patches(&mut state),
            vec![serde_json::json!({
                "node_routing_instructions": "Prefer Linux for 3D builds"
            })]
        );
    }

    #[test]
    fn opening_workers_section_loads_github_tokens_and_replies_update_state() {
        use roger_protocol::{
            ApiResponse, SetWorkerProjectsRootReq, UpsertWorkerGithubTokenReq,
            WorkerGithubTokenStatus, WorkerGithubTokensResponse, WorkerReply,
        };

        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.load_settings_section(SettingsSection::Workers);
        let commands: Vec<WorkerCommand> = state
            .take_effects()
            .into_iter()
            .filter_map(|effect| match effect {
                BackendEffect::Api(api) => match *api {
                    ApiCommand::Worker(cmd) => Some(cmd),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        assert!(commands.iter().any(|c| matches!(c, WorkerCommand::List {})));
        assert!(commands
            .iter()
            .any(|c| matches!(c, WorkerCommand::ListGithubTokens {})));

        let token_view = WorkerGithubTokenView {
            owner: "acme".to_string(),
            expires_at: Some("2027-01-01T00:00:00Z".to_string()),
            updated_at: "2026-12-28T00:00:00Z".to_string(),
            inaccessible_repos: vec!["acme/secret".to_string()],
            status: WorkerGithubTokenStatus::Valid,
        };
        state.features.shell.fields.insert(
            field::GITHUB_TOKEN_OWNER.to_string(),
            "acme".to_string(),
        );
        state.features.shell.fields.insert(
            field::GITHUB_TOKEN_VALUE.to_string(),
            "github_pat_123".to_string(),
        );
        state.apply_response(
            &ApiCommand::Worker(WorkerCommand::UpsertGithubToken {
                body: UpsertWorkerGithubTokenReq {
                    owner: Some("acme".to_string()),
                    token: "github_pat_123".to_string(),
                },
            }),
            ApiResponse::Worker(WorkerReply::UpsertGithubToken(Box::new(
                WorkerGithubTokensResponse {
                    tokens: vec![token_view.clone()],
                },
            ))),
        );
        assert_eq!(state.features.settings.worker_github_tokens, vec![token_view]);
        assert_eq!(state.field_text(field::GITHUB_TOKEN_OWNER), "");
        assert_eq!(state.field_text(field::GITHUB_TOKEN_VALUE), "");

        state.apply_response(
            &ApiCommand::Worker(WorkerCommand::DeleteGithubToken {
                owner: "acme".to_string(),
            }),
            ApiResponse::Worker(WorkerReply::DeleteGithubToken(Box::new(
                WorkerGithubTokensResponse { tokens: Vec::new() },
            ))),
        );
        assert!(state.features.settings.worker_github_tokens.is_empty());

        let worker_field = field::worker_projects_root("w1");
        state
            .features
            .shell
            .fields
            .insert(worker_field.clone(), "~/work".to_string());
        state.apply_response(
            &ApiCommand::Worker(WorkerCommand::SetProjectsRoot {
                id: "w1".to_string(),
                body: SetWorkerProjectsRootReq {
                    projects_root: "~/work".to_string(),
                },
            }),
            ApiResponse::Worker(WorkerReply::SetProjectsRoot(Box::new(WorkerNodeView {
                id: "w1".to_string(),
                name: "Mac Mini".to_string(),
                ..Default::default()
            }))),
        );
        assert!(!state.features.shell.fields.contains_key(&worker_field));
    }
}
