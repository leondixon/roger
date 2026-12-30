use crate::http::web;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use crate::hub::cli::load_config;
#[cfg(target_os = "macos")]
use crate::hub::cli::{render_hub_launchd_plist, HUB_LAUNCHD_LABEL};
use crate::hub::cli::{
    funnel_is_on_for_port, parse_tailscale_dns_name, publish_https, run_tailscale,
    serve_port_state, unpublish_https, ServePort, DEFAULT_HUB_PORT, TAILSCALE_HTTPS_PORT,
};
use crate::hub::default_machine_name;
use crate::worker::cli::resolve_tailscale_ip;
#[cfg(target_os = "macos")]
use crate::worker::launchd::{
    install_launchd_plist, launchd_service_loaded, plist_path_for, remove_launchd_service_by_label,
    LAUNCHD_LABEL,
};
#[cfg(target_os = "linux")]
use crate::worker::systemd::{self, SYSTEMD_HUB_UNIT, SYSTEMD_WORKER_UNIT};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::time::Instant;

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

#[cfg(any(target_os = "macos", target_os = "linux"))]
const STOP_TIMEOUT: Duration = Duration::from_secs(30);
#[cfg(any(target_os = "macos", target_os = "linux"))]
const STOP_POLL: Duration = Duration::from_millis(200);

pub(crate) fn hub_service_installed() -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        plist_path_for(HUB_LAUNCHD_LABEL).map(|p| p.is_file())
    }
    #[cfg(target_os = "linux")]
    {
        systemd::hub_unit_path().map(|p| p.is_file())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Ok(false)
    }
}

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
            hub_service_installed: hub_service_installed()?,
            warnings: power_warnings(),
        })
    }

    fn bind_address(&self) -> Result<(IpAddr, u16), String> {
        Ok((resolve_tailscale_ip()?, DEFAULT_HUB_PORT))
    }

    fn start_service(&self, config_path: &Path) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            let config = load_config(config_path).map_err(|e| e.message().to_string())?;
            let exe =
                std::env::current_exe().map_err(|e| format!("find current executable: {e}"))?;
            let logs_dir = config.data_dir.join("logs");
            let plist = render_hub_launchd_plist(&exe, config_path, &logs_dir);
            install_launchd_plist(HUB_LAUNCHD_LABEL, &plist, &logs_dir).map(|_| ())
        }
        #[cfg(target_os = "linux")]
        {
            let _ = load_config(config_path).map_err(|e| e.message().to_string())?;
            let exe =
                std::env::current_exe().map_err(|e| format!("find current executable: {e}"))?;
            systemd::install_hub_service(&exe, config_path).map(|_| ())
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = config_path;
            Err("Hub service installation is only supported on macOS and Linux".to_string())
        }
    }

    fn stop_service(&self, config_path: &Path) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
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
        #[cfg(target_os = "linux")]
        {
            systemd::remove_systemd_unit(SYSTEMD_HUB_UNIT)?;
            let address = load_config(config_path)
                .ok()
                .and_then(|c| Some(SocketAddr::new(c.bind_ip.parse().ok()?, c.port)));
            let deadline = Instant::now() + STOP_TIMEOUT;
            while systemd::systemd_unit_active(SYSTEMD_HUB_UNIT)
                || address.is_some_and(port_is_open)
            {
                if Instant::now() > deadline {
                    return Err("The hub is still running".to_string());
                }
                std::thread::sleep(STOP_POLL);
            }
            Ok(())
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = config_path;
            Err("Hub service removal is only supported on macOS and Linux".to_string())
        }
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
        #[cfg(target_os = "macos")]
        {
            remove_launchd_service_by_label(LAUNCHD_LABEL)
        }
        #[cfg(target_os = "linux")]
        {
            systemd::remove_systemd_unit(SYSTEMD_WORKER_UNIT)
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            Ok(())
        }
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
            "Port {TAILSCALE_HTTPS_PORT} is reserved and cannot be overwritten by hub transfer"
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
    #[cfg(target_os = "macos")]
    {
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
    #[cfg(target_os = "linux")]
    {
        let mut warnings = Vec::new();
        if systemd::linger_enabled() == Some(false) {
            warnings.push(
                "User lingering is off, so the hub stops when you log out and won't start on reboot. Run `loginctl enable-linger $USER`."
                    .to_string(),
            );
        }
        warnings
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Vec::new()
    }
}

#[cfg(target_os = "macos")]
fn system_sleep_enabled(pmset: &str) -> bool {
    pmset.lines().any(|line| {
        let mut words = line.split_whitespace();
        words.next() == Some("sleep") && words.next().is_some_and(|minutes| minutes != "0")
    })
}
