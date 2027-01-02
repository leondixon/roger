use super::blockers;
use roger_protocol::ThreadProposalBlocker;
use super::checkout_queue::{
    self, resolve_task_repo, resolve_task_repo_default_branch, resolve_task_repo_name,
    resolve_task_repo_path,
};
use super::handoff;
use super::machine_runs;
use super::linear_blockers;
use super::nodes::{a_worker_could_take, names_this_machine, refuse_hub_pick};
use super::routes::discard_unstarted_task;
use super::runner::{refuse_if_excluded, require_task_repo_folder};
use super::store::{self, CreateOrchTaskParams, UpdateOrchTaskParams};
use super::ticket_manager;
use super::types::{
    AutonomyMode, OrchEvent, OrchLoopConfig, OrchLoopState, OrchTask, OrchTaskStatus, RoutingSlot,
};
use super::work_types::{self, UnclassifiedProposal};
use crate::state::AppState;
use crate::workspace::git_diff;
use axum::http::StatusCode;
use roger_protocol::{is_every_machine, MachineRunPhase, EVERY_MACHINE, UNCLASSIFIED_WORK_TYPE};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// why: a Mac on a hub calls it "hub", and the hub itself is simply local.
pub const HUB_NODE: &str = "hub";

pub fn is_hub_node(node_id: &str) -> bool {
    node_id.trim().eq_ignore_ascii_case(HUB_NODE)
}

/// why: declined means the hub certainly made nothing, so an unpinned thread may start here.
pub enum HubStart {
    Started(Box<SpawnTaskOutcome>),
    Declined(String),
    HubAway(String),
}

const GENERIC_REPLY_TITLES: &[&str] = &[
    "y",
    "yes",
    "yep",
    "yeah",
    "yup",
    "ya",
    "n",
    "no",
    "nah",
    "nope",
    "ok",
    "okay",
    "k",
    "kk",
    "sure",
    "go",
    "do it",
    "do this",
    "proceed",
    "continue",
    "lgtm",
    "approved",
    "approve",
    "sounds good",
    "thanks",
    "thank you",
    "thx",
    "ty",
    "please",
    "pls",
];

pub fn validate_task_title(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Task title cannot be empty".to_string());
    }
    let normalized: String = trimmed
        .trim_matches(|c: char| !c.is_alphanumeric())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    if normalized.chars().count() < 2 || GENERIC_REPLY_TITLES.contains(&normalized.as_str()) {
        return Err(format!(
            "Task title “{trimmed}” is too generic; provide a short descriptive title of the work to perform."
        ));
    }
    Ok(trimmed.to_string())
}

fn default_work_type() -> &'static str {
    "bounded_feature"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpawnTaskRequest {
    pub title: String,
    pub goal: Option<String>,
    pub prompt: Option<String>,
    pub source_task_ids: Vec<String>,
    pub project_id: Option<String>,
    pub branch: Option<String>,
    pub explicit_use_worktree: Option<bool>,
    pub worktree_hint: Option<String>,
    pub work_type: Option<String>,
    pub one_way_door: bool,
    pub routing_slot: Option<RoutingSlot>,
    pub fallback_slot: Option<RoutingSlot>,
    pub suggested_slug: Option<String>,
    pub unclassified_reason: Option<String>,
    pub agent_id: Option<String>,
    pub model: Option<String>,
    pub work_key: Option<String>,
    pub blocked_by: Vec<String>,
    pub merge_blockers: Vec<ThreadProposalBlocker>,
    pub block_note: Option<String>,
    pub autonomy_mode: AutonomyMode,
    pub loop_config: Option<OrchLoopConfig>,
    pub requested_node_id: Option<String>,
    pub repo_id: Option<String>,
    pub consume_pending_launcher_node: bool,
    #[serde(default)]
    pub started_from: Option<String>,
    pub start: bool,
    #[serde(skip, default = "default_work_type")]
    pub default_work_type: &'static str,
}

impl Default for SpawnTaskRequest {
    fn default() -> Self {
        Self {
            title: String::new(),
            goal: None,
            prompt: None,
            source_task_ids: Vec::new(),
            project_id: None,
            branch: None,
            explicit_use_worktree: None,
            worktree_hint: None,
            work_type: None,
            one_way_door: false,
            routing_slot: None,
            fallback_slot: None,
            suggested_slug: None,
            unclassified_reason: None,
            agent_id: None,
            model: None,
            work_key: None,
            blocked_by: Vec::new(),
            merge_blockers: Vec::new(),
            block_note: None,
            autonomy_mode: AutonomyMode::Off,
            loop_config: None,
            requested_node_id: None,
            repo_id: None,
            consume_pending_launcher_node: false,
            started_from: None,
            start: true,
            default_work_type: default_work_type(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpawnTaskOutcome {
    pub task: OrchTask,
    pub started: bool,
    pub queued: bool,
    pub blocked: bool,
    pub linear_blockers: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum SpawnTaskError {
    BadRequest(String),
    Conflict(String),
    Internal(String),
}

impl SpawnTaskError {
    pub fn status_code(&self) -> StatusCode {
        match self {
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::Conflict(_) => StatusCode::CONFLICT,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    pub fn into_message(self) -> String {
        match self {
            Self::BadRequest(m) | Self::Conflict(m) | Self::Internal(m) => m,
        }
    }
}

fn every_machine_refusal(
    req: &SpawnTaskRequest,
    has_project: bool,
    has_blockers: bool,
) -> Option<String> {
    let unsupported = if has_project || req.explicit_use_worktree == Some(true) {
        "in a repository. If the action needs no repository, omit project_id; otherwise ask the user to pick one machine"
    } else if has_blockers {
        "while waiting for other threads"
    } else if req.loop_config.is_some() {
        "with a repeat-until-check loop"
    } else if req.work_key.is_some() {
        "for a Linear issue"
    } else {
        return None;
    };
    Some(format!("An action can't run on every machine {unsupported}."))
}

async fn spawn_on_every_machine(
    state: &AppState,
    asked: SpawnTaskRequest,
    params: CreateOrchTaskParams,
    prompt: String,
) -> Result<SpawnTaskOutcome, SpawnTaskError> {
    // why: a connected Mac's workers belong to its hub, so only the hub knows every machine.
    if !state.server.is_hub() && state.server.hub_name().is_some() {
        return match state.server.start_on_hub(asked).await? {
            HubStart::Started(outcome) => Ok(*outcome),
            HubStart::Declined(why) | HubStart::HubAway(why) => Err(SpawnTaskError::Conflict(
                format!("The hub did not start this on every machine: {why}"),
            )),
        };
    }
    let started_from = asked.started_from.as_deref();
    let task = machine_runs::create(state, params, prompt, asked.autonomy_mode, started_from)
        .await
        .map_err(SpawnTaskError::Internal)?;
    let started = task
        .machine_run
        .as_ref()
        .is_some_and(|run| run.phase == MachineRunPhase::Started);
    Ok(SpawnTaskOutcome {
        task,
        started,
        queued: false,
        blocked: false,
        linear_blockers: Vec::new(),
    })
}

pub async fn spawn_orchestrator_task(
    state: &AppState,
    req: SpawnTaskRequest,
) -> Result<SpawnTaskOutcome, SpawnTaskError> {
    spawn(state, req, false).await
}

/// why: a member Mac can run an unpinned thread itself, so the hub turns down one that no worker
/// of its own could take, instead of holding it for good.
pub async fn spawn_for_member(
    state: &AppState,
    req: SpawnTaskRequest,
) -> Result<SpawnTaskOutcome, SpawnTaskError> {
    spawn(state, req, true).await
}

async fn spawn(
    state: &AppState,
    req: SpawnTaskRequest,
    from_member: bool,
) -> Result<SpawnTaskOutcome, SpawnTaskError> {
    let title = validate_task_title(&req.title).map_err(SpawnTaskError::BadRequest)?;
    let asked = req.clone();
    let goal = req
        .goal
        .clone()
        .or_else(|| req.prompt.clone())
        .unwrap_or_else(|| title.clone());
    let prompt = req.prompt.clone().unwrap_or_else(|| goal.clone());

    let source_task_ids = if !req.source_task_ids.is_empty() {
        handoff::resolve_source_task_ids(&state.db, &req.source_task_ids)
            .map_err(SpawnTaskError::BadRequest)?
    } else {
        Vec::new()
    };
    let prompt = if !source_task_ids.is_empty() {
        handoff::build_inherited_context_prompt(state, &source_task_ids, &prompt, false)
            .map_err(SpawnTaskError::Internal)?
    } else {
        prompt
    };

    let loop_config = match req.loop_config {
        None => None,
        Some(cfg) => cfg.normalized().map_err(SpawnTaskError::BadRequest)?,
    };

    let work_key = req
        .work_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(store::normalize_work_key)
        .transpose()
        .map_err(SpawnTaskError::BadRequest)?;
    if let Some(ref key) = work_key {
        store::check_work_key_free(&state.db, key, None).map_err(SpawnTaskError::Conflict)?;
    }

    let mut blocker_ids = if !req.blocked_by.is_empty() {
        blockers::check(state, &req.blocked_by)
            .await
            .map_err(|(status, msg)| match status {
                StatusCode::CONFLICT => SpawnTaskError::Conflict(msg),
                StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND => SpawnTaskError::BadRequest(msg),
                _ => SpawnTaskError::Internal(msg),
            })?
    } else {
        Vec::new()
    };

    let resolved_linear = if let Some(key) = work_key
        .as_deref()
        .and_then(|k| linear_blockers::linear_work_key(Some(k)))
    {
        linear_blockers::resolve_work_key_blockers(state, &key, None).await
    } else {
        linear_blockers::ResolvedLinearBlockers::default()
    };
    for tid in &resolved_linear.thread_ids {
        if !blocker_ids.contains(tid) {
            blocker_ids.push(tid.clone());
        }
    }
    let linear_note = linear_blockers::format_block_note(&resolved_linear);
    let linear_blockers_list = resolved_linear.linear_blockers;
    let mut merge_blockers = Vec::new();
    for blocker in &req.merge_blockers {
        let merged = store::get_task(&state.db, &blocker.id)
            .map_err(SpawnTaskError::Internal)?
            .is_some_and(|t| t.settled_as() == Some("merged"));
        if !merged {
            merge_blockers.push(blocker.clone());
        }
    }
    let has_blockers = !blocker_ids.is_empty()
        || !linear_blockers_list.is_empty()
        || !merge_blockers.is_empty();

    let project_id = req
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let loaded_project = if let Some(ref pid) = project_id {
        match state.db.get_project(pid) {
            Ok(Some(p)) => Some(p),
            Ok(None) => {
                if req.explicit_use_worktree == Some(true) {
                    return Err(SpawnTaskError::BadRequest(format!(
                        "Project '{pid}' not found"
                    )));
                }
                None
            }
            Err(e) => return Err(SpawnTaskError::Internal(e)),
        }
    } else {
        None
    };
    let pending_launcher_repo = req
        .consume_pending_launcher_node
        .then(|| state.workers.take_pending_launcher_repo())
        .flatten()
        .or_else(|| req.repo_id.clone());
    let repo_id = pending_launcher_repo.and_then(|rid| {
        loaded_project
            .as_ref()
            .and_then(|p| p.repo_by_id(&rid))
            .map(|r| r.repo_id.clone())
    });

    if let Some(proj) = loaded_project.as_ref() {
        let is_github_repo =
            resolve_task_repo(proj, repo_id.as_deref()).is_some_and(|r| r.github_repo.is_some());
        if !is_github_repo {
            if let Err(e) = require_task_repo_folder(proj, repo_id.as_deref()) {
                return Err(SpawnTaskError::BadRequest(e));
            }
        }
    }

    let suggested_slug = req.suggested_slug.unwrap_or_default();
    let unclassified_reason = req.unclassified_reason.unwrap_or_default();
    let is_unclassified = req
        .work_type
        .as_deref()
        .map(|raw| raw.trim().to_ascii_lowercase())
        .is_some_and(|lower| {
            lower == UNCLASSIFIED_WORK_TYPE
                || lower.starts_with(&format!("{UNCLASSIFIED_WORK_TYPE}:"))
        });
    let unclassified_proposal = if is_unclassified
        || req.fallback_slot.is_some()
        || !suggested_slug.is_empty()
        || !unclassified_reason.is_empty()
    {
        Some(UnclassifiedProposal {
            fallback_slot: req.fallback_slot.unwrap_or(RoutingSlot::Hard),
            suggested_slug,
            reason: unclassified_reason,
        })
    } else {
        None
    };
    let resolved = work_types::resolve_work_type_routing(
        &state.db,
        req.work_type.as_deref(),
        req.one_way_door,
        unclassified_proposal.as_ref(),
        req.routing_slot,
        req.agent_id.as_deref(),
        req.model.as_deref(),
        req.default_work_type,
    )
    .map_err(SpawnTaskError::BadRequest)?;

    let pending_launcher_node = req
        .consume_pending_launcher_node
        .then(|| state.workers.take_pending_launcher_node())
        .flatten()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let req_node = req
        .requested_node_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let requested_node_id = match pending_launcher_node {
        Some(pin) if !pin.eq_ignore_ascii_case("auto") => Some(pin),
        pending => req_node.or(pending),
    };
    if requested_node_id.as_deref().is_some_and(is_every_machine) {
        let spawned = if let Some(refusal) = every_machine_refusal(&asked, project_id.is_some(), has_blockers) {
            Err(SpawnTaskError::BadRequest(refusal))
        } else {
            let asked = SpawnTaskRequest {
                source_task_ids: source_task_ids.clone(),
                requested_node_id: Some(EVERY_MACHINE.to_string()),
                consume_pending_launcher_node: false,
                ..asked
            };
            let params = CreateOrchTaskParams {
                title,
                goal,
                agent_id: resolved.agent_id,
                model: resolved.model,
                model_source: Some(resolved.model_source),
                work_type: Some(resolved.work_type),
                routing_slot: Some(resolved.slot),
                base_routing_slot: Some(resolved.base_slot),
                slot_escalation_reason: resolved.escalation_reason,
                source_task_ids,
                ..Default::default()
            };
            spawn_on_every_machine(state, asked, params, prompt).await
        };
        if spawned.is_err() && req.consume_pending_launcher_node {
            // why: the dispatcher may try again, and that must not start one normal thread instead.
            state
                .workers
                .set_pending_launcher_node(Some(EVERY_MACHINE.to_string()));
        }
        return spawned;
    }
    let wants_hub = requested_node_id.as_deref().is_some_and(is_hub_node);
    let requested_node_id = if wants_hub {
        Some("local".to_string())
    } else {
        requested_node_id
    };
    let on_hub = state.server.is_hub();
    let owns_workers = state.server.owns_workers();
    let is_member = state.server.machine_role() == roger_protocol::MachineRole::Member;
    let on_away_hub = wants_hub && !on_hub;
    refuse_hub_pick(state, requested_node_id.as_deref()).map_err(SpawnTaskError::Conflict)?;
    if requested_node_id.is_some() && !on_away_hub && owns_workers {
        refuse_if_excluded(state, requested_node_id.as_deref()).map_err(SpawnTaskError::Conflict)?;
    }

    let is_local_held_or_moved = |id: &str| {
        state
            .db
            .get_worker_node(id)
            .ok()
            .flatten()
            .is_some_and(|n| !owns_workers || n.moved_to_hub.is_some())
    };
    let effective_node_target = requested_node_id
        .as_deref()
        .or_else(|| {
            loaded_project
                .as_ref()
                .and_then(|p| p.default_node_id.as_deref())
                .filter(|id| !(on_hub && names_this_machine(id)))
                .filter(|id| {
                    id.eq_ignore_ascii_case("auto")
                        || id.eq_ignore_ascii_case("local")
                        || !is_local_held_or_moved(id)
                })
        })
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let targets_remote_node = req.autonomy_mode != AutonomyMode::Turbo
        && effective_node_target.is_some_and(|raw| {
            !raw.eq_ignore_ascii_case("auto") && !raw.eq_ignore_ascii_case("local")
        });
    if targets_remote_node && !owns_workers && !is_member {
        let msg = state
            .server
            .worker_ownership_error()
            .unwrap_or_else(|| "Set this machine up as a hub first.".to_string());
        return Err(SpawnTaskError::Conflict(msg));
    }
    let effective_is_auto = req.autonomy_mode != AutonomyMode::Turbo
        && effective_node_target.is_none_or(|raw| raw.eq_ignore_ascii_case("auto"));
    let hub_keeps_off = on_hub && requested_node_id.as_deref() != Some("local");
    let defer_for_remote_placement = targets_remote_node
        || hub_keeps_off
        || (effective_is_auto
            && owns_workers
            && state
                .db
                .list_worker_nodes()
                .unwrap_or_default()
                .iter()
                .any(|n| n.enabled && n.moved_to_hub.is_none()));

    let unpinned = effective_node_target.is_none_or(|raw| raw.eq_ignore_ascii_case("auto"));
    let named_worker_on_member = is_member && targets_remote_node;
    if from_member && on_hub && unpinned {
        let could_leave = a_worker_could_take(
            state,
            project_id.is_some(),
            loaded_project.as_ref(),
            repo_id.as_deref(),
            &resolved.agent_id,
            req.autonomy_mode == AutonomyMode::Turbo,
        );
        if !could_leave {
            return Err(SpawnTaskError::Conflict(
                "No worker on this hub can take this thread.".to_string(),
            ));
        }
    }
    if unpinned || on_away_hub || named_worker_on_member {
        let away = SpawnTaskRequest {
            source_task_ids: source_task_ids.clone(),
            repo_id: repo_id.clone(),
            requested_node_id: if on_away_hub {
                Some("local".to_string())
            } else if named_worker_on_member {
                effective_node_target.map(str::to_string)
            } else {
                None
            },
            consume_pending_launcher_node: false,
            ..asked
        };
        match state.server.start_on_hub(away).await? {
            HubStart::Started(outcome) => return Ok(*outcome),
            HubStart::HubAway(why) => {
                if on_away_hub || named_worker_on_member {
                    return Err(SpawnTaskError::Conflict(format!(
                        "The hub did not start this thread: {why}"
                    )));
                }
                if is_member {
                    return Err(SpawnTaskError::Conflict(why));
                }
            }
            HubStart::Declined(why) if on_away_hub || named_worker_on_member => {
                return Err(SpawnTaskError::Conflict(format!(
                    "The hub did not start this thread: {why}"
                )));
            }
            HubStart::Declined(_) => {}
        }
    }
    if req.autonomy_mode == AutonomyMode::Turbo {
        if let Some(refusal) = super::turbo::lead_refusal(state, project_id.as_deref(), hub_keeps_off) {
            return Err(SpawnTaskError::Conflict(refusal.to_string()));
        }
    }

    let needs_local_checkout = loaded_project
        .as_ref()
        .is_some_and(|p| checkout_queue::repo_needs_local_checkout(p, repo_id.as_deref()));

    let repo_default_worktree = match loaded_project {
        Some(ref proj) => {
            let rp = resolve_task_repo_path(proj, repo_id.as_deref());
            proj.default_use_worktree
                && !rp.is_empty()
                && git_diff::is_git_repo(&PathBuf::from(rp)).await
        }
        None => false,
    };
    let use_worktree = repo_default_worktree || req.explicit_use_worktree == Some(true);
    let mut branch = req.branch;
    let mut base_branch: Option<String> = None;
    let mut worktree_path: Option<String> = None;
    let mut created_worktree: Option<(PathBuf, PathBuf, String)> = None;

    if use_worktree {
        let Some(ref proj) = loaded_project else {
            return Err(SpawnTaskError::BadRequest(
                "project_id is required when use_worktree=true".to_string(),
            ));
        };
        let resolved_repo_path = resolve_task_repo_path(proj, repo_id.as_deref());
        let repo_path = PathBuf::from(resolved_repo_path);
        if needs_local_checkout {
            let resolved_base = branch.clone().or_else(|| {
                resolve_task_repo_default_branch(proj, repo_id.as_deref()).map(str::to_string)
            });
            base_branch = resolved_base;
            branch = None;
        } else {
            if resolved_repo_path.is_empty() || !repo_path.is_dir() {
                return Err(SpawnTaskError::BadRequest(
                    "Cannot create a worktree: selected project has no valid folder path"
                        .to_string(),
                ));
            }
            let resolved_base = branch
                .clone()
                .or_else(|| {
                    resolve_task_repo_default_branch(proj, repo_id.as_deref()).map(str::to_string)
                })
                .or(git_diff::default_base_branch(&repo_path).await)
                .or(git_diff::current_git_branch(&repo_path)
                    .await
                    .filter(|b| !git_diff::is_thread_branch(b)));
            if (has_blockers && repo_default_worktree) || defer_for_remote_placement {
                base_branch = resolved_base;
                branch = None;
            } else {
                let hint = req.worktree_hint.as_deref().unwrap_or(title.as_str());
                let repo_name = resolve_task_repo_name(proj, repo_id.as_deref());
                match git_diff::create_git_worktree(
                    &repo_path,
                    &state.db.worktrees_dir,
                    repo_name,
                    resolved_base.as_deref(),
                    Some(hint),
                )
                .await
                {
                    Ok(wt) => {
                        base_branch = resolved_base;
                        created_worktree = Some((repo_path, wt.path.clone(), wt.branch.clone()));
                        branch = Some(wt.branch);
                        worktree_path = Some(wt.path.to_string_lossy().to_string());
                    }
                    Err(e) => return Err(SpawnTaskError::Internal(e)),
                }
            }
        }
    } else if let Some(ref proj) = loaded_project {
        let resolved_repo_path = resolve_task_repo_path(proj, repo_id.as_deref());
        let repo_path = PathBuf::from(resolved_repo_path);
        if !resolved_repo_path.is_empty() && repo_path.is_dir() && branch.is_none() {
            branch = git_diff::current_git_branch(&repo_path).await;
        }
    }

    let task = match store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title,
            goal,
            project_id,
            repo_id,
            branch,
            base_branch,
            worktree_path,
            agent_id: resolved.agent_id,
            model: resolved.model,
            model_source: Some(resolved.model_source),
            work_type: Some(resolved.work_type),
            routing_slot: Some(resolved.slot),
            base_routing_slot: Some(resolved.base_slot),
            slot_escalation_reason: resolved.escalation_reason,
            is_writer: false,
            work_key,
            allow_duplicate_work_key: false,
            parent_task_id: None,
            source_task_ids,
            requested_node_id,
        },
    ) {
        Ok(t) => t,
        Err(e) => {
            if let Some((repo_path, wt_path, wt_branch)) = created_worktree {
                let _ = git_diff::remove_git_worktree(
                    &repo_path,
                    &state.db.worktrees_dir,
                    &wt_path,
                    Some(&wt_branch),
                )
                .await;
            }
            return Err(SpawnTaskError::Internal(e));
        }
    };

    let task = if req.autonomy_mode.is_autonomous() || loop_config.is_some() {
        match store::update_task(
            &state.db,
            &task.id,
            UpdateOrchTaskParams {
                autonomy_mode: req.autonomy_mode.is_autonomous().then_some(req.autonomy_mode),
                loop_config: loop_config.clone().map(Some),
                loop_state: loop_config
                    .as_ref()
                    .map(|_| Some(OrchLoopState::initial_running())),
                ..Default::default()
            },
        ) {
            Ok(Some(updated)) => updated,
            Ok(None) => task,
            Err(e) => {
                if let Some((repo_path, wt_path, wt_branch)) = created_worktree {
                    let _ = git_diff::remove_git_worktree(
                        &repo_path,
                        &state.db.worktrees_dir,
                        &wt_path,
                        Some(&wt_branch),
                    )
                    .await;
                }
                return Err(SpawnTaskError::Internal(e));
            }
        }
    } else {
        task
    };

    if has_blockers {
        let note = match (req.block_note, linear_note) {
            (Some(a), Some(b)) => Some(format!("{a}\n{b}")),
            (a, b) => a.or(b),
        };
        let held = linear_blockers::apply_initial_holds(
            state,
            &task.id,
            &prompt,
            &blocker_ids,
            &linear_blockers_list,
            note.as_deref(),
        )
        .await
        .and_then(|task| {
            if merge_blockers.is_empty() {
                Ok(task)
            } else {
                blockers::hold_until_merged(state, &task.id, &merge_blockers)
            }
        });
        return match held {
            Ok(task) => {
                if let Some(proposal) = unclassified_proposal {
                    let evo_state = state.clone();
                    let evo_prompt = prompt.clone();
                    tokio::spawn(async move {
                        let _ = work_types::maybe_spawn_evolution_thread(
                            &evo_state,
                            &proposal,
                            &evo_prompt,
                        )
                        .await;
                    });
                }
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskCreated { task: task.clone() });
                let linear_keys: Vec<String> =
                    linear_blockers_list.into_iter().map(|(k, _)| k).collect();
                Ok(SpawnTaskOutcome {
                    task,
                    started: false,
                    queued: false,
                    blocked: true,
                    linear_blockers: linear_keys,
                })
            }
            Err(e) => {
                discard_unstarted_task(state, &task.id).await;
                Err(SpawnTaskError::Internal(e))
            }
        };
    }

    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskCreated { task: task.clone() });

    if req.start && !prompt.trim().is_empty() {
        let evo_prompt = prompt.clone();
        match ticket_manager::start_new_thread(state, &task.id, prompt, Vec::new()).await {
            Ok(task) => {
                if let Some(proposal) = unclassified_proposal {
                    let evo_state = state.clone();
                    tokio::spawn(async move {
                        let _ = work_types::maybe_spawn_evolution_thread(
                            &evo_state,
                            &proposal,
                            &evo_prompt,
                        )
                        .await;
                    });
                }
                let queued = task.status == OrchTaskStatus::Queued;
                Ok(SpawnTaskOutcome {
                    task,
                    started: !queued,
                    queued,
                    blocked: false,
                    linear_blockers: Vec::new(),
                })
            }
            Err(e) => {
                discard_unstarted_task(state, &task.id).await;
                Err(SpawnTaskError::Internal(e))
            }
        }
    } else {
        if let Some(proposal) = unclassified_proposal {
            let evo_state = state.clone();
            let evo_prompt = prompt.clone();
            tokio::spawn(async move {
                let _ = work_types::maybe_spawn_evolution_thread(
                    &evo_state,
                    &proposal,
                    &evo_prompt,
                )
                .await;
            });
        }
        Ok(SpawnTaskOutcome {
            task,
            started: false,
            queued: false,
            blocked: false,
            linear_blockers: Vec::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;
    use crate::runtime::agent_registry::AgentRegistry;
    use uuid::Uuid;

    fn test_state(tag: &str) -> (AppState, PathBuf) {
        let tmp = std::env::temp_dir().join(format!("roger-spawn-{tag}-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Database::open(&tmp).unwrap();
        let agents = AgentRegistry::open(&tmp).unwrap();
        let state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);
        (state, tmp)
    }

    #[tokio::test]
    async fn explicit_launcher_pin_beats_dispatcher_requested_node_id() {
        let (state, tmp) = test_state("pin-beats-req");
        state
            .workers
            .set_pending_launcher_node(Some("node_pinned".to_string()));

        let outcome = spawn_orchestrator_task(
            &state,
            SpawnTaskRequest {
                title: "Pinned remote run".to_string(),
                requested_node_id: Some("local".to_string()),
                consume_pending_launcher_node: true,
                start: false,
                ..Default::default()
            },
        )
        .await
        .unwrap();

        assert_eq!(outcome.task.requested_node_id.as_deref(), Some("node_pinned"));
        assert!(state.workers.take_pending_launcher_node().is_none());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn auto_or_unset_launcher_node_lets_dispatcher_requested_node_id_win() {
        let (state, tmp) = test_state("auto-lets-req-win");

        state
            .workers
            .set_pending_launcher_node(Some("auto".to_string()));
        let from_auto = spawn_orchestrator_task(
            &state,
            SpawnTaskRequest {
                title: "Dispatcher chosen over auto".to_string(),
                requested_node_id: Some("node_gpu".to_string()),
                consume_pending_launcher_node: true,
                start: false,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(from_auto.task.requested_node_id.as_deref(), Some("node_gpu"));

        let from_unset = spawn_orchestrator_task(
            &state,
            SpawnTaskRequest {
                title: "Dispatcher chosen when unset".to_string(),
                requested_node_id: Some("local".to_string()),
                consume_pending_launcher_node: true,
                start: false,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(from_unset.task.requested_node_id.as_deref(), Some("local"));

        state
            .workers
            .set_pending_launcher_node(Some("auto".to_string()));
        let fallback_auto = spawn_orchestrator_task(
            &state,
            SpawnTaskRequest {
                title: "Fallback to pending auto".to_string(),
                requested_node_id: None,
                consume_pending_launcher_node: true,
                start: false,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(fallback_auto.task.requested_node_id.as_deref(), Some("auto"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
