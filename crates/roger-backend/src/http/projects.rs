use crate::app::AppState;
use super::err_resp;
use crate::coordination::orchestrator::origin_sync;
use crate::db::ProjectWriteError;
use crate::events::ServerEvent;
use crate::models::{
    CreateProjectReq, Project, UpdateProjectReq,
};
use crate::workspace::repo_index;
use roger_protocol::SetProjectOriginReq;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::json;
use std::path::PathBuf;

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/projects", get(list_projects).post(create_project))
        .route("/api/projects/origin-status", get(list_project_origin_statuses))
        .route("/api/projects/repo-indexes", get(list_project_repo_indexes))
        .route(
            "/api/projects/repo-indexes/reindex",
            post(reindex_all_projects),
        )
        .route(
            "/api/projects/{id}",
            get(get_project)
                .patch(update_project)
                .delete(delete_project),
        )
        .route("/api/projects/{id}/sync-origin", post(sync_project_origin))
        .route("/api/projects/{id}/origin", post(set_project_origin))
        .route(
            "/api/projects/{id}/repo-index",
            get(get_project_repo_index).post(reindex_project),
        )
        .route(
            "/api/projects/{id}/repo-index/refine",
            post(refine_project_repo_index),
        )
}

// ============================================================================
// Projects
// ============================================================================

async fn list_projects(State(state): State<AppState>) -> Response {
    match state.db.list_projects() {
        Ok(projects) => Json(projects).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn get_project(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.db.get_project(&id) {
        Ok(Some(p)) => Json(p).into_response(),
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Project not found".into()),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

fn spawn_project_repo_index(state: AppState, project: Project) {
    let trimmed = project.path.trim().to_string();
    if trimmed.is_empty() {
        return;
    }
    tokio::spawn(async move {
        let pid = project.id.clone();
        let name = project.name.clone();
        let path = PathBuf::from(trimmed);
        let built = tokio::task::spawn_blocking(move || {
            repo_index::build_repo_index(&pid, &name, &path)
        })
        .await;
        if let Ok(Ok(index)) = built {
            if state.db.upsert_repo_index(&index).is_ok() {
                state.events.publish(ServerEvent::RepoIndexUpdated(index));
            }
        }
    });
}

async fn index_project_now(
    state: &AppState,
    project: &Project,
) -> Result<repo_index::ProjectRepoIndex, String> {
    let trimmed = project.path.trim().to_string();
    if trimmed.is_empty() {
        return Err("Project has no folder path".to_string());
    }
    let pid = project.id.clone();
    let name = project.name.clone();
    let path = PathBuf::from(trimmed);
    let index = tokio::task::spawn_blocking(move || {
        repo_index::build_repo_index(&pid, &name, &path)
    })
    .await
    .map_err(|e| format!("Repo index task failed: {e}"))??;
    state.db.upsert_repo_index(&index)?;
    state
        .events
        .publish(ServerEvent::RepoIndexUpdated(index.clone()));
    Ok(index)
}

fn validate_project_path(raw: &str) -> Result<(), String> {
    let path = raw.trim();
    if path.is_empty() {
        return Ok(());
    }
    if !std::path::Path::new(path).is_absolute() {
        return Err(format!(
            "Folder path must be a full path, starting with /: {path}"
        ));
    }
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(format!("Path is not a folder: {path}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(format!("Folder does not exist: {path}"))
        }
        Err(e) => Err(format!("Could not read folder {path}: {e}")),
    }
}

fn project_write_error_resp(err: ProjectWriteError) -> Response {
    match err {
        ProjectWriteError::Invalid(msg) => err_resp(StatusCode::BAD_REQUEST, msg),
        ProjectWriteError::Conflict(msg) => err_resp(StatusCode::CONFLICT, msg),
        ProjectWriteError::Db(msg) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, msg),
    }
}

async fn create_project(
    State(state): State<AppState>,
    Json(req): Json<CreateProjectReq>,
) -> Response {
    if let Some(path) = req.path.as_deref() {
        if let Err(e) = validate_project_path(path) {
            return err_resp(StatusCode::BAD_REQUEST, e);
        }
    }
    match state.db.create_project(req) {
        Ok(p) => {
            spawn_project_repo_index(state, p.clone());
            (StatusCode::CREATED, Json(p)).into_response()
        }
        Err(e) => project_write_error_resp(e),
    }
}

async fn update_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<UpdateProjectReq>,
) -> Response {
    if let Some(path) = req.path.as_deref() {
        let saved = match state.db.get_project(&id) {
            Ok(Some(p)) => p,
            Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Project not found".into()),
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        };
        // The edit window resends the path on every save, so a folder that has since gone missing must not block other edits.
        if path.trim() != saved.path.trim() {
            if let Err(e) = validate_project_path(path) {
                return err_resp(StatusCode::BAD_REQUEST, e);
            }
        }
    }
    let path_or_name_changed = req.path.is_some() || req.name.is_some();
    match state.db.update_project(&id, req) {
        Ok(Some(p)) => {
            if path_or_name_changed {
                spawn_project_repo_index(state, p.clone());
            }
            Json(p).into_response()
        }
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Project not found".into()),
        Err(e) => project_write_error_resp(e),
    }
}

async fn list_project_repo_indexes(State(state): State<AppState>) -> Response {
    let projects = match state.db.list_projects() {
        Ok(p) => p,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let existing = state.db.list_repo_indexes().unwrap_or_default();
    let mut by_id: std::collections::HashMap<String, repo_index::ProjectRepoIndex> = existing
        .into_iter()
        .map(|idx| (idx.project_id.clone(), idx))
        .collect();

    let mut out = Vec::new();
    for proj in &projects {
        let trimmed = proj.path.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(cached) = by_id.remove(&proj.id) {
            if cached.repo_path == trimmed
                && cached.indexer_version >= repo_index::CURRENT_INDEXER_VERSION
            {
                out.push(cached);
                continue;
            }
        }
        if std::path::Path::new(trimmed).is_dir() {
            if let Ok(fresh) = index_project_now(&state, proj).await {
                out.push(fresh);
            }
        }
    }

    Json(json!({ "indexes": out })).into_response()
}

async fn get_project_repo_index(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    let proj = match state.db.get_project(&id) {
        Ok(Some(p)) => p,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Project not found".into()),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if let Ok(Some(cached)) = state.db.get_repo_index(&id) {
        if cached.repo_path == proj.path.trim()
            && cached.indexer_version >= repo_index::CURRENT_INDEXER_VERSION
        {
            return Json(cached).into_response();
        }
    }
    match index_project_now(&state, &proj).await {
        Ok(idx) => Json(idx).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn reindex_project(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    let proj = match state.db.get_project(&id) {
        Ok(Some(p)) => p,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Project not found".into()),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    match index_project_now(&state, &proj).await {
        Ok(idx) => Json(idx).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn refine_project_repo_index(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    let proj = match state.db.get_project(&id) {
        Ok(Some(p)) => p,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Project not found".into()),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let trimmed = proj.path.trim();
    if trimmed.is_empty() {
        return err_resp(StatusCode::BAD_REQUEST, "Project has no folder path".into());
    }
    let base_index = match state.db.get_repo_index(&id) {
        Ok(Some(cached))
            if cached.repo_path == trimmed
                && cached.indexer_version >= repo_index::CURRENT_INDEXER_VERSION =>
        {
            cached
        }
        _ => match index_project_now(&state, &proj).await {
            Ok(idx) => idx,
            Err(e) => return err_resp(StatusCode::BAD_REQUEST, e),
        },
    };
    let settings = state.db.get_settings().unwrap_or_default();
    let repo_path = PathBuf::from(trimmed);
    let (system_prompt, user_prompt) = repo_index::build_refinement_prompt(&base_index, &repo_path);
    let Some((raw, _provider, _model)) = crate::runtime::oneshot::run_fast_summarizer(
        &repo_path,
        system_prompt,
        &user_prompt,
        &settings,
    )
    .await
    else {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "No AI provider configured for refinement (configure Antigravity, Gemini API key, or Claude CLI)."
                .to_string(),
        );
    };
    match repo_index::parse_and_apply_refinement(base_index, &raw) {
        Ok(refined) => {
            if let Err(e) = state.db.upsert_repo_index(&refined) {
                return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
            }
            state
                .events
                .publish(ServerEvent::RepoIndexUpdated(refined.clone()));
            Json(refined).into_response()
        }
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn reindex_all_projects(State(state): State<AppState>) -> Response {
    let projects = match state.db.list_projects() {
        Ok(p) => p,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let mut out = Vec::new();
    for proj in &projects {
        if proj.path.trim().is_empty() || !std::path::Path::new(proj.path.trim()).is_dir() {
            continue;
        }
        if let Ok(idx) = index_project_now(&state, proj).await {
            out.push(idx);
        }
    }
    Json(json!({ "indexes": out })).into_response()
}

async fn delete_project(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.db.delete_project(&id) {
        Ok(true) => Json(json!({ "deleted": true })).into_response(),
        Ok(false) => err_resp(StatusCode::NOT_FOUND, "Project not found".into()),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn list_project_origin_statuses(State(state): State<AppState>) -> Response {
    Json(origin_sync::list_origin_statuses(&state).await).into_response()
}

async fn sync_project_origin(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match origin_sync::sync_project_origin_now(&state, &id).await {
        Ok(status) => Json(status).into_response(),
        Err(e) if e.contains("not found") => err_resp(StatusCode::NOT_FOUND, e),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

async fn set_project_origin(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<SetProjectOriginReq>,
) -> Response {
    match origin_sync::set_project_origin(&state, &id, &req.origin_url).await {
        Ok(status) => Json(status).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}

