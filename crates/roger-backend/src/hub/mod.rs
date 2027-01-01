pub mod backup;
pub mod cli;
pub mod phone_app;
pub(crate) mod project_work;
pub mod transfer;
pub mod updater;
#[cfg(test)]
mod updater_tests;

use crate::app::{AuthContext, ServerState};
use crate::http::err_resp;
use crate::mcp::secrets::write_private;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{routing::get, Extension, Json, Router};
use roger_protocol::{HubProjectWorkReq, HubUpdateAsk, HubUpdateSettings};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use uuid::Uuid;

const UPDATE_ROUTE: &str = "/api/hub/update";
const PROJECT_WORK_ROUTE: &str = "/api/hub/project-work";
pub const MACHINE_ID_FILE: &str = "machine_id";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HubIdentity {
    pub hub: bool,
    pub name: String,
    pub machine_id: String,
    pub version: String,
    pub commit: Option<String>,
}

impl HubIdentity {
    pub fn local(data_dir: &Path) -> Result<Self, String> {
        Ok(Self {
            hub: false,
            name: default_machine_name(),
            machine_id: load_or_create_machine_id(data_dir)?,
            version: env!("CARGO_PKG_VERSION").to_string(),
            commit: build_commit(),
        })
    }
}

pub fn build_commit() -> Option<String> {
    crate::worker::self_update::build_commit()
}

/// why: macOS often calls every Mac just "Mac" on the network; this is the name its owner sees.
#[cfg(target_os = "macos")]
fn given_name() -> Option<String> {
    let out = std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()?;
    let name = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !name.is_empty()).then_some(name)
}

#[cfg(not(target_os = "macos"))]
fn given_name() -> Option<String> {
    None
}

pub fn default_machine_name() -> String {
    given_name()
        .or_else(sysinfo::System::host_name)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "roger".to_string())
}

pub fn machine_id_path(data_dir: &Path) -> PathBuf {
    data_dir.join(MACHINE_ID_FILE)
}

pub fn read_machine_id(data_dir: &Path) -> Result<Option<String>, String> {
    let path = machine_id_path(data_dir);
    match fs::read_to_string(&path) {
        Ok(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("read {}: {e}", path.display())),
    }
}

pub fn load_or_create_machine_id(data_dir: &Path) -> Result<String, String> {
    if let Some(existing) = read_machine_id(data_dir)? {
        return Ok(existing);
    }

    fs::create_dir_all(data_dir).map_err(|e| format!("create {}: {e}", data_dir.display()))?;
    let path = machine_id_path(data_dir);
    let generated = Uuid::new_v4().to_string();

    if path.exists() {
        write_private(&path, format!("{generated}\n").as_bytes())?;
        return Ok(generated);
    }

    let tmp = data_dir.join(format!(".machine_id.tmp-{}", Uuid::new_v4().simple()));
    let write_res = (|| -> std::io::Result<()> {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        f.write_all(format!("{generated}\n").as_bytes())?;
        f.sync_all()
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(format!("write {}: {e}", path.display()));
    }

    // why: hard_link fails with AlreadyExists if another process created machine_id first,
    // preventing a race from overwriting an already-published machine_id.
    match fs::hard_link(&tmp, &path) {
        Ok(()) => {
            let _ = fs::remove_file(&tmp);
            Ok(generated)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = fs::remove_file(&tmp);
            read_machine_id(data_dir)?
                .ok_or_else(|| format!("read {} after concurrent create", path.display()))
        }
        Err(_) => {
            if let Err(e) = fs::rename(&tmp, &path) {
                let _ = fs::remove_file(&tmp);
                return Err(format!("rename {}: {e}", path.display()));
            }
            Ok(generated)
        }
    }
}

pub fn router() -> Router<ServerState> {
    Router::new()
        .route("/api/hub", get(get_hub))
        .route("/api/hub/workers", get(get_hub_workers))
        .route(PROJECT_WORK_ROUTE, axum::routing::put(set_project_work))
        .route(
            UPDATE_ROUTE,
            get(update_status).post(ask_for_update).put(change_update_settings),
        )
}

fn owner_only(auth: &AuthContext) -> Result<(), Response> {
    if matches!(auth, AuthContext::UiClient) {
        return Ok(());
    }
    Err(err_resp(
        StatusCode::FORBIDDEN,
        "Only Roger's window can update the hub.".to_string(),
    ))
}

async fn update_status(State(state): State<ServerState>) -> Response {
    if state.hub_identity.hub {
        return Json(state.hub_updater.status(&state)).into_response();
    }
    crate::sync::forward_to_hub(&state, reqwest::Method::GET, UPDATE_ROUTE, None).await
}

async fn ask_for_update(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
    Json(ask): Json<HubUpdateAsk>,
) -> Response {
    if let Err(resp) = owner_only(&auth) {
        return resp;
    }
    if !state.hub_identity.hub {
        let body = serde_json::json!(ask);
        return crate::sync::forward_to_hub(&state, reqwest::Method::POST, UPDATE_ROUTE, Some(body))
            .await;
    }
    state.hub_updater.ask(ask.action);
    Json(state.hub_updater.status(&state)).into_response()
}

async fn change_update_settings(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
    Json(settings): Json<HubUpdateSettings>,
) -> Response {
    if let Err(resp) = owner_only(&auth) {
        return resp;
    }
    if !state.hub_identity.hub {
        let body = serde_json::json!(settings);
        return crate::sync::forward_to_hub(&state, reqwest::Method::PUT, UPDATE_ROUTE, Some(body))
            .await;
    }
    match state.hub_updater.set_follow_main(&state, settings.follow_main) {
        Ok(()) => Json(state.hub_updater.status(&state)).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn set_project_work(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
    Json(req): Json<HubProjectWorkReq>,
) -> Response {
    if let Err(resp) = owner_only(&auth) {
        return resp;
    }
    if !state.hub_identity.hub {
        let body = serde_json::json!(req);
        return crate::sync::forward_to_hub(
            &state,
            reqwest::Method::PUT,
            PROJECT_WORK_ROUTE,
            Some(body),
        )
        .await;
    }
    let patch = crate::models::PatchSettingsReq {
        local_no_project_work: Some(req.no_project_work),
        ..Default::default()
    };
    let updated = match state.db.patch_settings(patch) {
        Ok(s) => s,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    state.compute.notify_change();
    state
        .events
        .publish(crate::events::ServerEvent::SettingsUpdated(updated.clone()));
    let identity = state.hub_identity.clone();
    Json(roger_protocol::HubInfo {
        hub: identity.hub,
        name: identity.name,
        machine_id: identity.machine_id,
        version: identity.version,
        commit: identity.commit,
        no_project_work: updated.local_no_project_work,
    })
    .into_response()
}

async fn get_hub_workers(
    State(state): State<ServerState>,
) -> Result<Json<roger_protocol::HubWorkersResponse>, (axum::http::StatusCode, String)> {
    state
        .workers
        .roster(&state)
        .map(Json)
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e))
}

async fn get_hub(
    State(state): State<ServerState>,
) -> Result<Json<roger_protocol::HubInfo>, (axum::http::StatusCode, String)> {
    let settings = state
        .db
        .get_settings()
        .map_err(|e| (axum::http::StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let identity = state.hub_identity.clone();
    Ok(Json(roger_protocol::HubInfo {
        hub: identity.hub,
        name: identity.name,
        machine_id: identity.machine_id,
        version: identity.version,
        commit: identity.commit,
        no_project_work: settings.local_no_project_work,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_app;
    use crate::db::Database;
    use crate::runtime::agent_registry::AgentRegistry;
    use serde_json::Value;
    use std::sync::Arc;
    use tokio::net::TcpListener;

    fn temp_data_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("roger-hub-{tag}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn machine_id_is_created_once_and_persists() {
        let dir = temp_data_dir("machine-id");
        assert_eq!(read_machine_id(&dir).unwrap(), None);

        let first = load_or_create_machine_id(&dir).unwrap();
        assert!(Uuid::parse_str(&first).is_ok());
        assert!(machine_id_path(&dir).is_file());

        let second = load_or_create_machine_id(&dir).unwrap();
        assert_eq!(first, second);
        assert_eq!(read_machine_id(&dir).unwrap().as_deref(), Some(first.as_str()));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn machine_id_respects_existing_value_and_recovers_empty_file() {
        let dir = temp_data_dir("machine-id-existing");
        fs::write(machine_id_path(&dir), "  fixed-machine-id-123  \n").unwrap();
        assert_eq!(load_or_create_machine_id(&dir).unwrap(), "fixed-machine-id-123");

        fs::write(machine_id_path(&dir), "   \n").unwrap();
        let regenerated = load_or_create_machine_id(&dir).unwrap();
        assert!(Uuid::parse_str(&regenerated).is_ok());

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn api_hub_returns_local_identity_and_enforces_normal_auth() {
        let dir = temp_data_dir("api-hub");
        let db = Database::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();
        let mut state = ServerState::new_with_data_dir(db, agents, dir.clone(), 0);
        state.hub_identity.hub = true;
        state.hub_identity.name = "Studio Hub".to_string();
        let expected_id = state.hub_identity.machine_id.clone();

        let agent_info = state
            .session_tokens
            .mint("chat-1", "claude", &dir.to_string_lossy());
        let agent_token = agent_info.token;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = build_app(state, Arc::new("hub-secret-token".to_string()));
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::new();
        let url = format!("http://{addr}/api/hub");

        let unauth = client.get(&url).send().await.unwrap();
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        let wrong = client
            .get(&url)
            .bearer_auth("wrong-token")
            .send()
            .await
            .unwrap();
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

        let agent_resp = client
            .get(&url)
            .bearer_auth(agent_token)
            .send()
            .await
            .unwrap();
        assert_eq!(agent_resp.status(), StatusCode::FORBIDDEN);

        let ok = client
            .get(&url)
            .bearer_auth("hub-secret-token")
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), StatusCode::OK);
        let body: Value = ok.json().await.unwrap();
        let obj = body.as_object().unwrap();
        assert_eq!(obj.get("hub").and_then(Value::as_bool), Some(true));
        assert_eq!(obj.get("name").and_then(Value::as_str), Some("Studio Hub"));
        assert_eq!(
            obj.get("machine_id").and_then(Value::as_str),
            Some(expected_id.as_str())
        );
        assert_eq!(
            obj.get("version").and_then(Value::as_str),
            Some(env!("CARGO_PKG_VERSION"))
        );
        assert!(obj.contains_key("commit"));
        assert!(obj["commit"].is_string() || obj["commit"].is_null());

        server.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn api_hub_reports_non_hub_for_normal_local_backend() {
        let dir = temp_data_dir("api-hub-local");
        let db = Database::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();
        let state = ServerState::new_with_data_dir(db, agents, dir.clone(), 0);
        let expected_id = load_or_create_machine_id(&dir).unwrap();
        assert_eq!(state.hub_identity.machine_id, expected_id);

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = build_app(state, Arc::new(String::new()));
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let resp = reqwest::Client::new()
            .get(format!("http://{addr}/api/hub"))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let identity: HubIdentity = resp.json().await.unwrap();
        assert!(!identity.hub);
        assert!(!identity.name.is_empty());
        assert_eq!(identity.machine_id, expected_id);
        assert_eq!(identity.version, env!("CARGO_PKG_VERSION"));

        server.abort();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn put_hub_project_work_toggles_hub_setting_and_enforces_owner_auth() {
        let dir = temp_data_dir("api-hub-project-work");
        let db = Database::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();
        let mut state = ServerState::new_with_data_dir(db, agents, dir.clone(), 0);
        state.hub_identity.hub = true;
        state.hub_identity.name = "Studio Hub".to_string();
        let agent_token = state
            .session_tokens
            .mint("chat-1", "claude", &dir.to_string_lossy())
            .token;
        let check_db = state.db.clone();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = build_app(state, Arc::new("hub-secret".to_string()));
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::new();
        let url = format!("http://{addr}/api/hub/project-work");

        let forbidden = client
            .put(&url)
            .bearer_auth(&agent_token)
            .json(&HubProjectWorkReq {
                no_project_work: true,
            })
            .send()
            .await
            .unwrap();
        assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
        assert!(!check_db.get_settings().unwrap().local_no_project_work);

        let enable = client
            .put(&url)
            .bearer_auth("hub-secret")
            .json(&HubProjectWorkReq {
                no_project_work: true,
            })
            .send()
            .await
            .unwrap();
        assert_eq!(enable.status(), StatusCode::OK);
        let info: roger_protocol::HubInfo = enable.json().await.unwrap();
        assert!(info.no_project_work);
        assert!(check_db.get_settings().unwrap().local_no_project_work);

        let disable = client
            .put(&url)
            .bearer_auth("hub-secret")
            .json(&HubProjectWorkReq {
                no_project_work: false,
            })
            .send()
            .await
            .unwrap();
        assert_eq!(disable.status(), StatusCode::OK);
        let info: roger_protocol::HubInfo = disable.json().await.unwrap();
        assert!(!info.no_project_work);
        assert!(!check_db.get_settings().unwrap().local_no_project_work);

        server.abort();
        let _ = fs::remove_dir_all(&dir);
    }
}
