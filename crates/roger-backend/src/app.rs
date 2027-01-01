use crate::auth::devices::DeviceService;
use crate::db::Database;
use crate::hub::transfer::run::TransferService;
use crate::http::view_sessions::ViewSessions;
use crate::hub::HubIdentity;
use crate::mcp::oauth::McpOAuth;
use crate::mcp::setup::McpSetups;
use crate::mcp::sign_in::McpSignIns;
use crate::ports::HubPorts;
use crate::runtime::agent_registry::AgentRegistry;
use crate::runtime::agent_updates::AgentUpdateService;
use crate::sync::SyncService;
use axum::extract::FromRef;
use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use roger_backend_models::worker_types::HubSetupRecord;
use roger_protocol::{HubInfo, MachineRole};

pub use crate::coordination::state::{ActiveStreamEntry, AppState, AuthContext};
pub(crate) use crate::auth::MemberDevice;

#[derive(Clone)]
pub struct ServerState {
    pub app: AppState,
    pub mcp_sign_ins: McpSignIns,
    pub mcp_oauth: McpOAuth,
    pub mcp_setups: McpSetups,
    pub agent_updates: AgentUpdateService,
    pub hub_identity: HubIdentity,
    pub hub_setup: Arc<RwLock<Option<HubSetupRecord>>>,
    pub worker_service_installed: Arc<AtomicBool>,
    pub sync: Arc<SyncService>,
    pub devices: DeviceService,
    pub web_dir: Option<PathBuf>,
    pub hub_transfer: Arc<TransferService>,
    pub phone_app: Arc<crate::hub::phone_app::PhoneAppService>,
    pub hub_updater: Arc<crate::hub::updater::HubUpdater>,
    pub views: ViewSessions,
}

impl ServerState {
    #[cfg(test)]
    pub fn new(db: Database, agents: AgentRegistry, port: u16) -> Self {
        let data_dir = std::env::temp_dir().join(format!("roger-data-{}", uuid::Uuid::new_v4()));
        Self::new_with_data_dir(db, agents, data_dir, port)
    }

    pub fn new_with_data_dir(
        db: Database,
        agents: AgentRegistry,
        data_dir: PathBuf,
        port: u16,
    ) -> Self {
        Self::around(AppState::new_with_data_dir(db, agents, data_dir, port))
    }

    fn around(app: AppState) -> Self {
        crate::build_stamp::install();
        let hub_identity =
            HubIdentity::local(&app.data_dir).expect("Failed to initialize machine_id");
        let saved_hub_setup = app.db.get_hub_setup().ok().flatten().filter(|s| s.enabled);
        let mcp_oauth = McpOAuth::new(app.mcp.secrets().clone(), app.port);
        Self {
            mcp_sign_ins: McpSignIns::new(app.agents.clone(), app.mcp.clone()),
            mcp_setups: McpSetups::open(&app.data_dir, app.mcp.clone(), mcp_oauth.clone()),
            mcp_oauth,
            agent_updates: AgentUpdateService::new(),
            sync: Arc::new(SyncService::new(&hub_identity.machine_id)),
            hub_identity,
            hub_setup: Arc::new(RwLock::new(saved_hub_setup)),
            worker_service_installed: Arc::new(AtomicBool::new(false)),
            devices: DeviceService::new(None),
            web_dir: None,
            hub_transfer: Arc::default(),
            phone_app: Arc::default(),
            hub_updater: Arc::new(crate::hub::updater::HubUpdater::new(&app.data_dir)),
            views: ViewSessions::new(app.data_dir.clone(), app.port),
            app,
        }
    }

    pub fn bind_ports(&self) {
        self.app.server.bind(Arc::new(HubPorts(self.clone())));
    }

    pub fn is_in_app_hub(&self) -> bool {
        !self.hub_identity.hub
            && self
                .hub_setup
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .is_some_and(|setup| setup.enabled)
    }

    pub fn is_hub(&self) -> bool {
        self.hub_identity.hub || self.is_in_app_hub()
    }

    pub fn effective_machine_name(&self) -> String {
        if !self.hub_identity.hub {
            if let Some(name) = self
                .hub_setup
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .filter(|setup| setup.enabled)
                .map(|setup| setup.name.trim())
                .filter(|name| !name.is_empty())
            {
                return name.to_string();
            }
        }
        self.hub_identity.name.clone()
    }

    pub fn set_worker_service_installed(&self, installed: bool) {
        self.worker_service_installed
            .store(installed, Ordering::Relaxed);
    }

    pub fn machine_role(&self) -> MachineRole {
        if self.is_hub() {
            return MachineRole::Hub;
        }
        if crate::sync::is_connected(self) {
            return MachineRole::Member;
        }
        if self.worker_service_installed.load(Ordering::Relaxed) {
            return MachineRole::Worker;
        }
        MachineRole::NotSetUp
    }

    pub fn hub_info(&self) -> Result<HubInfo, String> {
        let settings = self.db.get_settings()?;
        let role = self.machine_role();
        Ok(HubInfo {
            hub: role == MachineRole::Hub,
            name: self.effective_machine_name(),
            machine_id: self.hub_identity.machine_id.clone(),
            version: self.hub_identity.version.clone(),
            commit: self.hub_identity.commit.clone(),
            no_project_work: settings.local_no_project_work,
            role,
            can_stop_hub: self.is_in_app_hub(),
        })
    }
}

impl Deref for ServerState {
    type Target = AppState;

    fn deref(&self) -> &AppState {
        &self.app
    }
}

impl DerefMut for ServerState {
    fn deref_mut(&mut self) -> &mut AppState {
        &mut self.app
    }
}

impl FromRef<ServerState> for AppState {
    fn from_ref(state: &ServerState) -> Self {
        state.app.clone()
    }
}

#[cfg(test)]
impl From<AppState> for ServerState {
    fn from(app: AppState) -> Self {
        Self::around(app)
    }
}
