use crate::http::web;
use crate::hub::{backup, updater};
use crate::hub::{load_or_create_machine_id, read_machine_id};
use crate::mcp::secrets::write_private;
use crate::runtime::acp_transport::BACKEND_AUTH_TOKEN_ENV;
use crate::worker::boot_guard::{self, BootCheck, Limits};
use crate::worker::cli::{
    default_host_name, generate_secret_token, parse_flag_value, resolve_tailscale_ip,
};
use crate::worker::launchd::{
    install_launchd_plist, launchd_path_env, plist_path_for, uninstall_launchd_service_for,
    xml_escape,
};
use crate::worker::protocol::validate_worker_bind_ip;
use crate::worker::self_update::{restart_under_supervisor, UpdateTarget};
use crate::worker::systemd::{self, SYSTEMD_HUB_UNIT};
use crate::ServeConfig;
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const DEFAULT_HUB_PORT: u16 = 47820;
pub const HUB_LAUNCHD_LABEL: &str = "com.roger.hub";
pub const HUB_TOKEN_ENV: &str = "ROGER_HUB_TOKEN";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HubConfigFile {
    pub name: String,
    pub bind_ip: String,
    pub port: u16,
    pub data_dir: PathBuf,
    pub token_path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubCliError {
    Usage(String),
    Runtime(String),
}

impl HubCliError {
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Usage(_) => 2,
            Self::Runtime(_) => 1,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Usage(msg) | Self::Runtime(msg) => msg,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitSummary {
    pub config_path: PathBuf,
    pub machine_id: String,
    pub config: HubConfigFile,
    pub skip_tools: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedHubServe {
    pub name: String,
    pub bind_ip: IpAddr,
    pub port: u16,
    pub data_dir: PathBuf,
    pub token: String,
    pub public_url: Option<String>,
    pub config_path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallOutcome {
    Printed(String),
    Installed(PathBuf),
}

pub fn run_if_requested() -> Option<i32> {
    let args: Vec<String> = env::args().collect();
    if args.get(1).map(String::as_str) != Some("hub") {
        return None;
    }
    let sub = args.get(2).map(String::as_str).unwrap_or("help");
    let rest = if args.len() > 3 { &args[3..] } else { &[] };
    let res = match sub {
        "init" => cmd_init(rest),
        "serve" => cmd_serve(rest),
        updater::REHEARSE_COMMAND => cmd_rehearse(rest),
        "serve-https" => cmd_serve_https(rest),
        "status" => cmd_status(rest),
        "install" => cmd_install(rest),
        "uninstall" => cmd_uninstall(rest),
        "help" | "--help" | "-h" => {
            print_help();
            Ok(())
        }
        other => Err(HubCliError::Usage(format!(
            "Unknown hub subcommand '{other}'. Run `roger-backend hub help`."
        ))),
    };
    match res {
        Ok(()) => Some(0),
        Err(err) => {
            eprintln!("ERROR: {}", err.message());
            Some(err.exit_code())
        }
    }
}

fn print_help() {
    println!(
        "Usage: roger-backend hub <subcommand> [options]\n\n\
         Subcommands:\n\
           init       Configure hub, generate 0600 token file, and write config.json (--data-dir required)\n\
           serve      Run the Roger backend in hub mode with daily SQLite backups\n\
           serve-https  Publish the hub over HTTPS with `tailscale serve` (needed for the phone app)\n\
           status     Show hub configuration, machine ID, backup, and service status\n\
           install    Install the background service (launchd/systemd) or print it with --print\n\
           uninstall  Unload and remove the background service"
    );
}

fn default_config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("roger-hub")
}

fn default_config_path() -> PathBuf {
    default_config_dir().join("config.json")
}

// why: launchd starts the hub from `/`, so a relative path would point somewhere else.
fn absolute(path: &Path) -> Result<PathBuf, HubCliError> {
    std::path::absolute(path)
        .map_err(|e| HubCliError::Runtime(format!("resolve {}: {e}", path.display())))
}

pub fn load_config(path: &Path) -> Result<HubConfigFile, HubCliError> {
    let raw = fs::read_to_string(path).map_err(|e| {
        HubCliError::Runtime(format!("Failed to read hub config {}: {e}", path.display()))
    })?;
    serde_json::from_str(&raw).map_err(|e| {
        HubCliError::Runtime(format!("Failed to parse hub config {}: {e}", path.display()))
    })
}

pub(crate) fn save_config(path: &Path, cfg: &HubConfigFile) -> Result<(), HubCliError> {
    let json =
        serde_json::to_vec_pretty(cfg).map_err(|e| HubCliError::Runtime(e.to_string()))?;
    write_private(path, &json).map_err(HubCliError::Runtime)
}

fn read_token_file(path: &Path) -> Result<String, HubCliError> {
    let raw = fs::read_to_string(path).map_err(|e| {
        HubCliError::Runtime(format!("Failed to read token file {}: {e}", path.display()))
    })?;
    let trimmed = raw.trim().to_string();
    if trimmed.is_empty() {
        return Err(HubCliError::Runtime(format!(
            "Token file {} is empty",
            path.display()
        )));
    }
    Ok(trimmed)
}

pub fn render_hub_launchd_plist(
    binary_path: &Path,
    config_path: &Path,
    logs_dir: &Path,
) -> String {
    render_hub_launchd_plist_with_path(binary_path, config_path, logs_dir, &launchd_path_env())
}

pub fn render_hub_launchd_plist_with_path(
    binary_path: &Path,
    config_path: &Path,
    logs_dir: &Path,
    path_env: &str,
) -> String {
    let bin = xml_escape(&binary_path.to_string_lossy());
    let cfg = xml_escape(&config_path.to_string_lossy());
    let out_log = xml_escape(&logs_dir.join("hub.out.log").to_string_lossy());
    let err_log = xml_escape(&logs_dir.join("hub.err.log").to_string_lossy());
    let path_env = xml_escape(path_env);
    let label = xml_escape(HUB_LAUNCHD_LABEL);

    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{label}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{bin}</string>
    <string>hub</string>
    <string>serve</string>
    <string>--config</string>
    <string>{cfg}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>EnvironmentVariables</key>
  <dict>
    <key>PATH</key>
    <string>{path_env}</string>
  </dict>
  <key>StandardOutPath</key>
  <string>{out_log}</string>
  <key>StandardErrorPath</key>
  <string>{err_log}</string>
</dict>
</plist>
"#
    )
}

pub fn init_hub(args: &[String]) -> Result<Option<InitSummary>, HubCliError> {
    let mut name: Option<String> = None;
    let mut port: u16 = DEFAULT_HUB_PORT;
    let mut bind_arg: Option<String> = None;
    let mut data_dir: Option<PathBuf> = None;
    let mut config_dir: Option<PathBuf> = None;
    let mut config_path_arg: Option<PathBuf> = None;
    let mut token_file_arg: Option<PathBuf> = None;
    let mut allow_non_tailscale = false;
    let mut skip_tools = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!(
                    "Usage: roger-backend hub init --data-dir <dir> [options]\n\n\
                     Options:\n\
                       --data-dir <dir>       Required data folder for the hub database and backups\n\
                       --name <name>          Human-readable hub name (defaults to hostname)\n\
                       --bind <ip>            Tailscale IP to bind to (defaults to `tailscale ip -4`)\n\
                       --port <port>          Port to listen on (default: {DEFAULT_HUB_PORT})\n\
                       --config-dir <dir>     Folder for config.json and token file\n\
                       --config <file>        Explicit path for config.json\n\
                       --token-file <file>    Explicit path for the 0600 token file\n\
                       --allow-non-tailscale  Allow binding to a non-Tailscale IP for local testing\n\
                       --skip-tools           Don't check and install the tools Roger needs"
                );
                return Ok(None);
            }
            "--name" => {
                name = Some(
                    parse_flag_value(args, &mut i, "--name").map_err(HubCliError::Usage)?,
                );
            }
            "--port" => {
                let raw =
                    parse_flag_value(args, &mut i, "--port").map_err(HubCliError::Usage)?;
                port = raw.parse::<u16>().map_err(|e| {
                    HubCliError::Usage(format!("Invalid --port '{raw}': {e}"))
                })?;
            }
            "--bind" => {
                bind_arg = Some(
                    parse_flag_value(args, &mut i, "--bind").map_err(HubCliError::Usage)?,
                );
            }
            "--data-dir" => {
                let raw =
                    parse_flag_value(args, &mut i, "--data-dir").map_err(HubCliError::Usage)?;
                if raw.trim().is_empty() {
                    return Err(HubCliError::Usage(
                        "--data-dir cannot be empty".to_string(),
                    ));
                }
                data_dir = Some(PathBuf::from(raw));
            }
            "--config-dir" => {
                config_dir = Some(PathBuf::from(
                    parse_flag_value(args, &mut i, "--config-dir")
                        .map_err(HubCliError::Usage)?,
                ));
            }
            "--config" => {
                config_path_arg = Some(PathBuf::from(
                    parse_flag_value(args, &mut i, "--config").map_err(HubCliError::Usage)?,
                ));
            }
            "--token-file" => {
                token_file_arg = Some(PathBuf::from(
                    parse_flag_value(args, &mut i, "--token-file")
                        .map_err(HubCliError::Usage)?,
                ));
            }
            "--allow-non-tailscale" => allow_non_tailscale = true,
            "--skip-tools" => skip_tools = true,
            other => {
                return Err(HubCliError::Usage(format!(
                    "Unknown option '{other}' for hub init"
                )));
            }
        }
        i += 1;
    }

    let data_dir = data_dir.ok_or_else(|| {
        HubCliError::Usage(
            "--data-dir is required for hub init (refusing to default to the user's Roger data folder)"
                .to_string(),
        )
    })?;

    let bind_ip: IpAddr = match bind_arg {
        Some(raw) => raw.trim().parse::<IpAddr>().map_err(|e| {
            HubCliError::Usage(format!("Invalid --bind IP '{raw}': {e}"))
        })?,
        None => resolve_tailscale_ip().map_err(HubCliError::Runtime)?,
    };
    validate_worker_bind_ip(bind_ip, allow_non_tailscale).map_err(HubCliError::Runtime)?;

    let config_path = match (config_path_arg, config_dir) {
        (Some(p), _) => p,
        (None, Some(dir)) => dir.join("config.json"),
        (None, None) => default_config_path(),
    };
    let config_parent = config_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(default_config_dir);
    let token_path = token_file_arg.unwrap_or_else(|| config_parent.join("token"));
    let data_dir = absolute(&data_dir)?;
    let token_path = absolute(&token_path)?;

    fs::create_dir_all(&config_parent).map_err(|e| {
        HubCliError::Runtime(format!("create {}: {e}", config_parent.display()))
    })?;
    fs::create_dir_all(&data_dir).map_err(|e| {
        HubCliError::Runtime(format!("create {}: {e}", data_dir.display()))
    })?;

    let machine_id = load_or_create_machine_id(&data_dir).map_err(HubCliError::Runtime)?;
    let token = generate_secret_token("rgh_").map_err(HubCliError::Runtime)?;
    write_private(&token_path, token.as_bytes()).map_err(HubCliError::Runtime)?;

    let cfg = HubConfigFile {
        name: name
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| default_host_name("roger-hub")),
        bind_ip: bind_ip.to_string(),
        port,
        data_dir,
        token_path,
        public_url: None,
    };
    save_config(&config_path, &cfg)?;

    Ok(Some(InitSummary {
        config_path,
        machine_id,
        config: cfg,
        skip_tools,
    }))
}

fn cmd_init(args: &[String]) -> Result<(), HubCliError> {
    let Some(summary) = init_hub(args)? else {
        return Ok(());
    };
    println!("Roger hub initialized");
    println!("  Name:       {}", summary.config.name);
    println!("  Machine ID: {}", summary.machine_id);
    println!(
        "  Hub URL:    http://{}:{}",
        summary.config.bind_ip, summary.config.port
    );
    println!("  Config:     {}", summary.config_path.display());
    println!(
        "  Token File: {} (0600)",
        summary.config.token_path.display()
    );
    println!("  Data Dir:   {}", summary.config.data_dir.display());
    if !summary.skip_tools {
        crate::runtime::toolchain::setup_step();
    }
    Ok(())
}

pub fn resolve_serve_options(
    args: &[String],
    env_token: Option<String>,
) -> Result<Option<ResolvedHubServe>, HubCliError> {
    resolve_serve_options_with_default_config(args, env_token, default_config_path())
}

fn resolve_serve_options_with_default_config(
    args: &[String],
    env_token: Option<String>,
    mut config_path: PathBuf,
) -> Result<Option<ResolvedHubServe>, HubCliError> {
    let mut explicit_config = false;
    let mut bind_arg: Option<String> = None;
    let mut port_arg: Option<u16> = None;
    let mut data_dir_arg: Option<PathBuf> = None;
    let mut name_arg: Option<String> = None;
    let mut token_file_arg: Option<PathBuf> = None;
    let mut allow_non_tailscale = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!(
                    "Usage: roger-backend hub serve [options]\n\n\
                     Options:\n\
                       --config <file>        Path to hub config.json\n\
                       --bind <ip>            Override bind IP (must be Tailscale unless --allow-non-tailscale)\n\
                       --port <port>          Override port (default: {DEFAULT_HUB_PORT})\n\
                       --data-dir <dir>       Override hub data folder\n\
                       --name <name>          Override hub display name\n\
                       --token-file <file>    Path to 0600 file containing the bearer token\n\
                       --allow-non-tailscale  Allow binding to a non-Tailscale IP for local testing"
                );
                return Ok(None);
            }
            "--config" => {
                config_path = PathBuf::from(
                    parse_flag_value(args, &mut i, "--config").map_err(HubCliError::Usage)?,
                );
                explicit_config = true;
            }
            "--bind" => {
                bind_arg = Some(
                    parse_flag_value(args, &mut i, "--bind").map_err(HubCliError::Usage)?,
                );
            }
            "--port" => {
                let raw =
                    parse_flag_value(args, &mut i, "--port").map_err(HubCliError::Usage)?;
                port_arg = Some(raw.parse::<u16>().map_err(|e| {
                    HubCliError::Usage(format!("Invalid --port '{raw}': {e}"))
                })?);
            }
            "--data-dir" => {
                let raw =
                    parse_flag_value(args, &mut i, "--data-dir").map_err(HubCliError::Usage)?;
                if raw.trim().is_empty() {
                    return Err(HubCliError::Usage(
                        "--data-dir cannot be empty".to_string(),
                    ));
                }
                data_dir_arg = Some(PathBuf::from(raw));
            }
            "--name" => {
                name_arg = Some(
                    parse_flag_value(args, &mut i, "--name").map_err(HubCliError::Usage)?,
                );
            }
            "--token-file" => {
                token_file_arg = Some(PathBuf::from(
                    parse_flag_value(args, &mut i, "--token-file")
                        .map_err(HubCliError::Usage)?,
                ));
            }
            "--token" => {
                return Err(HubCliError::Usage(
                    "Passing a token as a command-line argument is not allowed; use --token-file, ROGER_HUB_TOKEN, or token_path in config.json"
                        .to_string(),
                ));
            }
            "--allow-non-tailscale" => allow_non_tailscale = true,
            other => {
                return Err(HubCliError::Usage(format!(
                    "Unknown option '{other}' for hub serve"
                )));
            }
        }
        i += 1;
    }

    let file_cfg = if explicit_config || config_path.is_file() {
        Some(load_config(&config_path)?)
    } else {
        None
    };

    let bind_ip_str = bind_arg
        .or_else(|| file_cfg.as_ref().map(|c| c.bind_ip.clone()))
        .ok_or_else(|| {
            HubCliError::Runtime(
                "Missing --bind and no hub config.json found (run `roger-backend hub init` first)"
                    .to_string(),
            )
        })?;
    let bind_ip: IpAddr = bind_ip_str.trim().parse::<IpAddr>().map_err(|e| {
        HubCliError::Runtime(format!("Invalid bind IP '{bind_ip_str}': {e}"))
    })?;
    validate_worker_bind_ip(bind_ip, allow_non_tailscale).map_err(HubCliError::Runtime)?;

    let port = port_arg
        .or_else(|| file_cfg.as_ref().map(|c| c.port))
        .unwrap_or(DEFAULT_HUB_PORT);
    let data_dir = data_dir_arg
        .or_else(|| file_cfg.as_ref().map(|c| c.data_dir.clone()))
        .ok_or_else(|| {
            HubCliError::Runtime(
                "Missing --data-dir and no hub config.json found (refusing to default to the user's Roger data folder)"
                    .to_string(),
            )
        })?;
    let name = name_arg
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| file_cfg.as_ref().map(|c| c.name.clone()))
        .unwrap_or_else(|| default_host_name("roger-hub"));

    let token = if let Some(tok_file) = token_file_arg {
        read_token_file(&tok_file)?
    } else if let Some(tok) = env_token.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        tok
    } else if let Some(cfg) = &file_cfg {
        read_token_file(&cfg.token_path)?
    } else {
        return Err(HubCliError::Runtime(
            "Hub token is required (--token-file, ROGER_HUB_TOKEN, or token_path in config.json)"
                .to_string(),
        ));
    };

    if token.trim().is_empty() {
        return Err(HubCliError::Runtime(
            "Hub token cannot be empty".to_string(),
        ));
    }

    Ok(Some(ResolvedHubServe {
        name,
        bind_ip,
        port,
        data_dir,
        token,
        config_path: file_cfg.is_some().then_some(config_path),
        public_url: file_cfg.and_then(|c| c.public_url),
    }))
}

fn take_hub_env_token() -> Option<String> {
    let hub_tok = env::var(HUB_TOKEN_ENV)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    env::remove_var(HUB_TOKEN_ENV);
    let auth_tok = env::var(BACKEND_AUTH_TOKEN_ENV)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    env::remove_var(BACKEND_AUTH_TOKEN_ENV);
    hub_tok.or(auth_tok)
}

/// why: a new build that cannot even open the database has to be undone before it tries to.
fn guard_boot(data_dir: &Path) -> Result<Option<boot_guard::Watch>, HubCliError> {
    let exe = UpdateTarget::this_program()
        .map_err(HubCliError::Runtime)?
        .exe;
    let limits = Limits {
        confirm_within: updater::CONFIRM_WITHIN,
        ..Limits::default()
    };
    match boot_guard::check_on_boot(data_dir, &exe, &limits) {
        BootCheck::Pending(update) => Ok(Some(boot_guard::watch(data_dir, update, limits))),
        BootCheck::RolledBack(_) => restart_under_supervisor(),
        BootCheck::Clean | BootCheck::NotRestored(_) => Ok(None),
    }
}

fn cmd_rehearse(args: &[String]) -> Result<(), HubCliError> {
    let [flag, dir] = args else {
        return Err(HubCliError::Usage(
            "Usage: roger-backend hub rehearse --data-dir <copy>".to_string(),
        ));
    };
    if flag != "--data-dir" {
        return Err(HubCliError::Usage(format!(
            "Unknown option '{flag}' for hub rehearse"
        )));
    }
    let answer = updater::rehearse(Path::new(dir)).map_err(HubCliError::Runtime)?;
    println!("{answer}");
    Ok(())
}

fn cmd_serve(args: &[String]) -> Result<(), HubCliError> {
    let env_token = take_hub_env_token();
    let Some(resolved) = resolve_serve_options(args, env_token)? else {
        return Ok(());
    };

    let update_watch = guard_boot(&resolved.data_dir)?;
    let serve_cfg = ServeConfig {
        bind_ip: resolved.bind_ip,
        port: resolved.port,
        data_dir: resolved.data_dir,
        auth_token: Arc::new(resolved.token),
        exit_with_launcher: false,
        hub_mode: true,
        hub_name: Some(resolved.name),
        public_url: resolved.public_url,
        hub_config: resolved.config_path,
        update_watch,
    };

    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| HubCliError::Runtime(format!("Failed to start Tokio runtime: {e}")))?
        .block_on(crate::serve(serve_cfg));
    Ok(())
}

pub const TAILSCALE_HTTPS_PORT: u16 = 443;
const TAILSCALE_SERVE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

fn serve_target(bind_ip: IpAddr, port: u16) -> String {
    format!("http://{}", SocketAddr::new(bind_ip, port))
}

pub fn tailscale_serve_args(bind_ip: IpAddr, port: u16, https_port: u16) -> Vec<String> {
    vec![
        "serve".to_string(),
        "--bg".to_string(),
        format!("--https={https_port}"),
        serve_target(bind_ip, port),
    ]
}

pub fn parse_tailscale_dns_name(status_json: &str) -> Result<String, HubCliError> {
    let value: serde_json::Value = serde_json::from_str(status_json).map_err(|e| {
        HubCliError::Runtime(format!("Could not parse `tailscale status --json`: {e}"))
    })?;
    let name = value
        .get("Self")
        .and_then(|node| node.get("DNSName"))
        .and_then(serde_json::Value::as_str)
        .map(|s| s.trim().trim_end_matches('.').to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            HubCliError::Runtime(
                "`tailscale status --json` has no DNSName; enable MagicDNS and HTTPS certificates for your tailnet"
                    .to_string(),
            )
        })?;
    Ok(name)
}

pub fn funnel_is_on_for_port(funnel_status: &str, https_port: u16) -> bool {
    let mut in_on_section = false;
    for line in funnel_status.lines() {
        let text = line.trim().trim_start_matches('#').trim();
        if text.contains("Funnel on:") {
            in_on_section = true;
            continue;
        }
        if text.contains("Funnel off:") {
            in_on_section = false;
            continue;
        }
        let Some(start) = text.find("https://") else {
            continue;
        };
        let on = in_on_section || text.contains("(Funnel on)");
        if !on {
            continue;
        }
        let authority = text[start + "https://".len()..]
            .split(|c: char| c == '/' || c.is_whitespace())
            .next()
            .unwrap_or("");
        let port = authority
            .rsplit_once(':')
            .and_then(|(_, p)| p.parse::<u16>().ok())
            .unwrap_or(443);
        if port == https_port {
            return true;
        }
    }
    false
}

pub fn public_url_for(dns_name: &str, https_port: u16) -> String {
    if https_port == TAILSCALE_HTTPS_PORT {
        format!("https://{dns_name}")
    } else {
        format!("https://{dns_name}:{https_port}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServePort {
    Free,
    Ours,
    Taken,
}

/// why: `ours` is the proxy target this hub would publish; serving exactly that may be redone.
pub fn serve_port_state(
    serve_status_json: &str,
    https_port: u16,
    ours: Option<&str>,
) -> Result<ServePort, HubCliError> {
    let trimmed = serve_status_json.trim();
    if trimmed.is_empty() {
        return Ok(ServePort::Free);
    }
    let status: serde_json::Value = serde_json::from_str(trimmed).map_err(|e| {
        HubCliError::Runtime(format!("Could not parse `tailscale serve status --json`: {e}"))
    })?;
    let port = https_port.to_string();
    let suffix = format!(":{https_port}");
    let foreground = status
        .get("Foreground")
        .and_then(serde_json::Value::as_object)
        .into_iter()
        .flat_map(|sessions| sessions.values());
    let mut found = ServePort::Free;
    for config in std::iter::once(&status).chain(foreground) {
        if config.get("TCP").and_then(|tcp| tcp.get(&port)).is_none() {
            continue;
        }
        let handlers: Vec<&serde_json::Value> = config
            .get("Web")
            .and_then(serde_json::Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(host, _)| host.ends_with(&suffix))
            .filter_map(|(_, web)| web.get("Handlers")?.as_object())
            .flat_map(|handlers| handlers.values())
            .collect();
        let only_ours = !handlers.is_empty()
            && handlers
                .iter()
                .all(|h| h.get("Proxy").and_then(serde_json::Value::as_str) == ours && ours.is_some());
        if !only_ours {
            return Ok(ServePort::Taken);
        }
        found = ServePort::Ours;
    }
    Ok(found)
}

fn current_serve_port(https_port: u16, ours: Option<&str>) -> Result<ServePort, HubCliError> {
    let args = ["serve", "status", "--json"].map(str::to_string);
    serve_port_state(&run_tailscale(&args)?, https_port, ours)
}

pub fn publish_https(bind_ip: IpAddr, port: u16, https_port: u16) -> Result<String, HubCliError> {
    let funnel = run_tailscale(&["funnel".to_string(), "status".to_string()])?;
    if funnel_is_on_for_port(&funnel, https_port) {
        return Err(HubCliError::Runtime(format!(
            "Tailscale Funnel is on for port {https_port}, which would expose the hub to the public internet. Turn it off with `tailscale funnel --https={https_port} off` and run this again."
        )));
    }
    let status = run_tailscale(&["status".to_string(), "--json".to_string()])?;
    let dns_name = parse_tailscale_dns_name(&status)?;
    if current_serve_port(https_port, Some(&serve_target(bind_ip, port)))? == ServePort::Taken {
        return Err(HubCliError::Runtime(format!(
            "Port {https_port} is already serving something else with `tailscale serve`. Choose another with --https-port."
        )));
    }
    run_tailscale_serve(&tailscale_serve_args(bind_ip, port, https_port))?;
    Ok(public_url_for(&dns_name, https_port))
}

pub fn unpublish_https(https_port: u16) -> Result<(), HubCliError> {
    if current_serve_port(https_port, None)? == ServePort::Free {
        return Ok(());
    }
    let args = [
        "serve".to_string(),
        format!("--https={https_port}"),
        "off".to_string(),
    ];
    run_tailscale(&args).map(|_| ())
}

/// why: when Serve is off for the tailnet, `tailscale serve` prints a link to turn it on and waits.
fn run_tailscale_serve(args: &[String]) -> Result<(), HubCliError> {
    let failed = |e: std::io::Error| {
        HubCliError::Runtime(format!("Failed to run `tailscale {}`: {e}", args.join(" ")))
    };
    let mut child = std::process::Command::new("tailscale")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(failed)?;
    let deadline = std::time::Instant::now() + TAILSCALE_SERVE_TIMEOUT;
    let mut finished = true;
    while child.try_wait().map_err(failed)?.is_none() {
        if std::time::Instant::now() > deadline {
            finished = false;
            child.kill().map_err(failed)?;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let out = child.wait_with_output().map_err(failed)?;
    if finished && out.status.success() {
        return Ok(());
    }
    let said = [out.stdout, out.stderr]
        .iter()
        .map(|text| String::from_utf8_lossy(text).trim().to_string())
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let problem = if finished { "failed" } else { "did not finish" };
    Err(HubCliError::Runtime(format!(
        "`tailscale {}` {problem}: {said}",
        args.join(" ")
    )))
}

pub fn run_tailscale(args: &[String]) -> Result<String, HubCliError> {
    let out = std::process::Command::new("tailscale")
        .args(args)
        .output()
        .map_err(|e| HubCliError::Runtime(format!("Failed to run `tailscale {}`: {e}", args.join(" "))))?;
    if !out.status.success() {
        return Err(HubCliError::Runtime(format!(
            "`tailscale {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn cmd_serve_https(args: &[String]) -> Result<(), HubCliError> {
    let mut config_path = default_config_path();
    let mut print_only = false;
    let mut https_port = TAILSCALE_HTTPS_PORT;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!(
                    "Usage: roger-backend hub serve-https [--config <file>] [--https-port <port>] [--print]\n\n\
                     Publish the hub over HTTPS on your tailnet with `tailscale serve`, then save\n\
                     the public URL in the hub config. The phone app lives at <url>/m/.\n\n\
                     Options:\n\
                       --config <file>      Path to hub config.json\n\
                       --https-port <port>  Tailnet HTTPS port (default: {TAILSCALE_HTTPS_PORT})\n\
                       --print              Print the tailscale command instead of running it"
                );
                return Ok(());
            }
            "--config" => {
                config_path = PathBuf::from(
                    parse_flag_value(args, &mut i, "--config").map_err(HubCliError::Usage)?,
                );
            }
            "--print" => print_only = true,
            "--https-port" => {
                let raw = parse_flag_value(args, &mut i, "--https-port")
                    .map_err(HubCliError::Usage)?;
                https_port = raw.parse::<u16>().map_err(|e| {
                    HubCliError::Usage(format!("Invalid --https-port '{raw}': {e}"))
                })?;
            }
            other => {
                return Err(HubCliError::Usage(format!(
                    "Unknown option '{other}' for hub serve-https"
                )));
            }
        }
        i += 1;
    }

    let mut cfg = load_config(&config_path)?;
    let bind_ip: IpAddr = cfg.bind_ip.trim().parse().map_err(|e| {
        HubCliError::Runtime(format!("Invalid bind IP '{}' in hub config: {e}", cfg.bind_ip))
    })?;
    if print_only {
        let serve_args = tailscale_serve_args(bind_ip, cfg.port, https_port);
        println!("tailscale {}", serve_args.join(" "));
        return Ok(());
    }

    let url = publish_https(bind_ip, cfg.port, https_port)?;
    cfg.public_url = Some(url.clone());
    save_config(&config_path, &cfg)?;
    println!("Roger is available at {url}/m/");
    println!("Restart the hub so it picks up the new public URL.");
    if web::resolve_web_dir().is_none() {
        eprintln!("{}", missing_web_warning(&url, &web::web_dir_search_paths()));
    }
    Ok(())
}

fn missing_web_warning(url: &str, searched: &[PathBuf]) -> String {
    let searched: String = searched
        .iter()
        .map(|dir| format!("  {}\n", dir.display()))
        .collect();
    format!(
        "Warning: no web client found, so {url}/m/ will answer \"Roger web client not built\".\n\
         Looked in:\n{searched}\
         Run the hub from Roger.app, or build the client with scripts/build-web.sh."
    )
}

pub fn format_status(config_path: &Path) -> Result<String, HubCliError> {
    let cfg = load_config(config_path)?;
    let machine_id = read_machine_id(&cfg.data_dir)
        .map_err(HubCliError::Runtime)?
        .unwrap_or_else(|| "not created yet".to_string());

    let token_status = if cfg.token_path.is_file() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            match fs::metadata(&cfg.token_path) {
                Ok(meta) => {
                    let mode = meta.permissions().mode() & 0o777;
                    format!("present ({mode:04o})")
                }
                Err(_) => "present".to_string(),
            }
        }
        #[cfg(not(unix))]
        {
            "present".to_string()
        }
    } else {
        "missing".to_string()
    };

    let bdir = backup::backups_dir(&cfg.data_dir);
    let backups_line = match backup::list_backups(&bdir) {
        Ok(list) if list.is_empty() => format!("none ({})", bdir.display()),
        Ok(list) => format!(
            "{} stored (newest: {})",
            list.len(),
            list[0].0.to_rfc3339()
        ),
        Err(e) => format!("error ({e})"),
    };

    let (service_label, service_status) = if cfg!(target_os = "macos") {
        let status = match plist_path_for(HUB_LAUNCHD_LABEL) {
            Ok(p) if p.is_file() => format!("installed ({})", p.display()),
            Ok(p) => format!("not installed ({})", p.display()),
            Err(e) => format!("unknown ({e})"),
        };
        ("launchd", status)
    } else if cfg!(target_os = "linux") {
        let status = match systemd::hub_unit_path() {
            Ok(p) if p.is_file() => format!("installed ({})", p.display()),
            Ok(p) => format!("not installed ({})", p.display()),
            Err(e) => format!("unknown ({e})"),
        };
        ("systemd", status)
    } else {
        ("service", "unsupported".to_string())
    };

    Ok(format!(
        "Roger hub status\n\
         \x20 Name:       {}\n\
         \x20 Machine ID: {}\n\
         \x20 Bind:       {}:{}\n\
         \x20 Data Dir:   {}\n\
         \x20 Token File: {} ({})\n\
         \x20 Backups:    {}\n\
         \x20 {}:    {}",
        cfg.name,
        machine_id,
        cfg.bind_ip,
        cfg.port,
        cfg.data_dir.display(),
        cfg.token_path.display(),
        token_status,
        backups_line,
        service_label,
        service_status,
    ))
}

fn cmd_status(args: &[String]) -> Result<(), HubCliError> {
    let mut config_path = default_config_path();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!(
                    "Usage: roger-backend hub status [--config <file>]\n\n\
                     Show hub configuration, machine ID, backup, and launchd status."
                );
                return Ok(());
            }
            "--config" => {
                config_path = PathBuf::from(
                    parse_flag_value(args, &mut i, "--config").map_err(HubCliError::Usage)?,
                );
            }
            other => {
                return Err(HubCliError::Usage(format!(
                    "Unknown option '{other}' for hub status"
                )));
            }
        }
        i += 1;
    }

    println!("{}", format_status(&config_path)?);
    Ok(())
}

pub fn run_install(args: &[String], default_binary: &Path) -> Result<Option<InstallOutcome>, HubCliError> {
    let mut config_path = default_config_path();
    let mut binary_path = default_binary.to_path_buf();
    let mut logs_dir_arg: Option<PathBuf> = None;
    let mut print_only = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!(
                    "Usage: roger-backend hub install [options]\n\n\
                     Options:\n\
                       --config <file>    Path to hub config.json\n\
                       --binary <file>    Path to roger-backend executable (default: current binary)\n\
                       --logs-dir <dir>   Override launchd log folder (macOS)\n\
                       --print            Print the service definition without installing it"
                );
                return Ok(None);
            }
            "--config" => {
                config_path = PathBuf::from(
                    parse_flag_value(args, &mut i, "--config").map_err(HubCliError::Usage)?,
                );
            }
            "--binary" => {
                binary_path = PathBuf::from(
                    parse_flag_value(args, &mut i, "--binary").map_err(HubCliError::Usage)?,
                );
            }
            "--logs-dir" => {
                logs_dir_arg = Some(PathBuf::from(
                    parse_flag_value(args, &mut i, "--logs-dir").map_err(HubCliError::Usage)?,
                ));
            }
            "--print" => print_only = true,
            other => {
                return Err(HubCliError::Usage(format!(
                    "Unknown option '{other}' for hub install"
                )));
            }
        }
        i += 1;
    }

    let config_path = absolute(&config_path)?;
    let binary_path = absolute(&binary_path)?;
    let logs_dir_arg = logs_dir_arg.as_deref().map(absolute).transpose()?;

    if print_only {
        if cfg!(target_os = "macos") {
            let logs_dir = if let Some(dir) = logs_dir_arg {
                dir
            } else if config_path.is_file() {
                load_config(&config_path)?.data_dir.join("logs")
            } else {
                config_path
                    .parent()
                    .map(Path::to_path_buf)
                    .unwrap_or_else(default_config_dir)
                    .join("logs")
            };
            let xml = render_hub_launchd_plist(&binary_path, &config_path, &logs_dir);
            return Ok(Some(InstallOutcome::Printed(xml)));
        }
        if cfg!(target_os = "linux") {
            let unit = systemd::render_hub_unit(&binary_path, &config_path);
            return Ok(Some(InstallOutcome::Printed(unit)));
        }
        return Err(HubCliError::Runtime(
            "Service installation is only supported on macOS (launchd) and Linux (systemd)"
                .to_string(),
        ));
    }

    let cfg = load_config(&config_path)?;
    let _ = read_token_file(&cfg.token_path)?;
    if cfg!(target_os = "macos") {
        let logs_dir = logs_dir_arg.unwrap_or_else(|| cfg.data_dir.join("logs"));
        let xml = render_hub_launchd_plist(&binary_path, &config_path, &logs_dir);
        let plist = install_launchd_plist(HUB_LAUNCHD_LABEL, &xml, &logs_dir)
            .map_err(HubCliError::Runtime)?;
        Ok(Some(InstallOutcome::Installed(plist)))
    } else if cfg!(target_os = "linux") {
        let unit = systemd::install_hub_service(&binary_path, &config_path)
            .map_err(HubCliError::Runtime)?;
        Ok(Some(InstallOutcome::Installed(unit)))
    } else {
        Err(HubCliError::Runtime(
            "Service installation is only supported on macOS (launchd) and Linux (systemd)"
                .to_string(),
        ))
    }
}

fn cmd_install(args: &[String]) -> Result<(), HubCliError> {
    let exe = env::current_exe()
        .map_err(|e| HubCliError::Runtime(format!("find current executable: {e}")))?;
    match run_install(args, &exe)? {
        None => Ok(()),
        Some(InstallOutcome::Printed(content)) => {
            print!("{content}");
            Ok(())
        }
        Some(InstallOutcome::Installed(path)) => {
            if cfg!(target_os = "linux") {
                println!(
                    "Installed systemd user unit ({SYSTEMD_HUB_UNIT}) at {}",
                    path.display()
                );
                println!("  {}", systemd::LINGER_HINT);
            } else {
                println!(
                    "Installed launchd agent ({HUB_LAUNCHD_LABEL}) at {}",
                    path.display()
                );
            }
            Ok(())
        }
    }
}

fn cmd_uninstall(args: &[String]) -> Result<(), HubCliError> {
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!(
                    "Usage: roger-backend hub uninstall\n\n\
                     Unload and remove the background service (launchd/systemd)."
                );
                return Ok(());
            }
            "--config" => {
                let _ = parse_flag_value(args, &mut i, "--config").map_err(HubCliError::Usage)?;
            }
            other => {
                return Err(HubCliError::Usage(format!(
                    "Unknown option '{other}' for hub uninstall"
                )));
            }
        }
        i += 1;
    }
    if cfg!(target_os = "macos") {
        let removed =
            uninstall_launchd_service_for(HUB_LAUNCHD_LABEL).map_err(HubCliError::Runtime)?;
        if removed {
            println!("Uninstalled launchd agent ({HUB_LAUNCHD_LABEL})");
        } else {
            println!("launchd agent ({HUB_LAUNCHD_LABEL}) was not installed");
        }
        Ok(())
    } else if cfg!(target_os = "linux") {
        let removed = systemd::uninstall_hub_service().map_err(HubCliError::Runtime)?;
        if removed {
            println!("Uninstalled systemd user unit ({SYSTEMD_HUB_UNIT})");
        } else {
            println!("systemd user unit ({SYSTEMD_HUB_UNIT}) was not installed");
        }
        Ok(())
    } else {
        Err(HubCliError::Runtime(
            "Service uninstallation is only supported on macOS (launchd) and Linux (systemd)"
                .to_string(),
        ))
    }
}

#[cfg(test)]
mod serve_https_tests {
    use super::*;

    #[test]
    fn serve_command_targets_the_bind_address() {
        assert_eq!(
            tailscale_serve_args("100.64.0.7".parse().unwrap(), 47820, 443),
            ["serve", "--bg", "--https=443", "http://100.64.0.7:47820"]
        );
        assert_eq!(
            tailscale_serve_args("fd7a::1".parse().unwrap(), 1, 443)[3],
            "http://[fd7a::1]:1"
        );
    }

    #[test]
    fn dns_name_comes_from_self_without_the_trailing_dot() {
        let json = r#"{"Self":{"DNSName":"mac-mini.tail1234.ts.net.","HostName":"mac-mini"}}"#;
        assert_eq!(
            parse_tailscale_dns_name(json).unwrap(),
            "mac-mini.tail1234.ts.net"
        );
        assert_eq!(public_url_for("mac-mini.tail1234.ts.net", 443), "https://mac-mini.tail1234.ts.net");
        assert_eq!(
            public_url_for("mac-mini.tail1234.ts.net", 8443),
            "https://mac-mini.tail1234.ts.net:8443"
        );
        assert!(parse_tailscale_dns_name(r#"{"Self":{}}"#).is_err());
        assert!(parse_tailscale_dns_name("not json").is_err());
    }

    #[test]
    fn funnel_status_is_read_per_port() {
        let on = "# Funnel on:\n#     - https://mac.tail1234.ts.net\n\nhttps://mac.tail1234.ts.net (Funnel on)\n|-- / proxy http://100.64.0.7:47820\n";
        assert!(funnel_is_on_for_port(on, 443));
        assert!(!funnel_is_on_for_port(on, 8443));
        let on_8443 = "https://mac.tail1234.ts.net:8443 (Funnel on)\n|-- / proxy http://127.0.0.1:1\n";
        assert!(funnel_is_on_for_port(on_8443, 8443));
        assert!(!funnel_is_on_for_port(on_8443, 443));
        let off = "# Funnel off:\n#     - https://mac.tail1234.ts.net\n";
        assert!(!funnel_is_on_for_port(off, 443));
        assert!(!funnel_is_on_for_port("No serve config\n", 443));
    }

    #[test]
    fn a_port_serving_something_else_is_taken() {
        let status = r#"{"TCP":{"443":{"HTTPS":true}},
            "Web":{"mini.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:3000"}}}}}"#;
        let ours = Some("http://100.64.0.7:47820");
        assert_eq!(serve_port_state(status, 443, ours), Ok(ServePort::Taken));
        assert_eq!(serve_port_state(status, 443, None), Ok(ServePort::Taken));
        assert_eq!(
            serve_port_state(status, 443, Some("http://127.0.0.1:3000")),
            Ok(ServePort::Ours)
        );
        assert_eq!(serve_port_state(status, 8443, ours), Ok(ServePort::Free));
        assert_eq!(serve_port_state("{}", 443, ours), Ok(ServePort::Free));
    }

    #[test]
    fn config_without_public_url_still_loads() {
        let raw = r#"{"name":"hub","bind_ip":"100.64.0.7","port":47820,"data_dir":"/d","token_path":"/t"}"#;
        let cfg: HubConfigFile = serde_json::from_str(raw).unwrap();
        assert_eq!(cfg.public_url, None);
        assert!(!serde_json::to_string(&cfg).unwrap().contains("public_url"));
    }
}
