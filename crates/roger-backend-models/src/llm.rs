use crate::models::{Attachment, ChatMessage, Project};
use std::path::Path;

#[derive(Debug, Clone)]
pub struct AcpHistoryTurn {
    pub id: String,
    pub formatted: String,
    pub is_self_assistant: bool,
}

pub const REGULAR_CHAT_DOMAIN_GUIDANCE: &str =
    "Communicate and teach at the level of domain boundaries, subdomains, data contracts, and user-visible capabilities rather than file-by-file code narration. Anchor explanations to the repository's indexed domain names when provided, and include a compact 1–2 line Why / Mental model takeaway when explaining how parts fit together.";

const MAX_HISTORY_TURNS: usize = 24;
const MAX_HISTORY_MESSAGE_CHARS: usize = 6_000;

pub fn truncate_middle_chars(text: &str, max_chars: usize) -> String {
    let total = text.chars().count();
    if total <= max_chars {
        return text.to_string();
    }
    let head_len = (max_chars * 3) / 5;
    let tail_len = max_chars.saturating_sub(head_len);
    let head: String = text.chars().take(head_len).collect();
    let tail: String = text
        .chars()
        .skip(total.saturating_sub(tail_len))
        .collect();
    let omitted = total.saturating_sub(head_len + tail_len);
    format!("{head}\n... [{omitted} chars omitted] ...\n{tail}")
}

fn format_message_with_attachments(m: &ChatMessage, attachments_dir: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    let body = m.content.trim();
    if !body.is_empty() {
        parts.push(body.to_string());
    }
    // The prompt's <attached_context> block only covers the latest message, so each message names
    // its own items: one prompt can carry several messages about different issues.
    if !m.context_items.is_empty() {
        let items: Vec<String> = m
            .context_items
            .iter()
            .map(|c| format!("{} {}", c.kind.trim(), c.title.trim()))
            .collect();
        parts.push(format!("[Attached context: {}]", items.join(", ")));
    }
    parts.extend(attached_files_line(&m.attachments, attachments_dir));
    parts.join("\n\n")
}

/// Tells an agent where to read the user's uploads; `None` when there are none.
pub fn attached_files_line(attachments: &[Attachment], attachments_dir: &Path) -> Option<String> {
    let files: Vec<String> = attachments
        .iter()
        .map(|a| {
            let disk_path = attachments_dir.join(&a.filename);
            format!("{} ({})", a.original_name, disk_path.display())
        })
        .collect();
    (!files.is_empty()).then(|| format!("[Attached files: {}]", files.join(", ")))
}

pub fn build_chat_history_turns(
    messages: &[ChatMessage],
    attachments_dir: &Path,
) -> Vec<AcpHistoryTurn> {
    // why: wakeups used to be stored as hidden user messages whose replies are still visible.
    let mut in_hidden_turn = false;
    let shown: Vec<&ChatMessage> = messages
        .iter()
        .filter(|m| {
            if m.role == "user" {
                in_hidden_turn = m.hidden;
            }
            !in_hidden_turn
        })
        .collect();
    let window: Vec<&ChatMessage> = shown[shown.len().saturating_sub(MAX_HISTORY_TURNS)..]
        .iter()
        .copied()
        .filter(|m| {
            !m.content.trim().is_empty() || !m.attachments.is_empty() || !m.context_items.is_empty()
        })
        .collect();

    let last_idx = window.len().saturating_sub(1);
    window
        .into_iter()
        .enumerate()
        .map(|(idx, m)| {
            let raw = format_message_with_attachments(m, attachments_dir);
            let text = if idx < last_idx {
                truncate_middle_chars(&raw, MAX_HISTORY_MESSAGE_CHARS)
            } else {
                raw
            };
            let is_self_assistant = m.role != "user";
            let formatted = if is_self_assistant {
                format!("Assistant: {}", text.trim())
            } else {
                text.trim().to_string()
            };
            AcpHistoryTurn {
                id: m.id.clone(),
                formatted,
                is_self_assistant,
            }
        })
        .collect()
}

pub const HARNESS_CAPABILITIES_NOTE: &str = "Harness capabilities (Roger): Claude's `Artifact` tool (Claude Design canvas) does NOT exist in this harness. If a task requires accessing or editing Claude artifacts (typically UI prototyping), stop immediately and inform the user in chat that this chat needs to be done in Claude Desktop or Claude Code — never attempt to call `Artifact` or scrape `claude.ai/artifact`. Local browser testing works normally.";

pub fn build_system_prompt_with_workspace(
    project: Option<&Project>,
    workspace_override: Option<&Path>,
    branch: Option<&str>,
) -> String {
    let mut parts = vec![
        "You are a helpful, concise AI assistant in Roger.".to_string(),
        "Respond clearly using markdown when helpful.".to_string(),
        REGULAR_CHAT_DOMAIN_GUIDANCE.to_string(),
        HARNESS_CAPABILITIES_NOTE.to_string(),
    ];
    if let Some(proj) = project {
        let effective_path = workspace_override
            .filter(|w| w.is_dir())
            .map(|w| w.to_string_lossy().to_string())
            .unwrap_or_else(|| proj.path.trim().to_string());
        if !effective_path.is_empty() && Path::new(&effective_path).is_dir() {
            if let Some(b) = branch.map(str::trim).filter(|s| !s.is_empty()) {
                parts.push(format!(
                    "Working repository: {} ({}) [branch: {}]",
                    proj.name, effective_path, b
                ));
            } else {
                parts.push(format!("Working repository: {} ({})", proj.name, effective_path));
            }
            if !proj.description.trim().is_empty() {
                parts.push(format!("Repository description: {}", proj.description.trim()));
            }
        }
    }
    parts.join("\n")
}

/// Agents stream each text block between tool calls without its own separator,
/// so without this break consecutive blocks run together.
pub fn with_paragraph_break(
    text: String,
    after_tool_call: &mut bool,
    accumulated: &str,
) -> String {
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
