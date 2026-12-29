use super::{err_resp, map_safe_file_err};
use super::super::merging::{capture_task_git_diff, capture_task_review_diff};
use super::super::review_jobs::{self, ReviewJob};
use super::super::runner::resolve_task_workspace;
use super::super::store;
use super::super::workspace_files::{
    image_content_type, read_safe_workspace_text, resolve_safe_workspace_path,
    SafeReadFileResponse, MAX_FILE_READ_BYTES, MAX_IMAGE_READ_BYTES,
};
use crate::coordination::state::AppState;
use crate::models::{ChangeGuideResponse, RankingState};
use crate::workspace::{git_diff, review_ranking};
use axum::{
    extract::{Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use std::path::{Component, Path as FsPath};

#[derive(Debug, Deserialize, Default)]
pub(super) struct PathQuery {
    #[serde(default)]
    path: String,
}


#[derive(Debug, Deserialize, Default)]
pub(super) struct GuideQuery {
    scope: Option<String>,
}


async fn task_guide(
    state: &AppState,
    task_id: &str,
    workspace: &FsPath,
    diff: &git_diff::ScopedGitDiff,
) -> ChangeGuideResponse {
    let subject = review_jobs::ranking_subject(task_id);
    let mut guide = review_ranking::saved_guide(state, workspace, diff, &subject, vec![]).await;
    if guide.review.state == RankingState::RulesOnly {
        match review_jobs::job_for(state, task_id) {
            Some(ReviewJob::Running { .. }) => guide.review.state = RankingState::Pending,
            Some(ReviewJob::Failed { key, error }) if key == guide.diff_fingerprint => {
                guide.review.state = RankingState::Failed;
                guide.review.error = Some(error);
            }
            _ => {}
        }
    }
    guide
}


pub(super) async fn api_task_diff(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let diff = capture_task_git_diff(&state, &task).await;
    Json(diff).into_response()
}


pub(super) async fn api_task_file(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<PathQuery>,
) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if let Some(node_id) = task
        .node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let trimmed = q.path.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return err_resp(StatusCode::BAD_REQUEST, "invalid path");
        }
        if FsPath::new(trimmed)
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        {
            return err_resp(
                StatusCode::FORBIDDEN,
                "Path traversal outside task workspace is not allowed",
            );
        }
        return match state
            .workers
            .fetch_remote_file(node_id, &task.id, trimmed.to_string())
            .await
        {
            Ok(content) => {
                let truncated = content.len() > MAX_FILE_READ_BYTES;
                let final_content = if truncated {
                    content.chars().take(MAX_FILE_READ_BYTES).collect()
                } else {
                    content
                };
                Json(SafeReadFileResponse {
                    path: trimmed.to_string(),
                    display_path: trimmed.to_string(),
                    content: final_content,
                    truncated,
                })
                .into_response()
            }
            Err(e) => err_resp(StatusCode::BAD_GATEWAY, e),
        };
    }
    let settings = state.db.get_settings().unwrap_or_default();
    let workspace = resolve_task_workspace(&state, &task, &settings);
    match read_safe_workspace_text(&workspace, &q.path) {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => map_safe_file_err(e),
    }
}


pub(super) async fn api_task_image(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<PathQuery>,
) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if let Some(node_id) = task
        .node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let trimmed = q.path.trim();
        if trimmed.is_empty() || trimmed.contains('\0') {
            return err_resp(StatusCode::BAD_REQUEST, "invalid path");
        }
        if FsPath::new(trimmed)
            .components()
            .any(|c| matches!(c, Component::ParentDir))
        {
            return err_resp(
                StatusCode::FORBIDDEN,
                "Path traversal outside task workspace is not allowed",
            );
        }
        if image_content_type(FsPath::new(trimmed)).is_none() {
            return err_resp(
                StatusCode::BAD_REQUEST,
                "Unsupported image extension (expected .png, .jpg, .jpeg, .webp, .gif, .svg)",
            );
        }
        return match state
            .workers
            .fetch_remote_image(&state, node_id, &task.id, trimmed.to_string())
            .await
        {
            Ok((mime, bytes)) => (
                StatusCode::OK,
                [
                    (header::CONTENT_TYPE, mime),
                    (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
                ],
                bytes,
            )
                .into_response(),
            Err(e) => err_resp(StatusCode::BAD_GATEWAY, e),
        };
    }
    let settings = state.db.get_settings().unwrap_or_default();
    let workspace = resolve_task_workspace(&state, &task, &settings);
    let (resolved, _) = match resolve_safe_workspace_path(&workspace, &q.path) {
        Ok(v) => v,
        Err(e) => return map_safe_file_err(e),
    };
    let Some(mime) = image_content_type(&resolved) else {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Unsupported image extension (expected .png, .jpg, .jpeg, .webp, .gif, .svg)",
        );
    };
    match std::fs::metadata(&resolved) {
        Ok(meta) if meta.len() > MAX_IMAGE_READ_BYTES => {
            return err_resp(StatusCode::PAYLOAD_TOO_LARGE, "Image exceeds size limit");
        }
        Ok(_) => {}
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("Failed to stat image: {e}")),
    }
    let bytes = match std::fs::read(&resolved) {
        Ok(b) => b,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("Failed to read image: {e}")),
    };
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, mime),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        bytes,
    )
        .into_response()
}


/// Reading never generates: it returns the guide the user asked for, if the diff still matches it.
pub(super) async fn api_task_guide(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<GuideQuery>,
) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let requested_scope = git_diff::normalize_guide_scope(q.scope.as_deref());
    let (scoped, workspace) = capture_task_review_diff(&state, &task, requested_scope).await;
    Json(task_guide(&state, &task.id, &workspace, &scoped).await).into_response()
}


/// The user's request for a guide: rules answer straight away and the AI pass follows.
pub(super) async fn api_task_guide_generate(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let (scoped, workspace) = capture_task_review_diff(&state, &task, "auto").await;
    if scoped.available && !scoped.files.is_empty() {
        let subject = review_jobs::ranking_subject(&task.id);
        if let Err(e) = review_ranking::mark_generated(&state, &subject, &scoped.diff_fingerprint) {
            return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
        }
        review_jobs::schedule_ranking(&state, &task.id);
    }
    Json(task_guide(&state, &task.id, &workspace, &scoped).await).into_response()
}

