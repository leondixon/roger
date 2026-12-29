pub mod integrations;
pub mod orchestrator;
#[cfg(test)]
mod tests;

use crate::app::{AppState, AuthContext, ServerState};
use axum::{
    routing::post,
    Router,
};
pub use roger_mcp::server::*;
use serde_json::Value;

/// Build the Axum router for Roger's Stateless Streamable HTTP MCP endpoints.
pub fn router() -> Router<ServerState> {
    Router::new()
        .route(
            "/mcp/integrations",
            post(integrations::handle_integrations_mcp)
                .get(protocol::method_not_allowed_response)
                .delete(protocol::method_not_allowed_response),
        )
        .route(
            "/mcp/orchestrator",
            post(orchestrator::handle_orchestrator_mcp)
                .get(protocol::method_not_allowed_response)
                .delete(protocol::method_not_allowed_response),
        )
}

fn redact_agent_args(state: &AppState, auth: &AuthContext, mut args: Value) -> Value {
    if let AuthContext::AgentSession(info) = auth {
        state
            .session_tokens
            .redactor_for_chat(&info.chat_id)
            .redact_json(&mut args);
    }
    args
}
