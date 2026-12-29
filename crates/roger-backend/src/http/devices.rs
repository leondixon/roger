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
    DeviceScope, DeviceView, DevicesResponse, PairDeviceRequest, PairDeviceResponse,
    PairingCodeResponse, DEVICE_COOKIE_NAME, DEVICE_TOKEN_PREFIX,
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
            _ => DeviceScope::Unknown,
        },
        created_at: rec.created_at,
        last_seen_at: rec.last_seen_at,
        revoked_at: rec.revoked_at,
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
    match list_response(&state) {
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
    match state.db.revoke_device(&id, now_unix()) {
        Ok(true) => {
            state.devices.close_sockets(&id);
            publish_devices(&state);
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
    let mut secret = [0u8; 32];
    fill_random(&mut secret);
    let token = format!("{DEVICE_TOKEN_PREFIX}{}", hex(&secret));
    let id = format!("dev_{}", uuid::Uuid::new_v4().simple());
    let name = req.device_name.trim();
    let name = if name.is_empty() { "Phone" } else { name };
    let name: String = name.chars().take(80).collect();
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

pub fn router() -> Router<ServerState> {
    Router::new()
        .route("/api/devices/pairings", post(create_pairing))
        .route("/api/devices", get(list_devices))
        .route("/api/devices/me", get(current_device))
        .route("/api/devices/{id}", delete(revoke_device))
}

