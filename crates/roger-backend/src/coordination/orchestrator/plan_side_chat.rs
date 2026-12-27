use super::decision_chat::{
    decision_chat_messages_to_history, decision_chat_session_id, read_only_settings,
    upsert_tool_call,
};
use super::domain_context::{self, DomainContextDetail};
use super::fallback;
use super::routes::read_artifact_text;
use super::store::{self, CreateOrchPlanSideChatParams, UpdateOrchArtifactParams};
use super::thread_proposals::{
    build_thread_proposal_context_block, parse_thread_proposal_block, persist_parsed_proposals,
    strip_thread_proposals, ParsedThreadProposal, ThreadProposalScanner,
};
use super::types::{
    cap_text, compact_single_line, OrchArtifact, OrchDecision, OrchDecisionQuestion, OrchEvent,
    OrchPlanEdit, OrchPlanQuestionUpdate, OrchPlanSideChat, OrchPlanSideChatEdit, OrchTask,
};
use crate::db::Database;
use crate::app::AppState;
use crate::models::{Attachment, ToolCallRecord};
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

const PLAN_EDIT_OPEN: &str = "<plan-edit>";
const PLAN_EDIT_CLOSE: &str = "</plan-edit>";
const MAX_SIDE_CHAT_TITLE_CHARS: usize = 48;
const MAX_GOAL_CONTEXT_CHARS: usize = 1_600;
const MAX_PLAN_CONTEXT_CHARS: usize = 30_000;
const MAX_HIGHLIGHT_CONTEXT_CHARS: usize = 4_000;
const MAX_EDIT_SUMMARY_CHARS: usize = 240;

use super::side_chat_common::{
    bad_request, conflict, deserialize_optional_nullable, emit_sse, err_resp, internal, not_found,
    respond, strip_tagged_edits, ApiError, EditTagScanner, ScannerEvent,
};

#[derive(Debug, Deserialize)]
pub struct CreateSideChatBody {
    #[serde(default)]
    pub highlight_text: String,
    #[serde(default)]
    pub section_heading: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct PatchSideChatBody {
    #[serde(default)]
    pub model_override: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct StreamSideChatBody {
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default, deserialize_with = "deserialize_optional_nullable")]
    pub model_override: Option<Option<String>>,
    #[serde(default)]
    pub retry: bool,
}

#[derive(Debug, Deserialize, Default)]
pub struct UndoSideChatEditBody {
    #[serde(default)]
    pub undone: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct ParsedPlanEdit {
    #[serde(default)]
    summary: String,
    #[serde(default)]
    spec_edits: Vec<OrchPlanEdit>,
    #[serde(default)]
    question_updates: Vec<OrchPlanQuestionUpdate>,
}

#[derive(Debug)]
pub(super) struct PlanEditScanner(EditTagScanner);

impl Default for PlanEditScanner {
    fn default() -> Self {
        Self(EditTagScanner::new(PLAN_EDIT_OPEN, PLAN_EDIT_CLOSE))
    }
}

impl PlanEditScanner {
    pub(super) fn push(&mut self, chunk: &str) -> Vec<ScannerEvent> {
        self.0.push(chunk)
    }

    pub(super) fn finish(self) -> Vec<ScannerEvent> {
        self.0.finish()
    }
}

fn parse_plan_edit_block(raw: &str) -> Option<ParsedPlanEdit> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .map(|rest| rest.strip_suffix("```").unwrap_or(rest).trim())
        .unwrap_or(trimmed);
    let mut parsed: ParsedPlanEdit = serde_json::from_str(inner).ok()?;
    parsed
        .spec_edits
        .retain(|e| !e.before.is_empty() || !e.after.is_empty());
    parsed
        .question_updates
        .retain(|u| !u.op.trim().is_empty());
    if parsed.spec_edits.is_empty() && parsed.question_updates.is_empty() {
        return None;
    }
    parsed.summary = cap_text(&parsed.summary, MAX_EDIT_SUMMARY_CHARS);
    Some(parsed)
}

pub(super) fn strip_plan_edits(content: &str) -> String {
    strip_tagged_edits(content, PLAN_EDIT_OPEN, PLAN_EDIT_CLOSE)
}

fn normalize_heading(raw: &str) -> String {
    raw.trim()
        .trim_start_matches('#')
        .trim_end_matches('#')
        .trim()
        .to_ascii_lowercase()
}

fn parse_heading_line(line: &str) -> Option<(usize, String)> {
    let trimmed = line.trim_start_matches(' ');
    let leading_spaces = line.len() - trimmed.len();
    if leading_spaces > 3 {
        return None;
    }
    let level = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = &trimmed[level..];
    if !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let title = rest.trim().trim_end_matches('#').trim().to_ascii_lowercase();
    Some((level, title))
}

fn find_section_range(markdown: &str, heading: &str) -> Option<(usize, usize)> {
    let target = normalize_heading(heading);
    if target.is_empty() {
        return None;
    }
    let mut offset = 0;
    let mut found_level: Option<usize> = None;
    let mut body_start = 0;
    for line in markdown.split_inclusive('\n') {
        let line_no_nl = line.trim_end_matches(['\r', '\n']);
        if let Some((level, title)) = parse_heading_line(line_no_nl) {
            if let Some(active_level) = found_level {
                if level <= active_level {
                    return Some((body_start, offset));
                }
            } else if title == target {
                found_level = Some(level);
                body_start = offset + line.len();
            }
        }
        offset += line.len();
    }
    found_level.map(|_| (body_start, markdown.len()))
}

fn replace_normalized_lines(haystack: &str, needle: &str, replacement: &str) -> Option<String> {
    let hay_lines: Vec<(usize, usize, &str)> = {
        let mut out = Vec::new();
        let mut offset = 0;
        for part in haystack.split_inclusive('\n') {
            let end = offset + part.len();
            let text = part.trim_end_matches(['\r', '\n']).trim();
            out.push((offset, end, text));
            offset = end;
        }
        if haystack.is_empty() {
            out.push((0, 0, ""));
        }
        out
    };
    let mut needle_lines: Vec<&str> = needle.lines().map(str::trim).collect();
    while needle_lines.first() == Some(&"") && needle_lines.len() > 1 {
        needle_lines.remove(0);
    }
    while needle_lines.last() == Some(&"") && needle_lines.len() > 1 {
        needle_lines.pop();
    }
    if needle_lines.is_empty() || needle_lines.iter().all(|l| l.is_empty()) {
        return None;
    }
    let n = needle_lines.len();
    if hay_lines.len() < n {
        return None;
    }
    for i in 0..=(hay_lines.len() - n) {
        if (0..n).all(|j| hay_lines[i + j].2 == needle_lines[j]) {
            let start = hay_lines[i].0;
            let mut end = hay_lines[i + n - 1].1;
            let mut rep = replacement.to_string();
            if !rep.is_empty() && haystack[..end].ends_with('\n') && !rep.ends_with('\n') {
                rep.push('\n');
            }
            if rep.is_empty() {
                let mut out = String::with_capacity(haystack.len());
                out.push_str(&haystack[..start]);
                out.push_str(&haystack[end..]);
                return Some(out);
            }
            if !haystack[..end].ends_with('\n') && end == haystack.len() {
                end = haystack.len();
            }
            let mut out = String::with_capacity(haystack.len() + rep.len());
            out.push_str(&haystack[..start]);
            out.push_str(&rep);
            out.push_str(&haystack[end..]);
            return Some(out);
        }
    }
    None
}

fn replace_in_slice(slice: &str, before: &str, after: &str) -> Option<String> {
    if let Some(pos) = slice.find(before) {
        let mut out = String::with_capacity(slice.len() + after.len());
        out.push_str(&slice[..pos]);
        out.push_str(after);
        out.push_str(&slice[pos + before.len()..]);
        return Some(out);
    }
    replace_normalized_lines(slice, before, after)
}

fn append_to_block(prefix: &str, addition: &str, has_suffix: bool) -> String {
    let trimmed_add = addition.trim_matches(['\r', '\n']);
    if trimmed_add.is_empty() {
        return prefix.to_string();
    }
    let trimmed_prefix = prefix.trim_end_matches(['\r', '\n']);
    let mut out = String::with_capacity(trimmed_prefix.len() + trimmed_add.len() + 6);
    out.push_str(trimmed_prefix);
    if !trimmed_prefix.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(trimmed_add);
    out.push('\n');
    if has_suffix {
        out.push('\n');
    }
    out
}

pub(super) fn apply_spec_edits(
    base_markdown: &str,
    edits: &[OrchPlanEdit],
) -> (String, Vec<String>) {
    let mut current = base_markdown.to_string();
    let mut warnings = Vec::new();
    for edit in edits {
        if edit.before.is_empty() && edit.after.is_empty() {
            continue;
        }
        let heading = edit
            .section_heading
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if edit.before.is_empty() {
            if let Some(h) = heading {
                if let Some((_, end)) = find_section_range(&current, h) {
                    let has_suffix = end < current.len();
                    let next_prefix = append_to_block(&current[..end], &edit.after, has_suffix);
                    let mut next = String::with_capacity(next_prefix.len() + current.len() - end);
                    next.push_str(&next_prefix);
                    next.push_str(&current[end..]);
                    current = next;
                    continue;
                }
            }
            current = append_to_block(&current, &edit.after, false);
            continue;
        }

        let mut applied = false;
        if let Some(h) = heading {
            if let Some((start, end)) = find_section_range(&current, h) {
                if let Some(replaced) = replace_in_slice(&current[start..end], &edit.before, &edit.after) {
                    let mut next =
                        String::with_capacity(start + replaced.len() + current.len() - end);
                    next.push_str(&current[..start]);
                    next.push_str(&replaced);
                    next.push_str(&current[end..]);
                    current = next;
                    applied = true;
                }
            }
        }
        if !applied {
            if let Some(replaced) = replace_in_slice(&current, &edit.before, &edit.after) {
                current = replaced;
                applied = true;
            }
        }
        if !applied {
            let snippet = compact_single_line(&edit.before, 60);
            let label = match heading {
                Some(h) => format!("Could not match edit in \"{h}\": \"{snippet}\""),
                None => format!("Could not match edit: \"{snippet}\""),
            };
            warnings.push(label);
        }
    }
    (current, warnings)
}

fn parse_one_based_index(raw: &str) -> Option<usize> {
    let lower = raw.trim().to_ascii_lowercase();
    let num_str = lower
        .strip_prefix("decision")
        .or_else(|| lower.strip_prefix('q'))
        .unwrap_or(&lower)
        .trim();
    let idx: usize = num_str.parse().ok()?;
    idx.checked_sub(1)
}

fn find_question_index(
    questions: &[OrchDecisionQuestion],
    update: &OrchPlanQuestionUpdate,
    allow_heading_fallback: bool,
) -> Option<usize> {
    if let Some(id) = update.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(pos) = questions.iter().position(|q| q.id == id) {
            return Some(pos);
        }
        if let Some(idx) = parse_one_based_index(id) {
            if idx < questions.len() {
                return Some(idx);
            }
        }
    }
    if let Some(prompt) = update
        .prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(pos) = questions
            .iter()
            .position(|q| q.prompt.trim().eq_ignore_ascii_case(prompt))
        {
            return Some(pos);
        }
    }
    if allow_heading_fallback {
        if let Some(heading) = update
            .section_heading
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(pos) = questions.iter().position(|q| {
                q.section_heading
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|h| h.eq_ignore_ascii_case(heading))
            }) {
                return Some(pos);
            }
        }
    }
    None
}

pub(super) fn apply_question_updates(
    base: &[OrchDecisionQuestion],
    updates: &[OrchPlanQuestionUpdate],
) -> (Vec<OrchDecisionQuestion>, Vec<String>) {
    let mut questions = base.to_vec();
    let mut warnings = Vec::new();
    for update in updates {
        let op = update.op.trim().to_ascii_lowercase();
        match op.as_str() {
            "add" => {
                let Some(prompt) = update
                    .prompt
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    warnings.push("Skipped question add with empty prompt".to_string());
                    continue;
                };
                let requested_id = update.id.as_deref().map(str::trim).filter(|s| !s.is_empty());
                let id = match requested_id {
                    Some(raw) if !questions.iter().any(|q| q.id == raw) => raw.to_string(),
                    _ => format!("q_{}", &Uuid::new_v4().simple().to_string()[..8]),
                };
                let section_heading = update
                    .section_heading
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                questions.push(OrchDecisionQuestion {
                    id,
                    prompt: prompt.to_string(),
                    section_heading,
                    options: update.options.clone().unwrap_or_default(),
                    allow_custom: update.allow_custom.unwrap_or(true),
                });
            }
            "update" => {
                let Some(idx) = find_question_index(&questions, update, true) else {
                    let target = update
                        .id
                        .as_deref()
                        .or(update.prompt.as_deref())
                        .or(update.section_heading.as_deref())
                        .unwrap_or("unknown");
                    warnings.push(format!(
                        "Could not find question to update: \"{}\"",
                        compact_single_line(target, 48)
                    ));
                    continue;
                };
                let q = &mut questions[idx];
                if let Some(prompt) = update
                    .prompt
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    q.prompt = prompt.to_string();
                }
                if let Some(ref raw_heading) = update.section_heading {
                    let trimmed = raw_heading.trim();
                    q.section_heading = if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed.to_string())
                    };
                }
                if let Some(ref options) = update.options {
                    q.options = options.clone();
                }
                if let Some(allow_custom) = update.allow_custom {
                    q.allow_custom = allow_custom;
                }
            }
            "remove" => {
                let Some(idx) = find_question_index(&questions, update, false) else {
                    let target = update
                        .id
                        .as_deref()
                        .or(update.prompt.as_deref())
                        .unwrap_or("unknown");
                    warnings.push(format!(
                        "Could not find question to remove: \"{}\"",
                        compact_single_line(target, 48)
                    ));
                    continue;
                };
                questions.remove(idx);
            }
            other => {
                warnings.push(format!("Unknown question update op: \"{other}\""));
            }
        }
    }
    (questions, warnings)
}

struct RecomputedBranch {
    draft_spec_markdown: Option<String>,
    draft_questions: Option<Vec<OrchDecisionQuestion>>,
    conflict_note: Option<String>,
}

fn recompute_branch(
    base_spec: Option<&str>,
    base_questions: &[OrchDecisionQuestion],
    edits: &[OrchPlanSideChatEdit],
) -> RecomputedBranch {
    let active: Vec<&OrchPlanSideChatEdit> = edits.iter().filter(|e| !e.undone).collect();
    if active.is_empty() {
        return RecomputedBranch {
            draft_spec_markdown: None,
            draft_questions: None,
            conflict_note: None,
        };
    }

    let spec_edits: Vec<OrchPlanEdit> = active
        .iter()
        .flat_map(|e| e.spec_edits.iter().cloned())
        .collect();
    let question_updates: Vec<OrchPlanQuestionUpdate> = active
        .iter()
        .flat_map(|e| e.question_updates.iter().cloned())
        .collect();

    let mut warnings = Vec::new();
    let draft_spec_markdown = if spec_edits.is_empty() {
        None
    } else {
        let base_text = base_spec.unwrap_or("");
        let (next_spec, spec_warnings) = apply_spec_edits(base_text, &spec_edits);
        warnings.extend(spec_warnings);
        (next_spec != base_text).then_some(next_spec)
    };

    let draft_questions = if question_updates.is_empty() {
        None
    } else {
        let (next_questions, q_warnings) = apply_question_updates(base_questions, &question_updates);
        warnings.extend(q_warnings);
        (next_questions != base_questions).then_some(next_questions)
    };

    let conflict_note = if warnings.is_empty() {
        None
    } else {
        Some(warnings.join("; "))
    };

    RecomputedBranch {
        draft_spec_markdown,
        draft_questions,
        conflict_note,
    }
}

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

fn resolve_primary_plan_artifact_and_markdown(
    state: &AppState,
    task: &OrchTask,
    decision_id: &str,
) -> (Option<OrchArtifact>, Option<String>) {
    let artifacts = match store::list_artifacts(&state.db, Some(&task.id)) {
        Ok(list) => list,
        Err(_) => return (None, None),
    };
    let Some(art) = pick_primary_plan_artifact(&artifacts, decision_id).cloned() else {
        return (None, None);
    };
    if let Some(content) = art
        .content
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return (Some(art.clone()), Some(content.to_string()));
    }
    let markdown = art
        .path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|path| {
            read_artifact_text(state, task, &art, path)
                .ok()
                .map(|res| res.content)
                .filter(|s| !s.trim().is_empty())
        });
    (Some(art), markdown)
}

fn with_clean_messages(
    db: &Database,
    mut side_chat: OrchPlanSideChat,
) -> Result<OrchPlanSideChat, String> {
    side_chat.messages =
        store::list_decision_chat_messages(db, &side_chat.decision_id, Some(&side_chat.id))?;
    for message in &mut side_chat.messages {
        if message.role == "assistant" {
            message.content = strip_thread_proposals(&strip_plan_edits(&message.content));
        }
    }
    Ok(side_chat)
}

fn load_side_chat(
    db: &Database,
    decision_id: &str,
    chat_id: &str,
) -> Result<OrchPlanSideChat, ApiError> {
    let side_chat = store::get_plan_side_chat(db, chat_id)
        .map_err(internal)?
        .filter(|c| c.decision_id == decision_id)
        .ok_or_else(|| not_found(format!("Side chat '{chat_id}' not found")))?;
    with_clean_messages(db, side_chat).map_err(internal)
}

fn pending_plan(db: &Database, decision_id: &str) -> Result<OrchDecision, ApiError> {
    let decision = store::get_decision(db, decision_id)
        .map_err(internal)?
        .ok_or_else(|| not_found(format!("Decision '{decision_id}' not found")))?;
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

fn derive_title(explicit: Option<&str>, highlight_text: &str) -> String {
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        let compact = compact_single_line(raw, MAX_SIDE_CHAT_TITLE_CHARS);
        if !compact.is_empty() {
            return compact;
        }
    }
    let trimmed = highlight_text.trim_start_matches(|c: char| !c.is_alphanumeric());
    let compact = compact_single_line(
        if trimmed.is_empty() {
            highlight_text
        } else {
            trimmed
        },
        MAX_SIDE_CHAT_TITLE_CHARS,
    );
    if compact.is_empty() {
        "Side chat".to_string()
    } else {
        compact
    }
}

pub(super) fn resolve_side_chat_target(
    db: &Database,
    task: &OrchTask,
    model_override: Option<&str>,
) -> (String, String) {
    if let Some(raw) = model_override.map(str::trim).filter(|s| !s.is_empty()) {
        if raw.eq_ignore_ascii_case("fast") {
            let choices = fallback::effective_choices(db);
            let fast = if !choices.chat_fast.agent.trim().is_empty()
                && !choices.chat_fast.model.trim().is_empty()
            {
                choices.chat_fast
            } else {
                choices.easy
            };
            let fast_same = fast.agent == task.agent_id && fast.model == task.model;
            let dispatch_diff =
                choices.dispatch.agent != task.agent_id || choices.dispatch.model != task.model;
            let chosen = if fast_same && dispatch_diff {
                choices.dispatch
            } else {
                fast
            };
            return (chosen.agent, chosen.model);
        }
        if let Some((agent_id, model)) = raw.split_once("::") {
            let agent = agent_id.trim();
            let model = model.trim();
            if !agent.is_empty() && !model.is_empty() {
                return (agent.to_string(), model.to_string());
            }
        }
    }
    let target = fallback::thread_target(db, task);
    (target.agent_id, target.model)
}

fn format_questions_block(questions: &[OrchDecisionQuestion]) -> String {
    if questions.is_empty() {
        return "- (No decision questions)".to_string();
    }
    let mut lines = Vec::new();
    for (idx, q) in questions.iter().enumerate() {
        let heading = q
            .section_heading
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|h| format!(" [section: {h}]"))
            .unwrap_or_default();
        lines.push(format!("{}. `{}`{}: {}", idx + 1, q.id, heading, q.prompt));
        for opt in &q.options {
            let rec = if opt.recommended {
                " (Recommended)"
            } else {
                ""
            };
            let desc = opt
                .description
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|d| format!(" — {d}"))
                .unwrap_or_default();
            lines.push(format!("   - `{}`: {}{}{}", opt.id, opt.label, rec, desc));
        }
    }
    lines.join("\n")
}

fn build_side_chat_context_block(
    task: &OrchTask,
    decision: &OrchDecision,
    side_chat: &OrchPlanSideChat,
    effective_spec: Option<&str>,
    effective_questions: &[OrchDecisionQuestion],
    domain_map: Option<&str>,
) -> String {
    let mut sections = vec![
        "## Plan Side Chat (Strictly Read-Only)".to_string(),
        "You are in a focused side chat tab anchored to a highlighted passage on a pending Plan Card in Roger.".to_string(),
        "STRICT RULES:".to_string(),
        "- Stay STRICTLY read-only on repository files: NEVER edit files, create files, run shell commands, or try to resolve/dismiss the Plan Card.".to_string(),
        "- Shell execution (run_command / Bash) is blocked in side chat; use only direct read-only file-read or search tools (such as read_file, Grep, Glob, or search_web) and the plan context below.".to_string(),
        "- Keep answers crisp, direct, and grounded in this highlighted passage and the codebase.".to_string(),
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
    let heading_label = side_chat
        .section_heading
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("(not specified)");
    sections.push(format!("### Highlighted Focus (section: {heading_label})"));
    sections.push(format!(
        "<highlight>\n{}\n</highlight>",
        cap_text(&side_chat.highlight_text, MAX_HIGHLIGHT_CONTEXT_CHARS)
    ));

    sections.push(String::new());
    sections.push(format!("### Effective Branch Plan: {}", decision.title));
    if let Some(md) = effective_spec.map(str::trim).filter(|s| !s.is_empty()) {
        sections.push(cap_text(md, MAX_PLAN_CONTEXT_CHARS));
    } else {
        sections.push("(No plan markdown attached yet)".to_string());
    }

    sections.push(String::new());
    sections.push("### Effective Branch Decision Questions".to_string());
    sections.push(format_questions_block(effective_questions));

    if let Some(map) = domain_map.map(str::trim).filter(|s| !s.is_empty()) {
        sections.push(String::new());
        sections.push(map.to_string());
    }

    sections.push(String::new());
    sections.push(
        r#"### Incremental Live Plan Edits
Whenever the user asks for or agrees to a change to the Plan or Decision Questions (or a concrete finding updates the plan), emit small focused `<plan-edit>` blocks inline as soon as each change is ready rather than holding everything for one giant block at the end:
<plan-edit>{"summary":"concise 1-line summary","spec_edits":[{"section_heading":"...","before":"exact current text","after":"new text"}],"question_updates":[{"op":"update","id":"exact_question_id","prompt":"...","section_heading":"...","options":[{"id":"opt1","label":"...","description":"...","recommended":true}]}]}</plan-edit>
- The block must be valid JSON: write newlines inside strings as \n and double quotes as \".
- In `spec_edits`, copy `before` verbatim from the Effective Branch Plan above. Use `""` for `before` to append text, and `""` for `after` to remove text.
- In `question_updates`, `op` is `"update"`, `"add"`, or `"remove"`.
- Either `spec_edits` or `question_updates` may be omitted or empty if only one changes.
- For pure Q&A with no plan or decision change, emit NO `<plan-edit>` block."#
            .to_string(),
    );
    sections.join("\n")
}

pub(super) fn list_for_snapshot(db: &Database) -> Vec<OrchPlanSideChat> {
    store::list_plan_side_chats_for_pending_tasks(db)
        .unwrap_or_default()
        .into_iter()
        .filter(|chat| chat.status != "discarded")
        .filter_map(|chat| with_clean_messages(db, chat).ok())
        .collect()
}

pub(super) async fn stop_task_side_chats(state: &AppState, task_id: &str) {
    for chat in store::list_task_plan_side_chats(&state.db, task_id).unwrap_or_default() {
        let session_id = decision_chat_session_id(&chat.decision_id, &chat.id);
        let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
    }
}

pub(super) async fn close_open_side_chats(state: &AppState, decision_id: &str) -> Result<(), String> {
    for chat in store::list_plan_side_chats(&state.db, decision_id)? {
        if chat.status != "open" {
            continue;
        }
        if store::set_plan_side_chat_status(&state.db, &chat.id, "discarded")? {
            let manager = state.acp_manager.clone();
            let session_id = decision_chat_session_id(&chat.decision_id, &chat.id);
            tokio::spawn(async move {
                manager.evict_chat_sessions(&session_id).await;
            });
            if let Ok(updated) = load_side_chat(&state.db, &chat.decision_id, &chat.id) {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::PlanSideChatUpdated { side_chat: updated });
            }
        }
    }
    Ok(())
}

pub(super) async fn api_list_side_chats(
    State(state): State<AppState>,
    Path(decision_id): Path<String>,
) -> Response {
    match store::get_decision(&state.db, &decision_id) {
        Ok(Some(_)) => {}
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Decision not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
    let chats = match store::list_plan_side_chats(&state.db, &decision_id) {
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
    Path(decision_id): Path<String>,
    Json(body): Json<CreateSideChatBody>,
) -> Response {
    let result = (|| -> Result<OrchPlanSideChat, ApiError> {
        let decision = pending_plan(&state.db, &decision_id)?;
        let highlight_text = body.highlight_text.trim();
        if highlight_text.is_empty() {
            return Err(bad_request("highlight_text is required"));
        }
        let title = derive_title(body.title.as_deref(), highlight_text);
        let created = store::create_plan_side_chat(
            &state.db,
            CreateOrchPlanSideChatParams {
                decision_id: &decision.id,
                task_id: &decision.task_id,
                title: &title,
                highlight_text,
                section_heading: body.section_heading.as_deref(),
            },
        )
        .map_err(internal)?;
        state.orchestrator.publish_event(
            &state,
            OrchEvent::PlanSideChatUpdated {
                side_chat: created.clone(),
            },
        );
        Ok(created)
    })();
    respond(result.map(|side_chat| Json(json!({ "side_chat": side_chat }))))
}

pub(super) async fn api_patch_side_chat(
    State(state): State<AppState>,
    Path((decision_id, chat_id)): Path<(String, String)>,
    Json(body): Json<PatchSideChatBody>,
) -> Response {
    let existing = match load_side_chat(&state.db, &decision_id, &chat_id) {
        Ok(c) => c,
        Err((status, msg)) => return err_resp(status, msg),
    };
    let updated = match store::update_plan_side_chat_model(
        &state.db,
        &existing.id,
        body.model_override.as_deref(),
    ) {
        Ok(Some(c)) => c,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Side chat not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let session_id = decision_chat_session_id(&decision_id, &chat_id);
    let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
    let updated = match with_clean_messages(&state.db, updated) {
        Ok(c) => c,
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    state.orchestrator.publish_event(
        &state,
        OrchEvent::PlanSideChatUpdated {
            side_chat: updated.clone(),
        },
    );
    Json(json!({ "side_chat": updated })).into_response()
}

async fn apply_live_edit_block(
    state: &AppState,
    decision_id: &str,
    chat_id: &str,
    task: &OrchTask,
    parsed: ParsedPlanEdit,
) -> Option<(OrchPlanSideChatEdit, OrchPlanSideChat)> {
    let lock = state.orchestrator.plan_reply_lock_for(decision_id).await;
    let _guard = lock.lock().await;
    let decision = store::get_decision(&state.db, decision_id).ok().flatten()?;
    if decision.status != "pending" || decision.kind != "plan" {
        return None;
    }
    let mut side_chat = store::get_plan_side_chat(&state.db, chat_id).ok().flatten()?;
    if side_chat.decision_id != decision_id || side_chat.status != "open" {
        return None;
    }
    let edit = OrchPlanSideChatEdit {
        id: format!("psedit_{}", Uuid::new_v4()),
        summary: parsed.summary,
        spec_edits: parsed.spec_edits,
        question_updates: parsed.question_updates,
        undone: false,
        message_id: None,
        created_at: Utc::now().to_rfc3339(),
    };
    side_chat.edits.push(edit.clone());
    let (_, base_spec) = resolve_primary_plan_artifact_and_markdown(state, task, decision_id);
    let recomputed = recompute_branch(base_spec.as_deref(), &decision.questions, &side_chat.edits);
    let saved = store::save_plan_side_chat_branch(
        &state.db,
        &side_chat.id,
        recomputed.draft_spec_markdown.as_deref(),
        recomputed.draft_questions.as_deref(),
        &side_chat.edits,
        recomputed.conflict_note.as_deref(),
    )
    .ok()
    .flatten()?;
    let cleaned = with_clean_messages(&state.db, saved).ok()?;
    state.orchestrator.publish_event(
        state,
        OrchEvent::PlanSideChatUpdated {
            side_chat: cleaned.clone(),
        },
    );
    Some((edit, cleaned))
}

pub(super) async fn api_stream_side_chat(
    State(state): State<AppState>,
    Path((decision_id, chat_id)): Path<(String, String)>,
    Json(body): Json<StreamSideChatBody>,
) -> Response {
    let decision = match pending_plan(&state.db, &decision_id) {
        Ok(d) => d,
        Err((status, msg)) => return err_resp(status, msg),
    };
    let mut side_chat = match load_side_chat(&state.db, &decision_id, &chat_id) {
        Ok(c) => c,
        Err((status, msg)) => return err_resp(status, msg),
    };
    if side_chat.status != "open" {
        return err_resp(
            StatusCode::CONFLICT,
            format!("Side chat '{chat_id}' is already {}", side_chat.status),
        );
    }
    let task = match store::get_task(&state.db, &decision.task_id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let content = body.content.trim().to_string();
    let retry_user = body
        .retry
        .then(|| side_chat.messages.last().filter(|m| m.role == "user").cloned())
        .flatten();
    if retry_user.is_none() && content.is_empty() && body.attachments.is_empty() {
        return err_resp(StatusCode::BAD_REQUEST, "content or attachments is required");
    }

    if let Some(requested_override) = body.model_override {
        let prev = side_chat.model_override.clone();
        if let Ok(Some(updated)) = store::update_plan_side_chat_model(
            &state.db,
            &side_chat.id,
            requested_override.as_deref(),
        ) {
            if updated.model_override != prev {
                let session_id = decision_chat_session_id(&decision_id, &chat_id);
                let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
                side_chat.model_override = updated.model_override.clone();
                if let Ok(cleaned) = with_clean_messages(&state.db, updated) {
                    state.orchestrator.publish_event(
                        &state,
                        OrchEvent::PlanSideChatUpdated { side_chat: cleaned },
                    );
                }
            }
        }
    }

    let user_msg = match retry_user {
        Some(existing) => {
            let session_id = decision_chat_session_id(&decision_id, &chat_id);
            let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
            existing
        }
        None => match store::add_decision_chat_message(
            &state.db,
            &decision_id,
            &chat_id,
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

    let session_id = decision_chat_session_id(&decision_id, &chat_id);
    let stored_history =
        store::list_decision_chat_messages(&state.db, &decision_id, Some(&chat_id))
            .unwrap_or_default()
            .into_iter()
            .map(|mut m| {
                if m.role == "assistant" {
                    m.content = strip_thread_proposals(&strip_plan_edits(&m.content));
                }
                m
            })
            .collect();
    let (agent_id, model) =
        resolve_side_chat_target(&state.db, &task, side_chat.model_override.as_deref());
    let history = decision_chat_messages_to_history(&session_id, &model, stored_history);
    let settings = read_only_settings(&state);

    let (_, base_spec) = resolve_primary_plan_artifact_and_markdown(&state, &task, &decision.id);
    let effective_spec = side_chat
        .draft_spec_markdown
        .as_deref()
        .or(base_spec.as_deref());
    let effective_questions = side_chat
        .draft_questions
        .as_deref()
        .unwrap_or(&decision.questions);
    let domain_map = domain_context::format_project_domain_context(
        &state.db,
        task.project_id.as_deref(),
        DomainContextDetail::Compact,
    );
    let mut context_block = build_side_chat_context_block(
        &task,
        &decision,
        &side_chat,
        effective_spec,
        effective_questions,
        domain_map.as_deref(),
    );
    context_block.push_str("\n\n");
    context_block.push_str(&build_thread_proposal_context_block(&state.db));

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
    let decision_id_clone = decision_id.clone();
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
            history,
            context_block,
            settings,
            attachments_dir: state_clone.db.attachments_dir.clone(),
        };

        let acp_mgr = state_clone.acp_manager.clone();
        let turn_handle =
            tokio::spawn(async move { acp_mgr.stream_turn(turn_req, acp_tx, cancel_rx).await });

        let mut cancel_tx_opt = Some(cancel_tx);
        let mut client_cancelled = false;
        let mut scanner = PlanEditScanner::default();
        let mut proposal_scanner = ThreadProposalScanner::default();
        let mut pending_proposals: Vec<ParsedThreadProposal> = Vec::new();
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
                                                ScannerEvent::Text(clean) => {
                                                    emit_sse(&sse_tx, "delta", json!({ "text": clean }).to_string()).await;
                                                }
                                                ScannerEvent::EditBlock(raw_prop) => {
                                                    if let Some(parsed) = parse_thread_proposal_block(&raw_prop) {
                                                        pending_proposals.push(parsed);
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    ScannerEvent::EditBlock(raw_block) => {
                                        if let Some(parsed) = parse_plan_edit_block(&raw_block) {
                                            if let Some((edit, updated_chat)) = apply_live_edit_block(
                                                &state_clone,
                                                &decision_id_clone,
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
                        ScannerEvent::Text(clean) => {
                            emit_sse(&sse_tx, "delta", json!({ "text": clean }).to_string()).await;
                        }
                        ScannerEvent::EditBlock(raw_prop) => {
                            if let Some(parsed) = parse_thread_proposal_block(&raw_prop) {
                                pending_proposals.push(parsed);
                            }
                        }
                    }
                }
            }
        }
        for prop_ev in proposal_scanner.finish() {
            if let ScannerEvent::Text(clean) = prop_ev {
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

        let mut cleaned_content = strip_thread_proposals(&strip_plan_edits(&raw_accumulated));
        if client_cancelled {
            cleaned_content = super::standalone_chat::cut_off(&cleaned_content);
        }
        let should_save =
            !cleaned_content.is_empty() || !turn_edit_ids.is_empty() || !pending_proposals.is_empty();
        if should_save {
            match store::add_decision_chat_message(
                &state_clone.db,
                &decision_id_clone,
                &chat_id_clone,
                "assistant",
                &cleaned_content,
                Vec::new(),
                thoughts,
                tool_calls,
            ) {
                Ok(mut saved_msg) => {
                    if !pending_proposals.is_empty() {
                        let persisted = persist_parsed_proposals(
                            &state_clone,
                            "plan_side",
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
                            .plan_reply_lock_for(&decision_id_clone)
                            .await;
                        let _guard = lock.lock().await;
                        if !turn_edit_ids.is_empty() {
                            if let Ok(Some(mut current)) =
                                store::get_plan_side_chat(&state_clone.db, &chat_id_clone)
                            {
                                let mut changed = false;
                                for edit in &mut current.edits {
                                    if turn_edit_ids.contains(&edit.id) {
                                        edit.message_id = Some(saved_msg.id.clone());
                                        changed = true;
                                    }
                                }
                                if changed {
                                    let _ = store::save_plan_side_chat_branch(
                                        &state_clone.db,
                                        &current.id,
                                        current.draft_spec_markdown.as_deref(),
                                        current.draft_questions.as_deref(),
                                        &current.edits,
                                        current.conflict_note.as_deref(),
                                    );
                                }
                            }
                        }
                        load_side_chat(&state_clone.db, &decision_id_clone, &chat_id_clone).ok()
                    };
                    if let Some(ref chat) = updated_chat {
                        state_clone.orchestrator.publish_event(
                            &state_clone,
                            OrchEvent::PlanSideChatUpdated {
                                side_chat: chat.clone(),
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

pub(super) async fn api_undo_side_chat_edit(
    State(state): State<AppState>,
    Path((decision_id, chat_id, edit_id)): Path<(String, String, String)>,
    body: Bytes,
) -> Response {
    let explicit_undone = if body.iter().all(|b| b.is_ascii_whitespace()) {
        None
    } else {
        match serde_json::from_slice::<UndoSideChatEditBody>(&body) {
            Ok(parsed) => parsed.undone,
            Err(e) => return err_resp(StatusCode::BAD_REQUEST, format!("Invalid JSON body: {e}")),
        }
    };

    let lock = state.orchestrator.plan_reply_lock_for(&decision_id).await;
    let _guard = lock.lock().await;
    let result = (|| -> Result<OrchPlanSideChat, ApiError> {
        let decision = pending_plan(&state.db, &decision_id)?;
        let task = store::get_task(&state.db, &decision.task_id)
            .map_err(internal)?
            .ok_or_else(|| not_found("Task not found"))?;
        let mut side_chat = load_side_chat(&state.db, &decision_id, &chat_id)?;
        let edit = side_chat
            .edits
            .iter_mut()
            .find(|e| e.id == edit_id)
            .ok_or_else(|| not_found(format!("Edit '{edit_id}' not found")))?;
        edit.undone = explicit_undone.unwrap_or(!edit.undone);

        let (_, base_spec) =
            resolve_primary_plan_artifact_and_markdown(&state, &task, &decision.id);
        let recomputed =
            recompute_branch(base_spec.as_deref(), &decision.questions, &side_chat.edits);
        let saved = store::save_plan_side_chat_branch(
            &state.db,
            &side_chat.id,
            recomputed.draft_spec_markdown.as_deref(),
            recomputed.draft_questions.as_deref(),
            &side_chat.edits,
            recomputed.conflict_note.as_deref(),
        )
        .map_err(internal)?
        .ok_or_else(|| not_found(format!("Side chat '{chat_id}' not found")))?;
        let cleaned = with_clean_messages(&state.db, saved).map_err(internal)?;
        state.orchestrator.publish_event(
            &state,
            OrchEvent::PlanSideChatUpdated {
                side_chat: cleaned.clone(),
            },
        );
        Ok(cleaned)
    })();
    respond(result.map(|side_chat| Json(json!({ "side_chat": side_chat }))))
}

fn build_merge_summary(side_chat: &OrchPlanSideChat, active: &[&OrchPlanSideChatEdit]) -> String {
    let summaries: Vec<&str> = active
        .iter()
        .map(|e| e.summary.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if summaries.is_empty() {
        format!("Merged side chat: {}", side_chat.title)
    } else {
        cap_text(&summaries.join("; "), MAX_EDIT_SUMMARY_CHARS)
    }
}

pub(super) async fn api_merge_side_chat(
    State(state): State<AppState>,
    Path((decision_id, chat_id)): Path<(String, String)>,
) -> Response {
    let lock = state.orchestrator.plan_reply_lock_for(&decision_id).await;
    let _guard = lock.lock().await;

    let decision = match pending_plan(&state.db, &decision_id) {
        Ok(d) => d,
        Err((status, msg)) => return err_resp(status, msg),
    };
    let task = match store::get_task(&state.db, &decision.task_id) {
        Ok(Some(t)) => t,
        Ok(None) => return err_resp(StatusCode::NOT_FOUND, "Task not found"),
        Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let side_chat = match load_side_chat(&state.db, &decision_id, &chat_id) {
        Ok(c) => c,
        Err((status, msg)) => return err_resp(status, msg),
    };
    if side_chat.status != "open" {
        return err_resp(
            StatusCode::CONFLICT,
            format!("Side chat '{chat_id}' is already {}", side_chat.status),
        );
    }

    let active: Vec<&OrchPlanSideChatEdit> = side_chat.edits.iter().filter(|e| !e.undone).collect();
    let spec_edits: Vec<OrchPlanEdit> = active
        .iter()
        .flat_map(|e| e.spec_edits.iter().cloned())
        .collect();
    let question_updates: Vec<OrchPlanQuestionUpdate> = active
        .iter()
        .flat_map(|e| e.question_updates.iter().cloned())
        .collect();

    let (primary_artifact, base_spec) =
        resolve_primary_plan_artifact_and_markdown(&state, &task, &decision.id);
    let mut merged_artifact: Option<OrchArtifact> = None;
    let mut next_base_spec = base_spec.clone();

    if !spec_edits.is_empty() {
        let base_text = base_spec.as_deref().unwrap_or("");
        let (next_spec, _) = apply_spec_edits(base_text, &spec_edits);
        if next_spec != base_text {
            if let Some(art) = primary_artifact {
                let merge_summary = build_merge_summary(&side_chat, &active);
                match store::update_artifact(
                    &state.db,
                    &art.id,
                    UpdateOrchArtifactParams {
                        content: Some(next_spec.clone()),
                        author: "agent".to_string(),
                        summary: Some(merge_summary),
                        ..Default::default()
                    },
                ) {
                    Ok(Some(updated_art)) => {
                        state.orchestrator.publish_event(
                            &state,
                            OrchEvent::ArtifactUpdated {
                                artifact: updated_art.clone(),
                                task_title: task.title.clone(),
                                by_roger: false,
                            },
                        );
                        merged_artifact = Some(updated_art);
                        next_base_spec = Some(next_spec);
                    }
                    Ok(None) => {}
                    Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
                }
            }
        }
    }

    let mut merged_decision = decision.clone();
    if !question_updates.is_empty() {
        let (next_questions, _) = apply_question_updates(&decision.questions, &question_updates);
        if next_questions != decision.questions {
            match store::update_decision_questions(&state.db, &decision.id, next_questions) {
                Ok(Some(updated_dec)) => {
                    state.orchestrator.publish_event(
                        &state,
                        OrchEvent::DecisionUpdated {
                            decision: updated_dec.clone(),
                            task_title: task.title.clone(),
                        },
                    );
                    merged_decision = updated_dec;
                }
                Ok(None) => {}
                Err(e) => return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e),
            }
        }
    }

    if let Err(e) = store::set_plan_side_chat_status(&state.db, &side_chat.id, "merged") {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    let session_id = decision_chat_session_id(&decision_id, &chat_id);
    let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
    let merged_chat = match load_side_chat(&state.db, &decision_id, &chat_id) {
        Ok(c) => c,
        Err((status, msg)) => return err_resp(status, msg),
    };
    state.orchestrator.publish_event(
        &state,
        OrchEvent::PlanSideChatUpdated {
            side_chat: merged_chat.clone(),
        },
    );

    let mut rebased_side_chats = Vec::new();
    let others = store::list_plan_side_chats(&state.db, &decision_id).unwrap_or_default();
    for other in others {
        if other.id == side_chat.id || other.status != "open" {
            continue;
        }
        if !other.edits.iter().any(|e| !e.undone) {
            continue;
        }
        let recomputed = recompute_branch(
            next_base_spec.as_deref(),
            &merged_decision.questions,
            &other.edits,
        );
        if let Ok(Some(saved)) = store::save_plan_side_chat_branch(
            &state.db,
            &other.id,
            recomputed.draft_spec_markdown.as_deref(),
            recomputed.draft_questions.as_deref(),
            &other.edits,
            recomputed.conflict_note.as_deref(),
        ) {
            if let Ok(cleaned) = with_clean_messages(&state.db, saved) {
                state.orchestrator.publish_event(
                    &state,
                    OrchEvent::PlanSideChatUpdated {
                        side_chat: cleaned.clone(),
                    },
                );
                rebased_side_chats.push(cleaned);
            }
        }
    }

    Json(json!({
        "side_chat": merged_chat,
        "artifact": merged_artifact,
        "decision": merged_decision,
        "rebased_side_chats": rebased_side_chats,
    }))
    .into_response()
}

pub(super) async fn api_discard_side_chat(
    State(state): State<AppState>,
    Path((decision_id, chat_id)): Path<(String, String)>,
) -> Response {
    let lock = state.orchestrator.plan_reply_lock_for(&decision_id).await;
    let _guard = lock.lock().await;
    if let Err((status, msg)) = load_side_chat(&state.db, &decision_id, &chat_id) {
        return err_resp(status, msg);
    }
    if let Err(e) = store::set_plan_side_chat_status(&state.db, &chat_id, "discarded") {
        return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    let session_id = decision_chat_session_id(&decision_id, &chat_id);
    let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
    let updated = match load_side_chat(&state.db, &decision_id, &chat_id) {
        Ok(c) => c,
        Err((status, msg)) => return err_resp(status, msg),
    };
    state.orchestrator.publish_event(
        &state,
        OrchEvent::PlanSideChatUpdated {
            side_chat: updated.clone(),
        },
    );
    Json(json!({ "side_chat": updated })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordination::orchestrator::store::{
        CreateOrchArtifactParams, CreateOrchDecisionParams, CreateOrchTaskParams,
    };
    use crate::coordination::orchestrator::types::OrchDecisionOption;
    use crate::app::AppState;
    use crate::http::build_router;
    use crate::runtime::agent_registry::AgentRegistry;
    use serde_json::Value;
    use tokio::net::TcpListener;

    async fn spawn_test_server() -> (String, AppState, PathBuf) {
        let tmp = std::env::temp_dir().join(format!("roger-pschat-test-{}", Uuid::new_v4()));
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

    fn seed_plan(
        state: &AppState,
        spec_md: &str,
        questions: Vec<OrchDecisionQuestion>,
    ) -> (OrchTask, OrchDecision, OrchArtifact) {
        let task = store::create_task(
            &state.db,
            CreateOrchTaskParams {
                title: "Build side chat".into(),
                goal: "Highlight to side chat".into(),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let decision = store::create_decision(
            &state.db,
            CreateOrchDecisionParams {
                task_id: task.id.clone(),
                title: "Side chat plan".into(),
                question: "Approve?".into(),
                summary: String::new(),
                kind: Some("plan".into()),
                questions,
                ..Default::default()
            },
        )
        .unwrap();
        let artifact = store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task.id.clone(),
                decision_id: Some(decision.id.clone()),
                kind: "spec".into(),
                title: "Plan".into(),
                path: None,
                content: Some(spec_md.into()),
                metadata: None,
            },
        )
        .unwrap();
        (task, decision, artifact)
    }

    #[test]
    fn scanner_handles_chunked_tags_multiple_blocks_and_malformed_json() {
        let mut scanner = PlanEditScanner::default();
        let chunks = [
            "Intro <pl",
            "an-edit>{\"summary\":\"First\",",
            "\"spec_edits\":[{\"before\":\"a\",\"after\":\"b\"}]}</plan-ed",
            "it> middle <plan-edit>{bad json}</plan-edit> tail <plan-edit>{\"summary\":\"Second\",\"question_updates\":[{\"op\":\"add\",\"prompt\":\"New?\"}]}</plan-edit> end",
        ];
        let mut visible = String::new();
        let mut blocks = Vec::new();
        for chunk in chunks {
            for ev in scanner.push(chunk) {
                match ev {
                    ScannerEvent::Text(t) => visible.push_str(&t),
                    ScannerEvent::EditBlock(b) => blocks.push(b),
                }
            }
        }
        for ev in scanner.finish() {
            if let ScannerEvent::Text(t) = ev {
                visible.push_str(&t);
            }
        }
        assert_eq!(visible, "Intro  middle  tail  end");
        assert_eq!(blocks.len(), 3);
        assert_eq!(parse_plan_edit_block(&blocks[0]).unwrap().summary, "First");
        assert!(parse_plan_edit_block(&blocks[1]).is_none());
        assert_eq!(parse_plan_edit_block(&blocks[2]).unwrap().summary, "Second");
        assert_eq!(
            strip_plan_edits("Hi <plan-edit>{\"summary\":\"x\"}</plan-edit> bye <plan-ed"),
            "Hi  bye"
        );
    }

    #[test]
    fn apply_spec_edits_covers_section_replace_append_remove_and_warning() {
        let base = "# Plan\n\n## Storage\nUse SQLite.\n\n## API\nUse REST.\n";
        let (updated, warnings) = apply_spec_edits(
            base,
            &[
                OrchPlanEdit {
                    section_heading: Some("Storage".into()),
                    before: "Use SQLite.".into(),
                    after: "Use SQLite with WAL.".into(),
                },
                OrchPlanEdit {
                    section_heading: Some("Storage".into()),
                    before: String::new(),
                    after: "Index by decision_id.".into(),
                },
                OrchPlanEdit {
                    section_heading: Some("API".into()),
                    before: "Use REST.\n".into(),
                    after: String::new(),
                },
                OrchPlanEdit {
                    section_heading: Some("API".into()),
                    before: "nonexistent text".into(),
                    after: "replaced".into(),
                },
            ],
        );
        assert!(updated.contains("Use SQLite with WAL."));
        assert!(updated.contains("Index by decision_id."));
        assert!(updated.find("Index by decision_id.").unwrap() < updated.find("## API").unwrap());
        assert!(!updated.contains("Use REST."));
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("nonexistent text"));
    }

    #[test]
    fn apply_question_updates_handles_add_update_and_remove() {
        let base = vec![
            OrchDecisionQuestion {
                id: "q1".into(),
                prompt: "Pick storage?".into(),
                section_heading: Some("Storage".into()),
                options: vec![OrchDecisionOption {
                    id: "sqlite".into(),
                    label: "SQLite".into(),
                    description: None,
                    recommended: true,
                }],
                allow_custom: true,
            },
            OrchDecisionQuestion {
                id: "q2".into(),
                prompt: "Pick transport?".into(),
                section_heading: Some("API".into()),
                options: vec![],
                allow_custom: true,
            },
        ];
        let (next, warnings) = apply_question_updates(
            &base,
            &[
                OrchPlanQuestionUpdate {
                    op: "update".into(),
                    id: Some("q1".into()),
                    prompt: Some("Pick database?".into()),
                    section_heading: None,
                    options: None,
                    allow_custom: Some(false),
                },
                OrchPlanQuestionUpdate {
                    op: "remove".into(),
                    id: Some("Decision 2".into()),
                    prompt: None,
                    section_heading: None,
                    options: None,
                    allow_custom: None,
                },
                OrchPlanQuestionUpdate {
                    op: "add".into(),
                    id: Some("q3".into()),
                    prompt: Some("Need retries?".into()),
                    section_heading: Some("Reliability".into()),
                    options: Some(vec![]),
                    allow_custom: None,
                },
            ],
        );
        assert!(warnings.is_empty());
        assert_eq!(next.len(), 2);
        assert_eq!(next[0].id, "q1");
        assert_eq!(next[0].prompt, "Pick database?");
        assert!(!next[0].allow_custom);
        assert_eq!(next[1].id, "q3");
        assert_eq!(next[1].prompt, "Need retries?");
        assert!(next[1].allow_custom);
    }

    #[tokio::test]
    async fn side_chat_round_trip_undo_redo_merge_rebase_and_conflict() {
        let (base, state, tmp) = spawn_test_server().await;
        let client = reqwest::Client::new();
        let initial_spec = "# Plan\n\n## Alpha\nKeep alpha v1.\n\n## Beta\nKeep beta v1.\n";
        let initial_questions = vec![OrchDecisionQuestion {
            id: "q1".into(),
            prompt: "Use fast mode?".into(),
            section_heading: Some("Alpha".into()),
            options: vec![],
            allow_custom: true,
        }];
        let (_task, decision, artifact) = seed_plan(&state, initial_spec, initial_questions);

        let c1: Value = client
            .post(format!("{base}/api/orchestrator/decisions/{}/side-chats", decision.id))
            .json(&json!({
                "highlight_text": "Keep alpha v1.",
                "section_heading": "Alpha",
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let chat1_id = c1["side_chat"]["id"].as_str().unwrap().to_string();

        let c2: Value = client
            .post(format!("{base}/api/orchestrator/decisions/{}/side-chats", decision.id))
            .json(&json!({
                "highlight_text": "Keep beta v1.",
                "section_heading": "Beta",
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let chat2_id = c2["side_chat"]["id"].as_str().unwrap().to_string();

        let edit1 = OrchPlanSideChatEdit {
            id: "psedit_1".into(),
            summary: "Bump alpha".into(),
            spec_edits: vec![OrchPlanEdit {
                section_heading: Some("Alpha".into()),
                before: "Keep alpha v1.".into(),
                after: "Keep alpha v2.".into(),
            }],
            question_updates: vec![OrchPlanQuestionUpdate {
                op: "add".into(),
                id: Some("q2".into()),
                prompt: Some("Cache alpha?".into()),
                section_heading: Some("Alpha".into()),
                options: None,
                allow_custom: Some(true),
            }],
            undone: false,
            message_id: None,
            created_at: Utc::now().to_rfc3339(),
        };
        store::save_plan_side_chat_branch(
            &state.db,
            &chat1_id,
            Some("# Plan\n\n## Alpha\nKeep alpha v2.\n\n## Beta\nKeep beta v1.\n"),
            None,
            &[edit1],
            None,
        )
        .unwrap();

        let undone: Value = client
            .post(format!(
                "{base}/api/orchestrator/decisions/{}/side-chats/{chat1_id}/edits/psedit_1/undo",
                decision.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(undone["side_chat"]["draft_spec_markdown"].is_null());
        assert!(undone["side_chat"]["draft_questions"].is_null());
        assert_eq!(undone["side_chat"]["edits"][0]["undone"], true);

        let redone: Value = client
            .post(format!(
                "{base}/api/orchestrator/decisions/{}/side-chats/{chat1_id}/edits/psedit_1/undo",
                decision.id
            ))
            .json(&json!({ "undone": false }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(redone["side_chat"]["draft_spec_markdown"]
            .as_str()
            .unwrap()
            .contains("Keep alpha v2."));
        assert_eq!(
            redone["side_chat"]["draft_questions"]
                .as_array()
                .unwrap()
                .len(),
            2
        );

        let edit2_clean = OrchPlanSideChatEdit {
            id: "psedit_2a".into(),
            summary: "Bump beta".into(),
            spec_edits: vec![OrchPlanEdit {
                section_heading: Some("Beta".into()),
                before: "Keep beta v1.".into(),
                after: "Keep beta v2.".into(),
            }],
            question_updates: vec![],
            undone: false,
            message_id: None,
            created_at: Utc::now().to_rfc3339(),
        };
        let edit2_conflict = OrchPlanSideChatEdit {
            id: "psedit_2b".into(),
            summary: "Conflicting alpha edit".into(),
            spec_edits: vec![OrchPlanEdit {
                section_heading: Some("Alpha".into()),
                before: "Keep alpha v1.".into(),
                after: "Keep alpha v3.".into(),
            }],
            question_updates: vec![],
            undone: false,
            message_id: None,
            created_at: Utc::now().to_rfc3339(),
        };
        store::save_plan_side_chat_branch(
            &state.db,
            &chat2_id,
            None,
            None,
            &[edit2_clean, edit2_conflict],
            None,
        )
        .unwrap();

        let merged: Value = client
            .post(format!(
                "{base}/api/orchestrator/decisions/{}/side-chats/{chat1_id}/merge",
                decision.id
            ))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(merged["side_chat"]["status"], "merged");
        assert_eq!(merged["artifact"]["version"], artifact.version + 1);
        assert!(merged["artifact"]["content"]
            .as_str()
            .unwrap()
            .contains("Keep alpha v2."));
        assert_eq!(merged["decision"]["questions"].as_array().unwrap().len(), 2);

        let rebased = &merged["rebased_side_chats"][0];
        assert_eq!(rebased["id"], chat2_id);
        let rebased_spec = rebased["draft_spec_markdown"].as_str().unwrap();
        assert!(rebased_spec.contains("Keep alpha v2."));
        assert!(rebased_spec.contains("Keep beta v2."));
        assert!(rebased["conflict_note"]
            .as_str()
            .unwrap()
            .contains("Keep alpha v1."));

        let snapshot: Value = client
            .get(format!("{base}/api/orchestrator"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(snapshot["plan_side_chats"].as_array().unwrap().len(), 2);

        store::resolve_decision(&state.db, &decision.id, "resolved", Some("Done")).unwrap();
        let guarded =
            store::update_decision_questions(&state.db, &decision.id, vec![]).unwrap();
        assert!(guarded.is_none());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    fn register_mock_agent(state: &AppState, tmp: &std::path::Path) {
        assert!(
            crate::runtime::agent_registry::resolve_mock_acp_binary().is_some(),
            "run `cargo build --bin roger-mock-acp` first"
        );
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
    }

    #[tokio::test]
    async fn side_chat_recovers_after_blocked_execute_permission_abort() {
        let (base, state, tmp) = spawn_test_server().await;
        register_mock_agent(&state, &tmp);
        let client = reqwest::Client::new();
        let (_task, decision, _artifact) =
            seed_plan(&state, "# Plan\n\n## PTY\nUse a worktree PTY.\n", vec![]);

        let created: Value = client
            .post(format!("{base}/api/orchestrator/decisions/{}/side-chats", decision.id))
            .json(&json!({
                "highlight_text": "worktree PTY",
                "section_heading": "PTY",
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let chat_id = created["side_chat"]["id"].as_str().unwrap().to_string();

        let sse_body = client
            .post(format!(
                "{base}/api/orchestrator/decisions/{}/side-chats/{chat_id}/stream",
                decision.id
            ))
            .json(&json!({
                "content": "denyabort Could we replace pty with rex?",
                "attachments": [],
            }))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();

        assert!(
            sse_body.contains("event: done"),
            "expected side chat recovery to complete with done, got:\n{sse_body}"
        );
        assert!(
            !sse_body.contains("event: error"),
            "expected no error event after permission denial recovery, got:\n{sse_body}"
        );

        let loaded = load_side_chat(&state.db, &decision.id, &chat_id).unwrap();
        assert_eq!(loaded.messages.len(), 2);
        assert_eq!(loaded.messages[0].role, "user");
        assert_eq!(loaded.messages[1].role, "assistant");
        assert!(
            !loaded.messages[1].content.trim().is_empty(),
            "expected non-empty recovered assistant reply"
        );

        let session_id = decision_chat_session_id(&decision.id, &chat_id);
        let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn side_chat_emits_error_and_skips_empty_assistant_message_on_tool_only_turn() {
        let (base, state, tmp) = spawn_test_server().await;
        register_mock_agent(&state, &tmp);
        let client = reqwest::Client::new();
        let (_task, decision, _artifact) =
            seed_plan(&state, "# Plan\n\n## PTY\nUse a worktree PTY.\n", vec![]);

        let created: Value = client
            .post(format!("{base}/api/orchestrator/decisions/{}/side-chats", decision.id))
            .json(&json!({
                "highlight_text": "worktree PTY",
                "section_heading": "PTY",
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let chat_id = created["side_chat"]["id"].as_str().unwrap().to_string();

        let sse_body = client
            .post(format!(
                "{base}/api/orchestrator/decisions/{}/side-chats/{chat_id}/stream",
                decision.id
            ))
            .json(&json!({
                "content": "emptytool check",
                "attachments": [],
            }))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();

        assert!(
            sse_body.contains("event: error"),
            "expected error event on empty tool-only turn, got:\n{sse_body}"
        );
        assert!(
            sse_body.contains("The agent returned no answer"),
            "expected clear empty-reply error message, got:\n{sse_body}"
        );

        let loaded = load_side_chat(&state.db, &decision.id, &chat_id).unwrap();
        assert_eq!(
            loaded.messages.len(),
            1,
            "must not persist an empty invisible assistant message"
        );
        assert_eq!(loaded.messages[0].role, "user");

        let session_id = decision_chat_session_id(&decision.id, &chat_id);
        let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[tokio::test]
    async fn side_chat_recovers_after_tool_only_turn_and_silent_session() {
        let (base, state, tmp) = spawn_test_server().await;
        register_mock_agent(&state, &tmp);
        let client = reqwest::Client::new();
        let (_task, decision, _artifact) =
            seed_plan(&state, "# Plan\n\n## PTY\nUse a worktree PTY.\n", vec![]);

        let created: Value = client
            .post(format!("{base}/api/orchestrator/decisions/{}/side-chats", decision.id))
            .json(&json!({
                "highlight_text": "worktree PTY",
                "section_heading": "PTY",
            }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let chat_id = created["side_chat"]["id"].as_str().unwrap().to_string();

        let tool_sse = client
            .post(format!(
                "{base}/api/orchestrator/decisions/{}/side-chats/{chat_id}/stream",
                decision.id
            ))
            .json(&json!({
                "content": "toolonce check",
                "attachments": [],
            }))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(
            tool_sse.contains("event: done") && !tool_sse.contains("event: error"),
            "expected tool-only turn to recover with done, got:\n{tool_sse}"
        );

        let marker = tmp.join("silent-once.marker");
        let silent_sse = client
            .post(format!(
                "{base}/api/orchestrator/decisions/{}/side-chats/{chat_id}/stream",
                decision.id
            ))
            .json(&json!({
                "content": format!("silentonce={} explain PTY", marker.display()),
                "attachments": [],
            }))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(
            silent_sse.contains("event: done") && !silent_sse.contains("event: error"),
            "expected silent turn to recover on fresh session, got:\n{silent_sse}"
        );
        assert!(marker.exists());

        let loaded = load_side_chat(&state.db, &decision.id, &chat_id).unwrap();
        assert_eq!(loaded.messages.len(), 4);
        assert_eq!(loaded.messages[1].role, "assistant");
        assert_eq!(loaded.messages[3].role, "assistant");
        assert!(!loaded.messages[1].content.trim().is_empty());
        assert!(!loaded.messages[3].content.trim().is_empty());

        let session_id = decision_chat_session_id(&decision.id, &chat_id);
        let _ = state.acp_manager.evict_chat_sessions(&session_id).await;
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn side_chat_context_includes_domain_guidance_and_repo_map() {
        let task = OrchTask {
            ticket_number: 1,
            blocked_by: vec![],
            block_note: None,
            changed_code: false,
            id: "otask_sc".into(),
            title: "Side chat domain test".into(),
            goal: "Refine contracts".into(),
            status: crate::coordination::orchestrator::types::OrchTaskStatus::NeedsDecision,
            project_id: None,
            branch: None,
            base_branch: None,
            worktree_path: None,
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            preferred_agent_id: None,
            preferred_model: None,
            work_type: None,
            routing_slot: None,
            base_routing_slot: None,
            slot_escalation_reason: None,
            verification_failures_on_slot: 0,
            is_writer: false,
            work_key: None,
            latest_summary: String::new(),
            current_activity: None,
            queue_reason: None,
            compute_paused_at: None,
            error: None,
            suggested_actions: vec![],
            run_targets: vec![],
            merge_queued: false,
            merge_queued_strategy: None,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: None,
            merge_push_error: None,
            auto_resumed_at: None,
            auto_resume_count: 0,
            merge_blocker: None,
            conflict_resolution: None,
            work_stage: "planning".into(),
            parent_task_id: None,
            source_task_ids: vec![],
            unfinished_subthreads: 0,
            waits_held: false,
            queued_messages: vec![],
            autonomy_mode: crate::coordination::orchestrator::types::AutonomyMode::Off,
            loop_config: None,
            loop_state: None,
            created_at: "2026-01-01T00:00:00Z".into(),
            updated_at: "2026-01-01T00:00:00Z".into(),
            node_id: None,
            requested_node_id: None,
            remote_branch_sha: None,
            node_name: None,
        };
        let decision = OrchDecision {
            id: "odec_sc".into(),
            task_id: "otask_sc".into(),
            title: "Plan".into(),
            question: "Approve?".into(),
            summary: String::new(),
            kind: "plan".into(),
            options: vec![],
            questions: vec![],
            status: "pending".into(),
            answer: None,
            created_at: String::new(),
            resolved_at: None,
            outcome: None,
        };
        let side_chat = OrchPlanSideChat {
            id: "pschat_1".into(),
            decision_id: "odec_sc".into(),
            task_id: "otask_sc".into(),
            title: "Data flow".into(),
            highlight_text: "Contract shape".into(),
            section_heading: Some("Design".into()),
            status: "open".into(),
            position: 0,
            model_override: None,
            draft_spec_markdown: None,
            draft_questions: None,
            edits: vec![],
            conflict_note: None,
            messages: vec![],
            created_at: String::new(),
            updated_at: String::new(),
        };

        let ctx = build_side_chat_context_block(
            &task,
            &decision,
            &side_chat,
            Some("# Plan"),
            &[],
            Some("### Repository Domain Map: roger\n- **Orchestrator** [core]"),
        );
        assert!(ctx.contains(domain_context::SIDE_CHAT_DOMAIN_GUIDANCE));
        assert!(ctx.contains("### Repository Domain Map: roger"));
    }
}
