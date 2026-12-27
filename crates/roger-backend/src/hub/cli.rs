use crate::hub::backup;
use crate::hub::{load_or_create_machine_id, read_machine_id};
use crate::mcp::secrets::write_private;
use crate::runtime::acp_transport::BACKEND_AUTH_TOKEN_ENV;
use crate::worker::cli::{
    default_host_name, generate_secret_token, parse_flag_value, resolve_tailscale_ip,
};
use crate::worker::launchd::{
    install_launchd_plist, launchd_path_env, plist_path_for, uninstall_launchd_service_for,
    xml_escape,
};
use crate::worker::protocol::validate_worker_bind_ip;
use crate::ServeConfig;
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::net::IpAddr;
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedHubServe {
    pub name: String,
    pub bind_ip: IpAddr,
    pub port: u16,
    pub data_dir: PathBuf,
    pub token: String,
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
           status     Show hub configuration, machine ID, backup, and launchd status\n\
           install    Install the macOS launchd agent ({HUB_LAUNCHD_LABEL}) or print it with --print\n\
           uninstall  Unload and remove the macOS launchd agent ({HUB_LAUNCHD_LABEL})"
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

fn save_config(path: &Path, cfg: &HubConfigFile) -> Result<(), HubCliError> {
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
                       --allow-non-tailscale  Allow binding to a non-Tailscale IP for local testing"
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
    };
    save_config(&config_path, &cfg)?;

    Ok(Some(InitSummary {
        config_path,
        machine_id,
        config: cfg,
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

fn cmd_serve(args: &[String]) -> Result<(), HubCliError> {
    let env_token = take_hub_env_token();
    let Some(resolved) = resolve_serve_options(args, env_token)? else {
        return Ok(());
    };

    let serve_cfg = ServeConfig {
        bind_ip: resolved.bind_ip,
        port: resolved.port,
        data_dir: resolved.data_dir,
        auth_token: Arc::new(resolved.token),
        exit_with_launcher: false,
        hub_mode: true,
        hub_name: Some(resolved.name),
    };

    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| HubCliError::Runtime(format!("Failed to start Tokio runtime: {e}")))?
        .block_on(crate::serve(serve_cfg));
    Ok(())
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

    let plist_status = match plist_path_for(HUB_LAUNCHD_LABEL) {
        Ok(p) if p.is_file() => format!("installed ({})", p.display()),
        Ok(p) => format!("not installed ({})", p.display()),
        Err(e) => format!("unknown ({e})"),
    };

    Ok(format!(
        "Roger hub status\n\
         \x20 Name:       {}\n\
         \x20 Machine ID: {}\n\
         \x20 Bind:       {}:{}\n\
         \x20 Data Dir:   {}\n\
         \x20 Token File: {} ({})\n\
         \x20 Backups:    {}\n\
         \x20 launchd:    {}",
        cfg.name,
        machine_id,
        cfg.bind_ip,
        cfg.port,
        cfg.data_dir.display(),
        cfg.token_path.display(),
        token_status,
        backups_line,
        plist_status,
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
                       --logs-dir <dir>   Override launchd log folder\n\
                       --print            Print the launchd plist XML without installing it"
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

    let cfg = load_config(&config_path)?;
    let _ = read_token_file(&cfg.token_path)?;
    let logs_dir = logs_dir_arg.unwrap_or_else(|| cfg.data_dir.join("logs"));
    let xml = render_hub_launchd_plist(&binary_path, &config_path, &logs_dir);
    let plist = install_launchd_plist(HUB_LAUNCHD_LABEL, &xml, &logs_dir)
        .map_err(HubCliError::Runtime)?;
    Ok(Some(InstallOutcome::Installed(plist)))
}

fn cmd_install(args: &[String]) -> Result<(), HubCliError> {
    let exe = env::current_exe()
        .map_err(|e| HubCliError::Runtime(format!("find current executable: {e}")))?;
    match run_install(args, &exe)? {
        None => Ok(()),
        Some(InstallOutcome::Printed(xml)) => {
            print!("{xml}");
            Ok(())
        }
        Some(InstallOutcome::Installed(plist)) => {
            println!("Installed launchd agent ({HUB_LAUNCHD_LABEL}) at {}", plist.display());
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
                     Unload and remove the macOS launchd agent ({HUB_LAUNCHD_LABEL})."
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
    let removed =
        uninstall_launchd_service_for(HUB_LAUNCHD_LABEL).map_err(HubCliError::Runtime)?;
    if removed {
        println!("Uninstalled launchd agent ({HUB_LAUNCHD_LABEL})");
    } else {
        println!("launchd agent ({HUB_LAUNCHD_LABEL}) was not installed");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("roger-hub-cli-{tag}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|v| (*v).to_string()).collect()
    }

    #[test]
    fn init_requires_data_dir_and_rejects_non_tailscale_without_override() {
        let dir = temp_dir("init-validation");
        let cfg_dir = dir.join("cfg");
        let data_dir = dir.join("data");

        let err = init_hub(&s(&[
            "--bind",
            "100.64.0.10",
            "--config-dir",
            cfg_dir.to_str().unwrap(),
        ]))
        .unwrap_err();
        assert_eq!(err.exit_code(), 2);
        assert!(err.message().contains("--data-dir"));

        let err = init_hub(&s(&[
            "--data-dir",
            data_dir.to_str().unwrap(),
            "--config-dir",
            cfg_dir.to_str().unwrap(),
            "--bind",
            "192.168.1.20",
        ]))
        .unwrap_err();
        assert_eq!(err.exit_code(), 1);
        assert!(err.message().contains("Tailscale"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn init_writes_config_0600_token_and_machine_id_with_default_port_47820() {
        let dir = temp_dir("init-ok");
        let cfg_dir = dir.join("cfg");
        let data_dir = dir.join("data");

        let summary = init_hub(&s(&[
            "--data-dir",
            data_dir.to_str().unwrap(),
            "--config-dir",
            cfg_dir.to_str().unwrap(),
            "--bind",
            "100.88.14.22",
            "--name",
            "Home Mini",
        ]))
        .unwrap()
        .unwrap();

        assert_eq!(summary.config.name, "Home Mini");
        assert_eq!(summary.config.bind_ip, "100.88.14.22");
        assert_eq!(summary.config.port, 47820);
        assert_eq!(summary.config.data_dir, data_dir);
        assert!(summary.config_path.is_file());
        assert!(summary.config.token_path.is_file());
        assert_eq!(
            read_machine_id(&data_dir).unwrap().as_deref(),
            Some(summary.machine_id.as_str())
        );

        let token = fs::read_to_string(&summary.config.token_path).unwrap();
        assert!(token.starts_with("rgh_"));
        assert_eq!(token.len(), 68);

        let cfg_raw = fs::read_to_string(&summary.config_path).unwrap();
        assert!(!cfg_raw.contains(&token));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&summary.config.token_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        let status = format_status(&summary.config_path).unwrap();
        assert!(status.contains("Home Mini"));
        assert!(status.contains("100.88.14.22:47820"));
        assert!(status.contains(&summary.machine_id));
        assert!(!status.contains(&token));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn serve_resolution_requires_token_rejects_cli_token_and_validates_bind_ip() {
        let dir = temp_dir("serve-validation");
        let cfg_dir = dir.join("cfg");
        let data_dir = dir.join("data");
        let absent_default_cfg = cfg_dir.join("absent.json");

        let err = resolve_serve_options_with_default_config(
            &s(&[
                "--bind",
                "100.64.0.5",
                "--data-dir",
                data_dir.to_str().unwrap(),
            ]),
            None,
            absent_default_cfg.clone(),
        )
        .unwrap_err();
        assert_eq!(err.exit_code(), 1);
        assert!(err.message().contains("token"));

        let err = resolve_serve_options_with_default_config(
            &s(&["--bind", "100.64.0.5"]),
            Some("env-token".to_string()),
            absent_default_cfg.clone(),
        )
        .unwrap_err();
        assert_eq!(err.exit_code(), 1);
        assert!(err.message().contains("--data-dir"));

        let err = resolve_serve_options_with_default_config(
            &s(&[
                "--bind",
                "100.64.0.5",
                "--data-dir",
                data_dir.to_str().unwrap(),
                "--token",
                "secret",
            ]),
            None,
            absent_default_cfg,
        )
        .unwrap_err();
        assert_eq!(err.exit_code(), 2);

        let summary = init_hub(&s(&[
            "--data-dir",
            data_dir.to_str().unwrap(),
            "--config-dir",
            cfg_dir.to_str().unwrap(),
            "--bind",
            "100.64.10.2",
        ]))
        .unwrap()
        .unwrap();

        let resolved = resolve_serve_options(
            &s(&["--config", summary.config_path.to_str().unwrap()]),
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(resolved.bind_ip, "100.64.10.2".parse::<IpAddr>().unwrap());
        assert_eq!(resolved.port, DEFAULT_HUB_PORT);
        assert_eq!(resolved.data_dir, data_dir);
        assert!(resolved.token.starts_with("rgh_"));

        fs::write(&summary.config.token_path, "   \n").unwrap();
        let err = resolve_serve_options(
            &s(&["--config", summary.config_path.to_str().unwrap()]),
            None,
        )
        .unwrap_err();
        assert_eq!(err.exit_code(), 1);
        assert!(err.message().contains("empty"));

        let err = resolve_serve_options(
            &s(&[
                "--config",
                summary.config_path.to_str().unwrap(),
                "--bind",
                "127.0.0.1",
            ]),
            Some("env-token".to_string()),
        )
        .unwrap_err();
        assert!(err.message().contains("Tailscale"));

        let local_ok = resolve_serve_options(
            &s(&[
                "--config",
                summary.config_path.to_str().unwrap(),
                "--bind",
                "127.0.0.1",
                "--allow-non-tailscale",
            ]),
            Some("env-token".to_string()),
        )
        .unwrap()
        .unwrap();
        assert_eq!(local_ok.bind_ip, "127.0.0.1".parse::<IpAddr>().unwrap());
        assert_eq!(local_ok.token, "env-token");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn render_hub_launchd_plist_contains_required_keys_and_escapes_xml() {
        let bin = Path::new("/Applications/Roger & Hub/roger-backend");
        let cfg = Path::new("/Users/test/<hub>/config.json");
        let logs = Path::new("/Users/test/hub-data/logs");
        let xml = render_hub_launchd_plist_with_path(bin, cfg, logs, "/opt/homebrew/bin:/usr/bin");

        assert!(xml.contains("<key>Label</key>\n  <string>com.roger.hub</string>"));
        assert!(xml.contains("<string>/Applications/Roger &amp; Hub/roger-backend</string>"));
        assert!(xml.contains("<string>hub</string>"));
        assert!(xml.contains("<string>serve</string>"));
        assert!(xml.contains("<string>--config</string>"));
        assert!(xml.contains("<string>/Users/test/&lt;hub&gt;/config.json</string>"));
        assert!(xml.contains("<key>RunAtLoad</key>\n  <true/>"));
        assert!(xml.contains("<key>KeepAlive</key>\n  <true/>"));
        assert!(xml.contains("<string>/Users/test/hub-data/logs/hub.out.log</string>"));
        assert!(xml.contains("<string>/Users/test/hub-data/logs/hub.err.log</string>"));
        assert!(!xml.contains("ROGER_HUB_TOKEN"));
        assert!(!xml.contains("ROGER_AUTH_TOKEN"));
    }

    #[test]
    fn install_print_outputs_plist_without_touching_filesystem() {
        let dir = temp_dir("install-print");
        let cfg_path = dir.join("config.json");
        let fake_bin = Path::new("/usr/local/bin/roger-backend");

        let outcome = run_install(
            &s(&["--config", cfg_path.to_str().unwrap(), "--print"]),
            fake_bin,
        )
        .unwrap()
        .unwrap();

        match outcome {
            InstallOutcome::Printed(xml) => {
                assert!(xml.contains("<string>com.roger.hub</string>"));
                assert!(xml.contains("<string>/usr/local/bin/roger-backend</string>"));
                assert!(xml.contains(&cfg_path.to_string_lossy().to_string()));
                assert!(xml.contains("<key>KeepAlive</key>\n  <true/>"));
                assert!(xml.contains("<key>RunAtLoad</key>\n  <true/>"));
            }
            InstallOutcome::Installed(_) => panic!("expected Printed outcome for --print"),
        }
        assert!(!cfg_path.exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
