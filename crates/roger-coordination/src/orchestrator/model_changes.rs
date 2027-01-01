use super::bus::SUPERSEDE_RELEASE_TIMEOUT;
use super::store::{self, UpdateOrchTaskParams};
use super::types::{
    compact_single_line, ModelChange, ModelChangeCause, ModelSource, OrchEvent, OrchTask,
    OrchTaskMessage, OrchTaskStatus,
};
use crate::db::Database;
use crate::models::{AgentConfig, Attachment, ChatMessage, ToolCallRecord};
use crate::llm::build_chat_history_turns;
use crate::runtime::build_team::BuildTeam;
use crate::runtime::engine_errors::{engine_error, is_auth_required, EngineProblem};
use crate::runtime::provider_limits::{self, LimitProvider};
use crate::state::AppState;
use roger_protocol::{AgentProblemKind, format_tool_activity_parts, is_model_pinned, pending_model_change};
use uuid::Uuid;

const EVENT_TYPE: &str = "model_changed";
const MAX_CHANGES: usize = 500;
const WORK_LOG_CHARS: usize = 4_000;
const WORK_LOG_LINE_CHARS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderProblem {
    pub code: &'static str,
    pub message: String,
}

pub fn list(db: &Database, task_id: &str) -> Result<Vec<ModelChange>, String> {
    let mut changes = store::list_task_events(db, task_id, &[EVENT_TYPE], MAX_CHANGES)?
        .into_iter()
        .map(|event| {
            serde_json::from_value(event.payload["change"].clone())
                .map_err(|e| format!("unreadable model change {}: {e}", event.id))
        })
        .collect::<Result<Vec<ModelChange>, String>>()?;
    changes.reverse();
    Ok(changes)
}

pub fn is_pinned(db: &Database, task_id: &str) -> Result<bool, String> {
    let changes = list(db, task_id)?;
    Ok(is_model_pinned(&changes)
        || pending_model_change(&changes).is_some_and(|c| c.cause == ModelChangeCause::User))
}

fn is_user_pick_cause(cause: ModelChangeCause) -> bool {
    matches!(
        cause,
        ModelChangeCause::User | ModelChangeCause::PlanApproval | ModelChangeCause::Feedback
    )
}

pub fn has_user_pick(db: &Database, task_id: &str) -> Result<bool, String> {
    let changes = list(db, task_id)?;
    let latest_applied = changes
        .iter()
        .rev()
        .find(|c| {
            c.applied
                && !matches!(
                    c.cause,
                    ModelChangeCause::ProviderLimit | ModelChangeCause::LimitCleared
                )
        })
        .is_some_and(|c| is_user_pick_cause(c.cause));
    let pending = pending_model_change(&changes).is_some_and(|c| is_user_pick_cause(c.cause));
    Ok(latest_applied || pending)
}

pub fn model_source_for_cause(cause: ModelChangeCause) -> Option<Option<ModelSource>> {
    match cause {
        ModelChangeCause::User
        | ModelChangeCause::PlanApproval
        | ModelChangeCause::Feedback => Some(Some(ModelSource::Explicit)),
        ModelChangeCause::RoutingDefault => Some(Some(ModelSource::Slot)),
        ModelChangeCause::Escalation
        | ModelChangeCause::ProviderLimit
        | ModelChangeCause::LimitCleared
        | ModelChangeCause::Unknown => None,
    }
}

fn record(
    state: &AppState,
    before: &OrchTask,
    to: (&str, &str),
    cause: ModelChangeCause,
    applied: bool,
) -> Result<ModelChange, String> {
    let change = ModelChange {
        id: format!("omch_{}", Uuid::new_v4()),
        from_agent_id: before.agent_id.clone(),
        from_model: before.model.clone(),
        to_agent_id: to.0.to_string(),
        to_model: to.1.to_string(),
        cause,
        applied,
        created_at: store::now_rfc3339(),
    };
    state.orchestrator.publish_recorded_event(
        state,
        OrchEvent::ModelChanged {
            task_id: before.id.clone(),
            change: change.clone(),
        },
    )?;
    Ok(change)
}

/// why: the event log is the only record of who wrote each reply, so every path that moves a thread to another model ends here.
pub async fn follow(
    state: &AppState,
    before: &OrchTask,
    after: &OrchTask,
    cause: ModelChangeCause,
) -> Result<Option<ModelChange>, String> {
    if before.agent_id == after.agent_id && before.model == after.model {
        return Ok(None);
    }
    if before.agent_id != after.agent_id {
        state.acp_manager.detach_idle_chat(&after.id).await;
    }
    record(state, before, (&after.agent_id, &after.model), cause, true).map(Some)
}

pub fn queue(
    state: &AppState,
    task: &OrchTask,
    agent_id: &str,
    model: &str,
    cause: ModelChangeCause,
) -> Result<ModelChange, String> {
    record(state, task, (agent_id, model), cause, false)
}

pub async fn apply(
    state: &AppState,
    task: &OrchTask,
    agent_id: &str,
    model: &str,
    cause: ModelChangeCause,
) -> Result<(OrchTask, ModelChange), String> {
    apply_with(state, task, agent_id, model, cause, UpdateOrchTaskParams::default()).await
}

pub async fn apply_with(
    state: &AppState,
    task: &OrchTask,
    agent_id: &str,
    model: &str,
    cause: ModelChangeCause,
    patch: UpdateOrchTaskParams,
) -> Result<(OrchTask, ModelChange), String> {
    let model_source = patch
        .model_source
        .or_else(|| model_source_for_cause(cause));
    let updated = store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            agent_id: Some(agent_id.to_string()),
            model: Some(model.to_string()),
            model_source,
            preferred_agent_id: Some(None),
            preferred_model: Some(None),
            verification_failures_on_slot: Some(0),
            ..patch
        },
    )?
    .ok_or_else(|| format!("Task '{}' not found", task.id))?;
    let change = match follow(state, task, &updated, cause).await? {
        Some(change) => change,
        None => record(state, task, (agent_id, model), cause, true)?,
    };
    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskUpdated {
            task: updated.clone(),
        },
    );
    Ok((updated, change))
}

pub async fn apply_pending(state: &AppState, task: OrchTask) -> Result<OrchTask, String> {
    let changes = list(&state.db, &task.id)?;
    let Some(next) = pending_model_change(&changes) else {
        return Ok(task);
    };
    apply(state, &task, &next.to_agent_id, &next.to_model, next.cause)
        .await
        .map(|(task, _)| task)
}

pub async fn stop_running_turn(state: &AppState, task_id: &str) {
    state
        .orchestrator
        .supersede_turn(task_id, SUPERSEDE_RELEASE_TIMEOUT)
        .await;
}

fn agents_needed(agent_id: &str, model: &str) -> Vec<String> {
    let writer = BuildTeam::parse(model).map(|team| team.writer_agent().to_string());
    std::iter::once(agent_id.to_string()).chain(writer).collect()
}

fn worker_problem(
    state: &AppState,
    task: &OrchTask,
    agent: &AgentConfig,
) -> Result<Option<String>, String> {
    let Some(node_id) = task.node_id.as_deref().filter(|id| *id != "local") else {
        return Ok(None);
    };
    let Some(node) = state.db.get_worker_node(node_id)? else {
        return Ok(None);
    };
    let agents = &node.capabilities.agents;
    if agents.is_empty() {
        return Ok(None);
    }
    let known = agents.iter().find(|a| a.id == agent.id);
    if known.is_some_and(|a| a.available) {
        return Ok(None);
    }
    let reason = known
        .and_then(|a| a.problem.as_ref())
        .map_or(AgentProblemKind::NotInstalled, |problem| problem.kind)
        .reason();
    Ok(Some(format!("{} {reason} on {}.", agent.name, node.name)))
}

pub async fn readiness_problem(
    state: &AppState,
    task: &OrchTask,
    agent_id: &str,
    model: &str,
) -> Result<Option<ProviderProblem>, String> {
    let not_ready = |message: String| ProviderProblem {
        code: "not_ready",
        message,
    };
    let runs_remotely = task.node_id.as_deref().is_some_and(|id| id != "local");
    for agent in agents_needed(agent_id, model) {
        let Some(config) = state.agents.get(&agent) else {
            return Ok(Some(not_ready(format!("{agent} isn't set up."))));
        };
        if !config.enabled {
            return Ok(Some(not_ready(format!("{} is turned off.", config.name))));
        }
        if let Some(message) = worker_problem(state, task, &config)? {
            return Ok(Some(ProviderProblem {
                code: "not_on_worker",
                message,
            }));
        }
        if runs_remotely {
            continue;
        }
        let settings = state.db.get_settings()?;
        let installed = state
            .agents
            .list_with_status(&settings)
            .iter()
            .any(|a| a.config.id == agent && a.available);
        if !installed {
            return Ok(Some(not_ready(engine_error(&config, EngineProblem::NotInstalled))));
        }
        if !super::fallback::engine_is_ready(state, &agent).await {
            return Ok(Some(not_ready(engine_error(&config, EngineProblem::SignedOut))));
        }
    }
    Ok(None)
}

pub async fn shipping_problem(state: &AppState, task: &OrchTask) -> Option<ProviderProblem> {
    let merging = task.status == OrchTaskStatus::Shipping
        || task.merge_in_progress
        || state.orchestrator.is_merge_active(&task.id).await;
    (merging || task.status == OrchTaskStatus::Cancelled).then(|| ProviderProblem {
        code: "shipping",
        message: "The model can't be changed while a thread is shipping or after it is cancelled."
            .to_string(),
    })
}

pub async fn provider_problem(
    state: &AppState,
    task: &OrchTask,
    agent_id: &str,
    model: &str,
) -> Result<Option<ProviderProblem>, String> {
    if let Some(problem) = limit_problem(&state.db, agent_id, model) {
        return Ok(Some(problem));
    }
    readiness_problem(state, task, agent_id, model).await
}

pub async fn pinned_problem(
    state: &AppState,
    task: &OrchTask,
) -> Result<Option<ProviderProblem>, String> {
    if !is_pinned(&state.db, &task.id)? {
        return Ok(None);
    }
    let picked = (
        task.preferred_agent_id.as_deref().unwrap_or(&task.agent_id),
        task.preferred_model.as_deref().unwrap_or(&task.model),
    );
    readiness_problem(state, task, picked.0, picked.1).await
}

pub async fn waits_for_provider(state: &AppState, task: &OrchTask) -> bool {
    match pinned_problem(state, task).await {
        Ok(problem) => problem.is_some(),
        Err(e) => {
            eprintln!("[orchestrator] cannot check the model of {}: {e}", task.id);
            false
        }
    }
}

pub fn hold(
    state: &AppState,
    task_id: &str,
    prompt: &str,
    attachments: Vec<Attachment>,
    reason: &str,
) -> Result<OrchTask, String> {
    store::hold_prompt(&state.db, task_id, prompt)?;
    store::set_queue_reason(&state.db, task_id, Some(reason))?;
    if !attachments.is_empty() {
        let held = store::queued_start(&state.db, task_id)?.and_then(|start| start.held);
        let start = store::QueuedStart {
            attachments,
            restart_resume: false,
            held,
        };
        store::set_queued_start(&state.db, task_id, &start)?;
    }
    let held = store::update_task(
        &state.db,
        task_id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Queued),
            current_activity: Some(None),
            error: Some(None),
            ..Default::default()
        },
    )?
    .ok_or_else(|| format!("Task '{task_id}' not found"))?;
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: held.clone() });
    Ok(held)
}

pub fn is_signed_out_error(state: &AppState, agent_id: &str, error: &str) -> bool {
    is_auth_required(error)
        || state
            .agents
            .get(agent_id)
            .is_some_and(|agent| error == engine_error(&agent, EngineProblem::SignedOut))
}

pub fn limit_problem(db: &Database, agent_id: &str, model: &str) -> Option<ProviderProblem> {
    agents_needed(agent_id, model)
        .iter()
        .filter_map(|agent| LimitProvider::from_agent(agent))
        .map(|provider| provider_limits::limit_state(db, provider))
        .find(|limit| limit.exhausted)
        .map(|limit| ProviderProblem {
            code: "at_limit",
            message: limit
                .reason
                .unwrap_or_else(|| "This provider is at its limit.".to_string()),
        })
}

pub fn author_at<'a>(
    changes: &'a [ModelChange],
    task: &'a OrchTask,
    created_at: &str,
) -> (&'a str, &'a str) {
    let mut applied = changes.iter().filter(|c| c.applied);
    let first = applied.clone().next();
    match applied.rfind(|c| c.created_at.as_str() <= created_at) {
        Some(change) => (&change.to_agent_id, &change.to_model),
        None => first.map_or((&task.agent_id, &task.model), |c| {
            (&c.from_agent_id, &c.from_model)
        }),
    }
}

fn work_log_line(call: &ToolCallRecord) -> String {
    let activity = format_tool_activity_parts(&call.kind, &call.title, call.input.as_ref());
    let command = call
        .input
        .as_ref()
        .and_then(|input| input.get("command").or_else(|| input.get("cmd")))
        .and_then(|command| command.as_str());
    let what = match command {
        Some(command) => format!("ran `{}`", compact_single_line(command, WORK_LOG_LINE_CHARS)),
        None => compact_single_line(&activity, WORK_LOG_LINE_CHARS),
    };
    match call.status.trim().to_ascii_lowercase().as_str() {
        "completed" | "done" | "" => format!("- {what}"),
        status => format!("- {what} ({status})"),
    }
}

fn work_log(messages: &[&OrchTaskMessage]) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut used = 0;
    let calls = messages.iter().rev().flat_map(|m| m.tool_calls.iter().rev());
    for call in calls.filter(|call| {
        matches!(
            call.kind.trim().to_ascii_lowercase().as_str(),
            "edit" | "write" | "delete" | "move" | "execute"
        )
    }) {
        let line = work_log_line(call);
        if lines.contains(&line) {
            continue;
        }
        used += line.chars().count() + 1;
        if used > WORK_LOG_CHARS {
            lines.push("- (earlier work left out)".to_string());
            break;
        }
        lines.push(line);
    }
    lines.reverse();
    lines.join("\n")
}

/// why: a worker is sent only the newest prompt, so there the conversation has to travel in this block too.
pub fn handover_block(
    state: &AppState,
    task: &OrchTask,
    messages: &[OrchTaskMessage],
) -> Result<Option<String>, String> {
    let changes = list(&state.db, &task.id)?;
    if !changes.iter().any(|c| c.applied) {
        return Ok(None);
    }
    let earlier = messages.split_last().map_or(&[][..], |(_, rest)| rest);
    let author = |m: &OrchTaskMessage| author_at(&changes, task, &m.created_at);
    let runs_remotely = task.node_id.as_deref().is_some_and(|id| id != "local");
    let start = if state.db.has_acp_session(&task.id, &task.agent_id)? {
        earlier
            .iter()
            .rposition(|m| m.role == "assistant" && author(m).0 == task.agent_id)
            .map_or(0, |at| at + 1)
    } else {
        0
    };
    let missed = &earlier[start..];
    let replies: Vec<&OrchTaskMessage> = missed
        .iter()
        .filter(|m| m.role == "assistant" && author(m).0 != task.agent_id)
        .collect();
    let Some(last) = replies.last() else {
        return Ok(None);
    };
    let mut parts = vec![format!(
        "## Handover\nYou are taking over this thread from `{}`. Earlier replies you did not write came from it or another model. The working folder already has their changes.",
        author(last).1
    )];
    if runs_remotely {
        let history = to_chat_history(task, &changes, missed.to_vec());
        let conversation = build_chat_history_turns(&history, &state.db.attachments_dir)
            .into_iter()
            .map(|turn| {
                if turn.is_self_assistant {
                    turn.formatted
                } else {
                    format!("User: {}", turn.formatted)
                }
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        parts.push(format!("Conversation so far:\n\n{conversation}"));
    }
    let log = work_log(&replies);
    if !log.is_empty() {
        parts.push(format!("Work so far:\n{log}"));
    }
    Ok(Some(parts.join("\n\n")))
}

pub fn to_chat_history(
    task: &OrchTask,
    changes: &[ModelChange],
    messages: Vec<OrchTaskMessage>,
) -> Vec<ChatMessage> {
    messages
        .into_iter()
        .map(|m| ChatMessage {
            model: (m.role == "assistant")
                .then(|| author_at(changes, task, &m.created_at).1.to_string()),
            id: m.id,
            chat_id: m.task_id,
            role: m.role,
            content: m.content,
            attachments: m.attachments,
            thoughts: m.thoughts,
            tool_calls: m.tool_calls,
            plan: Vec::new(),
            context_items: Vec::new(),
            hidden: false,
            created_at: m.created_at,
        })
        .collect()
}
