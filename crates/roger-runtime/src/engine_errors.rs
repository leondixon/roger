use roger_backend_models::models::{AgentConfig, AppSettings};
use crate::engine_probe::forget_engine;
use crate::providers::resolve_claude_cli;
use std::path::Path;

/// The UI offers an "Open setup" button for any error ending in this.
pub use roger_protocol::OPEN_SETUP_SUFFIX;

pub const SAFEGUARD_BLOCKED_PREFIX: &str = "Provider safeguard blocked this turn";

pub fn safeguard_blocked_error(explanation: Option<&str>) -> String {
    match explanation.map(str::trim).filter(|s| !s.is_empty()) {
        Some(detail) => format!("{SAFEGUARD_BLOCKED_PREFIX}: {detail}"),
        None => SAFEGUARD_BLOCKED_PREFIX.to_string(),
    }
}

pub fn parse_safeguard_blocked_error(error: &str) -> Option<Option<String>> {
    let trimmed = error.trim();
    if trimmed == SAFEGUARD_BLOCKED_PREFIX {
        return Some(None);
    }
    trimmed
        .strip_prefix(SAFEGUARD_BLOCKED_PREFIX)
        .and_then(|rest| rest.strip_prefix(':'))
        .map(|detail| {
            let detail = detail.trim();
            if detail.is_empty() {
                None
            } else {
                Some(detail.to_string())
            }
        })
}

pub fn is_safeguard_blocked_error(error: &str) -> bool {
    parse_safeguard_blocked_error(error).is_some()
}

pub fn extract_refusal_explanation(result: &serde_json::Value, streamed_text: &str) -> Option<String> {
    let from_result = result
        .get("explanation")
        .or_else(|| result.get("reason"))
        .or_else(|| result.get("message"))
        .or_else(|| result.pointer("/_meta/refusalExplanation"))
        .or_else(|| result.pointer("/_meta/explanation"))
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(text) = from_result {
        return Some(text.to_string());
    }
    let trimmed = streamed_text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineProblem {
    NotInstalled,
    NeedsRuntime,
    SignedOut,
}

pub fn engine_name(agent: &AgentConfig) -> &str {
    match agent.id.as_str() {
        "claude" => "Claude Code",
        "agy" => "Gemini",
        _ => &agent.name,
    }
}

pub fn engine_error(agent: &AgentConfig, problem: EngineProblem) -> String {
    let name = engine_name(agent);
    let what = match problem {
        EngineProblem::NotInstalled => "isn't installed",
        EngineProblem::NeedsRuntime => "needs Node.js to run",
        EngineProblem::SignedOut => "is signed out",
    };
    format!("{name} {what}. {OPEN_SETUP_SUFFIX}")
}

/// Claude Code's ACP adapter is downloaded and run by Node (`npx`) or Bun (`bunx`).
pub fn runs_on_js_runtime(agent: &AgentConfig) -> bool {
    agent.id == "claude"
        && Path::new(&agent.command)
            .file_name()
            .is_some_and(|n| n == "npx" || n == "bunx")
}

// Deliberately narrow: a generic -32000 or an MCP server's own auth notice is not a signed-out engine.
pub fn is_auth_required(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    !lower.contains("mcp")
        && [
            "authentication required",
            "auth_required",
            "not logged in",
            "please run /login",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
}

pub fn is_connection_lost(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("api error")
        && [
            "can't reach the api server",
            "unable to connect to api",
            "connection error",
            "enotfound",
            "eai_again",
            "econnreset",
            "econnrefused",
            "etimedout",
            "enetdown",
            "enetunreach",
            "ehostunreach",
        ]
        .iter()
        .any(|needle| lower.contains(needle))
}

/// Error for an engine whose command could not be resolved.
pub fn missing_command_error(agent: &AgentConfig, settings: &AppSettings) -> String {
    if agent.command == roger_backend_models::sandbox_env::MISSING_ADAPTER_COMMAND {
        return "This sandbox has no Claude adapter, so it cannot run prompts. Install \
                @agentclientprotocol/claude-agent-acp and start a new sandbox."
            .to_string();
    }
    let cli_missing = agent.id == "claude" && resolve_claude_cli(settings).is_none();
    let problem = if !cli_missing && runs_on_js_runtime(agent) {
        EngineProblem::NeedsRuntime
    } else {
        EngineProblem::NotInstalled
    };
    forget_engine(&agent.id);
    engine_error(agent, problem)
}

/// Rewrites a signed-out failure from a session; every other error passes through unchanged.
pub fn translate_session_error(agent: &AgentConfig, error: String) -> String {
    if !is_auth_required(&error) {
        return error;
    }
    forget_engine(&agent.id);
    engine_error(agent, EngineProblem::SignedOut)
}

/// Like `translate_session_error`, for a session that never opened. A missing Claude CLI is only
/// blamed after a failure, since the adapter can bring its own copy.
pub fn translate_startup_error(
    agent: &AgentConfig,
    settings: &AppSettings,
    error: String,
) -> String {
    if !is_auth_required(&error) && agent.id == "claude" && resolve_claude_cli(settings).is_none() {
        eprintln!("[acp] Claude Code failed to start without its CLI installed: {error}");
        forget_engine(&agent.id);
        return engine_error(agent, EngineProblem::NotInstalled);
    }
    translate_session_error(agent, error)
}
