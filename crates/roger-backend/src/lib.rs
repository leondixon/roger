mod app;
mod auth;
mod build_stamp;
#[cfg(test)]
mod devices_tests;
#[cfg(test)]
mod e2e_tests;
mod http;
mod hub;
mod mcp;
#[cfg(test)]
mod orchestrator_tests;
mod ports;
#[cfg(test)]
mod sandbox_access_tests;
mod sandbox_mode;
mod server;
#[cfg(test)]
mod slack_server_tests;
mod sync;
#[cfg(test)]
mod test_app;
#[cfg(test)]
mod vault_tests;

pub use roger_backend_models::{llm, models, ticket_prefix};
pub use roger_coordination as coordination;
pub use roger_coordination::{events, workspace};
pub use roger_db as db;
pub use roger_integrations as integrations;
pub use roger_mcp::vault;
pub use roger_runtime as runtime;
pub use roger_worker as worker;

#[cfg(test)]
pub(crate) use server::build_app;
pub(crate) use server::{serve, ServeConfig};

use crate::runtime::acp_transport::BACKEND_AUTH_TOKEN_ENV;
use std::env;
use std::ffi::OsString;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;

/// Read once and then removed from this process, so that no child (agent, terminal, git hook,
/// MCP server) can inherit it.
fn take_auth_token() -> Arc<String> {
    let token = env::var(BACKEND_AUTH_TOKEN_ENV).unwrap_or_default();
    env::remove_var(BACKEND_AUTH_TOKEN_ENV);
    Arc::new(token.trim().to_string())
}

const EXIT_WITH_LAUNCHER_ENV: &str = "ROGER_EXIT_WITH_LAUNCHER";

/// why: the app holds stdin open while it runs; removed as an agent's backend has another launcher.
fn take_exit_with_launcher() -> bool {
    let requested = env::var(EXIT_WITH_LAUNCHER_ENV).as_deref() == Ok("1");
    env::remove_var(EXIT_WITH_LAUNCHER_ENV);
    requested
}

fn default_data_dir() -> PathBuf {
    env::var("ROGER_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            dirs::data_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("Clankers")
        })
}

fn serve_config_from_env(auth_token: Arc<String>, exit_with_launcher: bool) -> ServeConfig {
    let port: u16 = env::var("ROGER_PORT")
        .or_else(|_| env::var("PORT"))
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(47821);

    let data_dir = default_data_dir();

    let bind_ip: IpAddr = env::var("ROGER_BIND")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|raw| {
            raw.parse::<IpAddr>().unwrap_or_else(|e| {
                panic!("Invalid ROGER_BIND '{raw}': {e}");
            })
        })
        .unwrap_or_else(|| IpAddr::from([127, 0, 0, 1]));

    ServeConfig {
        bind_ip,
        port,
        data_dir,
        auth_token,
        exit_with_launcher,
        hub_mode: false,
        hub_name: None,
        public_url: None,
        hub_config: None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TopLevelAction {
    Serve,
    PrintVersion,
    PrintHelp,
    UsageError(String),
}

fn parse_top_level_args(args: &[OsString]) -> TopLevelAction {
    if args.is_empty() {
        return TopLevelAction::Serve;
    }
    let first = args[0].to_string_lossy();
    match first.as_ref() {
        "--version" | "-V" if args.len() == 1 => TopLevelAction::PrintVersion,
        "--help" | "-h" | "help" if args.len() == 1 => TopLevelAction::PrintHelp,
        "--version" | "-V" | "--help" | "-h" | "help" => {
            let extra = args[1].to_string_lossy();
            TopLevelAction::UsageError(format!("Unexpected argument '{extra}' after '{first}'"))
        }
        other => TopLevelAction::UsageError(format!("Unknown argument '{other}'")),
    }
}

fn format_version_line() -> String {
    let version = env!("CARGO_PKG_VERSION");
    match hub::build_commit() {
        Some(commit) => format!("roger-backend {version} ({commit})"),
        None => format!("roger-backend {version}"),
    }
}

fn format_top_level_help() -> String {
    format!(
        "Usage:\n\
         \x20 roger-backend                       Start the local Roger backend server\n\
         \x20 roger-backend hub <subcommand>      Manage and run a Roger hub service\n\
         \x20 roger-backend worker <subcommand>   Manage and run a remote Roger worker\n\
         \x20 roger-backend secrets reset         Set aside saved keys that can't be opened\n\
         \x20 roger-backend --version | -V        Print version information and exit\n\
         \x20 roger-backend --help | -h           Print this help message and exit\n\n\
         Hub subcommands:    init, serve, status, install, uninstall\n\
         Worker subcommands: init, serve, status, rotate, uninstall\n\n\
         Environment (local backend mode):\n\
         \x20 ROGER_PORT        Listening port (default: 47821)\n\
         \x20 ROGER_BIND        Bind IP address (default: 127.0.0.1)\n\
         \x20 ROGER_DATA_DIR    Data directory path\n\
         \x20 ROGER_AUTH_TOKEN  Bearer token required for API requests (version {})",
        env!("CARGO_PKG_VERSION")
    )
}

pub fn main() {
    build_stamp::install();
    mcp::secrets::use_system_key();
    if let Some(code) = runtime::build_slots::run_if_requested() {
        std::process::exit(code);
    }
    if let Some(code) = worker::cli::run_if_requested(hub::transfer::receive::worker_routes) {
        std::process::exit(code);
    }
    if let Some(code) = hub::cli::run_if_requested() {
        std::process::exit(code);
    }
    if let Some(code) = mcp::secrets_cli::run_if_requested(default_data_dir()) {
        std::process::exit(code);
    }
    let extra_args: Vec<OsString> = env::args_os().skip(1).collect();
    match parse_top_level_args(&extra_args) {
        TopLevelAction::Serve => {}
        TopLevelAction::PrintVersion => {
            println!("{}", format_version_line());
            std::process::exit(0);
        }
        TopLevelAction::PrintHelp => {
            println!("{}", format_top_level_help());
            std::process::exit(0);
        }
        TopLevelAction::UsageError(msg) => {
            eprintln!("ERROR: {msg}\nRun `roger-backend --help` for usage.");
            std::process::exit(2);
        }
    }
    // Before the runtime starts: changing the environment is not safe once threads are running.
    let auth_token = take_auth_token();
    let exit_with_launcher = take_exit_with_launcher();
    if sandbox_mode::enabled() {
        sandbox_mode::pin_cheap_models();
    }
    let config = serve_config_from_env(auth_token, exit_with_launcher);
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        // why: unoptimised builds overflow the 2 MiB default on the MCP tool call chain.
        .thread_stack_size(8 * 1024 * 1024)
        .build()
        .expect("Failed to start the async runtime")
        .block_on(server::serve(config));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_top_level_args_parsing() {
        let os = |items: &[&str]| -> Vec<OsString> {
            items.iter().map(OsString::from).collect()
        };
        assert_eq!(parse_top_level_args(&os(&[])), TopLevelAction::Serve);
        assert_eq!(
            parse_top_level_args(&os(&["--version"])),
            TopLevelAction::PrintVersion
        );
        assert_eq!(
            parse_top_level_args(&os(&["-V"])),
            TopLevelAction::PrintVersion
        );
        assert_eq!(
            parse_top_level_args(&os(&["--help"])),
            TopLevelAction::PrintHelp
        );
        assert_eq!(parse_top_level_args(&os(&["-h"])), TopLevelAction::PrintHelp);
        assert_eq!(
            parse_top_level_args(&os(&["help"])),
            TopLevelAction::PrintHelp
        );

        assert!(matches!(
            parse_top_level_args(&os(&["--unknown"])),
            TopLevelAction::UsageError(msg) if msg.contains("--unknown")
        ));
        assert!(matches!(
            parse_top_level_args(&os(&["bogus"])),
            TopLevelAction::UsageError(msg) if msg.contains("bogus")
        ));
        assert!(matches!(
            parse_top_level_args(&os(&["--version", "extra"])),
            TopLevelAction::UsageError(msg) if msg.contains("extra")
        ));

        let ver = format_version_line();
        assert!(ver.starts_with("roger-backend "));
        assert!(ver.contains(env!("CARGO_PKG_VERSION")));

        let help = format_top_level_help();
        assert!(help.contains("--version"));
        assert!(help.contains("--help"));
        assert!(help.contains("hub"));
        assert!(help.contains("worker"));
    }
}
