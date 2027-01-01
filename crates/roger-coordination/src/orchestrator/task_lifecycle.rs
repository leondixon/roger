#[cfg(feature = "desktop")]
use super::artifact_side_chat;
use super::blockers;
use super::bus::has_remaining_pending_gates;
use super::decisions::end_dismissed_task;
use super::handoff;
use super::linear_blockers;
use super::merging::{resolve_task_primary_repo_dir, without_auto_merge};
use super::plan_replies;
#[cfg(feature = "desktop")]
use super::plan_side_chat;
use super::runner::ensure_task_worktree;
use super::settle::{
    resume_shipping, settle_finished_task, settle_interrupted_checks, settle_legacy_completed,
    status_without_merge,
};
use super::store::{self, CreateOrchTaskParams, UpdateOrchTaskParams};
use super::subthreads;
use super::types::{
    cap_text, compact_single_line, LoopPhase, LoopStopReason, OrchEvent, OrchLoopConfig,
    OrchLoopState, OrchTask, OrchTaskStatus,
};
use crate::state::AppState;
use crate::events::ServerEvent;
use crate::models::Attachment;
use crate::workspace::git_diff;
use axum::http::StatusCode;
use serde::{Deserialize, Deserializer};
use serde_json::json;
use std::collections::HashSet;
use std::future::Future;
use std::path::{Path as FsPath, PathBuf};
use std::time::Duration;

fn deserialize_optional_nullable_string<'de, D>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(Some)
}


#[derive(Debug, Deserialize)]
pub(super) struct SpawnFollowupTaskBody {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub action_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_nullable_string")]
    pub project_id: Option<Option<String>>,
    #[serde(default)]
    pub repo_id: Option<String>,
    #[serde(default)]
    pub source_task_ids: Vec<String>,
    /// Titles of the other items being started from the same card.
    #[serde(default)]
    pub sibling_titles: Vec<String>,
    #[serde(default)]
    pub start_in_plan_mode: Option<bool>,
    #[serde(default)]
    pub work_type: Option<String>,
    #[serde(default)]
    pub routing_slot: Option<super::types::RoutingSlot>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub requested_node_id: Option<String>,
}


pub(super) fn spawn_background_repo_reindex(state: &AppState, project_id: Option<&str>) {
    let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let Ok(Some(project)) = state.db.get_project(pid) else {
        return;
    };
    let trimmed = project.path.trim().to_string();
    if trimmed.is_empty() {
        return;
    }
    let state_clone = state.clone();
    tokio::spawn(async move {
        let pid = project.id.clone();
        let name = project.name.clone();
        let path = PathBuf::from(trimmed);
        let built = tokio::task::spawn_blocking(move || {
            crate::workspace::repo_index::build_repo_index(&pid, &name, &path)
        })
        .await;
        if let Ok(Ok(index)) = built {
            if state_clone.db.upsert_repo_index(&index).is_ok() {
                state_clone
                    .events
                    .publish(ServerEvent::RepoIndexUpdated(index));
            }
        }
    });
}


pub(super) async fn collect_live_task_activity(
    state: &AppState,
    tasks: &[OrchTask],
) -> serde_json::Value {
    let transcripts = state.orchestrator.snapshot_live_transcripts().await;
    let mut map = serde_json::Map::new();

    // Collect worktree paths for running/attention tasks so we can inspect git modified & added files.
    let worktree_targets: Vec<(String, PathBuf, Option<String>)> = tasks
        .iter()
        .filter(|t| {
            matches!(
                t.status,
                OrchTaskStatus::Running
                    | OrchTaskStatus::Testing
                    | OrchTaskStatus::NeedsDecision
                    | OrchTaskStatus::NeedsApproval
            )
        })
        .filter_map(|t| {
            let wt = t.worktree_path.as_deref()?.trim();
            if wt.is_empty() {
                None
            } else {
                Some((t.id.clone(), PathBuf::from(wt), t.base_branch.clone()))
            }
        })
        .collect();

    let changes_by_task: std::collections::HashMap<
        String,
        crate::workspace::repo_index::WorktreeFileChanges,
    > = if worktree_targets.is_empty() {
        std::collections::HashMap::new()
    } else {
        tokio::task::spawn_blocking(move || {
            let mut res = std::collections::HashMap::new();
            for (tid, path, base_branch) in worktree_targets {
                let changes = crate::workspace::repo_index::list_worktree_file_changes(
                    &path,
                    base_branch.as_deref(),
                );
                if !changes.modified_files.is_empty() || !changes.added_files.is_empty() {
                    res.insert(tid, changes);
                }
            }
            res
        })
        .await
        .unwrap_or_default()
    };

    for task in tasks {
        let is_live_or_waiting = matches!(
            task.status,
            OrchTaskStatus::Running
                | OrchTaskStatus::Testing
                | OrchTaskStatus::NeedsDecision
                | OrchTaskStatus::NeedsApproval
        );
        if !is_live_or_waiting {
            continue;
        }
        let transcript = transcripts.get(&task.id);
        let wt_changes = changes_by_task.get(&task.id);
        let modified = wt_changes
            .map(|c| c.modified_files.clone())
            .unwrap_or_default();
        let added = wt_changes
            .map(|c| c.added_files.clone())
            .unwrap_or_default();
        let mut tool_calls = transcript
            .map(|tr| tr.tool_calls.clone())
            .unwrap_or_else(|| {
                // Fall back to persisted tool calls from the latest assistant turn if transcript is empty
                let mut saved = store::list_task_messages(&state.db, &task.id)
                    .ok()
                    .and_then(|msgs| {
                        msgs.into_iter()
                            .rev()
                            .find(|m| !m.tool_calls.is_empty())
                            .map(|m| m.tool_calls)
                    })
                    .unwrap_or_default();
                for call in &mut saved {
                    if matches!(
                        call.status.trim().to_ascii_lowercase().as_str(),
                        "pending" | "in_progress" | "running"
                    ) {
                        call.status = "cancelled".to_string();
                    }
                }
                saved
            });
        // why: outputs can hold megabytes of screenshots that no activity view renders.
        for call in &mut tool_calls {
            call.output = None;
        }

        if !tool_calls.is_empty() || !modified.is_empty() || !added.is_empty() || transcript.is_some() {
            map.insert(
                task.id.clone(),
                json!({
                    "activity": transcript.map(|tr| tr.activity.clone()).unwrap_or_else(|| task.current_activity.clone().unwrap_or_default()),
                    "quiet_ms": transcript.and_then(|tr| tr.updated_at).and_then(|at| i64::try_from(at.elapsed().as_millis()).ok()),
                    "tool_calls": tool_calls,
                    "modified_files": modified,
                    "added_files": added,
                }),
            );
        }
    }

    serde_json::Value::Object(map)
}


pub(super) fn stopped_loop_state_for(
    task: &OrchTask,
    reason: LoopStopReason,
) -> Option<Option<OrchLoopState>> {
    let has_active_config = task
        .loop_config
        .as_ref()
        .is_some_and(OrchLoopConfig::is_active);
    let current = task.loop_state.as_ref();
    let is_active_loop = match current {
        Some(state) => state.phase != LoopPhase::Stopped,
        None => has_active_config,
    };
    if !is_active_loop {
        return None;
    }
    let mut next = current.cloned().unwrap_or_else(OrchLoopState::initial_running);
    next.phase = LoopPhase::Stopped;
    next.stop_after_current = false;
    next.stop_reason = Some(reason);
    Some(Some(next))
}


pub(super) const MERGING_REFUSAL: &str = "The thread is merging. Try again when it finishes.";


/// why: Holding the claims, not just reading them, keeps a merge from starting under `work`.
/// Detached, so that a dropped request cannot leave a claim behind.
pub(super) async fn while_merges_held_off<T: Send + 'static>(
    state: &AppState,
    threads: Vec<OrchTask>,
    work: impl Future<Output = Result<T, String>> + Send + 'static,
) -> Result<T, String> {
    let state = state.clone();
    tokio::spawn(async move {
        let mut claimed = Vec::with_capacity(threads.len());
        let result = match claim_unmerging(&state, &threads, &mut claimed).await {
            Ok(()) => work.await,
            Err(e) => Err(e),
        };
        for id in claimed {
            state.orchestrator.release_active_merge(&id).await;
        }
        result
    })
    .await
    .map_err(|e| format!("Ending the thread failed: {e}"))?
}


async fn claim_unmerging(
    state: &AppState,
    threads: &[OrchTask],
    claimed: &mut Vec<String>,
) -> Result<(), String> {
    let merging = |id: &str| {
        store::get_task(&state.db, id).map(|t| t.is_some_and(|t| t.merge_in_progress))
    };
    for thread in threads {
        if !state.orchestrator.try_claim_active_merge(&thread.id).await {
            return Err(MERGING_REFUSAL.to_string());
        }
        claimed.push(thread.id.clone());
        if merging(&thread.id)? {
            return Err(MERGING_REFUSAL.to_string());
        }
    }
    // why: A parent holds its claim while it brings in the work of its sub-threads.
    for parent_id in threads.iter().filter_map(|t| t.parent_task_id.as_deref()) {
        if !claimed.iter().any(|id| id == parent_id)
            && (state.orchestrator.is_merge_active(parent_id).await || merging(parent_id)?)
        {
            return Err(MERGING_REFUSAL.to_string());
        }
    }
    Ok(())
}


pub(crate) async fn cancel_task_impl(state: &AppState, id: &str) -> Result<Option<super::types::OrchTask>, String> {
    let Some(task) = store::get_task(&state.db, id)? else {
        return Ok(None);
    };
    let (ending, id) = (state.clone(), id.to_string());
    while_merges_held_off(state, vec![task], async move { cancel_claimed(&ending, &id).await }).await
}


/// why: The caller holds the merge claim, or the thread never started and so cannot be merging.
pub(super) async fn cancel_claimed(state: &AppState, id: &str) -> Result<Option<OrchTask>, String> {
    let Some(task) = store::get_task(&state.db, id)? else {
        return Ok(None);
    };
    let stopped_loop_state = stopped_loop_state_for(&task, LoopStopReason::Cancelled);
    let leftovers = state.acp_manager.snapshot_chat_processes(id).await;
    state.test_runner.stop_task_run(state, id, None).await;
    state.orchestrator.stop_active_task(id).await;
    state.orchestrator.clear_queued_merge_state(id).await;
    state.vault.drops().shred_task_drops(id);
    state.vault_cards.dismiss_for_task(state, id);
    let _ = store::clear_queued_messages(&state.db, id);
    let _ = store::set_queue_reason(&state.db, id, None);
    let updated = store::update_task(
        &state.db,
        id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Cancelled),
            current_activity: Some(None),
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            merge_blocker: Some(None),
            conflict_resolution: Some(None),
            loop_state: stopped_loop_state,
            ..Default::default()
        },
    )?;
    if let Some(ref task) = updated {
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task: task.clone() });
        state.orchestrator.publish_event(
            state,
            OrchEvent::TaskCancelled {
                task_id: task.id.clone(),
                title: task.title.clone(),
            },
        );
    }
    blockers::settle(state, id);
    state
        .acp_manager
        .terminate_chat_processes(id, leftovers)
        .await;
    if let (Some(node_id), Some(project_id), Some(branch)) = (
        task.node_id.clone(),
        task.project_id.clone(),
        task.branch.clone(),
    ) {
        let workers = state.workers.clone();
        tokio::spawn(async move {
            let _ = workers
                .cleanup_remote_worktree(&node_id, &project_id, &branch)
                .await;
        });
    } else if let Some(node_id) = task
        .node_id
        .clone()
        .filter(|s| !s.trim().is_empty())
    {
        if task
            .project_id
            .as_deref()
            .map(str::trim)
            .is_none_or(str::is_empty)
        {
            let workers = state.workers.clone();
            let state_clone = state.clone();
            let task_id = task.id.clone();
            tokio::spawn(async move {
                let _ = workers
                    .cleanup_remote_task(&state_clone, &node_id, &task_id)
                    .await;
            });
        }
    }
    Ok(updated)
}


/// Interrupts the current turn but leaves the task resumable, unlike `cancel_task_impl`.
/// The returned flag says whether a live turn was actually interrupted.
pub async fn stop_task_impl(
    state: &AppState,
    id: &str,
) -> Result<Option<(super::types::OrchTask, bool)>, String> {
    let Some(task) = store::get_task(&state.db, id)? else {
        return Ok(None);
    };
    if let Some(resolution) = without_auto_merge(&task) {
        store::update_task(
            &state.db,
            id,
            UpdateOrchTaskParams {
                conflict_resolution: Some(Some(resolution)),
                ..Default::default()
            },
        )?;
    }
    let stopped = state.orchestrator.stop_active_task(id).await;
    let merging = task.merge_in_progress || state.orchestrator.is_merge_active(id).await;
    if !merging {
        state.orchestrator.clear_queued_merge_state(id).await;
    }
    let should_pause = matches!(
        task.status,
        OrchTaskStatus::Running | OrchTaskStatus::NeedsApproval | OrchTaskStatus::Queued
    );
    let testing = task.status == OrchTaskStatus::Testing;
    let stopped_loop_state = stopped_loop_state_for(&task, LoopStopReason::UserStopped);
    if !should_pause && (!task.merge_queued || merging) {
        let mut current_task = task;
        if let Some(loop_state) = stopped_loop_state {
            if let Some(updated) = store::update_task(
                &state.db,
                id,
                UpdateOrchTaskParams {
                    loop_state: Some(loop_state),
                    ..Default::default()
                },
            )? {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });
                current_task = updated;
            }
        }
        if testing {
            let settled = settle_finished_task(state, id, None).await?;
            return Ok(Some((settled.unwrap_or(current_task), stopped)));
        }
        return Ok(Some((current_task, stopped)));
    }
    if should_pause {
        let _ = store::set_queue_reason(&state.db, id, None);
    }
    let next_status = if should_pause {
        Some(OrchTaskStatus::Paused)
    } else {
        (task.status == OrchTaskStatus::Shipping).then(|| status_without_merge(state, &task))
    };
    let updated = store::update_task(
        &state.db,
        id,
        UpdateOrchTaskParams {
            status: next_status,
            current_activity: Some(should_pause.then(|| "Stopped".to_string())),
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            loop_state: stopped_loop_state,
            ..Default::default()
        },
    )?;
    let Some(updated) = updated else {
        return Ok(None);
    };
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });
    if testing {
        let settled = settle_finished_task(state, id, None).await?;
        return Ok(Some((settled.unwrap_or(updated), stopped)));
    }
    Ok(Some((updated, stopped)))
}


pub(super) const DEFAULT_RESUME_PROMPT: &str = "The previous turn was paused or interrupted. Please review your recent messages and progress in this workspace and continue from where you left off.";


fn sibling_scope_note(sibling_titles: &[String]) -> Option<String> {
    let siblings: Vec<String> = sibling_titles
        .iter()
        .map(|t| compact_single_line(t, 140))
        .filter(|t| !t.is_empty())
        .take(8)
        .map(|t| format!("- {t}"))
        .collect();
    if siblings.is_empty() {
        return None;
    }
    Some(format!(
        "## Stay on Your Own Item\nThese items were started at the same time in separate threads. Do not plan or build them here:\n{}",
        siblings.join("\n")
    ))
}


/// How a follow-up thread starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FollowupKind {
    Plan,
    Research,
    Run,
}


impl FollowupKind {
    /// Only the saved action can ask to run directly, so a request cannot skip the plan by itself.
    fn resolve(start_in_plan_mode: Option<bool>, action_kind: Option<&str>) -> Self {
        match (start_in_plan_mode, action_kind) {
            (Some(true), _) => Self::Plan,
            (_, Some("run")) => Self::Run,
            (Some(false), _) | (None, Some("research")) => Self::Research,
            (None, _) => Self::Plan,
        }
    }

    fn default_work_type(self) -> &'static str {
        match self {
            Self::Plan => "feature_spec",
            Self::Research => "codebase_research",
            Self::Run => "mechanical_edit",
        }
    }
}


const RUN_DIRECTLY_NOTE: &str = "## Run This Directly\nThe user picked this operation to run now, so do it without proposing a plan first. Do only this operation. Permission and approval prompts still apply: never work around one. Check the current state first. If it no longer matches the description above, if the operation would affect more than described, or if it turns out to need code changes, stop and ask with `task_request_decision` before going on.";


/// Remove a thread that never started so it neither lingers in the list nor holds its item.
pub async fn discard_unstarted_task(state: &AppState, task_id: &str) {
    let task = store::get_task(&state.db, task_id).ok().flatten();
    if let Some(task) = task.as_ref() {
        if let Some(wt_path) = task.worktree_path.as_deref() {
            let repo_dir = resolve_task_primary_repo_dir(state, task).unwrap_or_default();
            if let Err(e) = git_diff::remove_git_worktree(
                &repo_dir,
                &state.db.worktrees_dir,
                FsPath::new(wt_path),
                task.branch.as_deref(),
            )
            .await
            {
                eprintln!("Failed to remove worktree of unstarted task {task_id}: {e}");
            }
        }
    }
    if let Err(e) = cancel_claimed(state, task_id).await {
        eprintln!("Failed to cancel unstarted task {task_id}: {e}");
    }
    state.vault.drops().shred_task_drops(task_id);
    state.vault_cards.dismiss_for_task(state, task_id);
    match store::delete_task(&state.db, task_id) {
        // Cancelling announced the thread, so the UI has to be told that it is gone.
        Ok(true) => {
            if let Some(task) = task {
                publish_task_deleted(state, task);
            }
        }
        Ok(false) => {}
        Err(e) => eprintln!("Failed to delete unstarted task {task_id}: {e}"),
    }
    blockers::settle(state, task_id);
}


async fn settle_interrupted_testing(state: &AppState, task: &OrchTask) -> Result<bool, String> {
    let settled = settle_interrupted_checks(state, task).await?;
    if settled && task.loop_state.as_ref().is_some_and(|ls| ls.phase != LoopPhase::Stopped) {
        if let Some(loop_state) = stopped_loop_state_for(task, LoopStopReason::TurnError) {
            if let Ok(Some(updated)) = store::update_task(
                &state.db,
                &task.id,
                UpdateOrchTaskParams {
                    loop_state: Some(loop_state),
                    ..Default::default()
                },
            ) {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskUpdated { task: updated });
            }
        }
    }
    Ok(settled)
}

/// Reconcile orphaned `running`, `needs_approval`, `needs_decision`, and stale `queued` tasks
/// on backend startup (skipping tasks handed off by a planned dev reload).
pub async fn reconcile_interrupted_tasks(state: &AppState, skip_task_ids: &HashSet<String>) -> usize {
    super::plan_replies::resume_held_replies(state).await;
    #[cfg(feature = "desktop")]
    super::plan_side_chat::resume_held_side_chats(state).await;
    let Ok(tasks) = store::list_tasks_here(&state.db) else {
        return 0;
    };
    let mut reconciled = 0usize;

    for task in tasks {
        if task.machine_run.is_some() {
            continue;
        }
        if state.orchestrator.is_task_active(&task.id).await
            || state.orchestrator.is_merge_active(&task.id).await
        {
            continue;
        }

        // On hold before it started: unblocking starts it with the prompt it was created with.
        if task.status == OrchTaskStatus::Queued && task.is_blocked() {
            continue;
        }

        // These have no turn to resume, so a dev reload handoff does not cover them.
        let finished = match task.status {
            OrchTaskStatus::Testing => Some(settle_interrupted_testing(state, &task).await),
            OrchTaskStatus::Shipping => Some(resume_shipping(state, &task).await),
            OrchTaskStatus::Completed => Some(settle_legacy_completed(state, &task).await),
            _ => None,
        };
        if let Some(result) = finished {
            match result {
                Ok(true) => reconciled += 1,
                Ok(false) => {}
                Err(e) => eprintln!("[orchestrator] failed to reconcile {}: {e}", task.id),
            }
            continue;
        }
        if skip_task_ids.contains(&task.id) {
            continue;
        }

        match task.status {
            OrchTaskStatus::Running => {
                state.orchestrator.clear_queued_merge_state(&task.id).await;
                state.orchestrator.clear_live_transcript(&task.id).await;
                if let Ok(Some(updated)) = store::update_task(
                    &state.db,
                    &task.id,
                    UpdateOrchTaskParams {
                        status: Some(OrchTaskStatus::Paused),
                        current_activity: Some(Some("Interrupted by backend restart".to_string())),
                        merge_queued: Some(false),
                        merge_queued_strategy: Some(None),
                        ..Default::default()
                    },
                ) {
                    state
                        .orchestrator
                        .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                    reconciled += 1;
                }
            }
            OrchTaskStatus::NeedsApproval => {
                if !has_remaining_pending_gates(state, &task.id).await {
                    state.orchestrator.clear_queued_merge_state(&task.id).await;
                    state.orchestrator.clear_live_transcript(&task.id).await;
                    if let Ok(Some(updated)) = store::update_task(
                        &state.db,
                        &task.id,
                        UpdateOrchTaskParams {
                            status: Some(OrchTaskStatus::Paused),
                            current_activity: Some(Some(
                                "Interrupted while waiting for approval".to_string(),
                            )),
                            merge_queued: Some(false),
                            merge_queued_strategy: Some(None),
                            ..Default::default()
                        },
                    ) {
                        state
                            .orchestrator
                            .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                        reconciled += 1;
                    }
                }
            }
            OrchTaskStatus::NeedsDecision => {
                let pending = store::count_pending_decisions_for_task(&state.db, &task.id)
                    .unwrap_or(0);
                if pending == 0 {
                    let latest_dismissed = store::list_decisions(&state.db, Some(&task.id))
                        .ok()
                        .and_then(|ds| ds.into_iter().next())
                        .filter(|d| d.status == "dismissed");
                    if let Some(dismissed) = latest_dismissed {
                        if end_dismissed_task(state, &task.id, &dismissed.kind).await.is_ok() {
                            reconciled += 1;
                        }
                    } else if let Ok(Some(updated)) = store::update_task(
                        &state.db,
                        &task.id,
                        UpdateOrchTaskParams {
                            status: Some(OrchTaskStatus::Paused),
                            current_activity: Some(Some(
                                "Paused — no pending decision".to_string(),
                            )),
                            ..Default::default()
                        },
                    ) {
                        state
                            .orchestrator
                            .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                        reconciled += 1;
                    }
                }
            }
            OrchTaskStatus::Queued
                if task
                    .queue_reason
                    .as_deref()
                    .is_some_and(super::update_hold::is_update_wait) => {}
            OrchTaskStatus::Queued => {
                let pending = store::count_pending_decisions_for_task(&state.db, &task.id)
                    .unwrap_or(0);
                let latest_dismissed = store::list_decisions(&state.db, Some(&task.id))
                    .ok()
                    .and_then(|ds| ds.into_iter().next())
                    .filter(|d| pending == 0 && d.status == "dismissed");
                if let Some(dismissed) = latest_dismissed {
                    if end_dismissed_task(state, &task.id, &dismissed.kind).await.is_ok() {
                        reconciled += 1;
                    }
                } else {
                    state.orchestrator.clear_queued_merge_state(&task.id).await;
                    if let Ok(Some(updated)) = store::update_task(
                        &state.db,
                        &task.id,
                        UpdateOrchTaskParams {
                            status: Some(OrchTaskStatus::Paused),
                            current_activity: Some(Some("Paused".to_string())),
                            merge_queued: Some(false),
                            merge_queued_strategy: Some(None),
                            ..Default::default()
                        },
                    ) {
                        state
                            .orchestrator
                            .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                        reconciled += 1;
                    }
                }
            }
            OrchTaskStatus::Paused
            | OrchTaskStatus::Testing
            | OrchTaskStatus::ReadyToShip
            | OrchTaskStatus::Shipping
            | OrchTaskStatus::Completed
            | OrchTaskStatus::Failed
            | OrchTaskStatus::Cancelled => {}
        }
        if matches!(
            task.status,
            OrchTaskStatus::Running | OrchTaskStatus::NeedsApproval | OrchTaskStatus::Queued
        ) {
            if let Err(e) = subthreads::hold_parent_of(state, &task) {
                eprintln!("[orchestrator] failed to hold the parent of {}: {e}", task.id);
            }
        }
    }

    reconciled
}


/// Periodic runtime watchdog to recover any task stuck in `running`, `needs_approval`, `testing`
/// or `shipping` without an in-memory worker handle, merge or pending permission/approval gate.
pub async fn reconcile_stale_runtime_tasks(state: &AppState, min_stale_age: Duration) -> usize {
    if state.orchestrator.in_startup_recovery() {
        return 0;
    }
    let Ok(tasks) = store::list_tasks_here(&state.db) else {
        return 0;
    };
    let now = chrono::Utc::now();
    let mut reconciled = 0usize;

    for task in tasks {
        if !matches!(
            task.status,
            OrchTaskStatus::Running
                | OrchTaskStatus::NeedsApproval
                | OrchTaskStatus::NeedsDecision
                | OrchTaskStatus::Testing
                | OrchTaskStatus::Shipping
                | OrchTaskStatus::Completed
                | OrchTaskStatus::ReadyToShip
        ) {
            continue;
        }
        if matches!(
            task.status,
            OrchTaskStatus::Completed | OrchTaskStatus::ReadyToShip
        ) && !task.merge_in_progress
        {
            continue;
        }
        if state.orchestrator.is_task_active(&task.id).await
            || state.orchestrator.is_merge_active(&task.id).await
        {
            continue;
        }
        let is_old_enough = chrono::DateTime::parse_from_rfc3339(&task.updated_at)
            .ok()
            .and_then(|dt| (now - dt.with_timezone(&chrono::Utc)).to_std().ok())
            .is_some_and(|age| age >= min_stale_age);
        if !is_old_enough {
            continue;
        }

        if matches!(
            task.status,
            OrchTaskStatus::Completed | OrchTaskStatus::ReadyToShip
        ) {
            if task.merge_in_progress && !state.orchestrator.is_merge_active(&task.id).await {
                if let Ok(Some(updated)) = store::update_task(
                    &state.db,
                    &task.id,
                    UpdateOrchTaskParams {
                        merge_in_progress: Some(false),
                        ..Default::default()
                    },
                ) {
                    state
                        .orchestrator
                        .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                    reconciled += 1;
                }
            }
            continue;
        }

        if task.status == OrchTaskStatus::NeedsDecision {
            if store::count_pending_decisions_for_task(&state.db, &task.id).unwrap_or(0) == 0 {
                if let Ok(updated) = store::transition_task(
                    &state.db,
                    &task.id,
                    &[OrchTaskStatus::NeedsDecision],
                    OrchTaskStatus::Paused,
                    UpdateOrchTaskParams {
                        current_activity: Some(None),
                        ..Default::default()
                    },
                ) {
                    state
                        .orchestrator
                        .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });
                    if let Err(e) = subthreads::hold_parent_of(state, &updated) {
                        eprintln!(
                            "[orchestrator] failed to hold the parent of {}: {e}",
                            updated.id
                        );
                    }
                    reconciled += 1;
                }
            }
            continue;
        }

        let finished = match task.status {
            OrchTaskStatus::Testing => Some(settle_interrupted_testing(state, &task).await),
            OrchTaskStatus::Shipping => Some(
                if state.orchestrator.has_queued_merge_runner(&task.id).await {
                    Ok(false)
                } else {
                    resume_shipping(state, &task).await
                },
            ),
            _ => None,
        };
        if let Some(result) = finished {
            match result {
                Ok(true) => reconciled += 1,
                Ok(false) => {}
                Err(e) => eprintln!("[orchestrator] failed to reconcile {}: {e}", task.id),
            }
            continue;
        }

        let reason = match task.status {
            OrchTaskStatus::Running => "Worker stopped unexpectedly — click Resume to continue",
            OrchTaskStatus::NeedsApproval => {
                if has_remaining_pending_gates(state, &task.id).await {
                    continue;
                }
                "Approval request expired — click Resume to continue"
            }
            _ => continue,
        };

        state.orchestrator.clear_queued_merge_state(&task.id).await;
        state.orchestrator.clear_live_transcript(&task.id).await;
        if let Ok(updated) = store::transition_task(
            &state.db,
            &task.id,
            &[task.status],
            OrchTaskStatus::Paused,
            UpdateOrchTaskParams {
                current_activity: Some(Some(reason.to_string())),
                merge_queued: Some(false),
                merge_queued_strategy: Some(None),
                ..Default::default()
            },
        ) {
            state
                .orchestrator
                .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });
            if let Err(e) = subthreads::hold_parent_of(state, &updated) {
                eprintln!(
                    "[orchestrator] failed to hold the parent of {}: {e}",
                    updated.id
                );
            }
            reconciled += 1;
        }
    }

    reconciled
}


pub(super) fn publish_task_deleted(state: &AppState, task: super::types::OrchTask) {
    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskDeleted {
            merged: task.merged_at.is_some(),
            task_id: task.id,
            title: task.title,
        },
    );
}


pub(super) async fn delete_thread(state: &AppState, task: &OrchTask) -> Result<bool, String> {
    let id = task.id.as_str();
    let leftovers = state.acp_manager.snapshot_chat_processes(id).await;
    state.test_runner.stop_task_run(state, id, None).await;
    state.orchestrator.stop_active_task(id).await;
    state.orchestrator.clear_queued_merge_state(id).await;
    state
        .acp_manager
        .terminate_chat_processes(id, leftovers)
        .await;
    let _ = state.acp_manager.evict_chat_sessions(id).await;
    state.session_tokens.revoke_for_chat(id);
    plan_replies::stop_task_replies(state, id).await;
    #[cfg(feature = "desktop")]
    {
        plan_side_chat::stop_task_side_chats(state, id).await;
        artifact_side_chat::stop_task_side_chats(state, id).await;
    }
    state.vault.drops().shred_task_drops(id);
    state.vault_cards.dismiss_for_task(state, id);

    let mut cleaned_worktree = false;
    let has_project = task
        .project_id
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let remote_node_id = task
        .node_id
        .clone()
        .filter(|s| !s.trim().is_empty());
    if let (Some(node_id), Some(project_id), Some(branch)) = (
        remote_node_id.clone(),
        task.project_id.clone().filter(|s| !s.trim().is_empty()),
        task.branch.clone().filter(|s| !s.trim().is_empty()),
    ) {
        let workers = state.workers.clone();
        tokio::spawn(async move {
            let _ = workers
                .cleanup_remote_worktree(&node_id, &project_id, &branch)
                .await;
        });
    } else if let Some(node_id) = remote_node_id {
        if !has_project {
            let workers = state.workers.clone();
            let state_clone = state.clone();
            let task_id = task.id.clone();
            tokio::spawn(async move {
                let _ = workers
                    .cleanup_remote_task(&state_clone, &node_id, &task_id)
                    .await;
            });
        }
    } else if !has_project
        && !task.id.is_empty()
        && !task.id.contains('/')
        && !task.id.contains('\\')
        && !task.id.contains("..")
    {
        let scratch_dir = state.data_dir.join("research-scratch").join(&task.id);
        if scratch_dir.exists() {
            let _ = std::fs::remove_dir_all(&scratch_dir);
        }
    }
    if let Some(wt_path_str) = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let repo_dir = resolve_task_primary_repo_dir(state, task).unwrap_or_default();
        cleaned_worktree = git_diff::remove_git_worktree(
            &repo_dir,
            &state.db.worktrees_dir,
            FsPath::new(wt_path_str),
            task.branch.as_deref(),
        )
        .await
        .is_ok();
    }

    if store::delete_task(&state.db, id)? {
        publish_task_deleted(state, task.clone());
        blockers::settle(state, id);
        #[cfg(feature = "desktop")]
        if let Some(key) = task.work_key.as_deref() {
            state.auto_fix.mute_deleted(key).await;
        }
    }
    Ok(cleaned_worktree)
}


pub(super) async fn spawn_followup_task(
    state: &AppState,
    id: &str,
    body: SpawnFollowupTaskBody,
) -> Result<OrchTask, (StatusCode, String)> {
    let source = match store::get_task(&state.db, id) {
        Ok(Some(t)) => t,
        Ok(None) => return Err((StatusCode::NOT_FOUND, "Source task not found".into())),
        Err(e) => return Err((StatusCode::INTERNAL_SERVER_ERROR, e)),
    };

    let matched_action = body
        .action_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|aid| source.suggested_actions.iter().find(|a| a.id == aid));

    let requested_prompt = {
        let direct = body.prompt.trim();
        if !direct.is_empty() {
            direct.to_string()
        } else if let Some(act) = matched_action {
            act.prompt.trim().to_string()
        } else if !body.attachments.is_empty() {
            "Review the attached files in the context of this audit and create a Stage-1 Plan."
                .to_string()
        } else {
            return Err((StatusCode::BAD_REQUEST, "prompt, valid action_id, or attachments is required".into()));
        }
    };

    let title = body
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| cap_text(s, 140))
        .or_else(|| matched_action.map(|a| cap_text(&a.label, 140)))
        .unwrap_or_else(|| compact_single_line(&requested_prompt, 84));

    let kind = FollowupKind::resolve(
        body.start_in_plan_mode,
        matched_action.map(|a| a.kind.as_str()),
    );
    let start_in_plan_mode = kind == FollowupKind::Plan;

    let target_project_id: Option<String> = match body.project_id.as_ref() {
        Some(Some(raw)) => {
            let pid = raw.trim();
            if pid.is_empty() {
                None
            } else {
                let proj = match state.db.get_project(pid) {
                    Ok(Some(p)) => p,
                    Ok(None) => {
                        return Err((StatusCode::NOT_FOUND, format!("Project '{pid}' not found")));
                    }
                    Err(e) => return Err((StatusCode::INTERNAL_SERVER_ERROR, e)),
                };
                if let Err(e) = super::runner::require_project_folder(&proj) {
                    return Err((StatusCode::CONFLICT, e));
                }
                Some(pid.to_string())
            }
        }
        Some(None) => None,
        None => {
            if let Some(pid) = matched_action
                .and_then(|a| a.project_id.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let proj = match state.db.get_project(pid) {
                    Ok(Some(p)) => p,
                    Ok(None) => {
                        return Err((StatusCode::NOT_FOUND, format!("Project '{pid}' not found")));
                    }
                    Err(e) => return Err((StatusCode::INTERNAL_SERVER_ERROR, e)),
                };
                if let Err(e) = super::runner::require_project_folder(&proj) {
                    return Err((StatusCode::CONFLICT, e));
                }
                Some(pid.to_string())
            } else {
                source.project_id.clone()
            }
        }
    };

    let extra_source_ids = match handoff::resolve_source_task_ids(&state.db, &body.source_task_ids)
    {
        Ok(ids) => ids,
        Err(e) => return Err((StatusCode::BAD_REQUEST, e)),
    };
    let mut resolved_source_ids = vec![source.id.clone()];
    for sid in extra_source_ids {
        if !resolved_source_ids.contains(&sid) {
            resolved_source_ids.push(sid);
        }
    }

    let mut seeded_prompt = match handoff::build_inherited_context_prompt(
        state,
        &resolved_source_ids,
        &requested_prompt,
        start_in_plan_mode,
    ) {
        Ok(prompt) => prompt,
        Err(e) => return Err((StatusCode::INTERNAL_SERVER_ERROR, e)),
    };

    if kind == FollowupKind::Run {
        seeded_prompt.push_str("\n\n");
        seeded_prompt.push_str(RUN_DIRECTLY_NOTE);
    }
    if let Some(note) = sibling_scope_note(&body.sibling_titles) {
        seeded_prompt.push_str("\n\n");
        seeded_prompt.push_str(&note);
    }

    let resolved = match super::work_types::resolve_work_type_routing(
        &state.db,
        body.work_type.as_deref(),
        false,
        None,
        body.routing_slot,
        None,
        body.model.as_deref(),
        kind.default_work_type(),
    ) {
        Ok(r) => r,
        Err(e) => return Err((StatusCode::BAD_REQUEST, e)),
    };
    let work_key = matched_action.map(|a| a.assignment_key(&source.id));
    if let Some(ref key) = work_key {
        if let Err(e) = store::check_work_key_free(&state.db, key, None) {
            return Err((StatusCode::CONFLICT, e));
        }
    }
    let resolved_blockers = if let Some(key) =
        work_key.as_deref().and_then(|k| linear_blockers::linear_work_key(Some(k)))
    {
        linear_blockers::resolve_work_key_blockers(state, &key, None).await
    } else {
        linear_blockers::ResolvedLinearBlockers::default()
    };
    let has_blockers = !resolved_blockers.is_empty();
    let same_repo = target_project_id == source.project_id;
    let (branch, base_branch) = if same_repo {
        (
            if has_blockers {
                None
            } else {
                source.base_branch.clone().or(source.branch.clone())
            },
            source.base_branch.clone(),
        )
    } else {
        (None, None)
    };
    let requested_node_id = body
        .requested_node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|id| {
            if state.server.is_hub() && super::spawn::is_hub_node(id) {
                "local".to_string()
            } else {
                id.to_string()
            }
        });
    if let Err(e) = super::nodes::refuse_hub_pick(state, requested_node_id.as_deref()) {
        return Err((StatusCode::CONFLICT, e));
    }
    let created = match store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title,
            goal: requested_prompt,
            project_id: target_project_id,
            repo_id: body.repo_id.clone(),
            branch,
            base_branch,
            worktree_path: None,
            agent_id: resolved.agent_id,
            model: resolved.model,
            work_type: Some(resolved.work_type),
            routing_slot: Some(resolved.slot),
            base_routing_slot: Some(resolved.base_slot),
            slot_escalation_reason: resolved.escalation_reason,
            is_writer: false,
            work_key,
            allow_duplicate_work_key: false,
            parent_task_id: None,
            source_task_ids: resolved_source_ids,
            requested_node_id,
        },
    ) {
        Ok(t) => t,
        Err(e) => return Err((StatusCode::INTERNAL_SERVER_ERROR, e)),
    };

    if has_blockers {
        let note = linear_blockers::format_block_note(&resolved_blockers);
        return match linear_blockers::apply_initial_holds(
            state,
            &created.id,
            &seeded_prompt,
            &resolved_blockers.thread_ids,
            &resolved_blockers.linear_blockers,
            note.as_deref(),
        )
        .await
        {
            Ok(blocked_task) => {
                state.orchestrator.publish_event(
                    state,
                    OrchEvent::TaskCreated {
                        task: blocked_task.clone(),
                    },
                );
                Ok(blocked_task)
            }
            Err(e) => {
                discard_unstarted_task(state, &created.id).await;
                Err((StatusCode::CONFLICT, e))
            }
        };
    }

    // Create the worktree before announcing the thread, so a failure leaves nothing on screen.
    let created = match ensure_task_worktree(state, &created).await {
        Ok(promoted) => promoted.unwrap_or(created),
        Err(e) => {
            if let Err(del) = store::delete_task(&state.db, &created.id) {
                eprintln!("Failed to delete unstarted task {}: {del}", created.id);
            }
            return Err((StatusCode::CONFLICT, e));
        }
    };

    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskCreated {
            task: created.clone(),
        },
    );

    match super::ticket_manager::start_new_thread(
        state,
        &created.id,
        seeded_prompt,
        body.attachments,
    )
    .await
    {
        Ok(running) => Ok(running),
        Err(e) => {
            discard_unstarted_task(state, &created.id).await;
            Err((StatusCode::CONFLICT, e))
        }
    }
}
