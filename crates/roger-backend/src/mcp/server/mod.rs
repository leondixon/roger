pub mod integrations;
pub mod orchestrator;
pub mod protocol;
#[cfg(test)]
mod tests;

use crate::http::AppState;
use axum::{
    routing::post,
    Router,
};
use serde_json::{json, Value};

/// Build the Axum router for Roger's Stateless Streamable HTTP MCP endpoints.
pub fn router() -> Router<AppState> {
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

/// MCP server injection profile for an ACP chat session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatMcpProfile {
    /// Normal coding chat: `/mcp/integrations` only.
    Normal,
    /// Orchestrator chat: `/mcp/orchestrator?role=orchestrator` + `/mcp/integrations`.
    Orchestrator,
    /// Coding chat currently executing a dispatched work task: `/mcp/orchestrator?role=task-worker` + `/mcp/integrations`.
    TaskWorker,
}

/// Build an ACP `mcpServers[]` HTTP entry matching `mcp_registry::server_to_acp` wire format.
pub fn build_acp_http_entry(name: &str, url: &str, token: Option<&str>) -> Value {
    let headers = match token.map(str::trim).filter(|t| !t.is_empty()) {
        Some(tok) => vec![json!({
            "name": "Authorization",
            "value": format!("Bearer {tok}")
        })],
        None => Vec::new(),
    };
    json!({
        "type": "http",
        "name": name,
        "url": url,
        "headers": headers,
    })
}

/// Build Roger's scoped HTTP MCP server entries for a chat ACP session.
pub fn acp_entries_for_chat(
    port: u16,
    token: &str,
    profile: ChatMcpProfile,
) -> Vec<Value> {
    if port == 0 {
        return Vec::new();
    }
    let base = format!("http://127.0.0.1:{port}");
    let tok = Some(token);
    let mut entries = Vec::with_capacity(2);
    match profile {
        ChatMcpProfile::Normal => {}
        ChatMcpProfile::Orchestrator => {
            entries.push(build_acp_http_entry(
                "roger-orchestrator",
                &format!("{base}/mcp/orchestrator?role=orchestrator"),
                tok,
            ));
        }
        ChatMcpProfile::TaskWorker => {
            entries.push(build_acp_http_entry(
                "roger-task-worker",
                &format!("{base}/mcp/orchestrator?role=task-worker"),
                tok,
            ));
        }
    }
    entries.push(build_acp_http_entry(
        "roger-integrations",
        &format!("{base}/mcp/integrations"),
        tok,
    ));
    entries
}

/// Append Roger's built-in HTTP MCP servers to an ACP `mcpServers` list without duplicating names.
pub fn append_acp_entries(mcp_servers: &mut Vec<Value>, extras: Vec<Value>) {
    for entry in extras {
        let entry_name = entry.get("name").and_then(Value::as_str);
        let exists = entry_name.is_some_and(|n| {
            mcp_servers
                .iter()
                .any(|existing| existing.get("name").and_then(Value::as_str) == Some(n))
        });
        if !exists {
            mcp_servers.push(entry);
        }
    }
}
