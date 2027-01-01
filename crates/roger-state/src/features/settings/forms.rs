use super::{FormError, McpForm};
use crate::logic::integrations::model_presets::delete_custom_preset;
use crate::{AppState, BackendEffect};
use roger_core::UiCommand;
use roger_protocol::{
    CreateMcpSetupBody, McpCommand, McpServerConfig, PatchWorkerReq, SettingsCommand,
    UpsertAgentReq, UpsertMcpServerReq, VaultCommand, VaultConfigUpdateReq, WorkerCommand,
    WorkerNodeView, WorkerPairReq,
};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

pub mod field {
    pub const PREFIX: &str = "settings-field-";
    pub const AGENT_ID: &str = "settings-field-agent-id";
    pub const AGENT_NAME: &str = "settings-field-agent-name";
    pub const AGENT_COMMAND: &str = "settings-field-agent-command";
    pub const AGENT_ARGS: &str = "settings-field-agent-args";
    pub const AGENT_MODEL: &str = "settings-field-agent-model";
    pub const AGENT_DESCRIPTION: &str = "settings-field-agent-description";
    pub const AGENT: [&str; 6] = [
        AGENT_ID,
        AGENT_NAME,
        AGENT_COMMAND,
        AGENT_ARGS,
        AGENT_MODEL,
        AGENT_DESCRIPTION,
    ];
    pub const MCP_ID: &str = "settings-field-mcp-id";
    pub const MCP_NAME: &str = "settings-field-mcp-name";
    pub const MCP_COMMAND: &str = "settings-field-mcp-command";
    pub const MCP_ARGS: &str = "settings-field-mcp-args";
    pub const MCP_ENV: &str = "settings-field-mcp-env";
    pub const MCP_URL: &str = "settings-field-mcp-url";
    pub const MCP_HEADERS: &str = "settings-field-mcp-headers";
    pub const MCP_DESCRIPTION: &str = "settings-field-mcp-description";
    pub const MCP_JSON: &str = "settings-field-mcp-json";
    pub const MCP: [&str; 9] = [
        MCP_ID,
        MCP_NAME,
        MCP_COMMAND,
        MCP_ARGS,
        MCP_ENV,
        MCP_URL,
        MCP_HEADERS,
        MCP_DESCRIPTION,
        MCP_JSON,
    ];
    pub const MCP_CARD: &str = "settings-field-mcp-card";
    pub const PRESET_NAME: &str = "settings-field-preset-name";
    pub const WORKER_NAME: &str = "settings-field-worker-name";
    pub const WORKER_URL: &str = "settings-field-worker-url";
    pub const WORKER_TOKEN: &str = "settings-field-worker-token";
    pub const WORKER_MAX_SLOTS_PREFIX: &str = "settings-field-worker-max-slots-";
    pub const WORKER_PROJECTS_ROOT_PREFIX: &str = "settings-field-worker-projects-root-";
    pub const PROJECTS_ROOT: &str = "settings-field-projects-root";
    pub const GITHUB_TOKEN_OWNER: &str = "settings-field-github-token-owner";
    pub const GITHUB_TOKEN_VALUE: &str = "settings-field-github-token-value";
    pub const WORKER: [&str; 3] = [WORKER_NAME, WORKER_URL, WORKER_TOKEN];

    pub fn worker_max_slots(id: &str) -> String {
        format!("{WORKER_MAX_SLOTS_PREFIX}{id}")
    }

    pub fn worker_projects_root(id: &str) -> String {
        format!("{WORKER_PROJECTS_ROOT_PREFIX}{id}")
    }
    pub const HUB_ADDRESS: &str = "settings-field-hub-address";
    pub const HUB_TOKEN: &str = "settings-field-hub-token";
    pub const HUB_SETUP_NAME: &str = "settings-field-hub-setup-name";
    pub const LINEAR_KEY: &str = "settings-field-linear-key";
    pub const SLACK_TOKEN: &str = "settings-field-slack-token";
    pub const BWS_ACCESS_TOKEN: &str = "settings-field-bws-access-token";
    pub const BWS_DEFAULT_PROJECT_ID: &str = "settings-field-bws-default-project-id";
    pub const ANTIGRAVITY_PATH: &str = "settings-field-antigravity-path";
    pub const CLAUDE_PATH: &str = "settings-field-claude-path";
    pub const CPU_CAP: &str = "settings-field-cpu-cap";
    pub const GPU_CAP: &str = "settings-field-gpu-cap";
    pub const RAM_CAP: &str = "settings-field-ram-cap";
    pub const MAX_THREADS: &str = "settings-field-max-threads";
    pub const MAX_BUILDS: &str = "settings-field-max-builds";
    pub const SLEEP_IDLE: &str = "settings-field-sleep-idle";
    pub const NODE_ROUTING_INSTRUCTIONS: &str = "settings-node-routing-instructions";
}

pub struct NumberSetting {
    pub field: &'static str,
    pub key: &'static str,
    pub min: u32,
    pub max: u32,
    pub default: u32,
}

const fn number(
    field: &'static str,
    key: &'static str,
    min: u32,
    max: u32,
    default: u32,
) -> NumberSetting {
    NumberSetting {
        field,
        key,
        min,
        max,
        default,
    }
}

pub const NUMBERS: [NumberSetting; 6] = [
    number(field::CPU_CAP, "compute_max_cpu_pct", 20, 100, 90),
    number(field::GPU_CAP, "compute_max_gpu_pct", 20, 100, 85),
    number(field::RAM_CAP, "compute_max_ram_pct", 20, 100, 85),
    number(field::MAX_THREADS, "compute_max_concurrent_tasks", 1, 16, 4),
    number(field::MAX_BUILDS, "compute_max_heavy_commands", 1, 8, 2),
    number(field::SLEEP_IDLE, "compute_sleep_idle_minutes", 0, 120, 10),
];

pub const CLI_PATHS: [(&str, &str); 2] = [
    (field::ANTIGRAVITY_PATH, "antigravity_cli_path"),
    (field::CLAUDE_PATH, "claude_cli_path"),
];

pub const WORKER_MAX_SLOTS_MIN: u32 = 1;
pub const WORKER_MAX_SLOTS_MAX: u32 = 32;

pub fn effective_worker_max_slots(worker: &WorkerNodeView) -> u32 {
    worker.max_slots_override.unwrap_or_else(|| {
        if worker.telemetry.max_slots > 0 {
            worker.telemetry.max_slots
        } else {
            worker.capabilities.max_concurrent_tasks.max(1)
        }
    })
}

pub const CREDENTIALS: [(&str, &str); 2] = [
    (field::LINEAR_KEY, "linear_api_key"),
    (field::SLACK_TOKEN, "slack_user_token"),
];

fn parse_lines(raw: &str, separator: char) -> HashMap<String, String> {
    raw.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once(separator))
        .map(|(name, value)| (name.trim().to_string(), value.trim().to_string()))
        .filter(|(name, _)| !name.is_empty())
        .collect()
}

fn format_lines(map: &HashMap<String, String>, separator: &str) -> String {
    let mut lines: Vec<String> = map
        .iter()
        .map(|(name, value)| format!("{name}{separator}{value}"))
        .collect();
    lines.sort();
    lines.join("\n")
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

impl AppState {
    pub fn settings_field(&self, id: &str) -> &str {
        if let Some(text) = self.features.shell.fields.get(id) {
            return text;
        }
        if id == field::HUB_ADDRESS {
            return self.prefs.hub.address.as_deref().unwrap_or("");
        }
        if id == field::PROJECTS_ROOT
            && self.settings_open
            && self.features.shell.project_editor.is_none()
        {
            if let Some(picked) = self.native.picked_directory.as_deref() {
                return picked;
            }
        }
        if id == field::BWS_DEFAULT_PROJECT_ID {
            return self
                .features
                .settings
                .vault_status
                .default_project_id
                .as_deref()
                .unwrap_or("");
        }
        let Some(settings) = &self.settings else {
            return "";
        };
        match id {
            field::ANTIGRAVITY_PATH => &settings.antigravity_cli_path,
            field::CLAUDE_PATH => &settings.claude_cli_path,
            field::LINEAR_KEY => &settings.linear_api_key,
            field::SLACK_TOKEN => &settings.slack_user_token,
            field::NODE_ROUTING_INSTRUCTIONS => &settings.node_routing_instructions,
            field::PROJECTS_ROOT => &settings.projects_root,
            _ => "",
        }
    }

    pub fn typed_text(&self, id: &str) -> Option<&str> {
        self.features.shell.fields.get(id).map(String::as_str)
    }

    fn form_text(&self, id: &str) -> String {
        self.field_text(id).trim().to_string()
    }

    fn saved_setting(&self, id: &str) -> &str {
        let Some(settings) = &self.settings else {
            return "";
        };
        match id {
            field::ANTIGRAVITY_PATH => &settings.antigravity_cli_path,
            field::CLAUDE_PATH => &settings.claude_cli_path,
            field::LINEAR_KEY => &settings.linear_api_key,
            field::SLACK_TOKEN => &settings.slack_user_token,
            field::NODE_ROUTING_INSTRUCTIONS => &settings.node_routing_instructions,
            field::PROJECTS_ROOT => &settings.projects_root,
            _ => "",
        }
    }

    pub fn settings_field_changed(&self, id: &str) -> bool {
        self.features
            .shell
            .fields
            .get(id)
            .is_some_and(|text| text.trim() != self.saved_setting(id))
    }

    pub(super) fn submit_agent(&mut self) -> Option<BackendEffect> {
        let (id, name, command) = (
            self.form_text(field::AGENT_ID),
            self.form_text(field::AGENT_NAME),
            self.form_text(field::AGENT_COMMAND),
        );
        if id.is_empty() || name.is_empty() || command.is_empty() {
            self.features.settings.draft.agent_error =
                Some(FormError::Invalid("ID, Name, and Command are required.".to_string()));
            return None;
        }
        self.features.settings.draft.agent_error = None;
        let existing = self.agents.iter().any(|agent| agent.id == id);
        let body = UpsertAgentReq {
            id: id.clone(),
            name,
            command,
            description: self.form_text(field::AGENT_DESCRIPTION),
            transport: "acp".to_string(),
            args: words(self.field_text(field::AGENT_ARGS)),
            env: HashMap::new(),
            default_model: self.form_text(field::AGENT_MODEL),
            enabled: true,
        };
        if existing {
            self.request(SettingsCommand::UpdateAgent { id, body })
        } else {
            self.request(SettingsCommand::CreateAgent { body })
        }
    }

    pub(super) fn edit_mcp(&mut self, id: &str) {
        let Some(server) = self.mcp_servers.iter().find(|s| s.id == id).cloned() else {
            return;
        };
        let texts = [
            (field::MCP_ID, server.id.clone()),
            (field::MCP_NAME, server.name),
            (field::MCP_COMMAND, server.command),
            (field::MCP_ARGS, server.args.join(" ")),
            (field::MCP_ENV, format_lines(&server.env, "=")),
            (field::MCP_URL, server.url),
            (field::MCP_HEADERS, format_lines(&server.headers, ": ")),
            (field::MCP_DESCRIPTION, server.description),
        ];
        let fields = &mut self.features.shell.fields;
        fields.extend(texts.map(|(id, text)| (id.to_string(), text)));
        self.features.settings.draft.mcp = McpForm {
            json: false,
            editing: Some(server.id),
            transport: server.transport,
            error: None,
        };
        let focus = UiCommand::Focus {
            id: field::MCP_NAME.to_string(),
        };
        self.pending_effects.push(BackendEffect::Ui(focus));
    }

    pub(crate) fn reset_mcp_form(&mut self) {
        let fields = &mut self.features.shell.fields;
        fields.retain(|id, _| !field::MCP.contains(&id.as_str()));
        let form = &mut self.features.settings.draft.mcp;
        *form = McpForm {
            json: form.json,
            ..Default::default()
        };
    }

    pub(super) fn submit_mcp(&mut self) -> Option<BackendEffect> {
        let form = self.features.settings.draft.mcp.clone();
        let command = if form.json && form.editing.is_none() {
            self.import_command()
        } else {
            self.upsert_command(&form)
        };
        match command {
            Ok(command) => {
                self.features.settings.draft.mcp.error = None;
                self.request(command)
            }
            Err(error) => {
                self.features.settings.draft.mcp.error = Some(FormError::Invalid(error));
                None
            }
        }
    }

    fn import_command(&self) -> Result<McpCommand, String> {
        let raw = self.form_text(field::MCP_JSON);
        if raw.is_empty() {
            return Err("Paste an mcpServers JSON object first.".to_string());
        }
        let payload = serde_json::from_str(&raw).map_err(|e| format!("Invalid JSON: {e}"))?;
        Ok(McpCommand::Import { payload })
    }

    fn upsert_command(&self, form: &McpForm) -> Result<McpCommand, String> {
        let transport = match form.transport.as_str() {
            "" => "stdio",
            transport => transport,
        };
        let stdio = transport == "stdio";
        let id = self.form_text(field::MCP_ID);
        let command = self.form_text(field::MCP_COMMAND);
        let url = self.form_text(field::MCP_URL);
        if id.is_empty() {
            return Err("Server ID is required.".to_string());
        }
        if stdio && command.is_empty() {
            return Err("Command is required for stdio MCP servers.".to_string());
        }
        if !stdio && url.is_empty() {
            return Err("URL is required for HTTP/SSE MCP servers.".to_string());
        }
        let existing = form
            .editing
            .as_ref()
            .and_then(|editing| self.mcp_servers.iter().find(|s| s.id == *editing));
        let name = self.form_text(field::MCP_NAME);
        let body = UpsertMcpServerReq {
            name: if name.is_empty() { id.clone() } else { name },
            id,
            description: self.form_text(field::MCP_DESCRIPTION),
            transport: transport.to_string(),
            args: if stdio {
                words(self.field_text(field::MCP_ARGS))
            } else {
                Vec::new()
            },
            command: if stdio { command } else { String::new() },
            env: if stdio {
                parse_lines(self.field_text(field::MCP_ENV), '=')
            } else {
                HashMap::new()
            },
            headers: if stdio {
                HashMap::new()
            } else {
                parse_lines(self.field_text(field::MCP_HEADERS), ':')
            },
            enabled: existing.is_none_or(|s| s.enabled),
            agents: existing.map(|s| s.agents.clone()).unwrap_or_default(),
            repos: existing.map(|s| s.repos.clone()).unwrap_or_default(),
            // why: a sign-in belongs to the address it was given for.
            oauth: existing.is_some_and(|s| s.oauth && s.url == url),
            url: if stdio { String::new() } else { url },
        };
        Ok(McpCommand::CreateServer { body })
    }

    pub(super) fn import_discovered(&mut self, id: &str) -> Option<BackendEffect> {
        let found = &self.features.settings.discovered_mcp_servers;
        let config: McpServerConfig = found.iter().find(|s| s.config.id == id)?.config.clone();
        let body = UpsertMcpServerReq {
            id: config.id,
            name: config.name,
            description: config.description,
            transport: config.transport,
            command: config.command,
            args: config.args,
            env: config.env,
            url: config.url,
            headers: config.headers,
            enabled: true,
            ..Default::default()
        };
        self.request(McpCommand::CreateServer { body })
    }

    pub(super) fn set_up_with_card(&mut self) -> Option<BackendEffect> {
        let query = self.form_text(field::MCP_CARD);
        let draft = &mut self.features.settings.draft;
        if query.is_empty() {
            draft.card_error = Some(FormError::Invalid(
                "Enter the name of the service first.".to_string(),
            ));
            return None;
        }
        draft.card_error = None;
        let body = CreateMcpSetupBody {
            query,
            mode: None,
            server_id: None,
            confirm_remove: None,
        };
        let effect = self.request(McpCommand::CreateSetup { body });
        self.features.settings.draft.card_pending = effect.is_some();
        effect
    }

    pub(super) fn pair_worker(&mut self) -> Option<BackendEffect> {
        let (name, tailscale_url, pairing_token) = (
            self.form_text(field::WORKER_NAME),
            self.form_text(field::WORKER_URL),
            self.form_text(field::WORKER_TOKEN),
        );
        if name.is_empty() || tailscale_url.is_empty() || pairing_token.is_empty() {
            self.features.settings.draft.pair_error = Some(FormError::Invalid(
                "Name, Tailscale URL, and pairing token are required.".to_string(),
            ));
            return None;
        }
        self.features.settings.draft.pair_error = None;
        let body = WorkerPairReq {
            name,
            tailscale_url,
            pairing_token,
            auto_sync_configs: !self.features.settings.draft.pair_without_sync,
            routing_priority: None,
            max_slots_override: None,
            projects_root: None,
            no_project_work: None,
        };
        self.request(WorkerCommand::Pair { body })
    }

    pub(super) fn delete_preset(&mut self, id: &str) -> Option<BackendEffect> {
        self.features.settings.draft.confirming = None;
        let presets = &self.settings.as_ref()?.model_presets;
        let next = delete_custom_preset(presets, id);
        self.patch_settings(json!({ "model_presets": next }))
    }

    // why: one change for each credential, so a refused one does not hold back the other.
    pub(super) fn save_credentials(&mut self) -> Option<BackendEffect> {
        let patches: Vec<_> = CREDENTIALS
            .iter()
            .filter(|(id, _)| self.settings_field_changed(id))
            .map(|(id, key)| {
                let patch = Map::from_iter([(key.to_string(), Value::from(self.form_text(id)))]);
                SettingsCommand::Patch {
                    patch: Value::Object(patch),
                }
                .into()
            })
            .collect();
        let effect = self.request_batch(patches);
        self.features.settings.draft.saving_credentials = effect.is_some();
        effect
    }

    pub(super) fn save_vault_config(&mut self) -> Option<BackendEffect> {
        if self.features.settings.vault_busy {
            return None;
        }
        let token = self.form_text(field::BWS_ACCESS_TOKEN);
        let bws_access_token = (!token.is_empty()).then_some(token);
        let default_project_id = if self
            .features
            .shell
            .fields
            .contains_key(field::BWS_DEFAULT_PROJECT_ID)
        {
            Some(self.form_text(field::BWS_DEFAULT_PROJECT_ID))
        } else {
            self.features.settings.vault_status.default_project_id.clone()
        };
        // why: wipe the typed Bitwarden access token immediately on submit so it is never kept in UI state.
        self.features.shell.fields.remove(field::BWS_ACCESS_TOKEN);
        self.features
            .settings
            .draft
            .revealed
            .retain(|id| id != field::BWS_ACCESS_TOKEN);
        let effect = self.request(VaultCommand::SaveConfig {
            body: VaultConfigUpdateReq {
                bws_access_token,
                default_project_id,
            },
        })?;
        self.features.settings.vault_busy = true;
        self.features.settings.vault_error = None;
        self.features.settings.vault_test = None;
        Some(effect)
    }

    pub(super) fn clear_vault_config(&mut self) -> Option<BackendEffect> {
        if self.features.settings.vault_busy {
            return None;
        }
        self.features.shell.fields.remove(field::BWS_ACCESS_TOKEN);
        self.features
            .shell
            .fields
            .remove(field::BWS_DEFAULT_PROJECT_ID);
        self.features
            .settings
            .draft
            .revealed
            .retain(|id| id != field::BWS_ACCESS_TOKEN);
        let effect = self.request(VaultCommand::ClearConfig {})?;
        self.features.settings.vault_busy = true;
        self.features.settings.vault_error = None;
        self.features.settings.vault_test = None;
        Some(effect)
    }

    pub(super) fn test_vault_connection(&mut self) -> Option<BackendEffect> {
        if self.features.settings.vault_busy {
            return None;
        }
        let effect = self.request(VaultCommand::Test {})?;
        self.features.settings.vault_busy = true;
        self.features.settings.vault_error = None;
        self.features.settings.vault_test = None;
        Some(effect)
    }

    pub fn saved_number(&self, setting: &NumberSetting) -> u32 {
        let Some(settings) = &self.settings else {
            return setting.default;
        };
        let saved = match setting.field {
            field::CPU_CAP => u32::from(settings.compute_max_cpu_pct),
            field::GPU_CAP => u32::from(settings.compute_max_gpu_pct),
            field::RAM_CAP => u32::from(settings.compute_max_ram_pct),
            field::MAX_THREADS => settings.compute_max_concurrent_tasks,
            field::MAX_BUILDS => settings.compute_max_heavy_commands,
            _ => return settings.compute_sleep_idle_minutes,
        };
        if saved == 0 {
            setting.default
        } else {
            saved
        }
    }

    fn save_number(&mut self, setting: &NumberSetting, value: u32) {
        let text = value.to_string();
        let fields = &mut self.features.shell.fields;
        fields.insert(setting.field.to_string(), text);
        if value != self.saved_number(setting) {
            let patch = Map::from_iter([(setting.key.to_string(), Value::from(value))]);
            let effect = self.patch_settings(Value::Object(patch));
            self.pending_effects.extend(effect);
        }
    }

    fn save_worker_max_slots_value(&mut self, id: &str, current: Option<u32>, value: Option<u32>) {
        let field_id = field::worker_max_slots(id);
        self.features.shell.fields.insert(
            field_id,
            value.map(|v| v.to_string()).unwrap_or_default(),
        );
        if value != current {
            let effect = self.request(WorkerCommand::Update {
                id: id.to_string(),
                body: PatchWorkerReq {
                    max_slots_override: Some(value),
                    ..Default::default()
                },
            });
            self.pending_effects.extend(effect);
        }
    }

    pub(super) fn save_numbers(&mut self) {
        for setting in &NUMBERS {
            if !self.features.shell.fields.contains_key(setting.field) {
                continue;
            }
            let typed = self.form_text(setting.field).parse::<i64>().ok();
            let value = typed.map_or(setting.default, |typed| {
                let clamped = typed.clamp(i64::from(setting.min), i64::from(setting.max));
                u32::try_from(clamped).unwrap_or(setting.default)
            });
            self.save_number(setting, value);
        }
        let workers: Vec<(String, Option<u32>)> = self
            .workers
            .iter()
            .map(|w| (w.id.clone(), w.max_slots_override))
            .collect();
        for (id, current) in workers {
            let field_id = field::worker_max_slots(&id);
            if !self.features.shell.fields.contains_key(&field_id) {
                continue;
            }
            let text = self.form_text(&field_id);
            let value = if text.is_empty() {
                None
            } else {
                match text.parse::<i64>().ok() {
                    Some(typed) => {
                        let clamped = typed.clamp(
                            i64::from(WORKER_MAX_SLOTS_MIN),
                            i64::from(WORKER_MAX_SLOTS_MAX),
                        );
                        u32::try_from(clamped).ok().or(current)
                    }
                    None => current,
                }
            };
            self.save_worker_max_slots_value(&id, current, value);
        }
    }

    // why: a half-typed number is often out of range, so only a settled one is saved.
    pub(super) fn save_settled_numbers(&mut self) {
        for setting in &NUMBERS {
            let text = self.form_text(setting.field);
            let value = text.parse::<u32>().ok();
            let Some(value) = value.filter(|v| (setting.min..=setting.max).contains(v)) else {
                continue;
            };
            if value == self.saved_number(setting) {
                continue;
            }
            let settling = &mut self.features.settings.draft.settling_paths;
            if settling.insert(setting.field.to_string(), text.clone()) == Some(text) {
                settling.remove(setting.field);
                self.save_number(setting, value);
            }
        }
        let workers: Vec<(String, Option<u32>)> = self
            .workers
            .iter()
            .map(|w| (w.id.clone(), w.max_slots_override))
            .collect();
        for (id, current) in workers {
            let field_id = field::worker_max_slots(&id);
            if !self.features.shell.fields.contains_key(&field_id) {
                continue;
            }
            let text = self.form_text(&field_id);
            let value = if text.is_empty() {
                None
            } else {
                let Some(parsed) = text
                    .parse::<u32>()
                    .ok()
                    .filter(|v| (WORKER_MAX_SLOTS_MIN..=WORKER_MAX_SLOTS_MAX).contains(v))
                else {
                    continue;
                };
                Some(parsed)
            };
            if value == current {
                continue;
            }
            let settling = &mut self.features.settings.draft.settling_paths;
            if settling.insert(field_id.clone(), text.clone()) == Some(text) {
                settling.remove(&field_id);
                self.save_worker_max_slots_value(&id, current, value);
            }
        }
    }

    pub(super) fn save_cli_paths(&mut self) {
        for (id, key) in CLI_PATHS {
            if self.settings_field_changed(id) {
                let patch = Map::from_iter([(key.to_string(), Value::from(self.form_text(id)))]);
                let effect = self.patch_settings(Value::Object(patch));
                self.pending_effects.extend(effect);
            }
        }
    }

    // why: saving on every key press would probe half-typed paths.
    pub(super) fn save_settled_cli_paths(&mut self) {
        for (id, key) in CLI_PATHS {
            if !self.settings_field_changed(id) {
                continue;
            }
            let text = self.form_text(id);
            let settling = &mut self.features.settings.draft.settling_paths;
            if settling.insert(id.to_string(), text.clone()) == Some(text.clone()) {
                settling.remove(id);
                let patch = Map::from_iter([(key.to_string(), Value::from(text))]);
                let effect = self.patch_settings(Value::Object(patch));
                self.pending_effects.extend(effect);
            }
        }
    }

    pub(super) fn save_text_fields(&mut self) {
        if self.settings_field_changed(field::NODE_ROUTING_INSTRUCTIONS) {
            let text = self.form_text(field::NODE_ROUTING_INSTRUCTIONS);
            let effect = self.patch_settings(json!({ "node_routing_instructions": text }));
            self.pending_effects.extend(effect);
        }
    }

    pub(super) fn save_settled_text_fields(&mut self) {
        let id = field::NODE_ROUTING_INSTRUCTIONS;
        if !self.settings_field_changed(id) {
            return;
        }
        let text = self.form_text(id);
        let settling = &mut self.features.settings.draft.settling_paths;
        if settling.insert(id.to_string(), text.clone()) == Some(text.clone()) {
            settling.remove(id);
            let effect = self.patch_settings(json!({ "node_routing_instructions": text }));
            self.pending_effects.extend(effect);
        }
    }
}
