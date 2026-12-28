use crate::app::{AppState, AuthContext};
use crate::coordination::orchestrator::vault_cards::VaultCardError;
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, FromRequestParts, Path as AxumPath, Query, State},
    http::{request::Parts, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use roger_protocol::{VaultApproveCardReq, VaultConfigUpdateReq, VaultSubmitCardReq};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::json;

const MAX_BODY: usize = 64 * 1024;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/vault/status", get(get_status))
        .route("/api/vault/config", put(put_config).delete(delete_config))
        .route("/api/vault/test", post(post_test))
        .route("/api/vault/projects", get(get_projects))
        .route("/api/vault/secrets", get(get_secrets))
        .route("/api/vault/cards", get(get_cards))
        .route("/api/vault/cards/{id}/submit", post(post_submit_card))
        .route("/api/vault/cards/{id}/approve", post(post_approve_card))
        .route("/api/vault/cards/{id}/dismiss", post(post_dismiss_card))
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

fn parse_body<T: DeserializeOwned>(body: &Bytes) -> Result<T, VaultCardError> {
    serde_json::from_slice(body)
        .map_err(|_| VaultCardError::Invalid("Invalid vault request payload.".into()))
}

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
        Err(err) => return err.into_response(),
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

async fn get_cards(_: UiOnly, State(state): State<AppState>) -> Response {
    Json(state.vault_cards.list_pending()).into_response()
}

async fn post_submit_card(
    _: UiOnly,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Bytes,
) -> Response {
    respond(
        async {
            let req: VaultSubmitCardReq = parse_body(&body)?;
            state.vault_cards.submit_card(&state, &id, req).await
        }
        .await,
    )
}

async fn post_approve_card(
    _: UiOnly,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Bytes,
) -> Response {
    respond(
        async {
            let req: VaultApproveCardReq = if body.is_empty() {
                VaultApproveCardReq::default()
            } else {
                parse_body(&body)?
            };
            state.vault_cards.approve_card(&state, &id, req).await
        }
        .await,
    )
}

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
