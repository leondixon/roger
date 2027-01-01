use crate::app::{AuthContext, MemberDevice, ServerState};
use crate::events::ServerEvent;
use crate::http::err_resp;
use crate::models::PatchSettingsReq;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json, Router};
use roger_backend_models::worker_types::HubSetupRecord;
use roger_protocol::{HubSetup, MachineRole};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

struct RegisteredServer {
    bind_ip: IpAddr,
    port: u16,
    auth_token: Arc<String>,
    app: Router,
}

struct ActiveTailscaleListener {
    shutdown: Option<oneshot::Sender<()>>,
    addr: SocketAddr,
}

#[derive(Default)]
struct InAppHubRegistry {
    servers: HashMap<String, RegisteredServer>,
    listeners: HashMap<String, ActiveTailscaleListener>,
}

static REGISTRY: OnceLock<Mutex<InAppHubRegistry>> = OnceLock::new();

fn registry() -> std::sync::MutexGuard<'static, InAppHubRegistry> {
    REGISTRY
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn register_server(
    machine_id: &str,
    bind_ip: IpAddr,
    port: u16,
    auth_token: Arc<String>,
    app: Router,
) {
    registry().servers.insert(
        machine_id.to_string(),
        RegisteredServer {
            bind_ip,
            port,
            auth_token,
            app,
        },
    );
}

pub(crate) fn unregister_server(machine_id: &str) {
    let mut reg = registry();
    reg.servers.remove(machine_id);
    if let Some(mut active) = reg.listeners.remove(machine_id) {
        if let Some(tx) = active.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

pub(crate) async fn start_in_app_listener(state: &ServerState) {
    start_in_app_listener_with(state, crate::worker::cli::resolve_tailscale_ip).await;
}

async fn start_in_app_listener_with<F>(state: &ServerState, resolve_ip: F)
where
    F: FnOnce() -> Result<IpAddr, String>,
{
    let machine_id = state.hub_identity.machine_id.clone();
    let registered = {
        let reg = registry();
        if let Some(existing) = reg.listeners.get(&machine_id) {
            state
                .devices
                .set_public_url(&format!("http://{}", existing.addr));
            return;
        }
        reg.servers.get(&machine_id).map(|s| {
            (
                s.bind_ip,
                s.port,
                s.auth_token.clone(),
                s.app.clone(),
            )
        })
    };

    let Some((bind_ip, port, auth_token, app)) = registered else {
        return;
    };

    let ts_ip = match resolve_ip() {
        Ok(ip) => ip,
        Err(e) => {
            eprintln!("[hub] in-app hub Tailscale IP unavailable: {e}");
            return;
        }
    };

    if bind_ip.is_unspecified() || bind_ip == ts_ip {
        let addr = SocketAddr::new(ts_ip, port);
        state.devices.set_public_url(&format!("http://{addr}"));
        return;
    }

    let target = SocketAddr::new(ts_ip, port);
    let listener = match TcpListener::bind(target).await {
        Ok(listener) => listener,
        Err(e) => {
            eprintln!("[hub] could not bind in-app hub on {target}: {e}");
            return;
        }
    };
    let bound_addr = listener.local_addr().unwrap_or(target);

    // why: never serve an unauthenticated router on a non-loopback Tailscale address.
    let ts_app = if auth_token.trim().is_empty() {
        let fallback_token = crate::worker::cli::generate_secret_token("rgh_")
            .unwrap_or_else(|_| uuid::Uuid::new_v4().to_string());
        crate::server::build_app(state.clone(), Arc::new(fallback_token))
    } else {
        app
    };

    let (tx, rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = axum::serve(listener, ts_app)
            .with_graceful_shutdown(async move {
                let _ = rx.await;
            })
            .await;
    });

    {
        let mut reg = registry();
        if let Some(mut old) = reg.listeners.insert(
            machine_id,
            ActiveTailscaleListener {
                shutdown: Some(tx),
                addr: bound_addr,
            },
        ) {
            if let Some(old_tx) = old.shutdown.take() {
                let _ = old_tx.send(());
            }
        }
    }

    state.devices.set_public_url(&format!("http://{bound_addr}"));
    println!("[hub] in-app hub listening on http://{bound_addr}");
}

pub(crate) fn stop_in_app_listener(state: &ServerState) {
    let active = registry().listeners.remove(&state.hub_identity.machine_id);
    if let Some(mut active) = active {
        if let Some(tx) = active.shutdown.take() {
            let _ = tx.send(());
        }
    }
    state.devices.clear_public_url();
}

pub(crate) fn clear_for_transfer(
    state: &ServerState,
) -> Result<Option<HubSetupRecord>, String> {
    if !state.is_in_app_hub() {
        return Ok(None);
    }
    let previous = state
        .hub_setup
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    state.db.save_hub_setup(None)?;
    *state.hub_setup.write().unwrap_or_else(|e| e.into_inner()) = None;
    stop_in_app_listener(state);
    if let Ok(info) = state.hub_info() {
        state.events.publish(ServerEvent::HubInfoUpdated(info));
    }
    Ok(previous)
}

pub(crate) async fn restore_for_transfer(
    state: &ServerState,
    previous: Option<HubSetupRecord>,
) -> Result<(), String> {
    let Some(rec) = previous.filter(|r| r.enabled) else {
        return Ok(());
    };
    state.db.save_hub_setup(Some(&rec))?;
    *state.hub_setup.write().unwrap_or_else(|e| e.into_inner()) = Some(rec);
    start_in_app_listener(state).await;
    if let Ok(info) = state.hub_info() {
        state.events.publish(ServerEvent::HubInfoUpdated(info));
    }
    Ok(())
}

fn owner_only(auth: &AuthContext, member: Option<&MemberDevice>) -> Result<(), Response> {
    if matches!(auth, AuthContext::UiClient) && member.is_none() {
        return Ok(());
    }
    Err(err_resp(
        StatusCode::FORBIDDEN,
        "Only Roger's window can change hub setup.".to_string(),
    ))
}

pub(crate) async fn setup_hub(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
    member: Option<Extension<MemberDevice>>,
    Json(body): Json<HubSetup>,
) -> Response {
    if let Err(resp) = owner_only(&auth, member.as_ref().map(|m| &m.0)) {
        return resp;
    }
    match state.machine_role() {
        MachineRole::Member => {
            return err_resp(StatusCode::CONFLICT, "Disconnect from the hub first.".to_string());
        }
        MachineRole::Worker => {
            return err_resp(
                StatusCode::CONFLICT,
                "Uninstall the worker service first.".to_string(),
            );
        }
        _ => {}
    }

    let was_hub = state.is_hub();
    let trimmed = body.name.trim();
    let name = if trimmed.is_empty() {
        state.effective_machine_name()
    } else {
        trimmed.to_string()
    };
    let rec = HubSetupRecord {
        enabled: true,
        name,
    };

    if let Err(e) = state.db.save_hub_setup(Some(&rec)) {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    *state.hub_setup.write().unwrap_or_else(|e| e.into_inner()) = Some(rec);

    let settings = match state.db.patch_settings(PatchSettingsReq {
        local_no_project_work: Some(!body.project_work),
        ..Default::default()
    }) {
        Ok(settings) => settings,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    start_in_app_listener(&state).await;

    if !was_hub {
        if let Err(e) = crate::sync::resume(&state) {
            eprintln!("[sync] could not start after hub setup: {e}");
        }
        crate::sync::start(&state);
    }

    if let Ok(nodes) = state.db.list_worker_nodes() {
        for node in nodes {
            if node.enabled && node.moved_to_hub.is_none() {
                state
                    .workers
                    .ensure_connection(state.app.clone(), node.id)
                    .await;
            }
        }
    }

    let info = match state.hub_info() {
        Ok(info) => info,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    state
        .events
        .publish(ServerEvent::HubInfoUpdated(info.clone()));
    state.events.publish(ServerEvent::SettingsUpdated(settings));
    Json(info).into_response()
}

pub(crate) async fn teardown_hub(
    State(state): State<ServerState>,
    Extension(auth): Extension<AuthContext>,
    member: Option<Extension<MemberDevice>>,
) -> Response {
    if let Err(resp) = owner_only(&auth, member.as_ref().map(|m| &m.0)) {
        return resp;
    }
    if !state.is_in_app_hub() {
        let msg = if state.hub_identity.hub {
            "This hub was started as a service and cannot be stopped here."
        } else {
            "This machine is not set up as a hub."
        };
        return err_resp(StatusCode::CONFLICT, msg.to_string());
    }

    if let Err(e) = state.db.save_hub_setup(None) {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    *state.hub_setup.write().unwrap_or_else(|e| e.into_inner()) = None;
    stop_in_app_listener(&state);

    let info = match state.hub_info() {
        Ok(info) => info,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    state
        .events
        .publish(ServerEvent::HubInfoUpdated(info.clone()));
    Json(info).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_app;
    use crate::db::Database;
    use crate::runtime::agent_registry::AgentRegistry;
    use roger_protocol::{HubInfo, JoinHubRequest, JoinHubResponse, PairingCodeResponse};
    use serde_json::json;
    use std::path::PathBuf;
    use uuid::Uuid;

    const TOKEN: &str = "setup-test-secret";

    fn temp_data_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("roger-hub-setup-{tag}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    struct Harness {
        addr: SocketAddr,
        dir: PathBuf,
        keep_dir: bool,
        state: ServerState,
        client: reqwest::Client,
        server: tokio::task::JoinHandle<()>,
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            unregister_server(&self.state.hub_identity.machine_id);
            self.server.abort();
            if !self.keep_dir {
                let _ = std::fs::remove_dir_all(&self.dir);
            }
        }
    }

    async fn start_harness(
        tag: &str,
        customize: impl FnOnce(&mut ServerState),
    ) -> Harness {
        let dir = temp_data_dir(tag);
        start_harness_in(dir, false, customize).await
    }

    async fn start_harness_in(
        dir: PathBuf,
        keep_dir: bool,
        customize: impl FnOnce(&mut ServerState),
    ) -> Harness {
        let db = Database::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();
        let mut state = ServerState::new_with_data_dir(db, agents, dir.clone(), 0);
        customize(&mut state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = build_app(state.clone(), Arc::new(TOKEN.to_string()));
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Harness {
            addr,
            dir,
            keep_dir,
            state,
            client: reqwest::Client::new(),
            server,
        }
    }

    #[tokio::test]
    async fn setup_turns_not_set_up_into_hub_and_persists_across_reopen() {
        let dir = temp_data_dir("persist");
        let h = start_harness_in(dir.clone(), true, |_| {}).await;

        let initial: HubInfo = h
            .client
            .get(format!("http://{}/api/hub", h.addr))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(initial.role, MachineRole::NotSetUp);
        assert!(!initial.hub);
        assert!(!initial.can_stop_hub);

        let resp = h
            .client
            .post(format!("http://{}/api/hub/setup", h.addr))
            .bearer_auth(TOKEN)
            .json(&HubSetup {
                name: "  Studio Mac  ".to_string(),
                project_work: false,
            })
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let info: HubInfo = resp.json().await.unwrap();
        assert_eq!(info.role, MachineRole::Hub);
        assert!(info.hub);
        assert!(info.can_stop_hub);
        assert_eq!(info.name, "Studio Mac");
        assert!(info.no_project_work);

        drop(h);

        let reopened_db = Database::open(&dir).unwrap();
        let reopened_agents = AgentRegistry::open(&dir).unwrap();
        let reopened = ServerState::new_with_data_dir(reopened_db, reopened_agents, dir.clone(), 0);
        let persisted = reopened.hub_info().unwrap();
        assert_eq!(persisted.role, MachineRole::Hub);
        assert!(persisted.hub);
        assert!(persisted.can_stop_hub);
        assert_eq!(persisted.name, "Studio Mac");
        assert!(persisted.no_project_work);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn teardown_returns_to_not_set_up_and_refuses_hub_serve() {
        let h = start_harness("teardown", |_| {}).await;

        let not_hub = h
            .client
            .delete(format!("http://{}/api/hub/setup", h.addr))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap();
        assert_eq!(not_hub.status(), StatusCode::CONFLICT);

        let up = h
            .client
            .post(format!("http://{}/api/hub/setup", h.addr))
            .bearer_auth(TOKEN)
            .json(&HubSetup {
                name: "Desk Hub".to_string(),
                project_work: true,
            })
            .send()
            .await
            .unwrap();
        assert_eq!(up.status(), StatusCode::OK);

        let down = h
            .client
            .delete(format!("http://{}/api/hub/setup", h.addr))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap();
        assert_eq!(down.status(), StatusCode::OK);
        let info: HubInfo = down.json().await.unwrap();
        assert_eq!(info.role, MachineRole::NotSetUp);
        assert!(!info.hub);
        assert!(!info.can_stop_hub);

        let service_hub = start_harness("service-hub", |state| {
            state.hub_identity.hub = true;
            state.hub_identity.name = "Service Hub".to_string();
        })
        .await;
        let refused = service_hub
            .client
            .delete(format!("http://{}/api/hub/setup", service_hub.addr))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn setup_refuses_worker_and_member_with_conflict() {
        let worker_h = start_harness("worker-refuse", |state| {
            state.set_worker_service_installed(true);
        })
        .await;
        let resp = worker_h
            .client
            .post(format!("http://{}/api/hub/setup", worker_h.addr))
            .bearer_auth(TOKEN)
            .json(&HubSetup {
                name: "Nope".to_string(),
                project_work: true,
            })
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CONFLICT);

        let hub_h = start_harness("member-hub", |state| {
            state.hub_identity.hub = true;
        })
        .await;
        let member_h = start_harness("member-refuse", |_| {}).await;
        let _ = crate::sync::connect_to(&member_h.state, &format!("http://{}", hub_h.addr), TOKEN)
            .await;
        assert_eq!(member_h.state.machine_role(), MachineRole::Member);

        let member_resp = member_h
            .client
            .post(format!("http://{}/api/hub/setup", member_h.addr))
            .bearer_auth(TOKEN)
            .json(&HubSetup {
                name: "Nope".to_string(),
                project_work: true,
            })
            .send()
            .await
            .unwrap();
        assert_eq!(member_resp.status(), StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn paired_member_can_call_in_app_hub_and_revoked_member_is_rejected() {
        let h = start_harness("paired-member", |_| {}).await;

        let setup_resp = h
            .client
            .post(format!("http://{}/api/hub/setup", h.addr))
            .bearer_auth(TOKEN)
            .json(&HubSetup {
                name: "In-App Hub".to_string(),
                project_work: true,
            })
            .send()
            .await
            .unwrap();
        assert_eq!(setup_resp.status(), StatusCode::OK);

        let pairing: PairingCodeResponse = h
            .client
            .post(format!("http://{}/api/hub/devices/pairings", h.addr))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();

        let join_resp = h
            .client
            .post(format!("http://{}/m/join", h.addr))
            .json(&JoinHubRequest {
                code: pairing.code,
                device_name: "Laptop".to_string(),
                machine_id: "mac-member-1".to_string(),
            })
            .send()
            .await
            .unwrap();
        assert_eq!(join_resp.status(), StatusCode::OK);
        let joined: JoinHubResponse = join_resp.json().await.unwrap();

        let hub_resp = h
            .client
            .get(format!("http://{}/api/hub", h.addr))
            .bearer_auth(&joined.token)
            .send()
            .await
            .unwrap();
        assert_eq!(hub_resp.status(), StatusCode::OK);

        let workers_resp = h
            .client
            .get(format!("http://{}/api/workers", h.addr))
            .bearer_auth(&joined.token)
            .send()
            .await
            .unwrap();
        assert_eq!(workers_resp.status(), StatusCode::OK);

        let hub_workers_resp = h
            .client
            .get(format!("http://{}/api/hub/workers", h.addr))
            .bearer_auth(&joined.token)
            .send()
            .await
            .unwrap();
        assert_eq!(hub_workers_resp.status(), StatusCode::OK);

        let adopt_resp = h
            .client
            .post(format!("http://{}/api/workers/adopt", h.addr))
            .bearer_auth(&joined.token)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_ne!(adopt_resp.status(), StatusCode::UNAUTHORIZED);
        assert_ne!(adopt_resp.status(), StatusCode::FORBIDDEN);

        let forbidden_setup = h
            .client
            .delete(format!("http://{}/api/hub/setup", h.addr))
            .bearer_auth(&joined.token)
            .send()
            .await
            .unwrap();
        assert_eq!(forbidden_setup.status(), StatusCode::FORBIDDEN);

        let revoke_resp = h
            .client
            .delete(format!(
                "http://{}/api/hub/devices/{}",
                h.addr, joined.device_id
            ))
            .bearer_auth(TOKEN)
            .send()
            .await
            .unwrap();
        assert_eq!(revoke_resp.status(), StatusCode::NO_CONTENT);

        let after_revoke = h
            .client
            .get(format!("http://{}/api/workers", h.addr))
            .bearer_auth(&joined.token)
            .send()
            .await
            .unwrap();
        assert_eq!(after_revoke.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn in_app_listener_starts_and_stops_dynamically() {
        let h = start_harness("listener-lifecycle", |_| {}).await;
        let app = build_app(h.state.clone(), Arc::new(TOKEN.to_string()));
        register_server(
            &h.state.hub_identity.machine_id,
            IpAddr::from([127, 0, 0, 2]),
            0,
            Arc::new(TOKEN.to_string()),
            app,
        );

        start_in_app_listener_with(&h.state, || Ok(IpAddr::from([127, 0, 0, 1]))).await;
        let install_url = h.state.devices.install_url().expect("public url set");
        let base = install_url.trim_end_matches("/m/");

        let health = h
            .client
            .get(format!("{base}/api/health"))
            .send()
            .await
            .unwrap();
        assert_eq!(health.status(), StatusCode::OK);

        stop_in_app_listener(&h.state);
        assert!(h.state.devices.install_url().is_none());
    }

    #[tokio::test]
    async fn transfer_precheck_allows_in_app_hub() {
        let h = start_harness("transfer-precheck", |_| {}).await;
        let resp = h
            .client
            .post(format!("http://{}/api/hub/setup", h.addr))
            .bearer_auth(TOKEN)
            .json(&HubSetup {
                name: "My Mac Hub".to_string(),
                project_work: true,
            })
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let node_id = "node_transfer_test";
        let now = chrono::Utc::now().to_rfc3339();
        let node = roger_backend_models::worker_types::WorkerNodeRecord {
            id: node_id.to_string(),
            worker_id: Some("w_1".to_string()),
            moved_to_hub: None,
            name: "Mini".to_string(),
            tailscale_url: "http://127.0.0.1:1".to_string(),
            token_secret_key: "worker_node_token_test".to_string(),
            enabled: true,
            no_project_work: false,
            auto_sync_configs: true,
            routing_priority: 0,
            max_slots_override: None,
            status: roger_backend_models::worker_types::WorkerNodeStatus::Offline,
            capabilities: Default::default(),
            telemetry: Default::default(),
            synced_config_hash: None,
            synced_config_at: None,
            last_seen_at: None,
            last_error: None,
            created_at: now.clone(),
            updated_at: now,
        };
        h.state.db.insert_worker_node(&node).unwrap();
        h.state
            .mcp
            .secrets()
            .set(&node.token_secret_key, "worker-tok")
            .unwrap();

        let report = crate::hub::transfer::run::check(&h.state, node_id)
            .await
            .unwrap();
        assert!(
            report.checks[0].ok,
            "in-app hub should pass the 'This machine' transfer precheck: {:?}",
            report.checks[0]
        );
    }
}
