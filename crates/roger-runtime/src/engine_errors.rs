use roger_backend_models::models::{AgentConfig, AppSettings};
use crate::engine_probe::forget_engine;
use crate::providers::resolve_claude_cli;
use std::path::Path;

/// The UI offers an "Open setup" button for any error ending in this.
pub const OPEN_SETUP_SUFFIX: &str = "Open setup to fix it.";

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_registry::default_agents;

    fn builtin(id: &str) -> AgentConfig {
        default_agents().into_iter().find(|a| a.id == id).unwrap()
    }

    #[test]
    fn auth_matcher_only_matches_signed_out_wording() {
        for signed_out in [
            r#"ACP session/new error: {"code":-32000,"message":"Authentication required"}"#,
            "auth_required",
            "NOT LOGGED IN",
            "Invalid API key · Please run /login",
        ] {
            assert!(is_auth_required(signed_out), "{signed_out}");
        }
        for other in [
            r#"{"code":-32000,"message":"Server overloaded"}"#,
            "MCP server linear: authentication required",
            "Rate limit exceeded",
            "Please log the request",
            "",
        ] {
            assert!(!is_auth_required(other), "{other}");
        }
    }

    #[test]
    fn errors_name_the_engine_and_end_with_the_setup_suffix() {
        assert_eq!(
            engine_error(&builtin("claude"), EngineProblem::NeedsRuntime),
            "Claude Code needs Node.js to run. Open setup to fix it."
        );
        assert_eq!(
            translate_session_error(&builtin("agy"), "Authentication required".into()),
            "Gemini is signed out. Open setup to fix it."
        );
        assert_eq!(
            translate_session_error(&builtin("agy"), "Quota exceeded".into()),
            "Quota exceeded"
        );

        let custom = AgentConfig {
            id: "translation-test-custom".into(),
            name: "My Agent".into(),
            command: "roger-no-such-agent".into(),
            ..builtin("agy")
        };
        assert_eq!(
            missing_command_error(&custom, &AppSettings::default()),
            "My Agent isn't installed. Open setup to fix it."
        );
    }

    #[test]
    fn startup_errors_from_other_engines_pass_through() {
        let settings = AppSettings::default();
        assert_eq!(
            translate_startup_error(&builtin("agy"), &settings, "Quota exceeded".into()),
            "Quota exceeded"
        );
        assert_eq!(
            translate_startup_error(&builtin("agy"), &settings, "Authentication required".into()),
            "Gemini is signed out. Open setup to fix it."
        );
    }

    #[test]
    fn claude_runtime_is_only_required_for_npx_and_bunx() {
        let mut claude = builtin("claude");
        claude.command = "/opt/homebrew/bin/bunx".into();
        assert!(runs_on_js_runtime(&claude));
        claude.command = "claude-agent-acp".into();
        assert!(!runs_on_js_runtime(&claude));
        assert!(!runs_on_js_runtime(&builtin("agy")));
    }
}
