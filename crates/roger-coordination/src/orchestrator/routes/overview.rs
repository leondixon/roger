use super::err_resp;
use super::super::bus::{
    ensure_active_orchestrator_chat, resolve_orchestrator_dispatcher_agent_and_model,
};
use super::super::plan_replies;
#[cfg(feature = "desktop")]
use super::super::plan_side_chat;
#[cfg(feature = "desktop")]
use super::super::standalone_chat;
use super::super::status_refs;
use super::super::store;
use super::super::task_lifecycle::collect_live_task_activity;
use crate::state::AppState;
use crate::events::ServerEvent;
use crate::models::UpdateChatReq;
use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
pub(super) struct StatusQuery {
    #[serde(default)]
    refs: String,
}


pub(super) async fn api_get_orchestrator_repo_activity(State(state): State<AppState>) -> Response {
    let tasks = store::list_tasks(&state.db, None, None, None).unwrap_or_default();
    let task_activity = collect_live_task_activity(&state, &tasks).await;
    Json(json!({ "task_activity": task_activity })).into_response()
}


pub(super) async fn api_get_orchestrator(State(state): State<AppState>) -> Response {
    let (chat, created) = match ensure_active_orchestrator_chat(&state).await {
        Ok(res) => res,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if created {
        state.events.publish(ServerEvent::ChatUpdated(chat.clone()));
    }
    let tasks = store::list_tasks(&state.db, None, None, None).unwrap_or_default();
    let decisions = store::list_decisions(&state.db, None).unwrap_or_default();
    let artifacts = store::list_artifacts(&state.db, None).unwrap_or_default();
    let events = store::list_events(&state.db, 200).unwrap_or_default();
    let live_task_activity = collect_live_task_activity(&state, &tasks).await;
    let pending_permissions = state.acp_manager.list_pending_permissions().await;
    let pending_approvals = state.approval_gate.list_pending().await;

    #[cfg(feature = "desktop")]
    let plan_side_chats = plan_side_chat::list_for_snapshot(&state.db);
    #[cfg(feature = "desktop")]
    let standalone_chats = standalone_chat::list_for_snapshot(&state.db);
    #[cfg(not(feature = "desktop"))]
    let (plan_side_chats, standalone_chats) = (Vec::<()>::new(), Vec::<()>::new());

    Json(json!({
        "chat": chat,
        "tasks": tasks,
        "decisions": decisions,
        "artifacts": artifacts,
        "pending_permissions": pending_permissions,
        "pending_approvals": pending_approvals,
        "events": events,
        "live_task_activity": live_task_activity,
        "plan_replies": plan_replies::list_for_snapshot(&state.db),
        "plan_side_chats": plan_side_chats,
        "standalone_chats": standalone_chats,
    }))
    .into_response()
}


pub(super) async fn api_reset_orchestrator(State(state): State<AppState>) -> Response {
    let _guard = state.orchestrator.orch_chat_lock.lock().await;
    let previous = match state.db.get_active_orchestrator_chat() {
        Ok(prev) => prev,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let previous_chat_id = previous.as_ref().map(|c| c.id.clone());

    if let Some(prev) = previous {
        if let Some(entry) = state.active_streams.lock().await.remove(&prev.id) {
            if let Some(cancel) = entry.cancel_tx {
                let _ = cancel.send(());
            }
        }
        if let Ok(Some(archived)) = state.db.update_chat(
            &prev.id,
            UpdateChatReq {
                archived: Some(true),
                ..Default::default()
            },
        ) {
            state.events.publish(ServerEvent::ChatUpdated(archived));
        }
    }

    let (agent_id, model) = resolve_orchestrator_dispatcher_agent_and_model(&state.db);
    let chat = match state.db.create_orchestrator_chat(&agent_id, &model) {
        Ok(c) => c,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    state.events.publish(ServerEvent::ChatUpdated(chat.clone()));

    Json(json!({
        "chat": chat,
        "previous_chat_id": previous_chat_id,
    }))
    .into_response()
}


pub(super) async fn api_get_status(State(state): State<AppState>, Query(q): Query<StatusQuery>) -> Response {
    let refs: Vec<String> = q.refs.split(',').map(str::to_string).collect();
    match status_refs::lookup(&state, &refs).await {
        Ok(items) => Json(json!({ "items": items })).into_response(),
        Err((status, message)) => err_resp(status, message),
    }
}


pub(super) async fn api_list_orphan_worktrees(State(state): State<AppState>) -> Response {
    match super::super::worktree_gc::find_orphan_worktrees(&state.db) {
        Ok(report) => Json(report).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}


pub(super) async fn api_prune_orphan_worktrees(State(state): State<AppState>) -> Response {
    match super::super::worktree_gc::prune_orphan_worktrees(&state.db).await {
        Ok(report) => Json(report).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

