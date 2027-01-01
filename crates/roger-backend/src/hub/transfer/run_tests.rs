use super::*;
use crate::build_app;
use crate::coordination::orchestrator::nodes::worker_token_secret_key;
use crate::coordination::orchestrator::store::{self, CreateOrchTaskParams, UpdateOrchTaskParams};
use crate::coordination::orchestrator::types::OrchTaskStatus;
use crate::db::Database;
use crate::hub::transfer::check_log;
use crate::hub::transfer::receive::tests::{fake_host, temp_base, FakeHost};
use crate::hub::transfer::receive::{router, Receiver};
use crate::runtime::agent_registry::AgentRegistry;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use std::net::SocketAddr;
use std::sync::atomic::AtomicUsize;
use std::sync::{Mutex, RwLock};

const WORKER_TOKEN: &str = "rgw_worker-token-for-tests";
const PROVIDER_KEY: &str = "sk-very-secret-provider-key";
const PROVIDER_KEY_NAME: &str = "mcp/demo/header/Authorization";
const MINI: &str = "node_mini";
const OTHER: &str = "node_other";

#[derive(Clone, Default)]
struct Sessions {
    open: Arc<AtomicUsize>,
    most: Arc<AtomicUsize>,
    ever: Arc<AtomicUsize>,
}

#[derive(Clone, Default)]
struct FakeWorker {
    down: Arc<AtomicBool>,
    sessions: Sessions,
    os: String,
    agents: Arc<Mutex<Option<Value>>>,
}

async fn gate(State(worker): State<FakeWorker>, request: Request, next: Next) -> Response {
    if worker.down.load(Ordering::SeqCst) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let expected = format!("Bearer {WORKER_TOKEN}");
    let given = request.headers().get("authorization");
    if given.and_then(|v| v.to_str().ok()) != Some(expected.as_str()) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(request).await
}

async fn probe(State(worker): State<FakeWorker>) -> Json<Value> {
    let os = if worker.os.is_empty() {
        "macos"
    } else {
        worker.os.as_str()
    };
    Json(json!({
        "ok": true,
        "node_id": "n",
        "worker_version": env!("CARGO_PKG_VERSION"),
        "protocol_version": crate::worker::protocol::WORKER_PROTOCOL_VERSION,
        "hostname": "mini",
        "os": os,
        "arch": "aarch64",
        "commit": crate::hub::build_commit(),
        "capabilities": { "agents": worker.agents.lock().unwrap().clone().unwrap_or_else(
            || json!([{ "id": "claude", "available": true, "logged_in": true }]),
        ) },
        "telemetry": {},
    }))
}

async fn session(State(worker): State<FakeWorker>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |mut socket| async move {
        let sessions = worker.sessions;
        let open = sessions.open.fetch_add(1, Ordering::SeqCst) + 1;
        sessions.most.fetch_max(open, Ordering::SeqCst);
        sessions.ever.fetch_add(1, Ordering::SeqCst);
        while let Some(Ok(_)) = socket.recv().await {}
        sessions.open.fetch_sub(1, Ordering::SeqCst);
    })
}

async fn serve_worker(worker: FakeWorker, receiver: Option<Arc<Receiver>>) -> String {
    let mut app = Router::new()
        .route("/worker/probe", get(probe))
        .route("/worker/session", get(session))
        .with_state(worker.clone());
    if let Some(receiver) = receiver {
        app = app.merge(router(receiver));
    }
    let app = app.layer(middleware::from_fn_with_state(worker, gate));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let service = app.into_make_service_with_connect_info::<SocketAddr>();
        let _ = axum::serve(listener, service).await;
    });
    url
}

struct World {
    base: PathBuf,
    host: Arc<FakeHost>,
    mini: FakeWorker,
    other: FakeWorker,
    state: ServerState,
    local_thread: String,
    worker_thread: String,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

fn thread(state: &ServerState, title: &str, node: Option<&str>) -> String {
    let id = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: title.to_string(),
            goal: title.to_string(),
            agent_id: "claude".to_string(),
            model: "opus-high".to_string(),
            ..Default::default()
        },
    )
    .unwrap()
    .id;
    let patch = UpdateOrchTaskParams {
        status: Some(OrchTaskStatus::Paused),
        node_id: node.map(|n| Some(n.to_string())),
        ..Default::default()
    };
    store::update_task(&state.db, &id, patch).unwrap();
    id
}

fn surroundings(faults: Option<Faults>) -> Surroundings {
    Surroundings {
        signed_in_agents: Some(vec!["claude".to_string()]),
        hub_installed_here: Some(false),
        sync_timeout: Duration::from_secs(30),
        undo_retry: Duration::from_millis(100),
        faults,
    }
}

async fn world(faults: Option<Faults>) -> World {
    let base = temp_base();
    let host = fake_host(&base.join("mini"));
    let receiver = Receiver::new(host.clone());
    receiver.follow_projects_root(Arc::new(RwLock::new(base.join("projects"))));
    receiver.set_ready_timeout(Duration::from_secs(20));
    let (mini, other) = (FakeWorker::default(), FakeWorker::default());
    let mini_url = serve_worker(mini.clone(), Some(receiver)).await;
    let other_url = serve_worker(other.clone(), None).await;

    let dir = base.join("macbook");
    fs::create_dir_all(&dir).unwrap();
    let db = Database::open(&dir).unwrap();
    let agents = AgentRegistry::open(&dir).unwrap();
    let mut state = ServerState::new_with_data_dir(db, agents, dir, 0);
    state.hub_identity.name = "MacBook".to_string();
    let setup = roger_backend_models::worker_types::HubSetupRecord {
        enabled: true,
        name: "MacBook".to_string(),
    };
    state.db.save_hub_setup(Some(&setup)).unwrap();
    *state.hub_setup.write().unwrap() = Some(setup);
    state.hub_transfer = Arc::new(TransferService::new(surroundings(faults)));
    drop(build_app(
        state.clone(),
        Arc::new("window-token".to_string()),
    ));

    for (id, name, url) in [(MINI, "Mac Mini", &mini_url), (OTHER, "Linux", &other_url)] {
        state
            .db
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO worker_nodes(id,name,tailscale_url,token_secret_key,auto_sync_configs,created_at,updated_at)
                     VALUES(?1,?2,?3,?4,0,'2026','2026')",
                    [id, name, url, &worker_token_secret_key(id)],
                )
                .map_err(|e| e.to_string())
            })
            .unwrap();
        state
            .mcp
            .secrets()
            .set(&worker_token_secret_key(id), WORKER_TOKEN)
            .unwrap();
    }
    state
        .mcp
        .secrets()
        .set(PROVIDER_KEY_NAME, PROVIDER_KEY)
        .unwrap();
    source::restore_settings(&state, true, false).unwrap();
    state
        .workers
        .ensure_connection(state.app.clone(), OTHER.to_string())
        .await;
    until("this Mac drives the worker", || {
        other.sessions.open.load(Ordering::SeqCst) == 1
    })
    .await;

    let local_thread = thread(&state, "Local work", None);
    let worker_thread = thread(&state, "Worker work", Some(OTHER));
    World {
        base,
        host,
        mini,
        other,
        state,
        local_thread,
        worker_thread,
    }
}

async fn until(what: &str, done: impl Fn() -> bool) {
    for _ in 0..3000 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("timed out waiting until {what}");
}

impl World {
    async fn run_until(&self, wanted: TransferState) -> TransferStatus {
        start(&self.state, MINI).unwrap();
        self.settled(wanted).await
    }

    async fn settled(&self, wanted: TransferState) -> TransferStatus {
        until(&format!("the transfer is {wanted:?}"), || {
            status(&self.state)
                .unwrap()
                .is_some_and(|s| s.state == wanted)
                && (wanted == TransferState::WaitingToUndo
                    || !self.state.hub_transfer.busy.load(Ordering::SeqCst))
        })
        .await;
        status(&self.state).unwrap().unwrap()
    }

    fn hub(&self) -> Option<ServerState> {
        self.host.running.lock().unwrap().clone()
    }

    fn home(state: &ServerState, id: &str) -> Option<String> {
        state
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT home_machine_id FROM orch_tasks WHERE id = ?1",
                    [id],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())
            })
            .unwrap()
    }

    fn enabled(state: &ServerState, id: &str) -> Option<bool> {
        state.db.get_worker_node(id).unwrap().map(|n| n.enabled)
    }

    fn autopilot_and_pause(state: &ServerState) -> (bool, bool) {
        let settings = state.db.get_settings().unwrap();
        (
            settings.ticket_manager_autopilot,
            settings.compute_queue_paused,
        )
    }

    async fn assert_old_setup(&self) {
        assert_eq!(Self::autopilot_and_pause(&self.state), (true, false));
        assert!(!self.state.db.get_settings().unwrap().local_no_project_work);
        assert_eq!(Self::enabled(&self.state, MINI), Some(true));
        assert_eq!(Self::enabled(&self.state, OTHER), Some(true));
        assert_eq!(Self::home(&self.state, &self.local_thread), None);
        assert_eq!(Self::home(&self.state, &self.worker_thread), None);
        assert!(!sync::is_connected(&self.state));
        assert!(connection(&self.state).unwrap().is_none());
        assert!(self.hub().is_none(), "the new hub is still running");
        let layout = crate::hub::transfer::host::HubHost::layout(self.host.as_ref());
        assert!(!layout.data_dir().exists());
        assert!(!layout.config_path().exists());
        assert_eq!(self.host.worker_removed.load(Ordering::SeqCst), 0);
        until("this Mac drives the worker again", || {
            self.other.sessions.open.load(Ordering::SeqCst) == 1
        })
        .await;
        assert_eq!(self.other.sessions.most.load(Ordering::SeqCst), 1);
    }
}

fn fault_at(step: TransferStepName, moment: Moment, fault: Fault) -> Option<Faults> {
    Some(Arc::new(move |s, m| {
        (s == step && m == moment).then_some(fault)
    }))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_transfer_moves_everything_to_the_mini() {
    let world = world(None).await;
    let done = world.run_until(TransferState::Done).await;
    assert_eq!(done.failure, None, "{done:?}");
    assert!(done
        .steps
        .iter()
        .all(|s| s.state == TransferStepState::Done));

    let hub = world.hub().expect("the new hub runs");
    let hub_machine = hub.sync.machine().to_string();
    assert_eq!(World::home(&hub, &world.worker_thread), None);
    assert_eq!(
        World::home(&hub, &world.local_thread).as_deref(),
        Some(world.state.sync.machine())
    );
    assert_eq!(
        World::home(&world.state, &world.worker_thread),
        Some(hub_machine)
    );
    assert_eq!(World::home(&world.state, &world.local_thread), None);

    assert!(hub.db.get_settings().unwrap().local_no_project_work);
    assert!(!world.state.db.get_settings().unwrap().local_no_project_work);
    assert_eq!(World::autopilot_and_pause(&hub), (true, false));
    assert_eq!(World::autopilot_and_pause(&world.state), (false, false));
    assert_eq!(World::enabled(&hub, OTHER), Some(true));
    assert_eq!(World::enabled(&hub, MINI), None);
    assert_eq!(World::enabled(&world.state, OTHER), Some(false));
    assert_eq!(World::enabled(&world.state, MINI), None);
    assert_eq!(
        hub.mcp.secrets().get(PROVIDER_KEY_NAME).unwrap().as_deref(),
        Some(PROVIDER_KEY)
    );
    until("the hub drives the worker", || {
        world.other.sessions.ever.load(Ordering::SeqCst) == 2
    })
    .await;
    assert_eq!(world.other.sessions.most.load(Ordering::SeqCst), 1);
    until("the Mini removes its worker", || {
        world.host.worker_removed.load(Ordering::SeqCst) == 1
    })
    .await;

    let config = connection(&world.state).unwrap().expect("a hub to save");
    assert!(backup_dir(&world.state, &done.id)
        .join("clankers.db")
        .is_file());
    let record = fs::read_to_string(record_path(&world.state)).unwrap();
    let shown = format!("{record}{done:?}");
    for secret in [PROVIDER_KEY, WORKER_TOKEN, config.token.as_str()] {
        assert!(!shown.contains(secret), "a key is in the record or status");
    }
    forget_connection(&world.state).unwrap();
    assert!(connection(&world.state).unwrap().is_none());
}

async fn a_failure_is_rolled_back(step: TransferStepName) {
    for moment in [Moment::Before, Moment::After] {
        let world = world(fault_at(step, moment, Fault::Fail)).await;
        let ended = world.run_until(TransferState::RolledBack).await;
        let failure = ended.failure.clone().expect("a named failure");
        assert_eq!(failure.step, step, "{ended:?}");
        assert_eq!(failure.what, "Stopped by a test.", "{ended:?}");
        world.assert_old_setup().await;
        assert!(world.mini.sessions.most.load(Ordering::SeqCst) <= 1);
    }
}

async fn a_crash_is_rolled_back_on_restart(step: TransferStepName) {
    let world = world(fault_at(step, Moment::After, Fault::Crash)).await;
    start(&world.state, MINI).unwrap();
    until("the run stops", || {
        !world.state.hub_transfer.busy.load(Ordering::SeqCst)
    })
    .await;
    recover(&world.state);
    let ended = world.settled(TransferState::RolledBack).await;
    assert_eq!(ended.failure.map(|f| f.step), Some(step));
    world.assert_old_setup().await;
}

macro_rules! each_step {
    ($($fails:ident, $crashes:ident, $step:ident;)*) => {$(
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        async fn $fails() {
            a_failure_is_rolled_back(TransferStepName::$step).await;
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        async fn $crashes() {
            a_crash_is_rolled_back_on_restart(TransferStepName::$step).await;
        }
    )*};
}

each_step! {
    failing_at_check, crashing_at_check, Check;
    failing_at_pause, crashing_at_pause, Pause;
    failing_at_backup, crashing_at_backup, Backup;
    failing_at_switch_off, crashing_at_switch_off, SwitchOff;
    failing_at_copy, crashing_at_copy, Copy;
    failing_at_start, crashing_at_start, Start;
    failing_at_connect, crashing_at_connect, Connect;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn workers_stay_off_until_an_unreachable_mini_confirms() {
    let cut: Arc<Mutex<Option<Arc<AtomicBool>>>> = Arc::default();
    let trigger = cut.clone();
    let world = world(Some(Arc::new(move |step, moment| {
        if step != TransferStepName::Connect || moment != Moment::Before {
            return None;
        }
        if let Some(down) = trigger.lock().unwrap().as_ref() {
            down.store(true, Ordering::SeqCst);
        }
        Some(Fault::Fail)
    })))
    .await;
    *cut.lock().unwrap() = Some(world.mini.down.clone());

    world.run_until(TransferState::WaitingToUndo).await;
    assert_eq!(World::enabled(&world.state, OTHER), Some(false));
    assert_eq!(World::autopilot_and_pause(&world.state), (false, true));
    assert!(start(&world.state, MINI).is_err());

    world.mini.down.store(false, Ordering::SeqCst);
    world.settled(TransferState::RolledBack).await;
    world.assert_old_setup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_check_changes_nothing_and_names_the_fix() {
    let world = world(None).await;
    thread(&world.state, "On the Mini", Some(MINI));
    let ended = world.run_until(TransferState::RolledBack).await;
    let failure = ended.failure.expect("a named failure");
    assert_eq!(failure.step, TransferStepName::Check);
    assert!(failure.what.contains("On the Mini"), "{failure:?}");
    assert!(!failure.fix.is_empty());
    assert!(ended.steps[1..]
        .iter()
        .all(|s| s.state == TransferStepState::Waiting));
    world.assert_old_setup().await;
}

#[derive(Clone, Copy)]
struct Size {
    free: u64,
    total_ram: u64,
    available_ram: u64,
}

const FOUR_GB_PI: Size = Size {
    free: 32_000_000_000,
    total_ram: 3_900_000_000,
    available_ram: 3_000_000_000,
};

struct PiHost {
    inner: Arc<FakeHost>,
    size: Size,
}

impl crate::hub::transfer::host::HubHost for PiHost {
    fn layout(&self) -> crate::hub::transfer::host::Layout {
        self.inner.layout()
    }

    fn facts(&self, _https_port: u16) -> Result<crate::hub::transfer::host::MachineFacts, String> {
        Ok(crate::hub::transfer::host::MachineFacts {
            name: "Raspberry Pi 5".to_string(),
            free_bytes: self.size.free,
            total_ram_bytes: self.size.total_ram,
            available_ram_bytes: self.size.available_ram,
            web_client: false,
            tailscale_name: Some("pi5.test.ts.net".to_string()),
            https_port_free: true,
            funnel_off: true,
            ..Default::default()
        })
    }

    fn bind_address(&self) -> Result<(std::net::IpAddr, u16), String> {
        self.inner.bind_address()
    }

    fn start_service(&self, config_path: &Path) -> Result<(), String> {
        self.inner.start_service(config_path)
    }

    fn stop_service(&self, config_path: &Path) -> Result<(), String> {
        self.inner.stop_service(config_path)
    }

    fn publish(&self, ip: std::net::IpAddr, port: u16, https_port: u16) -> Result<String, String> {
        self.inner.publish(ip, port, https_port)
    }

    fn unpublish(&self, https_port: u16) -> Result<(), String> {
        self.inner.unpublish(https_port)
    }

    fn remove_worker_service(&self) -> Result<(), String> {
        self.inner.remove_worker_service()
    }
}

async fn pi_world(size: Size) -> World {
    let base = temp_base();
    let host = fake_host(&base.join("pi5"));
    host.web_client.store(false, Ordering::SeqCst);
    let receiver = Receiver::new(Arc::new(PiHost {
        inner: host.clone(),
        size,
    }));
    receiver.follow_projects_root(Arc::new(RwLock::new(base.join("projects"))));
    receiver.set_ready_timeout(Duration::from_secs(20));
    let mini = FakeWorker {
        os: "linux".to_string(),
        ..Default::default()
    };
    let other = FakeWorker::default();
    let mini_url = serve_worker(mini.clone(), Some(receiver)).await;
    let other_url = serve_worker(other.clone(), None).await;

    let dir = base.join("macbook");
    fs::create_dir_all(&dir).unwrap();
    let db = Database::open(&dir).unwrap();
    let agents = AgentRegistry::open(&dir).unwrap();
    let mut state = ServerState::new_with_data_dir(db, agents, dir, 0);
    state.hub_identity.name = "MacBook".to_string();
    let setup = roger_backend_models::worker_types::HubSetupRecord {
        enabled: true,
        name: "MacBook".to_string(),
    };
    state.db.save_hub_setup(Some(&setup)).unwrap();
    *state.hub_setup.write().unwrap() = Some(setup);
    state.hub_transfer = Arc::new(TransferService::new(surroundings(None)));
    drop(build_app(
        state.clone(),
        Arc::new("window-token".to_string()),
    ));

    for (id, name, url) in [
        (MINI, "Raspberry Pi 5", &mini_url),
        (OTHER, "Linux", &other_url),
    ] {
        state
            .db
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO worker_nodes(id,name,tailscale_url,token_secret_key,auto_sync_configs,created_at,updated_at)
                     VALUES(?1,?2,?3,?4,0,'2026','2026')",
                    [id, name, url, &worker_token_secret_key(id)],
                )
                .map_err(|e| e.to_string())
            })
            .unwrap();
        state
            .mcp
            .secrets()
            .set(&worker_token_secret_key(id), WORKER_TOKEN)
            .unwrap();
    }
    state
        .mcp
        .secrets()
        .set(PROVIDER_KEY_NAME, PROVIDER_KEY)
        .unwrap();
    source::restore_settings(&state, true, false).unwrap();
    state
        .workers
        .ensure_connection(state.app.clone(), OTHER.to_string())
        .await;
    until("this Mac drives the worker", || {
        other.sessions.open.load(Ordering::SeqCst) == 1
    })
    .await;

    let local_thread = thread(&state, "Local work", None);
    let worker_thread = thread(&state, "Worker work", Some(OTHER));
    World {
        base,
        host,
        mini,
        other,
        state,
        local_thread,
        worker_thread,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_linux_pi_passes_the_check() {
    let world = pi_world(FOUR_GB_PI).await;
    let report = check(&world.state, MINI).await.unwrap();
    assert!(report.passed(), "{report:?}");

    let named = |name: &str| report.checks.iter().find(|c| c.name == name);
    assert!(named("Secret storage").is_some_and(|c| c.ok));
    assert!(named("Keychain").is_none());
    let phone = named("Phone app").expect("Phone app check");
    assert!(phone.ok);
    assert!(
        phone.detail.contains("Not built on this Linux machine"),
        "{phone:?}"
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("scripts/build-web.sh")),
        "{:?}",
        report.warnings
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unavailable_agent_is_reported_with_its_reason_and_fix() {
    let world = pi_world(FOUR_GB_PI).await;
    let cases = [
        ("not_installed", "claude is not installed", "Install claude on Raspberry Pi 5."),
        ("node_missing", "claude needs Node.js, which was not found", "Install Node.js on Raspberry Pi 5"),
        ("failed_to_run", "claude failed to run (exec format error)", "Run `claude --version` on Raspberry Pi 5"),
        ("signed_out", "claude is not signed in", "Run `claude auth login` on Raspberry Pi 5."),
        ("from_a_newer_worker", "claude is unavailable", "Check claude on Raspberry Pi 5."),
        ("", "claude is unavailable", "Update the worker on Raspberry Pi 5"),
    ];
    for (kind, reason, fix) in cases {
        let mut agent = json!({ "id": "claude", "available": false, "logged_in": false });
        if !kind.is_empty() {
            agent["problem"] = json!({ "kind": kind, "detail": "exec format error" });
        }
        *world.mini.agents.lock().unwrap() = Some(json!([agent]));
        let report = check(&world.state, MINI).await.unwrap();
        let found = report.checks.iter().find(|c| c.name == "Agents signed in");
        let found = found.expect("the check ran");
        assert!(!found.ok, "{kind}: {found:?}");
        assert!(found.detail.contains(reason), "{kind}: {found:?}");
        assert!(
            found.fix.as_deref().is_some_and(|f| f.starts_with(fix)),
            "{kind}: {found:?}"
        );
    }
}

async fn passes(size: Size, check_name: &str) -> bool {
    let world = pi_world(size).await;
    let report = check(&world.state, MINI).await.unwrap();
    let found = report.checks.iter().find(|c| c.name == check_name);
    found.expect("the check ran").ok
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_target_is_held_to_the_same_limits() {
    let least = Size {
        free: 32_000_000_000,
        total_ram: 3_700_000_000,
        available_ram: 1_000_000_000,
    };
    assert!(passes(least, "Disk space").await);
    assert!(passes(least, "Memory").await);
    let short_disk = Size {
        free: least.free - 1,
        ..least
    };
    assert!(!passes(short_disk, "Disk space").await);
    let short_total = Size {
        total_ram: least.total_ram - 1,
        ..least
    };
    assert!(!passes(short_total, "Memory").await);
    let short_available = Size {
        available_ram: least.available_ram - 1,
        ..least
    };
    assert!(!passes(short_available, "Memory").await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_large_data_folder_needs_twice_its_size_free() {
    let world = pi_world(FOUR_GB_PI).await;
    let media = world.state.data_dir.join("attachments");
    fs::create_dir_all(&media).unwrap();
    fs::File::create(media.join("large.bin"))
        .unwrap()
        .set_len(20_000_000_000)
        .unwrap();
    let report = check(&world.state, MINI).await.unwrap();
    let disk = report.checks.iter().find(|c| c.name == "Disk space");
    let disk = disk.expect("Disk space check");
    assert!(!disk.ok, "{disk:?}");
    assert!(
        disk.fix
            .as_deref()
            .is_some_and(|f| f.contains("at least 42 GB")),
        "{disk:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_shared_agent_is_enough_and_the_rest_are_warned_about() {
    for (here, passes) in [(vec!["claude", "agy"], true), (vec!["agy"], false)] {
        let mut world = world(None).await;
        world.state.hub_transfer = Arc::new(TransferService::new(Surroundings {
            signed_in_agents: Some(here.into_iter().map(str::to_string).collect()),
            ..surroundings(None)
        }));
        let report = check(&world.state, MINI).await.unwrap();
        let agents = report.checks.iter().find(|c| c.name == "Agents signed in");
        assert_eq!(agents.expect("agents check").ok, passes, "{report:?}");
        assert_eq!(
            report
                .warnings
                .iter()
                .any(|w| w.contains("On Mac Mini: agy is unavailable")),
            passes,
            "{report:?}"
        );
    }
}

const GONE: &str = "node_gone";

fn add_unanswering_worker(world: &World) -> String {
    world
        .state
        .db
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO worker_nodes(id,name,tailscale_url,token_secret_key,auto_sync_configs,created_at,updated_at)
                 VALUES(?1,'Laptop','http://127.0.0.1:9',?2,0,'2026','2026')",
                [GONE, &worker_token_secret_key(GONE)],
            )
            .map_err(|e| e.to_string())
        })
        .unwrap();
    world
        .state
        .mcp
        .secrets()
        .set(&worker_token_secret_key(GONE), WORKER_TOKEN)
        .unwrap();
    let id = thread(&world.state, "Waiting on the laptop", Some(GONE));
    let running = UpdateOrchTaskParams {
        status: Some(OrchTaskStatus::Running),
        ..Default::default()
    };
    store::update_task(&world.state.db, &id, running).unwrap();
    id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_switched_on_worker_that_does_not_answer_does_not_block_the_transfer() {
    let world = world(None).await;
    let waiting = add_unanswering_worker(&world);
    let done = world.run_until(TransferState::Done).await;
    assert_eq!(done.failure, None, "{done:?}");
    assert!(
        done.warnings
            .iter()
            .any(|w| w == "Laptop did not answer and will catch up when it is back."),
        "{:?}",
        done.warnings
    );
    let hub = world.hub().expect("the new hub runs");
    assert_eq!(World::enabled(&hub, GONE), Some(true));
    assert_eq!(World::enabled(&world.state, GONE), Some(false));
    assert_eq!(World::home(&hub, &waiting), None);
    let moved = store::get_task(&hub.db, &waiting).unwrap().unwrap();
    assert_eq!(moved.node_id.as_deref(), Some(GONE));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_rollback_switches_an_unanswering_worker_back_on() {
    let world = world(fault_at(
        TransferStepName::Connect,
        Moment::After,
        Fault::Fail,
    ))
    .await;
    let waiting = add_unanswering_worker(&world);
    world.run_until(TransferState::RolledBack).await;
    assert_eq!(World::enabled(&world.state, GONE), Some(true));
    assert_eq!(World::home(&world.state, &waiting), None);
    world.assert_old_setup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_check_is_saved_privately_without_keys_and_only_the_latest_are_kept() {
    let world = world(None).await;
    let path = world.state.data_dir.join(check_log::FILE);
    let title = format!("Uses {PROVIDER_KEY}");
    thread(&world.state, &title, Some(MINI));
    fs::write(&path, "{}\n".repeat(check_log::KEPT)).unwrap();
    world.run_until(TransferState::RolledBack).await;
    check(&world.state, MINI).await.unwrap();

    let log = fs::read_to_string(&path).unwrap();
    assert_eq!(log.lines().count(), check_log::KEPT);
    let saved: Vec<Value> = log
        .lines()
        .rev()
        .take(2)
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    for entry in &saved {
        assert_eq!(entry["target"], "Mac Mini");
        assert_eq!(entry["node_id"], MINI);
        assert!(entry["at"].is_string() && entry["warnings"].is_array());
        assert!(!entry["checks"].as_array().unwrap().is_empty());
    }
    assert!(log.contains("Uses [redacted]"), "{log}");
    for secret in [PROVIDER_KEY, WORKER_TOKEN] {
        assert!(!log.contains(secret));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_linux_pi_transfer_succeeds_without_web_client() {
    let world = pi_world(FOUR_GB_PI).await;
    let done = world.run_until(TransferState::Done).await;
    assert_eq!(done.failure, None, "{done:?}");
    assert!(done
        .steps
        .iter()
        .all(|s| s.state == TransferStepState::Done));
    assert!(
        done.warnings
            .iter()
            .all(|w| !w.contains("Pair your phones again")),
        "{:?}",
        done.warnings
    );
    assert!(world.hub().is_some(), "the new Pi hub runs");
    assert!(connection(&world.state).unwrap().is_some());
}
