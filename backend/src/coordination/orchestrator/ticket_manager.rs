use super::store::{self, CreateOrchTaskParams};
use super::ticket_graph::{
    build_ticket_waves, TicketReadiness, TicketWaveCandidate, TicketWaveResponse,
};
use super::types::{OrchEvent, OrchTask};
use crate::http::AppState;
use crate::integrations::external::{ExternalIntegrations, LinearIssueScope, LinearUpdateReq};
use crate::models::AppSettings;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Deserialize)]
pub struct TicketBatchSpawnItem {
    pub identifier: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub allow_multiple: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TicketBatchSpawnRequest {
    pub items: Vec<TicketBatchSpawnItem>,
    #[serde(default)]
    pub serialize_related: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TicketBatchSpawnedTask {
    pub identifier: String,
    pub task: OrchTask,
    pub blocked_by_keys: Vec<String>,
    pub queued_for_compute: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct TicketBatchSkippedItem {
    pub identifier: String,
    pub reason: String,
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

        let (kind, agent_id, model, task_class, model_tier) =
            resolve_routing(&settings, item.kind.as_deref());
        let prompt = build_ticket_prompt(candidate, kind);

        let task = match store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: format!("{}: {}", candidate.identifier, candidate.title),
                goal: prompt.clone(),
                project_id: project_id.clone(),
                branch: None,
                base_branch: None,
                worktree_path: None,
                agent_id,
                model,
                task_class: Some(task_class),
                model_tier: Some(model_tier),
                work_key: Some(candidate.identifier.clone()),
                allow_duplicate_work_key: item.allow_multiple,
                parent_task_id: None,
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
                        blocker_keys.push(prev_key.clone());
                    }
                }
            }
        }

        let (refreshed, queued_for_compute) = if !blocker_ids.is_empty() {
            store::hold_prompt(&state.db, &task.id, &prompt)?;
            let note = format!("Linear dependency: waits for {}", blocker_keys.join(", "));
            super::blockers::block(state, &task.id, &blocker_ids, Some(&note))
                .await
                .map_err(|(_, err)| err)?;
            let reloaded = store::get_task(&state.db, &task.id)?.unwrap_or_else(|| task.clone());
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
    super::runner::spawn_task_turn_with_attachments(
        state.clone(),
        task_id.to_string(),
        prompt,
        attachments,
    )
    .await
}

pub async fn admit_or_queue_task(
    state: &AppState,
    task_id: &str,
    prompt: String,
    force_override: bool,
) -> Result<bool, String> {
    let settings = state.db.get_settings().unwrap_or_default();
    if let Err(reason) = state.compute.evaluate_admission(
        &settings,
        state.orchestrator.active_task_count(),
        force_override,
    ) {
        store::hold_prompt(&state.db, task_id, &prompt)?;
        store::set_queue_reason(&state.db, task_id, Some(&reason))?;
        if let Some(task) = store::get_task(&state.db, task_id)? {
            state
                .orchestrator
                .publish_event(state, OrchEvent::TaskUpdated { task });
        }
        return Ok(true);
    }

    store::set_queue_reason(&state.db, task_id, None)?;
    state.compute.record_spawn();
    super::runner::spawn_task_turn(state.clone(), task_id.to_string(), prompt).await?;
    Ok(false)
}

pub async fn release_next_compute_queued(state: &AppState) -> bool {
    let settings = state.db.get_settings().unwrap_or_default();
    let queued = match store::list_compute_queued_tasks(&state.db) {
        Ok(list) => list,
        Err(_) => return false,
    };

    let mut next_task = None;
    for task in queued {
        if !task.is_blocked() && !state.orchestrator.is_task_busy(&task.id).await {
            next_task = Some(task);
            break;
        }
    }
    let Some(task) = next_task else {
        return false;
    };

    if let Err(reason) =
        state
            .compute
            .evaluate_admission(&settings, state.orchestrator.active_task_count(), false)
    {
        if task.queue_reason.as_deref() != Some(reason.as_str()) {
            let _ = store::set_queue_reason(&state.db, &task.id, Some(&reason));
            if let Ok(Some(updated)) = store::get_task(&state.db, &task.id) {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskUpdated { task: updated });
            }
        }
        return false;
    }

    let prompt = match resolve_held_or_goal_prompt(state, &task) {
        Ok(p) => p,
        Err(err) => {
            eprintln!(
                "[ticket_manager] failed to load held prompt for {}: {err}",
                task.id
            );
            return false;
        }
    };

    if let Err(err) = store::set_queue_reason(&state.db, &task.id, None) {
        eprintln!(
            "[ticket_manager] failed to clear queue_reason for {}: {err}",
            task.id
        );
        return false;
    }

    state.compute.record_spawn();
    if let Err(err) =
        super::runner::spawn_task_turn(state.clone(), task.id.clone(), prompt).await
    {
        eprintln!(
            "[ticket_manager] failed to start compute-queued task {}: {err}",
            task.id
        );
        let _ = store::set_queue_reason(&state.db, &task.id, Some(&err));
        if let Ok(Some(updated)) = store::get_task(&state.db, &task.id) {
            state
                .orchestrator
                .publish_event(state, OrchEvent::TaskUpdated { task: updated });
        }
        return false;
    }

    state.compute.notify_change();
    true
}

pub async fn force_start_queued_task(state: &AppState, task_id: &str) -> Result<OrchTask, String> {
    let task = store::get_task(&state.db, task_id)?
        .ok_or_else(|| format!("Task '{task_id}' not found"))?;
    if task.is_blocked() {
        return Err(
            super::blockers::refusal(&task).unwrap_or_else(|| format!("Task '{task_id}' is blocked"))
        );
    }
    if state.orchestrator.is_task_busy(&task.id).await {
        return Err(format!("Task '{task_id}' is already running"));
    }

    let prompt = resolve_held_or_goal_prompt(state, &task)?;
    let previous_reason = task.queue_reason.clone();
    store::set_queue_reason(&state.db, &task.id, None)?;
    state.compute.record_spawn();
    if let Err(err) =
        super::runner::spawn_task_turn(state.clone(), task.id.clone(), prompt).await
    {
        let _ = store::set_queue_reason(&state.db, &task.id, previous_reason.as_deref());
        return Err(err);
    }

    state.compute.notify_change();
    store::get_task(&state.db, &task.id)?
        .ok_or_else(|| format!("Task '{task_id}' vanished after start"))
}

pub async fn maybe_run_autopilot_tick(state: &AppState) {
    let settings = state.db.get_settings().unwrap_or_default();
    if !settings.ticket_manager_autopilot
        || settings.compute_queue_paused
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
        .evaluate_admission(&settings, state.orchestrator.active_task_count(), false)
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

fn resolve_routing(
    settings: &AppSettings,
    raw_kind: Option<&str>,
) -> (&'static str, String, String, String, String) {
    match raw_kind.map(|k| k.trim().to_ascii_lowercase()).as_deref() {
        Some("research") => (
            "research",
            settings.orchestration_sub_agent.clone(),
            settings.orchestration_sub_model.clone(),
            "research".to_string(),
            "sub".to_string(),
        ),
        Some("run") => (
            "run",
            settings.orchestration_main_agent.clone(),
            settings.orchestration_main_model.clone(),
            "run".to_string(),
            "main".to_string(),
        ),
        _ => (
            "plan",
            settings.orchestration_main_agent.clone(),
            settings.orchestration_main_model.clone(),
            "spec".to_string(),
            "main".to_string(),
        ),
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
