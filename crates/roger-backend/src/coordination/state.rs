use crate::coordination::auto_fix::AutoFix;
use crate::coordination::orchestrator::pair_card::WorkerPairCards;
use crate::coordination::orchestrator::repo_card::WorkspaceRepoCards;
use crate::coordination::orchestrator::terminal_card::TerminalCards;
use crate::coordination::orchestrator::test_runner::TaskTestRunner;
use crate::coordination::orchestrator::vault_cards::VaultCardStore;
use crate::coordination::orchestrator::OrchestratorCoordinator;
use crate::coordination::ports::ServerLink;
use crate::coordination::sandbox::{inside, SandboxManager};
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
    pub auto_fix: AutoFix,
    pub sandboxes: SandboxManager,
    pub compute: Arc<crate::runtime::compute_monitor::ComputeMonitor>,
    pub workers: Arc<crate::coordination::orchestrator::nodes::WorkerNodeManager>,
    pub worker_pair_cards: WorkerPairCards,
    pub workspace_repo_cards: WorkspaceRepoCards,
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
        let worker_pair_cards = WorkerPairCards::open(&data_dir, mcp.secrets().clone());
        let workspace_repo_cards = WorkspaceRepoCards::open(&data_dir);
        let terminal_cards = TerminalCards::open(&data_dir, inside::enabled());
        let vault = Arc::new(VaultBroker::open(&data_dir, mcp.secrets().clone()));
        let vault_cards = Arc::new(VaultCardStore::open(&data_dir));
        let external = ExternalIntegrations::with_data_dir_and_urls(
            data_dir.clone(),
            inside::integration_urls(),
        );
        let approval_gate = ApprovalGate::with_refusal_check(
            crate::coordination::orchestrator::turbo::refuses_outside_actions,
        );
        let terminals = TerminalManager::new(Arc::new(events.clone()));
        let orchestrator = OrchestratorCoordinator::new();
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
            auto_fix: AutoFix::default(),
            sandboxes: SandboxManager::new(),
            compute: Arc::new(crate::runtime::compute_monitor::ComputeMonitor::new()),
            workers: Arc::new(crate::coordination::orchestrator::nodes::WorkerNodeManager::new()),
            worker_pair_cards,
            workspace_repo_cards,
            terminal_cards,
            vault,
            vault_cards,
            data_dir,
            port,
            server: ServerLink::default(),
        }
    }
}
