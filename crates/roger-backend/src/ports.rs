use crate::app::ServerState;
use crate::coordination::orchestrator::spawn::{HubStart, SpawnTaskError, SpawnTaskRequest};
use crate::coordination::ports::{McpCall, ServerPorts};
use crate::mcp::relay::relay;
use crate::mcp::server::integrations::handle_integrations_mcp;
use crate::mcp::server::orchestrator::{handle_orchestrator_mcp, OrchestratorMcpQuery};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue};
use axum::response::Response;
use axum::Extension;
use futures_util::future::BoxFuture;

pub struct HubPorts(pub ServerState);

impl ServerPorts for HubPorts {
    fn tunnel_mcp(&self, call: McpCall) -> BoxFuture<'static, Option<Response>> {
        let state = self.0.clone();
        Box::pin(async move {
            let auth = Some(Extension(call.auth));
            match call.path.as_str() {
                "/mcp/orchestrator" => Some(
                    handle_orchestrator_mcp(
                        State(state),
                        auth,
                        Query(OrchestratorMcpQuery { role: call.role }),
                        call.body,
                    )
                    .await,
                ),
                "/mcp/integrations" => Some(
                    handle_integrations_mcp(State(state.app), auth, call.body).await,
                ),
                other => {
                    let id = other.strip_prefix("/mcp/external/")?.to_string();
                    let mut headers = HeaderMap::new();
                    headers.insert(
                        header::CONTENT_TYPE,
                        HeaderValue::from_static("application/json"),
                    );
                    Some(relay(State(state), Path(id), call.method, auth, headers, call.body).await)
                }
            }
        })
    }

    fn start_on_hub(
        &self,
        thread: SpawnTaskRequest,
    ) -> BoxFuture<'static, Result<HubStart, SpawnTaskError>> {
        let state = self.0.clone();
        Box::pin(async move { state.sync.start_on_hub(&state, thread).await })
    }

    fn repo_updated(&self, project_id: String, base_branch: String) -> BoxFuture<'static, ()> {
        let state = self.0.clone();
        Box::pin(async move {
            state
                .sync
                .notify_repo_updated(&state, &project_id, &base_branch)
                .await;
        })
    }

    fn has_active_peers(&self) -> bool {
        self.0.sync.has_active_peers(self.0.is_hub())
    }

    fn is_hub(&self) -> bool {
        self.0.is_hub()
    }

    fn machine_role(&self) -> roger_protocol::MachineRole {
        self.0.machine_role()
    }

    fn hub_name(&self) -> Option<String> {
        self.0.sync.hub_name()
    }

    fn machine_name(&self) -> String {
        self.0.effective_machine_name()
    }
}
