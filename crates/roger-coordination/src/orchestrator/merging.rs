use super::base_health;
use super::blockers;
use super::bus::has_remaining_pending_gates;
use super::checkout_queue::{
    resolve_task_repo_default_branch, resolve_task_repo_name, resolve_task_repo_path,
};
use super::media_snapshot;
use super::merge_gate::{self, Gate};
use super::merge_queue;
use super::runner::{resolve_task_workspace, spawn_resolution_turn};
use super::settle::status_without_merge;
use super::sleep::stop_thread_processes;
use super::store::{self, UpdateOrchTaskParams};
use super::task_lifecycle::spawn_background_repo_reindex;
use super::types::{AfterResolve, ConflictResolution, OrchEvent, OrchTask, OrchTaskStatus};
use super::worktree_gc;
use crate::state::AppState;
use crate::models::GitDiffResponse;
use crate::workspace::git_diff::{
    self, MergeBlockerCode, MergeBlockerInfo, MergeStrategy, MergeWorktreeError,
    MergeWorktreeOptions, MergeWorktreeResult,
};
use serde::Deserialize;
use std::future::Future;
use std::path::{Path as FsPath, PathBuf};
use std::pin::Pin;

pub(super) fn resolve_task_default_branch_hint(
    state: &AppState,
    task: &super::types::OrchTask,
) -> Option<String> {
    task.project_id
        .as_deref()
        .and_then(|pid| state.db.get_project(pid).ok().flatten())
        .and_then(|p| {
            resolve_task_repo_default_branch(&p, task.repo_id.as_deref()).map(str::to_string)
        })
}

pub(super) fn resolve_task_base_branch_hint(state: &AppState, task: &super::types::OrchTask) -> Option<String> {
    if let Some(b) = task
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(b.to_string());
    }
    resolve_task_default_branch_hint(state, task)
}


pub(super) fn resolve_task_auto_push_on_merge(state: &AppState, task: &super::types::OrchTask) -> bool {
    task.project_id
        .as_deref()
        .and_then(|pid| state.db.get_project(pid).ok().flatten())
        .map(|p| p.auto_push_on_merge)
        .unwrap_or(true)
}


fn primary_repo_of_worktree(worktree: &str) -> Option<PathBuf> {
    let worktree = FsPath::new(worktree.trim());
    let link = std::fs::read_to_string(worktree.join(".git")).ok()?;
    let git_dir = worktree.join(link.trim().strip_prefix("gitdir:")?.trim());
    if !git_dir.is_dir() {
        return None;
    }
    let common_dir = git_dir.parent()?.parent()?;
    if common_dir.file_name()? != ".git" {
        return None;
    }
    common_dir.parent().map(FsPath::to_path_buf)
}


pub fn resolve_task_primary_repo_dir(state: &AppState, task: &super::types::OrchTask) -> Option<PathBuf> {
    if let Some(pid) = task.project_id.as_deref() {
        if let Ok(Some(proj)) = state.db.get_project(pid) {
            let trimmed = resolve_task_repo_path(&proj, task.repo_id.as_deref());
            if !trimmed.is_empty() {
                let p = PathBuf::from(trimmed);
                if p.is_dir() {
                    return Some(p);
                }
            }
        }
    }
    if let Some(repo) = task.worktree_path.as_deref().and_then(primary_repo_of_worktree) {
        return Some(repo);
    }
    task.project_id.as_ref()?;
    let settings = state.db.get_settings().unwrap_or_default();
    let cfg_dir = settings.antigravity_working_dir.trim();
    if !cfg_dir.is_empty() {
        let p = PathBuf::from(cfg_dir);
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}


pub(super) fn task_feature_branch<'a>(
    task: &'a OrchTask,
    base_hint: Option<&str>,
) -> Option<&'a str> {
    let branch = task.branch.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
    let base = base_hint.map(str::trim).filter(|s| !s.is_empty());
    let is_base = match base {
        Some(b) => branch == b,
        None => matches!(branch, "main" | "master"),
    };
    (!is_base).then_some(branch)
}


pub async fn capture_task_git_diff(state: &AppState, task: &super::types::OrchTask) -> GitDiffResponse {
    if task
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_none()
        && task
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_none()
    {
        return GitDiffResponse {
            available: false,
            repo_root: None,
            branch: None,
            files: Vec::new(),
            raw_diff: String::new(),
            truncated: false,
            summary: "Not a git repository".to_string(),
            error: None,
            commits_ahead: 0,
        };
    }
    let base_hint = resolve_task_base_branch_hint(state, task);
    if let Some(node_id) = task
        .node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return match state
            .workers
            .fetch_remote_diff(node_id, &task.id, base_hint.clone())
            .await
        {
            Ok(diff) => diff,
            Err(err) => {
                if let (Some(branch), Some(repo_dir)) = (
                    task_feature_branch(task, base_hint.as_deref()),
                    resolve_task_primary_repo_dir(state, task),
                ) {
                    if git_diff::local_branch_exists(&repo_dir, branch).await {
                        return git_diff::capture_branch_diff(
                            &repo_dir,
                            branch,
                            base_hint.as_deref(),
                        )
                        .await;
                    }
                }
                GitDiffResponse {
                    available: false,
                    repo_root: None,
                    branch: task.branch.clone(),
                    files: Vec::new(),
                    raw_diff: String::new(),
                    truncated: false,
                    summary: String::new(),
                    error: Some(err),
                    commits_ahead: 0,
                }
            }
        };
    }
    if let Some(wt) = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let wt_path = FsPath::new(wt);
        if wt_path.is_dir() {
            return git_diff::capture_worktree_diff(wt_path, base_hint.as_deref()).await;
        }
    }
    if let (Some(branch), Some(repo_dir)) = (
        task_feature_branch(task, base_hint.as_deref()),
        resolve_task_primary_repo_dir(state, task),
    ) {
        if git_diff::local_branch_exists(&repo_dir, branch).await {
            return git_diff::capture_branch_diff(&repo_dir, branch, base_hint.as_deref()).await;
        }
        if git_diff::is_thread_branch(branch) {
            return GitDiffResponse {
                available: true,
                repo_root: Some(repo_dir.to_string_lossy().to_string()),
                branch: Some(branch.to_string()),
                files: Vec::new(),
                raw_diff: String::new(),
                truncated: false,
                summary: "Working tree clean".to_string(),
                error: None,
                commits_ahead: 0,
            };
        }
    }
    let settings = state.db.get_settings().unwrap_or_default();
    let workspace = resolve_task_workspace(state, task, &settings);
    git_diff::capture_git_diff(&workspace).await
}


/// The diff a thread's review is built from, and the folder it was read in.
pub(crate) async fn capture_task_review_diff(
    state: &AppState,
    task: &OrchTask,
    requested_scope: &str,
) -> (git_diff::ScopedGitDiff, PathBuf) {
    let settings = state.db.get_settings().unwrap_or_default();
    let workspace = resolve_task_workspace(state, task, &settings);
    let has_worktree = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .is_some_and(|wt| !wt.is_empty() && FsPath::new(wt).is_dir());
    let base_hint = resolve_task_base_branch_hint(state, task);
    let diff = if has_worktree {
        git_diff::capture_scoped_git_diff_with_base_hint(&workspace, requested_scope, base_hint.as_deref()).await
    } else if let (Some(branch), Some(repo_dir)) = (
        task_feature_branch(task, base_hint.as_deref()),
        resolve_task_primary_repo_dir(state, task),
    ) {
        if git_diff::local_branch_exists(&repo_dir, branch).await {
            git_diff::capture_scoped_branch_diff(&repo_dir, branch, base_hint.as_deref()).await
        } else {
            git_diff::capture_scoped_git_diff(&workspace, requested_scope).await
        }
    } else {
        git_diff::capture_scoped_git_diff(&workspace, requested_scope).await
    };
    (diff, workspace)
}


#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum MergeTaskStrategy {
    #[default]
    Default,
    StashAndMerge,
    CommitWipAndMerge,
    RebaseInThread,
    RetryPush,
    FixChecks,
}


#[derive(Debug, Default, Deserialize)]
pub(super) struct MergeTaskBody {
    #[serde(default)]
    pub(super) strategy: MergeTaskStrategy,
    #[serde(default)]
    pub(super) wip_commit_message: Option<String>,
    #[serde(default)]
    pub(super) conflict_files: Vec<String>,
    /// With `rebase_in_thread`: what happens once the conflicts are resolved.
    #[serde(default)]
    pub(super) after_resolve: Option<AfterResolve>,
    #[serde(default)]
    pub(super) cancel: bool,
    /// Stop a `testing` thread's final checks and merge at once.
    #[serde(default)]
    pub(super) ship_now: bool,
    #[serde(default)]
    pub(super) override_checks: bool,
}


pub(super) fn canonical_repo_lock_key(repo_dir: &FsPath) -> String {
    std::fs::canonicalize(repo_dir)
        .unwrap_or_else(|_| repo_dir.to_path_buf())
        .to_string_lossy()
        .to_string()
}


pub(super) fn parse_queued_merge_strategy(raw: Option<&str>) -> MergeStrategy {
    match raw.map(str::trim).unwrap_or("") {
        "stash_and_merge" => MergeStrategy::StashAndMerge,
        "commit_wip_and_merge" => MergeStrategy::CommitWipAndMerge,
        _ => MergeStrategy::Default,
    }
}


/// The resolution carries on, but the user looks at it before it merges.
pub(super) fn without_auto_merge(task: &OrchTask) -> Option<ConflictResolution> {
    task.conflict_resolution
        .clone()
        .filter(|r| r.mode == AfterResolve::Merge)
        .map(|r| ConflictResolution {
            mode: AfterResolve::Review,
            ..r
        })
}


pub(super) async fn cancel_queued_merge_impl(
    state: &AppState,
    id: &str,
) -> Result<Option<OrchTask>, String> {
    let Some(task) = store::get_task(&state.db, id)? else {
        return Ok(None);
    };
    // A merge that is already running cannot be cancelled.
    if task.merge_in_progress || state.orchestrator.is_merge_active(id).await {
        return Ok(Some(task));
    }
    state.orchestrator.clear_queued_merge_state(id).await;
    let updated = store::update_task(
        &state.db,
        id,
        UpdateOrchTaskParams {
            status: (task.status == OrchTaskStatus::Shipping)
                .then(|| status_without_merge(state, &task)),
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            merge_blocker: Some(None),
            conflict_resolution: if matches!(
                task.status,
                OrchTaskStatus::Shipping | OrchTaskStatus::ReadyToShip | OrchTaskStatus::Completed
            ) {
                Some(None)
            } else {
                without_auto_merge(&task).map(Some)
            },
            ..Default::default()
        },
    )?;
    if let Some(ref task) = updated {
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task: task.clone() });
    }
    Ok(updated)
}


/// Takes a thread out of `shipping` after its merge did not happen.
pub(super) async fn release_unmerged_task(
    state: &AppState,
    task: &OrchTask,
    blocker: Option<MergeBlockerInfo>,
) -> OrchTask {
    state.orchestrator.clear_queued_merge_state(&task.id).await;
    let status = status_without_merge(state, task);
    let updated = match store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            status: Some(status),
            current_activity: Some(None),
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            merge_in_progress: Some(false),
            merge_blocker: Some(blocker.clone()),
            conflict_resolution: Some(None),
            ..Default::default()
        },
    ) {
        Ok(Some(t)) => t,
        other => {
            if let Err(e) = other {
                eprintln!("[orchestrator] failed to release unmerged {}: {e}", task.id);
            }
            let mut t = task.clone();
            t.status = status;
            t.merge_queued = false;
            t.merge_queued_strategy = None;
            t.merge_in_progress = false;
            t.merge_blocker = blocker;
            t.conflict_resolution = None;
            t
        }
    };
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });
    updated
}


pub(super) async fn clear_queued_merge_and_emit_blocked(
    state: &AppState,
    task: &OrchTask,
    error: String,
    blocker: Option<MergeBlockerInfo>,
) {
    let updated = release_unmerged_task(state, task, blocker.clone()).await;
    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskMergeBlocked {
            task_id: updated.id,
            title: updated.title,
            error,
            blocker,
        },
    );
}


pub(super) async fn finalize_merged_task(
    state: &AppState,
    task: &OrchTask,
    mut merge_res: MergeWorktreeResult,
    worktree: &FsPath,
    emit_merge_completed: bool,
    preserve_updated_at: bool,
) -> (OrchTask, MergeWorktreeResult) {
    let recorded_worktree = worktree
        .is_dir()
        .then(|| worktree.to_string_lossy().to_string());
    state.orchestrator.clear_queued_merge_state(&task.id).await;
    stop_thread_processes(state, &task.id).await;
    let _ = state.acp_manager.evict_chat_sessions(&task.id).await;
    state.vault.drops().shred_task_drops(&task.id);
    state.vault_cards.dismiss_for_task(state, &task.id);
    let now = store::now_rfc3339();
    let push_error = merge_res
        .push_error
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let acknowledged_at = if push_error.is_some() {
        None
    } else {
        Some(now.clone())
    };
    if let Err(e) = store::reset_files_changed(&state.db, &task.id) {
        eprintln!("[orchestrator] failed to reset file changes of {}: {e}", task.id);
    }
    let updated_base = (!merge_res.base_branch.trim().is_empty()
        && task.base_branch.as_deref().map(str::trim) != Some(merge_res.base_branch.trim()))
        .then(|| Some(merge_res.base_branch.clone()));
    let updated = store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            current_activity: Some(None),
            error: Some(None),
            base_branch: updated_base,
            worktree_path: Some(recorded_worktree.clone()),
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            merge_in_progress: Some(false),
            merge_blocker: Some(None),
            conflict_resolution: Some(None),
            merged_at: Some(Some(now)),
            acknowledged_at: Some(acknowledged_at.clone()),
            merge_push_error: Some(push_error.clone()),
            preserve_updated_at,
            ..Default::default()
        },
    )
    .ok()
    .flatten()
    .unwrap_or_else(|| {
        let mut t = task.clone();
        t.status = OrchTaskStatus::Completed;
        t.current_activity = None;
        t.error = None;
        t.worktree_path = recorded_worktree;
        t.merge_queued = false;
        t.merge_queued_strategy = None;
        t.merge_in_progress = false;
        t.merge_blocker = None;
        t.conflict_resolution = None;
        t.merged_at = Some(store::now_rfc3339());
        t.acknowledged_at = acknowledged_at;
        t.merge_push_error = push_error;
        t
    });
    // why: Not before the row is written, or a message sent now starts a turn that is then killed.
    // Not later either: removing the worktree takes this claim itself.
    state.orchestrator.release_active_merge(&task.id).await;
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });
    let pushed_to_origin = merge_res.pushed_to_origin;
    let merged_base_branch = merge_res.base_branch.clone();
    if let Some(repo_dir) = resolve_task_primary_repo_dir(state, task) {
        let st = state.clone();
        let base_branch = merged_base_branch.clone();
        let exclude = Some(updated.id.clone());
        tokio::spawn(async move {
            super::base_sync::on_base_advanced(st, repo_dir, base_branch, exclude).await;
        });
    }
    let merged_source_branch = if !merge_res.source_branch.trim().is_empty() {
        Some(merge_res.source_branch.clone())
    } else {
        task.branch.clone()
    };
    spawn_background_repo_reindex(state, updated.project_id.as_deref());
    if pushed_to_origin {
        if let Some(repo_dir) = resolve_task_primary_repo_dir(state, task) {
            let st = state.clone();
            let project_id = task.project_id.clone();
            let base_branch = merged_base_branch.clone();
            let source_branch = merged_source_branch;
            tokio::spawn(async move {
                if let Some(pid) = project_id {
                    if let Some(origin_url) = git_diff::get_origin_url(&repo_dir).await {
                        st.workers
                            .notify_workers_repo_sync(&st, &pid, &origin_url, &base_branch)
                            .await;
                    }
                    st.server.repo_updated(&pid, &base_branch).await;
                }
                if let Some(branch) = source_branch.filter(|b| git_diff::is_thread_branch(b)) {
                    if let Err(err) =
                        git_diff::delete_remote_branch(&repo_dir, "origin", &branch).await
                    {
                        eprintln!(
                            "[orchestrator] failed to delete remote thread branch {branch} on origin: {err}"
                        );
                    }
                }
            });
        }
    }
    if let Some(repo_dir) = resolve_task_primary_repo_dir(state, task) {
        let repo_key = canonical_repo_lock_key(&repo_dir);
        let new_base_sha = match merge_res.merge_commit.clone() {
            Some(sha) if !sha.trim().is_empty() => Some(sha),
            _ => git_diff::resolve_commit(&repo_dir, &merged_base_branch)
                .await
                .ok(),
        };
        if let Some(new_sha) = new_base_sha {
            base_health::on_base_advanced(state, &repo_key, &merged_base_branch, &new_sha).await;
        }
    }
    #[cfg(feature = "desktop")]
    crate::auto_fix::on_task_merged(state, &updated, &merged_base_branch).await;
    blockers::settle(state, &updated.id);

    let kept = remove_merged_worktrees(state, &updated, worktree).await;
    if let Some(reason) = &kept {
        eprintln!("[orchestrator] worktree of merged {} kept: {reason}", updated.id);
    }
    merge_res.cleaned_worktree = kept.is_none();
    merge_res.worktree_kept = kept;
    let updated = store::get_task(&state.db, &updated.id)
        .ok()
        .flatten()
        .unwrap_or(updated);
    if emit_merge_completed {
        state.orchestrator.publish_event(
            state,
            OrchEvent::TaskMergeCompleted {
                task_id: updated.id.clone(),
                title: updated.title.clone(),
                merge: merge_res.clone(),
            },
        );
    }
    (updated, merge_res)
}

async fn remove_merged_worktrees(
    state: &AppState,
    task: &OrchTask,
    worktree: &FsPath,
) -> Option<String> {
    let here = match resolve_task_primary_repo_dir(state, task) {
        Some(repo) => worktree_gc::remove_after_merge(state, task, &repo, worktree).await,
        None => Err("primary repository not found".to_string()),
    };
    let on_worker = match (&task.node_id, &task.project_id, &task.branch) {
        (Some(node_id), Some(project_id), Some(branch)) => state
            .workers
            .cleanup_merged_remote_worktree(node_id, project_id, branch)
            .await
            .map_err(|e| format!("on the worker, {e}")),
        _ => Ok(()),
    };
    here.err().or(on_worker.err())
}


/// Reconcile any merges interrupted by a backend restart/crash or pre-fix HTTP-disconnect
/// zombie worktrees whose branch already landed on `base_branch`.
pub async fn reconcile_interrupted_merges(state: AppState) -> usize {
    let Ok(tasks) = store::list_tasks_here(&state.db) else {
        return 0;
    };
    let mut reconciled = 0usize;

    for task in tasks {
        if state.orchestrator.is_task_active(&task.id).await
            || state.orchestrator.is_merge_active(&task.id).await
        {
            continue;
        }

        let is_in_progress = task.merge_in_progress;
        let is_zombie_candidate = !is_in_progress
            && matches!(
                task.status,
                OrchTaskStatus::Completed | OrchTaskStatus::ReadyToShip
            )
            && task.merged_at.is_none()
            && task
                .worktree_path
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
            && task
                .branch
                .as_deref()
                .map(str::trim)
                .is_some_and(git_diff::is_thread_branch);

        if !is_in_progress && !is_zombie_candidate {
            continue;
        }

        let Some(repo_dir) = resolve_task_primary_repo_dir(&state, &task) else {
            if is_in_progress {
                let _ = store::update_task(
                    &state.db,
                    &task.id,
                    UpdateOrchTaskParams {
                        merge_in_progress: Some(false),
                        current_activity: Some(None),
                        preserve_updated_at: task.status == OrchTaskStatus::Completed,
                        ..Default::default()
                    },
                );
            }
            continue;
        };

        let wt_path_opt = task
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let wt_branch_opt = task
            .branch
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let base_branch = resolve_task_merge_base(&state, &task, &repo_dir).await;

        // Quick pre-check before taking per-repo lock for pre-fix zombie candidates.
        if is_zombie_candidate {
            let (Some(wt_path), Some(wt_branch)) = (wt_path_opt.as_ref(), wt_branch_opt.as_deref())
            else {
                continue;
            };
            if git_diff::detect_already_merged_zombie_worktree(
                &repo_dir,
                wt_path,
                wt_branch,
                Some(base_branch.as_str()),
                false,
            )
            .await
            .is_none()
            {
                continue;
            }
        }

        let repo_key = canonical_repo_lock_key(&repo_dir);
        let repo_lock = state.orchestrator.repo_merge_lock_for(&repo_key).await;
        let merge_guard = repo_lock.lock_owned().await;

        if !state.orchestrator.try_claim_active_merge(&task.id).await {
            drop(merge_guard);
            continue;
        }

        // Re-read task under lock in case it changed concurrently.
        let Some(fresh) = store::get_task(&state.db, &task.id).ok().flatten() else {
            state.orchestrator.release_active_merge(&task.id).await;
            drop(merge_guard);
            continue;
        };
        if state.orchestrator.is_task_active(&fresh.id).await || fresh.merged_at.is_some() {
            if fresh.merge_in_progress {
                let _ = store::update_task(
                    &state.db,
                    &fresh.id,
                    UpdateOrchTaskParams {
                        merge_in_progress: Some(false),
                        preserve_updated_at: fresh.merged_at.is_some()
                            || fresh.status == OrchTaskStatus::Completed,
                        ..Default::default()
                    },
                );
            }
            state.orchestrator.release_active_merge(&fresh.id).await;
            drop(merge_guard);
            continue;
        }

        let fresh_wt = fresh
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let fresh_branch = fresh
            .branch
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let fresh_base = resolve_task_merge_base(&state, &fresh, &repo_dir).await;

        let landed_info = match (fresh_wt.as_ref(), fresh_branch.as_deref()) {
            (Some(wt_path), Some(wt_branch)) => {
                git_diff::detect_already_merged_zombie_worktree(
                    &repo_dir,
                    wt_path,
                    wt_branch,
                    Some(fresh_base.as_str()),
                    fresh.merge_in_progress,
                )
                .await
            }
            _ => None,
        };

        if let Some(info) = landed_info {
            let cleaned = if let Some(wt_path) = &fresh_wt {
                git_diff::is_half_deleted_worktree(wt_path).await
                    && git_diff::remove_git_worktree(
                    &info.repo_root,
                    &state.db.worktrees_dir,
                    wt_path,
                    Some(&info.source_branch),
                )
                .await
                .is_ok()
            } else {
                true
            };
            let mut synced_from_origin = false;
            let mut pushed_to_origin = false;
            let mut remote_name = None;
            let mut push_error = None;
            if fresh.merge_in_progress
                && resolve_task_auto_push_on_merge(&state, &fresh)
                && git_diff::has_git_remote(&info.repo_root, "origin").await
            {
                remote_name = Some("origin".to_string());
                match git_diff::push_base_branch_to_origin(
                    &info.repo_root,
                    Some(&info.base_branch),
                )
                .await
                {
                    Ok(push_res) => {
                        synced_from_origin = push_res.synced_from_origin;
                        pushed_to_origin = push_res.pushed_to_origin;
                    }
                    Err(err) => {
                        push_error = Some(format!(
                            "Merged locally into '{}', but pushing to origin/{} failed: {err}",
                            info.base_branch, info.base_branch
                        ));
                    }
                }
            }
            let res = MergeWorktreeResult {
                merged: true,
                noop: false,
                base_branch: info.base_branch,
                source_branch: info.source_branch,
                merge_commit: Some(info.merge_commit),
                auto_committed: false,
                cleaned_worktree: cleaned,
                worktree_kept: None,
                strategy_used: None,
                stashed_primary: false,
                stash_restored: false,
                stash_ref: None,
                wip_commit: None,
                warning: None,
                synced_from_origin,
                pushed_to_origin,
                remote_name,
                push_error,
            };
            drop(merge_guard);
            let preserve_updated_at =
                !fresh.merge_in_progress && fresh.status == OrchTaskStatus::Completed;
            let worktree = fresh_wt.unwrap_or_default();
            finalize_merged_task(&state, &fresh, res, &worktree, false, preserve_updated_at).await;
            reconciled += 1;
        } else if fresh.merge_in_progress {
            // If `merge_in_progress` was set and the worktree directory was already removed
            // (e.g. noop merge finished deleting the worktree right before shutdown), close cleanly.
            let wt_already_gone = fresh_wt.as_ref().is_none_or(|p| !p.is_dir());
            if wt_already_gone {
                if let Some(ref wt_path) = fresh_wt {
                    let _ = git_diff::remove_git_worktree(
                        &repo_dir,
                        &state.db.worktrees_dir,
                        wt_path,
                        fresh_branch.as_deref(),
                    )
                    .await;
                }
                let res = MergeWorktreeResult {
                    merged: true,
                    noop: true,
                    base_branch: fresh_base,
                    source_branch: fresh_branch.unwrap_or_default(),
                    merge_commit: None,
                    auto_committed: false,
                    cleaned_worktree: true,
                    worktree_kept: None,
                    strategy_used: None,
                    stashed_primary: false,
                    stash_restored: false,
                    stash_ref: None,
                    wip_commit: None,
                    warning: None,
                    synced_from_origin: false,
                    pushed_to_origin: false,
                    remote_name: None,
                    push_error: None,
                };
                drop(merge_guard);
                finalize_merged_task(&state, &fresh, res, FsPath::new(""), false, false).await;
                reconciled += 1;
            } else {
                // Backend stopped before git merge landed — reset flag so the user can safely retry.
                let updated = store::update_task(
                    &state.db,
                    &fresh.id,
                    UpdateOrchTaskParams {
                        merge_in_progress: Some(false),
                        current_activity: Some(None),
                        preserve_updated_at: fresh.status == OrchTaskStatus::Completed,
                        ..Default::default()
                    },
                )
                .ok()
                .flatten();
                state.orchestrator.release_active_merge(&fresh.id).await;
                drop(merge_guard);
                if let Some(t) = updated {
                    state
                        .orchestrator
                        .publish_event(&state, OrchEvent::TaskUpdated { task: t });
                }
                reconciled += 1;
            }
        } else {
            state.orchestrator.release_active_merge(&fresh.id).await;
            drop(merge_guard);
        }
    }

    reconciled
}


enum Attempt {
    Done(Option<Box<MergeRetry>>),
    NeedsNewTests,
}

enum MergeRetry {
    Conflict(ConflictRetry),
    FixTests { task: OrchTask, attempt: u32, blocker: MergeBlockerInfo },
}

async fn run_queued_merge_inner(state: &AppState, task_id: &str) -> Option<MergeRetry> {
    for _ in 0..merge_gate::MAX_GATE_ROUNDS {
        let gate = merge_gate::clear_to_merge(state, task_id).await;
        let task = store::get_task(&state.db, task_id).ok().flatten()?;
        match gate {
            Gate::Clear => {}
            Gate::Stopped => return None,
            Gate::Refused(message) => {
                clear_queued_merge_and_emit_blocked(state, &task, message, None).await;
                return None;
            }
            Gate::Conflict(blocker) => {
                let message = blocker.summary.clone();
                return retry_or_block(state, task, message, blocker).await;
            }
            Gate::Held(blocker) => {
                let tried = task.merge_check.as_ref().map_or(0, |c| c.fix_attempts);
                if blocker.code == MergeBlockerCode::ChecksFailed
                    && (1..merge_gate::MAX_FIX_ATTEMPTS).contains(&tried)
                {
                    return Some(MergeRetry::FixTests { task, attempt: tried + 1, blocker });
                }
                let message = blocker.summary.clone();
                clear_queued_merge_and_emit_blocked(state, &task, message, Some(blocker)).await;
                return None;
            }
        }
        match merge_queued_task(state, task_id).await {
            Attempt::Done(retry) => return retry.map(|retry| *retry),
            Attempt::NeedsNewTests => {}
        }
    }
    let task = store::get_task(&state.db, task_id).ok().flatten()?;
    let base = resolve_task_base_branch_hint(state, &task).unwrap_or_else(|| "main".to_string());
    let blocker = merge_gate::moving_base_blocker(state, &task, &base);
    clear_queued_merge_and_emit_blocked(state, &task, blocker.summary.clone(), Some(blocker)).await;
    None
}


async fn retry_or_block(
    state: &AppState,
    task: OrchTask,
    message: String,
    blocker: MergeBlockerInfo,
) -> Option<MergeRetry> {
    let retry = task.conflict_resolution.clone().filter(|r| {
        r.mode == AfterResolve::Merge
            && r.attempts < MAX_RESOLUTION_ATTEMPTS
            && blocker.code == MergeBlockerCode::MergeConflict
            && !blocker.files.is_empty()
    });
    if let Some(resolution) = retry {
        return Some(MergeRetry::Conflict(ConflictRetry {
            task,
            resolution,
            message,
            blocker,
        }));
    }
    clear_queued_merge_and_emit_blocked(state, &task, message, Some(blocker)).await;
    None
}


async fn merge_queued_task(state: &AppState, task_id: &str) -> Attempt {
    let Some(initial_task) = store::get_task(&state.db, task_id).ok().flatten() else {
        state.orchestrator.clear_queued_merge_state(task_id).await;
        return Attempt::Done(None);
    };
    if !initial_task.merge_queued {
        state.orchestrator.clear_queued_merge_state(task_id).await;
        return Attempt::Done(None);
    }
    let Some(repo_dir) = resolve_task_primary_repo_dir(state, &initial_task) else {
        clear_queued_merge_and_emit_blocked(
            state,
            &initial_task,
            "Cannot locate primary repository directory for this task".to_string(),
            None,
        )
        .await;
        return Attempt::Done(None);
    };

    let repo_key = canonical_repo_lock_key(&repo_dir);
    let repo_lock = state.orchestrator.repo_merge_lock_for(&repo_key).await;
    let merge_guard = repo_lock.lock_owned().await;

    // Re-read task after acquiring per-repo lock in case it was cancelled, resumed, or paused.
    let Some(task) = store::get_task(&state.db, task_id).ok().flatten() else {
        drop(merge_guard);
        state.orchestrator.clear_queued_merge_state(task_id).await;
        return Attempt::Done(None);
    };
    if !task.merge_queued {
        drop(merge_guard);
        state.orchestrator.clear_queued_merge_state(task_id).await;
        return Attempt::Done(None);
    }
    if state.orchestrator.is_task_active(&task.id).await {
        // Task became active again while waiting for lock; turn completion will re-trigger if still queued.
        drop(merge_guard);
        return Attempt::Done(None);
    }
    let has_pending_decision =
        store::count_pending_decisions_for_task(&state.db, &task.id).unwrap_or(0) > 0;
    let has_pending_gate = has_remaining_pending_gates(state, &task.id).await;
    if !matches!(
        task.status,
        OrchTaskStatus::Completed
            | OrchTaskStatus::Testing
            | OrchTaskStatus::ReadyToShip
            | OrchTaskStatus::Shipping
            | OrchTaskStatus::Paused
            | OrchTaskStatus::Queued
    ) || has_pending_decision
        || has_pending_gate
    {
        drop(merge_guard);
        let _ = cancel_queued_merge_impl(state, &task.id).await;
        return Attempt::Done(None);
    }

    let Some(wt_branch) = task
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        drop(merge_guard);
        clear_queued_merge_and_emit_blocked(
            state,
            &task,
            "Task does not have a worktree branch to merge".to_string(),
            None,
        )
        .await;
        return Attempt::Done(None);
    };
    let wt_path_str = match task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    {
        Some(path) => path,
        None if task.node_id.as_deref().is_some_and(|n| !n.trim().is_empty()) => String::new(),
        None if git_diff::local_branch_exists(&repo_dir, &wt_branch).await => String::new(),
        None => {
            drop(merge_guard);
            let _ = cancel_queued_merge_impl(state, &task.id).await;
            return Attempt::Done(None);
        }
    };

    if !state.orchestrator.try_claim_active_merge(&task.id).await {
        drop(merge_guard);
        return Attempt::Done(None);
    }
    // A turn may have registered, or the queue been cancelled, before the claim was taken.
    let turn_started = state.orchestrator.is_task_active(&task.id).await;
    let claimed = store::get_task(&state.db, &task.id)
        .ok()
        .flatten()
        .filter(|t| t.merge_queued && !turn_started);
    let Some(task) = claimed else {
        state.orchestrator.release_active_merge(&task.id).await;
        drop(merge_guard);
        return Attempt::Done(None);
    };

    // Persist merge intent before touching git so startup reconciliation can finish cleanup
    // if the backend restarts or is killed mid-merge.
    let task = store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Shipping),
            merge_in_progress: Some(true),
            merge_blocker: Some(None),
            ..Default::default()
        },
    )
    .ok()
    .flatten()
    .unwrap_or(task);
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: task.clone() });

    let base_branch = resolve_task_merge_base(state, &task, &repo_dir).await;
    let git_strategy = parse_queued_merge_strategy(task.merge_queued_strategy.as_deref());
    let auto_push_to_origin = resolve_task_auto_push_on_merge(state, &task);
    media_snapshot::refresh(&state.db, &task.id);
    let merge_wt_path = match prepare_merge_worktree(state, &task, &repo_dir, &wt_path_str, &wt_branch).await {
        Ok(p) => p,
        Err(msg) => {
            clear_queued_merge_and_emit_blocked(state, &task, msg, None).await;
            state.orchestrator.release_active_merge(&task.id).await;
            drop(merge_guard);
            return Attempt::Done(None);
        }
    };
    if !merge_gate::still_clear(state, &task).await {
        state.orchestrator.release_active_merge(&task.id).await;
        drop(merge_guard);
        let waiting = UpdateOrchTaskParams {
            merge_in_progress: Some(false),
            ..Default::default()
        };
        if let Ok(Some(task)) = store::update_task(&state.db, &task.id, waiting) {
            state
                .orchestrator
                .publish_event(state, OrchEvent::TaskUpdated { task });
        }
        return Attempt::NeedsNewTests;
    }
    let tested = merge_gate::tested_merge(state, &task).await;
    let wip_commit_message = state
        .orchestrator
        .take_queued_merge_wip_message(&task.id)
        .await;
    let merge_res = git_diff::merge_worktree_to_base_with_options(
        &repo_dir,
        &state.db.worktrees_dir,
        &merge_wt_path,
        &wt_branch,
        Some(base_branch.as_str()),
        &task.title,
        MergeWorktreeOptions {
            strategy: git_strategy,
            wip_commit_message,
            auto_push_to_origin,
            tested,
        },
    )
    .await;

    match merge_res {
        Ok(res) => {
            drop(merge_guard);
            finalize_merged_task(state, &task, res, &merge_wt_path, true, false).await;
        }
        Err(MergeWorktreeError::Conflict { message, blocker }) => {
            state.orchestrator.release_active_merge(&task.id).await;
            drop(merge_guard);
            let retry = retry_or_block(state, task, message, blocker).await;
            return Attempt::Done(retry.map(Box::new));
        }
        Err(MergeWorktreeError::BadRequest(msg) | MergeWorktreeError::Internal(msg)) => {
            clear_queued_merge_and_emit_blocked(state, &task, msg, None).await;
            state.orchestrator.release_active_merge(&task.id).await;
            drop(merge_guard);
        }
    }
    Attempt::Done(None)
}


/// The first resolution, and one more if the base branch moved in the meantime.
const MAX_RESOLUTION_ATTEMPTS: u32 = 2;


pub(super) struct ConflictRetry {
    task: OrchTask,
    resolution: ConflictResolution,
    message: String,
    blocker: MergeBlockerInfo,
}


pub(super) struct ResolutionRequest {
    pub(super) after: AfterResolve,
    pub(super) attempts: u32,
    pub(super) original_summary: String,
    /// Used when the conflicts cannot be worked out again.
    pub(super) known_files: Vec<String>,
}


fn build_resolution_prompt(
    branch: &str,
    base_branch: &str,
    base_ref: &str,
    files: &[String],
    after: AfterResolve,
) -> String {
    let files_clause = if files.is_empty() {
        String::new()
    } else {
        format!(
            "\n\nConflicting files:\n{}",
            files
                .iter()
                .map(|f| format!("- `{f}`"))
                .collect::<Vec<_>>()
                .join("\n")
        )
    };
    let next = match after {
        AfterResolve::Merge => format!("Roger then merges this branch into `{base_branch}` automatically, without another review"),
        AfterResolve::Review => "The user then reviews the result".to_string(),
    };
    format!(
        "This worktree branch (`{branch}`) conflicts with `{base_branch}`. Resolve the conflicts so it can merge.{files_clause}\n\n\
        1. Commit any uncommitted changes in this worktree first so nothing is lost.\n\
        2. Run `git rebase {base_ref}` (or `git merge {base_ref}` if a rebase is unsuitable) and resolve every conflict, keeping the intent of both sides.\n\
        3. Look for breakage git cannot see: names, IDs, files or numbered documents and migrations that `{base_branch}` renamed, moved or also added, and that this branch still uses the old way.\n\
        4. Run the relevant build, lint and test checks.\n\
        5. Leave no rebase or merge in progress, no conflict markers and nothing uncommitted. Do not merge into `{base_branch}` or push it yourself.\n\n\
        If both sides changed the same behaviour and it is not clear which should win, or checks fail and you cannot fix them, call `task_request_decision` instead of guessing.\n\
        Only when the checks pass, call `task_complete` with one or two sentences on how the conflicts were settled. {next}."
    )
}


pub(super) async fn start_conflict_resolution(
    state: AppState,
    task: OrchTask,
    request: ResolutionRequest,
) -> Result<OrchTask, String> {
    let repo_dir = resolve_task_primary_repo_dir(&state, &task)
        .ok_or("Cannot locate primary repository directory for this task")?;
    let branch = task
        .branch
        .clone()
        .ok_or("Task does not have a worktree branch to merge")?;
    let base_branch = resolve_task_merge_base(&state, &task, &repo_dir).await;
    let syncs = resolve_task_auto_push_on_merge(&state, &task);
    let base_ref = git_diff::resolve_merge_base_ref(&repo_dir, &base_branch, syncs, true).await;
    let files = match git_diff::find_merge_conflicts(&repo_dir, &base_ref, &branch).await {
        Ok(files) if !files.is_empty() => files,
        Ok(_) => request.known_files,
        Err(e) => {
            eprintln!("[orchestrator] {}: {e}", task.id);
            request.known_files
        }
    };
    let prompt = build_resolution_prompt(&branch, &base_branch, &base_ref, &files, request.after);
    let resolution = ConflictResolution {
        mode: request.after,
        base_branch,
        files,
        attempts: request.attempts,
        handed_over: false,
        original_summary: request.original_summary,
    };
    spawn_resolution_turn(state, task.id, prompt, resolution).await
}


/// Boxed because a turn can end in a queued merge, whose retry starts a turn again.
pub(super) fn retry_conflict_resolution(
    state: &AppState,
    retry: ConflictRetry,
) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
    Box::pin(async move {
        let request = ResolutionRequest {
            after: retry.resolution.mode,
            attempts: retry.resolution.attempts + 1,
            original_summary: retry.resolution.original_summary.clone(),
            known_files: retry.blocker.files.iter().map(|f| f.path.clone()).collect(),
        };
        if let Err(e) = start_conflict_resolution(state.clone(), retry.task.clone(), request).await
        {
            eprintln!(
                "[orchestrator] could not resolve new conflicts of {}: {e}",
                retry.task.id
            );
            clear_queued_merge_and_emit_blocked(
                state,
                &retry.task,
                retry.message,
                Some(retry.blocker),
            )
            .await;
        }
    })
}


fn retry_test_fix(
    state: &AppState,
    task: OrchTask,
    attempt: u32,
    blocker: MergeBlockerInfo,
) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
    Box::pin(async move {
        if let Err(e) = merge_gate::start_fix(state, &task, attempt).await {
            eprintln!("[orchestrator] could not fix the tests of {}: {e}", task.id);
            let message = blocker.summary.clone();
            clear_queued_merge_and_emit_blocked(state, &task, message, Some(blocker)).await;
        }
    })
}


pub(crate) async fn resolve_task_merge_base(
    state: &AppState,
    task: &OrchTask,
    repo_dir: &FsPath,
) -> String {
    let recorded = task
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(base) = recorded {
        if git_diff::local_branch_exists(repo_dir, base).await {
            return base.to_string();
        }
    }
    let proj_default = resolve_task_default_branch_hint(state, task);
    if let Some(base) = proj_default.as_deref() {
        if git_diff::local_branch_exists(repo_dir, base).await {
            return base.to_string();
        }
    }
    if let Some(base) = git_diff::default_base_branch(repo_dir).await {
        return base;
    }
    recorded
        .map(str::to_string)
        .or(proj_default)
        .or(git_diff::current_git_branch(repo_dir).await)
        .unwrap_or_else(|| "main".to_string())
}


pub(super) struct MergeCheckOutcome {
    pub(super) blocker: Option<MergeBlockerInfo>,
    pub(super) base_branch: String,
}


/// `None` when the check does not apply to the thread as it stands.
pub(super) async fn find_current_merge_blocker(
    state: &AppState,
    task: &OrchTask,
    recheck: bool,
) -> Result<Option<MergeCheckOutcome>, String> {
    let waits_for_user = matches!(
        task.status,
        OrchTaskStatus::Testing | OrchTaskStatus::ReadyToShip | OrchTaskStatus::Completed
    );
    if !waits_for_user
        || task.merge_queued
        || task.merge_in_progress
        || task.conflict_resolution.is_some()
        || state.orchestrator.is_task_busy(&task.id).await
        || state.orchestrator.is_merge_active(&task.id).await
    {
        return Ok(None);
    }
    let incomplete = match task.merge_blocker.as_ref().map(|b| &b.code) {
        None | Some(MergeBlockerCode::MergeConflict) => None,
        Some(MergeBlockerCode::ResolutionIncomplete) if recheck => task.merge_blocker.clone(),
        Some(_) => return Ok(None),
    };
    let Some(branch) = task.branch.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let Some(repo_dir) = resolve_task_primary_repo_dir(state, task) else {
        return Ok(None);
    };
    let worktree = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(FsPath::new)
        .filter(|p| p.is_dir());
    if worktree.is_none() && !git_diff::local_branch_exists(&repo_dir, branch).await {
        return Ok(None);
    }
    let base_branch = resolve_task_merge_base(state, task, &repo_dir).await;
    if branch == base_branch {
        return Ok(None);
    }
    if let (Some(worktree), Some(previous)) = (worktree, incomplete) {
        let files: Vec<String> = previous.files.iter().map(|f| f.path.clone()).collect();
        if let Some(reason) = git_diff::find_resolution_problem(worktree, &files).await? {
            return Ok(Some(MergeCheckOutcome {
                blocker: Some(git_diff::resolution_incomplete_blocker(
                    &base_branch,
                    branch,
                    &files,
                    reason,
                )),
                base_branch,
            }));
        }
    }
    let syncs = resolve_task_auto_push_on_merge(state, task);
    let base_ref =
        git_diff::resolve_merge_base_ref(&repo_dir, &base_branch, syncs, recheck).await;
    let conflicts = git_diff::find_merge_conflicts(&repo_dir, &base_ref, branch).await?;
    Ok(Some(MergeCheckOutcome {
        blocker: (!conflicts.is_empty()).then(|| {
            git_diff::merge_conflict_blocker(&base_branch, branch, None, &conflicts)
        }),
        base_branch,
    }))
}


pub(super) async fn run_one_queued_merge(state: AppState, task_id: String) {
    let retry = {
        let _run = state.orchestrator.begin_merge_run(&task_id).await;
        run_queued_merge_inner(&state, &task_id).await
    };
    state
        .orchestrator
        .release_queued_merge_runner(&task_id)
        .await;
    match retry {
        Some(MergeRetry::Conflict(retry)) => retry_conflict_resolution(&state, retry).await,
        Some(MergeRetry::FixTests {
            task,
            attempt,
            blocker,
        }) => {
            retry_test_fix(&state, task, attempt, blocker).await;
        }
        None => {}
    }
}

pub(crate) async fn maybe_run_queued_merge(state: AppState, task_id: String) {
    merge_queue::wake_repo_scheduler(state, task_id).await;
}


pub(super) const UNCOMMITTED_CHECK_FILES_MESSAGE: &str = "The thread's final checks left uncommitted files, so nothing was merged. Click Merge again to include them.";


pub(super) async fn prepare_merge_worktree(
    state: &AppState,
    task: &OrchTask,
    repo_dir: &FsPath,
    wt_path_str: &str,
    wt_branch: &str,
) -> Result<PathBuf, String> {
    if task.node_id.as_deref().is_some_and(|n| !n.trim().is_empty()) {
        let pid = task
            .project_id
            .as_deref()
            .ok_or_else(|| "Remote task has no project".to_string())?;
        let project = state
            .db
            .get_project(pid)?
            .ok_or_else(|| format!("Project '{pid}' not found"))?;
        let tmp_wt = state
            .db
            .worktrees_dir
            .join(format!("remote-merge-{}", task.id));
        super::nodes::cleanup_remote_merge_worktree(repo_dir, &state.db.worktrees_dir, &tmp_wt)
            .await;
        state
            .workers
            .export_remote_branch_to_hub(state, task, &project)
            .await?;
        if !wt_path_str.is_empty() && FsPath::new(wt_path_str).is_dir() {
            return Ok(PathBuf::from(wt_path_str));
        }
        return Ok(PathBuf::new());
    }
    if !wt_path_str.is_empty() && FsPath::new(wt_path_str).is_dir() {
        return Ok(PathBuf::from(wt_path_str));
    }
    if git_diff::local_branch_exists(repo_dir, wt_branch).await {
        if let Some(existing) = git_diff::find_worktree_for_branch(repo_dir, wt_branch).await {
            let same_as_primary = match (
                std::fs::canonicalize(&existing),
                std::fs::canonicalize(repo_dir),
            ) {
                (Ok(a), Ok(b)) => a == b,
                _ => existing == repo_dir,
            };
            if same_as_primary {
                return Ok(PathBuf::new());
            }
            return Ok(existing);
        }
        let repo_name = task
            .project_id
            .as_deref()
            .and_then(|pid| state.db.get_project(pid).ok().flatten())
            .map(|p| resolve_task_repo_name(&p, task.repo_id.as_deref()).to_string())
            .unwrap_or_else(|| {
                repo_dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("repo")
                    .to_string()
            });
        let created = git_diff::attach_existing_branch_worktree(
            repo_dir,
            &state.db.worktrees_dir,
            &repo_name,
            wt_branch,
            Some(&task.title),
        )
        .await?;
        let created_str = created.path.to_string_lossy().to_string();
        if let Ok(Some(updated)) = store::update_task(
            &state.db,
            &task.id,
            UpdateOrchTaskParams {
                worktree_path: Some(Some(created_str)),
                preserve_updated_at: true,
                ..Default::default()
            },
        ) {
            state
                .orchestrator
                .publish_event(state, OrchEvent::TaskUpdated { task: updated });
        }
        return Ok(created.path);
    }
    Ok(PathBuf::from(wt_path_str))
}

