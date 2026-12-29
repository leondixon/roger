use super::runner::{self, OUTSIDE_WORKTREE_REFUSAL, PROJECT_FOLDER_MISSING};
use super::side_chat_common::{deserialize_optional_nullable, err_resp, strip_tagged_edits};
use super::spawn::{spawn_orchestrator_task, SpawnTaskRequest};
use super::store::{self, CreateThreadProposalParams, DismissProposalError};
use super::types::{
    compact_single_line, OrchEvent, OrchThreadProposal, ThreadProposalDeliveryOutcome,
    ThreadProposalKind, ThreadProposalStatus,
};
use crate::app::AppState;
use crate::db::Database;
use axum::{
    body::Bytes,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{patch, post},
    Json, Router,
};
use roger_protocol::{
    lookup_work_type, merged_work_type_index, DismissThreadProposalBody, PatchThreadProposalBody,
    RoutingSlot, ThreadProposalBlocker, ThreadProposalResponse,
};
use serde::Deserialize;
use serde_json::json;
use std::path::Path as FsPath;

pub(super) const THREAD_PROPOSAL_OPEN: &str = "<new-thread>";
pub(super) const THREAD_PROPOSAL_CLOSE: &str = "</new-thread>";
pub(super) const SEND_MESSAGE_OPEN: &str = "<send-message>";
pub(super) const SEND_MESSAGE_CLOSE: &str = "</send-message>";
pub(super) const MAX_PROPOSALS_PER_MESSAGE: usize = 4;

const PROPOSAL_TAGS: [(ThreadProposalKind, &str, &str); 2] = [
    (
        ThreadProposalKind::NewThread,
        THREAD_PROPOSAL_OPEN,
        THREAD_PROPOSAL_CLOSE,
    ),
    (
        ThreadProposalKind::SendMessage,
        SEND_MESSAGE_OPEN,
        SEND_MESSAGE_CLOSE,
    ),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ProposalScanEvent {
    Text(String),
    Block {
        kind: ThreadProposalKind,
        raw: String,
    },
}

#[derive(Debug, Default)]
pub(super) struct ThreadProposalScanner {
    buffer: String,
    active_tag: Option<(ThreadProposalKind, &'static str)>,
}

impl ThreadProposalScanner {
    pub(super) fn push(&mut self, chunk: &str) -> Vec<ProposalScanEvent> {
        self.buffer.push_str(chunk);
        let mut out = Vec::new();
        loop {
            if let Some((kind, close)) = self.active_tag {
                if let Some(pos) = self.buffer.find(close) {
                    out.push(ProposalScanEvent::Block {
                        kind,
                        raw: self.buffer[..pos].to_string(),
                    });
                    self.buffer.drain(..pos + close.len());
                    self.active_tag = None;
                } else {
                    break;
                }
            } else {
                let earliest = PROPOSAL_TAGS
                    .iter()
                    .filter_map(|&(kind, open, close)| {
                        self.buffer.find(open).map(|pos| (pos, kind, open, close))
                    })
                    .min_by_key(|(pos, _, _, _)| *pos);
                if let Some((pos, kind, open, close)) = earliest {
                    if pos > 0 {
                        out.push(ProposalScanEvent::Text(self.buffer[..pos].to_string()));
                    }
                    self.buffer.drain(..pos + open.len());
                    self.active_tag = Some((kind, close));
                    continue;
                }
                let partial = PROPOSAL_TAGS
                    .iter()
                    .map(|&(_, open, _)| {
                        (1..open.len())
                            .rev()
                            .find(|len| self.buffer.ends_with(&open[..*len]))
                            .unwrap_or(0)
                    })
                    .max()
                    .unwrap_or(0);
                let safe_len = self.buffer.len() - partial;
                if safe_len > 0 {
                    out.push(ProposalScanEvent::Text(self.buffer[..safe_len].to_string()));
                    self.buffer.drain(..safe_len);
                }
                break;
            }
        }
        out
    }

    pub(super) fn finish(self) -> Vec<ProposalScanEvent> {
        if self.active_tag.is_none() && !self.buffer.is_empty() {
            vec![ProposalScanEvent::Text(self.buffer)]
        } else {
            Vec::new()
        }
    }
}

pub(super) fn strip_thread_proposals(content: &str) -> String {
    let without_new = strip_tagged_edits(content, THREAD_PROPOSAL_OPEN, THREAD_PROPOSAL_CLOSE);
    strip_tagged_edits(&without_new, SEND_MESSAGE_OPEN, SEND_MESSAGE_CLOSE)
}

#[derive(Debug, Clone)]
pub(super) enum ParsedProposal {
    NewThread(ParsedThreadProposal),
    SendMessage(ParsedSendMessageProposal),
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct ParsedSendMessageProposal {
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default, alias = "prompt")]
    pub message: String,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct ParsedThreadProposal {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default, deserialize_with = "deserialize_optional_nullable")]
    pub project_id: Option<Option<String>>,
    #[serde(default)]
    pub work_type: Option<String>,
    #[serde(default, alias = "slot")]
    pub routing_slot: Option<String>,
    #[serde(default)]
    pub work_key: Option<String>,
    #[serde(default, alias = "node_id")]
    pub requested_node_id: Option<String>,
    #[serde(default)]
    pub blocked_by: Option<BlockedByField>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub(super) enum BlockedByField {
    One(String),
    Many(Vec<String>),
}

impl BlockedByField {
    fn into_ids(self) -> Vec<String> {
        match self {
            Self::One(id) => vec![id],
            Self::Many(ids) => ids,
        }
    }
}

fn resolve_blockers(db: &Database, raw: &[String]) -> Vec<ThreadProposalBlocker> {
    let mut blockers: Vec<ThreadProposalBlocker> = Vec::new();
    for name in raw.iter().map(|id| id.trim()).filter(|id| !id.is_empty()) {
        let found = resolve_target_task_id(db, "", "", Some(name))
            .and_then(|id| store::get_task(db, &id).ok().flatten());
        let blocker = match found {
            Some(task) => ThreadProposalBlocker {
                id: task.id,
                title: task.title,
            },
            None => ThreadProposalBlocker {
                id: name.to_string(),
                title: String::new(),
            },
        };
        if !blockers.iter().any(|b| b.id == blocker.id) {
            blockers.push(blocker);
        }
    }
    blockers
}

fn unwrap_code_fence(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
    {
        if let Some(inner) = rest.trim().strip_suffix("```") {
            return inner.trim();
        }
    }
    trimmed
}

pub(super) fn parse_thread_proposal_block(raw: &str) -> Option<ParsedThreadProposal> {
    let body = unwrap_code_fence(raw);
    let mut parsed: ParsedThreadProposal = serde_json::from_str(body).ok()?;
    let title = parsed.title.trim().to_string();
    let prompt = parsed.prompt.trim().to_string();
    if title.is_empty() && prompt.is_empty() {
        return None;
    }
    parsed.title = if title.is_empty() {
        compact_single_line(&prompt, 80)
    } else {
        title
    };
    parsed.prompt = if prompt.is_empty() {
        parsed.title.clone()
    } else {
        prompt
    };
    Some(parsed)
}

pub(super) fn parse_send_message_proposal_block(raw: &str) -> Option<ParsedSendMessageProposal> {
    let body = unwrap_code_fence(raw);
    let mut parsed: ParsedSendMessageProposal = serde_json::from_str(body).ok()?;
    let message = parsed.message.trim().to_string();
    if message.is_empty() {
        return None;
    }
    parsed.message = message;
    parsed.task_id = parsed
        .task_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let title = parsed
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| compact_single_line(&parsed.message, 80));
    parsed.title = Some(title);
    Some(parsed)
}

pub(super) fn parse_proposal_block(kind: ThreadProposalKind, raw: &str) -> Option<ParsedProposal> {
    match kind {
        ThreadProposalKind::NewThread => {
            parse_thread_proposal_block(raw).map(ParsedProposal::NewThread)
        }
        ThreadProposalKind::SendMessage => {
            parse_send_message_proposal_block(raw).map(ParsedProposal::SendMessage)
        }
    }
}

fn is_explicit_no_repo(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("__no_repo__")
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed.eq_ignore_ascii_case("null")
}

pub(super) fn resolve_project_id_value(db: &Database, raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if is_explicit_no_repo(trimmed) {
        return None;
    }
    let projects = db.list_projects().unwrap_or_default();
    if let Some(p) = projects.iter().find(|p| p.id == trimmed) {
        return Some(p.id.clone());
    }
    if let Some(p) = projects
        .iter()
        .find(|p| p.name.trim().eq_ignore_ascii_case(trimmed))
    {
        return Some(p.id.clone());
    }
    if let Some(p) = projects.iter().find(|p| {
        FsPath::new(p.path.trim())
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|base| base.eq_ignore_ascii_case(trimmed))
    }) {
        return Some(p.id.clone());
    }
    None
}

pub(super) fn normalize_proposal_project_id(
    db: &Database,
    raw: Option<Option<&str>>,
    fallback_project_id: Option<&str>,
) -> Option<String> {
    match raw {
        Some(None) => None,
        Some(Some(val)) => {
            if is_explicit_no_repo(val) {
                None
            } else {
                resolve_project_id_value(db, val)
                    .or_else(|| fallback_project_id.and_then(|f| resolve_project_id_value(db, f)))
            }
        }
        None => fallback_project_id.and_then(|f| resolve_project_id_value(db, f)),
    }
}

pub(super) fn normalize_proposal_work_type(
    db: &Database,
    raw: Option<&str>,
    has_project: bool,
) -> String {
    let settings = db.get_settings().unwrap_or_default();
    let index = merged_work_type_index(&settings.work_type_index_overrides);
    if let Some(candidate) = raw.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(entry) = index
            .iter()
            .find(|e| e.slug.eq_ignore_ascii_case(candidate))
        {
            return entry.slug.clone();
        }
    }
    if has_project {
        "bounded_feature".to_string()
    } else {
        "codebase_research".to_string()
    }
}

pub(super) fn normalize_proposal_routing_slot(
    db: &Database,
    work_type: &str,
    raw: Option<&str>,
) -> Option<RoutingSlot> {
    let slot = raw
        .and_then(RoutingSlot::parse)
        .filter(|s| s.is_worker_slot())?;
    let settings = db.get_settings().unwrap_or_default();
    if let Some(entry) = lookup_work_type(work_type, &settings.work_type_index_overrides) {
        if !entry.allows_slot(slot) {
            return None;
        }
    }
    Some(slot)
}

pub(super) fn resolve_target_task_id(
    db: &Database,
    chat_kind: &str,
    chat_id: &str,
    raw_task_id: Option<&str>,
) -> Option<String> {
    if let Some(candidate) = raw_task_id.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(Some(task)) = store::get_task(db, candidate) {
            return Some(task.id);
        }
        if let Ok(tasks) = store::list_tasks(db, None, None, None) {
            if let Some(task) = tasks.iter().find(|t| {
                t.work_key
                    .as_deref()
                    .is_some_and(|k| k.trim().eq_ignore_ascii_case(candidate))
            }) {
                return Some(task.id.clone());
            }
            if let Ok(Some(task)) = store::find_task_by_internal_ticket_id(db, candidate) {
                return Some(task.id);
            }
            if let Some((prefix, num)) = store::parse_internal_ticket_id(candidate) {
                if prefix == crate::ticket_prefix::RESERVED_FALLBACK_PREFIX {
                    if let Some(task) = tasks.iter().find(|t| t.ticket_number == num) {
                        return Some(task.id.clone());
                    }
                }
            }
        }
        return None;
    }

    let attached = collect_source_task_ids_for_chat(db, chat_kind, chat_id);
    if attached.len() == 1 {
        return attached.into_iter().next();
    }
    None
}

fn route_proposal_node(explicit_node: Option<&str>) -> Option<String> {
    let raw = explicit_node.map(str::trim).filter(|s| !s.is_empty())?;
    if raw.eq_ignore_ascii_case("auto") {
        return None;
    }
    if raw.eq_ignore_ascii_case("local") {
        return Some("local".to_string());
    }
    Some(raw.to_string())
}

pub(super) fn persist_parsed_proposals(
    state: &AppState,
    chat_kind: &str,
    chat_id: &str,
    message_id: &str,
    fallback_project_id: Option<&str>,
    parsed: Vec<ParsedProposal>,
) -> Vec<OrchThreadProposal> {
    let mut persisted = Vec::new();
    for item in parsed {
        if persisted.len() >= MAX_PROPOSALS_PER_MESSAGE {
            break;
        }
        let position = Some(persisted.len() as i64);
        let created = match item {
            ParsedProposal::NewThread(item) => {
                let project_id = normalize_proposal_project_id(
                    &state.db,
                    item.project_id.as_ref().map(|o| o.as_deref()),
                    fallback_project_id,
                );
                let work_type = normalize_proposal_work_type(
                    &state.db,
                    item.work_type.as_deref(),
                    project_id.is_some(),
                );
                let routing_slot = normalize_proposal_routing_slot(
                    &state.db,
                    &work_type,
                    item.routing_slot.as_deref(),
                );
                let work_key = item
                    .work_key
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .and_then(|k| store::normalize_work_key(k).ok());
                let requested_node_id = route_proposal_node(item.requested_node_id.as_deref());
                let blocked_by = resolve_blockers(
                    &state.db,
                    &item.blocked_by.map(BlockedByField::into_ids).unwrap_or_default(),
                );
                store::create_thread_proposal(
                    &state.db,
                    CreateThreadProposalParams {
                        chat_kind,
                        chat_id,
                        message_id,
                        kind: ThreadProposalKind::NewThread,
                        title: &item.title,
                        prompt: &item.prompt,
                        project_id: project_id.as_deref(),
                        work_type: &work_type,
                        routing_slot,
                        work_key: work_key.as_deref(),
                        requested_node_id: requested_node_id.as_deref(),
                        target_task_id: None,
                        position,
                        blocked_by: &blocked_by,
                    },
                )
                .ok()
            }
            ParsedProposal::SendMessage(item) => {
                let Some(target_task_id) = resolve_target_task_id(
                    &state.db,
                    chat_kind,
                    chat_id,
                    item.task_id.as_deref(),
                ) else {
                    continue;
                };
                let title = item
                    .title
                    .unwrap_or_else(|| compact_single_line(&item.message, 80));
                store::create_thread_proposal(
                    &state.db,
                    CreateThreadProposalParams {
                        chat_kind,
                        chat_id,
                        message_id,
                        kind: ThreadProposalKind::SendMessage,
                        title: &title,
                        prompt: &item.message,
                        project_id: None,
                        work_type: "bounded_feature",
                        routing_slot: None,
                        work_key: None,
                        requested_node_id: None,
                        target_task_id: Some(&target_task_id),
                        position,
                        blocked_by: &[],
                    },
                )
                .ok()
            }
        };
        if let Some(proposal) = created {
            state.orchestrator.publish_event(
                state,
                OrchEvent::ThreadProposalUpdated {
                    proposal: Box::new(proposal.clone()),
                },
            );
            persisted.push(proposal);
        }
    }
    persisted
}

pub(super) fn build_thread_proposal_context_block(
    db: &Database,
    include_send_message: bool,
) -> String {
    let mut lines = vec![
        "### Proposing New Threads".to_string(),
        "This chat is strictly read-only: you cannot edit files or spawn threads directly. Whenever the user asks to start work or you propose concrete follow-up threads, emit inline JSON blocks wrapped in `<new-thread>` and `</new-thread>` tags (at most 4 per reply) so the user can review and start each thread in one click:".to_string(),
        r#"<new-thread>{"title":"Short action title","prompt":"Self-contained instructions for the new thread","project_id":"<project_id or null>","work_type":"<work_type_slug>","work_key":null}</new-thread>"#.to_string(),
        "- Optional `\"routing_slot\"`: omit to use the work type's default slot, or set a worker slot within its allowed range (e.g. `\"easy\"`, `\"medium\"`, `\"hard\"`, `\"hardest\"`, `\"3d_build\"`, `\"3d_design\"`) when the task is clearly lighter or heavier than usual.".to_string(),
        "- When the new thread must not begin until other threads are merged, add `\"blocked_by\":[\"<task_id>\"]` (thread ids or ticket ids). The app holds it and starts it by itself once every one is merged; if one is cancelled, closed or deleted it stays on hold and the user is told. Never tell the new thread to poll or wait for another thread. Omit the field otherwise.".to_string(),
        "- The block must be valid JSON (escape newlines as \\n and double quotes as \\\").".to_string(),
        "- Use `\"project_id\": null` for repo-less research, or pick an ID from Registered Projects below.".to_string(),
        "- Omit new-thread blocks for pure Q&A when no follow-up thread is requested or warranted.".to_string(),
    ];

    if include_send_message {
        lines.push(String::new());
        lines.push("### Proposing Messages to Existing Threads".to_string());
        lines.push("When the user wants to follow up with, correct, or add requirements to an existing attached or open thread, emit an inline JSON block wrapped in `<send-message>` and `</send-message>` tags (counted toward the 4-block limit per reply):".to_string());
        lines.push(r#"<send-message>{"task_id":"<task_id>","message":"Clear, self-contained follow-up instructions for the thread","title":"Short summary"}</send-message>"#.to_string());
        lines.push("- Use send-message blocks to follow up on an existing attached/open thread using its real `task_id` from the context above; use new-thread blocks only when proposing separate new work.".to_string());
        lines.push("- Only use real `task_id` values present in the context above; never invent a `task_id`.".to_string());
        lines.push("- Omit action cards for pure Q&A when no follow-up message or new thread is requested or warranted.".to_string());
    }

    match runner::open_thread_lines(db, None) {
        Ok(threads) if !threads.is_empty() => {
            lines.push(String::new());
            lines.push("Open Threads (ids for `blocked_by`):".to_string());
            lines.extend(threads);
        }
        Ok(_) => {}
        Err(e) => eprintln!("[orchestrator] cannot list open threads for a side chat: {e}"),
    }

    let projects = db.list_projects().unwrap_or_default();
    if !projects.is_empty() {
        lines.push(String::new());
        lines.push("Registered Projects:".to_string());
        for p in projects {
            lines.push(format!("- `{}` — {} (`{}`)", p.id, p.name, p.path));
        }
    }

    let work_type_index = super::work_types::format_work_type_index_prompt(db);
    if !work_type_index.is_empty() {
        lines.push(String::new());
        lines.push("**Work Type Index:**".to_string());
        lines.push(work_type_index);
    }

    if let Some(feedback_block) = super::work_types::format_routing_feedback_prompt(db, 15) {
        lines.push(String::new());
        lines.push(feedback_block);
    }

    lines.join("\n")
}

fn collect_source_task_ids_for_chat(db: &Database, chat_kind: &str, chat_id: &str) -> Vec<String> {
    let raw_ids: Vec<String> = match chat_kind {
        "standalone" => store::get_standalone_chat(db, chat_id)
            .ok()
            .flatten()
            .map(|chat| {
                chat.context_items
                    .into_iter()
                    .filter(|item| item.kind.trim().eq_ignore_ascii_case("thread"))
                    .map(|item| item.ref_id.trim().to_string())
                    .filter(|id| !id.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
        "plan_side" => store::get_plan_side_chat(db, chat_id)
            .ok()
            .flatten()
            .map(|chat| vec![chat.task_id])
            .unwrap_or_default(),
        "artifact_side" => store::get_artifact_side_chat(db, chat_id)
            .ok()
            .flatten()
            .map(|chat| vec![chat.task_id])
            .unwrap_or_default(),
        "decision" => store::get_decision(db, chat_id)
            .ok()
            .flatten()
            .map(|dec| vec![dec.task_id])
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    let mut seen = std::collections::HashSet::new();
    raw_ids
        .into_iter()
        .filter(|id| seen.insert(id.clone()) && store::get_task(db, id).ok().flatten().is_some())
        .collect()
}

fn collect_source_task_ids(db: &Database, proposal: &OrchThreadProposal) -> Vec<String> {
    collect_source_task_ids_for_chat(db, &proposal.chat_kind, &proposal.chat_id)
}

fn apply_proposal_patch(
    db: &Database,
    existing: &OrchThreadProposal,
    body: &PatchThreadProposalBody,
) -> Result<Option<OrchThreadProposal>, (StatusCode, String)> {
    if existing.kind == ThreadProposalKind::SendMessage {
        return store::update_thread_proposal(
            db,
            &existing.id,
            store::UpdateThreadProposalParams {
                title: body.title.as_deref(),
                prompt: body.prompt.as_deref(),
                ..Default::default()
            },
        )
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e));
    }

    let project_patch: Option<Option<String>> = match body.project_id.as_ref() {
        Some(None) => Some(None),
        Some(Some(raw)) => {
            if is_explicit_no_repo(raw) {
                Some(None)
            } else {
                let resolved = resolve_project_id_value(db, raw).ok_or_else(|| {
                    (
                        StatusCode::BAD_REQUEST,
                        format!("Project '{raw}' not found"),
                    )
                })?;
                Some(Some(resolved))
            }
        }
        None => None,
    };

    let effective_has_project = match &project_patch {
        Some(p) => p.is_some(),
        None => existing.project_id.is_some(),
    };

    if let Some(Some(slot)) = body.routing_slot {
        if !slot.is_worker_slot() {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("Routing slot '{}' is not a worker slot", slot.as_str()),
            ));
        }
    }

    let work_type_patch = body
        .work_type
        .as_deref()
        .map(|raw| normalize_proposal_work_type(db, Some(raw), effective_has_project));

    let routing_slot_patch = match body.routing_slot {
        Some(slot) => Some(slot),
        None => match (&work_type_patch, existing.routing_slot) {
            (Some(new_wt), Some(existing_slot)) if new_wt != &existing.work_type => {
                let settings = db.get_settings().unwrap_or_default();
                let allowed = lookup_work_type(new_wt, &settings.work_type_index_overrides)
                    .is_none_or(|entry| entry.allows_slot(existing_slot));
                if allowed {
                    None
                } else {
                    Some(None)
                }
            }
            _ => None,
        },
    };

    let work_key_patch: Option<Option<String>> = match body.work_key.as_ref() {
        Some(None) => Some(None),
        Some(Some(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Some(None)
            } else {
                let norm = store::normalize_work_key(trimmed)
                    .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
                Some(Some(norm))
            }
        }
        None => None,
    };

    let requested_node_patch: Option<Option<String>> = match body.requested_node_id.as_ref() {
        Some(None) => Some(None),
        Some(Some(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
                Some(None)
            } else if trimmed.eq_ignore_ascii_case("local") {
                Some(Some("local".to_string()))
            } else {
                Some(Some(trimmed.to_string()))
            }
        }
        None => None,
    };

    let blockers_patch = body
        .blocked_by
        .as_ref()
        .map(|ids| resolve_blockers(db, ids))
        .map(|mut blockers| {
            // why: A thread deleted since the card was made keeps the title the card showed.
            for blocker in blockers.iter_mut().filter(|b| b.title.is_empty()) {
                if let Some(known) = existing.blocked_by.iter().find(|b| b.id == blocker.id) {
                    blocker.title.clone_from(&known.title);
                }
            }
            blockers
        });

    store::update_thread_proposal(
        db,
        &existing.id,
        store::UpdateThreadProposalParams {
            blocked_by: blockers_patch.as_deref(),
            title: body.title.as_deref(),
            prompt: body.prompt.as_deref(),
            project_id: project_patch.as_ref().map(|o| o.as_deref()),
            work_type: work_type_patch.as_deref(),
            routing_slot: routing_slot_patch,
            work_key: work_key_patch.as_ref().map(|o| o.as_deref()),
            requested_node_id: requested_node_patch.as_ref().map(|o| o.as_deref()),
        },
    )
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
}

#[inline(never)]
pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/api/orchestrator/thread-proposals/{id}",
            patch(api_patch_thread_proposal),
        )
        .route(
            "/api/orchestrator/thread-proposals/{id}/start",
            post(api_start_thread_proposal),
        )
        .route(
            "/api/orchestrator/thread-proposals/{id}/dismiss",
            post(api_dismiss_thread_proposal),
        )
}

pub(super) async fn api_patch_thread_proposal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<PatchThreadProposalBody>,
) -> Response {
    let existing = match store::get_thread_proposal(&state.db, &id) {
        Ok(Some(p)) => p,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, format!("Thread proposal '{id}' not found")),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if existing.status == ThreadProposalStatus::Started {
        return err_resp(
            StatusCode::CONFLICT,
            format!("Thread proposal '{id}' has already started"),
        );
    }
    let updated = match apply_proposal_patch(&state.db, &existing, &body) {
        Ok(Some(p)) => p,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, format!("Thread proposal '{id}' not found")),
        Err((status, msg)) => return err_resp(status, msg),
    };
    state.orchestrator.publish_event(
        &state,
        OrchEvent::ThreadProposalUpdated {
            proposal: Box::new(updated.clone()),
        },
    );
    Json(ThreadProposalResponse { proposal: updated }).into_response()
}

fn send_message_error_status(error: &str) -> StatusCode {
    let lower = error.to_ascii_lowercase();
    if lower.contains("not found") {
        StatusCode::NOT_FOUND
    } else if lower.contains("blocked")
        || lower.contains("already running")
        || lower.contains("merging")
        || lower.contains("runs on ")
        || lower.contains("away")
        || lower.contains("conflict")
        || error.starts_with(PROJECT_FOLDER_MISSING)
        || error.starts_with(OUTSIDE_WORKTREE_REFUSAL)
    {
        StatusCode::CONFLICT
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

pub(super) async fn api_start_thread_proposal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let patch_body: PatchThreadProposalBody = if body.iter().all(|b| b.is_ascii_whitespace()) {
        PatchThreadProposalBody::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(parsed) => parsed,
            Err(e) => return err_resp(StatusCode::BAD_REQUEST, format!("Invalid JSON body: {e}")),
        }
    };

    let existing = match store::get_thread_proposal(&state.db, &id) {
        Ok(Some(p)) => p,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, format!("Thread proposal '{id}' not found")),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if existing.status != ThreadProposalStatus::Pending {
        return err_resp(
            StatusCode::CONFLICT,
            format!(
                "Thread proposal '{id}' is already {}",
                existing.status.as_str()
            ),
        );
    }

    let has_patch = patch_body.title.is_some()
        || patch_body.prompt.is_some()
        || patch_body.project_id.is_some()
        || patch_body.work_type.is_some()
        || patch_body.routing_slot.is_some()
        || patch_body.work_key.is_some()
        || patch_body.requested_node_id.is_some()
        || patch_body.blocked_by.is_some();
    if has_patch {
        if let Err((status, msg)) = apply_proposal_patch(&state.db, &existing, &patch_body) {
            return err_resp(status, msg);
        }
    }

    let claimed = match store::claim_thread_proposal_for_start(&state.db, &id) {
        Ok(Some(p)) => p,
        Ok(None) => {
            return err_resp(
                StatusCode::CONFLICT,
                format!("Thread proposal '{id}' is already started or dismissed"),
            )
        }
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    if claimed.kind == ThreadProposalKind::SendMessage {
        let Some(target_task_id) = claimed
            .target_task_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            let _ = store::release_thread_proposal_start_claim(&state.db, &id);
            return err_resp(StatusCode::NOT_FOUND, "Target thread no longer exists");
        };

        let send_result = runner::send_or_queue_task_message(
            state.clone(),
            target_task_id.clone(),
            claimed.prompt.clone(),
            Vec::new(),
        )
        .await
        .map_err(|msg| (send_message_error_status(&msg), msg));

        return match send_result {
            Ok((task, queued)) => {
                let outcome = if queued {
                    ThreadProposalDeliveryOutcome::Queued
                } else {
                    ThreadProposalDeliveryOutcome::Started
                };
                let updated =
                    match store::complete_thread_proposal_send(&state.db, &id, outcome) {
                        Ok(Some(p)) => p,
                        Ok(None) => claimed,
                        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
                    };
                state.orchestrator.publish_event(
                    &state,
                    OrchEvent::ThreadProposalUpdated {
                        proposal: Box::new(updated.clone()),
                    },
                );
                Json(json!({
                    "proposal": updated,
                    "task": task,
                }))
                .into_response()
            }
            Err((status, msg)) => {
                let _ = store::release_thread_proposal_start_claim(&state.db, &id);
                err_resp(status, msg)
            }
        };
    }

    if let Some(unknown) = claimed.blocked_by.iter().find(|b| b.title.is_empty()) {
        let _ = store::release_thread_proposal_start_claim(&state.db, &id);
        return err_resp(
            StatusCode::BAD_REQUEST,
            format!(
                "No thread matches “{}”. Remove that blocker to start.",
                unknown.id
            ),
        );
    }

    let source_task_ids = collect_source_task_ids(&state.db, &claimed);
    let spawn_req = SpawnTaskRequest {
        title: claimed.title.clone(),
        goal: Some(claimed.prompt.clone()),
        prompt: Some(claimed.prompt.clone()),
        source_task_ids,
        project_id: claimed.project_id.clone(),
        work_type: Some(claimed.work_type.clone()),
        routing_slot: claimed.routing_slot,
        slot_requested_by_user: true,
        work_key: claimed.work_key.clone(),
        requested_node_id: claimed.requested_node_id.clone(),
        merge_blockers: claimed.blocked_by.clone(),
        consume_pending_launcher_node: false,
        start: true,
        ..Default::default()
    };

    match spawn_orchestrator_task(&state, spawn_req).await {
        Ok(outcome) => {
            let updated = match store::complete_thread_proposal_start(
                &state.db,
                &id,
                &outcome.task.id,
            ) {
                Ok(Some(p)) => p,
                Ok(None) => claimed,
                Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
            };
            state.orchestrator.publish_event(
                &state,
                OrchEvent::ThreadProposalUpdated {
                    proposal: Box::new(updated.clone()),
                },
            );
            Json(json!({
                "proposal": updated,
                "task": outcome.task,
            }))
            .into_response()
        }
        Err(err) => {
            let _ = store::release_thread_proposal_start_claim(&state.db, &id);
            err_resp(err.status_code(), err.into_message())
        }
    }
}

pub(super) async fn api_dismiss_thread_proposal(
    State(state): State<AppState>,
    Path(id): Path<String>,
    body: Bytes,
) -> Response {
    let parsed: DismissThreadProposalBody = if body.iter().all(|b| b.is_ascii_whitespace()) {
        DismissThreadProposalBody::default()
    } else {
        match serde_json::from_slice(&body) {
            Ok(b) => b,
            Err(e) => return err_resp(StatusCode::BAD_REQUEST, format!("Invalid JSON body: {e}")),
        }
    };

    match store::set_thread_proposal_dismissed(&state.db, &id, parsed.dismissed) {
        Ok(updated) => {
            state.orchestrator.publish_event(
                &state,
                OrchEvent::ThreadProposalUpdated {
                    proposal: Box::new(updated.clone()),
                },
            );
            Json(ThreadProposalResponse { proposal: updated }).into_response()
        }
        Err(DismissProposalError::NotFound) => {
            err_resp(StatusCode::NOT_FOUND, format!("Thread proposal '{id}' not found"))
        }
        Err(DismissProposalError::AlreadyStarted) => err_resp(
            StatusCode::CONFLICT,
            format!("Thread proposal '{id}' has already started"),
        ),
        Err(DismissProposalError::Storage(e)) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordination::orchestrator::artifact_side_chat::strip_artifact_edits;
    use crate::coordination::orchestrator::blockers;
    use crate::coordination::orchestrator::decision_chat::read_only_settings;
    use crate::coordination::orchestrator::plan_side_chat::strip_plan_edits;
    use crate::coordination::orchestrator::side_chat_common::{EditTagScanner, ScannerEvent};
    use crate::coordination::orchestrator::store::{
        CreateOrchStandaloneChatParams, CreateOrchTaskParams, UpdateOrchTaskParams,
    };
    use crate::coordination::orchestrator::types::OrchTaskStatus;
    use crate::http::build_router;
    use crate::models::{AttachedContextItem, CreateProjectReq, PatchSettingsReq};
    use crate::runtime::agent_registry::AgentRegistry;
    use serde_json::Value;
    use std::path::PathBuf;
    use tokio::net::TcpListener;
    use uuid::Uuid;

    async fn spawn_test_server() -> (String, AppState, PathBuf) {
        let tmp = std::env::temp_dir().join(format!("roger-tprop-test-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = Database::open(&tmp).unwrap();
        let agents = AgentRegistry::open(&tmp).unwrap();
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

    #[tokio::test]
    async fn thread_proposal_streaming_standalone_chat_strips_tags_and_normalizes() {
        let (base, state, tmp) = spawn_test_server().await;
        let repo_dir = tmp.join("alpha-repo");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let project = state
            .db
            .create_project(
                serde_json::from_value::<CreateProjectReq>(json!({
                    "name": "Alpha Service",
                    "path": repo_dir.to_str().unwrap()
                }))
                .unwrap(),
            )
            .unwrap();

        let ro = read_only_settings(&state);
        assert_eq!(ro.antigravity_permission_mode, "plan");
        assert_eq!(ro.claude_permission_mode, "plan");

        let ctx_block = build_thread_proposal_context_block(&state.db, true);
        assert!(ctx_block.contains("Alpha Service"));
        assert!(ctx_block.contains(&project.id));
        assert!(ctx_block.contains("<new-thread>"));
        assert!(ctx_block.contains("<send-message>"));
        assert!(ctx_block.contains("bounded_feature"));

        let side_ctx_block = build_thread_proposal_context_block(&state.db, false);
        assert!(side_ctx_block.contains("<new-thread>"));
        assert!(!side_ctx_block.contains("<send-message>"));

        let client = reqwest::Client::new();
        let created: Value = client
            .post(format!("{base}/api/orchestrator/side-chats"))
            .json(&json!({
                "model_override": "mock::mock-default",
                "title": "Proposal test"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let chat_id = created["side_chat"]["id"].as_str().unwrap().to_string();

        let prompt_with_blocks = concat!(
            "promptcheck Here are two threads to kick off.\n",
            "<new-thread>{\"title\":\"Fix auth middleware\",\"prompt\":\"Audit and fix JWT expiry check\",\"project_id\":\"alpha service\",\"work_type\":\"nonexistent_slug\",\"work_key\":\"eng-42\"}</new-thread>\n",
            "<new-thread>{\"title\":\"Research caching options\",\"prompt\":\"Compare in-memory caches\",\"project_id\":null,\"work_type\":\"unknown_research\"}</new-thread>\n",
            "Let me know if you want to tweak them."
        );

        let sse_body = client
            .post(format!("{base}/api/orchestrator/side-chats/{chat_id}/stream"))
            .json(&json!({ "content": prompt_with_blocks }))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();

        assert!(
            sse_body.contains("event: thread_proposal"),
            "expected thread_proposal SSE event in:\n{sse_body}"
        );
        assert!(
            sse_body.contains("event: done"),
            "expected done SSE event in:\n{sse_body}"
        );

        let delta_lines: Vec<&str> = sse_body
            .lines()
            .zip(sse_body.lines().skip(1))
            .filter_map(|(ev, data)| (ev == "event: delta").then_some(data))
            .collect();
        let combined_deltas = delta_lines.join("\n");
        assert!(
            !combined_deltas.contains("<new-thread>") && !combined_deltas.contains("</new-thread>"),
            "raw <new-thread> tags leaked into streamed deltas:\n{combined_deltas}"
        );

        let listed: Value = client
            .get(format!("{base}/api/orchestrator/side-chats"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let chat = listed["side_chats"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == chat_id)
            .unwrap();
        let assistant_msg = chat["messages"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .find(|m| m["role"] == "assistant")
            .unwrap();
        let saved_content = assistant_msg["content"].as_str().unwrap();
        assert!(!saved_content.contains("<new-thread>"));
        assert!(!saved_content.contains("</new-thread>"));

        let proposals = assistant_msg["thread_proposals"].as_array().unwrap();
        let auth_prop = proposals
            .iter()
            .find(|p| p["title"] == "Fix auth middleware")
            .expect("Fix auth middleware proposal should be persisted");
        assert!(auth_prop["id"].as_str().unwrap().starts_with("tprop_"));
        assert_eq!(auth_prop["project_id"], project.id);
        assert_eq!(auth_prop["work_type"], "bounded_feature");
        assert_eq!(auth_prop["work_key"], "ENG-42");
        assert_eq!(auth_prop["status"], "pending");

        let research_prop = proposals
            .iter()
            .find(|p| p["title"] == "Research caching options")
            .expect("Research caching options proposal should be persisted");
        assert!(research_prop["project_id"].is_null());
        assert_eq!(research_prop["work_type"], "codebase_research");
        assert_eq!(research_prop["status"], "pending");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn thread_proposal_http_patch_start_conflict_and_dismiss_undo() {
        let (base, state, tmp) = spawn_test_server().await;
        let repo_dir = tmp.join("beta-repo");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let project = state
            .db
            .create_project(
                serde_json::from_value::<CreateProjectReq>(json!({
                    "name": "Beta Repo",
                    "path": repo_dir.to_str().unwrap()
                }))
                .unwrap(),
            )
            .unwrap();

        let source_task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Source audit thread".to_string(),
                goal: "Audit auth".to_string(),
                project_id: Some(project.id.clone()),
                agent_id: "mock".to_string(),
                model: "mock-default".to_string(),
                ..Default::default()
            },
        )
        .unwrap();

        let chat = store::create_standalone_chat(
            &state.db,
            CreateOrchStandaloneChatParams {
                project_id: Some(&project.id),
                title: "Followup planning",
                model_override: Some("mock::mock-default"),
                context_items: &[AttachedContextItem {
                    id: "ctx_t1".to_string(),
                    kind: "thread".to_string(),
                    ref_id: source_task.id.clone(),
                    title: source_task.title.clone(),
                    subtitle: String::new(),
                    snippet: String::new(),
                    url: None,
                    metadata: None,
                }],
            },
        )
        .unwrap();
        let msg = store::add_standalone_chat_message(
            &state.db,
            &chat.id,
            "assistant",
            "Ready to spin up follow-ups.",
            &[],
            &[],
            &[],
            &[],
        )
        .unwrap();

        let p1 = store::create_thread_proposal(
            &state.db,
            CreateThreadProposalParams {
                blocked_by: &[],
                chat_kind: "standalone",
                chat_id: &chat.id,
                message_id: &msg.id,
                kind: ThreadProposalKind::NewThread,
                title: "Initial title",
                prompt: "Initial prompt",
                project_id: None,
                work_type: "codebase_research",
                routing_slot: None,
                work_key: None,
                requested_node_id: None,
                target_task_id: None,
                position: Some(0),
            },
        )
        .unwrap();
        let p2 = store::create_thread_proposal(
            &state.db,
            CreateThreadProposalParams {
                blocked_by: &[],
                chat_kind: "standalone",
                chat_id: &chat.id,
                message_id: &msg.id,
                kind: ThreadProposalKind::NewThread,
                title: "Second proposal",
                prompt: "Second prompt",
                project_id: Some(&project.id),
                work_type: "bounded_feature",
                routing_slot: None,
                work_key: None,
                requested_node_id: None,
                target_task_id: None,
                position: Some(1),
            },
        )
        .unwrap();

        let client = reqwest::Client::new();

        let patched: Value = client
            .patch(format!("{base}/api/orchestrator/thread-proposals/{}", p1.id))
            .json(&json!({
                "title": "Refined auth fix",
                "prompt": "Update JWT validation and add regression tests",
                "project_id": "beta-repo",
                "work_type": "bounded_feature",
                "work_key": "eng-99",
                "requested_node_id": "worker_omarchy"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(patched["proposal"]["title"], "Refined auth fix");
        assert_eq!(patched["proposal"]["project_id"], project.id);
        assert_eq!(patched["proposal"]["work_type"], "bounded_feature");
        assert_eq!(patched["proposal"]["work_key"], "ENG-99");
        assert_eq!(patched["proposal"]["requested_node_id"], "worker_omarchy");

        let routed_from_parser = persist_parsed_proposals(
            &state,
            "standalone",
            &chat.id,
            &msg.id,
            Some(&project.id),
            vec![ParsedProposal::NewThread(ParsedThreadProposal {
                blocked_by: None,
                title: "Routed proposal".to_string(),
                prompt: "Check routed target".to_string(),
                project_id: None,
                work_type: Some("security_or_auth".to_string()),
                routing_slot: None,
                work_key: None,
                requested_node_id: Some("local".to_string()),
            })],
        );
        assert_eq!(routed_from_parser.len(), 1);
        assert_eq!(
            routed_from_parser[0].requested_node_id.as_deref(),
            Some("local")
        );

        let started_resp = client
            .post(format!(
                "{base}/api/orchestrator/thread-proposals/{}/start",
                p1.id
            ))
            .json(&json!({
                "title": "Final auth fix title"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(started_resp.status(), StatusCode::OK);
        let started: Value = started_resp.json().await.unwrap();
        let task_id = started["task"]["id"].as_str().unwrap().to_string();
        assert!(task_id.starts_with("otask_"));
        assert_eq!(started["task"]["title"], "Final auth fix title");
        assert_eq!(started["task"]["work_key"], "ENG-99");
        assert_eq!(started["task"]["requested_node_id"], "worker_omarchy");
        assert_eq!(started["task"]["source_task_ids"], json!([source_task.id]));
        assert_eq!(started["proposal"]["status"], "started");
        assert_eq!(started["proposal"]["spawned_task_id"], task_id);

        let second_start = client
            .post(format!(
                "{base}/api/orchestrator/thread-proposals/{}/start",
                p1.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(second_start.status(), StatusCode::CONFLICT);

        let dismiss_started = client
            .post(format!(
                "{base}/api/orchestrator/thread-proposals/{}/dismiss",
                p1.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(dismiss_started.status(), StatusCode::CONFLICT);

        let dismissed: Value = client
            .post(format!(
                "{base}/api/orchestrator/thread-proposals/{}/dismiss",
                p2.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(dismissed["proposal"]["status"], "dismissed");

        let start_dismissed = client
            .post(format!(
                "{base}/api/orchestrator/thread-proposals/{}/start",
                p2.id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(start_dismissed.status(), StatusCode::CONFLICT);

        let undone: Value = client
            .post(format!(
                "{base}/api/orchestrator/thread-proposals/{}/dismiss",
                p2.id
            ))
            .json(&json!({ "dismissed": false }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(undone["proposal"]["status"], "pending");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn thread_proposal_chained_scanning_with_plan_and_artifact_edits() {
        let raw = concat!(
            "Intro prose. ",
            "<plan-edit>{\"summary\":\"Update step 1\",\"spec_edits\":[],\"question_updates\":[]}</plan-edit>",
            " Middle prose. ",
            "<new-thread>{\"title\":\"Follow-up A\",\"prompt\":\"Do A\"}</new-thread>",
            " Trailing prose."
        );

        let mut plan_scanner = EditTagScanner::new("<plan-edit>", "</plan-edit>");
        let mut proposal_scanner = ThreadProposalScanner::default();
        let mut streamed_text = String::new();
        let mut plan_blocks = Vec::new();
        let mut proposals = Vec::new();

        for chunk in raw.as_bytes().chunks(7) {
            let s = std::str::from_utf8(chunk).unwrap();
            for ev in plan_scanner.push(s) {
                match ev {
                    ScannerEvent::Text(t) => {
                        for pev in proposal_scanner.push(&t) {
                            match pev {
                                ProposalScanEvent::Text(clean) => streamed_text.push_str(&clean),
                                ProposalScanEvent::Block { kind, raw: b } => {
                                    if let Some(p) = parse_proposal_block(kind, &b) {
                                        proposals.push(p);
                                    }
                                }
                            }
                        }
                    }
                    ScannerEvent::EditBlock(b) => plan_blocks.push(b),
                }
            }
        }
        for ev in plan_scanner.finish() {
            if let ScannerEvent::Text(t) = ev {
                for pev in proposal_scanner.push(&t) {
                    match pev {
                        ProposalScanEvent::Text(clean) => streamed_text.push_str(&clean),
                        ProposalScanEvent::Block { kind, raw: b } => {
                            if let Some(p) = parse_proposal_block(kind, &b) {
                                proposals.push(p);
                            }
                        }
                    }
                }
            }
        }
        for pev in proposal_scanner.finish() {
            if let ProposalScanEvent::Text(clean) = pev {
                streamed_text.push_str(&clean);
            }
        }

        assert_eq!(plan_blocks.len(), 1);
        assert_eq!(proposals.len(), 1);
        match &proposals[0] {
            ParsedProposal::NewThread(p) => assert_eq!(p.title, "Follow-up A"),
            other @ ParsedProposal::SendMessage(_) => {
                panic!("expected NewThread proposal, got {other:?}")
            }
        }
        assert_eq!(streamed_text, "Intro prose.  Middle prose.  Trailing prose.");
        assert_eq!(
            strip_thread_proposals(&strip_plan_edits(raw)),
            "Intro prose.  Middle prose.  Trailing prose."
        );

        let artifact_raw = concat!(
            "Before ",
            "<artifact-edit>{\"summary\":\"Fix typo\",\"content_edits\":[]}</artifact-edit>",
            " Between ",
            "<new-thread>{\"title\":\"Follow-up B\",\"prompt\":\"Do B\"}</new-thread>",
            " After"
        );
        assert_eq!(
            strip_thread_proposals(&strip_artifact_edits(artifact_raw)),
            "Before  Between  After"
        );
    }

    #[test]
    fn multi_tag_scanner_interleaved_order_chunk_boundaries_and_strip() {
        let raw = concat!(
            "Intro. ",
            "<send-message>{\"task_id\":\"otask_1\",\"message\":\"Add retry logic\",\"title\":\"Retry\"}</send-message>",
            " Mid. ",
            "<new-thread>{\"title\":\"Docs\",\"prompt\":\"Write docs\"}</new-thread>",
            " Between. ",
            "<send-message>{\"task_id\":\"otask_2\",\"prompt\":\"Check edge cases\"}</send-message>",
            " Outro."
        );

        for chunk_size in [1usize, 3, 5, 11, 29] {
            let mut scanner = ThreadProposalScanner::default();
            let mut text = String::new();
            let mut parsed = Vec::new();
            for chunk in raw.as_bytes().chunks(chunk_size) {
                let s = std::str::from_utf8(chunk).unwrap();
                for ev in scanner.push(s) {
                    match ev {
                        ProposalScanEvent::Text(t) => text.push_str(&t),
                        ProposalScanEvent::Block { kind, raw } => {
                            if let Some(p) = parse_proposal_block(kind, &raw) {
                                parsed.push(p);
                            }
                        }
                    }
                }
            }
            for ev in scanner.finish() {
                if let ProposalScanEvent::Text(t) = ev {
                    text.push_str(&t);
                }
            }

            assert_eq!(text, "Intro.  Mid.  Between.  Outro.");
            assert_eq!(parsed.len(), 3);
            match &parsed[0] {
                ParsedProposal::SendMessage(p) => {
                    assert_eq!(p.task_id.as_deref(), Some("otask_1"));
                    assert_eq!(p.message, "Add retry logic");
                    assert_eq!(p.title.as_deref(), Some("Retry"));
                }
                other @ ParsedProposal::NewThread(_) => {
                    panic!("expected SendMessage at 0, got {other:?}")
                }
            }
            match &parsed[1] {
                ParsedProposal::NewThread(p) => assert_eq!(p.title, "Docs"),
                other @ ParsedProposal::SendMessage(_) => {
                    panic!("expected NewThread at 1, got {other:?}")
                }
            }
            match &parsed[2] {
                ParsedProposal::SendMessage(p) => {
                    assert_eq!(p.task_id.as_deref(), Some("otask_2"));
                    assert_eq!(p.message, "Check edge cases");
                    assert_eq!(p.title.as_deref(), Some("Check edge cases"));
                }
                other @ ParsedProposal::NewThread(_) => {
                    panic!("expected SendMessage at 2, got {other:?}")
                }
            }
        }

        let fenced = concat!(
            "Start\n```json\n",
            "<send-message>{\"task_id\":\"otask_1\",\"message\":\"Hi\"}</send-message>\n",
            "```\nMiddle\n```xml\n",
            "<new-thread>{\"title\":\"T\",\"prompt\":\"P\"}</new-thread>\n",
            "```\nEnd"
        );
        assert_eq!(strip_thread_proposals(fenced), "Start\n\nMiddle\n\nEnd");
        assert!(parse_send_message_proposal_block("{\"task_id\":\"otask_1\",\"message\":\"   \"}").is_none());
    }

    #[tokio::test]
    async fn send_message_target_resolution_and_interleaved_positions() {
        let (_base, state, tmp) = spawn_test_server().await;
        let repo_dir = tmp.join("resolve-repo");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let project = state
            .db
            .create_project(
                serde_json::from_value::<CreateProjectReq>(json!({
                    "name": "Resolve Repo",
                    "path": repo_dir.to_str().unwrap(),
                    "ticket_prefix": "RES"
                }))
                .unwrap(),
            )
            .unwrap();

        let t1 = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "First target".to_string(),
                goal: "Goal 1".to_string(),
                project_id: Some(project.id.clone()),
                work_key: Some("ENG-101".to_string()),
                agent_id: "mock".to_string(),
                model: "mock-default".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        let t2 = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Second target".to_string(),
                goal: "Goal 2".to_string(),
                project_id: Some(project.id.clone()),
                agent_id: "mock".to_string(),
                model: "mock-default".to_string(),
                ..Default::default()
            },
        )
        .unwrap();

        let chat = store::create_standalone_chat(
            &state.db,
            CreateOrchStandaloneChatParams {
                project_id: Some(&project.id),
                title: "Single attached",
                model_override: Some("mock::mock-default"),
                context_items: &[AttachedContextItem {
                    id: "ctx_single".to_string(),
                    kind: "thread".to_string(),
                    ref_id: t1.id.clone(),
                    title: t1.title.clone(),
                    subtitle: String::new(),
                    snippet: String::new(),
                    url: None,
                    metadata: None,
                }],
            },
        )
        .unwrap();
        let msg = store::add_standalone_chat_message(
            &state.db,
            &chat.id,
            "assistant",
            "Proposals",
            &[],
            &[],
            &[],
            &[],
        )
        .unwrap();

        let ticket_key = format!("RES-{}", t2.ticket_number);
        let fallback_r_key = format!("R-{}", t2.ticket_number);
        assert_eq!(
            resolve_target_task_id(&state.db, "standalone", &chat.id, Some(&t1.id)),
            Some(t1.id.clone())
        );
        assert_eq!(
            resolve_target_task_id(&state.db, "standalone", &chat.id, Some("eng-101")),
            Some(t1.id.clone())
        );
        assert_eq!(
            resolve_target_task_id(&state.db, "standalone", &chat.id, Some(&ticket_key)),
            Some(t2.id.clone())
        );
        assert_eq!(
            resolve_target_task_id(&state.db, "standalone", &chat.id, Some(&fallback_r_key)),
            Some(t2.id.clone())
        );
        assert_eq!(
            resolve_target_task_id(&state.db, "standalone", &chat.id, None),
            Some(t1.id.clone())
        );
        assert_eq!(
            resolve_target_task_id(&state.db, "standalone", &chat.id, Some("otask_missing")),
            None
        );

        let persisted = persist_parsed_proposals(
            &state,
            "standalone",
            &chat.id,
            &msg.id,
            Some(&project.id),
            vec![
                ParsedProposal::SendMessage(ParsedSendMessageProposal {
                    task_id: Some("otask_nonexistent".to_string()),
                    message: "Should be dropped".to_string(),
                    title: Some("Dropped".to_string()),
                }),
                ParsedProposal::SendMessage(ParsedSendMessageProposal {
                    task_id: None,
                    message: "Follow up on attached thread".to_string(),
                    title: None,
                }),
                ParsedProposal::NewThread(ParsedThreadProposal {
                    blocked_by: None,
                    title: "New companion thread".to_string(),
                    prompt: "Build companion".to_string(),
                    project_id: None,
                    work_type: None,
                    routing_slot: None,
                    work_key: None,
                    requested_node_id: None,
                }),
                ParsedProposal::SendMessage(ParsedSendMessageProposal {
                    task_id: Some("eng-101".to_string()),
                    message: "Second follow up".to_string(),
                    title: Some("Keyed follow up".to_string()),
                }),
            ],
        );

        assert_eq!(persisted.len(), 3);
        assert_eq!(persisted[0].kind, ThreadProposalKind::SendMessage);
        assert_eq!(persisted[0].target_task_id.as_deref(), Some(t1.id.as_str()));
        assert_eq!(persisted[0].position, 0);
        assert_eq!(persisted[1].kind, ThreadProposalKind::NewThread);
        assert_eq!(persisted[1].position, 1);
        assert_eq!(persisted[2].kind, ThreadProposalKind::SendMessage);
        assert_eq!(persisted[2].target_task_id.as_deref(), Some(t1.id.as_str()));
        assert_eq!(persisted[2].position, 2);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn proposal_node_is_left_auto_unless_chat_names_a_machine() {
        let (_base, state, tmp) = spawn_test_server().await;
        state
            .db
            .patch_settings(PatchSettingsReq {
                node_routing_excluded_nodes: Some(vec!["local".to_string(), "worker_box".to_string()]),
                ..Default::default()
            })
            .unwrap();
        let chat = store::create_standalone_chat(
            &state.db,
            CreateOrchStandaloneChatParams {
                project_id: None,
                title: "Routing",
                model_override: Some("mock::mock-default"),
                context_items: &[],
            },
        )
        .unwrap();
        let msg = store::add_standalone_chat_message(
            &state.db,
            &chat.id,
            "assistant",
            "Proposals",
            &[],
            &[],
            &[],
            &[],
        )
        .unwrap();

        let proposal = |requested: Option<&str>| {
            ParsedProposal::NewThread(ParsedThreadProposal {
                blocked_by: None,
                title: "Thread".to_string(),
                prompt: "Do the thing".to_string(),
                project_id: None,
                work_type: None,
                routing_slot: None,
                work_key: None,
                requested_node_id: requested.map(str::to_string),
            })
        };
        let persisted = persist_parsed_proposals(
            &state,
            "standalone",
            &chat.id,
            &msg.id,
            None,
            vec![
                proposal(None),
                proposal(Some("auto")),
                proposal(Some(" worker_box ")),
                proposal(Some("LOCAL")),
            ],
        );
        let requested: Vec<Option<&str>> = persisted
            .iter()
            .map(|p| p.requested_node_id.as_deref())
            .collect();
        assert_eq!(requested, vec![None, None, Some("worker_box"), Some("local")]);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn send_message_proposal_start_queued_blocked_missing_and_patched() {
        let (base, state, tmp) = spawn_test_server().await;
        let repo_dir = tmp.join("send-repo");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let project = state
            .db
            .create_project(
                serde_json::from_value::<CreateProjectReq>(json!({
                    "name": "Send Repo",
                    "path": repo_dir.to_str().unwrap()
                }))
                .unwrap(),
            )
            .unwrap();

        let busy_task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Busy target".to_string(),
                goal: "Working".to_string(),
                project_id: Some(project.id.clone()),
                agent_id: "mock".to_string(),
                model: "mock-default".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        let _busy_guard = state.orchestrator.register_loop_check(&busy_task.id).await;

        let blocker_task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Blocker thread".to_string(),
                goal: "Blocks another".to_string(),
                project_id: Some(project.id.clone()),
                agent_id: "mock".to_string(),
                model: "mock-default".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        let blocked_task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Blocked target".to_string(),
                goal: "On hold".to_string(),
                project_id: Some(project.id.clone()),
                agent_id: "mock".to_string(),
                model: "mock-default".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        blockers::block(
            &state,
            &blocked_task.id,
            std::slice::from_ref(&blocker_task.id),
            None,
        )
        .await
        .unwrap();

        let deleted_task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Doomed target".to_string(),
                goal: "Will be deleted".to_string(),
                project_id: Some(project.id.clone()),
                agent_id: "mock".to_string(),
                model: "mock-default".to_string(),
                ..Default::default()
            },
        )
        .unwrap();

        let completed_task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Completed target".to_string(),
                goal: "Done".to_string(),
                project_id: Some(project.id.clone()),
                agent_id: "mock".to_string(),
                model: "mock-default".to_string(),
                ..Default::default()
            },
        )
        .unwrap();
        store::update_task(
            &state.db,
            &completed_task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Completed),
                ..Default::default()
            },
        )
        .unwrap();

        let chat = store::create_standalone_chat(
            &state.db,
            CreateOrchStandaloneChatParams {
                project_id: Some(&project.id),
                title: "Send chat",
                model_override: Some("mock::mock-default"),
                context_items: &[],
            },
        )
        .unwrap();
        let msg = store::add_standalone_chat_message(
            &state.db,
            &chat.id,
            "assistant",
            "Send cards",
            &[],
            &[],
            &[],
            &[],
        )
        .unwrap();

        let p_busy = store::create_thread_proposal(
            &state.db,
            CreateThreadProposalParams {
                blocked_by: &[],
                chat_kind: "standalone",
                chat_id: &chat.id,
                message_id: &msg.id,
                kind: ThreadProposalKind::SendMessage,
                title: "Queue on busy",
                prompt: "Original busy prompt",
                project_id: None,
                work_type: "bounded_feature",
                routing_slot: None,
                work_key: None,
                requested_node_id: None,
                target_task_id: Some(&busy_task.id),
                position: Some(0),
            },
        )
        .unwrap();
        let p_blocked = store::create_thread_proposal(
            &state.db,
            CreateThreadProposalParams {
                blocked_by: &[],
                chat_kind: "standalone",
                chat_id: &chat.id,
                message_id: &msg.id,
                kind: ThreadProposalKind::SendMessage,
                title: "Send to blocked",
                prompt: "Should conflict",
                project_id: None,
                work_type: "bounded_feature",
                routing_slot: None,
                work_key: None,
                requested_node_id: None,
                target_task_id: Some(&blocked_task.id),
                position: Some(1),
            },
        )
        .unwrap();
        let p_deleted = store::create_thread_proposal(
            &state.db,
            CreateThreadProposalParams {
                blocked_by: &[],
                chat_kind: "standalone",
                chat_id: &chat.id,
                message_id: &msg.id,
                kind: ThreadProposalKind::SendMessage,
                title: "Send to deleted",
                prompt: "Should 404",
                project_id: None,
                work_type: "bounded_feature",
                routing_slot: None,
                work_key: None,
                requested_node_id: None,
                target_task_id: Some(&deleted_task.id),
                position: Some(2),
            },
        )
        .unwrap();
        let p_completed = store::create_thread_proposal(
            &state.db,
            CreateThreadProposalParams {
                blocked_by: &[],
                chat_kind: "standalone",
                chat_id: &chat.id,
                message_id: &msg.id,
                kind: ThreadProposalKind::SendMessage,
                title: "Reopen completed",
                prompt: "Old draft",
                project_id: None,
                work_type: "bounded_feature",
                routing_slot: None,
                work_key: None,
                requested_node_id: None,
                target_task_id: Some(&completed_task.id),
                position: Some(3),
            },
        )
        .unwrap();

        store::delete_task(&state.db, &deleted_task.id).unwrap();

        let client = reqwest::Client::new();

        let patched: Value = client
            .patch(format!("{base}/api/orchestrator/thread-proposals/{}", p_busy.id))
            .json(&json!({
                "title": "Edited busy title",
                "prompt": "Updated queued follow-up"
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(patched["proposal"]["title"], "Edited busy title");
        assert_eq!(patched["proposal"]["prompt"], "Updated queued follow-up");

        let busy_resp = client
            .post(format!("{base}/api/orchestrator/thread-proposals/{}/start", p_busy.id))
            .send()
            .await
            .unwrap();
        assert_eq!(busy_resp.status(), StatusCode::OK);
        let busy_json: Value = busy_resp.json().await.unwrap();
        assert_eq!(busy_json["proposal"]["status"], "started");
        assert_eq!(busy_json["proposal"]["delivery_outcome"], "queued");
        assert_eq!(busy_json["task"]["id"], busy_task.id);
        let queued_msgs = store::list_queued_messages(&state.db, &busy_task.id).unwrap();
        assert_eq!(queued_msgs.len(), 1);
        assert_eq!(queued_msgs[0].content, "Updated queued follow-up");

        let blocked_resp = client
            .post(format!("{base}/api/orchestrator/thread-proposals/{}/start", p_blocked.id))
            .send()
            .await
            .unwrap();
        assert_eq!(blocked_resp.status(), StatusCode::CONFLICT);
        let p_blocked_after = store::get_thread_proposal(&state.db, &p_blocked.id).unwrap().unwrap();
        assert_eq!(p_blocked_after.status, ThreadProposalStatus::Pending);
        assert_eq!(p_blocked_after.delivery_outcome, None);

        let deleted_resp = client
            .post(format!("{base}/api/orchestrator/thread-proposals/{}/start", p_deleted.id))
            .send()
            .await
            .unwrap();
        assert_eq!(deleted_resp.status(), StatusCode::NOT_FOUND);
        let p_deleted_after = store::get_thread_proposal(&state.db, &p_deleted.id).unwrap().unwrap();
        assert_eq!(p_deleted_after.status, ThreadProposalStatus::Pending);
        assert_eq!(p_deleted_after.delivery_outcome, None);

        let completed_resp = client
            .post(format!("{base}/api/orchestrator/thread-proposals/{}/start", p_completed.id))
            .json(&json!({ "prompt": "Reopen and verify fix" }))
            .send()
            .await
            .unwrap();
        assert_eq!(completed_resp.status(), StatusCode::OK);
        let completed_json: Value = completed_resp.json().await.unwrap();
        assert_eq!(completed_json["proposal"]["status"], "started");
        assert_eq!(completed_json["proposal"]["delivery_outcome"], "started");
        assert_eq!(completed_json["proposal"]["prompt"], "Reopen and verify fix");
        assert_eq!(completed_json["task"]["id"], completed_task.id);
        let task_msgs = store::list_task_messages(&state.db, &completed_task.id).unwrap();
        assert!(task_msgs.iter().any(|m| m.role == "user" && m.content == "Reopen and verify fix"));

        state.orchestrator.unregister_loop_check(&busy_task.id).await;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn thread_proposal_routing_slot_parse_persist_patch_and_start() {
        let (base, state, tmp) = spawn_test_server().await;
        let repo_dir = tmp.join("slot-repo");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let project = state
            .db
            .create_project(
                serde_json::from_value::<CreateProjectReq>(json!({
                    "name": "Slot Repo",
                    "path": repo_dir.to_str().unwrap()
                }))
                .unwrap(),
            )
            .unwrap();

        let chat = store::create_standalone_chat(
            &state.db,
            CreateOrchStandaloneChatParams {
                project_id: Some(&project.id),
                title: "Slot chat",
                model_override: Some("mock::mock-default"),
                context_items: &[],
            },
        )
        .unwrap();
        let msg = store::add_standalone_chat_message(
            &state.db,
            &chat.id,
            "assistant",
            "Slot proposals",
            &[],
            &[],
            &[],
            &[],
        )
        .unwrap();

        let parsed_valid = parse_thread_proposal_block(
            r#"{"title":"Hard feature","prompt":"Build it","work_type":"bounded_feature","routing_slot":"hard"}"#,
        )
        .unwrap();
        assert_eq!(parsed_valid.routing_slot.as_deref(), Some("hard"));

        let parsed_alias = parse_thread_proposal_block(
            r#"{"title":"Easy feature","prompt":"Small change","work_type":"bounded_feature","slot":"easy"}"#,
        )
        .unwrap();
        assert_eq!(parsed_alias.routing_slot.as_deref(), Some("easy"));

        let parsed_out_of_range = parse_thread_proposal_block(
            r#"{"title":"Too hard for bounded","prompt":"Out of range","work_type":"bounded_feature","routing_slot":"hardest"}"#,
        )
        .unwrap();

        let parsed_invalid = parse_thread_proposal_block(
            r#"{"title":"Non-worker slot","prompt":"Should drop","work_type":"bounded_feature","routing_slot":"dispatch"}"#,
        )
        .unwrap();

        let persisted = persist_parsed_proposals(
            &state,
            "standalone",
            &chat.id,
            &msg.id,
            Some(&project.id),
            vec![
                ParsedProposal::NewThread(parsed_valid),
                ParsedProposal::NewThread(parsed_alias),
                ParsedProposal::NewThread(parsed_out_of_range),
                ParsedProposal::NewThread(parsed_invalid),
            ],
        );
        assert_eq!(persisted.len(), 4);
        assert_eq!(persisted[0].routing_slot, Some(RoutingSlot::Hard));
        assert_eq!(persisted[1].routing_slot, Some(RoutingSlot::Easy));
        assert_eq!(persisted[2].routing_slot, None);
        assert_eq!(persisted[3].routing_slot, None);

        let reloaded = store::get_thread_proposal(&state.db, &persisted[0].id)
            .unwrap()
            .unwrap();
        assert_eq!(reloaded.routing_slot, Some(RoutingSlot::Hard));

        state
            .db
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE orch_thread_proposals SET routing_slot = NULL WHERE id = ?1",
                    rusqlite::params![&persisted[1].id],
                )
                .map_err(|e| e.to_string())
            })
            .unwrap();
        let legacy_null = store::get_thread_proposal(&state.db, &persisted[1].id)
            .unwrap()
            .unwrap();
        assert_eq!(legacy_null.routing_slot, None);

        let client = reqwest::Client::new();

        let invalid_patch = client
            .patch(format!(
                "{base}/api/orchestrator/thread-proposals/{}",
                persisted[2].id
            ))
            .json(&json!({ "routing_slot": "chat" }))
            .send()
            .await
            .unwrap();
        assert_eq!(invalid_patch.status(), StatusCode::BAD_REQUEST);

        let set_easy: Value = client
            .patch(format!(
                "{base}/api/orchestrator/thread-proposals/{}",
                persisted[2].id
            ))
            .json(&json!({ "routing_slot": "easy" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(set_easy["proposal"]["routing_slot"], "easy");

        let cleared_on_wt_change: Value = client
            .patch(format!(
                "{base}/api/orchestrator/thread-proposals/{}",
                persisted[2].id
            ))
            .json(&json!({ "work_type": "security_or_auth" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(cleared_on_wt_change["proposal"]["work_type"], "security_or_auth");
        assert!(cleared_on_wt_change["proposal"]["routing_slot"].is_null());

        let set_hard: Value = client
            .patch(format!(
                "{base}/api/orchestrator/thread-proposals/{}",
                persisted[2].id
            ))
            .json(&json!({ "routing_slot": "hard" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(set_hard["proposal"]["routing_slot"], "hard");

        let kept_on_wt_change: Value = client
            .patch(format!(
                "{base}/api/orchestrator/thread-proposals/{}",
                persisted[2].id
            ))
            .json(&json!({ "work_type": "bounded_feature" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(kept_on_wt_change["proposal"]["work_type"], "bounded_feature");
        assert_eq!(kept_on_wt_change["proposal"]["routing_slot"], "hard");

        let explicit_clear: Value = client
            .patch(format!(
                "{base}/api/orchestrator/thread-proposals/{}",
                persisted[2].id
            ))
            .json(&json!({ "routing_slot": null }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(explicit_clear["proposal"]["routing_slot"].is_null());

        let started_resp = client
            .post(format!(
                "{base}/api/orchestrator/thread-proposals/{}/start",
                persisted[0].id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(started_resp.status(), StatusCode::OK);
        let started: Value = started_resp.json().await.unwrap();
        assert_eq!(started["proposal"]["routing_slot"], "hard");
        assert_eq!(started["task"]["routing_slot"], "hard");

        let started_with_override = client
            .post(format!(
                "{base}/api/orchestrator/thread-proposals/{}/start",
                persisted[3].id
            ))
            .json(&json!({ "routing_slot": "easy" }))
            .send()
            .await
            .unwrap();
        assert_eq!(started_with_override.status(), StatusCode::OK);
        let started_override_json: Value = started_with_override.json().await.unwrap();
        assert_eq!(started_override_json["proposal"]["routing_slot"], "easy");
        assert_eq!(started_override_json["task"]["routing_slot"], "easy");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
