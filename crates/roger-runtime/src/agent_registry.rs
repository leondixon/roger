use roger_backend_models::models::{AgentConfig, AgentStatusView, AppSettings, UpsertAgentReq};
use crate::acp_transport::CLAUDE_MCP_WAIT_ENV;
use crate::acp_transport::STRIPPED_CREDENTIAL_ENV_VARS;
use crate::build_slots;
use crate::providers;
use crate::providers::cli::find_in_path;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use tokio::process::Command;

#[derive(Clone)]
pub struct AgentRegistry {
    path: PathBuf,
    agents: Arc<RwLock<Vec<AgentConfig>>>,
    /// A sandbox's agents are fixed, so no request can add one that runs a dearer model.
    locked: bool,
}

const LOCKED_AGENTS: &str = "Agents cannot be changed in a sandbox";

pub fn current_exe_dir() -> Option<PathBuf> {
    env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
}

pub fn resolve_mock_acp_binary() -> Option<PathBuf> {
    if let Some(dir) = current_exe_dir() {
        for ancestor in dir.ancestors().take(6) {
            let candidate = ancestor.join("roger-mock-acp");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    find_in_path("roger-mock-acp")
}

fn default_claude_acp_command() -> (String, Vec<String>) {
    if find_in_path("npx").is_some() {
        (
            "npx".to_string(),
            vec![
                "-y".to_string(),
                "@agentclientprotocol/claude-agent-acp".to_string(),
            ],
        )
    } else if find_in_path("bunx").is_some() {
        (
            "bunx".to_string(),
            vec!["@agentclientprotocol/claude-agent-acp".to_string()],
        )
    } else {
        (
            "npx".to_string(),
            vec![
                "-y".to_string(),
                "@agentclientprotocol/claude-agent-acp".to_string(),
            ],
        )
    }
}

pub fn default_agents() -> Vec<AgentConfig> {
    let (claude_cmd, claude_args) = default_claude_acp_command();
    vec![
        AgentConfig {
            id: "agy".to_string(),
            name: "Antigravity ACP".to_string(),
            description: "Local Antigravity coding agent over ACP (`agy acp`).".to_string(),
            transport: "acp".to_string(),
            command: "agy".to_string(),
            args: vec!["acp".to_string()],
            env: HashMap::new(),
            default_model: "neon".to_string(),
            enabled: true,
            builtin: true,
        },
        AgentConfig {
            id: "claude".to_string(),
            name: "Claude Code (ACP)".to_string(),
            description: "Claude Code via @agentclientprotocol/claude-agent-acp.".to_string(),
            transport: "acp".to_string(),
            command: claude_cmd,
            args: claude_args,
            env: HashMap::new(),
            default_model: "sonnet-high".to_string(),
            enabled: true,
            builtin: true,
        },
    ]
}

fn test_mock_agent() -> AgentConfig {
    AgentConfig {
        id: "mock".to_string(),
        name: "Mock ACP Agent".to_string(),
        description:
            "Lightweight built-in ACP agent for automated tests and offline UI development."
                .to_string(),
        transport: "acp".to_string(),
        command: "roger-mock-acp".to_string(),
        args: vec![],
        env: HashMap::new(),
        default_model: "mock-default".to_string(),
        enabled: true,
        builtin: true,
    }
}

impl AgentRegistry {
    /// Without a registered mock, turns for a "mock" thread fall back to the real `agy` CLI.
    pub fn register_fast_mock(&self) {
        assert!(
            resolve_mock_acp_binary().is_some(),
            "run `cargo build --bin roger-mock-acp` first"
        );
        let mut mock = test_mock_agent();
        mock.env.insert("MOCK_ACP_FAST".into(), "1".into());
        self.agents.write().unwrap_or_else(|e| e.into_inner()).push(mock);
    }

    pub fn open(data_dir: &Path) -> Result<Self, String> {
        Self::open_saved(data_dir)
    }

    pub fn open_with_override(
        data_dir: &Path,
        override_agents: Option<Vec<AgentConfig>>,
    ) -> Result<Self, String> {
        match override_agents {
            Some(agents) => Self::locked(data_dir, agents),
            None => Self::open_saved(data_dir),
        }
    }

    pub fn locked(data_dir: &Path, agents: Vec<AgentConfig>) -> Result<Self, String> {
        fs::create_dir_all(data_dir).map_err(|e| format!("create data dir: {e}"))?;
        Ok(Self {
            path: data_dir.join("agents.json"),
            agents: Arc::new(RwLock::new(agents)),
            locked: true,
        })
    }

    fn open_saved(data_dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(data_dir).map_err(|e| format!("create data dir: {e}"))?;
        let path = data_dir.join("agents.json");
        let mut agents: Vec<AgentConfig> = if path.is_file() {
            match fs::read_to_string(&path)
                .ok()
                .and_then(|s| serde_json::from_str::<Vec<AgentConfig>>(&s).ok())
            {
                Some(loaded) => loaded,
                None => default_agents(),
            }
        } else {
            default_agents()
        };

        // Sync built-in agents with defaults: prune retired built-ins (e.g. claude-cli, mock)
        // and ensure current built-ins are present without clobbering user customizations.
        let defaults = default_agents();
        let mut changed = !path.is_file();
        let before_len = agents.len();
        agents.retain(|a| !a.builtin || defaults.iter().any(|d| d.id == a.id));
        if agents.len() != before_len {
            changed = true;
        }
        for existing in &mut agents {
            if existing.builtin && existing.id == "agy" && existing.name == "Antigravity CLI" {
                existing.name = "Antigravity ACP".to_string();
                changed = true;
            }
        }
        for def in defaults {
            if !agents.iter().any(|a| a.id == def.id) {
                agents.push(def);
                changed = true;
            }
        }

        let reg = Self {
            path,
            agents: Arc::new(RwLock::new(agents)),
            locked: false,
        };
        if changed {
            let _ = reg.persist();
        }
        Ok(reg)
    }

    pub fn open_in_temp() -> Result<Self, String> {
        let dir = env::temp_dir().join(format!("roger-agents-test-{}", uuid::Uuid::new_v4()));
        let reg = Self::open(&dir)?;
        {
            let mut guard = reg.agents.write().map_err(|e| e.to_string())?;
            if !guard.iter().any(|a| a.id == "mock") {
                guard.push(test_mock_agent());
            }
        }
        Ok(reg)
    }

    fn persist(&self) -> Result<(), String> {
        let list = self.agents.read().map_err(|e| e.to_string())?.clone();
        let json = serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?;
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::write(&self.path, json).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn list(&self) -> Vec<AgentConfig> {
        self.agents
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| default_agents())
    }

    pub fn replace_all_from_sync(&self, incoming: Vec<AgentConfig>) -> Result<usize, String> {
        if self.locked {
            return Err(LOCKED_AGENTS.to_string());
        }
        let count = incoming.len();
        {
            let mut guard = self.agents.write().map_err(|e| e.to_string())?;
            *guard = incoming;
        }
        self.persist()?;
        Ok(count)
    }

    pub fn list_with_status(&self, settings: &AppSettings) -> Vec<AgentStatusView> {
        self.list()
            .into_iter()
            .map(|cfg| {
                let resolved = Self::resolve_command(&cfg, settings);
                let available = cfg.enabled && resolved.is_some();
                AgentStatusView {
                    config: cfg,
                    available,
                    resolved_command: resolved.map(|p| p.to_string_lossy().to_string()),
                }
            })
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<AgentConfig> {
        let trimmed = id.trim();
        self.agents
            .read()
            .ok()?
            .iter()
            .find(|a| a.id == trimmed)
            .cloned()
    }

    pub fn upsert(&self, req: UpsertAgentReq) -> Result<AgentConfig, String> {
        if self.locked {
            return Err(LOCKED_AGENTS.to_string());
        }
        let id = req.id.trim().to_string();
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            return Err("Agent id must be non-empty alphanumeric, '-', or '_'".to_string());
        }
        let name = req.name.trim().to_string();
        if name.is_empty() {
            return Err("Agent name is required".to_string());
        }
        let command = req.command.trim().to_string();
        if command.is_empty() {
            return Err("Agent command is required".to_string());
        }

        let updated = {
            let mut guard = self.agents.write().map_err(|e| e.to_string())?;
            let existing_builtin = guard
                .iter()
                .find(|a| a.id == id)
                .map(|a| a.builtin)
                .unwrap_or(false);
            let cfg = AgentConfig {
                id: id.clone(),
                name,
                description: req.description.trim().to_string(),
                transport: if req.transport.trim().is_empty() {
                    "acp".to_string()
                } else {
                    req.transport.trim().to_string()
                },
                command,
                args: req.args,
                env: req.env,
                default_model: req.default_model.trim().to_string(),
                enabled: req.enabled,
                builtin: existing_builtin,
            };
            if let Some(slot) = guard.iter_mut().find(|a| a.id == id) {
                *slot = cfg.clone();
            } else {
                guard.push(cfg.clone());
            }
            cfg
        };
        self.persist()?;
        Ok(updated)
    }

    pub fn delete(&self, id: &str) -> Result<bool, String> {
        if self.locked {
            return Err(LOCKED_AGENTS.to_string());
        }
        let removed = {
            let mut guard = self.agents.write().map_err(|e| e.to_string())?;
            if let Some(agent) = guard.iter().find(|a| a.id == id) {
                if agent.builtin {
                    return Err("Built-in agents cannot be deleted; disable them instead".to_string());
                }
            } else {
                return Ok(false);
            }
            let before = guard.len();
            guard.retain(|a| a.id != id);
            guard.len() < before
        };
        if removed {
            self.persist()?;
        }
        Ok(removed)
    }

    /// The process an ACP agent runs as. Callers apply `cfg.env` themselves, after their own
    /// variables, so per-agent overrides win.
    pub fn command_for(cfg: &AgentConfig, settings: &AppSettings, bin: &Path) -> Command {
        // why: a test that forgets its mock would otherwise prompt the developer's own agents.
        #[cfg(any(test, feature = "test-support"))]
        let bin = {
            let real = ["agy", "claude", "claude-agent-acp", "bunx", "npx"];
            let is_real = real.iter().any(|name| bin.ends_with(name));
            if is_real && !bin.starts_with(env::temp_dir()) {
                Path::new("/usr/bin/false")
            } else {
                bin
            }
        };
        let mut cmd = Command::new(bin);
        cmd.args(&cfg.args);
        // Strip raw external API credentials from subprocess environment
        for var in STRIPPED_CREDENTIAL_ENV_VARS {
            cmd.env_remove(var);
        }
        if cfg.id == "claude" {
            if let Some(claude_bin) = providers::resolve_claude_code_executable_env(settings) {
                cmd.env("CLAUDE_CODE_EXECUTABLE", claude_bin);
            }
            cmd.envs(CLAUDE_MCP_WAIT_ENV);
        }
        build_slots::forget_inherited_slot(&mut cmd);
        if let Some(shims) = build_slots::shim_dir() {
            cmd.env(
                "PATH",
                build_slots::path_with_shims(shims, env::var_os("PATH")),
            );
        }
        cmd
    }

    pub fn resolve_command(cfg: &AgentConfig, settings: &AppSettings) -> Option<PathBuf> {
        if cfg.id == "agy" && cfg.command == "agy" {
            return providers::resolve_antigravity_cli(settings);
        }
        if cfg.id == "claude-cli" && cfg.command == "claude" {
            return providers::resolve_claude_cli(settings);
        }
        if cfg.id == "mock" && cfg.command == "roger-mock-acp" {
            return resolve_mock_acp_binary();
        }
        if let Some(p) = find_in_path(&cfg.command) {
            return Some(p);
        }
        let mut fallbacks = Vec::new();
        #[cfg(target_os = "macos")]
        fallbacks.push(PathBuf::from("/opt/homebrew/bin").join(&cfg.command));
        fallbacks.push(PathBuf::from("/usr/local/bin").join(&cfg.command));
        fallbacks.push(PathBuf::from("/usr/bin").join(&cfg.command));
        if let Some(home) = dirs::home_dir() {
            fallbacks.push(home.join(".local/bin").join(&cfg.command));
            fallbacks.push(home.join(".bun/bin").join(&cfg.command));
            fallbacks.push(home.join(".cargo/bin").join(&cfg.command));
        }
        fallbacks.into_iter().find(|p| p.is_file())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp_transport::BACKEND_AUTH_TOKEN_ENV;

    #[test]
    fn test_agent_registry_defaults_and_crud() {
        let dir = env::temp_dir().join(format!("roger-reg-{}", uuid::Uuid::new_v4()));
        let reg = AgentRegistry::open(&dir).unwrap();
        let list = reg.list();
        assert_eq!(list.len(), 2);
        assert!(list.iter().any(|a| a.id == "agy"));
        assert!(list.iter().any(|a| a.id == "claude"));
        assert!(!list.iter().any(|a| a.id == "claude-cli"));
        assert!(!list.iter().any(|a| a.id == "mock"));

        let custom = reg
            .upsert(UpsertAgentReq {
                id: "my-acp".into(),
                name: "My Custom ACP".into(),
                description: "Custom agent".into(),
                transport: "acp".into(),
                command: "echo".into(),
                args: vec!["hello".into()],
                env: HashMap::new(),
                default_model: "default".into(),
                enabled: true,
            })
            .unwrap();
        assert_eq!(custom.id, "my-acp");
        assert!(!custom.builtin);

        // Re-open from disk and verify persistence
        let reg2 = AgentRegistry::open(&dir).unwrap();
        assert!(reg2.get("my-acp").is_some());

        // Cannot delete builtin
        assert!(reg2.delete("agy").is_err());
        assert!(reg2.delete("claude").is_err());
        // Can delete custom
        assert!(reg2.delete("my-acp").unwrap());
        assert!(reg2.get("my-acp").is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn agents_do_not_inherit_the_ui_token() {
        let settings = AppSettings::default();
        for agent in default_agents() {
            let cmd = AgentRegistry::command_for(&agent, &settings, Path::new("/bin/true"));
            let removed: Vec<&std::ffi::OsStr> = cmd
                .as_std()
                .get_envs()
                .filter_map(|(key, value)| value.is_none().then_some(key))
                .collect();
            assert!(removed.iter().any(|key| *key == BACKEND_AUTH_TOKEN_ENV));
            for kept in ["ROGER_SESSION_TOKEN", "ROGER_API_URL"] {
                assert!(!removed.iter().any(|key| *key == kept));
            }
        }

        let mut cli = std::process::Command::new("true");
        crate::acp_transport::strip_integration_credentials(&mut cli);
        assert!(cli
            .get_envs()
            .any(|(key, value)| key == BACKEND_AUTH_TOKEN_ENV && value.is_none()));
    }

    #[test]
    fn test_agent_registry_prunes_retired_builtins_on_open() {
        let dir = env::temp_dir().join(format!("roger-reg-prune-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let legacy = serde_json::json!([
            {
                "id": "agy",
                "name": "Antigravity CLI",
                "description": "Local Antigravity",
                "transport": "acp",
                "command": "agy",
                "args": ["acp"],
                "env": {},
                "default_model": "neon",
                "enabled": true,
                "builtin": true
            },
            {
                "id": "claude-cli",
                "name": "Claude Code (CLI)",
                "description": "Legacy CLI",
                "transport": "claude_cli",
                "command": "claude",
                "args": [],
                "env": {},
                "default_model": "sonnet",
                "enabled": true,
                "builtin": true
            },
            {
                "id": "mock",
                "name": "Mock ACP Agent",
                "description": "Mock",
                "transport": "acp",
                "command": "roger-mock-acp",
                "args": [],
                "env": {},
                "default_model": "mock-default",
                "enabled": true,
                "builtin": true
            }
        ]);
        fs::write(
            dir.join("agents.json"),
            serde_json::to_string_pretty(&legacy).unwrap(),
        )
        .unwrap();

        let reg = AgentRegistry::open(&dir).unwrap();
        let list = reg.list();
        assert_eq!(list.len(), 2);
        assert_eq!(reg.get("agy").unwrap().name, "Antigravity ACP");
        assert!(reg.get("claude").is_some());
        assert!(reg.get("claude-cli").is_none());
        assert!(reg.get("mock").is_none());

        let _ = fs::remove_dir_all(&dir);
    }
}
