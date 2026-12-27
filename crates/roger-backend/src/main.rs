mod app;
mod auth;
mod coordination;
mod creator;
mod db;
mod events;
#[cfg(test)]
mod e2e_tests;
mod http;
mod hub;
mod integrations;
mod llm;
mod mcp;
mod models;
mod runtime;
mod sandbox_mode;
mod setup;
mod ticket_prefix;
mod worker;
mod workspace;

#[cfg(test)]
pub(crate) use auth::compute_artifact_preview_token;

use crate::app::AppState;
use crate::db::Database;
use crate::http::build_router;
use crate::runtime::acp_transport::BACKEND_AUTH_TOKEN_ENV;
use crate::runtime::agent_registry::AgentRegistry;
use crate::runtime::providers;
use axum::Router;
use std::env;
use std::ffi::OsString;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

pub(crate) fn build_app(state: AppState, auth_token: Arc<String>) -> Router {
    let port = state.port;
    let session_tokens = state.session_tokens.clone();
    auth::wrap_router(build_router(state), auth_token, session_tokens, port)
}

async fn shutdown_signal() {
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(_) => {
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = terminate => {}
    }
}

/// Read once and then removed from this process, so that no child (agent, terminal, git hook,
/// MCP server) can inherit it.
fn take_auth_token() -> Arc<String> {
    let token = env::var(BACKEND_AUTH_TOKEN_ENV).unwrap_or_default();
    env::remove_var(BACKEND_AUTH_TOKEN_ENV);
    Arc::new(token.trim().to_string())
}

/// why: long enough to stop test runs and hand threads over; open connections must not outlast it.
const LAUNCHER_GONE_GRACE: std::time::Duration = std::time::Duration::from_secs(5);
const EXIT_WITH_LAUNCHER_ENV: &str = "ROGER_EXIT_WITH_LAUNCHER";

/// why: the app holds stdin open while it runs; removed as an agent's backend has another launcher.
fn take_exit_with_launcher() -> bool {
    let requested = env::var(EXIT_WITH_LAUNCHER_ENV).as_deref() == Ok("1");
    env::remove_var(EXIT_WITH_LAUNCHER_ENV);
    requested
}

pub(crate) struct ServeConfig {
    pub bind_ip: IpAddr,
    pub port: u16,
    pub data_dir: PathBuf,
    pub auth_token: Arc<String>,
    pub exit_with_launcher: bool,
    pub hub_mode: bool,
    pub hub_name: Option<String>,
}

fn serve_config_from_env(auth_token: Arc<String>, exit_with_launcher: bool) -> ServeConfig {
    let port: u16 = env::var("ROGER_PORT")
        .or_else(|_| env::var("PORT"))
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(47821);

    let data_dir = env::var("ROGER_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            dirs::data_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("Clankers")
        });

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

fn main() {
    if let Some(code) = runtime::build_slots::run_if_requested() {
        std::process::exit(code);
    }
    if let Some(code) = worker::cli::run_if_requested() {
        std::process::exit(code);
    }
    if let Some(code) = hub::cli::run_if_requested() {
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
        .build()
        .expect("Failed to start the async runtime")
        .block_on(serve(config));
}

pub(crate) async fn serve(config: ServeConfig) {
    let ServeConfig {
        bind_ip,
        port,
        data_dir,
        auth_token,
        exit_with_launcher,
        hub_mode,
        hub_name,
    } = config;

    if hub_mode && auth_token.trim().is_empty() {
        eprintln!("ERROR: Refusing to start hub without an auth token.");
        std::process::exit(1);
    }

    if let Err(msg) = auth::validate_bind_auth(bind_ip, &auth_token) {
        eprintln!("ERROR: {msg}");
        std::process::exit(1);
    }

    if sandbox_mode::enabled() {
        if let Err(msg) = sandbox_mode::check_data_dir(&data_dir) {
            eprintln!("ERROR: {msg}");
            std::process::exit(1);
        }
    }

    let db = Database::open(&data_dir).expect("Failed to initialize SQLite database");
    let agents = AgentRegistry::open(&data_dir).expect("Failed to initialize AgentRegistry");
    let initial_settings = db.get_settings().unwrap_or_default();

    let mut state = AppState::new_with_data_dir(db, agents, data_dir, port);
    state.hub_identity.hub = hub_mode;
    if let Some(name) = hub_name {
        state.hub_identity.name = name;
    }
    let _hub_backups = hub_mode.then(|| hub::backup::spawn_hub_backup_task(state.data_dir.clone()));
    state.auto_fix = coordination::auto_fix::AutoFix::from_env();
    let startup_recovery = state.orchestrator.begin_startup_recovery();
    state.mcp_setups.start(&state);
    let _orchestrator_dispatcher = crate::coordination::orchestrator::spawn_dispatcher(state.clone());
    let _limit_coordinator =
        crate::coordination::orchestrator::fallback::spawn_limit_coordinator(state.clone());
    let compute_state = state.clone();
    let _sleeper = coordination::orchestrator::sleep::spawn_sleeper(state.clone());
    let orchestrator = state.orchestrator.clone();
    let _keep_awake =
        runtime::keep_awake::spawn_keep_awake(move || orchestrator.active_task_count() > 0);
    if !sandbox_mode::enabled() {
        runtime::build_slots::install(&state.data_dir, &initial_settings);
        let _sweeper = coordination::orchestrator::worktree_gc::spawn_sweeper(state.clone());
    }
    let _compute_monitor = tokio::spawn(async move {
        let mut last_linear_blocker_sweep = tokio::time::Instant::now();
        loop {
            let settings = compute_state.db.get_settings().unwrap_or_default();
            let active_tasks = compute_state.orchestrator.active_task_count();
            let queued_tasks =
                crate::coordination::orchestrator::store::count_compute_queued_tasks(&compute_state.db);
            let auto_paused_tasks =
                crate::coordination::orchestrator::store::count_compute_paused_tasks(&compute_state.db);
            let snap = compute_state
                .compute
                .sample_once(&settings, active_tasks, queued_tasks, auto_paused_tasks)
                .await;
            let should_tick = !snap.throttled;
            let has_queued = snap.queued_tasks > 0;
            let has_auto_paused = snap.auto_paused_tasks > 0;
            let throttle_reason = snap.throttle_reason.clone();
            let metric_throttled = compute_state.compute.is_metric_throttled(&settings);
            compute_state
                .events
                .publish(crate::events::ServerEvent::ComputeStatsUpdated(snap));
            let paused_one =
                crate::coordination::orchestrator::ticket_manager::maybe_auto_pause_running_task(
                    &compute_state,
                )
                .await;
            if !should_tick && !paused_one && has_auto_paused {
                if let Some(reason) = throttle_reason.as_deref() {
                    crate::coordination::orchestrator::ticket_manager::refresh_compute_paused_reasons(
                        &compute_state,
                        reason,
                    )
                    .await;
                }
            }
            let released = !paused_one
                && !metric_throttled
                && has_queued
                && crate::coordination::orchestrator::ticket_manager::release_next_cap_queued(
                    &compute_state,
                )
                .await;
            if should_tick && !paused_one && !released {
                if has_queued {
                    crate::coordination::orchestrator::ticket_manager::release_next_compute_queued(
                        &compute_state,
                    )
                    .await;
                } else {
                    crate::coordination::orchestrator::ticket_manager::maybe_run_autopilot_tick(
                        &compute_state,
                    )
                    .await;
                }
            }
            if last_linear_blocker_sweep.elapsed() >= std::time::Duration::from_secs(45) {
                last_linear_blocker_sweep = tokio::time::Instant::now();
                crate::coordination::orchestrator::linear_blockers::sweep_linear_waits(
                    &compute_state,
                )
                .await;
            }
            let changed = compute_state.compute.changed_notify();
            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_secs(3)) => {}
                _ = changed.notified() => {}
            }
        }
    });
    if let Err(e) = crate::coordination::orchestrator::reset_interrupted_plan_replies(&state.db) {
        eprintln!("[orchestrator] failed to reset interrupted plan replies: {e}");
    }
    state.workers.spawn_supervisor(state.clone());
    let startup_state = state.clone();
    let shutdown_state = state.clone();
    let app = build_app(state, auth_token);

    let addr = SocketAddr::from((bind_ip, port));
    println!("roger-backend listening on http://{addr}");

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("Failed to bind TCP listener");
    if !sandbox_mode::enabled() {
        providers::spawn_acp_prewarm(initial_settings);
    }
    let media_db = startup_state.db.clone();
    tokio::task::spawn_blocking(move || {
        crate::coordination::orchestrator::media_snapshot::backfill_once(&media_db);
    });
    tokio::spawn(async move {
        let _recovery = startup_recovery;
        let reconciled =
            crate::coordination::orchestrator::reconcile_interrupted_merges(startup_state.clone())
                .await;
        if reconciled > 0 {
            eprintln!("[orchestrator] reconciled {reconciled} interrupted/already-merged task(s) on startup");
        }
        http::resume_after_restart(startup_state.clone()).await;
        if sandbox_mode::enabled() {
            if let Err(e) = sandbox_mode::seed(&startup_state).await {
                eprintln!("[sandbox] could not create the demo data: {e}");
                std::process::exit(1);
            }
        } else {
            startup_state.sandboxes.clear_leftovers().await;
        }
    });
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            if sandbox_mode::enabled() {
                tokio::select! {
                    _ = shutdown_signal() => {}
                    _ = sandbox_mode::launcher_gone() => {}
                }
                sandbox_mode::force_exit_soon();
            } else if exit_with_launcher {
                tokio::select! {
                    _ = shutdown_signal() => {}
                    _ = sandbox_mode::launcher_gone() => {}
                }
                sandbox_mode::force_exit_after(LAUNCHER_GONE_GRACE);
            } else {
                shutdown_signal().await;
            }
            shutdown_state
                .test_runner
                .stop_all(&shutdown_state.terminals)
                .await;
            shutdown_state.sandboxes.stop_all().await;
            http::hand_off_threads_for_shutdown(&shutdown_state).await;
        })
        .await
        .expect("Server error");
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
