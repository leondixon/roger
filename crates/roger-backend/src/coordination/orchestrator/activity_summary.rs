use super::bus::LiveTaskTranscript;
use super::domain_context;
use super::runner::resolve_task_workspace;
use super::store;
use super::types::{
    compact_single_line, OrchActivityStep, OrchActivitySummary, OrchArtifact, OrchDecision,
    OrchEvent, OrchTask, OrchTaskMessage, OrchTaskStatus,
};
use crate::http::AppState;
use crate::models::{AppSettings, ToolCallRecord};
use crate::runtime::providers;
use chrono::{SecondsFormat, Utc};
use ring::digest;
use serde::Deserialize;
use serde_json::json;
use std::env;
#[cfg(test)]
use std::future::Future;
use std::path::Path;
#[cfg(test)]
use std::pin::Pin;
use std::process::Stdio;
#[cfg(test)]
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use crate::runtime::acp_transport::strip_integration_credentials;
use tokio::process::Command;
use tokio::sync::mpsc;

#[cfg_attr(test, allow(dead_code))]
const ACTIVITY_SUMMARY_TIMEOUT_SECS: u64 = 20;
const DEFAULT_MILESTONE_COOLDOWN_SECS: u64 = 18;
const DEFAULT_MILESTONE_DEBOUNCE_MS: u64 = 1_500;
const MAX_PROMPT_CHARS: usize = 9_500;
const MAX_HEADLINE_CHARS: usize = 160;
const MAX_FOCUS_CHARS: usize = 120;
const MAX_PHASE_CHARS: usize = 28;
const MAX_STEP_SUMMARY_CHARS: usize = 220;
const MAX_STEPS: usize = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SummaryRefreshPriority {
    /// Mid-turn progress refresh: debounced & subject to cooldown throttling.
    Milestone,
    /// Settled state (completed, decision requested, turn finished, failed, cancelled):
    /// bypasses cooldown/debounce and refreshes promptly if the fingerprint is stale.
    Immediate,
}

impl SummaryRefreshPriority {
    fn merge(existing: Option<Self>, incoming: Self) -> Self {
        match (existing, incoming) {
            (Some(Self::Immediate), _) | (_, Self::Immediate) => Self::Immediate,
            _ => Self::Milestone,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ActivitySummarySchedulerConfig {
    pub milestone_cooldown: Duration,
    pub milestone_debounce: Duration,
}

impl Default for ActivitySummarySchedulerConfig {
    fn default() -> Self {
        Self {
            milestone_cooldown: Duration::from_secs(DEFAULT_MILESTONE_COOLDOWN_SECS),
            milestone_debounce: Duration::from_millis(DEFAULT_MILESTONE_DEBOUNCE_MS),
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct TaskSummaryScheduleState {
    pub(crate) in_flight: bool,
    pub(crate) pending_priority: Option<SummaryRefreshPriority>,
    pub(crate) timer_seq: Option<u64>,
    pub(crate) next_seq: u64,
    pub(crate) last_run_at: Option<Instant>,
    pub(crate) background_runs: usize,
    pub(crate) background_skips: usize,
}

#[cfg(test)]
pub type SummaryTestHook = Arc<
    dyn Fn(
            OrchTask,
            String,
            String,
        ) -> Pin<Box<dyn Future<Output = Option<(String, &'static str, String)>> + Send>>
        + Send
        + Sync,
>;

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
}

fn env_non_empty(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn env_flag_enabled(name: &str) -> bool {
    env_non_empty(name)
        .map(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(false)
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars {
        return text.to_string();
    }
    let mut out: String = chars[..max_chars.saturating_sub(1)].iter().collect();
    out = out.trim_end().to_string();
    out.push('…');
    out
}

/// Deterministic SHA-256 fingerprint over task state, persisted messages, decisions,
/// artifacts, and bucketed live streaming progress.
pub fn compute_activity_fingerprint(
    task: &OrchTask,
    messages: &[OrchTaskMessage],
    decisions: &[OrchDecision],
    artifacts: &[OrchArtifact],
    live: Option<&LiveTaskTranscript>,
) -> String {
    let mut ctx = digest::Context::new(&digest::SHA256);
    let mut feed = |s: &str| {
        ctx.update(s.as_bytes());
        ctx.update(b"\x1f");
    };

    feed("v1");
    feed(&task.id);
    feed(task.status.as_str());
    feed(&task.latest_summary);
    feed(task.error.as_deref().unwrap_or(""));
    feed(&messages.len().to_string());

    for msg in messages {
        feed(&msg.id);
        feed(&msg.role);
        feed(&msg.content.len().to_string());
        feed(&msg.thoughts.len().to_string());
        feed(&msg.tool_calls.len().to_string());
        if let Some(last_tc) = msg.tool_calls.last() {
            feed(&last_tc.id);
            feed(&last_tc.status);
        }
    }

    feed(&decisions.len().to_string());
    for dec in decisions {
        feed(&dec.id);
        feed(&dec.status);
        feed(dec.answer.as_deref().unwrap_or(""));
    }

    feed(&artifacts.len().to_string());
    for art in artifacts {
        feed(&art.id);
        feed(&art.kind);
        feed(&art.title);
    }

    if let Some(l) = live {
        feed("live");
        // Bucket live counters so rapid token/tool ticks do not thrash the summarizer cache,
        // while meaningful progress triggers a fresh breakdown.
        feed(&(l.thoughts.len() / 2).to_string());
        feed(&(l.tool_calls.len() / 2).to_string());
        feed(&(l.accumulated.len() / 400).to_string());
        feed(if l.accumulated.trim().is_empty() {
            "empty"
        } else {
            "has_text"
        });
        if let Some(last_tc) = l.tool_calls.last() {
            feed(&last_tc.status);
        }
    } else {
        feed("idle");
    }

    let hash = ctx.finish();
    let bytes = hash.as_ref();
    let mut hex = String::with_capacity(32);
    for b in &bytes[..16] {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolCategory {
    Explore,
    Edit,
    Command,
    Web,
    Orchestrator,
    Other,
}

fn classify_tool_call(tc: &ToolCallRecord) -> ToolCategory {
    let combined = format!("{} {}", tc.kind, tc.title).to_ascii_lowercase();
    if combined.contains("task_request_decision")
        || combined.contains("task_publish_artifact")
        || combined.contains("task_complete")
        || combined.contains("decision")
        || combined.contains("artifact")
    {
        ToolCategory::Orchestrator
    } else if combined.contains("edit")
        || combined.contains("write")
        || combined.contains("patch")
        || combined.contains("create file")
        || combined.contains("delete")
    {
        ToolCategory::Edit
    } else if combined.contains("command")
        || combined.contains("bash")
        || combined.contains("shell")
        || combined.contains("terminal")
        || combined.contains("test")
        || combined.contains("cargo")
        || combined.contains("bun")
        || combined.contains("npm")
        || combined.contains("git")
        || combined.contains("run")
    {
        ToolCategory::Command
    } else if combined.contains("web")
        || combined.contains("browser")
        || combined.contains("fetch")
        || combined.contains("http")
        || combined.contains("linear")
        || combined.contains("slack")
    {
        ToolCategory::Web
    } else if combined.contains("read")
        || combined.contains("search")
        || combined.contains("grep")
        || combined.contains("rg ")
        || combined.contains("find")
        || combined.contains("list")
        || combined.contains("glob")
        || combined.contains("inspect")
        || combined.contains("view")
    {
        ToolCategory::Explore
    } else {
        ToolCategory::Other
    }
}

fn summarize_tool_batch_for_prompt(tool_calls: &[ToolCallRecord]) -> String {
    if tool_calls.is_empty() {
        return String::new();
    }
    let mut explore = 0usize;
    let mut edit = 0usize;
    let mut command = 0usize;
    let mut web = 0usize;
    let mut other = 0usize;
    let mut highlights: Vec<String> = Vec::new();

    for tc in tool_calls {
        match classify_tool_call(tc) {
            ToolCategory::Explore => explore += 1,
            ToolCategory::Edit => {
                edit += 1;
                if highlights.len() < 8 {
                    let t = compact_single_line(&tc.title, 70);
                    if !t.is_empty() {
                        highlights.push(t);
                    }
                }
            }
            ToolCategory::Command => {
                command += 1;
                if highlights.len() < 8 {
                    let t = compact_single_line(&tc.title, 70);
                    if !t.is_empty() {
                        highlights.push(t);
                    }
                }
            }
            ToolCategory::Web => {
                web += 1;
                if highlights.len() < 8 {
                    let t = compact_single_line(&tc.title, 70);
                    if !t.is_empty() {
                        highlights.push(t);
                    }
                }
            }
            ToolCategory::Orchestrator => {}
            ToolCategory::Other => other += 1,
        }
    }

    let mut parts = Vec::new();
    if explore > 0 {
        parts.push(format!("{explore} read/search ops"));
    }
    if edit > 0 {
        parts.push(format!("{edit} file edits"));
    }
    if command > 0 {
        parts.push(format!("{command} commands/checks"));
    }
    if web > 0 {
        parts.push(format!("{web} external/browser lookups"));
    }
    if other > 0 {
        parts.push(format!("{other} other actions"));
    }
    if parts.is_empty() {
        return String::new();
    }
    if highlights.is_empty() {
        format!("Tools summary: {}", parts.join(", "))
    } else {
        format!(
            "Tools summary: {} (notable: {})",
            parts.join(", "),
            highlights.join("; ")
        )
    }
}

pub fn build_summarizer_prompts(
    task: &OrchTask,
    messages: &[OrchTaskMessage],
    decisions: &[OrchDecision],
    artifacts: &[OrchArtifact],
    live: Option<&LiveTaskTranscript>,
) -> (String, String) {
    let system_prompt = format!(
        r#"You summarize an autonomous coding agent's thread activity into a clean, plain-English breakdown for a human checking in on what the agent has been up to.

Rules:
- Write natural, crisp plain English — like a concise teammate giving a status update.
- {}
- Focus on WHAT the agent investigated, discovered, decided, built, or verified.
- NEVER mention raw tool names (read_file, edit_file, run_command, grep, rg, bash) or dump long lists of filenames. Mention a component or area name only when it clarifies what happened.
- Merge repetitive exploration or multiple small edits into a single clear milestone step.
- Output ONLY strict JSON (no markdown fences, no commentary) with this exact shape:
{{
  "headline": "One clear sentence (max 130 chars) summarizing overall progress or outcome.",
  "current_focus": "Short phrase (max 90 chars) of what it is actively doing or waiting on right now, or null if completed/ended.",
  "steps": [
    {{
      "phase": "1-2 word phase label (e.g. Explored, Planned, Built, Fixed, Verified, Waiting, Working)",
      "summary": "One plain-English sentence (max 180 chars) describing what happened in this stage.",
      "status": "done | in_progress | blocked | failed"
    }}
  ]
}}
- Provide 2 to 6 chronological steps (1 step is fine if the thread just started).
- Use status "in_progress" only for the active ongoing step of a running thread, "blocked" when waiting on a user decision/approval, "failed" when a step failed, and "done" for completed stages."#,
        domain_context::ACTIVITY_SUMMARY_DOMAIN_GUIDANCE
    );

    let mut sections: Vec<String> = Vec::new();
    sections.push(format!("Thread title: {}", compact_single_line(&task.title, 120)));
    sections.push(format!("Status: {}", task.status.as_str()));
    if !task.goal.trim().is_empty() {
        sections.push(format!("Goal: {}", compact_single_line(&task.goal, 500)));
    }
    if !task.latest_summary.trim().is_empty() {
        sections.push(format!(
            "Latest summary: {}",
            compact_single_line(&task.latest_summary, 450)
        ));
    }
    if let Some(ref act) = task.current_activity {
        if !act.trim().is_empty() {
            sections.push(format!("Current activity: {}", compact_single_line(act, 140)));
        }
    }
    if let Some(ref err) = task.error {
        if !err.trim().is_empty() {
            sections.push(format!("Error: {}", compact_single_line(err, 300)));
        }
    }

    if !decisions.is_empty() {
        let mut lines = vec!["Decisions:".to_string()];
        for d in decisions.iter().take(6) {
            let ans = d
                .answer
                .as_deref()
                .map(|a| format!(" -> Answer: {}", compact_single_line(a, 160)))
                .unwrap_or_default();
            lines.push(format!(
                "- [{}] {}: {}{}",
                d.status,
                compact_single_line(&d.title, 80),
                compact_single_line(&d.question, 160),
                ans
            ));
        }
        sections.push(lines.join("\n"));
    }

    if !artifacts.is_empty() {
        let items: Vec<String> = artifacts
            .iter()
            .take(8)
            .map(|a| format!("{} ({})", compact_single_line(&a.title, 60), a.kind))
            .collect();
        sections.push(format!("Published artifacts: {}", items.join(", ")));
    }

    if !messages.is_empty() {
        let mut turn_lines = vec!["Recorded turns:".to_string()];
        // Keep the first user prompt plus the most recent turns so long threads stay concise.
        let total = messages.len();
        for (idx, msg) in messages.iter().enumerate() {
            if total > 10 && idx > 0 && idx < total - 8 {
                if idx == 1 {
                    turn_lines.push(format!("... ({} earlier turns condensed) ...", total - 9));
                }
                continue;
            }
            let role = if msg.role == "assistant" {
                "Agent"
            } else {
                "User"
            };
            let mut block = Vec::new();
            if !msg.thoughts.is_empty() {
                let sampled: Vec<String> = msg
                    .thoughts
                    .iter()
                    .rev()
                    .take(4)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .map(|t| compact_single_line(t, 180))
                    .filter(|t| !t.is_empty())
                    .collect();
                if !sampled.is_empty() {
                    block.push(format!("  Reasoning: {}", sampled.join(" | ")));
                }
            }
            let tool_line = summarize_tool_batch_for_prompt(&msg.tool_calls);
            if !tool_line.is_empty() {
                block.push(format!("  {tool_line}"));
            }
            if !msg.content.trim().is_empty() {
                let cap = if msg.role == "assistant" { 650 } else { 320 };
                block.push(format!("  Message: {}", compact_single_line(&msg.content, cap)));
            }
            if !block.is_empty() {
                turn_lines.push(format!("[Turn {} - {role}]\n{}", idx + 1, block.join("\n")));
            }
        }
        sections.push(turn_lines.join("\n"));
    }

    if let Some(l) = live {
        let mut live_lines = vec!["Currently active in-progress turn:".to_string()];
        if !l.activity.trim().is_empty() {
            live_lines.push(format!(
                "  Current step: {}",
                compact_single_line(&l.activity, 140)
            ));
        }
        if !l.thoughts.is_empty() {
            let sampled: Vec<String> = l
                .thoughts
                .iter()
                .rev()
                .take(5)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .map(|t| compact_single_line(t, 180))
                .filter(|t| !t.is_empty())
                .collect();
            if !sampled.is_empty() {
                live_lines.push(format!("  Live reasoning: {}", sampled.join(" | ")));
            }
        }
        let tool_line = summarize_tool_batch_for_prompt(&l.tool_calls);
        if !tool_line.is_empty() {
            live_lines.push(format!("  {tool_line}"));
        }
        if !l.accumulated.trim().is_empty() {
            live_lines.push(format!(
                "  Draft response so far: {}",
                compact_single_line(&l.accumulated, 650)
            ));
        }
        sections.push(live_lines.join("\n"));
    }

    let user_prompt = truncate_chars(&sections.join("\n\n"), MAX_PROMPT_CHARS);
    (system_prompt, user_prompt)
}

#[derive(Debug, Deserialize)]
struct RawAiActivitySummary {
    headline: Option<String>,
    current_focus: Option<String>,
    #[serde(default)]
    steps: Vec<RawAiActivityStep>,
}

#[derive(Debug, Deserialize)]
struct RawAiActivityStep {
    phase: Option<String>,
    summary: Option<String>,
    status: Option<String>,
}

fn extract_json_object(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .map(|s| s.trim())
        .and_then(|s| s.strip_suffix("```"))
        .map(|s| s.trim())
        .unwrap_or(trimmed);

    let start = stripped.find('{')?;
    let end = stripped.rfind('}')?;
    if end <= start {
        return None;
    }
    Some(&stripped[start..=end])
}

fn normalize_step_status(raw: Option<&str>, task_status: OrchTaskStatus) -> String {
    match raw
        .map(str::trim)
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "done" | "completed" | "complete" => "done".to_string(),
        "in_progress" | "in-progress" | "running" | "working" | "active" => {
            if matches!(
                task_status,
                OrchTaskStatus::Running | OrchTaskStatus::Testing | OrchTaskStatus::Shipping
            ) {
                "in_progress".to_string()
            } else {
                "done".to_string()
            }
        }
        "blocked" | "waiting" | "pending" | "needs_input" => "blocked".to_string(),
        "failed" | "error" => "failed".to_string(),
        _ => "done".to_string(),
    }
}

fn clean_optional_line(raw: Option<String>, max_chars: usize) -> Option<String> {
    raw.map(|s| compact_single_line(&s, max_chars))
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("null") && !s.eq_ignore_ascii_case("none"))
}

pub fn parse_ai_activity_json(
    raw: &str,
    task: &OrchTask,
    source: &str,
    model: Option<String>,
    fingerprint: String,
    message_count: usize,
    tool_call_count: usize,
) -> Result<OrchActivitySummary, String> {
    let json_slice = extract_json_object(raw)
        .ok_or_else(|| "Model output did not contain a JSON object".to_string())?;
    let parsed: RawAiActivitySummary = serde_json::from_str(json_slice)
        .map_err(|e| format!("Failed to parse activity summary JSON: {e}"))?;

    let headline = clean_optional_line(parsed.headline, MAX_HEADLINE_CHARS)
        .ok_or_else(|| "Activity summary JSON missing headline".to_string())?;

    let mut steps = Vec::new();
    for raw_step in parsed.steps.into_iter().take(MAX_STEPS) {
        let Some(summary) = clean_optional_line(raw_step.summary, MAX_STEP_SUMMARY_CHARS) else {
            continue;
        };
        let phase = clean_optional_line(raw_step.phase, MAX_PHASE_CHARS)
            .unwrap_or_else(|| "Progress".to_string());
        let status = normalize_step_status(raw_step.status.as_deref(), task.status);
        steps.push(OrchActivityStep {
            phase,
            summary,
            status,
        });
    }

    if steps.is_empty() {
        return Err("Activity summary JSON contained no valid steps".to_string());
    }

    let current_focus = match task.status {
        OrchTaskStatus::Running
        | OrchTaskStatus::Paused
        | OrchTaskStatus::NeedsDecision
        | OrchTaskStatus::NeedsApproval => clean_optional_line(parsed.current_focus, MAX_FOCUS_CHARS),
        _ => None,
    };

    Ok(OrchActivitySummary {
        task_id: task.id.clone(),
        headline,
        current_focus,
        steps,
        source: source.to_string(),
        model,
        cached: false,
        fingerprint,
        message_count,
        tool_call_count,
        updated_at: now_rfc3339(),
    })
}

fn first_meaningful_sentence(raw: &str, max_chars: usize) -> Option<String> {
    for line in raw.lines() {
        let cleaned = line
            .trim()
            .trim_start_matches(['#', '-', '*', '>', ' '])
            .trim();
        if cleaned.is_empty() || cleaned.starts_with("```") {
            continue;
        }
        let compact = compact_single_line(cleaned, max_chars);
        if compact.len() >= 12 {
            return Some(compact);
        }
    }
    None
}

/// Clean plain-English deterministic fallback when Helium / AI CLI is unavailable or the thread
/// has just started with no dialogue yet. Groups raw tool calls into readable milestones instead
/// of dumping raw tool invocations.
pub fn build_deterministic_summary(
    task: &OrchTask,
    messages: &[OrchTaskMessage],
    decisions: &[OrchDecision],
    artifacts: &[OrchArtifact],
    live: Option<&LiveTaskTranscript>,
    fingerprint: String,
    message_count: usize,
    tool_call_count: usize,
) -> OrchActivitySummary {
    let mut all_tools: Vec<&ToolCallRecord> = Vec::new();
    let mut assistant_texts: Vec<&str> = Vec::new();
    let mut thought_texts: Vec<&str> = Vec::new();

    for msg in messages {
        for tc in &msg.tool_calls {
            all_tools.push(tc);
        }
        if msg.role == "assistant" {
            if !msg.content.trim().is_empty() {
                assistant_texts.push(msg.content.as_str());
            }
            for th in &msg.thoughts {
                if !th.trim().is_empty() {
                    thought_texts.push(th.as_str());
                }
            }
        }
    }

    if let Some(l) = live {
        for tc in &l.tool_calls {
            all_tools.push(tc);
        }
        if !l.accumulated.trim().is_empty() {
            assistant_texts.push(l.accumulated.as_str());
        }
        for th in &l.thoughts {
            if !th.trim().is_empty() {
                thought_texts.push(th.as_str());
            }
        }
    }

    let mut explore_count = 0usize;
    let mut edit_count = 0usize;
    let mut cmd_count = 0usize;
    let mut web_count = 0usize;
    for tc in &all_tools {
        match classify_tool_call(tc) {
            ToolCategory::Explore => explore_count += 1,
            ToolCategory::Edit => edit_count += 1,
            ToolCategory::Command => cmd_count += 1,
            ToolCategory::Web => web_count += 1,
            ToolCategory::Orchestrator | ToolCategory::Other => {}
        }
    }

    let mut steps: Vec<OrchActivityStep> = Vec::new();

    if explore_count > 0 || web_count > 0 {
        let mut parts = Vec::new();
        if explore_count > 0 {
            parts.push(format!(
                "inspected the codebase ({explore_count} {})",
                if explore_count == 1 {
                    "lookup"
                } else {
                    "lookups"
                }
            ));
        }
        if web_count > 0 {
            parts.push(format!(
                "checked external context ({web_count} {})",
                if web_count == 1 { "check" } else { "checks" }
            ));
        }
        steps.push(OrchActivityStep {
            phase: "Explored".to_string(),
            summary: format!("Gathered context and {}.", parts.join(" and ")),
            status: "done".to_string(),
        });
    }

    if edit_count > 0 {
        steps.push(OrchActivityStep {
            phase: "Built".to_string(),
            summary: format!(
                "Made {} code/file {}.",
                edit_count,
                if edit_count == 1 { "update" } else { "updates" }
            ),
            status: "done".to_string(),
        });
    }

    if cmd_count > 0 {
        steps.push(OrchActivityStep {
            phase: "Verified".to_string(),
            summary: format!(
                "Ran {} build, test, or inspection {}.",
                cmd_count,
                if cmd_count == 1 { "command" } else { "commands" }
            ),
            status: "done".to_string(),
        });
    }

    if !artifacts.is_empty() {
        let titles: Vec<String> = artifacts
            .iter()
            .take(3)
            .map(|a| compact_single_line(&a.title, 48))
            .collect();
        let extra = if artifacts.len() > 3 {
            format!(" (+{} more)", artifacts.len() - 3)
        } else {
            String::new()
        };
        steps.push(OrchActivityStep {
            phase: "Shared".to_string(),
            summary: format!("Published {}{extra}.", titles.join(", ")),
            status: "done".to_string(),
        });
    }

    for dec in decisions.iter().take(2) {
        let (phase, status, desc) = if dec.status == "pending" {
            (
                "Needs input",
                "blocked",
                format!("Waiting for your decision on \"{}\".", compact_single_line(&dec.title, 80)),
            )
        } else {
            (
                "Decided",
                "done",
                format!(
                    "Resolved \"{}\" and continued with your guidance.",
                    compact_single_line(&dec.title, 80)
                ),
            )
        };
        steps.push(OrchActivityStep {
            phase: phase.to_string(),
            summary: desc,
            status: status.to_string(),
        });
    }

    if let Some(last_assistant) = assistant_texts.last().and_then(|t| first_meaningful_sentence(t, MAX_STEP_SUMMARY_CHARS)) {
        let already_covered = steps.iter().any(|s| s.summary == last_assistant);
        if !already_covered {
            let phase = match task.status {
                OrchTaskStatus::Completed => "Wrapped up",
                OrchTaskStatus::Running => "Working",
                OrchTaskStatus::Testing => "Testing",
                OrchTaskStatus::ReadyToShip => "Ready to ship",
                OrchTaskStatus::Shipping => "Shipping",
                OrchTaskStatus::Failed => "Stopped",
                _ => "Update",
            };
            let status = match task.status {
                OrchTaskStatus::Running
                | OrchTaskStatus::Testing
                | OrchTaskStatus::Shipping => "in_progress",
                OrchTaskStatus::Failed => "failed",
                _ => "done",
            };
            steps.push(OrchActivityStep {
                phase: phase.to_string(),
                summary: last_assistant,
                status: status.to_string(),
            });
        }
    } else if steps.is_empty() {
        if let Some(last_thought) = thought_texts.last().and_then(|t| first_meaningful_sentence(t, MAX_STEP_SUMMARY_CHARS)) {
            steps.push(OrchActivityStep {
                phase: "Thinking".to_string(),
                summary: last_thought,
                status: if task.status == OrchTaskStatus::Running {
                    "in_progress".to_string()
                } else {
                    "done".to_string()
                },
            });
        }
    }

    if task.status == OrchTaskStatus::Failed {
        if let Some(ref err) = task.error {
            if !err.trim().is_empty() {
                steps.push(OrchActivityStep {
                    phase: "Failed".to_string(),
                    summary: compact_single_line(err, MAX_STEP_SUMMARY_CHARS),
                    status: "failed".to_string(),
                });
            }
        }
    }

    if steps.is_empty() {
        let (phase, summary, status) = match task.status {
            OrchTaskStatus::Queued => (
                "Queued",
                "Waiting to start work on this thread.".to_string(),
                "blocked",
            ),
            OrchTaskStatus::Running => (
                "Starting",
                "Reviewing the request and getting oriented.".to_string(),
                "in_progress",
            ),
            OrchTaskStatus::Paused => (
                "Paused",
                task.current_activity
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "Thread is paused and ready to resume.".to_string()),
                "blocked",
            ),
            OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval => (
                "Waiting",
                "Paused for your input before continuing.".to_string(),
                "blocked",
            ),
            OrchTaskStatus::Testing => (
                "Testing",
                "Running the final checks.".to_string(),
                "in_progress",
            ),
            OrchTaskStatus::ReadyToShip => (
                "Ready to ship",
                task.current_activity
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "Work is ready to merge.".to_string()),
                "done",
            ),
            OrchTaskStatus::Shipping => (
                "Shipping",
                "Merging the work.".to_string(),
                "in_progress",
            ),
            OrchTaskStatus::Completed => (
                "Completed",
                if !task.latest_summary.trim().is_empty() {
                    compact_single_line(&task.latest_summary, MAX_STEP_SUMMARY_CHARS)
                } else {
                    "Finished the requested work.".to_string()
                },
                "done",
            ),
            OrchTaskStatus::Cancelled => (
                "Cancelled",
                "Thread was cancelled before completing.".to_string(),
                "done",
            ),
            OrchTaskStatus::Failed => (
                "Failed",
                "Thread stopped with an error.".to_string(),
                "failed",
            ),
        };
        steps.push(OrchActivityStep {
            phase: phase.to_string(),
            summary,
            status: status.to_string(),
        });
    }

    let current_focus = match task.status {
        OrchTaskStatus::Running => live
            .map(|l| l.activity.as_str())
            .filter(|s| !s.trim().is_empty())
            .or(task.current_activity.as_deref())
            .map(|s| compact_single_line(s, MAX_FOCUS_CHARS))
            .filter(|s| !s.is_empty()),
        OrchTaskStatus::Paused => task
            .current_activity
            .as_deref()
            .map(|s| compact_single_line(s, MAX_FOCUS_CHARS))
            .filter(|s| !s.is_empty())
            .or_else(|| Some("Paused — ready to resume".to_string())),
        OrchTaskStatus::Queued | OrchTaskStatus::ReadyToShip => task
            .current_activity
            .as_deref()
            .map(|s| compact_single_line(s, MAX_FOCUS_CHARS))
            .filter(|s| !s.is_empty()),
        OrchTaskStatus::NeedsDecision => decisions
            .iter()
            .find(|d| d.status == "pending")
            .map(|d| format!("Waiting on decision: {}", compact_single_line(&d.title, 70)))
            .or_else(|| Some("Waiting for your decision".to_string())),
        OrchTaskStatus::NeedsApproval => Some("Waiting for your approval".to_string()),
        _ => None,
    };

    let headline = if !task.latest_summary.trim().is_empty() {
        compact_single_line(&task.latest_summary, MAX_HEADLINE_CHARS)
    } else if let Some(ref err) = task.error {
        if task.status == OrchTaskStatus::Failed && !err.trim().is_empty() {
            format!("Stopped with error: {}", compact_single_line(err, 120))
        } else {
            steps
                .last()
                .map(|s| compact_single_line(&s.summary, MAX_HEADLINE_CHARS))
                .unwrap_or_else(|| compact_single_line(&task.title, MAX_HEADLINE_CHARS))
        }
    } else if let Some(first_sent) = assistant_texts
        .last()
        .and_then(|t| first_meaningful_sentence(t, MAX_HEADLINE_CHARS))
    {
        first_sent
    } else if let Some(ref focus) = current_focus {
        focus.clone()
    } else {
        compact_single_line(&task.title, MAX_HEADLINE_CHARS)
    };

    OrchActivitySummary {
        task_id: task.id.clone(),
        headline,
        current_focus,
        steps: steps.into_iter().take(MAX_STEPS).collect(),
        source: "deterministic".to_string(),
        model: None,
        cached: false,
        fingerprint,
        message_count,
        tool_call_count,
        updated_at: now_rfc3339(),
    }
}

fn has_meaningful_activity(
    task: &OrchTask,
    messages: &[OrchTaskMessage],
    decisions: &[OrchDecision],
    artifacts: &[OrchArtifact],
    live: Option<&LiveTaskTranscript>,
) -> bool {
    if !task.latest_summary.trim().is_empty() || task.error.as_deref().is_some_and(|e| !e.trim().is_empty()) {
        return true;
    }
    if !decisions.is_empty() || !artifacts.is_empty() {
        return true;
    }
    if messages.iter().any(|m| {
        m.role == "assistant" || !m.thoughts.is_empty() || !m.tool_calls.is_empty()
    }) {
        return true;
    }
    if let Some(l) = live {
        if !l.accumulated.trim().is_empty() || !l.thoughts.is_empty() || !l.tool_calls.is_empty() {
            return true;
        }
    }
    false
}

#[cfg_attr(test, allow(dead_code))]
pub(crate) async fn run_helium_quick_prompt(
    workspace: &Path,
    system_prompt: &str,
    user_prompt: &str,
    settings: &AppSettings,
    timeout_secs: u64,
) -> Result<String, String> {
    let model =
        env_non_empty("ROGER_ACTIVITY_SUMMARY_MODEL").unwrap_or_else(|| "helium-low".to_string());
    run_antigravity_oneshot(
        workspace,
        system_prompt,
        user_prompt,
        &model,
        settings,
        timeout_secs,
    )
    .await
}

#[cfg_attr(test, allow(dead_code))]
pub(crate) async fn run_antigravity_oneshot(
    workspace: &Path,
    system_prompt: &str,
    user_prompt: &str,
    model: &str,
    settings: &AppSettings,
    timeout_secs: u64,
) -> Result<String, String> {
    if providers::resolve_antigravity_cli(settings).is_none() {
        return Err("Antigravity CLI not found".to_string());
    }
    let (tx, mut rx) = mpsc::channel::<Result<String, String>>(32);
    let working_dir = workspace.to_string_lossy().to_string();
    let sys = system_prompt.to_string();
    let prompt = user_prompt.to_string();
    let model_for_spawn = model.to_string();
    let mut settings_clone = settings.clone();
    settings_clone.execution_mode = "Off".to_string();
    settings_clone.antigravity_permission_mode = "default".to_string();
    settings_clone.antigravity_minimal_customizations = true;

    let mut driver = tokio::spawn(async move {
        providers::stream_antigravity_acp_with_session(
            &sys,
            &prompt,
            Some(&model_for_spawn),
            Some(&working_dir),
            &[],
            &settings_clone,
            None,
            &tx,
        )
        .await
    });

    let timed = tokio::time::timeout(Duration::from_secs(timeout_secs.max(1)), async {
        let mut out = String::new();
        while let Some(item) = rx.recv().await {
            match item {
                Ok(chunk) => out.push_str(&chunk),
                Err(e) => return Err(e),
            }
        }
        match (&mut driver).await {
            Ok(Ok(())) => Ok(out),
            Ok(Err(e)) => {
                if out.trim().is_empty() {
                    Err(e)
                } else {
                    Ok(out)
                }
            }
            Err(e) => Err(format!("Antigravity prompt join error: {e}")),
        }
    })
    .await;

    let collected = match timed {
        Ok(res) => res?,
        Err(_) => {
            driver.abort();
            return Err(format!("Antigravity prompt timed out after {timeout_secs}s"));
        }
    };

    let trimmed = collected.trim().to_string();
    if trimmed.is_empty() {
        Err("Antigravity returned empty response".to_string())
    } else {
        Ok(trimmed)
    }
}

#[cfg_attr(test, allow(dead_code))]
async fn run_helium_oneshot(
    workspace: &Path,
    system_prompt: &str,
    user_prompt: &str,
    settings: &AppSettings,
) -> Result<(String, String), String> {
    if providers::resolve_antigravity_cli(settings).is_none() {
        return Err("Antigravity CLI not found".to_string());
    }
    let desired_model =
        env_non_empty("ROGER_ACTIVITY_SUMMARY_MODEL").unwrap_or_else(|| "helium-low".to_string());
    let (tx, mut rx) = mpsc::channel::<Result<String, String>>(64);
    let working_dir = workspace.to_string_lossy().to_string();
    let sys = system_prompt.to_string();
    let prompt = user_prompt.to_string();
    let model_for_spawn = desired_model.clone();
    let mut settings_clone = settings.clone();
    settings_clone.execution_mode = "Off".to_string();
    settings_clone.antigravity_permission_mode = "default".to_string();
    settings_clone.antigravity_minimal_customizations = true;

    let mut driver = tokio::spawn(async move {
        providers::stream_antigravity_acp_with_session(
            &sys,
            &prompt,
            Some(&model_for_spawn),
            Some(&working_dir),
            &[],
            &settings_clone,
            None,
            &tx,
        )
        .await
    });

    let timed = tokio::time::timeout(Duration::from_secs(ACTIVITY_SUMMARY_TIMEOUT_SECS), async {
        let mut out = String::new();
        while let Some(item) = rx.recv().await {
            match item {
                Ok(chunk) => out.push_str(&chunk),
                Err(e) => return Err(e),
            }
        }
        match (&mut driver).await {
            Ok(Ok(())) => Ok(out),
            Ok(Err(e)) => {
                if out.trim().is_empty() {
                    Err(e)
                } else {
                    Ok(out)
                }
            }
            Err(e) => Err(format!("Helium summarizer task join error: {e}")),
        }
    })
    .await;

    let collected = match timed {
        Ok(res) => res?,
        Err(_) => {
            driver.abort();
            return Err(format!(
                "Helium activity summary timed out after {ACTIVITY_SUMMARY_TIMEOUT_SECS}s"
            ));
        }
    };

    let trimmed = collected.trim().to_string();
    if trimmed.is_empty() {
        Err("Helium returned empty activity summary".to_string())
    } else {
        Ok((trimmed, "Gemini 4 Helium".to_string()))
    }
}

#[cfg_attr(test, allow(dead_code))]
async fn call_gemini_flash_api(
    api_key: &str,
    system_prompt: &str,
    prompt: &str,
) -> Option<(String, String)> {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(ACTIVITY_SUMMARY_TIMEOUT_SECS))
        .build()
        .ok()?;
    let model = env_non_empty("ROGER_ACTIVITY_GEMINI_MODEL")
        .unwrap_or_else(|| "gemini-2.5-flash".to_string());
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent"
    );
    let body = json!({
        "systemInstruction": { "parts": [{ "text": system_prompt }] },
        "contents": [{ "role": "user", "parts": [{ "text": prompt }] }],
        "generationConfig": {
            "temperature": 0.2,
            "maxOutputTokens": 600,
            "responseMimeType": "application/json"
        }
    });
    let resp = http
        .post(&url)
        .header("x-goog-api-key", api_key)
        .json(&body)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val: serde_json::Value = resp.json().await.ok()?;
    let text = val
        .pointer("/candidates/0/content/parts/0/text")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    Some((text, model))
}

#[cfg_attr(test, allow(dead_code))]
pub(crate) async fn run_claude_oneshot(
    bin: &Path,
    workspace: &Path,
    system_prompt: &str,
    prompt: &str,
    extra_args: &[String],
    timeout: Duration,
) -> Result<String, String> {
    let mut cmd = Command::new(bin);
    strip_integration_credentials(cmd.as_std_mut());
    cmd.env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN");
    cmd.args([
        "-p",
        "--output-format",
        "text",
        "--no-session-persistence",
        "--tools",
        "",
        "--max-turns",
        "1",
        "--system-prompt",
        system_prompt,
    ])
    .args(extra_args)
    .current_dir(workspace)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn claude CLI: {e}"))?;
    let stdin_opt = child.stdin.take();
    let prompt_bytes = prompt.as_bytes().to_vec();

    let output = tokio::time::timeout(timeout, async move {
        let write_fut = async {
            if let Some(mut stdin) = stdin_opt {
                let res = stdin.write_all(&prompt_bytes).await;
                let _ = stdin.shutdown().await;
                res.map_err(|e| format!("Failed to write prompt to claude stdin: {e}"))
            } else {
                Ok(())
            }
        };
        let wait_fut = async {
            child
                .wait_with_output()
                .await
                .map_err(|e| format!("Claude CLI wait failed: {e}"))
        };
        let (write_res, wait_res) = tokio::join!(write_fut, wait_fut);
        match wait_res {
            Ok(out) => {
                if let Err(e) = write_res {
                    if out.status.success() {
                        Ok(out)
                    } else {
                        Err(e)
                    }
                } else {
                    Ok(out)
                }
            }
            Err(e) => Err(e),
        }
    })
    .await
    .map_err(|_| format!("Claude CLI timed out after {}s", timeout.as_secs()))??;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("Claude CLI exited with {}", output.status)
        } else {
            stderr
        });
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        Err("Claude CLI returned empty response".to_string())
    } else {
        Ok(text)
    }
}

#[cfg_attr(test, allow(dead_code))]
pub(crate) async fn run_fast_summarizer(
    workspace: &Path,
    system_prompt: &str,
    user_prompt: &str,
    settings: &AppSettings,
) -> Option<(String, &'static str, String)> {
    // 1. Primary: Helium via local Antigravity CLI (`agy acp`)
    if providers::resolve_antigravity_cli(settings).is_some() {
        match run_helium_oneshot(workspace, system_prompt, user_prompt, settings).await {
            Ok((raw, model_label)) => return Some((raw, "helium", model_label)),
            Err(err) => {
                eprintln!("[activity_summary] Helium summary failed ({err}); checking fallbacks");
            }
        }
    }

    // 2. Fallback: Direct Gemini Flash API key if configured
    if let Some(key) = env_non_empty("GEMINI_API_KEY") {
        if let Some((raw, model_label)) =
            call_gemini_flash_api(&key, system_prompt, user_prompt).await
        {
            return Some((raw, "gemini_flash", model_label));
        }
    }

    // 3. Fallback: Local Claude CLI with Haiku
    if let Some(bin) = providers::resolve_claude_cli(settings) {
        let haiku = ["--model".to_string(), "haiku".to_string()];
        if let Ok(raw) = run_claude_oneshot(
            &bin,
            workspace,
            system_prompt,
            user_prompt,
            &haiku,
            Duration::from_secs(ACTIVITY_SUMMARY_TIMEOUT_SECS),
        )
        .await
        {
            return Some((raw, "claude_haiku", "Claude Haiku".to_string()));
        }
    }

    None
}

/// Fetches a cached plain-English activity breakdown for an Orchestrator thread, or generates
/// a fresh one via Helium (with deterministic fallback) and caches it in SQLite by fingerprint.
pub async fn get_or_generate_activity_summary(
    state: &AppState,
    task_id: &str,
    force_refresh: bool,
) -> Result<Option<OrchActivitySummary>, String> {
    if store::get_task(&state.db, task_id)?.is_none() {
        return Ok(None);
    }

    let task_lock = state.orchestrator.summary_lock_for(task_id).await;
    let _guard = task_lock.lock().await;

    // Re-read task after acquiring per-task single-flight lock so we see latest state.
    let Some(task) = store::get_task(&state.db, task_id)? else {
        return Ok(None);
    };
    let messages = store::list_task_messages(&state.db, task_id).unwrap_or_default();
    let decisions = store::list_decisions(&state.db, Some(task_id)).unwrap_or_default();
    let artifacts = store::list_artifacts(&state.db, Some(task_id)).unwrap_or_default();
    let live = state.orchestrator.get_live_transcript(task_id).await;

    let fingerprint =
        compute_activity_fingerprint(&task, &messages, &decisions, &artifacts, live.as_ref());

    if !force_refresh {
        if let Ok(Some(cached)) =
            store::get_cached_activity_summary(&state.db, task_id, &fingerprint)
        {
            return Ok(Some(cached));
        }
    }

    let message_count = messages.len() + usize::from(live.is_some());
    let tool_call_count = messages.iter().map(|m| m.tool_calls.len()).sum::<usize>()
        + live.as_ref().map(|l| l.tool_calls.len()).unwrap_or(0);

    let summary = if !has_meaningful_activity(&task, &messages, &decisions, &artifacts, live.as_ref())
        || env_flag_enabled("ROGER_ACTIVITY_SUMMARY_DISABLE_AI")
    {
        build_deterministic_summary(
            &task,
            &messages,
            &decisions,
            &artifacts,
            live.as_ref(),
            fingerprint,
            message_count,
            tool_call_count,
        )
    } else {
        let settings = state.db.get_settings().unwrap_or_default();
        let workspace = resolve_task_workspace(state, &task, &settings);
        let (sys_prompt, user_prompt) =
            build_summarizer_prompts(&task, &messages, &decisions, &artifacts, live.as_ref());

        let ai_result = run_summarizer_with_test_support(
            state,
            &task,
            &workspace,
            &sys_prompt,
            &user_prompt,
            &settings,
        )
        .await;

        match ai_result {
            Some((raw, source, model_label)) => match parse_ai_activity_json(
                &raw,
                &task,
                source,
                Some(model_label),
                fingerprint.clone(),
                message_count,
                tool_call_count,
            ) {
                Ok(parsed) => parsed,
                Err(parse_err) => {
                    eprintln!(
                        "[activity_summary] AI JSON validation failed ({parse_err}); using deterministic fallback"
                    );
                    build_deterministic_summary(
                        &task,
                        &messages,
                        &decisions,
                        &artifacts,
                        live.as_ref(),
                        fingerprint,
                        message_count,
                        tool_call_count,
                    )
                }
            },
            None => build_deterministic_summary(
                &task,
                &messages,
                &decisions,
                &artifacts,
                live.as_ref(),
                fingerprint,
                message_count,
                tool_call_count,
            ),
        }
    };

    let _ = store::upsert_cached_activity_summary(&state.db, &summary);
    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskActivitySummaryUpdated {
            summary: summary.clone(),
        },
    );
    Ok(Some(summary))
}

async fn run_summarizer_with_test_support(
    state: &AppState,
    task: &OrchTask,
    workspace: &Path,
    sys_prompt: &str,
    user_prompt: &str,
    settings: &AppSettings,
) -> Option<(String, &'static str, String)> {
    #[cfg(test)]
    {
        let hook = state.orchestrator.summary_test_hook.lock().await.clone();
        if let Some(hook) = hook {
            return hook(task.clone(), sys_prompt.to_string(), user_prompt.to_string()).await;
        }
        // In unit tests without an explicit test hook, never invoke real host CLIs or network APIs.
        let _ = (workspace, settings);
        return None;
    }
    #[cfg(not(test))]
    {
        let _ = (state, task);
        run_fast_summarizer(workspace, sys_prompt, user_prompt, settings).await
    }
}

/// Returns true when a running thread has accumulated enough meaningful progress
/// (e.g., first few tool calls, a completed tool call, thoughts, or assistant text)
/// to justify a proactive mid-turn summary refresh.
pub(crate) fn has_running_milestone_activity(
    task: &OrchTask,
    messages: &[OrchTaskMessage],
    decisions: &[OrchDecision],
    artifacts: &[OrchArtifact],
    live: Option<&LiveTaskTranscript>,
) -> bool {
    if !decisions.is_empty()
        || !artifacts.is_empty()
        || !task.latest_summary.trim().is_empty()
        || messages.iter().any(|m| m.role == "assistant")
    {
        return true;
    }
    let Some(l) = live else {
        return false;
    };
    if l.tool_calls.len() >= 2
        || l.thoughts.len() >= 2
        || l.accumulated.trim().chars().count() >= 180
    {
        return true;
    }
    l.tool_calls.iter().any(|tc| {
        matches!(
            tc.status.trim().to_ascii_lowercase().as_str(),
            "completed" | "done" | "failed" | "error"
        )
    })
}

/// Non-blocking fire-and-forget entry point to proactively pre-warm or refresh a thread's
/// Activity Summary in the background. Safe to call from worker loops, MCP tools, or event
/// publishers: deduplicates in-flight runs per `task_id`, throttles running milestones with
/// debounce/cooldown, and immediately refreshes settled turns when the fingerprint is stale.
pub fn schedule_background_refresh(
    state: &AppState,
    task_id: impl Into<String>,
    priority: SummaryRefreshPriority,
) {
    if env_flag_enabled("ROGER_ACTIVITY_SUMMARY_DISABLE_BACKGROUND") {
        return;
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let state = state.clone();
    let task_id = task_id.into();
    if task_id.trim().is_empty() {
        return;
    }
    handle.spawn(async move {
        schedule_background_refresh_inner(state, task_id, priority).await;
    });
}

async fn schedule_background_refresh_inner(
    state: AppState,
    task_id: String,
    priority: SummaryRefreshPriority,
) {
    let config = *state.orchestrator.summary_config.lock().await;
    let action = {
        let mut guard = state.orchestrator.summary_scheduler.lock().await;
        let entry = guard.entry(task_id.clone()).or_default();

        if entry.in_flight {
            entry.pending_priority = Some(SummaryRefreshPriority::merge(
                entry.pending_priority,
                priority,
            ));
            return;
        }

        match priority {
            SummaryRefreshPriority::Immediate => {
                // Cancel any sleeping milestone timer logically and run immediately.
                entry.timer_seq = None;
                entry.pending_priority = None;
                entry.in_flight = true;
                ScheduledAction::RunNow(SummaryRefreshPriority::Immediate)
            }
            SummaryRefreshPriority::Milestone => {
                if entry.timer_seq.is_some() {
                    entry.pending_priority = Some(SummaryRefreshPriority::merge(
                        entry.pending_priority,
                        SummaryRefreshPriority::Milestone,
                    ));
                    return;
                }
                let cooldown_rem = entry
                    .last_run_at
                    .map(|t| config.milestone_cooldown.saturating_sub(t.elapsed()))
                    .unwrap_or(Duration::ZERO);
                let delay = cooldown_rem.max(config.milestone_debounce);
                if delay.is_zero() {
                    entry.pending_priority = None;
                    entry.in_flight = true;
                    ScheduledAction::RunNow(SummaryRefreshPriority::Milestone)
                } else {
                    entry.next_seq = entry.next_seq.wrapping_add(1);
                    let seq = entry.next_seq;
                    entry.timer_seq = Some(seq);
                    entry.pending_priority = Some(SummaryRefreshPriority::Milestone);
                    ScheduledAction::SleepThenRun { seq, delay }
                }
            }
        }
    };

    match action {
        ScheduledAction::RunNow(prio) => {
            execute_background_refresh_loop(state, task_id, prio).await;
        }
        ScheduledAction::SleepThenRun { seq, delay } => {
            spawn_delayed_milestone_runner(state, task_id, seq, delay);
        }
    }
}

enum ScheduledAction {
    RunNow(SummaryRefreshPriority),
    SleepThenRun { seq: u64, delay: Duration },
}

fn spawn_delayed_milestone_runner(state: AppState, task_id: String, seq: u64, delay: Duration) {
    tokio::spawn(async move {
        tokio::time::sleep(delay).await;
        let prio = {
            let mut guard = state.orchestrator.summary_scheduler.lock().await;
            let Some(entry) = guard.get_mut(&task_id) else {
                return;
            };
            if entry.timer_seq != Some(seq) || entry.in_flight {
                return;
            }
            entry.timer_seq = None;
            entry.in_flight = true;
            entry
                .pending_priority
                .take()
                .unwrap_or(SummaryRefreshPriority::Milestone)
        };
        execute_background_refresh_loop(state, task_id, prio).await;
    });
}

struct InFlightGuard {
    state: AppState,
    task_id: String,
    active: bool,
}

impl InFlightGuard {
    fn new(state: AppState, task_id: String) -> Self {
        Self {
            state,
            task_id,
            active: true,
        }
    }

    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        if let Ok(mut guard) = self.state.orchestrator.summary_scheduler.try_lock() {
            if let Some(entry) = guard.get_mut(&self.task_id) {
                entry.in_flight = false;
            }
            return;
        }
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let scheduler = self.state.orchestrator.summary_scheduler.clone();
            let task_id = self.task_id.clone();
            handle.spawn(async move {
                let mut guard = scheduler.lock().await;
                if let Some(entry) = guard.get_mut(&task_id) {
                    entry.in_flight = false;
                }
            });
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BackgroundRefreshOutcome {
    Generated,
    Skipped,
    TaskMissing,
}

async fn run_single_background_refresh(
    state: &AppState,
    task_id: &str,
    priority: SummaryRefreshPriority,
) -> BackgroundRefreshOutcome {
    let task = match store::get_task(&state.db, task_id) {
        Ok(Some(t)) => t,
        Ok(None) => return BackgroundRefreshOutcome::TaskMissing,
        Err(err) => {
            eprintln!("[activity_summary] background lookup failed for {task_id}: {err}");
            return BackgroundRefreshOutcome::Skipped;
        }
    };

    let messages = store::list_task_messages(&state.db, task_id).unwrap_or_default();
    let decisions = store::list_decisions(&state.db, Some(task_id)).unwrap_or_default();
    let artifacts = store::list_artifacts(&state.db, Some(task_id)).unwrap_or_default();
    let live = state.orchestrator.get_live_transcript(task_id).await;

    if priority == SummaryRefreshPriority::Milestone
        && task.status == OrchTaskStatus::Running
        && !has_running_milestone_activity(&task, &messages, &decisions, &artifacts, live.as_ref())
    {
        return BackgroundRefreshOutcome::Skipped;
    }

    let fingerprint =
        compute_activity_fingerprint(&task, &messages, &decisions, &artifacts, live.as_ref());
    if store::has_cached_activity_summary(&state.db, task_id, &fingerprint).unwrap_or(false) {
        return BackgroundRefreshOutcome::Skipped;
    }

    let Ok(_permit) = state.orchestrator.summary_semaphore.clone().acquire_owned().await else {
        return BackgroundRefreshOutcome::Skipped;
    };

    match get_or_generate_activity_summary(state, task_id, false).await {
        Ok(Some(summary)) => {
            if summary.cached {
                BackgroundRefreshOutcome::Skipped
            } else {
                BackgroundRefreshOutcome::Generated
            }
        }
        Ok(None) => BackgroundRefreshOutcome::TaskMissing,
        Err(err) => {
            eprintln!("[activity_summary] background summary failed for {task_id}: {err}");
            BackgroundRefreshOutcome::Skipped
        }
    }
}

async fn execute_background_refresh_loop(
    state: AppState,
    task_id: String,
    initial_priority: SummaryRefreshPriority,
) {
    let mut guard_drop = InFlightGuard::new(state.clone(), task_id.clone());
    let mut current_priority = initial_priority;

    loop {
        let outcome = run_single_background_refresh(&state, &task_id, current_priority).await;
        let config = *state.orchestrator.summary_config.lock().await;

        let next_step = {
            let mut guard = state.orchestrator.summary_scheduler.lock().await;
            if outcome == BackgroundRefreshOutcome::TaskMissing {
                guard.remove(&task_id);
                guard_drop.disarm();
                return;
            }
            let entry = guard.entry(task_id.clone()).or_default();
            match outcome {
                BackgroundRefreshOutcome::Generated => {
                    entry.background_runs += 1;
                    entry.last_run_at = Some(Instant::now());
                }
                BackgroundRefreshOutcome::Skipped => {
                    entry.background_skips += 1;
                }
                BackgroundRefreshOutcome::TaskMissing => unreachable!(),
            }

            match entry.pending_priority.take() {
                Some(SummaryRefreshPriority::Immediate) => {
                    LoopContinuation::RunNow(SummaryRefreshPriority::Immediate)
                }
                Some(SummaryRefreshPriority::Milestone) => {
                    let cooldown_rem = entry
                        .last_run_at
                        .map(|t| config.milestone_cooldown.saturating_sub(t.elapsed()))
                        .unwrap_or(Duration::ZERO);
                    let delay = cooldown_rem.max(config.milestone_debounce);
                    if delay.is_zero() {
                        LoopContinuation::RunNow(SummaryRefreshPriority::Milestone)
                    } else {
                        entry.next_seq = entry.next_seq.wrapping_add(1);
                        let seq = entry.next_seq;
                        entry.timer_seq = Some(seq);
                        entry.pending_priority = Some(SummaryRefreshPriority::Milestone);
                        entry.in_flight = false;
                        guard_drop.disarm();
                        LoopContinuation::SleepThenRun { seq, delay }
                    }
                }
                None => {
                    entry.in_flight = false;
                    guard_drop.disarm();
                    LoopContinuation::Done
                }
            }
        };

        match next_step {
            LoopContinuation::RunNow(prio) => {
                current_priority = prio;
            }
            LoopContinuation::SleepThenRun { seq, delay } => {
                spawn_delayed_milestone_runner(state, task_id, seq, delay);
                return;
            }
            LoopContinuation::Done => {
                return;
            }
        }
    }
}

enum LoopContinuation {
    RunNow(SummaryRefreshPriority),
    SleepThenRun { seq: u64, delay: Duration },
    Done,
}
