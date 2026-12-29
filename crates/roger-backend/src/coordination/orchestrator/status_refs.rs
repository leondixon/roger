//! What a thread or Linear issue linked as `[Name](status:<ref>)` is doing right now.

use super::store;
use super::types::{compact_single_line, OrchTask, OrchTaskStatus};
use crate::db::Database;
use crate::coordination::state::AppState;
use crate::integrations::external::LinearIssue;
use axum::http::StatusCode;
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

pub const MAX_REFS: usize = 50;
const MAX_QUERY_MATCHES: usize = 10;
const MAX_DETAIL_CHARS: usize = 180;
const LINK_TARGET: &str = "](status:";
const ARTIFACT_TARGET: &str = "](artifact:";
const MAX_ARTIFACT_REF_CHARS: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusTone {
    Live,
    Warn,
    Done,
    Fail,
    Muted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RefKind {
    Thread,
    Linear,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Found {
    Live,
    Discarded,
    Unknown,
    Unavailable,
}

#[derive(Debug, Clone, Serialize)]
pub struct StatusItem {
    #[serde(rename = "ref")]
    pub reference: String,
    pub kind: RefKind,
    pub found: Found,
    pub title: Option<String>,
    pub label: String,
    pub tone: StatusTone,
    pub detail: Option<String>,
    pub updated_at: Option<String>,
    pub link: Option<String>,
    pub issue: Option<LinearIssue>,
}

impl StatusItem {
    fn new(reference: &str, kind: RefKind, found: Found, label: &str, tone: StatusTone) -> Self {
        Self {
            reference: reference.to_string(),
            kind,
            found,
            title: None,
            label: label.to_string(),
            tone,
            detail: None,
            updated_at: None,
            link: None,
            issue: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Ref {
    Thread(String),
    InternalTicket(String),
    Linear(String),
}

fn parse_ref(raw: &str) -> Result<Ref, String> {
    if let Some(id) = raw.strip_prefix("otask_") {
        if !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Ok(Ref::Thread(raw.to_string()));
        }
    }
    if let Some((team, number)) = raw.split_once('-') {
        let is_positive_num = !number.is_empty()
            && number.bytes().all(|b| b.is_ascii_digit())
            && number.parse::<i64>().is_ok_and(|n| n > 0);
        if team == crate::ticket_prefix::RESERVED_FALLBACK_PREFIX && is_positive_num {
            return Ok(Ref::InternalTicket(raw.to_string()));
        }
        let is_team = (2..=10).contains(&team.len())
            && team.starts_with(|c: char| c.is_ascii_uppercase())
            && team
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
        if is_team && number.bytes().all(|b| b.is_ascii_digit()) && number.parse::<u32>().is_ok() {
            return Ok(Ref::Linear(raw.to_string()));
        }
    }
    Err(format!(
        "Invalid ref '{raw}': expected a thread id (otask_…), a ticket id such as R-1, or a Linear issue key such as ABC-123"
    ))
}

/// The UI applies the same rule in TypeScript; `tests/fixtures/threadStatus.json` tests both.
pub fn thread_status(task: &OrchTask) -> (&'static str, StatusTone) {
    use OrchTaskStatus as Status;
    if task.is_blocked() {
        return ("Blocked", StatusTone::Muted);
    }
    if task.is_waiting_on_subthreads() {
        return ("Waiting for sub-threads", StatusTone::Live);
    }
    match task.settled_as() {
        Some("merged") => {
            let unpushed = task.acknowledged_at.is_none()
                && task
                    .merge_push_error
                    .as_deref()
                    .is_some_and(|e| !e.is_empty());
            return if unpushed {
                ("Merged, not pushed", StatusTone::Warn)
            } else {
                ("Merged", StatusTone::Done)
            };
        }
        Some("closed") => return ("Closed", StatusTone::Muted),
        _ => {}
    }

    let label = if task.conflict_resolution.is_some() && task.status == Status::Running {
        "Resolving conflicts"
    } else if task.merge_queued && !matches!(task.status, Status::Testing | Status::Shipping) {
        "Merge queued"
    } else {
        match task.status {
            Status::Running => match task.work_stage.as_str() {
                "research" => "Research",
                "planning" => "Planning",
                _ => "Building",
            },
            Status::Testing => "Testing",
            Status::ReadyToShip => "Ready to ship",
            Status::Shipping => "Shipping",
            Status::Paused => "Paused",
            Status::Queued => "Queued",
            Status::NeedsDecision => "Needs decision",
            Status::NeedsApproval => "Needs approval",
            Status::Completed => "Completed",
            Status::Failed => "Failed",
            Status::Cancelled => "Cancelled",
        }
    };
    let tone = match task.status {
        Status::NeedsDecision | Status::NeedsApproval | Status::Paused | Status::ReadyToShip => {
            StatusTone::Warn
        }
        Status::Running | Status::Testing | Status::Shipping => StatusTone::Live,
        _ if task.merge_queued => StatusTone::Live,
        Status::Completed => StatusTone::Done,
        Status::Failed => StatusTone::Fail,
        Status::Queued | Status::Cancelled => StatusTone::Muted,
    };
    (label, tone)
}

fn thread_detail(task: &OrchTask) -> Option<String> {
    let raw = if task.is_blocked() {
        let titles: Vec<String> = task
            .waiting_for()
            .map(|b| format!("“{}”", b.title))
            .collect();
        match titles.split_last() {
            Some((last, rest)) if !rest.is_empty() => {
                format!("Waiting for {} and {last}", rest.join(", "))
            }
            _ => format!("Waiting for {}", titles.concat()),
        }
    } else {
        match task.status {
            OrchTaskStatus::Failed => task.error.clone()?,
            OrchTaskStatus::Running | OrchTaskStatus::Testing | OrchTaskStatus::Shipping => {
                task.current_activity.clone()?
            }
            _ => task.latest_summary.clone(),
        }
    };
    Some(compact_single_line(&raw, MAX_DETAIL_CHARS)).filter(|d| !d.is_empty())
}

fn status_link(label: &str, reference: &str) -> String {
    let label = label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]");
    format!("[{label}](status:{reference})")
}

fn live_thread_item(task: OrchTask) -> StatusItem {
    let (label, tone) = thread_status(&task);
    StatusItem {
        detail: thread_detail(&task),
        link: Some(status_link(&task.title, &task.id)),
        title: Some(task.title),
        updated_at: Some(task.updated_at),
        ..StatusItem::new(&task.id, RefKind::Thread, Found::Live, label, tone)
    }
}

fn thread_item(db: &Database, id: &str) -> Result<StatusItem, String> {
    let read_error = |e| format!("Cannot read the status of thread {id}: {e}");
    if let Some(task) = store::get_task(db, id).map_err(read_error)? {
        return Ok(live_thread_item(task));
    }
    let Some(history) = store::get_thread_history(db, id).map_err(read_error)? else {
        return Ok(StatusItem::new(
            id,
            RefKind::Thread,
            Found::Unknown,
            "Unknown thread",
            StatusTone::Muted,
        ));
    };
    let (label, tone) = if history.merged {
        ("Merged", StatusTone::Done)
    } else {
        ("Deleted", StatusTone::Muted)
    };
    Ok(StatusItem {
        link: history.title.as_deref().map(|title| status_link(title, id)),
        title: history.title,
        updated_at: Some(history.last_event_at),
        ..StatusItem::new(id, RefKind::Thread, Found::Discarded, label, tone)
    })
}

fn linear_item(key: &str, issue: Option<&LinearIssue>) -> StatusItem {
    let Some(issue) = issue else {
        return StatusItem::new(
            key,
            RefKind::Linear,
            Found::Unknown,
            "Unknown issue",
            StatusTone::Muted,
        );
    };
    let tone = match issue.status_type.as_deref() {
        Some("started") => StatusTone::Live,
        Some("completed") => StatusTone::Done,
        _ => StatusTone::Muted,
    };
    StatusItem {
        title: Some(issue.title.clone()),
        updated_at: Some(issue.updated_at.clone()),
        link: Some(status_link(key, key)),
        issue: Some(issue.clone()),
        ..StatusItem::new(key, RefKind::Linear, Found::Live, &issue.status, tone)
    }
}

/// A Linear failure is reported on its own items, so that thread items still resolve.
async fn linear_items(
    state: &AppState,
    keys: &[String],
) -> Result<HashMap<String, StatusItem>, String> {
    if keys.is_empty() {
        return Ok(HashMap::new());
    }
    let settings = state
        .db
        .get_settings()
        .map_err(|e| format!("Cannot read the Linear settings: {e}"))?;
    let fetched = state
        .external
        .get_linear_issues_by_identifier(keys, &settings)
        .await;
    Ok(keys
        .iter()
        .map(|key| {
            let item = match &fetched {
                Ok(issues) => linear_item(key, issues.iter().find(|i| &i.identifier == key)),
                Err(e) => StatusItem {
                    detail: Some(e.message.clone()),
                    link: Some(status_link(key, key)),
                    ..StatusItem::new(
                        key,
                        RefKind::Linear,
                        Found::Unavailable,
                        "Status unavailable",
                        StatusTone::Muted,
                    )
                },
            };
            (key.clone(), item)
        })
        .collect())
}

/// Items come back in the order asked for, without duplicates.
pub async fn lookup(
    state: &AppState,
    raw: &[String],
) -> Result<Vec<StatusItem>, (StatusCode, String)> {
    let bad_request = |message: String| (StatusCode::BAD_REQUEST, message);
    let internal = |message: String| (StatusCode::INTERNAL_SERVER_ERROR, message);

    let mut seen = HashSet::new();
    let mut refs = Vec::new();
    for value in raw.iter().map(|r| r.trim()).filter(|r| !r.is_empty()) {
        let parsed = parse_ref(value).map_err(bad_request)?;
        if seen.insert(parsed.clone()) {
            refs.push(parsed);
        }
    }
    if refs.is_empty() {
        return Err(bad_request("Give at least one ref".to_string()));
    }
    if refs.len() > MAX_REFS {
        return Err(bad_request(format!(
            "Too many refs: {} given, at most {MAX_REFS} per lookup",
            refs.len()
        )));
    }

    let mut internal_matches: HashMap<String, OrchTask> = HashMap::new();
    let mut keys: Vec<String> = Vec::new();
    for r in &refs {
        if let Ref::Linear(key) = r {
            if let Some(task) =
                store::find_task_by_internal_ticket_id(&state.db, key).map_err(internal)?
            {
                internal_matches.insert(key.clone(), task);
            } else {
                keys.push(key.clone());
            }
        }
    }
    let mut linear = linear_items(state, &keys).await.map_err(internal)?;
    refs.into_iter()
        .filter_map(|r| match r {
            Ref::Thread(id) => Some(thread_item(&state.db, &id).map_err(internal)),
            Ref::InternalTicket(key) => {
                Some(match store::find_task_by_internal_ticket_id(&state.db, &key) {
                    Ok(Some(task)) => Ok(live_thread_item(task)),
                    Ok(None) => Ok(StatusItem::new(
                        &key,
                        RefKind::Thread,
                        Found::Unknown,
                        "Unknown thread",
                        StatusTone::Muted,
                    )),
                    Err(e) => Err(internal(format!(
                        "Cannot read the status of thread {key}: {e}"
                    ))),
                })
            }
            Ref::Linear(key) => {
                if let Some(task) = internal_matches.remove(&key) {
                    Some(Ok(live_thread_item(task)))
                } else {
                    linear.remove(&key).map(Ok)
                }
            }
        })
        .collect()
}

/// Threads whose title contains `query`, most recently updated first.
pub fn search_threads(db: &Database, query: &str) -> Result<Vec<StatusItem>, String> {
    let needle = query.to_lowercase();
    let prefixes = store::project_prefix_map(db);
    Ok(store::list_tasks(db, None, None, None)
        .map_err(|e| format!("Cannot search threads: {e}"))?
        .into_iter()
        .filter(|t| {
            t.title.to_lowercase().contains(&needle)
                || t.work_key
                    .as_deref()
                    .is_some_and(|k| k.to_lowercase().contains(&needle))
                || store::format_internal_ticket_id(t, &prefixes)
                    .is_some_and(|id| id.to_lowercase().contains(&needle))
        })
        .take(MAX_QUERY_MATCHES)
        .map(live_thread_item)
        .collect())
}

/// Status links in `texts` that will not show a status, worded for the agent that wrote them.
/// Linear is not asked: a publish must not depend on it.
pub fn link_warnings(db: &Database, texts: &[&str]) -> Result<Vec<String>, String> {
    let mut seen = HashSet::new();
    let mut warnings = Vec::new();
    for reference in texts.iter().flat_map(|text| linked_refs(text, LINK_TARGET)) {
        if !seen.insert(reference.clone()) {
            continue;
        }
        match parse_ref(&reference) {
            Err(e) => warnings.push(format!("{e}. Its link will not show a status.")),
            Ok(Ref::Linear(_)) => {}
            Ok(Ref::InternalTicket(key)) => {
                if store::find_task_by_internal_ticket_id(db, &key)?.is_none() {
                    warnings.push(format!(
                        "No thread has the id {key}. Its link will not show a status; find the right id with `status_get`."
                    ));
                }
            }
            Ok(Ref::Thread(id)) => {
                if thread_item(db, &id)?.found == Found::Unknown {
                    warnings.push(format!(
                        "No thread has the id {id}. Its link will not show a status; find the right id with `status_get`."
                    ));
                }
            }
        }
    }
    Ok(warnings)
}

pub fn parse_artifact_ref(raw: &Value) -> Result<String, String> {
    raw.as_str()
        .filter(|r| {
            (1..=MAX_ARTIFACT_REF_CHARS).contains(&r.len())
                && !r.starts_with('-')
                && r.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        })
        .map(str::to_string)
        .ok_or_else(|| {
            format!(
                "Invalid artifact ref {raw}: use 1 to {MAX_ARTIFACT_REF_CHARS} lowercase letters, digits or hyphens, starting with a letter or digit, such as \"events-board\""
            )
        })
}

pub fn check_artifact_links(
    db: &Database,
    task_id: &str,
    call_refs: &[&str],
    texts: &[&str],
) -> Result<(), String> {
    let mut seen = HashSet::new();
    let targets: Vec<String> = texts
        .iter()
        .flat_map(|text| linked_refs(text, ARTIFACT_TARGET))
        .filter(|target| seen.insert(target.clone()))
        .collect();
    if targets.is_empty() {
        return Ok(());
    }
    let read_error = |e| format!("Cannot check the artifact links: {e}");
    let on_thread = store::list_artifacts(db, Some(task_id)).map_err(read_error)?;
    let mut valid = call_refs.to_vec();
    valid.extend(on_thread.iter().filter_map(|a| a.metadata["ref"].as_str()));
    valid.sort_unstable();
    valid.dedup();

    let mut bad = Vec::new();
    for target in &targets {
        let known = valid.contains(&target.as_str())
            || (target.starts_with("oart_")
                && store::get_artifact(db, target)
                    .map_err(read_error)?
                    .is_some());
        if !known {
            bad.push(format!("artifact:{target}"));
        }
    }
    if bad.is_empty() {
        return Ok(());
    }
    let hint = if valid.is_empty() {
        "This thread has no artifact refs yet: set `ref` on an artifact (in this call or with `task_publish_artifact`) and link `artifact:<ref>`".to_string()
    } else {
        format!("Valid refs: {}", valid.join(", "))
    };
    Err(format!(
        "Nothing was saved. No artifact matches the link target(s): {}. {hint}. An existing artifact id (`artifact:oart_…`) also works.",
        bad.join(", ")
    ))
}

fn linked_refs(markdown: &str, target: &str) -> Vec<String> {
    prose_paragraphs(markdown)
        .iter()
        .flat_map(|paragraph| {
            without_inline_code(paragraph)
                .split(target)
                .skip(1)
                .map(|rest| {
                    rest.split([')', '\n'])
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .to_string()
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The text outside fenced blocks, split at blank lines so that a stray backtick cannot hide the
/// paragraphs after it.
fn prose_paragraphs(markdown: &str) -> Vec<String> {
    let mut paragraphs = vec![String::new()];
    let mut fence: Option<(char, usize)> = None;
    for line in markdown.lines() {
        let trimmed = line.trim_start();
        let marker = trimmed.chars().next().filter(|c| matches!(c, '`' | '~'));
        let run = marker.map_or(0, |m| trimmed.chars().take_while(|c| *c == m).count());
        if let Some((open, len)) = fence {
            if marker == Some(open) && run >= len && trimmed[run..].trim().is_empty() {
                fence = None;
            }
        } else if run >= 3 && !(marker == Some('`') && trimmed[run..].contains('`')) {
            fence = marker.map(|m| (m, run));
            paragraphs.push(String::new());
        } else if trimmed.is_empty() {
            paragraphs.push(String::new());
        } else if let Some(paragraph) = paragraphs.last_mut() {
            paragraph.push_str(line);
            paragraph.push('\n');
        }
    }
    paragraphs
}

fn without_inline_code(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('`') {
        let (before, code) = rest.split_at(start);
        let run = code.len() - code.trim_start_matches('`').len();
        let (ticks, after) = code.split_at(run);
        out.push_str(before);
        match closing_backticks(after, run) {
            Some(end) => {
                out.push(' ');
                rest = &after[end..];
            }
            None => {
                out.push_str(ticks);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Byte offset just past the next run of exactly `len` backticks.
fn closing_backticks(text: &str, len: usize) -> Option<usize> {
    let mut from = 0;
    while let Some(found) = text[from..].find('`') {
        let start = from + found;
        let run = text[start..].len() - text[start..].trim_start_matches('`').len();
        if run == len {
            return Some(start + run);
        }
        from = start + run;
    }
    None
}
