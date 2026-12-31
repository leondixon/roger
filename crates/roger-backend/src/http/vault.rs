use crate::app::{AppState, AuthContext, ServerState};
#[cfg(feature = "desktop")]
use crate::coordination::orchestrator::vault_cards::VaultCardError;
use crate::models::Project;
use crate::vault::VaultError;
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, FromRequestParts, Path as AxumPath, Query, State},
    http::{request::Parts, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
#[cfg(feature = "desktop")]
use roger_protocol::{VaultApproveCardReq, VaultSubmitCardReq};
use roger_protocol::{PutProjectSecretReq, VaultConfigUpdateReq};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::json;

const MAX_BODY: usize = 64 * 1024;

pub fn router() -> Router<ServerState> {
    let router = Router::new()
        .route("/api/vault/status", get(get_status))
        .route("/api/vault/config", put(put_config).delete(delete_config))
        .route("/api/vault/test", post(post_test))
        .route("/api/vault/projects", get(get_projects))
        .route("/api/vault/secrets", get(get_secrets));
    #[cfg(feature = "desktop")]
    let router = router
        .route("/api/vault/cards", get(get_cards))
        .route("/api/vault/cards/{id}/submit", post(post_submit_card))
        .route("/api/vault/cards/{id}/approve", post(post_approve_card))
        .route("/api/vault/cards/{id}/dismiss", post(post_dismiss_card));
    router
        .route("/api/projects/{id}/secrets", get(get_project_secrets))
        .route(
            "/api/projects/{id}/secrets/{key}",
            put(put_project_secret).delete(delete_project_secret),
        )
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

struct UiOnly;

impl<S: Send + Sync> FromRequestParts<S> for UiOnly {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        match parts.extensions.get::<AuthContext>() {
            Some(AuthContext::AgentSession(_)) => Err(error_response(
                StatusCode::FORBIDDEN,
                "Vault endpoints are only accessible from the Roger UI.",
            )),
            _ => Ok(Self),
        }
    }
}

#[derive(Debug, Deserialize, Default)]
struct SecretsQuery {
    #[serde(default)]
    project_id: Option<String>,
}

fn error_response(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

fn parse_body<T: DeserializeOwned>(body: &Bytes) -> Result<T, Response> {
    serde_json::from_slice(body)
        .map_err(|_| error_response(StatusCode::BAD_REQUEST, "Invalid vault request payload."))
}

#[cfg(feature = "desktop")]
fn respond<T: serde::Serialize>(result: Result<T, VaultCardError>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn get_status(_: UiOnly, State(state): State<AppState>) -> Response {
    Json(state.vault.status()).into_response()
}

async fn put_config(_: UiOnly, State(state): State<AppState>, body: Bytes) -> Response {
    let req: VaultConfigUpdateReq = match parse_body(&body) {
        Ok(req) => req,
        Err(response) => return response,
    };
    match state.vault.save_config(req) {
        Ok(status) => Json(status).into_response(),
        Err(err) => error_response(StatusCode::BAD_REQUEST, &err),
    }
}

async fn delete_config(_: UiOnly, State(state): State<AppState>) -> Response {
    match state.vault.clear_config() {
        Ok(status) => Json(status).into_response(),
        Err(err) => error_response(StatusCode::INTERNAL_SERVER_ERROR, &err),
    }
}

async fn post_test(_: UiOnly, State(state): State<AppState>) -> Response {
    Json(state.vault.test_connection().await).into_response()
}

async fn get_projects(_: UiOnly, State(state): State<AppState>) -> Response {
    match state.vault.list_projects().await {
        Ok(projects) => Json(projects).into_response(),
        Err(err) => error_response(StatusCode::BAD_GATEWAY, &err),
    }
}

async fn get_secrets(
    _: UiOnly,
    State(state): State<AppState>,
    Query(query): Query<SecretsQuery>,
) -> Response {
    match state.vault.list_secrets(query.project_id.as_deref()).await {
        Ok(secrets) => Json(secrets).into_response(),
        Err(err) => error_response(StatusCode::BAD_GATEWAY, &err),
    }
}

#[cfg(feature = "desktop")]
async fn get_cards(_: UiOnly, State(state): State<AppState>) -> Response {
    Json(state.vault_cards.list_pending()).into_response()
}

#[cfg(feature = "desktop")]
async fn post_submit_card(
    _: UiOnly,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Bytes,
) -> Response {
    let req: VaultSubmitCardReq = match parse_body(&body) {
        Ok(req) => req,
        Err(response) => return response,
    };
    respond(state.vault_cards.submit_card(&state, &id, req).await)
}

#[cfg(feature = "desktop")]
async fn post_approve_card(
    _: UiOnly,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Bytes,
) -> Response {
    let req: VaultApproveCardReq = if body.is_empty() {
        VaultApproveCardReq::default()
    } else {
        match parse_body(&body) {
            Ok(req) => req,
            Err(response) => return response,
        }
    };
    respond(state.vault_cards.approve_card(&state, &id, req).await)
}

#[cfg(feature = "desktop")]
async fn post_dismiss_card(
    _: UiOnly,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    respond(
        state
            .vault_cards
            .dismiss_card(&state, &id)
            .await
            .map(|()| json!({ "ok": true, "dismissed": true })),
    )
}

fn project_not_found() -> Response {
    error_response(StatusCode::NOT_FOUND, "Project not found")
}

fn find_project(state: &AppState, id: &str) -> Result<Project, Response> {
    match state.db.get_project(id) {
        Ok(Some(project)) => Ok(project),
        Ok(None) => Err(project_not_found()),
        Err(err) => Err(error_response(StatusCode::INTERNAL_SERVER_ERROR, &err)),
    }
}

fn vault_error_response(err: &VaultError) -> Response {
    let status = match err {
        VaultError::NotConnected
        | VaultError::NoProject
        | VaultError::Invalid(_)
        | VaultError::NotFound(_) => StatusCode::BAD_REQUEST,
        VaultError::AlreadyStored(_) | VaultError::Duplicate(_) => StatusCode::CONFLICT,
        VaultError::Bitwarden(_) => StatusCode::BAD_GATEWAY,
        VaultError::Storage(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    error_response(status, &err.to_string())
}

async fn get_project_secrets(
    _: UiOnly,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    match find_project(&state, &id) {
        Ok(project) => Json(state.vault.project_secrets(&project).await).into_response(),
        Err(response) => response,
    }
}

async fn put_project_secret(
    _: UiOnly,
    State(state): State<AppState>,
    AxumPath((id, key)): AxumPath<(String, String)>,
    body: Bytes,
) -> Response {
    let project = match find_project(&state, &id) {
        Ok(project) => project,
        Err(response) => return response,
    };
    let req: PutProjectSecretReq = match parse_body(&body) {
        Ok(req) => req,
        Err(response) => return response,
    };
    match state
        .vault
        .put_project_secret(&state.db, &project, &key, req)
        .await
    {
        Ok(secret) => Json(secret).into_response(),
        Err(err) => vault_error_response(&err),
    }
}

async fn delete_project_secret(
    _: UiOnly,
    State(state): State<AppState>,
    AxumPath((id, key)): AxumPath<(String, String)>,
) -> Response {
    match state.db.remove_project_vault_key(&id, &key) {
        Ok(true) => Json(json!({ "ok": true })).into_response(),
        Ok(false) => project_not_found(),
        Err(err) => error_response(StatusCode::INTERNAL_SERVER_ERROR, &err),
    }
}
