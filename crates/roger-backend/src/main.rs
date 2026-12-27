mod app;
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

use crate::db::Database;
use crate::app::{AppState, AuthContext};
use crate::http::build_router;
use crate::runtime::acp_manager::{SessionTokenInfo, SessionTokenStore};
use crate::runtime::acp_transport::BACKEND_AUTH_TOKEN_ENV;
use crate::runtime::agent_registry::AgentRegistry;
use crate::runtime::providers;
use axum::{
    extract::Request,
    http::{header, HeaderName, HeaderValue, Method, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    Json, Router,
};
use serde_json::json;
use std::env;
use std::ffi::OsString;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::cors::{AllowOrigin, CorsLayer};

pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub(crate) fn extract_bearer(auth_header: Option<&str>) -> Option<&str> {
    let h = auth_header?;
    h.strip_prefix("Bearer ")
        .or_else(|| h.strip_prefix("bearer "))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(crate) fn check_auth_token(
    expected: &str,
    auth_header: Option<&str>,
    query: Option<&str>,
) -> bool {
    if expected.is_empty() {
        return true;
    }
    let expected_bytes = expected.as_bytes();
    if let Some(bearer) = extract_bearer(auth_header) {
        if constant_time_eq(bearer.as_bytes(), expected_bytes) {
            return true;
        }
    }
    if let Some(q) = query {
        for pair in q.split('&') {
            if let Some(val) = pair.strip_prefix("token=") {
                if constant_time_eq(val.as_bytes(), expected_bytes) {
                    return true;
                }
            }
        }
    }
    false
}

/// why: Lets a route open its own previews without handing it the master token.
#[derive(Clone)]
pub(crate) struct PreviewSigner(Arc<String>);

impl PreviewSigner {
    pub(crate) fn sign(&self, artifact_id: &str) -> String {
        compute_artifact_preview_token(&self.0, artifact_id)
    }
}

/// why: mockup preview iframes get a single-artifact HMAC-SHA256 capability token so that their
/// `src` URL never contains the master `ROGER_AUTH_TOKEN`.
pub(crate) fn compute_artifact_preview_token(expected: &str, artifact_id: &str) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, expected.as_bytes());
    let msg = format!("orchestrator-artifact-preview:{artifact_id}");
    let tag = ring::hmac::sign(&key, msg.as_bytes());
    let mut out = String::with_capacity(tag.as_ref().len() * 2);
    for byte in tag.as_ref() {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn extract_orchestrator_artifact_preview_id(path: &str) -> Option<&str> {
    let rest = path.strip_prefix("/api/orchestrator/artifacts/")?;
    let id = rest.strip_suffix("/preview")?;
    is_single_path_segment(id).then_some(id)
}

pub(crate) fn check_artifact_preview_token(
    expected: &str,
    artifact_id: &str,
    query: Option<&str>,
) -> bool {
    if expected.is_empty() {
        return true;
    }
    let Some(q) = query else {
        return false;
    };
    let expected_sig = compute_artifact_preview_token(expected, artifact_id);
    for pair in q.split('&') {
        if let Some(val) = pair.strip_prefix("pt=") {
            if constant_time_eq(val.as_bytes(), expected_sig.as_bytes()) {
                return true;
            }
        }
    }
    false
}

fn is_single_path_segment(s: &str) -> bool {
    !s.is_empty() && !s.contains('/')
}

fn is_agent_session_allowed_route(_info: &SessionTokenInfo, method: &Method, path: &str) -> bool {
    // Agent scope (launcher chat, threads).
    if *method == Method::GET && path == "/api/health" {
        return true;
    }
    if path.starts_with("/mcp/") && matches!(*method, Method::GET | Method::POST | Method::DELETE) {
        return true;
    }
    if path == "/api/integrations/linear"
        || path.starts_with("/api/integrations/linear/")
        || path == "/api/integrations/slack"
        || path.starts_with("/api/integrations/slack/")
        || path == "/api/integrations/browser"
        || (path.starts_with("/api/integrations/browser/")
            && path != "/api/integrations/browser/install")
    {
        return true;
    }
    if *method == Method::GET && path == "/api/orchestrator" {
        return true;
    }
    if *method == Method::GET {
        if path.starts_with("/api/attachments/") {
            return true;
        }
        if matches!(
            path,
            "/api/agents"
                | "/api/integrations/models"
                | "/api/skills"
                | "/api/projects"
                | "/api/streams"
        ) {
            return true;
        }
        if let Some(rest) = path.strip_prefix("/api/projects/") {
            return is_single_path_segment(rest);
        }
        if let Some(rest) = path.strip_prefix("/api/chats/") {
            if let Some(id) = rest.strip_suffix("/messages") {
                return is_single_path_segment(id);
            }
        }
        return false;
    }

    false
}

#[derive(Clone)]
struct AuthMiddlewareState {
    expected_token: Arc<String>,
    session_tokens: SessionTokenStore,
}

async fn auth_middleware(
    axum::extract::State(auth_state): axum::extract::State<AuthMiddlewareState>,
    mut req: Request,
    next: Next,
) -> Response {
    if req.method() == Method::OPTIONS {
        req.extensions_mut().insert(AuthContext::UiClient);
        return next.run(req).await;
    }

    let path = req.uri().path().to_string();
    let method = req.method().clone();
    let auth_header = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let is_protected_path = path.starts_with("/api/") || path.starts_with("/mcp/");

    // why: ALWAYS check scoped agent session tokens FIRST — even when ROGER_AUTH_TOKEN is empty —
    // so CLI/MCP invocations from ACP agents are strictly identified as AgentSession and least-privileged.
    if let Some(bearer) = extract_bearer(auth_header.as_deref()) {
        if let Some(info) = auth_state.session_tokens.lookup(bearer) {
            if !is_protected_path || is_agent_session_allowed_route(&info, &method, &path) {
                req.extensions_mut().insert(AuthContext::AgentSession(info));
                return next.run(req).await;
            }
            return (
                StatusCode::FORBIDDEN,
                Json(json!({
                    "error": format!("Forbidden: agent session tokens cannot access {method} {path}")
                })),
            )
                .into_response();
        }
        if path.starts_with("/mcp/") && auth_state.expected_token.is_empty() {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "Invalid session token" })),
            )
                .into_response();
        }
    }

    if path == "/api/health" || !is_protected_path {
        req.extensions_mut().insert(AuthContext::UiClient);
        return next.run(req).await;
    }

    if auth_state.expected_token.is_empty() {
        req.extensions_mut().insert(AuthContext::UiClient);
        return next.run(req).await;
    }

    let query = req.uri().query();
    if check_auth_token(&auth_state.expected_token, auth_header.as_deref(), query) {
        req.extensions_mut().insert(AuthContext::UiClient);
        return next.run(req).await;
    }
    if method == Method::GET {
        if let Some(artifact_id) = extract_orchestrator_artifact_preview_id(&path) {
            if check_artifact_preview_token(&auth_state.expected_token, artifact_id, query) {
                req.extensions_mut().insert(AuthContext::UiClient);
                return next.run(req).await;
            }
        }
    }
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "Unauthorized" })),
    )
        .into_response()
}

pub(crate) fn validate_bind_auth(bind_ip: IpAddr, auth_token: &str) -> Result<(), String> {
    if !bind_ip.is_loopback() && auth_token.trim().is_empty() {
        return Err(format!(
            "Refusing to bind to non-loopback address {bind_ip} without ROGER_AUTH_TOKEN set. \
             Set ROGER_AUTH_TOKEN to a strong bearer secret before exposing the backend on a network interface."
        ));
    }
    Ok(())
}

pub(crate) fn is_cors_origin_allowed(
    origin: &str,
    port: u16,
    allow_remote: bool,
    extra_origins: &[String],
) -> bool {
    if allow_remote {
        return true;
    }
    let o = origin.trim();
    if o.is_empty() {
        return false;
    }
    let port_127 = format!("http://127.0.0.1:{port}");
    let port_localhost = format!("http://localhost:{port}");
    if o == "null"
        || o == "http://127.0.0.1:4000"
        || o == "http://localhost:4000"
        || o == port_127
        || o == port_localhost
        || o.starts_with("file://")
        || o.starts_with("app://")
    {
        return true;
    }
    extra_origins
        .iter()
        .any(|allowed| allowed == "*" || allowed.eq_ignore_ascii_case(o))
}

fn build_cors_layer(port: u16) -> CorsLayer {
    let allow_remote = env::var("ROGER_ALLOW_REMOTE_ORIGINS")
        .ok()
        .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
        .unwrap_or(false);

    let extra_origins: Vec<String> = env::var("ROGER_CORS_ORIGINS")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let wildcard = allow_remote || extra_origins.iter().any(|o| o == "*");

    let allow_origin = if wildcard {
        AllowOrigin::any()
    } else {
        AllowOrigin::predicate(move |origin: &HeaderValue, _| {
            origin
                .to_str()
                .map(|o| is_cors_origin_allowed(o, port, false, &extra_origins))
                .unwrap_or(false)
        })
    };

    CorsLayer::new()
        .allow_origin(allow_origin)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PATCH,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::CONTENT_TYPE,
            header::AUTHORIZATION,
            header::ACCEPT,
            HeaderName::from_static("x-require-approval"),
        ])
}

pub(crate) fn build_app(state: AppState, auth_token: Arc<String>) -> Router {
    let port = state.port;
    let signer = PreviewSigner(auth_token.clone());
    let auth_state = AuthMiddlewareState {
        expected_token: auth_token,
        session_tokens: state.session_tokens.clone(),
    };
    build_router(state)
        .layer(axum::Extension(signer))
        .layer(middleware::from_fn_with_state(auth_state, auth_middleware))
        .layer(build_cors_layer(port))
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

    if let Err(msg) = validate_bind_auth(bind_ip, &auth_token) {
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
mod auth_tests {
    use super::*;

    #[test]
    fn test_check_auth_token() {
        assert!(check_auth_token("", None, None));
        assert!(!check_auth_token("secret123", None, None));
        assert!(!check_auth_token("secret123", Some("Bearer wrong"), None));
        assert!(check_auth_token("secret123", Some("Bearer secret123"), None));
        assert!(check_auth_token("secret123", Some("bearer secret123"), None));
        assert!(check_auth_token(
            "secret123",
            None,
            Some("foo=1&token=secret123&bar=2")
        ));
        assert!(!check_auth_token("secret123", None, Some("token=wrong")));
    }

    fn sample_token(chat_id: &str, agent_id: &str) -> SessionTokenInfo {
        SessionTokenInfo {
            token: "clks_test".into(),
            chat_id: chat_id.into(),
            provider_id: agent_id.into(),
            workspace_dir: "/tmp".into(),
        }
    }

    #[test]
    fn test_agent_session_allowed_routes() {
        let agent = sample_token("chat-123", "claude");

        // Allowed agent-scope GET routes
        for path in [
            "/api/health",
            "/api/integrations/linear/issues",
            "/api/integrations/models",
            "/api/attachments/shot-1.png",
            "/api/agents",
            "/api/skills",
            "/api/projects",
            "/api/projects/proj-1",
            "/api/chats/c1/messages",
            "/api/streams",
            "/api/orchestrator",
        ] {
            assert!(
                is_agent_session_allowed_route(&agent, &Method::GET, path),
                "expected agent GET {path} allowed"
            );
        }

        // Allowed agent-scope POST routes
        for path in [
            "/api/integrations/slack/messages",
            "/api/integrations/browser/capture",
        ] {
            assert!(
                is_agent_session_allowed_route(&agent, &Method::POST, path),
                "expected agent POST {path} allowed"
            );
        }

        assert!(
            !is_agent_session_allowed_route(&agent, &Method::POST, "/api/orchestrator/reset"),
            "expected agent POST /api/orchestrator/reset DENIED"
        );

        // Denied agent-scope routes
        for (method, path) in [
            (Method::GET, "/api/settings"),
            (Method::PATCH, "/api/settings"),
            (Method::GET, "/api/ws"),
            (Method::GET, "/api/permissions"),
            (Method::POST, "/api/permissions/p1/respond"),
            (Method::GET, "/api/approvals"),
            (Method::POST, "/api/approvals/123/respond"),
            (Method::POST, "/api/integrations/browser/install"),
            (Method::POST, "/api/dev/error-reports"),
            (Method::POST, "/api/agents"),
            (Method::PATCH, "/api/agents/agy"),
            (Method::DELETE, "/api/agents/agy"),
            (Method::POST, "/api/projects"),
            (Method::PATCH, "/api/projects/p1"),
            (Method::DELETE, "/api/projects/p1"),
            (Method::POST, "/api/chats/c1/messages"),
            (Method::POST, "/api/chats/c1/messages/stream"),
            (Method::POST, "/api/chats/c1/stop"),
            (Method::POST, "/api/attachments"),
            (Method::POST, "/api/attachments/raw"),
            (Method::DELETE, "/api/attachments/shot-1.png"),
            (Method::GET, "/api/orchestrator/slack-threads"),
            (Method::POST, "/api/orchestrator/slack-threads"),
            (Method::DELETE, "/api/orchestrator/slack-threads/sthr_1"),
            (Method::GET, "/api/orchestrator/slack-threads/sthr_1/messages"),
            (Method::POST, "/api/orchestrator/slack-threads/sthr_1/messages"),
            (Method::POST, "/api/orchestrator/slack-threads/sthr_1/refresh"),
            (Method::POST, "/api/orchestrator/slack-threads/sthr_1/read"),
            (Method::POST, "/api/orchestrator/slack-threads/sthr_1/added"),
            (Method::GET, "/api/orchestrator/tasks/otask_1/run-targets"),
            (Method::GET, "/api/orchestrator/tasks/otask_1/run-test"),
            (Method::POST, "/api/orchestrator/tasks/otask_1/run-test"),
            (Method::DELETE, "/api/orchestrator/tasks/otask_1/run-test"),
            (Method::DELETE, "/api/orchestrator/tasks/otask_1/run-test/trun_1"),
        ] {
            assert!(
                !is_agent_session_allowed_route(&agent, &method, path),
                "expected agent {method} {path} DENIED"
            );
        }
    }

    #[test]
    fn test_validate_bind_auth() {
        assert!(validate_bind_auth(IpAddr::from([127, 0, 0, 1]), "").is_ok());
        assert!(validate_bind_auth("::1".parse().unwrap(), "").is_ok());
        assert!(validate_bind_auth(IpAddr::from([0, 0, 0, 0]), "").is_err());
        assert!(validate_bind_auth(IpAddr::from([100, 64, 0, 10]), "   ").is_err());
        assert!(validate_bind_auth(IpAddr::from([0, 0, 0, 0]), "secret-token").is_ok());
        assert!(validate_bind_auth(IpAddr::from([100, 64, 0, 10]), "secret-token").is_ok());
    }

    #[test]
    fn test_cors_origin_matching() {
        assert!(is_cors_origin_allowed("http://localhost:4000", 47821, false, &[]));
        assert!(is_cors_origin_allowed("http://127.0.0.1:4000", 47821, false, &[]));
        assert!(is_cors_origin_allowed("http://127.0.0.1:47821", 47821, false, &[]));
        assert!(is_cors_origin_allowed("file://", 47821, false, &[]));
        assert!(is_cors_origin_allowed("app://roger", 47821, false, &[]));
        assert!(is_cors_origin_allowed("null", 47821, false, &[]));
        assert!(!is_cors_origin_allowed("http://localhost:5173", 47821, false, &[]));
        assert!(!is_cors_origin_allowed("https://evil.example", 47821, false, &[]));
        assert!(is_cors_origin_allowed(
            "https://my-vm.tailnet.ts.net",
            47821,
            true,
            &[]
        ));
        assert!(is_cors_origin_allowed(
            "http://100.64.0.12:4000",
            47821,
            false,
            &["http://100.64.0.12:4000".to_string()]
        ));
        assert!(is_cors_origin_allowed(
            "https://anything.example",
            47821,
            false,
            &["*".to_string()]
        ));
    }

    #[test]
    fn test_artifact_preview_token_scoping_and_vector() {
        let sig = compute_artifact_preview_token("test-secret", "oart_abc-123");
        assert_eq!(
            sig,
            "5d7310c79b21ab73e9149b41c6812d57ce958eac2e7b32cd61cf27bc29a9b748"
        );
        assert!(check_artifact_preview_token(
            "test-secret",
            "oart_abc-123",
            Some(&format!("pt={sig}"))
        ));
        assert!(!check_artifact_preview_token(
            "test-secret",
            "oart_other",
            Some(&format!("pt={sig}"))
        ));
        assert!(!check_artifact_preview_token(
            "test-secret",
            "oart_abc-123",
            Some("pt=0000")
        ));
        assert!(!check_artifact_preview_token(
            "test-secret",
            "oart_abc-123",
            None
        ));
        assert_eq!(
            extract_orchestrator_artifact_preview_id("/api/orchestrator/artifacts/oart_abc-123/preview"),
            Some("oart_abc-123")
        );
        assert_eq!(
            extract_orchestrator_artifact_preview_id("/api/orchestrator/artifacts/a/b/preview"),
            None
        );
        assert_eq!(
            extract_orchestrator_artifact_preview_id("/api/orchestrator"),
            None
        );
    }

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
