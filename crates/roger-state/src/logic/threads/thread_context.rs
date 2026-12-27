use super::crew::{CrewBot, CrewIdentity, CrewPalette};
use super::status_ref_text::strip_status_refs;
use super::text::{collapse_whitespace, non_empty, strip_prefix_ci, utf16_len, utf16_prefix};
use super::thread_blocking::is_thread_blocked;
use super::thread_status::describe_thread_status;
use super::time::to_iso;
use roger_protocol::{
    AttachedContextItem, ChatMessage, OrchTask, OrchTaskStatus, StatusRefTone, ToolCallRecord,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, Default)]
pub struct ThreadContextOptions<'a> {
    pub project_name: Option<&'a str>,
    pub crew_identity: Option<CrewIdentity>,
    pub pending_decisions: Option<u64>,
    pub artifact_count: Option<u64>,
    pub live_activity: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThreadPreview {
    pub task_id: String,
    pub title: String,
    pub status: OrchTaskStatus,
    pub status_label: &'static str,
    pub status_tone: StatusRefTone,
    pub accent: String,
    pub bot: Option<CrewBot>,
    pub palette: Option<CrewPalette>,
    pub project_name: Option<String>,
    pub branch: Option<String>,
    pub base_branch: Option<String>,
    pub live_activity: Option<String>,
    pub latest_summary: Option<String>,
    pub error: Option<String>,
    pub goal: Option<String>,
    pub pending_decisions: u64,
    pub artifact_count: u64,
    pub merge_queued: bool,
    pub updated_at: Option<String>,
    pub exists_live: bool,
}

fn clip_text(text: &str, max: usize) -> Option<String> {
    let cleaned = collapse_whitespace(text);
    if cleaned.is_empty() {
        None
    } else if utf16_len(&cleaned) <= max {
        Some(cleaned)
    } else {
        Some(format!("{}…", utf16_prefix(&cleaned, max - 1).trim_end()))
    }
}

/// why: status links are reduced to the name before anything is cut.
fn compact_text(text: Option<&str>, max: usize) -> Option<String> {
    clip_text(&strip_status_refs(text?), max)
}

pub fn format_thread_status_label(
    status: OrchTaskStatus,
    merge_queued: bool,
    work_stage: &str,
    resolving_conflicts: bool,
) -> &'static str {
    let is_running = status == OrchTaskStatus::Running;
    if resolving_conflicts && is_running {
        return "Resolving conflicts";
    }
    if merge_queued && !matches!(status, OrchTaskStatus::Testing | OrchTaskStatus::Shipping) {
        return "Merge queued";
    }
    match work_stage {
        _ if !is_running => status.label(),
        "research" => "Research",
        "planning" => "Planning",
        _ => "Building",
    }
}

pub fn resolve_thread_status_tone(
    status: OrchTaskStatus,
    pending_decisions: u64,
    merge_queued: bool,
) -> StatusRefTone {
    match status {
        _ if pending_decisions > 0 => StatusRefTone::Warn,
        OrchTaskStatus::NeedsDecision
        | OrchTaskStatus::NeedsApproval
        | OrchTaskStatus::Paused
        | OrchTaskStatus::ReadyToShip => StatusRefTone::Warn,
        _ if merge_queued || status.is_live() => StatusRefTone::Live,
        OrchTaskStatus::Completed => StatusRefTone::Done,
        OrchTaskStatus::Failed => StatusRefTone::Fail,
        _ => StatusRefTone::Muted,
    }
}

pub fn resolve_thread_accent(
    status: OrchTaskStatus,
    crew_accent: Option<&str>,
    pending_decisions: u64,
    merge_queued: bool,
) -> &str {
    let tone = resolve_thread_status_tone(status, pending_decisions, merge_queued);
    let is_live = tone == StatusRefTone::Live;
    match non_empty(crew_accent) {
        Some(accent) if is_live || status == OrchTaskStatus::Running => accent,
        _ if merge_queued && is_live => "#8c95ee",
        _ => match tone {
            StatusRefTone::Live | StatusRefTone::Done => "#3fb950",
            StatusRefTone::Warn => "#f59e0b",
            StatusRefTone::Fail => "#f87171",
            StatusRefTone::Muted | StatusRefTone::Unknown => "#94a3b8",
        },
    }
}

pub fn build_thread_context_item(
    task: &OrchTask,
    opts: &ThreadContextOptions,
) -> AttachedContextItem {
    let pending_decisions = opts.pending_decisions.unwrap_or(0);
    let activity = opts
        .live_activity
        .filter(|text| !text.is_empty())
        .or(task.current_activity.as_deref());
    let live_activity = compact_text(activity, 180);
    let latest_summary = compact_text(Some(&task.latest_summary), 280);
    let error = compact_text(task.error.as_deref(), 240);
    let goal = compact_text(Some(&task.goal), 220);
    let project_name = non_empty(opts.project_name);
    let accent = resolve_thread_accent(
        task.status,
        opts.crew_identity.map(CrewIdentity::accent),
        pending_decisions,
        task.merge_queued,
    );

    let subtitle = [
        Some(describe_thread_status(task).label),
        project_name,
        non_empty(task.branch.as_deref()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");

    let shows_activity = task.status.is_live()
        || matches!(
            task.status,
            OrchTaskStatus::Paused | OrchTaskStatus::ReadyToShip
        );
    let detail = live_activity
        .clone()
        .filter(|_| shows_activity)
        .or_else(|| {
            error
                .as_ref()
                .filter(|_| task.status == OrchTaskStatus::Failed)
                .map(|error| format!("Error: {error}"))
        })
        .or_else(|| latest_summary.clone())
        .or_else(|| goal.clone());
    let snippet = match detail {
        Some(detail) => format!("{subtitle} — {detail}"),
        None => subtitle.clone(),
    };

    let work_stage = Some(&task.work_stage).filter(|stage| !stage.is_empty());
    let updated_at = [&task.updated_at, &task.created_at]
        .into_iter()
        .find(|at| !at.is_empty());
    let metadata = json!({
        "task_id": task.id,
        "status": task.status,
        "work_stage": work_stage,
        "branch": task.branch,
        "base_branch": task.base_branch,
        "project_id": task.project_id,
        "project_name": project_name,
        "bot_id": opts.crew_identity.map(|crew| crew.bot.id()),
        "bot_name": opts.crew_identity.map(|crew| crew.bot.name()),
        "palette_id": opts.crew_identity.map(|crew| crew.palette.id()),
        "accent": accent,
        "pending_decisions": pending_decisions,
        "artifact_count": opts.artifact_count.unwrap_or(0),
        "latest_summary": latest_summary,
        "current_activity": live_activity,
        "error": error,
        "goal": goal,
        "merge_queued": task.merge_queued,
        "updated_at": updated_at,
    });

    AttachedContextItem {
        id: format!("thread:{}", task.id),
        kind: "thread".into(),
        ref_id: task.id.clone(),
        title: task.title.clone(),
        subtitle,
        snippet,
        metadata: Some(metadata),
        ..Default::default()
    }
}

pub fn extract_thread_preview(
    item: &AttachedContextItem,
    live_task: Option<&OrchTask>,
    live: &ThreadContextOptions,
) -> ThreadPreview {
    let meta = |key: &str| item.metadata.as_ref().and_then(|meta| meta.get(key));
    let meta_text = |key: &str| non_empty(meta(key).and_then(Value::as_str));
    let meta_count = |key: &str| {
        meta(key)
            .and_then(Value::as_f64)
            .map_or(0, |count| count.max(0.0) as u64)
    };

    let status = match live_task {
        Some(task) => task.status,
        None => meta("status")
            .and_then(|status| serde_json::from_value(status.clone()).ok())
            .unwrap_or_default(),
    };
    let merge_queued = match live_task {
        Some(task) => task.merge_queued,
        None => meta("merge_queued").and_then(Value::as_bool) == Some(true),
    };
    let pending_decisions = live
        .pending_decisions
        .unwrap_or_else(|| meta_count("pending_decisions"));

    let meta_accent = meta_text("accent");
    let (bot, palette) = match live.crew_identity {
        Some(crew) => (Some(crew.bot), Some(crew.palette)),
        None => {
            let bot = meta_text("bot_id").and_then(CrewBot::from_id);
            let palette = bot.and_then(|_| {
                meta_text("palette_id")
                    .and_then(CrewPalette::from_id)
                    .or_else(|| CrewPalette::from_accent(meta_accent?))
            });
            (bot, palette)
        }
    };
    let accent = resolve_thread_accent(
        status,
        live.crew_identity.map(CrewIdentity::accent).or(meta_accent),
        pending_decisions,
        merge_queued,
    );

    let (status_label, mut status_tone) = match live_task {
        Some(task) => {
            let described = describe_thread_status(task);
            (described.label, described.tone)
        }
        None => (
            format_thread_status_label(
                status,
                merge_queued,
                meta_text("work_stage").unwrap_or_default(),
                false,
            ),
            resolve_thread_status_tone(status, pending_decisions, merge_queued),
        ),
    };
    // why: a blocked thread's decisions cannot be answered yet, so they ask for nothing.
    if pending_decisions > 0 && live_task.is_some_and(|task| !is_thread_blocked(task)) {
        status_tone = StatusRefTone::Warn;
    }

    let branch_of = |live: fn(&OrchTask) -> Option<&str>, key: &str| match live_task {
        Some(task) => non_empty(live(task)).map(str::to_owned),
        None => meta_text(key).map(str::to_owned),
    };
    let is_running = status == OrchTaskStatus::Running;
    ThreadPreview {
        task_id: live_task
            .map(|task| task.id.as_str())
            .or_else(|| meta_text("task_id"))
            .unwrap_or(&item.ref_id)
            .to_owned(),
        title: live_task
            .map(|task| &task.title)
            .filter(|title| !title.is_empty())
            .unwrap_or(&item.title)
            .clone(),
        status,
        status_label,
        status_tone,
        accent: accent.to_owned(),
        bot: bot.filter(|_| is_running),
        palette: palette.filter(|_| is_running),
        project_name: non_empty(live.project_name)
            .or_else(|| meta_text("project_name"))
            .map(str::to_owned),
        branch: branch_of(|task| task.branch.as_deref(), "branch"),
        base_branch: branch_of(|task| task.base_branch.as_deref(), "base_branch"),
        live_activity: compact_text(
            live.live_activity
                .or_else(|| live_task?.current_activity.as_deref())
                .or_else(|| meta_text("current_activity")),
            220,
        ),
        latest_summary: compact_text(
            live_task
                .map(|task| task.latest_summary.as_str())
                .filter(|summary| !summary.is_empty())
                .or_else(|| meta_text("latest_summary")),
            360,
        ),
        error: compact_text(
            live_task
                .and_then(|task| task.error.as_deref())
                .or_else(|| meta_text("error")),
            280,
        ),
        goal: compact_text(
            live_task
                .map(|task| task.goal.as_str())
                .or_else(|| meta_text("goal")),
            260,
        ),
        pending_decisions,
        artifact_count: live
            .artifact_count
            .unwrap_or_else(|| meta_count("artifact_count")),
        merge_queued,
        updated_at: live_task
            .map(|task| task.updated_at.as_str())
            .or_else(|| meta_text("updated_at"))
            .map(str::to_owned),
        exists_live: live_task.is_some(),
    }
}

pub fn find_turn_reply<'a>(
    messages: &'a [ChatMessage],
    user_message_id: Option<&str>,
) -> Option<&'a ChatMessage> {
    let question_id = user_message_id?;
    let start = messages
        .iter()
        .position(|message| message.id == question_id)?;
    messages[start + 1..]
        .iter()
        .take_while(|message| message.role != "user")
        .filter(|message| {
            message.role == "assistant"
                && !message.hidden
                && (!message.content.trim().is_empty()
                    || has_dispatch_tool_call(&message.tool_calls))
        })
        .last()
}

const ECHO_MAX_CHARS: usize = 120;

pub fn first_echo_line(content: &str) -> Option<String> {
    let content = strip_status_refs(content);
    let line = content
        .lines()
        .map(|line| {
            line.trim_start_matches(|c: char| c.is_whitespace() || "#>*-".contains(c))
                .trim_end()
        })
        .find(|line| !line.is_empty())?;
    Some(if utf16_len(line) > ECHO_MAX_CHARS {
        format!("{}…", utf16_prefix(line, ECHO_MAX_CHARS - 1))
    } else {
        line.to_owned()
    })
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyTurnEntry {
    pub id: String,
    pub prompt_text: String,
    pub reply_content: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub created_at: Option<String>,
    #[serde(default)]
    pub attached_threads: Vec<AttachedContextItem>,
    /// why: cards saved before replies could carry artifacts lack this field.
    #[serde(default)]
    pub artifact_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyCard {
    pub id: String,
    pub turns: Vec<ReplyTurnEntry>,
    #[serde(default)]
    pub attached_threads: Vec<AttachedContextItem>,
    #[serde(default)]
    pub latest_message_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingReplyTurn {
    pub id: String,
    /// why: None until the backend saves the question, and only then can a reply be matched to it.
    pub user_message_id: Option<String>,
    pub target_reply_card_id: Option<String>,
    pub submitted_at_ms: i64,
    pub prompt_text: String,
    pub attached_threads: Vec<AttachedContextItem>,
    pub published_artifact_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ReplyOutcome {
    Waiting,
    AutoClearCard {
        card_id: String,
        reply_message_id: String,
    },
    AppendTurn {
        card_id: String,
        entry: ReplyTurnEntry,
    },
    CreateCard(ReplyCard),
    KeepEcho,
}

const SUBSTANTIVE_REPLY_CHARS: usize = 120;

fn is_dispatch_tool_name(text: &str) -> bool {
    let Some(name) = strip_prefix_ci(text, "task_") else {
        return false;
    };
    ["spawn_subthreads", "spawn", "send"].iter().any(|verb| {
        strip_prefix_ci(name, verb).is_some_and(|rest| {
            !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || "_./-".contains(c))
        })
    })
}

/// why: anchored so that a file read or shell search naming these tools does not count.
fn is_dispatch_tool_title(title: &str) -> bool {
    let title = title.trim();
    let title = strip_prefix_ci(title, "mcp tool")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map_or(title, str::trim_start);
    if let Some(rest) = strip_prefix_ci(title, "roger-orchestrator") {
        let name = rest.trim_start_matches(|c: char| c.is_whitespace() || "/.:_-".contains(c));
        return name.len() < rest.len() && is_dispatch_tool_name(name);
    }
    if let Some(server) = strip_prefix_ci(title, "mcp__") {
        return server
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            .enumerate()
            .skip(1)
            .any(|(end, _)| {
                server[end..]
                    .strip_prefix("__")
                    .is_some_and(is_dispatch_tool_name)
            });
    }
    is_dispatch_tool_name(title)
}

pub fn has_dispatch_tool_call(tool_calls: &[ToolCallRecord]) -> bool {
    tool_calls.iter().any(|call| {
        let ended_badly = ["failed", "error", "cancelled"]
            .iter()
            .any(|status| call.status.eq_ignore_ascii_case(status));
        call.kind != "read" && !ended_badly && is_dispatch_tool_title(&call.title)
    })
}

fn starts_with_list_marker(line: &str) -> bool {
    let after_marker = line.strip_prefix(['-', '*', '•']).or_else(|| {
        let after_number = line.trim_start_matches(|c: char| c.is_ascii_digit());
        (after_number.len() < line.len())
            .then(|| after_number.strip_prefix(['.', ')']))
            .flatten()
    });
    after_marker.is_some_and(|rest| rest.starts_with(char::is_whitespace))
}

pub fn should_promote_reply_to_deck_card(
    prompt_text: &str,
    reply_content: &str,
    has_attached_threads: bool,
    spawned_or_messaged_task: bool,
    published_artifact: bool,
) -> bool {
    let content = reply_content.trim();
    !content.is_empty()
        && !spawned_or_messaged_task
        && (published_artifact
            || has_attached_threads
            || content.contains('\n')
            || utf16_len(content) > SUBSTANTIVE_REPLY_CHARS
            || starts_with_list_marker(content)
            || prompt_text.trim_end().ends_with('?'))
}

fn context_key(item: &AttachedContextItem) -> &str {
    if item.ref_id.is_empty() {
        &item.id
    } else {
        &item.ref_id
    }
}

pub fn merge_attached_threads(
    existing: &[AttachedContextItem],
    incoming: &[AttachedContextItem],
) -> Vec<AttachedContextItem> {
    let mut merged: Vec<AttachedContextItem> = Vec::new();
    for item in existing.iter().chain(incoming) {
        match merged
            .iter_mut()
            .find(|other| context_key(other) == context_key(item))
        {
            Some(other) => other.clone_from(item),
            None => merged.push(item.clone()),
        }
    }
    merged
}

pub fn reconcile_pending_reply_turn(
    pending: &PendingReplyTurn,
    messages: &[ChatMessage],
    now_ms: i64,
) -> ReplyOutcome {
    let Some(reply) = find_turn_reply(messages, pending.user_message_id.as_deref()) else {
        return ReplyOutcome::Waiting;
    };
    let dispatched = has_dispatch_tool_call(&reply.tool_calls);
    let target_card = pending
        .target_reply_card_id
        .as_ref()
        .filter(|id| !id.is_empty());
    if let (Some(card_id), true) = (target_card, dispatched) {
        return ReplyOutcome::AutoClearCard {
            card_id: card_id.clone(),
            reply_message_id: reply.id.clone(),
        };
    }

    let created_at = if reply.created_at.is_empty() {
        to_iso(now_ms)
    } else {
        reply.created_at.clone()
    };
    let entry = ReplyTurnEntry {
        id: reply.id.clone(),
        prompt_text: pending.prompt_text.clone(),
        reply_content: reply.content.trim().to_owned(),
        model: reply.model.clone(),
        created_at: Some(created_at.clone()),
        attached_threads: pending.attached_threads.clone(),
        artifact_ids: pending.published_artifact_ids.clone(),
    };
    if let Some(card_id) = target_card {
        return ReplyOutcome::AppendTurn {
            card_id: card_id.clone(),
            entry,
        };
    }
    let promotes = should_promote_reply_to_deck_card(
        &pending.prompt_text,
        &entry.reply_content,
        !pending.attached_threads.is_empty(),
        dispatched,
        !pending.published_artifact_ids.is_empty(),
    );
    if !promotes {
        return ReplyOutcome::KeepEcho;
    }
    ReplyOutcome::CreateCard(ReplyCard {
        id: reply.id.clone(),
        turns: vec![entry],
        attached_threads: pending.attached_threads.clone(),
        latest_message_id: Some(reply.id.clone()),
        model: reply.model.clone(),
        created_at,
    })
}

/// why: carries what it answers, so Roger keeps the context when other updates arrived in between.
pub fn build_reply_card_followup_prompt(card: &ReplyCard, reply_text: &str) -> String {
    let reply = reply_text.trim();
    let Some(latest) = card.turns.last() else {
        return reply.to_owned();
    };
    let previous_prompt = clip_text(&latest.prompt_text, 220)
        .map(|prompt| format!("Previous prompt: {prompt}\n"))
        .unwrap_or_default();
    let previous_reply = utf16_prefix(latest.reply_content.trim(), 1400);
    format!(
        "[Replying to your Roger Reply Card]\n\
         {previous_prompt}\
         Your previous reply:\n{previous_reply}\n\n\
         User reply:\n{reply}\n\n\
         If the user is asking you to take action or start/update work, call `task_spawn` (with the right `task_class` and `model_tier`) or `task_send` and confirm in 1 short sentence. Otherwise answer directly."
    )
}
