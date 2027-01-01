use super::domain_context::{self, DomainContextDetail};
use super::fallback;
use super::routes::read_artifact_text;
use super::store;
use super::types::{
    cap_text, OrchArtifact, OrchDecision, OrchDecisionChatMessage, OrchDecisionOption, OrchTask,
};
use crate::state::AppState;
use crate::models::{AppSettings, Attachment, ChatMessage, ToolCallRecord};
use crate::runtime::acp_manager::{AcpStreamEvent, AcpTurnRequest};
use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    Json,
};
use ring::digest;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashSet;
use std::convert::Infallible;
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};
use crate::runtime::ReceiverStream;

const MAX_GOAL_CONTEXT_CHARS: usize = 1_600;
const MAX_SUMMARY_CONTEXT_CHARS: usize = 1_200;
const MAX_ANCHORED_SECTION_CHARS: usize = 3_500;
const MAX_PLAN_SPEC_CONTEXT_CHARS: usize = 6_000;
const MAX_NOTE_CONTEXT_CHARS: usize = 1_000;

use super::side_chat_common::{emit_sse, err_resp};
use super::thread_proposals::{
    build_thread_proposal_context_block, parse_proposal_block, persist_parsed_proposals,
    strip_thread_proposals, ParsedProposal, ProposalScanEvent, ThreadProposalScanner,
};

#[derive(Debug, Deserialize, Default)]
pub struct DecisionChatQuery {
    #[serde(default)]
    pub question_id: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SendDecisionChatBody {
    #[serde(default)]
    pub question_id: Option<String>,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub current_option_id: Option<String>,
    #[serde(default)]
    pub current_note: Option<String>,
    #[serde(default)]
    pub anchored_section_heading: Option<String>,
    #[serde(default)]
    pub anchored_section_body: Option<String>,
    #[serde(default)]
    pub retry: bool,
}

pub fn decision_chat_session_id(decision_id: &str, question_id: &str) -> String {
    let trimmed = question_id.trim();
    if trimmed.is_empty() {
        return format!("dchat_{decision_id}__root");
    }
    let sanitized: String = trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let needs_hash = sanitized != trimmed || sanitized.len() > 48;
    if !needs_hash {
        return format!("dchat_{decision_id}__{sanitized}");
    }
    let hash = digest::digest(&digest::SHA256, trimmed.as_bytes());
    let hex: String = hash.as_ref()[..4].iter().map(|b| format!("{b:02x}")).collect();
    let head: String = sanitized.chars().take(40).collect();
    format!("dchat_{decision_id}__{head}_{hex}")
}

fn format_options_block(options: &[OrchDecisionOption], allow_custom: bool) -> String {
    if options.is_empty() && !allow_custom {
        return "- (No preset options)".to_string();
    }
    let mut lines = Vec::new();
    for opt in options {
        let rec = if opt.recommended { " (Recommended)" } else { "" };
        let desc = opt
            .description
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|d| format!(" — {d}"))
            .unwrap_or_default();
        lines.push(format!("- `{}`: {}{}{}", opt.id, opt.label, rec, desc));
    }
    if allow_custom {
        lines.push("- `__other__`: Something else (custom direction written by user)".to_string());
    }
    lines.join("\n")
}

#[cfg(test)]
#[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
pub fn build_decision_chat_context_block(
    task: &OrchTask,
    decision: &OrchDecision,
    question_id: &str,
    current_option_id: Option<&str>,
    current_note: Option<&str>,
    anchored_section_heading: Option<&str>,
    anchored_section_body: Option<&str>,
    primary_plan_markdown: Option<&str>,
) -> String {
    build_decision_chat_context_block_with_domain(
        task,
        decision,
        question_id,
        current_option_id,
        current_note,
        anchored_section_heading,
        anchored_section_body,
        primary_plan_markdown,
        None,
    )
}

#[expect(clippy::too_many_arguments, reason = "internal helper with explicit parameters")]
pub fn build_decision_chat_context_block_with_domain(
    task: &OrchTask,
    decision: &OrchDecision,
    question_id: &str,
    current_option_id: Option<&str>,
    current_note: Option<&str>,
    anchored_section_heading: Option<&str>,
    anchored_section_body: Option<&str>,
    primary_plan_markdown: Option<&str>,
    domain_map: Option<&str>,
) -> String {
    let qid = question_id.trim();
    let matched_question = if decision.kind == "plan" && !qid.is_empty() {
        decision.questions.iter().find(|q| q.id == qid)
    } else {
        None
    };

    let (active_prompt, active_options, allow_custom, effective_heading) =
        if let Some(q) = matched_question {
            (
                q.prompt.as_str(),
                q.options.as_slice(),
                q.allow_custom,
                anchored_section_heading
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| q.section_heading.as_deref().map(str::trim).filter(|s| !s.is_empty())),
            )
        } else {
            (
                decision.question.as_str(),
                decision.options.as_slice(),
                true,
                anchored_section_heading
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
            )
        };

    let mut sections = vec![
        "## Inline Decision Chat (Strictly Read-Only)".to_string(),
        "You are answering a focused side question inside a pending Plan/Decision Card in Roger.".to_string(),
        "STRICT RULES:".to_string(),
        "- Stay STRICTLY read-only: NEVER edit files, create files, run shell commands, or try to resolve/dismiss the decision card.".to_string(),
        "- Shell execution (run_command / Bash) is blocked in decision chat; use only direct read-only file-read or search tools (such as read_file, Grep, Glob, or search_web) and the context below.".to_string(),
        "- Keep answers crisp, direct, and grounded in this specific decision and the codebase.".to_string(),
        domain_context::SIDE_CHAT_DOMAIN_GUIDANCE.to_string(),
        String::new(),
        format!("### Thread: {}", task.title),
    ];

    if !task.goal.trim().is_empty() {
        sections.push(format!("Goal: {}", cap_text(&task.goal, MAX_GOAL_CONTEXT_CHARS)));
    }
    if !task.latest_summary.trim().is_empty() {
        sections.push(format!(
            "Summary: {}",
            cap_text(&task.latest_summary, MAX_SUMMARY_CONTEXT_CHARS)
        ));
    }

    sections.push(String::new());
    sections.push(format!(
        "### Active Decision: {} ({})",
        decision.title,
        if matched_question.is_some() {
            format!("Plan step `{qid}`")
        } else if decision.kind == "plan" {
            "Plan".to_string()
        } else {
            "Standalone decision".to_string()
        }
    ));
    sections.push(format!("Question: {active_prompt}"));
    sections.push("Options:".to_string());
    sections.push(format_options_block(active_options, allow_custom));

    if let Some(opt_id) = current_option_id.map(str::trim).filter(|s| !s.is_empty()) {
        let label = active_options
            .iter()
            .find(|o| o.id == opt_id)
            .map(|o| format!("{} (`{}`)", o.label, o.id))
            .unwrap_or_else(|| {
                if opt_id == "__other__" {
                    "Something else (custom direction)".to_string()
                } else {
                    format!("`{opt_id}`")
                }
            });
        sections.push(format!("Current user selection: {label}"));
    }
    if let Some(note) = current_note.map(str::trim).filter(|s| !s.is_empty()) {
        sections.push(format!(
            "Current user note/draft: {}",
            cap_text(note, MAX_NOTE_CONTEXT_CHARS)
        ));
    }

    if let Some(body) = anchored_section_body.map(str::trim).filter(|s| !s.is_empty()) {
        sections.push(String::new());
        let heading = effective_heading.unwrap_or("Relevant section");
        sections.push(format!("### Anchored Plan Section: {heading}"));
        sections.push(cap_text(body, MAX_ANCHORED_SECTION_CHARS));
    }

    if let Some(plan_md) = primary_plan_markdown.map(str::trim).filter(|s| !s.is_empty()) {
        sections.push(String::new());
        sections.push("### Plan Specification Excerpt".to_string());
        sections.push(cap_text(plan_md, MAX_PLAN_SPEC_CONTEXT_CHARS));
    }

    if let Some(map) = domain_map.map(str::trim).filter(|s| !s.is_empty()) {
        sections.push(String::new());
        sections.push(map.to_string());
    }

    sections.push(String::new());
    sections.push(
        r#"### Optional Structured Outcome Tag
When you reach a clear recommendation or settled conclusion the user can apply directly into this decision, end your response with ONE block (nothing after it):
<decision-outcome>
{"mode":"option","option_id":"<exact_option_id>","summary":"<concise 1-2 sentence takeaway or nuance>"}
</decision-outcome>
- Use "mode":"option" with an exact option_id from the list when a preset option matches (include any nuance/constraints in "summary").
- Use "mode":"custom" (omit option_id) when the conclusion is a custom/hybrid direction for "Something else".
- Use "mode":"note" when only adding clarifying nuance without changing the radio selection.
- Omit <decision-outcome> if the user is still exploring and there is no concrete takeaway yet."#
            .to_string(),
    );

    sections.join("\n")
}

/// `artifacts` must be newest first, as `store::list_artifacts` returns them.
fn pick_primary_plan_artifact<'a>(
    artifacts: &'a [OrchArtifact],
    decision_id: &str,
) -> Option<&'a OrchArtifact> {
    let has_payload = |a: &OrchArtifact| {
        a.content.as_deref().is_some_and(|c| !c.trim().is_empty())
            || a.path.as_deref().is_some_and(|p| !p.trim().is_empty())
    };
    let newest = |kind: &str| {
        let matching = || artifacts.iter().filter(|a| a.kind == kind && has_payload(a));
        matching()
            .find(|a| a.decision_id.as_deref() == Some(decision_id))
            .or_else(|| matching().next())
    };
    newest("spec").or_else(|| newest("doc"))
}

pub(super) fn resolve_primary_plan_markdown(
    state: &AppState,
    task: &OrchTask,
    decision_id: &str,
) -> Option<String> {
    let artifacts = store::list_artifacts(&state.db, Some(&task.id)).ok()?;
    let art = pick_primary_plan_artifact(&artifacts, decision_id)?;
    if let Some(content) = art.content.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return Some(content.to_string());
    }
    let path = art.path.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
    read_artifact_text(state, task, art, path)
        .ok()
        .map(|res| res.content)
        .filter(|s| !s.trim().is_empty())
}

pub(super) fn decision_chat_messages_to_history(
    session_id: &str,
    model: &str,
    messages: Vec<OrchDecisionChatMessage>,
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

pub(super) fn upsert_tool_call(list: &mut Vec<ToolCallRecord>, incoming: ToolCallRecord) {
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

/// Strictly read-only execution modes for side chats on a decision card.
pub(super) fn read_only_settings(state: &AppState) -> AppSettings {
    let mut settings = state.db.get_settings().unwrap_or_default();
    settings.execution_mode = "On".to_string();
    settings.antigravity_permission_mode = "plan".to_string();
    settings.claude_permission_mode = "plan".to_string();
    settings.acp_permission_mode = "default".to_string();
    settings
}

pub async fn evict_decision_chat_sessions(state: &AppState, decision_id: &str) {
    let mut scopes = HashSet::new();
    scopes.insert(String::new());
    if let Ok(keys) = store::list_decision_chat_scope_keys(&state.db, decision_id) {
        for k in keys {
            scopes.insert(k);
        }
    }
    if let Ok(Some(dec)) = store::get_decision(&state.db, decision_id) {
        for q in dec.questions {
            scopes.insert(q.id);
        }
    }
    // Plan reply sessions are evicted in the background: waiting on a running turn would stall
    // the caller.
    scopes.retain(|scope| !scope.starts_with(store::PLAN_REPLY_ID_PREFIX));
    for scope in scopes {
        let session_id = decision_chat_session_id(decision_id, &scope);
        let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
    }
}

pub async fn api_list_decision_chat(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<DecisionChatQuery>,
) -> Response {
    match store::get_decision(&state.db, &id) {
        Ok(Some(_)) => {}
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Decision not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    let filter_qid = query.question_id.as_deref().map(str::trim);
    match store::list_decision_chat_messages(&state.db, &id, filter_qid) {
        Ok(messages) => Json(json!({
            "decision_id": id,
            "messages": messages,
        }))
        .into_response(),
        Err(e) => err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

pub async fn api_clear_decision_chat(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<DecisionChatQuery>,
) -> Response {
    match store::get_decision(&state.db, &id) {
        Ok(Some(_)) => {}
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Decision not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }

    let filter_qid = query.question_id.as_deref().map(str::trim);
    let scopes_to_evict: Vec<String> = if let Some(qid) = filter_qid {
        vec![qid.to_string()]
    } else {
        let mut set = HashSet::new();
        set.insert(String::new());
        if let Ok(keys) = store::list_decision_chat_scope_keys(&state.db, &id) {
            for k in keys {
                set.insert(k);
            }
        }
        set.retain(|scope| !scope.starts_with(store::PLAN_REPLY_ID_PREFIX));
        set.into_iter().collect()
    };

    let deleted = match store::clear_decision_chat_messages(&state.db, &id, filter_qid) {
        Ok(count) => count,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    for scope in scopes_to_evict {
        let session_id = decision_chat_session_id(&id, &scope);
        let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
    }

    Json(json!({
        "cleared": true,
        "deleted": deleted,
    }))
    .into_response()
}

pub async fn api_stream_decision_chat(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<SendDecisionChatBody>,
) -> Response {
    let decision = match store::get_decision(&state.db, &id) {
        Ok(Some(d)) => d,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Decision not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    if decision.status != "pending" {
        return err_resp(
            StatusCode::CONFLICT,
            format!("Decision '{id}' is already {}", decision.status),
        );
    }

    let task = match store::get_task(&state.db, &decision.task_id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };

    let question_id = store::normalize_decision_chat_question_id(body.question_id.as_deref());
    if decision.kind == "plan" && !decision.questions.is_empty() && !question_id.is_empty()
        && !decision.questions.iter().any(|q| q.id == question_id) {
            return err_resp(
                StatusCode::BAD_REQUEST,
                format!("Unknown question_id '{question_id}' for decision '{id}'"),
            );
        }

    let content = body.content.trim().to_string();
    let retry_user = if body.retry {
        store::list_decision_chat_messages(&state.db, &id, Some(&question_id))
            .unwrap_or_default()
            .into_iter()
            .last()
            .filter(|m| m.role == "user")
    } else {
        None
    };
    if retry_user.is_none() && content.is_empty() && body.attachments.is_empty() {
        return err_resp(StatusCode::BAD_REQUEST, "content or attachments is required");
    }

    let user_msg = match retry_user {
        Some(existing) => {
            let session_id = decision_chat_session_id(&id, &question_id);
            let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
            existing
        }
        None => match store::add_decision_chat_message(
            &state.db,
            &id,
            &question_id,
            "user",
            &content,
            body.attachments,
            Vec::new(),
            Vec::new(),
        ) {
            Ok(m) => m,
            Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
        },
    };

    let session_id = decision_chat_session_id(&id, &question_id);
    let stored_history =
        store::list_decision_chat_messages(&state.db, &id, Some(&question_id)).unwrap_or_default();
    let target = fallback::thread_target(&state.db, &task);
    let history = decision_chat_messages_to_history(&session_id, &target.model, stored_history);

    let settings = read_only_settings(&state);

    let primary_plan_markdown = resolve_primary_plan_markdown(&state, &task, &decision.id);
    let domain_map = domain_context::format_project_domain_context(
        &state.db,
        task.project_id.as_deref(),
        DomainContextDetail::Compact,
    );
    let mut context_block = build_decision_chat_context_block_with_domain(
        &task,
        &decision,
        &question_id,
        body.current_option_id.as_deref(),
        body.current_note.as_deref(),
        body.anchored_section_heading.as_deref(),
        body.anchored_section_body.as_deref(),
        primary_plan_markdown.as_deref(),
        domain_map.as_deref(),
    );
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
    let decision_id_clone = id.clone();
    let question_id_clone = question_id.clone();
    let fallback_project_id = task.project_id.clone();

    tokio::spawn(async move {
        if let Ok(data) = serde_json::to_string(&user_msg) {
            emit_sse(&sse_tx, "user_message", data).await;
        }

        let (acp_tx, mut acp_rx) = mpsc::channel::<AcpStreamEvent>(128);
        let session_id_for_evict = session_id.clone();
        let turn_req = AcpTurnRequest {
            chat_id: session_id,
            agent_id: target.agent_id,
            model: Some(target.model),
            project,
            workspace_override,
            branch: task.branch.clone(),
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
                    if let Some(tx) = cancel_tx_opt.take() {
                        let _ = tx.send(());
                    }
                    break;
                }
                maybe_ev = acp_rx.recv() => {
                    let Some(ev) = maybe_ev else { break; };
                    match ev {
                        AcpStreamEvent::Delta(text) => {
                            raw_accumulated.push_str(&text);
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
                        AcpStreamEvent::Thought(text) => {
                            thoughts.push(text.clone());
                            emit_sse(&sse_tx, "thought", json!({ "text": text }).to_string()).await;
                        }
                        AcpStreamEvent::ToolCall(tc) => {
                            upsert_tool_call(&mut tool_calls, tc.clone());
                            if let Ok(data) = serde_json::to_string(&tc) {
                                emit_sse(&sse_tx, "tool_call", data).await;
                            }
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

        for prop_ev in proposal_scanner.finish() {
            if let ProposalScanEvent::Text(clean) = prop_ev {
                emit_sse(&sse_tx, "delta", json!({ "text": clean }).to_string()).await;
            }
        }

        if stream_err.is_none() {
            match join_res {
                Ok(Ok(())) => {}
                Ok(Err(e)) => stream_err = Some(e),
                Err(e) => stream_err = Some(format!("Decision chat turn aborted: {e}")),
            }
        }

        let effective_err = if client_cancelled { None } else { stream_err };
        let mut cleaned = strip_thread_proposals(&raw_accumulated);
        if client_cancelled {
            cleaned = super::side_chat_common::cut_off(&cleaned);
        }
        let should_save = !cleaned.is_empty() || !pending_proposals.is_empty();
        if should_save {
            match store::add_decision_chat_message(
                &state_clone.db,
                &decision_id_clone,
                &question_id_clone,
                "assistant",
                &cleaned,
                Vec::new(),
                thoughts,
                tool_calls,
            ) {
                Ok(mut saved) => {
                    if !pending_proposals.is_empty() {
                        let persisted = persist_parsed_proposals(
                            &state_clone,
                            "decision",
                            &decision_id_clone,
                            &saved.id,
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
                        saved.thread_proposals = persisted;
                    }
                    if let Some(err) = effective_err {
                        let _ = state_clone
                            .acp_manager
                            .evict_chat_sessions(&session_id_for_evict)
                            .await;
                        emit_sse(&sse_tx, "error", json!({ "error": err }).to_string()).await;
                    } else if let Ok(data) = serde_json::to_string(&saved) {
                        emit_sse(&sse_tx, "done", data).await;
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
