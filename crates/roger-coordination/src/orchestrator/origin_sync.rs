use super::checkout_queue::{resolve_task_repo_default_branch, resolve_task_repo_path};
use super::types::OrchEvent;
use crate::state::AppState;
use crate::worker::protocol::{
    WorkerNodeStatus, WorkerRepoSyncReq, WorkerRepoSyncResp,
};
use crate::workspace::git_diff;
use roger_protocol::{BaseSyncOutcome, OriginSync, ProjectOriginStatus};
use std::path::{Path, PathBuf};
use std::time::Duration;

const DEFAULT_ORIGIN_SYNC_POLL_SECS: u64 = 60;
const MIN_ORIGIN_SYNC_POLL_SECS: u64 = 5;

pub fn origin_sync_poll_interval() -> Duration {
    let secs = std::env::var("ROGER_ORIGIN_SYNC_POLL_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(|s| s.max(MIN_ORIGIN_SYNC_POLL_SECS))
        .unwrap_or(DEFAULT_ORIGIN_SYNC_POLL_SECS);
    Duration::from_secs(secs)
}

async fn resolve_base_branch(
    default_branch: Option<&str>,
    repo_path: &Path,
    branch_hint: Option<&str>,
) -> String {
    branch_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            default_branch
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .or(git_diff::default_base_branch(repo_path).await)
        .or(git_diff::current_git_branch(repo_path)
            .await
            .filter(|b| !git_diff::is_thread_branch(b)))
        .unwrap_or_else(|| "main".to_string())
}

async fn sync_single_worker_origin(
    state: &AppState,
    node: &crate::worker::protocol::WorkerNodeRecord,
    project_id: &str,
    origin_url: &str,
    base_branch: &str,
) -> OriginSync {
    let token = match state.workers.load_node_token(state, node) {
        Ok(t) => t,
        Err(error) => return OriginSync::Unreachable { error },
    };
    let sync_url = format!(
        "{}/worker/repos/{}/sync-origin",
        node.tailscale_url.trim_end_matches('/'),
        project_id
    );
    let req = WorkerRepoSyncReq {
        origin_url: origin_url.to_string(),
        base_branch: base_branch.to_string(),
    };
    match state
        .workers
        .http_client()
        .post(&sync_url)
        .bearer_auth(&token)
        .timeout(state.workers.git_sync_timeout())
        .json(&req)
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => match resp.json::<WorkerRepoSyncResp>().await {
            Ok(parsed) => parsed.origin,
            Err(e) => OriginSync::Unreachable {
                error: format!("Invalid worker sync-origin response: {e}"),
            },
        },
        Ok(resp) => {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            OriginSync::Unreachable {
                error: format!("Worker sync-origin failed ({status}): {body}"),
            }
        }
        Err(e) => OriginSync::Unreachable {
            error: format!(
                "Failed to reach worker sync-origin endpoint: {}",
                super::nodes::format_reqwest_error(&e)
            ),
        },
    }
}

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
        let path = resolve_task_repo_path(&project, None);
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
    sync_project_origin_for_branch(state, project_id, None).await
}

pub async fn sync_project_origin_for_branch(
    state: &AppState,
    project_id: &str,
    base_branch_hint: Option<&str>,
) -> Result<ProjectOriginStatus, String> {
    let project = state
        .db
        .get_project(project_id)?
        .ok_or_else(|| format!("Project '{project_id}' not found"))?;
    let trimmed_path = resolve_task_repo_path(&project, None);
    if trimmed_path.is_empty() {
        return Err("Project has no folder path".to_string());
    }
    let repo_path = PathBuf::from(trimmed_path);
    if !repo_path.is_dir() {
        return Err(format!("Project folder not found: {}", repo_path.display()));
    }

    let base_branch = resolve_base_branch(
        resolve_task_repo_default_branch(&project, None),
        &repo_path,
        base_branch_hint,
    )
    .await;

    let hub = git_diff::sync_primary_base_with_origin(&repo_path, &base_branch).await;
    let hub_fast_forwarded = matches!(hub, BaseSyncOutcome::FastForwarded { .. });
    let origin_url = git_diff::get_origin_url(&repo_path).await;

    let mut workers = Vec::new();
    if let Some(ref url) = origin_url {
        if state.server.owns_workers() {
            let nodes = state.db.list_worker_nodes().unwrap_or_default();
            for node in nodes {
                if !node.enabled
                    || node.moved_to_hub.is_some()
                    || node.no_project_work
                    || !matches!(
                        node.status,
                        WorkerNodeStatus::Online | WorkerNodeStatus::Degraded
                    )
                {
                    continue;
                }
                let outcome =
                    sync_single_worker_origin(state, &node, &project.id, url, &base_branch).await;
                workers.push((node.id, outcome));
            }
        }
    }

    let status = ProjectOriginStatus {
        project_id: project.id,
        origin_url,
        hub,
        workers,
    };
    record_and_emit_status(state, status.clone()).await;
    if hub_fast_forwarded {
        let st = state.clone();
        tokio::spawn(async move {
            super::base_sync::on_base_advanced(st, repo_path, base_branch, None).await;
        });
    }
    Ok(status)
}

pub async fn sync_worker_projects_origin(state: &AppState, node_id: &str) {
    let Ok(Some(node)) = state.db.get_worker_node(node_id) else {
        return;
    };
    if !node.enabled || node.no_project_work {
        return;
    }
    let projects = state.db.list_projects().unwrap_or_default();
    for project in projects {
        let path = resolve_task_repo_path(&project, None);
        if path.is_empty() || !Path::new(path).is_dir() {
            continue;
        }
        let repo_path = Path::new(path);
        let Some(origin_url) = git_diff::get_origin_url(repo_path).await else {
            continue;
        };
        let base_branch =
            resolve_base_branch(resolve_task_repo_default_branch(&project, None), repo_path, None)
                .await;
        let outcome =
            sync_single_worker_origin(state, &node, &project.id, &origin_url, &base_branch).await;
        let cached = state.workers.list_cached_origin_statuses().await;
        let mut status = cached.get(&project.id).cloned().unwrap_or_else(|| {
            ProjectOriginStatus {
                project_id: project.id.clone(),
                origin_url: Some(origin_url.clone()),
                hub: BaseSyncOutcome::UpToDate,
                workers: Vec::new(),
            }
        });
        status.origin_url = Some(origin_url);
        if let Some(existing) = status.workers.iter_mut().find(|(id, _)| id == node_id) {
            existing.1 = outcome;
        } else {
            status.workers.push((node_id.to_string(), outcome));
        }
        record_and_emit_status(state, status).await;
    }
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
    let trimmed_path = resolve_task_repo_path(&project, None);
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

pub fn should_poll_origin(state: &AppState) -> bool {
    let has_workers = state.server.owns_workers()
        && state
            .db
            .list_worker_nodes()
            .map(|nodes| {
                nodes
                    .iter()
                    .any(|n| n.enabled && n.moved_to_hub.is_none() && !n.no_project_work)
            })
            .unwrap_or(false);
    has_workers || state.server.has_active_peers()
}

pub fn spawn_origin_sync_poller(state: AppState) -> bool {
    spawn_origin_sync_poller_with_interval(state, origin_sync_poll_interval())
}

pub(crate) fn spawn_origin_sync_poller_with_interval(
    state: AppState,
    poll_interval: Duration,
) -> bool {
    if !state.workers.claim_origin_sync_poller() {
        return false;
    }
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(poll_interval);
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        interval.tick().await;
        loop {
            interval.tick().await;
            if !should_poll_origin(&state) {
                continue;
            }
            let projects = state.db.list_projects().unwrap_or_default();
            for project in projects {
                let path = resolve_task_repo_path(&project, None);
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
    true
}
