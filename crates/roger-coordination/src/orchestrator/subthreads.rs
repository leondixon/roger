use super::blockers;
use super::build_teams;
use super::bus::{has_remaining_pending_gates, SUPERSEDE_RELEASE_TIMEOUT};
use super::machine_runs;
use super::media_snapshot;
use super::routes::{
    discard_unstarted_task, resolve_task_primary_repo_dir, stop_task_impl, DEFAULT_RESUME_PROMPT,
};
use super::runner::{
    continue_task_turn, ensure_task_worktree, inherited_node_unless_excluded,
    require_project_folder, spawn_task_turn,
    spawn_task_turn_with_attachments,
};
use super::task_lifecycle::{cancel_claimed, delete_thread, while_merges_held_off};
use super::settle::{close_task, has_unmerged_changes};
use super::turbo;
use super::update_hold::{HELD_MERGE_ERROR, HELD_MERGE_WAIT};
use super::store::{self, CreateOrchDecisionParams, CreateOrchTaskParams, UpdateOrchTaskParams};
use super::ticket_manager::start_new_thread;
use super::types::{
    AutonomyMode,
    compact_single_line, ModelSource, OrchDecision, OrchDecisionOption, OrchEvent, OrchTask,
    OrchTaskStatus, RoutingSlot,
};
use super::waits::{self, WaitRule::Finished};
use crate::db::Database;
use crate::state::AppState;
use crate::models::Attachment;
use crate::workspace::git_diff;
use axum::http::StatusCode;
use roger_protocol::DeleteTaskResponse;
use std::path::{Path, PathBuf};

pub const MAX_SUBTHREADS: usize = 8;
pub const MERGE_REFUSAL: &str =
    "Sub-threads don't merge by themselves. Continue with it from its parent thread.";
const RESULTS_QUESTION: &str = "Which results should this thread continue with?";
const SUMMARY_CHARS: usize = 1_200;

type ApiError = (StatusCode, String);

fn internal(e: String) -> ApiError {
    (StatusCode::INTERNAL_SERVER_ERROR, e)
}

fn conflict(msg: impl Into<String>) -> ApiError {
    (StatusCode::CONFLICT, msg.into())
}

pub struct SubthreadSpec {
    pub title: String,
    pub goal: String,
    pub prompt: String,
    pub agent_id: String,
    pub model: String,
    pub work_type: Option<String>,
    pub routing_slot: Option<RoutingSlot>,
    pub base_routing_slot: Option<RoutingSlot>,
    pub slot_escalation_reason: Option<String>,
    pub is_writer: bool,
}

pub(super) fn is_finished(status: OrchTaskStatus) -> bool {
    matches!(
        status,
        OrchTaskStatus::Completed
            | OrchTaskStatus::ReadyToShip
            | OrchTaskStatus::Failed
            | OrchTaskStatus::Cancelled
            | OrchTaskStatus::Paused
    )
}

pub fn open_subthreads(db: &Database, parent_id: &str) -> Result<Vec<OrchTask>, String> {
    Ok(store::list_subthreads(db, parent_id)?
        .into_iter()
        .filter(|t| t.acknowledged_at.is_none() && t.status != OrchTaskStatus::Cancelled)
        .collect())
}

pub(super) fn is_waiting(db: &Database, parent_id: &str) -> Result<bool, String> {
    Ok(waits::waits_of(db, parent_id, Finished)?
        .iter()
        .any(|w| w.released_at.is_none()))
}

pub fn has_pending_non_results_decision(db: &Database, task_id: &str) -> Result<bool, String> {
    Ok(store::list_decisions(db, Some(task_id))?
        .iter()
        .any(|d| {
            d.status == "pending" && d.kind != "results" && d.kind != super::types::VERSIONS_KIND
        }))
}

pub fn has_transitioned_from_results(db: &Database, task_id: &str) -> Result<bool, String> {
    Ok(store::list_decisions(db, Some(task_id))?
        .iter()
        .any(|d| {
            (d.kind == "results" && d.status != "pending")
                || (d.kind != "results" && d.status == "resolved")
        }))
}

fn publish_task(state: &AppState, task: OrchTask) {
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task });
}

fn publish_current(state: &AppState, id: &str) -> Result<Option<OrchTask>, String> {
    let task = store::get_task(&state.db, id)?;
    if let Some(ref task) = task {
        publish_task(state, task.clone());
    }
    Ok(task)
}

fn publish_results(state: &AppState, decision: OrchDecision, task_title: String) {
    state.orchestrator.publish_event(
        state,
        OrchEvent::DecisionRequested {
            decision,
            task_title,
            artifacts: Vec::new(),
        },
    );
}

/// why: Refuses before anything is created, so a bad request leaves nothing behind.
pub fn check_can_add(db: &Database, parent: &OrchTask, count: usize) -> Result<(), String> {
    check_can_add_with_limit(db, parent, count, Some(MAX_SUBTHREADS))
}

fn check_can_add_with_limit(
    db: &Database,
    parent: &OrchTask,
    count: usize,
    limit: Option<usize>,
) -> Result<(), String> {
    if parent.parent_task_id.is_some() {
        return Err("A sub-thread can't start sub-threads of its own".to_string());
    }
    if parent.status == OrchTaskStatus::Cancelled {
        return Err(format!("“{}” is cancelled", parent.title));
    }
    if parent.machine_run.is_some() {
        return Err(machine_runs::TURN_REFUSAL.to_string());
    }
    if count == 0 {
        return Err("At least one sub-thread is required".to_string());
    }
    let open = open_subthreads(db, &parent.id)?;
    if limit.is_some() && build_teams::has_writers(&open) {
        return Err(build_teams::WRITERS_WORKING.to_string());
    }
    if let Some(max) = limit {
        let open = open.len();
        if open + count > max {
            return Err(format!(
                "A thread can have at most {max} sub-threads at a time ({open} open, {count} requested)"
            ));
        }
    }
    check_project_folder(db, parent.project_id.as_deref())
}

pub fn check_project_folder(db: &Database, project_id: Option<&str>) -> Result<(), String> {
    let Some(pid) = project_id else {
        return Ok(());
    };
    let project = db
        .get_project(pid)?
        .ok_or_else(|| format!("Project '{pid}' not found"))?;
    require_project_folder(&project)
}

/// why: Creates every sub-thread and the parent's waits before the first turn starts, so an early
/// finisher can't release the parent. Creates nothing when one of them can't be created.
pub async fn spawn_subthreads(
    state: &AppState,
    parent_id: &str,
    specs: Vec<SubthreadSpec>,
) -> Result<Vec<OrchTask>, String> {
    let mut parent = store::get_task(&state.db, parent_id)?
        .ok_or_else(|| format!("Task '{parent_id}' not found"))?;
    let is_writers = !specs.is_empty() && specs.iter().all(|spec| spec.is_writer);
    check_can_add_with_limit(
        &state.db,
        &parent,
        specs.len(),
        (!is_writers).then_some(MAX_SUBTHREADS),
    )?;
    if !state.orchestrator.is_task_active(parent_id).await {
        if let Some(promoted) = ensure_task_worktree(state, &parent).await? {
            parent = promoted;
        }
    }
    sync_remote_parent_branch_to_hub(state, &parent).await?;

    let mut created: Vec<(OrchTask, String)> = Vec::new();
    let mut failure = None;
    for spec in specs {
        let prompt = spec.prompt.clone();
        match create_subthread(state, &parent, spec).await {
            Ok(task) => created.push((task, prompt)),
            Err(e) => {
                failure = Some(e);
                break;
            }
        }
    }
    if failure.is_none() {
        let ids: Vec<String> = created.iter().map(|(t, _)| t.id.clone()).collect();
        failure = waits::add_waits(&state.db, parent_id, &ids, Finished).err();
    }
    if let Some(e) = failure {
        for (task, _) in &created {
            discard_unstarted_task(state, &task.id).await;
        }
        return Err(e);
    }

    for (task, _) in &created {
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskCreated { task: task.clone() });
    }
    let mut started = Vec::with_capacity(created.len());
    for (task, prompt) in created {
        started.push(start_subthread(state, task, prompt).await?);
    }
    if !state.orchestrator.is_task_active(parent_id).await {
        rest_parent(state, parent_id, None).await?;
    } else {
        publish_current(state, parent_id)?;
    }
    Ok(started)
}

pub(super) async fn sync_remote_parent_branch_to_hub(
    state: &AppState,
    parent: &OrchTask,
) -> Result<(), String> {
    let Some(node_id) = parent
        .node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(());
    };
    let has_local_wt = parent
        .worktree_path
        .as_deref()
        .map(str::trim)
        .is_some_and(|p| !p.is_empty() && Path::new(p).is_dir());
    if has_local_wt && !state.orchestrator.is_task_active(&parent.id).await {
        return Ok(());
    }
    let Some(branch) = parent
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && git_diff::is_thread_branch(s))
    else {
        return Ok(());
    };
    let Some(pid) = parent
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(());
    };
    let Some(project) = state.db.get_project(pid)? else {
        return Ok(());
    };
    if !project.default_use_worktree {
        return Ok(());
    }
    let repo_dir = PathBuf::from(super::checkout_queue::resolve_task_repo_path(
        &project,
        parent.repo_id.as_deref(),
    ));
    if git_diff::get_origin_url(&repo_dir).await.is_some() {
        if let Err(err) = state
            .workers
            .push_remote_branch(state, node_id, &parent.id, &project.id, branch)
            .await
        {
            eprintln!(
                "[orchestrator] remote parent branch push to origin failed for task {}: {err}",
                parent.id
            );
        }
    }
    state
        .workers
        .export_remote_branch_to_hub(state, parent, &project)
        .await
        .map(|_| ())
}

async fn create_subthread(
    state: &AppState,
    parent: &OrchTask,
    spec: SubthreadSpec,
) -> Result<OrchTask, String> {
    let inherited_requested_node = if !parent.is_turbo_lead() {
        let inherited = parent
            .node_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                parent
                    .requested_node_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
            })
            .map(str::to_string);
        inherited_node_unless_excluded(state, inherited)
    } else {
        None
    };
    let inherits_remote_node = inherited_requested_node
        .as_deref()
        .map(str::trim)
        .is_some_and(|n| {
            !n.is_empty()
                && !n.eq_ignore_ascii_case("local")
                && !n.eq_ignore_ascii_case("auto")
        });
    let base_branch = match parent
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(branch) => {
            let repo_dir = resolve_task_primary_repo_dir(state, parent);
            if let Some(dir) = repo_dir.as_deref().filter(|d| d.is_dir()) {
                if git_diff::local_branch_exists(dir, branch).await {
                    Some(branch.to_string())
                } else {
                    parent.base_branch.clone()
                }
            } else {
                Some(branch.to_string())
            }
        }
        None => parent.base_branch.clone(),
    };
    // why: remote sub-threads skip local worktree creation, so keeping parent.branch would make
    // parallel writers commit and push onto the parent's own branch.
    let initial_branch = if inherits_remote_node {
        None
    } else {
        parent.branch.clone()
    };
    let model_source = if crate::runtime::provider_limits::LimitProvider::from_agent(&spec.agent_id)
        .is_none()
    {
        ModelSource::Explicit
    } else if let Some(slot) = spec.routing_slot {
        let (slot_agent, slot_model) = super::bus::resolve_model_for_slot(&state.db, slot);
        if slot_agent == spec.agent_id && slot_model == spec.model {
            ModelSource::Slot
        } else {
            ModelSource::Explicit
        }
    } else {
        ModelSource::Explicit
    };
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: spec.title,
            goal: spec.goal,
            project_id: parent.project_id.clone(),
            repo_id: parent.repo_id.clone(),
            branch: initial_branch,
            base_branch,
            worktree_path: None,
            agent_id: spec.agent_id,
            model: spec.model,
            model_source: Some(model_source),
            work_type: spec.work_type,
            routing_slot: spec.routing_slot,
            base_routing_slot: spec.base_routing_slot,
            slot_escalation_reason: spec.slot_escalation_reason,
            is_writer: spec.is_writer,
            work_key: None,
            allow_duplicate_work_key: false,
            parent_task_id: Some(parent.id.clone()),
            source_task_ids: Vec::new(),
            requested_node_id: inherited_requested_node,
        },
    )?;
    match ensure_task_worktree(state, &task).await {
        Ok(promoted) => {
            let task = promoted.unwrap_or(task);
            if !parent.is_turbo_lead() {
                return Ok(task);
            }
            // why: The machine the user picked for the lead is where its slices run, and it is set
            // only now because a thread bound elsewhere gets no folder here to merge from.
            let updated = store::update_task(
                &state.db,
                &task.id,
                UpdateOrchTaskParams {
                    autonomy_mode: Some(AutonomyMode::Full),
                    requested_node_id: Some(inherited_node_unless_excluded(
                        state,
                        parent.requested_node_id.clone(),
                    )),
                    ..Default::default()
                },
            )?;
            Ok(updated.unwrap_or(task))
        }
        Err(e) => {
            store::delete_task(&state.db, &task.id)?;
            Err(e)
        }
    }
}

/// why: A sub-thread that can't start counts as failed: its siblings still have results to show.
async fn start_subthread(
    state: &AppState,
    task: OrchTask,
    prompt: String,
) -> Result<OrchTask, String> {
    let targets_remote = task
        .requested_node_id
        .as_deref()
        .map(str::trim)
        .is_some_and(|n| {
            !n.is_empty()
                && !n.eq_ignore_ascii_case("local")
                && !n.eq_ignore_ascii_case("auto")
        });
    let local_blocked = state.db.get_settings().is_ok_and(|s| s.local_no_project_work)
        && (state.server.is_hub()
            || task.project_id.as_deref().is_some_and(|p| !p.trim().is_empty()));
    let started = if build_teams::is_writer(&task)
        && !turbo::leads(&state.db, &task)
        && !targets_remote
        && !super::nodes::hub_keeps_off(state, &task)
        && !local_blocked
    {
        spawn_task_turn(state.clone(), task.id.clone(), prompt).await
    } else {
        start_new_thread(state, &task.id, prompt, Vec::new()).await
    };
    match started {
        Ok(started) => Ok(started),
        Err(e) => Ok(fail_unstarted(state, &task.id, e)?.unwrap_or(task)),
    }
}

pub(super) fn fail_unstarted(
    state: &AppState,
    task_id: &str,
    error: String,
) -> Result<Option<OrchTask>, String> {
    let failed = store::update_task(
        &state.db,
        task_id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Failed),
            error: Some(Some(error)),
            ..Default::default()
        },
    )?;
    if let Some(ref task) = failed {
        publish_task(state, task.clone());
    }
    Ok(failed)
}

pub async fn group_threads(
    state: &AppState,
    parent_id: Option<&str>,
    new_parent: impl FnOnce(&OrchTask) -> Result<CreateOrchTaskParams, String>,
    thread_ids: &[String],
) -> Result<OrchTask, String> {
    let mut threads = Vec::with_capacity(thread_ids.len());
    for id in thread_ids {
        let task = store::get_task(&state.db, id)?.ok_or_else(|| format!("Task '{id}' not found"))?;
        let refuse = |why: &str| Err(format!("“{}” {why}", task.title));
        if threads.iter().any(|t: &OrchTask| t.id == task.id) || parent_id == Some(id) {
            return refuse("is listed twice");
        }
        if task.parent_task_id.is_some() {
            return refuse("is already a sub-thread");
        }
        if !store::list_subthreads(&state.db, id)?.is_empty() {
            return refuse("has sub-threads of its own");
        }
        if task.merged_at.is_some()
            || task.acknowledged_at.is_some()
            || task.status == OrchTaskStatus::Cancelled
        {
            return refuse("is already closed");
        }
        if task.is_blocked() {
            return refuse("is on hold");
        }
        if task.merge_queued
            || task.status == OrchTaskStatus::Shipping
            || state.orchestrator.is_merge_active(id).await
        {
            return refuse("is merging");
        }
        threads.push(task);
    }
    let first = threads
        .first()
        .ok_or_else(|| "At least one thread is required".to_string())?;
    let parent = match parent_id {
        Some(id) => {
            store::get_task(&state.db, id)?.ok_or_else(|| format!("Task '{id}' not found"))?
        }
        None => {
            if threads.len() > MAX_SUBTHREADS {
                return Err(format!("At most {MAX_SUBTHREADS} threads can share one parent"));
            }
            check_project_folder(&state.db, first.project_id.as_deref())?;
            let created = store::create_task(&state.db, new_parent(first)?)?;
            state.orchestrator.publish_event(
                state,
                OrchEvent::TaskCreated {
                    task: created.clone(),
                },
            );
            created
        }
    };
    let grouped = async {
        check_can_add(&state.db, &parent, threads.len())?;
        if let Some(other) = threads.iter().find(|t| t.project_id != parent.project_id) {
            return Err(format!(
                "“{}” belongs to a different project than “{}”",
                other.title, parent.title
            ));
        }
        if !state.orchestrator.is_task_active(&parent.id).await {
            ensure_task_worktree(state, &parent).await?;
        }
        for thread in &threads {
            if let Some(updated) =
                store::set_parent_task(&state.db, &thread.id, Some(&parent.id))?
            {
                publish_task(state, updated);
            }
        }
        for thread in &threads {
            wait_for(&state.db, &parent.id, &thread.id)?;
        }
        Ok(())
    }
    .await;
    if let Err(e) = grouped {
        if parent_id.is_none() {
            for thread in &threads {
                if let Some(updated) = store::set_parent_task(&state.db, &thread.id, None)? {
                    publish_task(state, updated);
                }
            }
            discard_unstarted_task(state, &parent.id).await;
        }
        return Err(e);
    }
    if !state.orchestrator.is_task_active(&parent.id).await {
        if is_waiting(&state.db, &parent.id)? {
            rest_parent(state, &parent.id, None).await?;
        } else {
            present(state, &parent.id).await?;
        }
    }
    store::get_task(&state.db, &parent.id)?
        .ok_or_else(|| format!("Task '{}' not found", parent.id))
}

pub(super) fn wait_for(db: &Database, parent_id: &str, subthread_id: &str) -> Result<(), String> {
    let finished = || -> Result<bool, String> {
        Ok(store::get_task(db, subthread_id)?.is_none_or(|t| is_finished(t.status)))
    };
    if finished()? {
        return Ok(());
    }
    let added = waits::add_waits(db, parent_id, &[subthread_id.to_string()], Finished);
    match added {
        // why: It finished between the check and the write.
        Err(_) if finished()? => Ok(()),
        other => other,
    }
}

fn own_subthread(db: &Database, parent_id: &str, id: &str) -> Result<OrchTask, String> {
    open_subthreads(db, parent_id)?
        .into_iter()
        .find(|t| t.id == id)
        .ok_or_else(|| format!("'{id}' is not an open sub-thread of this thread"))
}

pub async fn send_to_subthread(
    state: &AppState,
    parent_id: &str,
    id: &str,
    content: String,
) -> Result<OrchTask, String> {
    let sub = own_subthread(&state.db, parent_id, id)?;
    let started = spawn_task_turn(state.clone(), sub.id, content).await?;
    wait_for(&state.db, parent_id, id)?;
    Ok(started)
}

pub async fn rest_parent(
    state: &AppState,
    id: &str,
    error: Option<&str>,
) -> Result<Option<OrchTask>, String> {
    let mut card = store::pending_results(&state.db, id)?;
    if has_pending_non_results_decision(&state.db, id)? {
        if let Some(stale) = card.take() {
            dismiss(state, &stale).await?;
        }
        return Ok(None);
    }
    let waiting = is_waiting(&state.db, id)?;
    let subs = open_subthreads(&state.db, id)?;
    if waiting {
        if let Some(stale) = card.take() {
            dismiss(state, &stale).await?;
        }
    } else if card.is_none() {
        if subs.is_empty() || build_teams::has_writers(&subs) {
            return Ok(None);
        }
        card = Some(present_card(state, id, "", Vec::new())?);
    }
    let rested = state
        .orchestrator
        .while_task_idle(id, || {
            store::update_task(
                &state.db,
                id,
                UpdateOrchTaskParams {
                    status: Some(if card.is_some() {
                        OrchTaskStatus::NeedsDecision
                    } else {
                        OrchTaskStatus::Paused
                    }),
                    current_activity: Some(waiting.then(|| waiting_activity(&state.db, id, &subs))),
                    error: Some(error.map(str::to_string)),
                    merge_queued: Some(false),
                    conflict_resolution: Some(None),
                    ..Default::default()
                },
            )
        })
        .await;
    let Some(rested) = rested else {
        return store::get_task(&state.db, id);
    };
    let rested = rested?;
    if let Some(ref task) = rested {
        state.orchestrator.clear_queued_merge_state(id).await;
        publish_task(state, task.clone());
    }
    Ok(rested)
}

fn waiting_activity(db: &Database, parent_id: &str, subs: &[OrchTask]) -> String {
    if let Some(text) = super::clank::schedule::activity_text(db, parent_id) {
        return text;
    }
    let turbo = store::get_task(db, parent_id)
        .ok()
        .flatten()
        .is_some_and(|t| t.is_turbo_lead());
    let noun = if turbo {
        "slice"
    } else if build_teams::has_writers(subs) {
        "writer"
    } else {
        "sub-thread"
    };
    match subs.iter().filter(|t| !is_finished(t.status)).count() {
        1 => format!("Waiting for 1 {noun}"),
        n => format!("Waiting for {n} {noun}s"),
    }
}

pub fn present_card(
    state: &AppState,
    parent_id: &str,
    summary: &str,
    options: Vec<OrchDecisionOption>,
) -> Result<OrchDecision, String> {
    let parent = store::get_task(&state.db, parent_id)?
        .ok_or_else(|| format!("Task '{parent_id}' not found"))?;
    let subs = open_subthreads(&state.db, parent_id)?;
    if subs.is_empty() {
        return Err("This thread has no open sub-threads to present".to_string());
    }
    if build_teams::has_writers(&subs) {
        return Err("Your writers report to you when they finish; there is no results card for them.".to_string());
    }
    if let Some(unknown) = options.iter().find(|o| !subs.iter().any(|t| t.id == o.id)) {
        return Err(format!(
            "'{}' is not an open sub-thread of this thread. Set each option's id to a sub-thread's task_id.",
            unknown.id
        ));
    }
    let options = subs
        .iter()
        .map(|sub| {
            let verdict = options.iter().find(|o| o.id == sub.id);
            OrchDecisionOption {
                id: sub.id.clone(),
                label: sub.title.clone(),
                description: verdict.and_then(|o| o.description.clone()),
                recommended: verdict.is_some_and(|o| o.recommended),
                terminal_command: None,
                routing: None,
            }
        })
        .collect();
    let decision = match store::pending_results(&state.db, parent_id)? {
        Some(shown) => store::revise_decision(&state.db, &shown.id, summary, options)?
            .ok_or_else(|| "The results card was closed".to_string())?,
        None => store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: parent_id.to_string(),
                kind: Some("results".to_string()),
                title: parent.title.clone(),
                question: RESULTS_QUESTION.to_string(),
                summary: summary.to_string(),
                options,
                questions: Vec::new(),
            },
        )?,
    };
    publish_results(state, decision.clone(), parent.title);
    Ok(decision)
}

pub fn refuse_if_waiting(db: &Database, parent_id: &str) -> Result<(), String> {
    if !is_waiting(db, parent_id)? {
        return Ok(());
    }
    if store::get_task(db, parent_id)?.is_some_and(|t| t.is_turbo_lead()) {
        return Err("Slices are still open. End your turn now: you are resumed as they finish.".to_string());
    }
    Err("Your sub-threads are still working. End your turn now: you are resumed when all of them have finished.".to_string())
}

pub async fn check(state: &AppState, parent_id: &str) -> Result<(), String> {
    if state.orchestrator.in_startup_recovery()
        || state.orchestrator.is_task_active(parent_id).await
    {
        return Ok(());
    }
    let Some(parent) = store::get_task(&state.db, parent_id)? else {
        return Ok(());
    };
    if parent.machine_run.is_some() {
        return machine_runs::refresh(state, parent_id).await;
    }
    if parent.is_blocked()
        || !matches!(
            parent.status,
            OrchTaskStatus::Paused | OrchTaskStatus::NeedsDecision | OrchTaskStatus::Failed
        )
    {
        return Ok(());
    }
    if has_pending_non_results_decision(&state.db, parent_id)?
        || has_remaining_pending_gates(state, parent_id).await
    {
        return Ok(());
    }
    if super::clank::schedule::pending(&state.db, parent_id)? {
        return super::clank::schedule::advance(state, parent_id).await;
    }
    // why: a Turbo lead must also hear of a cancelled slice, which is no longer open.
    let turbo_slices = parent.is_turbo_lead()
        && store::list_subthreads(&state.db, parent_id)?
            .iter()
            .any(|t| build_teams::is_writer(t) && t.acknowledged_at.is_none());
    if turbo_slices || build_teams::has_writers(&open_subthreads(&state.db, parent_id)?) {
        return build_teams::collect(state, parent_id).await;
    }
    if !waits::release_if_all_done(&state.db, parent_id, Finished)? {
        return Ok(());
    }
    present(state, parent_id).await
}

pub(super) fn check_soon(state: &AppState, parent_id: &str) {
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let (state, id) = (state.clone(), parent_id.to_string());
    handle.spawn(async move {
        if let Err(e) = check(&state, &id).await {
            eprintln!("[orchestrator] could not check what {id} waits for: {e}");
        }
    });
}

pub fn on_event(state: &AppState, event: &OrchEvent) {
    match event {
        OrchEvent::TaskUpdated { task } => {
            if let Some(parent_id) = task.parent_task_id.as_deref() {
                if matches!(
                    task.status,
                    OrchTaskStatus::Completed
                        | OrchTaskStatus::ReadyToShip
                        | OrchTaskStatus::Failed
                ) {
                    match waits::clear_held_for(&state.db, parent_id, &task.id, Finished) {
                        Ok(true) => {
                            let _ = publish_current(state, parent_id);
                        }
                        Ok(false) => {}
                        Err(e) => {
                            eprintln!(
                                "[orchestrator] could not clear held wait for {parent_id} on {}: {e}",
                                task.id
                            );
                        }
                    }
                }
                if is_finished(task.status)
                    || machine_runs::needs_reopening(&state.db, task).unwrap_or(false)
                {
                    check_soon(state, parent_id);
                }
            } else if task.status == OrchTaskStatus::Paused && !task.waits_held {
                check_soon(state, &task.id);
            }
        }
        OrchEvent::DecisionResolved { decision, .. } => check_soon(state, &decision.task_id),
        _ => {}
    }
}

/// why: Catches releases that no event triggered, such as after a restart.
pub async fn sweep(state: &AppState) {
    machine_runs::sweep(state).await;
    let waiting = match waits::open_waits(&state.db, Finished) {
        Ok(waiting) => waiting,
        Err(e) => {
            eprintln!("[orchestrator] could not list waiting threads: {e}");
            return;
        }
    };
    let mut ids: Vec<String> = waiting.into_iter().map(|w| w.task_id).collect();
    ids.sort();
    ids.dedup();
    for id in ids {
        if let Err(e) = check(state, &id).await {
            eprintln!("[orchestrator] could not check what {id} waits for: {e}");
        }
    }
    super::clank::schedule::sweep(state).await;
}

/// why: Sub-threads report to their parent, so Roger is not woken for them.
pub fn is_subthread_event(db: &Database, event: &OrchEvent) -> bool {
    event
        .task_id()
        .and_then(|id| store::get_task(db, id).ok().flatten())
        .is_some_and(|t| t.parent_task_id.is_some())
}

async fn present(state: &AppState, parent_id: &str) -> Result<(), String> {
    let subs = open_subthreads(&state.db, parent_id)?;
    if subs.is_empty() {
        return end_empty_round(state, parent_id).await;
    }
    let prompt = present_prompt(&state.db, &subs)?;
    if let Err(e) = continue_task_turn(state.clone(), parent_id.to_string(), prompt, Vec::new()).await
    {
        eprintln!("[orchestrator] {parent_id} could not compare its results: {e}");
        rest_parent(state, parent_id, None).await?;
    }
    Ok(())
}

async fn end_empty_round(state: &AppState, parent_id: &str) -> Result<(), String> {
    if let Some(card) = store::pending_results(&state.db, parent_id)? {
        dismiss(state, &card).await?;
    }
    waits::remove_waits(&state.db, parent_id, None, Finished)?;
    let updated = store::update_task(
        &state.db,
        parent_id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Paused),
            current_activity: Some(Some("All its sub-threads were deleted".to_string())),
            ..Default::default()
        },
    )?;
    if let Some(task) = updated {
        publish_task(state, task);
    }
    Ok(())
}

fn describe(db: &Database, sub: &OrchTask) -> Result<String, String> {
    let mut lines = vec![format!(
        "- **{}** (task_id: `{}`): {}",
        sub.title,
        sub.id,
        match sub.status {
            OrchTaskStatus::Failed => "failed",
            OrchTaskStatus::Paused => "stopped",
            status if is_finished(status) => "finished",
            _ => "still working",
        }
    )];
    if let Some(error) = sub.error.as_deref() {
        lines.push(format!("  Error: {}", compact_single_line(error, 300)));
    }
    if !sub.latest_summary.trim().is_empty() {
        lines.push(format!(
            "  Summary: {}",
            compact_single_line(&sub.latest_summary, SUMMARY_CHARS)
        ));
    }
    match (&sub.worktree_path, &sub.branch) {
        (Some(path), Some(branch)) => {
            lines.push(format!("  Files: `{path}` (branch `{branch}`)"));
        }
        (None, Some(branch)) if sub.node_id.is_some() => {
            lines.push(format!("  Branch: `{branch}`"));
        }
        _ => {}
    }
    for artifact in store::list_artifacts(db, Some(&sub.id))? {
        lines.push(format!("  Artifact: {} “{}”", artifact.kind, artifact.title));
    }
    Ok(lines.join("\n"))
}

pub(super) fn describe_all(db: &Database, subs: &[OrchTask]) -> Result<String, String> {
    Ok(subs
        .iter()
        .map(|sub| describe(db, sub))
        .collect::<Result<Vec<_>, _>>()?
        .join("\n"))
}

fn present_prompt(db: &Database, subs: &[OrchTask]) -> Result<String, String> {
    Ok(format!(
        "Your sub-threads are ready to compare:\n\n{}\n\nLook at what each one made (`task_get_subthread` returns its artifacts). Do not change files yet. Then call `task_request_decision` with `kind: \"results\"`: `summary` compares them in a few plain sentences, and `options` has one entry per usable result with `id` set to its task_id, `description` as a one-line verdict, and `recommended: true` on the best one. Leave out failed or unfinished ones. The user picks from that one card, so do not call `task_complete`.",
        describe_all(db, subs)?
    ))
}

pub fn context_block(db: &Database, task: &OrchTask) -> Result<Option<String>, String> {
    if let Some(block) = machine_runs::context_block(db, task)? {
        return Ok(Some(block));
    }
    if let Some(parent_id) = task.parent_task_id.as_deref() {
        let title = store::get_task(db, parent_id)?.map(|t| t.title).unwrap_or_default();
        if build_teams::is_writer(task) {
            return Ok(Some(build_teams::writer_context(&title)));
        }
        let siblings: Vec<String> = open_subthreads(db, parent_id)?
            .iter()
            .filter(|t| t.id != task.id)
            .map(|t| format!("- {}", t.title))
            .collect();
        let is_repoless = task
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
                .is_none();
        let finish_instruction = if is_repoless {
            format!("This is a sub-thread of “{title}”. The user judges all of its results together on one card that the parent thread presents, so make a finished result of your own, publish your findings as artifacts via `task_publish_artifact`, and end with `task_complete`; its `summary` says what is distinct about this result.")
        } else {
            format!("This is a sub-thread of “{title}”. The user judges all of its results together on one card that the parent thread presents, so make a finished result of your own and end with `task_complete`; its `summary` says what is distinct about this result. Commit the files that belong to it.")
        };
        let mut lines = vec![
            "### Sub-thread".to_string(),
            finish_instruction,
            "Do not show a Plan Card. Use `task_request_decision` (`kind: \"decision\"`) only when you cannot continue without an answer.".to_string(),
        ];
        if !siblings.is_empty() {
            lines.push(format!(
                "These sub-threads run at the same time. Do only your own item:\n{}",
                siblings.join("\n")
            ));
        }
        return Ok(Some(lines.join("\n")));
    }
    let subs = open_subthreads(db, &task.id)?;
    if subs.is_empty() {
        if task.is_turbo_lead() {
            return Ok(None);
        }
        return Ok(Some(format!(
            "### Sub-threads\nWhen the user wants several versions of one thing, or independent parts they will judge together, call `task_spawn_subthreads` once (up to {MAX_SUBTHREADS}). They start from this thread's branch, so commit anything they need first. Then end your turn: you are resumed when all have finished, to compare them and show one results card. Do not use sub-threads for steps that depend on each other."
        )));
    }
    if build_teams::has_writers(&subs) {
        return build_teams::lead_context(db, task, &subs).map(Some);
    }
    let next = if is_waiting(db, &task.id)? {
        "Some are still working. You are resumed when all have finished, so do not wait for them inside your turn and do not call `task_complete`."
    } else if has_transitioned_from_results(db, &task.id)? {
        "You can ask sub-threads for changes with `task_send_subthread` (then end your turn), show updated results with `task_request_decision` (`kind: \"results\"`), or move forward directly into a Plan Card (`task_request_decision` with `kind: \"plan\"`), a Decision Card (`kind: \"decision\"`), or finish with `task_complete`."
    } else {
        "Their results are on one card where the user picks what to continue with. To ask one for changes use `task_send_subthread`, then end your turn. To change what the card says, call `task_request_decision` with `kind: \"results\"` again, or transition to `kind: \"plan\"` / `kind: \"decision\"` if the user asked to move into planning or a decision. Do not call `task_complete` before the user has picked."
    };
    Ok(Some(format!(
        "### Your Sub-threads\n{}\n\n{next}",
        describe_all(db, &subs)?
    )))
}

fn refuse_if_blocked(state: &AppState, parent_id: &str) -> Result<(), ApiError> {
    let parent = store::get_task(&state.db, parent_id).map_err(internal)?;
    match parent.as_ref().and_then(blockers::refusal) {
        Some(refusal) => Err(conflict(refusal)),
        None => Ok(()),
    }
}

pub async fn show_results(state: &AppState, parent_id: &str) -> Result<OrchTask, ApiError> {
    if machine_runs::is_run(&state.db, parent_id).map_err(internal)? {
        return Err(conflict("The results of this run are already on its card"));
    }
    if !is_waiting(&state.db, parent_id).map_err(internal)? {
        return Err(conflict("This thread is not waiting for sub-threads"));
    }
    refuse_if_blocked(state, parent_id)?;
    if state.orchestrator.is_task_active(parent_id).await {
        return Err(conflict("The thread is still working. Try again when it stops."));
    }
    if has_pending_non_results_decision(&state.db, parent_id).map_err(internal)? {
        return Err(conflict("Answer this thread's question first"));
    }
    let subs = open_subthreads(&state.db, parent_id).map_err(internal)?;
    let writers = build_teams::has_writers(&subs);
    if writers && !subs.iter().all(|t| is_finished(t.status)) {
        return Err(conflict(build_teams::WRITERS_WORKING));
    }
    if !subs.iter().any(|t| is_finished(t.status)) {
        return Err(conflict("No sub-thread has finished yet"));
    }
    if writers {
        build_teams::collect(state, parent_id).await.map_err(internal)?;
    } else if waits::remove_waits(&state.db, parent_id, None, Finished).map_err(internal)? {
        present(state, parent_id).await.map_err(internal)?;
    }
    store::get_task(&state.db, parent_id)
        .map_err(internal)?
        .ok_or_else(|| (StatusCode::NOT_FOUND, "Task not found".to_string()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ContinueMode {
    Build,
    Plan,
}

pub async fn continue_with(
    state: &AppState,
    decision_id: &str,
    picked_ids: &[String],
    note: &str,
    attachments: Vec<Attachment>,
    mode: Option<&str>,
) -> Result<OrchDecision, ApiError> {
    Box::pin(continue_with_inner(
        state,
        decision_id,
        picked_ids,
        note,
        attachments,
        mode,
    ))
    .await
}

async fn continue_with_inner(
    state: &AppState,
    decision_id: &str,
    picked_ids: &[String],
    note: &str,
    attachments: Vec<Attachment>,
    mode: Option<&str>,
) -> Result<OrchDecision, ApiError> {
    let mode = match mode.map(str::trim) {
        None | Some("") | Some("build") => ContinueMode::Build,
        Some("plan") => ContinueMode::Plan,
        Some(other) => {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("Invalid continue mode '{other}': expected 'build' or 'plan'"),
            ));
        }
    };
    let lock = state.orchestrator.plan_reply_lock_for(decision_id).await;
    let _guard = lock.lock().await;
    let decision = store::get_decision(&state.db, decision_id)
        .map_err(internal)?
        .ok_or_else(|| (StatusCode::NOT_FOUND, "Decision not found".to_string()))?;
    if decision.kind != "results" {
        return Err((
            StatusCode::BAD_REQUEST,
            "Only a results card can be continued".to_string(),
        ));
    }
    if decision.status != "pending" {
        return Err(conflict(format!("This card is already {}", decision.status)));
    }
    let parent_id = decision.task_id.as_str();
    refuse_if_blocked(state, parent_id)?;
    let subs = open_subthreads(&state.db, parent_id).map_err(internal)?;
    if mode == ContinueMode::Build && picked_ids.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "Pick at least one result".to_string()));
    }
    let mut picked: Vec<OrchTask> = Vec::new();
    for id in picked_ids {
        let sub = subs.iter().find(|t| t.id == *id).ok_or_else(|| {
            (
                StatusCode::BAD_REQUEST,
                format!("'{id}' is not one of this card's results"),
            )
        })?;
        if !is_finished(sub.status) {
            return Err(conflict(format!("“{}” is still working", sub.title)));
        }
        if !picked.iter().any(|t| t.id == sub.id) {
            picked.push(sub.clone());
        }
    }
    if state.orchestrator.is_task_busy(parent_id).await {
        return Err(conflict("The thread is still working. Try again when it stops."));
    }
    state
        .orchestrator
        .supersede_handed_back_turn(parent_id, SUPERSEDE_RELEASE_TIMEOUT)
        .await;
    let parent = store::get_task(&state.db, parent_id)
        .map_err(internal)?
        .ok_or_else(|| (StatusCode::NOT_FOUND, "Task not found".to_string()))?;
    let parent = ensure_task_worktree(state, &parent)
        .await
        .map_err(conflict)?
        .unwrap_or(parent);

    let merged = if picked.is_empty() {
        Vec::new()
    } else {
        let released = state.orchestrator.update_hold_released(false);
        if tokio::time::timeout(HELD_MERGE_WAIT, released).await.is_err() {
            return Err((StatusCode::SERVICE_UNAVAILABLE, HELD_MERGE_ERROR.to_string()));
        }
        // why: The claim keeps turns and merges out of the parent's worktree meanwhile.
        if !state.orchestrator.try_claim_active_merge(parent_id).await {
            return Err(conflict("The thread is merging. Try again when it finishes."));
        }
        let merged = bring_in(state, &parent, &picked, false).await;
        state.orchestrator.release_active_merge(parent_id).await;
        merged
    };

    let titles: Vec<&str> = picked.iter().map(|t| t.title.as_str()).collect();
    let note = note.trim();
    let answer = match mode {
        ContinueMode::Build => match note {
            "" => format!("Continue with {}", titles.join(", ")),
            note => format!("Continue with {}: {note}", titles.join(", ")),
        },
        ContinueMode::Plan => {
            let base = if titles.is_empty() {
                "Plan from results".to_string()
            } else {
                format!("Plan with {}", titles.join(", "))
            };
            match note {
                "" => base,
                note => format!("{base}: {note}"),
            }
        }
    };
    let prompt = match mode {
        ContinueMode::Build => continue_prompt(&state.db, &picked, &merged, note).map_err(internal)?,
        ContinueMode::Plan => {
            continue_plan_prompt(&state.db, &subs, &picked, &merged, note).map_err(internal)?
        }
    };
    let resolved = store::resolve_decision(&state.db, decision_id, "resolved", Some(&answer))
        .map_err(internal)?
        .ok_or_else(|| (StatusCode::NOT_FOUND, "Decision not found".to_string()))?;
    waits::remove_waits(&state.db, parent_id, None, Finished).map_err(internal)?;
    // why: Before the turn starts: one that ended first would find them open and show another card.
    mark_closed(&state.db, &subs, true).map_err(internal)?;
    if let Err(e) = spawn_task_turn_with_attachments(
        state.clone(),
        parent_id.to_string(),
        prompt,
        attachments,
    )
    .await
    {
        mark_closed(&state.db, &subs, false).map_err(internal)?;
        if let Some(reopened) = store::reopen_decision(&state.db, decision_id).map_err(internal)? {
            publish_results(state, reopened, parent.title);
        }
        return Err(conflict(format!("The thread could not carry on: {e}")));
    }
    state.orchestrator.publish_event(
        state,
        OrchEvent::DecisionResolved {
            decision: resolved.clone(),
            task_title: parent.title.clone(),
        },
    );
    close_subthreads(state, &parent, subs).await.map_err(internal)?;
    Ok(resolved)
}

pub(super) fn mark_closed(db: &Database, subs: &[OrchTask], closed: bool) -> Result<(), String> {
    for sub in subs {
        store::update_task(
            db,
            &sub.id,
            UpdateOrchTaskParams {
                acknowledged_at: Some(closed.then(store::now_rfc3339)),
                ..Default::default()
            },
        )?;
    }
    Ok(())
}

pub(super) async fn bring_in(
    state: &AppState,
    parent: &OrchTask,
    picked: &[OrchTask],
    merge_all: bool,
) -> Vec<String> {
    let parent_dir = parent
        .worktree_path
        .as_deref()
        .map(PathBuf::from)
        .filter(|p| p.is_dir());
    let mut notes = Vec::with_capacity(picked.len());
    for (i, sub) in picked.iter().enumerate() {
        let Some(branch) = sub.branch.as_deref().filter(|b| !b.trim().is_empty()) else {
            notes.push("its files are in this thread's folder".to_string());
            continue;
        };
        if let Some(dir) = sub.worktree_path.as_deref().filter(|d| Path::new(d).is_dir()) {
            if let Err(e) = git_diff::commit_all(Path::new(dir), &sub.title).await {
                notes.push(format!("NOT merged: {e}. Its files are in `{dir}`"));
                continue;
            }
        } else if sub.node_id.as_deref().is_none_or(|n| n.trim().is_empty()) {
            notes.push("its files are in this thread's folder".to_string());
            continue;
        }
        if !has_unmerged_changes(state, sub).await {
            notes.push(if merge_all {
                "nothing left to merge".to_string()
            } else {
                "it changed no files; its result is in its artifacts".to_string()
            });
            continue;
        }
        let Some(parent_dir) = parent_dir.as_deref().filter(|_| merge_all || i == 0) else {
            notes.push(format!("not merged yet: take what you need from branch `{branch}`"));
            continue;
        };
        notes.push(match git_diff::merge_into_worktree(parent_dir, branch).await {
            Ok(()) => format!("merged into this thread's branch from `{branch}`"),
            Err(e) => format!("NOT merged from branch `{branch}`: {e}. Merge it yourself first"),
        });
    }
    notes
}

fn continue_prompt(
    db: &Database,
    picked: &[OrchTask],
    notes: &[String],
    user_note: &str,
) -> Result<String, String> {
    let mut lines = vec!["The user looked at the results and picked:".to_string()];
    for (sub, note) in picked.iter().zip(notes) {
        lines.push(format!("- **{}** (task_id: `{}`): {note}", sub.title, sub.id));
        for artifact in store::list_artifacts(db, Some(&sub.id))? {
            lines.push(format!("  Artifact: {} “{}”", artifact.kind, artifact.title));
        }
    }
    if !user_note.is_empty() {
        lines.push(format!("\nThe user's note:\n{user_note}"));
    }
    lines.push("\nAll sub-threads are closed now. `task_get_subthread` still returns what the picked ones published. Carry on with this thread's goal yourself, starting from the picked result instead of making it again, then call `task_complete`.".to_string());
    Ok(lines.join("\n"))
}

fn continue_plan_prompt(
    db: &Database,
    subs: &[OrchTask],
    picked: &[OrchTask],
    notes: &[String],
    user_note: &str,
) -> Result<String, String> {
    let mut lines = if picked.is_empty() {
        vec![
            "The user looked at the sub-thread results and wants to move into planning based on them:"
                .to_string(),
            describe_all(db, subs)?,
        ]
    } else {
        let mut l = vec!["The user looked at the results and wants to plan starting from:".to_string()];
        for (sub, note) in picked.iter().zip(notes) {
            l.push(format!("- **{}** (task_id: `{}`): {note}", sub.title, sub.id));
            for artifact in store::list_artifacts(db, Some(&sub.id))? {
                l.push(format!("  Artifact: {} “{}”", artifact.kind, artifact.title));
            }
        }
        l
    };
    if !user_note.is_empty() {
        lines.push(format!("\nThe user's note:\n{user_note}"));
    }
    lines.push("\nAll sub-threads are closed now. Stay read-only (do NOT edit repository files yet). Use `task_get_subthread` to read any artifacts from the closed sub-threads. Draft a concise Plan (`spec` artifact) and call `task_request_decision` with `kind: \"plan\"` (put any open questions in `questions[]`).".to_string());
    Ok(lines.join("\n"))
}

async fn resolve_pending_results_card(
    state: &AppState,
    task_id: &str,
    task_title: &str,
    answer: &str,
) -> Result<Option<OrchDecision>, String> {
    let Some(card) = store::pending_results(&state.db, task_id)? else {
        return Ok(None);
    };
    let lock = state.orchestrator.plan_reply_lock_for(&card.id).await;
    let _guard = lock.lock().await;
    let Some(current) = store::get_decision(&state.db, &card.id)? else {
        return Ok(None);
    };
    if current.status != "pending" {
        return Ok(None);
    }
    store::set_decision_outcome(&state.db, &card.id, "revise")?;
    let answer = answer.trim();
    let Some(resolved) = store::resolve_decision(
        &state.db,
        &card.id,
        "resolved",
        (!answer.is_empty()).then_some(answer),
    )?
    else {
        return Ok(None);
    };
    super::decision_chat::evict_decision_chat_sessions(state, &card.id).await;
    super::plan_replies::close_open_replies(state, &card.id).await?;
    state.orchestrator.publish_event(
        state,
        OrchEvent::DecisionResolved {
            decision: resolved.clone(),
            task_title: task_title.to_string(),
        },
    );
    Ok(Some(resolved))
}

/// why: Feedback on a results card supersedes that round's card so the parent returns to
/// Working (and later waits on sub-threads as Working) until fresh results are presented.
pub(super) async fn resolve_pending_results_for_change_request(
    state: &AppState,
    task_id: &str,
    task_title: &str,
    feedback: &str,
) -> Result<Option<OrchDecision>, String> {
    resolve_pending_results_card(state, task_id, task_title, feedback).await
}

pub async fn resolve_pending_results_for_transition(
    state: &AppState,
    task_id: &str,
    task_title: &str,
    next_kind: &str,
) -> Result<Option<OrchDecision>, String> {
    let answer = format!("Superseded by {next_kind} card");
    Box::pin(resolve_pending_results_card(
        state,
        task_id,
        task_title,
        &answer,
    ))
    .await
}

pub async fn close_open_subthreads_for_transition(
    state: &AppState,
    parent_id: &str,
) -> Result<(), String> {
    Box::pin(async move {
        let Some(parent) = store::get_task(&state.db, parent_id)? else {
            return Ok(());
        };
        let subs = open_subthreads(&state.db, parent_id)?;
        if subs.is_empty() || build_teams::has_writers(&subs) {
            return Ok(());
        }
        resolve_pending_results_for_transition(state, parent_id, &parent.title, "transition")
            .await?;
        waits::remove_waits(&state.db, parent_id, None, Finished)?;
        mark_closed(&state.db, &subs, true)?;
        close_subthreads(state, &parent, subs).await
    })
    .await
}

pub(super) async fn dismiss(state: &AppState, decision: &OrchDecision) -> Result<(), String> {
    super::decision_chat::evict_decision_chat_sessions(state, &decision.id).await;
    super::plan_replies::close_open_replies(state, &decision.id).await?;
    let Some(dismissed) = store::resolve_decision(&state.db, &decision.id, "dismissed", None)?
    else {
        return Ok(());
    };
    let task_title = store::get_task(&state.db, &dismissed.task_id)?
        .map(|t| t.title)
        .unwrap_or_default();
    state.orchestrator.publish_event(
        state,
        OrchEvent::DecisionResolved {
            decision: dismissed,
            task_title,
        },
    );
    Ok(())
}

pub(super) async fn dismiss_questions(state: &AppState, task_id: &str) -> Result<(), String> {
    for decision in store::list_decisions(&state.db, Some(task_id))? {
        if decision.status == "pending" {
            dismiss(state, &decision).await?;
        }
    }
    Ok(())
}

/// why: Closes the parent's round. Unmerged work and its worktree stay, so a closed result can still be
/// opened from History.
pub(super) async fn close_subthreads(
    state: &AppState,
    parent: &OrchTask,
    subs: Vec<OrchTask>,
) -> Result<(), String> {
    for sub in subs {
        close_task(state, &sub.id).await?;
        dismiss_questions(state, &sub.id).await?;
        state.vault.drops().shred_task_drops(&sub.id);
        state.vault_cards.dismiss_for_task(state, &sub.id);
        let mut patch = UpdateOrchTaskParams {
            // why: The parent's branch goes away when the parent merges.
            base_branch: Some(parent.base_branch.clone()),
            ..Default::default()
        };
        if let Some(dir) = sub.worktree_path.as_deref() {
            if !state.orchestrator.is_task_active(&sub.id).await
                && !has_unmerged_changes(state, &sub).await
            {
                media_snapshot::refresh(&state.db, &sub.id);
                let repo = resolve_task_primary_repo_dir(state, &sub).unwrap_or_default();
                git_diff::remove_git_worktree(
                    &repo,
                    &state.db.worktrees_dir,
                    Path::new(dir),
                    sub.branch.as_deref(),
                )
                .await?;
                let _ = state.acp_manager.evict_chat_sessions(&sub.id).await;
                patch.worktree_path = Some(None);
            }
        }
        if let Some(closed) = store::update_task(&state.db, &sub.id, patch)? {
            publish_task(state, closed);
        }
    }
    Ok(())
}

pub async fn close_parent(state: &AppState, parent_id: &str) -> Result<(), String> {
    if let Some(parent) = store::get_task(&state.db, parent_id)? {
        waits::remove_waits(&state.db, parent_id, None, Finished)?;
        let subs = open_subthreads(&state.db, parent_id)?;
        close_subthreads(state, &parent, subs).await?;
    }
    close_task(state, parent_id).await
}

pub async fn stop_with_subthreads(
    state: &AppState,
    id: &str,
) -> Result<Option<(OrchTask, bool)>, String> {
    if machine_runs::is_run(&state.db, id)? {
        return machine_runs::stop(state, id).await.map(Some);
    }
    let waiting = is_waiting(&state.db, id)?;
    waits::set_held(&state.db, id, Finished, true)?;
    let Some((task, mut stopped)) = stop_task_impl(state, id).await? else {
        return Ok(None);
    };
    if waiting {
        for sub in open_subthreads(&state.db, id)? {
            if !is_finished(sub.status) {
                if let Some((_, was_running)) = stop_task_impl(state, &sub.id).await? {
                    stopped |= was_running;
                }
            }
        }
    }
    if store::pending_results(&state.db, id)?.is_some() {
        let rested = rest_parent(state, id, None).await?;
        return Ok(rested.map(|t| (t, stopped)));
    }
    if waiting {
        return Ok(publish_current(state, id)?.map(|t| (t, stopped)));
    }
    Ok(Some((task, stopped)))
}

pub async fn resume_held(state: &AppState, id: &str) -> Result<Option<OrchTask>, String> {
    let held = waits::waits_of(&state.db, id, Finished)?
        .iter()
        .any(|w| w.released_at.is_none() && w.held);
    if !held {
        return Ok(None);
    }
    for sub in open_subthreads(&state.db, id)? {
        if sub.status == OrchTaskStatus::Paused {
            resume_subthread(state, sub).await?;
        }
    }
    waits::set_held(&state.db, id, Finished, false)?;
    let parent = rest_parent(state, id, None).await?;
    check(state, id).await?;
    Ok(parent)
}

async fn resume_subthread(state: &AppState, sub: OrchTask) -> Result<(), String> {
    let resumed = continue_task_turn(
        state.clone(),
        sub.id.clone(),
        DEFAULT_RESUME_PROMPT.to_string(),
        Vec::new(),
    )
    .await;
    let Err(error) = resumed else {
        return Ok(());
    };
    let failed = store::update_task(
        &state.db,
        &sub.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Failed),
            error: Some(Some(error)),
            ..Default::default()
        },
    )?;
    if let Some(task) = failed {
        publish_task(state, task);
    }
    Ok(())
}

/// why: A restart that leaves a sub-thread stopped must not make its parent start a turn by itself.
pub fn hold_parent_of(state: &AppState, sub: &OrchTask) -> Result<(), String> {
    let Some(parent_id) = sub.parent_task_id.as_deref() else {
        return Ok(());
    };
    if machine_runs::is_run(&state.db, parent_id)? {
        return Ok(());
    }
    waits::set_held(&state.db, parent_id, Finished, true)?;
    publish_current(state, parent_id).map(|_| ())
}

pub async fn cancel_with_subthreads(
    state: &AppState,
    id: &str,
) -> Result<Option<OrchTask>, String> {
    let Some(task) = store::get_task(&state.db, id)? else {
        return Ok(None);
    };
    let subs = open_subthreads(&state.db, id)?;
    let mut family = subs.clone();
    family.push(task);
    let (ending, id) = (state.clone(), id.to_string());
    while_merges_held_off(state, family, async move {
        let state = &ending;
        waits::remove_waits(&state.db, &id, None, Finished)?;
        state.db.with_conn(|conn| {
            conn.execute(
                "UPDATE orch_clank_slices SET state = 'handed_back', updated_at = ?2
                 WHERE lead_task_id = ?1 AND state IN ('waiting', 'running', 'merging')",
                rusqlite::params![&id, store::now_rfc3339()],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
        })?;
        let card = store::pending_results(&state.db, &id)?;
        let cancelled = cancel_claimed(state, &id).await?;
        if let Some(card) = card {
            dismiss(state, &card).await?;
        }
        for sub in subs {
            dismiss_questions(state, &sub.id).await?;
            cancel_claimed(state, &sub.id).await?;
        }
        Ok(cancelled)
    })
    .await
}

pub async fn delete_with_subthreads(
    state: &AppState,
    id: &str,
) -> Result<Option<DeleteTaskResponse>, String> {
    let Some(task) = store::get_task(&state.db, id)? else {
        return Ok(None);
    };
    let mut threads = store::list_subthreads(&state.db, id)?;
    let parent_id = task.parent_task_id.clone();
    threads.push(task);
    let (ending, id) = (state.clone(), id.to_string());
    while_merges_held_off(state, threads.clone(), async move {
        let state = &ending;
        // why: Otherwise the parent would start a turn once its first sub-thread is gone.
        waits::remove_waits(&state.db, &id, None, Finished)?;
        let mut reply = DeleteTaskResponse {
            deleted: true,
            id,
            ..DeleteTaskResponse::default()
        };
        for thread in threads {
            reply.cleaned_worktree = delete_thread(state, &thread).await?;
            reply.deleted_ids.push(thread.id);
        }
        if let Some(parent_id) = parent_id {
            on_subthread_deleted(state, &parent_id).await?;
        }
        Ok(Some(reply))
    })
    .await
}

pub async fn on_subthread_deleted(state: &AppState, parent_id: &str) -> Result<(), String> {
    if machine_runs::is_run(&state.db, parent_id)? {
        return machine_runs::refresh(state, parent_id).await;
    }
    if open_subthreads(&state.db, parent_id)?.is_empty()
        && store::pending_results(&state.db, parent_id)?.is_some()
    {
        return end_empty_round(state, parent_id).await;
    }
    check(state, parent_id).await
}

pub fn detach_if_over(db: &Database, task: &OrchTask) -> Result<(), String> {
    let Some(parent_id) = task.parent_task_id.as_deref() else {
        return Ok(());
    };
    let parent = store::get_task(db, parent_id)?;
    let over = task.acknowledged_at.is_some()
        || parent.as_ref().is_none_or(|p| {
            p.status == OrchTaskStatus::Cancelled
                || p.acknowledged_at.is_some()
                || p.merged_at.is_some()
        });
    if !over {
        return Ok(());
    }
    store::set_parent_task(db, &task.id, None)?;
    if let Some(parent) = parent {
        store::update_task(
            db,
            &task.id,
            UpdateOrchTaskParams {
                base_branch: Some(parent.base_branch),
                ..Default::default()
            },
        )?;
    }
    Ok(())
}
