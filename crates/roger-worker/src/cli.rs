use roger_mcp::secrets::write_private;
use roger_backend_models::models::AppSettings;
use roger_runtime::providers;
use crate::boot_guard::{self, BootCheck};
use crate::config_sync;
use crate::launchd;
use crate::protocol::{validate_worker_bind_ip, DEFAULT_WORKER_PORT};
use crate::server::{serve_worker, ExtraRoutes, WorkerServerConfig};
use crate::systemd;
use ring::rand::{SecureRandom, SystemRandom};
use roger_workspace::checkout::{
    validate_and_prepare_projects_root, DEFAULT_WORKER_PROJECTS_ROOT,
};
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use uuid::Uuid;

pub const WORKER_TOKEN_ENV: &str = "ROGER_WORKER_TOKEN";
pub const WORKER_DISABLE_TERMINALS_ENV: &str = "ROGER_WORKER_DISABLE_TERMINALS";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkerConfigFile {
    pub node_id: String,
    pub name: String,
    pub bind_ip: String,
    pub port: u16,
    pub data_dir: PathBuf,
    pub token_path: PathBuf,
    #[serde(default = "default_max_tasks")]
    pub max_concurrent_tasks: u32,
    #[serde(default = "default_max_heavy")]
    pub max_heavy_commands: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_dir: Option<PathBuf>,
    #[serde(default = "default_allow_terminals")]
    pub allow_terminals: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects_root: Option<String>,
}

fn default_allow_terminals() -> bool {
    true
}

fn default_max_tasks() -> u32 {
    2
}

fn default_max_heavy() -> u32 {
    2
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerInstallOutcome {
    Printed(String),
    Installed(PathBuf),
}

pub fn run_if_requested(extra: ExtraRoutes) -> Option<i32> {
    let args: Vec<String> = env::args().collect();
    if args.get(1).map(String::as_str) != Some("worker") {
        return None;
    }
    let sub = args.get(2).map(String::as_str).unwrap_or("help");
    let rest = if args.len() > 3 { &args[3..] } else { &[] };
    let res = match sub {
        "init" => cmd_init(rest),
        "install" => cmd_install(rest),
        "serve" => cmd_serve(rest, extra),
        "status" => cmd_status(rest),
        "rotate" => cmd_rotate(rest),
        "uninstall" => cmd_uninstall(rest),
        "help" | "--help" | "-h" => {
            print_help();
            Ok(())
        }
        other => Err(format!("Unknown worker subcommand '{other}'. Run `roger-backend worker help`.")),
    };
    match res {
        Ok(()) => Some(0),
        Err(e) => {
            eprintln!("ERROR: {e}");
            Some(1)
        }
    }
}

fn print_help() {
    println!(
        "Usage: roger-backend worker <subcommand> [options]\n\n\
         Subcommands:\n\
           init      Configure worker, generate token, and install background service\n\
           install   Install the background service (launchd/systemd) or print it with --print\n\
           serve     Run the headless worker HTTP/WebSocket server\n\
           status    Show worker configuration, agent availability, and service status\n\
           rotate    Generate and save a new pairing token\n\
           uninstall Unload and remove the background service"
    );
}

fn default_config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("roger-worker")
}

fn default_config_path() -> PathBuf {
    default_config_dir().join("config.json")
}

fn default_data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("roger-worker")
}

pub fn generate_secret_token(prefix: &str) -> Result<String, String> {
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "Failed to generate random token bytes".to_string())?;
    let mut out = String::with_capacity(prefix.len() + bytes.len() * 2);
    out.push_str(prefix);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    Ok(out)
}

fn generate_worker_token() -> Result<String, String> {
    generate_secret_token("rgw_")
}

fn generate_node_id() -> String {
    let short: String = Uuid::new_v4().simple().to_string().chars().take(12).collect();
    format!("wkr_{short}")
}

pub fn resolve_tailscale_ip() -> Result<IpAddr, String> {
    let out = Command::new("tailscale")
        .args(["ip", "-4"])
        .output()
        .map_err(|e| format!("Failed to run `tailscale ip -4`: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("`tailscale ip -4` failed: {stderr}"));
    }
    let first = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .ok_or_else(|| "Tailscale returned no IPv4 address".to_string())?
        .to_string();
    first
        .parse::<IpAddr>()
        .map_err(|e| format!("Invalid Tailscale IP '{first}': {e}"))
}

pub fn parse_flag_value(
    args: &[String],
    idx: &mut usize,
    flag: &str,
) -> Result<String, String> {
    *idx += 1;
    args.get(*idx)
        .cloned()
        .ok_or_else(|| format!("Missing value for {flag}"))
}

fn load_config(path: &Path) -> Result<WorkerConfigFile, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Failed to read worker config {}: {e}", path.display()))?;
    serde_json::from_str(&raw)
        .map_err(|e| format!("Failed to parse worker config {}: {e}", path.display()))
}

fn save_config(path: &Path, cfg: &WorkerConfigFile) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(cfg).map_err(|e| e.to_string())?;
    write_private(path, &json)
}

pub fn update_config_projects_root(
    config_path: &Path,
    projects_root: &str,
) -> Result<(), String> {
    if !config_path.is_file() {
        return Ok(());
    }
    let mut cfg = load_config(config_path)?;
    cfg.projects_root = Some(projects_root.to_string());
    save_config(config_path, &cfg)
}

pub fn default_host_name(fallback: &str) -> String {
    sysinfo::System::host_name()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback.to_string())
}

fn default_worker_name() -> String {
    default_host_name("roger-worker")
}

fn cmd_init(args: &[String]) -> Result<(), String> {
    let mut name: Option<String> = None;
    let mut port: u16 = DEFAULT_WORKER_PORT;
    let mut bind_arg: Option<String> = None;
    let mut data_dir = default_data_dir();
    let mut config_dir = default_config_dir();
    let mut projects_dir_arg = DEFAULT_WORKER_PROJECTS_ROOT.to_string();
    let mut allow_non_tailscale = false;
    let mut no_service = false;
    let mut skip_tools = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--name" => name = Some(parse_flag_value(args, &mut i, "--name")?),
            "--port" => {
                let raw = parse_flag_value(args, &mut i, "--port")?;
                port = raw
                    .parse::<u16>()
                    .map_err(|e| format!("Invalid --port '{raw}': {e}"))?;
            }
            "--bind" => bind_arg = Some(parse_flag_value(args, &mut i, "--bind")?),
            "--data-dir" => data_dir = PathBuf::from(parse_flag_value(args, &mut i, "--data-dir")?),
            "--config-dir" => {
                config_dir = PathBuf::from(parse_flag_value(args, &mut i, "--config-dir")?)
            }
            "--projects-dir" => {
                projects_dir_arg = parse_flag_value(args, &mut i, "--projects-dir")?
            }
            "--allow-non-tailscale" => allow_non_tailscale = true,
            "--no-launchd" | "--no-service" => no_service = true,
            "--skip-tools" => skip_tools = true,
            other => return Err(format!("Unknown option '{other}' for worker init")),
        }
        i += 1;
    }

    let bind_ip: IpAddr = match bind_arg {
        Some(raw) => raw
            .trim()
            .parse::<IpAddr>()
            .map_err(|e| format!("Invalid --bind IP '{raw}': {e}"))?,
        None => resolve_tailscale_ip()?,
    };
    validate_worker_bind_ip(bind_ip, allow_non_tailscale)?;

    let projects_root_path = validate_and_prepare_projects_root(&projects_dir_arg)?;
    let projects_root_str = projects_root_path.to_string_lossy().to_string();

    fs::create_dir_all(&config_dir)
        .map_err(|e| format!("create {}: {e}", config_dir.display()))?;
    fs::create_dir_all(&data_dir).map_err(|e| format!("create {}: {e}", data_dir.display()))?;

    let token_path = config_dir.join("token");
    let token = generate_worker_token()?;
    write_private(&token_path, token.as_bytes())?;

    let config_path = config_dir.join("config.json");
    let cfg = WorkerConfigFile {
        node_id: generate_node_id(),
        name: name.unwrap_or_else(default_worker_name),
        bind_ip: bind_ip.to_string(),
        port,
        data_dir: data_dir.clone(),
        token_path: token_path.clone(),
        max_concurrent_tasks: default_max_tasks(),
        max_heavy_commands: default_max_heavy(),
        source_dir: None,
        allow_terminals: true,
        projects_root: Some(projects_root_str.clone()),
    };
    save_config(&config_path, &cfg)?;

    if !skip_tools {
        roger_runtime::toolchain::setup_step();
    }

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("runtime init failed: {e}"))?;
    let checks = rt.block_on(providers::check_all_integrations(&AppSettings::default()));

    let mut installed_systemd = false;
    let (service_label, service_note) = if no_service {
        if cfg!(target_os = "linux") {
            ("systemd", "skipped".to_string())
        } else {
            ("launchd", "skipped".to_string())
        }
    } else if cfg!(target_os = "macos") {
        let exe = env::current_exe().map_err(|e| format!("find current executable: {e}"))?;
        let logs_dir = data_dir.join("logs");
        let note = match launchd::install_launchd_service(&exe, &config_path, &logs_dir) {
            Ok(plist) => format!("installed ({})", plist.display()),
            Err(e) => format!("failed ({e})"),
        };
        ("launchd", note)
    } else if cfg!(target_os = "linux") {
        let exe = env::current_exe().map_err(|e| format!("find current executable: {e}"))?;
        let note = match systemd::install_worker_service(&exe, &config_path) {
            Ok(unit) => {
                installed_systemd = true;
                format!("installed ({})", unit.display())
            }
            Err(e) => format!("failed ({e})"),
        };
        ("systemd", note)
    } else {
        ("service", "unsupported on this OS".to_string())
    };

    println!("Roger worker initialized");
    println!("  Node ID:       {}", cfg.node_id);
    println!("  Name:          {}", cfg.name);
    println!("  Worker URL:    http://{bind_ip}:{port}");
    println!("  Pairing Token: {token}");
    println!("  Config:        {}", config_path.display());
    println!("  Token File:    {} (0600)", token_path.display());
    println!("  Data Dir:      {}", data_dir.display());
    println!("  Projects Dir:  {projects_root_str}");
    println!(
        "  Agents:        claude={}, agy={}",
        if checks.claude_code.available { "ready" } else { "missing" },
        if checks.antigravity.available { "ready" } else { "missing" }
    );
    println!("  {service_label}:       {service_note}");
    if installed_systemd {
        println!("  {}", systemd::LINGER_HINT);
    }
    Ok(())
}

pub fn run_worker_install(
    args: &[String],
    default_binary: &Path,
) -> Result<Option<WorkerInstallOutcome>, String> {
    let mut config_path = default_config_path();
    let mut binary_path = default_binary.to_path_buf();
    let mut logs_dir_arg: Option<PathBuf> = None;
    let mut print_only = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!(
                    "Usage: roger-backend worker install [options]\n\n\
                     Options:\n\
                       --config <file>    Path to worker config.json\n\
                       --binary <file>    Path to roger-backend executable (default: current binary)\n\
                       --logs-dir <dir>   Override launchd log folder (macOS)\n\
                       --print            Print the service definition without installing it"
                );
                return Ok(None);
            }
            "--config" => {
                config_path = PathBuf::from(parse_flag_value(args, &mut i, "--config")?);
            }
            "--binary" => {
                binary_path = PathBuf::from(parse_flag_value(args, &mut i, "--binary")?);
            }
            "--logs-dir" => {
                logs_dir_arg = Some(PathBuf::from(parse_flag_value(args, &mut i, "--logs-dir")?));
            }
            "--print" => print_only = true,
            other => return Err(format!("Unknown option '{other}' for worker install")),
        }
        i += 1;
    }

    let config_path = std::path::absolute(&config_path)
        .map_err(|e| format!("resolve {}: {e}", config_path.display()))?;
    let binary_path = std::path::absolute(&binary_path)
        .map_err(|e| format!("resolve {}: {e}", binary_path.display()))?;
    let logs_dir_arg = logs_dir_arg
        .as_deref()
        .map(|p| std::path::absolute(p).map_err(|e| format!("resolve {}: {e}", p.display())))
        .transpose()?;

    if print_only {
        if cfg!(target_os = "macos") {
            let logs_dir = if let Some(dir) = logs_dir_arg {
                dir
            } else if config_path.is_file() {
                load_config(&config_path)?.data_dir.join("logs")
            } else {
                default_data_dir().join("logs")
            };
            let xml = launchd::render_launchd_plist(&binary_path, &config_path, &logs_dir);
            return Ok(Some(WorkerInstallOutcome::Printed(xml)));
        }
        if cfg!(target_os = "linux") {
            let unit = systemd::render_worker_unit(&binary_path, &config_path);
            return Ok(Some(WorkerInstallOutcome::Printed(unit)));
        }
        return Err(
            "Service installation is only supported on macOS (launchd) and Linux (systemd)"
                .to_string(),
        );
    }

    let cfg = load_config(&config_path)?;
    if cfg!(target_os = "macos") {
        let logs_dir = logs_dir_arg.unwrap_or_else(|| cfg.data_dir.join("logs"));
        let plist = launchd::install_launchd_service(&binary_path, &config_path, &logs_dir)?;
        Ok(Some(WorkerInstallOutcome::Installed(plist)))
    } else if cfg!(target_os = "linux") {
        let unit = systemd::install_worker_service(&binary_path, &config_path)?;
        Ok(Some(WorkerInstallOutcome::Installed(unit)))
    } else {
        Err(
            "Service installation is only supported on macOS (launchd) and Linux (systemd)"
                .to_string(),
        )
    }
}

fn cmd_install(args: &[String]) -> Result<(), String> {
    let exe = env::current_exe().map_err(|e| format!("find current executable: {e}"))?;
    match run_worker_install(args, &exe)? {
        None => Ok(()),
        Some(WorkerInstallOutcome::Printed(content)) => {
            print!("{content}");
            Ok(())
        }
        Some(WorkerInstallOutcome::Installed(path)) => {
            if cfg!(target_os = "linux") {
                println!(
                    "Installed systemd user unit ({}) at {}",
                    systemd::SYSTEMD_WORKER_UNIT,
                    path.display()
                );
                println!("  {}", systemd::LINGER_HINT);
            } else {
                println!(
                    "Installed launchd service ({}) at {}",
                    launchd::LAUNCHD_LABEL,
                    path.display()
                );
            }
            Ok(())
        }
    }
}

fn cmd_serve(args: &[String], extra: ExtraRoutes) -> Result<(), String> {
    let env_token = env::var(WORKER_TOKEN_ENV)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    env::remove_var(WORKER_TOKEN_ENV);

    let mut config_path = default_config_path();
    let mut explicit_config = false;
    let mut bind_arg: Option<String> = None;
    let mut port_arg: Option<u16> = None;
    let mut data_dir_arg: Option<PathBuf> = None;
    let mut token_arg: Option<String> = None;
    let mut token_file_arg: Option<PathBuf> = None;
    let mut allow_non_tailscale = false;
    let mut disable_terminals = env::var(WORKER_DISABLE_TERMINALS_ENV)
        .ok()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"));

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--config" => {
                config_path = PathBuf::from(parse_flag_value(args, &mut i, "--config")?);
                explicit_config = true;
            }
            "--bind" => bind_arg = Some(parse_flag_value(args, &mut i, "--bind")?),
            "--port" => {
                let raw = parse_flag_value(args, &mut i, "--port")?;
                port_arg = Some(
                    raw.parse::<u16>()
                        .map_err(|e| format!("Invalid --port '{raw}': {e}"))?,
                );
            }
            "--data-dir" => {
                data_dir_arg = Some(PathBuf::from(parse_flag_value(args, &mut i, "--data-dir")?))
            }
            "--token" => token_arg = Some(parse_flag_value(args, &mut i, "--token")?),
            "--token-file" => {
                token_file_arg = Some(PathBuf::from(parse_flag_value(
                    args,
                    &mut i,
                    "--token-file",
                )?))
            }
            "--allow-non-tailscale" => allow_non_tailscale = true,
            "--disable-terminals" => disable_terminals = true,
            other => return Err(format!("Unknown option '{other}' for worker serve")),
        }
        i += 1;
    }

    let file_cfg = if explicit_config || config_path.is_file() {
        Some(load_config(&config_path)?)
    } else {
        None
    };

    let node_id = file_cfg
        .as_ref()
        .map(|c| c.node_id.clone())
        .unwrap_or_else(generate_node_id);
    let worker_name = file_cfg
        .as_ref()
        .map(|c| c.name.clone())
        .unwrap_or_else(default_worker_name);
    let bind_ip_str = bind_arg
        .or_else(|| file_cfg.as_ref().map(|c| c.bind_ip.clone()))
        .ok_or_else(|| "Missing --bind and no worker config.json found".to_string())?;
    let bind_ip: IpAddr = bind_ip_str
        .trim()
        .parse::<IpAddr>()
        .map_err(|e| format!("Invalid bind IP '{bind_ip_str}': {e}"))?;
    validate_worker_bind_ip(bind_ip, allow_non_tailscale)?;

    let port = port_arg
        .or_else(|| file_cfg.as_ref().map(|c| c.port))
        .unwrap_or(DEFAULT_WORKER_PORT);
    let data_dir = data_dir_arg
        .or_else(|| file_cfg.as_ref().map(|c| c.data_dir.clone()))
        .unwrap_or_else(default_data_dir);
    let update_target = crate::self_update::UpdateTarget::this_program()?;
    let update_watch = guard_boot(&data_dir, &update_target)?;
    let max_concurrent_tasks = file_cfg
        .as_ref()
        .map(|c| c.max_concurrent_tasks)
        .unwrap_or_else(default_max_tasks);
    let max_heavy_commands = file_cfg
        .as_ref()
        .map(|c| c.max_heavy_commands)
        .unwrap_or_else(default_max_heavy);

    let token = if let Some(tok) = token_arg.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        tok
    } else if let Some(tok_file) = token_file_arg {
        fs::read_to_string(&tok_file)
            .map_err(|e| format!("Failed to read token file {}: {e}", tok_file.display()))?
            .trim()
            .to_string()
    } else if let Some(tok) = env_token {
        tok
    } else if let Some(cfg) = &file_cfg {
        fs::read_to_string(&cfg.token_path)
            .map_err(|e| format!("Failed to read token file {}: {e}", cfg.token_path.display()))?
            .trim()
            .to_string()
    } else {
        return Err("Worker token required (--token, --token-file, ROGER_WORKER_TOKEN, or config.json)".to_string());
    };
    if token.is_empty() {
        return Err("Worker token cannot be empty".to_string());
    }

    let allow_terminals =
        file_cfg.as_ref().map(|c| c.allow_terminals).unwrap_or(true) && !disable_terminals;
    let resolved_config_path = file_cfg.as_ref().map(|_| config_path.clone());
    let projects_root = file_cfg.as_ref().and_then(|c| c.projects_root.clone());
    let server_cfg = WorkerServerConfig {
        node_id,
        worker_name,
        bind_ip,
        port,
        data_dir,
        token,
        max_concurrent_tasks,
        max_heavy_commands,
        register_mock_agent: false,
        update_target: Some(update_target),
        source_dir: file_cfg.and_then(|c| c.source_dir),
        allow_terminals,
        config_path: resolved_config_path,
        projects_root,
    };

    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("Failed to start Tokio runtime: {e}"))?
        .block_on(serve_worker(server_cfg, extra, update_watch))
}

fn guard_boot(
    data_dir: &Path,
    target: &crate::self_update::UpdateTarget,
) -> Result<Option<boot_guard::Watch>, String> {
    let restart = target.restart.clone();
    // why: run by hand nothing restarts an exited worker, so the restored build replaces it.
    let limits = boot_guard::Limits {
        exit: Arc::new(move |_| restart()),
        ..Default::default()
    };
    match boot_guard::check_on_boot(data_dir, &target.exe, &limits) {
        BootCheck::Pending(update) => Ok(Some(boot_guard::watch(data_dir, update, limits))),
        BootCheck::RolledBack(rolled_back) => {
            (target.restart)();
            Err(rolled_back.reason)
        }
        BootCheck::Clean | BootCheck::NotRestored(_) => Ok(None),
    }
}

fn cmd_status(args: &[String]) -> Result<(), String> {
    let mut config_path = default_config_path();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--config" => config_path = PathBuf::from(parse_flag_value(args, &mut i, "--config")?),
            other => return Err(format!("Unknown option '{other}' for worker status")),
        }
        i += 1;
    }

    let cfg = load_config(&config_path)?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("runtime init failed: {e}"))?;
    let checks = rt.block_on(providers::check_all_integrations(&AppSettings::default()));
    let marker = config_sync::load_synced_marker(&cfg.data_dir);
    let (service_label, service_status) = if cfg!(target_os = "macos") {
        let status = match launchd::plist_path() {
            Ok(p) if p.is_file() => format!("installed ({})", p.display()),
            Ok(p) => format!("not installed ({})", p.display()),
            Err(e) => format!("unknown ({e})"),
        };
        ("launchd", status)
    } else if cfg!(target_os = "linux") {
        let status = match systemd::worker_unit_path() {
            Ok(p) if p.is_file() => format!("installed ({})", p.display()),
            Ok(p) => format!("not installed ({})", p.display()),
            Err(e) => format!("unknown ({e})"),
        };
        ("systemd", status)
    } else {
        ("service", "unsupported".to_string())
    };

    println!("Roger worker status");
    println!("  Node ID:     {}", cfg.node_id);
    println!("  Name:        {}", cfg.name);
    println!("  Bind:        {}:{}", cfg.bind_ip, cfg.port);
    println!("  Data Dir:    {}", cfg.data_dir.display());
    println!(
        "  Projects Dir: {}",
        cfg.projects_root
            .as_deref()
            .unwrap_or(DEFAULT_WORKER_PROJECTS_ROOT)
    );
    println!(
        "  Token File:  {} ({})",
        cfg.token_path.display(),
        if cfg.token_path.is_file() { "present" } else { "missing" }
    );
    println!(
        "  Agents:      claude={}, agy={}",
        if checks.claude_code.available { "ready" } else { "missing" },
        if checks.antigravity.available { "ready" } else { "missing" }
    );
    match marker {
        Some(m) => println!("  Config Sync: {} (at {})", m.config_hash, m.synced_at),
        None => println!("  Config Sync: not synced yet"),
    }
    println!("  {service_label}:     {service_status}");
    Ok(())
}

fn cmd_rotate(args: &[String]) -> Result<(), String> {
    let mut config_path = default_config_path();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--config" => config_path = PathBuf::from(parse_flag_value(args, &mut i, "--config")?),
            other => return Err(format!("Unknown option '{other}' for worker rotate")),
        }
        i += 1;
    }
    let cfg = load_config(&config_path)?;
    let token = generate_worker_token()?;
    write_private(&cfg.token_path, token.as_bytes())?;
    println!("Rotated pairing token for {} ({})", cfg.name, cfg.node_id);
    println!("  New Pairing Token: {token}");
    Ok(())
}

fn cmd_uninstall(args: &[String]) -> Result<(), String> {
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--config" => {
                let _ = parse_flag_value(args, &mut i, "--config")?;
            }
            other => return Err(format!("Unknown option '{other}' for worker uninstall")),
        }
        i += 1;
    }
    if cfg!(target_os = "macos") {
        let removed = launchd::uninstall_launchd_service()?;
        if removed {
            println!("Uninstalled launchd service ({})", launchd::LAUNCHD_LABEL);
        } else {
            println!("launchd service ({}) was not installed", launchd::LAUNCHD_LABEL);
        }
        Ok(())
    } else if cfg!(target_os = "linux") {
        let removed = systemd::uninstall_worker_service()?;
        if removed {
            println!(
                "Uninstalled systemd user unit ({})",
                systemd::SYSTEMD_WORKER_UNIT
            );
        } else {
            println!(
                "systemd user unit ({}) was not installed",
                systemd::SYSTEMD_WORKER_UNIT
            );
        }
        Ok(())
    } else {
        Err(
            "Service uninstallation is only supported on macOS (launchd) and Linux (systemd)"
                .to_string(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_protocol::ToolId;
    use roger_runtime::toolchain::{missing_tools, stand_ins::StandIns};

    #[test]
    fn worker_init_installs_what_is_missing_and_finishes_when_one_fails() {
        let tools = StandIns::new();
        let dir = tools.path().display().to_string();
        for present in ["git", "node", "claude-code", "github-cli"] {
            tools.script(present, "echo 1.0");
            tools.script(&format!("install-{present}"), &format!("touch {dir}/again"));
        }
        tools.script("install-rust", &format!("cp {dir}/git {dir}/rust"));
        tools.script("install-cargo-nextest", "exit 6");
        let init = |name: &str, extra: &[&str]| {
            let root = tools.path().join(name);
            let path = |leaf: &str| root.join(leaf).display().to_string();
            let mut args: Vec<String> = [
                "--bind",
                "127.0.0.1",
                "--allow-non-tailscale",
                "--no-service",
                "--data-dir",
                &path("data"),
                "--config-dir",
                &path("config"),
                "--projects-dir",
                &path("projects"),
            ]
            .map(str::to_string)
            .to_vec();
            args.extend(extra.iter().map(|arg| arg.to_string()));
            cmd_init(&args).unwrap();
            assert!(root.join("config/config.json").is_file());
        };

        init("skipped", &["--skip-tools"]);
        assert_eq!(missing_tools(), [ToolId::Rust, ToolId::CargoNextest]);
        init("checked", &[]);
        assert_eq!(missing_tools(), [ToolId::CargoNextest]);
        assert!(!tools.path().join("again").exists());
    }

    #[test]
    fn worker_install_print_renders_platform_service() {
        let args = vec![
            "--print".to_string(),
            "--config".to_string(),
            "/tmp/roger-worker-test/config.json".to_string(),
            "--logs-dir".to_string(),
            "/tmp/roger-worker-test/logs".to_string(),
        ];
        let outcome = run_worker_install(&args, Path::new("/usr/local/bin/roger-backend"));
        if cfg!(target_os = "macos") {
            let Ok(Some(WorkerInstallOutcome::Printed(xml))) = outcome else {
                panic!("expected printed launchd plist, got {outcome:?}");
            };
            assert!(xml.contains("<string>com.roger.worker</string>"));
            assert!(xml.contains("<string>worker</string>"));
            assert!(xml.contains("<string>/tmp/roger-worker-test/config.json</string>"));
        } else if cfg!(target_os = "linux") {
            let Ok(Some(WorkerInstallOutcome::Printed(unit))) = outcome else {
                panic!("expected printed systemd unit, got {outcome:?}");
            };
            assert!(unit.contains("Description=Roger worker"));
            assert!(unit.contains(
                "ExecStart=/usr/local/bin/roger-backend worker serve --config /tmp/roger-worker-test/config.json"
            ));
        } else {
            assert!(outcome.is_err());
        }
    }
}
