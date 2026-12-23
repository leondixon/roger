use super::{
    err_resp, resolve_chat_workspace, ActiveStreamEntry, AppState, AuthContext,
    MAX_ATTACHMENT_BYTES,
};
use crate::coordination::orchestrator::bus::resolve_orchestrator_dispatcher_agent_and_model;
use crate::coordination::orchestrator::fallback::{self, Retarget, TurnOutcome};
use crate::runtime::provider_limits::{self, LimitProvider};
use crate::http::ws::ServerEvent;
use crate::models::*;
use crate::runtime::acp_manager::{AcpStreamEvent, AcpTurnRequest};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Extension, Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use chrono::Utc;
use futures_util::stream::Stream;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::convert::Infallible;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};
use tokio_stream::wrappers::ReceiverStream;
use uuid::Uuid;

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/dev/prepare-reload", post(prepare_dev_reload))
        .route("/api/streams", get(list_active_streams))
        // Permissions
        .route("/api/permissions", get(list_permissions))
        .route("/api/permissions/{id}/respond", post(respond_permission))
        // Messages
        .route(
            "/api/chats/{id}/messages",
            get(list_messages).post(send_chat_message),
        )
        .route("/api/chats/{id}/messages/stream", post(stream_chat_message))
        .route("/api/chats/{id}/stop", post(stop_chat_stream))
        // Attachments
        .route(
            "/api/attachments",
            post(upload_attachment).layer(DefaultBodyLimit::max(36 * 1024 * 1024)),
        )
        .route(
            "/api/attachments/raw",
            post(upload_attachment_raw)
                .layer(DefaultBodyLimit::max(MAX_ATTACHMENT_BYTES + 64 * 1024)),
        )
        .route(
            "/api/attachments/{filename}",
            get(serve_attachment).delete(delete_attachment),
        )
}

fn derive_chat_title(content: &str, attachments: &[Attachment]) -> String {
    let first_line = content
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let raw = if !first_line.is_empty() {
        first_line.to_string()
    } else if let Some(first_att) = attachments.first() {
        first_att.original_name.clone()
    } else {
        return "New Chat".to_string();
    };
    let chars: Vec<char> = raw.chars().collect();
    if chars.len() <= 56 {
        raw
    } else {
        let mut s: String = chars[..55].iter().collect();
        s.push('…');
        s
    }
}


// ============================================================================
// Permissions & Approvals
// ============================================================================

async fn list_permissions(State(state): State<AppState>) -> Response {
    let pending = state.acp_manager.list_pending_permissions().await;
    Json(pending).into_response()
}

async fn respond_permission(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<PermissionDecisionReq>,
) -> Response {
    match state.acp_manager.resolve_permission(&id, req).await {
        Ok(perm) => Json(json!({ "ok": true, "permission": perm })).into_response(),
        Err(e) => err_resp(StatusCode::NOT_FOUND, e),
    }
}


// ============================================================================
// Chats, Diff & Handoff
// ============================================================================

// ============================================================================
// Messages & Streaming
// ============================================================================

async fn list_messages(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state.db.get_chat(&id) {
        Ok(Some(_)) => {}
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Chat not found".into()),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    match state.db.list_messages(&id) {
        Ok(msgs) => Json(msgs).into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn list_active_streams(State(state): State<AppState>) -> Response {
    let map = state.active_streams.lock().await;
    let snapshots: Vec<ActiveStreamSnapshot> = map
        .values()
        .map(|entry| entry.snapshot.clone())
        .collect();
    Json(snapshots).into_response()
}

fn require_user(auth_ext: Option<&Extension<AuthContext>>) -> Result<(), Response> {
    if matches!(auth_ext, Some(Extension(AuthContext::AgentSession(_)))) {
        return Err(err_resp(
            StatusCode::FORBIDDEN,
            "Agent sessions may not send messages to Roger or stop its reply".into(),
        ));
    }
    Ok(())
}

async fn stop_chat_stream(
    State(state): State<AppState>,
    auth_ext: Option<Extension<AuthContext>>,
    Path(id): Path<String>,
) -> Response {
    if let Err(resp) = require_user(auth_ext.as_ref()) {
        return resp;
    }
    let stopped = if let Some(entry) = state.active_streams.lock().await.remove(&id) {
        if let Some(cancel) = entry.cancel_tx {
            let _ = cancel.send(());
        }
        true
    } else {
        false
    };
    Json(json!({ "stopped": stopped })).into_response()
}

const DEV_RELOAD_HANDOFF_FILE: &str = "dev-reload-resume.json";
const DEV_RELOAD_RESUME_PROMPT: &str = "The local backend just reloaded to apply a dev update while your previous turn was running. Please continue from where you left off.";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct DevReloadHandoff {
    chat_ids: Vec<String>,
    #[serde(default)]
    orchestrator_task_ids: Vec<String>,
    /// Threads stopped by quitting or a plain shutdown rather than a dev reload.
    #[serde(default)]
    shutdown_task_ids: Vec<String>,
    created_at_unix: i64,
}

fn dev_reload_handoff_path(data_dir: &std::path::Path) -> PathBuf {
    data_dir.join(DEV_RELOAD_HANDOFF_FILE)
}

async fn prepare_dev_reload(
    State(state): State<AppState>,
    auth_ext: Option<Extension<AuthContext>>,
) -> Response {
    if matches!(auth_ext, Some(Extension(AuthContext::AgentSession(_)))) {
        return err_resp(
            StatusCode::FORBIDDEN,
            "Agent sessions cannot trigger dev backend reload".into(),
        );
    }

    // 1. Collect & gracefully cancel all actively streaming chats so their partial
    //    messages and persisted session_ids are flushed cleanly before restart.
    let chat_ids: Vec<String> = {
        let mut map = state.active_streams.lock().await;
        let mut ids = Vec::with_capacity(map.len());
        for (chat_id, entry) in map.iter_mut() {
            ids.push(chat_id.clone());
            if let Some(cancel) = entry.cancel_tx.take() {
                let _ = cancel.send(());
            }
        }
        ids
    };

    if !chat_ids.is_empty() {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if state.active_streams.lock().await.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    // 1b. Gracefully cancel active orchestrator worker turns so partial output flushes cleanly
    //     before restart and hand them off to auto-resume on boot.
    let orchestrator_task_ids = state.orchestrator.pause_active_tasks_for_reload().await;
    if !orchestrator_task_ids.is_empty() {
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if !state.orchestrator.has_active_tasks().await {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    // 1c. Wait briefly for any in-flight orchestrator git merges / worktree cleanups so
    //     restarting the backend binary does not kill `git merge` or `git worktree remove` mid-flight.
    if state.orchestrator.has_active_merges().await {
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if !state.orchestrator.has_active_merges().await {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    // 2. Persist the handoff file so the restarted backend resumes interrupted work.
    let handoff_path = dev_reload_handoff_path(&state.data_dir);
    if chat_ids.is_empty() && orchestrator_task_ids.is_empty() {
        let _ = std::fs::remove_file(&handoff_path);
    } else {
        let handoff = DevReloadHandoff {
            chat_ids: chat_ids.clone(),
            orchestrator_task_ids: orchestrator_task_ids.clone(),
            shutdown_task_ids: Vec::new(),
            created_at_unix: Utc::now().timestamp(),
        };
        if let Ok(json_bytes) = serde_json::to_vec_pretty(&handoff) {
            if let Err(e) = std::fs::write(&handoff_path, json_bytes) {
                eprintln!("[dev-reload] failed to write handoff file: {e}");
                return err_resp(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    format!("Failed to write reload handoff file: {e}"),
                );
            }
        }
    }

    Json(json!({
        "paused_chats": chat_ids,
        "paused_orchestrator_tasks": orchestrator_task_ids,
    }))
    .into_response()
}

fn read_handoff(path: &std::path::Path) -> Option<DevReloadHandoff> {
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw)
        .inspect_err(|e| eprintln!("[dev-reload] ignoring unreadable handoff file: {e}"))
        .ok()
}

/// Stops working threads cleanly on quit or Ctrl+C and records them for the next start.
pub async fn hand_off_threads_for_shutdown(state: &AppState) {
    let ids = state.orchestrator.pause_active_tasks_for_reload().await;
    // A dev reload has already written its own handoff by the time it signals us.
    if ids.is_empty() {
        return;
    }
    let path = dev_reload_handoff_path(&state.data_dir);
    let mut handoff = read_handoff(&path).unwrap_or_else(|| DevReloadHandoff {
        created_at_unix: Utc::now().timestamp(),
        ..Default::default()
    });
    let new_ids: Vec<String> = ids
        .into_iter()
        .filter(|id| !handoff.orchestrator_task_ids.contains(id))
        .collect();
    handoff.shutdown_task_ids.extend(new_ids);
    // Written before the wait: Electron kills us 2 seconds after asking us to stop.
    let written = serde_json::to_vec_pretty(&handoff)
        .map_err(|e| e.to_string())
        .and_then(|bytes| std::fs::write(&path, bytes).map_err(|e| e.to_string()));
    if let Err(e) = written {
        eprintln!("[shutdown] failed to write handoff file: {e}");
    }
    let deadline = Instant::now() + Duration::from_secs(1);
    while Instant::now() < deadline && state.orchestrator.has_active_tasks().await {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

pub async fn resume_after_restart(state: AppState) {
    let handoff_path = dev_reload_handoff_path(&state.data_dir);
    let mut handoff = read_handoff(&handoff_path).unwrap_or_default();
    // Remove immediately so a startup crash can never cause a resume loop.
    let _ = std::fs::remove_file(&handoff_path);
    if Utc::now().timestamp() - handoff.created_at_unix > 300 {
        handoff.chat_ids.clear();
    }

    let threads = crate::coordination::orchestrator::restart_resume::claim_interrupted_threads(
        &state,
        &handoff.orchestrator_task_ids,
        &handoff.shutdown_task_ids,
    )
    .await;
    let reconciled =
        crate::coordination::orchestrator::reconcile_interrupted_tasks(&state, &threads.id_set())
            .await;
    if reconciled > 0 {
        eprintln!("[orchestrator] reconciled {reconciled} orphaned/interrupted task(s) on startup");
    }
    crate::coordination::orchestrator::blockers::sweep(&state, true).await;

    if handoff.chat_ids.is_empty() && threads.ids.is_empty() {
        return;
    }

    // Give the UI WebSocket a short window to reconnect so resumed streams appear live.
    tokio::time::sleep(Duration::from_millis(450)).await;

    for chat_id in handoff.chat_ids {
        let chat = match state.db.get_chat(&chat_id) {
            Ok(Some(c)) => c,
            _ => continue,
        };
        let (stream_id, cancel_rx, initial_snapshot) =
            match try_register_active_stream(&state, &chat).await {
                Ok(v) => v,
                Err(_) => continue,
            };
        let req = SendChatMessageReq {
            content: DEV_RELOAD_RESUME_PROMPT.to_string(),
            model: None,
            agent_id: None,
            attachments: Vec::new(),
            context_items: Vec::new(),
        };
        let prepared = match prepare_chat_send(&state, chat, req, false) {
            Ok(p) => p,
            Err(_) => {
                let mut map = state.active_streams.lock().await;
                if map.get(&chat_id).is_some_and(|e| e.stream_id == stream_id) {
                    map.remove(&chat_id);
                }
                continue;
            }
        };
        spawn_chat_stream_task(
            state.clone(),
            prepared.chat,
            Some(prepared.user_message),
            prepared.updated_chat,
            prepared.effective_model,
            prepared.effective_agent_id,
            prepared.auto_routed,
            prepared.context_items,
            stream_id,
            cancel_rx,
            initial_snapshot,
            None,
        );
    }

    threads.start(&state).await;
}

fn upsert_tool_call(list: &mut Vec<ToolCallRecord>, incoming: ToolCallRecord) {
    if let Some(existing) = list.iter_mut().find(|tc| tc.id == incoming.id) {
        if !incoming.title.is_empty() && incoming.title != "Tool call" {
            existing.title = incoming.title;
        }
        if !incoming.kind.is_empty() {
            existing.kind = incoming.kind;
        }
        if !incoming.status.is_empty() {
            existing.status = incoming.status;
        }
        if incoming.input.is_some() {
            existing.input = incoming.input;
        }
        if incoming.output.is_some() {
            existing.output = incoming.output;
        }
        if incoming.diff.is_some() {
            existing.diff = incoming.diff;
        }
    } else {
        list.push(incoming);
    }
}

async fn emit_sse(
    sse_tx: &Option<mpsc::Sender<Result<Event, Infallible>>>,
    event_name: &str,
    data: String,
) {
    if let Some(tx) = sse_tx {
        let _ = tx
            .send(Ok(Event::default().event(event_name).data(data)))
            .await;
    }
}

struct PreparedChatSend {
    chat: Chat,
    user_message: ChatMessage,
    updated_chat: Option<Chat>,
    effective_model: String,
    effective_agent_id: String,
    auto_routed: bool,
    context_items: Vec<AttachedContextItem>,
}

fn prepare_chat_send(
    state: &AppState,
    mut chat: Chat,
    req: SendChatMessageReq,
    hidden: bool,
) -> Result<PreparedChatSend, Response> {
    let requested_model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let requested_agent = req
        .agent_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    // Keep the Orchestrator launcher dispatcher chat aligned with current dispatcher settings
    // (skipping test mock chats that explicitly run on the "mock" agent).
    let auto_routed = chat.is_orchestrator
        && chat.agent_id != "mock"
        && requested_model.is_none()
        && requested_agent.is_none();
    let (synced_orch_agent, synced_orch_model) =
        if auto_routed {
            let (disp_agent, disp_model) =
                resolve_orchestrator_dispatcher_agent_and_model(&state.db);
            (Some(disp_agent), Some(disp_model))
        } else {
            (None, None)
        };

    let effective_model = requested_model
        .clone()
        .or(synced_orch_model.clone())
        .unwrap_or_else(|| chat.model.clone());

    let effective_agent_id = requested_agent
        .clone()
        .or(synced_orch_agent.clone())
        .unwrap_or_else(|| chat.agent_id.clone());

    let needs_title = !hidden && (chat.title.trim().is_empty() || chat.title == "New Chat");
    let needs_model_update = effective_model != chat.model;
    let needs_agent_update = effective_agent_id != chat.agent_id;
    let mut updated_chat: Option<Chat> = None;

    if needs_title || needs_model_update || needs_agent_update {
        let new_title = if needs_title {
            Some(derive_chat_title(&req.content, &req.attachments))
        } else {
            None
        };
        if let Ok(Some(c)) = state.db.update_chat(
            &chat.id,
            UpdateChatReq {
                title: new_title,
                model: if needs_model_update {
                    Some(effective_model.clone())
                } else {
                    None
                },
                agent_id: if needs_agent_update {
                    Some(effective_agent_id.clone())
                } else {
                    None
                },
                ..Default::default()
            },
        ) {
            chat = c.clone();
            updated_chat = Some(c);
        }
    }

    let context_items = req.context_items.clone();
    let user_message = state
        .db
        .create_message_full_hidden(
            &chat.id,
            "user",
            &req.content,
            None,
            req.attachments,
            vec![],
            vec![],
            vec![],
            context_items.clone(),
            hidden,
        )
        .map_err(|e| err_resp(StatusCode::INTERNAL_SERVER_ERROR, e))?;

    Ok(PreparedChatSend {
        chat,
        user_message,
        updated_chat,
        effective_model,
        effective_agent_id,
        auto_routed,
        context_items,
    })
}

fn build_active_stream_entry(
    chat: &Chat,
) -> (String, oneshot::Receiver<()>, ActiveStreamEntry) {
    let stream_id = Uuid::new_v4().to_string();
    let started_at_ms = Utc::now().timestamp_millis();
    let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
    let snapshot = ActiveStreamSnapshot {
        chat_id: chat.id.clone(),
        content: String::new(),
        thoughts: Vec::new(),
        tool_calls: Vec::new(),
        plan: Vec::new(),
        context_usage: chat.context_usage.clone(),
        started_at_ms,
    };
    let entry = ActiveStreamEntry {
        stream_id: stream_id.clone(),
        cancel_tx: Some(cancel_tx),
        snapshot,
    };
    (stream_id, cancel_rx, entry)
}

async fn insert_active_stream(
    state: &AppState,
    chat: &Chat,
) -> (String, oneshot::Receiver<()>, ActiveStreamSnapshot) {
    let (stream_id, cancel_rx, entry) = build_active_stream_entry(chat);
    let snapshot = entry.snapshot.clone();
    let mut map = state.active_streams.lock().await;
    if let Some(prev) = map.insert(chat.id.clone(), entry) {
        if let Some(prev_cancel) = prev.cancel_tx {
            let _ = prev_cancel.send(());
        }
    }
    (stream_id, cancel_rx, snapshot)
}

async fn try_register_active_stream(
    state: &AppState,
    chat: &Chat,
) -> Result<(String, oneshot::Receiver<()>, ActiveStreamSnapshot), Response> {
    let (stream_id, cancel_rx, entry) = build_active_stream_entry(chat);
    let snapshot = entry.snapshot.clone();
    let mut map = state.active_streams.lock().await;
    if map.contains_key(&chat.id) {
        return Err(err_resp(
            StatusCode::CONFLICT,
            "Chat is already streaming".into(),
        ));
    }
    map.insert(chat.id.clone(), entry);
    Ok((stream_id, cancel_rx, snapshot))
}

pub(crate) async fn dispatch_internal_chat_message_hidden(
    state: &AppState,
    chat_id: &str,
    content: String,
) -> Result<(), String> {
    dispatch_internal_chat_message_inner(state, chat_id, content, true).await
}

async fn dispatch_internal_chat_message_inner(
    state: &AppState,
    chat_id: &str,
    content: String,
    hidden: bool,
) -> Result<(), String> {
    if content.trim().is_empty() {
        return Err("Message content cannot be empty".to_string());
    }
    let chat = match state.db.get_chat(chat_id) {
        Ok(Some(c)) => c,
        Ok(None) => return Err(format!("Chat '{chat_id}' not found")),
        Err(e) => return Err(e),
    };
    let (stream_id, cancel_rx, initial_snapshot) = match try_register_active_stream(state, &chat).await {
        Ok(v) => v,
        Err(resp) => {
            return if resp.status() == StatusCode::CONFLICT {
                Err("Chat is already streaming".to_string())
            } else {
                Err(format!("Failed to register active stream ({})", resp.status()))
            };
        }
    };

    let req = SendChatMessageReq {
        content,
        model: None,
        agent_id: None,
        attachments: Vec::new(),
        context_items: Vec::new(),
    };
    let prepared = match prepare_chat_send(state, chat, req, hidden) {
        Ok(p) => p,
        Err(resp) => {
            let mut map = state.active_streams.lock().await;
            if map.get(chat_id).is_some_and(|e| e.stream_id == stream_id) {
                map.remove(chat_id);
            }
            return Err(format!("Failed to prepare chat message ({})", resp.status()));
        }
    };

    spawn_chat_stream_task(
        state.clone(),
        prepared.chat,
        Some(prepared.user_message),
        prepared.updated_chat,
        prepared.effective_model,
        prepared.effective_agent_id,
        prepared.auto_routed,
        prepared.context_items,
        stream_id,
        cancel_rx,
        initial_snapshot,
        None,
    );
    Ok(())
}

async fn chat_context_block(state: &AppState, chat: &Chat, attached_context: &str) -> String {
    let orchestrator = if chat.is_orchestrator {
        crate::coordination::orchestrator::build_orchestrator_context_block(state).await
    } else {
        String::new()
    };
    [orchestrator.as_str(), attached_context]
        .into_iter()
        .filter(|part| !part.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

async fn retarget_orchestrator_chat(
    state: &AppState,
    chat: Chat,
    attached_context: &str,
) -> Option<Retarget> {
    let (agent_id, model) = resolve_orchestrator_dispatcher_agent_and_model(&state.db);
    if LimitProvider::from_agent(&agent_id)
        .is_some_and(|p| provider_limits::is_exhausted(&state.db, p))
    {
        return None;
    }
    let updated = state.db.update_chat(
        &chat.id,
        UpdateChatReq {
            agent_id: Some(agent_id),
            model: Some(model),
            ..Default::default()
        },
    );
    let chat = match updated {
        Ok(chat) => chat?,
        Err(e) => {
            eprintln!("[orchestrator] cannot move chat {} to a stand-in model: {e}", chat.id);
            return None;
        }
    };
    state.events.publish(ServerEvent::ChatUpdated(chat.clone()));
    state.acp_manager.evict_chat_sessions(&chat.id).await;
    Some(Retarget {
        context_block: chat_context_block(state, &chat, attached_context).await,
        agent_id: chat.agent_id,
        model: chat.model,
    })
}

#[allow(clippy::too_many_arguments)]
fn spawn_chat_stream_task(
    state: AppState,
    chat: Chat,
    initial_user_msg: Option<ChatMessage>,
    updated_chat: Option<Chat>,
    effective_model: String,
    effective_agent_id: String,
    auto_routed: bool,
    attached_context_items: Vec<AttachedContextItem>,
    stream_id: String,
    cancel_rx: oneshot::Receiver<()>,
    initial_snapshot: ActiveStreamSnapshot,
    sse_tx: Option<mpsc::Sender<Result<Event, Infallible>>>,
) {
    tokio::spawn(async move {
        if let Some(ref umsg) = initial_user_msg {
            state
                .events
                .publish(ServerEvent::ChatUserMessage(umsg.clone()));
            if let Ok(data) = serde_json::to_string(umsg) {
                emit_sse(&sse_tx, "user_message", data).await;
            }
        }
        if let Some(ref c) = updated_chat {
            state.events.publish(ServerEvent::ChatUpdated(c.clone()));
            if let Ok(data) = serde_json::to_string(c) {
                emit_sse(&sse_tx, "chat_updated", data).await;
            }
        }

        {
            let map = state.active_streams.lock().await;
            if map.get(&chat.id).is_some_and(|e| e.stream_id == stream_id) {
                state
                    .events
                    .publish(ServerEvent::ChatStreamSnapshot(initial_snapshot));
            }
        }

        let history = match state.db.list_messages(&chat.id) {
            Ok(h) => h,
            Err(e) => {
                let superseded = {
                    let mut map = state.active_streams.lock().await;
                    match map.get(&chat.id) {
                        Some(entry) if entry.stream_id == stream_id => {
                            map.remove(&chat.id);
                            false
                        }
                        Some(_) => true,
                        None => false,
                    }
                };
                if !superseded {
                    state.events.publish(ServerEvent::ChatError {
                        chat_id: chat.id.clone(),
                        error: e.clone(),
                    });
                }
                emit_sse(&sse_tx, "error", json!({ "error": e }).to_string()).await;
                return;
            }
        };

        let settings = state.db.get_settings().unwrap_or_default();
        let project = chat
            .project_id
            .as_deref()
            .and_then(|pid| state.db.get_project(pid).ok().flatten());
        let workspace = resolve_chat_workspace(&state, &chat, &settings);

        let mut context_parts: Vec<String> = Vec::new();
        if !attached_context_items.is_empty() {
            let thread_block =
                crate::coordination::orchestrator::build_attached_threads_context_block(
                    &state,
                    &attached_context_items,
                )
                .await;
            if !thread_block.trim().is_empty() {
                context_parts.push(thread_block);
            }
            let non_thread_items: Vec<AttachedContextItem> = attached_context_items
                .iter()
                .filter(|item| !item.kind.trim().eq_ignore_ascii_case("thread"))
                .cloned()
                .collect();
            if !non_thread_items.is_empty() {
                let fetched = state
                    .external
                    .fetch_context_prompt_block(&non_thread_items, Some(&workspace), &settings)
                    .await;
                if !fetched.trim().is_empty() {
                    context_parts.push(fetched);
                }
            }
        }
        let attached_context = context_parts.join("\n\n");
        let context_block = chat_context_block(&state, &chat, &attached_context).await;

        let (acp_tx, mut acp_rx) = mpsc::channel::<AcpStreamEvent>(128);
        let workspace_override = chat
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let turn_req = AcpTurnRequest {
            chat_id: chat.id.clone(),
            agent_id: effective_agent_id,
            model: Some(effective_model.clone()),
            project,
            workspace_override,
            branch: chat.branch.clone(),
            history,
            context_block,
            settings,
            attachments_dir: state.db.attachments_dir.clone(),
        };

        let acp_mgr = state.acp_manager.clone();
        let turn_handle = if auto_routed && turn_req.agent_id != "mock" {
            let retarget = {
                let (state, chat) = (state.clone(), chat.clone());
                move || async move { retarget_orchestrator_chat(&state, chat, &attached_context).await }
            };
            tokio::spawn(fallback::run_turn_with_fallback(
                state.clone(),
                turn_req,
                acp_tx,
                cancel_rx,
                retarget,
            ))
        } else {
            tokio::spawn(async move {
                TurnOutcome {
                    result: acp_mgr.stream_turn(turn_req, acp_tx, cancel_rx).await,
                    model: None,
                }
            })
        };

        let mut accumulated = String::new();
        let mut thoughts: Vec<String> = Vec::new();
        let mut tool_calls: Vec<ToolCallRecord> = Vec::new();
        let mut plan: Vec<PlanEntry> = Vec::new();
        let mut stream_err: Option<String> = None;
        let mut after_tool_call = false;

        while let Some(ev) = acp_rx.recv().await {
            match ev {
                AcpStreamEvent::Delta(text) => {
                    let text = with_paragraph_break(text, &mut after_tool_call, &accumulated);
                    forward_chat_delta(
                        &state,
                        &chat.id,
                        &stream_id,
                        &sse_tx,
                        &mut accumulated,
                        text,
                    )
                    .await;
                }
                AcpStreamEvent::Thought(text) => {
                    thoughts.push(text.clone());
                    {
                        let mut map = state.active_streams.lock().await;
                        if let Some(entry) = map.get_mut(&chat.id) {
                            if entry.stream_id == stream_id {
                                entry.snapshot.thoughts.push(text.clone());
                                state.events.publish(ServerEvent::ChatThought {
                                    chat_id: chat.id.clone(),
                                    text: text.clone(),
                                });
                            }
                        }
                    }
                    let payload = json!({ "text": text }).to_string();
                    emit_sse(&sse_tx, "thought", payload).await;
                }
                AcpStreamEvent::ToolCall(tc) => {
                    after_tool_call = true;
                    upsert_tool_call(&mut tool_calls, tc.clone());
                    {
                        let mut map = state.active_streams.lock().await;
                        if let Some(entry) = map.get_mut(&chat.id) {
                            if entry.stream_id == stream_id {
                                upsert_tool_call(&mut entry.snapshot.tool_calls, tc.clone());
                                state.events.publish(ServerEvent::ChatToolCall {
                                    chat_id: chat.id.clone(),
                                    tool_call: tc.clone(),
                                });
                            }
                        }
                    }
                    if let Ok(payload) = serde_json::to_string(&tc) {
                        emit_sse(&sse_tx, "tool_call", payload).await;
                    }
                }
                AcpStreamEvent::Plan(entries) => {
                    plan = entries.clone();
                    {
                        let mut map = state.active_streams.lock().await;
                        if let Some(entry) = map.get_mut(&chat.id) {
                            if entry.stream_id == stream_id {
                                entry.snapshot.plan = entries.clone();
                                state.events.publish(ServerEvent::ChatPlan {
                                    chat_id: chat.id.clone(),
                                    entries: entries.clone(),
                                });
                            }
                        }
                    }
                    let payload = json!({ "entries": entries }).to_string();
                    emit_sse(&sse_tx, "plan", payload).await;
                }
                AcpStreamEvent::Usage(usage) => {
                    let _ = state.db.set_chat_context_usage(&chat.id, Some(&usage));
                    {
                        let mut map = state.active_streams.lock().await;
                        if let Some(entry) = map.get_mut(&chat.id) {
                            if entry.stream_id == stream_id {
                                entry.snapshot.context_usage = Some(usage.clone());
                                state.events.publish(ServerEvent::ChatUsage {
                                    chat_id: chat.id.clone(),
                                    usage: usage.clone(),
                                });
                            }
                        }
                    }
                    if let Ok(payload) = serde_json::to_string(&usage) {
                        emit_sse(&sse_tx, "usage", payload).await;
                    }
                }
                AcpStreamEvent::Error(err) => {
                    stream_err = Some(err);
                }
            }
        }

        let mut effective_model = effective_model;
        if let Ok(outcome) = turn_handle.await {
            if let Some(model) = outcome.model {
                effective_model = model;
            }
            if stream_err.is_none() {
                stream_err = outcome.result.err();
            }
        }

        if let Some(err) = stream_err {
            if !accumulated.trim().is_empty()
                || !thoughts.is_empty()
                || !tool_calls.is_empty()
                || !plan.is_empty()
            {
                let _ = state.db.create_message_full(
                    &chat.id,
                    "assistant",
                    &accumulated,
                    Some(&effective_model),
                    vec![],
                    thoughts,
                    tool_calls,
                    plan,
                    vec![],
                );
            }
            let superseded = {
                let mut map = state.active_streams.lock().await;
                match map.get(&chat.id) {
                    Some(entry) if entry.stream_id == stream_id => {
                        map.remove(&chat.id);
                        false
                    }
                    Some(_) => true,
                    None => false,
                }
            };
            if !superseded {
                state.events.publish(ServerEvent::ChatError {
                    chat_id: chat.id.clone(),
                    error: err.clone(),
                });
            }
            emit_sse(&sse_tx, "error", json!({ "error": err }).to_string()).await;
            return;
        }

        let final_content = accumulated.trim_end().to_string();
        if !final_content.is_empty()
            || !thoughts.is_empty()
            || !tool_calls.is_empty()
            || !plan.is_empty()
        {
            match state.db.create_message_full(
                &chat.id,
                "assistant",
                &final_content,
                Some(&effective_model),
                vec![],
                thoughts,
                tool_calls,
                plan,
                vec![],
            ) {
                Ok(saved) => {
                    {
                        let mut map = state.active_streams.lock().await;
                        let superseded = match map.get(&chat.id) {
                            Some(entry) if entry.stream_id == stream_id => {
                                map.remove(&chat.id);
                                false
                            }
                            Some(_) => true,
                            None => false,
                        };
                        if !superseded {
                            state.events.publish(ServerEvent::ChatDone {
                                chat_id: chat.id.clone(),
                                message: Some(saved.clone()),
                            });
                        }
                    }
                    if let Ok(data) = serde_json::to_string(&saved) {
                        emit_sse(&sse_tx, "done", data).await;
                    }
                }
                Err(e) => {
                    {
                        let mut map = state.active_streams.lock().await;
                        let superseded = match map.get(&chat.id) {
                            Some(entry) if entry.stream_id == stream_id => {
                                map.remove(&chat.id);
                                false
                            }
                            Some(_) => true,
                            None => false,
                        };
                        if !superseded {
                            state.events.publish(ServerEvent::ChatError {
                                chat_id: chat.id.clone(),
                                error: e.clone(),
                            });
                        }
                    }
                    emit_sse(&sse_tx, "error", json!({ "error": e }).to_string()).await;
                }
            }
        } else {
            {
                let mut map = state.active_streams.lock().await;
                let superseded = match map.get(&chat.id) {
                    Some(entry) if entry.stream_id == stream_id => {
                        map.remove(&chat.id);
                        false
                    }
                    Some(_) => true,
                    None => false,
                };
                if !superseded {
                    state.events.publish(ServerEvent::ChatDone {
                        chat_id: chat.id.clone(),
                        message: None,
                    });
                }
            }
            emit_sse(&sse_tx, "done", "null".to_string()).await;
        }
    });
}

async fn spawn_sse_chat_stream(
    state: AppState,
    chat: Chat,
    initial_user_msg: Option<ChatMessage>,
    updated_chat: Option<Chat>,
    effective_model: String,
    effective_agent_id: String,
    auto_routed: bool,
    attached_context_items: Vec<AttachedContextItem>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let (sse_tx, sse_rx) = mpsc::channel::<Result<Event, Infallible>>(128);
    let (stream_id, cancel_rx, initial_snapshot) = insert_active_stream(&state, &chat).await;

    spawn_chat_stream_task(
        state,
        chat,
        initial_user_msg,
        updated_chat,
        effective_model,
        effective_agent_id,
        auto_routed,
        attached_context_items,
        stream_id,
        cancel_rx,
        initial_snapshot,
        Some(sse_tx),
    );

    Sse::new(ReceiverStream::new(sse_rx))
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

async fn send_chat_message(
    State(state): State<AppState>,
    auth_ext: Option<Extension<AuthContext>>,
    Path(id): Path<String>,
    Json(req): Json<SendChatMessageReq>,
) -> Response {
    // Attached Slack context is prefetched without the DM gate, so an agent must not reach this.
    if let Err(resp) = require_user(auth_ext.as_ref()) {
        return resp;
    }
    let chat = match state.db.get_chat(&id) {
        Ok(Some(c)) => c,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Chat not found".into()),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    if req.content.trim().is_empty()
        && req.attachments.is_empty()
        && req.context_items.is_empty()
    {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Message content or attachment is required".into(),
        );
    }

    let (stream_id, cancel_rx, initial_snapshot) =
        match try_register_active_stream(&state, &chat).await {
            Ok(v) => v,
            Err(resp) => return resp,
        };

    let prepared = match prepare_chat_send(&state, chat, req, false) {
        Ok(p) => p,
        Err(resp) => {
            let mut map = state.active_streams.lock().await;
            if map.get(&id).is_some_and(|e| e.stream_id == stream_id) {
                map.remove(&id);
            }
            return resp;
        }
    };

    let resp_chat = prepared.chat.clone();
    let resp_user_message = prepared.user_message.clone();

    spawn_chat_stream_task(
        state,
        prepared.chat,
        Some(prepared.user_message),
        prepared.updated_chat,
        prepared.effective_model,
        prepared.effective_agent_id,
        prepared.auto_routed,
        prepared.context_items,
        stream_id,
        cancel_rx,
        initial_snapshot,
        None,
    );

    (
        StatusCode::ACCEPTED,
        Json(json!({
            "chat": resp_chat,
            "user_message": resp_user_message,
            "stream_started": true
        })),
    )
        .into_response()
}

async fn stream_chat_message(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<SendChatMessageReq>,
) -> Response {
    if req.content.trim().is_empty()
        && req.attachments.is_empty()
        && req.context_items.is_empty()
    {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "Message content or attachment is required".into(),
        );
    }

    let chat = match state.db.get_chat(&id) {
        Ok(Some(c)) => c,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Chat not found".into()),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    let prepared = match prepare_chat_send(&state, chat, req, false) {
        Ok(p) => p,
        Err(resp) => return resp,
    };

    spawn_sse_chat_stream(
        state,
        prepared.chat,
        Some(prepared.user_message),
        prepared.updated_chat,
        prepared.effective_model,
        prepared.effective_agent_id,
        prepared.auto_routed,
        prepared.context_items,
    )
    .await
    .into_response()
}

// ============================================================================
// Attachments
// ============================================================================

fn sanitize_attachment_filename(filename: &str) -> Result<&str, String> {
    if filename.is_empty() || filename.len() > 200 {
        return Err("Invalid filename".into());
    }
    if filename.contains('/') || filename.contains('\\') || filename.contains("..") {
        return Err("Invalid filename".into());
    }
    if !filename
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err("Invalid filename".into());
    }
    if filename.starts_with('.') {
        return Err("Invalid filename".into());
    }
    Ok(filename)
}

#[derive(Deserialize)]
struct RawAttachmentQuery {
    name: Option<String>,
    mime: Option<String>,
}

async fn save_attachment_bytes(
    state: &AppState,
    name: String,
    mime: String,
    bytes: &[u8],
) -> Response {
    if bytes.len() > MAX_ATTACHMENT_BYTES {
        return err_resp(
            StatusCode::PAYLOAD_TOO_LARGE,
            format!(
                "Attachment exceeds maximum allowed size of {} MB",
                MAX_ATTACHMENT_BYTES / (1024 * 1024)
            ),
        );
    }
    match write_attachment(&state.db.attachments_dir, name, mime, bytes).await {
        Ok(att) => (StatusCode::CREATED, Json(att)).into_response(),
        Err(e) => err_resp(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("Write failed: {e}"),
        ),
    }
}

pub(crate) async fn write_attachment(
    attachments_dir: &std::path::Path,
    name: String,
    mime: String,
    bytes: &[u8],
) -> std::io::Result<Attachment> {
    let ext = name
        .rsplit('.')
        .next()
        .filter(|e| e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or("bin");
    let id = format!("att-{}", Uuid::new_v4());
    let filename = format!("{id}.{ext}");
    tokio::fs::write(attachments_dir.join(&filename), bytes).await?;
    let is_image = mime.starts_with("image/");
    Ok(Attachment {
        id,
        filename: filename.clone(),
        original_name: name,
        mime,
        size: bytes.len() as u64,
        url: format!("/api/attachments/{filename}"),
        is_image,
        created_at: Utc::now().to_rfc3339(),
    })
}

async fn upload_attachment(
    State(state): State<AppState>,
    Json(req): Json<UploadAttachmentReq>,
) -> Response {
    let raw_b64 = req.base64;
    let bytes = match tokio::task::spawn_blocking(move || STANDARD.decode(raw_b64.trim())).await {
        Ok(Ok(b)) => b,
        Ok(Err(e)) => return err_resp(StatusCode::BAD_REQUEST, format!("Invalid base64: {e}")),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("Decode failed: {e}")),
    };
    save_attachment_bytes(&state, req.name, req.mime, &bytes).await
}

async fn upload_attachment_raw(
    State(state): State<AppState>,
    Query(q): Query<RawAttachmentQuery>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let name = q
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("attachment")
        .to_string();
    let mime = q
        .mime
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            headers
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("application/octet-stream")
        .to_string();
    save_attachment_bytes(&state, name, mime, &body).await
}

async fn serve_attachment(
    State(state): State<AppState>,
    Path(filename): Path<String>,
) -> Response {
    let safe_name = match sanitize_attachment_filename(&filename) {
        Ok(n) => n,
        Err(e) => return err_resp(StatusCode::BAD_REQUEST, e),
    };
    let path = state.db.attachments_dir.join(safe_name);
    let bytes = match tokio::fs::read(&path).await {
        Ok(b) => b,
        Err(_) => return err_resp(StatusCode::NOT_FOUND, "Attachment not found".into()),
    };
    let ext = safe_name.rsplit('.').next().unwrap_or("").to_lowercase();
    let (mime, force_download) = match ext.as_str() {
        "png" => ("image/png", false),
        "jpg" | "jpeg" => ("image/jpeg", false),
        "gif" => ("image/gif", false),
        "webp" => ("image/webp", false),
        "svg" => ("image/svg+xml", true),
        "html" | "htm" => ("text/html; charset=utf-8", true),
        "pdf" => ("application/pdf", false),
        "txt" | "md" | "rs" => ("text/plain; charset=utf-8", false),
        "ts" => ("text/typescript; charset=utf-8", false),
        "js" => ("text/javascript; charset=utf-8", false),
        "csv" => ("text/csv; charset=utf-8", false),
        "json" => ("application/json", false),
        _ => ("application/octet-stream", true),
    };

    let mut resp = (
        [
            (header::CONTENT_TYPE, mime.to_string()),
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; sandbox".to_string(),
            ),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        bytes,
    )
        .into_response();

    if force_download {
        if let Ok(val) = format!("attachment; filename=\"{safe_name}\"").parse() {
            resp.headers_mut().insert(header::CONTENT_DISPOSITION, val);
        }
    }
    resp
}

async fn delete_attachment(
    State(state): State<AppState>,
    Path(filename): Path<String>,
) -> Response {
    let safe_name = match sanitize_attachment_filename(&filename) {
        Ok(n) => n,
        Err(e) => return err_resp(StatusCode::BAD_REQUEST, e),
    };
    let path = state.db.attachments_dir.join(safe_name);
    match tokio::fs::remove_file(&path).await {
        Ok(()) => Json(json!({ "deleted": true })).into_response(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            err_resp(StatusCode::NOT_FOUND, "Attachment not found".into())
        }
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, format!("Delete failed: {e}")),
    }
}


/// Agents stream each text block between tool calls without its own separator,
/// so without this break consecutive blocks run together.
fn with_paragraph_break(text: String, after_tool_call: &mut bool, accumulated: &str) -> String {
    if !*after_tool_call || text.trim().is_empty() {
        return text;
    }
    *after_tool_call = false;
    if accumulated.trim().is_empty() || accumulated.ends_with('\n') || text.starts_with('\n') {
        text
    } else {
        format!("\n\n{text}")
    }
}

async fn forward_chat_delta(
    state: &AppState,
    chat_id: &str,
    stream_id: &str,
    sse_tx: &Option<mpsc::Sender<Result<Event, Infallible>>>,
    accumulated: &mut String,
    text: String,
) {
    accumulated.push_str(&text);
    {
        let mut map = state.active_streams.lock().await;
        if let Some(entry) = map.get_mut(chat_id) {
            if entry.stream_id == stream_id {
                entry.snapshot.content.push_str(&text);
                state.events.publish(ServerEvent::ChatDelta {
                    chat_id: chat_id.to_string(),
                    text: text.clone(),
                });
            }
        }
    }
    let payload = json!({ "text": text }).to_string();
    emit_sse(sse_tx, "delta", payload).await;
}

#[cfg(test)]
mod stream_tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn separates_text_blocks_around_tool_calls() {
        let mut chat = String::new();
        let mut after_tool_call = false;
        for (tool_call_first, text) in [
            (false, "Checking servers."),
            (true, " "),
            (false, "Building the check."),
            (false, " Done."),
        ] {
            after_tool_call |= tool_call_first;
            let out = with_paragraph_break(text.to_string(), &mut after_tool_call, &chat);
            chat.push_str(&out);
        }
        assert_eq!(chat, "Checking servers. \n\nBuilding the check. Done.");
    }

    #[test]
    fn a_reply_that_starts_with_a_tool_call_has_no_leading_break() {
        let mut after_tool_call = true;
        assert_eq!(
            with_paragraph_break("Done.".to_string(), &mut after_tool_call, ""),
            "Done."
        );
    }

    #[tokio::test]
    async fn dev_reload_prepare_cancels_active_streams_and_writes_handoff() {
        let tmp = std::env::temp_dir().join(format!("roger-dev-reload-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = crate::db::Database::open(&tmp).unwrap();
        let agents = crate::runtime::agent_registry::AgentRegistry::open(&tmp).unwrap();
        let state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);

        let chat = state
            .db
            .create_chat(serde_json::from_value(json!({ "title": "Reload Test" })).unwrap())
            .unwrap();

        let (stream_id, cancel_rx, _) = insert_active_stream(&state, &chat).await;
        let state_bg = state.clone();
        let chat_id_bg = chat.id.clone();
        let drain_task = tokio::spawn(async move {
            let _ = cancel_rx.await;
            let mut map = state_bg.active_streams.lock().await;
            if map.get(&chat_id_bg).is_some_and(|e| e.stream_id == stream_id) {
                map.remove(&chat_id_bg);
            }
        });

        let resp = prepare_dev_reload(State(state.clone()), None).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), 1024 * 64)
            .await
            .unwrap();
        let json: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["paused_chats"], json!([chat.id]));

        drain_task.await.unwrap();
        assert!(state.active_streams.lock().await.is_empty());

        let handoff_path = dev_reload_handoff_path(&tmp);
        assert!(handoff_path.exists());
        let saved: DevReloadHandoff =
            serde_json::from_str(&std::fs::read_to_string(&handoff_path).unwrap()).unwrap();
        assert_eq!(saved.chat_ids, vec![chat.id.clone()]);

        // Calling prepare_dev_reload again when idle cleans up the handoff file.
        let resp2 = prepare_dev_reload(State(state), None).await;
        assert_eq!(resp2.status(), StatusCode::OK);
        assert!(!handoff_path.exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn dev_reload_and_crashed_threads_both_resume() {
        use crate::coordination::orchestrator::{
            bus::FinishTaskOutcome,
            store::{self, CreateOrchTaskParams, UpdateOrchTaskParams},
            types::OrchTaskStatus,
        };

        let tmp = std::env::temp_dir().join(format!("roger-dev-reload-orch-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = crate::db::Database::open(&tmp).unwrap();
        let agents = crate::runtime::agent_registry::AgentRegistry::open(&tmp).unwrap();
        agents.register_fast_mock();
        let state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);

        // Active task to hand off across planned reload.
        let handed = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Reloaded task".into(),
                goal: "Continue".into(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &handed.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Running),
                current_activity: Some(Some("Working".into())),
                ..Default::default()
            },
        )
        .unwrap();

        let (run_id, cancel_rx) = state.orchestrator.register_active_task(&handed.id).await;
        let state_bg = state.clone();
        let handed_id_bg = handed.id.clone();
        let drain_task = tokio::spawn(async move {
            let _ = cancel_rx.await;
            let outcome = state_bg
                .orchestrator
                .finish_active_task(&handed_id_bg, &run_id)
                .await;
            assert_eq!(outcome, FinishTaskOutcome::DevReload);
        });

        let resp = prepare_dev_reload(State(state.clone()), None).await;
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), 1024 * 64)
            .await
            .unwrap();
        let parsed: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(parsed["paused_orchestrator_tasks"], json!([handed.id]));
        drain_task.await.unwrap();
        assert!(!state.orchestrator.has_active_tasks().await);

        let handoff_path = dev_reload_handoff_path(&tmp);
        let saved: DevReloadHandoff =
            serde_json::from_str(&std::fs::read_to_string(&handoff_path).unwrap()).unwrap();
        assert_eq!(saved.orchestrator_task_ids, vec![handed.id.clone()]);

        // Add a second non-handed-off orphaned running task simulating a crash.
        let orphan = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Crash orphan".into(),
                goal: "Was running".into(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &orphan.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Running),
                current_activity: Some(Some("Mid turn".into())),
                ..Default::default()
            },
        )
        .unwrap();

        resume_after_restart(state.clone()).await;
        assert!(!handoff_path.exists());

        let orphan_after = store::get_task(&state.db, &orphan.id).unwrap().unwrap();
        assert!(orphan_after.auto_resumed_at.is_some());
        assert_eq!(orphan_after.auto_resume_count, 1);

        let handed_after = store::get_task(&state.db, &handed.id).unwrap().unwrap();
        assert_eq!(handed_after.status, OrchTaskStatus::Running);
        assert_eq!(handed_after.auto_resume_count, 0);
        state.orchestrator.stop_active_task(&handed.id).await;
        state.orchestrator.stop_active_task(&orphan.id).await;

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn shutdown_hands_off_threads_without_replacing_a_dev_reload_handoff() {
        use crate::coordination::orchestrator::{
            store::{self, CreateOrchTaskParams, UpdateOrchTaskParams},
            types::OrchTaskStatus,
        };

        let tmp = std::env::temp_dir().join(format!("roger-shutdown-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = crate::db::Database::open(&tmp).unwrap();
        let agents = crate::runtime::agent_registry::AgentRegistry::open(&tmp).unwrap();
        agents.register_fast_mock();
        let state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);
        let path = dev_reload_handoff_path(&tmp);

        hand_off_threads_for_shutdown(&state).await;
        assert!(!path.exists());

        let chat = state
            .db
            .create_chat(serde_json::from_value(json!({ "title": "Old chat" })).unwrap())
            .unwrap();
        let from_reload = DevReloadHandoff {
            chat_ids: vec![chat.id.clone()],
            orchestrator_task_ids: vec!["otask_reload".into()],
            created_at_unix: Utc::now().timestamp() - 3600,
            ..Default::default()
        };
        std::fs::write(&path, serde_json::to_vec(&from_reload).unwrap()).unwrap();
        hand_off_threads_for_shutdown(&state).await;
        assert!(read_handoff(&path).unwrap().shutdown_task_ids.is_empty());

        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Working at quit".into(),
                goal: "Continue".into(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        crate::coordination::orchestrator::runner::spawn_task_turn(
            state.clone(),
            task.id.clone(),
            "waitcancel".into(),
        )
        .await
        .unwrap();
        hand_off_threads_for_shutdown(&state).await;

        let saved = read_handoff(&path).unwrap();
        assert_eq!(saved.orchestrator_task_ids, vec!["otask_reload".to_string()]);
        assert_eq!(saved.shutdown_task_ids, vec![task.id.clone()]);
        assert_eq!(
            store::get_task(&state.db, &task.id).unwrap().unwrap().status,
            OrchTaskStatus::Running
        );

        // As if closing an open approval had paused it on the way down.
        store::update_task(
            &state.db,
            &task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Paused),
                ..Default::default()
            },
        )
        .unwrap();
        while state.orchestrator.has_active_tasks().await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        resume_after_restart(state.clone()).await;
        let resumed = store::list_task_messages(&state.db, &task.id)
            .unwrap()
            .iter()
            .any(|m| m.role == "user" && m.content.starts_with("Roger's backend restarted"));
        assert!(resumed, "threads resume however old the handoff is");
        assert!(
            state.db.list_messages(&chat.id).unwrap().is_empty(),
            "chats in an old handoff stay stopped"
        );
        state.orchestrator.stop_active_task(&task.id).await;
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
