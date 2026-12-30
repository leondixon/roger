use crate::coordination::auto_fix::AutoFix;
use crate::coordination::orchestrator::pair_card::WorkerPairCards;
use crate::coordination::orchestrator::repo_card::WorkspaceRepoCards;
use crate::coordination::orchestrator::terminal_card::TerminalCards;
use crate::coordination::orchestrator::test_runner::TaskTestRunner;
use crate::coordination::orchestrator::vault_cards::VaultCardStore;
use crate::coordination::orchestrator::OrchestratorCoordinator;
use crate::coordination::sandbox::SandboxManager;
use crate::db::Database;
use crate::events::EventHub;
use crate::hub::HubIdentity;
use crate::integrations::approval_gate::ApprovalGate;
use crate::integrations::external::ExternalIntegrations;
use crate::mcp::oauth::McpOAuth;
use crate::mcp::registry::McpRegistry;
use crate::mcp::setup::McpSetups;
use crate::mcp::sign_in::McpSignIns;
use crate::models::ActiveStreamSnapshot;
use crate::runtime::acp_manager::{AcpSessionManager, SessionTokenStore};
use crate::runtime::agent_registry::AgentRegistry;
use crate::runtime::agent_updates::AgentUpdateService;
use crate::sync::SyncService;
use crate::vault::VaultBroker;
use crate::workspace::terminal::TerminalManager;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::{oneshot, Mutex};
#[cfg(test)]
use uuid::Uuid;

pub use crate::auth::AuthContext;
pub(crate) use crate::auth::MemberDevice;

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
    pub worker_pair_cards: WorkerPairCards,
    pub workspace_repo_cards: WorkspaceRepoCards,
    pub terminal_cards: TerminalCards,
    pub vault: Arc<VaultBroker>,
    pub vault_cards: Arc<VaultCardStore>,
    pub data_dir: PathBuf,
    pub port: u16,
    pub hub_identity: HubIdentity,
    pub sync: Arc<SyncService>,
    pub devices: crate::auth::devices::DeviceService,
    pub web_dir: Option<PathBuf>,
    pub hub_transfer: Arc<crate::hub::transfer::run::TransferService>,
    pub phone_app: Arc<crate::hub::phone_app::PhoneAppService>,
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
        let mcp_sign_ins = McpSignIns::new(agents.clone(), mcp.clone());
        let mcp_oauth = McpOAuth::new(mcp.secrets().clone(), port);
        let mcp_setups = McpSetups::open(&data_dir, mcp.clone(), mcp_oauth.clone());
        let worker_pair_cards = WorkerPairCards::open(&data_dir, mcp.secrets().clone());
        let workspace_repo_cards = WorkspaceRepoCards::open(&data_dir);
        let terminal_cards = TerminalCards::open(&data_dir, crate::sandbox_mode::enabled());
        let vault = Arc::new(VaultBroker::open(&data_dir, mcp.secrets().clone()));
        let vault_cards = Arc::new(VaultCardStore::open(&data_dir));
        let external = ExternalIntegrations::with_data_dir_and_urls(
            data_dir.clone(),
            crate::sandbox_mode::integration_urls(),
        );
        let approval_gate = ApprovalGate::with_refusal_check(
            crate::coordination::orchestrator::turbo::refuses_outside_actions,
        );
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
            worker_pair_cards,
            workspace_repo_cards,
            terminal_cards,
            vault,
            vault_cards,
            data_dir,
            port,
            sync: Arc::new(SyncService::new(&hub_identity.machine_id)),
            hub_identity,
            devices: crate::auth::devices::DeviceService::new(None),
            web_dir: None,
            hub_transfer: Arc::default(),
            phone_app: Arc::default(),
        }
    }
}
