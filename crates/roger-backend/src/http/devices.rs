use crate::app::{ServerState, AuthContext};
use crate::auth::devices::{
    fill_random, hash_token, now_unix, PairError, DEVICE_COOKIE_MAX_AGE_SECS,
};
use crate::events::ServerEvent;
use crate::http::err_resp;
use axum::{
    extract::{Extension, Path, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use roger_db::DeviceRecord;
use roger_protocol::{
    DeviceScope, DeviceView, DevicesResponse, JoinHubRequest, JoinHubResponse, PairDeviceRequest,
    PairDeviceResponse, PairingCodeResponse, DEVICE_COOKIE_NAME, DEVICE_TOKEN_PREFIX,
};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn view_of(rec: DeviceRecord) -> DeviceView {
    DeviceView {
        id: rec.id,
        name: rec.name,
        scope: match rec.scope.as_str() {
            "mobile" => DeviceScope::Mobile,
            "member" => DeviceScope::Member,
            _ => DeviceScope::Unknown,
        },
        created_at: rec.created_at,
        last_seen_at: rec.last_seen_at,
        revoked_at: rec.revoked_at,
        machine_id: rec.machine_id,
    }
}

fn list_response(state: &ServerState) -> Result<DevicesResponse, String> {
    Ok(DevicesResponse {
        devices: state.db.list_devices()?.into_iter().map(view_of).collect(),
    })
}

fn publish_devices(state: &ServerState) {
    if let Ok(list) = list_response(state) {
        state.events.publish(ServerEvent::DevicesUpdated(list));
    }
}

fn master_only(auth: &Option<Extension<AuthContext>>) -> Result<(), Response> {
    match auth {
        Some(Extension(AuthContext::UiClient)) => Ok(()),
        _ => Err(err_resp(
            StatusCode::FORBIDDEN,
            "Forbidden: this needs the hub token".to_string(),
        )),
    }
}

async fn create_pairing(
    State(state): State<ServerState>,
    auth: Option<Extension<AuthContext>>,
) -> Response {
    if let Err(resp) = master_only(&auth) {
        return resp;
    }
    issue_pairing(&state)
}

fn issue_pairing(state: &ServerState) -> Response {
    let (code, expires_at) = state.devices.issue_code();
    Json(PairingCodeResponse {
        code,
        expires_at,
        install_url: state.devices.install_url(),
    })
    .into_response()
}

async fn list_devices(
    State(state): State<ServerState>,
    auth: Option<Extension<AuthContext>>,
) -> Response {
    if let Err(resp) = master_only(&auth) {
        return resp;
    }
    list_local(&state)
}

fn list_local(state: &ServerState) -> Response {
    match list_response(state) {
        Ok(list) => Json(list).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn revoke_device(
    State(state): State<ServerState>,
    auth: Option<Extension<AuthContext>>,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = master_only(&auth) {
        return resp;
    }
    revoke_local(&state, &id)
}

fn end_device(state: &ServerState, id: &str) {
    state.devices.close_sockets(id);
    state.views.forget_device(id);
}

fn revoke_local(state: &ServerState, id: &str) -> Response {
    match state.db.revoke_device(id, now_unix()) {
        Ok(true) => {
            end_device(state, id);
            publish_devices(state);
            StatusCode::NO_CONTENT.into_response()
        }
        Ok(false) => err_resp(StatusCode::NOT_FOUND, "Device not found".to_string()),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn current_device(
    State(state): State<ServerState>,
    auth: Option<Extension<AuthContext>>,
) -> Response {
    let Some(Extension(AuthContext::Device(id))) = auth else {
        return err_resp(StatusCode::UNAUTHORIZED, "Unauthorized".to_string());
    };
    match state.db.get_device(&id) {
        Ok(Some(rec)) => Json(view_of(rec)).into_response(),
        Ok(None) => err_resp(StatusCode::UNAUTHORIZED, "Unauthorized".to_string()),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

fn pair_failed(status: StatusCode) -> Response {
    err_resp(status, "Pairing failed. Ask for a new code.".to_string())
}

pub(crate) async fn pair_device(
    State(state): State<ServerState>,
    Json(req): Json<PairDeviceRequest>,
) -> Response {
    match state.devices.redeem(&req.code) {
        Ok(()) => {}
        Err(PairError::RateLimited) => return pair_failed(StatusCode::TOO_MANY_REQUESTS),
        Err(PairError::Invalid) => return pair_failed(StatusCode::BAD_REQUEST),
    }
    let (id, token) = device_token();
    let name = device_name(&req.device_name, "Phone");
    if let Err(e) = state
        .db
        .insert_device(&id, &name, &hash_token(&token), "mobile", now_unix())
    {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    publish_devices(&state);
    let cookie = format!(
        "{DEVICE_COOKIE_NAME}={token}; HttpOnly; Secure; SameSite=Strict; Path=/; Max-Age={DEVICE_COOKIE_MAX_AGE_SECS}"
    );
    let mut resp = Json(PairDeviceResponse { device_id: id }).into_response();
    resp.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&cookie).expect("cookie is ASCII"),
    );
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn device_token() -> (String, String) {
    let mut secret = [0u8; 32];
    fill_random(&mut secret);
    let token = format!("{DEVICE_TOKEN_PREFIX}{}", hex(&secret));
    let id = format!("dev_{}", uuid::Uuid::new_v4().simple());
    (id, token)
}

fn device_name(raw: &str, fallback: &str) -> String {
    let name = raw.trim();
    let name = if name.is_empty() { fallback } else { name };
    name.chars().take(80).collect()
}

pub(crate) async fn join_hub(
    State(state): State<ServerState>,
    Json(req): Json<JoinHubRequest>,
) -> Response {
    if !state.hub_identity.hub {
        return err_resp(StatusCode::CONFLICT, "That Roger is not a hub.".to_string());
    }
    let machine = req.machine_id.trim();
    if machine.is_empty() || machine == state.sync.machine() {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "This Mac's identity is missing or the same as the hub's.".to_string(),
        );
    }
    match state.devices.redeem(&req.code) {
        Ok(()) => {}
        Err(PairError::RateLimited) => return pair_failed(StatusCode::TOO_MANY_REQUESTS),
        Err(PairError::Invalid) => return pair_failed(StatusCode::BAD_REQUEST),
    }
    let (id, token) = device_token();
    let name = device_name(&req.device_name, "Mac");
    let now = now_unix();
    let replaced = match state.db.revoke_member_devices_for_machine(machine, now) {
        Ok(replaced) => replaced,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if let Err(e) = state
        .db
        .insert_member_device(&id, &name, &hash_token(&token), machine, now)
    {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    for old in &replaced {
        end_device(&state, old);
    }
    publish_devices(&state);
    let mut resp = Json(JoinHubResponse {
        device_id: id,
        token,
    })
    .into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn hub_device_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

async fn hub_devices(
    State(state): State<ServerState>,
    auth: Option<Extension<AuthContext>>,
) -> Response {
    if let Err(resp) = master_only(&auth) {
        return resp;
    }
    if state.hub_identity.hub {
        return list_local(&state);
    }
    crate::sync::forward_to_hub(&state, reqwest::Method::GET, "/api/hub/devices", None).await
}

async fn hub_pairing(
    State(state): State<ServerState>,
    auth: Option<Extension<AuthContext>>,
) -> Response {
    if let Err(resp) = master_only(&auth) {
        return resp;
    }
    if state.hub_identity.hub {
        return issue_pairing(&state);
    }
    crate::sync::forward_to_hub(&state, reqwest::Method::POST, "/api/hub/devices/pairings", None).await
}

async fn hub_revoke(
    State(state): State<ServerState>,
    auth: Option<Extension<AuthContext>>,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = master_only(&auth) {
        return resp;
    }
    if !hub_device_id(&id) {
        return err_resp(StatusCode::NOT_FOUND, "Device not found".to_string());
    }
    if state.hub_identity.hub {
        return revoke_local(&state, &id);
    }
    crate::sync::forward_to_hub(
        &state,
        reqwest::Method::DELETE,
        &format!("/api/hub/devices/{id}"),
        None,
    )
    .await
}

pub fn router() -> Router<ServerState> {
    Router::new()
        .route("/api/devices/pairings", post(create_pairing))
        .route("/api/devices", get(list_devices))
        .route("/api/devices/me", get(current_device))
        .route("/api/devices/{id}", delete(revoke_device))
        .route("/api/hub/devices", get(hub_devices))
        .route("/api/hub/devices/pairings", post(hub_pairing))
        .route("/api/hub/devices/{id}", delete(hub_revoke))
}

