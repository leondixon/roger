use std::net::IpAddr;
use std::path::{Path, PathBuf};

/// why: everything the receiving Mac changes lives under these, so a test can point them at temp folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub root: PathBuf,
    pub other_data: Vec<PathBuf>,
}

impl Layout {
    pub fn data_dir(&self) -> PathBuf {
        self.root.join("data")
    }

    pub fn config_path(&self) -> PathBuf {
        self.root.join("config.json")
    }

    pub fn token_path(&self) -> PathBuf {
        self.root.join("token")
    }

    pub fn incoming_dir(&self, id: &str) -> PathBuf {
        self.root.join("incoming").join(id)
    }

    pub fn backup_dir(&self, id: &str) -> PathBuf {
        self.root.join("transfer-backups").join(id)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MachineFacts {
    pub name: String,
    pub free_bytes: u64,
    pub total_ram_bytes: u64,
    pub available_ram_bytes: u64,
    pub web_client: bool,
    pub tailscale_name: Option<String>,
    pub https_port_free: bool,
    pub funnel_off: bool,
    pub hub_service_installed: bool,
    pub warnings: Vec<String>,
}

/// why: launchd, Tailscale and the machine itself are stand-ins in tests.
pub trait HubHost: Send + Sync {
    fn layout(&self) -> Layout;
    fn facts(&self, https_port: u16) -> Result<MachineFacts, String>;
    fn bind_address(&self) -> Result<(IpAddr, u16), String>;
    fn start_service(&self, config_path: &Path) -> Result<(), String>;
    /// why: must not return until the hub process is gone, or two Macs could drive one worker.
    fn stop_service(&self, config_path: &Path) -> Result<(), String>;
    fn publish(&self, ip: IpAddr, port: u16, https_port: u16) -> Result<String, String>;
    fn unpublish(&self, https_port: u16) -> Result<(), String>;
    fn remove_worker_service(&self) -> Result<(), String>;
}
