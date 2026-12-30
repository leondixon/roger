use super::bus::build_attached_threads_context_block;
use super::decision_chat::{read_only_settings, upsert_tool_call};
use super::domain_context::{self, DomainContextDetail};
use super::fallback;
use super::store::{self, CreateOrchStandaloneChatParams};
use super::types::{
    cap_text, compact_single_line, OrchEvent, OrchStandaloneChat, OrchStandaloneChatMessage,
    OrchTaskStatus,
};
use crate::db::Database;
use crate::state::AppState;
use crate::models::{AttachedContextItem, Attachment, ChatMessage, Project, ToolCallRecord};
use crate::runtime::acp_manager::{AcpStreamEvent, AcpTurnRequest};
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, patch, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::convert::Infallible;
use std::path::{Path as FsPath, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, Mutex};
use crate::runtime::ReceiverStream;
use uuid::Uuid;

const DEFAULT_TITLE: &str = "New chat";
const MAX_SIDE_CHAT_TITLE_CHARS: usize = 48;
const MAX_PRIOR_TRANSCRIPT_CHARS: usize = 16_000;
const MAX_ACTIVE_TASKS_SUMMARY: usize = 20;

type ActiveStreamMap = HashMap<String, (String, oneshot::Sender<()>)>;

static ACTIVE_STREAMS: LazyLock<Mutex<ActiveStreamMap>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

use super::side_chat_common::{
    deserialize_optional_nullable, emit_sse, err_resp, internal, not_found, respond, ApiError,
};
use super::thread_proposals::{
    build_thread_proposal_context_block, parse_proposal_block, persist_parsed_proposals,
    strip_thread_proposals, ParsedProposal, ProposalScanEvent, ThreadProposalScanner,
};

pub(super) fn standalone_chat_session_id(chat_id: &str) -> String {
    format!("schat_{chat_id}")
}

#[derive(Debug, Deserialize, Default)]
pub struct SeedStandaloneChatMessage {
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub artifact_ids: Vec<String>,
}

#[derive(Debug, Deserialize, Default)]
pub struct CreateStandaloneChatBody {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub model_override: Option<String>,
    #[serde(default)]
    pub context_items: Vec<AttachedContextItem>,
    #[serde(default)]
    pub seed_messages: Vec<SeedStandaloneChatMessage>,
}

#[derive(Debug, Deserialize, Default)]
pub struct PatchStandaloneChatBody {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_nullable")]
    pub project_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_optional_nullable")]
    pub model_override: Option<Option<String>>,
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
pub struct StreamStandaloneChatBody {
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default, deserialize_with = "deserialize_optional_nullable")]
    pub model_override: Option<Option<String>>,
    #[serde(default)]
    pub retry: bool,
}

fn hydrate_messages(
    db: &Database,
    mut chat: OrchStandaloneChat,
) -> Result<OrchStandaloneChat, String> {
    chat.messages = store::list_standalone_chat_messages(db, &chat.id)?;
    Ok(chat)
}

fn load_chat(db: &Database, chat_id: &str) -> Result<OrchStandaloneChat, ApiError> {
    let chat = store::get_standalone_chat(db, chat_id)
        .map_err(internal)?
        .ok_or_else(|| not_found(format!("Standalone chat '{chat_id}' not found")))?;
    hydrate_messages(db, chat).map_err(internal)
}

fn derive_title(explicit: Option<&str>, seed_messages: &[SeedStandaloneChatMessage]) -> String {
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        let compact = compact_single_line(raw, MAX_SIDE_CHAT_TITLE_CHARS);
        if !compact.is_empty() {
            return compact;
        }
    }
    if let Some(first_user) = seed_messages
        .iter()
        .find(|m| m.role == "user" && !m.content.trim().is_empty())
    {
        let compact = compact_single_line(&first_user.content, MAX_SIDE_CHAT_TITLE_CHARS);
        if !compact.is_empty() {
            return compact;
        }
    }
    DEFAULT_TITLE.to_string()
}

fn resolve_standalone_chat_target(db: &Database, model_override: Option<&str>) -> (String, String) {
    let resolved = if let Some(raw) = model_override.map(str::trim).filter(|s| !s.is_empty()) {
        if raw.eq_ignore_ascii_case("fast") {
            let choices = fallback::effective_choices(db);
            if !choices.chat_fast.agent.trim().is_empty()
                && !choices.chat_fast.model.trim().is_empty()
            {
                Some((choices.chat_fast.agent, choices.chat_fast.model))
            } else {
                Some((choices.easy.agent, choices.easy.model))
            }
        } else if let Some((agent_id, model)) = raw.split_once("::") {
            let agent = agent_id.trim();
            let model = model.trim();
            (!agent.is_empty() && !model.is_empty()).then(|| (agent.to_string(), model.to_string()))
        } else {
            None
        }
    } else {
        None
    };

    let (agent_id, model) = resolved.unwrap_or_else(|| {
        let choices = fallback::effective_choices(db);
        if !choices.chat.agent.trim().is_empty() && !choices.chat.model.trim().is_empty() {
            (choices.chat.agent, choices.chat.model)
        } else if !choices.hard.agent.trim().is_empty() && !choices.hard.model.trim().is_empty() {
            (choices.hard.agent, choices.hard.model)
        } else {
            (choices.medium.agent, choices.medium.model)
        }
    });

    let effective_model = crate::sandbox::inside::model_override()
        .map(str::to_string)
        .unwrap_or(model);
    (agent_id, effective_model)
}

fn resolve_workspace(state: &AppState, project_id: Option<&str>) -> (Option<Project>, Option<PathBuf>) {
    if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
        let project = state.db.get_project(pid).ok().flatten();
        return (project, None);
    }
    if let Ok(projects) = state.db.list_projects() {
        if let Some(project) = projects
            .into_iter()
            .find(|p| !p.path.trim().is_empty() && FsPath::new(p.path.trim()).is_dir())
        {
            return (Some(project), None);
        }
    }
    let settings = state.db.get_settings().unwrap_or_default();
    let configured = settings.antigravity_working_dir.trim();
    if !configured.is_empty() && FsPath::new(configured).is_dir() {
        return (None, None);
    }
    let fallback_dir = state.data_dir.is_dir().then(|| state.data_dir.clone());
    (None, fallback_dir)
}

fn standalone_messages_to_history(
    session_id: &str,
    model: &str,
    messages: Vec<OrchStandaloneChatMessage>,
) -> Vec<ChatMessage> {
    messages
        .into_iter()
        .map(|m| ChatMessage {
            id: m.id,
            chat_id: session_id.to_string(),
            role: m.role.clone(),
            content: m.content,
            model: (m.role == "assistant").then(|| model.to_string()),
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

fn format_external_context_items(items: &[AttachedContextItem]) -> Option<String> {
    let external: Vec<&AttachedContextItem> = items
        .iter()
        .filter(|i| !i.kind.trim().eq_ignore_ascii_case("thread"))
        .collect();
    if external.is_empty() {
        return None;
    }
    let mut lines = vec!["### Attached Context Items".to_string()];
    for item in external {
        let heading = if item.title.trim().is_empty() {
            item.ref_id.as_str()
        } else {
            item.title.as_str()
        };
        lines.push(format!("- [{}] {}", item.kind, heading));
        if !item.subtitle.trim().is_empty() {
            lines.push(format!("  - {}", cap_text(item.subtitle.trim(), 200)));
        }
        if let Some(url) = item.url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            lines.push(format!("  - URL: {url}"));
        }
        if !item.snippet.trim().is_empty() {
            lines.push(format!("  - {}", cap_text(item.snippet.trim(), 1_200)));
        }
    }
    Some(lines.join("\n"))
}

fn format_open_tasks_summary(db: &Database) -> Option<String> {
    let tasks = store::list_tasks(db, None, None, None).ok()?;
    let open: Vec<_> = tasks
        .into_iter()
        .filter(|t| {
            !matches!(
                t.status,
                OrchTaskStatus::Completed | OrchTaskStatus::Cancelled
            )
        })
        .take(MAX_ACTIVE_TASKS_SUMMARY)
        .collect();
    if open.is_empty() {
        return None;
    }
    let mut lines = vec!["### Open Orchestrator Tasks".to_string()];
    for task in open {
        let key = task
            .work_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|k| format!(" [{k}]"))
            .unwrap_or_default();
        lines.push(format!(
            "- `{}`{}: {} ({})",
            task.id,
            key,
            compact_single_line(&task.title, 100),
            task.status.as_str()
        ));
    }
    Some(lines.join("\n"))
}

fn format_prior_transcript(messages: &[OrchStandaloneChatMessage]) -> Option<String> {
    if messages.is_empty() {
        return None;
    }
    let mut lines = vec!["### Prior Conversation".to_string()];
    for msg in messages {
        let speaker = if msg.role == "assistant" {
            "Roger"
        } else {
            "User"
        };
        lines.push(format!("**{speaker}:** {}", msg.content.trim()));
    }
    Some(cap_text(&lines.join("\n\n"), MAX_PRIOR_TRANSCRIPT_CHARS))
}

pub(super) async fn build_standalone_context_block(
    state: &AppState,
    chat: &OrchStandaloneChat,
    prior_messages: &[OrchStandaloneChatMessage],
) -> String {
    let mut sections = vec![
        "## Standalone Side Chat (Strictly Read-Only)".to_string(),
        "You are in a standalone read-only Roger side chat for answering questions and exploring the codebase and active work.".to_string(),
        "STRICT RULES:".to_string(),
        "- Stay STRICTLY read-only: NEVER edit files, create files, or run destructive commands. You cannot directly spawn tasks or message threads; propose new work with new-thread blocks and follow-up messages to existing threads with send-message blocks instead.".to_string(),
        "- The one exception is the `workspace_repo_card` tool (`roger-integrations`): use it to propose adding a GitHub repo to a workspace, creating a workspace with one, or removing one. It only opens a card, and nothing changes until the user confirms there.".to_string(),
        "- Shell execution (run_command / Bash) is blocked in side chat; use only direct read-only file-read or search tools (such as read_file, Grep, Glob, or search_web) and the context below.".to_string(),
        "- Keep answers crisp, direct, and grounded in the repository and current task state.".to_string(),
    ];

    if let Some(domain_map) = domain_context::format_project_domain_context(
        &state.db,
        chat.project_id.as_deref(),
        DomainContextDetail::Compact,
    ) {
        sections.push(String::new());
        sections.push(domain_map);
    }

    let thread_ctx = build_attached_threads_context_block(state, &chat.context_items).await;
    if !thread_ctx.is_empty() {
        sections.push(String::new());
        sections.push(thread_ctx);
    }

    if let Some(ext_ctx) = format_external_context_items(&chat.context_items) {
        sections.push(String::new());
        sections.push(ext_ctx);
    }

    if let Some(tasks_summary) = format_open_tasks_summary(&state.db) {
        sections.push(String::new());
        sections.push(tasks_summary);
    }

    if let Some(transcript) = format_prior_transcript(prior_messages) {
        sections.push(String::new());
        sections.push(transcript);
    }

    sections.push(String::new());
    sections.push(build_thread_proposal_context_block(&state.db, true));

    sections.join("\n")
}

/// why: the app quit or pressed Stop, so what was written is kept and says it is partial. The note
/// leads because a partial reply may end inside an open code block.
pub(super) fn cut_off(reply: &str) -> String {
    match reply.trim() {
        "" => String::new(),
        partial => format!("_This reply was interrupted before it finished._\n\n{partial}"),
    }
}

#[inline(never)]
pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/orchestrator/side-chats",
            get(api_list_side_chats).post(api_create_side_chat),
        )
        .route(
            "/api/orchestrator/side-chats/{chat_id}",
            patch(api_patch_side_chat),
        )
        .route(
            "/api/orchestrator/side-chats/{chat_id}/stream",
            post(api_stream_side_chat),
        )
        .route(
            "/api/orchestrator/side-chats/{chat_id}/discard",
            post(api_discard_side_chat),
        )
}

pub(super) fn list_for_snapshot(db: &Database) -> Vec<OrchStandaloneChat> {
    store::list_standalone_chats(db)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|chat| hydrate_messages(db, chat).ok())
        .collect()
}

pub(super) async fn api_list_side_chats(State(state): State<AppState>) -> Response {
    let chats = match store::list_standalone_chats(&state.db) {
        Ok(list) => list,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let mut out = Vec::with_capacity(chats.len());
    for chat in chats {
        match hydrate_messages(&state.db, chat) {
            Ok(hydrated) => out.push(hydrated),
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        }
    }
    Json(json!({ "side_chats": out })).into_response()
}

pub(super) async fn api_create_side_chat(State(state): State<AppState>, body: Bytes) -> Response {
    let parsed: CreateStandaloneChatBody = if body.iter().all(|b| b.is_ascii_whitespace()) {
        CreateStandaloneChatBody::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(b) => b,
            Err(e) => return err_resp(StatusCode::BAD_REQUEST, format!("Invalid JSON body: {e}")),
        }
    };

    for seed in &parsed.seed_messages {
        if !matches!(seed.role.as_str(), "user" | "assistant") {
            return err_resp(
                StatusCode::BAD_REQUEST,
                format!(
                    "Invalid seed message role '{}': expected 'user' or 'assistant'",
                    seed.role
                ),
            );
        }
    }

    let result = (|| -> Result<OrchStandaloneChat, ApiError> {
        let title = derive_title(parsed.title.as_deref(), &parsed.seed_messages);
        let created = store::create_standalone_chat(
            &state.db,
            CreateOrchStandaloneChatParams {
                project_id: parsed.project_id.as_deref(),
                title: &title,
                model_override: parsed.model_override.as_deref(),
                context_items: &parsed.context_items,
            },
        )
        .map_err(internal)?;

        for seed in &parsed.seed_messages {
            store::add_standalone_chat_message(
                &state.db,
                &created.id,
                &seed.role,
                &seed.content,
                &seed.attachments,
                &[],
                &[],
                &seed.artifact_ids,
            )
            .map_err(internal)?;
        }

        let hydrated = hydrate_messages(&state.db, created).map_err(internal)?;
        state.orchestrator.publish_event(
            &state,
            OrchEvent::StandaloneChatUpdated {
                side_chat: Box::new(hydrated.clone()),
            },
        );
        Ok(hydrated)
    })();

    respond(result.map(|side_chat| Json(json!({ "side_chat": side_chat }))))
}

pub(super) async fn api_patch_side_chat(
    State(state): State<AppState>,
    Path(chat_id): Path<String>,
    Json(body): Json<PatchStandaloneChatBody>,
) -> Response {
    let existing = match load_chat(&state.db, &chat_id) {
        Ok(c) => c,
        Err((status, msg)) => return err_resp(status, msg),
    };
    if let Some(ref next_status) = body.status {
        if !matches!(next_status.as_str(), "open" | "archived" | "discarded") {
            return err_resp(
                StatusCode::BAD_REQUEST,
                format!(
                    "Invalid status '{next_status}': expected 'open', 'archived', or 'discarded'"
                ),
            );
        }
    }
    let prev_project = existing.project_id.clone();
    let prev_model = existing.model_override.clone();
    let prev_status = existing.status.clone();

    let project_patch = body.project_id.as_ref().map(|p| p.as_deref());
    let model_patch = body.model_override.as_ref().map(|m| m.as_deref());

    let updated = match store::update_standalone_chat(
        &state.db,
        &existing.id,
        body.title.as_deref(),
        project_patch,
        model_patch,
    ) {
        Ok(Some(c)) => c,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Standalone chat not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    if let Some(ref next_status) = body.status {
        if next_status != &prev_status {
            if let Err(e) = store::set_standalone_chat_status(&state.db, &existing.id, next_status) {
                return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
            }
            if next_status != "open" {
                if let Some((_, cancel_tx)) = ACTIVE_STREAMS.lock().await.remove(&chat_id) {
                    let _ = cancel_tx.send(());
                }
                let session_id = standalone_chat_session_id(&chat_id);
                let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
            }
        }
    }

    if updated.project_id != prev_project || updated.model_override != prev_model {
        let session_id = standalone_chat_session_id(&chat_id);
        let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
    }

    let updated = match load_chat(&state.db, &existing.id) {
        Ok(c) => c,
        Err((status, msg)) => return err_resp(status, msg),
    };
    state.orchestrator.publish_event(
        &state,
        OrchEvent::StandaloneChatUpdated {
            side_chat: Box::new(updated.clone()),
        },
    );
    Json(json!({ "side_chat": updated })).into_response()
}

pub(super) async fn api_stream_side_chat(
    State(state): State<AppState>,
    Path(chat_id): Path<String>,
    Json(body): Json<StreamStandaloneChatBody>,
) -> Response {
    let mut chat = match load_chat(&state.db, &chat_id) {
        Ok(c) => c,
        Err((status, msg)) => return err_resp(status, msg),
    };
    if chat.status != "open" {
        return err_resp(
            StatusCode::CONFLICT,
            format!("Standalone chat '{chat_id}' is already {}", chat.status),
        );
    }

    let content = body.content.trim().to_string();
    let retry_user = body
        .retry
        .then(|| chat.messages.last().filter(|m| m.role == "user").cloned())
        .flatten();
    if retry_user.is_none() && content.is_empty() && body.attachments.is_empty() {
        return err_resp(StatusCode::BAD_REQUEST, "content or attachments is required");
    }

    let mut chat_changed = false;
    if let Some(requested_override) = body.model_override {
        let prev = chat.model_override.clone();
        if let Ok(Some(updated)) = store::update_standalone_chat(
            &state.db,
            &chat.id,
            None,
            None,
            Some(requested_override.as_deref()),
        ) {
            if updated.model_override != prev {
                let session_id = standalone_chat_session_id(&chat_id);
                let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
                chat.model_override = updated.model_override;
                chat_changed = true;
            }
        }
    }

    let prior_messages = if retry_user.is_some() {
        chat.messages[..chat.messages.len().saturating_sub(1)].to_vec()
    } else {
        chat.messages.clone()
    };

    if retry_user.is_none() && chat.title == DEFAULT_TITLE && !content.is_empty() {
        let derived = compact_single_line(&content, MAX_SIDE_CHAT_TITLE_CHARS);
        if !derived.is_empty() {
            if let Ok(Some(updated)) =
                store::update_standalone_chat(&state.db, &chat.id, Some(&derived), None, None)
            {
                chat.title = updated.title;
                chat_changed = true;
            }
        }
    }

    let user_msg = match retry_user {
        Some(existing) => {
            let session_id = standalone_chat_session_id(&chat_id);
            let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
            existing
        }
        None => match store::add_standalone_chat_message(
            &state.db,
            &chat_id,
            "user",
            &content,
            &body.attachments,
            &[],
            &[],
            &[],
        ) {
            Ok(m) => m,
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        },
    };

    if chat_changed {
        if let Ok(hydrated) = load_chat(&state.db, &chat_id) {
            state.orchestrator.publish_event(
                &state,
                OrchEvent::StandaloneChatUpdated {
                    side_chat: Box::new(hydrated),
                },
            );
        }
    }

    let session_id = standalone_chat_session_id(&chat_id);
    let stored_history = store::list_standalone_chat_messages(&state.db, &chat_id).unwrap_or_default();
    let (agent_id, model) =
        resolve_standalone_chat_target(&state.db, chat.model_override.as_deref());
    let history = standalone_messages_to_history(&session_id, &model, stored_history);
    let settings = read_only_settings(&state);
    let context_block = build_standalone_context_block(&state, &chat, &prior_messages).await;
    let (project, workspace_override) = resolve_workspace(&state, chat.project_id.as_deref());

    let (sse_tx, sse_rx) = mpsc::channel::<Result<Event, Infallible>>(128);
    let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
    let stream_id = Uuid::new_v4().to_string();
    {
        let mut active = ACTIVE_STREAMS.lock().await;
        if let Some((_, prev_tx)) = active.insert(chat_id.clone(), (stream_id.clone(), cancel_tx)) {
            let _ = prev_tx.send(());
        }
    }

    let state_clone = state.clone();
    let chat_id_clone = chat_id.clone();
    let fallback_project_id = chat.project_id.clone();

    tokio::spawn(async move {
        emit_sse(
            &sse_tx,
            "user_message",
            json!({ "message": user_msg }).to_string(),
        )
        .await;

        let (acp_tx, mut acp_rx) = mpsc::channel::<AcpStreamEvent>(128);
        let session_id_for_evict = session_id.clone();
        let turn_req = AcpTurnRequest {
            chat_id: session_id,
            agent_id,
            model: Some(model),
            project,
            workspace_override,
            branch: None,
            extra_dirs: Vec::new(),
            history,
            context_block,
            settings,
            attachments_dir: state_clone.db.attachments_dir.clone(),
            env_overrides: Default::default(),
        };

        let _turn = state_clone.orchestrator.begin_local_turn().await;
        let acp_mgr = state_clone.acp_manager.clone();
        let turn_handle =
            tokio::spawn(async move { acp_mgr.stream_turn(turn_req, acp_tx, cancel_rx).await });

        let mut client_cancelled = false;
        let mut proposal_scanner = ThreadProposalScanner::default();
        let mut pending_proposals: Vec<ParsedProposal> = Vec::new();
        let mut raw_accumulated = String::new();
        let mut thoughts: Vec<String> = Vec::new();
        let mut tool_calls: Vec<ToolCallRecord> = Vec::new();
        let mut stream_err: Option<String> = None;

        loop {
            tokio::select! {
                _ = sse_tx.closed() => {
                    client_cancelled = true;
                    let mut active = ACTIVE_STREAMS.lock().await;
                    if active.get(&chat_id_clone).is_some_and(|(id, _)| id == &stream_id) {
                        if let Some((_, tx)) = active.remove(&chat_id_clone) {
                            let _ = tx.send(());
                        }
                    }
                    break;
                }
                maybe_ev = acp_rx.recv() => {
                    let Some(ev) = maybe_ev else { break; };
                    match ev {
                        AcpStreamEvent::Delta(chunk) => {
                            raw_accumulated.push_str(&chunk);
                            for scan_ev in proposal_scanner.push(&chunk) {
                                match scan_ev {
                                    ProposalScanEvent::Text(text) => {
                                        emit_sse(&sse_tx, "delta", json!({ "text": text }).to_string()).await;
                                    }
                                    ProposalScanEvent::Block { kind, raw } => {
                                        if let Some(parsed) = parse_proposal_block(kind, &raw) {
                                            pending_proposals.push(parsed);
                                        }
                                    }
                                }
                            }
                        }
                        AcpStreamEvent::Thought(text) => {
                            thoughts.push(text.clone());
                            emit_sse(&sse_tx, "thought", json!({ "text": text }).to_string()).await;
                        }
                        AcpStreamEvent::ToolCall(tc) => {
                            upsert_tool_call(&mut tool_calls, tc.clone());
                            emit_sse(&sse_tx, "tool_call", json!({ "tool_call": tc }).to_string()).await;
                        }
                        AcpStreamEvent::Error(err) => {
                            stream_err = Some(err);
                        }
                        AcpStreamEvent::Plan(_) | AcpStreamEvent::Usage(_) => {}
                    }
                }
            }
        }

        {
            let mut active = ACTIVE_STREAMS.lock().await;
            if active.get(&chat_id_clone).is_some_and(|(id, _)| id == &stream_id) {
                active.remove(&chat_id_clone);
            }
        }

        let join_res = turn_handle.await;

        for scan_ev in proposal_scanner.finish() {
            if let ProposalScanEvent::Text(text) = scan_ev {
                emit_sse(&sse_tx, "delta", json!({ "text": text }).to_string()).await;
            }
        }

        if stream_err.is_none() {
            match join_res {
                Ok(Ok(())) => {}
                Ok(Err(e)) => stream_err = Some(e),
                Err(e) => stream_err = Some(format!("Standalone chat turn aborted: {e}")),
            }
        }

        let mut cleaned = strip_thread_proposals(&raw_accumulated);
        if client_cancelled {
            cleaned = cut_off(&cleaned);
        }
        let should_save = !cleaned.is_empty() || !pending_proposals.is_empty();
        if should_save {
            match store::add_standalone_chat_message(
                &state_clone.db,
                &chat_id_clone,
                "assistant",
                &cleaned,
                &[],
                &thoughts,
                &tool_calls,
                &[],
            ) {
                Ok(mut saved_msg) => {
                    if !pending_proposals.is_empty() {
                        let persisted = persist_parsed_proposals(
                            &state_clone,
                            "standalone",
                            &chat_id_clone,
                            &saved_msg.id,
                            fallback_project_id.as_deref(),
                            pending_proposals,
                        );
                        for proposal in &persisted {
                            emit_sse(
                                &sse_tx,
                                "thread_proposal",
                                json!({ "proposal": proposal }).to_string(),
                            )
                            .await;
                        }
                        saved_msg.thread_proposals = persisted;
                    }
                    let updated_chat = load_chat(&state_clone.db, &chat_id_clone).ok();
                    if let Some(ref updated) = updated_chat {
                        state_clone.orchestrator.publish_event(
                            &state_clone,
                            OrchEvent::StandaloneChatUpdated {
                                side_chat: Box::new(updated.clone()),
                            },
                        );
                    }
                    emit_sse(
                        &sse_tx,
                        "done",
                        json!({
                            "message": saved_msg,
                            "side_chat": updated_chat,
                        })
                        .to_string(),
                    )
                    .await;
                }
                Err(e) => {
                    emit_sse(&sse_tx, "error", json!({ "error": e }).to_string()).await;
                }
            }
        } else if !client_cancelled {
            let _ = state_clone
                .acp_manager
                .evict_chat_sessions(&session_id_for_evict)
                .await;
            let err = stream_err
                .unwrap_or_else(|| "The agent returned no answer. Try again.".to_string());
            emit_sse(&sse_tx, "error", json!({ "error": err }).to_string()).await;
        }
    });

    Sse::new(ReceiverStream::new(sse_rx))
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response()
}

pub(super) async fn api_discard_side_chat(
    State(state): State<AppState>,
    Path(chat_id): Path<String>,
) -> Response {
    if let Err((status, msg)) = load_chat(&state.db, &chat_id) {
        return err_resp(status, msg);
    }
    if let Err(e) = store::set_standalone_chat_status(&state.db, &chat_id, "discarded") {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    if let Some((_, cancel_tx)) = ACTIVE_STREAMS.lock().await.remove(&chat_id) {
        let _ = cancel_tx.send(());
    }
    let session_id = standalone_chat_session_id(&chat_id);
    let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
    let updated = match load_chat(&state.db, &chat_id) {
        Ok(c) => c,
        Err((status, msg)) => return err_resp(status, msg),
    };
    state.orchestrator.publish_event(
        &state,
        OrchEvent::StandaloneChatUpdated {
            side_chat: Box::new(updated.clone()),
        },
    );
    Json(json!({ "side_chat": updated })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_app::build_router;
    use crate::runtime::acp_manager::is_decision_chat_id;
    use crate::runtime::agent_registry::AgentRegistry;
    use serde_json::Value;
    use tokio::net::TcpListener;

    async fn spawn_test_server() -> (String, AppState, PathBuf) {
        let tmp = std::env::temp_dir().join(format!("roger-schat-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Database::open(&tmp).unwrap();
        let agents = AgentRegistry::open(&tmp).unwrap();
        // why: an unregistered "mock" agent falls back to the real `agy` CLI.
        agents.register_fast_mock();
        let state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);
        let app = build_router(state.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), state, tmp)
    }

    #[test]
    fn standalone_chat_store_crud_and_ordering() {
        let tmp = std::env::temp_dir().join(format!("roger-schat-store-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Database::open(&tmp).unwrap();

        let c1 = store::create_standalone_chat(
            &db,
            CreateOrchStandaloneChatParams {
                project_id: None,
                title: "First",
                model_override: None,
                context_items: &[],
            },
        )
        .unwrap();
        let c2 = store::create_standalone_chat(
            &db,
            CreateOrchStandaloneChatParams {
                project_id: None,
                title: "Second",
                model_override: Some("fast"),
                context_items: &[],
            },
        )
        .unwrap();
        assert_eq!(c1.position, 0);
        assert_eq!(c2.position, 1);
        assert_eq!(c1.scope, "standalone");
        assert!(c1.task_id.is_none());
        assert!(c1.decision_id.is_none());
        assert!(c1.artifact_id.is_none());
        assert!(standalone_chat_session_id(&c1.id).starts_with("schat_"));

        let listed = store::list_standalone_chats(&db).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, c1.id);
        assert_eq!(listed[1].id, c2.id);

        let updated = store::update_standalone_chat(
            &db,
            &c2.id,
            Some("Renamed"),
            None,
            Some(None),
        )
        .unwrap()
        .unwrap();
        assert_eq!(updated.title, "Renamed");
        assert_eq!(updated.model_override, None);

        store::set_standalone_chat_status(&db, &c1.id, "discarded").unwrap();
        let remaining = store::list_standalone_chats(&db).unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].id, c2.id);

        assert!(is_decision_chat_id("schat_test"));
        assert!(is_decision_chat_id(&standalone_chat_session_id(&c2.id)));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn standalone_chat_http_seed_snapshot_patch_and_discard() {
        let (base, _state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        let created: Value = client
            .post(format!("{base}/api/orchestrator/side-chats"))
            .json(&json!({
                "context_items": [
                    {
                        "id": "ctx_1",
                        "kind": "custom",
                        "ref_id": "ref_1",
                        "title": "Launcher note",
                        "snippet": "Check standalone chat behavior"
                    }
                ],
                "seed_messages": [
                    {
                        "role": "user",
                        "content": "What is running right now?"
                    },
                    {
                        "role": "assistant",
                        "content": "Nothing active yet.",
                        "artifact_ids": ["oart_1"]
                    }
                ]
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();

        let chat = &created["side_chat"];
        let chat_id = chat["id"].as_str().unwrap().to_string();
        assert_eq!(chat["scope"], "standalone");
        assert!(chat["task_id"].is_null());
        assert!(chat["decision_id"].is_null());
        assert!(chat["artifact_id"].is_null());
        assert_eq!(chat["status"], "open");
        assert_eq!(chat["title"], "What is running right now?");
        assert_eq!(chat["context_items"].as_array().unwrap().len(), 1);
        let msgs = chat["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0]["role"], "user");
        assert_eq!(msgs[1]["role"], "assistant");
        assert_eq!(msgs[1]["artifact_ids"][0], "oart_1");

        let list: Value = client
            .get(format!("{base}/api/orchestrator/side-chats"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(list["side_chats"].as_array().unwrap().len(), 1);

        let snap: Value = client
            .get(format!("{base}/api/orchestrator"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(snap["standalone_chats"].as_array().unwrap().len(), 1);
        assert_eq!(snap["standalone_chats"][0]["id"], chat_id);

        let patched: Value = client
            .patch(format!("{base}/api/orchestrator/side-chats/{chat_id}"))
            .json(&json!({
                "title": "Status check",
                "model_override": "fast"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(patched["side_chat"]["title"], "Status check");
        assert_eq!(patched["side_chat"]["model_override"], "fast");

        let cleared: Value = client
            .patch(format!("{base}/api/orchestrator/side-chats/{chat_id}"))
            .json(&json!({
                "model_override": null
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(cleared["side_chat"]["title"], "Status check");
        assert!(cleared["side_chat"]["model_override"].is_null());

        let exact_model: Value = client
            .patch(format!("{base}/api/orchestrator/side-chats/{chat_id}"))
            .json(&json!({
                "model_override": "claude::sonnet-high"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(exact_model["side_chat"]["model_override"], "claude::sonnet-high");

        let archived: Value = client
            .patch(format!("{base}/api/orchestrator/side-chats/{chat_id}"))
            .json(&json!({
                "status": "archived"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(archived["side_chat"]["status"], "archived");

        let archived_list: Value = client
            .get(format!("{base}/api/orchestrator/side-chats"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(archived_list["side_chats"].as_array().unwrap().len(), 1);
        assert_eq!(archived_list["side_chats"][0]["status"], "archived");

        let stream_archived = client
            .post(format!("{base}/api/orchestrator/side-chats/{chat_id}/stream"))
            .json(&json!({ "content": "Should fail while archived" }))
            .send()
            .await
            .unwrap();
        assert_eq!(stream_archived.status(), StatusCode::CONFLICT);

        let bad_status = client
            .patch(format!("{base}/api/orchestrator/side-chats/{chat_id}"))
            .json(&json!({ "status": "bogus" }))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_status.status(), StatusCode::BAD_REQUEST);

        let restored: Value = client
            .patch(format!("{base}/api/orchestrator/side-chats/{chat_id}"))
            .json(&json!({
                "status": "open"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(restored["side_chat"]["status"], "open");

        let discarded: Value = client
            .post(format!("{base}/api/orchestrator/side-chats/{chat_id}/discard"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(discarded["side_chat"]["status"], "discarded");

        let after_list: Value = client
            .get(format!("{base}/api/orchestrator/side-chats"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(after_list["side_chats"].as_array().unwrap().len(), 0);

        let after_snap: Value = client
            .get(format!("{base}/api/orchestrator"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(after_snap["standalone_chats"].as_array().unwrap().len(), 0);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn standalone_chat_rejects_invalid_seed_role() {
        let (base, _state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();

        let resp = client
            .post(format!("{base}/api/orchestrator/side-chats"))
            .json(&json!({
                "seed_messages": [{ "role": "system", "content": "nope" }]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn a_reply_cut_off_by_the_client_is_saved_as_interrupted() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();
        let created: Value = client
            .post(format!("{base}/api/orchestrator/side-chats"))
            .json(&json!({ "model_override": "mock::mock-default" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let chat_id = created["side_chat"]["id"].as_str().unwrap().to_string();

        let mut response = client
            .post(format!("{base}/api/orchestrator/side-chats/{chat_id}/stream"))
            .json(&json!({ "content": "waitcancel" }))
            .send()
            .await
            .unwrap();
        let mut seen = String::new();
        while !seen.contains("Partial output before cancel") {
            let chunk = tokio::time::timeout(Duration::from_secs(30), response.chunk())
                .await
                .expect("the partial reply arrives")
                .unwrap()
                .unwrap_or_else(|| panic!("the stream closed after {seen}"));
            seen.push_str(&String::from_utf8_lossy(&chunk));
        }
        drop(response);

        let mut saved = None;
        for _ in 0..500 {
            let messages = store::list_standalone_chat_messages(&state.db, &chat_id).unwrap();
            saved = messages.into_iter().find(|message| message.role == "assistant");
            if saved.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(
            saved.expect("the partial reply is saved").content,
            "_This reply was interrupted before it finished._\n\nPartial output before cancel"
        );
        assert!(!ACTIVE_STREAMS.lock().await.contains_key(&chat_id));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn standalone_chat_retry_reuses_trailing_user_message_without_duplicating() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();
        let created: Value = client
            .post(format!("{base}/api/orchestrator/side-chats"))
            .json(&json!({
                "model_override": "mock::mock-default",
                "seed_messages": [{ "role": "user", "content": "Explain the retry path" }]
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let chat_id = created["side_chat"]["id"].as_str().unwrap().to_string();

        let sse_body = client
            .post(format!("{base}/api/orchestrator/side-chats/{chat_id}/stream"))
            .json(&json!({ "content": "", "retry": true }))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(
            sse_body.contains("event: done") && !sse_body.contains("event: error"),
            "expected retry stream to finish with done, got:\n{sse_body}"
        );

        let messages = store::list_standalone_chat_messages(&state.db, &chat_id).unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].role, "user");
        assert_eq!(messages[0].content, "Explain the retry path");
        assert_eq!(messages[1].role, "assistant");
        assert!(!messages[1].content.trim().is_empty());

        let session_id = standalone_chat_session_id(&chat_id);
        let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
