use super::nodes::protocol_mismatch_version;
use super::routes::{discard_unstarted_task, DEFAULT_RESUME_PROMPT};
use super::runner::continue_task_turn;
use super::settle::close_task;
use super::store::{self, CreateOrchTaskParams, UpdateOrchTaskParams};
use super::subthreads::{self, is_finished};
use super::task_lifecycle::{cancel_claimed, while_merges_held_off, MERGING_REFUSAL};
use super::ticket_manager::start_new_thread;
use super::types::{compact_single_line, AutonomyMode, OrchEvent, OrchTask, OrchTaskStatus};
use super::waits::{self, WaitRule::Finished};
use crate::db::Database;
use crate::models::is_node_excluded;
use crate::state::AppState;
use crate::worker::protocol::{WorkerNodeRecord, WorkerNodeStatus};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use roger_protocol::{MachineRun, MachineRunPhase, MachineRunTarget, StartMachineRunBody};
use std::collections::HashSet;

pub const TURN_REFUSAL: &str =
    "This card runs one action on every machine. Open a machine's own thread to write to it, or retry it from the card.";
pub const MOVE_REFUSAL: &str = "This thread belongs to one machine and can't move to another.";
const NOT_RUN: &str = "Not run";
const RESULT_CHARS: usize = 240;

type ApiError = (StatusCode, String);

fn internal(e: String) -> ApiError {
    (StatusCode::INTERNAL_SERVER_ERROR, e)
}

fn conflict(msg: impl Into<String>) -> ApiError {
    (StatusCode::CONFLICT, msg.into())
}

struct Fleet {
    nodes: Vec<WorkerNodeRecord>,
    excluded: Vec<String>,
}

impl Fleet {
    fn load(state: &AppState) -> Result<Self, String> {
        let nodes = if state.server.owns_workers() {
            state
                .db
                .list_worker_nodes()?
                .into_iter()
                .filter(|n| n.moved_to_hub.is_none())
                .collect()
        } else {
            Vec::new()
        };
        Ok(Self {
            nodes,
            excluded: state.db.get_settings()?.node_routing_excluded_nodes,
        })
    }

    fn why_not(&self, node_id: &str, agent_id: &str) -> Option<String> {
        if is_node_excluded(&self.excluded, node_id) {
            return Some("Excluded".to_string());
        }
        if node_id == "local" {
            return None;
        }
        let Some(node) = self.nodes.iter().find(|n| n.id == node_id) else {
            return Some("No longer paired".to_string());
        };
        if !node.enabled {
            return Some("Turned off".to_string());
        }
        match node.status {
            WorkerNodeStatus::Offline => return Some("Offline".to_string()),
            WorkerNodeStatus::Draining => return Some("Draining".to_string()),
            WorkerNodeStatus::Online | WorkerNodeStatus::Degraded => {}
        }
        if protocol_mismatch_version(node).is_some()
            || !node.capabilities.supports_projectless_tasks
        {
            return Some("Needs a Roger update".to_string());
        }
        let agents = &node.capabilities.agents;
        if !agents.is_empty() && !agents.iter().any(|a| a.id == agent_id && a.available) {
            return Some(format!("{agent_id} is not available there"));
        }
        None
    }

    fn mark(&self, target: &mut MachineRunTarget, agent_id: &str, phase: MachineRunPhase) {
        if target.task_id.is_some() || target.node_id.is_empty() {
            return;
        }
        let why_not = self.why_not(&target.node_id, agent_id);
        target.ready = why_not.is_none();
        target.not_run = match phase {
            MachineRunPhase::Confirming => why_not,
            MachineRunPhase::Started => Some(why_not.unwrap_or_else(|| NOT_RUN.to_string())),
        };
    }

    fn targets(&self, state: &AppState, agent_id: &str) -> Vec<MachineRunTarget> {
        let here = state
            .server
            .machine_name()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| "This machine".to_string());
        std::iter::once(("local".to_string(), here))
            .chain(self.nodes.iter().map(|n| (n.id.clone(), n.name.clone())))
            .map(|(node_id, name)| {
                let mut target = MachineRunTarget {
                    node_id,
                    name,
                    ..Default::default()
                };
                self.mark(&mut target, agent_id, MachineRunPhase::Confirming);
                target
            })
            .collect()
    }

    fn knows(&self, state: &AppState, machine: &str) -> bool {
        let same = |name: &str| {
            let short = |raw: &str| raw.trim().trim_end_matches(".local").to_ascii_lowercase();
            short(name) == short(machine)
        };
        state.server.machine_name().is_some_and(|name| same(&name))
            || self
                .nodes
                .iter()
                .any(|n| same(&n.name) || n.capabilities.hostname.as_deref().is_some_and(same))
    }
}

pub async fn create(
    state: &AppState,
    params: CreateOrchTaskParams,
    prompt: String,
    autonomy: AutonomyMode,
    started_from: Option<&str>,
) -> Result<OrchTask, String> {
    let fleet = Fleet::load(state)?;
    let parent = store::create_task(&state.db, params)?;
    let mut machines = fleet.targets(state, &parent.agent_id);
    if let Some(name) = started_from.filter(|name| !fleet.knows(state, name)) {
        machines.push(MachineRunTarget {
            name: name.to_string(),
            not_run: Some("Not paired with the hub as a worker".to_string()),
            ..Default::default()
        });
    }
    let parent = store::update_task(
        &state.db,
        &parent.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::NeedsDecision),
            autonomy_mode: autonomy.is_autonomous().then_some(AutonomyMode::Full),
            machine_run: Some(Some(MachineRun {
                phase: MachineRunPhase::Confirming,
                prompt,
                machines,
            })),
            ..Default::default()
        },
    )?
    .ok_or_else(|| format!("Task '{}' not found", parent.id))?;
    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskCreated {
            task: parent.clone(),
        },
    );
    if !autonomy.is_autonomous() {
        return Ok(parent);
    }
    let ready: Vec<String> = parent
        .machine_run
        .iter()
        .flat_map(|run| &run.machines)
        .filter(|m| m.ready)
        .map(|m| m.node_id.clone())
        .collect();
    if ready.is_empty() {
        return Ok(parent);
    }
    start(state, &parent.id, &ready).await.map_err(|(_, e)| e)
}

fn open_run(db: &Database, parent_id: &str) -> Result<(OrchTask, MachineRun), ApiError> {
    let parent = store::get_task(db, parent_id)
        .map_err(internal)?
        .ok_or_else(|| (StatusCode::NOT_FOUND, "Task not found".to_string()))?;
    let run = parent
        .machine_run
        .clone()
        .ok_or_else(|| conflict("This thread does not run on every machine"))?;
    if parent.status == OrchTaskStatus::Cancelled || parent.acknowledged_at.is_some() {
        return Err(conflict("This run is already closed"));
    }
    Ok((parent, run))
}

fn save(state: &AppState, parent_id: &str, run: MachineRun) -> Result<(), String> {
    store::update_task(
        &state.db,
        parent_id,
        UpdateOrchTaskParams {
            machine_run: Some(Some(run)),
            ..Default::default()
        },
    )
    .map(|_| ())
}

fn create_thread(
    state: &AppState,
    parent: &OrchTask,
    target: &MachineRunTarget,
) -> Result<OrchTask, String> {
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: format!("{} · {}", parent.title, target.name),
            goal: parent.goal.clone(),
            agent_id: parent.agent_id.clone(),
            model: parent.model.clone(),
            work_type: parent.work_type.clone(),
            routing_slot: parent.routing_slot,
            base_routing_slot: parent.base_routing_slot,
            slot_escalation_reason: parent.slot_escalation_reason.clone(),
            parent_task_id: Some(parent.id.clone()),
            requested_node_id: Some(target.node_id.clone()),
            ..Default::default()
        },
    )?;
    if !parent.autonomy_mode.is_autonomous() {
        return Ok(task);
    }
    let updated = store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            autonomy_mode: Some(AutonomyMode::Full),
            ..Default::default()
        },
    )?;
    Ok(updated.unwrap_or(task))
}

async fn launch(state: &AppState, task_id: &str, prompt: &str) -> Result<(), String> {
    if let Err(e) = start_new_thread(state, task_id, prompt.to_string(), Vec::new()).await {
        subthreads::fail_unstarted(state, task_id, e)?;
    }
    Ok(())
}

pub async fn start(
    state: &AppState,
    parent_id: &str,
    node_ids: &[String],
) -> Result<OrchTask, ApiError> {
    let lock = state.orchestrator.plan_reply_lock_for(parent_id).await;
    let _guard = lock.lock().await;
    let (parent, mut run) = open_run(&state.db, parent_id)?;
    if run.phase != MachineRunPhase::Confirming {
        return Err(conflict("This run has already started"));
    }
    let chosen: HashSet<&str> = node_ids.iter().map(String::as_str).collect();
    if let Some(unknown) = chosen
        .iter()
        .find(|id| id.is_empty() || !run.machines.iter().any(|m| m.node_id == **id))
    {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("'{unknown}' is not one of this run's machines"),
        ));
    }
    let fleet = Fleet::load(state).map_err(internal)?;
    run.phase = MachineRunPhase::Started;
    for target in &mut run.machines {
        fleet.mark(target, &parent.agent_id, run.phase);
    }
    let mut created: Vec<OrchTask> = Vec::new();
    for target in &mut run.machines {
        if !target.ready || !chosen.contains(target.node_id.as_str()) {
            continue;
        }
        match create_thread(state, &parent, target) {
            Ok(task) => {
                target.task_id = Some(task.id.clone());
                target.not_run = None;
                created.push(task);
            }
            Err(e) => {
                for task in &created {
                    discard_unstarted_task(state, &task.id).await;
                }
                return Err(internal(e));
            }
        }
    }
    if created.is_empty() {
        return Err(conflict("None of the chosen machines can run this now"));
    }
    let prompt = run.prompt.clone();
    // why: a thread looks up its machine here, so the list is stored before any of them starts.
    save(state, parent_id, run).map_err(internal)?;
    for task in &created {
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskCreated { task: task.clone() });
    }
    refresh_locked(state, parent_id).map_err(internal)?;
    for task in &created {
        launch(state, &task.id, &prompt).await.map_err(internal)?;
    }
    refresh_locked(state, parent_id).map_err(internal)?;
    Ok(open_run(&state.db, parent_id)?.0)
}

pub async fn run_on(
    state: &AppState,
    parent_id: &str,
    node_id: &str,
) -> Result<OrchTask, ApiError> {
    let lock = state.orchestrator.plan_reply_lock_for(parent_id).await;
    let _guard = lock.lock().await;
    let (parent, mut run) = open_run(&state.db, parent_id)?;
    if run.phase != MachineRunPhase::Started {
        return Err(conflict("Confirm this run first"));
    }
    let prompt = run.prompt.clone();
    let target = run
        .machines
        .iter_mut()
        .find(|m| !m.node_id.is_empty() && m.node_id == node_id)
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                "That machine is not part of this run".to_string(),
            )
        })?;
    let earlier = match target.task_id.as_deref() {
        Some(id) => store::get_task(&state.db, id)
            .map_err(internal)?
            .filter(|t| t.status != OrchTaskStatus::Cancelled),
        None => None,
    };
    if let Some(sub) = earlier {
        if !is_finished(sub.status) {
            return Err(conflict(format!("{} is still working", target.name)));
        }
        if !matches!(sub.status, OrchTaskStatus::Failed | OrchTaskStatus::Paused) {
            return Err(conflict(format!("{} is already done", target.name)));
        }
        let has_begun = store::list_task_messages(&state.db, &sub.id)
            .map_err(internal)?
            .iter()
            .any(|m| m.role == "user");
        if has_begun {
            continue_task_turn(
                state.clone(),
                sub.id.clone(),
                DEFAULT_RESUME_PROMPT.to_string(),
                Vec::new(),
            )
            .await
            .map_err(conflict)?;
        } else {
            launch(state, &sub.id, &prompt).await.map_err(internal)?;
        }
    } else {
        target.task_id = None;
        let fleet = Fleet::load(state).map_err(internal)?;
        if let Some(why) = fleet.why_not(&target.node_id, &parent.agent_id) {
            return Err(conflict(format!("Can't run on {}: {why}", target.name)));
        }
        let task = create_thread(state, &parent, target).map_err(internal)?;
        target.task_id = Some(task.id.clone());
        target.ready = true;
        target.not_run = None;
        save(state, parent_id, run).map_err(internal)?;
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskCreated { task: task.clone() });
        launch(state, &task.id, &prompt).await.map_err(internal)?;
    }
    refresh_locked(state, parent_id).map_err(internal)?;
    Ok(open_run(&state.db, parent_id)?.0)
}

pub async fn close(state: &AppState, parent_id: &str) -> Result<OrchTask, ApiError> {
    let lock = state.orchestrator.plan_reply_lock_for(parent_id).await;
    let _guard = lock.lock().await;
    let (parent, _) = open_run(&state.db, parent_id)?;
    let subs = subthreads::open_subthreads(&state.db, parent_id).map_err(internal)?;
    let mut family = subs.clone();
    family.push(parent.clone());
    let (ending, parent_id) = (state.clone(), parent_id.to_string());
    let closed = while_merges_held_off(state, family, async move {
        let state = &ending;
        waits::remove_waits(&state.db, &parent_id, None, Finished)?;
        let (ended, working): (Vec<_>, Vec<_>) =
            subs.into_iter().partition(|t| is_finished(t.status));
        for sub in working {
            subthreads::dismiss_questions(state, &sub.id).await?;
            cancel_claimed(state, &sub.id).await?;
        }
        subthreads::close_subthreads(state, &parent, ended).await?;
        close_task(state, &parent_id).await?;
        store::get_task(&state.db, &parent_id)
    })
    .await
    .map_err(|e| {
        if e == MERGING_REFUSAL {
            conflict(e)
        } else {
            internal(e)
        }
    })?;
    closed.ok_or_else(|| (StatusCode::NOT_FOUND, "Task not found".to_string()))
}

pub async fn stop(state: &AppState, parent_id: &str) -> Result<(OrchTask, bool), String> {
    let mut stopped = false;
    for sub in subthreads::open_subthreads(&state.db, parent_id)? {
        if !is_finished(sub.status) {
            if let Some((_, was_running)) = super::routes::stop_task_impl(state, &sub.id).await? {
                stopped |= was_running;
            }
        }
    }
    refresh(state, parent_id).await?;
    let parent = store::get_task(&state.db, parent_id)?
        .ok_or_else(|| format!("Task '{parent_id}' not found"))?;
    Ok((parent, stopped))
}

pub async fn refresh(state: &AppState, parent_id: &str) -> Result<(), String> {
    let lock = state.orchestrator.plan_reply_lock_for(parent_id).await;
    let _guard = lock.lock().await;
    refresh_locked(state, parent_id)
}

fn refresh_locked(state: &AppState, parent_id: &str) -> Result<(), String> {
    let Some(parent) = store::get_task(&state.db, parent_id)? else {
        return Ok(());
    };
    let Some(mut run) = parent.machine_run.clone() else {
        return Ok(());
    };
    if parent.status == OrchTaskStatus::Cancelled || parent.acknowledged_at.is_some() {
        return Ok(());
    }
    let fleet = Fleet::load(state)?;
    if run.phase == MachineRunPhase::Confirming {
        let unpaired = run.machines.into_iter().filter(|m| m.node_id.is_empty());
        run.machines = fleet
            .targets(state, &parent.agent_id)
            .into_iter()
            .chain(unpaired)
            .collect();
    }
    let mut threads = Vec::new();
    for target in &mut run.machines {
        let task = match target.task_id.as_deref() {
            Some(id) => store::get_task(&state.db, id)?,
            None => None,
        };
        match task {
            Some(task) => threads.push((target.name.clone(), task)),
            None => {
                target.task_id = None;
                fleet.mark(target, &parent.agent_id, run.phase);
            }
        }
    }
    let waiting: HashSet<String> = waits::waits_of(&state.db, parent_id, Finished)?
        .into_iter()
        .filter(|w| w.released_at.is_none())
        .map(|w| w.waits_for_id)
        .collect();
    let working: Vec<&OrchTask> = threads
        .iter()
        .map(|(_, task)| task)
        .filter(|task| !is_finished(task.status))
        .collect();
    for task in working.iter().filter(|task| !waiting.contains(&task.id)) {
        subthreads::wait_for(&state.db, parent_id, &task.id)?;
    }
    let (status, activity) = match run.phase {
        MachineRunPhase::Confirming => (OrchTaskStatus::NeedsDecision, None),
        MachineRunPhase::Started if working.is_empty() => {
            waits::remove_waits(&state.db, parent_id, None, Finished)?;
            (OrchTaskStatus::Completed, None)
        }
        MachineRunPhase::Started => {
            let ended = threads.len() - working.len();
            let activity = format!("{ended} of {} machines done", threads.len());
            (OrchTaskStatus::Paused, Some(activity))
        }
    };
    let summary = match status {
        OrchTaskStatus::Completed => describe(&threads, &run),
        _ => String::new(),
    };
    let is_same = parent.status == status
        && parent.current_activity == activity
        && parent.latest_summary == summary
        && parent.machine_run.as_ref() == Some(&run)
        && working.iter().all(|task| waiting.contains(&task.id));
    if is_same {
        return Ok(());
    }
    let updated = store::update_task(
        &state.db,
        parent_id,
        UpdateOrchTaskParams {
            status: Some(status),
            current_activity: Some(activity),
            latest_summary: Some(summary),
            machine_run: Some(Some(run)),
            ..Default::default()
        },
    )?;
    if let Some(task) = updated {
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task });
    }
    Ok(())
}

fn describe(threads: &[(String, OrchTask)], run: &MachineRun) -> String {
    let ran = threads.iter().map(|(name, task)| {
        let (outcome, detail) = match task.status {
            OrchTaskStatus::Failed => ("failed", task.error.as_deref().unwrap_or_default()),
            OrchTaskStatus::Cancelled => ("cancelled", ""),
            OrchTaskStatus::Paused => ("stopped", ""),
            _ => ("done", task.latest_summary.as_str()),
        };
        match compact_single_line(detail, RESULT_CHARS) {
            detail if detail.is_empty() => format!("- **{name}**: {outcome}"),
            detail => format!("- **{name}**: {outcome}. {detail}"),
        }
    });
    let not_run = run
        .machines
        .iter()
        .filter(|m| m.task_id.is_none())
        .map(|m| match m.not_run.as_deref() {
            Some(why) if why != NOT_RUN => format!("- **{}**: not run ({why})", m.name),
            _ => format!("- **{}**: not run", m.name),
        });
    ran.chain(not_run).collect::<Vec<_>>().join("\n")
}

/// why: Threads and machines change without telling the run, such as over a restart.
pub async fn sweep(state: &AppState) {
    if state.orchestrator.in_startup_recovery() {
        return;
    }
    let ids = match store::list_open_machine_runs(&state.db) {
        Ok(ids) => ids,
        Err(e) => {
            eprintln!("[orchestrator] could not list machine runs: {e}");
            return;
        }
    };
    for id in ids {
        if let Err(e) = refresh(state, &id).await {
            eprintln!("[orchestrator] could not refresh machine run {id}: {e}");
        }
    }
}

pub fn is_run(db: &Database, task_id: &str) -> Result<bool, String> {
    Ok(store::get_task(db, task_id)?.is_some_and(|t| t.machine_run.is_some()))
}

fn parent_run(db: &Database, task: &OrchTask) -> Result<Option<(OrchTask, MachineRun)>, String> {
    let Some(parent_id) = task.parent_task_id.as_deref() else {
        return Ok(None);
    };
    Ok(store::get_task(db, parent_id)?.and_then(|parent| {
        let run = parent.machine_run.clone()?;
        Some((parent, run))
    }))
}

pub fn is_fixed_to_machine(db: &Database, task_id: &str) -> Result<bool, String> {
    let Some(task) = store::get_task(db, task_id)? else {
        return Ok(false);
    };
    Ok(task.machine_run.is_some() || parent_run(db, &task)?.is_some())
}

pub fn needs_reopening(db: &Database, sub: &OrchTask) -> Result<bool, String> {
    Ok(parent_run(db, sub)?.is_some_and(|(parent, _)| parent.status == OrchTaskStatus::Completed))
}

pub fn context_block(db: &Database, task: &OrchTask) -> Result<Option<String>, String> {
    let Some((parent, run)) = parent_run(db, task)? else {
        return Ok(None);
    };
    let name = run
        .machines
        .iter()
        .find(|m| m.task_id.as_deref() == Some(task.id.as_str()))
        .map_or("this machine", |m| m.name.as_str());
    Ok(Some(format!(
        "### One Machine of Several\nThis thread does “{}” on **{name}** only. The same action runs in a separate thread on each of the other machines, so never connect to another machine or change anything there.\nThe user confirmed the action, so do it without a Plan Card. Use `task_request_decision` (`kind: \"decision\"`) only when you cannot continue without an answer.\nEnd with `task_complete`. Start its `summary` with one plain line that says what was done on {name}, or that there was nothing to do: it is shown next to the other machines on one card.",
        parent.title
    )))
}

pub(super) async fn api_start_machine_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<StartMachineRunBody>,
) -> Response {
    respond(async move { start(&state, &id, &body.node_ids).await }).await
}

pub(super) async fn api_run_on_machine(
    State(state): State<AppState>,
    Path((id, node_id)): Path<(String, String)>,
) -> Response {
    respond(async move { run_on(&state, &id, &node_id).await }).await
}

/// why: Detached so a client disconnect can't leave some machines without their thread.
async fn respond(
    work: impl std::future::Future<Output = Result<OrchTask, ApiError>> + Send + 'static,
) -> Response {
    match tokio::spawn(work).await {
        Ok(Ok(task)) => Json(task).into_response(),
        Ok(Err((status, msg))) => super::routes::err_resp(status, msg),
        Err(e) => super::routes::err_resp(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}
