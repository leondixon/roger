use crate::http::web;
use crate::hub::cli::{
    funnel_is_on_for_port, load_config, parse_tailscale_dns_name, publish_https,
    render_hub_launchd_plist, run_tailscale, serve_port_state, unpublish_https, ServePort,
    DEFAULT_HUB_PORT, HUB_LAUNCHD_LABEL, TAILSCALE_HTTPS_PORT,
};
use crate::hub::default_machine_name;
use crate::worker::cli::resolve_tailscale_ip;
use crate::worker::launchd::{
    install_launchd_plist, launchd_service_loaded, plist_path_for, remove_launchd_service_by_label,
    LAUNCHD_LABEL,
};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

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

    /// why: the secret store keeps its key outside `data_dir`, so removing a probe folder leaves it behind.
    fn forget_secret_key(&self, _data_dir: &Path) -> Result<(), String> {
        Ok(())
    }
}

const STOP_TIMEOUT: Duration = Duration::from_secs(30);
const STOP_POLL: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Default)]
pub struct SystemHost;

impl HubHost for SystemHost {
    fn layout(&self) -> Layout {
        let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
        let app_data = base.join("Clankers");
        Layout {
            root: base.join("roger-hub"),
            other_data: app_data.is_dir().then_some(app_data).into_iter().collect(),
        }
    }

    fn facts(&self, https_port: u16) -> Result<MachineFacts, String> {
        let mut system = sysinfo::System::new();
        system.refresh_memory();
        let exe = std::env::current_exe().map_err(|e| format!("find current executable: {e}"))?;
        let serve_status = run_tailscale(&args(&["serve", "status", "--json"]));
        let funnel_status = run_tailscale(&args(&["funnel", "status"]));
        Ok(MachineFacts {
            name: default_machine_name(),
            free_bytes: free_bytes(&self.layout().root)?,
            total_ram_bytes: system.total_memory(),
            available_ram_bytes: system.available_memory(),
            web_client: web::web_dir_candidates(None, exe.parent())
                .iter()
                .any(|dir| dir.is_dir()),
            tailscale_name: run_tailscale(&args(&["status", "--json"]))
                .and_then(|status| parse_tailscale_dns_name(&status))
                .ok(),
            https_port_free: serve_status
                .and_then(|json| serve_port_state(&json, https_port, None))
                .is_ok_and(|state| state == ServePort::Free),
            funnel_off: funnel_status
                .is_ok_and(|status| !funnel_is_on_for_port(&status, https_port)),
            hub_service_installed: plist_path_for(HUB_LAUNCHD_LABEL)?.is_file(),
            warnings: power_warnings(),
        })
    }

    fn bind_address(&self) -> Result<(IpAddr, u16), String> {
        Ok((resolve_tailscale_ip()?, DEFAULT_HUB_PORT))
    }

    fn start_service(&self, config_path: &Path) -> Result<(), String> {
        let config = load_config(config_path).map_err(|e| e.message().to_string())?;
        let exe = std::env::current_exe().map_err(|e| format!("find current executable: {e}"))?;
        let logs_dir = config.data_dir.join("logs");
        let plist = render_hub_launchd_plist(&exe, config_path, &logs_dir);
        install_launchd_plist(HUB_LAUNCHD_LABEL, &plist, &logs_dir).map(|_| ())
    }

    fn stop_service(&self, config_path: &Path) -> Result<(), String> {
        remove_launchd_service_by_label(HUB_LAUNCHD_LABEL)?;
        let address = load_config(config_path)
            .ok()
            .and_then(|c| Some(SocketAddr::new(c.bind_ip.parse().ok()?, c.port)));
        let deadline = Instant::now() + STOP_TIMEOUT;
        while launchd_service_loaded(HUB_LAUNCHD_LABEL) || address.is_some_and(port_is_open) {
            if Instant::now() > deadline {
                return Err("The hub is still running".to_string());
            }
            std::thread::sleep(STOP_POLL);
        }
        Ok(())
    }

    fn publish(&self, ip: IpAddr, port: u16, https_port: u16) -> Result<String, String> {
        refuse_default_https(https_port)?;
        publish_https(ip, port, https_port).map_err(|e| e.message().to_string())
    }

    fn unpublish(&self, https_port: u16) -> Result<(), String> {
        refuse_default_https(https_port)?;
        unpublish_https(https_port).map_err(|e| e.message().to_string())
    }

    fn remove_worker_service(&self) -> Result<(), String> {
        remove_launchd_service_by_label(LAUNCHD_LABEL)
    }

    fn forget_secret_key(&self, data_dir: &Path) -> Result<(), String> {
        if !cfg!(target_os = "macos") {
            return Ok(());
        }
        let account = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
        // why: the service name must match the one `mcp::secrets` creates its key under.
        Command::new("/usr/bin/security")
            .args(["delete-generic-password", "-s", "Roger MCP secrets", "-a"])
            .arg(account)
            .output()
            .map(|_| ())
            .map_err(|e| format!("run security: {e}"))
    }
}

pub fn port_is_open(address: SocketAddr) -> bool {
    TcpStream::connect_timeout(&address, Duration::from_millis(500)).is_ok()
}

fn refuse_default_https(https_port: u16) -> Result<(), String> {
    if https_port == TAILSCALE_HTTPS_PORT {
        return Err(format!(
            "Port {TAILSCALE_HTTPS_PORT} belongs to another app on this Mac"
        ));
    }
    Ok(())
}

fn args(raw: &[&str]) -> Vec<String> {
    raw.iter().map(ToString::to_string).collect()
}

pub(super) fn free_bytes(path: &Path) -> Result<u64, String> {
    let existing = path
        .ancestors()
        .find(|p| p.exists())
        .ok_or_else(|| format!("no existing folder above {}", path.display()))?;
    let c_path = std::ffi::CString::new(existing.as_os_str().as_encoded_bytes())
        .map_err(|e| e.to_string())?;
    // SAFETY: `statvfs` is plain data, so all zeroes is a valid value.
    let mut stats: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c_path` is NUL-terminated and `stats` is a valid place to write the result.
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut stats) } != 0 {
        return Err(format!(
            "read free space of {}: {}",
            existing.display(),
            std::io::Error::last_os_error()
        ));
    }
    Ok((stats.f_bavail as u64).saturating_mul(stats.f_frsize as u64))
}

fn power_warnings() -> Vec<String> {
    if !cfg!(target_os = "macos") {
        return Vec::new();
    }
    let mut warnings = Vec::new();
    let sleeps = Command::new("/usr/bin/pmset")
        .arg("-g")
        .output()
        .ok()
        .is_some_and(|out| system_sleep_enabled(&String::from_utf8_lossy(&out.stdout)));
    if sleeps {
        warnings.push("This Mac can go to sleep, which stops the hub".to_string());
    }
    let auto_login = Command::new("/usr/bin/defaults")
        .args([
            "read",
            "/Library/Preferences/com.apple.loginwindow",
            "autoLoginUser",
        ])
        .output()
        .ok()
        .is_some_and(|out| out.status.success());
    if !auto_login {
        warnings.push(
            "Automatic login is off, so after a restart the hub waits for someone to log in"
                .to_string(),
        );
    }
    warnings
}

fn system_sleep_enabled(pmset: &str) -> bool {
    pmset.lines().any(|line| {
        let mut words = line.split_whitespace();
        words.next() == Some("sleep") && words.next().is_some_and(|minutes| minutes != "0")
    })
}
