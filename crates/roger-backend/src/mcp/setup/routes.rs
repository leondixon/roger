//! The HTTP API behind the setup card. Only the UI may use it: a card's buttons are the user's
//! consent, so an agent session is refused even if the auth middleware let it through.

use super::types::SetupStep;
use super::{McpSetups, OpenRequest, SetupError};
use crate::app::{ServerState, AuthContext};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, FromRequestParts, Path, State},
    http::{request::Parts, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;

const MAX_BODY: usize = 64 * 1024;

pub fn router() -> Router<ServerState> {
    Router::new()
        .route("/api/mcp/setups", get(list).post(open))
        .route("/api/mcp/setups/{id}/select", post(select))
        .route("/api/mcp/setups/{id}/custom", post(custom))
        .route("/api/mcp/setups/{id}/approve", post(approve))
        .route("/api/mcp/setups/{id}/connect/oauth", post(connect_oauth))
        .route("/api/mcp/setups/{id}/connect/values", post(connect_values))
        .route("/api/mcp/setups/{id}/test", post(test))
        .route("/api/mcp/setups/{id}/finish", post(finish))
        .route("/api/mcp/setups/{id}/back", post(back))
        .route("/api/mcp/setups/{id}/access", post(access))
        .route("/api/mcp/setups/{id}/sign-out", post(sign_out))
        .route("/api/mcp/setups/{id}/remove", post(remove))
        .route("/api/mcp/setups/{id}/dismiss", post(dismiss))
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

struct UiOnly;

impl<S: Send + Sync> FromRequestParts<S> for UiOnly {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        match parts.extensions.get::<AuthContext>() {
            Some(AuthContext::AgentSession(_)) => Err(error(
                StatusCode::FORBIDDEN,
                "Only you can do this, from the card in Roger.",
            )),
            _ => Ok(Self),
        }
    }
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({ "error": message }))).into_response()
}

impl IntoResponse for SetupError {
    fn into_response(self) -> Response {
        let status = match self {
            SetupError::NotFound(_) => StatusCode::NOT_FOUND,
            SetupError::Invalid(_) => StatusCode::BAD_REQUEST,
            SetupError::Conflict(_) => StatusCode::CONFLICT,
            SetupError::Failed(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        error(status, self.message())
    }
}

/// A body can hold keys, and serde's errors quote their input, so the message is fixed.
fn parse<T: DeserializeOwned>(body: &Bytes) -> Result<T, SetupError> {
    serde_json::from_slice(body)
        .map_err(|_| SetupError::Invalid("Roger couldn't read that request.".into()))
}

fn respond<T: serde::Serialize>(result: Result<T, SetupError>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(e) => e.into_response(),
    }
}

fn setups(state: &ServerState) -> McpSetups {
    state.mcp_setups.clone()
}

#[derive(Deserialize)]
struct OpenBody {
    #[serde(default)]
    query: String,
    #[serde(default)]
    mode: Option<super::types::SetupMode>,
    #[serde(default)]
    server_id: Option<String>,
    #[serde(default)]
    confirm_remove: bool,
}

#[derive(Deserialize)]
struct SelectBody {
    candidate_id: String,
    #[serde(default)]
    option_id: Option<String>,
}

#[derive(Deserialize)]
struct CustomBody {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    command_line: Option<String>,
}

#[derive(Deserialize)]
struct ApproveBody {
    target: String,
}

#[derive(Deserialize)]
struct ValuesBody {
    values: HashMap<String, String>,
}

#[derive(Deserialize)]
struct FinishBody {
    #[serde(default)]
    agents: Vec<String>,
    #[serde(default)]
    repos: Vec<String>,
    #[serde(default)]
    allow_failed: bool,
}

#[derive(Deserialize)]
struct BackBody {
    step: SetupStep,
}

#[derive(Deserialize)]
struct AccessBody {
    agents: Vec<String>,
    repos: Vec<String>,
}

async fn list(_: UiOnly, State(state): State<ServerState>) -> Response {
    Json(state.mcp_setups.list()).into_response()
}

async fn open(_: UiOnly, State(state): State<ServerState>, body: Bytes) -> Response {
    respond(parse::<OpenBody>(&body).and_then(|body| {
        setups(&state).open_card(
            &state,
            OpenRequest {
                query: body.query,
                edit: body.mode == Some(super::types::SetupMode::Edit),
                server_id: body.server_id,
                confirm_remove: body.confirm_remove,
                ..Default::default()
            },
        )
    }))
}

async fn select(
    _: UiOnly,
    State(state): State<ServerState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    respond(
        async {
            let body: SelectBody = parse(&body)?;
            setups(&state)
                .select(&state, &id, &body.candidate_id, body.option_id.as_deref())
                .await
        }
        .await,
    )
}

async fn custom(
    _: UiOnly,
    State(state): State<ServerState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    respond(
        async {
            let body: CustomBody = parse(&body)?;
            setups(&state)
                .custom(
                    &state,
                    &id,
                    body.url.as_deref(),
                    body.command_line.as_deref(),
                )
                .await
        }
        .await,
    )
}

async fn approve(
    _: UiOnly,
    State(state): State<ServerState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    respond(
        async {
            let body: ApproveBody = parse(&body)?;
            setups(&state).approve(&state, &id, &body.target).await
        }
        .await,
    )
}

async fn connect_oauth(
    _: UiOnly,
    State(state): State<ServerState>,
    Path(id): Path<String>,
) -> Response {
    respond(
        setups(&state)
            .connect_oauth(&state, &id)
            .await
            .map(|(auth_url, setup)| json!({ "auth_url": auth_url, "setup": setup })),
    )
}

async fn connect_values(
    _: UiOnly,
    State(state): State<ServerState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    respond(
        async {
            let body: ValuesBody = parse(&body)?;
            setups(&state)
                .connect_values(&state, &id, body.values)
                .await
        }
        .await,
    )
}

async fn test(_: UiOnly, State(state): State<ServerState>, Path(id): Path<String>) -> Response {
    respond(setups(&state).test(&state, &id).await)
}

async fn finish(
    _: UiOnly,
    State(state): State<ServerState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    respond(
        async {
            let body: FinishBody = parse(&body)?;
            setups(&state)
                .finish(&state, &id, body.agents, body.repos, body.allow_failed)
                .await
        }
        .await,
    )
}

async fn back(
    _: UiOnly,
    State(state): State<ServerState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    respond(
        async {
            let body: BackBody = parse(&body)?;
            setups(&state).back(&state, &id, body.step).await
        }
        .await,
    )
}

async fn access(
    _: UiOnly,
    State(state): State<ServerState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    respond(
        async {
            let body: AccessBody = parse(&body)?;
            setups(&state)
                .access(&state, &id, body.agents, body.repos)
                .await
        }
        .await,
    )
}

async fn sign_out(_: UiOnly, State(state): State<ServerState>, Path(id): Path<String>) -> Response {
    respond(setups(&state).sign_out(&state, &id).await)
}

async fn remove(_: UiOnly, State(state): State<ServerState>, Path(id): Path<String>) -> Response {
    respond(
        setups(&state)
            .remove(&state, &id)
            .await
            .map(|()| json!({ "removed": true })),
    )
}

async fn dismiss(_: UiOnly, State(state): State<ServerState>, Path(id): Path<String>) -> Response {
    respond(
        setups(&state)
            .dismiss(&state, &id)
            .await
            .map(|()| json!({ "dismissed": true })),
    )
}
