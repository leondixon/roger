//! Threads the user put on hold until other threads are settled. A blocked thread keeps its real
//! status, so the same card comes back; here is what holding it and letting it go lead to.

use super::bus::has_remaining_pending_gates;
use super::routes::{
    cancel_queued_merge_impl, resolve_task_merge_base, resolve_task_primary_repo_dir,
    DEFAULT_RESUME_PROMPT,
};
use super::runner::continue_task_turn;
use super::settle::has_unmerged_changes;
use super::store::{self, UpdateOrchTaskParams};
use super::ticket_manager::start_held_or_wait;
use super::types::{
    compact_single_line, AfterResolve, OrchEvent, OrchTask, OrchTaskBlocker, OrchTaskStatus,
};
use super::waits::{self, WaitRule, WaitRule::Settled};
use crate::state::AppState;
use crate::workspace::git_diff;
use axum::http::StatusCode;
use roger_protocol::ThreadProposalBlocker;
use std::collections::HashSet;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;

type BlockError = (StatusCode, String);

const MAX_RESULT_CHARS: usize = 400;

fn internal(e: String) -> BlockError {
    (StatusCode::INTERNAL_SERVER_ERROR, e)
}

fn load(state: &AppState, task_id: &str) -> Result<OrchTask, BlockError> {
    store::get_task(&state.db, task_id)
        .map_err(internal)?
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("Thread '{task_id}' not found")))
}

async fn is_merging(state: &AppState, task: &OrchTask) -> bool {
    task.status == OrchTaskStatus::Shipping
        || task.merge_in_progress
        || state.orchestrator.is_merge_active(&task.id).await
}

fn publish(state: &AppState, task: OrchTask) {
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task });
}

fn publish_current(state: &AppState, task_id: &str) {
    match store::get_task(&state.db, task_id) {
        Ok(Some(task)) => publish(state, task),
        Ok(None) => {}
        Err(e) => eprintln!("[orchestrator] cannot reload {task_id}: {e}"),
    }
}

/// Why a thread cannot act now, for the calls that would start or merge its work.
pub fn refusal(task: &OrchTask) -> Option<String> {
    let waiting: Vec<_> = task.waiting_for().collect();
    let first = waiting.first()?;
    let more = match waiting.len() - 1 {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    let all_linear = waiting.iter().all(|b| b.is_linear());
    let any_linear = waiting.iter().any(|b| b.is_linear());
    let condition = if waiting.iter().all(|b| b.require_merge) {
        "It can act once each is merged (or use Start anyway)."
    } else if all_linear {
        "It can act once each is completed or canceled in Linear (or use Start anyway)."
    } else if any_linear {
        "It can act once each blocker is settled (or use Start anyway)."
    } else {
        "It can act once each is merged, closed, cancelled or discarded."
    };
    Some(format!(
        "This thread is blocked by “{}”{more}. {condition}",
        first.title
    ))
}

/// Cleans up the requested IDs and refuses threads that cannot be waited for, before anything is
/// created for the blocked thread.
pub async fn check(state: &AppState, blocker_ids: &[String]) -> Result<Vec<String>, BlockError> {
    let mut seen = HashSet::new();
    let ids: Vec<String> = blocker_ids
        .iter()
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty() && seen.insert(id.clone()))
        .collect();
    if ids.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "Name at least one thread to wait for".to_string(),
        ));
    }
    for id in &ids {
        let blocker = load(state, id)?;
        if is_merging(state, &blocker).await {
            return Err((
                StatusCode::CONFLICT,
                format!("“{}” is merging right now", blocker.title),
            ));
        }
        if let Some(outcome) = blocker.settled_as() {
            return Err((
                StatusCode::CONFLICT,
                format!("“{}” is already {outcome}, so there is nothing to wait for", blocker.title),
            ));
        }
    }
    Ok(ids)
}

/// Puts a thread on hold until every given thread is settled, or changes nothing. A turn that is
/// already running finishes first.
pub async fn block(
    state: &AppState,
    task_id: &str,
    blocker_ids: &[String],
    note: Option<&str>,
) -> Result<OrchTask, BlockError> {
    let task = load(state, task_id)?;
    if is_merging(state, &task).await {
        return Err((
            StatusCode::CONFLICT,
            format!("“{}” is merging, so it can't be put on hold", task.title),
        ));
    }
    if task.status == OrchTaskStatus::Failed || task.settled_as().is_some() {
        return Err((
            StatusCode::CONFLICT,
            format!("“{}” has already ended, so it can't be put on hold", task.title),
        ));
    }
    // why: Its parent would count the pause as finished and present without it.
    if task.parent_task_id.is_some() {
        return Err((
            StatusCode::CONFLICT,
            format!("“{}” is a sub-thread. Put its parent thread on hold instead", task.title),
        ));
    }
    let ids = check(state, blocker_ids).await?;
    // why: One wait per pair of threads: this would replace the wait for its result.
    if store::list_subthreads(&state.db, task_id)
        .map_err(internal)?
        .iter()
        .any(|sub| ids.contains(&sub.id))
    {
        return Err((
            StatusCode::CONFLICT,
            format!("“{}” already waits for its own sub-threads", task.title),
        ));
    }
    let note = note.map(str::trim).filter(|n| !n.is_empty());
    let is_new_hold = !task.is_blocked();

    waits::add_waits(&state.db, task_id, &ids, Settled).map_err(|e| (StatusCode::CONFLICT, e))?;
    if is_new_hold {
        waits::clear_released_holds(&state.db, task_id).map_err(internal)?;
    }
    let kept_note = task.block_note.as_deref().filter(|_| !is_new_hold);
    let note = match (kept_note, note) {
        (Some(kept), Some(note)) => Some(format!("{kept}\n{note}")),
        (kept, note) => note.or(kept).map(str::to_string),
    };
    store::set_block_note(&state.db, task_id, note.as_deref()).map_err(internal)?;

    let merges_later = task.merge_queued
        || task
            .conflict_resolution
            .as_ref()
            .is_some_and(|r| r.mode == AfterResolve::Merge);
    if merges_later {
        cancel_queued_merge_impl(state, task_id)
            .await
            .map_err(internal)?;
    }
    let blocked = load(state, task_id)?;
    publish(state, blocked.clone());
    Ok(blocked)
}

pub async fn block_linear(
    state: &AppState,
    task_id: &str,
    linear_blockers: &[(String, String)],
    note: Option<&str>,
) -> Result<OrchTask, BlockError> {
    let task = load(state, task_id)?;
    if is_merging(state, &task).await {
        return Err((
            StatusCode::CONFLICT,
            format!("“{}” is merging, so it can't be put on hold", task.title),
        ));
    }
    if task.status == OrchTaskStatus::Failed || task.settled_as().is_some() {
        return Err((
            StatusCode::CONFLICT,
            format!("“{}” has already ended, so it can't be put on hold", task.title),
        ));
    }
    if task.parent_task_id.is_some() {
        return Err((
            StatusCode::CONFLICT,
            format!("“{}” is a sub-thread. Put its parent thread on hold instead", task.title),
        ));
    }
    if linear_blockers.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "Name at least one Linear issue to wait for".to_string(),
        ));
    }
    let note = note.map(str::trim).filter(|n| !n.is_empty());
    let is_new_hold = !task.is_blocked();

    waits::add_linear_waits(&state.db, task_id, linear_blockers)
        .map_err(|e| (StatusCode::CONFLICT, e))?;
    if is_new_hold {
        waits::clear_released_holds(&state.db, task_id).map_err(internal)?;
    }
    let kept_note = task.block_note.as_deref().filter(|_| !is_new_hold);
    let note = match (kept_note, note) {
        (Some(kept), Some(note)) => Some(format!("{kept}\n{note}")),
        (kept, note) => note.or(kept).map(str::to_string),
    };
    store::set_block_note(&state.db, task_id, note.as_deref()).map_err(internal)?;

    let merges_later = task.merge_queued
        || task
            .conflict_resolution
            .as_ref()
            .is_some_and(|r| r.mode == AfterResolve::Merge);
    if merges_later {
        cancel_queued_merge_impl(state, task_id)
            .await
            .map_err(internal)?;
    }
    let blocked = load(state, task_id)?;
    publish(state, blocked.clone());
    Ok(blocked)
}

pub fn hold_until_merged(
    state: &AppState,
    task_id: &str,
    blockers: &[ThreadProposalBlocker],
) -> Result<OrchTask, String> {
    let waits: Vec<(String, String)> = blockers
        .iter()
        .map(|b| (b.id.clone(), b.title.clone()))
        .collect();
    waits::add_merge_waits(&state.db, task_id, &waits)?;
    // why: A blocker may have merged since it was checked, and nothing else would report it again.
    for blocker in blockers {
        settle(state, &blocker.id);
    }
    let task = store::get_task(&state.db, task_id)?
        .ok_or_else(|| format!("Thread '{task_id}' not found"))?;
    Ok(task)
}

/// The worker put its own thread on hold, so its turn is over. A card it already asked for stays.
pub async fn pause_own_turn(state: &AppState, task: OrchTask) -> Result<OrchTask, String> {
    if !matches!(
        task.status,
        OrchTaskStatus::Running | OrchTaskStatus::NeedsApproval
    ) {
        return Ok(task);
    }
    let paused = store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Paused),
            current_activity: Some(None),
            ..Default::default()
        },
    )?
    .ok_or_else(|| format!("Thread '{}' not found", task.id))?;
    state.orchestrator.mark_turn_handed_back(&task.id).await;
    publish(state, paused.clone());
    // The last blocker may have ended while the turn still counted as running.
    if !paused.is_blocked() {
        release(state, &task.id);
    }
    Ok(paused)
}

/// Stops waiting for the given threads, or for all of them.
pub fn unblock(
    state: &AppState,
    task_id: &str,
    blocker_ids: Option<&[String]>,
) -> Result<OrchTask, BlockError> {
    load(state, task_id)?;
    let mut released = false;
    match blocker_ids {
        None => {
            released = waits::remove_hold_waits(&state.db, task_id, None).map_err(internal)?;
        }
        Some(ids) => {
            for id in ids {
                released |= waits::remove_hold_waits(&state.db, task_id, Some(id.trim()))
                    .map_err(internal)?;
            }
        }
    }
    let task = load(state, task_id)?;
    publish(state, task.clone());
    if released {
        release(state, task_id);
    }
    Ok(task)
}

/// Call after a thread was merged, closed, cancelled or deleted: releases what waited for it, and
/// ends its own hold. Does nothing while the thread still counts as open.
pub fn settle(state: &AppState, task_id: &str) {
    if let Err(e) = try_settle(state, task_id) {
        eprintln!("[orchestrator] cannot release the threads waiting for {task_id}: {e}");
    }
}

fn try_settle(state: &AppState, task_id: &str) -> Result<(), String> {
    let task = store::get_task(&state.db, task_id)?;
    let settled_outcome = if let Some(task) = &task {
        let Some(outcome) = task.settled_as() else {
            return Ok(());
        };
        if !task.blocked_by.is_empty() || task.block_note.is_some() {
            waits::remove_hold_waits(&state.db, task_id, None)?;
            forget_hold(state, task_id)?;
            publish_current(state, task_id);
        }
        Some(outcome)
    } else {
        None
    };
    if settled_outcome != Some("merged") {
        let autofix_waiting = waits::waits_on(&state.db, task_id, WaitRule::AutofixMerged)?;
        if !autofix_waiting.is_empty() {
            waits::mark_done(&state.db, task_id, WaitRule::AutofixMerged)?;
            for wait in &autofix_waiting {
                publish_current(state, &wait.task_id);
            }
        }
    }
    let base_fixed_waiting = waits::waits_on(&state.db, task_id, WaitRule::BaseFixed)?;
    if !base_fixed_waiting.is_empty() {
        let released_base = waits::mark_done(&state.db, task_id, WaitRule::BaseFixed)?;
        if settled_outcome == Some("merged") {
            for tid in released_base {
                let Ok(Some(waiting_task)) = store::get_task(&state.db, &tid) else {
                    continue;
                };
                let held_for_broken_base = waiting_task
                    .merge_blocker
                    .as_ref()
                    .is_some_and(|b| b.code == git_diff::MergeBlockerCode::BaseBranchBroken);
                if held_for_broken_base && waiting_task.merged_at.is_none() {
                    let now = store::now_rfc3339();
                    if let Ok(Some(requeued)) = store::update_task(
                        &state.db,
                        &tid,
                        UpdateOrchTaskParams {
                            status: Some(OrchTaskStatus::Shipping),
                            merge_queued: Some(true),
                            merge_queued_at: Some(Some(now)),
                            merge_blocker: Some(None),
                            current_activity: Some(Some(
                                "Base branch fixed; re-queued for merge".to_string(),
                            )),
                            ..Default::default()
                        },
                    ) {
                        publish(state, requeued);
                        let st = state.clone();
                        let id_clone = tid.clone();
                        tokio::spawn(async move {
                            super::merging::maybe_run_queued_merge(st, id_clone).await;
                        });
                    }
                }
            }
        } else {
            for wait in &base_fixed_waiting {
                publish_current(state, &wait.task_id);
            }
        }
    }
    let linear_key = task
        .as_ref()
        .and_then(|t| super::linear_blockers::linear_work_key(t.work_key.as_deref()));
    let waiting = waits::waits_on(&state.db, task_id, Settled)?;
    let free = waits::mark_done(&state.db, task_id, Settled)?;
    for wait in &waiting {
        publish_current(state, &wait.task_id);
    }
    if let (Some(ref key), Some("merged")) = (&linear_key, settled_outcome) {
        let (affected, linear_free) =
            waits::release_linear_waits_for_key(&state.db, key, "merged")?;
        for tid in affected {
            publish_current(state, &tid);
        }
        let mut released = HashSet::new();
        for tid in free.into_iter().chain(linear_free) {
            if released.insert(tid.clone()) {
                release(state, &tid);
            }
        }
        return Ok(());
    }
    if matches!(settled_outcome, Some("cancelled") | None) {
        let mut deferred = Vec::new();
        let mut immediate = Vec::new();
        for id in free {
            let has_linear_key = store::get_task(&state.db, &id)?
                .and_then(|t| super::linear_blockers::linear_work_key(t.work_key.as_deref()))
                .is_some();
            if has_linear_key {
                deferred.push(id);
            } else {
                immediate.push(id);
            }
        }
        for id in immediate {
            release(state, &id);
        }
        if !deferred.is_empty() {
            let state = state.clone();
            tokio::spawn(async move {
                super::linear_blockers::recheck_after_cancel(&state, &deferred).await;
            });
        }
        return Ok(());
    }
    for id in free {
        release(state, &id);
    }
    Ok(())
}

/// Drops what a finished hold left behind.
pub fn forget_hold(state: &AppState, task_id: &str) -> Result<(), String> {
    waits::clear_released_holds(&state.db, task_id)?;
    store::clear_hold(&state.db, task_id)
}

/// Catches threads that ended without a report here, such as in a crash. After a restart it also
/// starts released threads that had not started yet.
pub async fn sweep(state: &AppState, after_restart: bool) {
    let unstarted: Vec<String> = if after_restart {
        store::list_tasks_here(&state.db)
            .unwrap_or_else(|e| {
                eprintln!("[orchestrator] cannot look for released threads: {e}");
                Vec::new()
            })
            .into_iter()
            .filter(|t| !t.blocked_by.is_empty() && !t.is_blocked() && starts_by_itself(t))
            .map(|t| t.id)
            .collect()
    } else {
        Vec::new()
    };
    match waits::open_waits(&state.db, Settled) {
        Ok(open) => {
            let blockers: HashSet<String> = open.into_iter().map(|w| w.waits_for_id).collect();
            for id in blockers {
                settle(state, &id);
            }
        }
        Err(e) => eprintln!("[orchestrator] cannot look for blocked threads: {e}"),
    }
    match waits::open_waits(&state.db, WaitRule::AutofixMerged) {
        Ok(open) => {
            let targets: HashSet<String> = open.into_iter().map(|w| w.waits_for_id).collect();
            for id in targets {
                settle(state, &id);
            }
        }
        Err(e) => eprintln!("[orchestrator] cannot look for autofix waits: {e}"),
    }
    match waits::open_waits(&state.db, WaitRule::BaseFixed) {
        Ok(open) => {
            let targets: HashSet<String> = open.into_iter().map(|w| w.waits_for_id).collect();
            for id in targets {
                settle(state, &id);
            }
        }
        Err(e) => eprintln!("[orchestrator] cannot look for base-fixed waits: {e}"),
    }
    for id in unstarted {
        release(state, &id);
    }
}

fn starts_by_itself(task: &OrchTask) -> bool {
    matches!(task.status, OrchTaskStatus::Queued | OrchTaskStatus::Paused)
}

/// A thread waiting on a card just gets it back. One that was cut short, or never started, starts.
pub fn release(state: &AppState, task_id: &str) {
    let state = state.clone();
    let task_id = task_id.to_string();
    tokio::spawn(async move {
        if let Err(e) = run_release(&state, &task_id).await {
            eprintln!("[orchestrator] could not start {task_id} after unblocking: {e}");
            let paused = store::update_task(
                &state.db,
                &task_id,
                UpdateOrchTaskParams {
                    status: Some(OrchTaskStatus::Paused),
                    current_activity: Some(Some(format!("Could not start after unblocking: {e}"))),
                    ..Default::default()
                },
            );
            match paused {
                Ok(Some(task)) => publish(&state, task),
                Ok(None) => {}
                Err(e) => eprintln!("[orchestrator] failed to pause {task_id}: {e}"),
            }
        }
    });
}

/// Boxed because the turn it starts can in turn release other threads.
fn run_release<'a>(
    state: &'a AppState,
    task_id: &'a str,
) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
    Box::pin(async move {
        let Some(task) = store::get_task(&state.db, task_id)? else {
            return Ok(());
        };
        // why: its own Mac releases it too, and only that one may start it.
        if super::home::must_run_here(&state.db, task_id).is_err() {
            return Ok(());
        }
        // A turn that was running when the thread was blocked carries on and leaves its own card.
        if task.blocked_by.is_empty()
            || task.is_blocked()
            || state.orchestrator.is_task_busy(task_id).await
        {
            return Ok(());
        }
        if let Err(e) = catch_up_with_base(state, &task).await {
            eprintln!("[orchestrator] could not move {task_id} to its latest base branch: {e}");
        }
        // why: Its sub-threads start its next turn, once all of them have finished.
        if super::subthreads::is_waiting(&state.db, task_id)? {
            return super::subthreads::check(state, task_id).await;
        }
        if task.autonomy_mode.is_autonomous() && task.status == OrchTaskStatus::NeedsDecision {
            let (_, resolved_ids) =
                super::routes::auto_resolve_pending_decisions_for_task(state, &task)
                    .await
                    .map_err(|(_, e)| e)?;
            if !resolved_ids.is_empty() {
                return Ok(());
            }
        }
        if !starts_by_itself(&task)
            || store::count_pending_decisions_for_task(&state.db, task_id)? > 0
            || has_remaining_pending_gates(state, task_id).await
        {
            return Ok(());
        }
        let _starts = state.orchestrator.lock_starts().await;
        let held = store::queued_start(&state.db, task_id)?;
        let unplaced_on_hub = task.node_id.is_none() && super::nodes::hub_keeps_off(state, &task);
        let held = match held {
            None if unplaced_on_hub => {
                let start = store::QueuedStart {
                    attachments: Vec::new(),
                    restart_resume: false,
                    held: None,
                };
                store::set_queued_start(&state.db, task_id, &start)?;
                Some(start)
            }
            held => held,
        };
        if let Some(start) = held {
            return match start_held_or_wait(state, &task, &start).await {
                Err(e) if !e.contains("already running") => Err(e),
                _ => Ok(()),
            };
        }
        let settings = state.db.get_settings().unwrap_or_default();
        if let Err(reason) = state.compute.evaluate_admission(
            &settings,
            super::turbo::running_here(state),
            false,
        ) {
            store::update_task(
                &state.db,
                &task.id,
                UpdateOrchTaskParams {
                    status: Some(OrchTaskStatus::Queued),
                    current_activity: Some(None),
                    ..Default::default()
                },
            )?;
            store::set_queue_reason(&state.db, &task.id, Some(&reason))?;
            publish_current(state, &task.id);
            return Ok(());
        }
        store::set_queue_reason(&state.db, &task.id, None)?;
        state.compute.record_spawn();
        match continue_task_turn(
            state.clone(),
            task_id.to_string(),
            DEFAULT_RESUME_PROMPT.to_string(),
            Vec::new(),
        )
        .await
        {
            Err(e) if !e.contains("already running") => Err(e),
            _ => Ok(()),
        }
    })
}

/// The folder and base branch of a thread that has a worktree.
async fn worktree_and_base(state: &AppState, task: &OrchTask) -> Option<(String, String)> {
    let worktree = task.worktree_path.as_deref().map(str::trim)?;
    if worktree.is_empty() || !Path::new(worktree).is_dir() {
        return None;
    }
    let repo_dir = resolve_task_primary_repo_dir(state, task)?;
    let base = resolve_task_merge_base(state, task, &repo_dir).await;
    Some((worktree.to_string(), base))
}

/// Only an unchanged worktree moves; work in progress is left for the agent to rebase.
async fn catch_up_with_base(state: &AppState, task: &OrchTask) -> Result<(), String> {
    let Some((worktree, base)) = worktree_and_base(state, task).await else {
        return Ok(());
    };
    if has_unmerged_changes(state, task).await {
        return Ok(());
    }
    git_diff::fast_forward_worktree(Path::new(&worktree), &base).await
}

fn describe_outcome(blocker: &OrchTaskBlocker) -> &'static str {
    if blocker.is_linear() {
        return match blocker.outcome.as_deref() {
            Some("completed") => "completed in Linear",
            Some("canceled") | Some("cancelled") => "canceled in Linear",
            Some("merged") => "merged in Roger",
            Some("removed") => "blocker removed in Linear",
            _ => "no longer waited for, and possibly still open in Linear",
        };
    }
    match blocker.outcome.as_deref() {
        Some("merged") => "merged",
        Some("closed") => "closed by the user without a merge",
        Some("cancelled") => "cancelled",
        Some("discarded") => "discarded by the user, along with its work",
        _ => "no longer waited for, and possibly still open",
    }
}

/// What a thread needs to know on its first turn after a hold; `None` when it was not on hold.
pub async fn prompt_section(state: &AppState, task: &OrchTask) -> Result<Option<String>, String> {
    if task.blocked_by.is_empty() {
        return Ok(None);
    }
    let mut lines = vec![
        "## Threads this one waited for".to_string(),
        "This thread was on hold until these threads ended:".to_string(),
    ];
    for blocker in &task.blocked_by {
        lines.push(format!(
            "- “{}” (`{}`): {}",
            blocker.title,
            blocker.task_id,
            describe_outcome(blocker)
        ));
        let summary = if blocker.is_linear() {
            None
        } else {
            store::get_task(&state.db, &blocker.task_id)?
                .map(|t| compact_single_line(&t.latest_summary, MAX_RESULT_CHARS))
                .filter(|s| !s.is_empty())
        };
        if let Some(summary) = summary {
            lines.push(format!("  Result: {summary}"));
        }
    }
    if let Some(note) = &task.block_note {
        lines.push(format!("\nNote left when it was put on hold:\n{note}"));
    }
    let merged = task
        .blocked_by
        .iter()
        .any(|b| b.outcome.as_deref() == Some("merged"));
    if merged {
        if let Some((worktree, base)) = worktree_and_base(state, task).await {
            if !git_diff::contains_commit(Path::new(&worktree), &base).await? {
                lines.push(format!(
                    "\nBefore you continue: the merged work is on `{base}` but not in this worktree. If you may edit files at this stage, commit any pending changes and run `git rebase {base}`. Otherwise read it with `git show {base}:<path>`."
                ));
            }
        }
    }
    Ok(Some(lines.join("\n")))
}
