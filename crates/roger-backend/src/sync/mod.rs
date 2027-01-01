mod arrivals;
mod away;
pub mod catalog;
pub mod clashes;
mod files;
mod hub_side;
mod link;
mod member;
mod requests;
mod start;
pub mod wire;
pub(crate) mod workers;

#[cfg(test)]
mod tests;

pub(crate) use hub_side::welcome;
pub(crate) use workers::{held_workers_for, refresh_hub_workers};
pub use away::{away_middleware, away_tool};

use crate::app::{ServerState, AuthContext};
use crate::coordination::orchestrator::blockers;
use crate::coordination::orchestrator::spawn::SpawnTaskOutcome;
use crate::events::ServerEvent;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use catalog::CATALOG;
use chrono::Utc;
use link::{Link, LinkError};
use roger_protocol::{JoinHubRequest, JoinSyncHubRequest, PhoneApp};
use roger_sync::{Applied, Journal};
use serde::Deserialize;
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use tokio::sync::Notify;
use tokio::task::JoinHandle;
use wire::{Asks, Caller, MachineSeen, ClientFiles, PhoneAppAsk, RepoUpdatedSignal, SyncState, SyncStatus};

const DEFAULT_FORWARD_TIMEOUT_MS: u64 = 15_000;

#[derive(Default)]
struct RepoUpdateLog {
    seq: u64,
    latest: BTreeMap<(String, String), RepoUpdatedSignal>,
}

pub struct SyncService {
    machine: String,
    journal: Mutex<Option<Arc<Journal>>>,
    link: Mutex<Option<Link>>,
    /// why: the loops of an old connection must end before a new one starts.
    loops: Mutex<Vec<JoinHandle<()>>>,
    status: Mutex<SyncStatus>,
    hub_id: Mutex<Option<String>>,
    asks: Mutex<Asks>,
    seen: Mutex<BTreeMap<String, MachineSeen>>,
    shared_files: Mutex<HashSet<String>>,
    repo_updates: Mutex<RepoUpdateLog>,
    repo_updates_seen: AtomicU64,
    repo_update_notify: Notify,
    /// why: kept so that a repeated ask gets the same thread.
    started: tokio::sync::Mutex<HashMap<String, SpawnTaskOutcome>>,
    routes: OnceLock<Router>,
    nudged: Notify,
    closing: AtomicBool,
    pub(self) exchanging: tokio::sync::Mutex<()>,
    pub(self) running_requests: tokio::sync::Mutex<()>,
    configuring: tokio::sync::Mutex<()>,
    pub(super) cached_workers: Mutex<workers::CachedHubWorkers>,
    forward_timeout_ms: AtomicU64,
}

fn hold<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SyncService {
    /// why: a Mac waiting for news would hold up the shutdown for as long as it waits.
    pub fn close(&self) {
        self.closing.store(true, Ordering::Relaxed);
    }

    fn is_closing(&self) -> bool {
        self.closing.load(Ordering::Relaxed)
    }

    pub fn new(machine: &str) -> Self {
        Self {
            machine: machine.to_string(),
            journal: Mutex::default(),
            link: Mutex::default(),
            loops: Mutex::default(),
            status: Mutex::default(),
            hub_id: Mutex::default(),
            asks: Mutex::default(),
            seen: Mutex::default(),
            shared_files: Mutex::default(),
            repo_updates: Mutex::default(),
            repo_updates_seen: AtomicU64::new(0),
            repo_update_notify: Notify::new(),
            started: tokio::sync::Mutex::default(),
            routes: OnceLock::new(),
            nudged: Notify::new(),
            closing: AtomicBool::new(false),
            exchanging: tokio::sync::Mutex::default(),
            running_requests: tokio::sync::Mutex::default(),
            configuring: tokio::sync::Mutex::default(),
            cached_workers: Mutex::default(),
            forward_timeout_ms: AtomicU64::new(DEFAULT_FORWARD_TIMEOUT_MS),
        }
    }

    pub(crate) fn forward_timeout(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.forward_timeout_ms.load(Ordering::Relaxed))
    }

    #[cfg(test)]
    pub(crate) fn set_forward_timeout(&self, timeout: std::time::Duration) {
        self.forward_timeout_ms
            .store(timeout.as_millis() as u64, Ordering::Relaxed);
    }

    pub fn machine(&self) -> &str {
        &self.machine
    }

    pub fn use_routes(&self, routes: Router) {
        let _ = self.routes.set(routes);
    }

    fn routes(&self) -> Result<Router, String> {
        self.routes
            .get()
            .cloned()
            .ok_or_else(|| "Roger is still starting.".to_string())
    }

    fn journal(&self) -> Result<Arc<Journal>, String> {
        hold(&self.journal)
            .clone()
            .ok_or_else(|| "Syncing is off.".to_string())
    }

    fn link(&self) -> Option<Link> {
        hold(&self.link).clone()
    }

    fn hub_id(&self) -> Option<String> {
        hold(&self.hub_id).clone()
    }

    pub fn nudge(&self) {
        self.nudged.notify_waiters();
    }

    pub fn has_active_peers(&self, is_hub: bool) -> bool {
        if is_hub {
            !hold(&self.seen).is_empty()
        } else {
            self.link().is_some()
        }
    }

    pub(crate) fn record_repo_updated(
        &self,
        project_id: &str,
        base_branch: &str,
        from_machine: &str,
    ) -> u64 {
        let seq = {
            let mut log = hold(&self.repo_updates);
            log.seq += 1;
            let seq = log.seq;
            log.latest.insert(
                (project_id.to_string(), base_branch.to_string()),
                RepoUpdatedSignal {
                    seq,
                    project_id: project_id.to_string(),
                    base_branch: base_branch.to_string(),
                    from_machine: from_machine.to_string(),
                },
            );
            seq
        };
        self.repo_update_notify.notify_waiters();
        seq
    }

    pub(super) fn repo_updates_since(
        &self,
        since: u64,
        for_machine: &str,
    ) -> (u64, Vec<RepoUpdatedSignal>) {
        let log = hold(&self.repo_updates);
        let effective_since = if since > log.seq { 0 } else { since };
        let mut updates: Vec<RepoUpdatedSignal> = log
            .latest
            .values()
            .filter(|s| s.seq > effective_since && s.from_machine != for_machine)
            .cloned()
            .collect();
        updates.sort_by_key(|s| s.seq);
        (log.seq, updates)
    }

    pub(super) fn repo_updates_seen(&self) -> u64 {
        self.repo_updates_seen.load(Ordering::SeqCst)
    }

    pub(super) fn set_repo_updates_seen(&self, seq: u64) {
        self.repo_updates_seen.store(seq, Ordering::SeqCst);
    }

    pub async fn notify_repo_updated(&self, state: &ServerState, project_id: &str, base_branch: &str) {
        if state.hub_identity.hub {
            self.record_repo_updated(project_id, base_branch, self.machine());
            return;
        }
        let Some(link) = self.link() else {
            return;
        };
        let Ok(journal) = self.journal() else {
            return;
        };
        let Ok(caller) = caller(state, &journal) else {
            return;
        };
        if let Err(err) = link
            .notify_repo_updated(caller, project_id.to_string(), base_branch.to_string())
            .await
        {
            eprintln!(
                "[sync] could not notify hub of repo update for {project_id}: {}",
                err.text()
            );
        }
    }

    fn file_is_shared(&self, name: &str) -> bool {
        hold(&self.shared_files).contains(name)
    }

    /// why: another hub, or one restored from a backup, may not have them.
    fn forget_shared_files(&self) {
        hold(&self.shared_files).clear();
    }

    fn mark_file_shared(&self, name: String) {
        hold(&self.shared_files).insert(name);
    }

    fn set_state(&self, state: SyncState, detail: Option<String>) {
        let mut status = hold(&self.status);
        status.state = state;
        status.detail = detail;
        if state == SyncState::UpToDate {
            status.last_synced_at = Some(Utc::now().to_rfc3339());
        }
    }

    fn failed(&self, error: &LinkError) {
        let state = match error {
            LinkError::Unreachable(_) => SyncState::Unreachable,
            LinkError::Refused(_) => SyncState::Refused,
            LinkError::NeedsUpdate(_) => SyncState::NeedsUpdate,
        };
        self.set_state(state, Some(error.text().to_string()));
    }

    fn is_reachable(&self) -> bool {
        matches!(
            hold(&self.status).state,
            SyncState::UpToDate | SyncState::Syncing
        )
    }
}

pub(crate) fn install(db: &crate::db::Database, machine: &str) -> Result<Journal, String> {
    db.with_conn(|conn| {
        catalog::init_tables(conn)?;
        Journal::install(conn, CATALOG, machine).map_err(|e| e.to_string())
    })
}

/// why: nothing in the database watches for changes until syncing is first turned on.
fn turn_on(state: &ServerState) -> Result<Arc<Journal>, String> {
    if let Ok(journal) = state.sync.journal() {
        return Ok(journal);
    }
    let journal = install(&state.db, state.sync.machine())?;
    state.db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sync_machines(id,name) VALUES(?1,?2)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name WHERE name<>excluded.name",
            [state.sync.machine(), &state.hub_identity.name],
        )
        .map_err(|e| format!("save this machine's name: {e}"))
    })?;
    let journal = Arc::new(journal);
    *hold(&state.sync.journal) = Some(journal.clone());
    Ok(journal)
}

fn was_on(state: &ServerState) -> Result<bool, String> {
    state.db.with_conn(|conn| {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='sync_state')",
            [],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())
    })
}

/// why: once installed the journal's triggers record every change, connected or not.
pub(crate) fn installed_journal(state: &ServerState) -> Result<Option<Arc<Journal>>, String> {
    if !was_on(state)? {
        return Ok(None);
    }
    turn_on(state).map(Some)
}

/// why: called before anything else runs; a hub always syncs, and a member keeps noting changes until it reconnects.
pub fn resume(state: &ServerState) -> Result<(), String> {
    if !state.hub_identity.hub && !was_on(state)? {
        return Ok(());
    }
    let journal = turn_on(state)?;
    // why: versions that differ stop the first sync, and the hub must still be known without it.
    let known = state
        .db
        .with_conn(|conn| journal.hub(conn).map_err(|e| e.to_string()))?;
    *hold(&state.sync.hub_id) = known;
    Ok(())
}

/// why: waiting changes go through the routes, so this has to come after those are ready.
pub fn start(state: &ServerState) {
    if state.sync.journal().is_err() {
        return;
    }
    let started = state.clone();
    tokio::spawn(async move {
        if let Err(e) = requests::recover_interrupted(&started).await {
            eprintln!("[sync] could not check interrupted changes: {e}");
        }
        if let Err(e) = requests::run_waiting(&started).await {
            eprintln!("[sync] could not run waiting changes: {e}");
        }
        loop {
            if let Err(e) = tidy(&started) {
                eprintln!("[sync] could not tidy old records: {e}");
            }
            tokio::time::sleep(std::time::Duration::from_secs(6 * 60 * 60)).await;
        }
    });
}

fn days_ago(days: i64) -> String {
    (Utc::now() - chrono::Duration::days(days))
        .format("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

fn tidy(state: &ServerState) -> Result<(), String> {
    let before = days_ago(30);
    let journal = state.sync.journal()?;
    state.db.with_conn(|conn| {
        requests::prune(conn, &days_ago(requests::RESULTS_KEPT_DAYS))?;
        journal
            .forget_deleted_before(conn, &before)
            .map(|_| ())
            .map_err(|e| e.to_string())
    })
}

fn caller(state: &ServerState, journal: &Journal) -> Result<Caller, String> {
    Ok(Caller {
        machine: journal.machine().to_string(),
        name: state.hub_identity.name.clone(),
        schema: state
            .db
            .with_conn(|conn| CATALOG.fingerprint(conn).map_err(|e| e.to_string()))?,
    })
}

async fn arrived(state: &ServerState, applied: &Applied) -> Result<(), String> {
    for gone in &applied.kept {
        clashes::removed(state, &gone.id)?;
    }
    let cleared = state
        .db
        .with_conn(|conn| requests::clear_answered(&state.sync, conn))?;
    arrivals::announce(state, applied)?;
    for task in cleared {
        arrivals::announce_subject(state, catalog::Subject::Task, &task)?;
    }
    if applied.changes.iter().any(|c| c.table == "orch_tasks") {
        // why: a thread here may be on hold until one on another Mac has ended.
        blockers::sweep(state, false).await;
    }
    requests::run_waiting(state).await
}

/// why: the window lists these beside its own, and answers go back to the Mac where the agent waits.
fn take_asks(state: &ServerState, asks: Asks) {
    let before = std::mem::replace(&mut *hold(&state.sync.asks), asks.clone());
    for ask in &asks.permissions {
        if !before.permissions.iter().any(|b| b.id == ask.id) {
            state
                .events
                .publish(ServerEvent::PermissionRequested(ask.clone()));
        }
    }
    for old in before.permissions {
        if !asks.permissions.iter().any(|a| a.id == old.id) {
            state.events.publish(ServerEvent::PermissionResolved {
                id: old.id,
                chat_id: old.chat_id,
                outcome: "answered".to_string(),
                option_id: None,
            });
        }
    }
    for ask in &asks.approvals {
        if !before.approvals.iter().any(|b| b.id == ask.id) {
            state
                .events
                .publish(ServerEvent::ApprovalRequested(ask.clone()));
        }
    }
    for mut old in before.approvals {
        if !asks.approvals.iter().any(|a| a.id == old.id) {
            old.status = "approved".to_string();
            state.events.publish(ServerEvent::ApprovalResolved(old));
        }
    }
}

pub fn status(state: &ServerState) -> Result<SyncStatus, String> {
    let mut status = hold(&state.sync.status).clone();
    let Ok(journal) = state.sync.journal() else {
        return Ok(status);
    };
    let (waiting, clashes) = state.db.with_conn(|conn| {
        Ok((
            journal.waiting(conn).map_err(|e| e.to_string())?,
            clashes::open_clashes(conn)?,
        ))
    })?;
    status.clashes = clashes;
    status.waiting = if state.hub_identity.hub { 0 } else { waiting };
    status.machines = hold(&state.sync.seen).values().cloned().collect();
    if state.hub_identity.hub {
        status.on = true;
        status.state = SyncState::UpToDate;
        status.hub_name = Some(state.hub_identity.name.clone());
    } else if status.state == SyncState::UpToDate && waiting > 0 {
        status.state = SyncState::Syncing;
    }
    Ok(status)
}

pub fn router() -> Router<ServerState> {
    Router::new()
        .route("/api/sync/status", get(get_status))
        .route("/api/sync/hub", put(connect).delete(disconnect))
        .route("/api/sync/hub/join", post(join_hub))
        .merge(hub_side::router())
}

fn refuse(status: StatusCode, error: impl Into<String>) -> Response {
    (status, Json(json!({ "error": error.into() }))).into_response()
}

fn only_the_window(auth: &AuthContext) -> Result<(), Response> {
    match auth {
        AuthContext::UiClient => Ok(()),
        AuthContext::AgentSession(_) | AuthContext::Device(_) => Err(refuse(
            StatusCode::FORBIDDEN,
            "Agents can't change how Roger syncs.",
        )),
    }
}

async fn get_status(State(state): State<ServerState>) -> Response {
    match status(&state) {
        Ok(status) => Json(status).into_response(),
        Err(e) => refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct ConnectBody {
    address: String,
    token: String,
}

async fn connect(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
    Json(body): Json<ConnectBody>,
) -> Response {
    if let Err(refused) = only_the_window(&auth) {
        return refused;
    }
    if state.hub_identity.hub {
        return refuse(StatusCode::CONFLICT, "This Roger is the hub.");
    }
    let link = match Link::new(&body.address, &body.token) {
        Ok(link) => link,
        Err(e) => return refuse(StatusCode::BAD_REQUEST, e),
    };
    if let Err(e) = follow(&state, link).await {
        return refuse(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    get_status(State(state)).await
}

async fn join_hub(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
    Json(body): Json<JoinSyncHubRequest>,
) -> Response {
    if let Err(refused) = only_the_window(&auth) {
        return refused;
    }
    if state.hub_identity.hub {
        return refuse(StatusCode::CONFLICT, "This Roger is the hub.");
    }
    let ask = JoinHubRequest {
        code: body.code,
        device_name: state.hub_identity.name.clone(),
        machine_id: state.sync.machine().to_string(),
    };
    let joined = match link::join(&body.address, &ask).await {
        Ok(joined) => joined,
        Err(e) => {
            let status = match e {
                link::JoinError::Address(_) => StatusCode::BAD_REQUEST,
                link::JoinError::Unreachable => StatusCode::SERVICE_UNAVAILABLE,
                link::JoinError::CodeRefused | link::JoinError::Other(_) => StatusCode::BAD_GATEWAY,
            };
            return refuse(status, e.text());
        }
    };
    let link = match Link::new(&body.address, &joined.token) {
        Ok(link) => link,
        Err(e) => return refuse(StatusCode::BAD_REQUEST, e),
    };
    if let Err(e) = follow(&state, link).await {
        return refuse(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    match status(&state) {
        Ok(status) => Json(json!({ "token": joined.token, "status": status })).into_response(),
        Err(e) => refuse(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn follow(state: &ServerState, link: Link) -> Result<(), String> {
    turn_on(state)?;
    let _configuring = state.sync.configuring.lock().await;
    if state.sync.link().is_some_and(|old| old.is_same(&link)) {
        state.sync.nudge();
        return Ok(());
    }
    stop_loops(&state.sync).await;
    state.sync.forget_shared_files();
    let had_a_hub = hold(&state.sync.link).replace(link.clone()).is_some();
    if had_a_hub {
        *hold(&state.sync.hub_id) = None;
    }
    state.sync.set_repo_updates_seen(0);
    hold(&state.sync.seen).clear();
    *hold(&state.sync.cached_workers) = workers::CachedHubWorkers::default();
    take_asks(state, Asks::default());
    *hold(&state.sync.status) = SyncStatus {
        on: true,
        state: SyncState::Connecting,
        ..SyncStatus::default()
    };
    *hold(&state.sync.loops) = member::start(state, link);
    if !had_a_hub {
        if let Ok(info) = state.hub_info() {
            state.events.publish(ServerEvent::HubInfoUpdated(info));
        }
    }
    Ok(())
}

pub(crate) async fn connect_to(state: &ServerState, address: &str, token: &str) -> Result<(), String> {
    follow(state, Link::new(address, token)?).await
}

pub(crate) fn is_connected(state: &ServerState) -> bool {
    state.sync.link().is_some()
}

impl SyncService {
    pub(crate) async fn forward_to_hub(
        &self,
        state: &ServerState,
        method: reqwest::Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Response {
        forward_to_hub(state, method, path, body).await
    }
}

pub(crate) async fn forward_to_hub(
    state: &ServerState,
    method: reqwest::Method,
    path: &str,
    body: Option<serde_json::Value>,
) -> Response {
    forward_to_hub_with_timeout(
        state,
        method,
        path,
        body,
        Some(state.sync.forward_timeout()),
    )
    .await
}

pub(crate) async fn forward_to_hub_with_timeout(
    state: &ServerState,
    method: reqwest::Method,
    path: &str,
    body: Option<serde_json::Value>,
    timeout: Option<std::time::Duration>,
) -> Response {
    let Some(link) = state.sync.link() else {
        return refuse(StatusCode::CONFLICT, "Connect this Mac to a hub first.");
    };
    let mut request = link.request(method, path);
    if let Some(timeout) = timeout {
        request = request.timeout(timeout);
    }
    if let Some(body) = body {
        request = request.json(&body);
    }
    let sent = request.send().await;
    let Ok(response) = sent else {
        return refuse(StatusCode::SERVICE_UNAVAILABLE, "The hub can't be reached.");
    };
    let status = response.status().as_u16();
    if matches!(status, 401 | 403) {
        return refuse(StatusCode::BAD_GATEWAY, "The hub did not accept the token.");
    }
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
    if status == StatusCode::NO_CONTENT {
        return status.into_response();
    }
    let body = response.json::<serde_json::Value>().await.unwrap_or_default();
    (status, Json(body)).into_response()
}

impl SyncService {
    pub(crate) async fn ask_for_phone_app(
        &self,
        state: &ServerState,
        files: ClientFiles,
    ) -> Result<PhoneApp, String> {
        let (Some(link), Ok(journal)) = (self.link(), self.journal()) else {
            return Err(
                "The phone app needs a hub. Connect this Mac to one in Settings, Workers, Hub."
                    .to_string(),
            );
        };
        let caller = caller(state, &journal)?;
        link.phone_app(&PhoneAppAsk { caller, files })
            .await
            .map_err(|e| format!("The hub did not serve the phone app: {}", e.text()))
    }

    /// why: only a Mac that syncs with a hub has one to name; the hub itself has none.
    pub(crate) fn hub_name(&self) -> Option<String> {
        self.link()?;
        hold(&self.status).hub_name.clone()
    }
}

pub(crate) async fn leave_hub(state: &ServerState) {
    let _configuring = state.sync.configuring.lock().await;
    stop_loops(&state.sync).await;
    let had_a_hub = hold(&state.sync.link).take().is_some();
    *hold(&state.sync.hub_id) = None;
    state.sync.set_repo_updates_seen(0);
    hold(&state.sync.seen).clear();
    *hold(&state.sync.cached_workers) = workers::CachedHubWorkers::default();
    *hold(&state.sync.status) = SyncStatus::default();
    take_asks(state, Asks::default());
    if had_a_hub {
        if let Ok(info) = state.hub_info() {
            state.events.publish(ServerEvent::HubInfoUpdated(info));
        }
    }
}

async fn stop_loops(sync: &SyncService) {
    let loops = std::mem::take(&mut *hold(&sync.loops));
    let _between_steps = sync.exchanging.lock().await;
    for handle in loops {
        handle.abort();
    }
}

async fn disconnect(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
) -> Response {
    if let Err(refused) = only_the_window(&auth) {
        return refused;
    }
    if !state.hub_identity.hub {
        leave_hub(&state).await;
    }
    get_status(State(state)).await
}
