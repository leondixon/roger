use super::activity_summary::{self, SummaryRefreshPriority};
use super::build_teams;
use super::bus::{FinishTaskOutcome, SUPERSEDE_RELEASE_TIMEOUT};
use super::domain_context::{self, DomainContextDetail};
use super::fallback::{self, Retarget};
use super::store::{self, UpdateOrchTaskParams};
use super::subthreads;
use super::types::{
    compact_single_line, ConflictResolution, LoopPhase, LoopStopReason, OrchEvent, OrchLoopState,
    OrchTask, OrchTaskMessage, OrchTaskStatus,
};
use crate::db::Database;
use crate::app::AppState;
use crate::models::{AppSettings, Attachment, ChatMessage, Project, ToolCallRecord};
use crate::runtime::acp_manager::{AcpStreamEvent, AcpTurnRequest};
use crate::workspace::git_diff;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const PROGRESS_THROTTLE: Duration = Duration::from_millis(250);
const SUMMARY_MILESTONE_HINT_INTERVAL: Duration = Duration::from_secs(1);
const DELTA_PREVIEW_CHARS: usize = 240;
pub(crate) const OUTCOME_FALLBACK_MAX_CHARS: usize = 6_000;
const HUGE_FENCED_BLOCK_CHARS: usize = 400;
const HUGE_FENCED_BLOCK_LINES: usize = 10;

#[derive(Debug, Clone, Serialize)]
pub struct PromoteWorktreeResult {
    pub task: OrchTask,
    pub promoted: bool,
}

pub async fn promote_task_worktree(
    state: &AppState,
    task_id: &str,
    branch: Option<&str>,
    worktree_hint: Option<&str>,
) -> Result<PromoteWorktreeResult, String> {
    let is_cancelled = store::get_task(&state.db, task_id)?.is_some_and(|task| {
        task.status == OrchTaskStatus::Cancelled
            && !task
                .worktree_path
                .as_deref()
                .is_some_and(|path| Path::new(path.trim()).is_dir())
    });
    if is_cancelled {
        return Err("Cannot promote a cancelled task to a worktree".to_string());
    }
    give_task_worktree(state, task_id, branch, worktree_hint).await
}

async fn give_task_worktree(
    state: &AppState,
    task_id: &str,
    branch: Option<&str>,
    worktree_hint: Option<&str>,
) -> Result<PromoteWorktreeResult, String> {
    let task = store::get_task(&state.db, task_id)?
        .ok_or_else(|| format!("Task '{task_id}' not found"))?;

    if task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .is_some_and(|p| !p.is_empty() && Path::new(p).is_dir())
    {
        return Ok(PromoteWorktreeResult {
            task,
            promoted: false,
        });
    }

    if state.orchestrator.is_task_active(task_id).await {
        return Err(format!(
            "Task '{task_id}' is currently running — wait for it to finish or stop it before promoting to a worktree"
        ));
    }

    let (repo_dir, repo_name, project_default_branch) = if let Some(pid) = task
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let proj = state
            .db
            .get_project(pid)?
            .ok_or_else(|| format!("Project '{pid}' not found"))?;
        let trimmed = proj.path.trim();
        if trimmed.is_empty() {
            return Err(
                "Cannot create a worktree: selected project has no valid folder path".to_string(),
            );
        }
        let dir = PathBuf::from(trimmed);
        if !dir.is_dir() {
            return Err(format!(
                "Cannot create a worktree: project folder not found ({})",
                dir.display()
            ));
        }
        (dir, proj.name, proj.default_branch)
    } else {
        return Err(
            "Cannot create a worktree: task has no associated project or repository folder"
                .to_string(),
        );
    };

    let explicit_branch = branch
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let task_base = task
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let proj_default = project_default_branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let current_branch = git_diff::current_git_branch(&repo_dir).await;
    let fallback_task_branch = task
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !git_diff::is_thread_branch(s))
        .map(str::to_string);

    let resolved_base = explicit_branch
        .or(task_base)
        .or(proj_default)
        .or(current_branch)
        .or(fallback_task_branch);

    let hint = worktree_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(task.title.as_str());

    let wt = git_diff::create_git_worktree(
        &repo_dir,
        &state.db.worktrees_dir,
        &repo_name,
        resolved_base.as_deref(),
        Some(hint),
    )
    .await?;

    let wt_path_str = wt.path.to_string_lossy().to_string();
    let updated = match store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            branch: Some(Some(wt.branch.clone())),
            base_branch: Some(resolved_base),
            worktree_path: Some(Some(wt_path_str)),
            ..Default::default()
        },
    ) {
        Ok(Some(t)) => t,
        Ok(None) => {
            let _ = git_diff::remove_git_worktree(
                &repo_dir,
                &state.db.worktrees_dir,
                &wt.path,
                Some(&wt.branch),
            )
            .await;
            return Err(format!("Task '{task_id}' not found"));
        }
        Err(e) => {
            let _ = git_diff::remove_git_worktree(
                &repo_dir,
                &state.db.worktrees_dir,
                &wt.path,
                Some(&wt.branch),
            )
            .await;
            return Err(e);
        }
    };

    // Evict any cached ACP session bound to the previous non-worktree cwd so the next turn
    // starts cleanly inside the promoted worktree with the full conversation history.
    let _ = state.acp_manager.evict_chat_sessions(&updated.id).await;

    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });

    Ok(PromoteWorktreeResult {
        task: updated,
        promoted: true,
    })
}

pub(super) const PROJECT_FOLDER_MISSING: &str = "Project folder not found";
pub(super) const OUTSIDE_WORKTREE_REFUSAL: &str = "Refusing to run thread outside a worktree";

/// A saved folder that has gone missing must not look like "not a git repo", or the thread runs
/// in the default working folder, which may be another project.
pub(crate) fn require_project_folder(proj: &Project) -> Result<(), String> {
    let path = proj.path.trim();
    if path.is_empty() || Path::new(path).is_dir() {
        return Ok(());
    }
    Err(format!(
        "{PROJECT_FOLDER_MISSING}: {path}. Update the folder for \"{}\", then try again.",
        proj.name
    ))
}

/// Every thread on a git repo runs in its own worktree, so agent edits never land in the
/// primary checkout. Only a per-repo `default_use_worktree = false` opts out.
pub async fn ensure_task_worktree(state: &AppState, task: &OrchTask) -> Result<Option<OrchTask>, String> {
    // why: a Turbo lead merges on this machine; the machine picked for it is where its slices run.
    if task.node_id.as_deref().is_some_and(|n| !n.trim().is_empty())
        || task
            .requested_node_id
            .as_deref()
            .map(str::trim)
            .is_some_and(|n| {
                !task.is_turbo_lead()
                    && !n.is_empty()
                    && !n.eq_ignore_ascii_case("local")
                    && !n.eq_ignore_ascii_case("auto")
            })
    {
        return Ok(None);
    }
    if task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .is_some_and(|p| !p.is_empty() && Path::new(p).is_dir())
    {
        return Ok(None);
    }
    let repo_dir = match task.project_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(pid) => {
            let Some(proj) = state.db.get_project(pid)? else {
                return Ok(None);
            };
            require_project_folder(&proj)?;
            // A merged thread lost its worktree to the merge, so it gets one back even if the
            // repo has since opted out.
            if !proj.default_use_worktree && task.merged_at.is_none() {
                return Ok(None);
            }
            PathBuf::from(proj.path.trim())
        }
        None => return Ok(None),
    };
    if repo_dir.as_os_str().is_empty() || !git_diff::is_git_repo(&repo_dir).await {
        return Ok(None);
    }
    let promo = give_task_worktree(state, &task.id, None, None)
        .await
        .map_err(|e| format!("{OUTSIDE_WORKTREE_REFUSAL}: {e}"))?;
    Ok(Some(promo.task))
}

pub fn resolve_task_workspace(state: &AppState, task: &OrchTask, settings: &AppSettings) -> PathBuf {
    if let Some(wt) = task
        .worktree_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let p = Path::new(wt);
        if p.is_dir() {
            return p.to_path_buf();
        }
    }
    let Some(pid) = task
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        let dir = state.data_dir.join("research-scratch").join(&task.id);
        if std::fs::create_dir_all(&dir).is_ok() {
            return dir;
        }
        let fallback = std::env::temp_dir()
            .join("roger-research-scratch")
            .join(&task.id);
        let _ = std::fs::create_dir_all(&fallback);
        return fallback;
    };
    if let Ok(Some(proj)) = state.db.get_project(pid) {
        let p = proj.path.trim();
        if !p.is_empty() && Path::new(p).is_dir() {
            return PathBuf::from(p);
        }
    }
    let cfg_dir = settings.antigravity_working_dir.trim();
    if !cfg_dir.is_empty() && Path::new(cfg_dir).is_dir() {
        return PathBuf::from(cfg_dir);
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn task_messages_to_chat_history(task: &OrchTask, messages: Vec<OrchTaskMessage>) -> Vec<ChatMessage> {
    messages
        .into_iter()
        .map(|m| ChatMessage {
            id: m.id,
            chat_id: m.task_id,
            role: m.role.clone(),
            content: m.content,
            model: if m.role == "assistant" {
                Some(task.model.clone())
            } else {
                None
            },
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

/// Whether the call has finished editing, deleting or moving files. Later updates of a call may
/// omit its kind, so this reads the merged record.
fn changed_files(tool_calls: &[ToolCallRecord], id: &str) -> bool {
    tool_calls.iter().any(|tc| {
        tc.id == id
            && matches!(tc.status.trim().to_ascii_lowercase().as_str(), "completed" | "done")
            && matches!(
                tc.kind.trim().to_ascii_lowercase().as_str(),
                "edit" | "write" | "delete" | "move"
            )
    })
}

fn record_files_changed(state: &AppState, task_id: &str) {
    let changed = store::mark_files_changed(&state.db, task_id).and_then(|first| {
        if !first {
            return Ok(None);
        }
        store::get_task(&state.db, task_id)
    });
    match changed {
        Ok(Some(task)) => state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task }),
        Ok(None) => {}
        Err(e) => eprintln!("[orchestrator] failed to record file changes of {task_id}: {e}"),
    }
}

fn tail_preview(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= max_chars {
        trimmed.to_string()
    } else {
        let start = chars.len() - max_chars;
        let mut out = String::from("…");
        out.extend(&chars[start..]);
        out
    }
}

fn is_list_item_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.starts_with("- ")
        || trimmed.starts_with("* ")
        || trimmed.starts_with("• ")
        || trimmed.starts_with("– ")
        || trimmed.starts_with("— ")
    {
        return true;
    }
    let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 {
        let rest = &trimmed[digits..];
        if rest.starts_with(". ") || rest.starts_with(") ") {
            return true;
        }
    }
    false
}

fn is_heading_line(line: &str) -> bool {
    let trimmed = line.trim_start();
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ')
}

fn parse_fence_open(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start();
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    if count >= 3 {
        Some((first, count))
    } else {
        None
    }
}

fn is_fence_close(line: &str, fence_char: char, min_len: usize) -> bool {
    let trimmed = line.trim();
    let count = trimmed.chars().take_while(|&c| c == fence_char).count();
    count >= min_len && trimmed.chars().skip(count).all(|c| c.is_whitespace())
}

#[derive(Debug)]
enum OutcomeSegment {
    TextLine(String),
    Blank,
    FencedBlock {
        raw_lines: Vec<String>,
        inner_lines: Vec<String>,
        char_len: usize,
        closed: bool,
    },
}

fn parse_outcome_segments(raw: &str) -> Vec<OutcomeSegment> {
    let mut segments = Vec::new();
    let lines: Vec<&str> = raw.lines().collect();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        if let Some((fence_char, fence_len)) = parse_fence_open(line) {
            let mut raw_lines = vec![line.trim_end().to_string()];
            let mut inner_lines = Vec::new();
            let mut char_len = line.chars().count();
            let mut closed = false;
            i += 1;
            while i < lines.len() {
                let inner = lines[i];
                raw_lines.push(inner.trim_end().to_string());
                char_len += 1 + inner.chars().count();
                if is_fence_close(inner, fence_char, fence_len) {
                    closed = true;
                    i += 1;
                    break;
                }
                let norm = inner.split_whitespace().collect::<Vec<_>>().join(" ");
                if !norm.is_empty() {
                    inner_lines.push(norm);
                }
                i += 1;
            }
            segments.push(OutcomeSegment::FencedBlock {
                raw_lines,
                inner_lines,
                char_len,
                closed,
            });
            continue;
        }

        let norm = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if norm.is_empty() {
            segments.push(OutcomeSegment::Blank);
        } else {
            segments.push(OutcomeSegment::TextLine(norm));
        }
        i += 1;
    }

    segments
}

fn render_outcome_segments(segments: &[OutcomeSegment], strip_all_fences: bool) -> String {
    let mut out_lines: Vec<String> = Vec::new();
    let mut pending_blank = false;

    for seg in segments {
        match seg {
            OutcomeSegment::Blank => {
                if !out_lines.is_empty() {
                    pending_blank = true;
                }
            }
            OutcomeSegment::TextLine(line) => {
                if pending_blank {
                    let prev_is_list = out_lines.last().is_some_and(|l| is_list_item_line(l));
                    let curr_is_list = is_list_item_line(line);
                    if !(prev_is_list && curr_is_list) {
                        out_lines.push(String::new());
                    }
                    pending_blank = false;
                }
                out_lines.push(line.clone());
            }
            OutcomeSegment::FencedBlock {
                raw_lines,
                char_len,
                closed,
                ..
            } => {
                let is_huge = !closed
                    || *char_len > HUGE_FENCED_BLOCK_CHARS
                    || raw_lines.len().saturating_sub(2) > HUGE_FENCED_BLOCK_LINES;
                if strip_all_fences || is_huge {
                    if !out_lines.is_empty() {
                        pending_blank = true;
                    }
                } else {
                    if pending_blank {
                        out_lines.push(String::new());
                        pending_blank = false;
                    }
                    out_lines.extend(raw_lines.iter().cloned());
                }
            }
        }
    }

    while out_lines.last().is_some_and(|l| l.is_empty()) {
        out_lines.pop();
    }
    out_lines.join("\n")
}

fn has_balanced_inline_markdown(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut in_code = false;
    let mut in_bold_star = false;
    let mut in_bold_under = false;
    let mut open_brackets: usize = 0;
    let mut in_link_url = false;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'`' {
            in_code = !in_code;
            i += 1;
            continue;
        }
        if in_code {
            i += 1;
            continue;
        }
        if in_link_url {
            if b == b')' {
                in_link_url = false;
            }
            i += 1;
            continue;
        }
        if b == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            in_bold_star = !in_bold_star;
            i += 2;
            continue;
        }
        if b == b'_' && i + 1 < bytes.len() && bytes[i + 1] == b'_' {
            let prev_alnum = i > 0 && bytes[i - 1].is_ascii_alphanumeric();
            let next_alnum = i + 2 < bytes.len() && bytes[i + 2].is_ascii_alphanumeric();
            if !(prev_alnum && next_alnum) {
                in_bold_under = !in_bold_under;
            }
            i += 2;
            continue;
        }
        if b == b'[' {
            open_brackets += 1;
        } else if b == b']' && open_brackets > 0 {
            open_brackets -= 1;
            if i + 1 < bytes.len() && bytes[i + 1] == b'(' {
                in_link_url = true;
                i += 2;
                continue;
            }
        }
        i += 1;
    }

    !in_code && !in_bold_star && !in_bold_under && open_brackets == 0 && !in_link_url
}

fn is_abbreviation_before_dot(prefix: &str) -> bool {
    let lower = prefix.trim_end().to_ascii_lowercase();
    let last_token = lower
        .rsplit(|c: char| c.is_whitespace() || c == '(' || c == '[' || c == '"' || c == '\'')
        .next()
        .unwrap_or("");
    matches!(
        last_token,
        "e.g" | "i.e" | "etc" | "vs" | "dr" | "mr" | "ms" | "mrs" | "fig" | "no" | "st"
    )
}

/// Find the byte end index of the last complete sentence in `text` whose char length is `<= max_chars`
/// and whose inline markdown tokens are balanced.
fn find_last_complete_sentence_end(text: &str, max_chars: usize) -> Option<usize> {
    let char_indices: Vec<(usize, char)> = text.char_indices().collect();
    if char_indices.is_empty() || max_chars == 0 {
        return None;
    }
    let limit = char_indices.len().min(max_chars);
    let mut in_code = false;
    let mut in_link_url = false;
    let mut last_good: Option<usize> = None;

    for idx in 0..limit {
        let (byte_pos, ch) = char_indices[idx];
        if ch == '`' {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        if ch == ']' && idx + 1 < char_indices.len() && char_indices[idx + 1].1 == '(' {
            in_link_url = true;
            continue;
        }
        if in_link_url {
            if ch == ')' {
                in_link_url = false;
            }
            continue;
        }

        if ch != '.' && ch != '!' && ch != '?' {
            continue;
        }

        // Include closing quotes/parens/emphasis immediately after punctuation if they fit.
        let mut end_idx = idx + 1;
        while end_idx < limit {
            let next_ch = char_indices[end_idx].1;
            if matches!(next_ch, '"' | '\'' | '”' | '’' | ')' | ']' | '*' | '_') {
                end_idx += 1;
            } else {
                break;
            }
        }

        let followed_by_boundary = if end_idx < char_indices.len() {
            char_indices[end_idx].1.is_whitespace()
        } else {
            true
        };
        if !followed_by_boundary {
            continue;
        }
        if ch == '.' && is_abbreviation_before_dot(&text[..byte_pos]) {
            continue;
        }

        let end_byte = if end_idx < char_indices.len() {
            char_indices[end_idx].0
        } else {
            text.len()
        };
        let candidate = text[..end_byte].trim_end();
        if !candidate.is_empty() && has_balanced_inline_markdown(candidate) {
            last_good = Some(candidate.len());
        }
    }

    last_good
}

fn meaningful_content_after_prefix(text: &str) -> &str {
    let trimmed = text.trim();
    let stripped = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("• "))
        .or_else(|| trimmed.strip_prefix("– "))
        .or_else(|| trimmed.strip_prefix("— "))
        .unwrap_or(trimmed);
    stripped.trim()
}

fn strip_unclosed_paired_marker(text: &str, marker: &str) -> String {
    let marker_bytes = marker.as_bytes();
    let bytes = text.as_bytes();
    let mut positions: Vec<usize> = Vec::new();
    let mut in_code = false;
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'`' {
            in_code = !in_code;
            i += 1;
            continue;
        }
        if !in_code && bytes[i..].starts_with(marker_bytes) {
            let skip_word_underscore = marker == "__"
                && i > 0
                && bytes[i - 1].is_ascii_alphanumeric()
                && i + 2 < bytes.len()
                && bytes[i + 2].is_ascii_alphanumeric();
            if !skip_word_underscore {
                positions.push(i);
                i += marker_bytes.len();
                continue;
            }
        }
        i += 1;
    }

    if positions.len() % 2 == 0 {
        return text.to_string();
    }

    let open_pos = *positions.last().unwrap();
    let before = text[..open_pos].trim_end();
    // If the unmatched opener appears in the last 40% of the snippet and meaningful text precedes it,
    // drop the half-started emphasized fragment cleanly; otherwise strip only the unclosed marker.
    if open_pos * 100 >= text.len() * 60 && !meaningful_content_after_prefix(before).is_empty() {
        before.to_string()
    } else {
        let mut out = String::with_capacity(text.len());
        out.push_str(&text[..open_pos]);
        out.push_str(&text[open_pos + marker.len()..]);
        out
    }
}

fn sanitize_truncated_markdown(raw: &str) -> String {
    let mut s = raw.trim_end().to_string();

    // 1. Repair unclosed markdown links at the tail: `[label](partial` -> `label` or drop `[partial`.
    {
        let bytes = s.as_bytes();
        let mut in_code = false;
        let mut last_open_bracket: Option<usize> = None;
        let mut close_bracket_for_last: Option<usize> = None;
        let mut open_paren_after_close: Option<usize> = None;
        let mut closed_link = false;

        for (i, &b) in bytes.iter().enumerate() {
            if b == b'`' {
                in_code = !in_code;
                continue;
            }
            if in_code {
                continue;
            }
            if b == b'[' {
                last_open_bracket = Some(i);
                close_bracket_for_last = None;
                open_paren_after_close = None;
                closed_link = false;
            } else if b == b']' && last_open_bracket.is_some() && close_bracket_for_last.is_none() {
                close_bracket_for_last = Some(i);
            } else if b == b'('
                && close_bracket_for_last.is_some_and(|c| c + 1 == i)
                && open_paren_after_close.is_none()
            {
                open_paren_after_close = Some(i);
            } else if b == b')' && open_paren_after_close.is_some() {
                closed_link = true;
            }
        }

        if let Some(open_b) = last_open_bracket {
            if let Some(close_b) = close_bracket_for_last {
                if open_paren_after_close.is_some() && !closed_link {
                    let label = s[open_b + 1..close_b].trim().to_string();
                    s.truncate(open_b);
                    s.push_str(&label);
                }
            } else {
                // Unclosed `[partial` without `]`.
                let before = s[..open_b].trim_end();
                if open_b * 100 >= s.len() * 50 && !meaningful_content_after_prefix(before).is_empty()
                {
                    s = before.to_string();
                } else {
                    s.remove(open_b);
                }
            }
        }
    }

    // 2. Repair unclosed inline code backtick.
    let backticks: Vec<usize> = s.match_indices('`').map(|(idx, _)| idx).collect();
    if backticks.len() % 2 == 1 {
        let open_pos = *backticks.last().unwrap();
        let before = s[..open_pos].trim_end();
        if open_pos * 100 >= s.len() * 25 && !meaningful_content_after_prefix(before).is_empty() {
            s = before.to_string();
        } else {
            s.remove(open_pos);
        }
    }

    // 3. Repair unclosed bold `**` and `__`.
    s = strip_unclosed_paired_marker(&s, "**");
    s = strip_unclosed_paired_marker(&s, "__");

    // 4. Repair unclosed single `*` italic emphasis (excluding bullet prefixes like `* ` at line start).
    {
        let bytes = s.as_bytes();
        let mut in_code = false;
        let mut star_positions = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'`' {
                in_code = !in_code;
                i += 1;
                continue;
            }
            if !in_code && bytes[i] == b'*' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                    i += 2;
                    continue;
                }
                let at_line_start = i == 0 || bytes[i - 1] == b'\n';
                let is_bullet = at_line_start && i + 1 < bytes.len() && bytes[i + 1] == b' ';
                if !is_bullet {
                    star_positions.push(i);
                }
            }
            i += 1;
        }
        if star_positions.len() % 2 == 1 {
            let pos = *star_positions.last().unwrap();
            let before = s[..pos].trim_end();
            if pos * 100 >= s.len() * 60 && !meaningful_content_after_prefix(before).is_empty() {
                s = before.to_string();
            } else {
                s.remove(pos);
            }
        }
    }

    // 5. Strip trailing dangling punctuation / list markers / empty lines / headings.
    // Note: do NOT strip balanced closing backticks (`) here; step 2 already repaired any unclosed backtick.
    loop {
        let trimmed = s
            .trim_end_matches(|c: char| {
                c.is_whitespace()
                    || matches!(c, ',' | ';' | ':' | '-' | '–' | '—' | '(' | '[' | '#')
            })
            .to_string();
        let mut lines: Vec<&str> = trimmed.lines().collect();
        while lines.last().is_some_and(|l| {
            let t = l.trim();
            t.is_empty()
                || is_heading_line(t)
                || matches!(t, "-" | "*" | "•" | "–" | "—")
                || (t.len() > 1
                    && t.ends_with('.')
                    && t[..t.len() - 1].chars().all(|c| c.is_ascii_digit()))
        }) {
            lines.pop();
        }
        let next = lines.join("\n");
        if next.len() == s.len() {
            break;
        }
        s = next;
    }

    s
}

fn truncate_at_word_boundary(text: &str, max_chars: usize) -> String {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    if chars.len() <= max_chars {
        return text.to_string();
    }
    if max_chars == 0 {
        return String::new();
    }
    let slice_end = chars[max_chars].0;
    let prefix = &text[..slice_end];

    // Cut cleanly at the last whitespace boundary if one exists past 25% of the slice
    // (or anywhere if the next char is mid-word).
    let next_is_boundary = text[slice_end..]
        .chars()
        .next()
        .is_none_or(|c| c.is_whitespace());
    let cut = if next_is_boundary {
        prefix.trim_end()
    } else if let Some(ws_idx) = prefix.rfind(|c: char| c.is_whitespace()) {
        let candidate = prefix[..ws_idx].trim_end();
        if !meaningful_content_after_prefix(candidate).is_empty() {
            candidate
        } else {
            prefix.trim_end()
        }
    } else {
        prefix.trim_end()
    };

    sanitize_truncated_markdown(cut)
}

fn drop_trailing_headings_and_blanks(lines: &mut Vec<&str>) {
    while lines
        .last()
        .is_some_and(|l| l.trim().is_empty() || is_heading_line(l))
    {
        lines.pop();
    }
}

pub(crate) fn compact_outcome_fallback(raw: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }

    let segments = parse_outcome_segments(raw);
    let mut joined = render_outcome_segments(&segments, false);

    // If small fenced blocks still pushed the reply past max_chars, strip all fenced blocks first.
    if joined.chars().count() > max_chars {
        let stripped = render_outcome_segments(&segments, true);
        if !stripped.trim().is_empty() {
            joined = stripped;
        }
    }

    // Fallback if the entire reply was fenced code (stripping left nothing): keep inner text lines.
    if joined.trim().is_empty() {
        let fallback_lines: Vec<String> = segments
            .into_iter()
            .flat_map(|seg| match seg {
                OutcomeSegment::FencedBlock { inner_lines, .. } => inner_lines,
                OutcomeSegment::TextLine(l) => vec![l],
                OutcomeSegment::Blank => Vec::new(),
            })
            .collect();
        joined = fallback_lines.join("\n");
    }

    if joined.chars().count() <= max_chars {
        return joined;
    }

    if max_chars == 1 {
        return "…".to_string();
    }

    let lines: Vec<&str> = joined.lines().collect();
    let line_budget = max_chars.saturating_sub(2); // reserve room for "\n…"

    let mut kept_lines: Vec<&str> = Vec::new();
    let mut kept_chars: usize = 0;
    let mut overflow_idx: Option<usize> = None;

    for (idx, &line) in lines.iter().enumerate() {
        let sep_len = if kept_lines.is_empty() { 0 } else { 1 };
        let add_len = sep_len + line.chars().count();
        if kept_chars + add_len <= line_budget {
            kept_lines.push(line);
            kept_chars += add_len;
        } else {
            overflow_idx = Some(idx);
            break;
        }
    }

    let mut clean_complete = kept_lines.clone();
    drop_trailing_headings_and_blanks(&mut clean_complete);
    let complete_prefix = clean_complete.join("\n");
    let complete_chars = complete_prefix.chars().count();

    if let Some(idx) = overflow_idx {
        let next_line = lines[idx];

        // If we already have substantial complete paragraphs/bullets (>= 50% of budget),
        // stop cleanly at the complete block boundary without cutting the next bullet/paragraph.
        if !complete_prefix.is_empty() && complete_chars * 2 >= max_chars {
            let safe = sanitize_truncated_markdown(&complete_prefix);
            if !safe.is_empty() {
                return format!("{safe}\n…");
            }
        }

        // Otherwise try to fit complete sentence(s) from the overflowing line (unless it's a heading).
        if !is_heading_line(next_line) && !next_line.trim().is_empty() {
            let sep_len = if complete_prefix.is_empty() { 0 } else { 1 };
            // Reserve 2 chars for " …" after a complete sentence.
            let sentence_budget = max_chars.saturating_sub(complete_chars + sep_len + 2);
            if sentence_budget > 0 {
                if let Some(sent_end) = find_last_complete_sentence_end(next_line, sentence_budget)
                {
                    let sentence_part = next_line[..sent_end].trim_end();
                    let sent_chars = sentence_part.chars().count();
                    if !sentence_part.is_empty()
                        && (!complete_prefix.is_empty() || sent_chars * 100 >= sentence_budget * 30)
                    {
                        if complete_prefix.is_empty() {
                            return format!("{sentence_part} …");
                        } else {
                            return format!("{complete_prefix}\n{sentence_part} …");
                        }
                    }
                }
            }
        }

        // If we have at least one complete line/bullet/paragraph and the next line didn't even fit
        // a single complete sentence, prefer stopping cleanly at the complete line/bullet boundary.
        if !complete_prefix.is_empty() {
            let safe = sanitize_truncated_markdown(&complete_prefix);
            if !safe.is_empty() {
                return format!("{safe}\n…");
            }
        }

        // Single huge overflowing line/bullet with no complete sentence fitting in budget:
        // cut cleanly at a word boundary and strip/close any incomplete markdown tokens.
        let word_budget = max_chars.saturating_sub(1); // reserve room for "…"
        let cut = truncate_at_word_boundary(next_line, word_budget);
        if !cut.is_empty() {
            return format!("{cut}…");
        }
    } else if !complete_prefix.is_empty() {
        let safe = sanitize_truncated_markdown(&complete_prefix);
        if !safe.is_empty() {
            return format!("{safe}\n…");
        }
    }

    // Final safety fallback (e.g. a single giant unbroken token > max_chars).
    let fallback_budget = max_chars.saturating_sub(1);
    let cut = truncate_at_word_boundary(&joined, fallback_budget);
    if cut.is_empty() {
        let mut out: String = joined.chars().take(fallback_budget).collect();
        out = sanitize_truncated_markdown(&out);
        out.push('…');
        out
    } else {
        format!("{cut}…")
    }
}

pub(crate) fn build_worker_context_block(task: &OrchTask) -> String {
    let mut lines = vec![
        "## Orchestrator Task Worker Context".to_string(),
        format!("You are executing isolated Orchestrator task **{}** (task_id: `{}`).", task.title, task.id),
    ];
    if !task.goal.trim().is_empty() {
        lines.push(format!("Goal: {}", task.goal.trim()));
    }
    lines.push(String::new());
    lines.push("You have the `roger-task-worker` MCP tools (`task_id` defaults to your task automatically):".to_string());
    lines.push("- `task_request_decision`: Pause and present either a **Document-First Plan Card** (`kind: \"plan\"`, attaching your `spec` artifact + any discrete open questions in `questions[]` — set `section_heading` on each question to match its markdown heading in the `spec` so it anchors inline under that section!) OR a standalone mid-flight **Decision Card** (`kind: \"decision\"` for blockers/trade-offs). Plan `spec` documents should use 4–5 clean top-level `##` sections (`Overview`, `Design`, `Implementation`, `Verification`, plus `Risks` only when needed), using `###` for subsections inside them. Never cram multiple open questions into one combined radio list. If the user tells this thread to take on a Linear issue itself, pass its key as `work_key` so the issue is assigned to this thread.".to_string());
    lines.push("- `task_publish_artifact`: Attach or revise an artifact (`spec`, `doc`, `design`, `mockup`, `mermaid`, `script`, `image`, `video`, `diff`, `review_guide`, `test_results`, `url`) on this task. Pass `artifact_id` to publish a new revision in-place.".to_string());
    lines.push(format!("- `task_complete`: {} Keep wording plain-English and crisp. For read-only Audit/Research completions, also include concrete `suggested_actions` (`{{ label, description, prompt, kind, work_key, project_id }}`): the user ticks one or more and each starts its own thread, so give every item a self-contained `prompt`, the `kind` that fits it (`run` for one simple operation such as pushing a branch, `plan` for real changes, `research` for read-only investigation), and optional `project_id` when targeting a specific repository. Use 2–3 for audit follow-ups. When asked to find work to pick up, ALWAYS finish this way instead of with a Decision Card: one item per candidate (up to 8), with `work_key` set to its Linear issue key. Do NOT call `task_complete` at the end of a read-only planning pass when waiting for Plan approval — use `task_request_decision(kind: \"plan\", ...)` instead.", domain_context::WORKER_COMPLETE_SUMMARY_DOMAIN_GUIDANCE));
    lines.push("- `task_get_source`: Read linked source research threads, their sub-threads, and full artifacts (`source_task_id`, optional `artifact_id`, `include_subthreads`) when this thread was handed off from research.".to_string());
    lines.push("- `task_block`: Put this thread on hold until other threads are settled, when it cannot continue without their work or the user asks it to wait for them. Pass their ids from **Open Threads** as `blocked_by`, then end your turn. The app hides the card and starts this thread again with their results once each one is merged, closed, cancelled or discarded. Never poll or wait for another thread yourself.".to_string());
    lines.push("- `status_get`: Read what any thread or Linear issue is doing right now, by id or part of a thread title. When text in a card mentions another thread or a Linear issue, write it as `[Name](status:<id>)` (a thread id from **Open Threads** or `status_get`, or `[ABC-123](status:ABC-123)` for an issue), which shows a live status; do not write its status in words beside it, because words go stale. Never use it in Slack or Linear posts, where it shows as a raw link.".to_string());
    lines.push("- Artifact links: when card text or a document mentions an artifact attached to this thread, give the artifact a `ref` and link the words the first time they appear, e.g. `[the events board](artifact:events-board)`, using natural words, not the artifact's title. Reuse the same `ref` when you publish a newer version. An artifact id (`artifact:oart_…`) also works, and is needed for another thread's artifact. In a Plan Card's `summary`, do NOT link the Plan `spec` artifact itself because the user is already reading it inline — only link companion artifacts such as diagrams, mockups, or prototypes. For something not attached, use a normal web link. Never use an artifact link in Slack or Linear posts, where it shows as a raw link.".to_string());
    lines.push("When presenting mockups or visual plans, publish self-contained HTML/CSS/SVG as a `design` (preferred for interactive multi-variant prototypes using `<template data-variant=\"Option A\">...</template>` blocks or a JSON variant bundle) or `mockup` artifact, or a `mermaid` diagram artifact.".to_string());
    lines.push("A mockup of Roger's own UI can be tried against a sandbox; when the user presses Try it live, `window.roger` exists with `api` and `ws` (the clients in `crates/roger-backend/sandbox-client/api.ts` and `ws.ts`); `await window.roger.ready` first; use built-in fake data when `window.roger` is undefined; inline all scripts, styles, images and fonts.".to_string());
    lines.push("Builds and tests share a few slots across all threads. `[roger] Waiting for a build slot` means yours is queued, not stuck: leave it running (in the background if it may take long) instead of cancelling or retrying it.".to_string());
    lines.push("When working on Roger itself, check its UI in the checkout with `cargo run -p roger-app -- --demo test shot out.png`, `--demo test tree` or `--demo test script steps.json` (each renders demo data without a window and exits); never launch `Roger.app` or run `roger-app` without `--demo`, because both use the user's real data, and open a window only when the user asks to watch.".to_string());
    lines.push("When a user approves a Decision Card while adding substantial new visual, UX, or design ideas in their guidance (for example, a new animation concept or visual variant), prototype and confirm the new visual idea in this same thread via `task_request_decision` (with an updated `mockup` or visual artifact) before jumping straight into unreviewed code changes — unless they explicitly say to skip prototyping and build immediately.".to_string());
    lines.push("For `mermaid` diagrams rendered in Cards: prefer `flowchart TD` (or `LR` only for <=5 linear stages), max 2 subgraph levels, concise labels (<=5 words; put longer explanations in a companion `spec`/`doc`), and <=16 nodes per diagram.".to_string());
    lines.push(domain_context::WORKER_PLAN_SPEC_DOMAIN_GUIDANCE.to_string());
    if task.is_turbo_lead() {
        lines.push(String::new());
        lines.push(super::turbo::contract().to_string());
    } else if task.parent_task_id.is_none() {
        lines.push(String::new());
        let guidance_model = if task.model_tier.as_deref() != Some("orchestrator_neon")
            && task.work_stage != "building"
        {
            crate::runtime::build_team::lead_model(&task.model)
        } else {
            task.model.clone()
        };
        lines.push(build_teams::parallel_guidance(&task.agent_id, &guidance_model));
    }
    let mut block = lines.join("\n");
    if let Some(auto_note) = super::autonomy::worker_context_section(task) {
        block.push_str("\n\n");
        block.push_str(auto_note);
    }
    if let Some(loop_note) = super::loop_runner::worker_context_section(task) {
        block.push_str("\n\n");
        block.push_str(&loop_note);
    }
    block
}

/// Tell agents which items other threads already hold, so work searches skip them.
pub(crate) fn build_assignments_block(db: &Database, own_task_id: Option<&str>) -> Option<String> {
    let assigned = store::list_active_assignments(db).unwrap_or_default();
    let mut lines = Vec::new();
    for task in &assigned {
        let key = task.work_key.as_deref().unwrap_or_default();
        // Nobody else can pick these up, and their titles carry captured error text.
        if key.starts_with(crate::coordination::auto_fix::WORK_KEY_PREFIX) {
            continue;
        }
        let item = if key.contains('/') { "Next step" } else { key };
        if own_task_id == Some(task.id.as_str()) {
            lines.insert(0, format!("- {item} is assigned to this thread."));
        } else {
            lines.push(format!("- {item}: \"{}\" (`{}`)", task.title, task.id));
        }
    }
    if lines.is_empty() {
        return None;
    }
    lines.truncate(40);
    Some(format!(
        "### Assigned Work\nEach item below is held by one thread. Do not suggest or start an item another thread holds.\n{}",
        lines.join("\n")
    ))
}

/// The other threads a worker can wait for, so it can tell which ones the user means.
fn build_open_threads_block(db: &Database, own_task_id: &str) -> Result<Option<String>, String> {
    let prefixes = store::project_prefix_map(db);
    let lines: Vec<String> = store::list_tasks(db, None, None, None)?
        .iter()
        .filter(|t| {
            t.id != own_task_id && t.settled_as().is_none() && t.parent_task_id.is_none()
        })
        .take(30)
        .map(|t| {
            let status = if t.is_blocked() { "blocked" } else { t.status.as_str() };
            let title = compact_single_line(&t.title, 120);
            match store::resolved_ticket_id(t, &prefixes) {
                Some(ticket_id) => format!("- [{ticket_id}] “{title}” (`{}`): {status}", t.id),
                None => format!("- “{title}” (`{}`): {status}", t.id),
            }
        })
        .collect();
    Ok((!lines.is_empty()).then(|| {
        format!(
            "### Open Threads\nOther threads the user has open. Use this only to find the ids for `task_block` and for live status links (`[Name](status:<id>)`).\n{}",
            lines.join("\n")
        )
    }))
}

pub(crate) struct TaskRunGuard {
    pub(crate) state: AppState,
    pub(crate) task_id: String,
    pub(crate) run_id: String,
    pub(crate) disarmed: bool,
}

impl Drop for TaskRunGuard {
    fn drop(&mut self) {
        if self.disarmed {
            return;
        }
        let state = self.state.clone();
        let task_id = self.task_id.clone();
        let run_id = self.run_id.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let outcome = state.orchestrator.finish_active_task(&task_id, &run_id).await;
                if outcome == FinishTaskOutcome::NotActive {
                    return;
                }
                state.compute.notify_change();
                if let Ok(Some(current)) = store::get_task(&state.db, &task_id) {
                    if matches!(
                        current.status,
                        OrchTaskStatus::Running | OrchTaskStatus::NeedsApproval
                    ) {
                        state.orchestrator.clear_queued_merge_state(&task_id).await;
                        let err = "Worker task terminated unexpectedly".to_string();
                        if let Ok(Some(updated)) = store::update_task(
                            &state.db,
                            &task_id,
                            UpdateOrchTaskParams {
                                status: Some(OrchTaskStatus::Failed),
                                current_activity: Some(None),
                                error: Some(Some(err.clone())),
                                merge_queued: Some(false),
                                merge_queued_strategy: Some(None),
                                auto_resumed_at: Some(None),
                                auto_resume_count: Some(0),
                                ..Default::default()
                            },
                        ) {
                            state
                                .orchestrator
                                .publish_event(&state, OrchEvent::TaskUpdated { task: updated.clone() });
                            state.orchestrator.publish_event(
                                &state,
                                OrchEvent::TaskFailed {
                                    task_id: updated.id,
                                    title: updated.title,
                                    error: err,
                                },
                            );
                        }
                    }
                }
            });
        }
    }
}

pub(crate) fn resolve_turn_join_error(
    join_res: Result<Result<(), String>, tokio::task::JoinError>,
    stream_err: Option<String>,
) -> Option<String> {
    if stream_err.is_some() {
        return stream_err;
    }
    match join_res {
        Ok(Ok(())) => None,
        Ok(Err(err)) => Some(err),
        Err(join_err) => {
            if join_err.is_panic() {
                Some("Worker turn panicked unexpectedly".to_string())
            } else {
                Some(format!("Worker turn aborted unexpectedly: {join_err}"))
            }
        }
    }
}

pub(super) const COMPUTE_PAUSE_RESUME_PROMPT: &str = "This thread was briefly paused by Roger's compute cap to free system resources. Review your recent progress in this workspace and continue from where you left off.";

pub async fn spawn_task_turn(
    state: AppState,
    task_id: String,
    prompt: String,
) -> Result<OrchTask, String> {
    spawn_task_turn_with_attachments(state, task_id, prompt, Vec::new()).await
}

/// Starts a turn on new instructions, which end any conflict resolution: the work changed, so it
/// must not merge by itself any more.
pub async fn spawn_task_turn_with_attachments(
    state: AppState,
    task_id: String,
    prompt: String,
    attachments: Vec<Attachment>,
) -> Result<OrchTask, String> {
    start_turn(
        state,
        task_id,
        prompt,
        attachments,
        ResolutionChange::Clear,
        false,
        true,
    )
    .await
}

pub async fn send_or_queue_task_message(
    state: AppState,
    task_id: String,
    content: String,
    attachments: Vec<Attachment>,
) -> Result<(OrchTask, bool), String> {
    let trimmed = content.trim().to_string();
    if trimmed.is_empty() && attachments.is_empty() {
        return Err("content or attachments is required".to_string());
    }
    let existing = store::get_task(&state.db, &task_id)?
        .ok_or_else(|| format!("Task '{task_id}' not found"))?;
    if let Some(refusal) = super::blockers::refusal(&existing) {
        return Err(refusal);
    }
    let queued = state
        .orchestrator
        .while_task_busy(&task_id, || {
            store::enqueue_task_message(&state.db, &task_id, &trimmed, &attachments)
        })
        .await;
    if let Some(res) = queued {
        res?;
        let task = store::get_task(&state.db, &task_id)?
            .ok_or_else(|| format!("Task '{task_id}' not found"))?;
        state
            .orchestrator
            .publish_event(&state, OrchEvent::TaskUpdated { task: task.clone() });
        return Ok((task, true));
    }
    match spawn_task_turn_with_attachments(
        state.clone(),
        task_id.clone(),
        trimmed.clone(),
        attachments.clone(),
    )
    .await
    {
        Ok(task) => Ok((task, false)),
        Err(e) if e.contains("already running") && !e.contains("already running a merge") => {
            let retried = state
                .orchestrator
                .while_task_busy(&task_id, || {
                    store::enqueue_task_message(&state.db, &task_id, &trimmed, &attachments)
                })
                .await;
            if let Some(res) = retried {
                res?;
                let task = store::get_task(&state.db, &task_id)?
                    .ok_or_else(|| format!("Task '{task_id}' not found"))?;
                state
                    .orchestrator
                    .publish_event(&state, OrchEvent::TaskUpdated { task: task.clone() });
                return Ok((task, true));
            }
            Err(e)
        }
        Err(e) => Err(e),
    }
}

pub fn drain_queued_messages(
    state: AppState,
    task_id: String,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Option<OrchTask>, String>> + Send>> {
    Box::pin(async move {
        let queued = store::list_queued_messages(&state.db, &task_id)?;
        if queued.is_empty() {
            return Ok(None);
        }
        let combined_content = queued
            .iter()
            .map(|m| m.content.trim())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        let combined_attachments: Vec<Attachment> = queued
            .iter()
            .flat_map(|m| m.attachments.iter().cloned())
            .collect();
        let ids: Vec<String> = queued.iter().map(|m| m.id.clone()).collect();
        store::delete_queued_messages_by_ids(&state.db, &task_id, &ids)?;
        match spawn_task_turn_with_attachments(
            state.clone(),
            task_id.clone(),
            combined_content,
            combined_attachments,
        )
        .await
        {
            Ok(task) => Ok(Some(task)),
            Err(e) => {
                let _ = store::restore_queued_messages(&state.db, &queued);
                if let Ok(Some(refreshed)) = store::get_task(&state.db, &task_id) {
                    state
                        .orchestrator
                        .publish_event(&state, OrchEvent::TaskUpdated { task: refreshed });
                }
                Err(e)
            }
        }
    })
}

/// Starts the turn a backend restart cut off, keeping the counters that stop a crash loop.
pub(super) async fn spawn_restart_resume_turn(
    state: AppState,
    task_id: String,
    prompt: String,
) -> Result<OrchTask, String> {
    start_turn(
        state,
        task_id,
        prompt,
        Vec::new(),
        ResolutionChange::Keep,
        true,
        false,
    )
    .await
}

/// Starts a turn that carries on with the work it was interrupted in.
pub async fn continue_task_turn(
    state: AppState,
    task_id: String,
    prompt: String,
    attachments: Vec<Attachment>,
) -> Result<OrchTask, String> {
    start_turn(
        state,
        task_id,
        prompt,
        attachments,
        ResolutionChange::Keep,
        false,
        false,
    )
    .await
}

pub(super) async fn spawn_resolution_turn(
    state: AppState,
    task_id: String,
    prompt: String,
    resolution: ConflictResolution,
) -> Result<OrchTask, String> {
    let change = ResolutionChange::Set(resolution);
    start_turn(state, task_id, prompt, Vec::new(), change, false, false).await
}

enum ResolutionChange {
    Clear,
    Keep,
    Set(ConflictResolution),
}

fn push_failure_section(task: &OrchTask) -> Option<String> {
    let error = task.merge_push_error.as_deref()?.trim();
    if error.is_empty() || task.merged_at.is_none() || task.acknowledged_at.is_some() {
        return None;
    }
    let base = task.base_branch.as_deref().unwrap_or("main");
    Some(format!(
        "## Push to origin failed\n\
         This thread's work is merged into local `{base}`, but pushing it to origin failed, so \
         origin does not have it. You are in a new worktree created from local `{base}`. Make \
         changes here and never edit the primary checkout.\n\n\
         Output of the failed push:\n```\n{error}\n```"
    ))
}

fn turn_context_block(state: &AppState, task: &OrchTask) -> String {
    let mut context_block = build_worker_context_block(task);
    if let Some(domain_map) = domain_context::format_project_domain_context(
        &state.db,
        task.project_id.as_deref(),
        DomainContextDetail::Full,
    ) {
        context_block.push_str("\n\n");
        context_block.push_str(&domain_map);
    }
    if super::turbo::is_unattended(&state.db, task) {
        context_block.push_str("\n\n");
        context_block.push_str(super::turbo::unattended_rules());
    }
    if let Some(assignments) = build_assignments_block(&state.db, Some(&task.id)) {
        context_block.push_str("\n\n");
        context_block.push_str(&assignments);
    }
    let open_threads = match task.parent_task_id {
        Some(_) => Ok(None),
        None => build_open_threads_block(&state.db, &task.id),
    };
    match open_threads {
        Ok(Some(open)) => {
            context_block.push_str("\n\n");
            context_block.push_str(&open);
        }
        Ok(None) => {}
        Err(e) => eprintln!("[orchestrator] cannot list open threads for {}: {e}", task.id),
    }
    match subthreads::context_block(&state.db, task) {
        Ok(Some(block)) => {
            context_block.push_str("\n\n");
            context_block.push_str(&block);
        }
        Ok(None) => {}
        Err(e) => eprintln!("[orchestrator] no sub-thread context for {}: {e}", task.id),
    }
    match super::handoff::build_inherited_sources_context_block(&state.db, task) {
        Ok(Some(block)) => {
            context_block.push_str("\n\n");
            context_block.push_str(&block);
        }
        Ok(None) => {}
        Err(e) => eprintln!("[orchestrator] no inherited sources context for {}: {e}", task.id),
    }
    context_block
}

async fn retarget_thread(state: &AppState, task_id: &str) -> Option<Retarget> {
    let task = store::get_task(&state.db, task_id).ok().flatten()?;
    let target = fallback::thread_target(&state.db, &task);
    let (preferred_agent_id, preferred_model) = target.preferred?;
    let updated = store::update_task(
        &state.db,
        task_id,
        UpdateOrchTaskParams {
            agent_id: Some(target.agent_id),
            model: Some(target.model),
            preferred_agent_id: Some(Some(preferred_agent_id)),
            preferred_model: Some(Some(preferred_model)),
            ..Default::default()
        },
    );
    let task = match updated {
        Ok(task) => task?,
        Err(e) => {
            eprintln!("[orchestrator] cannot move {task_id} to a stand-in model: {e}");
            return None;
        }
    };
    state.acp_manager.evict_chat_sessions(task_id).await;
    state
        .orchestrator
        .publish_event(state, OrchEvent::TaskUpdated { task: task.clone() });
    Some(Retarget {
        context_block: turn_context_block(state, &task),
        agent_id: task.agent_id,
        model: task.model,
    })
}

async fn supersede_pending_decisions_for_new_turn(
    state: &AppState,
    task_id: &str,
    task_title: &str,
    feedback: &str,
) -> Result<bool, String> {
    let pending: Vec<_> = store::list_decisions(&state.db, Some(task_id))?
        .into_iter()
        .filter(|d| d.status == "pending" && d.kind != "results")
        .collect();
    if pending.is_empty() {
        return Ok(false);
    }
    let trimmed = feedback.trim();
    let answer = if trimmed.is_empty() {
        "Superseded by follow-up message"
    } else {
        trimmed
    };
    let mut resolved_any = false;
    for decision in pending {
        let lock = state.orchestrator.plan_reply_lock_for(&decision.id).await;
        let _guard = lock.lock().await;
        let Some(current) = store::get_decision(&state.db, &decision.id)? else {
            continue;
        };
        if current.status != "pending" {
            continue;
        }
        if current.kind == "plan" {
            // why: keeps work_stage in planning so a follow-up never promotes an unapproved plan to building.
            store::set_decision_outcome(&state.db, &current.id, "revise")?;
        }
        let Some(resolved) =
            store::resolve_decision(&state.db, &current.id, "resolved", Some(answer))?
        else {
            continue;
        };
        super::decision_chat::evict_decision_chat_sessions(state, &current.id).await;
        super::plan_replies::close_open_replies(state, &current.id).await?;
        if current.kind == "plan" {
            super::plan_side_chat::close_open_side_chats(state, &current.id).await?;
        }
        state.orchestrator.publish_event(
            state,
            OrchEvent::DecisionResolved {
                decision: resolved,
                task_title: task_title.to_string(),
            },
        );
        resolved_any = true;
    }
    Ok(resolved_any)
}

async fn start_turn(
    state: AppState,
    task_id: String,
    prompt: String,
    attachments: Vec<Attachment>,
    resolution: ResolutionChange,
    after_restart: bool,
    supersede_pending_decisions: bool,
) -> Result<OrchTask, String> {
    let effective_prompt = if prompt.trim().is_empty() {
        if attachments.is_empty() {
            return Err("Task prompt cannot be empty".to_string());
        }
        "See attached files.".to_string()
    } else {
        prompt
    };
    let existing = store::get_task(&state.db, &task_id)?
        .ok_or_else(|| format!("Task '{task_id}' not found"))?;
    if let Some(refusal) = super::blockers::refusal(&existing) {
        return Err(refusal);
    }
    if state.orchestrator.is_task_busy(&task_id).await {
        return Err(format!("Task '{task_id}' is already running"));
    }
    subthreads::detach_if_over(&state.db, &existing)?;
    let attachments = match store::queued_start(&state.db, &task_id)? {
        Some(held) => held.attachments.into_iter().chain(attachments).collect(),
        None => attachments,
    };
    let effective_prompt = match store::held_prompt(&state.db, &task_id)? {
        Some(held) if effective_prompt == super::task_lifecycle::DEFAULT_RESUME_PROMPT => held,
        Some(held) => format!("{held}\n\n{effective_prompt}"),
        None => effective_prompt,
    };
    let effective_prompt = match super::blockers::prompt_section(&state, &existing).await? {
        Some(section) => format!("{effective_prompt}\n\n{section}"),
        None => effective_prompt,
    };
    let effective_prompt = match push_failure_section(&existing) {
        Some(section) => format!("{effective_prompt}\n\n{section}"),
        None => effective_prompt,
    };

    // Reopening a closed thread must not take its item back from the thread that has it now.
    if let Some(ref key) = existing.work_key {
        if store::check_work_key_free(&state.db, key, Some(&task_id)).is_err() {
            store::clear_work_key(&state.db, &task_id)?;
        }
    }

    state
        .orchestrator
        .supersede_handed_back_turn(&task_id, SUPERSEDE_RELEASE_TIMEOUT)
        .await;
    // A retry push holds the merge claim; refuse before creating a worktree for nothing.
    if state.orchestrator.is_merge_active(&task_id).await {
        return Err(format!(
            "Task '{task_id}' is already running a merge — try again when it finishes"
        ));
    }
    // Needs the task to be unregistered, and a failure must stop the turn: without a worktree
    // the agent would run in the primary checkout.
    ensure_task_worktree(&state, &existing).await?;
    let Some((run_id, cancel_rx)) = state.orchestrator.try_register_active_task(&task_id).await
    else {
        return Err(format!("Task '{task_id}' is already running"));
    };
    if state.orchestrator.is_merge_active(&task_id).await {
        state.orchestrator.finish_active_task(&task_id, &run_id).await;
        return Err(format!(
            "Task '{task_id}' is already running a merge — try again when it finishes"
        ));
    }
    // Armed from registration: a dropped request must not leave the task registered forever.
    let run_guard = TaskRunGuard {
        state: state.clone(),
        task_id: task_id.clone(),
        run_id: run_id.clone(),
        disarmed: false,
    };

    if let Err(err) = store::add_task_message_with_attachments(
        &state.db,
        &task_id,
        "user",
        &effective_prompt,
        attachments,
        Vec::new(),
        Vec::new(),
    ) {
        state.orchestrator.finish_active_task(&task_id, &run_id).await;
        return Err(err);
    }
    // The stored prompt carries it from here on.
    if let Err(err) = super::blockers::forget_hold(&state, &task_id) {
        state.orchestrator.finish_active_task(&task_id, &run_id).await;
        return Err(err);
    }
    if let Err(err) = store::set_queue_reason(&state.db, &task_id, None) {
        state.orchestrator.finish_active_task(&task_id, &run_id).await;
        return Err(err);
    }

    let current = match store::get_task(&state.db, &task_id) {
        Ok(Some(current)) => current,
        Ok(None) => {
            state.orchestrator.finish_active_task(&task_id, &run_id).await;
            return Err(format!("Task '{task_id}' not found"));
        }
        Err(err) => {
            state.orchestrator.finish_active_task(&task_id, &run_id).await;
            return Err(err);
        }
    };
    let target = fallback::thread_target(&state.db, &current);
    let conflict_resolution = match resolution {
        ResolutionChange::Clear => None,
        ResolutionChange::Set(next) => Some(next),
        ResolutionChange::Keep => existing.conflict_resolution.map(|r| ConflictResolution {
            handed_over: false,
            ..r
        }),
    };
    state.orchestrator.clear_queued_merge_state(&task_id).await;
    if target.agent_id != current.agent_id {
        state.acp_manager.evict_chat_sessions(&task_id).await;
    }
    let (preferred_agent_id, preferred_model) = target.preferred.unzip();
    let next_loop_state = if current.loop_config.as_ref().is_some_and(|c| c.is_active()) {
        match current.loop_state.clone() {
            None => Some(Some(OrchLoopState::initial_running())),
            Some(mut st) if matches!(st.phase, LoopPhase::Idle | LoopPhase::WaitingRetry) => {
                st.iteration = st.iteration.max(1);
                st.phase = LoopPhase::Running;
                st.stop_reason = None;
                Some(Some(st))
            }
            Some(_) => None,
        }
    } else {
        None
    };
    let mut task = match store::update_task(
        &state.db,
        &task_id,
        UpdateOrchTaskParams {
            agent_id: Some(target.agent_id),
            model: Some(target.model),
            preferred_agent_id: Some(preferred_agent_id),
            preferred_model: Some(preferred_model),
            status: Some(OrchTaskStatus::Running),
            current_activity: Some(Some("Starting…".to_string())),
            error: Some(None),
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            merge_in_progress: Some(false),
            merged_at: Some(None),
            acknowledged_at: Some(None),
            merge_push_error: Some(None),
            auto_resumed_at: (!after_restart).then_some(None),
            auto_resume_count: (!after_restart).then_some(0),
            merge_blocker: Some(None),
            conflict_resolution: Some(conflict_resolution),
            loop_state: next_loop_state,
            ..Default::default()
        },
    ) {
        Ok(Some(t)) => t,
        Ok(None) => {
            state.orchestrator.finish_active_task(&task_id, &run_id).await;
            return Err(format!("Task '{task_id}' not found"));
        }
        Err(err) => {
            state.orchestrator.finish_active_task(&task_id, &run_id).await;
            return Err(err);
        }
    };

    if supersede_pending_decisions {
        if let Err(err) = subthreads::resolve_pending_results_for_change_request(
            &state,
            &task.id,
            &task.title,
            &effective_prompt,
        )
        .await
        {
            eprintln!(
                "[orchestrator] failed to resolve pending results card for {}: {err}",
                task.id
            );
        }
        match supersede_pending_decisions_for_new_turn(
            &state,
            &task.id,
            &task.title,
            &effective_prompt,
        )
        .await
        {
            Ok(true) => {
                if let Ok(Some(refreshed)) = store::get_task(&state.db, &task.id) {
                    task = refreshed;
                }
            }
            Ok(false) => {}
            Err(err) => {
                eprintln!(
                    "[orchestrator] failed to supersede pending decisions for {}: {err}",
                    task.id
                );
            }
        }
    }

    state
        .orchestrator
        .publish_event(&state, OrchEvent::TaskUpdated { task: task.clone() });

    let returned_task = task.clone();

    tokio::spawn(async move {
        let mut run_guard = run_guard;
        let messages = store::list_task_messages(&state.db, &task.id).unwrap_or_default();
        let history = task_messages_to_chat_history(&task, messages);
        let mut settings = state.db.get_settings().unwrap_or_default();
        if super::turbo::is_unattended(&state.db, &task) {
            settings.skip_permission_prompts();
        }
        let project = task
            .project_id
            .as_deref()
            .and_then(|pid| state.db.get_project(pid).ok().flatten());
        let is_repoless = task
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_none();
        let workspace_override = task
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| is_repoless.then(|| resolve_task_workspace(&state, &task, &settings)));
        let context_block = turn_context_block(&state, &task);

        let (acp_tx, mut acp_rx) = mpsc::channel::<AcpStreamEvent>(128);
        let turn_handle = if let Some(remote_node_id) = task.node_id.clone() {
            let st = state.clone();
            let t = task.clone();
            let rid = run_id.clone();
            let prompt_for_remote = effective_prompt.clone();
            tokio::spawn(async move {
                st.workers
                    .execute_remote_turn(
                        st.clone(),
                        t,
                        rid,
                        remote_node_id,
                        prompt_for_remote,
                        context_block,
                        acp_tx,
                        cancel_rx,
                    )
                    .await
            })
        } else {
            let turn_req = AcpTurnRequest {
                chat_id: task.id.clone(),
                agent_id: task.agent_id.clone(),
                model: Some(task.model.clone()),
                project,
                workspace_override,
                branch: task.branch.clone(),
                history,
                context_block,
                settings,
                attachments_dir: state.db.attachments_dir.clone(),
            };
            let retarget = {
                let (state, task_id) = (state.clone(), task.id.clone());
                move || async move { retarget_thread(&state, &task_id).await }
            };
            let st = state.clone();
            tokio::spawn(async move {
                fallback::run_turn_with_fallback(st, turn_req, acp_tx, cancel_rx, retarget)
                    .await
                    .result
            })
        };

        let mut accumulated = String::new();
        let mut thoughts: Vec<String> = Vec::new();
        let mut tool_calls: Vec<ToolCallRecord> = Vec::new();
        let mut stream_err: Option<String> = None;
        let mut last_activity = String::from("Starting…");
        let mut last_progress_emit = Instant::now() - PROGRESS_THROTTLE;
        let mut last_summary_hint = Instant::now() - SUMMARY_MILESTONE_HINT_INTERVAL;

        let maybe_hint_milestone = |last_hint: &mut Instant,
                                    accumulated: &str,
                                    thoughts: &[String],
                                    tool_calls: &[ToolCallRecord],
                                    force_check: bool| {
            if !force_check && last_hint.elapsed() < SUMMARY_MILESTONE_HINT_INTERVAL {
                return;
            }
            let has_progress = tool_calls.len() >= 2
                || thoughts.len() >= 2
                || accumulated.trim().chars().count() >= 180
                || tool_calls.iter().any(|tc| {
                    matches!(
                        tc.status.trim().to_ascii_lowercase().as_str(),
                        "completed" | "done" | "failed" | "error"
                    )
                });
            if has_progress {
                *last_hint = Instant::now();
                activity_summary::schedule_background_refresh(
                    &state,
                    &task.id,
                    SummaryRefreshPriority::Milestone,
                );
            }
        };

        while let Some(ev) = acp_rx.recv().await {
            match ev {
                AcpStreamEvent::Delta(text) => {
                    accumulated.push_str(&text);
                    if last_progress_emit.elapsed() >= PROGRESS_THROTTLE {
                        last_progress_emit = Instant::now();
                        state
                            .orchestrator
                            .update_live_transcript(
                                &task.id,
                                last_activity.clone(),
                                accumulated.clone(),
                                thoughts.clone(),
                                tool_calls.clone(),
                            )
                            .await;
                        state.orchestrator.publish_event(
                            &state,
                            OrchEvent::TaskProgress {
                                task_id: task.id.clone(),
                                activity: last_activity.clone(),
                                tool_call: None,
                                delta_preview: Some(tail_preview(&accumulated, DELTA_PREVIEW_CHARS)),
                            },
                        );
                        maybe_hint_milestone(
                            &mut last_summary_hint,
                            &accumulated,
                            &thoughts,
                            &tool_calls,
                            false,
                        );
                    }
                }
                AcpStreamEvent::Thought(text) => {
                    thoughts.push(text.clone());
                    let short = compact_single_line(&text, 120);
                    if !short.is_empty() {
                        last_activity = short.clone();
                    }
                    if last_progress_emit.elapsed() >= PROGRESS_THROTTLE {
                        last_progress_emit = Instant::now();
                        state
                            .orchestrator
                            .update_live_transcript(
                                &task.id,
                                last_activity.clone(),
                                accumulated.clone(),
                                thoughts.clone(),
                                tool_calls.clone(),
                            )
                            .await;
                        state.orchestrator.publish_event(
                            &state,
                            OrchEvent::TaskProgress {
                                task_id: task.id.clone(),
                                activity: last_activity.clone(),
                                tool_call: None,
                                delta_preview: if accumulated.is_empty() {
                                    None
                                } else {
                                    Some(tail_preview(&accumulated, DELTA_PREVIEW_CHARS))
                                },
                            },
                        );
                        maybe_hint_milestone(
                            &mut last_summary_hint,
                            &accumulated,
                            &thoughts,
                            &tool_calls,
                            false,
                        );
                    }
                }
                AcpStreamEvent::ToolCall(tc) => {
                    let act = if !tc.title.trim().is_empty() {
                        compact_single_line(&tc.title, 120)
                    } else if !tc.kind.trim().is_empty() {
                        tc.kind.clone()
                    } else {
                        "Running tool".to_string()
                    };
                    let tool_settled = matches!(
                        tc.status.trim().to_ascii_lowercase().as_str(),
                        "completed" | "done" | "failed" | "error"
                    );
                    last_activity = act.clone();
                    upsert_tool_call(&mut tool_calls, tc.clone());
                    if changed_files(&tool_calls, &tc.id) {
                        record_files_changed(&state, &task.id);
                    }
                    last_progress_emit = Instant::now();
                    state
                        .orchestrator
                        .update_live_transcript(
                            &task.id,
                            last_activity.clone(),
                            accumulated.clone(),
                            thoughts.clone(),
                            tool_calls.clone(),
                        )
                        .await;
                    if state.orchestrator.is_task_busy(&task.id).await {
                        let _ = store::update_task(
                            &state.db,
                            &task.id,
                            UpdateOrchTaskParams {
                                current_activity: Some(Some(act.clone())),
                                ..Default::default()
                            },
                        );
                    }
                    state.orchestrator.publish_event(
                        &state,
                        OrchEvent::TaskProgress {
                            task_id: task.id.clone(),
                            activity: act,
                            tool_call: Some(tc),
                            delta_preview: if accumulated.is_empty() {
                                None
                            } else {
                                Some(tail_preview(&accumulated, DELTA_PREVIEW_CHARS))
                            },
                        },
                    );
                    maybe_hint_milestone(
                        &mut last_summary_hint,
                        &accumulated,
                        &thoughts,
                        &tool_calls,
                        tool_settled,
                    );
                }
                AcpStreamEvent::Error(err) => {
                    stream_err = Some(err);
                }
                AcpStreamEvent::Plan(_) | AcpStreamEvent::Usage(_) => {}
            }
        }

        let outcome = turn_handle.await;
        stream_err = resolve_turn_join_error(outcome, stream_err);

        let final_content = accumulated.trim_end().to_string();
        let has_assistant_payload =
            !final_content.is_empty() || !thoughts.is_empty() || !tool_calls.is_empty();
        // Saved before the task is released so a waiting follow-up lands after it in the thread.
        if has_assistant_payload && state.orchestrator.is_current_run(&task.id, &run_id).await {
            let _ = store::add_task_message(
                &state.db,
                &task.id,
                "assistant",
                &final_content,
                thoughts,
                tool_calls,
            );
        }

        let handed_back = state.orchestrator.has_turn_handed_back(&task.id).await;
        let compute_pause_reason = state
            .orchestrator
            .compute_pause_reason(&task.id, &run_id)
            .await;
        let finish_outcome = state.orchestrator.finish_active_task(&task.id, &run_id).await;
        run_guard.disarmed = true;
        state.compute.notify_change();
        if matches!(
            finish_outcome,
            FinishTaskOutcome::NotActive | FinishTaskOutcome::Superseded
        ) {
            return;
        }

        if finish_outcome == FinishTaskOutcome::ComputePaused {
            let leftovers = state.acp_manager.snapshot_chat_processes(&task.id).await;
            state
                .acp_manager
                .terminate_chat_processes(&task.id, leftovers)
                .await;
            if let Ok(Some(current)) = store::get_task(&state.db, &task.id) {
                if !matches!(
                    current.status,
                    OrchTaskStatus::Cancelled
                        | OrchTaskStatus::Completed
                        | OrchTaskStatus::Failed
                        | OrchTaskStatus::Paused
                ) {
                    let reason = format!(
                        "Paused for compute: {}",
                        compute_pause_reason.unwrap_or_else(|| "High compute load".to_string())
                    );
                    let _ = store::hold_prompt(&state.db, &task.id, COMPUTE_PAUSE_RESUME_PROMPT);
                    let _ = store::set_queue_reason(&state.db, &task.id, Some(&reason));
                    if let Ok(Some(updated)) = store::update_task(
                        &state.db,
                        &task.id,
                        UpdateOrchTaskParams {
                            status: Some(OrchTaskStatus::Queued),
                            current_activity: Some(None),
                            compute_paused_at: Some(Some(store::now_rfc3339())),
                            ..Default::default()
                        },
                    ) {
                        state
                            .orchestrator
                            .publish_event(&state, OrchEvent::TaskUpdated { task: updated });
                    }
                }
            }
            state.compute.notify_change();
            return;
        }

        if finish_outcome == FinishTaskOutcome::DevReload {
            let activity = (!handed_back).then(|| "Reloading backend…".to_string());
            if let Ok(Some(updated)) = store::update_task(
                &state.db,
                &task.id,
                UpdateOrchTaskParams {
                    current_activity: Some(activity),
                    ..Default::default()
                },
            ) {
                state
                    .orchestrator
                    .publish_event(&state, OrchEvent::TaskUpdated { task: updated });
            }
            return;
        }

        // A follow-up or merge that started since the release owns the task row now.
        if state.orchestrator.is_task_active(&task.id).await
            || state.orchestrator.is_merge_active(&task.id).await
        {
            return;
        }

        if let Err(e) = store::clear_auto_resume(&state.db, &task.id) {
            eprintln!("[orchestrator] failed to clear auto-resume of {}: {e}", task.id);
        }

        if let Some(err) = stream_err {
            let current = store::get_task(&state.db, &task.id).ok().flatten();
            if current.as_ref().is_some_and(|t| t.status == OrchTaskStatus::Cancelled) {
                return;
            }
            if super::nodes::is_worker_offline_error(&err) {
                // why: a cut off writer has no saved session, so it needs its whole job again.
                let held = if build_teams::is_writer(&task) {
                    format!("{COMPUTE_PAUSE_RESUME_PROMPT}\n\nYour job:\n{}", task.goal)
                } else {
                    COMPUTE_PAUSE_RESUME_PROMPT.to_string()
                };
                let _ = store::hold_prompt(&state.db, &task.id, &held);
                let _ = store::set_queue_reason(&state.db, &task.id, Some("Worker offline"));
                if let Ok(Some(updated)) = store::update_task(
                    &state.db,
                    &task.id,
                    UpdateOrchTaskParams {
                        status: Some(OrchTaskStatus::Queued),
                        current_activity: Some(None),
                        error: Some(None),
                        ..Default::default()
                    },
                ) {
                    state
                        .orchestrator
                        .publish_event(&state, OrchEvent::TaskUpdated { task: updated });
                }
                return;
            }
            // why: Its sub-threads' results must still reach the user.
            match subthreads::rest_parent(&state, &task.id, Some(&err)).await {
                Ok(Some(_)) => return,
                Ok(None) => {}
                Err(e) => eprintln!("[orchestrator] failed to rest {}: {e}", task.id),
            }
            state.orchestrator.clear_queued_merge_state(&task.id).await;
            let stopped_loop_state = current.as_ref().filter(|t| t.has_active_loop()).map(|t| {
                let mut st = t
                    .loop_state
                    .clone()
                    .unwrap_or_else(OrchLoopState::initial_running);
                st.phase = LoopPhase::Stopped;
                st.stop_reason = Some(LoopStopReason::TurnError);
                st.stop_after_current = false;
                Some(st)
            });
            if let Ok(Some(updated)) = store::update_task(
                &state.db,
                &task.id,
                UpdateOrchTaskParams {
                    status: Some(OrchTaskStatus::Failed),
                    current_activity: Some(None),
                    error: Some(Some(err.clone())),
                    merge_queued: Some(false),
                    merge_queued_strategy: Some(None),
                    loop_state: stopped_loop_state,
                    ..Default::default()
                },
            ) {
                state
                    .orchestrator
                    .publish_event(&state, OrchEvent::TaskUpdated { task: updated.clone() });
                state.orchestrator.publish_event(
                    &state,
                    OrchEvent::TaskFailed {
                        task_id: updated.id,
                        title: updated.title,
                        error: err,
                    },
                );
            }
            return;
        }

        let fresh = store::get_task(&state.db, &task.id).ok().flatten();
        let Some(fresh_task) = fresh else {
            return;
        };

        // CRITICAL: If the worker finished normally without explicitly calling `task_complete`
        // or `task_request_decision`, settle it and publish `TaskTurnFinished` so the
        // Orchestrator ALWAYS wakes up and reports back.
        if matches!(
            fresh_task.status,
            OrchTaskStatus::Running | OrchTaskStatus::NeedsApproval
        ) {
            // A hand-over that went through an approval gate keeps the summary it reported.
            let summary = if handed_back && !fresh_task.latest_summary.trim().is_empty() {
                fresh_task.latest_summary.clone()
            } else if !final_content.trim().is_empty() {
                compact_outcome_fallback(&final_content, OUTCOME_FALLBACK_MAX_CHARS)
            } else if !fresh_task.latest_summary.trim().is_empty() {
                fresh_task.latest_summary.clone()
            } else {
                "Task turn finished".to_string()
            };
            let updated_for_drain = store::update_task(
                &state.db,
                &task.id,
                UpdateOrchTaskParams {
                    latest_summary: Some(summary),
                    ..Default::default()
                },
            );
            if fresh_task.has_active_loop()
                && !fresh_task.is_blocked()
                && (fresh_task.unfinished_subthreads == 0 || fresh_task.waits_held)
            {
                match super::loop_runner::handle_turn_finished(
                    &state,
                    &task.id,
                    &final_content,
                    false,
                )
                .await
                {
                    Ok(true) => return,
                    Ok(false) => {}
                    Err(e) => eprintln!("[orchestrator] loop hook failed for {}: {e}", task.id),
                }
            }
            if !fresh_task.is_blocked()
                && (fresh_task.unfinished_subthreads == 0 || fresh_task.waits_held)
                && updated_for_drain.is_ok()
            {
                match drain_queued_messages(state.clone(), task.id.clone()).await {
                    Ok(Some(_)) => return,
                    Ok(None) => {}
                    Err(e) => eprintln!(
                        "[orchestrator] failed to drain queued messages for {}: {e}",
                        task.id
                    ),
                }
            }
            let settled = match updated_for_drain {
                Ok(Some(updated)) => {
                    let finished = OrchEvent::TaskTurnFinished {
                        task_id: updated.id.clone(),
                        title: updated.title,
                        summary: updated.latest_summary,
                        assistant_message: final_content,
                    };
                    super::settle::settle_finished_task(&state, &task.id, Some(finished)).await
                }
                other => other,
            };
            if let Err(e) = settled {
                eprintln!("[orchestrator] failed to settle {}: {e}", task.id);
            }
        } else {
            let mut latest_task = fresh_task;
            // Shell commands change files without an edit tool call.
            if latest_task.work_stage == "research"
                && super::settle::has_unmerged_changes(&state, &latest_task).await
            {
                if let Ok(Some(updated)) = store::get_task(&state.db, &task.id) {
                    state
                        .orchestrator
                        .publish_event(&state, OrchEvent::TaskUpdated { task: updated.clone() });
                    latest_task = updated;
                }
            }
            let clear_unsafe_queue = latest_task.merge_queued
                && !matches!(
                    latest_task.status,
                    OrchTaskStatus::Completed
                        | OrchTaskStatus::Testing
                        | OrchTaskStatus::ReadyToShip
                        | OrchTaskStatus::Shipping
                );
            // `TaskProgress` events after the hand-back still set a live activity in the UI.
            if handed_back || latest_task.current_activity.is_some() || clear_unsafe_queue {
                if clear_unsafe_queue {
                    state.orchestrator.clear_queued_merge_state(&task.id).await;
                }
                if let Ok(Some(updated)) = store::update_task(
                    &state.db,
                    &task.id,
                    UpdateOrchTaskParams {
                        current_activity: Some(None),
                        merge_queued: if clear_unsafe_queue { Some(false) } else { None },
                        merge_queued_strategy: if clear_unsafe_queue {
                            Some(None)
                        } else {
                            None
                        },
                        ..Default::default()
                    },
                ) {
                    latest_task = updated.clone();
                    state
                        .orchestrator
                        .publish_event(&state, OrchEvent::TaskUpdated { task: updated });
                }
            }
            // Even when the worker already called `task_complete` or `task_request_decision`
            // mid-turn, clearing `live_transcript` and persisting the final assistant message
            // changes the resting fingerprint — refresh immediately so the final cache is warm.
            activity_summary::schedule_background_refresh(
                &state,
                &task.id,
                SummaryRefreshPriority::Immediate,
            );
            let should_run_loop_hook = latest_task.has_active_loop()
                && !latest_task.is_blocked()
                && !latest_task.is_waiting_on_subthreads()
                && (matches!(
                    latest_task.status,
                    OrchTaskStatus::Testing | OrchTaskStatus::Completed
                ) || latest_task
                    .loop_state
                    .as_ref()
                    .is_some_and(|s| s.phase == LoopPhase::WaitingRetry));
            if should_run_loop_hook {
                let called_complete = matches!(
                    latest_task.status,
                    OrchTaskStatus::Testing | OrchTaskStatus::Completed
                );
                match super::loop_runner::handle_turn_finished(
                    &state,
                    &task.id,
                    &final_content,
                    called_complete,
                )
                .await
                {
                    Ok(true) => return,
                    Ok(false) => {
                        if let Ok(Some(refreshed)) = store::get_task(&state.db, &task.id) {
                            latest_task = refreshed;
                        }
                    }
                    Err(e) => eprintln!("[orchestrator] loop hook failed for {}: {e}", task.id),
                }
            }
            if matches!(
                latest_task.status,
                OrchTaskStatus::Testing | OrchTaskStatus::Completed | OrchTaskStatus::ReadyToShip
            ) && !latest_task.is_blocked()
                && !latest_task.is_waiting_on_subthreads()
            {
                match drain_queued_messages(state.clone(), task.id.clone()).await {
                    Ok(Some(_)) => return,
                    Ok(None) => {}
                    Err(e) => eprintln!(
                        "[orchestrator] failed to drain queued messages for {}: {e}",
                        task.id
                    ),
                }
            }
            // The final checks are over: ship a queued merge, or leave the work for the user.
            if latest_task.status == OrchTaskStatus::Testing
                || latest_task.merge_queued
                || latest_task.conflict_resolution.is_some()
            {
                if let Err(e) =
                    super::settle::settle_finished_task(&state, &task.id, None).await
                {
                    eprintln!("[orchestrator] failed to settle {}: {e}", task.id);
                }
            }
        }
    });

    Ok(returned_task)
}

#[cfg(test)]
mod tests {
    use super::build_worker_context_block;
    use crate::coordination::orchestrator::types::{OrchTask, OrchTaskStatus};

    #[test]
    fn worker_context_guides_sectioned_plans_and_no_plan_spec_self_links() {
        let task = OrchTask {
            ticket_number: 1,
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: false,
            id: "otask_plan_prompt".into(),
            title: "Plan prompt test".into(),
            goal: "Verify plan guidance".into(),
            status: OrchTaskStatus::Running,
            project_id: None,
            branch: None,
            base_branch: None,
            worktree_path: None,
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            preferred_agent_id: None,
            preferred_model: None,
            task_class: None,
            model_tier: None,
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

        let ctx = build_worker_context_block(&task);
        assert!(ctx.contains("4–5 clean top-level `##` sections"));
        assert!(ctx.contains("`Overview`, `Design`, `Implementation`, `Verification`"));
        assert!(ctx.contains("do NOT link the Plan `spec` artifact itself"));
        assert!(ctx.contains("Capabilities Added"));
        assert!(ctx.contains("Domains & Subdomains"));
        assert!(ctx.contains("Data Contracts"));
        assert!(ctx.contains("Why / Mental model"));
        assert!(ctx.contains("crisp fenced code blocks"));
        assert!(ctx.contains("inline code pills"));
    }

    #[test]
    fn turn_context_block_injects_full_project_domain_map() {
        use crate::models::CreateProjectReq;
        use crate::runtime::agent_registry::AgentRegistry;
        use crate::workspace::repo_index::{ProjectRepoIndex, RepoDomainNode};
        use uuid::Uuid;

        let tmp = std::env::temp_dir().join(format!("roger-runner-domain-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let db = crate::db::Database::open(&tmp).unwrap();
        let agents = AgentRegistry::open(&tmp).unwrap();
        let state = crate::app::AppState::new_with_data_dir(db, agents, tmp.clone(), 0);
        let proj = state
            .db
            .create_project(CreateProjectReq {
                name: "DemoRepo".into(),
                description: String::new(),
                path: Some(tmp.to_string_lossy().to_string()),
                color: "#3b82f6".into(),
                default_use_worktree: Some(true),
                auto_push_on_merge: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
            })
            .unwrap();
        state
            .db
            .upsert_repo_index(&ProjectRepoIndex {
                project_id: proj.id.clone(),
                repo_name: "DemoRepo".into(),
                repo_path: tmp.to_string_lossy().to_string(),
                structural_hash: "h".into(),
                architecture_summary: "Demo architecture".into(),
                domains: vec![RepoDomainNode {
                    id: "billing".into(),
                    label: "Billing".into(),
                    layer: "core".into(),
                    summary: "Handles invoices".into(),
                    globs: vec!["src/billing/**".into()],
                    entry_points: vec![],
                    submodules: vec![],
                    contracts: vec!["table: invoices".into()],
                    file_count: 3,
                    personal_commits_30d: 1,
                    total_commits_30d: 2,
                    last_touched_at: None,
                    app_id: None,
                }],
                edges: vec![],
                source: "inferred".into(),
                total_files: 3,
                indexed_at: "2026-01-01T00:00:00Z".into(),
                indexer_version: 3,
                is_monorepo: false,
                apps: vec![],
                app_edges: vec![],
            })
            .unwrap();
        let task = super::store::create_task(
            &state.db,
            super::store::CreateOrchTaskParams {
                title: "Add invoice export".into(),
                goal: "Export invoices".into(),
                project_id: Some(proj.id.clone()),
                agent_id: "agy".into(),
                model: "gemini-4-neon-high".into(),
                ..Default::default()
            },
        )
        .unwrap();

        let ctx = super::turn_context_block(&state, &task);
        assert!(ctx.contains("### Repository Domain Map: DemoRepo"));
        assert!(ctx.contains("**Billing** [core]"));
        assert!(ctx.contains("Contracts: table: invoices"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
