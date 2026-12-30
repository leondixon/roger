use crate::app::{AuthContext, ServerState};
use crate::hub::cli::{load_config, publish_https, save_config};
use crate::hub::transfer::HUB_HTTPS_PORT;
use crate::http::web;
use crate::coordination::orchestrator::{store, turbo};
use crate::mcp::server::protocol::ToolOutput;
use crate::sync::wire::{ClientFiles, PhoneAppAsk, PHONE_APP_ROUTE};
use axum::extract::{DefaultBodyLimit, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Extension, Json, Router};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use roger_protocol::PhoneApp;
use serde_json::json;
use std::fs;
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use uuid::Uuid;

const MAX_CLIENT_BYTES: usize = 64 * 1024 * 1024;
/// why: base64 makes the files a third larger.
const MAX_REQUEST_BYTES: usize = MAX_CLIENT_BYTES / 2 * 3;

type Publish = Arc<dyn Fn(IpAddr, u16, u16) -> Result<String, String> + Send + Sync>;

#[derive(Debug, Clone)]
pub struct HubSite {
    pub config_path: PathBuf,
    pub bind_ip: IpAddr,
    pub port: u16,
}

pub struct PhoneAppService {
    site: Option<HubSite>,
    publish: Publish,
    serving: tokio::sync::Mutex<()>,
}

impl Default for PhoneAppService {
    fn default() -> Self {
        Self::new(None)
    }
}

impl PhoneAppService {
    pub fn new(site: Option<HubSite>) -> Self {
        Self::with_publish(
            site,
            Arc::new(|ip, port, https_port| {
                publish_https(ip, port, https_port).map_err(|e| e.message().to_string())
            }),
        )
    }

    pub(crate) fn with_publish(site: Option<HubSite>, publish: Publish) -> Self {
        Self {
            site,
            publish,
            serving: tokio::sync::Mutex::default(),
        }
    }

    pub async fn open_tool(&self, state: &ServerState, auth: &AuthContext) -> ToolOutput {
        if let AuthContext::AgentSession(info) = auth {
            if let Err(refused) = agent_may_pair(state, &info.chat_id) {
                return ToolOutput::err(refused);
            }
        }
        match open(state).await {
            Ok(app) => ToolOutput::ok_json(&json!(app)),
            Err(e) => ToolOutput::err(e),
        }
    }
}

fn agent_may_pair(state: &ServerState, chat_id: &str) -> Result<(), String> {
    if turbo::refuses_outside_actions(&state.db, chat_id)? {
        return Err(
            "Turbo threads run unattended, so nobody would be there to pair the phone.".to_string(),
        );
    }
    // why: a pairing code lets a phone in, so it stays off machines that only do work for this one.
    let on_worker = store::get_task(&state.db, chat_id)?
        .and_then(|task| task.node_id)
        .is_some_and(|id| !id.trim().is_empty() && !id.eq_ignore_ascii_case("local"));
    if on_worker {
        return Err(
            "A thread on a worker can't pair a phone. Ask in the main chat, or use Pair a phone in Settings, Workers, Hub."
                .to_string(),
        );
    }
    Ok(())
}

pub fn router() -> Router<ServerState> {
    Router::new().route("/api/hub/phone-app", post(open_route))
        .route(
            PHONE_APP_ROUTE,
            post(serve_for_member).layer(DefaultBodyLimit::max(MAX_REQUEST_BYTES)),
        )
}

async fn open_route(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
) -> Response {
    let refuse = |status: StatusCode, error: String| {
        (status, Json(json!({ "error": error }))).into_response()
    };
    if !matches!(auth, AuthContext::UiClient) {
        return refuse(
            StatusCode::FORBIDDEN,
            "Only Roger's window can pair a phone.".to_string(),
        );
    }
    match open(&state).await {
        Ok(app) => Json(app).into_response(),
        Err(e) => refuse(StatusCode::CONFLICT, e),
    }
}

async fn serve_for_member(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
    member: Option<Extension<crate::app::MemberDevice>>,
    Json(ask): Json<PhoneAppAsk>,
) -> Response {
    if let Err(refused) = crate::sync::welcome(&state, &auth, member.as_ref().map(|m| &m.0), &ask.caller) {
        return refused;
    }
    match serve_here(&state, ask.files).await {
        Ok(app) => Json(app).into_response(),
        Err(e) => (StatusCode::CONFLICT, Json(json!({ "error": e }))).into_response(),
    }
}

/// why: the hub serves the phone app, so any other Roger asks it and brings the files it may lack.
pub async fn open(state: &ServerState) -> Result<PhoneApp, String> {
    if state.hub_identity.hub {
        return serve_here(state, ClientFiles::new()).await;
    }
    let dir = web::client_dir(state);
    let files = tokio::task::spawn_blocking(move || match dir {
        Some(dir) => read_client(&dir),
        None => Ok(ClientFiles::new()),
    })
    .await
    .map_err(|e| e.to_string())??;
    state.sync.ask_for_phone_app(state, files).await
}

pub(crate) async fn serve_here(state: &ServerState, files: ClientFiles) -> Result<PhoneApp, String> {
    let service = state.phone_app.clone();
    let _one_at_a_time = service.serving.lock().await;
    let site = service
        .site
        .clone()
        .ok_or("This hub was started without a config file, so it can't keep the phone app's address.")?;
    if web::own_client_dir(state).is_none() && !files.is_empty() {
        let target = web::installed_client_dir(state);
        tokio::task::spawn_blocking(move || install_client(&target, &files))
            .await
            .map_err(|e| e.to_string())??;
    }
    if web::client_dir(state).is_none() {
        return Err(
            "No built phone app was found on this Mac or the hub. Build it with scripts/build-web.sh, or use the Roger.app download."
                .to_string(),
        );
    }
    let publish = service.publish.clone();
    let public_url = tokio::task::spawn_blocking(move || publish_and_save(&site, &publish))
        .await
        .map_err(|e| e.to_string())??;
    state.devices.set_public_url(&public_url);
    let (code, expires_at) = state.devices.issue_code();
    Ok(PhoneApp {
        hub_name: state.hub_identity.name.clone(),
        url: format!("{public_url}/m/"),
        code,
        expires_at,
    })
}

fn publish_and_save(site: &HubSite, publish: &Publish) -> Result<String, String> {
    let mut config = load_config(&site.config_path).map_err(|e| e.message().to_string())?;
    // why: phones already paired only know the address the hub was first published at.
    let https_port = config
        .public_url
        .as_deref()
        .and_then(|url| reqwest::Url::parse(url).ok()?.port_or_known_default())
        .unwrap_or(HUB_HTTPS_PORT);
    let url = publish(site.bind_ip, site.port, https_port)?;
    if config.public_url.as_deref() != Some(url.as_str()) {
        config.public_url = Some(url.clone());
        save_config(&site.config_path, &config).map_err(|e| e.message().to_string())?;
    }
    Ok(url)
}

fn read_client(dir: &Path) -> Result<ClientFiles, String> {
    fn walk(root: &Path, dir: &Path, files: &mut ClientFiles) -> Result<(), String> {
        let failed = |e: std::io::Error| format!("read {}: {e}", dir.display());
        for entry in fs::read_dir(dir).map_err(failed)? {
            let path = entry.map_err(failed)?.path();
            if path.is_dir() {
                walk(root, &path, files)?;
                continue;
            }
            let name = path
                .strip_prefix(root)
                .ok()
                .and_then(Path::to_str)
                .ok_or_else(|| format!("{} has an unusable name", path.display()))?;
            let bytes = fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
            files.insert(name.to_string(), STANDARD.encode(bytes));
        }
        Ok(())
    }
    let mut files = ClientFiles::new();
    walk(dir, dir, &mut files)?;
    Ok(files)
}

fn install_client(target: &Path, files: &ClientFiles) -> Result<(), String> {
    if !files.contains_key("index.html") {
        return Err("The phone app sent to the hub has no index.html.".to_string());
    }
    let staged = target.with_extension(format!("new-{}", Uuid::new_v4().simple()));
    let written = write_client(&staged, files).and_then(|()| swap(&staged, target));
    if written.is_err() {
        let _ = fs::remove_dir_all(&staged);
    }
    written
}

fn write_client(staged: &Path, files: &ClientFiles) -> Result<(), String> {
    let mut total = 0;
    for (name, encoded) in files {
        let relative = Path::new(name);
        if name.is_empty()
            || !relative
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
        {
            return Err(format!("The phone app has a file with an unsafe name: {name}"));
        }
        let bytes = STANDARD
            .decode(encoded)
            .map_err(|e| format!("The phone app file {name} is damaged: {e}"))?;
        total += bytes.len();
        if total > MAX_CLIENT_BYTES {
            return Err("The phone app is too large.".to_string());
        }
        let path = staged.join(relative);
        let folder = path.parent().unwrap_or(staged);
        fs::create_dir_all(folder).map_err(|e| format!("create {}: {e}", folder.display()))?;
        fs::write(&path, bytes).map_err(|e| format!("write {}: {e}", path.display()))?;
    }
    Ok(())
}

fn swap(staged: &Path, target: &Path) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("install the phone app: {e}");
    if !target.exists() {
        return fs::rename(staged, target).map_err(failed);
    }
    let old = target.with_extension(format!("old-{}", Uuid::new_v4().simple()));
    fs::rename(target, &old).map_err(failed)?;
    if let Err(e) = fs::rename(staged, target) {
        fs::rename(&old, target).map_err(failed)?;
        return Err(failed(e));
    }
    fs::remove_dir_all(&old).map_err(failed)
}
