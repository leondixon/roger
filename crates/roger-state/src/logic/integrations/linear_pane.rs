use super::dates::{iso_from_ms, parse_iso_ms};
use super::linear_relations::{relation_kind, RelationKind};
use super::text::{eq_ignore_case, non_empty};
use crate::logic::threads::assignments::{find_assignment_holder, holds_assignment};
use crate::logic::threads::threads_hud::{
    classify_thread_group, format_thread_age, ThreadHudGroup,
};
use crate::logic::threads::ticket_status::{
    linear_ticket_status, ticket_status_label, TicketStatus,
};
use roger_protocol::{
    LinearAssignedIssue, LinearErrorCode, LinearIssue, LinearIssueRef, LinearIssueScope, OrchTask,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Reverse;
use std::collections::HashMap;

pub const LINEAR_NONE_ID: &str = "none";

#[derive(Debug, Clone, PartialEq)]
pub struct LinearPaneGroup<'a> {
    pub key: String,
    pub label: String,
    pub status: Option<TicketStatus>,
    pub issues: Vec<&'a LinearAssignedIssue>,
}

fn status_key(status: TicketStatus) -> &'static str {
    match status {
        TicketStatus::InProgress => "in_progress",
        TicketStatus::InReview => "in_review",
        TicketStatus::Todo => "todo",
        TicketStatus::Triage => "triage",
        TicketStatus::Backlog => "backlog",
        TicketStatus::Done => "done",
        TicketStatus::Cancelled => "cancelled",
    }
}

fn status_rank(status: Option<TicketStatus>) -> u8 {
    match status {
        Some(TicketStatus::InProgress) => 0,
        Some(TicketStatus::InReview) => 1,
        Some(TicketStatus::Todo) => 2,
        Some(TicketStatus::Triage) => 3,
        Some(TicketStatus::Backlog) => 4,
        Some(TicketStatus::Done) => 5,
        Some(TicketStatus::Cancelled) => 6,
        None => 7,
    }
}

fn name_order(name: &str) -> (String, String) {
    (name.to_lowercase(), name.to_string())
}

pub fn group_linear_issues(issues: &[LinearAssignedIssue]) -> Vec<LinearPaneGroup<'_>> {
    let mut groups: Vec<LinearPaneGroup> = Vec::new();
    for issue in issues {
        let status = linear_ticket_status(Some(&issue.state.state_type), &issue.state.name);
        let name = issue.state.name.trim();
        let key = status.map_or_else(
            || format!("other:{}", name.to_lowercase()),
            |status| status_key(status).to_string(),
        );
        match groups.iter_mut().find(|group| group.key == key) {
            Some(group) => group.issues.push(issue),
            None => groups.push(LinearPaneGroup {
                key,
                label: ticket_status_label(status, name).to_string(),
                status,
                issues: vec![issue],
            }),
        }
    }
    groups.sort_by_cached_key(|group| (status_rank(group.status), name_order(&group.label)));
    for group in &mut groups {
        group.issues.sort_by_cached_key(|issue| {
            let priority = match issue.priority {
                set @ 1..=4 => set,
                _ => 5,
            };
            (
                priority,
                Reverse(parse_iso_ms(&issue.updated_at).unwrap_or(0)),
            )
        });
    }
    groups
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinearFacet {
    Projects,
    Initiatives,
}

impl LinearFacet {
    fn other(self) -> Self {
        match self {
            Self::Projects => Self::Initiatives,
            Self::Initiatives => Self::Projects,
        }
    }

    fn none_name(self) -> &'static str {
        match self {
            Self::Projects => "No project",
            Self::Initiatives => "No initiative",
        }
    }

    fn refs(self, issue: &LinearAssignedIssue) -> Vec<(&str, &str)> {
        let project = issue.project.as_ref();
        let mut refs: Vec<(&str, &str)> = match self {
            Self::Projects => project
                .map(|p| (p.id.as_str(), p.name.as_str()))
                .into_iter()
                .collect(),
            Self::Initiatives => project
                .into_iter()
                .flat_map(|p| &p.initiatives)
                .map(|i| (i.id.as_str(), i.name.as_str()))
                .collect(),
        };
        if refs.is_empty() {
            refs.push((LINEAR_NONE_ID, self.none_name()));
        }
        refs
    }
}

/// why: names are stored beside ids so a selection whose issues have all closed still has a label.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LinearPaneFilters {
    #[serde(default)]
    pub projects: Vec<LinearIssueRef>,
    #[serde(default)]
    pub initiatives: Vec<LinearIssueRef>,
}

impl LinearPaneFilters {
    pub fn selected(&self, facet: LinearFacet) -> &[LinearIssueRef] {
        match facet {
            LinearFacet::Projects => &self.projects,
            LinearFacet::Initiatives => &self.initiatives,
        }
    }

    fn matches(&self, issue: &LinearAssignedIssue, facet: LinearFacet) -> bool {
        let selected = self.selected(facet);
        selected.is_empty()
            || facet
                .refs(issue)
                .iter()
                .any(|(id, _)| selected.iter().any(|s| s.id == *id))
    }

    pub fn toggle(&mut self, facet: LinearFacet, id: &str, name: &str) {
        let selected = match facet {
            LinearFacet::Projects => &mut self.projects,
            LinearFacet::Initiatives => &mut self.initiatives,
        };
        match selected.iter().position(|s| s.id == id) {
            Some(at) => {
                selected.remove(at);
            }
            None => selected.push(LinearIssueRef {
                id: id.to_string(),
                name: name.to_string(),
            }),
        }
    }
}

pub fn filter_linear_issues<'a>(
    issues: &'a [LinearAssignedIssue],
    filters: &LinearPaneFilters,
) -> Vec<&'a LinearAssignedIssue> {
    issues
        .iter()
        .filter(|issue| {
            filters.matches(issue, LinearFacet::Projects)
                && filters.matches(issue, LinearFacet::Initiatives)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinearFilterOption<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub count: usize,
    pub selected: bool,
}

fn option_entry<'a, 'b>(
    options: &'b mut Vec<LinearFilterOption<'a>>,
    id: &'a str,
    name: &'a str,
) -> &'b mut LinearFilterOption<'a> {
    let at = options
        .iter()
        .position(|option| option.id == id)
        .unwrap_or_else(|| {
            options.push(LinearFilterOption {
                id,
                name,
                count: 0,
                selected: false,
            });
            options.len() - 1
        });
    &mut options[at]
}

pub fn linear_filter_options<'a>(
    issues: &'a [LinearAssignedIssue],
    filters: &'a LinearPaneFilters,
    facet: LinearFacet,
) -> Vec<LinearFilterOption<'a>> {
    let mut options = Vec::new();
    for issue in issues {
        let is_counted = filters.matches(issue, facet.other());
        for (id, name) in facet.refs(issue) {
            option_entry(&mut options, id, name).count += usize::from(is_counted);
        }
    }
    for selected in filters.selected(facet) {
        option_entry(&mut options, &selected.id, &selected.name).selected = true;
    }
    // why: never by count, so rows stay put while the user ticks them.
    options.sort_by_cached_key(|option| (option.id == LINEAR_NONE_ID, name_order(option.name)));
    options
}

fn parse_refs(value: Option<&Value>) -> Vec<LinearIssueRef> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            Some(LinearIssueRef {
                id: entry.get("id")?.as_str()?.to_string(),
                name: entry.get("name")?.as_str()?.to_string(),
            })
        })
        .collect()
}

pub fn parse_linear_filters(value: &Value) -> LinearPaneFilters {
    LinearPaneFilters {
        projects: parse_refs(value.get("projects")),
        initiatives: parse_refs(value.get("initiatives")),
    }
}

pub fn parse_linear_scope(value: &Value) -> LinearIssueScope {
    if value.as_str() == Some("all") {
        LinearIssueScope::All
    } else {
        LinearIssueScope::Me
    }
}

pub fn is_linear_group_expanded(
    key: &str,
    status: Option<TicketStatus>,
    overrides: &HashMap<String, bool>,
) -> bool {
    overrides.get(key).copied().unwrap_or(matches!(
        status,
        Some(TicketStatus::InProgress | TicketStatus::InReview | TicketStatus::Todo)
    ))
}

#[derive(Debug, Clone, PartialEq)]
pub struct LinearThreadLink<'a> {
    pub task: &'a OrchTask,
    pub state: ThreadHudGroup,
    pub label: &'static str,
}

fn thread_link<'a>(
    task: &'a OrchTask,
    card_keys: &HashMap<String, String>,
) -> LinearThreadLink<'a> {
    let state = classify_thread_group(task, card_keys.get(&task.id).map(String::as_str));
    let label = match state {
        ThreadHudGroup::Attention => "Needs card",
        ThreadHudGroup::Working => "Thread working",
        ThreadHudGroup::Queued => "Thread queued",
        ThreadHudGroup::Blocked => "Thread blocked",
        ThreadHudGroup::Paused => "Thread paused",
        ThreadHudGroup::Completed => "Thread done",
        ThreadHudGroup::Ended => "Thread failed",
    };
    LinearThreadLink { task, state, label }
}

pub fn find_linear_thread_links<'a>(
    tasks: &'a [OrchTask],
    identifier: &str,
    card_keys: &HashMap<String, String>,
) -> Vec<LinearThreadLink<'a>> {
    tasks
        .iter()
        .filter(|task| task.work_key.as_deref() == Some(identifier) && holds_assignment(task))
        .map(|task| thread_link(task, card_keys))
        .collect()
}

pub fn find_linear_thread_link<'a>(
    tasks: &'a [OrchTask],
    identifier: &str,
    card_keys: &HashMap<String, String>,
) -> Option<LinearThreadLink<'a>> {
    find_assignment_holder(tasks, identifier).map(|task| thread_link(task, card_keys))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IssueDependencySummary {
    pub blocks_count: usize,
    pub blocked_by_keys: Vec<String>,
    pub related_keys: Vec<String>,
    pub is_ready: bool,
}

pub fn summarize_issue_dependencies(issue: &LinearAssignedIssue) -> IssueDependencySummary {
    let own_key = issue.identifier.trim();
    let open_key = |identifier: &str, state_type: &str| {
        let key = identifier.trim();
        // why: unlike the relation lists, a duplicate still counts as open here.
        let is_closed = ["completed", "canceled", "cancelled"]
            .iter()
            .any(|closed| state_type.trim().eq_ignore_ascii_case(closed));
        (!key.is_empty() && !eq_ignore_case(key, own_key) && !is_closed).then(|| key.to_uppercase())
    };
    let add = |keys: &mut Vec<String>, key: String| {
        if !keys.contains(&key) {
            keys.push(key);
        }
    };

    let mut blocks = Vec::new();
    let mut summary = IssueDependencySummary::default();
    for relation in &issue.relations {
        let Some(key) = open_key(&relation.issue_identifier, &relation.issue_state_type) else {
            continue;
        };
        match relation_kind(relation) {
            Some(RelationKind::Blocks) => add(&mut blocks, key),
            Some(RelationKind::BlockedBy) => add(&mut summary.blocked_by_keys, key),
            Some(RelationKind::Related) => add(&mut summary.related_keys, key),
            None => {}
        }
    }
    for child in &issue.children {
        if let Some(key) = open_key(&child.identifier, &child.state_type) {
            add(&mut summary.blocked_by_keys, key);
        }
    }
    summary.blocks_count = blocks.len();
    summary.is_ready = summary.blocked_by_keys.is_empty();
    summary
}

pub fn linear_priority_label(issue: &LinearAssignedIssue) -> &str {
    let fallback = match issue.priority {
        1 => "Urgent",
        2 => "High",
        3 => "Medium",
        4 => "Low",
        _ => return "",
    };
    non_empty(issue.priority_label.trim()).unwrap_or(fallback)
}

pub fn leading_linear_group<'a, 'b>(
    groups: &'b [LinearPaneGroup<'a>],
) -> Option<&'b LinearPaneGroup<'a>> {
    groups.iter().find(|group| {
        matches!(
            group.status,
            Some(TicketStatus::InProgress | TicketStatus::InReview)
        )
    })
}

pub fn format_linear_pill_text(groups: &[LinearPaneGroup], is_loaded: bool) -> String {
    if !is_loaded {
        return "Linear".to_string();
    }
    let total: usize = groups.iter().map(|group| group.issues.len()).sum();
    match leading_linear_group(groups) {
        None => format!("{total} Linear"),
        Some(group) => format!(
            "{} {} · {total} Linear",
            group.issues.len(),
            group.label.to_lowercase()
        ),
    }
}

pub fn format_linear_age(loaded_at_ms: i64, now_ms: i64) -> String {
    if loaded_at_ms <= 0 {
        return String::new();
    }
    let loaded = OrchTask {
        updated_at: iso_from_ms(loaded_at_ms),
        ..OrchTask::default()
    };
    match format_thread_age(&loaded, now_ms).as_str() {
        "now" => "just now".to_string(),
        age => format!("{age} ago"),
    }
}

/// why: the backend re-reads the body by identifier.
pub fn to_attachable_linear_issue(issue: &LinearAssignedIssue) -> LinearIssue {
    LinearIssue {
        id: issue.id.clone(),
        identifier: issue.identifier.clone(),
        title: issue.title.clone(),
        url: issue.url.clone(),
        status: issue.state.name.clone(),
        status_type: Some(issue.state.state_type.clone()),
        priority: linear_priority_label(issue).to_string(),
        updated_at: issue.updated_at.clone(),
        ..LinearIssue::default()
    }
}

/// why: anything without a recognised `code`, network failures included, counts as upstream.
pub fn parse_linear_error_code(body: &Value) -> LinearErrorCode {
    match body.get("code").and_then(Value::as_str) {
        Some("not_configured") => LinearErrorCode::NotConfigured,
        Some("auth") => LinearErrorCode::Auth,
        Some("rate_limited") => LinearErrorCode::RateLimited,
        _ => LinearErrorCode::Upstream,
    }
}
