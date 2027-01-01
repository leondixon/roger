use super::merging::{resolve_task_merge_base, resolve_task_primary_repo_dir};
use super::store;
use super::types::{BaseSyncStatus, OrchEvent, OrchTask, OrchTaskStatus};
use crate::state::AppState;
use crate::workspace::git_diff::{self, WorktreeBaseSyncOutcome};
use std::path::{Path, PathBuf};

struct LocalSyncTarget {
    repo_dir: PathBuf,
    worktree_dir: PathBuf,
    branch: String,
    base_branch: String,
}

pub fn project_auto_merge_base(state: &AppState, task: &OrchTask) -> bool {
    task.project_id
        .as_deref()
        .and_then(|pid| state.db.get_project(pid).ok().flatten())
        .map(|p| p.auto_merge_base)
        .unwrap_or(true)
}

pub fn build_conflict_prompt(base_branch: &str, files: &[String]) -> String {
    let files_clause = format_conflict_files(files);
    format!(
        "## Updated `{base_branch}` needs merging\n\
         `{base_branch}` has advanced with changes that conflict with this branch.{files_clause}\n\n\
         1. Commit or preserve any uncommitted work in this worktree first so nothing is lost.\n\
         2. Run `git merge {base_branch}` and resolve every conflict, keeping the intent of both sides.\n\
         3. Run the relevant build, lint, and test checks.\n\
         4. Continue your work. Do not push or merge into `{base_branch}` yourself."
    )
}

pub fn build_dirty_sync_prompt(base_branch: &str, files: &[String]) -> String {
    let files_clause = format_conflict_files(files);
    format!(
        "## Updated `{base_branch}` needs merging\n\
         `{base_branch}` has advanced, and uncommitted changes in this worktree prevented an automatic merge.{files_clause}\n\n\
         1. Commit or preserve your uncommitted WIP in this worktree first so nothing is lost.\n\
         2. Run `git merge {base_branch}` and resolve any conflicts, keeping the intent of both sides.\n\
         3. Run the relevant build, lint, and test checks.\n\
         4. Continue your work. Do not push or merge into `{base_branch}` yourself."
    )
}

fn format_conflict_files(files: &[String]) -> String {
    if files.is_empty() {
        return String::new();
    }
    let list = files
        .iter()
        .map(|f| format!("- `{f}`"))
        .collect::<Vec<_>>()
        .join("\n");
    format!("\n\nConflicting files:\n{list}")
}

fn same_repo_dir(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => a == b,
    }
}

fn emit_base_synced(
    state: &AppState,
    task_id: &str,
    base_branch: &str,
    base_sha: String,
    status: BaseSyncStatus,
    conflict_files: Vec<String>,
) {
    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskBaseSynced {
            task_id: task_id.to_string(),
            base_branch: base_branch.to_string(),
            base_sha,
            status,
            conflict_files,
        },
    );
}

async fn resolve_local_sync_target(state: &AppState, task: &OrchTask) -> Option<LocalSyncTarget> {
    if task
        .node_id
        .as_deref()
        .is_some_and(|n| !n.trim().is_empty())
    {
        return None;
    }
    let wt = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let worktree_dir = PathBuf::from(wt);
    if !worktree_dir.is_dir() {
        return None;
    }
    let branch = task
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && git_diff::is_thread_branch(s))?
        .to_string();
    let repo_dir = resolve_task_primary_repo_dir(state, task)?;
    let base_branch = resolve_task_merge_base(state, task, &repo_dir).await;
    if base_branch.trim().is_empty() || git_diff::is_thread_branch(&base_branch) {
        return None;
    }
    Some(LocalSyncTarget {
        repo_dir,
        worktree_dir,
        branch,
        base_branch,
    })
}

pub async fn on_base_advanced(
    state: AppState,
    repo_dir: PathBuf,
    base_branch: String,
    exclude_task_id: Option<String>,
) {
    let base_branch = base_branch.trim().to_string();
    if base_branch.is_empty() || git_diff::is_thread_branch(&base_branch) {
        return;
    }
    let Ok(tasks) = store::list_tasks(&state.db, None, None, None) else {
        return;
    };
    for task in tasks {
        if exclude_task_id.as_deref() == Some(task.id.as_str()) {
            continue;
        }
        if !project_auto_merge_base(&state, &task) {
            continue;
        }
        if !matches!(
            task.status,
            OrchTaskStatus::Queued
                | OrchTaskStatus::Paused
                | OrchTaskStatus::NeedsDecision
                | OrchTaskStatus::NeedsApproval
        ) {
            continue;
        }
        if task.is_blocked()
            || !task.blocked_by.is_empty()
            || task.conflict_resolution.is_some()
            || state.orchestrator.is_task_active(&task.id).await
            || state.orchestrator.is_merge_active(&task.id).await
        {
            continue;
        }
        let Some(target) = resolve_local_sync_target(&state, &task).await else {
            continue;
        };
        if !same_repo_dir(&target.repo_dir, &repo_dir) || target.base_branch != base_branch {
            continue;
        }
        if state.orchestrator.try_claim_base_sync(&task.id).await.is_none() {
            continue;
        }
        let ff_only = matches!(task.work_stage.as_str(), "planning" | "research");
        match git_diff::sync_worktree_with_base(
            &repo_dir,
            &target.worktree_dir,
            &base_branch,
            ff_only,
        )
        .await
        {
            Ok(WorktreeBaseSyncOutcome::FastForwarded { to, .. }) => {
                state.orchestrator.record_base_sync_merged(&task.id).await;
                emit_base_synced(
                    &state,
                    &task.id,
                    &base_branch,
                    to,
                    BaseSyncStatus::FastForwarded,
                    Vec::new(),
                );
            }
            Ok(WorktreeBaseSyncOutcome::Merged { base_sha, .. }) => {
                state.orchestrator.record_base_sync_merged(&task.id).await;
                emit_base_synced(
                    &state,
                    &task.id,
                    &base_branch,
                    base_sha,
                    BaseSyncStatus::Merged,
                    Vec::new(),
                );
            }
            Ok(
                WorktreeBaseSyncOutcome::Conflicted { .. }
                | WorktreeBaseSyncOutcome::SkippedDirty { .. }
                | WorktreeBaseSyncOutcome::SkippedUnfinishedOp { .. }
                | WorktreeBaseSyncOutcome::SkippedDiverged { .. }
                | WorktreeBaseSyncOutcome::UpToDate,
            ) => {}
            Err(err) => {
                eprintln!(
                    "[orchestrator] background base sync failed for {}: {err}",
                    task.id
                );
            }
        }
        state.orchestrator.release_base_sync(&task.id).await;
    }
}

pub async fn sync_before_turn(state: &AppState, task: &OrchTask) -> Option<String> {
    if !project_auto_merge_base(state, task)
        || task.conflict_resolution.is_some()
        || task.is_blocked()
    {
        return None;
    }
    let target = resolve_local_sync_target(state, task).await?;
    if !task.blocked_by.is_empty() {
        if let Ok(base_sha) =
            git_diff::rev_parse_sha(&target.worktree_dir, &target.base_branch).await
        {
            state
                .orchestrator
                .mark_base_sync_prompted(&task.id, &base_sha, false)
                .await;
        }
        return None;
    }
    let ff_only = matches!(task.work_stage.as_str(), "planning" | "research");
    match git_diff::sync_worktree_with_base(
        &target.repo_dir,
        &target.worktree_dir,
        &target.base_branch,
        ff_only,
    )
    .await
    {
        Ok(WorktreeBaseSyncOutcome::FastForwarded { to, .. }) => {
            state.orchestrator.record_base_sync_merged(&task.id).await;
            emit_base_synced(
                state,
                &task.id,
                &target.base_branch,
                to,
                BaseSyncStatus::FastForwarded,
                Vec::new(),
            );
            None
        }
        Ok(WorktreeBaseSyncOutcome::Merged { base_sha, .. }) => {
            state.orchestrator.record_base_sync_merged(&task.id).await;
            emit_base_synced(
                state,
                &task.id,
                &target.base_branch,
                base_sha,
                BaseSyncStatus::Merged,
                Vec::new(),
            );
            None
        }
        Ok(WorktreeBaseSyncOutcome::Conflicted { base_sha, files }) if !ff_only => {
            state
                .orchestrator
                .mark_base_sync_prompted(&task.id, &base_sha, false)
                .await;
            emit_base_synced(
                state,
                &task.id,
                &target.base_branch,
                base_sha,
                BaseSyncStatus::ConflictPrompted,
                files.clone(),
            );
            Some(build_conflict_prompt(&target.base_branch, &files))
        }
        Ok(WorktreeBaseSyncOutcome::SkippedDirty { base_sha }) if !ff_only => {
            let files = git_diff::find_merge_conflicts(&target.repo_dir, &base_sha, &target.branch)
                .await
                .unwrap_or_default();
            state
                .orchestrator
                .mark_base_sync_prompted(&task.id, &base_sha, false)
                .await;
            emit_base_synced(
                state,
                &task.id,
                &target.base_branch,
                base_sha,
                BaseSyncStatus::DirtyDeferred,
                files.clone(),
            );
            Some(build_dirty_sync_prompt(&target.base_branch, &files))
        }
        Ok(_) => None,
        Err(err) => {
            eprintln!(
                "[orchestrator] pre-turn base sync failed for {}: {err}",
                task.id
            );
            None
        }
    }
}

pub async fn sync_after_turn(state: &AppState, task: &OrchTask) -> bool {
    if !project_auto_merge_base(state, task)
        || task.conflict_resolution.is_some()
        || task.is_blocked()
        || task.is_waiting_on_subthreads()
        || task.has_active_loop()
    {
        return false;
    }
    if matches!(
        task.status,
        OrchTaskStatus::Paused
            | OrchTaskStatus::NeedsDecision
            | OrchTaskStatus::NeedsApproval
            | OrchTaskStatus::Completed
            | OrchTaskStatus::Failed
            | OrchTaskStatus::Cancelled
            | OrchTaskStatus::Shipping
    ) {
        return false;
    }
    if matches!(task.work_stage.as_str(), "planning" | "research") {
        return false;
    }
    let Some(target) = resolve_local_sync_target(state, task).await else {
        return false;
    };
    if let Ok(base_sha) =
        git_diff::rev_parse_sha(&target.worktree_dir, &target.base_branch).await
    {
        if !state
            .orchestrator
            .can_prompt_base_sync(&task.id, &base_sha, false)
            .await
        {
            return false;
        }
    }
    match git_diff::sync_worktree_with_base(
        &target.repo_dir,
        &target.worktree_dir,
        &target.base_branch,
        false,
    )
    .await
    {
        Ok(WorktreeBaseSyncOutcome::FastForwarded { to, .. }) => {
            state.orchestrator.record_base_sync_merged(&task.id).await;
            emit_base_synced(
                state,
                &task.id,
                &target.base_branch,
                to,
                BaseSyncStatus::FastForwarded,
                Vec::new(),
            );
            false
        }
        Ok(WorktreeBaseSyncOutcome::Merged { base_sha, .. }) => {
            state.orchestrator.record_base_sync_merged(&task.id).await;
            emit_base_synced(
                state,
                &task.id,
                &target.base_branch,
                base_sha,
                BaseSyncStatus::Merged,
                Vec::new(),
            );
            false
        }
        Ok(WorktreeBaseSyncOutcome::Conflicted { base_sha, files }) => {
            if !state
                .orchestrator
                .can_prompt_base_sync(&task.id, &base_sha, true)
                .await
            {
                return false;
            }
            state
                .orchestrator
                .mark_base_sync_prompted(&task.id, &base_sha, true)
                .await;
            emit_base_synced(
                state,
                &task.id,
                &target.base_branch,
                base_sha,
                BaseSyncStatus::ConflictPrompted,
                files.clone(),
            );
            let prompt = build_conflict_prompt(&target.base_branch, &files);
            match super::runner::spawn_base_sync_turn(state.clone(), task.id.clone(), prompt).await
            {
                Ok(_) => true,
                Err(err) => {
                    eprintln!(
                        "[orchestrator] failed to spawn base sync turn for {}: {err}",
                        task.id
                    );
                    false
                }
            }
        }
        Ok(WorktreeBaseSyncOutcome::SkippedDirty { base_sha }) => {
            let files = git_diff::find_merge_conflicts(&target.repo_dir, &base_sha, &target.branch)
                .await
                .unwrap_or_default();
            if !files.is_empty()
                && state
                    .orchestrator
                    .can_prompt_base_sync(&task.id, &base_sha, true)
                    .await
            {
                state
                    .orchestrator
                    .mark_base_sync_prompted(&task.id, &base_sha, true)
                    .await;
                emit_base_synced(
                    state,
                    &task.id,
                    &target.base_branch,
                    base_sha,
                    BaseSyncStatus::DirtyDeferred,
                    files.clone(),
                );
                let prompt = build_dirty_sync_prompt(&target.base_branch, &files);
                match super::runner::spawn_base_sync_turn(state.clone(), task.id.clone(), prompt)
                    .await
                {
                    Ok(_) => true,
                    Err(err) => {
                        eprintln!(
                            "[orchestrator] failed to spawn dirty base sync turn for {}: {err}",
                            task.id
                        );
                        false
                    }
                }
            } else {
                false
            }
        }
        Ok(_) => false,
        Err(err) => {
            eprintln!(
                "[orchestrator] post-turn base sync failed for {}: {err}",
                task.id
            );
            false
        }
    }
}
