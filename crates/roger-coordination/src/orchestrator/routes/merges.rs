use super::{blocker_err_resp, err_resp};
use super::super::blockers;
use super::super::bus::{has_remaining_pending_gates, MergeClaimGuard};
use super::super::machine_runs;
use super::super::media_snapshot;
use super::super::merge_gate;
use super::super::merging::{
    cancel_queued_merge_impl, canonical_repo_lock_key, clear_queued_merge_and_emit_blocked,
    finalize_merged_task, find_current_merge_blocker, maybe_run_queued_merge,
    parse_queued_merge_strategy, prepare_merge_worktree, release_unmerged_task,
    resolve_task_auto_push_on_merge, resolve_task_base_branch_hint,
    resolve_task_default_branch_hint, resolve_task_merge_base, resolve_task_primary_repo_dir,
    start_conflict_resolution, task_feature_branch, MergeTaskBody, MergeTaskStrategy,
    ResolutionRequest, UNCOMMITTED_CHECK_FILES_MESSAGE,
};
use super::super::runner::spawn_task_turn_with_attachments;
use super::super::settle::{
    close_handed_back_turn, settle_finished_task, summary_without_resolution_note,
};
use super::super::sleep::stop_thread_processes;
use super::super::store::{self, UpdateOrchTaskParams};
use super::super::subthreads;
use super::super::types::{OrchEvent, OrchTask, OrchTaskStatus};
use super::super::update_hold::{UpdateHold, HELD_MERGE_ERROR, HELD_MERGE_WAIT};
use crate::state::AppState;
use crate::workspace::git_diff::{
    self, MergeBlockerCode, MergeBlockerInfo, MergeStrategy, MergeWorktreeError,
    MergeWorktreeOptions, MergeWorktreeResult,
};
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;
use std::future::Future;
use std::path::{Path as FsPath, PathBuf};

#[derive(Debug, Default, Deserialize)]
pub(super) struct MergeCheckBody {
    /// The user asked: fetch first, and look again at a resolution that stopped short.
    #[serde(default)]
    recheck: bool,
}


#[derive(Debug, Default, Deserialize)]
pub(super) struct AcceptTaskBody {
    /// Close the thread with its unmerged work kept in the worktree.
    #[serde(default)]
    pub close_unmerged: bool,
}


/// What accepting would leave behind.
enum AcceptWorktree {
    None,
    Clean {
        repo_dir: PathBuf,
        wt_path: PathBuf,
        branch: String,
    },
    /// Holds unmerged work, or cannot be verified. Carries the refusal.
    Unmerged(Response),
}


fn cancelled_merge_resp(task: OrchTask) -> Response {
    let merging = task.merge_in_progress;
    Json(json!({
        "task": task,
        "merge": null,
        "queued": merging,
        "merging": merging,
        "cancelled": !merging,
    }))
    .into_response()
}


fn merging_resp(task: OrchTask) -> Response {
    (
        StatusCode::ACCEPTED,
        Json(json!({
            "queued": true,
            "merging": true,
            "task": task,
            "merge": null,
        })),
    )
        .into_response()
}


fn queued_resp(task: OrchTask) -> Response {
    (
        StatusCode::ACCEPTED,
        Json(json!({
            "queued": true,
            "task": task,
            "merge": null,
        })),
    )
        .into_response()
}


fn still_working_resp() -> Response {
    err_resp(
        StatusCode::CONFLICT,
        "Thread is still working — it can be shipped now once it is testing",
    )
}


async fn queue_merge(
    state: &AppState,
    id: &str,
    strategy: MergeStrategy,
    wip_commit_message: Option<String>,
    status: Option<OrchTaskStatus>,
) -> Result<OrchTask, Response> {
    state
        .orchestrator
        .set_queued_merge_wip_message(id, wip_commit_message)
        .await;
    let updated = match store::update_task(
        &state.db,
        id,
        UpdateOrchTaskParams {
            status,
            merge_queued: Some(true),
            merge_queued_strategy: Some(Some(strategy.as_str().to_string())),
            ..Default::default()
        },
    ) {
        Ok(Some(t)) => t,
        Ok(None) => return Err(err_resp(StatusCode::NOT_FOUND, "Task not found")),
        Err(e) => return Err(err_resp(StatusCode::INTERNAL_SERVER_ERROR, e)),
    };
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });
    Ok(updated)
}


// why: a client that disconnects drops its handler, and must not take a started merge with it.
async fn detached(work: impl Future<Output = Response> + Send + 'static) -> Response {
    match tokio::spawn(work).await {
        Ok(resp) => resp,
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("Merge failed: {e}")),
    }
}


/// Merges the thread's worktree now, or queues it behind another merge in the same repository.
#[expect(
    clippy::too_many_arguments,
    reason = "merge_now accepts an optional pre-claimed MergeClaimGuard from ship_testing_task"
)]
pub(in crate::orchestrator) async fn merge_now(
    state: AppState,
    task: OrchTask,
    repo_dir: PathBuf,
    wt_path: PathBuf,
    wt_branch: String,
    strategy: MergeStrategy,
    wip_commit_message: Option<String>,
    existing_claim: Option<MergeClaimGuard>,
) -> Response {
    let id = task.id.clone();
    if merge_gate::is_gated(&state, &task).await {
        let status = Some(OrchTaskStatus::Shipping);
        return match queue_merge(&state, &id, strategy, wip_commit_message, status).await {
            Ok(queued) => {
                drop(existing_claim);
                maybe_run_queued_merge(state, id).await;
                queued_resp(queued)
            }
            Err(resp) => resp,
        };
    }
    let base_branch = resolve_task_merge_base(&state, &task, &repo_dir).await;

    // Serialize merges per repository so parallel threads never collide on `.git/index.lock`.
    let repo_key = canonical_repo_lock_key(&repo_dir);
    let repo_lock = state.orchestrator.repo_merge_lock_for(&repo_key).await;
    let Ok(merge_guard) = repo_lock.try_lock_owned() else {
        let updated = match queue_merge(
            &state,
            &id,
            strategy,
            wip_commit_message,
            Some(OrchTaskStatus::Shipping),
        )
        .await
        {
            Ok(t) => t,
            Err(resp) => return resp,
        };
        drop(existing_claim);
        maybe_run_queued_merge(state.clone(), id).await;
        return queued_resp(updated);
    };

    let active_merge_guard = match existing_claim {
        Some(guard) => guard,
        None => match state.orchestrator.claim_active_merge(&id) {
            Some(guard) => guard,
            None => {
                drop(merge_guard);
                return merging_resp(task);
            }
        },
    };
    // why: cancel and delete take this claim too, so the thread can't be ended from here on.
    let prior_status = task.status;
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(fresh)) => fresh,
        Ok(None) => {
            drop(active_merge_guard);
            drop(merge_guard);
            return err_resp(StatusCode::NOT_FOUND, "Task not found");
        }
        Err(e) => {
            drop(active_merge_guard);
            drop(merge_guard);
            return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
        }
    };
    if task.status == OrchTaskStatus::Cancelled && prior_status != OrchTaskStatus::Cancelled {
        drop(active_merge_guard);
        drop(merge_guard);
        return err_resp(StatusCode::CONFLICT, "Thread was cancelled");
    }
    if task.acknowledged_at.is_some()
        || task.status == OrchTaskStatus::NeedsDecision
        || task.merged_at.is_some()
    {
        drop(active_merge_guard);
        drop(merge_guard);
        return err_resp(
            StatusCode::CONFLICT,
            "Task state changed before merge could start",
        );
    }
    // Pairs with the check in `spawn_task_turn`: a turn and a merge never start together.
    if state.orchestrator.is_task_active(&id).await {
        return err_resp(StatusCode::CONFLICT, format!("Task '{id}' is already running"));
    }
    // why: asked after claiming, so a hold set meanwhile still sees this merge or stops it.
    if state.orchestrator.update_hold() == UpdateHold::Everything {
        drop(active_merge_guard);
        drop(merge_guard);
        let status = Some(OrchTaskStatus::Shipping);
        return match queue_merge(&state, &id, strategy, wip_commit_message, status).await {
            Ok(queued) => {
                maybe_run_queued_merge(state, id).await;
                queued_resp(queued)
            }
            Err(resp) => resp,
        };
    }

    // Persist merge intent in SQLite BEFORE running git merge so an app reload or backend
    // restart mid-merge keeps the Review Card closed and resumes or reconciles it on boot.
    let task_merging = match store::update_task(
        &state.db,
        &id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Shipping),
            merge_queued: Some(true),
            merge_queued_strategy: Some(Some(strategy.as_str().to_string())),
            merge_in_progress: Some(true),
            merge_blocker: Some(None),
            ..Default::default()
        },
    ) {
        Ok(Some(t)) => t,
        other => {
            return match other {
                Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
                _ => err_resp(StatusCode::NOT_FOUND, "Task not found"),
            };
        }
    };
    state.orchestrator.publish_event(
        &state,
        OrchEvent::TaskUpdated {
            task: task_merging.clone(),
        },
    );

    // why: run git merge, worktree removal, session eviction, SQLite finalization, and event
    // broadcast inside a DETACHED tokio task so a mid-merge client disconnect (such as Vite
    // triggering a full renderer reload after merging into `roger`) can NEVER drop the
    // future or SIGKILL `git worktree remove --force`.
    let (done_tx, done_rx) =
        tokio::sync::oneshot::channel::<Result<(OrchTask, MergeWorktreeResult), MergeWorktreeError>>(
        );
    let bg_state = state.clone();
    let bg_id = id;
    let auto_push_to_origin = resolve_task_auto_push_on_merge(&state, &task_merging);
    tokio::spawn(async move {
        let _active_merge_guard = active_merge_guard;
        bg_state
            .test_runner
            .stop_task_run(&bg_state, &bg_id, None)
            .await;
        media_snapshot::refresh(&bg_state.db, &task_merging.id);
        let wt_str = wt_path.to_string_lossy().to_string();
        let merge_wt_path = match prepare_merge_worktree(
            &bg_state,
            &task_merging,
            &repo_dir,
            &wt_str,
            &wt_branch,
        )
        .await
        {
            Ok(p) => p,
            Err(msg) => {
                clear_queued_merge_and_emit_blocked(&bg_state, &task_merging, msg.clone(), None)
                    .await;
                drop(merge_guard);
                drop(_active_merge_guard);
                let _ = done_tx.send(Err(MergeWorktreeError::Internal(msg)));
                return;
            }
        };
        let merge_res = git_diff::merge_worktree_to_base_with_options(
            &repo_dir,
            &bg_state.db.worktrees_dir,
            &merge_wt_path,
            &wt_branch,
            Some(base_branch.as_str()),
            &task_merging.title,
            MergeWorktreeOptions {
                strategy,
                wip_commit_message,
                auto_push_to_origin,
                tested: None,
            },
        )
        .await;

        match merge_res {
            Ok(res) => {
                drop(merge_guard);
                let finished = finalize_merged_task(
                    &bg_state,
                    &task_merging,
                    res,
                    &merge_wt_path,
                    true,
                    false,
                    Some(_active_merge_guard),
                )
                .await;
                let _ = done_tx.send(Ok(finished));
            }
            Err(err) => {
                let (message, blocker) = match &err {
                    MergeWorktreeError::Conflict { message, blocker } => {
                        (message.clone(), Some(blocker.clone()))
                    }
                    MergeWorktreeError::BadRequest(m) | MergeWorktreeError::Internal(m) => {
                        (m.clone(), None)
                    }
                };
                clear_queued_merge_and_emit_blocked(&bg_state, &task_merging, message, blocker)
                    .await;
                drop(merge_guard);
                drop(_active_merge_guard);
                let _ = done_tx.send(Err(err));
            }
        }
    });

    match done_rx.await {
        Ok(Ok((updated, merge_res))) => Json(json!({
            "queued": false,
            "task": updated,
            "merge": merge_res,
        }))
        .into_response(),
        Ok(Err(MergeWorktreeError::BadRequest(m))) => err_resp(StatusCode::BAD_REQUEST, m),
        Ok(Err(MergeWorktreeError::Conflict { message, blocker })) => {
            blocker_err_resp(StatusCode::CONFLICT, message, blocker)
        }
        Ok(Err(MergeWorktreeError::Internal(m))) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, m),
        Err(_) => err_resp(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Merge task terminated unexpectedly",
        ),
    }
}


/// Ends a `testing` thread's final checks and merges. Detached so that a dropped request cannot
/// strand the thread half way.
async fn ship_testing_task(
    state: AppState,
    task: OrchTask,
    repo_dir: PathBuf,
    wt_path: PathBuf,
    wt_branch: String,
    strategy: MergeStrategy,
    wip_commit_message: Option<String>,
) -> Response {
    let handle = tokio::spawn(async move {
        let id = task.id.clone();
        // Held while the checks are stopped, so no other merge or turn can slip in.
        let Some(active_merge_guard) = state.orchestrator.claim_active_merge(&id) else {
            return merging_resp(task);
        };
        let ended = end_checks_for_ship(&state, &id, &wt_path).await;
        let (queued_strategy, queued_wip) = match ended {
            Ok(queued) => queued,
            Err(resp) => return resp,
        };
        let strategy = match strategy {
            MergeStrategy::Default => queued_strategy.unwrap_or(MergeStrategy::Default),
            requested => requested,
        };
        merge_now(
            state,
            task,
            repo_dir,
            wt_path,
            wt_branch,
            strategy,
            wip_commit_message.or(queued_wip),
            Some(active_merge_guard),
        )
        .await
    });
    handle.await.unwrap_or_else(|_| {
        err_resp(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Ship task terminated unexpectedly",
        )
    })
}


/// Returns the strategy and WIP message of an already queued merge, or why nothing may be merged.
/// The caller holds the active-merge claim.
async fn end_checks_for_ship(
    state: &AppState,
    id: &str,
    wt_path: &FsPath,
) -> Result<(Option<MergeStrategy>, Option<String>), Response> {
    let internal = |e: String| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    let not_found = || err_resp(StatusCode::NOT_FOUND, "Task not found");
    let task = store::get_task(&state.db, id)
        .map_err(internal)?
        .ok_or_else(not_found)?;
    if state.orchestrator.is_task_busy(id).await || task.status == OrchTaskStatus::Running {
        return Err(still_working_resp());
    }
    // The checks finished on their own since the request was read.
    if task.status != OrchTaskStatus::Testing {
        return Ok((None, None));
    }
    let queued_strategy = task
        .merge_queued
        .then(|| parse_queued_merge_strategy(task.merge_queued_strategy.as_deref()));
    let queued_wip = state.orchestrator.take_queued_merge_wip_message(id).await;

    // Not queued until the worktree is verified, so a restart here cannot merge unchecked files.
    let shipping = store::update_task(
        &state.db,
        id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Shipping),
            current_activity: Some(None),
            merge_queued: Some(false),
            ..Default::default()
        },
    )
    .map_err(internal)?
    .ok_or_else(not_found)?;
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: shipping });

    close_handed_back_turn(state, id).await;

    if let Err(resp) = verify_ended_checks(state, id, wt_path).await {
        // Nothing is going to merge, so the thread must not stay in `shipping`.
        match store::get_task(&state.db, id) {
            Ok(Some(task)) if task.status == OrchTaskStatus::Shipping => {
                release_unmerged_task(state, &task, None).await;
            }
            Ok(_) => {}
            Err(e) => eprintln!("[orchestrator] failed to release unshipped {id}: {e}"),
        }
        return Err(resp);
    }
    Ok((queued_strategy, queued_wip))
}


/// Whether the worktree may be merged now that the checks were stopped.
async fn verify_ended_checks(
    state: &AppState,
    id: &str,
    wt_path: &FsPath,
) -> Result<(), Response> {
    let internal = |e: String| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    let not_found = || err_resp(StatusCode::NOT_FOUND, "Task not found");
    if state.orchestrator.is_task_active(id).await {
        return Err(still_working_resp());
    }
    // The worker may have asked for something before its turn closed.
    if store::count_pending_decisions_for_task(&state.db, id).map_err(internal)? > 0
        || has_remaining_pending_gates(state, id).await
    {
        return Err(err_resp(
            StatusCode::CONFLICT,
            "Thread has a pending decision or approval — resolve it before merging",
        ));
    }

    if wt_path.is_dir() {
        let (message, resp) = match git_diff::worktree_has_uncommitted_files(wt_path).await {
            Ok(false) => return Ok(()),
            Ok(true) => (
                Some(UNCOMMITTED_CHECK_FILES_MESSAGE.to_string()),
                err_resp(StatusCode::CONFLICT, UNCOMMITTED_CHECK_FILES_MESSAGE),
            ),
            Err(e) => (None, internal(e)),
        };
        let stopped = store::update_task(
            &state.db,
            id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::ReadyToShip),
                current_activity: Some(message),
                conflict_resolution: Some(None),
                ..Default::default()
            },
        )
        .map_err(internal)?
        .ok_or_else(not_found)?;
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task: stopped });
        return Err(resp);
    }
    Ok(())
}


async fn inspect_accept_worktree(state: &AppState, task: &OrchTask) -> AcceptWorktree {
    let default_branch_hint = resolve_task_default_branch_hint(state, task);
    let Some(wt_path) = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
    else {
        if task.merged_at.is_none() {
            let base_hint = resolve_task_base_branch_hint(state, task);
            if let (Some(branch), Some(repo_dir)) = (
                task_feature_branch(task, base_hint.as_deref()),
                resolve_task_primary_repo_dir(state, task),
            ) {
                if let Ok(check) = git_diff::check_branch_repo_changes(
                    &repo_dir,
                    branch,
                    base_hint.as_deref(),
                    default_branch_hint.as_deref(),
                )
                .await
                {
                    if check.has_changes {
                        let msg = match check.missing_base_branch {
                            Some(missing) => format!(
                                "Base branch '{missing}' no longer exists. Checked against '{}' and found unmerged commits — review Diff, or choose Close without merging.",
                                check.base_ref
                            ),
                            None => "Branch has unmerged commits — review Diff or Merge instead"
                                .to_string(),
                        };
                        return AcceptWorktree::Unmerged(err_resp(StatusCode::CONFLICT, msg));
                    }
                }
            }
        }
        return AcceptWorktree::None;
    };
    let Some(repo_dir) = resolve_task_primary_repo_dir(state, task) else {
        return AcceptWorktree::Unmerged(err_resp(
            StatusCode::BAD_REQUEST,
            "Cannot locate primary repository directory for this task",
        ));
    };
    let Some(branch) = task
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return AcceptWorktree::Unmerged(err_resp(
            StatusCode::BAD_REQUEST,
            "Task does not have a worktree branch to verify",
        ));
    };
    let base_hint = resolve_task_base_branch_hint(state, task);
    match git_diff::check_worktree_repo_changes(
        &repo_dir,
        &wt_path,
        &branch,
        base_hint.as_deref(),
        default_branch_hint.as_deref(),
    )
    .await
    {
        Ok(check) if check.has_changes => {
            let msg = match check.missing_base_branch {
                Some(missing) => format!(
                    "Base branch '{missing}' no longer exists. Checked against '{}' and found unmerged changes — review Diff, or choose Close without merging.",
                    check.base_ref
                ),
                None => {
                    "Worktree has repository changes — review Diff or Merge instead".to_string()
                }
            };
            AcceptWorktree::Unmerged(err_resp(StatusCode::CONFLICT, msg))
        }
        Err(e) => AcceptWorktree::Unmerged(err_resp(
            StatusCode::CONFLICT,
            format!("Could not verify worktree is clean before accepting: {e}"),
        )),
        Ok(_) => AcceptWorktree::Clean {
            repo_dir,
            wt_path,
            branch,
        },
    }
}


/// why: A parent ends through its results card, which also closes its sub-threads.
fn refuse_open_subthreads(state: &AppState, id: &str) -> Result<(), Response> {
    let open = subthreads::open_subthreads(&state.db, id)
        .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if open.is_empty() {
        return Ok(());
    }
    Err(err_resp(
        StatusCode::CONFLICT,
        "This thread still has open sub-threads. Continue or close its results first.",
    ))
}


async fn accept_claimed_task(state: &AppState, id: &str, close_unmerged: bool) -> Response {
    let task = match store::get_task(&state.db, id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if let Err(refusal) = refuse_open_subthreads(state, id) {
        return refusal;
    }
    let running_resp = || {
        err_resp(
            StatusCode::CONFLICT,
            "Thread is currently running — wait for it to finish before accepting",
        )
    };

    if task.merge_in_progress {
        return err_resp(StatusCode::CONFLICT, "Thread is merging");
    }
    if state.orchestrator.is_task_busy(id).await || task.status == OrchTaskStatus::Running {
        return running_resp();
    }

    let has_pending_decision =
        store::count_pending_decisions_for_task(&state.db, id).unwrap_or(0) > 0;
    let has_pending_gate = has_remaining_pending_gates(state, id).await;
    if matches!(
        task.status,
        OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval
    ) || has_pending_decision
        || has_pending_gate
    {
        return err_resp(
            StatusCode::CONFLICT,
            "Thread has a pending decision or approval — resolve it before accepting",
        );
    }

    let had_worktree = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let mut worktree = inspect_accept_worktree(state, &task).await;

    // A turn still open here has handed back. A refusal leaves it running; only an accept stops it.
    if state.orchestrator.is_task_active(id).await
        && (close_unmerged || !matches!(worktree, AcceptWorktree::Unmerged(_)))
    {
        if let Err(e) = cancel_queued_merge_for_accept(state, id).await {
            return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
        }
        close_handed_back_turn(state, id).await;
        if state.orchestrator.is_task_active(id).await {
            return running_resp();
        }
        // The checks may have written files before they stopped.
        worktree = inspect_accept_worktree(state, &task).await;
    }

    let (remove_target, keep_worktree) = match worktree {
        AcceptWorktree::Unmerged(refusal) if !close_unmerged => return refusal,
        AcceptWorktree::Unmerged(_) => (None, true),
        AcceptWorktree::Clean {
            repo_dir,
            wt_path,
            branch,
        } => (Some((repo_dir, wt_path, branch)), false),
        AcceptWorktree::None => (None, false),
    };

    state.test_runner.stop_task_run(state, id, None).await;
    stop_thread_processes(state, id).await;
    let cleaned_worktree = if let Some((repo_dir, wt_path, wt_branch)) = remove_target {
        media_snapshot::refresh(&state.db, id);
        git_diff::remove_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            &wt_path,
            Some(&wt_branch),
        )
        .await
        .is_ok()
    } else {
        false
    };

    state.orchestrator.clear_queued_merge_state(id).await;
    if had_worktree && !keep_worktree {
        let _ = state.acp_manager.evict_chat_sessions(id).await;
    }

    let now = store::now_rfc3339();
    let updated = store::update_task(
        &state.db,
        id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            current_activity: Some(None),
            error: Some(None),
            worktree_path: (!keep_worktree).then_some(None),
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            merge_in_progress: Some(false),
            acknowledged_at: Some(Some(now)),
            merge_push_error: Some(None),
            merge_blocker: Some(None),
            conflict_resolution: Some(None),
            ..Default::default()
        },
    );
    let updated = match updated {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });
    blockers::settle(state, id);
    Json(json!({
        "task": updated,
        "cleaned_worktree": cleaned_worktree,
    }))
    .into_response()
}


/// Accepting overrides a queued merge, which must not fire once the checks are stopped.
async fn cancel_queued_merge_for_accept(state: &AppState, id: &str) -> Result<(), String> {
    state.orchestrator.clear_queued_merge_state(id).await;
    store::update_task(
        &state.db,
        id,
        UpdateOrchTaskParams {
            merge_queued: Some(false),
            conflict_resolution: Some(None),
            ..Default::default()
        },
    )
    .map(|_| ())
}


pub(super) async fn api_cancel_queued_merge(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match cancel_queued_merge_impl(&state, &id).await {
        Ok(Some(task)) => cancelled_merge_resp(task),
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}


/// Records on the thread whether its branch conflicts with the base branch right now.
pub(super) async fn api_check_task_merge(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<MergeCheckBody>,
) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let checked = match find_current_merge_blocker(&state, &task, body.recheck).await {
        Ok(checked) => checked,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    // The thread may have started a turn or a merge while git ran, and those own the blocker.
    let stored = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let outcome = match checked {
        Some(outcome) if stored.updated_at == task.updated_at => outcome,
        _ => return Json(json!({ "task": stored })).into_response(),
    };
    let base_changed = stored
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some_and(|saved| saved != outcome.base_branch);
    let blocker_changed = outcome.blocker != stored.merge_blocker;
    if !base_changed && !blocker_changed {
        return Json(json!({ "task": stored })).into_response();
    }
    let updated = if base_changed {
        store::update_task(
            &state.db,
            &id,
            UpdateOrchTaskParams {
                base_branch: Some(Some(outcome.base_branch)),
                merge_blocker: Some(outcome.blocker),
                preserve_updated_at: true,
                ..Default::default()
            },
        )
    } else {
        store::set_merge_blocker(&state.db, &id, outcome.blocker.as_ref())
    };
    match updated {
        Ok(Some(updated)) => {
            state
                .orchestrator
                .publish_event(&state, OrchEvent::TaskUpdated { task: updated.clone() });
            Json(json!({ "task": updated })).into_response()
        }
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}


pub(in crate::orchestrator) async fn api_merge_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let merge_body: MergeTaskBody =
        if body.is_empty() || body.iter().all(|b| b.is_ascii_whitespace()) {
            MergeTaskBody::default()
        } else {
            match serde_json::from_slice(&body) {
                Ok(parsed) => parsed,
                Err(e) => {
                    return err_resp(
                        StatusCode::BAD_REQUEST,
                        format!("Invalid merge request body: {e}"),
                    )
                }
            }
        };

    if merge_body.cancel {
        return match cancel_queued_merge_impl(&state, &id).await {
            Ok(Some(task)) => cancelled_merge_resp(task),
            Ok(None) => err_resp(StatusCode::NOT_FOUND, "Task not found"),
            Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        };
    }

    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    if task.parent_task_id.is_some() {
        return err_resp(StatusCode::CONFLICT, subthreads::MERGE_REFUSAL);
    }
    if let Err(refusal) = refuse_open_subthreads(&state, &id) {
        return refusal;
    }

    // Idempotent response when a merge is already in flight (e.g. retry during reload)
    // or already finalized on the server.
    if state.orchestrator.is_merge_active(&id).await || task.merge_in_progress {
        return merging_resp(task);
    }
    if let Some(refusal) = blockers::refusal(&task) {
        return err_resp(StatusCode::CONFLICT, refusal);
    }
    // Dedicated retry-push path for tasks whose local merge already landed and worktree was
    // cleaned up, but pushing to origin/<base_branch> previously failed.
    let worktree_empty = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .is_none_or(|s| s.is_empty());
    let is_retry_push = merge_body.strategy == MergeTaskStrategy::RetryPush
        || (merge_body.strategy == MergeTaskStrategy::Default
            && task.merged_at.is_some()
            && task
                .merge_push_error
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty()));

    if is_retry_push {
        let Some(repo_dir) = resolve_task_primary_repo_dir(&state, &task) else {
            return err_resp(
                StatusCode::BAD_REQUEST,
                "Cannot locate primary repository directory for this task",
            );
        };
        let fallback_base = resolve_task_merge_base(&state, &task, &repo_dir).await;
        let base_hint = Some(fallback_base.clone());
        let source_branch = task.branch.clone().unwrap_or_default();

        let repo_key = canonical_repo_lock_key(&repo_dir);
        let repo_lock = state.orchestrator.repo_merge_lock_for(&repo_key).await;

        // why: a push has no queue to wait in over a restart.
        let released = state.orchestrator.update_hold_released(false);
        if tokio::time::timeout(HELD_MERGE_WAIT, released).await.is_err() {
            return err_resp(StatusCode::SERVICE_UNAVAILABLE, HELD_MERGE_ERROR);
        }
        let Some(active_merge_guard) = state.orchestrator.claim_active_merge(&id) else {
            return merging_resp(task);
        };

        let task_pushing = store::update_task(
            &state.db,
            &id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Shipping),
                merge_in_progress: Some(true),
                ..Default::default()
            },
        )
        .ok()
        .flatten()
        .unwrap_or(task);
        state.orchestrator.publish_event(
            &state,
            OrchEvent::TaskUpdated {
                task: task_pushing.clone(),
            },
        );

        let (done_tx, done_rx) =
            tokio::sync::oneshot::channel::<(OrchTask, MergeWorktreeResult)>();
        let bg_state = state.clone();
        let bg_id = id.clone();
        let bg_repo_dir = repo_dir.clone();
        let bg_base_hint = base_hint.clone();

        tokio::spawn(async move {
            let _active_merge_guard = active_merge_guard;
            let merge_guard = repo_lock.lock_owned().await;
            let push_res =
                git_diff::push_base_branch_to_origin(&bg_repo_dir, bg_base_hint.as_deref()).await;
            let now = store::now_rfc3339();
            match push_res {
                Ok(res) => {
                    let merged_at = task_pushing.merged_at.clone().unwrap_or_else(|| now.clone());
                    let updated = store::update_task(
                        &bg_state.db,
                        &bg_id,
                        UpdateOrchTaskParams {
                            status: Some(OrchTaskStatus::Completed),
                            current_activity: Some(None),
                            error: Some(None),
                            merge_in_progress: Some(false),
                            merge_push_error: Some(None),
                            merged_at: Some(Some(merged_at)),
                            acknowledged_at: Some(Some(now)),
                            ..Default::default()
                        },
                    )
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| {
                        let mut t = task_pushing.clone();
                        t.status = OrchTaskStatus::Completed;
                        t.merge_in_progress = false;
                        t.merge_push_error = None;
                        t.acknowledged_at = Some(store::now_rfc3339());
                        t
                    });
                    let merge_result = MergeWorktreeResult {
                        merged: true,
                        noop: res.noop,
                        base_branch: res.base_branch,
                        source_branch,
                        merge_commit: None,
                        auto_committed: false,
                        cleaned_worktree: worktree_empty,
                        worktree_kept: None,
                        strategy_used: Some("retry_push".to_string()),
                        stashed_primary: false,
                        stash_restored: false,
                        stash_ref: None,
                        wip_commit: None,
                        warning: None,
                        synced_from_origin: res.synced_from_origin,
                        pushed_to_origin: res.pushed_to_origin,
                        remote_name: Some(res.remote_name),
                        push_error: None,
                    };
                    drop(_active_merge_guard);
                    drop(merge_guard);
                    bg_state.orchestrator.publish_event(
                        &bg_state,
                        OrchEvent::TaskUpdated {
                            task: updated.clone(),
                        },
                    );
                    bg_state.orchestrator.publish_event(
                        &bg_state,
                        OrchEvent::TaskMergeCompleted {
                            task_id: updated.id.clone(),
                            title: updated.title.clone(),
                            merge: merge_result.clone(),
                        },
                    );
                    if merge_result.pushed_to_origin {
                        if let Some(pid) = updated.project_id.clone() {
                            let st = bg_state.clone();
                            let repo_dir = bg_repo_dir.clone();
                            let base_branch = merge_result.base_branch.clone();
                            tokio::spawn(async move {
                                if let Some(origin_url) = git_diff::get_origin_url(&repo_dir).await {
                                    st.workers
                                        .notify_workers_repo_sync(
                                            &st,
                                            &pid,
                                            &origin_url,
                                            &base_branch,
                                        )
                                        .await;
                                }
                                st.server.repo_updated(&pid, &base_branch).await;
                            });
                        }
                    }
                    let _ = done_tx.send((updated, merge_result));
                }
                Err(err_msg) => {
                    let updated = store::update_task(
                        &bg_state.db,
                        &bg_id,
                        UpdateOrchTaskParams {
                            status: Some(OrchTaskStatus::Completed),
                            merge_in_progress: Some(false),
                            merge_push_error: Some(Some(err_msg.clone())),
                            acknowledged_at: Some(None),
                            ..Default::default()
                        },
                    )
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| {
                        let mut t = task_pushing.clone();
                        t.status = OrchTaskStatus::Completed;
                        t.merge_in_progress = false;
                        t.merge_push_error = Some(err_msg.clone());
                        t.acknowledged_at = None;
                        t
                    });
                    let merge_result = MergeWorktreeResult {
                        merged: true,
                        noop: true,
                        base_branch: fallback_base,
                        source_branch,
                        merge_commit: None,
                        auto_committed: false,
                        cleaned_worktree: worktree_empty,
                        worktree_kept: None,
                        strategy_used: Some("retry_push".to_string()),
                        stashed_primary: false,
                        stash_restored: false,
                        stash_ref: None,
                        wip_commit: None,
                        warning: None,
                        synced_from_origin: false,
                        pushed_to_origin: false,
                        remote_name: Some("origin".to_string()),
                        push_error: Some(err_msg),
                    };
                    drop(_active_merge_guard);
                    drop(merge_guard);
                    bg_state.orchestrator.publish_event(
                        &bg_state,
                        OrchEvent::TaskUpdated {
                            task: updated.clone(),
                        },
                    );
                    let _ = done_tx.send((updated, merge_result));
                }
            }
        });

        return match done_rx.await {
            Ok((updated, merge_res)) => Json(json!({
                "queued": false,
                "task": updated,
                "merge": merge_res,
            }))
            .into_response(),
            Err(_) => err_resp(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Retry push task terminated unexpectedly",
            ),
        };
    }

    if task.merged_at.is_some()
        && task
            .merge_push_error
            .as_deref()
            .map(str::trim)
            .is_none_or(|s| s.is_empty())
    {
        let base_branch = resolve_task_base_branch_hint(&state, &task)
            .unwrap_or_else(|| "main".to_string());
        let source_branch = task.branch.clone().unwrap_or_default();
        return Json(json!({
            "queued": false,
            "task": task,
            "merge": MergeWorktreeResult {
                merged: true,
                noop: true,
                base_branch,
                source_branch,
                merge_commit: None,
                auto_committed: false,
                cleaned_worktree: worktree_empty,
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
            },
        }))
        .into_response();
    }

    let Some(wt_branch) = task
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Task does not have a worktree branch to merge",
        );
    };
    let Some(repo_dir) = resolve_task_primary_repo_dir(&state, &task) else {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Cannot locate primary repository directory for this task",
        );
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
            return err_resp(
                StatusCode::BAD_REQUEST,
                "Task does not have an active worktree to merge",
            );
        }
    };

    if merge_body.strategy == MergeTaskStrategy::RebaseInThread {
        let target_base = resolve_task_merge_base(&state, &task, &repo_dir).await;
        let base_hint = Some(target_base.clone());
        if state.orchestrator.is_task_busy(&id).await {
            let msg =
                "Task is currently running — wait for it to finish or cancel it before rebasing"
                    .to_string();
            return blocker_err_resp(
                StatusCode::CONFLICT,
                msg.clone(),
                MergeBlockerInfo {
                    code: MergeBlockerCode::TaskRunning,
                    summary: msg,
                    primary_branch: None,
                    base_branch: base_hint,
                    source_branch: task.branch.clone(),
                    in_progress_op: None,
                    files: vec![],
                    total_files: 0,
                    suggested_strategies: vec![],
                    checks: None,
                },
            );
        }
        let is_remote = task
            .node_id
            .as_deref()
            .is_some_and(|n| !n.trim().is_empty());
        if is_remote {
            if let Err(err) =
                prepare_merge_worktree(&state, &task, &repo_dir, &wt_path_str, &wt_branch).await
            {
                return err_resp(StatusCode::INTERNAL_SERVER_ERROR, err);
            }
        } else {
            let resolved_wt = if !wt_path_str.is_empty() && FsPath::new(&wt_path_str).is_dir() {
                PathBuf::from(&wt_path_str)
            } else {
                prepare_merge_worktree(&state, &task, &repo_dir, &wt_path_str, &wt_branch)
                    .await
                    .unwrap_or_else(|_| PathBuf::from(&wt_path_str))
            };
            if !resolved_wt.is_dir() {
                let msg = format!("Worktree directory no longer exists: {wt_path_str}");
                return blocker_err_resp(
                    StatusCode::CONFLICT,
                    msg.clone(),
                    MergeBlockerInfo {
                        code: MergeBlockerCode::WorktreeMissing,
                        summary: msg,
                        primary_branch: None,
                        base_branch: base_hint,
                        source_branch: Some(wt_branch.clone()),
                        in_progress_op: None,
                        files: vec![],
                        total_files: 0,
                        suggested_strategies: vec![],
                        checks: None,
                    },
                );
            }
        }
        let task = store::get_task(&state.db, &id)
            .ok()
            .flatten()
            .unwrap_or(task);
        if let Some(after) = merge_body.after_resolve {
            let request = ResolutionRequest {
                after,
                attempts: 1,
                original_summary: summary_without_resolution_note(&task.latest_summary).to_string(),
                known_files: task
                    .merge_blocker
                    .as_ref()
                    .map(|b| b.files.iter().map(|f| f.path.clone()).collect::<Vec<_>>())
                    .filter(|files| !files.is_empty())
                    .unwrap_or(merge_body.conflict_files),
            };
            return match start_conflict_resolution(state, task, request).await {
                Ok(updated) => Json(json!({
                    "task": updated,
                    "merge": null,
                    "rebased_in_thread": true,
                }))
                .into_response(),
                Err(e) => err_resp(super::tasks::turn_start_error_status(&e), e),
            };
        }
        let files_clean: Vec<String> = merge_body
            .conflict_files
            .into_iter()
            .map(|f| f.trim().to_string())
            .filter(|f| !f.is_empty())
            .take(12)
            .collect();
        let files_clause = if files_clean.is_empty() {
            String::new()
        } else {
            format!(" in: {}", files_clean.join(", "))
        };
        let prompt = format!(
            "Merging this worktree branch (`{wt_branch}`) into `{target_base}` hit merge conflicts{files_clause}.\n\n\
            Please update this worktree onto the latest `{target_base}` and resolve the conflicts cleanly:\n\
            1. Commit any uncommitted changes in this worktree first so nothing is lost.\n\
            2. Run `git rebase {target_base}` (or `git merge {target_base}` if rebase is unsuitable) inside this worktree and resolve all conflicts while preserving both `{target_base}`'s recent changes and this task's work.\n\
            3. Run the relevant build/lint/test checks to verify everything passes.\n\
            4. When clean and ready to merge, call `task_complete` with a short summary of how the conflicts were resolved."
        );
        let started = match super::super::ticket_manager::unplaced_on_hub(&state, &id).await {
            Ok(Some(unplaced)) => {
                super::super::ticket_manager::place_follow_up(
                    &state,
                    &unplaced,
                    &prompt,
                    Vec::new(),
                )
                .await
            }
            Ok(None) => spawn_task_turn_with_attachments(state, id, prompt, Vec::new()).await,
            Err(e) => Err(e),
        };
        return match started {
            Ok(updated) => Json(json!({
                "task": updated,
                "merge": null,
                "rebased_in_thread": true,
            }))
            .into_response(),
            Err(e) => err_resp(super::tasks::turn_start_error_status(&e), e),
        };
    }

    if merge_body.strategy == MergeTaskStrategy::FixChecks {
        if state.orchestrator.is_task_busy(&id).await {
            return still_working_resp();
        }
        return detached(async move {
            match merge_gate::start_fix(&state, &task, 1).await {
                Ok(updated) => Json(json!({ "queued": true, "task": updated, "merge": null }))
                    .into_response(),
                Err(e) => err_resp(StatusCode::CONFLICT, e),
            }
        })
        .await;
    }

    let git_strategy = match merge_body.strategy {
        MergeTaskStrategy::Default => MergeStrategy::Default,
        MergeTaskStrategy::StashAndMerge => MergeStrategy::StashAndMerge,
        MergeTaskStrategy::CommitWipAndMerge => MergeStrategy::CommitWipAndMerge,
        MergeTaskStrategy::RebaseInThread
        | MergeTaskStrategy::RetryPush
        | MergeTaskStrategy::FixChecks => unreachable!(),
    };

    // Never queue or execute a merge while the thread is paused on a decision/permission/approval.
    let has_pending_decision =
        store::count_pending_decisions_for_task(&state.db, &id).unwrap_or(0) > 0;
    let has_pending_gate = has_remaining_pending_gates(&state, &id).await;
    if matches!(
        task.status,
        OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval
    ) || has_pending_decision
        || has_pending_gate
    {
        return err_resp(
            StatusCode::CONFLICT,
            "Thread has a pending decision or approval — resolve it before merging",
        );
    }

    if merge_body.ship_now {
        if state.orchestrator.is_task_busy(&id).await || task.status == OrchTaskStatus::Running {
            return still_working_resp();
        }
        if task.status == OrchTaskStatus::Testing {
            return ship_testing_task(
                state,
                task,
                repo_dir,
                PathBuf::from(wt_path_str),
                wt_branch,
                git_strategy,
                merge_body.wip_commit_message,
            )
            .await;
        }
    }

    // Queue the merge while the thread has a turn open, including its final checks.
    let task_busy = state.orchestrator.is_task_active(&id).await
        || matches!(
            task.status,
            OrchTaskStatus::Running | OrchTaskStatus::Testing
        );
    if task_busy {
        let mut updated = match queue_merge(
            &state,
            &id,
            git_strategy,
            merge_body.wip_commit_message,
            None,
        )
        .await
        {
            Ok(t) => t,
            Err(resp) => return resp,
        };

        // The turn may have finished between the busy check and the write.
        if !state.orchestrator.is_task_active(&id).await {
            match store::get_task(&state.db, &id) {
                Ok(Some(fresh))
                    if fresh.merge_queued
                        && matches!(
                            fresh.status,
                            OrchTaskStatus::Testing
                                | OrchTaskStatus::Completed
                                | OrchTaskStatus::ReadyToShip
                        ) =>
                {
                    match settle_finished_task(&state, &id, None).await {
                        Ok(Some(settled)) => updated = settled,
                        Ok(None) => {}
                        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
                    }
                }
                Ok(_) => {}
                Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
            }
        }

        return queued_resp(updated);
    }

    detached(async move {
        let task = if merge_body.override_checks {
            match merge_gate::override_check(&state, &task).await {
                Ok(task) => task,
                Err(e) => return err_resp(StatusCode::CONFLICT, e),
            }
        } else {
            task
        };
        merge_now(
            state,
            task,
            repo_dir,
            PathBuf::from(wt_path_str),
            wt_branch,
            git_strategy,
            merge_body.wip_commit_message,
            None,
        )
        .await
    })
    .await
}


pub(super) async fn api_accept_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let accept_body: AcceptTaskBody =
        if body.is_empty() || body.iter().all(|b| b.is_ascii_whitespace()) {
            AcceptTaskBody::default()
        } else {
            match serde_json::from_slice(&body) {
                Ok(parsed) => parsed,
                Err(e) => {
                    return err_resp(
                        StatusCode::BAD_REQUEST,
                        format!("Invalid accept request body: {e}"),
                    )
                }
            }
        };

    // Detached so a client disconnect cannot interrupt worktree removal or leave the card open.
    // The merge claim keeps merges and new turns off the worktree meanwhile.
    let handle = tokio::spawn(async move {
        match machine_runs::is_run(&state.db, &id) {
            Ok(true) => {
                return match machine_runs::close(&state, &id).await {
                    Ok(task) => {
                        Json(json!({ "task": task, "cleaned_worktree": false })).into_response()
                    }
                    Err((status, msg)) => err_resp(status, msg),
                };
            }
            Ok(false) => {}
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        }
        let Some(active_merge_guard) = state.orchestrator.claim_active_merge(&id) else {
            return err_resp(StatusCode::CONFLICT, "Thread is merging");
        };
        let resp = accept_claimed_task(&state, &id, accept_body.close_unmerged).await;
        drop(active_merge_guard);
        // A refusal must not leave a thread whose turn has ended stuck in `testing`.
        if !resp.status().is_success() {
            if let Ok(Some(task)) = store::get_task(&state.db, &id) {
                if task.status == OrchTaskStatus::Testing {
                    if let Err(e) = settle_finished_task(&state, &id, None).await {
                        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
                    }
                }
            }
        }
        resp
    });
    handle.await.unwrap_or_else(|_| {
        err_resp(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Accept task terminated unexpectedly",
        )
    })
}

