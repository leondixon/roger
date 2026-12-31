use super::err_resp;
use super::super::decisions::{dismiss_decision, resolve_card};
#[cfg(feature = "desktop")]
use super::super::plan_explainer;
#[cfg(feature = "desktop")]
use super::super::store;
use super::super::subthreads;
use crate::state::AppState;
use crate::models::Attachment;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use roger_protocol::RoutingPick;
use serde::Deserialize;
use serde_json::json;

#[derive(Debug, Deserialize)]
pub(super) struct ResolveDecisionBody {
    #[serde(default)]
    pub answer: String,
    #[serde(default)]
    pub option_id: Option<String>,
    #[serde(default)]
    pub action: Option<String>,
    #[serde(default)]
    pub resume: Option<bool>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub routing: Option<RoutingPick>,
}


#[derive(Debug, Deserialize)]
pub(super) struct ContinueResultsBody {
    #[serde(default)]
    pub picked_ids: Vec<String>,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub mode: Option<String>,
}


pub(super) async fn api_resolve_decision(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ResolveDecisionBody>,
) -> Response {
    let resume = body.resume.unwrap_or(true);
    match resolve_card(
        &state,
        &id,
        &body.answer,
        body.option_id.as_deref(),
        body.action.as_deref(),
        resume,
        body.attachments,
        body.model.as_deref(),
        body.agent_id.as_deref(),
        body.routing.as_ref(),
    )
    .await
    {
        Ok(decision) => Json(decision).into_response(),
        Err(refusal) => match refusal.code {
            Some(code) => (
                refusal.status,
                Json(json!({ "error": refusal.message, "code": code })),
            )
                .into_response(),
            None => err_resp(refusal.status, refusal.message),
        },
    }
}


pub(super) async fn api_show_results(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match subthreads::show_results(&state, &id).await {
        Ok(task) => Json(task).into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}


/// why: Detached so a client disconnect can't stop between the merge and the parent's next turn.
pub(super) async fn api_continue_results(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<ContinueResultsBody>,
) -> Response {
    let handle = tokio::spawn(async move {
        subthreads::continue_with(
            &state,
            &id,
            &body.picked_ids,
            &body.note,
            body.attachments,
            body.mode.as_deref(),
        )
        .await
    });
    match handle.await {
        Ok(Ok(decision)) => Json(decision).into_response(),
        Ok(Err((status, msg))) => err_resp(status, msg),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}


pub(super) async fn api_dismiss_decision(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    match dismiss_decision(&state, &id).await {
        Ok(dismissed) => Json(dismissed).into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}

#[cfg(feature = "desktop")]
pub(super) async fn api_retry_plan_explainer(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    let decision = match store::get_decision(&state.db, &id) {
        Ok(Some(d)) => d,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Decision not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if decision.kind != "plan" {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Only plan decisions support explainer videos",
        );
    }
    if let Err(e) = plan_explainer::retry_for_decision(&state, &decision) {
        return err_resp(StatusCode::BAD_REQUEST, e);
    }
    Json(json!({ "ok": true, "status": "queued" })).into_response()
}


#[cfg(feature = "desktop")]
pub(super) async fn api_generate_task_explainer(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if let Err(e) = plan_explainer::generate_for_task(&state, &task) {
        return err_resp(StatusCode::BAD_REQUEST, e);
    }
    Json(json!({ "ok": true, "status": "queued" })).into_response()
}

