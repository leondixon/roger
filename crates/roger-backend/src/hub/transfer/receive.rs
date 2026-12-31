use super::host::{port_is_open, HubHost, Layout, SystemHost};
use super::wire::{
    BackupReply, CheckAsk, CheckReply, ChunkQuery, StartAsk, StartReply, CHUNK_BYTES,
    DATABASE_FILE, SHA256_HEADER,
};
use super::HUB_HTTPS_PORT;
use crate::hub::cli::{load_config, HubConfigFile};
use crate::hub::{default_machine_name, MACHINE_ID_FILE};
use crate::mcp::secrets::{write_private, SecretStore};
use crate::worker::cli::generate_secret_token;
use crate::worker::protocol::is_tailscale_ip;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path as UrlPath, Query, State};
use axum::http::{Extensions, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{post, put};
use axum::{Json, Router};
use roger_workspace::checkout::{
    ensure_checkout, expand_projects_root, CheckoutRequest, CheckoutState,
    DEFAULT_WORKER_PROJECTS_ROOT,
};
use roger_workspace::github::github_owner;
use rusqlite::{backup::Backup, Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, OwnedMutexGuard};

const DEFAULT_READY_TIMEOUT: Duration = Duration::from_secs(60);
const READY_POLL: Duration = Duration::from_millis(200);
const COMMIT_REPLY_GRACE: Duration = Duration::from_millis(500);
const LS_REMOTE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_KEYS_BYTES: usize = 16 * 1024 * 1024;
const SECRETS_FILE: &str = "mcp_secrets.json";
/// why: rebuildable or per-run folders that would make the backup huge.
const SKIPPED_IN_BACKUP: &[&str] = &[
    "worktrees",
    "target",
    "node_modules",
    "research-scratch",
    "sessions",
    "tmp",
    "playwright",
    "roger-src",
];
const GIT_TOKEN_ENV: &str = "ROGER_GIT_TOKEN";
/// why: git reads the token from the environment, so it is never an argument of any process.
const GIT_TOKEN_HELPER: &str = "!f() { test \"$1\" = get && printf 'username=x-access-token\\npassword=%s\\n' \"$ROGER_GIT_TOKEN\"; }; f";

pub struct Receiver {
    host: Arc<dyn HubHost>,
    projects_root: OnceLock<Arc<RwLock<PathBuf>>>,
    ready_timeout_ms: AtomicU64,
    transfer: Arc<Mutex<Transfer>>,
}

/// why: the keys live only here until the hub starts, never on disk in plain text.
#[derive(Default)]
struct Transfer {
    keys: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Phase {
    #[default]
    Receiving,
    Starting,
    Started,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Replaced {
    data: bool,
    config: bool,
    token: bool,
}

/// why: survives a worker restart so `stop` can still undo; holds no secrets.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Record {
    id: String,
    phase: Phase,
    replaced: Option<Replaced>,
    clones: Vec<PathBuf>,
    service: bool,
    published: bool,
}

#[derive(Debug)]
struct Fail(StatusCode, String);

impl Fail {
    fn bad(message: impl Into<String>) -> Self {
        Self(StatusCode::BAD_REQUEST, message.into())
    }

    fn conflict(message: impl Into<String>) -> Self {
        Self(StatusCode::CONFLICT, message.into())
    }
}

impl From<String> for Fail {
    fn from(message: String) -> Self {
        Self(StatusCode::INTERNAL_SERVER_ERROR, message)
    }
}

impl IntoResponse for Fail {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

impl Receiver {
    pub fn new(host: Arc<dyn HubHost>) -> Arc<Self> {
        Arc::new(Self {
            host,
            projects_root: OnceLock::new(),
            ready_timeout_ms: AtomicU64::new(DEFAULT_READY_TIMEOUT.as_millis() as u64),
            transfer: Arc::default(),
        })
    }

    pub fn system() -> Arc<Self> {
        Self::new(Arc::new(SystemHost))
    }

    pub fn host(&self) -> &Arc<dyn HubHost> {
        &self.host
    }

    /// why: the worker's projects folder can be changed while it runs.
    pub fn follow_projects_root(&self, root: Arc<RwLock<PathBuf>>) {
        let _ = self.projects_root.set(root);
    }

    #[cfg(test)]
    pub fn set_ready_timeout(&self, timeout: Duration) {
        self.ready_timeout_ms
            .store(timeout.as_millis() as u64, Ordering::Relaxed);
    }

    fn projects_root(&self) -> Result<PathBuf, String> {
        match self.projects_root.get() {
            Some(root) => root
                .read()
                .map(|r| r.clone())
                .map_err(|_| "Projects folder lock poisoned".to_string()),
            None => expand_projects_root(DEFAULT_WORKER_PROJECTS_ROOT),
        }
    }
}

pub fn worker_routes(projects_root: Arc<RwLock<PathBuf>>) -> Router {
    let receiver = Receiver::system();
    receiver.follow_projects_root(projects_root);
    router(receiver)
}

/// why: carries no auth of its own; the caller puts it behind the worker token.
pub fn router(receiver: Arc<Receiver>) -> Router {
    Router::new()
        .route("/worker/hub/check", post(check_handler))
        .route(
            "/worker/hub/{id}/files/{*path}",
            put(file_handler).layer(DefaultBodyLimit::max(CHUNK_BYTES + 1024)),
        )
        .route(
            "/worker/hub/{id}/keys",
            put(keys_handler).layer(DefaultBodyLimit::max(MAX_KEYS_BYTES)),
        )
        .route("/worker/hub/{id}/backup", post(backup_handler))
        .route("/worker/hub/{id}/start", post(start_handler))
        .route("/worker/hub/{id}/stop", post(stop_handler))
        .route("/worker/hub/{id}/commit", post(commit_handler))
        .with_state(receiver)
}

/// why: a caller that hangs up must not leave a step half done, so the work runs in its own task.
async fn exclusive<T, F, Fut>(receiver: Arc<Receiver>, work: F) -> Result<T, Fail>
where
    T: Send + 'static,
    F: FnOnce(Arc<Receiver>, OwnedMutexGuard<Transfer>) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = Result<T, Fail>> + Send + 'static,
{
    tokio::spawn(async move {
        let guard = receiver.transfer.clone().lock_owned().await;
        work(receiver, guard).await
    })
    .await
    .map_err(|e| Fail::from(format!("The transfer step crashed: {e}")))?
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| format!("Background step crashed: {e}"))?
}

fn check_id(id: &str) -> Result<(), Fail> {
    let valid = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    valid
        .then_some(())
        .ok_or_else(|| Fail::bad("Invalid transfer id"))
}

fn safe_relative(path: &str) -> Result<PathBuf, Fail> {
    let unsafe_segment =
        |s: &str| s.is_empty() || s == "." || s == ".." || s.contains(['\\', '\0']);
    if path.split('/').any(unsafe_segment) {
        return Err(Fail::bad("Invalid file path"));
    }
    Ok(path.split('/').collect())
}

fn private_dir(path: &Path) -> Result<(), String> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|e| format!("create {}: {e}", path.display()))
}

fn record_path(layout: &Layout) -> PathBuf {
    layout.root.join("transfer.json")
}

fn replaced_dir(layout: &Layout, id: &str) -> PathBuf {
    layout.root.join("replaced").join(id)
}

fn load_record(layout: &Layout) -> Result<Option<Record>, String> {
    let path = record_path(layout);
    match fs::read(&path) {
        Ok(raw) => serde_json::from_slice(&raw)
            .map(Some)
            .map_err(|e| format!("parse {}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("read {}: {e}", path.display())),
    }
}

fn save_record(layout: &Layout, record: &Record) -> Result<(), String> {
    private_dir(&layout.root)?;
    let json = serde_json::to_vec(record).map_err(|e| e.to_string())?;
    write_private(&record_path(layout), &json)
}

fn other_transfer(active: &Record) -> Fail {
    Fail::conflict(format!(
        "Another transfer ({}) is active; stop it first",
        active.id
    ))
}

fn claim(layout: &Layout, id: &str) -> Result<Record, Fail> {
    match load_record(layout)? {
        Some(record) if record.id == id => Ok(record),
        Some(active) => Err(other_transfer(&active)),
        None => {
            let record = Record {
                id: id.to_string(),
                ..Record::default()
            };
            save_record(layout, &record)?;
            Ok(record)
        }
    }
}

fn claim_receiving(layout: &Layout, id: &str) -> Result<Record, Fail> {
    let record = claim(layout, id)?;
    match record.phase {
        Phase::Receiving => Ok(record),
        Phase::Starting => Err(Fail::conflict(
            "Starting was interrupted; stop this transfer",
        )),
        Phase::Started => Err(Fail::conflict("The hub has already started")),
    }
}

async fn check_handler(
    State(receiver): State<Arc<Receiver>>,
    body: Bytes,
) -> Result<Json<CheckReply>, Fail> {
    let ask: CheckAsk =
        serde_json::from_slice(&body).map_err(|_| Fail::bad("Invalid check request"))?;
    let host = receiver.host().clone();
    let https_port = ask.https_port;
    let (facts, secret_store_ok) = blocking(move || {
        let facts = host.facts(https_port)?;
        let secret_store_ok = probe_secret_store(host.as_ref()).is_ok();
        Ok((facts, secret_store_ok))
    })
    .await?;
    let tokens: BTreeMap<String, String> = ask
        .github_tokens
        .iter()
        .map(|(owner, token)| {
            let owner = owner.strip_prefix("github/").unwrap_or(owner);
            (
                format!("github/{}", owner.to_ascii_lowercase()),
                token.clone(),
            )
        })
        .collect();
    let mut unreadable_repos = Vec::new();
    for repo in &ask.repos {
        let url = clone_url(&repo.github_repo, &repo.remote_url);
        let token = token_for(&tokens, &repo.github_repo, &url);
        if !can_read(&url, token).await && !unreadable_repos.contains(&repo.github_repo) {
            unreadable_repos.push(repo.github_repo.clone());
        }
    }
    Ok(Json(CheckReply {
        machine_name: facts.name,
        free_bytes: facts.free_bytes,
        total_ram_bytes: facts.total_ram_bytes,
        available_ram_bytes: facts.available_ram_bytes,
        web_client: facts.web_client,
        tailscale_name: facts.tailscale_name,
        https_port_free: facts.https_port_free,
        funnel_off: facts.funnel_off,
        secret_store_ok,
        hub_service_installed: facts.hub_service_installed,
        unreadable_repos,
        warnings: facts.warnings,
    }))
}

fn probe_secret_store(host: &dyn HubHost) -> Result<(), String> {
    let root = host.layout().root;
    let root_existed = root.exists();
    let probe = root.join(format!("secret-check-{}", uuid::Uuid::new_v4().simple()));
    private_dir(&probe)?;
    let written = SecretStore::open(&probe).set("check", "ok");
    let read = written.and_then(|()| SecretStore::open(&probe).get("check"));
    let forgotten = SecretStore::open(&probe).forget_folder_key();
    let removed = fs::remove_dir_all(&probe).map_err(|e| e.to_string());
    if !root_existed {
        let _ = fs::remove_dir(&root);
    }
    forgotten.and(removed)?;
    (read?.as_deref() == Some("ok"))
        .then_some(())
        .ok_or_else(|| "The key store did not return what was written".to_string())
}

fn clone_url(github_repo: &str, remote_url: &str) -> String {
    match remote_url.trim() {
        "" => format!("https://github.com/{github_repo}.git"),
        url => url.to_string(),
    }
}

/// why: the helper answers any host, so the token is only offered to GitHub over HTTPS.
fn token_for<'a>(
    keys: &'a BTreeMap<String, String>,
    github_repo: &str,
    url: &str,
) -> Option<&'a str> {
    if !url.starts_with("https://github.com/") {
        return None;
    }
    let owner = github_owner(github_repo)?.to_ascii_lowercase();
    keys.get(&format!("github/{owner}")).map(|t| t.trim())
}

async fn can_read(url: &str, token: Option<&str>) -> bool {
    let mut git = tokio::process::Command::new("git");
    git.args(["ls-remote", "--", url, "HEAD"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .env(
            "GIT_SSH_COMMAND",
            "ssh -o BatchMode=yes -o StrictHostKeyChecking=yes",
        )
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    if let Some(token) = token {
        git.env(GIT_TOKEN_ENV, token)
            .env("GIT_CONFIG_COUNT", "2")
            .env("GIT_CONFIG_KEY_0", "credential.helper")
            .env("GIT_CONFIG_VALUE_0", "")
            .env("GIT_CONFIG_KEY_1", "credential.helper")
            .env("GIT_CONFIG_VALUE_1", GIT_TOKEN_HELPER);
    }
    matches!(
        tokio::time::timeout(LS_REMOTE_TIMEOUT, git.status()).await,
        Ok(Ok(status)) if status.success()
    )
}

async fn file_handler(
    State(receiver): State<Arc<Receiver>>,
    UrlPath((id, path)): UrlPath<(String, String)>,
    Query(query): Query<ChunkQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<StatusCode, Fail> {
    check_id(&id)?;
    let relative = safe_relative(&path)?;
    let expected = headers
        .get(SHA256_HEADER)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| Fail::bad("Missing chunk checksum"))?;
    if !expected.eq_ignore_ascii_case(&sha256_hex(&body)) {
        return Err(Fail::bad("Chunk checksum does not match"));
    }
    exclusive(receiver, move |receiver, _guard| async move {
        let layout = receiver.host().layout();
        claim_receiving(&layout, &id)?;
        append_chunk(
            &layout.incoming_dir(&id).join(relative),
            query.offset,
            &body,
        )?;
        Ok(StatusCode::OK)
    })
    .await
}

fn sha256_hex(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes)
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn append_chunk(target: &Path, offset: u64, bytes: &[u8]) -> Result<(), Fail> {
    let length = fs::metadata(target).map(|m| m.len()).unwrap_or(0);
    if offset != 0 && offset != length {
        return Err(Fail::conflict(format!(
            "Offset {offset} does not match the {length} bytes already received"
        )));
    }
    if let Some(parent) = target.parent() {
        private_dir(parent)?;
    }
    let mut options = fs::OpenOptions::new();
    options.create(true).mode(0o600);
    if offset == 0 {
        options.write(true).truncate(true);
    } else {
        options.append(true);
    }
    options
        .open(target)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|e| Fail::from(format!("write {}: {e}", target.display())))
}

fn is_private_peer(ip: IpAddr) -> bool {
    let ip = ip.to_canonical();
    ip.is_loopback() || is_tailscale_ip(ip)
}

async fn keys_handler(
    State(receiver): State<Arc<Receiver>>,
    UrlPath(id): UrlPath<String>,
    extensions: Extensions,
    body: Bytes,
) -> Result<StatusCode, Fail> {
    check_id(&id)?;
    let private = extensions
        .get::<ConnectInfo<SocketAddr>>()
        .is_some_and(|peer| is_private_peer(peer.0.ip()));
    if !private {
        return Err(Fail(
            StatusCode::FORBIDDEN,
            "Keys are only accepted over Tailscale".to_string(),
        ));
    }
    // why: serde errors can quote the input, which here is secret.
    let keys: BTreeMap<String, String> =
        serde_json::from_slice(&body).map_err(|_| Fail::bad("Keys must be a map of strings"))?;
    exclusive(receiver, move |receiver, mut transfer| async move {
        claim_receiving(&receiver.host().layout(), &id)?;
        transfer.keys = Some(keys);
        Ok(StatusCode::OK)
    })
    .await
}

async fn backup_handler(
    State(receiver): State<Arc<Receiver>>,
    UrlPath(id): UrlPath<String>,
) -> Result<Json<BackupReply>, Fail> {
    check_id(&id)?;
    exclusive(receiver, move |receiver, _guard| async move {
        let layout = receiver.host().layout();
        claim_receiving(&layout, &id)?;
        let path = blocking(move || back_up(&layout, &id)).await?;
        Ok(Json(BackupReply {
            path: path.to_string_lossy().into_owned(),
        }))
    })
    .await
}

fn back_up(layout: &Layout, id: &str) -> Result<PathBuf, String> {
    let dest = layout.backup_dir(id);
    remove_tree(&dest)?;
    private_dir(&dest)?;
    let mut sources = vec![
        (layout.data_dir(), dest.join("data")),
        (layout.config_path(), dest.join("config.json")),
        (layout.token_path(), dest.join("token")),
    ];
    for other in &layout.other_data {
        if let Some(name) = other.file_name() {
            sources.push((other.clone(), dest.join("other").join(name)));
        }
    }
    for (from, to) in sources {
        if from.exists() {
            if let Some(parent) = to.parent() {
                private_dir(parent)?;
            }
            copy_tree(&from, &to, &layout.root.join("transfer-backups"))?;
        }
    }
    Ok(dest)
}

fn copy_tree(from: &Path, to: &Path, skip: &Path) -> Result<(), String> {
    let context = |e: std::io::Error| format!("copy {}: {e}", from.display());
    let kind = match fs::symlink_metadata(from) {
        Ok(meta) => meta.file_type(),
        // why: a running Roger removes files while they are being listed.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(context(e)),
    };
    if kind.is_symlink() {
        let target = fs::read_link(from).map_err(context)?;
        std::os::unix::fs::symlink(target, to).map_err(context)
    } else if kind.is_dir() {
        private_dir(to)?;
        for entry in fs::read_dir(from).map_err(context)? {
            let entry = entry.map_err(context)?;
            let name = entry.file_name();
            let skipped = entry.path() == skip
                || (entry.path().is_dir()
                    && SKIPPED_IN_BACKUP.iter().any(|s| name.to_str() == Some(s)))
                || is_sqlite_side_file(&entry.path());
            if !skipped {
                copy_tree(&entry.path(), &to.join(name), skip)?;
            }
        }
        Ok(())
    } else if !kind.is_file() {
        Ok(())
    } else if is_sqlite(from) {
        copy_database(from, to)
    } else {
        fs::copy(from, to).map_err(context)?;
        fs::set_permissions(to, fs::Permissions::from_mode(0o600)).map_err(context)
    }
}

fn is_sqlite(path: &Path) -> bool {
    let mut header = [0u8; 16];
    fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut header))
        .is_ok()
        && &header == b"SQLite format 3\0"
}

fn is_sqlite_side_file(path: &Path) -> bool {
    let Some(text) = path.to_str() else {
        return false;
    };
    ["-wal", "-shm", "-journal"]
        .iter()
        .filter_map(|suffix| text.strip_suffix(suffix))
        .any(|base| is_sqlite(Path::new(base)))
}

fn copy_database(from: &Path, to: &Path) -> Result<(), String> {
    let context = |e: rusqlite::Error| format!("back up {}: {e}", from.display());
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)
        .map_err(|e| format!("create {}: {e}", to.display()))?;
    let source =
        Connection::open_with_flags(from, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(context)?;
    source
        .busy_timeout(Duration::from_secs(5))
        .map_err(context)?;
    let mut dest = Connection::open(to).map_err(context)?;
    Backup::new(&source, &mut dest)
        .map_err(context)?
        // why: a write between steps restarts the copy, so a busy database is copied in one step.
        .run_to_completion(std::ffi::c_int::MAX, Duration::from_millis(25), None)
        .map_err(context)?;
    dest.pragma_update(None, "journal_mode", "DELETE")
        .map_err(context)?;
    dest.close().map_err(|(_, e)| context(e))
}

fn remove_tree(path: &Path) -> Result<(), String> {
    match fs::remove_dir_all(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("remove {}: {e}", path.display()))
        }
        _ => Ok(()),
    }
}

fn remove_file(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("remove {}: {e}", path.display()))
        }
        _ => Ok(()),
    }
}

fn move_path(from: &Path, to: &Path) -> Result<(), String> {
    fs::rename(from, to).map_err(|e| format!("move {} to {}: {e}", from.display(), to.display()))
}

async fn start_handler(
    State(receiver): State<Arc<Receiver>>,
    UrlPath(id): UrlPath<String>,
    Json(ask): Json<StartAsk>,
) -> Result<Json<StartReply>, Fail> {
    check_id(&id)?;
    exclusive(receiver, move |receiver, mut transfer| async move {
        let layout = receiver.host().layout();
        let mut record = claim_receiving(&layout, &id)?;
        let keys = transfer
            .keys
            .clone()
            .ok_or_else(|| Fail::conflict("The keys have not been sent"))?;
        let incoming = layout.incoming_dir(&id);
        for required in [DATABASE_FILE, MACHINE_ID_FILE] {
            if !incoming.join(required).is_file() {
                return Err(Fail::bad(format!("{required} has not been uploaded")));
            }
        }
        let host = receiver.host().clone();
        let (facts, (ip, port)) =
            blocking(move || Ok((host.facts(HUB_HTTPS_PORT)?, host.bind_address()?))).await?;
        if facts.hub_service_installed {
            return Err(Fail::conflict("A hub is already installed on this machine"));
        }
        let address = SocketAddr::new(ip, port);
        if blocking(move || Ok(port_is_open(address))).await? {
            return Err(Fail::conflict(format!(
                "Something is already listening on {address}"
            )));
        }

        record.phase = Phase::Starting;
        save_record(&layout, &record)?;
        match bring_up(
            &receiver,
            &mut record,
            &ask,
            &keys,
            address,
            facts.web_client,
        )
        .await
        {
            Ok(mut reply) => {
                record.phase = Phase::Started;
                save_record(&layout, &record)?;
                transfer.keys = None;
                reply.warnings.splice(0..0, facts.warnings);
                Ok(Json(reply))
            }
            Err(error) => match undo(&receiver, &mut record).await {
                Ok(()) => {
                    record.phase = Phase::Receiving;
                    save_record(&layout, &record)?;
                    Err(Fail::from(error))
                }
                Err(undo_error) => Err(Fail::from(format!(
                    "{error}. Undoing it also failed: {undo_error}"
                ))),
            },
        }
    })
    .await
}

async fn bring_up(
    receiver: &Receiver,
    record: &mut Record,
    ask: &StartAsk,
    keys: &BTreeMap<String, String>,
    address: SocketAddr,
    web_client: bool,
) -> Result<StartReply, String> {
    let layout = receiver.host().layout();
    let incoming = layout.incoming_dir(&record.id);
    let warnings = clone_repos(receiver, record, &incoming, keys).await?;

    // why: on Linux both hubs share one key file, so a key still inside the earlier hub's folder
    // has to move there first or undoing this start could not open its saved keys.
    let earlier = layout.data_dir();
    blocking(move || {
        SecretStore::open(&earlier).settle_key();
        Ok(())
    })
    .await?;
    swap_in(&layout, record)?;
    let data_dir = layout.data_dir();
    let (store_dir, secrets) = (data_dir.clone(), keys.clone());
    blocking(move || {
        remove_file(&store_dir.join(SECRETS_FILE))?;
        SecretStore::open(&store_dir)
            .replace_prefix("", &secrets)
            .map(|_| ())
    })
    .await?;

    let token = generate_secret_token("rgh_")?;
    write_private(&layout.token_path(), token.as_bytes())?;
    let name = Some(ask.name.trim())
        .filter(|n| !n.is_empty())
        .map_or_else(default_machine_name, str::to_string);
    let mut config = HubConfigFile {
        name,
        bind_ip: address.ip().to_string(),
        port: address.port(),
        data_dir,
        token_path: layout.token_path(),
        public_url: None,
    };
    save_hub_config(&layout, &config)?;

    record.service = true;
    save_record(&layout, record)?;
    start_and_wait(receiver, address, &token, web_client).await?;

    let public_url = if web_client {
        record.published = true;
        save_record(&layout, record)?;
        let host = receiver.host().clone();
        let published =
            blocking(move || host.publish(address.ip(), address.port(), HUB_HTTPS_PORT)).await;
        let public_url = match published {
            Ok(url) => url,
            Err(error) => {
                // why: a refused publish means the port is someone else's, which undo must not turn off.
                record.published = false;
                save_record(&layout, record)?;
                return Err(error);
            }
        };
        config.public_url = Some(public_url.clone());
        save_hub_config(&layout, &config)?;
        stop_hub(receiver).await?;
        start_and_wait(receiver, address, &token, web_client).await?;
        Some(public_url)
    } else {
        None
    };

    Ok(StartReply {
        address: format!("http://{address}"),
        token,
        public_url,
        warnings,
    })
}

fn save_hub_config(layout: &Layout, config: &HubConfigFile) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(config).map_err(|e| e.to_string())?;
    write_private(&layout.config_path(), &json)
}

struct WorkspaceRepo {
    project_id: String,
    repo_id: String,
    github_repo: String,
    remote_url: String,
    default_branch: Option<String>,
    is_main: bool,
}

fn open_incoming(incoming: &Path) -> Result<Connection, String> {
    Connection::open_with_flags(
        incoming.join(DATABASE_FILE),
        OpenFlags::SQLITE_OPEN_READ_WRITE,
    )
    .map_err(|e| format!("open the received database: {e}"))
}

fn workspace_repos(incoming: &Path) -> Result<Vec<WorkspaceRepo>, String> {
    let context = |e: rusqlite::Error| format!("read the received repositories: {e}");
    let db = open_incoming(incoming)?;
    let mut query = db
        .prepare(
            "SELECT project_id, repo_id, COALESCE(github_repo, ''), COALESCE(remote_url, ''),
                    default_branch, is_main
             FROM workspace_repos ORDER BY project_id, position",
        )
        .map_err(context)?;
    let rows = query
        .query_map([], |row| {
            Ok(WorkspaceRepo {
                project_id: row.get(0)?,
                repo_id: row.get(1)?,
                github_repo: row.get(2)?,
                remote_url: row.get(3)?,
                default_branch: row.get(4)?,
                is_main: row.get(5)?,
            })
        })
        .map_err(context)?;
    rows.collect::<Result<_, _>>().map_err(context)
}

fn save_repo_path(incoming: &Path, repo: &WorkspaceRepo, path: &str) -> Result<(), String> {
    let context = |e: rusqlite::Error| format!("save the path of {}: {e}", repo.github_repo);
    let db = open_incoming(incoming)?;
    db.execute(
        "UPDATE workspace_repos SET path = ?1 WHERE project_id = ?2 AND repo_id = ?3",
        [path, &repo.project_id, &repo.repo_id],
    )
    .map_err(context)?;
    if repo.is_main {
        db.execute(
            "UPDATE projects SET path = ?1 WHERE id = ?2",
            [path, &repo.project_id],
        )
        .map_err(context)?;
    }
    Ok(())
}

async fn clone_repos(
    receiver: &Receiver,
    record: &mut Record,
    incoming: &Path,
    keys: &BTreeMap<String, String>,
) -> Result<Vec<String>, String> {
    let layout = receiver.host().layout();
    let projects_root = receiver.projects_root()?;
    let mut warnings = Vec::new();
    for repo in workspace_repos(incoming)? {
        if repo.github_repo.trim().is_empty() {
            warnings.push(format!(
                "Repository {} has no GitHub address and was not cloned",
                repo.repo_id
            ));
            continue;
        }
        if safe_relative(&repo.github_repo).is_err() {
            return Err(format!("'{}' is not a GitHub repository", repo.github_repo));
        }
        let url = clone_url(&repo.github_repo, &repo.remote_url);
        let request = CheckoutRequest {
            repo_id: repo.repo_id.clone(),
            github_repo: repo.github_repo.clone(),
            github_token: token_for(keys, &repo.github_repo, &url).map(str::to_string),
            remote_url: url,
            base_branch: repo.default_branch.clone(),
            projects_root: projects_root.clone(),
            saved_path: None,
            allow_reclone_missing_saved: false,
        };
        match ensure_checkout(request, None).await? {
            CheckoutState::Ready { path, reused } => {
                if !reused {
                    record.clones.push(PathBuf::from(&path));
                    save_record(&layout, record)?;
                }
                save_repo_path(incoming, &repo, &path)?;
            }
            CheckoutState::Failed { message, .. } => {
                return Err(format!("Could not clone {}: {message}", repo.github_repo));
            }
            _ => {
                return Err(format!("Cloning {} did not finish", repo.github_repo));
            }
        }
    }
    Ok(warnings)
}

fn swap_in(layout: &Layout, record: &mut Record) -> Result<(), String> {
    let aside = replaced_dir(layout, &record.id);
    private_dir(&aside)?;
    let replaced = Replaced {
        data: layout.data_dir().exists(),
        config: layout.config_path().exists(),
        token: layout.token_path().exists(),
    };
    record.replaced = Some(replaced);
    save_record(layout, record)?;
    for (existed, path, name) in [
        (replaced.data, layout.data_dir(), "data"),
        (replaced.config, layout.config_path(), "config.json"),
        (replaced.token, layout.token_path(), "token"),
    ] {
        if existed {
            move_path(&path, &aside.join(name))?;
        }
    }
    move_path(&layout.incoming_dir(&record.id), &layout.data_dir())
}

/// why: reads the disk as well as the record, so it is safe after a crash at any step and when repeated.
fn swap_out(layout: &Layout, id: &str, replaced: Replaced) -> Result<(), String> {
    let aside = replaced_dir(layout, id);
    let data = layout.data_dir();
    let incoming = layout.incoming_dir(id);
    let old_data = aside.join("data");
    if data.exists() && !incoming.exists() && (!replaced.data || old_data.exists()) {
        remove_file(&data.join(SECRETS_FILE))?;
        move_path(&data, &incoming)?;
    }
    if old_data.exists() {
        move_path(&old_data, &data)?;
    }
    for (existed, path, name) in [
        (replaced.config, layout.config_path(), "config.json"),
        (replaced.token, layout.token_path(), "token"),
    ] {
        let old = aside.join(name);
        if old.exists() {
            move_path(&old, &path)?;
        } else if !existed {
            remove_file(&path)?;
        }
    }
    let _ = fs::remove_dir(&aside);
    let _ = fs::remove_dir(layout.root.join("replaced"));
    Ok(())
}

async fn stop_hub(receiver: &Receiver) -> Result<(), String> {
    let host = receiver.host().clone();
    let config_path = host.layout().config_path();
    blocking(move || {
        let address = load_config(&config_path)
            .ok()
            .and_then(|c| Some(SocketAddr::new(c.bind_ip.parse().ok()?, c.port)));
        host.stop_service(&config_path)?;
        match address {
            Some(address) if port_is_open(address) => {
                Err(format!("The hub is still answering on {address}"))
            }
            _ => Ok(()),
        }
    })
    .await
}

async fn undo(receiver: &Receiver, record: &mut Record) -> Result<(), String> {
    let layout = receiver.host().layout();
    let mut unpublish_error = None;
    if record.published {
        let host = receiver.host().clone();
        match blocking(move || host.unpublish(HUB_HTTPS_PORT)).await {
            Ok(()) => record.published = false,
            Err(error) => unpublish_error = Some(error),
        }
    }
    if record.service {
        stop_hub(receiver).await?;
        record.service = false;
    }
    save_record(&layout, record)?;
    if let Some(error) = unpublish_error {
        return Err(error);
    }
    if let Some(replaced) = record.replaced {
        swap_out(&layout, &record.id, replaced)?;
        record.replaced = None;
        save_record(&layout, record)?;
    }
    for clone in &record.clones {
        remove_tree(clone)?;
    }
    record.clones.clear();
    save_record(&layout, record)
}

fn forget_transfer(layout: &Layout, id: &str) -> Result<(), String> {
    remove_tree(&layout.incoming_dir(id))?;
    let _ = fs::remove_dir(layout.root.join("incoming"));
    remove_file(&record_path(layout))
}

async fn started_health(
    client: &reqwest::Client,
    address: SocketAddr,
    token: &str,
    web_client: bool,
) -> Result<(), String> {
    let paths: &[&str] = if web_client {
        &["/api/health", "/api/hub", "/m/"]
    } else {
        &["/api/health", "/api/hub"]
    };
    for path in paths {
        let response = client
            .get(format!("http://{address}{path}"))
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| format!("{path} did not answer"))?;
        if !response.status().is_success() {
            return Err(format!("{path} answered {}", response.status()));
        }
    }
    Ok(())
}

async fn start_and_wait(
    receiver: &Receiver,
    address: SocketAddr,
    token: &str,
    web_client: bool,
) -> Result<(), String> {
    let host = receiver.host().clone();
    let config_path = host.layout().config_path();
    blocking(move || host.start_service(&config_path)).await?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .no_proxy()
        .build()
        .map_err(|e| format!("build health check client: {e}"))?;
    let timeout = Duration::from_millis(receiver.ready_timeout_ms.load(Ordering::Relaxed));
    let deadline = Instant::now() + timeout;
    loop {
        match started_health(&client, address, token, web_client).await {
            Ok(()) => return Ok(()),
            Err(error) if Instant::now() >= deadline => {
                return Err(format!("The hub did not come up: {error}"));
            }
            Err(_) => tokio::time::sleep(READY_POLL).await,
        }
    }
}

async fn stop_handler(
    State(receiver): State<Arc<Receiver>>,
    UrlPath(id): UrlPath<String>,
) -> Result<StatusCode, Fail> {
    check_id(&id)?;
    exclusive(receiver, move |receiver, mut transfer| async move {
        let layout = receiver.host().layout();
        let Some(mut record) = load_record(&layout)?.filter(|r| r.id == id) else {
            return Ok(StatusCode::OK);
        };
        undo(&receiver, &mut record).await?;
        transfer.keys = None;
        forget_transfer(&layout, &id)?;
        Ok(StatusCode::OK)
    })
    .await
}

async fn commit_handler(
    State(receiver): State<Arc<Receiver>>,
    UrlPath(id): UrlPath<String>,
) -> Result<StatusCode, Fail> {
    check_id(&id)?;
    exclusive(receiver, move |receiver, mut transfer| async move {
        let layout = receiver.host().layout();
        let started =
            load_record(&layout)?.is_some_and(|r| r.id == id && r.phase == Phase::Started);
        if !started {
            return Err(Fail::conflict("This transfer has not started a hub"));
        }
        transfer.keys = None;
        forget_transfer(&layout, &id)?;
        let host = receiver.host().clone();
        tokio::spawn(async move {
            tokio::time::sleep(COMMIT_REPLY_GRACE).await;
            if let Err(error) = blocking(move || host.remove_worker_service()).await {
                eprintln!("[hub-transfer] could not remove the worker service: {error}");
            }
        });
        Ok(StatusCode::OK)
    })
    .await
}

#[cfg(test)]
#[path = "receive_tests.rs"]
pub(super) mod tests;
