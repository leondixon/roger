use crate::app::ServerState;
use crate::auth;
use crate::coordination;
use crate::coordination::orchestrator::bus::StartupRecoveryGuard;
use crate::db::Database;
use crate::events::ServerEvent;
use crate::http::{self, build_router};
use crate::hub;
use crate::runtime;
use crate::runtime::agent_registry::AgentRegistry;
use crate::runtime::providers;
use crate::sandbox_mode;
use crate::sync;
use axum::{middleware, Extension, Router};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

/// why: long enough to stop test runs and hand threads over; open connections must not outlast it.
const LAUNCHER_GONE_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

pub(crate) struct ServeConfig {
    pub bind_ip: IpAddr,
    pub port: u16,
    pub data_dir: PathBuf,
    pub auth_token: Arc<String>,
    pub exit_with_launcher: bool,
    pub hub_mode: bool,
    pub hub_name: Option<String>,
    pub public_url: Option<String>,
    pub hub_config: Option<PathBuf>,
    pub update_watch: Option<crate::worker::boot_guard::Watch>,
}

pub(crate) fn build_app(state: impl Into<ServerState>, auth_token: Arc<String>) -> Router {
    let state = state.into();
    state.bind_ports();
    let port = state.port;
    let session_tokens = state.session_tokens.clone();
    let sync = state.sync.clone();
    let db = state.db.clone();
    let devices = state.devices.clone();
    let routes = build_router(state.clone())
        .layer(middleware::from_fn_with_state(state, sync::away_middleware))
        .layer(Extension(auth::PreviewSigner(auth_token.clone())));
    sync.use_routes(routes.clone());
    auth::wrap_router(routes, auth_token, session_tokens, port, db, devices)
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

fn spawn_compute_monitor(compute_state: ServerState) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut last_linear_blocker_sweep = tokio::time::Instant::now();
        loop {
            let settings = compute_state.db.get_settings().unwrap_or_default();
            let active_tasks = coordination::orchestrator::turbo::running_here(&compute_state);
            let queued_tasks =
                coordination::orchestrator::store::count_compute_queued_tasks(&compute_state.db);
            let auto_paused_tasks =
                coordination::orchestrator::store::count_compute_paused_tasks(&compute_state.db);
            let snap = compute_state
                .compute
                .sample_once(&settings, active_tasks, queued_tasks, auto_paused_tasks)
                .await;
            let should_tick = !snap.throttled;
            let has_queued = snap.queued_tasks > 0;
            let has_auto_paused = snap.auto_paused_tasks > 0;
            let throttle_reason = snap.throttle_reason.clone();
            let metric_throttled = compute_state.compute.is_metric_throttled(&settings);
            let has_worker_capacity = compute_state.workers.has_eligible_capacity(&compute_state);
            compute_state
                .events
                .publish(ServerEvent::ComputeStatsUpdated(snap));
            let paused_one =
                coordination::orchestrator::ticket_manager::maybe_auto_pause_running_task(
                    &compute_state,
                )
                .await;
            if !should_tick && !paused_one && has_auto_paused {
                if let Some(reason) = throttle_reason.as_deref() {
                    coordination::orchestrator::ticket_manager::refresh_compute_paused_reasons(
                        &compute_state,
                        reason,
                    )
                    .await;
                }
            }
            let released = !paused_one
                && (!metric_throttled || has_worker_capacity)
                && has_queued
                && coordination::orchestrator::ticket_manager::release_next_cap_queued(
                    &compute_state,
                )
                .await;
            if (should_tick || has_worker_capacity) && !paused_one && !released && has_queued {
                coordination::orchestrator::ticket_manager::release_next_compute_queued(
                    &compute_state,
                )
                .await;
            } else if should_tick && !paused_one && !released && !has_queued {
                coordination::orchestrator::ticket_manager::maybe_run_autopilot_tick(
                    &compute_state,
                )
                .await;
            }
            if last_linear_blocker_sweep.elapsed() >= std::time::Duration::from_secs(45) {
                last_linear_blocker_sweep = tokio::time::Instant::now();
                coordination::orchestrator::linear_blockers::sweep_linear_waits(&compute_state)
                    .await;
            }
            let changed = compute_state.compute.changed_notify();
            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_secs(3)) => {}
                _ = changed.notified() => {}
            }
        }
    })
}

fn spawn_media_snapshot_backfill(media_db: Database) -> tokio::task::JoinHandle<()> {
    tokio::task::spawn_blocking(move || {
        coordination::orchestrator::media_snapshot::backfill_once(&media_db);
    })
}

fn spawn_startup_recovery(
    startup_state: ServerState,
    startup_recovery: StartupRecoveryGuard,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let _recovery = startup_recovery;
        let reconciled =
            coordination::orchestrator::reconcile_interrupted_merges(startup_state.app.clone()).await;
        if reconciled > 0 {
            eprintln!(
                "[orchestrator] reconciled {reconciled} interrupted/already-merged task(s) on startup"
            );
        }
        http::resume_after_restart(startup_state.app.clone()).await;
        #[cfg(feature = "desktop")]
        if sandbox_mode::enabled() {
            if let Err(e) = sandbox_mode::seed(&startup_state).await {
                eprintln!("[sandbox] could not create the demo data: {e}");
                std::process::exit(1);
            }
        } else {
            startup_state.sandboxes.clear_leftovers().await;
        }
    })
}

fn detect_worker_service_installed() -> bool {
    if let Ok(raw) = std::env::var("ROGER_WORKER_SERVICE_INSTALLED") {
        match raw.trim().to_ascii_lowercase().as_str() {
            "1" | "true" => return true,
            "0" | "false" => return false,
            _ => {}
        }
    }
    #[cfg(target_os = "macos")]
    {
        crate::worker::launchd::plist_path()
            .ok()
            .is_some_and(|p| p.exists())
    }
    #[cfg(target_os = "linux")]
    {
        crate::worker::systemd::worker_unit_path()
            .ok()
            .is_some_and(|p| p.exists())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        false
    }
}

async fn wait_for_shutdown(shutdown_state: ServerState, exit_with_launcher: bool) {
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
        tokio::select! {
            _ = shutdown_signal() => {}
            _ = shutdown_state.hub_updater.restart_requested() => hub::updater::force_restart_soon(),
        }
    }
    hub::setup::stop_in_app_listener(&shutdown_state);
    hub::setup::unregister_server(&shutdown_state.hub_identity.machine_id);
    http::chats::save_replies_before_quitting(&shutdown_state).await;
    shutdown_state.sync.close();
    shutdown_state
        .test_runner
        .stop_all(&shutdown_state.terminals)
        .await;
    #[cfg(feature = "desktop")]
    shutdown_state.sandboxes.stop_all().await;
    http::hand_off_threads_for_shutdown(&shutdown_state).await;
    shutdown_state.views.close();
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
        public_url,
        hub_config,
        update_watch,
    } = config;

    if hub_mode && auth_token.trim().is_empty() {
        eprintln!("ERROR: Refusing to start hub without an auth token.");
        std::process::exit(1);
    }

    if let Err(msg) = auth::validate_bind_auth(bind_ip, &auth_token) {
        eprintln!("ERROR: {msg}");
        std::process::exit(1);
    }

    #[cfg(feature = "desktop")]
    if sandbox_mode::enabled() {
        if let Err(msg) = sandbox_mode::check_data_dir(&data_dir) {
            eprintln!("ERROR: {msg}");
            std::process::exit(1);
        }
    }

    let db = Database::open(&data_dir).expect("Failed to initialize SQLite database");
    #[cfg(feature = "desktop")]
    let agent_override = sandbox_mode::agents();
    #[cfg(not(feature = "desktop"))]
    let agent_override = None;
    let agents = AgentRegistry::open_with_override(&data_dir, agent_override)
        .expect("Failed to initialize AgentRegistry");
    if hub_mode {
        if let Err(e) = hub::project_work::pick_default(&db, hub::project_work::ram_total_gb()) {
            eprintln!("[hub] could not pick whether this machine does project work: {e}");
        }
    }
    let initial_settings = db.get_settings().unwrap_or_default();

    let mut state = ServerState::new_with_data_dir(db, agents, data_dir, port);
    state.hub_identity.hub = hub_mode;
    state.set_worker_service_installed(detect_worker_service_installed());
    state.devices = crate::auth::devices::DeviceService::new(public_url);
    let site = hub_config.map(|config_path| hub::phone_app::HubSite {
        config_path,
        bind_ip,
        port,
    });
    state.phone_app = Arc::new(hub::phone_app::PhoneAppService::new(site));
    if let Some(name) = hub_name {
        state.hub_identity.name = name;
    }
    if let Err(e) = sync::resume(&state) {
        eprintln!("[sync] could not start: {e}");
    }
    hub::transfer::run::recover(&state);
    let _hub_backups = state
        .is_hub()
        .then(|| hub::backup::spawn_hub_backup_task(state.data_dir.clone()));
    state.orchestrator.use_real_engines();
    #[cfg(feature = "desktop")]
    {
        state.auto_fix = coordination::auto_fix::AutoFix::from_env();
    }
    state.bind_ports();
    let startup_recovery = state.orchestrator.begin_startup_recovery();
    state.mcp_setups.start(&state);
    #[cfg(feature = "desktop")]
    state.terminal_cards.reattach_on_startup(&state);
    let _orchestrator_dispatcher = coordination::orchestrator::spawn_dispatcher(state.app.clone());
    let _limit_coordinator =
        coordination::orchestrator::fallback::spawn_limit_coordinator(state.app.clone());
    let _sleeper = coordination::orchestrator::sleep::spawn_sleeper(state.app.clone());
    let orchestrator = state.orchestrator.clone();
    let _keep_awake =
        runtime::keep_awake::spawn_keep_awake(move || orchestrator.active_task_count() > 0);
    if !sandbox_mode::enabled() {
        runtime::build_slots::install(&state.data_dir, &initial_settings);
        let _sweeper = coordination::orchestrator::worktree_gc::spawn_sweeper(state.app.clone());
    }
    let _compute_monitor = spawn_compute_monitor(state.clone());
    if let Err(e) = coordination::orchestrator::reset_interrupted_plan_replies(&state.db) {
        eprintln!("[orchestrator] failed to reset interrupted plan replies: {e}");
    }
    #[cfg(feature = "desktop")]
    if let Err(e) = coordination::orchestrator::reset_interrupted_plan_side_chats(&state.db) {
        eprintln!("[orchestrator] failed to reset interrupted plan side chats: {e}");
    }
    let active_task_ids: std::collections::HashSet<String> =
        coordination::orchestrator::store::list_tasks(&state.db, None, None, None)
            .unwrap_or_default()
            .into_iter()
            .filter(|t| t.settled_as().is_none())
            .map(|t| t.id)
            .collect();
    state.vault.drops().sweep_orphan_drops(&active_task_ids);
    state.workers.spawn_supervisor(state.app.clone());
    let startup_state = state.clone();
    let shutdown_state = state.clone();
    let hub_updater = state.hub_updater.clone();
    let views = state.views.clone();
    let app = build_app(state, auth_token.clone());
    sync::start(&startup_state);

    let addr = SocketAddr::from((bind_ip, port));
    println!("roger-backend listening on http://{addr}");

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("Failed to bind TCP listener");
    let local_addr = listener.local_addr().expect("the listener has an address");
    views.set_address(local_addr);
    hub::setup::register_server(
        &startup_state.hub_identity.machine_id,
        bind_ip,
        local_addr.port(),
        auth_token,
        app.clone(),
    );
    if startup_state.is_in_app_hub() {
        hub::setup::start_in_app_listener(&startup_state).await;
    }
    // why: agents kept warm on a small hub hold memory for threads that run on its workers.
    let coordinates_only = startup_state.is_hub() && initial_settings.local_no_project_work;
    if !sandbox_mode::enabled() && !coordinates_only {
        providers::spawn_acp_prewarm(initial_settings);
    }
    spawn_media_snapshot_backfill(startup_state.db.clone());
    if hub_mode {
        let setup = hub::updater::Setup::this_hub(&startup_state.data_dir);
        hub::updater::spawn(startup_state.clone(), setup, update_watch);
    }
    let link_state = startup_state.clone();
    tokio::spawn(async move {
        http::projects::link_existing_github_projects(&link_state).await;
    });
    spawn_startup_recovery(startup_state, startup_recovery);
    axum::serve(listener, app)
        .with_graceful_shutdown(wait_for_shutdown(shutdown_state, exit_with_launcher))
        .await
        .expect("Server error");
    hub_updater.exit_if_restarting();
}
