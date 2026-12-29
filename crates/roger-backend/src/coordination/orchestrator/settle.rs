//! What becomes of a thread once its final checks are over, or were cut off.

use super::bus::SUPERSEDE_RELEASE_TIMEOUT;
use super::merging::task_feature_branch;
use super::routes::{
    maybe_run_queued_merge, resolve_task_merge_base, resolve_task_primary_repo_dir,
};
use super::store::{self, UpdateOrchTaskParams};
use super::subthreads;
use super::types::{AfterResolve, ConflictResolution, OrchEvent, OrchTask, OrchTaskStatus};
use crate::coordination::state::AppState;
use crate::workspace::git_diff;
use std::path::Path;

pub(crate) const CHECKS_INTERRUPTED_MESSAGE: &str =
    "Final checks were interrupted by a restart. Click Merge to ship anyway.";
const PUSH_INTERRUPTED_ERROR: &str = "Pushing was interrupted by a restart. Retry the push.";

fn non_empty(raw: &Option<String>) -> Option<&str> {
    raw.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// Whether the worktree holds work that is not on its base branch. An unreadable repository
/// counts as changed, so work is never hidden.
pub(crate) async fn has_unmerged_changes(state: &AppState, task: &OrchTask) -> bool {
    let Some(branch) = non_empty(&task.branch) else {
        return false;
    };
    let checked = match non_empty(&task.worktree_path) {
        Some(worktree) if Path::new(worktree).is_dir() => {
            match resolve_task_primary_repo_dir(state, task) {
                Some(repo_dir) => {
                    let base = resolve_task_merge_base(state, task, &repo_dir).await;
                    git_diff::worktree_has_repo_changes(
                        &repo_dir,
                        Path::new(worktree),
                        branch,
                        Some(base.as_str()),
                    )
                    .await
                }
                None => Err("primary repository not found".to_string()),
            }
        }
        Some(worktree) => match resolve_task_primary_repo_dir(state, task) {
            Some(repo_dir) => {
                let base = resolve_task_merge_base(state, task, &repo_dir).await;
                if task.merged_at.is_none()
                    && task_feature_branch(task, Some(base.as_str())).is_some()
                    && git_diff::local_branch_exists(&repo_dir, branch).await
                {
                    git_diff::branch_has_repo_changes(&repo_dir, branch, Some(base.as_str())).await
                } else {
                    git_diff::worktree_has_repo_changes(
                        &repo_dir,
                        Path::new(worktree),
                        branch,
                        Some(base.as_str()),
                    )
                    .await
                }
            }
            None => Err("primary repository not found".to_string()),
        },
        None => {
            if task.merged_at.is_some() {
                return false;
            }
            let Some(repo_dir) = resolve_task_primary_repo_dir(state, task) else {
                return false;
            };
            let base = resolve_task_merge_base(state, task, &repo_dir).await;
            let Some(feature_branch) = task_feature_branch(task, Some(base.as_str())) else {
                return false;
            };
            if !git_diff::local_branch_exists(&repo_dir, feature_branch).await {
                return false;
            }
            git_diff::branch_has_repo_changes(&repo_dir, feature_branch, Some(base.as_str())).await
        }
    };
    match checked {
        Ok(changed) => {
            if changed {
                if let Err(e) = store::mark_files_changed(&state.db, &task.id) {
                    eprintln!(
                        "[orchestrator] failed to record file changes of {}: {e}",
                        task.id
                    );
                }
            }
            changed
        }
        Err(e) => {
            eprintln!(
                "[orchestrator] assuming {} has unmerged changes: {e}",
                task.id
            );
            true
        }
    }
}

const RESOLVED_NOTE: &str = "\n\n**Conflicts resolved:** ";
const UNRESOLVED_NOTE: &str = "\n\n**Conflicts not resolved:** ";

/// The outcome the thread reported before any conflict resolution added its note.
pub(super) fn summary_without_resolution_note(summary: &str) -> &str {
    [RESOLVED_NOTE, UNRESOLVED_NOTE]
        .iter()
        .filter_map(|note| summary.find(note))
        .min()
        .map_or(summary, |at| &summary[..at])
}

fn summary_with_resolution_note(resolution: &ConflictResolution, latest: &str) -> String {
    let original = resolution.original_summary.trim();
    let latest = latest.trim();
    if latest.starts_with(original) {
        return latest.to_string();
    }
    if latest.is_empty() {
        return original.to_string();
    }
    let note = if resolution.handed_over {
        RESOLVED_NOTE
    } else {
        UNRESOLVED_NOTE
    };
    format!("{original}{note}{latest}")
}

/// Why resolved work must not merge without the user looking at it.
async fn resolution_problem(task: &OrchTask, resolution: &ConflictResolution) -> Option<String> {
    if !resolution.handed_over {
        return Some("The agent stopped before it finished resolving the conflicts.".to_string());
    }
    let worktree = non_empty(&task.worktree_path)?;
    match git_diff::find_resolution_problem(Path::new(worktree), &resolution.files).await {
        Ok(problem) => problem,
        Err(e) => Some(format!("The resolved worktree could not be checked: {e}")),
    }
}

/// Ships a queued merge, waits for the user to merge, or finishes. `follow_up` is published after
/// the new status. `None` when the thread moved on in the meantime.
pub(crate) async fn settle_finished_task(
    state: &AppState,
    task_id: &str,
    follow_up: Option<OrchEvent>,
) -> Result<Option<OrchTask>, String> {
    let Some(task) = store::get_task(&state.db, task_id)? else {
        return Ok(None);
    };
    if task.has_active_loop() {
        return Ok(None);
    }
    let can_settle = match task.status {
        OrchTaskStatus::Testing | OrchTaskStatus::Running | OrchTaskStatus::NeedsApproval => true,
        OrchTaskStatus::Completed | OrchTaskStatus::ReadyToShip => {
            task.merge_queued || task.conflict_resolution.is_some()
        }
        _ => false,
    };
    if !can_settle || state.orchestrator.is_merge_active(task_id).await {
        return Ok(None);
    }
    if let Some(resting) = subthreads::rest_parent(state, task_id, None).await? {
        return Ok(Some(resting));
    }
    let changed = has_unmerged_changes(state, &task).await;
    let problem = match &task.conflict_resolution {
        Some(resolution) => resolution_problem(&task, resolution).await,
        None => None,
    };
    let settled = state
        .orchestrator
        .while_task_idle(task_id, || -> Result<Option<OrchTask>, String> {
            let Some(fresh) = store::get_task(&state.db, task_id)? else {
                return Ok(None);
            };
            if fresh.status != task.status || fresh.has_active_loop() {
                return Ok(None);
            }
            let can_merge = non_empty(&fresh.branch).is_some()
                && (non_empty(&fresh.worktree_path).is_some()
                    || non_empty(&fresh.node_id).is_some()
                    || changed);
            let resolution = fresh.conflict_resolution.as_ref();
            let wants_merge = !fresh.is_blocked()
                && (fresh.merge_queued
                    || resolution.is_some_and(|r| r.mode == AfterResolve::Merge));
            let ship = wants_merge && (resolution.is_none() || problem.is_none());
            let blocker = resolution
                .zip(problem.clone())
                .filter(|_| can_merge && wants_merge && changed)
                .map(|(r, reason)| {
                    git_diff::resolution_incomplete_blocker(
                        &r.base_branch,
                        fresh.branch.as_deref().unwrap_or_default(),
                        &r.files,
                        reason,
                    )
                });
            let next = match (can_merge, ship, changed) {
                (false, _, _) => OrchTaskStatus::Completed,
                (true, true, _) => OrchTaskStatus::Shipping,
                (true, false, true) => OrchTaskStatus::ReadyToShip,
                (true, false, false) => OrchTaskStatus::Completed,
            };
            store::update_task(
                &state.db,
                task_id,
                UpdateOrchTaskParams {
                    status: Some(next),
                    current_activity: Some(None),
                    error: Some(None),
                    latest_summary: resolution
                        .map(|r| summary_with_resolution_note(r, &fresh.latest_summary)),
                    merge_queued: Some(next == OrchTaskStatus::Shipping),
                    merge_blocker: resolution.map(|_| blocker),
                    // A merge that meets new conflicts needs it to try again.
                    conflict_resolution: (next != OrchTaskStatus::Shipping).then_some(None),
                    ..Default::default()
                },
            )
        })
        .await
        .unwrap_or(Ok(None))?;
    let Some(settled) = settled else {
        return Ok(None);
    };
    let shipping = settled.status == OrchTaskStatus::Shipping;
    if !shipping {
        state.orchestrator.clear_queued_merge_state(task_id).await;
    }
    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskUpdated {
            task: settled.clone(),
        },
    );
    if let Some(mut event) = follow_up {
        // Clients show the summary of the latest event, which must not drop the original outcome.
        if let OrchEvent::TaskTurnFinished { summary, .. }
        | OrchEvent::TaskCompleted { summary, .. } = &mut event
        {
            summary.clone_from(&settled.latest_summary);
        }
        state.orchestrator.publish_event(state, event);
    }
    if let (Some(_), Some(blocker)) = (&task.conflict_resolution, &settled.merge_blocker) {
        state.orchestrator.publish_event(
            state,
            OrchEvent::TaskMergeBlocked {
                task_id: settled.id.clone(),
                title: settled.title.clone(),
                error: blocker.summary.clone(),
                blocker: Some(blocker.clone()),
            },
        );
    }
    if shipping {
        maybe_run_queued_merge(state.clone(), settled.id.clone()).await;
    }
    Ok(Some(settled))
}

/// Drops any queued merge and leaves unmerged work for the user, unless the thread moved on.
async fn leave_for_user(
    state: &AppState,
    task: &OrchTask,
    changed: bool,
    message: Option<&str>,
    preserve_updated_at: bool,
) -> Result<bool, String> {
    let updated = state
        .orchestrator
        .while_task_idle(&task.id, || -> Result<Option<OrchTask>, String> {
            let Some(fresh) = store::get_task(&state.db, &task.id)? else {
                return Ok(None);
            };
            if fresh.status != task.status || fresh.acknowledged_at.is_some() {
                return Ok(None);
            }
            store::update_task(
                &state.db,
                &task.id,
                UpdateOrchTaskParams {
                    status: Some(if changed {
                        OrchTaskStatus::ReadyToShip
                    } else {
                        OrchTaskStatus::Completed
                    }),
                    current_activity: Some(message.map(str::to_string)),
                    merge_queued: Some(false),
                    conflict_resolution: Some(None),
                    preserve_updated_at,
                    ..Default::default()
                },
            )
        })
        .await
        .unwrap_or(Ok(None))?;
    let Some(updated) = updated else {
        return Ok(false);
    };
    state.orchestrator.clear_queued_merge_state(&task.id).await;
    state.orchestrator.clear_live_transcript(&task.id).await;
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: updated });
    Ok(true)
}

/// A `testing` thread with no turn left: its checks were cut off.
pub(super) async fn settle_interrupted_checks(
    state: &AppState,
    task: &OrchTask,
) -> Result<bool, String> {
    if state.orchestrator.is_merge_active(&task.id).await {
        return Ok(false);
    }
    let changed = has_unmerged_changes(state, task).await;
    let message = changed.then_some(CHECKS_INTERRUPTED_MESSAGE);
    leave_for_user(state, task, changed, message, false).await
}

/// Threads finished before `ready_to_ship` existed show as completed with their work unmerged.
pub(super) async fn settle_legacy_completed(
    state: &AppState,
    task: &OrchTask,
) -> Result<bool, String> {
    if task.merged_at.is_some() || task.acknowledged_at.is_some() {
        return Ok(false);
    }
    let is_thread_br = non_empty(&task.branch).is_some_and(git_diff::is_thread_branch);
    let has_live_thread_worktree = non_empty(&task.worktree_path)
        .is_some_and(|wt| Path::new(wt).is_dir())
        && is_thread_br;
    let has_local_thread_branch = if !has_live_thread_worktree && is_thread_br {
        match (
            resolve_task_primary_repo_dir(state, task),
            non_empty(&task.branch),
        ) {
            (Some(repo_dir), Some(branch)) => {
                git_diff::local_branch_exists(&repo_dir, branch).await
            }
            _ => false,
        }
    } else {
        false
    };
    if !has_live_thread_worktree
        && !has_local_thread_branch
        && non_empty(&task.worktree_path).is_none()
    {
        return Ok(false);
    }
    let changed = if has_live_thread_worktree || has_local_thread_branch {
        has_unmerged_changes(state, task).await
    } else {
        false
    };
    if !changed && !task.merge_queued {
        return Ok(false);
    }
    let message = (changed && task.merge_queued).then_some(CHECKS_INTERRUPTED_MESSAGE);
    leave_for_user(state, task, changed, message, true).await
}

/// Where a thread goes when its merge does not happen.
pub(crate) fn status_without_merge(state: &AppState, task: &OrchTask) -> OrchTaskStatus {
    let before = if task.status == OrchTaskStatus::Shipping {
        store::pre_merge_status(&state.db, &task.id)
            .unwrap_or_else(|e| {
                eprintln!(
                    "[orchestrator] unreadable pre-merge status of {}: {e}",
                    task.id
                );
                None
            })
            .unwrap_or(OrchTaskStatus::Completed)
    } else {
        task.status
    };
    match before {
        OrchTaskStatus::Paused
        | OrchTaskStatus::Queued
        | OrchTaskStatus::NeedsDecision
        | OrchTaskStatus::Failed
        | OrchTaskStatus::Cancelled => before,
        _ => OrchTaskStatus::ReadyToShip,
    }
}

/// A `shipping` thread with no merge running: run the queued merge again, finish off a push that
/// was cut off, or step back when nothing is left to do.
pub(super) async fn resume_shipping(state: &AppState, task: &OrchTask) -> Result<bool, String> {
    if state.orchestrator.is_merge_active(&task.id).await
        || state.orchestrator.is_task_active(&task.id).await
    {
        return Ok(false);
    }
    if task.merged_at.is_none() && task.merge_queued {
        if task.merge_in_progress {
            store::update_task(
                &state.db,
                &task.id,
                UpdateOrchTaskParams {
                    merge_in_progress: Some(false),
                    ..Default::default()
                },
            )?;
        }
        maybe_run_queued_merge(state.clone(), task.id.clone()).await;
        return Ok(true);
    }
    let mut patch = UpdateOrchTaskParams {
        current_activity: Some(None),
        merge_queued: Some(false),
        merge_in_progress: Some(false),
        conflict_resolution: Some(None),
        ..Default::default()
    };
    if task.merged_at.is_some() {
        patch.status = Some(OrchTaskStatus::Completed);
        patch.acknowledged_at = Some(None);
        patch.merge_push_error = Some(
            task.merge_push_error
                .clone()
                .or_else(|| Some(PUSH_INTERRUPTED_ERROR.to_string())),
        );
    } else {
        patch.status = Some(status_without_merge(state, task));
    }
    let Some(updated) = store::update_task(&state.db, &task.id, patch)? else {
        return Ok(false);
    };
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: updated });
    Ok(true)
}

/// Closing a plan finishes the thread; it does not cancel it.
pub(super) async fn close_task(state: &AppState, task_id: &str) -> Result<(), String> {
    let leftovers = state.acp_manager.snapshot_chat_processes(task_id).await;
    state.orchestrator.stop_active_task(task_id).await;
    state.orchestrator.clear_queued_merge_state(task_id).await;
    state.vault.drops().shred_task_drops(task_id);
    state.vault_cards.dismiss_for_task(state, task_id);
    if let Some(task) = store::update_task(
        &state.db,
        task_id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            current_activity: Some(None),
            merge_queued: Some(false),
            merge_blocker: Some(None),
            conflict_resolution: Some(None),
            acknowledged_at: Some(Some(store::now_rfc3339())),
            ..Default::default()
        },
    )? {
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task });
    }
    super::blockers::settle(state, task_id);
    state
        .acp_manager
        .terminate_chat_processes(task_id, leftovers)
        .await;
    Ok(())
}

/// Closes a turn left open after hand-back and kills what it left running. A busy turn is left
/// alone, processes included.
pub(super) async fn close_handed_back_turn(state: &AppState, task_id: &str) {
    let leftovers = state.acp_manager.snapshot_chat_processes(task_id).await;
    state
        .orchestrator
        .supersede_handed_back_turn(task_id, SUPERSEDE_RELEASE_TIMEOUT)
        .await;
    if !state.orchestrator.is_task_active(task_id).await {
        state
            .acp_manager
            .terminate_chat_processes(task_id, leftovers)
            .await;
    }
}
