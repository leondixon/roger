use crate::app::AppState;
use super::err_resp;
use crate::coordination::orchestrator::origin_sync;
use crate::db::ProjectWriteError;
use crate::events::ServerEvent;
use crate::models::{
    CreateProjectReq, Project, RunCommandSpec, UpdateProjectReq,
};
use crate::workspace::repo_index;
use roger_protocol::{
    AddWorkspaceRepoReq, SetProjectOriginReq, UpdateWorkspaceRepoReq, WorkspaceRepo,
};
use roger_workspace::github::{
    canonical_https_url, github_repo_name, parse_github_repo, repo_id_for_github,
};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, patch, post},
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
        .route("/api/projects/{id}/repos", post(add_workspace_repo))
        .route(
            "/api/projects/{id}/repos/{repo_id}",
            patch(update_workspace_repo).delete(delete_workspace_repo),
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

#[derive(serde::Deserialize)]
struct CreateProjectBody {
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    github: Option<String>,
    #[serde(default)]
    color: String,
    #[serde(default)]
    default_use_worktree: Option<bool>,
    #[serde(default)]
    auto_push_on_merge: Option<bool>,
    #[serde(default)]
    linear_team_keys: Option<Vec<String>>,
    #[serde(default)]
    linear_project_ids: Option<Vec<String>>,
    #[serde(default)]
    ticket_prefix: Option<String>,
    #[serde(default)]
    run_commands: Option<Vec<RunCommandSpec>>,
    #[serde(default)]
    default_node_id: Option<String>,
    #[serde(default)]
    vault_secret_keys: Option<Vec<String>>,
    #[serde(default)]
    vault_project_id: Option<String>,
}

async fn create_project(
    State(state): State<AppState>,
    Json(body): Json<CreateProjectBody>,
) -> Response {
    let mut req = CreateProjectReq {
        name: body.name,
        description: body.description,
        path: body.path,
        github: body.github,
        color: body.color,
        default_use_worktree: body.default_use_worktree,
        auto_push_on_merge: body.auto_push_on_merge,
        linear_team_keys: body.linear_team_keys,
        linear_project_ids: body.linear_project_ids,
        ticket_prefix: body.ticket_prefix,
        run_commands: body.run_commands,
        default_node_id: body.default_node_id,
        vault_secret_keys: body.vault_secret_keys,
        vault_project_id: body.vault_project_id,
    };
    if let Some(raw_gh) = req.github.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let Some(gh) = parse_github_repo(raw_gh) else {
            return err_resp(
                StatusCode::BAD_REQUEST,
                format!("Invalid GitHub repository '{raw_gh}'"),
            );
        };
        match state.db.find_single_repo_project_by_github(&gh) {
            Ok(Some(existing)) => {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({
                        "error": "Already in Roger",
                        "project_id": existing.id,
                    })),
                )
                    .into_response();
            }
            Ok(None) => {}
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        }
        if req.name.trim().is_empty() {
            req.name = github_repo_name(&gh).unwrap_or(&gh).to_string();
        }
        req.github = Some(gh);
    }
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

async fn add_workspace_repo(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<AddWorkspaceRepoReq>,
) -> Response {
    match state.db.get_project(&id) {
        Ok(Some(_)) => {}
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Project not found".into()),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    let github_raw = req
        .github
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let path_raw = req.path.as_deref().map(str::trim).unwrap_or("");
    let (repo_id, github_repo, remote_url) = if let Some(raw) = github_raw {
        let Some(gh) = parse_github_repo(raw) else {
            return err_resp(
                StatusCode::BAD_REQUEST,
                format!("Invalid GitHub repository '{raw}'"),
            );
        };
        if !path_raw.is_empty() {
            if let Err(e) = validate_project_path(path_raw) {
                return err_resp(StatusCode::BAD_REQUEST, e);
            }
        }
        let rid = repo_id_for_github(&gh);
        let url = canonical_https_url(&gh);
        (rid, Some(gh), Some(url))
    } else {
        if path_raw.is_empty() {
            return err_resp(
                StatusCode::BAD_REQUEST,
                "Either github or path is required".to_string(),
            );
        }
        if let Err(e) = validate_project_path(path_raw) {
            return err_resp(StatusCode::BAD_REQUEST, e);
        }
        (format!("local-{}", uuid::Uuid::new_v4()), None, None)
    };
    let default_branch = req
        .default_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let is_main = req.is_main.unwrap_or(false);
    let repo = WorkspaceRepo {
        project_id: id.clone(),
        repo_id,
        github_repo,
        remote_url,
        default_branch,
        is_main,
        position: 0,
        path: path_raw.to_string(),
    };
    if let Err(e) = state.db.add_workspace_repo(&id, repo) {
        return project_write_error_resp(e);
    }
    match state.db.get_project(&id) {
        Ok(Some(p)) => {
            if is_main {
                spawn_project_repo_index(state, p.clone());
            }
            (StatusCode::CREATED, Json(p)).into_response()
        }
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Project not found".into()),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn update_workspace_repo(
    State(state): State<AppState>,
    Path((id, repo_id)): Path<(String, String)>,
    Json(req): Json<UpdateWorkspaceRepoReq>,
) -> Response {
    let saved = match state.db.get_workspace_repo(&id, &repo_id) {
        Ok(Some(r)) => r,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Repository not found".into()),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if let Some(path) = req.path.as_deref() {
        if path.trim() != saved.path.trim() {
            if let Err(e) = validate_project_path(path) {
                return err_resp(StatusCode::BAD_REQUEST, e);
            }
        }
    }
    let should_reindex = req.path.is_some() || req.is_main == Some(true);
    match state.db.update_workspace_repo(
        &id,
        &repo_id,
        req.is_main,
        req.path,
        req.default_branch.map(Some),
        None,
        None,
    ) {
        Ok(Some(_)) => match state.db.get_project(&id) {
            Ok(Some(p)) => {
                if should_reindex {
                    spawn_project_repo_index(state, p.clone());
                }
                Json(p).into_response()
            }
            Ok(None) => err_resp(StatusCode::NOT_FOUND, "Project not found".into()),
            Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        },
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Repository not found".into()),
        Err(e) => project_write_error_resp(e),
    }
}

async fn delete_workspace_repo(
    State(state): State<AppState>,
    Path((id, repo_id)): Path<(String, String)>,
) -> Response {
    let repo = match state.db.get_workspace_repo(&id, &repo_id) {
        Ok(Some(r)) => r,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Repository not found".into()),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if repo.is_main {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Cannot remove the main repository from a workspace".to_string(),
        );
    }
    let active_threads: i64 = match state.db.with_conn(|conn| {
        conn.query_row(
            "SELECT COUNT(*) FROM orch_tasks WHERE project_id = ?1 AND repo_id = ?2 AND status NOT IN ('completed', 'cancelled')",
            rusqlite::params![&id, &repo_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())
    }) {
        Ok(n) => n,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if active_threads > 0 {
        return err_resp(
            StatusCode::CONFLICT,
            "Cannot remove a repository while active threads are using it".to_string(),
        );
    }
    match state.db.delete_workspace_repo(&id, &repo_id) {
        Ok(true) => match state.db.get_project(&id) {
            Ok(Some(p)) => Json(p).into_response(),
            Ok(None) => err_resp(StatusCode::NOT_FOUND, "Project not found".into()),
            Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        },
        Ok(false) => err_resp(StatusCode::NOT_FOUND, "Repository not found".into()),
        Err(e) => project_write_error_resp(e),
    }
}

pub async fn link_existing_github_projects(state: &AppState) {
    let Ok(projects) = state.db.list_projects() else {
        return;
    };
    for project in projects {
        for repo in project.repos {
            if repo.github_repo.is_some() {
                continue;
            }
            let trimmed = repo.path.trim();
            if trimmed.is_empty() || !std::path::Path::new(trimmed).is_dir() {
                continue;
            }
            let output = tokio::process::Command::new("git")
                .args(["-C", trimmed, "remote", "get-url", "origin"])
                .output()
                .await;
            let Ok(output) = output else {
                continue;
            };
            if !output.status.success() {
                continue;
            }
            let remote = String::from_utf8_lossy(&output.stdout);
            let Some(gh) = parse_github_repo(remote.trim()) else {
                continue;
            };
            let canonical = canonical_https_url(&gh);
            let _ = state
                .db
                .link_workspace_repo_github(&project.id, &repo.repo_id, &gh, &canonical);
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordination::orchestrator::store::{self, CreateOrchTaskParams, UpdateOrchTaskParams};
    use crate::coordination::orchestrator::types::OrchTaskStatus;
    use crate::db::Database;
    use crate::runtime::agent_registry::AgentRegistry;
    use axum::body::{to_bytes, Body};
    use axum::http::Request;
    use serde_json::Value;
    use tower::ServiceExt;
    use uuid::Uuid;

    struct TestHarness {
        state: AppState,
        dir: PathBuf,
    }

    impl TestHarness {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("roger-projects-http-{}", Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let db = Database::open(&dir).unwrap();
            let agents = AgentRegistry::open(&dir).unwrap();
            let state = AppState::new_with_data_dir(db, agents, dir.clone(), 0);
            Self { state, dir }
        }

        async fn call(&self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
            let app = router().with_state(self.state.clone());
            let mut builder = Request::builder().method(method).uri(uri);
            let req = if let Some(payload) = body {
                builder = builder.header("content-type", "application/json");
                builder
                    .body(Body::from(serde_json::to_vec(&payload).unwrap()))
                    .unwrap()
            } else {
                builder.body(Body::empty()).unwrap()
            };
            let resp = app.oneshot(req).await.unwrap();
            let status = resp.status();
            let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            (status, json)
        }
    }

    impl Drop for TestHarness {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[tokio::test]
    async fn create_project_with_github_defaults_name_and_rejects_duplicate() {
        let h = TestHarness::new();
        let (status, bad) = h
            .call("POST", "/api/projects", Some(json!({ "github": "not a repo" })))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");

        let (status, created) = h
            .call(
                "POST",
                "/api/projects",
                Some(json!({ "github": "https://github.com/acme/billing.git" })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        assert_eq!(created["name"], "billing");
        assert_eq!(created["path"], "");
        let project_id = created["id"].as_str().unwrap().to_string();
        assert_eq!(created["repos"].as_array().unwrap().len(), 1);
        assert_eq!(created["repos"][0]["github_repo"], "acme/billing");
        assert_eq!(
            created["repos"][0]["remote_url"],
            "https://github.com/acme/billing.git"
        );
        assert_eq!(
            created["repos"][0]["repo_id"],
            repo_id_for_github("acme/billing")
        );

        let (status, conflict) = h
            .call(
                "POST",
                "/api/projects",
                Some(json!({ "github": "Acme/Billing" })),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
        assert_eq!(conflict["error"], "Already in Roger");
        assert_eq!(conflict["project_id"], project_id);
    }

    #[tokio::test]
    async fn workspace_repo_crud_and_delete_guards() {
        let h = TestHarness::new();
        let local_repo_dir = h.dir.join("local-repo");
        let updated_dir = h.dir.join("updated-repo");
        std::fs::create_dir_all(&local_repo_dir).unwrap();
        std::fs::create_dir_all(&updated_dir).unwrap();

        let (status, created) = h
            .call(
                "POST",
                "/api/projects",
                Some(json!({ "name": "Platform", "github": "acme/core" })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED);
        let project_id = created["id"].as_str().unwrap().to_string();
        let main_repo_id = created["repos"][0]["repo_id"].as_str().unwrap().to_string();

        let (status, added_gh) = h
            .call(
                "POST",
                &format!("/api/projects/{project_id}/repos"),
                Some(json!({ "github": "acme/api", "default_branch": "develop" })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{added_gh}");
        let api_repo_id = repo_id_for_github("acme/api");
        let repos = added_gh["repos"].as_array().unwrap();
        assert_eq!(repos.len(), 2);
        assert!(repos.iter().any(|r| {
            r["repo_id"] == api_repo_id
                && r["github_repo"] == "acme/api"
                && r["remote_url"] == "https://github.com/acme/api.git"
                && r["default_branch"] == "develop"
        }));

        let (status, added_local) = h
            .call(
                "POST",
                &format!("/api/projects/{project_id}/repos"),
                Some(json!({ "path": local_repo_dir.to_string_lossy() })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{added_local}");
        assert_eq!(added_local["repos"].as_array().unwrap().len(), 3);

        let (status, _) = h
            .call(
                "PATCH",
                &format!("/api/projects/{project_id}/repos/{api_repo_id}"),
                Some(json!({ "path": "/nonexistent/path/for/roger/test" })),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, patched) = h
            .call(
                "PATCH",
                &format!("/api/projects/{project_id}/repos/{api_repo_id}"),
                Some(json!({
                    "path": updated_dir.to_string_lossy(),
                    "default_branch": "main"
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{patched}");
        let api_repo = patched["repos"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["repo_id"] == api_repo_id)
            .unwrap();
        assert_eq!(api_repo["path"], updated_dir.to_string_lossy().as_ref());
        assert_eq!(api_repo["default_branch"], "main");

        let (status, _) = h
            .call(
                "DELETE",
                &format!("/api/projects/{project_id}/repos/{main_repo_id}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let task = store::create_task(
            &h.state.db,
            CreateOrchTaskParams {
                title: "Active API work".to_string(),
                goal: "Active API work".to_string(),
                project_id: Some(project_id.clone()),
                repo_id: Some(api_repo_id.clone()),
                agent_id: "claude".to_string(),
                model: "opus-high".to_string(),
                ..Default::default()
            },
        )
        .unwrap();

        let (status, _) = h
            .call(
                "DELETE",
                &format!("/api/projects/{project_id}/repos/{api_repo_id}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT);

        store::update_task(
            &h.state.db,
            &task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                ..Default::default()
            },
        )
        .unwrap();

        let (status, after_delete) = h
            .call(
                "DELETE",
                &format!("/api/projects/{project_id}/repos/{api_repo_id}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{after_delete}");
        assert_eq!(after_delete["repos"].as_array().unwrap().len(), 2);
        assert!(!after_delete["repos"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["repo_id"] == api_repo_id));
    }

    #[tokio::test]
    async fn link_existing_github_projects_links_local_git_repo() {
        let h = TestHarness::new();
        let repo_dir = h.dir.join("rocket");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let init = std::process::Command::new("git")
            .args(["init", "-b", "main"])
            .current_dir(&repo_dir)
            .output()
            .unwrap();
        assert!(init.status.success());
        let remote = std::process::Command::new("git")
            .args(["remote", "add", "origin", "git@github.com:acme/rocket.git"])
            .current_dir(&repo_dir)
            .output()
            .unwrap();
        assert!(remote.status.success());

        let created = h
            .state
            .db
            .create_project(CreateProjectReq {
                name: "Rocket".to_string(),
                path: Some(repo_dir.to_string_lossy().to_string()),
                ..Default::default()
            })
            .unwrap();
        assert!(created.repos[0].github_repo.is_none());
        assert!(created.repos[0].repo_id.starts_with("local-"));

        link_existing_github_projects(&h.state).await;

        let updated = h.state.db.get_project(&created.id).unwrap().unwrap();
        assert_eq!(updated.repos.len(), 1);
        assert_eq!(updated.repos[0].github_repo.as_deref(), Some("acme/rocket"));
        assert_eq!(
            updated.repos[0].remote_url.as_deref(),
            Some("https://github.com/acme/rocket.git")
        );
        assert_eq!(
            updated.repos[0].repo_id,
            repo_id_for_github("acme/rocket")
        );
        assert_eq!(updated.repos[0].path, repo_dir.to_string_lossy().as_ref());
        assert!(repo_dir.is_dir());
    }
}

