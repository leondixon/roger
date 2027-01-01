use super::nodes::{NodePlacement, WorkerCheckoutOutcome};
use super::store::{self, UpdateOrchTaskParams};
use super::types::{OrchEvent, OrchTask, OrchTaskStatus};
use crate::state::AppState;
use crate::models::{Project, WorkspaceRepo};
use crate::worker::github_tokens::collect_worker_git_credentials;
use roger_protocol::{CheckoutFailure, CheckoutState};
use roger_workspace::checkout::{
    ensure_checkout, expand_projects_root, CheckoutProgressCallback, CheckoutRequest,
    DEFAULT_LOCAL_PROJECTS_ROOT,
};
use roger_workspace::github::{canonical_https_url, github_owner};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Debug, Clone)]
pub struct PlannedCheckout {
    pub repo_id: String,
    pub github_repo: String,
    pub remote_url: String,
    pub base_branch: Option<String>,
    pub saved_path: Option<PathBuf>,
    pub is_target: bool,
    pub can_bundle_fallback: bool,
}

#[derive(Debug, Clone)]
pub struct CheckoutPlan {
    pub local_repos: Vec<PlannedCheckout>,
    pub worker_node_id: Option<String>,
    pub worker_name: Option<String>,
    pub worker_repos: Vec<PlannedCheckout>,
    pub queue_reason: String,
}

fn in_flight_tasks() -> &'static Mutex<HashSet<String>> {
    static SET: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

fn worker_bundle_fallbacks() -> &'static Mutex<HashSet<(String, String)>> {
    static SET: OnceLock<Mutex<HashSet<(String, String)>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

fn skipped_extra_repos() -> &'static Mutex<HashSet<(String, String)>> {
    static SET: OnceLock<Mutex<HashSet<(String, String)>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

fn extra_repo_notes() -> &'static Mutex<HashMap<String, Vec<String>>> {
    static MAP: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

struct InFlightTaskGuard {
    task_id: String,
}

impl Drop for InFlightTaskGuard {
    fn drop(&mut self) {
        let mut guard = in_flight_tasks()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.remove(&self.task_id);
    }
}

pub fn is_checkout_in_flight(task_id: &str) -> bool {
    in_flight_tasks()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(task_id)
}

pub fn is_worker_bundle_fallback(task_id: &str, repo_id: &str) -> bool {
    worker_bundle_fallbacks()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&(task_id.to_string(), repo_id.to_string()))
}

fn record_worker_bundle_fallback(task_id: &str, repo_id: &str) {
    worker_bundle_fallbacks()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert((task_id.to_string(), repo_id.to_string()));
}

fn is_extra_repo_skipped(task_id: &str, repo_id: &str) -> bool {
    skipped_extra_repos()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .contains(&(task_id.to_string(), repo_id.to_string()))
}

fn record_skipped_extra_repo(task_id: &str, repo_id: &str, note: String) {
    skipped_extra_repos()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert((task_id.to_string(), repo_id.to_string()));
    extra_repo_notes()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(task_id.to_string())
        .or_default()
        .push(note);
}

pub fn take_extra_repo_notes(task_id: &str) -> Vec<String> {
    extra_repo_notes()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(task_id)
        .unwrap_or_default()
}

pub fn resolve_task_repo<'a>(
    project: &'a Project,
    repo_id: Option<&str>,
) -> Option<&'a WorkspaceRepo> {
    repo_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|id| project.repo_by_id(id))
        .or_else(|| project.main_repo())
}

pub fn resolve_task_repo_path<'a>(project: &'a Project, repo_id: Option<&str>) -> &'a str {
    if let Some(repo) = resolve_task_repo(project, repo_id) {
        let p = repo.path.trim();
        if !p.is_empty() {
            return p;
        }
        if repo.github_repo.is_some() {
            return "";
        }
    }
    project.path.trim()
}

pub fn resolve_task_repo_default_branch<'a>(
    project: &'a Project,
    repo_id: Option<&str>,
) -> Option<&'a str> {
    resolve_task_repo(project, repo_id)
        .and_then(|r| r.default_branch.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            project
                .default_branch
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
}

pub fn resolve_task_repo_name<'a>(project: &'a Project, repo_id: Option<&str>) -> &'a str {
    if let Some(repo) = resolve_task_repo(project, repo_id) {
        if let Some(gh) = repo.github_repo.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if let Some((_, name)) = gh.split_once('/') {
                if !name.is_empty() {
                    return name;
                }
            }
        }
    }
    project.name.as_str()
}

pub(super) fn repo_has_valid_local_checkout(repo: &WorkspaceRepo) -> bool {
    let trimmed = repo.path.trim();
    if trimmed.is_empty() {
        return false;
    }
    let path = Path::new(trimmed);
    path.is_dir() && path.join(".git").exists()
}

fn repo_github_and_remote(repo: &WorkspaceRepo) -> Option<(String, String)> {
    let gh = repo
        .github_repo
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let remote = repo
        .remote_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| canonical_https_url(&gh));
    Some((gh, remote))
}

pub fn repo_needs_local_checkout(project: &Project, repo_id: Option<&str>) -> bool {
    let Some(repo) = resolve_task_repo(project, repo_id) else {
        return false;
    };
    repo_github_and_remote(repo).is_some() && !repo_has_valid_local_checkout(repo)
}

pub fn resolve_local_projects_root(state: &AppState) -> Result<PathBuf, String> {
    let settings = state.db.get_settings().unwrap_or_default();
    if !settings.projects_root.trim().is_empty() {
        return expand_projects_root(&settings.projects_root);
    }

    let mut parent_counts: HashMap<PathBuf, usize> = HashMap::new();
    for project in state.db.list_projects().unwrap_or_default() {
        let mut seen_paths: HashSet<String> = HashSet::new();
        let proj_path = project.path.trim();
        if !proj_path.is_empty() {
            seen_paths.insert(proj_path.to_string());
        }
        for repo in &project.repos {
            let rp = repo.path.trim();
            if !rp.is_empty() {
                seen_paths.insert(rp.to_string());
            }
        }
        for raw in seen_paths {
            let p = Path::new(&raw);
            if p.is_dir() {
                if let Some(parent) = p.parent() {
                    if parent.is_dir() {
                        *parent_counts.entry(parent.to_path_buf()).or_insert(0) += 1;
                    }
                }
            }
        }
    }

    if let Some((best_parent, _)) = parent_counts.into_iter().max_by(|(pa, ca), (pb, cb)| {
        ca.cmp(cb)
            .then_with(|| pb.to_string_lossy().cmp(&pa.to_string_lossy()))
    }) {
        return Ok(best_parent);
    }

    expand_projects_root(DEFAULT_LOCAL_PROJECTS_ROOT)
}

pub fn plan_checkouts(
    state: &AppState,
    task: &OrchTask,
    project: Option<&Project>,
    placement: &NodePlacement,
) -> Option<CheckoutPlan> {
    let project = project?;
    let target_repo = resolve_task_repo(project, task.repo_id.as_deref());
    let target_repo_id = target_repo.map(|r| r.repo_id.as_str());

    let mut local_repos = Vec::new();
    let mut worker_repos = Vec::new();
    let mut worker_node_id = None;
    let mut worker_name = None;

    match placement {
        NodePlacement::Local => {
            for repo in &project.repos {
                let Some((github_repo, remote_url)) = repo_github_and_remote(repo) else {
                    continue;
                };
                let is_target = target_repo_id == Some(repo.repo_id.as_str());
                if !is_target && is_extra_repo_skipped(&task.id, &repo.repo_id) {
                    continue;
                }
                if !repo_has_valid_local_checkout(repo) {
                    let saved = repo.path.trim();
                    local_repos.push(PlannedCheckout {
                        repo_id: repo.repo_id.clone(),
                        github_repo,
                        remote_url,
                        base_branch: repo
                            .default_branch
                            .clone()
                            .or_else(|| project.default_branch.clone()),
                        saved_path: (!saved.is_empty()).then(|| PathBuf::from(saved)),
                        is_target,
                        can_bundle_fallback: repo.is_main || project.repos.len() <= 1,
                    });
                }
            }
        }
        NodePlacement::Remote(node_id) => {
            let node = state.db.get_worker_node(node_id).ok().flatten();
            let node_repo_paths = node
                .as_ref()
                .map(|n| &n.capabilities.repo_paths);
            let worker_lacks_checkout = node
                .as_ref()
                .is_some_and(|n| state.workers.is_checkout_endpoint_unsupported(n));
            worker_node_id = Some(node_id.clone());
            worker_name = node.as_ref().map(|n| n.name.clone());

            if let Some(target) = target_repo {
                if let Some((github_repo, remote_url)) = repo_github_and_remote(target) {
                    if !repo_has_valid_local_checkout(target) {
                        let saved = target.path.trim();
                        local_repos.push(PlannedCheckout {
                            repo_id: target.repo_id.clone(),
                            github_repo,
                            remote_url,
                            base_branch: target
                                .default_branch
                                .clone()
                                .or_else(|| project.default_branch.clone()),
                            saved_path: (!saved.is_empty()).then(|| PathBuf::from(saved)),
                            is_target: true,
                            can_bundle_fallback: target.is_main || project.repos.len() <= 1,
                        });
                    }
                }
            }

            for repo in &project.repos {
                let Some((github_repo, remote_url)) = repo_github_and_remote(repo) else {
                    continue;
                };
                let is_target = target_repo_id == Some(repo.repo_id.as_str());
                let can_bundle_fallback = repo.is_main || project.repos.len() <= 1;
                if is_target && is_worker_bundle_fallback(&task.id, &repo.repo_id) {
                    continue;
                }
                if !is_target && is_extra_repo_skipped(&task.id, &repo.repo_id) {
                    continue;
                }
                if worker_lacks_checkout && (!is_target || can_bundle_fallback) {
                    continue;
                }
                let worker_has_repo = node_repo_paths.is_some_and(|paths| {
                    paths
                        .get(&repo.repo_id)
                        .is_some_and(|p| !p.trim().is_empty())
                });
                if !worker_has_repo {
                    worker_repos.push(PlannedCheckout {
                        repo_id: repo.repo_id.clone(),
                        github_repo,
                        remote_url,
                        base_branch: repo
                            .default_branch
                            .clone()
                            .or_else(|| project.default_branch.clone()),
                        saved_path: None,
                        is_target,
                        can_bundle_fallback,
                    });
                }
            }
        }
        NodePlacement::WaitForNode { .. } => return None,
    }

    if local_repos.is_empty() && worker_repos.is_empty() {
        return None;
    }

    let queue_reason = if !worker_repos.is_empty() {
        let name = worker_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("worker");
        if worker_repos.len() == 1 && local_repos.is_empty() {
            format!("Cloning {} on {name}…", worker_repos[0].github_repo)
        } else {
            format!("Waiting for repos to be cloned on {name}")
        }
    } else if local_repos.len() == 1 {
        format!("Cloning {}…", local_repos[0].github_repo)
    } else {
        "Cloning workspace repos…".to_string()
    };

    Some(CheckoutPlan {
        local_repos,
        worker_node_id,
        worker_name,
        worker_repos,
        queue_reason,
    })
}

fn lookup_local_github_token(
    state: &AppState,
    github_repo: &str,
) -> Result<Option<String>, String> {
    let Some(owner) = github_owner(github_repo).map(|owner| owner.trim().to_ascii_lowercase())
    else {
        return Ok(None);
    };
    if owner.is_empty() {
        return Ok(None);
    }
    Ok(collect_worker_git_credentials(&state.data_dir)?.remove(&owner))
}

async fn run_local_checkout(
    state: &AppState,
    planned: &PlannedCheckout,
    projects_root: &Path,
    allow_reclone_missing_saved: bool,
) -> CheckoutState {
    let cb_state = state.clone();
    let cb_repo_id = planned.repo_id.clone();
    let on_progress: CheckoutProgressCallback = Arc::new(move |co_state| {
        cb_state.orchestrator.publish_event(
            &cb_state,
            OrchEvent::RepoCheckoutUpdated {
                repo_id: cb_repo_id.clone(),
                node_id: "local".to_string(),
                state: co_state,
            },
        );
    });

    let checkout = match lookup_local_github_token(state, &planned.github_repo) {
        Ok(github_token) => {
            let req = CheckoutRequest {
                repo_id: planned.repo_id.clone(),
                github_repo: planned.github_repo.clone(),
                remote_url: planned.remote_url.clone(),
                base_branch: planned.base_branch.clone(),
                projects_root: projects_root.to_path_buf(),
                saved_path: planned.saved_path.clone(),
                github_token,
                allow_reclone_missing_saved,
            };
            ensure_checkout(req, Some(on_progress)).await
        }
        Err(message) => Err(message),
    };

    let final_state = match checkout {
        Ok(st) => st,
        Err(message) => CheckoutState::Failed {
            reason: CheckoutFailure::Unknown,
            message,
        },
    };

    if let CheckoutState::Ready { ref path, .. } = final_state {
        if let Err(err) = state.db.set_repo_path_everywhere(&planned.repo_id, path) {
            eprintln!(
                "[checkout_queue] failed to persist repo path for {}: {err}",
                planned.repo_id
            );
        }
    }

    state.orchestrator.publish_event(
        state,
        OrchEvent::RepoCheckoutUpdated {
            repo_id: planned.repo_id.clone(),
            node_id: "local".to_string(),
            state: final_state.clone(),
        },
    );

    final_state
}

fn mark_task_checkout_failed(state: &AppState, task_id: &str, message: String) {
    let _ = store::set_queue_reason(&state.db, task_id, None);
    if let Ok(Some(updated)) = store::update_task(
        &state.db,
        task_id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Failed),
            current_activity: Some(None),
            error: Some(Some(message.clone())),
            ..Default::default()
        },
    ) {
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });
        state.orchestrator.publish_event(
            state,
            OrchEvent::TaskFailed {
                task_id: updated.id,
                title: updated.title,
                error: message,
            },
        );
    }
}

fn wait_for_worker_checkout(state: &AppState, task_id: &str, node_id: &str, worker_label: &str) {
    if !matches!(
        store::get_task(&state.db, task_id),
        Ok(Some(task)) if task.status == OrchTaskStatus::Queued
    ) {
        return;
    }
    let reason = format!("Waiting for {worker_label}");
    if let Err(e) = store::set_queue_reason(&state.db, task_id, Some(&reason)) {
        eprintln!("[checkout_queue] cannot make {task_id} wait: {e}");
        return;
    }
    if let Ok(Some(task)) = store::get_task(&state.db, task_id) {
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task });
    }
    super::ticket_manager::maybe_spawn_offline_fallback(state, task_id, node_id);
}

pub fn spawn_checkout_and_start(
    state: AppState,
    task_id: String,
    plan: CheckoutPlan,
    allow_reclone_missing_saved: bool,
) -> bool {
    {
        let mut guard = in_flight_tasks()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !guard.insert(task_id.clone()) {
            return false;
        }
    }

    tokio::spawn(async move {
        let _guard = InFlightTaskGuard {
            task_id: task_id.clone(),
        };

        let local_future = async {
            let mut results: Vec<(PlannedCheckout, CheckoutState)> = Vec::new();
            if plan.local_repos.is_empty() {
                return results;
            }
            let projects_root = match resolve_local_projects_root(&state) {
                Ok(root) => root,
                Err(err) => {
                    for planned in &plan.local_repos {
                        let failed = CheckoutState::Failed {
                            reason: CheckoutFailure::FolderBlocked,
                            message: err.clone(),
                        };
                        state.orchestrator.publish_event(
                            &state,
                            OrchEvent::RepoCheckoutUpdated {
                                repo_id: planned.repo_id.clone(),
                                node_id: "local".to_string(),
                                state: failed.clone(),
                            },
                        );
                        results.push((planned.clone(), failed));
                    }
                    return results;
                }
            };
            for planned in &plan.local_repos {
                let outcome = run_local_checkout(
                    &state,
                    planned,
                    &projects_root,
                    allow_reclone_missing_saved,
                )
                .await;
                results.push((planned.clone(), outcome));
            }
            results
        };

        let worker_future = async {
            let mut results: Vec<(PlannedCheckout, WorkerCheckoutOutcome)> = Vec::new();
            let Some(ref node_id) = plan.worker_node_id else {
                return results;
            };
            let mut endpoint_unsupported = false;
            for planned in &plan.worker_repos {
                if endpoint_unsupported {
                    results.push((planned.clone(), WorkerCheckoutOutcome::EndpointNotSupported));
                    continue;
                }
                let outcome = state
                    .workers
                    .ensure_worker_repo_checkout(
                        &state,
                        node_id,
                        &planned.repo_id,
                        &planned.github_repo,
                        &planned.remote_url,
                        planned.base_branch.as_deref(),
                    )
                    .await;
                if outcome == WorkerCheckoutOutcome::EndpointNotSupported {
                    endpoint_unsupported = true;
                }
                results.push((planned.clone(), outcome));
            }
            results
        };

        let (local_results, worker_results) = tokio::join!(local_future, worker_future);

        let mut local_target_failed: Option<(PlannedCheckout, CheckoutFailure, String)> = None;
        let mut local_target_ready = !plan.local_repos.iter().any(|r| r.is_target);

        for (planned, outcome) in local_results {
            match outcome {
                CheckoutState::Ready { .. } => {
                    if planned.is_target {
                        local_target_ready = true;
                    }
                }
                CheckoutState::Failed { reason, message } => {
                    if planned.is_target {
                        local_target_ready = false;
                        local_target_failed = Some((planned, reason, message));
                    } else {
                        record_skipped_extra_repo(
                            &task_id,
                            &planned.repo_id,
                            format!(
                                "Note: Read-only workspace repository '{}' could not be cloned locally ({message}) and is unavailable for this thread.",
                                planned.github_repo
                            ),
                        );
                    }
                }
                CheckoutState::Cloning { .. }
                | CheckoutState::Missing
                | CheckoutState::Unknown => {}
            }
        }

        let worker_label = plan
            .worker_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("the worker");

        for (planned, outcome) in worker_results {
            match outcome {
                WorkerCheckoutOutcome::EndpointNotSupported => {
                    if planned.is_target {
                        if !planned.can_bundle_fallback {
                            let detail = format!(
                                "{worker_label} is running an older Roger worker that does not support direct repo checkout yet. Update {worker_label} to run threads on secondary workspace repositories."
                            );
                            mark_task_checkout_failed(&state, &task_id, detail);
                            return;
                        }
                        if local_target_ready {
                            record_worker_bundle_fallback(&task_id, &planned.repo_id);
                        } else if local_target_failed.is_none() {
                            let detail = format!(
                                "{worker_label} is running an older Roger worker that does not support direct repo checkout yet. Update {worker_label} and retry."
                            );
                            mark_task_checkout_failed(&state, &task_id, detail);
                            return;
                        }
                    } else {
                        record_skipped_extra_repo(
                            &task_id,
                            &planned.repo_id,
                            format!(
                                "Note: Read-only workspace repository '{}' was skipped because {worker_label} is running an older Roger worker without direct repo checkout support.",
                                planned.github_repo
                            ),
                        );
                    }
                }
                WorkerCheckoutOutcome::State(CheckoutState::Ready { .. }) => {}
                WorkerCheckoutOutcome::State(CheckoutState::Failed {
                    reason: CheckoutFailure::NoAccess,
                    message,
                }) => {
                    if planned.is_target {
                        if local_target_ready {
                            record_worker_bundle_fallback(&task_id, &planned.repo_id);
                        } else {
                            let owner_hint = github_owner(&planned.github_repo)
                                .map(|o| format!(" for `{o}`"))
                                .unwrap_or_default();
                            let detail = format!(
                                "Could not access {} on this Mac or on {worker_label}. Check your GitHub credentials or add a GitHub token{owner_hint} in Settings, then retry. ({message})",
                                planned.github_repo
                            );
                            mark_task_checkout_failed(&state, &task_id, detail);
                            return;
                        }
                    } else {
                        record_skipped_extra_repo(
                            &task_id,
                            &planned.repo_id,
                            format!(
                                "Note: Read-only workspace repository '{}' could not be cloned on {worker_label} ({message}) and is unavailable for this thread.",
                                planned.github_repo
                            ),
                        );
                    }
                }
                WorkerCheckoutOutcome::State(CheckoutState::Failed { reason, message }) => {
                    if planned.is_target {
                        if reason == CheckoutFailure::Unreachable {
                            if let Some(ref node_id) = plan.worker_node_id {
                                if state.workers.lost_contact_with(&state, node_id, &message).await {
                                    wait_for_worker_checkout(&state, &task_id, node_id, worker_label);
                                    return;
                                }
                            }
                        }
                        let detail = format!(
                            "Failed to clone {} on {worker_label} ({reason:?}): {message}",
                            planned.github_repo
                        );
                        mark_task_checkout_failed(&state, &task_id, detail);
                        return;
                    } else {
                        record_skipped_extra_repo(
                            &task_id,
                            &planned.repo_id,
                            format!(
                                "Note: Read-only workspace repository '{}' could not be cloned on {worker_label} ({message}) and is unavailable for this thread.",
                                planned.github_repo
                            ),
                        );
                    }
                }
                WorkerCheckoutOutcome::State(
                    CheckoutState::Cloning { .. }
                    | CheckoutState::Missing
                    | CheckoutState::Unknown,
                ) => {}
            }
        }

        if let Some((planned, reason, message)) = local_target_failed {
            let detail = match reason {
                CheckoutFailure::FolderBlocked => message,
                CheckoutFailure::NoAccess => {
                    let owner_hint = github_owner(&planned.github_repo)
                        .map(|o| format!(" for `{o}`"))
                        .unwrap_or_default();
                    format!(
                        "Could not access {}. Check your GitHub credentials or add a GitHub token{owner_hint} in Settings, then retry. ({message})",
                        planned.github_repo
                    )
                }
                _ => format!("Failed to clone {}: {message}", planned.github_repo),
            };
            mark_task_checkout_failed(&state, &task_id, detail);
            return;
        }

        let current = match store::get_task(&state.db, &task_id) {
            Ok(Some(t)) => t,
            _ => return,
        };
        if current.status != OrchTaskStatus::Queued {
            return;
        }
        let _ = store::set_queue_reason(&state.db, &task_id, None);
        if let Err(err) =
            super::ticket_manager::resume_after_checkout(&state, &task_id).await
        {
            mark_task_checkout_failed(&state, &task_id, err);
        }
    });

    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestrator::store::CreateOrchTaskParams;
    use crate::orchestrator::ticket_manager;
    use crate::db::Database;
    use crate::mcp::secrets::SecretStore;
    use crate::models::{CreateProjectReq, PatchSettingsReq};
    use crate::runtime::agent_registry::AgentRegistry;
    use crate::worker::github_tokens::secret_key_for_owner;
    use crate::worker::protocol::{WorkerCapabilities, WorkerNodeRecord, WorkerNodeStatus, WorkerTelemetry};
    use std::process::Stdio;
    use std::time::{Duration, Instant};
    use tokio::process::Command;
    use uuid::Uuid;

    struct TestEnv {
        state: AppState,
        root: PathBuf,
        projects_root: PathBuf,
    }

    impl Drop for TestEnv {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    impl TestEnv {
        fn new(label: &str) -> Self {
            let root = std::env::temp_dir()
                .join(format!("roger-coq-{label}-{}", Uuid::new_v4().simple()));
            let data_dir = root.join("data");
            let projects_root = root.join("coding");
            std::fs::create_dir_all(&data_dir).unwrap();
            std::fs::create_dir_all(&projects_root).unwrap();
            let db = Database::open(&data_dir).unwrap();
            let agents = AgentRegistry::open(&data_dir).unwrap();
            agents.register_fast_mock();
            let state = AppState::new_with_data_dir(db, agents, data_dir, 0);
            state
                .db
                .patch_settings(PatchSettingsReq {
                    projects_root: Some(projects_root.to_string_lossy().to_string()),
                    compute_max_concurrent_tasks: Some(4),
                    ..Default::default()
                })
                .unwrap();
            Self {
                state,
                root,
                projects_root,
            }
        }

        async fn stop_all(&self) {
            for task in store::list_tasks(&self.state.db, None, None, None).unwrap() {
                self.state.orchestrator.stop_active_task(&task.id).await;
            }
        }
    }

    async fn git(dir: Option<&Path>, args: &[&str]) -> String {
        let mut cmd = Command::new("git");
        cmd.args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(d) = dir {
            cmd.current_dir(d);
        }
        let out = cmd.output().await.unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    async fn create_bare_repo(root: &Path, name: &str) -> PathBuf {
        let bare = root.join(format!("{name}.git"));
        let bare_str = bare.to_string_lossy().to_string();
        git(None, &["init", "--bare", "-b", "main", &bare_str]).await;

        let src = root.join(format!("{name}-src"));
        std::fs::create_dir_all(&src).unwrap();
        git(Some(&src), &["init", "-b", "main"]).await;
        git(Some(&src), &["config", "user.name", "Test"]).await;
        git(Some(&src), &["config", "user.email", "test@example.com"]).await;
        std::fs::write(src.join("README.md"), format!("# {name}\n")).unwrap();
        git(Some(&src), &["add", "-A"]).await;
        git(Some(&src), &["commit", "-m", "initial"]).await;
        git(Some(&src), &["remote", "add", "origin", &bare_str]).await;
        git(Some(&src), &["push", "-u", "origin", "main"]).await;
        bare
    }

    fn create_github_workspace(
        db: &Database,
        name: &str,
        github_repo: &str,
        remote_url: &str,
        saved_path: &str,
    ) -> Project {
        let proj = db
            .create_project(CreateProjectReq {
                name: name.to_string(),
                path: (!saved_path.is_empty()).then(|| saved_path.to_string()),
                github: Some(github_repo.to_string()),
                default_use_worktree: Some(true),
                auto_push_on_merge: Some(false),
                auto_merge_base: None,
                ..Default::default()
            })
            .unwrap();
        let repo_id = proj.main_repo().unwrap().repo_id.clone();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE workspace_repos SET remote_url = ?1, path = ?2 WHERE project_id = ?3 AND repo_id = ?4",
                rusqlite::params![remote_url, saved_path, proj.id, repo_id],
            )
            .map_err(|e| e.to_string())?;
            conn.execute(
                "UPDATE projects SET path = ?1 WHERE id = ?2",
                rusqlite::params![saved_path, proj.id],
            )
            .map_err(|e| e.to_string())?;
            Ok(())
        })
        .unwrap();
        db.get_project(&proj.id).unwrap().unwrap()
    }

    #[tokio::test]
    async fn queue_until_cloned_clones_in_background_without_blocking_other_threads_and_persists_path()
    {
        let env = TestEnv::new("queue-clone");
        let bare = create_bare_repo(&env.root, "api").await;
        let bare_url = bare.to_string_lossy().to_string();
        let proj = create_github_workspace(&env.state.db, "API", "acme/api", &bare_url, "");
        let repo_id = proj.main_repo().unwrap().repo_id.clone();

        let clone_task = store::create_task(
            &env.state.db,
            CreateOrchTaskParams {
                title: "Build API endpoint".into(),
                goal: "Implement endpoint".into(),
                project_id: Some(proj.id.clone()),
                repo_id: Some(repo_id.clone()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let other_task = store::create_task(
            &env.state.db,
            CreateOrchTaskParams {
                title: "Concurrent unrelated thread".into(),
                goal: "Run immediately".into(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let started_clone = ticket_manager::start_new_thread(
            &env.state,
            &clone_task.id,
            format!("holdturn={}", env.root.join("clone-done").display()),
            Vec::new(),
        )
        .await
        .unwrap();
        assert_eq!(started_clone.status, OrchTaskStatus::Queued);
        assert!(
            started_clone
                .queue_reason
                .as_deref()
                .is_some_and(|r| r.contains("acme/api")),
            "unexpected queue_reason: {:?}",
            started_clone.queue_reason
        );
        assert!(store::queued_start(&env.state.db, &clone_task.id)
            .unwrap()
            .is_some());

        let started_other = ticket_manager::start_new_thread(
            &env.state,
            &other_task.id,
            format!("holdturn={}", env.root.join("other-done").display()),
            Vec::new(),
        )
        .await
        .unwrap();
        assert_eq!(started_other.status, OrchTaskStatus::Running);

        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let current = store::get_task(&env.state.db, &clone_task.id)
                .unwrap()
                .unwrap();
            if current.status == OrchTaskStatus::Running {
                assert!(current.queue_reason.is_none());
                assert!(current
                    .worktree_path
                    .as_deref()
                    .is_some_and(|p| Path::new(p).is_dir()));
                break;
            }
            assert!(
                Instant::now() < deadline,
                "task never transitioned from Queued to Running: {current:?}"
            );
            tokio::time::sleep(Duration::from_millis(30)).await;
        }

        let refreshed_proj = env.state.db.get_project(&proj.id).unwrap().unwrap();
        let refreshed_repo = refreshed_proj.repo_by_id(&repo_id).unwrap();
        assert!(
            !refreshed_repo.path.trim().is_empty(),
            "repo path should be persisted after clone"
        );
        assert!(Path::new(&refreshed_repo.path).join(".git").exists());
        assert_eq!(refreshed_proj.path, refreshed_repo.path);

        std::fs::write(env.root.join("clone-done"), "").unwrap();
        std::fs::write(env.root.join("other-done"), "").unwrap();
        env.stop_all().await;
    }

    #[tokio::test]
    async fn missing_saved_folder_fails_then_retry_reclones_and_starts() {
        let env = TestEnv::new("missing-saved-retry");
        let bare = create_bare_repo(&env.root, "widget").await;
        let bare_url = bare.to_string_lossy().to_string();
        let missing_dir = env.root.join("disconnected-drive").join("widget");
        let missing_str = missing_dir.to_string_lossy().to_string();
        let proj =
            create_github_workspace(&env.state.db, "Widget", "acme/widget", &bare_url, &missing_str);
        let repo_id = proj.main_repo().unwrap().repo_id.clone();

        let task = store::create_task(
            &env.state.db,
            CreateOrchTaskParams {
                title: "Fix widget".into(),
                goal: "Fix it".into(),
                project_id: Some(proj.id.clone()),
                repo_id: Some(repo_id.clone()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let first = ticket_manager::start_new_thread(
            &env.state,
            &task.id,
            format!("holdturn={}", env.root.join("widget-done").display()),
            Vec::new(),
        )
        .await
        .unwrap();
        assert_eq!(first.status, OrchTaskStatus::Queued);

        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let current = store::get_task(&env.state.db, &task.id).unwrap().unwrap();
            if current.status == OrchTaskStatus::Failed {
                let err = current.error.as_deref().unwrap_or("");
                assert!(
                    err.contains("missing") || err.contains(&missing_str),
                    "expected missing saved path error, got: {err}"
                );
                break;
            }
            assert!(
                Instant::now() < deadline,
                "task never failed on missing saved folder: {current:?}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        let retried = ticket_manager::force_start_queued_task(&env.state, &task.id)
            .await
            .unwrap();
        assert_eq!(retried.status, OrchTaskStatus::Queued);

        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let current = store::get_task(&env.state.db, &task.id).unwrap().unwrap();
            if current.status == OrchTaskStatus::Running {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "retried task never reached Running: {current:?}"
            );
            tokio::time::sleep(Duration::from_millis(30)).await;
        }

        let refreshed_proj = env.state.db.get_project(&proj.id).unwrap().unwrap();
        let new_path = &refreshed_proj.repo_by_id(&repo_id).unwrap().path;
        assert!(Path::new(new_path).join(".git").exists());
        assert!(Path::new(new_path).starts_with(&env.projects_root));

        std::fs::write(env.root.join("widget-done"), "").unwrap();
        env.stop_all().await;
    }

    #[tokio::test]
    async fn extra_readonly_repo_clone_failure_does_not_fail_thread() {
        let env = TestEnv::new("extra-repo-fail");
        let bare = create_bare_repo(&env.root, "main-app").await;
        let bare_url = bare.to_string_lossy().to_string();
        let proj = create_github_workspace(&env.state.db, "Suite", "acme/main-app", &bare_url, "");
        let main_repo_id = proj.main_repo().unwrap().repo_id.clone();

        let bad_remote = env
            .root
            .join("does-not-exist.git")
            .to_string_lossy()
            .to_string();
        env.state
            .db
            .add_workspace_repo(
                &proj.id,
                WorkspaceRepo {
                    project_id: proj.id.clone(),
                    repo_id: roger_workspace::github::repo_id_for_github("acme/broken-docs"),
                    github_repo: Some("acme/broken-docs".to_string()),
                    remote_url: Some(bad_remote),
                    default_branch: Some("main".to_string()),
                    is_main: false,
                    position: 1,
                    path: String::new(),
                },
            )
            .unwrap();

        let task = store::create_task(
            &env.state.db,
            CreateOrchTaskParams {
                title: "Update main app".into(),
                goal: "Do work".into(),
                project_id: Some(proj.id.clone()),
                repo_id: Some(main_repo_id.clone()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();

        ticket_manager::start_new_thread(
            &env.state,
            &task.id,
            format!("holdturn={}", env.root.join("suite-done").display()),
            Vec::new(),
        )
        .await
        .unwrap();

        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let current = store::get_task(&env.state.db, &task.id).unwrap().unwrap();
            if current.status == OrchTaskStatus::Running {
                break;
            }
            assert_ne!(
                current.status,
                OrchTaskStatus::Failed,
                "extra repo failure must not fail thread: {:?}",
                current.error
            );
            assert!(Instant::now() < deadline, "task never started: {current:?}");
            tokio::time::sleep(Duration::from_millis(30)).await;
        }

        let messages = store::list_task_messages(&env.state.db, &task.id).unwrap();
        assert!(
            messages
                .iter()
                .any(|m| m.role == "user" && m.content.contains("acme/broken-docs")),
            "expected prompt note mentioning failed extra repo, got: {messages:?}"
        );

        std::fs::write(env.root.join("suite-done"), "").unwrap();
        env.stop_all().await;
    }

    #[test]
    fn worker_git_credentials_included_only_over_tailscale_or_https_with_auto_sync() {
        let env = TestEnv::new("worker-git-creds");
        let secrets = SecretStore::open(&env.state.data_dir);
        secrets
            .set(&secret_key_for_owner("acme"), "ghp_test_token_123")
            .unwrap();

        let make_node = |url: &str, auto_sync_configs: bool| WorkerNodeRecord {
            id: "node_1".to_string(),
            worker_id: None,
            moved_to_hub: None,
            name: "Worker".to_string(),
            tailscale_url: url.to_string(),
            token_secret_key: "worker/node_1/token".to_string(),
            enabled: true,
            auto_sync_configs,
            no_project_work: false,
            routing_priority: 100,
            max_slots_override: None,
            status: WorkerNodeStatus::Online,
            capabilities: WorkerCapabilities::default(),
            telemetry: WorkerTelemetry::default(),
            synced_config_hash: None,
            synced_config_at: None,
            last_seen_at: None,
            last_error: None,
            created_at: String::new(),
            updated_at: String::new(),
        };

        let tailscale_ip = make_node("http://100.64.0.10:47822", true);
        let b_ts = super::super::nodes::WorkerNodeManager::build_hub_config_bundle_for_node(
            &env.state,
            true,
            &tailscale_ip,
        )
        .unwrap();
        assert_eq!(
            b_ts.git_credentials.get("acme").map(String::as_str),
            Some("ghp_test_token_123")
        );

        let https_node = make_node("https://worker.example.com:47822", true);
        let b_https = super::super::nodes::WorkerNodeManager::build_hub_config_bundle_for_node(
            &env.state,
            true,
            &https_node,
        )
        .unwrap();
        assert_eq!(
            b_https.git_credentials.get("acme").map(String::as_str),
            Some("ghp_test_token_123")
        );

        let plain_http = make_node("http://192.168.1.50:47822", true);
        let b_http = super::super::nodes::WorkerNodeManager::build_hub_config_bundle_for_node(
            &env.state,
            true,
            &plain_http,
        )
        .unwrap();
        assert!(b_http.git_credentials.is_empty());

        let auto_sync_off = make_node("https://worker.example.com:47822", false);
        let b_off = super::super::nodes::WorkerNodeManager::build_hub_config_bundle_for_node(
            &env.state,
            true,
            &auto_sync_off,
        )
        .unwrap();
        assert!(b_off.git_credentials.is_empty());
    }

    #[tokio::test]
    async fn older_worker_404_on_checkout_falls_back_to_bundle_sync_and_clears_after_upgrade() {
        use axum::routing::post;
        use axum::{Json, Router};
        use std::collections::BTreeMap;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::net::TcpListener;

        let env = TestEnv::new("worker-checkout-404");
        let bare = create_bare_repo(&env.root, "roger-rust").await;
        let bare_url = bare.to_string_lossy().to_string();
        let local_checkout = env.projects_root.join("roger-rust");
        let local_checkout_str = local_checkout.to_string_lossy().to_string();
        git(None, &["clone", &bare_url, &local_checkout_str]).await;
        let base_sha = git(Some(&local_checkout), &["rev-parse", "refs/heads/main"]).await;

        let proj = create_github_workspace(
            &env.state.db,
            "Roger",
            "leondixon/roger-rust",
            &bare_url,
            &local_checkout_str,
        );
        let main_repo_id = proj.main_repo().unwrap().repo_id.clone();

        let secondary_repo_id = roger_workspace::github::repo_id_for_github("leondixon/docs");
        env.state
            .db
            .add_workspace_repo(
                &proj.id,
                WorkspaceRepo {
                    project_id: proj.id.clone(),
                    repo_id: secondary_repo_id.clone(),
                    github_repo: Some("leondixon/docs".to_string()),
                    remote_url: Some(bare_url.clone()),
                    default_branch: Some("main".to_string()),
                    is_main: false,
                    position: 1,
                    path: String::new(),
                },
            )
            .unwrap();
        let proj = env.state.db.get_project(&proj.id).unwrap().unwrap();

        let sync_origin_hits = Arc::new(AtomicUsize::new(0));
        let hits_for_route = sync_origin_hits.clone();
        let sha_for_route = base_sha.clone();
        let worker_app = Router::new().route(
            "/worker/repos/{project_id}/sync-origin",
            post(move || {
                let hits = hits_for_route.clone();
                let sha = sha_for_route.clone();
                async move {
                    hits.fetch_add(1, Ordering::SeqCst);
                    Json(crate::worker::protocol::WorkerRepoSyncResp {
                        refs: crate::worker::protocol::WorkerRefsResponse {
                            project_id: "proj".to_string(),
                            has_repo: true,
                            refs: BTreeMap::from([("refs/heads/main".to_string(), sha.clone())]),
                        },
                        origin: roger_protocol::OriginSync::UpToDate { sha },
                    })
                }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let worker_addr = listener.local_addr().unwrap();
        let worker_server = tokio::spawn(async move {
            axum::serve(listener, worker_app).await.unwrap();
        });

        let token_key = "worker/node_mac_mini/token".to_string();
        env.state
            .mcp
            .secrets()
            .set(&token_key, "rgw_old_worker_token")
            .unwrap();
        let now = chrono::Utc::now().to_rfc3339();
        let caps = WorkerCapabilities {
            protocol_version: Some(crate::worker::protocol::WORKER_PROTOCOL_VERSION),
            build_id: Some("old-build-v1".to_string()),
            max_concurrent_tasks: 4,
            agents: vec![crate::worker::protocol::WorkerAgentCapability {
                id: "mock".to_string(),
                available: true,
                version: Some("1.0".to_string()),
                logged_in: true,
                problem: None,
            }],
            ..Default::default()
        };
        let mut node = WorkerNodeRecord {
            id: "node_mac_mini".to_string(),
            worker_id: None,
            moved_to_hub: None,
            name: "Mac Mini".to_string(),
            tailscale_url: format!("http://{worker_addr}"),
            token_secret_key: token_key,
            enabled: true,
            auto_sync_configs: false,
            no_project_work: false,
            routing_priority: 10,
            max_slots_override: None,
            status: WorkerNodeStatus::Online,
            capabilities: caps,
            telemetry: WorkerTelemetry {
                max_slots: 4,
                ..Default::default()
            },
            synced_config_hash: None,
            synced_config_at: None,
            last_seen_at: Some(now.clone()),
            last_error: None,
            created_at: now.clone(),
            updated_at: now,
        };
        env.state.db.insert_worker_node(&node).unwrap();

        let task = store::create_task(
            &env.state.db,
            CreateOrchTaskParams {
                title: "Run on older Mac Mini".into(),
                goal: "Do work".into(),
                project_id: Some(proj.id.clone()),
                repo_id: Some(main_repo_id.clone()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                requested_node_id: Some(node.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();

        let placement = NodePlacement::Remote(node.id.clone());
        let initial_plan = plan_checkouts(&env.state, &task, Some(&proj), &placement)
            .expect("first task should plan worker checkout before 404 is seen");
        assert_eq!(initial_plan.worker_repos.len(), 2);

        ticket_manager::start_new_thread(&env.state, &task.id, "Implement fix".into(), Vec::new())
            .await
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if sync_origin_hits.load(Ordering::SeqCst) > 0 {
                break;
            }
            let current = store::get_task(&env.state.db, &task.id).unwrap().unwrap();
            if current.status == OrchTaskStatus::Failed {
                let err = current.error.as_deref().unwrap_or("");
                assert!(
                    !err.contains("404 Not Found") && !err.contains("Failed to clone"),
                    "older worker 404 must fall back instead of failing checkout: {err}"
                );
                break;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for checkout 404 fallback to reach sync-origin: {current:?}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        assert!(
            sync_origin_hits.load(Ordering::SeqCst) >= 1,
            "expected legacy sync-origin fallback to run after checkout 404"
        );
        assert!(is_worker_bundle_fallback(&task.id, &main_repo_id));
        assert!(env.state.workers.is_checkout_endpoint_unsupported(&node));

        let second_task = store::create_task(
            &env.state.db,
            CreateOrchTaskParams {
                title: "Second thread on older Mac Mini".into(),
                goal: "Do more work".into(),
                project_id: Some(proj.id.clone()),
                repo_id: Some(main_repo_id.clone()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                requested_node_id: Some(node.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            plan_checkouts(&env.state, &second_task, Some(&proj), &placement).is_none(),
            "subsequent main-repo tasks on the same old worker build should skip checkout planning"
        );

        let secondary_task = store::create_task(
            &env.state.db,
            CreateOrchTaskParams {
                title: "Secondary repo thread on older Mac Mini".into(),
                goal: "Edit docs".into(),
                project_id: Some(proj.id.clone()),
                repo_id: Some(secondary_repo_id.clone()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                requested_node_id: Some(node.id.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        let secondary_plan = plan_checkouts(&env.state, &secondary_task, Some(&proj), &placement)
            .expect("secondary repo on older worker should not silently bundle into main repo");
        assert!(secondary_plan
            .worker_repos
            .iter()
            .any(|r| r.repo_id == secondary_repo_id && !r.can_bundle_fallback));

        node.capabilities.build_id = Some("new-build-v2".to_string());
        node.capabilities.projects_root = Some("/Users/macmini/Projects".to_string());
        env.state
            .db
            .update_worker_node_runtime(
                &node.id,
                node.status,
                Some(&node.capabilities),
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        assert!(!env.state.workers.is_checkout_endpoint_unsupported(&node));
        assert!(
            plan_checkouts(&env.state, &second_task, Some(&proj), &placement).is_some(),
            "upgraded worker should resume direct repo checkout planning"
        );

        worker_server.abort();
        env.stop_all().await;
    }
}
