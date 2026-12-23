//! Provider CLI discovery, headless/ACP model catalogs, warm `agy acp` process pool,
//! Claude Code CLI runner, and quota/usage polling & rate-limit parsing.

pub mod antigravity;
pub mod claude;
pub mod cli;
pub mod models;
pub mod usage;

#[cfg(test)]
mod tests;

use crate::models::{AppSettings, IntegrationCheck, IntegrationsStatusResponse};

pub use antigravity::{
    check_antigravity, evict_idle_acp_workers,
    spawn_acp_prewarm, stream_antigravity_acp_with_session, AcpHistoryTurn,
};
pub use claude::{
    check_claude_code, claude_auth_status, get_scope_context_usage, list_claude_code_models, is_opus_orchestrator_model, split_claude_model_and_effort,
    stream_claude_code_with_session, ClaudeSessionRequest,
};
pub use cli::{
    resolve_antigravity_cli, resolve_claude_cli, resolve_claude_code_executable_env,
    run_version_check,
};
pub use models::{
    fetch_all_integration_models, parse_acp_models_from_session_result,
    parse_claude_acp_models_from_session_result,
};
pub use usage::{
    antigravity_usage_age, fetch_antigravity_usage, get_cached_claude_usage, overlay_claude_usage,
    parse_claude_acp_quota_pools, parse_claude_rate_limit_info, probe_claude_acp_usage,
    prune_expired_usage, record_claude_usage,
};

pub async fn check_all_integrations(settings: &AppSettings) -> IntegrationsStatusResponse {
    let (antigravity, claude_code) =
        tokio::join!(check_antigravity(settings), check_claude_code(settings));
    IntegrationsStatusResponse {
        antigravity,
        claude_code,
    }
}

pub async fn test_integration(
    settings: &AppSettings,
    integration: &str,
) -> Result<IntegrationCheck, String> {
    match integration.trim() {
        "antigravity" | "agy" | "acp" => Ok(check_antigravity(settings).await),
        "claude_code" | "claude" => Ok(check_claude_code(settings).await),
        other => Err(format!("Unknown integration: {other}")),
    }
}
