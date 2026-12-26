//! What the forms in Settings check and send.

use super::McpForm;
use crate::logic::integrations::model_presets::delete_custom_preset;
use crate::{AppState, BackendEffect};
use roger_core::UiCommand;
use roger_protocol::{
    CreateMcpSetupBody, McpCommand, McpServerConfig, SettingsCommand, UpsertAgentReq,
    UpsertMcpServerReq, WorkerCommand, WorkerPairReq,
};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

/// The id of every text field in Settings. The id is also the key its text is kept under.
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
    pub const WORKER: [&str; 3] = [WORKER_NAME, WORKER_URL, WORKER_TOKEN];
    pub const LINEAR_KEY: &str = "settings-field-linear-key";
    pub const SLACK_TOKEN: &str = "settings-field-slack-token";
    pub const ANTIGRAVITY_PATH: &str = "settings-field-antigravity-path";
    pub const CLAUDE_PATH: &str = "settings-field-claude-path";
}

/// Each CLI path field and the setting it edits.
pub const CLI_PATHS: [(&str, &str); 2] = [
    (field::ANTIGRAVITY_PATH, "antigravity_cli_path"),
    (field::CLAUDE_PATH, "claude_cli_path"),
];

/// Each credential field and the setting it edits.
pub const CREDENTIALS: [(&str, &str); 2] = [
    (field::LINEAR_KEY, "linear_api_key"),
    (field::SLACK_TOKEN, "slack_user_token"),
];

/// `KEY=value` or `Header: value` lines. Lines without a name are skipped.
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
    /// A field's text: what was typed, or else the saved setting it edits.
    pub fn settings_field(&self, id: &str) -> &str {
        if let Some(text) = self.features.shell.fields.get(id) {
            return text;
        }
        let Some(settings) = &self.settings else {
            return "";
        };
        match id {
            field::ANTIGRAVITY_PATH => &settings.antigravity_cli_path,
            field::CLAUDE_PATH => &settings.claude_cli_path,
            field::LINEAR_KEY => &settings.linear_api_key,
            field::SLACK_TOKEN => &settings.slack_user_token,
            _ => "",
        }
    }

    fn typed(&self, id: &str) -> String {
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
            _ => "",
        }
    }

    /// Whether a field holds something other than the saved setting.
    pub fn settings_field_changed(&self, id: &str) -> bool {
        self.features
            .shell
            .fields
            .get(id)
            .is_some_and(|text| text.trim() != self.saved_setting(id))
    }

    pub(super) fn submit_agent(&mut self) -> Option<BackendEffect> {
        let (id, name, command) = (
            self.typed(field::AGENT_ID),
            self.typed(field::AGENT_NAME),
            self.typed(field::AGENT_COMMAND),
        );
        if id.is_empty() || name.is_empty() || command.is_empty() {
            self.features.settings.draft.agent_error =
                Some("ID, Name, and Command are required.".to_string());
            return None;
        }
        self.features.settings.draft.agent_error = None;
        let body = UpsertAgentReq {
            id,
            name,
            command,
            description: self.typed(field::AGENT_DESCRIPTION),
            transport: "acp".to_string(),
            args: words(self.field_text(field::AGENT_ARGS)),
            env: HashMap::new(),
            default_model: self.typed(field::AGENT_MODEL),
            enabled: true,
        };
        self.request(SettingsCommand::CreateAgent { body })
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
                self.features.settings.draft.mcp.error = Some(error);
                None
            }
        }
    }

    fn import_command(&self) -> Result<McpCommand, String> {
        let raw = self.typed(field::MCP_JSON);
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
        let id = self.typed(field::MCP_ID);
        let command = self.typed(field::MCP_COMMAND);
        let url = self.typed(field::MCP_URL);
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
        let name = self.typed(field::MCP_NAME);
        let body = UpsertMcpServerReq {
            name: if name.is_empty() { id.clone() } else { name },
            id,
            description: self.typed(field::MCP_DESCRIPTION),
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
        let query = self.typed(field::MCP_CARD);
        let draft = &mut self.features.settings.draft;
        if query.is_empty() {
            draft.card_error = Some("Enter the name of the service first.".to_string());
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
            self.typed(field::WORKER_NAME),
            self.typed(field::WORKER_URL),
            self.typed(field::WORKER_TOKEN),
        );
        if name.is_empty() || tailscale_url.is_empty() || pairing_token.is_empty() {
            self.features.settings.draft.pair_error =
                Some("Name, Tailscale URL, and pairing token are required.".to_string());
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
        };
        self.request(WorkerCommand::Pair { body })
    }

    pub(super) fn delete_preset(&mut self, id: &str) -> Option<BackendEffect> {
        self.features.settings.draft.confirming = None;
        let presets = &self.settings.as_ref()?.model_presets;
        let next = delete_custom_preset(presets, id);
        self.patch_settings(json!({ "model_presets": next }))
    }

    /// One change for each credential, so a refused one does not hold back the other.
    pub(super) fn save_credentials(&mut self) -> Option<BackendEffect> {
        let patches: Vec<_> = CREDENTIALS
            .iter()
            .filter(|(id, _)| self.settings_field_changed(id))
            .map(|(id, key)| {
                let patch = Map::from_iter([(key.to_string(), Value::from(self.typed(id)))]);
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

    pub(super) fn save_cli_paths(&mut self) {
        for (id, key) in CLI_PATHS {
            if self.settings_field_changed(id) {
                let patch = Map::from_iter([(key.to_string(), Value::from(self.typed(id)))]);
                let effect = self.patch_settings(Value::Object(patch));
                self.pending_effects.extend(effect);
            }
        }
    }

    /// Saves a path once it has stayed the same between two looks.
    pub(super) fn save_settled_cli_paths(&mut self) {
        for (id, key) in CLI_PATHS {
            if !self.settings_field_changed(id) {
                continue;
            }
            let text = self.typed(id);
            let settling = &mut self.features.settings.draft.settling_paths;
            if settling.insert(id.to_string(), text.clone()) == Some(text.clone()) {
                settling.remove(id);
                let patch = Map::from_iter([(key.to_string(), Value::from(text))]);
                let effect = self.patch_settings(Value::Object(patch));
                self.pending_effects.extend(effect);
            }
        }
    }
}
