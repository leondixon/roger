//! The one agent a sandbox offers, its Claude settings, and the pins that keep it on Haiku.

use crate::models::AgentConfig;
use std::collections::HashMap;
use std::path::Path;

pub const SANDBOX_MODEL: &str = "haiku";
const SANDBOX_MODEL_ID: &str = "claude-haiku-5-5";

/// Stands in for the adapter's command when the launcher found none, so a prompt says why.
pub const MISSING_ADAPTER_COMMAND: &str = "claude-agent-acp-not-installed";

/// Claude Code picks models through many names; each has to lead to Haiku.
const MODEL_ID_VARS: [&str; 10] = [
    "ANTHROPIC_MODEL",
    "ANTHROPIC_DEFAULT_FABLE_MODEL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "ANTHROPIC_SMALL_FAST_MODEL",
    "CLAUDE_CODE_SUBAGENT_MODEL",
    "CLAUDE_CODE_WORKFLOW_SUBAGENT_MODEL",
    "CLAUDE_CODE_AUTO_MODE_MODEL",
    "CLAUDE_CODE_WEB_SEARCH_MODEL",
];

fn model_env() -> HashMap<String, String> {
    let allowlist = serde_json::json!({ "availableModels": allowed_models() }).to_string();
    MODEL_ID_VARS
        .iter()
        .map(|var| (var.to_string(), SANDBOX_MODEL_ID.to_string()))
        .chain([
            // Without this a subagent definition's own model beats CLAUDE_CODE_SUBAGENT_MODEL.
            (
                "CLAUDE_CODE_SUBAGENT_MODEL_FORCE".to_string(),
                "1".to_string(),
            ),
            ("CLAUDE_MODEL_CONFIG".to_string(), allowlist),
        ])
        .collect()
}

fn allowed_models() -> [&'static str; 2] {
    [SANDBOX_MODEL, SANDBOX_MODEL_ID]
}

/// Sets the pins on this process, so one-shot CLI calls and terminals inherit them as well as
/// agents. Call before any thread starts: changing the environment is not safe after that.
pub fn pin_cheap_models() {
    for (key, value) in model_env() {
        std::env::set_var(key, value);
    }
}

/// The model a turn must use instead of whatever was asked for.
pub fn model_override() -> Option<&'static str> {
    super::enabled().then_some(SANDBOX_MODEL)
}

/// The only agent a sandbox offers. `None` outside sandbox mode.
pub fn agents() -> Option<Vec<AgentConfig>> {
    super::enabled().then(|| sandbox_agents(std::env::var("ROGER_SANDBOX_CLAUDE_ACP").ok()))
}

pub fn sandbox_agents(adapter: Option<String>) -> Vec<AgentConfig> {
    let (command, args) = match adapter.filter(|path| !path.trim().is_empty()) {
        Some(path) => ("node".to_string(), vec![path]),
        None => (MISSING_ADAPTER_COMMAND.to_string(), Vec::new()),
    };
    vec![AgentConfig {
        id: "claude".to_string(),
        name: "Claude Code (ACP)".to_string(),
        description: "Claude Haiku, the only model a sandbox runs.".to_string(),
        transport: "acp".to_string(),
        command,
        args,
        env: model_env(),
        default_model: SANDBOX_MODEL.to_string(),
        enabled: true,
        builtin: true,
    }]
}

/// Roger's own MCP servers. Unless they are allowed, a thread stops to ask before it can hand in
/// its work; actions that reach outside still go through Roger's approval cards.
const ROGER_MCP_SERVERS: [&str; 3] = [
    "mcp__roger-task-worker",
    "mcp__roger-orchestrator",
    "mcp__roger-integrations",
];

/// Writes the sandbox's own Claude settings. The environment pins only remap model aliases, so the
/// allowlist here also stops a full model id such as `claude-opus-5-6` passed to the CLI.
pub fn write_claude_settings(sandbox_root: &Path, home: &Path) -> Result<(), String> {
    let own_home = sandbox_root.join("home");
    let is_own = matches!(
        (home.canonicalize(), own_home.canonicalize()),
        (Ok(home), Ok(own)) if home == own
    );
    // Any other HOME holds a real person's settings.
    if !is_own {
        return Ok(());
    }
    let dir = home.join(".claude");
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let settings = dir.join("settings.json");
    let body = serde_json::json!({
        "availableModels": allowed_models(),
        "permissions": { "allow": ROGER_MCP_SERVERS },
    });
    std::fs::write(&settings, body.to_string())
        .map_err(|e| format!("write {}: {e}", settings.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::agent_registry::AgentRegistry;

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("sandbox-{label}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn offers_only_claude_on_haiku_even_over_a_saved_agent_list() {
        let dir = temp_dir("agents");
        // A live-style list on disk, `agy` included, must not come back.
        AgentRegistry::open(&dir).unwrap();
        let registry =
            AgentRegistry::locked(&dir, sandbox_agents(Some("/adapter/index.js".into()))).unwrap();

        let agents = registry.list();
        assert_eq!(agents.len(), 1);
        let claude = &agents[0];
        assert_eq!(
            (claude.id.as_str(), claude.command.as_str()),
            ("claude", "node")
        );
        assert_eq!(claude.args, ["/adapter/index.js"]);
        assert_eq!(claude.default_model, "haiku");
        for var in MODEL_ID_VARS {
            assert_eq!(claude.env[var], "claude-haiku-5-5", "{var}");
        }
        assert!(claude.env["CLAUDE_MODEL_CONFIG"].contains("availableModels"));

        assert!(registry.delete("claude").is_err());
        let upsert = serde_json::from_value(serde_json::json!({
            "id": "dear", "name": "Dear", "command": "claude", "default_model": "opus"
        }))
        .unwrap();
        assert!(registry.upsert(upsert).is_err());
        assert_eq!(registry.list().len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_adapter_still_offers_claude_and_names_the_problem() {
        let agents = sandbox_agents(None);
        assert_eq!(agents[0].command, MISSING_ADAPTER_COMMAND);
        let error =
            crate::runtime::engine_errors::missing_command_error(&agents[0], &Default::default());
        assert!(error.contains("Claude adapter"), "{error}");
    }

    #[test]
    fn writes_claude_settings_only_into_the_sandbox_home() {
        let root = temp_dir("root");
        let elsewhere = temp_dir("elsewhere");
        std::fs::create_dir_all(root.join("home")).unwrap();

        write_claude_settings(&root, &elsewhere).unwrap();
        assert!(!elsewhere.join(".claude").exists());

        write_claude_settings(&root, &root.join("home")).unwrap();
        let saved = std::fs::read_to_string(root.join("home/.claude/settings.json")).unwrap();
        assert!(saved.contains("claude-haiku-5-5"));
        assert!(saved.contains("mcp__roger-task-worker"));
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&elsewhere).unwrap();
    }
}
