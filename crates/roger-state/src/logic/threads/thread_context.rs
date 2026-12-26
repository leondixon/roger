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
    /// CSS hex colour.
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

/// For display, so status links are reduced to the name before anything is cut.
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

/// CSS hex colour for a thread: its robot's while it works, otherwise that of its tone.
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

/// Preview of an attached thread: from the live thread when it still exists, otherwise from what
/// was saved with the item.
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

/// The last answer before the next question, once there is one with text or a started thread.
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
    /// Absent on cards saved before replies could carry artifacts.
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
    /// The Reply Card the user replied inside; None for a fresh launcher prompt.
    pub target_reply_card_id: Option<String>,
    pub submitted_at_ms: i64,
    pub prompt_text: String,
    pub attached_threads: Vec<AttachedContextItem>,
    /// Artifacts Roger published or revised during this turn.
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

/// Whether a reply opens as a Deck Card instead of a one-line echo above the launcher. Dispatch
/// confirmations stay echoes; substantive answers become cards.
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

/// One item per thread, with the newest version kept in the place of the first.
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

/// What to do with a launcher or in-card turn, given the latest orchestrator messages.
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

/// A follow-up typed in a Reply Card, with what it answers, so Roger keeps the context even when
/// other updates arrived in between.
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

#[cfg(test)]
mod tests {
    use super::super::testing::{merge, task};
    use super::*;

    const LINK: &str = "[Orbit mock](status:otask_orbit)";
    const CREW: CrewIdentity = CrewIdentity {
        bot: CrewBot::Envoy,
        palette: CrewPalette::Cyan,
    };

    fn demo(patch: Value) -> OrchTask {
        let mut value = json!({
            "title": "Fix WebSocket reconnect race",
            "goal": "Eliminate duplicate stream listeners on reconnect",
            "project_id": "proj_1",
            "branch": "roger/fix-ws-race",
            "base_branch": "main",
            "latest_summary": "Identified duplicate subscriber registration",
            "current_activity": "Running backend WebSocket tests",
            "created_at": "2026-12-20T22:00:00Z",
            "updated_at": "2026-12-20T22:10:00Z"
        });
        merge(&mut value, patch);
        task("otask_demo_1", "running", value)
    }

    fn orbit(status: &str, patch: Value) -> OrchTask {
        let mut value = json!({ "title": "Ship orbit" });
        merge(&mut value, patch);
        task("otask_1", status, value)
    }

    fn message(id: &str, role: &str, content: &str) -> ChatMessage {
        ChatMessage {
            id: id.into(),
            role: role.into(),
            content: content.into(),
            created_at: "2026-12-20T22:15:00Z".into(),
            ..Default::default()
        }
    }

    fn tool_call(title: &str, kind: &str, status: &str) -> ToolCallRecord {
        ToolCallRecord {
            id: "tc1".into(),
            title: title.into(),
            kind: kind.into(),
            status: status.into(),
            ..Default::default()
        }
    }

    fn saved(item: &AttachedContextItem) -> ThreadPreview {
        extract_thread_preview(item, None, &ThreadContextOptions::default())
    }

    fn preview(live: &OrchTask, pending_decisions: u64) -> ThreadPreview {
        let item = build_thread_context_item(live, &ThreadContextOptions::default());
        let options = ThreadContextOptions {
            pending_decisions: Some(pending_decisions),
            ..Default::default()
        };
        extract_thread_preview(&item, Some(live), &options)
    }

    #[test]
    fn a_context_item_captures_thread_metadata_under_a_stable_id() {
        let options = ThreadContextOptions {
            project_name: Some("roger"),
            crew_identity: Some(CREW),
            pending_decisions: Some(0),
            artifact_count: Some(2),
            live_activity: Some("Running cargo test"),
        };
        let item = build_thread_context_item(&demo(json!({})), &options);
        assert_eq!(item.id, "thread:otask_demo_1");
        assert_eq!(item.kind, "thread");
        assert_eq!(item.ref_id, "otask_demo_1");
        assert_eq!(item.title, "Fix WebSocket reconnect race");
        assert_eq!(item.subtitle, "Building · roger · roger/fix-ws-race");
        assert_eq!(
            item.snippet,
            "Building · roger · roger/fix-ws-race — Running cargo test"
        );
        assert_eq!(item.metadata.unwrap()["artifact_count"], 2);
    }

    #[test]
    fn a_preview_prefers_the_live_thread_and_falls_back_to_saved_metadata() {
        let options = ThreadContextOptions {
            project_name: Some("roger"),
            crew_identity: Some(CREW),
            artifact_count: Some(1),
            live_activity: Some("Editing ws.rs"),
            ..Default::default()
        };
        let item = build_thread_context_item(&demo(json!({})), &options);

        let fallback = saved(&item);
        assert!(!fallback.exists_live);
        assert_eq!(fallback.title, "Fix WebSocket reconnect race");
        assert_eq!(fallback.bot, Some(CrewBot::Envoy));
        assert_eq!(fallback.palette, Some(CrewPalette::Cyan));
        assert_eq!(fallback.accent, CREW.accent());
        assert_eq!(fallback.project_name.as_deref(), Some("roger"));
        assert_eq!(fallback.branch.as_deref(), Some("roger/fix-ws-race"));
        assert_eq!(fallback.live_activity.as_deref(), Some("Editing ws.rs"));

        let updated = demo(json!({
            "status": "needs_decision",
            "current_activity": null,
            "latest_summary": "Ready for plan review"
        }));
        let live = extract_thread_preview(
            &item,
            Some(&updated),
            &ThreadContextOptions {
                project_name: Some("roger"),
                pending_decisions: Some(1),
                artifact_count: Some(3),
                ..Default::default()
            },
        );
        assert!(live.exists_live);
        assert_eq!(live.status, OrchTaskStatus::NeedsDecision);
        assert_eq!(live.status_tone, StatusRefTone::Warn);
        assert_eq!(live.status_label, "Needs decision");
        assert_eq!((live.pending_decisions, live.artifact_count), (1, 3));
        assert_eq!(
            live.latest_summary.as_deref(),
            Some("Ready for plan review")
        );
        assert_eq!(live.bot, None);
        assert_eq!(live.accent, "#f59e0b");
    }

    #[test]
    fn a_preview_survives_missing_or_odd_metadata() {
        let mut item = AttachedContextItem {
            id: "thread:x".into(),
            ref_id: "x".into(),
            ..Default::default()
        };
        assert_eq!(saved(&item).status_label, "Queued");
        item.metadata = Some(json!({ "status": "nope", "pending_decisions": -2, "task_id": " " }));
        let odd = saved(&item);
        assert_eq!(
            (odd.status, odd.pending_decisions),
            (OrchTaskStatus::Queued, 0)
        );
        assert_eq!(odd.task_id, "x");
    }

    fn label(status: OrchTaskStatus, merge_queued: bool) -> &'static str {
        format_thread_status_label(status, merge_queued, "building", false)
    }

    #[test]
    fn labels_a_running_thread_by_the_stage_it_is_in() {
        for (stage, expected) in [
            ("building", "Building"),
            ("planning", "Planning"),
            ("research", "Research"),
            ("", "Building"),
        ] {
            let label = format_thread_status_label(OrchTaskStatus::Running, false, stage, false);
            assert_eq!(label, expected);
        }
    }

    #[test]
    fn labels_every_status_after_hand_over() {
        use OrchTaskStatus::*;
        assert_eq!(label(Testing, false), "Testing");
        assert_eq!(label(Testing, true), "Testing");
        assert_eq!(label(ReadyToShip, false), "Ready to ship");
        assert_eq!(label(Shipping, false), "Shipping");
        assert_eq!(label(Shipping, true), "Shipping");
        assert_eq!(label(Completed, false), "Completed");
        assert_eq!(label(Running, true), "Merge queued");
        let resolving = |status| format_thread_status_label(status, false, "building", true);
        assert_eq!(resolving(Running), "Resolving conflicts");
        assert_eq!(resolving(NeedsDecision), "Needs decision");
        assert_eq!(label(NeedsDecision, false), "Needs decision");
        assert_eq!(label(NeedsApproval, false), "Needs approval");
        assert_eq!(label(Failed, false), "Failed");
        assert_eq!(label(Cancelled, false), "Cancelled");
        assert_eq!(label(Completed, true), "Merge queued");
        assert_eq!(label(Paused, false), "Paused");
        assert_eq!(label(Queued, false), "Queued");
    }

    #[test]
    fn tones_and_accents_cover_every_kind_of_state() {
        use OrchTaskStatus::*;
        let tone = |status, merge_queued| resolve_thread_status_tone(status, 0, merge_queued);
        assert_eq!(tone(Testing, false), StatusRefTone::Live);
        assert_eq!(tone(Shipping, false), StatusRefTone::Live);
        assert_eq!(tone(ReadyToShip, false), StatusRefTone::Warn);
        assert_eq!(tone(Completed, false), StatusRefTone::Done);
        assert_eq!(tone(Completed, true), StatusRefTone::Live);
        assert_eq!(tone(Paused, false), StatusRefTone::Warn);
        assert_eq!(tone(Queued, false), StatusRefTone::Muted);
        assert_eq!(tone(Failed, false), StatusRefTone::Fail);
        assert_eq!(tone(Cancelled, false), StatusRefTone::Muted);
        assert_eq!(resolve_thread_accent(Completed, None, 0, true), "#8c95ee");
        assert_eq!(resolve_thread_accent(Paused, None, 0, false), "#f59e0b");
        assert_eq!(
            resolve_thread_accent(Running, Some(" #abc "), 1, false),
            "#abc"
        );
    }

    #[test]
    fn a_saved_item_keeps_the_work_stage_and_new_statuses() {
        let label_of = |patch: Value| {
            let item = build_thread_context_item(&demo(patch), &ThreadContextOptions::default());
            saved(&item).status_label
        };
        assert_eq!(label_of(json!({ "work_stage": "planning" })), "Planning");
        assert_eq!(
            label_of(json!({ "status": "ready_to_ship" })),
            "Ready to ship"
        );
    }

    #[test]
    fn a_merged_thread_reads_as_merged_in_the_item_and_its_preview() {
        let merged = orbit(
            "completed",
            json!({ "merged_at": "2026-12-23T11:00:00Z", "merge_push_error": "rejected" }),
        );
        let item = build_thread_context_item(&merged, &ThreadContextOptions::default());
        assert_eq!(item.subtitle, "Merged, not pushed");
        let shown = preview(&merged, 0);
        assert_eq!(shown.status_label, "Merged, not pushed");
        assert_eq!(shown.status_tone, StatusRefTone::Warn);
    }

    #[test]
    fn pending_decisions_turn_the_preview_warn_except_on_a_blocked_thread() {
        let running = preview(&orbit("running", json!({})), 1);
        assert_eq!(
            (running.status_label, running.status_tone),
            ("Building", StatusRefTone::Warn)
        );
        let waits = json!({ "blocked_by": [{ "task_id": "otask_a", "title": "Orbit mock A" }] });
        let blocked = preview(&orbit("needs_decision", waits), 1);
        assert_eq!(
            (blocked.status_label, blocked.status_tone),
            ("Blocked", StatusRefTone::Muted)
        );
    }

    #[test]
    fn a_status_link_is_reduced_to_its_name_before_the_text_is_cut() {
        let long = format!("{} {LINK} is done", "a".repeat(260));
        let done = orbit("completed", json!({ "latest_summary": long }));
        let item = build_thread_context_item(&done, &ThreadContextOptions::default());
        assert!(item.snippet.contains("Orbit mock is done"));
        assert!(!item.snippet.contains("status:"));
    }

    #[test]
    fn promotes_substantive_answers_and_keeps_short_echoes() {
        let promotes = |prompt: &str, reply: &str, attached: bool, spawned: bool| {
            should_promote_reply_to_deck_card(prompt, reply, attached, spawned, false)
        };
        let models = "Here is what the Orchestrator is using:\n- Dispatcher: Helium (Medium)\n- Specs: Neon (High)";
        assert!(promotes("what models are configured", models, false, false));
        assert!(promotes(
            "What model is Roger using?",
            "Gemini 4 Helium (Medium).",
            false,
            false
        ));
        assert!(promotes("status", "Running tests now.", true, false));
        assert!(!promotes("thanks", "Anytime!", false, false));
        let started = "Started thread: Pull next Linear issue (Helium High).";
        assert!(!promotes(
            "Can you pull the next Linear issue?",
            started,
            false,
            true
        ));
        assert!(promotes("go", "1) First", false, false));
        assert!(!promotes("go", "-dash", false, false));
        assert!(should_promote_reply_to_deck_card(
            "go", "Done.", false, false, true
        ));
    }

    fn pending(
        user_message_id: Option<&str>,
        prompt: &str,
        card: Option<&str>,
    ) -> PendingReplyTurn {
        PendingReplyTurn {
            id: "turn".into(),
            user_message_id: user_message_id.map(str::to_owned),
            target_reply_card_id: card.map(str::to_owned),
            prompt_text: prompt.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_reply_creates_a_card_appends_to_it_or_clears_it() {
        let question = "What models are configured?";
        let mut messages = vec![
            message("m0", "assistant", "Old echo"),
            message("m1", "user", question),
            ChatMessage {
                model: Some("gemini-4-helium-medium".into()),
                ..message(
                    "m2",
                    "assistant",
                    "Currently using:\n- Dispatcher: Helium\n- Specs: Neon",
                )
            },
        ];
        let outcome =
            reconcile_pending_reply_turn(&pending(Some("m1"), question, None), &messages, 0);
        let ReplyOutcome::CreateCard(card) = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(card.id, "m2");
        assert_eq!(card.model.as_deref(), Some("gemini-4-helium-medium"));
        assert_eq!(card.turns.len(), 1);
        assert_eq!(card.created_at, "2026-12-20T22:15:00Z");

        messages.push(message("m3", "user", "What about sub-agent?"));
        messages.push(message(
            "m4",
            "assistant",
            "Sub-agent uses Gemini 4 Helium (High).",
        ));
        let follow_up = pending(Some("m3"), "What about sub-agent?", Some("m2"));
        match reconcile_pending_reply_turn(&follow_up, &messages, 0) {
            ReplyOutcome::AppendTurn { card_id, entry } => {
                assert_eq!((card_id.as_str(), entry.id.as_str()), ("m2", "m4"));
            }
            other => panic!("{other:?}"),
        }

        messages.push(message(
            "m5",
            "user",
            "Go ahead and pull the next Linear issue",
        ));
        messages.push(ChatMessage {
            tool_calls: vec![tool_call(
                "mcp__roger-orchestrator__task_spawn",
                "other",
                "completed",
            )],
            ..message("m6", "assistant", "Started thread: Pull next Linear issue.")
        });
        let dispatch = pending(Some("m5"), "Go ahead", Some("m2"));
        assert_eq!(
            reconcile_pending_reply_turn(&dispatch, &messages, 0),
            ReplyOutcome::AutoClearCard {
                card_id: "m2".into(),
                reply_message_id: "m6".into()
            }
        );
    }

    #[test]
    fn a_reply_without_a_time_gets_the_current_one() {
        let messages = [
            message("u", "user", "Why?"),
            ChatMessage {
                created_at: String::new(),
                ..message("a", "assistant", "Because.")
            },
        ];
        match reconcile_pending_reply_turn(&pending(Some("u"), "Why?", None), &messages, 0) {
            ReplyOutcome::CreateCard(card) => {
                assert_eq!(card.created_at, "1970-01-01T00:00:00.000Z");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_turn_reply_is_the_last_answer_before_the_next_question() {
        let messages = [
            message("u1", "user", "first"),
            message("a1", "assistant", "Looking."),
            message("a2", "assistant", "First answer"),
            message("a3", "assistant", "  "),
            message("u2", "user", "second"),
            message("u3", "user", "third"),
            message("a4", "assistant", "Third answer"),
        ];
        let reply = |id| find_turn_reply(&messages, id).map(|message| message.id.as_str());
        assert_eq!(reply(Some("u1")), Some("a2"));
        assert_eq!(reply(Some("u2")), None);
        assert_eq!(reply(Some("u3")), Some("a4"));
        assert_eq!(reply(Some("missing")), None);
        assert_eq!(reply(None), None);
    }

    #[test]
    fn an_old_hidden_updates_reply_never_answers_a_question() {
        let messages = [
            message("u1", "user", "What broke?"),
            ChatMessage {
                hidden: true,
                ..message("wake", "user", "[ORCHESTRATOR_EVENT_WAKEUP] done")
            },
            message("a_wake", "assistant", "Thread finished.\nReady for review."),
        ];
        for id in [Some("u1"), None] {
            let turn = pending(id, "What broke?", None);
            assert_eq!(
                reconcile_pending_reply_turn(&turn, &messages, 0),
                ReplyOutcome::Waiting
            );
        }
    }

    #[test]
    fn counts_tool_calls_that_start_or_message_a_thread() {
        for title in [
            "task_send",
            "MCP Tool task_spawn",
            "MCP Tool task_spawn_subthreads",
            "mcp__roger-orchestrator__task_spawn",
            "mcp__roger-orchestrator__task_spawn_subthreads",
            "mcp__roger-orchestrator__task_send",
            "roger-orchestrator / task_send",
        ] {
            let call = tool_call(title, "other", "completed");
            assert!(has_dispatch_tool_call(&[call]), "{title}");
        }
        for (title, kind, status) in [
            ("MCP Tool task_spawn", "other", "failed"),
            ("mcp__roger-orchestrator__task_send", "other", "error"),
            (
                "File ../mcp/roger-orchestrator/task_send.json",
                "read",
                "completed",
            ),
            ("rg \"task_spawn\" src", "execute", "completed"),
            ("mcp__roger-orchestrator__task_status", "other", "completed"),
            ("task_send.json", "other", "completed"),
        ] {
            assert!(
                !has_dispatch_tool_call(&[tool_call(title, kind, status)]),
                "{title}"
            );
        }
    }

    #[test]
    fn the_first_echo_line_drops_markdown_marks_and_is_capped() {
        let line = first_echo_line("\n## Deploy finished\nMore");
        assert_eq!(line.as_deref(), Some("Deploy finished"));
        let long = first_echo_line(&format!("- {}", "x".repeat(200))).unwrap();
        assert_eq!(utf16_len(&long), 120);
        assert_eq!(first_echo_line("  \n"), None);
    }

    #[test]
    fn merging_attached_threads_keeps_one_item_per_thread() {
        let item = |id: &str, title: &str| AttachedContextItem {
            id: format!("thread:{id}"),
            ref_id: id.into(),
            title: title.into(),
            ..Default::default()
        };
        let merged = merge_attached_threads(
            &[item("a", "Old A"), item("b", "B")],
            &[item("a", "New A"), item("c", "C")],
        );
        let titles: Vec<_> = merged.iter().map(|item| item.title.as_str()).collect();
        assert_eq!(titles, ["New A", "B", "C"]);
    }

    fn card(prompt_text: &str, reply_content: &str) -> ReplyCard {
        ReplyCard {
            turns: vec![ReplyTurnEntry {
                prompt_text: prompt_text.into(),
                reply_content: reply_content.into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn a_follow_up_prompt_includes_the_previous_turn_and_routing_advice() {
        let card = card(
            "What models are configured?",
            "Dispatcher uses Helium (Medium).",
        );
        let prompt = build_reply_card_followup_prompt(&card, " Spawn a thread to audit billing ");
        assert!(prompt.starts_with(
            "[Replying to your Roger Reply Card]\nPrevious prompt: What models are configured?\n\
             Your previous reply:\nDispatcher uses Helium (Medium).\n\n\
             User reply:\nSpawn a thread to audit billing\n\nIf the user"
        ));
        assert!(prompt.contains("task_class"));
        assert_eq!(
            build_reply_card_followup_prompt(&ReplyCard::default(), " hi "),
            "hi"
        );
    }

    #[test]
    fn a_follow_up_sent_back_to_the_agent_keeps_the_link() {
        let card = card(&format!("Where is {LINK}?"), "Building.");
        assert!(build_reply_card_followup_prompt(&card, "thanks").contains(LINK));
    }
}
