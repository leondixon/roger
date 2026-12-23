//! The calls a setup card makes into the rest of the MCP domain that reach the network, run a
//! program or keep a key, so tests can stand in for them.

use crate::mcp::client::{self, ConnectError, ToolInfo};
use crate::mcp::oauth::{GrantEvent, GrantSlot, McpOAuth};
use crate::mcp::registry::{
    DiscoveredMcpServer, McpRegistry, McpServerConfig, ServerSecrets, UpsertMcpServerReq,
};
use futures_util::future::BoxFuture;
use std::collections::HashMap;
use tokio::sync::broadcast;

pub(crate) trait Backend: Send + Sync {
    fn discover_local(&self) -> Vec<DiscoveredMcpServer>;
    fn save_server(
        &self,
        req: UpsertMcpServerReq,
        secrets: ServerSecrets,
    ) -> Result<McpServerConfig, String>;
    fn set_access(
        &self,
        id: &str,
        agents: Vec<String>,
        repos: Vec<String>,
    ) -> Result<McpServerConfig, String>;
    fn sign_out(&self, id: &str) -> Result<McpServerConfig, String>;
    fn signed_in(&self, id: &str) -> bool;
    fn resolved_headers(&self, server: &McpServerConfig)
        -> Result<HashMap<String, String>, String>;
    fn resolved_env(&self, server: &McpServerConfig) -> Result<HashMap<String, String>, String>;

    fn connect_http<'a>(
        &'a self,
        url: &'a str,
        headers: &'a HashMap<String, String>,
    ) -> BoxFuture<'a, Result<Vec<ToolInfo>, ConnectError>>;
    fn connect_stdio<'a>(
        &'a self,
        command: &'a str,
        args: &'a [String],
        env: &'a HashMap<String, String>,
    ) -> BoxFuture<'a, Result<Vec<ToolInfo>, ConnectError>>;

    fn subscribe(&self) -> broadcast::Receiver<GrantEvent>;
    fn begin<'a>(&'a self, slot: GrantSlot, url: &'a str) -> BoxFuture<'a, Result<String, String>>;
    fn access_token<'a>(
        &'a self,
        slot: GrantSlot,
        url: &'a str,
        force_refresh: bool,
    ) -> BoxFuture<'a, Result<Option<String>, String>>;
    fn promote<'a>(
        &'a self,
        setup_id: &'a str,
        server_id: &'a str,
    ) -> BoxFuture<'a, Result<(), String>>;
    fn forget(&self, slot: GrantSlot) -> BoxFuture<'_, Result<(), String>>;
}

pub(crate) struct Live {
    pub registry: McpRegistry,
    pub oauth: McpOAuth,
}

impl Backend for Live {
    fn discover_local(&self) -> Vec<DiscoveredMcpServer> {
        self.registry.discover_local()
    }

    fn save_server(
        &self,
        req: UpsertMcpServerReq,
        secrets: ServerSecrets,
    ) -> Result<McpServerConfig, String> {
        self.registry.save_server(req, secrets)
    }

    fn set_access(
        &self,
        id: &str,
        agents: Vec<String>,
        repos: Vec<String>,
    ) -> Result<McpServerConfig, String> {
        self.registry.set_access(id, agents, repos)
    }

    fn sign_out(&self, id: &str) -> Result<McpServerConfig, String> {
        self.registry.sign_out(id)
    }

    fn signed_in(&self, id: &str) -> bool {
        self.registry.signed_in(id)
    }

    fn resolved_headers(
        &self,
        server: &McpServerConfig,
    ) -> Result<HashMap<String, String>, String> {
        self.registry.resolved_headers(server)
    }

    fn resolved_env(&self, server: &McpServerConfig) -> Result<HashMap<String, String>, String> {
        self.registry.resolved_env(server)
    }

    fn connect_http<'a>(
        &'a self,
        url: &'a str,
        headers: &'a HashMap<String, String>,
    ) -> BoxFuture<'a, Result<Vec<ToolInfo>, ConnectError>> {
        Box::pin(client::connect_http(url, headers))
    }

    fn connect_stdio<'a>(
        &'a self,
        command: &'a str,
        args: &'a [String],
        env: &'a HashMap<String, String>,
    ) -> BoxFuture<'a, Result<Vec<ToolInfo>, ConnectError>> {
        Box::pin(client::connect_stdio(command, args, env))
    }

    fn subscribe(&self) -> broadcast::Receiver<GrantEvent> {
        self.oauth.subscribe()
    }

    fn begin<'a>(&'a self, slot: GrantSlot, url: &'a str) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(self.oauth.begin(slot, url))
    }

    fn access_token<'a>(
        &'a self,
        slot: GrantSlot,
        url: &'a str,
        force_refresh: bool,
    ) -> BoxFuture<'a, Result<Option<String>, String>> {
        Box::pin(async move { self.oauth.access_token(&slot, url, force_refresh).await })
    }

    fn promote<'a>(
        &'a self,
        setup_id: &'a str,
        server_id: &'a str,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.oauth.promote(setup_id, server_id).await?;
            // Sessions that couldn't use the server without a sign-in reconnect on their next turn.
            self.registry.bump_version();
            Ok(())
        })
    }

    fn forget(&self, slot: GrantSlot) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move { self.oauth.forget(&slot).await })
    }
}
