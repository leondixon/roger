use super::err_resp;
use super::super::activity_summary;
use super::super::blockers;
use super::super::machine_runs;
use super::super::bus::has_remaining_pending_gates;
use super::super::decisions::auto_resolve_pending_decisions_for_task;
use super::super::nodes::refuse_hub_pick;
use super::super::runner::{
    continue_task_turn, drain_queued_messages, refuse_if_excluded,
    EXCLUDED_NODE_MARKER, OUTSIDE_WORKTREE_REFUSAL, PROJECT_FOLDER_MISSING,
};
use super::super::store::{self, UpdateOrchTaskParams};
use super::super::subthreads;
use super::super::task_lifecycle::{
    delete_thread, spawn_followup_task, SpawnFollowupTaskBody, DEFAULT_RESUME_PROMPT,
};
use super::super::thread_catch_up::{self, CatchUpError, ThreadCatchUpRequest};
use super::super::types::{
    AutonomyMode, OrchEvent, OrchLoopConfig, OrchTaskStatus, StartTaskTestRunReq,
    TaskRunTargetsResponse,
};
use super::super::waits::{self, WaitRule};
use crate::state::AppState;
use crate::models::Attachment;
use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Deserialize, Default)]
pub(super) struct ActivitySummaryQuery {
    #[serde(default)]
    refresh: bool,
}


#[derive(Debug, Default, Deserialize)]
pub(super) struct ResumeTaskBody {
    #[serde(default)]
    pub prompt: Option<String>,
}


#[derive(Debug, Deserialize)]
pub(super) struct SendTaskMessageBody {
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub requested_node_id: Option<String>,
}


#[derive(Debug, Deserialize)]
pub(super) struct UpdateQueuedMessageBody {
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub attachments: Option<Vec<Attachment>>,
}


#[derive(Debug, Deserialize, Default)]
pub(super) struct TicketWavesQuery {
    assignee: Option<String>,
    force: Option<bool>,
}


#[derive(Debug, Deserialize)]
pub(super) struct BlockTaskBody {
    blocker_task_ids: Vec<String>,
    #[serde(default)]
    note: Option<String>,
}


#[derive(Debug, Deserialize)]
pub(super) struct UnblockTaskBody {
    /// Leave out to stop waiting for every thread.
    #[serde(default)]
    blocker_task_ids: Option<Vec<String>>,
}


#[derive(Debug, Deserialize)]
pub(super) struct SetTaskAutonomyBody {
    autonomy_mode: String,
}


#[derive(Debug, Deserialize)]
pub(super) struct SetTaskNodeBody {
    #[serde(default)]
    requested_node_id: Option<String>,
}


#[derive(Debug, Deserialize)]
pub(super) struct SetTaskLoopBody {
    config: Option<OrchLoopConfig>,
}


#[derive(Debug, Deserialize)]
pub(super) struct StopTaskLoopBody {
    #[serde(default)]
    graceful: bool,
}


/// The UI reports every 500 as a fault to fix, so refusals the user has to act on must not be one.
fn turn_start_error_status(error: &str) -> StatusCode {
    if error.contains("already running")
        || error.starts_with(PROJECT_FOLDER_MISSING)
        || error.starts_with(OUTSIDE_WORKTREE_REFUSAL)
        || error.contains(EXCLUDED_NODE_MARKER)
    {
        StatusCode::CONFLICT
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}


fn start_now_error_status(err: &str) -> StatusCode {
    let lower = err.to_ascii_lowercase();
    if lower.contains("not found") {
        StatusCode::NOT_FOUND
    } else if lower.contains("already running") || lower.contains("blocked") {
        StatusCode::CONFLICT
    } else {
        StatusCode::BAD_REQUEST
    }
}


pub(super) async fn api_list_tasks(State(state): State<AppState>) -> Response {
    match store::list_tasks(&state.db, None, None, None) {
        Ok(tasks) => Json(json!({ "tasks": tasks })).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}


pub(super) async fn api_get_task(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let messages =
        store::list_task_messages_without_tool_payloads(&state.db, &id).unwrap_or_default();
    let decisions = store::list_decisions(&state.db, Some(&id)).unwrap_or_default();
    let artifacts = store::list_artifacts(&state.db, Some(&id)).unwrap_or_default();
    let model_changes = match super::super::model_changes::list(&state.db, &id) {
        Ok(changes) => changes,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    Json(json!({
        "task": task,
        "messages": messages,
        "decisions": decisions,
        "artifacts": artifacts,
        "model_changes": model_changes,
    }))
    .into_response()
}


pub(super) async fn api_delete_task(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let mut threads = match store::list_subthreads(&state.db, &id) {
        Ok(subs) => subs,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    // why: Otherwise the parent would start a turn once its first sub-thread is gone.
    if let Err(e) = waits::remove_waits(&state.db, &id, None, WaitRule::Finished) {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    let parent_id = task.parent_task_id.clone();
    threads.push(task);
    let mut deleted_ids = Vec::with_capacity(threads.len());
    let mut cleaned_worktree = false;
    for thread in threads {
        match delete_thread(&state, &thread).await {
            Ok(cleaned) => cleaned_worktree = cleaned,
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        }
        deleted_ids.push(thread.id);
    }
    if let Some(parent_id) = parent_id {
        if let Err(e) = subthreads::on_subthread_deleted(&state, &parent_id).await {
            return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
        }
    }
    Json(json!({
        "deleted": true,
        "id": id,
        "deleted_ids": deleted_ids,
        "cleaned_worktree": cleaned_worktree,
    }))
    .into_response()
}


pub(super) async fn api_cancel_task(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match subthreads::cancel_with_subthreads(&state, &id).await {
        Ok(Some(task)) => Json(task).into_response(),
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}


pub(super) async fn api_stop_task(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match subthreads::stop_with_subthreads(&state, &id).await {
        Ok(Some((task, _))) => Json(task).into_response(),
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}


pub(in crate::orchestrator) async fn api_resume_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let resume_body: ResumeTaskBody =
        if body.is_empty() || body.iter().all(|b| b.is_ascii_whitespace()) {
            ResumeTaskBody::default()
        } else {
            match serde_json::from_slice(&body) {
                Ok(parsed) => parsed,
                Err(e) => {
                    return err_resp(
                        StatusCode::BAD_REQUEST,
                        format!("Invalid resume request body: {e}"),
                    )
                }
            }
        };

    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    if let Some(refusal) = blockers::refusal(&task) {
        return err_resp(StatusCode::CONFLICT, refusal);
    }
    if task.machine_run.is_some() {
        return err_resp(StatusCode::CONFLICT, machine_runs::TURN_REFUSAL);
    }
    if task.status == OrchTaskStatus::Queued
        && (task.queue_reason.is_some() || task.compute_paused_at.is_some())
    {
        return match super::super::ticket_manager::force_start_queued_task(&state, &id).await {
            Ok(updated) => Json(updated).into_response(),
            Err(e) => err_resp(start_now_error_status(&e), e),
        };
    }
    if state.orchestrator.is_task_busy(&id).await {
        return err_resp(StatusCode::CONFLICT, format!("Task '{id}' is already running"));
    }
    match subthreads::resume_held(&state, &id).await {
        Ok(Some(resumed)) => return Json(resumed).into_response(),
        Ok(None) => {}
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    if task.status == OrchTaskStatus::NeedsDecision
        && store::count_pending_decisions_for_task(&state.db, &id).unwrap_or(0) > 0
    {
        return err_resp(
            StatusCode::CONFLICT,
            "Thread has a pending decision — resolve or dismiss it before resuming",
        );
    }
    if task.status == OrchTaskStatus::NeedsApproval
        && has_remaining_pending_gates(&state, &id).await
    {
        return err_resp(
            StatusCode::CONFLICT,
            "Thread has a pending approval or permission request — resolve it before resuming",
        );
    }

    let prompt = resume_body
        .prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_RESUME_PROMPT)
        .to_string();

    match super::super::ticket_manager::unplaced_on_hub(&state, &id).await {
        Ok(Some(task)) => {
            return match super::super::ticket_manager::place_follow_up(
                &state,
                &task,
                &prompt,
                Vec::new(),
            )
            .await
            {
                Ok(placed) => Json(placed).into_response(),
                Err(e) => err_resp(turn_start_error_status(&e), e),
            };
        }
        Ok(None) => {}
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }

    match super::super::ticket_manager::retry_checkout_for_resume(&state, &id, &prompt).await {
        Ok(Some(queued)) => return Json(queued).into_response(),
        Ok(None) => {}
        Err(e) => return err_resp(turn_start_error_status(&e), e),
    }

    match continue_task_turn(state, id, prompt, Vec::new()).await {
        Ok(updated) => Json(updated).into_response(),
        Err(e) => err_resp(turn_start_error_status(&e), e),
    }
}


pub(super) async fn api_get_ticket_waves(
    State(state): State<AppState>,
    Query(query): Query<TicketWavesQuery>,
) -> Response {
    let scope = match query.assignee.as_deref().map(str::trim) {
        Some(s) if s.eq_ignore_ascii_case("all") => {
            crate::integrations::external::LinearIssueScope::All
        }
        _ => crate::integrations::external::LinearIssueScope::Me,
    };
    let force = query.force.unwrap_or(false);
    Json(super::super::ticket_manager::get_ticket_waves(&state, scope, force).await).into_response()
}


pub(super) async fn api_spawn_ticket_batch(
    State(state): State<AppState>,
    Json(req): Json<super::super::ticket_manager::TicketBatchSpawnRequest>,
) -> Response {
    match super::super::ticket_manager::spawn_ticket_batch(&state, req).await {
        Ok(resp) => Json(resp).into_response(),
        Err(e) => err_resp(StatusCode::BAD_REQUEST, e),
    }
}


pub(super) async fn api_start_task_now(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match super::super::ticket_manager::force_start_queued_task(&state, &id).await {
        Ok(task) => Json(task).into_response(),
        Err(e) => err_resp(start_now_error_status(&e), e),
    }
}


pub(super) async fn api_send_task_message(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SendTaskMessageBody>,
) -> Response {
    let content = body.content.trim().to_string();
    if content.is_empty() && body.attachments.is_empty() {
        return err_resp(StatusCode::BAD_REQUEST, "content or attachments is required");
    }
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if let Some(ref refusal) = blockers::refusal(&task) {
        return err_resp(StatusCode::CONFLICT, refusal.clone());
    }
    if let Some(req_node) = body.requested_node_id.as_deref() {
        let req_node = as_this_machine(&state, req_node.to_string());
        if let Err(refusal) = refuse_hub_pick(&state, Some(&req_node)) {
            return err_resp(StatusCode::CONFLICT, refusal);
        }
        if let Err(refusal) = refuse_if_excluded(&state, Some(&req_node)) {
            return err_resp(StatusCode::CONFLICT, refusal);
        }
        let _ = store::update_task(
            &state.db,
            &id,
            UpdateOrchTaskParams {
                requested_node_id: Some(Some(req_node)),
                ..Default::default()
            },
        );
    }
    match super::super::ticket_manager::send_message(&state, &id, content, body.attachments).await {
        Ok((task, _queued)) => Json(task).into_response(),
        Err(e) => err_resp(turn_start_error_status(&e), e),
    }
}


pub(super) async fn api_update_queued_message(
    State(state): State<AppState>,
    Path((id, message_id)): Path<(String, String)>,
    Json(body): Json<UpdateQueuedMessageBody>,
) -> Response {
    match store::get_task(&state.db, &id) {
        Ok(Some(_)) => {}
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    let existing = match store::get_queued_message(&state.db, &id, &message_id) {
        Ok(Some(msg)) => msg,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Queued message not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let content = body.content.trim().to_string();
    let attachments = body.attachments.as_deref();
    if content.is_empty() && attachments.unwrap_or(&existing.attachments).is_empty() {
        return err_resp(StatusCode::BAD_REQUEST, "content or attachments is required");
    }
    match store::update_queued_message(&state.db, &id, &message_id, &content, attachments) {
        Ok(Some(_)) => {}
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Queued message not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    state
        .orchestrator
        .publish_event(&state, OrchEvent::TaskUpdated { task: task.clone() });
    Json(task).into_response()
}


pub(super) async fn api_delete_queued_message(
    State(state): State<AppState>,
    Path((id, message_id)): Path<(String, String)>,
) -> Response {
    match store::get_task(&state.db, &id) {
        Ok(Some(_)) => {}
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    match store::delete_queued_message(&state.db, &id, &message_id) {
        Ok(true) => {}
        Ok(false) => return err_resp(StatusCode::NOT_FOUND, "Queued message not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    state
        .orchestrator
        .publish_event(&state, OrchEvent::TaskUpdated { task: task.clone() });
    Json(task).into_response()
}


pub(super) async fn api_drain_queued_messages(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if let Some(refusal) = blockers::refusal(&task) {
        return err_resp(StatusCode::CONFLICT, refusal);
    }
    if state.orchestrator.is_task_busy(&id).await {
        return err_resp(StatusCode::CONFLICT, format!("Task '{id}' is already running"));
    }
    if state.orchestrator.is_merge_active(&id).await {
        return err_resp(
            StatusCode::CONFLICT,
            format!("Task '{id}' is already running a merge — try again when it finishes"),
        );
    }
    match drain_queued_messages(state, id).await {
        Ok(Some(updated)) => Json(updated).into_response(),
        Ok(None) => Json(task).into_response(),
        Err(e) => err_resp(turn_start_error_status(&e), e),
    }
}


pub(super) async fn api_block_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<BlockTaskBody>,
) -> Response {
    match blockers::block(&state, &id, &body.blocker_task_ids, body.note.as_deref()).await {
        Ok(task) => Json(task).into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}


pub(super) async fn api_unblock_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UnblockTaskBody>,
) -> Response {
    match blockers::unblock(&state, &id, body.blocker_task_ids.as_deref()) {
        Ok(task) => Json(task).into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}


pub(super) async fn api_spawn_followup_task(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SpawnFollowupTaskBody>,
) -> Response {
    if body.requested_node_id.is_some() {
        if let Err(refusal) = refuse_if_excluded(&state, body.requested_node_id.as_deref()) {
            return err_resp(StatusCode::CONFLICT, refusal);
        }
    }
    match spawn_followup_task(&state, &id, body).await {
        Ok(task) => Json(task).into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}

pub(super) async fn api_task_run_targets(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let cwd = super::super::test_runner::resolve_task_base_dir(&state, &task);
    let project_commands = task
        .project_id
        .as_deref()
        .and_then(|pid| state.db.get_project(pid).ok().flatten())
        .map(|p| p.run_commands)
        .unwrap_or_default();
    let targets = crate::workspace::run_targets::resolve_task_run_targets(
        &task.run_targets,
        &project_commands,
        cwd.as_deref(),
    );
    let active_run = state.test_runner.get_run(&id);
    Json(TaskRunTargetsResponse {
        task_id: id,
        cwd: cwd.map(|p| p.to_string_lossy().to_string()),
        targets,
        active_run,
    })
    .into_response()
}


pub(super) async fn api_task_get_test_run(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match store::get_task(&state.db, &id) {
        Ok(Some(_)) => Json(json!({ "run": state.test_runner.get_run(&id) })).into_response(),
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}


pub(super) async fn api_task_start_test_run(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let task = match store::get_task(&state.db, &id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let req: StartTaskTestRunReq =
        if body.is_empty() || body.iter().all(|b| b.is_ascii_whitespace()) {
            StartTaskTestRunReq::default()
        } else {
            match serde_json::from_slice(&body) {
                Ok(parsed) => parsed,
                Err(e) => return err_resp(StatusCode::BAD_REQUEST, format!("Invalid JSON body: {e}")),
            }
        };
    match state.test_runner.start_run(&state, &task, req).await {
        Ok(resp) => Json(resp).into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}


pub(super) async fn api_task_stop_test_run(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match store::get_task(&state.db, &id) {
        Ok(Some(_)) => {
            let stopped = state.test_runner.stop_task_run(&state, &id, None).await;
            Json(json!({ "stopped": stopped })).into_response()
        }
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}


pub(super) async fn api_task_stop_test_run_by_id(
    State(state): State<AppState>,
    Path((id, run_id)): Path<(String, String)>,
) -> Response {
    match store::get_task(&state.db, &id) {
        Ok(Some(_)) => {
            let stopped = state
                .test_runner
                .stop_task_run(&state, &id, Some(&run_id))
                .await;
            Json(json!({ "stopped": stopped })).into_response()
        }
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}


pub(super) async fn api_task_activity_summary(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(q): Query<ActivitySummaryQuery>,
) -> Response {
    match activity_summary::get_or_generate_activity_summary(&state, &id, q.refresh).await {
        Ok(Some(summary)) => Json(summary).into_response(),
        Ok(None) => err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}


pub(super) async fn api_task_catch_up(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Option<Json<ThreadCatchUpRequest>>,
) -> Response {
    let request = body.map(|Json(req)| req).unwrap_or_default();
    match thread_catch_up::load_or_generate(&state, &id, request).await {
        Ok(catch_up) => Json(catch_up).into_response(),
        Err(CatchUpError::TaskNotFound) => err_resp(StatusCode::NOT_FOUND, "Thread not found"),
        Err(CatchUpError::Storage(error)) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, error),
    }
}


pub(super) async fn api_set_task_autonomy(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SetTaskAutonomyBody>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let mode = AutonomyMode::parse_strict(&body.autonomy_mode)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let task = store::get_task(&state.db, &id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("Task '{id}' not found")))?;
    if task.status == OrchTaskStatus::Cancelled {
        return Err((
            StatusCode::CONFLICT,
            format!("Task '{id}' is cancelled and cannot change autonomy mode"),
        ));
    }
    if mode == AutonomyMode::Turbo && !task.is_turbo_lead() && task.parent_task_id.is_none() {
        if let Some(refusal) =
            super::super::turbo::switch_refusal(&state, &task)
        {
            return Err((StatusCode::CONFLICT, refusal));
        }
    }
    let updated = store::update_task(
        &state.db,
        &id,
        UpdateOrchTaskParams {
            autonomy_mode: Some(mode),
            ..Default::default()
        },
    )
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
    .ok_or_else(|| (StatusCode::NOT_FOUND, format!("Task '{id}' not found")))?;
    state.orchestrator.publish_event(
        &state,
        OrchEvent::TaskUpdated {
            task: updated.clone(),
        },
    );
    let (final_task, resolved_ids) = if mode.is_autonomous() {
        auto_resolve_pending_decisions_for_task(&state, &updated).await?
    } else {
        (updated, Vec::new())
    };
    Ok(Json(json!({
        "task": final_task,
        "auto_resolved_decision_ids": resolved_ids
    })))
}


fn as_this_machine(state: &AppState, node_id: String) -> String {
    if state.server.is_hub() && super::super::spawn::is_hub_node(&node_id) {
        "local".to_string()
    } else {
        node_id
    }
}


fn normalize_requested_node_id(raw: Option<&str>) -> Option<String> {
    let trimmed = raw.map(str::trim).filter(|s| !s.is_empty())?;
    if trimmed.eq_ignore_ascii_case("auto") {
        None
    } else if trimmed.eq_ignore_ascii_case("local") {
        Some("local".to_string())
    } else {
        Some(trimmed.to_string())
    }
}


pub(super) async fn api_set_task_node(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SetTaskNodeBody>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let task = store::get_task(&state.db, &id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("Task '{id}' not found")))?;
    if task.status == OrchTaskStatus::Cancelled {
        return Err((
            StatusCode::CONFLICT,
            format!("Task '{id}' is cancelled and cannot change execution machine"),
        ));
    }
    if machine_runs::is_fixed_to_machine(&state.db, &id)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
    {
        return Err((StatusCode::CONFLICT, machine_runs::MOVE_REFUSAL.to_string()));
    }
    let normalized = normalize_requested_node_id(body.requested_node_id.as_deref())
        .map(|node_id| as_this_machine(&state, node_id));
    refuse_hub_pick(&state, normalized.as_deref())
        .map_err(|refusal| (StatusCode::CONFLICT, refusal))?;
    if normalized.is_some() {
        refuse_if_excluded(&state, normalized.as_deref())
            .map_err(|refusal| (StatusCode::CONFLICT, refusal))?;
    }
    let clear_assigned_node = if task.status == OrchTaskStatus::Running {
        None
    } else {
        Some(None)
    };
    let updated = store::update_task(
        &state.db,
        &id,
        UpdateOrchTaskParams {
            node_id: clear_assigned_node,
            requested_node_id: Some(normalized),
            ..Default::default()
        },
    )
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
    .ok_or_else(|| (StatusCode::NOT_FOUND, format!("Task '{id}' not found")))?;
    state.orchestrator.publish_event(
        &state,
        OrchEvent::TaskUpdated {
            task: updated.clone(),
        },
    );
    Ok(Json(json!({ "task": updated })))
}


pub(super) async fn api_set_task_loop(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SetTaskLoopBody>,
) -> Response {
    match super::super::loop_runner::configure_loop(&state, &id, body.config).await {
        Ok(task) => Json(json!({ "task": task })).into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}


pub(super) async fn api_stop_task_loop(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<StopTaskLoopBody>,
) -> Response {
    match super::super::loop_runner::stop_loop(&state, &id, body.graceful).await {
        Ok(task) => Json(json!({ "task": task })).into_response(),
        Err((status, msg)) => err_resp(status, msg),
    }
}

