use super::checkout_queue;
use super::turbo;
use super::nodes::{hub_keeps_off, NodePlacement, WorkerNodeManager};
use super::runner::{
    continue_task_turn, send_or_queue_task_message, spawn_pinned_task_turn,
    spawn_restart_resume_turn, spawn_task_turn, spawn_task_turn_with_attachments,
};
use super::spawn::is_hub_node;
use super::store::{self, CreateOrchTaskParams, HeldTurn, QueuedStart, UpdateOrchTaskParams};
use super::ticket_graph::{
    build_ticket_waves, TicketReadiness, TicketWaveCandidate, TicketWaveResponse,
};
use super::types::{ConflictResolution, MergeCheck, OrchEvent, OrchTask, OrchTaskStatus};
use super::update_hold::{UpdateHold, HUB_UPDATE_WAIT_REASON};
use crate::models::{AppSettings, Project};
use crate::state::AppState;
use crate::integrations::external::{ExternalIntegrations, LinearIssueScope, LinearUpdateReq};
use crate::models::Attachment;
use crate::runtime::compute_monitor::{evaluate_thread_cap, AutoPauseTrigger};
use crate::workspace::git_diff::MergeStrategy;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant};

const COMPUTE_RESUME_GRACE: Duration = Duration::from_secs(90);

fn recently_compute_resumed() -> &'static StdMutex<HashMap<String, Instant>> {
    static MAP: OnceLock<StdMutex<HashMap<String, Instant>>> = OnceLock::new();
    MAP.get_or_init(|| StdMutex::new(HashMap::new()))
}

fn record_compute_resume(task_id: &str) {
    let now = Instant::now();
    let mut map = recently_compute_resumed()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    map.retain(|_, resumed_at| now.saturating_duration_since(*resumed_at) < COMPUTE_RESUME_GRACE);
    map.insert(task_id.to_string(), now);
}

fn clear_compute_resume(task_id: &str) {
    let mut map = recently_compute_resumed()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    map.remove(task_id);
}

fn is_within_compute_resume_grace(task_id: &str, now: Instant) -> bool {
    let mut map = recently_compute_resumed()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    map.retain(|_, resumed_at| now.saturating_duration_since(*resumed_at) < COMPUTE_RESUME_GRACE);
    map.contains_key(task_id)
}

pub use roger_protocol::{
    TicketBatchSkippedItem, TicketBatchSpawnItem, TicketBatchSpawnRequest,
};

#[derive(Debug, Clone, Serialize)]
pub struct TicketBatchSpawnedTask {
    pub identifier: String,
    pub task: OrchTask,
    pub blocked_by_keys: Vec<String>,
    pub queued_for_compute: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TicketBatchSpawnResponse {
    pub spawned: Vec<TicketBatchSpawnedTask>,
    pub skipped: Vec<TicketBatchSkippedItem>,
}

pub async fn get_ticket_waves(
    state: &AppState,
    scope: LinearIssueScope,
    force_refresh: bool,
) -> TicketWaveResponse {
    let settings = state.db.get_settings().unwrap_or_default();
    let Some(api_key) = ExternalIntegrations::linear_api_key(&settings) else {
        return TicketWaveResponse {
            configured: false,
            autopilot: settings.ticket_manager_autopilot,
            fetched_at: None,
            truncated: false,
            candidates: Vec::new(),
            error: None,
        };
    };

    let (data, fetched_at) = match state
        .external
        .list_open_linear_issues_cached(&api_key, scope, force_refresh)
        .await
    {
        Ok(res) => res,
        Err(err) => {
            return TicketWaveResponse {
                configured: true,
                autopilot: settings.ticket_manager_autopilot,
                fetched_at: None,
                truncated: false,
                candidates: Vec::new(),
                error: Some(err.message),
            };
        }
    };

    let mut active_threads_by_key: HashMap<String, Vec<String>> = HashMap::new();
    if let Ok(tasks) = store::list_active_assignments(&state.db) {
        for task in tasks {
            if let Some(work_key) = task.work_key {
                let upper = work_key.trim().to_ascii_uppercase();
                if !upper.is_empty() {
                    active_threads_by_key
                        .entry(upper)
                        .or_default()
                        .push(task.id);
                }
            }
        }
    }

    let projects = state.db.list_projects().unwrap_or_default();
    let candidates = build_ticket_waves(&data.issues, &projects, &active_threads_by_key);

    TicketWaveResponse {
        configured: true,
        autopilot: settings.ticket_manager_autopilot,
        fetched_at: Some(fetched_at),
        truncated: data.truncated,
        candidates,
        error: None,
    }
}

pub async fn spawn_ticket_batch(
    state: &AppState,
    req: TicketBatchSpawnRequest,
) -> Result<TicketBatchSpawnResponse, String> {
    let waves = get_ticket_waves(state, LinearIssueScope::All, false).await;
    if !waves.configured {
        return Err("Linear is not configured".to_string());
    }
    if let Some(err) = waves.error {
        return Err(err);
    }

    let candidate_map: HashMap<String, &TicketWaveCandidate> = waves
        .candidates
        .iter()
        .map(|c| (c.identifier.trim().to_ascii_uppercase(), c))
        .collect();

    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut skipped: Vec<TicketBatchSkippedItem> = Vec::new();
    let mut ordered_items: Vec<(usize, usize, TicketBatchSpawnItem)> = Vec::new();

    for (idx, item) in req.items.into_iter().enumerate() {
        let upper = item.identifier.trim().to_ascii_uppercase();
        if upper.is_empty() {
            skipped.push(TicketBatchSkippedItem {
                identifier: item.identifier,
                reason: "Empty ticket identifier".to_string(),
            });
            continue;
        }
        if !seen_keys.insert(upper.clone()) {
            continue;
        }
        let wave = candidate_map
            .get(&upper)
            .map(|c| c.wave)
            .unwrap_or(usize::MAX);
        ordered_items.push((wave, idx, item));
    }

    ordered_items.sort_by_key(|(wave, idx, _)| (*wave, *idx));

    let settings = state.db.get_settings().unwrap_or_default();
    let projects = state.db.list_projects().unwrap_or_default();
    let has_linear_key = ExternalIntegrations::linear_api_key(&settings).is_some();
    let serialize_related = req.serialize_related.unwrap_or(true);

    let mut created_by_key: HashMap<String, OrchTask> = HashMap::new();
    let mut related_last_by_cluster_repo: HashMap<(String, String), (String, String)> =
        HashMap::new();
    let mut spawned: Vec<TicketBatchSpawnedTask> = Vec::new();

    for (_, _, item) in ordered_items {
        let upper = item.identifier.trim().to_ascii_uppercase();
        let Some(candidate) = candidate_map.get(&upper).copied() else {
            skipped.push(TicketBatchSkippedItem {
                identifier: item.identifier,
                reason: "Issue not found in open Linear tickets".to_string(),
            });
            continue;
        };

        if !candidate.active_thread_ids.is_empty() && !item.allow_multiple {
            skipped.push(TicketBatchSkippedItem {
                identifier: candidate.identifier.clone(),
                reason: "Already has an open thread".to_string(),
            });
            continue;
        }

        let project_id = item
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| candidate.target_project_id.clone())
            .or_else(|| {
                if projects.len() == 1 {
                    Some(projects[0].id.clone())
                } else {
                    None
                }
            });

        let (kind, default_work_type) = resolve_ticket_kind(item.kind.as_deref());
        let resolved = super::work_types::resolve_work_type_routing(
            &state.db,
            None,
            false,
            None,
            None,
            None,
            None,
            default_work_type,
        )?;
        let prompt = build_ticket_prompt(candidate, kind);

        let task = match store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: format!("{}: {}", candidate.identifier, candidate.title),
                goal: prompt.clone(),
                project_id: project_id.clone(),
                repo_id: None,
                branch: None,
                base_branch: None,
                worktree_path: None,
                agent_id: resolved.agent_id,
                model: resolved.model,
                model_source: Some(resolved.model_source),
                work_type: Some(resolved.work_type),
                routing_slot: Some(resolved.slot),
                base_routing_slot: Some(resolved.base_slot),
                slot_escalation_reason: resolved.escalation_reason,
                is_writer: false,
                work_key: Some(candidate.identifier.clone()),
                allow_duplicate_work_key: item.allow_multiple,
                parent_task_id: None,
                source_task_ids: Vec::new(),
                requested_node_id: item.requested_node_id.clone().map(|id| {
                    if state.server.is_hub() && is_hub_node(&id) {
                        "local".to_string()
                    } else {
                        id
                    }
                }),
            },
        ) {
            Ok(created) => created,
            Err(err) => {
                if !item.allow_multiple && err.to_ascii_lowercase().contains("already") {
                    skipped.push(TicketBatchSkippedItem {
                        identifier: candidate.identifier.clone(),
                        reason: err,
                    });
                    continue;
                }
                return Err(err);
            }
        };

        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskCreated { task: task.clone() });

        let mut blocker_ids: Vec<String> = Vec::new();
        let mut blocker_keys: Vec<String> = Vec::new();
        let mut linear_blockers: Vec<(String, String)> = Vec::new();

        for raw_dep in &candidate.blocked_by_keys {
            let dep_key = raw_dep.trim().to_ascii_uppercase();
            if dep_key.is_empty() {
                continue;
            }
            let dep_task_id = created_by_key
                .get(&dep_key)
                .map(|t| t.id.clone())
                .or_else(|| {
                    candidate_map
                        .get(&dep_key)
                        .and_then(|c| c.active_thread_ids.first().cloned())
                });
            if let Some(dep_id) = dep_task_id {
                if dep_id != task.id && !blocker_ids.contains(&dep_id) {
                    blocker_ids.push(dep_id);
                    if !blocker_keys.contains(&dep_key) {
                        blocker_keys.push(dep_key);
                    }
                }
            } else if !linear_blockers.iter().any(|(k, _)| k == &dep_key) {
                let dep_title = candidate_map
                    .get(&dep_key)
                    .map(|c| {
                        let t = c.title.trim();
                        if t.is_empty() {
                            dep_key.clone()
                        } else {
                            format!("{dep_key}: {t}")
                        }
                    })
                    .unwrap_or_else(|| dep_key.clone());
                linear_blockers.push((dep_key.clone(), dep_title));
                if !blocker_keys.contains(&dep_key) {
                    blocker_keys.push(dep_key);
                }
            }
        }

        if serialize_related {
            if let (Some(cluster_id), Some(pid)) = (
                candidate.related_cluster_id.as_ref(),
                project_id.as_ref(),
            ) {
                if let Some((prev_id, prev_key)) =
                    related_last_by_cluster_repo.get(&(cluster_id.clone(), pid.clone()))
                {
                    if prev_id != &task.id && !blocker_ids.contains(prev_id) {
                        blocker_ids.push(prev_id.clone());
                        if !blocker_keys.contains(prev_key) {
                            blocker_keys.push(prev_key.clone());
                        }
                    }
                }
            }
        }

        let (refreshed, queued_for_compute) =
            if !blocker_ids.is_empty() || !linear_blockers.is_empty() {
                let note = format!("Linear dependency: waits for {}", blocker_keys.join(", "));
                let reloaded = super::linear_blockers::apply_initial_holds(
                    state,
                    &task.id,
                    &prompt,
                    &blocker_ids,
                    &linear_blockers,
                    Some(&note),
                )
                .await?;
                (reloaded, false)
            } else {
            let queued = admit_or_queue_task(state, &task.id, prompt, false).await?;
            if !queued && settings.ticket_manager_move_to_started && has_linear_key {
                let external = state.external.clone();
                let settings_clone = settings.clone();
                let issue_id = candidate.id.clone();
                tokio::spawn(async move {
                    let _ = external
                        .update_linear_issue(
                            &issue_id,
                            LinearUpdateReq {
                                title: None,
                                description: None,
                                priority: None,
                                status: Some("started".to_string()),
                            },
                            &settings_clone,
                        )
                        .await;
                });
            }
            let reloaded = store::get_task(&state.db, &task.id)?.unwrap_or_else(|| task.clone());
            (reloaded, queued)
        };

        created_by_key.insert(upper, task.clone());
        if let (Some(cluster_id), Some(pid)) = (
            candidate.related_cluster_id.as_ref(),
            project_id.as_ref(),
        ) {
            related_last_by_cluster_repo.insert(
                (cluster_id.clone(), pid.clone()),
                (task.id, candidate.identifier.clone()),
            );
        }

        spawned.push(TicketBatchSpawnedTask {
            identifier: candidate.identifier.clone(),
            task: refreshed,
            blocked_by_keys: blocker_keys,
            queued_for_compute,
        });
    }

    state.compute.notify_change();

    Ok(TicketBatchSpawnResponse { spawned, skipped })
}

pub async fn start_new_thread(
    state: &AppState,
    task_id: &str,
    prompt: String,
    attachments: Vec<crate::models::Attachment>,
) -> Result<OrchTask, String> {
    let _starts = state.orchestrator.lock_starts().await;
    let start = QueuedStart {
        attachments,
        restart_resume: false,
        held: None,
    };
    start_or_hold(state, task_id, prompt, start).await
}

/// why: the runner starts a follow-up where the thread is, which for one not yet placed is here.
pub async fn send_message(
    state: &AppState,
    task_id: &str,
    content: String,
    attachments: Vec<Attachment>,
) -> Result<(OrchTask, bool), String> {
    if let Some(task) = unplaced_on_hub(state, task_id).await? {
        let task = place_follow_up(state, &task, &content, attachments).await?;
        let queued = task.status == OrchTaskStatus::Queued;
        return Ok((task, queued));
    }
    send_or_queue_task_message(state.clone(), task_id.to_string(), content, attachments).await
}

pub(super) async fn unplaced_on_hub(
    state: &AppState,
    task_id: &str,
) -> Result<Option<OrchTask>, String> {
    let Some(task) = store::get_task(&state.db, task_id)? else {
        return Ok(None);
    };
    let unplaced = task.node_id.is_none()
        && hub_keeps_off(state, &task)
        && !state.orchestrator.is_task_busy(task_id).await;
    Ok(unplaced.then_some(task))
}

pub(super) async fn place_follow_up(
    state: &AppState,
    task: &OrchTask,
    content: &str,
    attachments: Vec<Attachment>,
) -> Result<OrchTask, String> {
    if let Some(refusal) = super::blockers::refusal(task) {
        return Err(refusal);
    }
    super::home::must_run_here(&state.db, &task.id)?;
    let _starts = state.orchestrator.lock_starts().await;
    let held = store::held_prompt(&state.db, &task.id)?.filter(|p| !p.trim().is_empty());
    let content = content.trim();
    let resumes = content == super::routes::DEFAULT_RESUME_PROMPT;
    let has_messages = resumes && !store::list_task_messages(&state.db, &task.id)?.is_empty();
    let prompt = match held {
        Some(held) if content.is_empty() || resumes => held,
        Some(held) => format!("{held}\n\n{content}"),
        None if resumes && has_messages => content.to_string(),
        None if resumes => task.goal.clone(),
        None if content.is_empty() && !attachments.is_empty() => "See attached files.".to_string(),
        None => content.to_string(),
    };
    if prompt.trim().is_empty() {
        return Err("Task prompt cannot be empty".to_string());
    }
    let mut start = store::queued_start(&state.db, &task.id)?.unwrap_or(QueuedStart {
        attachments: Vec::new(),
        restart_resume: false,
        held: None,
    });
    start.attachments.extend(attachments);
    store::hold_prompt(&state.db, &task.id, &prompt)?;
    store::set_queued_start(&state.db, &task.id, &start)?;
    if task.error.is_some() {
        let _ = store::update_task(
            &state.db,
            &task.id,
            UpdateOrchTaskParams {
                error: Some(None),
                ..Default::default()
            },
        );
    }
    start_held_or_wait(state, task, &start).await?;
    store::get_task(&state.db, &task.id)?.ok_or_else(|| format!("Task '{}' not found", task.id))
}

pub(super) async fn place_resolution(
    state: &AppState,
    task: &OrchTask,
    prompt: &str,
    resolution: ConflictResolution,
) -> Result<OrchTask, String> {
    if let Some(refusal) = super::blockers::refusal(task) {
        return Err(refusal);
    }
    super::home::must_run_here(&state.db, &task.id)?;
    let _starts = state.orchestrator.lock_starts().await;
    if state.orchestrator.is_task_busy(&task.id).await {
        return Err(format!("Task '{}' is already running", task.id));
    }
    if state.orchestrator.is_merge_active(&task.id).await {
        return Err(format!(
            "Task '{}' is already running a merge — try again when it finishes",
            task.id
        ));
    }
    let mut start = store::queued_start(&state.db, &task.id)?.unwrap_or_default();
    start.held = Some(HeldTurn {
        keeps_resolution: true,
        pinned: start.held.is_some_and(|h| h.pinned),
    });
    store::hold_prompt(&state.db, &task.id, prompt)?;
    store::set_queued_start(&state.db, &task.id, &start)?;
    state.orchestrator.clear_queued_merge_state(&task.id).await;
    let task = store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            error: Some(None),
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            acknowledged_at: Some(None),
            merge_blocker: Some(None),
            conflict_resolution: Some(Some(resolution)),
            ..Default::default()
        },
    )?
    .ok_or_else(|| format!("Task '{}' not found", task.id))?;
    start_held_or_wait(state, &task, &start).await?;
    store::get_task(&state.db, &task.id)?.ok_or_else(|| format!("Task '{}' not found", task.id))
}

pub(super) async fn place_merge_fix(
    state: &AppState,
    task: &OrchTask,
    prompt: &str,
    check: MergeCheck,
) -> Result<OrchTask, String> {
    if let Some(refusal) = super::blockers::refusal(task) {
        return Err(refusal);
    }
    super::home::must_run_here(&state.db, &task.id)?;
    let _starts = state.orchestrator.lock_starts().await;
    if state.orchestrator.is_task_busy(&task.id).await {
        return Err(format!("Task '{}' is already running", task.id));
    }
    if state.orchestrator.is_merge_active(&task.id).await {
        return Err(format!(
            "Task '{}' is already running a merge — try again when it finishes",
            task.id
        ));
    }
    let mut start = store::queued_start(&state.db, &task.id)?.unwrap_or_default();
    start.held = Some(HeldTurn {
        keeps_resolution: false,
        pinned: start.held.is_some_and(|h| h.pinned),
    });
    store::hold_prompt(&state.db, &task.id, prompt)?;
    store::set_queued_start(&state.db, &task.id, &start)?;
    let task = store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            error: Some(None),
            merge_queued: Some(true),
            merge_queued_strategy: Some(Some(MergeStrategy::Default.as_str().to_string())),
            merge_check: Some(Some(check)),
            ..Default::default()
        },
    )?
    .ok_or_else(|| format!("Task '{}' not found", task.id))?;
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: task.clone() });
    start_held_or_wait(state, &task, &start).await?;
    store::get_task(&state.db, &task.id)?.ok_or_else(|| format!("Task '{}' not found", task.id))
}

/// why: The caller holds `lock_starts`, so two starts cannot both take the last free place.
pub(super) async fn start_or_hold(
    state: &AppState,
    task_id: &str,
    prompt: String,
    start: QueuedStart,
) -> Result<OrchTask, String> {
    let task = store::get_task(&state.db, task_id)?
        .ok_or_else(|| format!("Task '{task_id}' not found"))?;
    if let Some(refusal) = super::blockers::refusal(&task) {
        return Err(refusal);
    }
    if state.orchestrator.is_task_busy(task_id).await {
        return Err(format!("Task '{task_id}' is already running"));
    }

    let settings = state.db.get_settings().unwrap_or_default();
    let project = task
        .project_id
        .as_deref()
        .and_then(|pid| state.db.get_project(pid).ok().flatten());
    let hold = state.orchestrator.update_hold();
    let local_err = match local_start_refusal(state, &settings) {
        Some(reason) => Some(reason),
        None if settings.compute_caps_enabled
            && !start.restart_resume
            && next_cap_queued(state, Some(task_id)).await?.is_some() =>
        {
            state.compute.notify_change();
            Some("Waiting for a free thread (others are ahead in line)".to_string())
        }
        None => None,
    };

    let mut wait_offline_node: Option<String> = None;
    let placement = WorkerNodeManager::select_node_for_task(
        state,
        &task,
        project.as_ref(),
        local_err.as_deref(),
    );
    let wait = match &placement {
        _ if hold == UpdateHold::Everything => Some(HUB_UPDATE_WAIT_REASON.to_string()),
        NodePlacement::Remote(node_id) => {
            if task.node_id.as_deref() != Some(node_id.as_str()) {
                let _ = store::update_task(
                    &state.db,
                    task_id,
                    UpdateOrchTaskParams {
                        node_id: Some(Some(node_id.clone())),
                        ..Default::default()
                    },
                );
            }
            None
        }
        NodePlacement::WaitForNode { node_id, reason } => {
            wait_offline_node = Some(node_id.clone());
            Some(reason.clone())
        }
        NodePlacement::Local => local_err,
    };

    let Some(reason) = wait else {
        if let Some(plan) =
            checkout_queue::plan_checkouts(state, &task, project.as_ref(), &placement)
        {
            let prompt = if !prompt.trim().is_empty() {
                prompt
            } else if !start.attachments.is_empty() {
                "See attached files.".to_string()
            } else {
                return Err("Task prompt cannot be empty".to_string());
            };
            store::hold_prompt(&state.db, task_id, &prompt)?;
            store::set_queued_start(&state.db, task_id, &start)?;
            let queued_task = wait_in_line(state, task_id, &plan.queue_reason)?;
            checkout_queue::spawn_checkout_and_start(
                state.clone(),
                task_id.to_string(),
                plan,
                false,
            );
            return Ok(queued_task);
        }
        if let NodePlacement::Remote(ref node_id) = placement {
            state.workers.record_dispatch(node_id, task_id);
        }
        let (state, id) = (state.clone(), task_id.to_string());
        return if start.restart_resume {
            spawn_restart_resume_turn(state, id, prompt).await
        } else {
            spawn_task_turn_with_attachments(state, id, prompt, start.attachments).await
        };
    };

    let prompt = if !prompt.trim().is_empty() {
        prompt
    } else if !start.attachments.is_empty() {
        "See attached files.".to_string()
    } else {
        return Err("Task prompt cannot be empty".to_string());
    };
    store::hold_prompt(&state.db, task_id, &prompt)?;
    store::set_queued_start(&state.db, task_id, &start)?;
    let queued_task = wait_in_line(state, task_id, &reason)?;
    if let Some(node_id) = wait_offline_node {
        maybe_spawn_offline_fallback(state, task_id, &node_id);
    }
    Ok(queued_task)
}

fn show_queue_reason(state: &AppState, task: &OrchTask, reason: &str) {
    if task.queue_reason.as_deref() == Some(reason) {
        return;
    }
    let _ = store::set_queue_reason(&state.db, &task.id, Some(reason));
    if let Ok(Some(updated)) = store::get_task(&state.db, &task.id) {
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task: updated });
    }
}

fn wait_in_line(state: &AppState, task_id: &str, reason: &str) -> Result<OrchTask, String> {
    store::set_queue_reason(&state.db, task_id, Some(reason))?;
    let task = store::update_task(
        &state.db,
        task_id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Queued),
            current_activity: Some(None),
            ..Default::default()
        },
    )?
    .ok_or_else(|| format!("Task '{task_id}' not found"))?;
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: task.clone() });
    Ok(task)
}

/// why: The caller holds `lock_starts`. Waits for the thread cap only, never for load or Pause.
pub(super) async fn start_held_or_wait(
    state: &AppState,
    task: &OrchTask,
    start: &QueuedStart,
) -> Result<bool, String> {
    let settings = state.db.get_settings().unwrap_or_default();
    let project = task
        .project_id
        .as_deref()
        .and_then(|pid| state.db.get_project(pid).ok().flatten());
    let hold = state.orchestrator.update_hold();
    if hold == UpdateHold::Everything {
        if task.status != OrchTaskStatus::Queued
            || task.queue_reason.as_deref() != Some(HUB_UPDATE_WAIT_REASON)
        {
            wait_in_line(state, &task.id, HUB_UPDATE_WAIT_REASON)?;
        }
        return Ok(false);
    }
    let local_err = local_start_refusal(state, &settings);
    let placement = queued_placement(
        state,
        task,
        project.as_ref(),
        start.held.is_some(),
        local_err.as_deref(),
    );
    match &placement {
        NodePlacement::Remote(node_id) => {
            if task.node_id.as_deref() != Some(node_id.as_str()) {
                let _ = store::update_task(
                    &state.db,
                    &task.id,
                    UpdateOrchTaskParams {
                        node_id: Some(Some(node_id.clone())),
                        ..Default::default()
                    },
                );
            }
        }
        NodePlacement::WaitForNode { reason, .. } => {
            if task.status != OrchTaskStatus::Queued || task.queue_reason.as_ref() != Some(reason)
            {
                wait_in_line(state, &task.id, reason)?;
            }
            return Ok(false);
        }
        NodePlacement::Local => {
            if let Some(reason) = local_err {
                if task.status != OrchTaskStatus::Queued
                    || task.queue_reason.as_ref() != Some(&reason)
                {
                    wait_in_line(state, &task.id, &reason)?;
                }
                return Ok(false);
            }
        }
    }
    if let Some(plan) = checkout_queue::plan_checkouts(state, task, project.as_ref(), &placement) {
        if task.status != OrchTaskStatus::Queued
            || task.queue_reason.as_deref() != Some(plan.queue_reason.as_str())
        {
            wait_in_line(state, &task.id, &plan.queue_reason)?;
        }
        checkout_queue::spawn_checkout_and_start(state.clone(), task.id.clone(), plan, false);
        return Ok(false);
    }
    if let NodePlacement::Remote(ref node_id) = placement {
        state.workers.record_dispatch(node_id, &task.id);
    }
    start_held(state, task, start).await?;
    Ok(true)
}

async fn start_held(state: &AppState, task: &OrchTask, start: &QueuedStart) -> Result<(), String> {
    let prompt = resolve_held_or_goal_prompt(state, task)?;
    let held = start.held.unwrap_or_default();
    let (state, id) = (state.clone(), task.id.clone());
    state.compute.record_spawn();
    if held.keeps_resolution && !start.restart_resume {
        continue_task_turn(state, id, prompt, Vec::new()).await?;
    } else if held.pinned {
        spawn_pinned_task_turn(state, id, prompt, start.restart_resume).await?;
    } else if start.restart_resume {
        spawn_restart_resume_turn(state, id, prompt).await?;
    } else {
        spawn_task_turn(state, id, prompt).await?;
    }
    Ok(())
}

fn local_start_refusal(state: &AppState, settings: &AppSettings) -> Option<String> {
    if state.orchestrator.update_hold().holds(true) {
        return Some(HUB_UPDATE_WAIT_REASON.to_string());
    }
    evaluate_thread_cap(settings, turbo::running_here(state)).err()
}

fn local_admission_refusal(
    state: &AppState,
    settings: &AppSettings,
    force_override: bool,
) -> Option<String> {
    if state.orchestrator.update_hold().holds(true) {
        return Some(HUB_UPDATE_WAIT_REASON.to_string());
    }
    state
        .compute
        .evaluate_admission(settings, turbo::running_here(state), force_override)
        .err()
}

/// why: a turn that was held back carries on where its thread's files already are.
fn queued_placement(
    state: &AppState,
    task: &OrchTask,
    project: Option<&Project>,
    was_held: bool,
    local_err: Option<&str>,
) -> NodePlacement {
    let placed_here = task.node_id.as_deref().is_none_or(|n| n.trim().is_empty());
    let blocked_here = state.db.get_settings().is_ok_and(|s| s.local_no_project_work)
        && (state.server.is_hub()
            || task.project_id.as_deref().is_some_and(|p| !p.trim().is_empty()))
        && !super::machine_runs::is_fixed_to_machine(&state.db, &task.id).unwrap_or(false);
    if was_held && placed_here && !hub_keeps_off(state, task) && !blocked_here {
        return NodePlacement::Local;
    }
    WorkerNodeManager::select_node_for_task(state, task, project, local_err)
}

async fn collect_paused_remote_nodes(state: &AppState, queued: &[OrchTask]) -> HashSet<String> {
    let mut paused_remote_nodes: HashSet<String> = HashSet::new();
    for t in queued {
        if t.compute_paused_at.is_some()
            && !t.is_blocked()
            && !state.orchestrator.is_task_busy(&t.id).await
            && !state.orchestrator.is_merge_active(&t.id).await
        {
            if let Some(nid) = t.node_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                paused_remote_nodes.insert(nid.to_string());
            }
        }
    }
    paused_remote_nodes
}

async fn next_cap_queued(
    state: &AppState,
    except: Option<&str>,
) -> Result<Option<(OrchTask, QueuedStart)>, String> {
    if state.orchestrator.update_hold() == UpdateHold::Everything {
        return Ok(None);
    }
    let settings = state.db.get_settings().unwrap_or_default();
    let local_err = local_start_refusal(state, &settings);
    let all_queued = store::list_compute_queued_tasks(&state.db)?;
    let paused_remote_nodes = collect_paused_remote_nodes(state, &all_queued).await;
    for task in all_queued {
        if except == Some(task.id.as_str())
            || !can_leave_queue_avoiding_paused_nodes(
                state,
                &task,
                local_err.as_deref(),
                &paused_remote_nodes,
            )
            .await
        {
            continue;
        }
        if let Some(start) = store::queued_start(&state.db, &task.id)? {
            return Ok(Some((task, start)));
        }
    }
    Ok(None)
}

async fn can_leave_queue_avoiding_paused_nodes(
    state: &AppState,
    task: &OrchTask,
    local_err: Option<&str>,
    paused_remote_nodes: &HashSet<String>,
) -> bool {
    let project = task
        .project_id
        .as_deref()
        .and_then(|pid| state.db.get_project(pid).ok().flatten());
    // why: a thread waiting for one machine must not hold up those behind it in line.
    let was_held = matches!(
        store::queued_start(&state.db, &task.id),
        Ok(Some(start)) if start.held.is_some()
    );
    let placed = match queued_placement(state, task, project.as_ref(), was_held, local_err) {
        NodePlacement::WaitForNode { .. } => false,
        NodePlacement::Local => local_err.is_none(),
        NodePlacement::Remote(node_id) => {
            task.compute_paused_at.is_some() || !paused_remote_nodes.contains(&node_id)
        }
    };
    placed
        && matches!(store::awaited_run_for_task(&state.db, &task.id), Ok(None))
        && !task.is_blocked()
        && !checkout_queue::is_checkout_in_flight(&task.id)
        && !state.orchestrator.is_task_busy(&task.id).await
        && !state.orchestrator.is_merge_active(&task.id).await
        && !super::model_changes::waits_for_provider(state, task).await
}

#[cfg(test)]
async fn can_leave_queue(state: &AppState, task: &OrchTask, local_err: Option<&str>) -> bool {
    let empty = HashSet::new();
    can_leave_queue_avoiding_paused_nodes(state, task, local_err, &empty).await
}

pub async fn admit_or_queue_task(
    state: &AppState,
    task_id: &str,
    prompt: String,
    force_override: bool,
) -> Result<bool, String> {
    let _starts = state.orchestrator.lock_starts().await;
    let settings = state.db.get_settings().unwrap_or_default();
    let task = store::get_task(&state.db, task_id)?;
    let project = task
        .as_ref()
        .and_then(|t| t.project_id.as_deref())
        .and_then(|pid| state.db.get_project(pid).ok().flatten());
    let local_err = local_admission_refusal(state, &settings, force_override);
    let holds_everything = state.orchestrator.update_hold() == UpdateHold::Everything;

    let mut wait_offline_node: Option<String> = None;
    let mut chosen_placement = NodePlacement::Local;
    let wait_reason = if let Some(ref task) = task {
        let placement = WorkerNodeManager::select_node_for_task(
            state,
            task,
            project.as_ref(),
            local_err.as_deref(),
        );
        chosen_placement = placement.clone();
        match placement {
            _ if holds_everything => Some(HUB_UPDATE_WAIT_REASON.to_string()),
            NodePlacement::Remote(node_id) => {
                if task.node_id.as_deref() != Some(node_id.as_str()) {
                    let _ = store::update_task(
                        &state.db,
                        task_id,
                        UpdateOrchTaskParams {
                            node_id: Some(Some(node_id.clone())),
                            ..Default::default()
                        },
                    );
                }
                None
            }
            NodePlacement::WaitForNode { node_id, reason } => {
                wait_offline_node = Some(node_id);
                Some(reason)
            }
            NodePlacement::Local => local_err,
        }
    } else {
        local_err
    };

    if let Some(reason) = wait_reason {
        store::hold_prompt(&state.db, task_id, &prompt)?;
        wait_in_line(state, task_id, &reason)?;
        if let Some(node_id) = wait_offline_node {
            maybe_spawn_offline_fallback(state, task_id, &node_id);
        }
        return Ok(true);
    }

    if let Some(ref t) = task {
        if let Some(plan) =
            checkout_queue::plan_checkouts(state, t, project.as_ref(), &chosen_placement)
        {
            store::hold_prompt(&state.db, task_id, &prompt)?;
            store::set_queued_start(
                &state.db,
                task_id,
                &QueuedStart {
                    attachments: Vec::new(),
                    restart_resume: false,
                    held: None,
                },
            )?;
            wait_in_line(state, task_id, &plan.queue_reason)?;
            checkout_queue::spawn_checkout_and_start(
                state.clone(),
                task_id.to_string(),
                plan,
                false,
            );
            return Ok(true);
        }
    }

    if let NodePlacement::Remote(ref node_id) = chosen_placement {
        state.workers.record_dispatch(node_id, task_id);
    }
    store::set_queue_reason(&state.db, task_id, None)?;
    state.compute.record_spawn();
    spawn_task_turn(state.clone(), task_id.to_string(), prompt).await?;
    Ok(false)
}

pub async fn release_next_cap_queued(state: &AppState) -> bool {
    if state.orchestrator.in_startup_recovery() {
        return false;
    }
    let _starts = state.orchestrator.lock_starts().await;
    let (task, start) = match next_cap_queued(state, None).await {
        Ok(Some(next)) => next,
        Ok(None) => return false,
        Err(err) => {
            eprintln!("[ticket_manager] cannot look for waiting threads: {err}");
            return false;
        }
    };
    match start_held_or_wait(state, &task, &start).await {
        Ok(true) => {
            state.compute.notify_change();
            true
        }
        Ok(false) => false,
        Err(err) => {
            eprintln!("[ticket_manager] failed to start waiting task {}: {err}", task.id);
            if !err.contains("already running") {
                give_up_on_held(state, &task, start.restart_resume, err);
            }
            false
        }
    }
}

/// why: A start that keeps failing must not stay first in line and block every thread behind it.
fn give_up_on_held(state: &AppState, task: &OrchTask, restart_resume: bool, error: String) {
    let outcome = if restart_resume {
        super::restart_resume::pause_unresumable(state, &task.id, &error)
    } else if task.parent_task_id.is_some() {
        super::subthreads::fail_unstarted(state, &task.id, error).map(|_| ())
    } else {
        store::update_task(
            &state.db,
            &task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Paused),
                current_activity: Some(Some(format!("Could not start: {error}"))),
                ..Default::default()
            },
        )
        .map(|updated| {
            if let Some(task) = updated {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskUpdated { task });
            }
        })
    };
    if let Err(e) = outcome {
        eprintln!("[ticket_manager] failed to take {} out of the queue: {e}", task.id);
    }
}

pub(crate) async fn pause_running_task_for_compute_trigger(
    state: &AppState,
    trigger: &AutoPauseTrigger,
) -> bool {
    let active_tasks = turbo::running_here(state);
    if active_tasks == 0 || (active_tasks == 1 && !trigger.is_ram_safety_cap) {
        return false;
    }
    let now = Instant::now();
    let mut preferred = Vec::new();
    let mut fallback = Vec::new();
    for (task_id, _) in state.orchestrator.active_compute_pause_candidates().await {
        let Ok(Some(task)) = store::get_task(&state.db, &task_id) else {
            continue;
        };
        if task.status != OrchTaskStatus::Running
            || task.node_id.as_deref().is_some_and(|n| !n.trim().is_empty())
            || task.merge_in_progress
            || state.orchestrator.is_merge_active(&task.id).await
        {
            continue;
        }
        if is_within_compute_resume_grace(&task.id, now) {
            fallback.push(task.id);
        } else {
            preferred.push(task.id);
        }
    }
    for task_id in preferred.into_iter().chain(fallback) {
        if state
            .orchestrator
            .pause_active_task_for_compute(&task_id, trigger.reason.clone())
            .await
        {
            clear_compute_resume(&task_id);
            state.compute.record_auto_pause();
            state.compute.notify_change();
            return true;
        }
    }
    false
}

pub async fn maybe_auto_pause_running_task(state: &AppState) -> bool {
    if state.orchestrator.in_startup_recovery() {
        return false;
    }
    let settings = state.db.get_settings().unwrap_or_default();
    let active_tasks = turbo::running_here(state);
    let Some(trigger) = state.compute.evaluate_auto_pause(&settings, active_tasks) else {
        return false;
    };
    pause_running_task_for_compute_trigger(state, &trigger).await
}

fn is_remote_pinned_task(task: &OrchTask) -> bool {
    if task.node_id.as_deref().is_some_and(|n| !n.trim().is_empty()) {
        return true;
    }
    task.requested_node_id
        .as_deref()
        .map(str::trim)
        .is_some_and(|n| {
            !n.is_empty() && !n.eq_ignore_ascii_case("local") && !n.eq_ignore_ascii_case("auto")
        })
}

pub async fn refresh_compute_paused_reasons(state: &AppState, reason: &str) {
    let Ok(queued) = store::list_compute_queued_tasks(&state.db) else {
        return;
    };
    let formatted = format!("Paused for compute: {reason}");
    for task in queued {
        if task.compute_paused_at.is_none() || is_remote_pinned_task(&task) {
            continue;
        }
        if task.queue_reason.as_deref() != Some(formatted.as_str()) {
            let _ = store::set_queue_reason(&state.db, &task.id, Some(&formatted));
            if let Ok(Some(updated)) = store::get_task(&state.db, &task.id) {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskUpdated { task: updated });
            }
        }
    }
}

pub async fn release_next_compute_queued(state: &AppState) -> bool {
    if state.orchestrator.in_startup_recovery() {
        return false;
    }
    let _starts = state.orchestrator.lock_starts().await;
    let settings = state.db.get_settings().unwrap_or_default();
    let mut queued = match store::list_compute_queued_tasks(&state.db) {
        Ok(list) => list,
        Err(_) => return false,
    };
    queued.retain(|task| matches!(store::awaited_run_for_task(&state.db, &task.id), Ok(None)));

    let hold = state.orchestrator.update_hold();
    if hold != UpdateHold::None {
        for task in &queued {
            let runs_here = task.node_id.as_deref().is_none_or(|n| n.trim().is_empty());
            if hold.holds(runs_here)
                && matches!(store::queued_start(&state.db, &task.id), Ok(None))
            {
                show_queue_reason(state, task, HUB_UPDATE_WAIT_REASON);
            }
        }
    }
    if hold == UpdateHold::Everything {
        return false;
    }
    let local_err = local_admission_refusal(state, &settings, false);
    let paused_remote_nodes = collect_paused_remote_nodes(state, &queued).await;
    let mut compute_queued = Vec::new();
    let mut next_task = None;
    for task in queued {
        let waits_for_cap_only = !matches!(store::queued_start(&state.db, &task.id), Ok(None));
        if !waits_for_cap_only {
            if next_task.is_none()
                && can_leave_queue_avoiding_paused_nodes(
                    state,
                    &task,
                    local_err.as_deref(),
                    &paused_remote_nodes,
                )
                .await
            {
                next_task = Some(task.clone());
            }
            compute_queued.push(task);
        }
    }
    let Some(task) = next_task else {
        for queued_task in compute_queued {
            if is_remote_pinned_task(&queued_task) {
                if queued_task.compute_paused_at.is_none() {
                    let proj = queued_task
                        .project_id
                        .as_deref()
                        .and_then(|pid| state.db.get_project(pid).ok().flatten());
                    if let NodePlacement::WaitForNode { reason, .. } =
                        WorkerNodeManager::select_node_for_task(
                            state,
                            &queued_task,
                            proj.as_ref(),
                            local_err.as_deref(),
                        )
                    {
                        if queued_task.queue_reason.as_deref() != Some(reason.as_str()) {
                            let _ =
                                store::set_queue_reason(&state.db, &queued_task.id, Some(&reason));
                            if let Ok(Some(updated)) = store::get_task(&state.db, &queued_task.id) {
                                state
                                    .orchestrator
                                    .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                            }
                        }
                    }
                }
                continue;
            }
            if let Some(ref reason) = local_err {
                if queued_task.queue_reason.as_deref() == Some(HUB_UPDATE_WAIT_REASON) {
                    if hold == UpdateHold::None {
                        show_queue_reason(state, &queued_task, reason);
                    }
                    continue;
                }
                if queued_task.compute_paused_at.is_none() {
                    continue;
                }
                if hold == UpdateHold::None {
                    let formatted = format!("Paused for compute: {reason}");
                    show_queue_reason(state, &queued_task, &formatted);
                }
            }
        }
        return false;
    };
    let project = task
        .project_id
        .as_deref()
        .and_then(|pid| state.db.get_project(pid).ok().flatten());
    let wait_reason = match WorkerNodeManager::select_node_for_task(
        state,
        &task,
        project.as_ref(),
        local_err.as_deref(),
    ) {
        NodePlacement::Remote(node_id) => {
            if task.node_id.as_deref() != Some(node_id.as_str()) {
                let _ = store::update_task(
                    &state.db,
                    &task.id,
                    UpdateOrchTaskParams {
                        node_id: Some(Some(node_id.clone())),
                        ..Default::default()
                    },
                );
            }
            state.workers.record_dispatch(&node_id, &task.id);
            None
        }
        NodePlacement::WaitForNode { reason, .. } => Some((true, reason)),
        NodePlacement::Local => local_err.map(|r| (false, r)),
    };
    if let Some((is_remote_reason, reason)) = wait_reason {
        if is_remote_reason {
            if task.compute_paused_at.is_none()
                && task.queue_reason.as_deref() != Some(reason.as_str())
            {
                let _ = store::set_queue_reason(&state.db, &task.id, Some(&reason));
                if let Ok(Some(updated)) = store::get_task(&state.db, &task.id) {
                    state
                        .orchestrator
                        .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                }
            }
        } else {
            for queued_task in compute_queued {
                if is_remote_pinned_task(&queued_task) {
                    continue;
                }
                if queued_task.id != task.id && queued_task.compute_paused_at.is_none() {
                    continue;
                }
                let formatted = if queued_task.compute_paused_at.is_some() {
                    format!("Paused for compute: {reason}")
                } else {
                    reason.clone()
                };
                if queued_task.queue_reason.as_deref() != Some(formatted.as_str()) {
                    let _ = store::set_queue_reason(&state.db, &queued_task.id, Some(&formatted));
                    if let Ok(Some(updated)) = store::get_task(&state.db, &queued_task.id) {
                        state
                            .orchestrator
                            .publish_event(state, OrchEvent::TaskUpdated { task: updated });
                    }
                }
            }
        }
        return false;
    }

    if let Err(err) = start_held(state, &task, &QueuedStart::default()).await {
        eprintln!(
            "[ticket_manager] failed to start compute-queued task {}: {err}",
            task.id
        );
        if !err.contains("already running") {
            give_up_on_held(state, &task, false, err);
            state.compute.notify_change();
        }
        return false;
    }

    if task.compute_paused_at.is_some() {
        record_compute_resume(&task.id);
    }
    state.compute.notify_change();
    true
}

pub async fn start_retargeted_queued_task(state: &AppState, task_id: &str) -> Result<bool, String> {
    let _starts = state.orchestrator.lock_starts().await;
    let Some(task) = store::get_task(&state.db, task_id)? else {
        return Ok(false);
    };
    if task.is_blocked() || state.orchestrator.is_task_busy(task_id).await {
        return Ok(false);
    }
    if let Some(start) = store::queued_start(&state.db, task_id)? {
        let started = start_held_or_wait(state, &task, &start).await?;
        if started {
            state.compute.notify_change();
        }
        return Ok(started);
    }

    let settings = state.db.get_settings().unwrap_or_default();
    let project = task
        .project_id
        .as_deref()
        .and_then(|pid| state.db.get_project(pid).ok().flatten());
    let local_err = local_admission_refusal(state, &settings, false);
    if state.orchestrator.update_hold() == UpdateHold::Everything {
        wait_in_line(state, &task.id, HUB_UPDATE_WAIT_REASON)?;
        return Ok(false);
    }
    match WorkerNodeManager::select_node_for_task(
        state,
        &task,
        project.as_ref(),
        local_err.as_deref(),
    ) {
        NodePlacement::Remote(node_id) => {
            if task.node_id.as_deref() != Some(node_id.as_str()) {
                let _ = store::update_task(
                    &state.db,
                    &task.id,
                    UpdateOrchTaskParams {
                        node_id: Some(Some(node_id)),
                        ..Default::default()
                    },
                );
            }
        }
        NodePlacement::WaitForNode { reason, .. } => {
            wait_in_line(state, &task.id, &reason)?;
            return Ok(false);
        }
        NodePlacement::Local => {
            if let Some(reason) = local_err {
                wait_in_line(state, &task.id, &reason)?;
                return Ok(false);
            }
        }
    }
    start_held(state, &task, &QueuedStart::default()).await?;
    state.compute.notify_change();
    Ok(true)
}

pub(super) fn maybe_spawn_offline_fallback(state: &AppState, task_id: &str, node_id: &str) {
    if node_id.eq_ignore_ascii_case("auto") || node_id.eq_ignore_ascii_case("local") {
        return;
    }
    match state.db.get_worker_node(node_id) {
        Ok(None) => {
            super::node_routing::spawn_offline_fallback_evaluation(
                state.clone(),
                task_id.to_string(),
                node_id.to_string(),
                node_id.to_string(),
            );
        }
        Ok(Some(node)) => {
            let unavailable = !node.enabled
                || matches!(
                    node.status,
                    crate::worker::protocol::WorkerNodeStatus::Offline
                        | crate::worker::protocol::WorkerNodeStatus::Draining
                )
                || super::nodes::protocol_mismatch_version(&node).is_some();
            if unavailable {
                super::node_routing::spawn_offline_fallback_evaluation(
                    state.clone(),
                    task_id.to_string(),
                    node.id,
                    node.name,
                );
            }
        }
        Err(_) => {}
    }
}

pub async fn force_start_queued_task(state: &AppState, task_id: &str) -> Result<OrchTask, String> {
    let _starts = state.orchestrator.lock_starts().await;
    let mut task = store::get_task(&state.db, task_id)?
        .ok_or_else(|| format!("Task '{task_id}' not found"))?;
    if task.is_blocked() {
        return Err(
            super::blockers::refusal(&task).unwrap_or_else(|| format!("Task '{task_id}' is blocked"))
        );
    }
    if state.orchestrator.is_task_busy(&task.id).await {
        return Err(format!("Task '{task_id}' is already running"));
    }

    let was_compute_paused = task.compute_paused_at.is_some();
    let restart_resume =
        store::queued_start(&state.db, &task.id)?.is_some_and(|s| s.restart_resume);
    let project = task
        .project_id
        .as_deref()
        .and_then(|pid| state.db.get_project(pid).ok().flatten());
    let placement = match task
        .node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(node_id) => NodePlacement::Remote(node_id.to_string()),
        None => WorkerNodeManager::select_node_for_task(state, &task, project.as_ref(), None),
    };
    let has_project = task
        .project_id
        .as_deref()
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    let local_blocked = has_project
        && state.db.get_settings().is_ok_and(|s| s.local_no_project_work);
    // why: Start now skips waiting for capacity, but must not turn a hub wait into a run here.
    if state.server.is_hub() || local_blocked {
        match &placement {
            NodePlacement::WaitForNode { reason, .. } => {
                return wait_in_line(state, &task.id, reason);
            }
            NodePlacement::Remote(node_id) if task.node_id.is_none() => {
                task = store::update_task(
                    &state.db,
                    &task.id,
                    UpdateOrchTaskParams {
                        node_id: Some(Some(node_id.clone())),
                        ..Default::default()
                    },
                )?
                .ok_or_else(|| format!("Task '{task_id}' not found"))?;
            }
            _ => {}
        }
    }
    if let Some(plan) = checkout_queue::plan_checkouts(state, &task, project.as_ref(), &placement) {
        if checkout_queue::is_checkout_in_flight(&task.id) {
            return Ok(task);
        }
        if store::queued_start(&state.db, &task.id)?.is_none() {
            store::set_queued_start(
                &state.db,
                &task.id,
                &QueuedStart {
                    attachments: Vec::new(),
                    restart_resume,
                    held: None,
                },
            )?;
        }
        let _ = store::update_task(
            &state.db,
            &task.id,
            UpdateOrchTaskParams {
                error: Some(None),
                ..Default::default()
            },
        );
        let queued = wait_in_line(state, &task.id, &plan.queue_reason)?;
        checkout_queue::spawn_checkout_and_start(state.clone(), task.id.clone(), plan, true);
        return Ok(queued);
    }

    let prompt = resolve_held_or_goal_prompt(state, &task)?;
    if let Some(ref node_id) = task.node_id {
        if !node_id.trim().is_empty() {
            state.workers.record_dispatch(node_id, &task.id);
        }
    }
    state.compute.record_spawn();
    if was_compute_paused {
        spawn_pinned_task_turn(state.clone(), task.id.clone(), prompt, restart_resume).await?;
    } else if restart_resume {
        spawn_restart_resume_turn(state.clone(), task.id.clone(), prompt).await?;
    } else {
        spawn_task_turn(state.clone(), task.id.clone(), prompt).await?;
    }

    state.compute.notify_change();
    store::get_task(&state.db, &task.id)?
        .ok_or_else(|| format!("Task '{task_id}' vanished after start"))
}

pub(super) async fn resume_after_checkout(
    state: &AppState,
    task_id: &str,
) -> Result<bool, String> {
    let _starts = state.orchestrator.lock_starts().await;
    let Some(task) = store::get_task(&state.db, task_id)? else {
        return Ok(false);
    };
    if task.status != OrchTaskStatus::Queued
        || task.is_blocked()
        || state.orchestrator.is_task_busy(task_id).await
    {
        return Ok(false);
    }
    let start = store::queued_start(&state.db, task_id)?.unwrap_or(QueuedStart {
        attachments: Vec::new(),
        restart_resume: false,
        held: None,
    });
    let started = start_held_or_wait(state, &task, &start).await?;
    if started {
        state.compute.notify_change();
    }
    Ok(started)
}

pub async fn retry_checkout_for_resume(
    state: &AppState,
    task_id: &str,
    prompt: &str,
) -> Result<Option<OrchTask>, String> {
    let _starts = state.orchestrator.lock_starts().await;
    let Some(task) = store::get_task(&state.db, task_id)? else {
        return Ok(None);
    };
    let project = task
        .project_id
        .as_deref()
        .and_then(|pid| state.db.get_project(pid).ok().flatten());
    let placement = match task
        .node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(node_id) => NodePlacement::Remote(node_id.to_string()),
        None => WorkerNodeManager::select_node_for_task(state, &task, project.as_ref(), None),
    };
    let Some(plan) = checkout_queue::plan_checkouts(state, &task, project.as_ref(), &placement)
    else {
        return Ok(None);
    };
    if checkout_queue::is_checkout_in_flight(&task.id) {
        return Ok(Some(task));
    }
    if store::held_prompt(&state.db, &task.id)?.is_none() && !prompt.trim().is_empty() {
        store::hold_prompt(&state.db, &task.id, prompt)?;
    }
    if store::queued_start(&state.db, &task.id)?.is_none() {
        store::set_queued_start(
            &state.db,
            &task.id,
            &QueuedStart {
                attachments: Vec::new(),
                restart_resume: false,
                held: None,
            },
        )?;
    }
    let _ = store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            error: Some(None),
            ..Default::default()
        },
    );
    let queued = wait_in_line(state, &task.id, &plan.queue_reason)?;
    checkout_queue::spawn_checkout_and_start(state.clone(), task.id.clone(), plan, true);
    Ok(Some(queued))
}

pub async fn maybe_run_autopilot_tick(state: &AppState) {
    let settings = state.db.get_settings().unwrap_or_default();
    if !settings.ticket_manager_autopilot
        || settings.compute_queue_paused
        || state.orchestrator.update_hold() == UpdateHold::Everything
        || ExternalIntegrations::linear_api_key(&settings).is_none()
    {
        return;
    }
    if !store::list_compute_queued_tasks(&state.db)
        .unwrap_or_default()
        .is_empty()
    {
        return;
    }
    if state
        .compute
        .evaluate_admission(&settings, turbo::running_here(state), false)
        .is_err()
    {
        return;
    }

    let waves = get_ticket_waves(state, LinearIssueScope::Me, false).await;
    if !waves.configured || waves.error.is_some() {
        return;
    }

    let Some(candidate) = waves
        .candidates
        .into_iter()
        .find(|c| c.readiness == TicketReadiness::Ready && c.active_thread_ids.is_empty())
    else {
        return;
    };

    let _ = spawn_ticket_batch(
        state,
        TicketBatchSpawnRequest {
            items: vec![TicketBatchSpawnItem {
                identifier: candidate.identifier,
                project_id: candidate.target_project_id,
                kind: Some("plan".to_string()),
                allow_multiple: false,
                requested_node_id: None,
            }],
            serialize_related: Some(true),
        },
    )
    .await;
}

fn resolve_held_or_goal_prompt(state: &AppState, task: &OrchTask) -> Result<String, String> {
    let has_held = store::held_prompt(&state.db, &task.id)?
        .is_some_and(|p| !p.trim().is_empty());
    // why: runner::start_turn replaces DEFAULT_RESUME_PROMPT with held_prompt and clears both held_prompt and block_note once the turn actually starts.
    if has_held {
        Ok(super::routes::DEFAULT_RESUME_PROMPT.to_string())
    } else {
        Ok(task.goal.clone())
    }
}

fn resolve_ticket_kind(raw_kind: Option<&str>) -> (&'static str, &'static str) {
    match raw_kind.map(|k| k.trim().to_ascii_lowercase()).as_deref() {
        Some("research") => ("research", "codebase_research"),
        Some("run") => ("run", "mechanical_edit"),
        _ => ("plan", "feature_spec"),
    }
}

fn build_ticket_prompt(candidate: &TicketWaveCandidate, kind: &str) -> String {
    let mut lines = vec![
        format!("Work on Linear ticket {}: {}", candidate.identifier, candidate.title),
        format!("URL: {}", candidate.url),
        format!(
            "Priority: {} ({})",
            candidate.priority_label, candidate.priority
        ),
        format!("State: {} ({})", candidate.state_name, candidate.state_type),
    ];

    if !candidate.blocked_by_keys.is_empty() {
        lines.push(format!("Blocked by: {}", candidate.blocked_by_keys.join(", ")));
    }
    if !candidate.blocks_keys.is_empty() {
        lines.push(format!("Blocks: {}", candidate.blocks_keys.join(", ")));
    }
    if !candidate.related_keys.is_empty() {
        lines.push(format!("Related: {}", candidate.related_keys.join(", ")));
    }

    lines.push(String::new());
    match kind {
        "research" => {
            lines.push(
                "Inspect the ticket details and relevant codebase thoroughly, then publish your findings and recommendations without modifying code."
                    .to_string(),
            );
        }
        "run" => {
            lines.push(
                "Fetch the full ticket context from Linear, implement the requested change in this workspace, verify it, and hand over with a summary."
                    .to_string(),
            );
        }
        _ => {
            lines.push(
                "Fetch the full ticket context from Linear, inspect the codebase, and propose a Stage-1 plan before making edits."
                    .to_string(),
            );
        }
    }

    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Attachment, PatchSettingsReq};
    use std::time::Duration;

    struct Fixture {
        state: AppState,
        dir: std::path::PathBuf,
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Fixture {
        fn new(cap: u32) -> Self {
            let dir = std::env::temp_dir().join(format!("roger-thread-cap-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let db = crate::db::Database::open(&dir).unwrap();
            let agents = crate::runtime::agent_registry::AgentRegistry::open(&dir).unwrap();
            agents.register_fast_mock();
            let state = AppState::new_with_data_dir(db, agents, dir.clone(), 0);
            state
                .db
                .patch_settings(PatchSettingsReq {
                    compute_max_concurrent_tasks: Some(cap),
                    ..Default::default()
                })
                .unwrap();
            Self { state, dir }
        }

        fn thread(&self) -> String {
            store::create_task(
                &self.state.db,
                CreateOrchTaskParams {
                    title: "Thread".into(),
                    goal: "Work".into(),
                    agent_id: "mock".into(),
                    model: "mock-default".into(),
                    ..Default::default()
                },
            )
            .unwrap()
            .id
        }

        fn held_open(&self, id: &str) -> String {
            format!("holdturn={}", self.dir.join(id).display())
        }

        async fn start(&self, id: &str, attachments: Vec<Attachment>) -> OrchTask {
            start_new_thread(&self.state, id, self.held_open(id), attachments)
                .await
                .unwrap()
        }

        async fn finish(&self, id: &str) {
            std::fs::write(self.dir.join(id), "").unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(20);
            while self.state.orchestrator.is_task_active(id).await {
                assert!(std::time::Instant::now() < deadline, "turn never finished: {:?}", self.get(id));
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }

        async fn stop_all(&self) {
            for task in store::list_tasks(&self.state.db, None, None, None).unwrap() {
                self.state.orchestrator.stop_active_task(&task.id).await;
            }
        }

        fn get(&self, id: &str) -> OrchTask {
            store::get_task(&self.state.db, id).unwrap().unwrap()
        }

        fn sent(&self, id: &str) -> Vec<(String, Vec<String>)> {
            store::list_task_messages(&self.state.db, id)
                .unwrap()
                .into_iter()
                .filter(|m| m.role == "user")
                .map(|m| (m.content, m.attachments.into_iter().map(|a| a.id).collect()))
                .collect()
        }
    }

    fn attachment(id: &str) -> Attachment {
        Attachment {
            id: id.into(),
            filename: format!("{id}.txt"),
            original_name: format!("{id}.txt"),
            mime: "text/plain".into(),
            size: 1,
            url: format!("/api/attachments/{id}.txt"),
            is_image: false,
            created_at: store::now_rfc3339(),
        }
    }

    #[tokio::test]
    async fn a_new_thread_waits_for_a_free_place_and_keeps_its_attachments() {
        let f = Fixture::new(1);
        let (first, second, third) = (f.thread(), f.thread(), f.thread());
        assert_eq!(f.start(&first, Vec::new()).await.status, OrchTaskStatus::Running);
        let queued = f.start(&second, vec![attachment("shot")]).await;
        assert_eq!(queued.status, OrchTaskStatus::Queued);
        assert_eq!(queued.queue_reason.as_deref(), Some("Waiting for a free thread (1/1 running)"));
        f.start(&third, Vec::new()).await;
        assert!(f.sent(&second).is_empty());
        assert!(!release_next_cap_queued(&f.state).await);

        f.finish(&first).await;
        assert!(release_next_cap_queued(&f.state).await);
        let started = f.get(&second);
        assert_eq!(started.status, OrchTaskStatus::Running);
        assert!(started.queue_reason.is_none());
        assert_eq!(f.sent(&second), [(f.held_open(&second), vec!["shot".to_string()])]);
        assert!(store::queued_start(&f.state.db, &second).unwrap().is_none());
        assert_eq!(f.get(&third).status, OrchTaskStatus::Queued);
        f.stop_all().await;
    }

    #[tokio::test]
    async fn pause_and_high_load_do_not_hold_a_new_thread() {
        let f = Fixture::new(4);
        let settings = f
            .state
            .db
            .patch_settings(PatchSettingsReq {
                compute_queue_paused: Some(true),
                ..Default::default()
            })
            .unwrap();
        f.state
            .compute
            .ingest_sample(99.0, None, None, 99.0, 31.7, 32.0, &settings, 1, 0);
        let (first, second) = (f.thread(), f.thread());
        assert_eq!(f.start(&first, Vec::new()).await.status, OrchTaskStatus::Running);
        assert_eq!(f.start(&second, Vec::new()).await.status, OrchTaskStatus::Running);
        f.stop_all().await;
    }

    #[tokio::test]
    async fn nothing_waits_with_caps_off() {
        let f = Fixture::new(1);
        f.state
            .db
            .patch_settings(PatchSettingsReq {
                compute_caps_enabled: Some(false),
                ..Default::default()
            })
            .unwrap();
        let (first, second) = (f.thread(), f.thread());
        f.start(&first, Vec::new()).await;
        assert_eq!(f.start(&second, Vec::new()).await.status, OrchTaskStatus::Running);
        f.stop_all().await;
    }

    #[tokio::test]
    async fn two_starts_cannot_both_take_the_last_place() {
        let f = Fixture::new(1);
        let (first, second) = (f.thread(), f.thread());
        let (a, b) = tokio::join!(f.start(&first, Vec::new()), f.start(&second, Vec::new()));
        let mut statuses = [a.status.as_str(), b.status.as_str()];
        statuses.sort_unstable();
        assert_eq!(statuses, ["queued", "running"]);
        f.stop_all().await;
    }

    #[tokio::test]
    async fn a_message_starts_at_once_and_keeps_what_the_queued_thread_held() {
        let f = Fixture::new(1);
        let (first, existing, queued) = (f.thread(), f.thread(), f.thread());
        f.start(&first, Vec::new()).await;
        f.start(&queued, vec![attachment("held")]).await;

        for (id, content) in [(&existing, "Reply"), (&queued, "Also this")] {
            let (task, waits) = super::super::runner::send_or_queue_task_message(
                f.state.clone(),
                id.clone(),
                content.into(),
                vec![attachment("new")],
            )
            .await
            .unwrap();
            assert!(!waits);
            assert_eq!(task.status, OrchTaskStatus::Running);
        }
        let expected = format!("{}\n\nAlso this", f.held_open(&queued));
        assert_eq!(
            f.sent(&queued),
            [(expected, vec!["held".to_string(), "new".to_string()])]
        );
        assert!(store::queued_start(&f.state.db, &queued).unwrap().is_none());
        f.stop_all().await;
    }

    #[tokio::test]
    async fn start_now_passes_what_was_held_and_cancel_forgets_it() {
        let f = Fixture::new(1);
        let (first, second, third) = (f.thread(), f.thread(), f.thread());
        f.start(&first, Vec::new()).await;
        f.start(&second, vec![attachment("shot")]).await;
        f.start(&third, vec![attachment("other")]).await;

        force_start_queued_task(&f.state, &second).await.unwrap();
        assert_eq!(f.sent(&second), [(f.held_open(&second), vec!["shot".to_string()])]);

        super::super::routes::cancel_task_impl(&f.state, &third).await.unwrap();
        assert!(store::queued_start(&f.state.db, &third).unwrap().is_none());
        f.stop_all().await;
    }

    #[tokio::test]
    async fn a_thread_held_for_load_does_not_hold_up_one_held_for_the_cap() {
        let f = Fixture::new(1);
        f.state
            .db
            .patch_settings(PatchSettingsReq {
                compute_queue_paused: Some(true),
                ..Default::default()
            })
            .unwrap();
        let (ticket, first, second) = (f.thread(), f.thread(), f.thread());
        assert!(admit_or_queue_task(&f.state, &ticket, f.held_open(&ticket), false)
            .await
            .unwrap());
        f.start(&first, Vec::new()).await;
        f.start(&second, Vec::new()).await;
        f.finish(&first).await;

        assert!(release_next_cap_queued(&f.state).await);
        assert_eq!(f.get(&second).status, OrchTaskStatus::Running);
        assert_eq!(f.get(&ticket).status, OrchTaskStatus::Queued);
        f.stop_all().await;
    }

    async fn wait_for_queued(f: &Fixture, id: &str) -> OrchTask {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            let task = f.get(id);
            if task.status == OrchTaskStatus::Queued && !f.state.orchestrator.is_task_active(id).await {
                return task;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "task {id} never transitioned to queued: {task:?}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn auto_pause_picks_newest_running_thread_and_requeues_for_compute() {
        let f = Fixture::new(4);
        let (first, second) = (f.thread(), f.thread());
        assert_eq!(f.start(&first, Vec::new()).await.status, OrchTaskStatus::Running);
        tokio::time::sleep(Duration::from_millis(15)).await;
        assert_eq!(f.start(&second, Vec::new()).await.status, OrchTaskStatus::Running);

        let trigger = AutoPauseTrigger {
            reason: "CPU 95% > 80%".to_string(),
            is_ram_safety_cap: false,
        };
        assert!(pause_running_task_for_compute_trigger(&f.state, &trigger).await);

        let paused = wait_for_queued(&f, &second).await;
        assert!(paused.compute_paused_at.is_some());
        assert!(
            paused
                .queue_reason
                .as_deref()
                .is_some_and(|r| r.starts_with("Paused for compute:")),
            "unexpected queue_reason: {:?}",
            paused.queue_reason
        );
        assert!(store::held_prompt(&f.state.db, &second).unwrap().is_some());
        assert_eq!(f.get(&first).status, OrchTaskStatus::Running);
        f.stop_all().await;
    }

    #[tokio::test]
    async fn auto_pause_keeps_last_thread_unless_ram_safety_cap() {
        let f = Fixture::new(4);
        let only = f.thread();
        assert_eq!(f.start(&only, Vec::new()).await.status, OrchTaskStatus::Running);

        let cpu_trigger = AutoPauseTrigger {
            reason: "CPU 95% > 80%".to_string(),
            is_ram_safety_cap: false,
        };
        assert!(!pause_running_task_for_compute_trigger(&f.state, &cpu_trigger).await);
        assert_eq!(f.get(&only).status, OrchTaskStatus::Running);

        let ram_trigger = AutoPauseTrigger {
            reason: "RAM 96% > 92%".to_string(),
            is_ram_safety_cap: true,
        };
        assert!(pause_running_task_for_compute_trigger(&f.state, &ram_trigger).await);
        let paused = wait_for_queued(&f, &only).await;
        assert!(paused.compute_paused_at.is_some());
        f.stop_all().await;
    }

    #[tokio::test]
    async fn auto_paused_thread_resumes_ahead_of_never_started_queued_thread_and_pins_on_force_start() {
        let f = Fixture::new(4);
        let (never_started, first, second) = (f.thread(), f.thread(), f.thread());
        f.state
            .db
            .patch_settings(PatchSettingsReq {
                compute_queue_paused: Some(true),
                ..Default::default()
            })
            .unwrap();
        assert!(admit_or_queue_task(&f.state, &never_started, f.held_open(&never_started), false)
            .await
            .unwrap());
        assert_eq!(f.get(&never_started).status, OrchTaskStatus::Queued);

        assert_eq!(f.start(&first, Vec::new()).await.status, OrchTaskStatus::Running);
        tokio::time::sleep(Duration::from_millis(15)).await;
        assert_eq!(f.start(&second, Vec::new()).await.status, OrchTaskStatus::Running);

        let trigger = AutoPauseTrigger {
            reason: "CPU 95% > 80%".to_string(),
            is_ram_safety_cap: false,
        };
        assert!(pause_running_task_for_compute_trigger(&f.state, &trigger).await);
        wait_for_queued(&f, &second).await;

        let settings = f
            .state
            .db
            .patch_settings(PatchSettingsReq {
                compute_queue_paused: Some(false),
                ..Default::default()
            })
            .unwrap();
        f.state
            .compute
            .ingest_sample(10.0, None, None, 20.0, 6.4, 32.0, &settings, 1, 2);

        assert!(!release_next_compute_queued(&f.state).await);
        assert_eq!(
            f.get(&second).queue_reason.as_deref(),
            Some("Paused for compute: Cooling after auto-pause (20s)")
        );

        f.state
            .db
            .patch_settings(PatchSettingsReq {
                compute_caps_enabled: Some(false),
                ..Default::default()
            })
            .unwrap();
        assert!(release_next_compute_queued(&f.state).await);
        assert_eq!(f.get(&second).status, OrchTaskStatus::Running);
        assert_eq!(f.get(&never_started).status, OrchTaskStatus::Queued);

        f.state
            .db
            .patch_settings(PatchSettingsReq {
                compute_caps_enabled: Some(true),
                ..Default::default()
            })
            .unwrap();
        assert!(pause_running_task_for_compute_trigger(&f.state, &trigger).await);
        wait_for_queued(&f, &first).await;
        assert_eq!(f.get(&second).status, OrchTaskStatus::Running);

        force_start_queued_task(&f.state, &first).await.unwrap();
        assert_eq!(f.get(&first).status, OrchTaskStatus::Running);

        assert!(pause_running_task_for_compute_trigger(&f.state, &trigger).await);
        wait_for_queued(&f, &second).await;
        assert_eq!(f.get(&first).status, OrchTaskStatus::Running);
        f.stop_all().await;
    }

    #[tokio::test]
    async fn a_compute_queued_thread_that_cannot_start_does_not_block_those_behind_it() {
        let f = Fixture::new(4);
        f.state
            .db
            .patch_settings(PatchSettingsReq {
                compute_queue_paused: Some(true),
                ..Default::default()
            })
            .unwrap();
        let repo = f.dir.join("moved-repo");
        std::fs::create_dir_all(&repo).unwrap();
        let project = f
            .state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "Moved".into(),
                path: Some(repo.to_string_lossy().to_string()),
                color: "#1884fc".into(),
                ..Default::default()
            })
            .unwrap();
        std::fs::remove_dir_all(&repo).unwrap();
        let in_lost_repo = |parent_task_id: Option<String>| {
            store::create_task(
                &f.state.db,
                CreateOrchTaskParams {
                    title: "Lost repo".into(),
                    goal: "Work".into(),
                    project_id: Some(project.id.clone()),
                    parent_task_id,
                    agent_id: "mock".into(),
                    model: "mock-default".into(),
                    ..Default::default()
                },
            )
            .unwrap()
            .id
        };
        let parent = f.thread();
        let top = in_lost_repo(None);
        let sub = in_lost_repo(Some(parent));
        let healthy = f.thread();
        for id in [&top, &sub, &healthy] {
            assert!(admit_or_queue_task(&f.state, id, f.held_open(id), false)
                .await
                .unwrap());
        }
        f.state
            .db
            .patch_settings(PatchSettingsReq {
                compute_queue_paused: Some(false),
                compute_caps_enabled: Some(false),
                ..Default::default()
            })
            .unwrap();

        for _ in 0..3 {
            release_next_compute_queued(&f.state).await;
        }

        let stopped = f.get(&top);
        assert_eq!(stopped.status, OrchTaskStatus::Paused, "{stopped:?}");
        let activity = stopped.current_activity.unwrap();
        assert!(activity.starts_with("Could not start:"), "{activity}");
        assert!(activity.contains("moved-repo"), "{activity}");
        assert_eq!(store::held_prompt(&f.state.db, &top).unwrap(), Some(f.held_open(&top)));
        let failed = f.get(&sub);
        assert_eq!(failed.status, OrchTaskStatus::Failed, "{failed:?}");
        assert!(failed.error.is_some_and(|e| e.contains("moved-repo")));
        assert_eq!(f.get(&healthy).status, OrchTaskStatus::Running);
        f.stop_all().await;
    }

    #[tokio::test]
    async fn pause_running_task_ignores_remote_tasks_and_uses_running_here() {
        let f = Fixture::new(4);
        let (local_only, remote_task) = (f.thread(), f.thread());
        assert_eq!(f.start(&local_only, Vec::new()).await.status, OrchTaskStatus::Running);
        tokio::time::sleep(Duration::from_millis(15)).await;
        assert_eq!(f.start(&remote_task, Vec::new()).await.status, OrchTaskStatus::Running);
        store::update_task(
            &f.state.db,
            &remote_task,
            UpdateOrchTaskParams {
                node_id: Some(Some("node_remote".into())),
                ..Default::default()
            },
        )
        .unwrap();

        assert_eq!(turbo::running_here(&f.state), 1);
        let cpu_trigger = AutoPauseTrigger {
            reason: "CPU 95% > 80%".to_string(),
            is_ram_safety_cap: false,
        };
        assert!(!pause_running_task_for_compute_trigger(&f.state, &cpu_trigger).await);
        assert_eq!(f.get(&remote_task).status, OrchTaskStatus::Running);
        assert_eq!(f.get(&local_only).status, OrchTaskStatus::Running);

        let (second_local, _) = (f.thread(), ());
        assert_eq!(f.start(&second_local, Vec::new()).await.status, OrchTaskStatus::Running);
        store::update_task(
            &f.state.db,
            &second_local,
            UpdateOrchTaskParams {
                node_id: Some(None),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(turbo::running_here(&f.state), 2);
        assert!(pause_running_task_for_compute_trigger(&f.state, &cpu_trigger).await);
        wait_for_queued(&f, &second_local).await;
        assert_eq!(f.get(&remote_task).status, OrchTaskStatus::Running);
        f.stop_all().await;
    }

    #[tokio::test]
    async fn queued_auto_task_skips_local_only_head_and_releases_to_idle_worker() {
        let f = Fixture::new(1);
        let repo = f.dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let run_git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&repo)
                .output()
                .unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        run_git(&["init", "-b", "main"]);
        run_git(&["config", "user.email", "test@roger.local"]);
        run_git(&["config", "user.name", "Test"]);
        std::fs::write(repo.join("README.md"), "hi\n").unwrap();
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "init"]);
        let origin = f.dir.join("origin.git");
        let origin_out = std::process::Command::new("git")
            .args(["init", "--bare", &origin.to_string_lossy()])
            .output()
            .unwrap();
        assert!(
            origin_out.status.success(),
            "{}",
            String::from_utf8_lossy(&origin_out.stderr)
        );
        run_git(&["remote", "add", "origin", &origin.to_string_lossy()]);
        run_git(&["push", "-u", "origin", "main"]);

        let project = f
            .state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "Demo".into(),
                description: String::new(),
                path: Some(repo.to_string_lossy().to_string()),
                github: None,
                color: "#1884fc".into(),
                default_use_worktree: Some(true),
                auto_push_on_merge: Some(false),
                auto_merge_base: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
                ..Default::default()
            })
            .unwrap();

        let worker_dir = f.dir.join("worker");
        std::fs::create_dir_all(&worker_dir).unwrap();
        let wdb = crate::db::Database::open(&worker_dir).unwrap();
        let mut wsettings = wdb.get_settings().unwrap();
        wsettings.compute_caps_enabled = false;
        wdb.save_settings(&wsettings).unwrap();
        let token = "rgw_queue_skip_test_token_0123456789".to_string();
        let (addr, worker_handle) =
            crate::worker::server::spawn_worker_server_for_test(worker_dir, token.clone(), true)
                .await
                .unwrap();
        let node = f
            .state
            .workers
            .pair_node(
                &f.state,
                crate::worker::protocol::WorkerPairReq {
                    name: "Mini".into(),
                    tailscale_url: format!("http://{addr}"),
                    pairing_token: token,
                    auto_sync_configs: false,
                    routing_priority: None,
                    max_slots_override: Some(2),
                    projects_root: None,
                    no_project_work: None,
                },
            )
            .await
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !f.state.workers.has_eligible_capacity(&f.state) {
            assert!(std::time::Instant::now() < deadline, "worker never became eligible");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let local_thread = |title: &str| {
            store::create_task(
                &f.state.db,
                CreateOrchTaskParams {
                    title: title.into(),
                    goal: "Work".into(),
                    agent_id: "mock".into(),
                    model: "mock-default".into(),
                    requested_node_id: Some("local".into()),
                    ..Default::default()
                },
            )
            .unwrap()
            .id
        };

        let blocker = local_thread("Local blocker");
        assert_eq!(f.start(&blocker, Vec::new()).await.status, OrchTaskStatus::Running);

        let local_only_cap = local_thread("Local cap");
        assert_eq!(f.start(&local_only_cap, Vec::new()).await.status, OrchTaskStatus::Queued);

        let auto_cap = store::create_task(
            &f.state.db,
            CreateOrchTaskParams {
                title: "Auto cap".into(),
                goal: "Work".into(),
                project_id: Some(project.id.clone()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .id;
        store::hold_prompt(&f.state.db, &auto_cap, "hello").unwrap();
        store::set_queued_start(&f.state.db, &auto_cap, &QueuedStart::default()).unwrap();
        store::set_queue_reason(&f.state.db, &auto_cap, Some("Waiting for a free thread (1/1 running)")).unwrap();
        store::update_task(
            &f.state.db,
            &auto_cap,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Queued),
                ..Default::default()
            },
        )
        .unwrap();

        let cap_settings = f.state.db.get_settings().unwrap();
        let cap_err = evaluate_thread_cap(&cap_settings, turbo::running_here(&f.state)).err();
        assert!(!can_leave_queue(&f.state, &f.get(&local_only_cap), cap_err.as_deref()).await);
        assert!(can_leave_queue(&f.state, &f.get(&auto_cap), cap_err.as_deref()).await);
        assert!(release_next_cap_queued(&f.state).await);
        assert_eq!(f.get(&local_only_cap).status, OrchTaskStatus::Queued);
        assert_eq!(f.get(&auto_cap).node_id.as_deref(), Some(node.id.as_str()));

        worker_handle.abort();
        f.state.db.delete_worker_node(&node.id).unwrap();
        let worker_dir2 = f.dir.join("worker2");
        std::fs::create_dir_all(&worker_dir2).unwrap();
        let wdb2 = crate::db::Database::open(&worker_dir2).unwrap();
        let mut wsettings2 = wdb2.get_settings().unwrap();
        wsettings2.compute_caps_enabled = false;
        wdb2.save_settings(&wsettings2).unwrap();
        let token2 = "rgw_queue_skip_test_token_9876543210".to_string();
        let (addr2, worker_handle2) =
            crate::worker::server::spawn_worker_server_for_test(worker_dir2, token2.clone(), true)
                .await
                .unwrap();
        let node2 = f
            .state
            .workers
            .pair_node(
                &f.state,
                crate::worker::protocol::WorkerPairReq {
                    name: "Mini-2".into(),
                    tailscale_url: format!("http://{addr2}"),
                    pairing_token: token2,
                    auto_sync_configs: false,
                    routing_priority: None,
                    max_slots_override: Some(2),
                    projects_root: None,
                    no_project_work: None,
                },
            )
            .await
            .unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !f.state.workers.has_eligible_capacity(&f.state) {
            assert!(std::time::Instant::now() < deadline, "worker2 never became eligible");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let settings = f
            .state
            .db
            .patch_settings(PatchSettingsReq {
                compute_max_cpu_pct: Some(5),
                ..Default::default()
            })
            .unwrap();
        f.state
            .compute
            .ingest_sample(99.0, None, None, 20.0, 6.4, 32.0, &settings, 1, 2);
        f.state
            .compute
            .ingest_sample(99.0, None, None, 20.0, 6.4, 32.0, &settings, 1, 2);
        f.state
            .compute
            .ingest_sample(99.0, None, None, 20.0, 6.4, 32.0, &settings, 1, 2);
        assert!(f.state.compute.is_metric_throttled(&settings));

        let local_only_compute = local_thread("Local compute");
        assert!(admit_or_queue_task(&f.state, &local_only_compute, "local".into(), false)
            .await
            .unwrap());
        let auto_compute = store::create_task(
            &f.state.db,
            CreateOrchTaskParams {
                title: "Auto compute".into(),
                goal: "Work".into(),
                project_id: Some(project.id),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .id;
        store::hold_prompt(&f.state.db, &auto_compute, "hello").unwrap();
        store::set_queue_reason(&f.state.db, &auto_compute, Some("CPU 99% >= 5% cap")).unwrap();
        store::update_task(
            &f.state.db,
            &auto_compute,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Queued),
                ..Default::default()
            },
        )
        .unwrap();

        let adm_err = f
            .state
            .compute
            .evaluate_admission(&settings, turbo::running_here(&f.state), false)
            .err();
        assert!(!can_leave_queue(&f.state, &f.get(&local_only_compute), adm_err.as_deref()).await);
        assert!(can_leave_queue(&f.state, &f.get(&auto_compute), adm_err.as_deref()).await);
        assert!(release_next_compute_queued(&f.state).await);
        assert_eq!(f.get(&local_only_compute).status, OrchTaskStatus::Queued);
        assert_eq!(f.get(&auto_compute).node_id.as_deref(), Some(node2.id.as_str()));

        worker_handle2.abort();
        f.stop_all().await;
    }

    #[tokio::test]
    async fn release_next_compute_queued_gives_up_on_failing_head_so_next_task_starts() {
        let f = Fixture::new(4);
        let broken = store::create_task(
            &f.state.db,
            CreateOrchTaskParams {
                title: "Broken".into(),
                goal: String::new(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .id;
        let healthy = f.thread();

        store::set_queue_reason(&f.state.db, &broken, Some("CPU 99% >= 80% cap")).unwrap();
        store::update_task(
            &f.state.db,
            &broken,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Queued),
                ..Default::default()
            },
        )
        .unwrap();

        store::hold_prompt(&f.state.db, &healthy, &f.held_open(&healthy)).unwrap();
        store::set_queue_reason(&f.state.db, &healthy, Some("CPU 99% >= 80% cap")).unwrap();
        store::update_task(
            &f.state.db,
            &healthy,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Queued),
                ..Default::default()
            },
        )
        .unwrap();

        f.state
            .db
            .patch_settings(PatchSettingsReq {
                compute_caps_enabled: Some(false),
                ..Default::default()
            })
            .unwrap();

        assert!(!release_next_compute_queued(&f.state).await);
        assert_eq!(f.get(&broken).status, OrchTaskStatus::Paused);
        assert!(f
            .get(&broken)
            .current_activity
            .as_deref()
            .is_some_and(|a| a.starts_with("Could not start:")));

        assert!(release_next_compute_queued(&f.state).await);
        assert_eq!(f.get(&healthy).status, OrchTaskStatus::Running);
        f.stop_all().await;
    }
}
