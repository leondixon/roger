use super::text::{locale_cmp_numeric, utf16_len, utf16_prefix};
use super::thread_blocking::is_thread_blocked;
use super::time::parse_ms;
use crate::logic::review::checks::{review_checks, ReviewCheckItem, ReviewCheckTone};
use crate::logic::review::review_card::DiffSizeStats;
use roger_protocol::{GitDiffResponse, OrchArtifact, OrchTask, OrchTaskStatus, TaskTestRun};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubthreadState {
    Ready,
    Updating,
    Asking,
    Stopped,
    Failed,
}

/// why: Paused only because its sub-threads are still going, so it reads as Working. On hold wins.
pub fn is_waiting_on_subthreads(task: &OrchTask) -> bool {
    task.status == OrchTaskStatus::Paused
        && task.unfinished_subthreads > 0
        && !task.waits_held
        && !is_thread_blocked(task)
}

pub fn parent_of<'a>(
    task: &OrchTask,
    task_by_id: impl FnOnce(&str) -> Option<&'a OrchTask>,
) -> Option<&'a OrchTask> {
    let parent_id = task.parent_task_id.as_deref().filter(|id| !id.is_empty())?;
    task_by_id(parent_id)
}

/// why: a mixed team's lead merges its writers' work and carries on without being asked.
pub fn is_writer_thread(task: &OrchTask) -> bool {
    task.is_writer
}

pub fn is_open_subthread(task: &OrchTask) -> bool {
    task.acknowledged_at.as_deref().is_none_or(str::is_empty)
        && task.status != OrchTaskStatus::Cancelled
}

pub fn open_subthreads<'a>(subs: &[&'a OrchTask]) -> Vec<&'a OrchTask> {
    subs.iter()
        .copied()
        .filter(|task| is_open_subthread(task))
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SubthreadGroups<'a> {
    pub top_level: Vec<&'a OrchTask>,
    pub by_parent: HashMap<&'a str, Vec<&'a OrchTask>>,
}

pub fn group_subthreads<'a>(
    tasks: impl IntoIterator<Item = &'a OrchTask>,
) -> SubthreadGroups<'a> {
    let tasks: Vec<&OrchTask> = tasks.into_iter().collect();
    let ids: HashSet<&str> = tasks.iter().map(|task| task.id.as_str()).collect();
    let mut groups = SubthreadGroups::default();
    for task in tasks {
        match task.parent_task_id.as_deref().filter(|id| ids.contains(id)) {
            Some(parent_id) => groups.by_parent.entry(parent_id).or_default().push(task),
            None => groups.top_level.push(task),
        }
    }
    for subs in groups.by_parent.values_mut() {
        subs.sort_by_cached_key(|task| parse_ms(&task.created_at));
        for same_time in
            subs.chunk_by_mut(|a, b| parse_ms(&a.created_at) == parse_ms(&b.created_at))
        {
            same_time.sort_by(|a, b| locale_cmp_numeric(&a.title, &b.title));
        }
    }
    groups
}

pub fn subthread_state(task: &OrchTask) -> SubthreadState {
    match task.status {
        OrchTaskStatus::Completed | OrchTaskStatus::ReadyToShip => SubthreadState::Ready,
        OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval => SubthreadState::Asking,
        OrchTaskStatus::Paused => SubthreadState::Stopped,
        OrchTaskStatus::Failed | OrchTaskStatus::Cancelled => SubthreadState::Failed,
        _ => SubthreadState::Updating,
    }
}

pub fn subthread_state_label(task: &OrchTask, has_card: bool) -> &'static str {
    match task.status {
        OrchTaskStatus::Cancelled => "Cancelled",
        OrchTaskStatus::Failed => "Failed",
        _ if task
            .acknowledged_at
            .as_deref()
            .is_some_and(|at| !at.is_empty()) =>
        {
            "Closed"
        }
        OrchTaskStatus::NeedsApproval => "Needs approval",
        OrchTaskStatus::NeedsDecision if task.is_safeguard_blocked() => "Blocked by safeguards",
        OrchTaskStatus::NeedsDecision => "Has a question",
        _ if has_card => "Needs approval",
        OrchTaskStatus::Completed | OrchTaskStatus::ReadyToShip => "Ready",
        OrchTaskStatus::Paused => "Stopped",
        OrchTaskStatus::Queued => "Queued",
        OrchTaskStatus::Testing => "Testing",
        _ => "Building",
    }
}

fn count_state(subs: &[&OrchTask], state: SubthreadState) -> usize {
    subs.iter()
        .filter(|task| subthread_state(task) == state)
        .count()
}

pub fn describe_group_progress(parent: &OrchTask, open_subs: &[&OrchTask]) -> String {
    let unsettled = count_state(open_subs, SubthreadState::Updating)
        + count_state(open_subs, SubthreadState::Asking);
    if parent.status == OrchTaskStatus::Running && unsettled == 0 {
        return if open_subs.iter().any(|task| is_writer_thread(task)) {
            "Checking the work".into()
        } else {
            "Comparing results".into()
        };
    }
    let ready = count_state(open_subs, SubthreadState::Ready);
    format!("{ready} of {} ready", open_subs.len())
}

pub fn describe_result_counts(subs: &[&OrchTask]) -> String {
    [
        (SubthreadState::Ready, "ready"),
        (SubthreadState::Updating, "updating"),
        (SubthreadState::Asking, "waiting for you"),
        (SubthreadState::Stopped, "stopped"),
        (SubthreadState::Failed, "failed"),
    ]
    .into_iter()
    .map(|(state, word)| (count_state(subs, state), word))
    .filter(|(count, _)| *count > 0)
    .map(|(count, word)| format!("{count} {word}"))
    .collect::<Vec<_>>()
    .join(", ")
}

fn shared_prefix_len(titles: &[&str]) -> usize {
    let [first, rest @ ..] = titles else { return 0 };
    if rest.is_empty() {
        return 0;
    }
    let common = first
        .char_indices()
        .find(|(index, c)| rest.iter().any(|title| !title[*index..].starts_with(*c)))
        .map_or(first.len(), |(index, _)| index);
    let shared = first[..common].rfind(' ').map_or(0, |space| space + 1);
    if titles.iter().any(|title| title.len() <= shared) {
        0
    } else {
        shared
    }
}

pub fn short_subthread_names<'a>(subs: &[&'a OrchTask]) -> Vec<&'a str> {
    let titles: Vec<&str> = subs.iter().map(|task| task.title.trim()).collect();
    let shared = shared_prefix_len(&titles);
    titles.into_iter().map(|title| &title[shared..]).collect()
}

fn leading_letter(name: &str) -> Option<&str> {
    let bytes = name.as_bytes();
    let len = match bytes {
        [b'A'..=b'Z', ..] => 1,
        [b'0'..=b'9', b'0'..=b'9', ..] => 2,
        [b'0'..=b'9', ..] => 1,
        _ => return None,
    };
    let rest = name[len..].strip_prefix(['.', ':', ')'])?;
    rest.starts_with(char::is_whitespace).then(|| &name[..len])
}

pub fn button_name(name: &str) -> String {
    if let Some(letter) = leading_letter(name) {
        return letter.to_owned();
    }
    if utf16_len(name) > 28 {
        format!("{}…", utf16_prefix(name, 27).trim_end())
    } else {
        name.to_owned()
    }
}

fn picked_label(verb: &str, empty: &str, names: &[&str]) -> String {
    match names {
        [] => empty.to_owned(),
        [one] => format!("{verb} with {}", button_name(one)),
        [one, two] => format!("{verb} with {} and {}", button_name(one), button_name(two)),
        _ => format!("{verb} with {} picked", names.len()),
    }
}

pub fn continue_label(names: &[&str]) -> String {
    picked_label("Continue", "Pick one to continue", names)
}

pub fn plan_label(names: &[&str]) -> String {
    picked_label("Plan", "Draft plan", names)
}

pub fn pick_result_artifact<'a>(newest_first: &[&'a OrchArtifact]) -> Option<&'a OrchArtifact> {
    newest_first
        .iter()
        .find(|artifact| is_page(artifact) || is_picture(artifact))
        .or(newest_first.first())
        .copied()
}

pub fn is_page(artifact: &OrchArtifact) -> bool {
    matches!(artifact.kind.as_str(), "mockup" | "design")
}

pub fn is_picture(artifact: &OrchArtifact) -> bool {
    artifact.kind == "image"
}

pub fn summary_line(summary: &str) -> String {
    let line = summary
        .split('\n')
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default();
    line.trim_start_matches(|c: char| c.is_whitespace() || "#>*-".contains(c))
        .replace("**", "")
        .replace("__", "")
        .replace('`', "")
        .trim()
        .to_owned()
}

pub struct CompareFactInput<'a> {
    pub task: &'a OrchTask,
    pub has_card: bool,
    pub model_label: String,
    pub now_ms: i64,
    pub diff: Option<&'a GitDiffResponse>,
    pub run: Option<&'a TaskTestRun>,
    pub artifact_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompareFactRow {
    pub key: &'static str,
    pub label: &'static str,
    pub values: [String; 2],
}

pub fn format_run_duration(elapsed_ms: i64) -> Option<String> {
    if elapsed_ms <= 0 {
        return None;
    }
    if elapsed_ms < 1_000 {
        return Some("<1s".to_string());
    }
    let total_secs = elapsed_ms / 1_000;
    if total_secs < 60 {
        return Some(format!("{total_secs}s"));
    }
    let total_mins = total_secs / 60;
    let secs = total_secs % 60;
    if total_mins < 60 {
        return Some(if secs == 0 {
            format!("{total_mins}m")
        } else {
            format!("{total_mins}m {secs}s")
        });
    }
    let hours = total_mins / 60;
    let mins = total_mins % 60;
    Some(if mins == 0 {
        format!("{hours}h")
    } else {
        format!("{hours}h {mins}m")
    })
}

fn task_run_duration(task: &OrchTask, now_ms: i64) -> Option<String> {
    let start = parse_ms(&task.created_at)?;
    let end = if task.status.is_active() {
        now_ms
    } else {
        parse_ms(&task.updated_at)?
    };
    format_run_duration(end - start)
}

fn format_diff_fact(diff: Option<&GitDiffResponse>) -> Option<String> {
    let stats = diff.and_then(DiffSizeStats::from_diff)?;
    let noun = if stats.files == 1 { "file" } else { "files" };
    Some(format!(
        "{} {noun} (+{} -{})",
        stats.files, stats.additions, stats.deletions
    ))
}

fn format_check_item(item: &ReviewCheckItem) -> String {
    if item.detail.is_empty() {
        return item.label.clone();
    }
    let needs_passed = item.tone == ReviewCheckTone::Success
        && item.detail != "passed"
        && !item.detail.starts_with("exit 0");
    if needs_passed {
        format!("{} · passed ({})", item.label, item.detail)
    } else {
        format!("{} · {}", item.label, item.detail)
    }
}

fn format_checks_fact(task: &OrchTask, run: Option<&TaskTestRun>) -> Option<String> {
    let items = review_checks(task, run);
    if items.is_empty() {
        return None;
    }
    Some(
        items
            .iter()
            .map(format_check_item)
            .collect::<Vec<_>>()
            .join(", "),
    )
}

fn push_optional_row(
    rows: &mut Vec<CompareFactRow>,
    key: &'static str,
    label: &'static str,
    pair: [Option<String>; 2],
) {
    let [a, b] = pair;
    if a.is_none() && b.is_none() {
        return;
    }
    rows.push(CompareFactRow {
        key,
        label,
        values: [
            a.unwrap_or_else(|| "—".to_string()),
            b.unwrap_or_else(|| "—".to_string()),
        ],
    });
}

pub fn build_compare_fact_rows(pair: [CompareFactInput<'_>; 2]) -> Vec<CompareFactRow> {
    let [a, b] = pair;
    let mut rows = Vec::new();
    push_optional_row(
        &mut rows,
        "status",
        "Status",
        [
            Some(subthread_state_label(a.task, a.has_card).to_string()),
            Some(subthread_state_label(b.task, b.has_card).to_string()),
        ],
    );
    let model = |input: &CompareFactInput<'_>| {
        let trimmed = input.model_label.trim();
        if !trimmed.is_empty() {
            Some(trimmed.to_string())
        } else {
            let fallback = input.task.model.trim();
            (!fallback.is_empty()).then(|| fallback.to_string())
        }
    };
    push_optional_row(&mut rows, "model", "Model", [model(&a), model(&b)]);
    push_optional_row(
        &mut rows,
        "ran",
        "Ran",
        [
            task_run_duration(a.task, a.now_ms),
            task_run_duration(b.task, b.now_ms),
        ],
    );
    push_optional_row(
        &mut rows,
        "files",
        "Files",
        [format_diff_fact(a.diff), format_diff_fact(b.diff)],
    );
    push_optional_row(
        &mut rows,
        "checks",
        "Checks",
        [
            format_checks_fact(a.task, a.run),
            format_checks_fact(b.task, b.run),
        ],
    );
    if a.artifact_count > 0 || b.artifact_count > 0 {
        rows.push(CompareFactRow {
            key: "artifacts",
            label: "Artifacts",
            values: [a.artifact_count.to_string(), b.artifact_count.to_string()],
        });
    }
    rows
}
