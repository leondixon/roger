//! why: coordination sits below the server, so it asks for sync and MCP through this trait. With
//! nothing bound, as in a test, there are no peers and no MCP answers.

use super::access::AuthContext;
use super::orchestrator::spawn::{HubStart, SpawnTaskError, SpawnTaskRequest};
use axum::body::Bytes;
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::future::BoxFuture;
use std::sync::{Arc, RwLock};

pub struct McpCall {
    pub path: String,
    pub role: Option<String>,
    pub method: Method,
    pub auth: AuthContext,
    pub body: Bytes,
}

pub trait ServerPorts: Send + Sync {
    /// why: `None` means the server has no such MCP path.
    fn tunnel_mcp(&self, call: McpCall) -> BoxFuture<'static, Option<Response>>;
    fn start_on_hub(
        &self,
        thread: SpawnTaskRequest,
    ) -> BoxFuture<'static, Result<HubStart, SpawnTaskError>>;
    fn repo_updated(&self, project_id: String, base_branch: String) -> BoxFuture<'static, ()>;
    fn has_active_peers(&self) -> bool;
    fn is_hub(&self) -> bool;
    fn machine_role(&self) -> roger_protocol::MachineRole;
    /// why: `None` means this Roger syncs with no hub.
    fn hub_name(&self) -> Option<String>;
    fn machine_name(&self) -> String;
}

#[derive(Clone, Default)]
pub struct ServerLink(Arc<RwLock<Option<Arc<dyn ServerPorts>>>>);

impl ServerLink {
    pub fn bind(&self, ports: Arc<dyn ServerPorts>) {
        *self.0.write().unwrap_or_else(|e| e.into_inner()) = Some(ports);
    }

    fn ports(&self) -> Option<Arc<dyn ServerPorts>> {
        self.0.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub async fn tunnel_mcp(&self, call: McpCall) -> Option<Response> {
        match self.ports() {
            Some(ports) => ports.tunnel_mcp(call).await,
            None => Some(
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(serde_json::json!({ "error": "Roger is still starting" })),
                )
                    .into_response(),
            ),
        }
    }

    pub async fn start_on_hub(
        &self,
        thread: SpawnTaskRequest,
    ) -> Result<HubStart, SpawnTaskError> {
        match self.ports() {
            Some(ports) => ports.start_on_hub(thread).await,
            None => Ok(HubStart::Declined("Roger is still starting.".to_string())),
        }
    }

    pub async fn repo_updated(&self, project_id: &str, base_branch: &str) {
        if let Some(ports) = self.ports() {
            ports
                .repo_updated(project_id.to_string(), base_branch.to_string())
                .await;
        }
    }

    pub fn has_active_peers(&self) -> bool {
        self.ports().is_some_and(|ports| ports.has_active_peers())
    }

    pub fn is_hub(&self) -> bool {
        self.ports().is_some_and(|ports| ports.is_hub())
    }

    pub fn machine_role(&self) -> roger_protocol::MachineRole {
        match self.ports() {
            Some(ports) => ports.machine_role(),
            None => roger_protocol::MachineRole::NotSetUp,
        }
    }

    pub fn owns_workers(&self) -> bool {
        match self.ports() {
            Some(ports) => ports.machine_role() == roger_protocol::MachineRole::Hub,
            None => true,
        }
    }

    pub fn worker_ownership_error(&self) -> Option<String> {
        let ports = self.ports()?;
        match ports.machine_role() {
            roger_protocol::MachineRole::Hub => None,
            roger_protocol::MachineRole::Worker => {
                Some("This machine is a worker. Add workers on its hub.".to_string())
            }
            roger_protocol::MachineRole::Member => {
                Some("Workers belong to the hub. Manage them through the hub.".to_string())
            }
            roger_protocol::MachineRole::NotSetUp | roger_protocol::MachineRole::Unknown => {
                Some("Set this machine up as a hub first.".to_string())
            }
        }
    }

    pub fn hub_name(&self) -> Option<String> {
        self.ports()?.hub_name()
    }

    pub fn machine_name(&self) -> Option<String> {
        Some(self.ports()?.machine_name())
    }
}
