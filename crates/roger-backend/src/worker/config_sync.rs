use crate::db::Database;
use crate::mcp::registry::McpRegistry;
use crate::mcp::secrets::write_private;
use crate::runtime::agent_registry::AgentRegistry;
use crate::worker::protocol::{WorkerConfigSyncBundle, WorkerConfigSyncResult};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

pub const SYNCED_CONFIG_FILE: &str = "synced_config.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncedConfigMarker {
    pub config_hash: String,
    pub synced_at: String,
}

pub fn load_synced_marker(data_dir: &Path) -> Option<SyncedConfigMarker> {
    let path = data_dir.join(SYNCED_CONFIG_FILE);
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn apply_config_bundle(
    db: &Database,
    mcp: &McpRegistry,
    agents: &AgentRegistry,
    data_dir: &Path,
    bundle: &WorkerConfigSyncBundle,
) -> Result<WorkerConfigSyncResult, String> {
    let mcp_server_count = mcp.replace_all_from_sync(bundle.mcp_servers.clone())?;
    let secret_count = mcp
        .secrets()
        .replace_prefix("mcp/", &bundle.mcp_secrets)?;
    let agent_count = agents.replace_all_from_sync(bundle.agents.clone())?;

    let mut app_settings = db.get_settings()?;
    bundle.settings.apply_to_app_settings(&mut app_settings);
    db.save_settings(&app_settings)?;

    crate::runtime::build_slots::install(data_dir, &app_settings);

    let marker = SyncedConfigMarker {
        config_hash: bundle.config_hash.clone(),
        synced_at: bundle.synced_at.clone(),
    };
    let marker_json = serde_json::to_vec_pretty(&marker).map_err(|e| e.to_string())?;
    write_private(&data_dir.join(SYNCED_CONFIG_FILE), &marker_json)?;

    Ok(WorkerConfigSyncResult {
        config_hash: bundle.config_hash.clone(),
        synced_at: bundle.synced_at.clone(),
        mcp_server_count,
        secret_count,
        agent_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::registry::McpServerConfig;
    use crate::models::{AgentConfig, AppSettings};
    use crate::worker::protocol::WorkerSyncedSettings;
    use std::collections::{BTreeMap, HashMap};

    #[test]
    fn applies_mcp_secrets_agents_settings_and_marker() {
        let dir = std::env::temp_dir().join(format!("roger-cfg-sync-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let mcp = McpRegistry::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();

        let mut secrets = BTreeMap::new();
        secrets.insert("mcp/demo/header/Authorization".to_string(), "Bearer xyz".to_string());
        secrets.insert("other/ignored".to_string(), "nope".to_string());

        let mut settings = WorkerSyncedSettings::from_app_settings(&AppSettings::default());
        settings.claude_model = "opus".to_string();
        settings.compute_max_heavy_commands = 3;

        let bundle = WorkerConfigSyncBundle {
            config_hash: "abc123".to_string(),
            synced_at: "2026-12-26T00:00:00Z".to_string(),
            mcp_servers: vec![McpServerConfig {
                id: "demo".to_string(),
                name: "Demo".to_string(),
                description: String::new(),
                transport: "http".to_string(),
                command: String::new(),
                args: vec![],
                env: HashMap::new(),
                url: "https://example.com/mcp".to_string(),
                headers: HashMap::new(),
                enabled: true,
                agents: vec![],
                repos: vec![],
                secret_headers: vec!["Authorization".to_string()],
                secret_env: vec![],
                oauth: false,
                added_at: None,
            }],
            mcp_secrets: secrets,
            agents: vec![AgentConfig {
                id: "custom".to_string(),
                name: "Custom".to_string(),
                description: String::new(),
                transport: "acp".to_string(),
                command: "echo".to_string(),
                args: vec![],
                env: HashMap::new(),
                default_model: "default".to_string(),
                enabled: true,
                builtin: false,
            }],
            settings,
        };

        let result = apply_config_bundle(&db, &mcp, &agents, &dir, &bundle).unwrap();
        assert_eq!(result.mcp_server_count, 1);
        assert_eq!(result.secret_count, 1);
        assert_eq!(result.agent_count, 1);
        assert!(mcp.get("demo").is_some());
        assert_eq!(
            mcp.secrets().get("mcp/demo/header/Authorization").unwrap().as_deref(),
            Some("Bearer xyz")
        );
        assert_eq!(mcp.secrets().get("other/ignored").unwrap(), None);
        assert!(agents.get("custom").is_some());
        let saved = db.get_settings().unwrap();
        assert_eq!(saved.claude_model, "opus");
        assert_eq!(saved.compute_max_heavy_commands, 3);
        let marker = load_synced_marker(&dir).unwrap();
        assert_eq!(marker.config_hash, "abc123");
        assert_eq!(marker.synced_at, "2026-12-26T00:00:00Z");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_incoming_cli_paths_preserve_worker_local_paths() {
        let dir = std::env::temp_dir().join(format!("roger-cfg-xplat-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let mcp = McpRegistry::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();

        let mut local_settings = db.get_settings().unwrap();
        local_settings.claude_cli_path = "/usr/local/bin/claude".to_string();
        local_settings.antigravity_cli_path = "/home/worker/.local/bin/agy".to_string();
        db.save_settings(&local_settings).unwrap();

        let mut incoming = WorkerSyncedSettings::from_app_settings(&AppSettings::default());
        incoming.claude_cli_path = String::new();
        incoming.antigravity_cli_path = "   ".to_string();
        incoming.claude_model = "sonnet".to_string();

        let bundle = WorkerConfigSyncBundle {
            config_hash: "cross-os-hash".to_string(),
            synced_at: "2026-12-28T00:00:00Z".to_string(),
            mcp_servers: vec![],
            mcp_secrets: BTreeMap::new(),
            agents: vec![],
            settings: incoming,
        };

        apply_config_bundle(&db, &mcp, &agents, &dir, &bundle).unwrap();
        let saved = db.get_settings().unwrap();
        assert_eq!(saved.claude_cli_path, "/usr/local/bin/claude");
        assert_eq!(saved.antigravity_cli_path, "/home/worker/.local/bin/agy");
        assert_eq!(saved.claude_model, "sonnet");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn vault_secrets_are_never_overwritten_or_exported_by_config_sync() {
        let dir = std::env::temp_dir().join(format!("roger-cfg-vault-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let mcp = McpRegistry::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();

        mcp.secrets()
            .set("vault/bws_access_token", "bws-existing-token")
            .unwrap();
        mcp.secrets()
            .set("vault/local/GEMINI_API_KEY", "local-gemini-secret")
            .unwrap();

        let mut incoming_secrets = BTreeMap::new();
        incoming_secrets.insert(
            "mcp/demo/header/Authorization".to_string(),
            "Bearer synced".to_string(),
        );
        incoming_secrets.insert(
            "vault/bws_access_token".to_string(),
            "injected-token".to_string(),
        );
        incoming_secrets.insert(
            "vault/local/GEMINI_API_KEY".to_string(),
            "injected-gemini".to_string(),
        );

        let bundle = WorkerConfigSyncBundle {
            config_hash: "vault-isolation-hash".to_string(),
            synced_at: "2026-12-28T00:00:00Z".to_string(),
            mcp_servers: vec![],
            mcp_secrets: incoming_secrets,
            agents: vec![],
            settings: WorkerSyncedSettings::from_app_settings(&AppSettings::default()),
        };

        let result = apply_config_bundle(&db, &mcp, &agents, &dir, &bundle).unwrap();
        assert_eq!(result.secret_count, 1);
        assert_eq!(
            mcp.secrets()
                .get("vault/bws_access_token")
                .unwrap()
                .as_deref(),
            Some("bws-existing-token")
        );
        assert_eq!(
            mcp.secrets()
                .get("vault/local/GEMINI_API_KEY")
                .unwrap()
                .as_deref(),
            Some("local-gemini-secret")
        );
        let exported = mcp.secrets().export_prefix("mcp/").unwrap();
        assert_eq!(exported.len(), 1);
        assert!(exported.contains_key("mcp/demo/header/Authorization"));
        assert!(!exported.contains_key("vault/bws_access_token"));
        assert!(!exported.contains_key("vault/local/GEMINI_API_KEY"));

        let _ = fs::remove_dir_all(&dir);
    }
}
