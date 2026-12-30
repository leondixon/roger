use super::super::bus::{resolve_agent_for_model_switch, resolve_model_for_slot};
use super::super::model_changes::{self, ProviderProblem};
use super::super::runner::{continue_task_turn, spawn_task_turn};
use super::super::store;
use super::super::task_lifecycle::DEFAULT_RESUME_PROMPT;
use super::super::types::{ModelChangeCause, OrchTask, OrchTaskStatus, RoutingSlot};
use super::err_resp;
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use roger_protocol::{ModelSwitchWhen, SwitchTaskModelBody};
use serde_json::json;

const CONTINUE_PROMPT: &str = "Another model has taken over this thread. Carry on with my last request.";

fn refuse(problem: ProviderProblem) -> Response {
    (
        StatusCode::CONFLICT,
        Json(json!({ "error": problem.message, "code": problem.code })),
    )
        .into_response()
}

fn target(state: &AppState, task: &OrchTask, body: &SwitchTaskModelBody) -> (String, String, ModelChangeCause) {
    let picked = body.model.as_deref().map(str::trim).filter(|m| !m.is_empty());
    match picked {
        Some(model) => (
            resolve_agent_for_model_switch(&task.agent_id, body.agent_id.as_deref(), model),
            model.to_string(),
            ModelChangeCause::User,
        ),
        None => {
            let slot = task.routing_slot.unwrap_or(RoutingSlot::Medium);
            let (agent, model) = resolve_model_for_slot(&state.db, slot);
            (agent, model, ModelChangeCause::RoutingDefault)
        }
    }
}

async fn continue_thread(state: &AppState, task: &OrchTask) -> Result<OrchTask, String> {
    let (id, state) = (task.id.clone(), state.clone());
    if store::held_prompt(&state.db, &id)?.is_some() {
        return continue_task_turn(state, id, DEFAULT_RESUME_PROMPT.to_string(), Vec::new()).await;
    }
    if task.status == OrchTaskStatus::NeedsDecision {
        return spawn_task_turn(state, id, CONTINUE_PROMPT.to_string()).await;
    }
    continue_task_turn(state, id, CONTINUE_PROMPT.to_string(), Vec::new()).await
}

async fn switch(state: &AppState, task: OrchTask, body: SwitchTaskModelBody) -> Result<Response, String> {
    let (agent, model, cause) = target(state, &task, &body);
    if let Some(problem) = model_changes::limit_problem(&state.db, &agent, &model) {
        return Ok(refuse(problem));
    }
    if let Some(problem) = model_changes::readiness_problem(state, &task, &agent, &model).await? {
        return Ok(refuse(problem));
    }
    let running = state.orchestrator.is_task_busy(&task.id).await;
    if running && body.when == ModelSwitchWhen::NextTurn {
        let change = model_changes::queue(state, &task, &agent, &model, cause)?;
        return Ok(Json(json!({ "task": task, "change": change })).into_response());
    }
    if running {
        model_changes::stop_running_turn(state, &task.id).await;
    }
    let current = store::get_task(&state.db, &task.id)?
        .ok_or_else(|| format!("Task '{}' not found", task.id))?;
    let (mut task, change) = model_changes::apply(state, &current, &agent, &model, cause).await?;
    let never_started = task.status == OrchTaskStatus::Queued
        && store::held_prompt(&state.db, &task.id)?.is_none();
    if running || (body.continue_last && !never_started) {
        task = continue_thread(state, &task).await?;
    }
    Ok(Json(json!({ "task": task, "change": change })).into_response())
}

pub(super) async fn api_switch_task_model(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SwitchTaskModelBody>,
) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(task)) => task,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let merging = task.status == OrchTaskStatus::Shipping
        || task.merge_in_progress
        || state.orchestrator.is_merge_active(&id).await;
    if merging || task.status == OrchTaskStatus::Cancelled {
        return refuse(ProviderProblem {
            code: "shipping",
            message: "The model can't be changed while a thread is shipping or after it is cancelled."
                .to_string(),
        });
    }
    if let Err(e) = super::super::home::must_run_here(&state.db, &id) {
        return err_resp(StatusCode::CONFLICT, e);
    }
    if let Some(refusal) = super::super::blockers::refusal(&task).filter(|_| body.continue_last) {
        return err_resp(StatusCode::CONFLICT, refusal);
    }
    if task.machine_run.is_some() && body.continue_last {
        return err_resp(StatusCode::CONFLICT, super::super::machine_runs::TURN_REFUSAL);
    }
    match switch(&state, task, body).await {
        Ok(response) => response,
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}
