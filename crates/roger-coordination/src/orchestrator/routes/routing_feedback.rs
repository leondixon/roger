use super::err_resp;
use super::super::bus::{
    infer_slot_for_task, resolve_agent_for_model_switch, resolve_model_for_slot,
};
use super::super::runner::continue_task_turn;
use super::super::store::{self, CreateOrchRoutingFeedbackParams, UpdateOrchTaskParams};
use super::super::model_changes;
use super::super::types::{
    cap_text, ModelChangeCause, ModelSource, OrchEvent, OrchTaskStatus, RoutingSlot,
};
use super::super::work_types;
use crate::state::AppState;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use roger_protocol::{lookup_work_type, normalize_work_type_slug};
use serde::Deserialize;
use serde_json::json;

#[derive(Debug, Deserialize)]
pub(super) struct CreateRoutingFeedbackBody {
    #[serde(default)]
    pub expected_slot: Option<RoutingSlot>,
    #[serde(default)]
    pub expected_work_type: Option<String>,
    #[serde(default)]
    pub expected_model: Option<String>,
    #[serde(default)]
    pub expected_agent_id: Option<String>,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub switch_active_thread: bool,
}


pub(super) async fn api_create_task_routing_feedback(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CreateRoutingFeedbackBody>,
) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    let normalized_expected_work_type = body
        .expected_work_type
        .as_deref()
        .map(normalize_work_type_slug)
        .filter(|s| !s.is_empty());
    let explicit_model = body
        .expected_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let explicit_agent = body
        .expected_agent_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let has_explicit_pick = explicit_model.is_some() || explicit_agent.is_some();

    let settings = state.db.get_settings().unwrap_or_default();
    let work_type_default_slot = if let Some(ref wt) = normalized_expected_work_type {
        match lookup_work_type(wt, &settings.work_type_index_overrides) {
            Some(entry) => Some(entry.slot),
            None => {
                return err_resp(
                    StatusCode::BAD_REQUEST,
                    format!("Unknown work_type '{wt}'"),
                );
            }
        }
    } else {
        None
    };

    let resolved_expected_slot = body.expected_slot.or(work_type_default_slot);

    if resolved_expected_slot.is_none()
        && normalized_expected_work_type.is_none()
        && explicit_model.is_none()
    {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "One of expected_slot, expected_work_type, or expected_model is required",
        );
    }

    let (resolved_expected_agent, resolved_expected_model) = if let Some(ref model_id) = explicit_model
    {
        let agent =
            resolve_agent_for_model_switch(&task.agent_id, explicit_agent.as_deref(), model_id);
        (agent, model_id.clone())
    } else if let Some(slot) = resolved_expected_slot {
        let (agent, model_id) = resolve_model_for_slot(&state.db, slot);
        (explicit_agent.unwrap_or(agent), model_id)
    } else {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Either expected_slot, expected_work_type, or expected_model is required",
        );
    };

    let final_expected_slot = resolved_expected_slot
        .or_else(|| infer_slot_for_task(&state.db, &resolved_expected_model, None));

    let project_name = task
        .project_id
        .as_deref()
        .and_then(|pid| state.db.get_project(pid).ok().flatten())
        .map(|p| p.name);

    let prompt_snippet = {
        let from_goal = task.goal.trim();
        if !from_goal.is_empty() {
            cap_text(from_goal, 600)
        } else {
            store::list_task_messages(&state.db, &task.id)
                .ok()
                .and_then(|msgs| {
                    msgs.into_iter()
                        .find(|m| m.role == "user" && !m.content.trim().is_empty())
                        .map(|m| cap_text(&m.content, 600))
                })
                .unwrap_or_else(|| cap_text(&task.title, 600))
        }
    };

    let actual_slot = infer_slot_for_task(&state.db, &task.model, task.routing_slot);

    let mut feedback = match store::create_routing_feedback(
        &state.db,
        CreateOrchRoutingFeedbackParams {
            task_id: Some(task.id.clone()),
            task_title: task.title.clone(),
            prompt_snippet,
            project_id: task.project_id.clone(),
            project_name,
            actual_agent_id: task.agent_id.clone(),
            actual_model: task.model.clone(),
            actual_slot,
            actual_work_type: task.work_type.clone(),
            expected_agent_id: Some(resolved_expected_agent.clone()),
            expected_model: Some(resolved_expected_model.clone()),
            expected_slot: final_expected_slot,
            expected_work_type: normalized_expected_work_type.clone(),
            reason: body.reason,
        },
    ) {
        Ok(fb) => fb,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    if let Some((decision_id, outcome)) =
        work_types::maybe_propose_index_update_from_feedback(&state, &feedback).await
    {
        feedback.index_decision_id = Some(decision_id);
        feedback.index_outcome = Some(outcome);
    }

    let mut updated_task = task.clone();
    let mut switched = false;
    let can_switch = !matches!(
        task.status,
        OrchTaskStatus::Testing
            | OrchTaskStatus::ReadyToShip
            | OrchTaskStatus::Shipping
            | OrchTaskStatus::Completed
            | OrchTaskStatus::Failed
            | OrchTaskStatus::Cancelled
    );

    if can_switch {
        let was_running =
            state.orchestrator.is_task_active(&id).await || task.status == OrchTaskStatus::Running;
        let agent_changed = resolved_expected_agent != task.agent_id;
        let model_or_agent_changed = agent_changed || resolved_expected_model != task.model;
        let slot_changed = final_expected_slot != task.routing_slot;
        let work_type_changed = normalized_expected_work_type
            .as_deref()
            .is_some_and(|wt| task.work_type.as_deref() != Some(wt));
        let any_changed = model_or_agent_changed || slot_changed || work_type_changed;

        let next_model_source = if has_explicit_pick {
            ModelSource::Explicit
        } else {
            ModelSource::Slot
        };

        let build_patch = |restart_running: bool| UpdateOrchTaskParams {
            agent_id: Some(resolved_expected_agent.clone()),
            model: Some(resolved_expected_model.clone()),
            model_source: Some(Some(next_model_source)),
            work_type: normalized_expected_work_type.clone().map(Some),
            routing_slot: Some(final_expected_slot),
            base_routing_slot: Some(final_expected_slot),
            slot_escalation_reason: Some(None),
            verification_failures_on_slot: Some(0),
            preferred_agent_id: Some(None),
            preferred_model: Some(None),
            status: if restart_running {
                Some(OrchTaskStatus::Queued)
            } else {
                None
            },
            current_activity: if restart_running { Some(None) } else { None },
            ..Default::default()
        };

        if was_running {
            if any_changed {
                let restart_running = model_or_agent_changed && body.switch_active_thread;
                if restart_running {
                    model_changes::stop_running_turn(&state, &id).await;
                }
                if let Ok(Some(next)) =
                    store::update_task(&state.db, &id, build_patch(restart_running))
                {
                    if let Err(e) =
                        model_changes::follow(&state, &task, &next, ModelChangeCause::Feedback).await
                    {
                        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
                    }
                    state
                        .orchestrator
                        .publish_event(&state, OrchEvent::TaskUpdated { task: next.clone() });
                    updated_task = next;
                    switched = true;
                }
                if restart_running && switched {
                    let restart_prompt = store::list_task_messages(&state.db, &id)
                        .ok()
                        .and_then(|msgs| {
                            msgs.into_iter()
                                .rev()
                                .find(|m| m.role == "user" && !m.content.trim().is_empty())
                                .map(|m| m.content)
                        })
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| updated_task.goal.clone());
                    if !restart_prompt.trim().is_empty() {
                        if let Ok(restarted) = continue_task_turn(
                            state.clone(),
                            id.clone(),
                            restart_prompt,
                            Vec::new(),
                        )
                        .await
                        {
                            updated_task = restarted;
                        }
                    }
                }
            }
        } else if body.switch_active_thread && any_changed {
            if let Ok(Some(next)) = store::update_task(&state.db, &id, build_patch(false)) {
                if let Err(e) =
                    model_changes::follow(&state, &task, &next, ModelChangeCause::Feedback).await
                {
                    return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
                }
                state
                    .orchestrator
                    .publish_event(&state, OrchEvent::TaskUpdated { task: next.clone() });
                updated_task = next;
                switched = true;
            }
        }
    }

    state.orchestrator.publish_event(
        &state,
        OrchEvent::RoutingCorrected {
            feedback: Box::new(feedback.clone()),
            task: Box::new(updated_task.clone()),
            switched,
        },
    );

    Json(json!({
        "feedback": feedback,
        "task": updated_task,
        "switched": switched,
    }))
    .into_response()
}


pub(super) async fn api_list_routing_feedback(State(state): State<AppState>) -> Response {
    match store::list_routing_feedback(&state.db, Some(200)) {
        Ok(items) => Json(json!({ "items": items })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}


pub(super) async fn api_delete_routing_feedback(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    match store::delete_routing_feedback(&state.db, &id) {
        Ok(true) => Json(json!({ "deleted": true, "id": id })).into_response(),
        Ok(false) => err_resp(StatusCode::NOT_FOUND, "Routing feedback not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}


pub(super) async fn api_clear_routing_feedback(State(state): State<AppState>) -> Response {
    match store::clear_routing_feedback(&state.db) {
        Ok(deleted) => Json(json!({ "cleared": true, "deleted": deleted })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

