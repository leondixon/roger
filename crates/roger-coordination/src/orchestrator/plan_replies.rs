//! Side conversations started from quoted text on a pending Plan Card.

use super::domain_context::{self, DomainContextDetail};
use super::fallback;
use super::decision_chat::{
    decision_chat_messages_to_history, decision_chat_session_id, read_only_settings,
    resolve_primary_plan_markdown, upsert_tool_call,
};
use super::routes::resolve_decision_locked;
use super::store::{self, CreateOrchPlanReplyParams};
use super::update_hold::HUB_UPDATE_WAIT_REASON;
use super::types::{
    cap_text, compact_single_line, OrchDecision, OrchEvent, OrchPlanChange, OrchPlanReply,
    OrchPlanReplyQuote, OrchTask, OrchTaskStatus,
};
use crate::db::Database;
use crate::state::AppState;
use crate::models::{Attachment, ToolCallRecord};
use crate::runtime::acp_manager::{AcpStreamEvent, AcpTurnRequest};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

const MAX_GOAL_CONTEXT_CHARS: usize = 1_600;
const MAX_PLAN_CONTEXT_CHARS: usize = 30_000;
const MAX_REPLY_TITLE_CHARS: usize = 60;
const SPLIT_TIMEOUT: Duration = Duration::from_secs(20);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(150);
const CHANGE_OPEN: &str = "<plan-change>";
const CHANGE_CLOSE: &str = "</plan-change>";

type ApiError = (StatusCode, String);

fn internal(e: String) -> ApiError {
    (StatusCode::INTERNAL_SERVER_ERROR, e)
}

fn conflict(msg: impl Into<String>) -> ApiError {
    (StatusCode::CONFLICT, msg.into())
}

fn bad_request(msg: impl Into<String>) -> ApiError {
    (StatusCode::BAD_REQUEST, msg.into())
}

fn respond<T: IntoResponse>(result: Result<T, ApiError>) -> Response {
    match result {
        Ok(body) => body.into_response(),
        Err((status, msg)) => (status, Json(json!({ "error": msg }))).into_response(),
    }
}

/// Runs `work` to completion even if the client disconnects.
async fn detached<T: Send + 'static>(
    work: impl std::future::Future<Output = Result<T, ApiError>> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::spawn(work)
        .await
        .map_err(|e| internal(format!("Plan reply request terminated unexpectedly: {e}")))?
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NotePiece {
    pub text: String,
    pub quote: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ReplyDraft {
    pub title: String,
    pub content: String,
    pub quotes: Vec<OrchPlanReplyQuote>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PieceGroup {
    pub title: Option<String>,
    pub pieces: Vec<usize>,
}

fn push_sentences(pieces: &mut Vec<NotePiece>, text: &str) {
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((_, c)) = chars.next() {
        let ends = c == '\n'
            || (matches!(c, '.' | '!' | '?')
                && chars.peek().is_none_or(|(_, next)| next.is_whitespace()));
        if !ends {
            continue;
        }
        while chars.peek().is_some_and(|(_, next)| next.is_whitespace()) {
            chars.next();
        }
        let end = chars.peek().map_or(text.len(), |(i, _)| *i);
        pieces.push(NotePiece {
            text: text[start..end].to_string(),
            quote: None,
        });
        start = end;
    }
    if start < text.len() {
        pieces.push(NotePiece {
            text: text[start..].to_string(),
            quote: None,
        });
    }
}

/// Ordered pieces of a note: each quote token, and the sentences between them.
/// Concatenating the pieces gives back `content`.
pub(super) fn split_note_pieces(content: &str, quotes: &[OrchPlanReplyQuote]) -> Vec<NotePiece> {
    let mut pieces = Vec::new();
    let mut seen = vec![0usize; quotes.len()];
    let mut pos = 0;
    while let Some((start, first)) = quotes
        .iter()
        .enumerate()
        .filter(|(_, q)| !q.label.is_empty())
        .filter_map(|(i, q)| content[pos..].find(&q.label).map(|at| (pos + at, i)))
        .min_by_key(|(at, i)| (*at, usize::MAX - quotes[*i].label.len(), *i))
    {
        let label = &quotes[first].label;
        // The same text quoted twice: hand out each matching quote in turn.
        let same: Vec<usize> = (0..quotes.len())
            .filter(|i| quotes[*i].label == *label)
            .collect();
        let quote = same[seen[first].min(same.len() - 1)];
        seen[first] += 1;
        push_sentences(&mut pieces, &content[pos..start]);
        pieces.push(NotePiece {
            text: label.clone(),
            quote: Some(quote),
        });
        pos = start + label.len();
    }
    push_sentences(&mut pieces, &content[pos..]);

    let mut merged: Vec<NotePiece> = Vec::with_capacity(pieces.len());
    let mut leading = String::new();
    for mut piece in pieces {
        if piece.quote.is_none() && piece.text.trim().is_empty() {
            match merged.last_mut() {
                Some(previous) => previous.text.push_str(&piece.text),
                None => leading.push_str(&piece.text),
            }
            continue;
        }
        if !leading.is_empty() {
            piece.text.insert_str(0, &leading);
            leading.clear();
        }
        merged.push(piece);
    }
    merged
}

#[derive(Deserialize)]
struct SortedNote {
    replies: Vec<SortedReply>,
}

#[derive(Deserialize)]
struct SortedReply {
    #[serde(default)]
    title: String,
    #[serde(default)]
    pieces: Vec<serde_json::Value>,
}

/// Turns the sorting agent's answer into groups covering every piece, or `None` when the
/// answer is unusable.
pub(super) fn parse_sorted_groups(raw: &str, pieces: &[NotePiece]) -> Option<Vec<PieceGroup>> {
    let json = raw.get(raw.find('{')?..=raw.rfind('}')?)?;
    let sorted: SortedNote = serde_json::from_str(json).ok()?;

    let mut owner: Vec<Option<usize>> = vec![None; pieces.len()];
    let mut titles: Vec<Option<String>> = Vec::new();
    for reply in sorted.replies {
        let mut claimed = false;
        for index in reply.pieces.iter().filter_map(|v| v.as_u64()) {
            if let Some(slot @ None) = owner.get_mut(index as usize) {
                *slot = Some(titles.len());
                claimed = true;
            }
        }
        if claimed {
            let title = compact_single_line(&reply.title, MAX_REPLY_TITLE_CHARS);
            titles.push((!title.is_empty()).then_some(title));
        }
    }
    if titles.is_empty() {
        return None;
    }

    let mut start = 0;
    while start < pieces.len() {
        if owner[start].is_some() {
            start += 1;
            continue;
        }
        let end = (start..pieces.len())
            .find(|i| owner[*i].is_some())
            .unwrap_or(pieces.len());
        let run = &pieces[start..end];
        let words: usize = run
            .iter()
            .map(|p| {
                p.text
                    .split_whitespace()
                    .filter(|w| w.chars().any(char::is_alphanumeric))
                    .count()
            })
            .sum();
        let neighbour = if run.iter().any(|p| p.quote.is_some()) || words >= 3 {
            None
        } else {
            start
                .checked_sub(1)
                .and_then(|i| owner[i])
                .or_else(|| owner.get(end).copied().flatten())
        };
        let group = neighbour.unwrap_or_else(|| {
            titles.push(None);
            titles.len() - 1
        });
        owner[start..end].fill(Some(group));
        start = end;
    }

    let mut groups: Vec<PieceGroup> = titles
        .into_iter()
        .enumerate()
        .map(|(group, title)| PieceGroup {
            title,
            pieces: (0..pieces.len())
                .filter(|i| owner[*i] == Some(group))
                .collect(),
        })
        .collect();
    groups.sort_by_key(|g| g.pieces.first().copied());
    Some(groups)
}

/// One group per quote, each with the text that follows it; leading text joins the first.
pub(super) fn fallback_groups(pieces: &[NotePiece]) -> Vec<PieceGroup> {
    let mut starts: Vec<usize> = (0..pieces.len())
        .filter(|i| pieces[*i].quote.is_some())
        .collect();
    match starts.first_mut() {
        Some(first) => *first = 0,
        None => starts.push(0),
    }
    starts
        .iter()
        .enumerate()
        .map(|(n, start)| PieceGroup {
            title: None,
            pieces: (*start..starts.get(n + 1).copied().unwrap_or(pieces.len())).collect(),
        })
        .collect()
}

fn title_from_text(text: &str) -> String {
    let text = text.trim_start_matches(|c: char| !c.is_alphanumeric());
    let mut chars = text.chars();
    let capitalised: String = chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default();
    compact_single_line(&capitalised, MAX_REPLY_TITLE_CHARS)
}

pub(super) fn draft_replies(
    pieces: &[NotePiece],
    quotes: &[OrchPlanReplyQuote],
    groups: Vec<PieceGroup>,
) -> Vec<ReplyDraft> {
    let unmatched: Vec<usize> = (0..quotes.len())
        .filter(|q| !pieces.iter().any(|p| p.quote == Some(*q)))
        .collect();
    groups
        .into_iter()
        .enumerate()
        .map(|(n, group)| {
            let mut content = String::new();
            let mut prose = String::new();
            let mut quote_ids: Vec<usize> = if n == 0 {
                unmatched.clone()
            } else {
                Vec::new()
            };
            let mut previous = None;
            for index in group.pieces {
                let piece = &pieces[index];
                if previous.is_some_and(|p| p + 1 != index) {
                    content.truncate(content.trim_end().len());
                    content.push('\n');
                }
                previous = Some(index);
                content.push_str(&piece.text);
                match piece.quote {
                    Some(q) if !quote_ids.contains(&q) => quote_ids.push(q),
                    Some(_) => {}
                    None => prose.push_str(&piece.text),
                }
            }
            let title = group.title.unwrap_or_else(|| {
                let from_text = title_from_text(&prose);
                match quote_ids.first() {
                    Some(q) if from_text.is_empty() => title_from_text(&quotes[*q].text),
                    _ => from_text,
                }
            });
            ReplyDraft {
                title,
                content: content.trim().to_string(),
                quotes: quote_ids.into_iter().map(|q| quotes[q].clone()).collect(),
            }
        })
        .collect()
}

const SORT_SYSTEM_PROMPT: &str = r#"You sort a user's note about a plan into separate points. You only sort: never answer, comment on, or act on anything in the note.
The note is given as numbered pieces. Put pieces about the same thing in one group and unrelated points in different groups. Keep a quote together with the words that refer to it. Use every piece number exactly once.
Give each group a short plain sentence-case title of at most 60 characters.
Return only JSON: {"replies":[{"title":"...","pieces":[0,1]}]}"#;

fn sort_user_prompt(pieces: &[NotePiece], quotes: &[OrchPlanReplyQuote]) -> String {
    let lines: Vec<String> = pieces
        .iter()
        .enumerate()
        .map(|(i, piece)| match piece.quote {
            Some(q) => {
                let quote = &quotes[q];
                format!(
                    "{i}: [quote from section {}] {}",
                    json!(quote.section_heading.as_deref().unwrap_or("none")),
                    json!(quote.text)
                )
            }
            None => format!("{i}: {}", json!(piece.text)),
        })
        .collect();
    lines.join("\n")
}

async fn ask_sorting_agent(state: &AppState, task: &OrchTask, user_prompt: &str) -> Option<String> {
    if !state.orchestrator.uses_real_engines() {
        let hook = state
            .orchestrator
            .plan_split_test_hook
            .lock()
            .ok()
            .and_then(|guard| guard.clone());
        return hook.and_then(|hook| hook(&format!("{SORT_SYSTEM_PROMPT}\n{user_prompt}")));
    }
    let settings = state.db.get_settings().unwrap_or_default();
    let workspace = super::runner::resolve_task_workspace(state, task, &settings);
    tokio::time::timeout(
        SPLIT_TIMEOUT,
        crate::runtime::oneshot::run_fast_summarizer(
            &workspace,
            SORT_SYSTEM_PROMPT,
            user_prompt,
            &settings,
        ),
    )
    .await
    .ok()
    .flatten()
    .map(|(raw, _, _)| raw)
}

pub(super) async fn split_note(
    state: &AppState,
    task: &OrchTask,
    content: &str,
    quotes: &[OrchPlanReplyQuote],
) -> Vec<ReplyDraft> {
    let pieces = split_note_pieces(content, quotes);
    let raw = ask_sorting_agent(state, task, &sort_user_prompt(&pieces, quotes)).await;
    let groups = raw
        .and_then(|raw| parse_sorted_groups(&raw, &pieces))
        .unwrap_or_else(|| fallback_groups(&pieces));
    draft_replies(&pieces, quotes, groups)
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum PlanChangeOutcome {
    Unchanged,
    /// A block was started but none could be read.
    Unreadable,
    Withdrawn,
    Proposed(OrchPlanChange),
}

fn parse_change_block(inner: &str) -> Option<PlanChangeOutcome> {
    let inner = inner.trim();
    let inner = inner
        .strip_prefix("```json")
        .or_else(|| inner.strip_prefix("```"))
        .map(|rest| rest.strip_suffix("```").unwrap_or(rest).trim())
        .unwrap_or(inner);
    if inner.eq_ignore_ascii_case("none") {
        return Some(PlanChangeOutcome::Withdrawn);
    }
    let mut change: OrchPlanChange = serde_json::from_str(inner).ok()?;
    change
        .edits
        .retain(|e| !e.before.is_empty() || !e.after.is_empty());
    if change.edits.is_empty() && change.summary.trim().is_empty() {
        return None;
    }
    Some(PlanChangeOutcome::Proposed(change))
}

/// The last well-formed `<plan-change>` block wins.
pub(super) fn parse_plan_change(content: &str) -> PlanChangeOutcome {
    content
        .rmatch_indices(CHANGE_OPEN)
        .find_map(|(start, _)| {
            let inner = &content[start + CHANGE_OPEN.len()..];
            parse_change_block(&inner[..inner.find(CHANGE_CLOSE)?])
        })
        .unwrap_or(if content.contains(CHANGE_OPEN) {
            PlanChangeOutcome::Unreadable
        } else {
            PlanChangeOutcome::Unchanged
        })
}

fn strip_fence_opener(text: &str) -> Option<&str> {
    let text = text.trim_end();
    text.strip_suffix("```json")
        .or_else(|| text.strip_suffix("```xml"))
}

/// Removes complete, unclosed and partially streamed `<plan-change>` blocks.
pub(super) fn strip_plan_change(content: &str) -> String {
    let mut out = String::new();
    let mut rest = content;
    while let Some(start) = rest.find(CHANGE_OPEN) {
        let head = &rest[..start];
        let after_open = &rest[start + CHANGE_OPEN.len()..];
        let tail = after_open
            .find(CHANGE_CLOSE)
            .map(|end| &after_open[end + CHANGE_CLOSE.len()..]);
        let fenced_head = strip_fence_opener(head);
        match tail {
            Some(tail) => {
                let (head, tail) = match (fenced_head, tail.trim_start().strip_prefix("```")) {
                    (Some(head), Some(tail)) => (head, tail),
                    _ => (head, tail),
                };
                out.push_str(head);
                rest = tail;
            }
            None => {
                out.push_str(fenced_head.unwrap_or(head));
                rest = "";
            }
        }
    }
    let partial = (1..CHANGE_OPEN.len())
        .rev()
        .find(|len| rest.ends_with(&CHANGE_OPEN[..*len]));
    match partial {
        Some(len) => {
            let head = &rest[..rest.len() - len];
            out.push_str(strip_fence_opener(head).unwrap_or(head));
        }
        None => out.push_str(rest),
    }
    out.trim().to_string()
}

fn with_clean_messages(db: &Database, mut reply: OrchPlanReply) -> Result<OrchPlanReply, String> {
    reply.messages = store::list_decision_chat_messages(db, &reply.decision_id, Some(&reply.id))?;
    for message in &mut reply.messages {
        if message.role == "assistant" {
            message.content = strip_plan_change(&message.content);
        }
    }
    Ok(reply)
}

fn load_reply(db: &Database, id: &str) -> Result<OrchPlanReply, ApiError> {
    let reply = store::get_plan_reply(db, id)
        .map_err(internal)?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("Plan reply '{id}' not found"),
            )
        })?;
    with_clean_messages(db, reply).map_err(internal)
}

pub(super) fn list_for_snapshot(db: &Database) -> Vec<OrchPlanReply> {
    store::list_plan_replies_for_pending_tasks(db)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|reply| with_clean_messages(db, reply).ok())
        .collect()
}

fn publish_reply(state: &AppState, reply_id: &str) {
    match load_reply(&state.db, reply_id) {
        Ok(reply) => state
            .orchestrator
            .publish_event(state, OrchEvent::PlanReplyUpdated { reply }),
        Err((_, e)) => eprintln!("[plan_replies] could not publish {reply_id}: {e}"),
    }
}

fn evict_reply_session(state: &AppState, decision_id: &str, reply_id: &str) {
    let manager = state.acp_manager.clone();
    let session_id = decision_chat_session_id(decision_id, reply_id);
    tokio::spawn(async move {
        manager.evict_chat_sessions(&session_id).await;
    });
}

async fn stop_reply(state: &AppState, reply: &OrchPlanReply) {
    state.orchestrator.cancel_plan_reply_turn(&reply.id).await;
    evict_reply_session(state, &reply.decision_id, &reply.id);
}

pub(super) async fn stop_task_replies(state: &AppState, task_id: &str) {
    for reply in store::list_task_plan_replies(&state.db, task_id).unwrap_or_default() {
        stop_reply(state, &reply).await;
    }
}

/// Dismisses whatever is still open once the plan itself has been resolved or dismissed.
pub(super) async fn close_open_replies(state: &AppState, decision_id: &str) -> Result<(), String> {
    for reply in store::list_plan_replies(&state.db, decision_id)? {
        if store::dismiss_plan_reply(&state.db, &reply.id)? {
            stop_reply(state, &reply).await;
            publish_reply(state, &reply.id);
        }
    }
    Ok(())
}

pub(super) struct AgreedChanges {
    pub prompt: String,
    pub attachments: Vec<Attachment>,
}

/// What the plan's thread needs to hear about applied replies and held notes.
pub(super) fn agreed_changes(
    db: &Database,
    decision_id: &str,
    is_revise: bool,
) -> Result<Option<AgreedChanges>, String> {
    let mut sections = Vec::new();
    let mut attachments = Vec::new();
    for reply in store::list_plan_replies(db, decision_id)? {
        if reply.status != "applied" {
            continue;
        }
        if reply.kind == "note" {
            let messages = store::list_decision_chat_messages(db, decision_id, Some(&reply.id))?;
            let mut lines = vec![format!("### {} (note on the whole plan)", reply.title)];
            for message in messages {
                lines.push(message.content);
                attachments.extend(message.attachments);
            }
            sections.push(lines.join("\n"));
        } else if let Some(change) = reply.proposed_change {
            let mut lines = vec![format!("### {}", reply.title), change.summary];
            for edit in change.edits {
                lines.push(format!(
                    "\nSection: {}",
                    edit.section_heading.as_deref().unwrap_or("(not specified)")
                ));
                lines.push(if edit.before.is_empty() {
                    "<before>(nothing: this text is new)</before>".to_string()
                } else {
                    format!("<before>\n{}\n</before>", edit.before)
                });
                lines.push(if edit.after.is_empty() {
                    "<after>(remove the text above)</after>".to_string()
                } else {
                    format!("<after>\n{}\n</after>", edit.after)
                });
            }
            sections.push(lines.join("\n"));
        }
    }
    if sections.is_empty() {
        return Ok(None);
    }
    let instruction = if is_revise {
        "Use the agreed wording exactly and reconcile any changes that overlap. Keep the mockups and decision questions in step with these changes and leave everything else unchanged. Do not add a section about these replies: the Plan Card already lists them."
    } else {
        "These changes were agreed but are not in the published plan yet. They must be included in the build."
    };
    Ok(Some(AgreedChanges {
        prompt: format!(
            "## Changes agreed in plan replies\n\n{}\n\n{instruction}",
            sections.join("\n\n")
        ),
        attachments,
    }))
}

/// why: a card whose outcome never reached its thread has to be answerable again.
pub(super) fn reopen_card(state: &AppState, decision_id: &str) -> Result<(), String> {
    let Some(decision) = store::reopen_decision(&state.db, decision_id)? else {
        return Ok(());
    };
    let task_title = store::get_task(&state.db, &decision.task_id)?
        .map(|t| t.title)
        .unwrap_or_default();
    let artifacts = store::list_artifacts(&state.db, Some(&decision.task_id))?
        .into_iter()
        .filter(|a| a.decision_id.as_deref() == Some(decision_id))
        .collect();
    state.orchestrator.publish_event(
        state,
        OrchEvent::DecisionRequested {
            decision,
            task_title,
            artifacts,
        },
    );
    Ok(())
}

fn pending_plan(db: &Database, decision_id: &str) -> Result<OrchDecision, ApiError> {
    let decision = store::get_decision(db, decision_id)
        .map_err(internal)?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                format!("Decision '{decision_id}' not found"),
            )
        })?;
    if decision.kind != "plan" {
        return Err(bad_request(format!(
            "Decision '{decision_id}' is not a plan"
        )));
    }
    if decision.status != "pending" {
        return Err(conflict(format!(
            "Decision '{decision_id}' is already {}",
            decision.status
        )));
    }
    Ok(decision)
}

#[cfg(test)]
pub(super) fn build_reply_context_block(
    task: &OrchTask,
    decision: &OrchDecision,
    quotes: &[OrchPlanReplyQuote],
    mockup_titles: &[String],
    plan_markdown: Option<&str>,
    resend_change: bool,
) -> String {
    build_reply_context_block_with_domain(
        task,
        decision,
        quotes,
        mockup_titles,
        plan_markdown,
        resend_change,
        None,
    )
}

pub(super) fn build_reply_context_block_with_domain(
    task: &OrchTask,
    decision: &OrchDecision,
    quotes: &[OrchPlanReplyQuote],
    mockup_titles: &[String],
    plan_markdown: Option<&str>,
    resend_change: bool,
    domain_map: Option<&str>,
) -> String {
    let mut sections = vec![
        "## Plan Reply (Strictly Read-Only)".to_string(),
        "You are replying to one point the user raised about a pending Plan Card in Roger. Their other points are handled in separate replies.".to_string(),
        "STRICT RULES:".to_string(),
        "- Stay STRICTLY read-only: NEVER edit files, create files, run mutating commands, or try to resolve/dismiss the plan card.".to_string(),
        "- You may read and search files in the working repository when needed to verify factual details before answering.".to_string(),
        "- Answer briefly, in plain English.".to_string(),
        domain_context::SIDE_CHAT_DOMAIN_GUIDANCE.to_string(),
        String::new(),
        format!("### Thread: {}", task.title),
    ];
    if !task.goal.trim().is_empty() {
        sections.push(format!(
            "Goal: {}",
            cap_text(&task.goal, MAX_GOAL_CONTEXT_CHARS)
        ));
    }

    sections.push(String::new());
    sections.push(format!("### Plan: {}", decision.title));
    if let Some(markdown) = plan_markdown.map(str::trim).filter(|s| !s.is_empty()) {
        sections.push(cap_text(markdown, MAX_PLAN_CONTEXT_CHARS));
    }
    if !decision.questions.is_empty() {
        sections.push(String::new());
        sections.push("### Decision questions on the card".to_string());
        sections.extend(decision.questions.iter().map(|q| format!("- {}", q.prompt)));
    }
    if !mockup_titles.is_empty() {
        sections.push(String::new());
        sections.push("### Mockups on the card".to_string());
        sections.extend(mockup_titles.iter().map(|title| format!("- {title}")));
    }

    if let Some(map) = domain_map.map(str::trim).filter(|s| !s.is_empty()) {
        sections.push(String::new());
        sections.push(map.to_string());
    }

    if !quotes.is_empty() {
        sections.push(String::new());
        sections.push("### Passages the user quoted".to_string());
        for quote in quotes {
            sections.push(format!(
                "From section \"{}\":\n<quote>\n{}\n</quote>",
                quote
                    .section_heading
                    .as_deref()
                    .unwrap_or("(not specified)"),
                quote.text
            ));
        }
    }

    sections.push(String::new());
    sections.push(
        r#"### Changing the plan
If and only if the user wants the plan changed (they asked for it, or agreed to your suggestion), end your message with ONE block:
<plan-change>{"summary":"...","edits":[{"section_heading":"...","before":"exact current text","after":"new text"}]}</plan-change>
- The block must be valid JSON: write newlines inside strings as \n and double quotes as \".
- Copy "before" exactly from the plan, as short as is still clear. Use "" to add text, and an "after" of "" to remove text.
- If the change would affect the plan's mockup or one of its decision questions, say so in "summary": the thread will update those too.
- For a pure question, add no block.
- If the user drops an idea you drafted a change for, end with <plan-change>none</plan-change>."#
            .to_string(),
    );
    if resend_change {
        sections.push(String::new());
        sections.push(
            "Your previous <plan-change> block couldn't be read, so no change was recorded from it. Answer again and include the complete block, as valid JSON and closed with </plan-change>."
                .to_string(),
        );
    }
    sections.join("\n")
}

struct TurnOutput {
    content: String,
    thoughts: Vec<String>,
    tool_calls: Vec<ToolCallRecord>,
    error: Option<String>,
}

async fn stream_reply_turn(
    state: &AppState,
    reply: &OrchPlanReply,
    run_id: &str,
    cancel_rx: oneshot::Receiver<()>,
) -> Result<TurnOutput, String> {
    let decision = store::get_decision(&state.db, &reply.decision_id)?
        .ok_or_else(|| format!("Decision '{}' not found", reply.decision_id))?;
    let task = store::get_task(&state.db, &reply.task_id)?
        .ok_or_else(|| format!("Task '{}' not found", reply.task_id))?;
    let messages =
        store::list_decision_chat_messages(&state.db, &reply.decision_id, Some(&reply.id))?;
    let resend_change = messages
        .iter()
        .rev()
        .find(|m| m.role == "assistant")
        .is_some_and(|m| parse_plan_change(&m.content) == PlanChangeOutcome::Unreadable);
    let session_id = decision_chat_session_id(&reply.decision_id, &reply.id);
    let target = fallback::thread_target(&state.db, &task);
    let history = decision_chat_messages_to_history(&session_id, &target.model, messages);
    let settings = read_only_settings(state);
    let mockup_titles: Vec<String> = store::list_artifacts(&state.db, Some(&task.id))?
        .into_iter()
        .filter(|a| a.kind == "mockup" && a.decision_id.as_deref() == Some(decision.id.as_str()))
        .map(|a| a.title)
        .collect();
    let plan_markdown = resolve_primary_plan_markdown(state, &task, &decision.id);
    let domain_map = domain_context::format_project_domain_context(
        &state.db,
        task.project_id.as_deref(),
        DomainContextDetail::Compact,
    );
    let context_block = build_reply_context_block_with_domain(
        &task,
        &decision,
        &reply.quotes,
        &mockup_titles,
        plan_markdown.as_deref(),
        resend_change,
        domain_map.as_deref(),
    );

    let turn_req = AcpTurnRequest {
        chat_id: session_id,
        agent_id: target.agent_id,
        model: Some(target.model),
        project: task
            .project_id
            .as_deref()
            .and_then(|pid| state.db.get_project(pid).ok().flatten()),
        workspace_override: task
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from),
        branch: task.branch.clone(),
        extra_dirs: Vec::new(),
        history,
        context_block,
        settings,
        attachments_dir: state.db.attachments_dir.clone(),
        env_overrides: Default::default(),
    };
    let (acp_tx, mut acp_rx) = mpsc::channel::<AcpStreamEvent>(128);
    let manager = state.acp_manager.clone();
    let turn = tokio::spawn(async move { manager.stream_turn(turn_req, acp_tx, cancel_rx).await });

    let mut output = TurnOutput {
        content: String::new(),
        thoughts: Vec::new(),
        tool_calls: Vec::new(),
        error: None,
    };
    let mut activity: Option<String> = None;
    let mut unsent = false;
    let mut tick = tokio::time::interval(PROGRESS_INTERVAL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            event = acp_rx.recv() => match event {
                None => break,
                Some(AcpStreamEvent::Delta(text)) => {
                    output.content.push_str(&text);
                    unsent = true;
                }
                Some(AcpStreamEvent::Thought(text)) => output.thoughts.push(text),
                Some(AcpStreamEvent::ToolCall(call)) => {
                    activity = Some(roger_protocol::format_tool_activity_parts(
                        &call.kind,
                        &call.title,
                        call.input.as_ref(),
                    ));
                    upsert_tool_call(&mut output.tool_calls, call);
                    unsent = true;
                }
                Some(AcpStreamEvent::Error(error)) => output.error = Some(error),
                Some(AcpStreamEvent::Plan(_) | AcpStreamEvent::Usage(_)) => {}
            },
            _ = tick.tick(), if unsent => {
                unsent = false;
                if state.orchestrator.is_current_plan_reply_turn(&reply.id, run_id).await {
                    state.orchestrator.publish_event(
                        state,
                        OrchEvent::PlanReplyProgress {
                            task_id: reply.task_id.clone(),
                            decision_id: reply.decision_id.clone(),
                            reply_id: reply.id.clone(),
                            activity: activity.clone(),
                            preview: strip_plan_change(&output.content),
                        },
                    );
                }
            }
        }
    }

    let joined = match turn.await {
        Ok(result) => result,
        Err(e) => Err(format!("Plan reply turn aborted: {e}")),
    };
    if output.error.is_none() {
        output.error = joined.err();
    }
    if output.error.is_none() && output.content.trim().is_empty() {
        output.error = Some("The agent returned no answer. Try again.".to_string());
    }
    Ok(output)
}

fn save_turn(db: &Database, reply: &OrchPlanReply, output: TurnOutput) -> Result<(), String> {
    let outcome = parse_plan_change(&output.content);
    if !output.content.trim().is_empty() || !output.tool_calls.is_empty() {
        store::add_decision_chat_message(
            db,
            &reply.decision_id,
            &reply.id,
            "assistant",
            &output.content,
            Vec::new(),
            output.thoughts,
            output.tool_calls,
        )?;
    }
    let mut error = output.error;
    if outcome == PlanChangeOutcome::Unreadable {
        error.get_or_insert_with(|| "The proposed change couldn't be read. Try again.".to_string());
    }
    let change = match &outcome {
        PlanChangeOutcome::Unchanged | PlanChangeOutcome::Unreadable => None,
        PlanChangeOutcome::Withdrawn => Some(None),
        PlanChangeOutcome::Proposed(change) => Some(Some(change)),
    };
    store::end_plan_reply_turn(db, &reply.id, change, error.as_deref())?;
    Ok(())
}

async fn run_reply_turn(
    state: AppState,
    reply: OrchPlanReply,
    run_id: String,
    mut cancel_rx: oneshot::Receiver<()>,
) {
    if state.orchestrator.update_hold().holds(true) {
        record_held(&state, &reply.id, Some(HUB_UPDATE_WAIT_REASON));
        if !state
            .orchestrator
            .wait_for_reply_turn(&reply.id, &mut cancel_rx)
            .await
        {
            return;
        }
        record_held(&state, &reply.id, None);
    }
    let result = stream_reply_turn(&state, &reply, &run_id, cancel_rx).await;

    let lock = state
        .orchestrator
        .plan_reply_lock_for(&reply.decision_id)
        .await;
    let _guard = lock.lock().await;
    if !state
        .orchestrator
        .finish_plan_reply_turn(&reply.id, &run_id)
        .await
    {
        let still_open = matches!(
            store::get_plan_reply(&state.db, &reply.id),
            Ok(Some(current)) if current.status == "open"
        );
        if !still_open {
            evict_reply_session(&state, &reply.decision_id, &reply.id);
        }
        return;
    }
    let saved = match result {
        Ok(output) => save_turn(&state.db, &reply, output),
        Err(e) => Err(e),
    };
    if let Err(e) = saved {
        if let Err(e) = store::end_plan_reply_turn(&state.db, &reply.id, None, Some(&e)) {
            eprintln!(
                "[plan_replies] could not record a failed turn on {}: {e}",
                reply.id
            );
        }
    }
    publish_reply(&state, &reply.id);
}

fn record_held(state: &AppState, reply_id: &str, reason: Option<&str>) {
    if let Err(e) = store::set_plan_reply_held(&state.db, reply_id, reason) {
        eprintln!("[plan_replies] could not record a held turn on {reply_id}: {e}");
    }
    publish_reply(state, reply_id);
}

pub(super) async fn resume_held_replies(state: &AppState) {
    let held = store::list_held_plan_replies(&state.db).unwrap_or_else(|e| {
        eprintln!("[plan_replies] cannot look for held turns: {e}");
        Vec::new()
    });
    for reply in held {
        if !state.orchestrator.has_plan_reply_turn(&reply.id).await {
            launch_turn(state, reply).await;
        }
    }
}

/// The reply must already be marked working.
async fn launch_turn(state: &AppState, reply: OrchPlanReply) {
    let (run_id, cancel_rx) = state.orchestrator.register_plan_reply_turn(&reply.id).await;
    tokio::spawn(run_reply_turn(state.clone(), reply, run_id, cancel_rx));
}

#[derive(Debug, Deserialize)]
pub struct CreatePlanRepliesBody {
    /// Names the whole note, which then becomes exactly one reply, kept as written.
    title: Option<String>,
    #[serde(default)]
    content: String,
    #[serde(default)]
    quotes: Vec<OrchPlanReplyQuote>,
    #[serde(default)]
    attachments: Vec<Attachment>,
}

#[derive(Debug, Deserialize)]
pub struct PlanReplyMessageBody {
    #[serde(default)]
    content: String,
    #[serde(default)]
    attachments: Vec<Attachment>,
}

async fn create_replies(
    state: AppState,
    decision_id: String,
    body: CreatePlanRepliesBody,
) -> Result<Vec<OrchPlanReply>, ApiError> {
    let decision = pending_plan(&state.db, &decision_id)?;
    let content = body.content.trim();
    if content.is_empty() {
        return Err(bad_request("content is required"));
    }
    let title = body.title.as_deref().map(str::trim).filter(|t| !t.is_empty());
    if title.is_none() && body.quotes.is_empty() {
        return Err(bad_request("at least one quote is required"));
    }
    let task = store::get_task(&state.db, &decision.task_id)
        .map_err(internal)?
        .ok_or_else(|| (StatusCode::NOT_FOUND, "Task not found".to_string()))?;

    let drafts = match title {
        Some(title) => vec![ReplyDraft {
            title: title.to_string(),
            content: body.content.clone(),
            quotes: body.quotes.clone(),
        }],
        None => split_note(&state, &task, content, &body.quotes).await,
    };

    let lock = state.orchestrator.plan_reply_lock_for(&decision_id).await;
    let _guard = lock.lock().await;
    pending_plan(&state.db, &decision_id)?;
    let mut ids = Vec::with_capacity(drafts.len());
    for draft in drafts {
        let id = store::create_plan_reply(
            &state.db,
            CreateOrchPlanReplyParams {
                decision_id: &decision_id,
                task_id: &task.id,
                kind: "reply",
                title: &draft.title,
                quotes: &draft.quotes,
                status: "open",
                working: true,
            },
        )
        .map_err(internal)?;
        store::add_decision_chat_message(
            &state.db,
            &decision_id,
            &id,
            "user",
            &draft.content,
            body.attachments.clone(),
            Vec::new(),
            Vec::new(),
        )
        .map_err(internal)?;
        ids.push(id);
    }

    let mut replies = Vec::with_capacity(ids.len());
    for id in ids {
        let reply = load_reply(&state.db, &id)?;
        state.orchestrator.publish_event(
            &state,
            OrchEvent::PlanReplyUpdated {
                reply: reply.clone(),
            },
        );
        launch_turn(&state, reply.clone()).await;
        replies.push(reply);
    }
    Ok(replies)
}

pub(super) async fn api_create_plan_replies(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<CreatePlanRepliesBody>,
) -> Response {
    respond(
        detached(create_replies(state, id, body))
            .await
            .map(|replies| Json(json!({ "replies": replies }))),
    )
}

async fn create_note(
    state: AppState,
    decision_id: String,
    body: PlanReplyMessageBody,
) -> Result<OrchPlanReply, ApiError> {
    let lock = state.orchestrator.plan_reply_lock_for(&decision_id).await;
    let _guard = lock.lock().await;
    let decision = pending_plan(&state.db, &decision_id)?;
    let content = body.content.trim();
    if content.is_empty() && body.attachments.is_empty() {
        return Err(bad_request("content or attachments is required"));
    }
    let has_open = store::list_plan_replies(&state.db, &decision_id)
        .map_err(internal)?
        .iter()
        .any(|r| r.status == "open");
    if !has_open {
        return Err(conflict(
            "This plan has no open replies to hold the note for",
        ));
    }
    let mut title = title_from_text(content);
    if title.is_empty() {
        title = "Note on the whole plan".to_string();
    }
    let id = store::create_plan_reply(
        &state.db,
        CreateOrchPlanReplyParams {
            decision_id: &decision_id,
            task_id: &decision.task_id,
            kind: "note",
            title: &title,
            quotes: &[],
            status: "applied",
            working: false,
        },
    )
    .map_err(internal)?;
    store::add_decision_chat_message(
        &state.db,
        &decision_id,
        &id,
        "user",
        content,
        body.attachments,
        Vec::new(),
        Vec::new(),
    )
    .map_err(internal)?;
    publish_reply(&state, &id);
    load_reply(&state.db, &id)
}

pub(super) async fn api_create_plan_note(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<PlanReplyMessageBody>,
) -> Response {
    respond(
        detached(create_note(state, id, body))
            .await
            .map(|reply| Json(json!({ "reply": reply }))),
    )
}

/// Starts a turn on an open reply, first appending `message` when the user sent one.
async fn start_turn(
    state: AppState,
    reply_id: String,
    message: Option<PlanReplyMessageBody>,
) -> Result<OrchPlanReply, ApiError> {
    let decision_id = load_reply(&state.db, &reply_id)?.decision_id;
    let lock = state.orchestrator.plan_reply_lock_for(&decision_id).await;
    let _guard = lock.lock().await;
    pending_plan(&state.db, &decision_id)?;
    if message
        .as_ref()
        .is_some_and(|m| m.content.trim().is_empty() && m.attachments.is_empty())
    {
        return Err(bad_request("content or attachments is required"));
    }
    if !store::start_plan_reply_turn(&state.db, &reply_id).map_err(internal)? {
        let reply = load_reply(&state.db, &reply_id)?;
        return Err(conflict(if reply.working {
            "This reply is still working".to_string()
        } else {
            format!("This reply is already {}", reply.status)
        }));
    }
    if let Some(message) = message {
        if let Err(e) = store::add_decision_chat_message(
            &state.db,
            &decision_id,
            &reply_id,
            "user",
            message.content.trim(),
            message.attachments,
            Vec::new(),
            Vec::new(),
        ) {
            store::end_plan_reply_turn(&state.db, &reply_id, None, Some(&e)).map_err(internal)?;
            return Err(internal(e));
        }
    }
    let reply = load_reply(&state.db, &reply_id)?;
    state.orchestrator.publish_event(
        &state,
        OrchEvent::PlanReplyUpdated {
            reply: reply.clone(),
        },
    );
    launch_turn(&state, reply.clone()).await;
    Ok(reply)
}

pub(super) async fn api_send_plan_reply_message(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<PlanReplyMessageBody>,
) -> Response {
    respond(
        detached(start_turn(state, id, Some(body)))
            .await
            .map(|reply| Json(json!({ "reply": reply }))),
    )
}

pub(super) async fn api_retry_plan_reply(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    respond(
        detached(start_turn(state, id, None))
            .await
            .map(|reply| Json(json!({ "reply": reply }))),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Finish {
    Apply,
    Dismiss,
}

async fn send_agreed_changes(
    state: &AppState,
    decision: &OrchDecision,
    replies: &[OrchPlanReply],
) -> Result<(), ApiError> {
    let task = store::get_task(&state.db, &decision.task_id).map_err(internal)?;
    if task.is_none_or(|t| t.status == OrchTaskStatus::Cancelled) {
        return Err(conflict(
            "The plan's thread is cancelled, so the agreed changes can't be sent",
        ));
    }
    let titles: Vec<String> = replies
        .iter()
        .filter(|r| r.status == "applied")
        .map(|r| format!("- {}", r.title))
        .collect();
    let answer = format!(
        "Apply the changes agreed in the plan replies:\n{}",
        titles.join("\n")
    );
    resolve_decision_locked(
        state,
        &decision.id,
        &answer,
        None,
        Some("revise"),
        true,
        Vec::new(),
        None,
        None,
        None,
    )
    .await?;
    Ok(())
}

/// Closes a reply, and sends the plan's thread one revision if it was the last open one.
async fn finish_reply(
    state: AppState,
    reply_id: String,
    finish: Finish,
) -> Result<(OrchPlanReply, bool), ApiError> {
    let decision_id = load_reply(&state.db, &reply_id)?.decision_id;
    let lock = state.orchestrator.plan_reply_lock_for(&decision_id).await;
    let _guard = lock.lock().await;
    let decision = pending_plan(&state.db, &decision_id)?;
    let before = load_reply(&state.db, &reply_id)?;
    let closed = match finish {
        Finish::Apply => store::apply_plan_reply(&state.db, &reply_id),
        Finish::Dismiss => store::dismiss_plan_reply(&state.db, &reply_id),
    }
    .map_err(internal)?;
    if !closed {
        return Err(conflict(if before.status != "open" {
            format!("This reply is already {}", before.status)
        } else if before.working {
            "This reply is still working".to_string()
        } else {
            "This reply has no drafted change to apply".to_string()
        }));
    }
    stop_reply(&state, &before).await;
    publish_reply(&state, &reply_id);

    let replies = store::list_plan_replies(&state.db, &decision_id).map_err(internal)?;
    let update_started =
        replies.iter().all(|r| r.status != "open") && replies.iter().any(|r| r.status == "applied");
    if update_started {
        if let Err(error) = send_agreed_changes(&state, &decision, &replies).await {
            let note = if before.working {
                Some("The update could not be sent and this reply was stopped. Try again.")
            } else {
                before.error.as_deref()
            };
            store::reopen_plan_reply(&state.db, &reply_id, note).map_err(internal)?;
            publish_reply(&state, &reply_id);
            return Err(error);
        }
    }
    Ok((load_reply(&state.db, &reply_id)?, update_started))
}

async fn api_finish(state: AppState, reply_id: String, finish: Finish) -> Response {
    respond(
        detached(finish_reply(state, reply_id, finish))
            .await
            .map(|(reply, update_started)| {
                Json(json!({ "reply": reply, "update_started": update_started }))
            }),
    )
}

pub(super) async fn api_apply_plan_reply(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    api_finish(state, id, Finish::Apply).await
}

pub(super) async fn api_dismiss_plan_reply(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Response {
    api_finish(state, id, Finish::Dismiss).await
}
