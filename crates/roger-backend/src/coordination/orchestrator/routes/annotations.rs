use super::err_resp;
use super::super::store::{self, CreateOrchAnnotationParams, UpdateOrchAnnotationParams};
use crate::coordination::state::AppState;
use crate::models::Attachment;
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;

#[derive(Debug, Deserialize, Default)]
pub(super) struct CreateAnnotationBody {
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    body: String,
    #[serde(default)]
    quote: Option<String>,
    #[serde(default)]
    heading: Option<String>,
    #[serde(default)]
    line_start: Option<i64>,
    #[serde(default)]
    line_end: Option<i64>,
    #[serde(default)]
    variant_id: Option<String>,
    #[serde(default)]
    x_pct: Option<f64>,
    #[serde(default)]
    y_pct: Option<f64>,
    #[serde(default)]
    selector: Option<String>,
    #[serde(default)]
    element_label: Option<String>,
    #[serde(default)]
    viewport: Option<String>,
    #[serde(default)]
    attachments: Vec<Attachment>,
}


#[derive(Debug, Deserialize, Default)]
pub(super) struct UpdateAnnotationBody {
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    attachments: Option<Vec<Attachment>>,
    #[serde(default)]
    status: Option<String>,
}


#[derive(Debug, Deserialize, Default)]
struct MarkAnnotationsSentBody {
    #[serde(default)]
    ids: Option<Vec<String>>,
}


pub(super) async fn api_list_artifact_annotations(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    match store::get_artifact(&state.db, &id) {
        Ok(Some(_)) => {}
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    match store::list_artifact_annotations(&state.db, &id) {
        Ok(annotations) => Json(json!({ "annotations": annotations })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}


pub(super) async fn api_create_artifact_annotation(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CreateAnnotationBody>,
) -> Response {
    let artifact = match store::get_artifact(&state.db, &id) {
        Ok(Some(a)) => a,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    match store::create_artifact_annotation(
        &state.db,
        CreateOrchAnnotationParams {
            artifact_id: artifact.id,
            task_id: artifact.task_id,
            kind: body.kind,
            body: body.body,
            quote: body.quote,
            heading: body.heading,
            line_start: body.line_start,
            line_end: body.line_end,
            variant_id: body.variant_id,
            x_pct: body.x_pct,
            y_pct: body.y_pct,
            selector: body.selector,
            element_label: body.element_label,
            viewport: body.viewport,
            attachments: body.attachments,
        },
    ) {
        Ok(ann) => (StatusCode::CREATED, Json(ann)).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}


pub(super) async fn api_update_artifact_annotation(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdateAnnotationBody>,
) -> Response {
    match store::update_artifact_annotation(
        &state.db,
        &id,
        UpdateOrchAnnotationParams {
            body: body.body,
            attachments: body.attachments,
            status: body.status,
        },
    ) {
        Ok(Some(ann)) => Json(ann).into_response(),
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Annotation not found"),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}


pub(super) async fn api_delete_artifact_annotation(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    match store::delete_artifact_annotation(&state.db, &id) {
        Ok(true) => Json(json!({ "deleted": true, "id": id })).into_response(),
        Ok(false) => err_resp(StatusCode::NOT_FOUND, "Annotation not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}


pub(super) async fn api_mark_artifact_annotations_sent(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let parsed: MarkAnnotationsSentBody =
        if body.is_empty() || body.iter().all(|b| b.is_ascii_whitespace()) {
            MarkAnnotationsSentBody::default()
        } else {
            serde_json::from_slice(&body).unwrap_or_default()
        };
    match store::get_artifact(&state.db, &id) {
        Ok(Some(_)) => {}
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    match store::mark_artifact_annotations_sent(&state.db, &id, parsed.ids.as_deref()) {
        Ok(annotations) => Json(json!({ "annotations": annotations })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

