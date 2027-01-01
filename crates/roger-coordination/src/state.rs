#[cfg(feature = "desktop")]
use crate::auto_fix::AutoFix;
#[cfg(feature = "desktop")]
use crate::orchestrator::pair_card::WorkerPairCards;
#[cfg(feature = "desktop")]
use crate::orchestrator::repo_card::WorkspaceRepoCards;
#[cfg(feature = "desktop")]
use crate::orchestrator::terminal_card::TerminalCards;
use crate::orchestrator::test_runner::TaskTestRunner;
use crate::orchestrator::vault_cards::VaultCardStore;
use crate::orchestrator::OrchestratorCoordinator;
use crate::ports::ServerLink;
#[cfg(feature = "desktop")]
use crate::sandbox::{inside, SandboxManager};
use crate::db::Database;
use crate::events::EventHub;
use crate::integrations::approval_gate::ApprovalGate;
use crate::integrations::external::ExternalIntegrations;
use crate::mcp::registry::McpRegistry;
use crate::models::ActiveStreamSnapshot;
use crate::runtime::acp_manager::{AcpSessionManager, SessionTokenStore};
use crate::runtime::agent_registry::AgentRegistry;
use crate::vault::VaultBroker;
use crate::workspace::terminal::TerminalManager;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{oneshot, Mutex};
#[cfg(test)]
use uuid::Uuid;

pub use super::access::AuthContext;

pub struct ActiveStreamEntry {
    pub stream_id: String,
    pub cancel_tx: Option<oneshot::Sender<()>>,
    pub snapshot: ActiveStreamSnapshot,
    /// why: a quit already saved this reply, so its turn must not save it again.
    pub saved_by_quit: bool,
}

#[derive(Clone)]
pub struct AppState {
    pub db: Database,
    pub active_streams: Arc<Mutex<HashMap<String, ActiveStreamEntry>>>,
    pub agents: AgentRegistry,
    pub mcp: McpRegistry,
    pub acp_manager: AcpSessionManager,
    pub events: EventHub,
    pub session_tokens: SessionTokenStore,
    pub external: ExternalIntegrations,
    pub approval_gate: ApprovalGate,
    pub terminals: TerminalManager,
    pub orchestrator: OrchestratorCoordinator,
    pub test_runner: TaskTestRunner,
    #[cfg(feature = "desktop")]
    pub auto_fix: AutoFix,
    #[cfg(feature = "desktop")]
    pub sandboxes: SandboxManager,
    pub compute: Arc<crate::runtime::compute_monitor::ComputeMonitor>,
    pub workers: Arc<crate::orchestrator::nodes::WorkerNodeManager>,
    #[cfg(feature = "desktop")]
    pub worker_pair_cards: WorkerPairCards,
    #[cfg(feature = "desktop")]
    pub workspace_repo_cards: WorkspaceRepoCards,
    #[cfg(feature = "desktop")]
    pub terminal_cards: TerminalCards,
    pub vault: Arc<VaultBroker>,
    pub vault_cards: Arc<VaultCardStore>,
    pub data_dir: PathBuf,
    pub port: u16,
    pub server: ServerLink,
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
            Arc::new(mcp.clone()),
            session_tokens.clone(),
            Arc::new(events.clone()),
            port,
        );
        #[cfg(feature = "desktop")]
        let worker_pair_cards = WorkerPairCards::open(&data_dir, mcp.secrets().clone());
        #[cfg(feature = "desktop")]
        let workspace_repo_cards = WorkspaceRepoCards::open(&data_dir);
        #[cfg(feature = "desktop")]
        let terminal_cards = TerminalCards::open(&data_dir, inside::enabled());
        let vault = Arc::new(VaultBroker::open(&data_dir, mcp.secrets().clone()));
        let vault_cards = Arc::new(VaultCardStore::open(&data_dir));
        #[cfg(feature = "desktop")]
        let integration_urls = inside::integration_urls();
        #[cfg(not(feature = "desktop"))]
        let integration_urls = None;
        let external =
            ExternalIntegrations::with_data_dir_and_urls(data_dir.clone(), integration_urls);
        let approval_gate = ApprovalGate::with_refusal_check(
            crate::orchestrator::turbo::refuses_outside_actions,
        );
        let terminals = TerminalManager::new(Arc::new(events.clone()));
        let compute = Arc::new(crate::runtime::compute_monitor::ComputeMonitor::new());
        let orchestrator = OrchestratorCoordinator::new().waking_queue(compute.clone());
        let test_runner = TaskTestRunner::default();
        Self {
            db,
            active_streams: Arc::new(Mutex::new(HashMap::new())),
            agents,
            mcp,
            acp_manager,
            events,
            session_tokens,
            external,
            approval_gate,
            terminals,
            orchestrator,
            test_runner,
            #[cfg(feature = "desktop")]
            auto_fix: AutoFix::default(),
            #[cfg(feature = "desktop")]
            sandboxes: SandboxManager::new(),
            compute,
            workers: Arc::new(crate::orchestrator::nodes::WorkerNodeManager::new()),
            #[cfg(feature = "desktop")]
            worker_pair_cards,
            #[cfg(feature = "desktop")]
            workspace_repo_cards,
            #[cfg(feature = "desktop")]
            terminal_cards,
            vault,
            vault_cards,
            data_dir,
            port,
            server: ServerLink::default(),
        }
    }
}
