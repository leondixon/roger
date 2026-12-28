use super::types::OrchEvent;
use crate::app::AppState;
use crate::worker::protocol::{
    WorkerNodeStatus, WorkerRepoSyncReq, WorkerRepoSyncResp,
};
use crate::workspace::git_diff;
use roger_protocol::{BaseSyncOutcome, OriginSync, ProjectOriginStatus};
use std::path::{Path, PathBuf};
use std::time::Duration;

const ORIGIN_SYNC_POLL_INTERVAL: Duration = Duration::from_secs(600);

pub async fn record_and_emit_status(state: &AppState, status: ProjectOriginStatus) {
    state.workers.record_origin_status(status.clone()).await;
    state.orchestrator.publish_event(
        state,
        OrchEvent::ProjectOriginStatus {
            project_id: status.project_id,
            origin_url: status.origin_url,
            hub: status.hub,
            workers: status.workers,
        },
    );
}

pub async fn list_origin_statuses(state: &AppState) -> Vec<ProjectOriginStatus> {
    let mut cached = state.workers.list_cached_origin_statuses().await;
    let projects = state.db.list_projects().unwrap_or_default();
    let mut out = Vec::with_capacity(projects.len());
    for project in projects {
        if let Some(status) = cached.remove(&project.id) {
            out.push(status);
            continue;
        }
        let path = project.path.trim();
        let origin_url = if !path.is_empty() && Path::new(path).is_dir() {
            git_diff::get_origin_url(Path::new(path)).await
        } else {
            None
        };
        let hub = if origin_url.is_some() {
            BaseSyncOutcome::UpToDate
        } else {
            BaseSyncOutcome::NoOrigin
        };
        out.push(ProjectOriginStatus {
            project_id: project.id,
            origin_url,
            hub,
            workers: Vec::new(),
        });
    }
    for (_, status) in cached {
        out.push(status);
    }
    out
}

pub async fn sync_project_origin_now(
    state: &AppState,
    project_id: &str,
) -> Result<ProjectOriginStatus, String> {
    let project = state
        .db
        .get_project(project_id)?
        .ok_or_else(|| format!("Project '{project_id}' not found"))?;
    let trimmed_path = project.path.trim();
    if trimmed_path.is_empty() {
        return Err("Project has no folder path".to_string());
    }
    let repo_path = PathBuf::from(trimmed_path);
    if !repo_path.is_dir() {
        return Err(format!("Project folder not found: {}", repo_path.display()));
    }

    let base_branch = project
        .default_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or(git_diff::current_git_branch(&repo_path).await)
        .unwrap_or_else(|| "main".to_string());

    let hub = git_diff::sync_primary_base_with_origin(&repo_path, &base_branch).await;
    let origin_url = git_diff::get_origin_url(&repo_path).await;

    let mut workers = Vec::new();
    if let Some(ref url) = origin_url {
        let nodes = state.db.list_worker_nodes().unwrap_or_default();
        for node in nodes {
            if !node.enabled
                || !matches!(
                    node.status,
                    WorkerNodeStatus::Online | WorkerNodeStatus::Degraded
                )
            {
                continue;
            }
            let token = match state.workers.load_node_token(state, &node) {
                Ok(t) => t,
                Err(error) => {
                    workers.push((node.id, OriginSync::Unreachable { error }));
                    continue;
                }
            };
            let sync_url = format!(
                "{}/worker/repos/{}/sync-origin",
                node.tailscale_url.trim_end_matches('/'),
                project.id
            );
            let req = WorkerRepoSyncReq {
                origin_url: url.clone(),
                base_branch: base_branch.clone(),
            };
            let outcome = match state
                .workers
                .http_client()
                .post(&sync_url)
                .bearer_auth(&token)
                .json(&req)
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    match resp.json::<WorkerRepoSyncResp>().await {
                        Ok(parsed) => parsed.origin,
                        Err(e) => OriginSync::Unreachable {
                            error: format!("Invalid worker sync-origin response: {e}"),
                        },
                    }
                }
                Ok(resp) => {
                    let status = resp.status();
                    let body = resp.text().await.unwrap_or_default();
                    OriginSync::Unreachable {
                        error: format!("Worker sync-origin failed ({status}): {body}"),
                    }
                }
                Err(e) => OriginSync::Unreachable {
                    error: format!("Failed to reach worker sync-origin endpoint: {e}"),
                },
            };
            workers.push((node.id, outcome));
        }
    }

    let status = ProjectOriginStatus {
        project_id: project.id,
        origin_url,
        hub,
        workers,
    };
    record_and_emit_status(state, status.clone()).await;
    Ok(status)
}

pub async fn set_project_origin(
    state: &AppState,
    project_id: &str,
    origin_url: &str,
) -> Result<ProjectOriginStatus, String> {
    let project = state
        .db
        .get_project(project_id)?
        .ok_or_else(|| format!("Project '{project_id}' not found"))?;
    let trimmed_path = project.path.trim();
    if trimmed_path.is_empty() {
        return Err("Project has no folder path".to_string());
    }
    let repo_path = PathBuf::from(trimmed_path);
    if !repo_path.is_dir() {
        return Err(format!("Project folder not found: {}", repo_path.display()));
    }
    git_diff::add_and_verify_origin(&repo_path, origin_url).await?;
    sync_project_origin_now(state, project_id).await
}

pub fn spawn_origin_sync_poller(state: AppState) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(ORIGIN_SYNC_POLL_INTERVAL);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        interval.tick().await;
        loop {
            interval.tick().await;
            let has_workers = state
                .db
                .list_worker_nodes()
                .map(|nodes| nodes.iter().any(|n| n.enabled))
                .unwrap_or(false);
            if !has_workers {
                continue;
            }
            let projects = state.db.list_projects().unwrap_or_default();
            for project in projects {
                let path = project.path.trim();
                if path.is_empty() || !Path::new(path).is_dir() {
                    continue;
                }
                if git_diff::get_origin_url(Path::new(path)).await.is_none() {
                    continue;
                }
                if let Err(err) = sync_project_origin_now(&state, &project.id).await {
                    eprintln!(
                        "[orchestrator] background origin sync failed for {}: {err}",
                        project.id
                    );
                }
            }
        }
    });
}
