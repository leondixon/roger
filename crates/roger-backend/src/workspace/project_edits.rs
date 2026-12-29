use crate::db::{Database, ProjectWriteError};
use crate::events::{EventHub, ServerEvent};
use crate::models::{CreateProjectReq, Project, WorkspaceRepo};
use crate::workspace::repo_index;
use roger_protocol::AddWorkspaceRepoReq;
use roger_workspace::github::{
    canonical_https_url, github_repo_name, parse_github_repo, repo_id_for_github,
};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub(crate) enum ProjectEditError {
    Invalid(String),
    NotFound(String),
    Conflict(String),
    AlreadyInRoger { project_id: String },
    Internal(String),
}

impl From<ProjectWriteError> for ProjectEditError {
    fn from(err: ProjectWriteError) -> Self {
        match err {
            ProjectWriteError::Invalid(msg) => Self::Invalid(msg),
            ProjectWriteError::Conflict(msg) => Self::Conflict(msg),
            ProjectWriteError::Db(msg) => Self::Internal(msg),
        }
    }
}

pub(crate) fn spawn_project_repo_index(db: Database, events: EventHub, project: Project) {
    let trimmed = project.path.trim().to_string();
    if trimmed.is_empty() {
        return;
    }
    tokio::spawn(async move {
        let pid = project.id.clone();
        let name = project.name.clone();
        let path = PathBuf::from(trimmed);
        let built =
            tokio::task::spawn_blocking(move || repo_index::build_repo_index(&pid, &name, &path))
                .await;
        if let Ok(Ok(index)) = built {
            if db.upsert_repo_index(&index).is_ok() {
                events.publish(ServerEvent::RepoIndexUpdated(index));
            }
        }
    });
}

pub(crate) fn validate_project_path(raw: &str) -> Result<(), String> {
    let path = raw.trim();
    if path.is_empty() {
        return Ok(());
    }
    if !Path::new(path).is_absolute() {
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

fn parsed_github(raw: &str) -> Result<String, ProjectEditError> {
    parse_github_repo(raw)
        .ok_or_else(|| ProjectEditError::Invalid(format!("Invalid GitHub repository '{raw}'")))
}

fn project_not_found() -> ProjectEditError {
    ProjectEditError::NotFound("Project not found".into())
}

fn repository_not_found() -> ProjectEditError {
    ProjectEditError::NotFound("Repository not found".into())
}

fn require_project(db: &Database, id: &str) -> Result<Project, ProjectEditError> {
    db.get_project(id)
        .map_err(ProjectEditError::Internal)?
        .ok_or_else(project_not_found)
}

pub(crate) fn create_project(
    db: &Database,
    events: &EventHub,
    mut req: CreateProjectReq,
) -> Result<Project, ProjectEditError> {
    if let Some(raw_gh) = req
        .github
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let gh = parsed_github(raw_gh)?;
        if let Some(existing) = db
            .find_single_repo_project_by_github(&gh)
            .map_err(ProjectEditError::Internal)?
        {
            return Err(ProjectEditError::AlreadyInRoger {
                project_id: existing.id,
            });
        }
        if req.name.trim().is_empty() {
            req.name = github_repo_name(&gh).unwrap_or(&gh).to_string();
        }
        req.github = Some(gh);
    }
    if let Some(path) = req.path.as_deref() {
        validate_project_path(path).map_err(ProjectEditError::Invalid)?;
    }
    let project = db.create_project(req)?;
    spawn_project_repo_index(db.clone(), events.clone(), project.clone());
    Ok(project)
}

pub(crate) fn add_workspace_repo(
    db: &Database,
    events: &EventHub,
    id: &str,
    req: AddWorkspaceRepoReq,
) -> Result<Project, ProjectEditError> {
    require_project(db, id)?;
    let github_raw = req
        .github
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let path_raw = req.path.as_deref().map(str::trim).unwrap_or("");
    let (repo_id, github_repo, remote_url) = if let Some(raw) = github_raw {
        let gh = parsed_github(raw)?;
        if !path_raw.is_empty() {
            validate_project_path(path_raw).map_err(ProjectEditError::Invalid)?;
        }
        let rid = repo_id_for_github(&gh);
        let url = canonical_https_url(&gh);
        (rid, Some(gh), Some(url))
    } else {
        if path_raw.is_empty() {
            return Err(ProjectEditError::Invalid(
                "Either github or path is required".to_string(),
            ));
        }
        validate_project_path(path_raw).map_err(ProjectEditError::Invalid)?;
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
        project_id: id.to_string(),
        repo_id,
        github_repo,
        remote_url,
        default_branch,
        is_main,
        position: 0,
        path: path_raw.to_string(),
    };
    db.add_workspace_repo(id, repo)?;
    let project = require_project(db, id)?;
    if is_main {
        spawn_project_repo_index(db.clone(), events.clone(), project.clone());
    }
    Ok(project)
}

pub(crate) fn delete_workspace_repo(
    db: &Database,
    id: &str,
    repo_id: &str,
) -> Result<Project, ProjectEditError> {
    let repo = db
        .get_workspace_repo(id, repo_id)
        .map_err(ProjectEditError::Internal)?
        .ok_or_else(repository_not_found)?;
    if repo.is_main {
        return Err(ProjectEditError::Invalid(
            "Cannot remove the main repository from a workspace".to_string(),
        ));
    }
    let active_threads: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM orch_tasks WHERE project_id = ?1 AND repo_id = ?2 AND status NOT IN ('completed', 'cancelled')",
                rusqlite::params![id, repo_id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())
        })
        .map_err(ProjectEditError::Internal)?;
    if active_threads > 0 {
        return Err(ProjectEditError::Conflict(
            "Cannot remove a repository while active threads are using it".to_string(),
        ));
    }
    if !db.delete_workspace_repo(id, repo_id)? {
        return Err(repository_not_found());
    }
    require_project(db, id)
}
