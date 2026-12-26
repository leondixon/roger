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

/// Selects issues with no project, or no initiative.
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

    /// The `(id, name)` pairs an issue has, or the "none" pair.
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

/// Names are stored beside ids so a selection whose issues have all closed still has a label.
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
    /// Issues with this option that also match the other facet's selection.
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

/// Reads stored filters, dropping anything that isn't a well-formed ref.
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

/// `overrides` holds the groups the user opened or closed, by group key.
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

/// `card_keys` holds the key of the card waiting in the deck, by task id.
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

/// The launcher attaches a `LinearIssue`; the backend re-reads the body by identifier.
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

/// Anything without a recognised `code`, including network failures, counts as upstream.
pub fn parse_linear_error_code(body: &Value) -> LinearErrorCode {
    match body.get("code").and_then(Value::as_str) {
        Some("not_configured") => LinearErrorCode::NotConfigured,
        Some("auth") => LinearErrorCode::Auth,
        Some("rate_limited") => LinearErrorCode::RateLimited,
        _ => LinearErrorCode::Upstream,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::threads::threads_hud::{select_threads_hud_state, ThreadsHudOptions};
    use roger_protocol::{
        LinearIssueProject, LinearIssueRelation, LinearIssueState, OrchTaskStatus,
    };
    use serde_json::json;

    fn issue(identifier: &str, kind: &str, state: &str) -> LinearAssignedIssue {
        LinearAssignedIssue {
            id: format!("id-{identifier}"),
            identifier: identifier.to_string(),
            title: format!("Title {identifier}"),
            url: format!("https://linear.app/x/issue/{identifier}"),
            updated_at: "2026-12-20T00:00:00.000Z".to_string(),
            priority_label: "No priority".to_string(),
            state: LinearIssueState {
                name: state.to_string(),
                state_type: kind.to_string(),
                ..LinearIssueState::default()
            },
            ..LinearAssignedIssue::default()
        }
    }

    fn task(id: &str, key: &str, status: OrchTaskStatus) -> OrchTask {
        OrchTask {
            id: id.to_string(),
            status,
            work_key: Some(key.to_string()),
            created_at: "2026-12-22T00:00:00.000Z".to_string(),
            updated_at: "2026-12-22T00:00:00.000Z".to_string(),
            ..OrchTask::default()
        }
    }

    fn labels<'a>(groups: &'a [LinearPaneGroup]) -> Vec<&'a str> {
        groups.iter().map(|group| group.label.as_str()).collect()
    }

    fn reference(id: &str, name: &str) -> LinearIssueRef {
        LinearIssueRef {
            id: id.to_string(),
            name: name.to_string(),
        }
    }

    fn growth() -> LinearIssueRef {
        reference("i-growth", "Growth")
    }
    fn infra() -> LinearIssueRef {
        reference("i-infra", "Infra")
    }
    fn apollo() -> LinearIssueRef {
        reference("p-apollo", "Apollo")
    }
    fn zephyr() -> LinearIssueRef {
        reference("p-zephyr", "Zephyr")
    }
    fn loose() -> LinearIssueRef {
        reference("p-loose", "Loose")
    }
    fn no_project() -> LinearIssueRef {
        reference("none", "No project")
    }
    fn no_initiative() -> LinearIssueRef {
        reference("none", "No initiative")
    }

    fn filterable() -> Vec<LinearAssignedIssue> {
        let in_project = |key: &str, project: LinearIssueRef, initiatives| LinearAssignedIssue {
            project: Some(LinearIssueProject {
                id: project.id,
                name: project.name,
                initiatives,
            }),
            ..issue(key, "unstarted", "Todo")
        };
        vec![
            in_project("ABC-1", zephyr(), vec![growth()]),
            in_project("ABC-2", zephyr(), vec![growth()]),
            in_project("ABC-3", apollo(), vec![infra(), growth()]),
            in_project("ABC-4", loose(), Vec::new()),
            issue("ABC-5", "unstarted", "Todo"),
        ]
    }

    fn filters<const P: usize, const I: usize>(
        projects: [LinearIssueRef; P],
        initiatives: [LinearIssueRef; I],
    ) -> LinearPaneFilters {
        LinearPaneFilters {
            projects: projects.to_vec(),
            initiatives: initiatives.to_vec(),
        }
    }

    fn matching(filters: LinearPaneFilters) -> Vec<String> {
        filter_linear_issues(&filterable(), &filters)
            .iter()
            .map(|issue| issue.identifier.clone())
            .collect()
    }

    fn counts<'a>(options: &[LinearFilterOption<'a>]) -> Vec<(&'a str, usize)> {
        options.iter().map(|o| (o.name, o.count)).collect()
    }

    #[test]
    fn merges_states_that_share_a_status() {
        let issues = [
            issue("ABC-1", "started", "In Review"),
            issue("ENG-1", "started", "Ready for QA"),
            issue("ENG-2", "started", "Doing"),
            issue("ABC-2", "canceled", "Canceled"),
            issue("ABC-3", "duplicate", "Duplicate"),
        ];
        let groups = group_linear_issues(&issues);
        let shape: Vec<_> = groups
            .iter()
            .map(|g| (g.key.as_str(), g.label.as_str(), g.status, g.issues.len()))
            .collect();
        assert_eq!(
            shape,
            [
                (
                    "in_progress",
                    "In progress",
                    Some(TicketStatus::InProgress),
                    1
                ),
                ("in_review", "In review", Some(TicketStatus::InReview), 2),
                ("cancelled", "Cancelled", Some(TicketStatus::Cancelled), 2)
            ]
        );
    }

    #[test]
    fn unknown_states_come_last_by_name() {
        let issues = [
            issue("ABC-1", "mystery", "Zed"),
            issue("ABC-2", "canceled", "Canceled"),
            issue("ABC-3", "completed", "Done"),
            issue("ABC-4", "backlog", "Backlog"),
            issue("ABC-5", "triage", "Triage"),
            issue("ABC-6", "unstarted", "Todo"),
            issue("ABC-7", "started", "In Review"),
            issue("ABC-8", "started", "In Progress"),
            issue("ABC-9", "mystery", "Odd"),
        ];
        assert_eq!(
            labels(&group_linear_issues(&issues)),
            [
                "In progress",
                "In review",
                "Todo",
                "Triage",
                "Backlog",
                "Done",
                "Cancelled",
                "Odd",
                "Zed"
            ]
        );
    }

    #[test]
    fn unknown_states_group_by_trimmed_name() {
        let issues = [
            issue("ABC-1", "mystery", " Parked "),
            issue("ENG-1", "other", "parked"),
        ];
        let groups = group_linear_issues(&issues);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].key, "other:parked");
        assert_eq!(groups[0].label, "Parked");
        assert_eq!(groups[0].status, None);
        assert_eq!(groups[0].issues.len(), 2);
    }

    #[test]
    fn issues_sort_by_priority_then_newest() {
        let at = |key: &str, priority, updated_at: &str| LinearAssignedIssue {
            priority,
            updated_at: updated_at.to_string(),
            ..issue(key, "unstarted", "Todo")
        };
        let issues = [
            at("ABC-1", 0, "2026-12-20T00:00:00.000Z"),
            at("ABC-2", 4, "2026-12-20T00:00:00.000Z"),
            at("ABC-3", 1, "2026-12-01T00:00:00.000Z"),
            at("ABC-4", 1, "2026-12-21T00:00:00.000Z"),
        ];
        let groups = group_linear_issues(&issues);
        let order: Vec<_> = groups[0].issues.iter().map(|i| &i.identifier).collect();
        assert_eq!(order, ["ABC-4", "ABC-3", "ABC-2", "ABC-1"]);
    }

    #[test]
    fn active_and_todo_groups_start_open() {
        use TicketStatus::{Backlog, Cancelled, Done, InProgress, InReview, Todo, Triage};
        let none = HashMap::new();
        for status in [InProgress, InReview, Todo] {
            assert!(is_linear_group_expanded(
                status_key(status),
                Some(status),
                &none
            ));
        }
        for status in [
            Some(Triage),
            Some(Backlog),
            Some(Done),
            Some(Cancelled),
            None,
        ] {
            assert!(!is_linear_group_expanded("x", status, &none));
        }
        let with = |key: &str, open| HashMap::from([(key.to_string(), open)]);
        assert!(is_linear_group_expanded(
            "triage",
            Some(Triage),
            &with("triage", true)
        ));
        assert!(!is_linear_group_expanded(
            "todo",
            Some(Todo),
            &with("todo", false)
        ));
        assert!(is_linear_group_expanded(
            "todo",
            Some(Todo),
            &with("unstarted:todo", false)
        ));
    }

    #[test]
    fn the_holding_thread_is_labelled_by_its_group() {
        let none = HashMap::new();
        let label = |status, cards: &HashMap<String, String>| {
            let tasks = [task("t1", "ABC-1", status)];
            find_linear_thread_link(&tasks, "ABC-1", cards).map(|link| link.label)
        };
        use OrchTaskStatus::{Cancelled, Completed, Failed, Paused, Running};
        let card = HashMap::from([("t1".to_string(), "card".to_string())]);
        assert_eq!(label(Running, &none), Some("Thread working"));
        assert_eq!(label(Running, &card), Some("Needs card"));
        assert_eq!(label(Paused, &none), Some("Thread paused"));
        assert_eq!(label(Completed, &none), Some("Thread done"));
        assert_eq!(label(Failed, &none), Some("Thread failed"));
        assert_eq!(label(Cancelled, &none), None);
        let tasks = [task("t1", "ABC-1", Running)];
        assert_eq!(find_linear_thread_link(&tasks, "ABC-2", &none), None);
    }

    #[test]
    fn every_active_thread_of_an_issue_is_linked() {
        let queued = OrchTask {
            queue_reason: Some("RAM 89% >= 85% cap".to_string()),
            ..task("otask_2", "AOE-45", OrchTaskStatus::Queued)
        };
        let tasks = [
            task("otask_1", "AOE-45", OrchTaskStatus::Running),
            queued,
            task("otask_3", "AOE-45", OrchTaskStatus::Cancelled),
        ];
        let links = find_linear_thread_links(&tasks, "AOE-45", &HashMap::new());
        let ids: Vec<_> = links.iter().map(|link| link.task.id.as_str()).collect();
        assert_eq!(ids, ["otask_1", "otask_2"]);
    }

    #[test]
    fn threads_waiting_for_compute_are_queued() {
        let now = parse_iso_ms("2026-12-22T00:05:00Z").unwrap();
        let queued = OrchTask {
            queue_reason: Some("RAM 89% >= 85% cap".to_string()),
            ..task("otask_q", "AOE-48", OrchTaskStatus::Queued)
        };
        let tasks = [task("otask_run", "AOE-48", OrchTaskStatus::Running), queued];
        let hud = select_threads_hud_state(&tasks, &ThreadsHudOptions::at(now));
        let ids = |tasks: &[&OrchTask]| tasks.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&hud.visible.working), ["otask_run"]);
        assert_eq!(ids(&hud.visible.queued), ["otask_q"]);
        assert_eq!(hud.active_count, 2);
    }

    #[test]
    fn dependencies_split_by_direction() {
        let relation = |key: &str, kind: &str, inverse| LinearIssueRelation {
            relation_type: kind.to_string(),
            issue_identifier: key.to_string(),
            issue_state_type: "unstarted".to_string(),
            inverse,
            ..LinearIssueRelation::default()
        };
        let ready = LinearAssignedIssue {
            relations: vec![
                relation("AOE-49", "blocks", false),
                relation("AOE-50", "related", false),
            ],
            ..issue("AOE-48", "unstarted", "Todo")
        };
        assert_eq!(
            summarize_issue_dependencies(&ready),
            IssueDependencySummary {
                blocks_count: 1,
                blocked_by_keys: Vec::new(),
                related_keys: vec!["AOE-50".to_string()],
                is_ready: true,
            }
        );
        let blocked = LinearAssignedIssue {
            relations: vec![relation("AOE-48", "blocks", true)],
            ..issue("AOE-49", "unstarted", "Todo")
        };
        assert_eq!(
            summarize_issue_dependencies(&blocked),
            IssueDependencySummary {
                blocked_by_keys: vec!["AOE-48".to_string()],
                ..IssueDependencySummary::default()
            }
        );
    }

    #[test]
    fn the_pill_leads_with_the_first_active_group() {
        let issues = [
            issue("ABC-1", "started", "In Progress"),
            issue("ABC-2", "unstarted", "Todo"),
        ];
        let groups = group_linear_issues(&issues);
        assert_eq!(
            format_linear_pill_text(&groups, true),
            "1 in progress · 2 Linear"
        );
        assert_eq!(format_linear_pill_text(&groups[1..], true), "1 Linear");
        assert_eq!(format_linear_pill_text(&[], false), "Linear");

        let issues = [
            issue("ABC-1", "unstarted", "Todo"),
            issue("ABC-2", "started", "Ready for QA"),
        ];
        let groups = group_linear_issues(&issues);
        assert_eq!(
            leading_linear_group(&groups).and_then(|g| g.status),
            Some(TicketStatus::InReview)
        );
        assert_eq!(
            format_linear_pill_text(&groups, true),
            "1 in review · 2 Linear"
        );
        assert_eq!(leading_linear_group(&groups[1..]), None);
    }

    #[test]
    fn age_reads_as_just_now_when_fresh() {
        let now = parse_iso_ms("2026-12-22T12:00:00.000Z").unwrap();
        assert_eq!(format_linear_age(now - 5_000, now), "just now");
        assert_eq!(format_linear_age(now - 120_000, now), "2m ago");
        assert_eq!(format_linear_age(0, now), "");
    }

    #[test]
    fn an_assigned_issue_can_be_attached() {
        let high = LinearAssignedIssue {
            priority: 2,
            priority_label: "High".to_string(),
            ..issue("ABC-1", "started", "In Progress")
        };
        let attachable = to_attachable_linear_issue(&high);
        assert_eq!(attachable.identifier, "ABC-1");
        assert_eq!(attachable.status, "In Progress");
        assert_eq!(attachable.status_type.as_deref(), Some("started"));
        assert_eq!(attachable.priority, "High");
        assert_eq!(attachable.description, "");
        assert_eq!(
            linear_priority_label(&issue("ABC-1", "started", "In Progress")),
            ""
        );
    }

    #[test]
    fn unknown_error_codes_are_upstream() {
        let code = |code: &str| parse_linear_error_code(&json!({"code": code}));
        assert_eq!(code("auth"), LinearErrorCode::Auth);
        assert_eq!(code("rate_limited"), LinearErrorCode::RateLimited);
        assert_eq!(code("not_configured"), LinearErrorCode::NotConfigured);
        assert_eq!(code("weird"), LinearErrorCode::Upstream);
        assert_eq!(
            parse_linear_error_code(&Value::Null),
            LinearErrorCode::Upstream
        );
    }

    #[test]
    fn filters_or_within_a_facet_and_and_across() {
        assert_eq!(
            matching(filters([], [])),
            ["ABC-1", "ABC-2", "ABC-3", "ABC-4", "ABC-5"]
        );
        assert_eq!(
            matching(filters([apollo(), loose()], [])),
            ["ABC-3", "ABC-4"]
        );
        assert_eq!(matching(filters([], [infra()])), ["ABC-3"]);
        assert_eq!(
            matching(filters([], [infra(), growth()])),
            ["ABC-1", "ABC-2", "ABC-3"]
        );
        assert_eq!(
            matching(filters([zephyr(), loose()], [growth()])),
            ["ABC-1", "ABC-2"]
        );
        assert!(matching(filters([zephyr()], [infra()])).is_empty());
    }

    #[test]
    fn none_selects_issues_without_a_project_or_initiative() {
        assert_eq!(matching(filters([no_project()], [])), ["ABC-5"]);
        assert_eq!(matching(filters([], [no_initiative()])), ["ABC-4", "ABC-5"]);
    }

    #[test]
    fn options_sort_by_name_with_none_last() {
        let (issues, none) = (filterable(), filters([], []));
        assert_eq!(
            counts(&linear_filter_options(
                &issues,
                &none,
                LinearFacet::Projects
            )),
            [
                ("Apollo", 1),
                ("Loose", 1),
                ("Zephyr", 2),
                ("No project", 1)
            ]
        );
        assert_eq!(
            counts(&linear_filter_options(
                &issues,
                &none,
                LinearFacet::Initiatives
            )),
            [("Growth", 3), ("Infra", 1), ("No initiative", 2)]
        );
    }

    #[test]
    fn options_count_against_the_other_facet_only() {
        let (issues, picked) = (filterable(), filters([], [infra()]));
        assert_eq!(
            counts(&linear_filter_options(
                &issues,
                &picked,
                LinearFacet::Projects
            )),
            [
                ("Apollo", 1),
                ("Loose", 0),
                ("Zephyr", 0),
                ("No project", 0)
            ]
        );
        let initiatives: Vec<_> = linear_filter_options(&issues, &picked, LinearFacet::Initiatives)
            .iter()
            .map(|o| (o.name, o.count, o.selected))
            .collect();
        assert_eq!(
            initiatives,
            [
                ("Growth", 3, false),
                ("Infra", 1, true),
                ("No initiative", 2, false)
            ]
        );
    }

    #[test]
    fn selections_no_issue_has_any_more_are_kept() {
        let issues = &filterable()[..1];
        let picked = filters([reference("p-gone", "Gone"), no_project()], []);
        let option = |id, name, count, selected| LinearFilterOption {
            id,
            name,
            count,
            selected,
        };
        assert_eq!(
            linear_filter_options(issues, &picked, LinearFacet::Projects),
            [
                option("p-gone", "Gone", 0, true),
                option("p-zephyr", "Zephyr", 1, false),
                option("none", "No project", 0, true)
            ]
        );
    }

    #[test]
    fn none_is_offered_only_when_an_issue_needs_it() {
        let issues = &filterable()[..1];
        let none = filters([], []);
        let ids = |facet| -> Vec<String> {
            linear_filter_options(issues, &none, facet)
                .iter()
                .map(|o| o.id.to_string())
                .collect()
        };
        assert_eq!(ids(LinearFacet::Projects), ["p-zephyr"]);
        assert_eq!(ids(LinearFacet::Initiatives), ["i-growth"]);
    }

    #[test]
    fn toggling_adds_then_removes() {
        let mut picked = filters([], []);
        picked.toggle(LinearFacet::Projects, "p-apollo", "Apollo");
        assert_eq!(picked, filters([apollo()], []));
        picked.toggle(LinearFacet::Projects, "p-apollo", "Apollo");
        assert_eq!(picked, filters([], []));
    }

    #[test]
    fn stored_filters_tolerate_malformed_entries() {
        assert_eq!(parse_linear_filters(&Value::Null), filters([], []));
        assert_eq!(parse_linear_filters(&json!("nope")), filters([], []));
        assert_eq!(
            parse_linear_filters(&json!({
                "projects": [
                    {"id": "p-apollo", "name": "Apollo"},
                    null,
                    "x",
                    {"id": 1, "name": "Bad"},
                    {"id": "p-nameless"}
                ],
                "initiatives": {"id": "not-a-list"}
            })),
            filters([apollo()], [])
        );
    }

    #[test]
    fn only_a_stored_all_widens_the_scope() {
        assert_eq!(parse_linear_scope(&json!("all")), LinearIssueScope::All);
        for stored in [json!("me"), json!("everyone"), Value::Null, json!(1)] {
            assert_eq!(parse_linear_scope(&stored), LinearIssueScope::Me);
        }
    }
}
