//! HTTP & WebSocket transport layer split into focused thin-adapter submodules.

pub mod chats;
pub mod integrations;
pub mod projects;
pub mod settings;
pub mod system;
pub mod workers;
pub mod workspace;
pub mod ws;

use crate::coordination::auto_fix::{self, AutoFix};
use crate::coordination::orchestrator::test_runner::TaskTestRunner;
use crate::coordination::orchestrator::OrchestratorCoordinator;
use crate::coordination::sandbox::{self, SandboxManager};
use crate::db::Database;
use crate::hub::HubIdentity;
use crate::integrations::approval_gate::ApprovalGate;
use crate::integrations::external::ExternalIntegrations;
use crate::mcp::oauth::McpOAuth;
use crate::mcp::registry::McpRegistry;
use crate::mcp::setup::McpSetups;
use crate::mcp::sign_in::McpSignIns;
use crate::models::{ActiveStreamSnapshot, AppSettings, Chat, Project};
use crate::runtime::acp_manager::{AcpSessionManager, SessionTokenInfo, SessionTokenStore};
use crate::runtime::agent_registry::AgentRegistry;
use crate::runtime::agent_updates::AgentUpdateService;
use crate::sandbox_mode;
use crate::workspace::terminal::TerminalManager;
use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{oneshot, Mutex};
#[cfg(test)]
use uuid::Uuid;
use ws::EventHub;

pub(crate) use chats::{
    hand_off_threads_for_shutdown, resume_after_restart, with_paragraph_break,
};

pub(super) const MAX_ATTACHMENT_BYTES: usize = 25 * 1024 * 1024;

#[derive(Debug, Clone)]
pub enum AuthContext {
    UiClient,
    AgentSession(SessionTokenInfo),
}

pub struct ActiveStreamEntry {
    pub stream_id: String,
    pub cancel_tx: Option<oneshot::Sender<()>>,
    pub snapshot: ActiveStreamSnapshot,
}

#[derive(Clone)]
pub struct AppState {
    pub db: Database,
    pub active_streams: Arc<Mutex<HashMap<String, ActiveStreamEntry>>>,
    pub agents: AgentRegistry,
    pub mcp: McpRegistry,
    pub mcp_sign_ins: McpSignIns,
    pub mcp_oauth: McpOAuth,
    pub mcp_setups: McpSetups,
    pub agent_updates: AgentUpdateService,
    pub acp_manager: AcpSessionManager,
    pub events: EventHub,
    pub session_tokens: SessionTokenStore,
    pub external: ExternalIntegrations,
    pub approval_gate: ApprovalGate,
    pub terminals: TerminalManager,
    pub orchestrator: OrchestratorCoordinator,
    pub test_runner: TaskTestRunner,
    pub auto_fix: AutoFix,
    pub sandboxes: SandboxManager,
    pub compute: Arc<crate::runtime::compute_monitor::ComputeMonitor>,
    pub workers: Arc<crate::coordination::orchestrator::nodes::WorkerNodeManager>,
    pub data_dir: PathBuf,
    pub port: u16,
    pub hub_identity: HubIdentity,
}

impl AppState {
    #[cfg(test)]
    pub fn new(db: Database, agents: AgentRegistry, port: u16) -> Self {
        let tmp_dir = std::env::temp_dir().join(format!("roger-data-{}", Uuid::new_v4()));
        Self::new_with_data_dir(db, agents, tmp_dir, port)
    }

    pub fn new_with_data_dir(
        db: Database,
        agents: AgentRegistry,
        data_dir: PathBuf,
        port: u16,
    ) -> Self {
        let events = EventHub::new();
        let session_tokens = SessionTokenStore::new();
        let mcp = McpRegistry::open(&data_dir).expect("Failed to initialize McpRegistry");
        let acp_manager = AcpSessionManager::new(
            db.clone(),
            agents.clone(),
            mcp.clone(),
            session_tokens.clone(),
            events.clone(),
            port,
        );
        let mcp_sign_ins = McpSignIns::new(agents.clone(), mcp.clone());
        let mcp_oauth = McpOAuth::new(mcp.secrets().clone(), port);
        let mcp_setups = McpSetups::open(&data_dir, mcp.clone(), mcp_oauth.clone());
        let external = ExternalIntegrations::with_data_dir(data_dir.clone());
        let approval_gate = ApprovalGate::new();
        let terminals = TerminalManager::new(events.clone());
        let agent_updates = AgentUpdateService::new();
        let orchestrator = OrchestratorCoordinator::new();
        let test_runner = TaskTestRunner::default();
        let hub_identity =
            HubIdentity::local(&data_dir).expect("Failed to initialize machine_id");
        Self {
            db,
            active_streams: Arc::new(Mutex::new(HashMap::new())),
            agents,
            mcp,
            mcp_sign_ins,
            mcp_oauth,
            mcp_setups,
            agent_updates,
            acp_manager,
            events,
            session_tokens,
            external,
            approval_gate,
            terminals,
            orchestrator,
            test_runner,
            auto_fix: AutoFix::default(),
            sandboxes: SandboxManager::new(),
            compute: Arc::new(crate::runtime::compute_monitor::ComputeMonitor::new()),
            workers: Arc::new(crate::coordination::orchestrator::nodes::WorkerNodeManager::new()),
            data_dir,
            port,
            hub_identity,
        }
    }
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/api/ws", get(ws::ws_handler))
        .merge(settings::router())
        .merge(crate::hub::router())
        .merge(system::router())
        .merge(workers::router())
        .merge(chats::router())
        .merge(projects::router())
        .merge(workspace::router())
        .merge(integrations::router())
        .merge(crate::mcp::setup::routes::router())
        .merge(crate::coordination::orchestrator::orchestrator_router())
        .merge(crate::mcp::server::router())
        .merge(crate::mcp::relay::router())
        .merge(auto_fix::router(&state.auto_fix))
        .merge(sandbox::router())
        .merge(sandbox_mode::stand_in_router())
        .with_state(state)
}

pub(crate) struct ReceiverStream<T>(tokio::sync::mpsc::Receiver<T>);

impl<T> ReceiverStream<T> {
    pub(crate) fn new(rx: tokio::sync::mpsc::Receiver<T>) -> Self {
        Self(rx)
    }
}

impl<T> futures_util::Stream for ReceiverStream<T> {
    type Item = T;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

pub(super) fn err_resp(status: StatusCode, msg: String) -> Response {
    (status, Json(json!({ "error": msg }))).into_response()
}

pub(crate) fn resolve_chat_workspace(
    state: &AppState,
    chat: &Chat,
    settings: &AppSettings,
) -> PathBuf {
    if let Some(wt) = chat
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let wt_path = std::path::Path::new(wt);
        if wt_path.is_dir() {
            return wt_path.to_path_buf();
        }
    }
    resolve_project_workspace(state, chat.project_id.as_deref(), settings)
}

pub(super) fn resolve_project_workspace(
    state: &AppState,
    project_id: Option<&str>,
    settings: &AppSettings,
) -> PathBuf {
    if let Some(pid) = project_id {
        if let Ok(Some(proj)) = state.db.get_project(pid) {
            let p = proj.path.trim();
            if !p.is_empty() && std::path::Path::new(p).is_dir() {
                return PathBuf::from(p);
            }
        }
    }
    let cfg_dir = settings.antigravity_working_dir.trim();
    if !cfg_dir.is_empty() && std::path::Path::new(cfg_dir).is_dir() {
        return PathBuf::from(cfg_dir);
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// A chat's worktree, else its project's folder, else the configured working directory.
pub(super) fn resolve_request_workspace(
    chat: Option<&Chat>,
    project: Option<&Project>,
    settings: &AppSettings,
) -> PathBuf {
    chat.and_then(|c| c.worktree_path.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .or_else(|| {
            project
                .map(|p| p.path.trim())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .filter(|p| p.is_dir())
        })
        .or_else(|| {
            let configured = settings.antigravity_working_dir.trim();
            (!configured.is_empty())
                .then(|| PathBuf::from(configured))
                .filter(|p| p.is_dir())
        })
        .or_else(|| std::env::current_dir().ok().filter(|p| p.is_dir()))
        .unwrap_or_else(|| PathBuf::from("."))
}
