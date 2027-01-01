use super::decision_chat::{read_only_settings, upsert_tool_call};
use super::plan_side_chat::{apply_spec_edits, EditMatching, resolve_side_chat_target};
use super::routes::{
    image_content_type, read_artifact_text, resolve_artifact_file, write_safe_workspace_text,
    SafeFileError, MAX_IMAGE_READ_BYTES,
};
use super::runner::resolve_task_workspace;
use super::store::{self, CreateOrchArtifactSideChatParams, UpdateOrchArtifactParams};
use super::thread_proposals::{
    build_thread_proposal_context_block, parse_proposal_block, persist_parsed_proposals,
    strip_thread_proposals, ParsedProposal, ProposalScanEvent, ThreadProposalScanner,
};
use super::types::{
    cap_text, compact_single_line, OrchArtifact, OrchArtifactSideChat, OrchArtifactSideChatEdit,
    OrchArtifactSideChatMessage, OrchEvent, OrchPlanEdit, OrchSideChatQuote, OrchTask,
};
use crate::db::Database;
use crate::workspace::attachments::write_attachment;
use crate::state::AppState;
use crate::models::{Attachment, ChatMessage, ToolCallRecord};
use crate::runtime::acp_manager::{AcpStreamEvent, AcpTurnRequest};
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    Json,
};
use base64::Engine;
use chrono::Utc;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashSet;
use std::convert::Infallible;
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use crate::runtime::ReceiverStream;
use uuid::Uuid;

const ARTIFACT_EDIT_OPEN: &str = "<artifact-edit>";
const ARTIFACT_EDIT_CLOSE: &str = "</artifact-edit>";
const MAX_SIDE_CHAT_TITLE_CHARS: usize = 48;
const MAX_GOAL_CONTEXT_CHARS: usize = 1_600;
const MAX_ARTIFACT_CONTEXT_CHARS: usize = 30_000;
const MAX_EDIT_SUMMARY_CHARS: usize = 240;
const MAX_QUOTE_TEXT_CHARS: usize = 2_000;
const MAX_QUOTE_HTML_CHARS: usize = 600;
const MAX_FOLLOWUP_EXCHANGE_CHARS: usize = 3_000;

use super::side_chat_common::{
    conflict, deserialize_optional_nullable, emit_sse, err_resp, internal, not_found, respond,
    strip_tagged_edits, ApiError, EditTagScanner, ScannerEvent,
};

pub(super) fn artifact_side_chat_session_id(artifact_id: &str, chat_id: &str) -> String {
    format!("aschat_{artifact_id}__{chat_id}")
}

fn lock_key(artifact_id: &str) -> String {
    format!("art:{artifact_id}")
}

fn is_editable_artifact_kind(kind: &str) -> bool {
    matches!(
        kind,
        "spec" | "doc" | "design" | "mockup" | "mermaid" | "script"
    )
}

#[derive(Debug, Deserialize, Default)]
pub struct CreateArtifactSideChatBody {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub anchor_kind: Option<String>,
    #[serde(default)]
    pub anchor: Option<OrchSideChatQuote>,
}

#[derive(Debug, Deserialize, Default)]
pub struct PatchArtifactSideChatBody {
    #[serde(default, deserialize_with = "deserialize_optional_nullable")]
    pub model_override: Option<Option<String>>,
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
pub struct ApplyArtifactSideChatBody {
    #[serde(default)]
    pub edit_id: Option<String>,
    #[serde(default)]
    pub keep_open: bool,
}

#[derive(Debug, Deserialize)]
pub struct StreamArtifactSideChatBody {
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub quotes: Vec<OrchSideChatQuote>,
    #[serde(default, deserialize_with = "deserialize_optional_nullable")]
    pub model_override: Option<Option<String>>,
    #[serde(default)]
    pub retry: bool,
}

#[derive(Debug, Deserialize, Default)]
pub struct UndoArtifactSideChatEditBody {
    #[serde(default)]
    pub undone: Option<bool>,
}

#[derive(Debug, Deserialize, Default)]
pub struct SendArtifactSideChatToThreadBody {
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ParsedArtifactEdit {
    #[serde(default)]
    summary: String,
    #[serde(default)]
    content_edits: Vec<OrchPlanEdit>,
}

#[derive(Debug)]
pub(super) struct ArtifactEditScanner(EditTagScanner);

impl Default for ArtifactEditScanner {
    fn default() -> Self {
        Self(EditTagScanner::new(ARTIFACT_EDIT_OPEN, ARTIFACT_EDIT_CLOSE))
    }
}

impl ArtifactEditScanner {
    pub(super) fn push(&mut self, chunk: &str) -> Vec<ScannerEvent> {
        self.0.push(chunk)
    }

    pub(super) fn finish(self) -> Vec<ScannerEvent> {
        self.0.finish()
    }
}

fn parse_artifact_edit_block(raw: &str) -> Option<ParsedArtifactEdit> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .map(|rest| rest.strip_suffix("```").unwrap_or(rest).trim())
        .unwrap_or(trimmed);
    let mut parsed: ParsedArtifactEdit = serde_json::from_str(inner).ok()?;
    parsed
        .content_edits
        .retain(|e| !e.before.is_empty() || !e.after.is_empty());
    if parsed.content_edits.is_empty() {
        return None;
    }
    parsed.summary = cap_text(&parsed.summary, MAX_EDIT_SUMMARY_CHARS);
    Some(parsed)
}

pub(super) fn strip_artifact_edits(content: &str) -> String {
    strip_tagged_edits(content, ARTIFACT_EDIT_OPEN, ARTIFACT_EDIT_CLOSE)
}

struct RecomputedArtifactBranch {
    draft_content: Option<String>,
    conflict_note: Option<String>,
}

fn recompute_artifact_branch(
    base_content: Option<&str>,
    edits: &[OrchArtifactSideChatEdit],
) -> RecomputedArtifactBranch {
    let active: Vec<&OrchArtifactSideChatEdit> = edits
        .iter()
        .filter(|e| !e.undone && e.applied_at.is_none())
        .collect();
    if active.is_empty() {
        return RecomputedArtifactBranch {
            draft_content: None,
            conflict_note: None,
        };
    }

    let content_edits: Vec<OrchPlanEdit> = active
        .iter()
        .flat_map(|e| e.content_edits.iter().cloned())
        .collect();
    if content_edits.is_empty() {
        return RecomputedArtifactBranch {
            draft_content: None,
            conflict_note: None,
        };
    }

    let base_text = base_content.unwrap_or("");
    let (next_content, warnings) = apply_spec_edits(base_text, &content_edits, EditMatching::Exact);
    let draft_content = (next_content != base_text).then_some(next_content);
    let conflict_note = (!warnings.is_empty()).then(|| warnings.join("; "));
    RecomputedArtifactBranch {
        draft_content,
        conflict_note,
    }
}

fn with_clean_messages(
    db: &Database,
    mut side_chat: OrchArtifactSideChat,
) -> Result<OrchArtifactSideChat, String> {
    side_chat.messages = store::list_artifact_side_chat_messages(db, &side_chat.id)?;
    for message in &mut side_chat.messages {
        if message.role == "assistant" {
            message.content = strip_thread_proposals(&strip_artifact_edits(&message.content));
        }
    }
    Ok(side_chat)
}

fn load_side_chat(
    db: &Database,
    artifact_id: &str,
    chat_id: &str,
) -> Result<OrchArtifactSideChat, ApiError> {
    let side_chat = store::get_artifact_side_chat(db, chat_id)
        .map_err(internal)?
        .filter(|c| c.artifact_id == artifact_id)
        .ok_or_else(|| not_found(format!("Side chat '{chat_id}' not found")))?;
    with_clean_messages(db, side_chat).map_err(internal)
}

fn load_artifact_and_task(
    db: &Database,
    artifact_id: &str,
) -> Result<(OrchArtifact, OrchTask), ApiError> {
    let artifact = store::get_artifact(db, artifact_id)
        .map_err(internal)?
        .ok_or_else(|| not_found(format!("Artifact '{artifact_id}' not found")))?;
    let task = store::get_task(db, &artifact.task_id)
        .map_err(internal)?
        .ok_or_else(|| not_found(format!("Task '{}' not found", artifact.task_id)))?;
    Ok((artifact, task))
}

fn derive_title(
    explicit: Option<&str>,
    anchor: Option<&OrchSideChatQuote>,
    artifact: &OrchArtifact,
) -> String {
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        let compact = compact_single_line(raw, MAX_SIDE_CHAT_TITLE_CHARS);
        if !compact.is_empty() {
            return compact;
        }
    }
    if let Some(q) = anchor {
        for candidate in [
            Some(q.label.as_str()),
            q.element_label.as_deref(),
            q.text.as_deref(),
            q.selector.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            let trimmed = candidate.trim_start_matches(|c: char| !c.is_alphanumeric());
            let compact = compact_single_line(
                if trimmed.is_empty() {
                    candidate
                } else {
                    trimmed
                },
                MAX_SIDE_CHAT_TITLE_CHARS,
            );
            if !compact.is_empty() {
                return compact;
            }
        }
    }
    let compact = compact_single_line(&artifact.title, MAX_SIDE_CHAT_TITLE_CHARS);
    if compact.is_empty() {
        "Side chat".to_string()
    } else {
        compact
    }
}

fn resolve_base_artifact_content(
    state: &AppState,
    task: &OrchTask,
    artifact: &OrchArtifact,
) -> Option<String> {
    if artifact.kind == "image" || artifact.kind == "video" {
        return None;
    }
    if let Some(content) = artifact.content.as_deref().filter(|s| !s.trim().is_empty()) {
        return Some(content.to_string());
    }
    artifact
        .path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|path| {
            read_artifact_text(state, task, artifact, path)
                .ok()
                .map(|res| res.content)
                .filter(|s| !s.trim().is_empty())
        })
}

fn ext_for_image_mime(mime: &str) -> &'static str {
    match mime.to_ascii_lowercase().as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        _ => "png",
    }
}

async fn load_image_artifact_attachment(
    state: &AppState,
    task: &OrchTask,
    artifact: &OrchArtifact,
) -> Option<Attachment> {
    if let Some(content) = artifact.content.as_deref().map(str::trim) {
        if let Some(rest) = content.strip_prefix("data:") {
            if let Some((meta, b64)) = rest.split_once(";base64,") {
                let mime = meta.trim();
                if mime.starts_with("image/") {
                    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64.trim()) {
                        if !bytes.is_empty() && (bytes.len() as u64) <= MAX_IMAGE_READ_BYTES {
                            let ext = ext_for_image_mime(mime);
                            let name = format!("artifact-{}.{ext}", artifact.id);
                            return write_attachment(
                                &state.db.attachments_dir,
                                name,
                                mime.to_string(),
                                &bytes,
                            )
                            .await
                            .ok();
                        }
                    }
                }
            }
        }
    }

    let path = artifact
        .path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let (resolved, _) = resolve_artifact_file(state, task, artifact, path).ok()?;
    let mime = image_content_type(&resolved)?;
    let meta = std::fs::metadata(&resolved).ok()?;
    if meta.len() > MAX_IMAGE_READ_BYTES {
        return None;
    }
    let bytes = std::fs::read(&resolved).ok()?;
    let name = resolved
        .file_name()
        .and_then(|n| n.to_str())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("artifact-{}.{}", artifact.id, ext_for_image_mime(mime)));
    write_attachment(&state.db.attachments_dir, name, mime.to_string(), &bytes)
        .await
        .ok()
}

fn format_quote(q: &OrchSideChatQuote) -> String {
    let mut lines = Vec::new();
    let label = q.label.trim();
    let heading = if label.is_empty() {
        q.kind.as_str()
    } else {
        label
    };
    lines.push(format!("- [{}] {}", q.kind, heading));
    if let Some(sec) = q
        .section_heading
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        lines.push(format!("  - Section: {sec}"));
    }
    if let Some(el) = q
        .element_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        lines.push(format!("  - Element: {el}"));
    }
    if let Some(sel) = q
        .selector
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        lines.push(format!("  - Selector: `{sel}`"));
    }
    if let Some(variant) = q
        .variant_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        lines.push(format!("  - Variant: `{variant}`"));
    }
    if let Some(viewport) = q
        .viewport
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        lines.push(format!("  - Viewport: `{viewport}`"));
    }
    if let (Some(x), Some(y)) = (q.x_pct, q.y_pct) {
        lines.push(format!("  - Coordinates: ({x:.1}%, {y:.1}%)"));
    }
    if let Some(text) = q.text.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(format!(
            "  - Text: {}",
            cap_text(text, MAX_QUOTE_TEXT_CHARS)
        ));
    }
    if let Some(html) = q
        .html_snippet
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        lines.push(format!(
            "  - HTML: `{}`",
            cap_text(html, MAX_QUOTE_HTML_CHARS)
        ));
    }
    lines.join("\n")
}

fn format_message_with_quotes(content: &str, quotes: &[OrchSideChatQuote]) -> String {
    if quotes.is_empty() {
        return content.to_string();
    }
    let formatted_quotes = quotes
        .iter()
        .map(format_quote)
        .collect::<Vec<_>>()
        .join("\n");
    if content.trim().is_empty() {
        format!("Quoted references:\n{formatted_quotes}")
    } else {
        format!("Quoted references:\n{formatted_quotes}\n\n{content}")
    }
}

fn artifact_chat_messages_to_history(
    session_id: &str,
    model: &str,
    messages: Vec<OrchArtifactSideChatMessage>,
    auto_image_attachment: Option<Attachment>,
) -> Vec<ChatMessage> {
    let last_user_idx = messages.iter().rposition(|m| m.role == "user");
    messages
        .into_iter()
        .enumerate()
        .map(|(idx, m)| {
            let mut attachments = m.attachments;
            if Some(idx) == last_user_idx {
                if let Some(ref auto_att) = auto_image_attachment {
                    attachments.push(auto_att.clone());
                }
            }
            let content = if m.role == "user" {
                format_message_with_quotes(&m.content, &m.quotes)
            } else {
                strip_thread_proposals(&strip_artifact_edits(&m.content))
            };
            ChatMessage {
                id: m.id,
                chat_id: session_id.to_string(),
                role: m.role.clone(),
                content,
                model: (m.role == "assistant").then(|| model.to_string()),
                attachments,
                thoughts: m.thoughts,
                tool_calls: m.tool_calls,
                plan: Vec::new(),
                context_items: Vec::new(),
                hidden: false,
                created_at: m.created_at,
            }
        })
        .collect()
}

fn build_side_chat_context_block(
    task: &OrchTask,
    artifact: &OrchArtifact,
    side_chat: &OrchArtifactSideChat,
    effective_content: Option<&str>,
) -> String {
    let mut sections = vec![
        "## Artifact Side Chat (Strictly Read-Only)".to_string(),
        "You are in a focused side chat tab anchored to an artifact in Roger.".to_string(),
        "STRICT RULES:".to_string(),
        "- Stay STRICTLY read-only on repository files: NEVER edit files, create files, or run shell commands.".to_string(),
        "- Shell execution (run_command / Bash) is blocked in side chat; use only direct read-only file-read or search tools (such as read_file, Grep, Glob, or search_web) and the artifact context below.".to_string(),
        "- Keep answers crisp, direct, and grounded in this artifact and the codebase.".to_string(),
        String::new(),
        format!("### Owning Thread: {}", task.title),
        format!("Status: {}", task.status.as_str()),
    ];
    if !task.goal.trim().is_empty() {
        sections.push(format!(
            "Goal: {}",
            cap_text(&task.goal, MAX_GOAL_CONTEXT_CHARS)
        ));
    }

    sections.push(String::new());
    sections.push(format!("### Artifact: {} ({})", artifact.title, artifact.kind));
    sections.push(format!("ID: `{}`", artifact.id));
    sections.push(format!("Version: v{}", artifact.version.max(1)));
    if let Some(path) = artifact
        .path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        sections.push(format!("Path: `{path}`"));
    }

    if let Some(ref anchor) = side_chat.anchor {
        sections.push(String::new());
        sections.push(format!("### Anchor ({})", side_chat.anchor_kind));
        sections.push(format_quote(anchor));
    }

    sections.push(String::new());
    match artifact.kind.as_str() {
        "image" => {
            sections.push("### Image Artifact".to_string());
            sections.push("The image artifact is attached on the first turn when available. Inspect it directly and ground your answer in what is visible and the codebase.".to_string());
            if !artifact.metadata.is_null() && artifact.metadata.as_object().is_some_and(|m| !m.is_empty()) {
                sections.push(format!(
                    "Metadata: `{}`",
                    cap_text(&artifact.metadata.to_string(), 1_500)
                ));
            }
        }
        "video" => {
            sections.push("### Video Artifact".to_string());
            sections.push("Raw video bytes are not streamed to this chat. Ground your answers in the artifact path, available metadata, captions, and the codebase.".to_string());
            if !artifact.metadata.is_null() && artifact.metadata.as_object().is_some_and(|m| !m.is_empty()) {
                sections.push(format!(
                    "Metadata: `{}`",
                    cap_text(&artifact.metadata.to_string(), 2_500)
                ));
            }
        }
        _ => {
            sections.push("### Effective Artifact Content".to_string());
            if let Some(text) = effective_content.map(str::trim).filter(|s| !s.is_empty()) {
                sections.push(cap_text(text, MAX_ARTIFACT_CONTEXT_CHARS));
            } else {
                sections.push("(No text content attached)".to_string());
            }
            if is_editable_artifact_kind(&artifact.kind) {
                sections.push(String::new());
                sections.push(
                    r#"### Incremental Live Artifact Edits
Whenever the user asks for or agrees to a change to this artifact, emit small focused `<artifact-edit>` blocks inline as soon as each change is ready:
<artifact-edit>{"summary":"concise 1-line summary","content_edits":[{"section_heading":null,"before":"exact current text","after":"new text"}]}</artifact-edit>
- The block must be valid JSON: write newlines inside strings as \n and double quotes as \".
- In `content_edits`, copy `before` verbatim from the Effective Artifact Content above. Use `""` for `before` to append text, and `""` for `after` to remove text.
- `section_heading` may be null or a markdown heading when editing a markdown document.
- For pure Q&A with no artifact change, emit NO `<artifact-edit>` block."#
                        .to_string(),
                );
            }
        }
    }

    sections.join("\n")
}

pub(super) async fn stop_task_side_chats(state: &AppState, task_id: &str) {
    for chat in store::list_task_artifact_side_chats(&state.db, task_id).unwrap_or_default() {
        let session_id = artifact_side_chat_session_id(&chat.artifact_id, &chat.id);
        let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
    }
}

pub(super) async fn api_list_side_chats(
    State(state): State<AppState>,
    Path(artifact_id): Path<String>,
) -> Response {
    match store::get_artifact(&state.db, &artifact_id) {
        Ok(Some(_)) => {}
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    let chats = match store::list_artifact_side_chats(&state.db, &artifact_id) {
        Ok(list) => list,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let mut out = Vec::new();
    for chat in chats.into_iter().filter(|c| c.status != "discarded") {
        match with_clean_messages(&state.db, chat) {
            Ok(cleaned) => out.push(cleaned),
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        }
    }
    Json(json!({ "side_chats": out })).into_response()
}

pub(super) async fn api_create_side_chat(
    State(state): State<AppState>,
    Path(artifact_id): Path<String>,
    body: Bytes,
) -> Response {
    let parsed: CreateArtifactSideChatBody = if body.iter().all(|b| b.is_ascii_whitespace()) {
        CreateArtifactSideChatBody::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(b) => b,
            Err(e) => return err_resp(StatusCode::BAD_REQUEST, format!("Invalid JSON body: {e}")),
        }
    };
    let result = (|| -> Result<OrchArtifactSideChat, ApiError> {
        let (artifact, _task) = load_artifact_and_task(&state.db, &artifact_id)?;
        let anchor_kind = parsed
            .anchor_kind
            .as_deref()
            .or_else(|| parsed.anchor.as_ref().map(|a| a.kind.as_str()))
            .unwrap_or("general");
        let title = derive_title(parsed.title.as_deref(), parsed.anchor.as_ref(), &artifact);
        let created = store::create_artifact_side_chat(
            &state.db,
            CreateOrchArtifactSideChatParams {
                artifact_id: &artifact.id,
                task_id: &artifact.task_id,
                title: &title,
                anchor_kind,
                anchor: parsed.anchor.as_ref(),
            },
        )
        .map_err(internal)?;
        state.orchestrator.publish_event(
            &state,
            OrchEvent::ArtifactSideChatUpdated {
                side_chat: created.clone(),
            },
        );
        Ok(created)
    })();
    respond(result.map(|side_chat| Json(json!({ "side_chat": side_chat }))))
}

pub(super) async fn api_patch_side_chat(
    State(state): State<AppState>,
    Path((artifact_id, chat_id)): Path<(String, String)>,
    Json(body): Json<PatchArtifactSideChatBody>,
) -> Response {
    let existing = match load_side_chat(&state.db, &artifact_id, &chat_id) {
        Ok(c) => c,
        Err((status, msg)) => return err_resp(status, msg),
    };
    let prev_model = existing.model_override.clone();
    if let Some(ref next_status) = body.status {
        let normalized = next_status.trim().to_ascii_lowercase();
        if !matches!(normalized.as_str(), "open" | "resolved") {
            return err_resp(
                StatusCode::BAD_REQUEST,
                format!("Unsupported status '{next_status}'; expected 'open' or 'resolved'"),
            );
        }
        if let Err(e) = store::set_artifact_side_chat_status(&state.db, &existing.id, &normalized) {
            return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
        }
    }
    if let Some(requested_model) = body.model_override {
        let updated_model = match store::update_artifact_side_chat_model(
            &state.db,
            &existing.id,
            requested_model.as_deref(),
        ) {
            Ok(Some(c)) => c,
            Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Side chat not found"),
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        };
        if updated_model.model_override != prev_model {
            let session_id = artifact_side_chat_session_id(&artifact_id, &chat_id);
            let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
        }
    }
    let updated = match load_side_chat(&state.db, &artifact_id, &chat_id) {
        Ok(c) => c,
        Err((status, msg)) => return err_resp(status, msg),
    };
    state.orchestrator.publish_event(
        &state,
        OrchEvent::ArtifactSideChatUpdated {
            side_chat: updated.clone(),
        },
    );
    Json(json!({ "side_chat": updated })).into_response()
}

async fn apply_live_edit_block(
    state: &AppState,
    artifact_id: &str,
    chat_id: &str,
    task: &OrchTask,
    parsed: ParsedArtifactEdit,
) -> Option<(OrchArtifactSideChatEdit, OrchArtifactSideChat)> {
    let lock = state
        .orchestrator
        .plan_reply_lock_for(&lock_key(artifact_id))
        .await;
    let _guard = lock.lock().await;
    let artifact = store::get_artifact(&state.db, artifact_id).ok().flatten()?;
    if !is_editable_artifact_kind(&artifact.kind) {
        return None;
    }
    let mut side_chat = store::get_artifact_side_chat(&state.db, chat_id)
        .ok()
        .flatten()?;
    if side_chat.artifact_id != artifact_id || side_chat.status != "open" {
        return None;
    }
    let edit = OrchArtifactSideChatEdit {
        id: format!("asedit_{}", Uuid::new_v4()),
        summary: parsed.summary,
        content_edits: parsed.content_edits,
        undone: false,
        message_id: None,
        created_at: Utc::now().to_rfc3339(),
        applied_at: None,
        applied_revision_id: None,
    };
    side_chat.edits.push(edit.clone());
    let base_content = resolve_base_artifact_content(state, task, &artifact);
    let recomputed = recompute_artifact_branch(base_content.as_deref(), &side_chat.edits);
    let saved = store::save_artifact_side_chat_branch(
        &state.db,
        &side_chat.id,
        recomputed.draft_content.as_deref(),
        &side_chat.edits,
        recomputed.conflict_note.as_deref(),
    )
    .ok()
    .flatten()?;
    let cleaned = with_clean_messages(&state.db, saved).ok()?;
    state.orchestrator.publish_event(
        state,
        OrchEvent::ArtifactSideChatUpdated {
            side_chat: cleaned.clone(),
        },
    );
    Some((edit, cleaned))
}

pub(super) async fn api_stream_side_chat(
    State(state): State<AppState>,
    Path((artifact_id, chat_id)): Path<(String, String)>,
    Json(body): Json<StreamArtifactSideChatBody>,
) -> Response {
    let (artifact, task) = match load_artifact_and_task(&state.db, &artifact_id) {
        Ok(v) => v,
        Err((status, msg)) => return err_resp(status, msg),
    };
    let mut side_chat = match load_side_chat(&state.db, &artifact_id, &chat_id) {
        Ok(c) => c,
        Err((status, msg)) => return err_resp(status, msg),
    };
    if side_chat.status != "open" {
        return err_resp(
            StatusCode::CONFLICT,
            format!("Side chat '{chat_id}' is already {}", side_chat.status),
        );
    }
    let content = body.content.trim().to_string();
    let retry_user = body
        .retry
        .then(|| side_chat.messages.last().filter(|m| m.role == "user").cloned())
        .flatten();
    if retry_user.is_none()
        && content.is_empty()
        && body.attachments.is_empty()
        && body.quotes.is_empty()
    {
        return err_resp(
            StatusCode::BAD_REQUEST,
            "content, attachments, or quotes is required",
        );
    }

    if let Some(requested_override) = body.model_override {
        let prev = side_chat.model_override.clone();
        if let Ok(Some(updated)) = store::update_artifact_side_chat_model(
            &state.db,
            &side_chat.id,
            requested_override.as_deref(),
        ) {
            if updated.model_override != prev {
                let session_id = artifact_side_chat_session_id(&artifact_id, &chat_id);
                let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
                side_chat.model_override = updated.model_override.clone();
                if let Ok(cleaned) = with_clean_messages(&state.db, updated) {
                    state.orchestrator.publish_event(
                        &state,
                        OrchEvent::ArtifactSideChatUpdated { side_chat: cleaned },
                    );
                }
            }
        }
    }

    let has_prior_assistant = side_chat.messages.iter().any(|m| m.role == "assistant");
    let auto_image_attachment = if artifact.kind == "image" && !has_prior_assistant {
        load_image_artifact_attachment(&state, &task, &artifact).await
    } else {
        None
    };

    let user_msg = match retry_user {
        Some(existing) => {
            let session_id = artifact_side_chat_session_id(&artifact_id, &chat_id);
            let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
            existing
        }
        None => match store::add_artifact_side_chat_message(
            &state.db,
            &chat_id,
            "user",
            &content,
            &body.attachments,
            &body.quotes,
            &[],
            &[],
        ) {
            Ok(m) => m,
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        },
    };

    let session_id = artifact_side_chat_session_id(&artifact_id, &chat_id);
    let stored_history =
        store::list_artifact_side_chat_messages(&state.db, &chat_id).unwrap_or_default();
    let (agent_id, model) =
        resolve_side_chat_target(&state.db, &task, side_chat.model_override.as_deref());
    let history = artifact_chat_messages_to_history(
        &session_id,
        &model,
        stored_history,
        auto_image_attachment,
    );
    let settings = read_only_settings(&state);

    let base_content = resolve_base_artifact_content(&state, &task, &artifact);
    let effective_content = side_chat
        .draft_content
        .as_deref()
        .or(base_content.as_deref());
    let mut context_block =
        build_side_chat_context_block(&task, &artifact, &side_chat, effective_content);
    context_block.push_str("\n\n");
    context_block.push_str(&build_thread_proposal_context_block(&state.db, false));

    let project = task
        .project_id
        .as_deref()
        .and_then(|pid| state.db.get_project(pid).ok().flatten());
    let workspace_override = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);

    let (sse_tx, sse_rx) = mpsc::channel::<Result<Event, Infallible>>(128);
    let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
    let state_clone = state.clone();
    let task_clone = task.clone();
    let artifact_id_clone = artifact_id.clone();
    let chat_id_clone = chat_id.clone();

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
            branch: task_clone.branch.clone(),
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

        let mut cancel_tx_opt = Some(cancel_tx);
        let mut client_cancelled = false;
        let mut scanner = ArtifactEditScanner::default();
        let mut proposal_scanner = ThreadProposalScanner::default();
        let mut pending_proposals: Vec<ParsedProposal> = Vec::new();
        let mut raw_accumulated = String::new();
        let mut thoughts: Vec<String> = Vec::new();
        let mut tool_calls: Vec<ToolCallRecord> = Vec::new();
        let mut turn_edit_ids: HashSet<String> = HashSet::new();
        let mut stream_err: Option<String> = None;

        loop {
            tokio::select! {
                _ = sse_tx.closed() => {
                    client_cancelled = true;
                    if let Some(tx) = cancel_tx_opt.take() {
                        let _ = tx.send(());
                    }
                    break;
                }
                maybe_ev = acp_rx.recv() => {
                    let Some(ev) = maybe_ev else { break; };
                    match ev {
                        AcpStreamEvent::Delta(chunk) => {
                            raw_accumulated.push_str(&chunk);
                            for scan_ev in scanner.push(&chunk) {
                                match scan_ev {
                                    ScannerEvent::Text(text) => {
                                        for prop_ev in proposal_scanner.push(&text) {
                                            match prop_ev {
                                                ProposalScanEvent::Text(clean) => {
                                                    emit_sse(&sse_tx, "delta", json!({ "text": clean }).to_string()).await;
                                                }
                                                ProposalScanEvent::Block { kind, raw } => {
                                                    if let Some(parsed) = parse_proposal_block(kind, &raw) {
                                                        pending_proposals.push(parsed);
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    ScannerEvent::EditBlock(raw_block) => {
                                        if let Some(parsed) = parse_artifact_edit_block(&raw_block) {
                                            if let Some((edit, updated_chat)) = apply_live_edit_block(
                                                &state_clone,
                                                &artifact_id_clone,
                                                &chat_id_clone,
                                                &task_clone,
                                                parsed,
                                            ).await {
                                                turn_edit_ids.insert(edit.id.clone());
                                                emit_sse(
                                                    &sse_tx,
                                                    "live_edit",
                                                    json!({
                                                        "edit": edit,
                                                        "side_chat": updated_chat,
                                                    })
                                                    .to_string(),
                                                )
                                                .await;
                                            }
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

        let join_res = turn_handle.await;

        for scan_ev in scanner.finish() {
            if let ScannerEvent::Text(text) = scan_ev {
                for prop_ev in proposal_scanner.push(&text) {
                    match prop_ev {
                        ProposalScanEvent::Text(clean) => {
                            emit_sse(&sse_tx, "delta", json!({ "text": clean }).to_string()).await;
                        }
                        ProposalScanEvent::Block { kind, raw } => {
                            if let Some(parsed) = parse_proposal_block(kind, &raw) {
                                pending_proposals.push(parsed);
                            }
                        }
                    }
                }
            }
        }
        for prop_ev in proposal_scanner.finish() {
            if let ProposalScanEvent::Text(clean) = prop_ev {
                emit_sse(&sse_tx, "delta", json!({ "text": clean }).to_string()).await;
            }
        }

        if stream_err.is_none() {
            match join_res {
                Ok(Ok(())) => {}
                Ok(Err(e)) => stream_err = Some(e),
                Err(e) => stream_err = Some(format!("Side chat turn aborted: {e}")),
            }
        }

        let effective_err = if client_cancelled { None } else { stream_err };
        let mut cleaned_content = strip_thread_proposals(&strip_artifact_edits(&raw_accumulated));
        if client_cancelled {
            cleaned_content = super::side_chat_common::cut_off(&cleaned_content);
        }
        let should_save =
            !cleaned_content.is_empty() || !turn_edit_ids.is_empty() || !pending_proposals.is_empty();
        if should_save {
            match store::add_artifact_side_chat_message(
                &state_clone.db,
                &chat_id_clone,
                "assistant",
                &cleaned_content,
                &[],
                &[],
                &thoughts,
                &tool_calls,
            ) {
                Ok(mut saved_msg) => {
                    if !pending_proposals.is_empty() {
                        let persisted = persist_parsed_proposals(
                            &state_clone,
                            "artifact_side",
                            &chat_id_clone,
                            &saved_msg.id,
                            task_clone.project_id.as_deref(),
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
                    let updated_chat = {
                        let lock = state_clone
                            .orchestrator
                            .plan_reply_lock_for(&lock_key(&artifact_id_clone))
                            .await;
                        let _guard = lock.lock().await;
                        if !turn_edit_ids.is_empty() {
                            if let Ok(Some(mut current)) =
                                store::get_artifact_side_chat(&state_clone.db, &chat_id_clone)
                            {
                                let mut changed = false;
                                for edit in &mut current.edits {
                                    if turn_edit_ids.contains(&edit.id) {
                                        edit.message_id = Some(saved_msg.id.clone());
                                        changed = true;
                                    }
                                }
                                if changed {
                                    let _ = store::save_artifact_side_chat_branch(
                                        &state_clone.db,
                                        &current.id,
                                        current.draft_content.as_deref(),
                                        &current.edits,
                                        current.conflict_note.as_deref(),
                                    );
                                }
                            }
                        }
                        load_side_chat(&state_clone.db, &artifact_id_clone, &chat_id_clone).ok()
                    };
                    if let Some(ref chat) = updated_chat {
                        state_clone.orchestrator.publish_event(
                            &state_clone,
                            OrchEvent::ArtifactSideChatUpdated {
                                side_chat: chat.clone(),
                            },
                        );
                    }
                    if let Some(err) = effective_err {
                        let _ = state_clone
                            .acp_manager
                            .evict_chat_sessions(&session_id_for_evict)
                            .await;
                        emit_sse(&sse_tx, "error", json!({ "error": err }).to_string()).await;
                    } else {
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
            let err = effective_err
                .unwrap_or_else(|| "The agent returned no answer. Try again.".to_string());
            emit_sse(&sse_tx, "error", json!({ "error": err }).to_string()).await;
        }
    });

    Sse::new(ReceiverStream::new(sse_rx))
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response()
}

fn update_anchor_for_edits(
    anchor: &mut OrchSideChatQuote,
    edits: &[OrchPlanEdit],
) -> bool {
    let Some(current) = anchor.text.as_deref() else {
        return false;
    };
    let mut updated = current.to_string();
    let mut changed = false;
    for edit in edits {
        if !edit.before.is_empty() && updated.contains(&edit.before) {
            updated = updated.replacen(&edit.before, &edit.after, 1);
            changed = true;
        }
    }
    if changed {
        anchor.text = Some(updated);
    }
    changed
}

fn invert_edits(edits: &[OrchPlanEdit]) -> Vec<OrchPlanEdit> {
    edits
        .iter()
        .rev()
        .map(|e| OrchPlanEdit {
            section_heading: e.section_heading.clone(),
            before: e.after.clone(),
            after: e.before.clone(),
        })
        .collect()
}

pub(super) async fn api_undo_side_chat_edit(
    State(state): State<AppState>,
    Path((artifact_id, chat_id, edit_id)): Path<(String, String, String)>,
    body: Bytes,
) -> Response {
    let explicit_undone = if body.iter().all(|b| b.is_ascii_whitespace()) {
        None
    } else {
        match serde_json::from_slice::<UndoArtifactSideChatEditBody>(&body) {
            Ok(parsed) => parsed.undone,
            Err(e) => return err_resp(StatusCode::BAD_REQUEST, format!("Invalid JSON body: {e}")),
        }
    };

    let lock = state
        .orchestrator
        .plan_reply_lock_for(&lock_key(&artifact_id))
        .await;
    let _guard = lock.lock().await;
    let result = (|| -> Result<OrchArtifactSideChat, ApiError> {
        let (mut artifact, task) = load_artifact_and_task(&state.db, &artifact_id)?;
        let mut side_chat = load_side_chat(&state.db, &artifact_id, &chat_id)?;
        let edit_idx = side_chat
            .edits
            .iter()
            .position(|e| e.id == edit_id)
            .ok_or_else(|| not_found(format!("Edit '{edit_id}' not found")))?;
        let was_applied = side_chat.edits[edit_idx].applied_at.is_some();
        let next_undone = explicit_undone.unwrap_or(!side_chat.edits[edit_idx].undone);

        let mut next_base_content = resolve_base_artifact_content(&state, &task, &artifact);
        if was_applied && next_undone {
            let revert_edits = invert_edits(&side_chat.edits[edit_idx].content_edits);
            let base_text = next_base_content.as_deref().unwrap_or("");
            let (reverted, _) = apply_spec_edits(base_text, &revert_edits, EditMatching::Exact);
            if reverted != base_text {
                let summary = format!("Reverted: {}", side_chat.edits[edit_idx].summary);
                let (updated_art, _) = store::update_artifact_with_revision(
                    &state.db,
                    &artifact.id,
                    UpdateOrchArtifactParams {
                        content: Some(reverted.clone()),
                        author: "user".to_string(),
                        summary: Some(summary),
                        side_chat_id: Some(side_chat.id.clone()),
                        content_edits: revert_edits.clone(),
                        ..Default::default()
                    },
                )
                .map_err(internal)?
                .ok_or_else(|| not_found("Artifact not found"))?;
                if let (Some(path), Some(text)) =
                    (artifact.path.as_ref(), updated_art.content.as_ref())
                {
                    let settings = state.db.get_settings().unwrap_or_default();
                    let workspace = resolve_task_workspace(&state, &task, &settings);
                    let _ = write_safe_workspace_text(&workspace, path, text);
                }
                state.orchestrator.publish_event(
                    &state,
                    OrchEvent::ArtifactUpdated {
                        artifact: updated_art.clone(),
                        task_title: task.title.clone(),
                        by_roger: false,
                    },
                );
                artifact = updated_art;
                next_base_content = Some(reverted);
            }
            side_chat.edits[edit_idx].applied_at = None;
            side_chat.edits[edit_idx].applied_revision_id = None;
            side_chat.edits[edit_idx].undone = false;
            if let Some(ref mut anchor) = side_chat.anchor {
                if update_anchor_for_edits(anchor, &revert_edits) {
                    let _ = store::update_artifact_side_chat_anchor(&state.db, &side_chat.id, anchor);
                }
            }
        } else {
            side_chat.edits[edit_idx].undone = next_undone;
        }

        let recomputed = recompute_artifact_branch(next_base_content.as_deref(), &side_chat.edits);
        let saved = store::save_artifact_side_chat_branch(
            &state.db,
            &side_chat.id,
            recomputed.draft_content.as_deref(),
            &side_chat.edits,
            recomputed.conflict_note.as_deref(),
        )
        .map_err(internal)?
        .ok_or_else(|| not_found(format!("Side chat '{chat_id}' not found")))?;
        let cleaned = with_clean_messages(&state.db, saved).map_err(internal)?;
        state.orchestrator.publish_event(
            &state,
            OrchEvent::ArtifactSideChatUpdated {
                side_chat: cleaned.clone(),
            },
        );
        let _ = artifact;
        Ok(cleaned)
    })();
    respond(result.map(|side_chat| Json(json!({ "side_chat": side_chat }))))
}

fn build_apply_summary(
    side_chat: &OrchArtifactSideChat,
    active: &[&OrchArtifactSideChatEdit],
) -> String {
    let summaries: Vec<&str> = active
        .iter()
        .map(|e| e.summary.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if summaries.is_empty() {
        format!("Applied side chat: {}", side_chat.title)
    } else {
        cap_text(&summaries.join("; "), MAX_EDIT_SUMMARY_CHARS)
    }
}

pub(super) async fn api_apply_side_chat(
    State(state): State<AppState>,
    Path((artifact_id, chat_id)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    let req: ApplyArtifactSideChatBody = if body.iter().all(|b| b.is_ascii_whitespace()) {
        ApplyArtifactSideChatBody::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(parsed) => parsed,
            Err(e) => return err_resp(StatusCode::BAD_REQUEST, format!("Invalid JSON body: {e}")),
        }
    };

    let lock = state
        .orchestrator
        .plan_reply_lock_for(&lock_key(&artifact_id))
        .await;
    let _guard = lock.lock().await;

    let (artifact, task) = match load_artifact_and_task(&state.db, &artifact_id) {
        Ok(v) => v,
        Err((status, msg)) => return err_resp(status, msg),
    };
    let mut side_chat = match load_side_chat(&state.db, &artifact_id, &chat_id) {
        Ok(c) => c,
        Err((status, msg)) => return err_resp(status, msg),
    };
    if side_chat.status != "open" {
        return err_resp(
            StatusCode::CONFLICT,
            format!("Side chat '{chat_id}' is already {}", side_chat.status),
        );
    }

    let target_ids: HashSet<String> = if let Some(ref edit_id) = req.edit_id {
        let Some(found) = side_chat
            .edits
            .iter()
            .find(|e| e.id == *edit_id && !e.undone && e.applied_at.is_none())
        else {
            return err_resp(
                StatusCode::NOT_FOUND,
                format!("Unapplied edit '{edit_id}' not found"),
            );
        };
        HashSet::from([found.id.clone()])
    } else {
        side_chat
            .edits
            .iter()
            .filter(|e| !e.undone && e.applied_at.is_none())
            .map(|e| e.id.clone())
            .collect()
    };

    let active: Vec<&OrchArtifactSideChatEdit> = side_chat
        .edits
        .iter()
        .filter(|e| target_ids.contains(&e.id))
        .collect();
    let content_edits: Vec<OrchPlanEdit> = active
        .iter()
        .flat_map(|e| e.content_edits.iter().cloned())
        .collect();

    let base_content = resolve_base_artifact_content(&state, &task, &artifact);
    let mut final_artifact = artifact.clone();
    let mut created_revision = None;
    let mut next_base_content = base_content.clone();
    let mut file_synced = false;
    let mut file_sync_error: Option<String> = None;

    if !content_edits.is_empty() {
        let base_text = base_content.as_deref().unwrap_or("");
        let (next_content, _) = apply_spec_edits(base_text, &content_edits, EditMatching::Exact);
        if next_content != base_text {
            let summary = build_apply_summary(&side_chat, &active);
            match store::update_artifact_with_revision(
                &state.db,
                &artifact.id,
                UpdateOrchArtifactParams {
                    content: Some(next_content.clone()),
                    author: "user".to_string(),
                    summary: Some(summary),
                    side_chat_id: Some(side_chat.id.clone()),
                    content_edits: content_edits.clone(),
                    ..Default::default()
                },
            ) {
                Ok(Some((updated_art, rev))) => {
                    if let (Some(path), Some(text)) =
                        (artifact.path.as_ref(), updated_art.content.as_ref())
                    {
                        let settings = state.db.get_settings().unwrap_or_default();
                        let workspace = resolve_task_workspace(&state, &task, &settings);
                        match write_safe_workspace_text(&workspace, path, text) {
                            Ok(_) => file_synced = true,
                            Err(SafeFileError::BadRequest(m))
                            | Err(SafeFileError::Forbidden(m))
                            | Err(SafeFileError::NotFound(m))
                            | Err(SafeFileError::Internal(m)) => file_sync_error = Some(m),
                        }
                    }
                    state.orchestrator.publish_event(
                        &state,
                        OrchEvent::ArtifactUpdated {
                            artifact: updated_art.clone(),
                            task_title: task.title.clone(),
                            by_roger: false,
                        },
                    );
                    final_artifact = updated_art;
                    created_revision = Some(rev);
                    next_base_content = Some(next_content);
                }
                Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Artifact not found"),
                Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
            }
        }
    }

    let now = Utc::now().to_rfc3339();
    let rev_id = created_revision.as_ref().map(|r| r.id.clone());
    for edit in &mut side_chat.edits {
        if target_ids.contains(&edit.id) {
            edit.applied_at = Some(now.clone());
            edit.applied_revision_id = rev_id.clone();
        }
    }
    if let Some(ref mut anchor) = side_chat.anchor {
        if update_anchor_for_edits(anchor, &content_edits) {
            let _ = store::update_artifact_side_chat_anchor(&state.db, &side_chat.id, anchor);
        }
    }
    let recomputed = recompute_artifact_branch(next_base_content.as_deref(), &side_chat.edits);
    if let Err(e) = store::save_artifact_side_chat_branch(
        &state.db,
        &side_chat.id,
        recomputed.draft_content.as_deref(),
        &side_chat.edits,
        recomputed.conflict_note.as_deref(),
    ) {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    }

    if !req.keep_open {
        if let Err(e) = store::set_artifact_side_chat_status(&state.db, &side_chat.id, "applied") {
            return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
        }
        let session_id = artifact_side_chat_session_id(&artifact_id, &chat_id);
        let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
    }
    let applied_chat = match load_side_chat(&state.db, &artifact_id, &chat_id) {
        Ok(c) => c,
        Err((status, msg)) => return err_resp(status, msg),
    };
    state.orchestrator.publish_event(
        &state,
        OrchEvent::ArtifactSideChatUpdated {
            side_chat: applied_chat.clone(),
        },
    );

    let mut rebased_side_chats = Vec::new();
    let others = store::list_artifact_side_chats(&state.db, &artifact_id).unwrap_or_default();
    for other in others {
        if other.id == side_chat.id || other.status != "open" {
            continue;
        }
        if !other.edits.iter().any(|e| !e.undone && e.applied_at.is_none()) {
            continue;
        }
        let recomputed = recompute_artifact_branch(next_base_content.as_deref(), &other.edits);
        if let Ok(Some(saved)) = store::save_artifact_side_chat_branch(
            &state.db,
            &other.id,
            recomputed.draft_content.as_deref(),
            &other.edits,
            recomputed.conflict_note.as_deref(),
        ) {
            if let Ok(cleaned) = with_clean_messages(&state.db, saved) {
                state.orchestrator.publish_event(
                    &state,
                    OrchEvent::ArtifactSideChatUpdated {
                        side_chat: cleaned.clone(),
                    },
                );
                rebased_side_chats.push(cleaned);
            }
        }
    }

    Json(json!({
        "artifact": final_artifact,
        "side_chat": applied_chat,
        "revision": created_revision,
        "rebased_side_chats": rebased_side_chats,
        "file_synced": file_synced,
        "file_sync_error": file_sync_error,
    }))
    .into_response()
}

pub(super) fn build_send_to_thread_prompt(
    artifact: &OrchArtifact,
    side_chat: &OrchArtifactSideChat,
    note: Option<&str>,
) -> String {
    let mut lines = vec![format!(
        "Follow-up from side chat on artifact **{}** ({}, v{}):",
        artifact.title,
        artifact.kind,
        artifact.version.max(1)
    )];
    if let Some(path) = artifact
        .path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        lines.push(format!("- Path: `{path}`"));
    }

    let mut seen_quote_ids = HashSet::new();
    let mut quotes: Vec<&OrchSideChatQuote> = Vec::new();
    if let Some(ref anchor) = side_chat.anchor {
        seen_quote_ids.insert(anchor.id.clone());
        quotes.push(anchor);
    }
    for msg in &side_chat.messages {
        for q in &msg.quotes {
            if seen_quote_ids.insert(q.id.clone()) {
                quotes.push(q);
            }
        }
    }
    if !quotes.is_empty() {
        lines.push(String::new());
        lines.push("### Referenced Context".to_string());
        for q in quotes {
            lines.push(format_quote(q));
        }
    }

    if let Some(note_text) = note.map(str::trim).filter(|s| !s.is_empty()) {
        lines.push(String::new());
        lines.push("### Note".to_string());
        lines.push(note_text.to_string());
    }

    let relevant: Vec<&OrchArtifactSideChatMessage> = side_chat
        .messages
        .iter()
        .filter(|m| m.role == "user" || m.role == "assistant")
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if !relevant.is_empty() {
        let mut exchange = Vec::new();
        for msg in relevant {
            let speaker = if msg.role == "assistant" {
                "Side chat"
            } else {
                "User"
            };
            let text = strip_thread_proposals(&strip_artifact_edits(&msg.content));
            if !text.is_empty() {
                exchange.push(format!("**{speaker}:** {text}"));
            }
        }
        if !exchange.is_empty() {
            lines.push(String::new());
            lines.push("### Side Chat Summary".to_string());
            lines.push(cap_text(&exchange.join("\n\n"), MAX_FOLLOWUP_EXCHANGE_CHARS));
        }
    }

    lines.join("\n")
}

pub(super) async fn api_send_side_chat_to_thread(
    State(state): State<AppState>,
    Path((artifact_id, chat_id)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    let parsed: SendArtifactSideChatToThreadBody = if body.iter().all(|b| b.is_ascii_whitespace()) {
        SendArtifactSideChatToThreadBody::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(b) => b,
            Err(e) => return err_resp(StatusCode::BAD_REQUEST, format!("Invalid JSON body: {e}")),
        }
    };
    let result = (|| -> Result<serde_json::Value, ApiError> {
        let (artifact, _task) = load_artifact_and_task(&state.db, &artifact_id)?;
        let side_chat = load_side_chat(&state.db, &artifact_id, &chat_id)?;
        if side_chat.status == "discarded" {
            return Err(conflict(format!("Side chat '{chat_id}' is discarded")));
        }
        let prompt = build_send_to_thread_prompt(&artifact, &side_chat, parsed.note.as_deref());
        let marked = store::mark_artifact_side_chat_sent(&state.db, &side_chat.id)
            .map_err(internal)?
            .ok_or_else(|| not_found(format!("Side chat '{chat_id}' not found")))?;
        let cleaned = with_clean_messages(&state.db, marked).map_err(internal)?;
        state.orchestrator.publish_event(
            &state,
            OrchEvent::ArtifactSideChatUpdated {
                side_chat: cleaned.clone(),
            },
        );
        Ok(json!({
            "side_chat": cleaned,
            "prompt": prompt,
            "task_id": artifact.task_id,
        }))
    })();
    respond(result.map(Json))
}

pub(super) async fn api_discard_side_chat(
    State(state): State<AppState>,
    Path((artifact_id, chat_id)): Path<(String, String)>,
) -> Response {
    let lock = state
        .orchestrator
        .plan_reply_lock_for(&lock_key(&artifact_id))
        .await;
    let _guard = lock.lock().await;
    if let Err((status, msg)) = load_side_chat(&state.db, &artifact_id, &chat_id) {
        return err_resp(status, msg);
    }
    if let Err(e) = store::set_artifact_side_chat_status(&state.db, &chat_id, "discarded") {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    let session_id = artifact_side_chat_session_id(&artifact_id, &chat_id);
    let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
    let updated = match load_side_chat(&state.db, &artifact_id, &chat_id) {
        Ok(c) => c,
        Err((status, msg)) => return err_resp(status, msg),
    };
    state.orchestrator.publish_event(
        &state,
        OrchEvent::ArtifactSideChatUpdated {
            side_chat: updated.clone(),
        },
    );
    Json(json!({ "side_chat": updated })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestrator::routes::prepare_design_preview_html;
    use crate::orchestrator::store::{
        CreateOrchArtifactParams, CreateOrchTaskParams,
    };
    use crate::test_app::build_router;
    use crate::runtime::agent_registry::AgentRegistry;
    use serde_json::Value;
    use tokio::net::TcpListener;

    async fn spawn_test_server() -> (String, AppState, PathBuf) {
        let tmp = std::env::temp_dir().join(format!("roger-aschat-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Database::open(&tmp).unwrap();
        let agents = AgentRegistry::open(&tmp).unwrap();
        let state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);
        let app = build_router(state.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), state, tmp)
    }

    fn seed_artifact(
        state: &AppState,
        kind: &str,
        title: &str,
        content: Option<&str>,
        path: Option<&str>,
    ) -> (OrchTask, OrchArtifact) {
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Design polish".into(),
                goal: "Tighten hero spacing".into(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let artifact = store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id: None,
                kind: kind.into(),
                title: title.into(),
                path: path.map(ToString::to_string),
                content: content.map(ToString::to_string),
                metadata: None,
            },
        )
        .unwrap();
        (task, artifact)
    }

    #[test]
    fn scanner_parses_and_strips_split_artifact_edit_blocks() {
        let mut scanner = ArtifactEditScanner::default();
        let mut text = String::new();
        let mut blocks = Vec::new();
        for chunk in [
            "Before ",
            "<artif",
            "act-edit>{\"summary\":\"Tighten CTA\",",
            "\"content_edits\":[{\"before\":\"Buy\",\"after\":\"Start\"}]}",
            "</artifact-edit> After",
        ] {
            for ev in scanner.push(chunk) {
                match ev {
                    ScannerEvent::Text(t) => text.push_str(&t),
                    ScannerEvent::EditBlock(b) => blocks.push(b),
                }
            }
        }
        for ev in scanner.finish() {
            if let ScannerEvent::Text(t) = ev {
                text.push_str(&t);
            }
        }
        assert_eq!(text, "Before  After");
        assert_eq!(blocks.len(), 1);
        let parsed = parse_artifact_edit_block(&blocks[0]).expect("valid block");
        assert_eq!(parsed.summary, "Tighten CTA");
        assert_eq!(parsed.content_edits.len(), 1);
        assert_eq!(parsed.content_edits[0].before, "Buy");
        assert_eq!(parsed.content_edits[0].after, "Start");

        let raw = "Intro\n```json\n<artifact-edit>{\"summary\":\"s\",\"content_edits\":[{\"before\":\"a\",\"after\":\"b\"}]}</artifact-edit>\n```\nOutro";
        assert_eq!(strip_artifact_edits(raw), "Intro\n\nOutro");
    }

    #[test]
    fn recompute_branch_supports_undo_and_redo() {
        let base = "# Hero\n\nBuy now\n\nSubheading";
        let edit1 = OrchArtifactSideChatEdit {
            id: "e1".into(),
            summary: "Rename CTA".into(),
            content_edits: vec![OrchPlanEdit {
                section_heading: Some("Hero".into()),
                before: "Buy now".into(),
                after: "Get started".into(),
            }],
            undone: false,
            message_id: None,
            created_at: Utc::now().to_rfc3339(),
            applied_at: None,
            applied_revision_id: None,
        };
        let edit2 = OrchArtifactSideChatEdit {
            id: "e2".into(),
            summary: "Missing target".into(),
            content_edits: vec![OrchPlanEdit {
                section_heading: None,
                before: "DOES_NOT_EXIST".into(),
                after: "Nope".into(),
            }],
            undone: false,
            message_id: None,
            created_at: Utc::now().to_rfc3339(),
            applied_at: None,
            applied_revision_id: None,
        };

        let r1 = recompute_artifact_branch(Some(base), &[edit1.clone(), edit2.clone()]);
        assert_eq!(
            r1.draft_content.as_deref(),
            Some("# Hero\n\nGet started\n\nSubheading")
        );
        assert!(r1.conflict_note.is_some());

        let mut e2_undone = edit2.clone();
        e2_undone.undone = true;
        let r2 = recompute_artifact_branch(Some(base), &[edit1.clone(), e2_undone]);
        assert_eq!(
            r2.draft_content.as_deref(),
            Some("# Hero\n\nGet started\n\nSubheading")
        );
        assert!(r2.conflict_note.is_none());

        let mut e1_undone = edit1;
        e1_undone.undone = true;
        let r3 = recompute_artifact_branch(Some(base), &[e1_undone, edit2]);
        assert!(r3.draft_content.is_none());
        assert!(r3.conflict_note.is_some());
    }

    #[test]
    fn build_send_to_thread_prompt_includes_dom_element_quotes_and_note() {
        let tmp = std::env::temp_dir().join(format!("roger-aschat-prompt-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Database::open(&tmp).unwrap();
        let agents = AgentRegistry::open(&tmp).unwrap();
        let state = AppState::new_with_data_dir(db, agents, tmp.clone(), 0);
        let (_task, artifact) = seed_artifact(
            &state,
            "design",
            "Landing Hero",
            Some("<button class=\"cta\">Buy</button>"),
            Some("mockups/hero.html"),
        );
        let quote = OrchSideChatQuote {
            id: "q1".into(),
            kind: "element".into(),
            label: "Primary CTA".into(),
            text: Some("Buy now".into()),
            section_heading: None,
            selector: Some("button.cta".into()),
            element_label: Some("button: Buy now".into()),
            variant_id: Some("dark-mode".into()),
            viewport: Some("desktop".into()),
            html_snippet: Some("<button class=\"cta\">Buy now</button>".into()),
            x_pct: Some(50.0),
            y_pct: Some(25.0),
        };
        let side_chat = OrchArtifactSideChat {
            id: "oaschat_1".into(),
            artifact_id: artifact.id.clone(),
            task_id: artifact.task_id.clone(),
            title: "CTA contrast".into(),
            anchor_kind: "element".into(),
            anchor: Some(quote.clone()),
            status: "open".into(),
            model_override: None,
            draft_content: None,
            edits: vec![],
            conflict_note: None,
            sent_to_thread_at: None,
            resolved_at: None,
            position: 0,
            created_at: Utc::now().to_rfc3339(),
            updated_at: Utc::now().to_rfc3339(),
            messages: vec![
                OrchArtifactSideChatMessage {
                    id: "m1".into(),
                    chat_id: "oaschat_1".into(),
                    role: "user".into(),
                    content: "Does this meet AA contrast?".into(),
                    attachments: vec![],
                    quotes: vec![quote],
                    thoughts: vec![],
                    tool_calls: vec![],
                    thread_proposals: vec![],
                    created_at: Utc::now().to_rfc3339(),
                },
                OrchArtifactSideChatMessage {
                    id: "m2".into(),
                    chat_id: "oaschat_1".into(),
                    role: "assistant".into(),
                    content: "Use #141210 text on #d99b52 for 7.2:1 contrast.".into(),
                    attachments: vec![],
                    quotes: vec![],
                    thoughts: vec![],
                    tool_calls: vec![],
                    thread_proposals: vec![],
                    created_at: Utc::now().to_rfc3339(),
                },
            ],
        };
        let prompt = build_send_to_thread_prompt(&artifact, &side_chat, Some("Ship this change"));
        assert!(prompt.contains("Landing Hero"));
        assert!(prompt.contains("mockups/hero.html"));
        assert!(prompt.contains("button.cta"));
        assert!(prompt.contains("dark-mode"));
        assert!(prompt.contains("desktop"));
        assert!(prompt.contains("Buy now"));
        assert!(prompt.contains("Ship this change"));
        assert!(prompt.contains("7.2:1 contrast"));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn design_bridge_script_includes_selection_focus_and_snippets() {
        let html = prepare_design_preview_html(
            "<html><body><button>Hi</button></body></html>",
            Some("default"),
            Some("nonce123"),
            Some("interact"),
        );
        assert!(html.contains("roger:text-selection"));
        assert!(html.contains("roger:focus-selector"));
        assert!(html.contains("textSnippet"));
        assert!(html.contains("htmlSnippet"));
    }

    #[tokio::test]
    async fn artifact_side_chat_crud_apply_rebase_send_and_discard() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();
        let (_task, artifact) = seed_artifact(
            &state,
            "spec",
            "API Spec",
            Some("# API\n\nEndpoint: /v1/old\n\nFooter: draft"),
            None,
        );

        let created1: Value = client
            .post(format!(
                "{base}/api/orchestrator/artifacts/{}/side-chats",
                artifact.id
            ))
            .json(&json!({
                "anchor_kind": "text",
                "anchor": {
                    "id": "q_anchor",
                    "kind": "text",
                    "label": "Endpoint line",
                    "text": "Endpoint: /v1/old"
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let c1_id = created1["side_chat"]["id"].as_str().unwrap().to_string();
        assert_eq!(created1["side_chat"]["title"], "Endpoint line");

        let created2: Value = client
            .post(format!(
                "{base}/api/orchestrator/artifacts/{}/side-chats",
                artifact.id
            ))
            .json(&json!({ "title": "Footer note" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let c2_id = created2["side_chat"]["id"].as_str().unwrap().to_string();

        let patched: Value = client
            .patch(format!(
                "{base}/api/orchestrator/artifacts/{}/side-chats/{c1_id}",
                artifact.id
            ))
            .json(&json!({ "model_override": "fast" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(patched["side_chat"]["model_override"], "fast");

        let cleared: Value = client
            .patch(format!(
                "{base}/api/orchestrator/artifacts/{}/side-chats/{c1_id}",
                artifact.id
            ))
            .json(&json!({ "model_override": "" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(cleared["side_chat"]["model_override"].is_null());

        let e1 = OrchArtifactSideChatEdit {
            id: "edit_a".into(),
            summary: "Bump endpoint".into(),
            content_edits: vec![OrchPlanEdit {
                section_heading: None,
                before: "Endpoint: /v1/old".into(),
                after: "Endpoint: /v2/new".into(),
            }],
            undone: false,
            message_id: None,
            created_at: Utc::now().to_rfc3339(),
            applied_at: None,
            applied_revision_id: None,
        };
        store::save_artifact_side_chat_branch(
            &state.db,
            &c1_id,
            Some("# API\n\nEndpoint: /v2/new\n\nFooter: draft"),
            &[e1],
            None,
        )
        .unwrap();

        let e2 = OrchArtifactSideChatEdit {
            id: "edit_b".into(),
            summary: "Finalize footer".into(),
            content_edits: vec![OrchPlanEdit {
                section_heading: None,
                before: "Footer: draft".into(),
                after: "Footer: final".into(),
            }],
            undone: false,
            message_id: None,
            created_at: Utc::now().to_rfc3339(),
            applied_at: None,
            applied_revision_id: None,
        };
        store::save_artifact_side_chat_branch(
            &state.db,
            &c2_id,
            Some("# API\n\nEndpoint: /v1/old\n\nFooter: final"),
            &[e2],
            None,
        )
        .unwrap();

        let undone: Value = client
            .post(format!(
                "{base}/api/orchestrator/artifacts/{}/side-chats/{c1_id}/edits/edit_a/undo",
                artifact.id
            ))
            .json(&json!({ "undone": true }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(undone["side_chat"]["draft_content"].is_null());

        let redone: Value = client
            .post(format!(
                "{base}/api/orchestrator/artifacts/{}/side-chats/{c1_id}/edits/edit_a/undo",
                artifact.id
            ))
            .json(&json!({ "undone": false }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            redone["side_chat"]["draft_content"],
            "# API\n\nEndpoint: /v2/new\n\nFooter: draft"
        );

        let applied: Value = client
            .post(format!(
                "{base}/api/orchestrator/artifacts/{}/side-chats/{c1_id}/apply",
                artifact.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(applied["artifact"]["version"], 2);
        assert_eq!(
            applied["artifact"]["content"],
            "# API\n\nEndpoint: /v2/new\n\nFooter: draft"
        );
        assert_eq!(applied["side_chat"]["status"], "applied");
        assert_eq!(
            applied["rebased_side_chats"][0]["draft_content"],
            "# API\n\nEndpoint: /v2/new\n\nFooter: final"
        );

        let sent: Value = client
            .post(format!(
                "{base}/api/orchestrator/artifacts/{}/side-chats/{c2_id}/send-to-thread",
                artifact.id
            ))
            .json(&json!({ "note": "Please apply footer" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(sent["side_chat"]["sent_to_thread_at"].is_string());
        assert_eq!(sent["task_id"], artifact.task_id);
        assert!(sent["prompt"]
            .as_str()
            .unwrap()
            .contains("Please apply footer"));

        let discarded: Value = client
            .post(format!(
                "{base}/api/orchestrator/artifacts/{}/side-chats/{c2_id}/discard",
                artifact.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(discarded["side_chat"]["status"], "discarded");

        let listed: Value = client
            .get(format!(
                "{base}/api/orchestrator/artifacts/{}/side-chats",
                artifact.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let arr = listed["side_chats"].as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["id"], c1_id);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn artifact_side_chat_recovers_after_blocked_execute_permission() {
        let (base, state, tmp) = spawn_test_server().await;
        state
            .agents
            .upsert(crate::models::UpsertAgentReq {
                id: "mock".into(),
                name: "Mock ACP Agent".into(),
                description: String::new(),
                transport: "acp".into(),
                command: "roger-mock-acp".into(),
                args: vec![],
                env: Default::default(),
                default_model: "mock-default".into(),
                enabled: true,
            })
            .unwrap();
        let mut settings = state.db.get_settings().unwrap();
        settings.antigravity_working_dir = tmp.to_string_lossy().to_string();
        state.db.save_settings(&settings).unwrap();

        let client = reqwest::Client::new();
        let (_task, artifact) = seed_artifact(&state, "doc", "API Guide", Some("# Guide\n"), None);

        let created: Value = client
            .post(format!(
                "{base}/api/orchestrator/artifacts/{}/side-chats",
                artifact.id
            ))
            .json(&json!({ "title": "Check endpoint" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let chat_id = created["side_chat"]["id"].as_str().unwrap().to_string();

        let sse_body = client
            .post(format!(
                "{base}/api/orchestrator/artifacts/{}/side-chats/{chat_id}/stream",
                artifact.id
            ))
            .json(&json!({
                "content": "denyabort Can we tighten this section?",
                "attachments": [],
                "quotes": [],
            }))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(
            sse_body.contains("event: done") && !sse_body.contains("event: error"),
            "expected artifact side chat to recover from denied permission, got:\n{sse_body}"
        );

        let loaded = load_side_chat(&state.db, &artifact.id, &chat_id).unwrap();
        assert_eq!(loaded.messages.len(), 2);
        assert_eq!(loaded.messages[0].role, "user");
        assert_eq!(loaded.messages[1].role, "assistant");
        assert!(!loaded.messages[1].content.trim().is_empty());

        let session_id = artifact_side_chat_session_id(&artifact.id, &chat_id);
        let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn artifact_side_chat_keep_open_apply_revert_and_resolve_history() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();
        let (task, artifact) = seed_artifact(
            &state,
            "spec",
            "Sync Spec",
            Some("# Sync\n\nRetries use a 30s ceiling.\n"),
            None,
        );

        let created: Value = client
            .post(format!(
                "{base}/api/orchestrator/artifacts/{}/side-chats",
                artifact.id
            ))
            .json(&json!({
                "title": "Backoff ceiling",
                "anchor_kind": "text",
                "anchor": {
                    "id": "q1",
                    "kind": "text",
                    "label": "30s ceiling",
                    "text": "Retries use a 30s ceiling.",
                    "section_heading": "Sync"
                }
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let chat_id = created["side_chat"]["id"].as_str().unwrap().to_string();

        let (edit, _) = apply_live_edit_block(
            &state,
            &artifact.id,
            &chat_id,
            &task,
            ParsedArtifactEdit {
                summary: "Reset backoff on wake".into(),
                content_edits: vec![OrchPlanEdit {
                    section_heading: None,
                    before: "Retries use a 30s ceiling.".into(),
                    after: "Retries reset immediately on OS wake.".into(),
                }],
            },
        )
        .await
        .expect("live edit");

        let applied: Value = client
            .post(format!(
                "{base}/api/orchestrator/artifacts/{}/side-chats/{chat_id}/apply",
                artifact.id
            ))
            .json(&json!({ "edit_id": edit.id, "keep_open": true }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(applied["side_chat"]["status"], "open");
        assert_eq!(
            applied["artifact"]["content"],
            "# Sync\n\nRetries reset immediately on OS wake.\n"
        );
        assert_eq!(
            applied["side_chat"]["anchor"]["text"],
            "Retries reset immediately on OS wake."
        );
        assert!(applied["side_chat"]["edits"][0]["applied_at"].is_string());
        assert_eq!(
            applied["revision"]["side_chat_id"],
            chat_id
        );
        assert_eq!(
            applied["revision"]["content_edits"][0]["after"],
            "Retries reset immediately on OS wake."
        );

        let resolved: Value = client
            .patch(format!(
                "{base}/api/orchestrator/artifacts/{}/side-chats/{chat_id}",
                artifact.id
            ))
            .json(&json!({ "status": "resolved" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(resolved["side_chat"]["status"], "resolved");
        assert!(resolved["side_chat"]["resolved_at"].is_string());

        let reopened: Value = client
            .patch(format!(
                "{base}/api/orchestrator/artifacts/{}/side-chats/{chat_id}",
                artifact.id
            ))
            .json(&json!({ "status": "open" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(reopened["side_chat"]["status"], "open");
        assert!(reopened["side_chat"]["resolved_at"].is_null());

        let reverted: Value = client
            .post(format!(
                "{base}/api/orchestrator/artifacts/{}/side-chats/{chat_id}/edits/{}/undo",
                artifact.id, edit.id
            ))
            .json(&json!({ "undone": true }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(reverted["side_chat"]["edits"][0]["applied_at"].is_null());
        let revs = store::list_artifact_revisions(&state.db, &artifact.id).unwrap();
        assert_eq!(revs.len(), 3);
        assert_eq!(revs[0].side_chat_id.as_deref(), Some(chat_id.as_str()));
        assert_eq!(
            revs[0].content.as_deref(),
            Some("# Sync\n\nRetries use a 30s ceiling.\n")
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
