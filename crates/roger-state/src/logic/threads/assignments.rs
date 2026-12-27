use roger_protocol::{OrchSuggestedAction, OrchTask, OrchTaskStatus};
use std::collections::HashMap;

pub type TicketPrefixes = HashMap<String, String>;

fn is_set(value: &Option<String>) -> bool {
    value.as_deref().is_some_and(|text| !text.is_empty())
}

/// why: auto-fix threads are marked only by their work key.
pub fn is_auto_fix_task(task: &OrchTask) -> bool {
    task.work_key
        .as_deref()
        .is_some_and(|key| key.starts_with("autofix/"))
}

/// why: mirrors the backend: an item is held until its thread is merged, accepted or cancelled.
pub fn holds_assignment(task: &OrchTask) -> bool {
    is_set(&task.work_key)
        && task.status != OrchTaskStatus::Cancelled
        && !is_set(&task.merged_at)
        && !is_set(&task.acknowledged_at)
}

pub fn assignment_key(source_task_id: &str, action: &OrchSuggestedAction) -> String {
    match &action.work_key {
        Some(key) => key.clone(),
        None => format!("{source_task_id}/{}", action.id),
    }
}

pub fn find_assignment_holder<'a>(tasks: &'a [OrchTask], key: &str) -> Option<&'a OrchTask> {
    tasks
        .iter()
        .find(|task| task.work_key.as_deref() == Some(key) && holds_assignment(task))
}

pub fn assigned_issue_key(task: &OrchTask) -> Option<&str> {
    task.work_key
        .as_deref()
        .filter(|key| !key.is_empty() && !key.contains('/'))
}

pub fn lookup_ticket_id(task: &OrchTask, prefixes: &TicketPrefixes) -> Option<String> {
    if task.ticket_number == 0 {
        return None;
    }
    let prefix = task
        .project_id
        .as_ref()
        .and_then(|id| prefixes.get(id))
        .filter(|prefix| !prefix.is_empty())
        .map_or("R", String::as_str);
    Some(format!("{prefix}-{}", task.ticket_number))
}

pub fn internal_ticket_id(task: &OrchTask, prefixes: &TicketPrefixes) -> Option<String> {
    let repo = task.project_id.as_deref().filter(|id| !id.is_empty());
    // why: a removed repo takes its prefix with it, so "R-n" would read as a different ticket.
    if repo.is_some_and(|id| !prefixes.contains_key(id)) {
        return None;
    }
    lookup_ticket_id(task, prefixes)
}

pub fn thread_ticket_id(task: &OrchTask, prefixes: &TicketPrefixes) -> Option<String> {
    assigned_issue_key(task)
        .map(str::to_owned)
        .or_else(|| internal_ticket_id(task, prefixes))
}

pub fn secondary_ticket_id(task: &OrchTask, prefixes: &TicketPrefixes) -> Option<String> {
    assigned_issue_key(task).and_then(|_| internal_ticket_id(task, prefixes))
}

fn strip_leading_id<'a>(title: &'a str, id: &str) -> Option<&'a str> {
    let unplanned = title
        .strip_prefix("Plan")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map(str::trim_start);
    let rest = unplanned
        .and_then(|rest| rest.strip_prefix(id))
        .or_else(|| title.strip_prefix(id))?;
    let words = rest.trim_start();
    words
        .strip_prefix([':', '-', '–', '—'])
        .or((words.len() < rest.len()).then_some(words))
        .map(str::trim)
        .filter(|words| !words.is_empty())
}

fn title_without_id<'a>(task: &'a OrchTask, id: Option<&str>) -> &'a str {
    id.and_then(|id| strip_leading_id(&task.title, id))
        .unwrap_or(&task.title)
}

pub fn thread_display_title<'a>(task: &'a OrchTask, prefixes: &TicketPrefixes) -> &'a str {
    title_without_id(task, thread_ticket_id(task, prefixes).as_deref())
}

pub fn thread_label(task: &OrchTask, prefixes: &TicketPrefixes) -> String {
    match thread_ticket_id(task, prefixes) {
        Some(id) => format!("{id}: {}", title_without_id(task, Some(&id))),
        None => task.title.clone(),
    }
}
